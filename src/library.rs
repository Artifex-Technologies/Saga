//! The sidebar's library: the Notes folder (`~/Documents/Notes`, its real folders the same ones Minos shows), Recent (every file
//! opened in Notes, newest first), Pinned, and the notes made from the sidebar that are still to be named from their first line.
//! Only that list, the pins and whether the sidebar is open are kept by Notes (`library.json`, beside the tabs in the state
//! folder, written atomically and for its owner only); the notes themselves are the files on disk.
//!
//! Nothing here touches a file without being asked: Remove from Recent and Clear all history change only the list; a note is
//! renamed once, from its first line, when it was made from the sidebar, and after that only by Rename; a note is moved or
//! copied only by `relocate`, which takes its `<name>.assets` folder and its drawing (`<name>.mtzy`) along and, for a file
//! from outside the Notes folder, brings
//! the local pictures it links to into that folder (the links in the moved or copied note rewritten, the original untouched on
//! a copy).
//!
//! A note's tags (its `user.xdg.tags` attribute, or the shared fallback store on a disk without attributes: the
//! `yggdrasil-tags` crate, which Minos uses too) follow it on every move, rename and copy made here.

use crate::cache;
use crate::files;
use crate::mtzy;
use crate::page;
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use yggdrasil_tags::Tags;

const FILE: &str = "library.json";
const VERSION: u32 = 1;
/// Recent keeps at most this many files.
const RECENT_MAX: usize = 200;
/// A note's name from its first line, at most this long.
const NAME_CHARS: usize = 60;
/// The folders listed, at most this deep and this many (a folder tree that size is not a notebook).
const FOLDER_DEPTH: usize = 6;
const FOLDER_MAX: usize = 500;
/// A preview reads at most this much of a file.
const PREVIEW_BYTES: u64 = 4096;

/// A file in Recent and when it was last opened (seconds since 1970).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    pub opened: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub version: u32,
    /// The sidebar open or closed, as it was left (none: never changed, open).
    pub open: Option<bool>,
    /// Newest first.
    pub recent: Vec<Recent>,
    pub pins: Vec<PathBuf>,
    /// Notes made from the sidebar whose name is still to come from their first line.
    pub unnamed: Vec<PathBuf>,
    /// The Draw switch: the pen (or mouse) draws on a Markdown page rather than pointing.
    pub draw: bool,
    /// "Draw with finger": a finger draws too (off: a finger scrolls and never draws).
    pub finger: bool,
}

impl Default for Data {
    fn default() -> Data {
        Data { version: VERSION, open: None, recent: vec![], pins: vec![], unnamed: vec![], draw: false, finger: false }
    }
}

pub struct Library {
    /// The Notes folder; made only when something is put in it.
    pub root: PathBuf,
    dir: PathBuf,
    pub data: Data,
    /// The files' tags, shared with Minos.
    pub tags: Tags,
}

/// Move the file, or leave it and copy it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Move,
    Copy,
}

/// What became of a note that was renamed, moved or copied: where it is now, and what its person is told besides (what stayed behind,
/// where and why; nothing when all of it went along).
#[derive(Clone, Debug, PartialEq)]
pub struct Went {
    pub note: PathBuf,
    pub told: Vec<String>,
}

/// What a note that is renamed or moved keeps clear of besides the files there are, so that no drawing is written over another.
#[derive(Default)]
pub struct Avoid {
    /// The notes that are open (also those whose files are gone), and what is said when one's name is asked for.
    pub held: Vec<(PathBuf, &'static str)>,
    /// The note's own drawing could not be written yet: it goes to whatever container has the note's name then.
    pub unwritten: bool,
}

impl Avoid {
    fn held(&self, note: &Path) -> Option<&'static str> {
        let note = real(note);
        self.held.iter().find(|(p, _)| *p == note).map(|(_, why)| *why)
    }
}

/// What the sidebar shows of a note: its name, and its first line of text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub title: String,
    pub first: String,
    /// When the file was last changed (seconds since 1970).
    pub modified: i64,
}

impl Library {
    /// The list kept in `dir` (the tabs' state folder); a missing or broken one is an empty list.
    pub fn load(dir: &Path, root: PathBuf, tags: Tags) -> Library {
        let data = fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice::<Data>(&b).ok()).unwrap_or_default();
        Library { root, dir: dir.to_path_buf(), data, tags }
    }

    /// `~/Documents/Notes`.
    pub fn default_root() -> PathBuf {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Documents").join("Notes")
    }

    pub fn save(&self) -> io::Result<()> {
        cache::write_atomic(&self.dir, FILE, &serde_json::to_vec_pretty(&self.data).map_err(io::Error::other)?)
    }

    /// The sidebar at the start: closed when Notes was started with a file, else as it was left (open the first time).
    pub fn start_open(&self, with_files: bool) -> bool {
        !with_files && self.data.open.unwrap_or(true)
    }

    pub fn set_open(&mut self, open: bool) -> io::Result<()> {
        self.data.open = Some(open);
        self.save()
    }

    /// `path` was opened in Notes: first in Recent.
    pub fn opened(&mut self, path: &Path, now: i64) -> io::Result<()> {
        let path = real(path);
        self.data.recent.retain(|r| r.path != path);
        self.data.recent.insert(0, Recent { path, opened: now });
        self.data.recent.truncate(RECENT_MAX);
        self.save()
    }

    /// Off the list; the file itself is not touched.
    pub fn remove_recent(&mut self, path: &Path) -> io::Result<()> {
        let path = real(path);
        self.data.recent.retain(|r| r.path != path);
        self.save()
    }

    /// Recent emptied; no file is touched.
    pub fn clear_recent(&mut self) -> io::Result<()> {
        self.data.recent.clear();
        self.save()
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        self.data.pins.contains(&real(path))
    }

    pub fn pin(&mut self, path: &Path, on: bool) -> io::Result<()> {
        let path = real(path);
        self.data.pins.retain(|p| *p != path);
        if on {
            self.data.pins.push(path);
        }
        self.save()
    }

    /// Files that no longer exist drop off Recent, Pinned and the notes still to be named. True when any did.
    pub fn prune(&mut self) -> io::Result<bool> {
        let before = (self.data.recent.len(), self.data.pins.len(), self.data.unnamed.len());
        self.data.recent.retain(|r| r.path.is_file());
        self.data.pins.retain(|p| p.is_file());
        self.data.unnamed.retain(|p| p.is_file());
        let changed = before != (self.data.recent.len(), self.data.pins.len(), self.data.unnamed.len());
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    /// A file inside the Notes folder (in it or in one of its folders).
    pub fn in_notes(&self, path: &Path) -> bool {
        let (p, root) = (real(path), real(&self.root));
        p != root && p.starts_with(&root)
    }

    /// The folders of the Notes folder, each with how deep it lies (0: directly in it), in name order; hidden folders and notes'
    /// `.assets` folders are left out. None when the Notes folder is not there (it is not made just to be listed).
    pub fn folders(&self) -> Vec<(PathBuf, usize)> {
        let mut out = vec![];
        walk(&self.root, 0, &mut out);
        out
    }

    /// The notes (text and Markdown files) directly in `dir`, the last changed first.
    pub fn notes_in(dir: &Path) -> Vec<PathBuf> {
        let mut notes: Vec<(i64, PathBuf)> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.is_file() && page::readable_here(p))
            .map(|p| (modified(&p), p))
            .collect();
        notes.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        notes.into_iter().map(|(_, p)| p).collect()
    }

    /// Every note the sidebar lists: Pinned, Recent and the notes in the Notes folder and its folders, each once.
    pub fn all_notes(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self.data.pins.clone();
        out.extend(self.data.recent.iter().map(|r| r.path.clone()));
        if self.root.is_dir() {
            out.extend(Library::notes_in(&self.root));
            for (f, _) in self.folders() {
                out.extend(Library::notes_in(&f));
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|p| seen.insert(p.clone()));
        out
    }

    /// A new folder named `name` in `parent` (the Notes folder, made if it is not there yet, or one of its folders).
    pub fn new_folder(&self, parent: &Path, name: &str) -> Result<PathBuf, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Enter a name for the folder".into());
        }
        fs::create_dir_all(parent).map_err(|e| format!("Couldn't create {}: {e}", parent.display()))?;
        let dir = parent.join(&name);
        fs::create_dir(&dir).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => format!("{name} already exists. Choose another name."),
            _ => format!("Couldn't create {name}: {e}"),
        })?;
        Ok(dir)
    }

    /// A new, empty Markdown note in `folder` (else the Notes folder, made if it is not there yet), a real file at once. It is
    /// named from its first line later (`name_from`).
    pub fn new_note(&mut self, folder: Option<&Path>) -> io::Result<PathBuf> {
        let dir = folder.map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
        fs::create_dir_all(&dir)?;
        let mut n = 1;
        let path = loop {
            let p = dir.join(numbered("Untitled", n, "md"));
            if free(&p, &Avoid::default()) {
                match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                    Ok(_) => break p,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            n += 1;
        };
        self.data.unnamed.push(real(&path));
        // (the note is there; that the lists can't be saved is said when it is opened: `opened`)
        let _ = self.save();
        Ok(path)
    }

    /// Still to be named from its first line.
    pub fn is_unnamed(&self, path: &Path) -> bool {
        let p = real(path);
        self.data.unnamed.contains(&p)
    }

    /// A note made from the sidebar named after the first line of `text`, once: the file (and its assets folder) renamed, and
    /// never again by itself. Its new name, or none when it keeps its own (no first line yet, or not one to be named).
    pub fn name_from(&mut self, path: &Path, text: &str, avoid: &Avoid) -> Result<Option<Went>, String> {
        if !self.is_unnamed(path) {
            return Ok(None);
        }
        let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else { return Ok(None) };
        let base = note_name(line);
        let dir = path.parent().unwrap_or(Path::new("/"));
        let new = if stem_of(path) == base { path.to_path_buf() } else { unique(dir, &base, &ext_of(path), Some(path), avoid) };
        if new == path {
            let named = real(path);
            self.data.unnamed.retain(|u| *u != named);
            self.save().map_err(unlisted)?;
            return Ok(None);
        }
        self.rename_to(path, new).map(Some)
    }

    /// Right-click > Rename: `path` named `name` (its ending kept when `name` has none); its assets folder follows and the
    /// links to it are rewritten. Never over another file, nor to the name of a note that is still open. Err: nothing has changed.
    pub fn rename(&mut self, path: &Path, name: &str, avoid: &Avoid) -> Result<Went, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Enter a name for the note".into());
        }
        let ext = ext_of(path);
        let file = if Path::new(&name).extension().is_some() || ext.is_empty() { name.clone() } else { format!("{name}.{ext}") };
        let new = path.parent().unwrap_or(Path::new("/")).join(&file);
        if new == path {
            return Ok(Went { note: new, told: vec![] });
        }
        // a different case of the same name is the same file on some disks: only a real other file is refused
        if is_there(&new) && !same_file(&new, path) {
            return Err(format!("{file} already exists. Choose another name."));
        }
        if let Some(why) = avoid.held(&new) {
            return Err(format!("{file} {why}"));
        }
        if avoid.unwritten && drawing_of(path).is_none() {
            if let mtzy::Found::Ours(c) | mtzy::Found::Damaged { path: c, .. } = mtzy::find(&new) {
                return Err(format!("{} already exists. Choose another name.", name_of(&c)));
            }
        }
        self.rename_to(path, new)
    }

    /// The note `path` renamed to `new`, the lists with it; it has its name now and gets none by itself.
    fn rename_to(&mut self, path: &Path, new: PathBuf) -> Result<Went, String> {
        let unnamed = real(path);
        let mut told = carry("rename", path, &new, Mode::Move, false, &self.tags)?;
        self.data.unnamed.retain(|u| *u != unnamed);
        told.extend(self.renamed(path, &new).err().map(unlisted));
        Ok(Went { note: new, told })
    }

    /// A file moved or renamed: Recent, Pinned and the list of notes to be named follow it.
    pub fn renamed(&mut self, old: &Path, new: &Path) -> io::Result<()> {
        let (old, new) = (real_lexical(old), real(new));
        for r in &mut self.data.recent {
            if r.path == old {
                r.path = new.clone();
            }
        }
        for p in self.data.pins.iter_mut().chain(self.data.unnamed.iter_mut()) {
            if *p == old {
                *p = new.clone();
            }
        }
        self.save()
    }

    /// A note made from the sidebar that was never written to, closed: its empty file goes again. Anything else stays.
    pub fn drop_if_empty(&mut self, path: &Path) -> bool {
        if !self.is_unnamed(path)
            || fs::metadata(path).map(|m| m.len() != 0).unwrap_or(true)
            || assets_of(path).exists()
            || !matches!(mtzy::find(path), mtzy::Found::Missing { .. })
        {
            return false;
        }
        let p = real(path);
        let gone = fs::remove_file(path).is_ok();
        if gone {
            self.data.unnamed.retain(|u| *u != p);
            self.data.recent.retain(|r| r.path != p);
            self.data.pins.retain(|q| *q != p);
            let _ = self.save();
        }
        gone
    }
}

/// What is said when `library.json` could not be written: the lists are right until Notes ends.
pub fn unlisted(e: io::Error) -> String {
    format!("Couldn't save the sidebar's lists: {e}")
}

/// The path with every link and `..` resolved; for one no longer there, its folder resolved.
pub fn real(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| real_lexical(p))
}

/// For a path that may no longer exist: its folder resolved, and its name.
fn real_lexical(p: &Path) -> PathBuf {
    match (p.parent().and_then(|d| fs::canonicalize(d).ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p.to_path_buf(),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (fs::metadata(a), fs::metadata(b)) {
        (Ok(x), Ok(y)) => (x.dev(), x.ino()) == (y.dev(), y.ino()),
        _ => false,
    }
}

fn modified(p: &Path) -> i64 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(p).map(|m| m.mtime()).unwrap_or(0)
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize)>) {
    if depth >= FOLDER_DEPTH || out.len() >= FOLDER_MAX {
        return;
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.') && !n.ends_with(".assets") && e.file_type().is_ok_and(|t| t.is_dir())
        })
        .map(|e| e.path())
        .collect();
    dirs.sort_by_key(|d| d.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    for d in dirs {
        if out.len() >= FOLDER_MAX {
            return;
        }
        out.push((d.clone(), depth));
        walk(&d, depth + 1, out);
    }
}

/// The name, first line and time of a note, read from the start of its file (`text`: the text of its open tab instead).
pub fn preview(path: &Path, text: Option<&str>) -> Preview {
    use std::io::Read;
    let title = path.file_stem().or(path.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let read;
    let text = match text {
        Some(t) => t,
        None => {
            let mut buf = Vec::new();
            if let Ok(f) = fs::File::open(path) {
                let _ = f.take(PREVIEW_BYTES).read_to_end(&mut buf);
            }
            read = String::from_utf8_lossy(&buf).into_owned();
            &read
        }
    };
    Preview { title, first: first_line(text), modified: modified(path) }
}

/// The first line with words in it, without a heading's or a list's marks.
pub fn first_line(text: &str) -> String {
    let line = text.trim_start_matches('\u{feff}').lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    line.trim_start_matches(['#', '>', '-', '*', '+']).trim().chars().take(120).collect()
}

/// Whether `path`'s name or text has `query` in it (letters in either case); `text`: the text of its open tab.
pub fn matches(path: &Path, text: Option<&str>, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    if path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(&q)) {
        return true;
    }
    match text {
        Some(t) => t.to_lowercase().contains(&q),
        None => files::read(path).is_ok_and(|r| r.text.to_lowercase().contains(&q)),
    }
}

/// A note's name from its first line: without a heading's marks and what a file name cannot hold (on this system or the
/// ones notes are synced to), at most `NAME_CHARS` long; "Untitled" when nothing is left.
pub fn note_name(line: &str) -> String {
    let line = line.trim().trim_start_matches('#').trim();
    let name: String = clean_name(line).chars().take(NAME_CHARS).collect();
    let name = name.trim_end_matches(['.', ' ']).trim().to_string();
    if name.is_empty() {
        "Untitled".into()
    } else {
        name
    }
}

/// What a file or folder name cannot hold taken out, and no leading dot (a hidden file).
fn clean_name(name: &str) -> String {
    let s: String =
        name.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    s.trim().trim_start_matches('.').trim().to_string()
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn numbered(stem: &str, n: usize, ext: &str) -> String {
    let stem = if n == 1 { stem.to_string() } else { format!("{stem} {n}") };
    if ext.is_empty() {
        stem
    } else {
        format!("{stem}.{ext}")
    }
}

/// Whether neither a file, an assets folder, a drawing nor a note that is still open has the name of the note `p`.
fn free(p: &Path, avoid: &Avoid) -> bool {
    ![p, &assets_of(p), &mtzy::short_of(p), &mtzy::full_of(p)].into_iter().any(is_there) && avoid.held(p).is_none()
}

/// `dir`/`stem.ext`, or `stem 2.ext` and so on: a name that is `free` (`but`: the file being renamed, whose own name is free).
fn unique(dir: &Path, stem: &str, ext: &str, but: Option<&Path>, avoid: &Avoid) -> PathBuf {
    let mut n = 1;
    loop {
        let p = dir.join(numbered(stem, n, ext));
        if Some(p.as_path()) == but || free(&p, avoid) {
            return p;
        }
        n += 1;
    }
}

/// The folder beside a note that holds the pictures its text links to: `Name.assets` for `Name.md`.
pub fn assets_of(note: &Path) -> PathBuf {
    note.with_file_name(format!("{}.assets", stem_of(note)))
}

/// A rename. The tags follow: the attribute goes along, and entries in the fallback store move with the file. The file has moved by
/// then, so a store that cannot be written does not undo it.
fn move_path(from: &Path, to: &Path, tags: &Tags) -> io::Result<()> {
    fs::rename(from, to)?;
    let _ = tags.moved(from, to);
    Ok(())
}

/// `copy_path` to a place where nothing is yet, where nothing is left of a copy that did not work out.
fn copy_whole(from: &Path, to: &Path, tags: &Tags) -> io::Result<()> {
    if is_there(to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    copy_path(from, to, tags).inspect_err(|_| remove(to))
}

fn is_there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn remove(p: &Path) {
    let _ = if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) };
}

/// A file or folder copied, with the tags of each file and folder in it. Err names the file in the folder that it was about.
fn copy_path(from: &Path, to: &Path, tags: &Tags) -> io::Result<()> {
    if from.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            let (p, name) = (e.path(), e.file_name());
            let named = |e: io::Error| if p.is_dir() { e } else { io::Error::new(e.kind(), format!("{}: {e}", name_of(&p))) };
            copy_path(&p, &to.join(name), tags).map_err(named)?;
        }
    } else {
        fs::copy(from, to)?;
    }
    tags.copy(from, to)
}

/// Copies that go again when this is dropped, unless they are `kept`.
struct Made(Vec<PathBuf>);

impl Made {
    fn kept(mut self) {
        self.0.clear();
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        self.0.iter().for_each(|p| remove(p));
    }
}

/// A note on its way from `from` to `to` (which no other file is), with what belongs to it: its drawing, its assets folder, and the links
/// to its pictures.
struct Carry<'a> {
    /// What is done, for what is said when it can't be.
    verb: &'a str,
    from: &'a Path,
    to: &'a Path,
    /// Its text and links, read before it goes.
    links: Option<(files::Read, Vec<Link>)>,
    /// Where its drawing is, where it goes, and whether it can be read.
    drawing: Option<(PathBuf, PathBuf, bool)>,
    outside: bool,
    tags: &'a Tags,
}

/// The note `from` and what belongs to it at their new place: what is told besides. Err (`verb` is what could not be done): nothing has
/// changed.
fn carry(verb: &str, from: &Path, to: &Path, mode: Mode, outside: bool, tags: &Tags) -> Result<Vec<String>, String> {
    let drawing = match drawing_of(from) {
        Some((old, readable)) => Some((old.clone(), container_for(&old, to)?, readable)),
        None => None,
    };
    let c = Carry { verb, from, to, links: pictures_of(from), drawing, outside, tags };
    match mode {
        Mode::Move => match c.rename()? {
            Some(told) => Ok(told),
            None => c.copy(mode),
        },
        Mode::Copy => c.copy(mode),
    }
}

impl Carry<'_> {
    fn failed(&self, why: impl std::fmt::Display) -> String {
        format!("Couldn't {} {}: {why}", self.verb, name_of(self.from))
    }

    /// On the same disk (None: `to` is on another one, and nothing has changed). The drawing goes first, so that no note goes without it;
    /// once the note is at `to` the rest is done as far as it can be, and what could not be is told.
    fn rename(&self) -> Result<Option<Vec<String>>, String> {
        let (from, to, tags) = (self.from, self.to, self.tags);
        let other_disk = |e: &io::Error| e.kind() == io::ErrorKind::CrossesDevices;
        let drawing = self.drawing.as_ref().filter(|(old, new, _)| new != old);
        if let Some((old, new, _)) = drawing {
            match move_path(old, new, tags) {
                Err(e) if other_disk(&e) => return Ok(None),
                r => r.map_err(|e| self.failed(e))?,
            }
        }
        if let Err(e) = move_path(from, to, tags) {
            if let Some((old, new, _)) = drawing {
                if move_path(new, old, tags).is_err() {
                    return Err(format!("{}. Its drawing is in {} now", self.failed(e), new.display()));
                }
            }
            return if other_disk(&e) { Ok(None) } else { Err(self.failed(e)) };
        }
        let mut told: Vec<String> = self.name_drawing().into_iter().collect();
        let (old, new) = (assets_of(from), assets_of(to));
        let beside = old.parent() == to.parent();
        // (beside the note its name says where it is)
        let place = if beside { name_of(&old) } else { old.display().to_string() };
        let goes = old != new && old.is_dir();
        let mut came = true;
        if goes {
            if let Err(e) = move_path(&old, &new, tags) {
                came = false;
                let why = if is_there(&new) { format!("{} already exists", name_of(&new)) } else { e.to_string() };
                told.push(format!("Its pictures are still in {place}: {why}"));
            }
        }
        match rewrite(to, from, &self.links, self.outside, came) {
            Ok(missed) => told.extend(missed),
            Err(e) => {
                // (back beside the note, where its links still point)
                let back = goes && came && beside && move_path(&new, &old, tags).is_ok();
                let place = if back { format!("still in {place}: the") } else { format!("in {}, but the", name_of(&new)) };
                told.push(format!("Its pictures are {place} links to them couldn't be changed. {e}"));
            }
        }
        Ok(Some(told))
    }

    /// A copy, or a move to another disk: everything is copied first, and only then does the original go.
    fn copy(&self, mode: Mode) -> Result<Vec<String>, String> {
        let (from, to, tags) = (self.from, self.to, self.tags);
        let (old, new) = (assets_of(from), assets_of(to));
        // (a folder of that name that was there is somebody else's, and stays whatever happens)
        let new_is_ours = !is_there(&new);
        let mut made = Made(vec![]);
        if let Some((old, new, _)) = &self.drawing {
            copy_whole(old, new, tags).map_err(|e| self.failed(e))?;
            // (`name_drawing` may give it the whole name)
            made.0.extend([new.clone(), mtzy::full_of(to)]);
        }
        copy_whole(from, to, tags).map_err(|e| self.failed(e))?;
        made.0.push(to.to_path_buf());
        if old.is_dir() {
            let failed = |e| format!("Couldn't {} {} with its pictures: {e}", self.verb, name_of(from));
            copy_whole(&old, &new, tags).map_err(failed)?;
        }
        if new_is_ours {
            made.0.push(new);
        }
        let mut told: Vec<String> = self.name_drawing().into_iter().collect();
        let unlinked = |e| self.failed(format!("the links to its pictures couldn't be changed. {e}"));
        told.extend(rewrite(to, from, &self.links, self.outside, true).map_err(unlinked)?);
        if mode == Mode::Move {
            fs::remove_file(from).map_err(|e| self.failed(e))?;
            let _ = tags.moved(from, to);
            if let Some((was, now, _)) = &self.drawing {
                match fs::remove_file(was) {
                    Ok(()) => _ = tags.moved(was, now),
                    Err(e) => told.push(format!("Couldn't delete {}, so it's still there, too: {e}", was.display())),
                }
            }
            if old.is_dir() {
                let _ = fs::remove_dir_all(&old);
                let _ = tags.moved(&old, &assets_of(to));
                if old.is_dir() {
                    told.push(format!("Couldn't delete all of {}, so some of its pictures are still there, too", old.display()));
                }
            }
        }
        made.kept();
        Ok(told)
    }

    /// The drawing, which is at its new place, made to name the note: what is told when it couldn't be.
    fn name_drawing(&self) -> Option<String> {
        let (_, new, true) = self.drawing.as_ref()? else { return None };
        let e = mtzy::retarget(new, self.to).err()?;
        // (its whole name makes it the note's, whatever its manifest says)
        let full = mtzy::full_of(self.to);
        let found = *new == full || move_path(new, &full, self.tags).is_ok();
        (!found).then(|| format!("Its drawing is in {}, but couldn't be updated: {e}", name_of(new)))
    }
}

/// The container of the note at `note` that goes where it goes, and whether it can be read: its own, or one that cannot be
/// read but is surely its (no other note of its name beside it). None: it has none.
fn drawing_of(note: &Path) -> Option<(PathBuf, bool)> {
    match mtzy::find(note) {
        mtzy::Found::Ours(c) => Some((c, true)),
        mtzy::Found::Damaged { path, shared: false, .. } => Some((path, false)),
        _ => None,
    }
}

/// Where the container `from` goes with its note, which is to be at `to`: `Name.mtzy`, or `Name.md.mtzy` where another drawing has
/// that name. Err: another one has that name too.
fn container_for(from: &Path, to: &Path) -> Result<PathBuf, String> {
    let (short, full) = (mtzy::short_of(to), mtzy::full_of(to));
    if is_there(&full) && !same_file(&full, from) {
        return Err(format!("{} already exists. Choose another name.", name_of(&full)));
    }
    // (the same one when only the note's ending changes)
    Ok(if !is_there(&short) || same_file(&short, from) { short } else { full })
}

/// Moves or copies the note `src` into the folder `dest` (made if it is not there): the new path. The name stays, numbered when
/// the folder already has one like it; its `<name>.assets` folder comes along; links into it are rewritten when the name
/// changed; and a local picture the note links to that would not be found from the new place (for a file from outside the
/// Notes folder, `outside`: every local picture) is copied into the assets folder and its link rewritten. On a copy the original
/// and its pictures are not touched; on a move only the note and its assets folder move (pictures elsewhere are copied, as
/// other files may show them too). The note's tags (and those of its assets) come along. Err: nothing has changed.
pub fn relocate(src: &Path, dest: &Path, mode: Mode, outside: bool, tags: &Tags, avoid: &Avoid) -> Result<Went, String> {
    if !src.is_file() {
        return Err(format!("Couldn't find {}", name_of(src)));
    }
    if mode == Mode::Move && src.parent().map(real) == Some(real(dest)) {
        return Ok(Went { note: src.to_path_buf(), told: vec![] });
    }
    fs::create_dir_all(dest).map_err(|e| format!("Couldn't create {}: {e}", dest.display()))?;
    let target = unique(dest, &stem_of(src), &ext_of(src), None, avoid);
    let told = carry(if mode == Mode::Move { "move" } else { "copy" }, src, &target, mode, outside, tags)?;
    Ok(Went { note: target, told })
}

/// A picture link in a note: where its address is in the text, the address, and the file it pointed to before the note moved.
struct Link {
    at: Range<usize>,
    raw: String,
    file: Option<PathBuf>,
}

/// The note's text (as `files::read` gives it) and its picture links, read before it moves. None for a file that is not
/// Markdown, or not readable as text.
fn pictures_of(note: &Path) -> Option<(files::Read, Vec<Link>)> {
    if !page::is_markdown(note) {
        return None;
    }
    let r = files::read(note).ok()?;
    let dir = note.parent();
    let links = picture_links(&r.text)
        .into_iter()
        .map(|at| {
            let raw = r.text[at.clone()].to_string();
            let file = local_target(dir, &raw).filter(|p| p.is_file());
            Link { at, raw, file }
        })
        .collect();
    Some((r, links))
}

/// The file a link names (relative links from `dir`), whether or not it is there; none for a web address or an anchor.
fn local_target(dir: Option<&Path>, raw: &str) -> Option<PathBuf> {
    match page::resolve(dir, raw) {
        page::Target::File(p, _) => Some(p),
        page::Target::Missing(p) => Some(PathBuf::from(p)),
        _ => None,
    }
}

fn tidy(p: &Path) -> PathBuf {
    p.components().filter(|c| !matches!(c, Component::CurDir)).collect()
}

/// After `src` was moved or copied to `note`: the picture links that would no longer find their picture rewritten (see
/// `relocate`), the pictures copied into the note's assets folder, and the note written only if a link changed. `came`: its assets folder
/// came along; one that did not is a place like any other. A picture that cannot be copied keeps its link (the first, and why, is the
/// answer). Err: the note could not be written, and its links are as they were.
fn rewrite(note: &Path, src: &Path, read: &Option<(files::Read, Vec<Link>)>, outside: bool, came: bool) -> Result<Option<String>, String> {
    let Some((r, links)) = read else { return Ok(None) };
    let (old_assets, new_assets) = (tidy(&assets_of(src)), assets_of(note));
    let new_dir = note.parent();
    let mut text = r.text.clone();
    let mut copied: Vec<(PathBuf, String)> = vec![];
    let mut missed = None;
    // from the end, so the places of the links before stay right
    for l in links.iter().rev() {
        let Some(file) = &l.file else { continue };
        let file = tidy(file);
        let from_here = local_target(new_dir, &l.raw).map(|p| tidy(&p));
        let new_link = if let Some(rest) = file.strip_prefix(&old_assets).ok().filter(|_| came) {
            // in the note's own assets folder, which came along
            let moved = new_assets.join(rest);
            if from_here.as_deref() == Some(moved.as_path()) {
                continue;
            }
            relative_link(&new_assets, rest)
        } else {
            // still found from the new place (a file from outside brings every picture along)
            if !outside && from_here.as_deref() == Some(file.as_path()) {
                continue;
            }
            let name = match copied.iter().find(|(p, _)| *p == file) {
                Some((_, n)) => n.clone(),
                None => match bring(&file, &new_assets) {
                    Ok(n) => {
                        copied.push((file.clone(), n.clone()));
                        n
                    }
                    Err(e) => {
                        missed.get_or_insert_with(|| format!("Couldn't copy {}: {e}", file.display()));
                        continue;
                    }
                },
            };
            relative_link(&new_assets, Path::new(&name))
        };
        text.replace_range(l.at.clone(), &new_link);
    }
    if text != r.text {
        files::write(note, &text, r.crlf, r.bom)?;
    }
    Ok(missed)
}

/// A picture copied into a note's assets folder (made if it is not there): its name there.
fn bring(picture: &Path, assets: &Path) -> io::Result<String> {
    fs::create_dir_all(assets)?;
    let to = unique_plain(assets, &stem_of(picture), &ext_of(picture));
    fs::copy(picture, &to).inspect_err(|_| {
        let _ = fs::remove_file(&to);
        // (goes only when nothing is in it)
        let _ = fs::remove_dir(assets);
    })?;
    Ok(name_of(&to))
}

/// `dir`/`stem.ext`, or `stem 2.ext` and so on, the first that is not there.
fn unique_plain(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    (1..).map(|n| dir.join(numbered(stem, n, ext))).find(|p| !is_there(p)).unwrap_or_else(|| dir.join(stem))
}

/// The link from a note to `rest` in its assets folder: `Name.assets/rest`, with what a link cannot hold as is percent-encoded.
fn relative_link(assets: &Path, rest: &Path) -> String {
    let folder = assets.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut out = encode(&folder);
    for c in rest.components() {
        out.push('/');
        out.push_str(&encode(&c.as_os_str().to_string_lossy()));
    }
    out
}

fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' | '%' | '(' | ')' | '<' | '>' | '"' | '\'' | '#' | '?' | '[' | ']' | '\\' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Where the addresses of the pictures in a Markdown text are: `![alt](address)` and `<img src="address">`, in order.
fn picture_links(text: &str) -> Vec<Range<usize>> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES;
    let mut out = vec![];
    for (ev, r) in Parser::new_ext(text, opts).into_offset_iter() {
        match ev {
            Event::Start(Tag::Image { link_type: LinkType::Inline, dest_url, .. }) if !dest_url.is_empty() => {
                if let Some(at) = inline_address(&text[r.clone()], &dest_url) {
                    out.push(r.start + at.start..r.start + at.end);
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                out.extend(img_sources(&text[r.clone()]).into_iter().map(|at| r.start + at.start..r.start + at.end));
            }
            _ => {}
        }
    }
    out.sort_by_key(|r| r.start);
    out.dedup();
    out
}

/// In `![alt](address "title")`, where the address is.
fn inline_address(image: &str, dest: &str) -> Option<Range<usize>> {
    let opens: Vec<usize> = image.match_indices("](").map(|(i, _)| i + 2).collect();
    for &from in opens.iter().rev() {
        let rest = &image[from..];
        let start = from + (rest.len() - rest.trim_start().len());
        let rest = &image[start..];
        if let Some(inner) = rest.strip_prefix('<') {
            if inner.starts_with(dest) {
                return Some(start + 1..start + 1 + dest.len());
            }
        } else if rest.starts_with(dest) {
            return Some(start..start + dest.len());
        }
    }
    None
}

/// In HTML, where the `src` of each `<img>` is.
fn img_sources(html: &str) -> Vec<Range<usize>> {
    let lower = html.to_ascii_lowercase();
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = lower[from..].find("<img") {
        let tag_start = from + i;
        let tag_end = lower[tag_start..].find('>').map_or(lower.len(), |e| tag_start + e);
        from = tag_end;
        let tag = &lower[tag_start..tag_end];
        let mut at = 0;
        while let Some(j) = tag[at..].find("src") {
            let s = at + j;
            at = s + 3;
            if s > 0 && tag.as_bytes()[s - 1].is_ascii_alphanumeric() {
                continue;
            }
            let rest = tag[at..].trim_start();
            let Some(v) = rest.strip_prefix('=') else { continue };
            let v_trim = v.trim_start();
            let vstart = tag_start + tag.len() - v_trim.len();
            let range = match v_trim.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let end = v_trim[1..].find(q).map_or(v_trim.len(), |e| e + 1);
                    vstart + 1..vstart + end
                }
                _ => vstart..vstart + v_trim.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(v_trim.len()),
            };
            if !range.is_empty() {
                out.push(range);
            }
            break;
        }
        if from >= lower.len() {
            break;
        }
    }
    out
}

/// The local pictures a note's links find from where it is.
#[cfg(test)]
fn picture_files(note: &Path) -> Vec<PathBuf> {
    pictures_of(note).map(|(_, l)| l.into_iter().filter_map(|l| l.file).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::Scratch;

    /// No other note is open.
    const FREE: Avoid = Avoid { held: vec![], unwritten: false };

    fn lib(d: &Scratch) -> Library {
        let store = d.store();
        Library::load(store.dir(), d.0.join("Notes"), Tags::at(d.0.join("tags")))
    }

    #[test]
    fn a_deleted_file_drops_off_recent() {
        let d = Scratch::new("lib-deleted");
        let (a, b) = (d.0.join("a.md"), d.0.join("b.txt"));
        std::fs::write(&a, "# A\n").unwrap();
        std::fs::write(&b, "bee\n").unwrap();
        let mut l = lib(&d);
        l.opened(&a, 10).unwrap();
        l.opened(&b, 20).unwrap();
        l.pin(&a, true).unwrap();
        assert_eq!(l.data.recent.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), [real(&b), real(&a)], "newest first");
        std::fs::remove_file(&a).unwrap();
        assert!(l.prune().unwrap());
        assert_eq!(l.data.recent.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), [real(&b)]);
        assert!(l.data.pins.is_empty());
        // and it stays off after a restart
        let back = lib(&d);
        assert_eq!(back.data.recent.len(), 1);
        assert!(!back.data.recent[0].path.ends_with("a.md"));
    }

    #[test]
    fn the_sidebar_is_closed_with_a_file_and_else_as_it_was_left() {
        let d = Scratch::new("lib-open");
        let mut l = lib(&d);
        assert!(l.start_open(false) && !l.start_open(true));
        l.set_open(false).unwrap();
        let l = lib(&d);
        assert!(!l.start_open(false) && !l.start_open(true));
    }

    #[test]
    fn remove_and_clear_touch_no_file() {
        let d = Scratch::new("lib-clear");
        let names = ["one.md", "two.txt", "three.md"];
        let mut l = lib(&d);
        for (n, name) in names.iter().enumerate() {
            std::fs::write(d.0.join(name), format!("text {n}\n")).unwrap();
            l.opened(&d.0.join(name), n as i64).unwrap();
        }
        l.remove_recent(&real(&d.0.join("two.txt"))).unwrap();
        assert_eq!(l.data.recent.len(), 2);
        l.clear_recent().unwrap();
        assert!(l.data.recent.is_empty());
        assert!(lib(&d).data.recent.is_empty(), "kept that way");
        for (n, name) in names.iter().enumerate() {
            assert_eq!(std::fs::read_to_string(d.0.join(name)).unwrap(), format!("text {n}\n"), "{name} untouched");
        }
    }

    #[test]
    fn a_name_is_made_from_the_first_line() {
        assert_eq!(note_name("# Shopping list"), "Shopping list");
        assert_eq!(note_name("a/b: c?*"), "ab c");
        assert_eq!(note_name("...hidden"), "hidden");
        assert_eq!(note_name("ends with a dot."), "ends with a dot");
        assert_eq!(note_name("###"), "Untitled");
        assert_eq!(note_name(&"x".repeat(100)).chars().count(), NAME_CHARS);
        assert_eq!(first_line("\n\n## Plan\nmore"), "Plan");
    }

    #[test]
    fn a_new_note_is_a_markdown_file_named_once() {
        let d = Scratch::new("lib-new");
        let mut l = lib(&d);
        assert!(!l.root.exists(), "the Notes folder is not made until it is needed");
        let p = l.new_note(None).unwrap();
        assert!(p.is_file() && p.extension().unwrap() == "md" && p.parent() == Some(l.root.as_path()));
        assert!(l.is_unnamed(&p));
        assert_eq!(l.name_from(&p, "", &FREE).unwrap(), None, "no first line yet: it keeps its name");
        let named = l.name_from(&p, "# Shopping list\nmilk\n", &FREE).unwrap().unwrap().note;
        assert_eq!(named, l.root.join("Shopping list.md"));
        assert!(!p.exists() && named.is_file());
        assert_eq!(l.name_from(&named, "Something else\n", &FREE).unwrap(), None, "named once only");
        // a second one with the same first line is numbered
        let q = l.new_note(None).unwrap();
        assert_eq!(l.name_from(&q, "Shopping list\n", &FREE).unwrap().unwrap().note, l.root.join("Shopping list 2.md"));
        // a user's rename is never over another file
        assert!(l.rename(&named, "Shopping list 2", &FREE).is_err());
        assert_eq!(l.rename(&named, "Groceries", &FREE).unwrap().note, l.root.join("Groceries.md"));
    }

    #[test]
    fn an_empty_note_never_written_to_goes_when_closed_and_nothing_else_does() {
        let d = Scratch::new("lib-empty");
        let mut l = lib(&d);
        let p = l.new_note(None).unwrap();
        assert!(l.drop_if_empty(&p) && !p.exists());
        let q = l.new_note(None).unwrap();
        std::fs::write(&q, "words").unwrap();
        assert!(!l.drop_if_empty(&q) && q.exists());
        let other = d.0.join("empty.md");
        std::fs::write(&other, "").unwrap();
        assert!(!l.drop_if_empty(&other) && other.exists(), "only a note made from the sidebar");
    }

    #[test]
    fn folders_are_real_folders_and_listed_without_assets() {
        let d = Scratch::new("lib-folders");
        let l = lib(&d);
        assert!(l.folders().is_empty() && !l.root.exists());
        let work = l.new_folder(&l.root, "Work").unwrap();
        l.new_folder(&work, "Plans").unwrap();
        l.new_folder(&l.root, "home").unwrap();
        assert!(l.new_folder(&l.root, "Work").is_err());
        std::fs::create_dir(l.root.join("Note.assets")).unwrap();
        std::fs::create_dir(l.root.join(".hidden")).unwrap();
        let names: Vec<(String, usize)> =
            l.folders().into_iter().map(|(p, n)| (p.file_name().unwrap().to_string_lossy().into_owned(), n)).collect();
        assert_eq!(names, [("home".into(), 0), ("Work".into(), 0), ("Plans".into(), 1)]);
        std::fs::write(work.join("a.md"), "a").unwrap();
        std::fs::write(work.join("b.png"), "not a note").unwrap();
        assert_eq!(Library::notes_in(&work), [work.join("a.md")]);
    }

    /// A tagged note keeps its tags when it is moved, copied (the copy gets them too), renamed or named from its first line; so
    /// does a picture in its assets folder. Both with the attribute and with the fallback store (forced, as on FAT).
    #[test]
    fn moves_copies_and_renames_keep_tags() {
        for fallback in [false, true] {
            let d = Scratch::new(if fallback { "lib-tags-fallback" } else { "lib-tags" });
            let mut l = lib(&d);
            if fallback {
                l.tags = Tags::fallback_only(d.0.join("tags"));
            }
            let t = l.tags.clone();
            let work = l.new_folder(&l.root, "Work").unwrap();
            let p = l.new_note(None).unwrap();
            std::fs::write(&p, "# Plan\n").unwrap();
            t.set(&p, &["Red".into(), "Trip".into()]).unwrap();
            let named = l.name_from(&p, "# Plan\n", &FREE).unwrap().unwrap().note;
            assert_eq!(t.get(&named).unwrap(), ["Red", "Trip"], "named from its first line");
            std::fs::create_dir(assets_of(&named)).unwrap();
            let pic = assets_of(&named).join("map.png");
            std::fs::write(&pic, "png").unwrap();
            t.set(&pic, &["Green".into()]).unwrap();

            let renamed = l.rename(&named, "Holiday", &FREE).unwrap().note;
            assert_eq!(t.get(&renamed).unwrap(), ["Red", "Trip"], "renamed");
            let moved = relocate(&renamed, &work, Mode::Move, false, &t, &FREE).unwrap().note;
            assert_eq!(t.get(&moved).unwrap(), ["Red", "Trip"], "moved");
            assert_eq!(t.get(&assets_of(&moved).join("map.png")).unwrap(), ["Green"], "its picture too");
            let copy = relocate(&moved, &l.root, Mode::Copy, false, &t, &FREE).unwrap().note;
            assert_eq!(t.get(&copy).unwrap(), ["Red", "Trip"], "the copy");
            assert_eq!(t.get(&assets_of(&copy).join("map.png")).unwrap(), ["Green"]);
            assert_eq!(t.get(&moved).unwrap(), ["Red", "Trip"], "and the original");
            if fallback {
                // the moved note and the copy, each with its picture: nothing left at the paths they had on the way
                assert_eq!(t.fallback_files().len(), 4, "{:?}", t.fallback_files());
            }
        }
    }

    /// A note's drawing (`Name.mtzy`) goes where the note goes: moved into a folder that has one of its name (numbered, the
    /// container renamed with it and naming the new name), copied (the original keeps its own), renamed; a container that
    /// cannot be read goes along untouched; a new note never takes a name whose container is there.
    #[test]
    fn the_drawing_follows_its_note() {
        let d = Scratch::new("lib-mtzy");
        let mut l = lib(&d);
        let work = l.new_folder(&l.root, "Work").unwrap();
        let text = "# Trip\n\nDay one.\n";
        let note = l.root.join("Trip plan.md");
        std::fs::write(&note, text).unwrap();
        mtzy::write(&mtzy::short_of(&note), &note, &mut mtzy::tests::drawn(text, false), text, 1).unwrap();
        std::fs::write(work.join("Trip plan.md"), "another\n").unwrap();
        let moved = relocate(&note, &work, Mode::Move, false, &l.tags, &FREE).unwrap().note;
        assert_eq!(moved, work.join("Trip plan 2.md"));
        assert!(!mtzy::short_of(&note).exists(), "nothing left behind");
        assert_eq!(mtzy::find(&moved), mtzy::Found::Ours(work.join("Trip plan 2.mtzy")));
        assert_eq!(mtzy::manifest(&work.join("Trip plan 2.mtzy")).unwrap().text, "Trip plan 2.md");
        assert_eq!(mtzy::read(&work.join("Trip plan 2.mtzy"), &moved).unwrap().ink.strokes.len(), 1);
        assert!(matches!(mtzy::find(&work.join("Trip plan.md")), mtzy::Found::Missing { .. }), "the other one has none");
        let copy = relocate(&moved, &l.root, Mode::Copy, false, &l.tags, &FREE).unwrap().note;
        assert_eq!(mtzy::find(&copy), mtzy::Found::Ours(l.root.join("Trip plan 2.mtzy")));
        assert_eq!(mtzy::find(&moved), mtzy::Found::Ours(work.join("Trip plan 2.mtzy")), "the original keeps its own");
        let renamed = l.rename(&copy, "Holiday", &FREE).unwrap().note;
        assert_eq!(mtzy::find(&renamed), mtzy::Found::Ours(l.root.join("Holiday.mtzy")));
        assert_eq!(mtzy::manifest(&l.root.join("Holiday.mtzy")).unwrap().text, "Holiday.md");
        assert_eq!(std::fs::read_to_string(&renamed).unwrap(), text, "the text itself untouched");
        // a damaged one goes as it is
        std::fs::write(l.root.join("Holiday.mtzy"), b"damaged").unwrap();
        l.rename(&renamed, "Away", &FREE).unwrap();
        assert_eq!(std::fs::read(l.root.join("Away.mtzy")).unwrap(), b"damaged");
        // a new note's name is never one whose container is there
        std::fs::write(l.root.join("Untitled.mtzy"), b"x").unwrap();
        std::fs::write(l.root.join("Untitled 2.md.mtzy"), b"x").unwrap();
        assert_eq!(l.new_note(None).unwrap(), l.root.join("Untitled 3.md"));
    }

    /// A drawing stays with its note whatever is in its way: beside another drawing of the new name it takes the note's whole name; beside
    /// one that has that too, nothing is renamed; and one that can't be made to name the note is found by the whole name as well.
    #[test]
    fn no_note_is_renamed_without_its_drawing() {
        let d = Scratch::new("lib-mtzy-taken");
        let mut l = lib(&d);
        std::fs::create_dir_all(&l.root).unwrap();
        let (text, at) = ("# Away\n\nDay one.\n", |n: &str| d.0.join("Notes").join(n));
        let put = |name: &str| {
            std::fs::write(at(name), text).unwrap();
            mtzy::write(&mtzy::short_of(&at(name)), &at(name), &mut mtzy::tests::drawn(text, false), text, 1).unwrap();
        };
        put("Away.md");
        // (one whose note is gone, which names the new name, and one that can't be read)
        put("Beach.md");
        std::fs::remove_file(at("Beach.md")).unwrap();
        std::fs::write(at("Coast.mtzy"), b"damaged").unwrap();
        let other = std::fs::read(at("Beach.mtzy")).unwrap();
        l.opened(&at("Away.md"), 1).unwrap();
        for (from, to) in [("Away.md", "Beach"), ("Beach.md", "Coast")] {
            let went = l.rename(&at(from), to, &FREE).unwrap();
            assert_eq!(went, Went { note: at(&format!("{to}.md")), told: vec![] });
            assert_eq!(mtzy::find(&went.note), mtzy::Found::Ours(at(&format!("{to}.md.mtzy"))));
            assert_eq!(l.data.recent[0].path, real(&went.note));
        }
        assert_eq!(std::fs::read(at("Beach.mtzy")).unwrap(), other, "the others are as they were");
        assert_eq!(std::fs::read(at("Coast.mtzy")).unwrap(), b"damaged");

        // both names taken: nothing is renamed
        std::fs::write(at("Dunes.mtzy"), b"damaged").unwrap();
        std::fs::write(at("Dunes.md.mtzy"), b"damaged").unwrap();
        assert_eq!(l.rename(&at("Coast.md"), "Dunes", &FREE).unwrap_err(), "Dunes.md.mtzy already exists. Choose another name.");
        assert!(at("Coast.md").is_file() && at("Coast.md.mtzy").is_file() && !at("Dunes.md").exists());
        assert_eq!(l.data.recent[0].path, real(&at("Coast.md")));

        // the note can't go (its file was deleted meanwhile): its drawing is back
        put("Lost.md");
        std::fs::remove_file(at("Lost.md")).unwrap();
        assert!(l.rename(&at("Lost.md"), "Found", &FREE).unwrap_err().starts_with("Couldn't rename Lost.md: "));
        assert!(at("Lost.mtzy").is_file() && !at("Found.mtzy").exists());

        // a link that leads nowhere has its name, too
        std::os::unix::fs::symlink("nothing", at("Away.md")).unwrap();
        assert_eq!(l.rename(&at("Coast.md"), "Away", &FREE).unwrap_err(), "Away.md already exists. Choose another name.");

        // only its ending changes: the drawing has its name already
        put("Trip.md");
        let trip = l.rename(&at("Trip.md"), "Trip.txt", &FREE).unwrap();
        assert_eq!((trip.told.len(), mtzy::find(&trip.note)), (0, mtzy::Found::Ours(at("Trip.mtzy"))));
        assert_eq!(mtzy::manifest(&at("Trip.mtzy")).unwrap().text, "Trip.txt");

        // its manifest can't be written (a folder is where the new copy would be made)
        std::fs::create_dir(at(&format!(".East.mtzy.notes-{}.tmp", std::process::id()))).unwrap();
        let east = l.rename(&at("Coast.md"), "East", &FREE).unwrap();
        assert_eq!((east.told.len(), mtzy::find(&east.note)), (0, mtzy::Found::Ours(at("East.md.mtzy"))));
    }

    /// Pictures that can't follow a rename: the note has its new name and so have the lists, its links still find the pictures where they
    /// are, and the person is told where. Once nothing is in the way, the note goes back to them and takes them along.
    #[test]
    fn a_rename_whose_pictures_stay_behind_is_a_rename() {
        for by_first_line in [false, true] {
            let d = Scratch::new("lib-assets-stay");
            let mut l = lib(&d);
            let note = l.new_note(None).unwrap();
            let at = |n: &str| d.0.join("Notes").join(n);
            let text = "# Beach\n![map](Untitled.assets/map.png)\n";
            std::fs::write(&note, text).unwrap();
            std::fs::create_dir(at("Untitled.assets")).unwrap();
            std::fs::write(at("Untitled.assets/map.png"), "map").unwrap();
            l.opened(&note, 1).unwrap();
            l.pin(&note, true).unwrap();
            let went = if by_first_line {
                // (a name that is taken is not chosen by itself)
                l.name_from(&note, text, &FREE).unwrap().unwrap()
            } else {
                std::fs::create_dir(at("Beach.assets")).unwrap();
                std::fs::write(at("Beach.assets/other.png"), "other").unwrap();
                l.rename(&note, "Beach", &FREE).unwrap()
            };
            let beach = at("Beach.md");
            assert_eq!(went.note, beach);
            assert!(beach.is_file() && !note.exists() && !l.is_unnamed(&beach));
            for l in [&l, &lib(&d)] {
                assert_eq!((&l.data.recent[0].path, &l.data.pins[0], l.data.unnamed.len()), (&real(&beach), &real(&beach), 0));
            }
            assert_eq!(picture_files(&beach).len(), 1, "the picture is found");
            if by_first_line {
                assert!(went.told.is_empty() && at("Beach.assets/map.png").is_file());
                continue;
            }
            assert_eq!(went.told, ["Its pictures are still in Untitled.assets: Beach.assets already exists"]);
            assert_eq!(std::fs::read_to_string(&beach).unwrap(), text);
            assert_eq!(std::fs::read(at("Beach.assets/other.png")).unwrap(), b"other");

            std::fs::remove_dir_all(at("Beach.assets")).unwrap();
            let back = l.rename(&beach, "Untitled", &FREE).unwrap();
            let again = l.rename(&back.note, "Beach", &FREE).unwrap();
            assert!(back.told.is_empty() && again.told.is_empty());
            assert!(at("Beach.assets/map.png").is_file() && !at("Untitled.assets").exists());
            assert_eq!(picture_files(&beach), [at("Beach.assets/map.png")]);
        }
    }

    /// The lists can't be saved: a note is renamed, named from its first line and made all the same, and it is said.
    #[test]
    fn a_rename_counts_when_the_lists_cant_be_saved() {
        let d = Scratch::new("lib-unsaved");
        let mut l = lib(&d);
        std::fs::create_dir_all(l.dir.join(FILE)).unwrap();
        let note = l.new_note(None).unwrap();
        for (k, new) in ["Plan.md", "Trip.md"].into_iter().enumerate() {
            let old = [&note, &l.root.join("Plan.md")][k].clone();
            let went = if k == 0 { l.name_from(&old, "Plan\n", &FREE).unwrap().unwrap() } else { l.rename(&old, "Trip", &FREE).unwrap() };
            assert_eq!(went.note, l.root.join(new));
            assert!(went.note.is_file() && went.told[0].starts_with("Couldn't save the sidebar's lists: "), "{:?}", went.told);
        }
        assert!(l.data.unnamed.is_empty());
    }

    /// A name that is held is not given, nor one that a link to nothing has: Rename says why, and a move or a first line takes the next
    /// number.
    #[test]
    fn a_held_name_is_not_given() {
        let d = Scratch::new("lib-held");
        let mut l = lib(&d);
        let work = l.new_folder(&l.root, "Work").unwrap();
        let note = l.new_note(None).unwrap();
        let held = [l.root.join("Beach.md"), work.join("Beach 3.md")].map(|p| (real(&p), "is taken."));
        let avoid = Avoid { held: held.to_vec(), unwritten: false };
        assert_eq!(l.rename(&note, "Beach", &avoid).unwrap_err(), "Beach.md is taken.");
        std::os::unix::fs::symlink("nothing", l.root.join("Beach 2.md")).unwrap();
        let named = l.name_from(&note, "Beach\n", &avoid).unwrap().unwrap().note;
        assert_eq!(named, l.root.join("Beach 3.md"));
        assert_eq!(relocate(&named, &work, Mode::Move, false, &l.tags, &avoid).unwrap().note, work.join("Beach 3 2.md"));
    }

    /// Nothing can be written to a note's file: a folder is where its new copy would be made.
    fn full(note: &Path) {
        std::fs::create_dir(note.with_file_name(format!(".{}.notes-{}.tmp", name_of(note), std::process::id()))).unwrap();
    }

    /// A renamed note whose links can't be written has its pictures where the links point, and takes them along once it can.
    #[test]
    fn pictures_stay_where_the_links_find_them() {
        let d = Scratch::new("lib-links-stay");
        let mut l = lib(&d);
        let at = |n: &str| d.0.join("Notes").join(n);
        std::fs::create_dir_all(at("Away.assets")).unwrap();
        std::fs::write(at("Away.assets/map.png"), "map").unwrap();
        std::fs::write(at("Away.md"), "![map](Away.assets/map.png)\n").unwrap();
        full(&at("Beach.md"));
        let went = l.rename(&at("Away.md"), "Beach", &FREE).unwrap();
        let said = "Its pictures are still in Away.assets: the links to them couldn't be changed. Couldn't save Beach.md: ";
        assert!(went.told.len() == 1 && went.told[0].starts_with(said), "{:?}", went.told);
        assert_eq!(picture_files(&went.note), [at("Away.assets/map.png")]);
        let back = l.rename(&went.note, "Away", &FREE).unwrap();
        let coast = l.rename(&back.note, "Coast", &FREE).unwrap();
        assert!(back.told.is_empty() && coast.told.is_empty());
        assert_eq!(picture_files(&coast.note), [at("Coast.assets/map.png")]);
    }

    /// A picture elsewhere that can't be copied is told, its link stays, and no empty folder is left for it.
    #[test]
    fn a_linked_picture_that_cant_be_copied_is_told() {
        let d = Scratch::new("lib-unread");
        let l = lib(&d);
        let (note, picture) = (d.0.join("Trip.md"), d.0.join("map.png"));
        std::fs::write(&note, "![map](map.png)\n").unwrap();
        std::fs::write(&picture, "map").unwrap();
        mode(&picture, 0o000);
        if std::fs::read(&picture).is_ok() {
            eprintln!("everything may be read here; skipped");
            return;
        }
        let went = relocate(&note, &l.root, Mode::Copy, true, &l.tags, &FREE).unwrap();
        assert!(went.told.len() == 1 && went.told[0].starts_with(&format!("Couldn't copy {}: ", picture.display())), "{:?}", went.told);
        assert_eq!(std::fs::read_to_string(&went.note).unwrap(), "![map](map.png)\n");
        assert_eq!(names_in(&l.root), ["Trip.md"]);
    }

    fn mode(p: &Path, mode: u32) {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| name_of(&e.unwrap().path())).collect();
        names.sort();
        names
    }

    /// To another disk a note goes with its drawing and all of its pictures or not at all: whatever goes wrong on the way, everything is
    /// where it was and nothing is left over there. (/dev/shm is another disk than the temporary folder nearly everywhere.)
    #[test]
    fn a_note_goes_to_another_disk_whole_or_not_at_all() {
        let d = Scratch::new("lib-disks");
        let far = Scratch(Path::new("/dev/shm").join(format!("saga-lib-disks-{}", std::process::id())));
        if std::fs::create_dir(&far.0).is_err() || disk_of(&far.0) == disk_of(&d.0) {
            eprintln!("no second disk; skipped");
            return;
        }
        let l = lib(&d);
        let home = d.0.join("home");
        let (text, note) = ("# Trip\n\n![map](Trip.assets/map.png)\n", home.join("Trip.md"));
        std::fs::create_dir_all(assets_of(&note)).unwrap();
        std::fs::write(&note, text).unwrap();
        std::fs::write(assets_of(&note).join("map.png"), "map").unwrap();
        mtzy::write(&mtzy::short_of(&note), &note, &mut mtzy::tests::drawn(text, false), text, 1).unwrap();
        let go = |mode| relocate(&note, &far.0, mode, false, &l.tags, &FREE);
        let stayed = |said: Result<Went, String>, why: &str, there: &[&str]| {
            let said = said.unwrap_err();
            assert!(said.starts_with(why), "{said}");
            assert_eq!(names_in(&home), ["Trip.assets", "Trip.md", "Trip.mtzy"]);
            assert_eq!((std::fs::read_to_string(&note).unwrap().as_str(), picture_files(&note).len()), (text, 1));
            assert_eq!(mtzy::manifest(&mtzy::short_of(&note)).unwrap().text, "Trip.md");
            assert_eq!(names_in(&far.0), there);
        };

        // a picture can't be copied (a link to nothing)
        let gone = assets_of(&note).join("gone.png");
        std::os::unix::fs::symlink("nothing", &gone).unwrap();
        stayed(go(Mode::Move), "Couldn't move Trip.md with its pictures: gone.png: ", &[]);
        stayed(go(Mode::Copy), "Couldn't copy Trip.md with its pictures: gone.png: ", &[]);
        std::fs::remove_file(&gone).unwrap();
        // the original can't be deleted
        mode(&home, 0o555);
        if std::fs::write(home.join("try"), "").is_err() {
            stayed(go(Mode::Move), "Couldn't move Trip.md: ", &[]);
        }
        mode(&home, 0o755);
        let _ = std::fs::remove_file(home.join("try"));
        // under another name, and neither the drawing's manifest nor the links can be changed
        std::fs::write(far.0.join("Trip.md"), "another").unwrap();
        full(&far.0.join("Trip 2.md"));
        full(&far.0.join("Trip 2.mtzy"));
        let there = names_in(&far.0);
        let there: Vec<&str> = there.iter().map(String::as_str).collect();
        stayed(go(Mode::Move), "Couldn't move Trip.md: the links to its pictures couldn't be changed. Couldn't save Trip 2.md: ", &there);

        for dir in &there[..2] {
            std::fs::remove_dir(far.0.join(dir)).unwrap();
        }
        let went = go(Mode::Move).unwrap();
        assert_eq!(went, Went { note: far.0.join("Trip 2.md"), told: vec![] });
        assert_eq!(picture_files(&went.note), [far.0.join("Trip 2.assets/map.png")]);
        assert_eq!(mtzy::manifest(&far.0.join("Trip 2.mtzy")).unwrap().text, "Trip 2.md");
        assert_eq!(names_in(&home), [""; 0]);
    }

    /// The disk a file is on.
    fn disk_of(p: &Path) -> u64 {
        std::os::unix::fs::MetadataExt::dev(&std::fs::metadata(p).unwrap())
    }

    #[test]
    fn picture_addresses_are_found() {
        let text = "![a](one.png) and ![b](<two words.png> \"t\")\n\n<img alt=x src=\"three.png\">\n\n`![no](code.png)`\n";
        let found: Vec<&str> = picture_links(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["one.png", "two words.png", "three.png"]);
    }

    /// A README from outside the Notes folder, copied in: its assets folder comes along, its local pictures are brought into
    /// that folder and the links in the copy rewritten; the original, its text and its pictures are untouched. Then moved inside
    /// the Notes folder to a folder that already has one of that name: numbered, the assets folder renamed with it, the links
    /// following.
    #[test]
    fn the_assets_folder_and_linked_pictures_follow() {
        let d = Scratch::new("lib-assets");
        let l = lib(&d);
        let repo = d.0.join("repo");
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        std::fs::create_dir_all(repo.join("README.assets")).unwrap();
        std::fs::write(repo.join("docs/shot.png"), "png 1").unwrap();
        std::fs::write(repo.join("pic one.png"), "png 2").unwrap();
        std::fs::write(repo.join("README.assets/own.png"), "png 3").unwrap();
        let text = "# Readme\n![shot](docs/shot.png)\n![again](./docs/shot.png)\n\n<img src=\"pic one.png\">\n\n\
                    ![own](README.assets/own.png)\n![web](https://example.org/x.png)\n![gone](missing.png)\n";
        let readme = repo.join("README.md");
        std::fs::write(&readme, text).unwrap();
        assert_eq!(picture_files(&readme).len(), 4);

        let dest = l.root.join("Work");
        let copy = relocate(&readme, &dest, Mode::Copy, true, &l.tags, &FREE).unwrap().note;
        assert_eq!(copy, dest.join("README.md"));
        assert_eq!(std::fs::read_to_string(&readme).unwrap(), text, "the original is untouched");
        assert!(repo.join("docs/shot.png").is_file() && repo.join("README.assets/own.png").is_file());
        let got = std::fs::read_to_string(&copy).unwrap();
        assert_eq!(
            got,
            "# Readme\n![shot](README.assets/shot.png)\n![again](README.assets/shot.png)\n\n<img src=\"README.assets/pic%20one.png\">\n\n\
             ![own](README.assets/own.png)\n![web](https://example.org/x.png)\n![gone](missing.png)\n"
        );
        for (f, body) in [("shot.png", "png 1"), ("pic one.png", "png 2"), ("own.png", "png 3")] {
            assert_eq!(std::fs::read_to_string(dest.join("README.assets").join(f)).unwrap(), body);
        }
        // every picture of the copy is found from where it is
        assert_eq!(picture_files(&copy).len(), 4);

        // inside the Notes folder: a plain move, numbered next to another README; the assets folder follows
        let other = l.root.join("Other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("README.md"), "another").unwrap();
        let moved = relocate(&copy, &other, Mode::Move, false, &l.tags, &FREE).unwrap().note;
        assert_eq!(moved, other.join("README 2.md"));
        assert!(!copy.exists() && !dest.join("README.assets").exists());
        assert!(other.join("README 2.assets/own.png").is_file());
        let got = std::fs::read_to_string(&moved).unwrap();
        assert!(got.contains("![shot](README%202.assets/shot.png)") && got.contains("src=\"README%202.assets/pic%20one.png\""), "{got}");
        assert_eq!(picture_files(&moved).len(), 4);
        assert_eq!(std::fs::read_to_string(other.join("README.md")).unwrap(), "another");
    }
}
