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
            if !assets_of(&p).exists() && !mtzy::short_of(&p).exists() {
                match fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                    Ok(_) => break p,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e),
                }
            }
            n += 1;
        };
        self.data.unnamed.push(real(&path));
        self.save()?;
        Ok(path)
    }

    /// Still to be named from its first line.
    pub fn is_unnamed(&self, path: &Path) -> bool {
        let p = real(path);
        self.data.unnamed.contains(&p)
    }

    /// A note made from the sidebar named after the first line of `text`, once: the file (and its assets folder) renamed, and
    /// never again by itself. The new path, or none when it keeps its name (no first line yet, or not one to be named).
    pub fn name_from(&mut self, path: &Path, text: &str) -> Result<Option<PathBuf>, String> {
        if !self.is_unnamed(path) {
            return Ok(None);
        }
        let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) else { return Ok(None) };
        let base = note_name(line);
        let dir = path.parent().unwrap_or(Path::new("/"));
        let new = if stem_of(path) == base { path.to_path_buf() } else { unique(dir, &base, &ext_of(path), Some(path)) };
        let unnamed = real(path);
        if new != path {
            rename_with_assets(path, &new, &self.tags)?;
            self.renamed(path, &new);
        }
        let named = real(&new);
        self.data.unnamed.retain(|u| *u != unnamed && *u != named);
        self.save().map_err(|e| format!("Couldn't save the sidebar's lists: {e}"))?;
        Ok((new != path).then_some(new))
    }

    /// Right-click > Rename: `path` named `name` (its ending kept when `name` has none); its assets folder follows and the
    /// links to it are rewritten. Never over another file.
    pub fn rename(&mut self, path: &Path, name: &str) -> Result<PathBuf, String> {
        let name = clean_name(name);
        if name.is_empty() {
            return Err("Enter a name for the note".into());
        }
        let ext = ext_of(path);
        let file = if Path::new(&name).extension().is_some() || ext.is_empty() { name.clone() } else { format!("{name}.{ext}") };
        let new = path.parent().unwrap_or(Path::new("/")).join(&file);
        if new == path {
            return Ok(new);
        }
        // a different case of the same name is the same file on some disks: only a real other file is refused
        if new.exists() && !same_file(&new, path) {
            return Err(format!("{file} already exists. Choose another name."));
        }
        let unnamed = real(path);
        rename_with_assets(path, &new, &self.tags)?;
        self.data.unnamed.retain(|u| *u != unnamed);
        self.renamed(path, &new);
        self.save().map_err(|e| format!("Couldn't save the sidebar's lists: {e}"))?;
        Ok(new)
    }

    /// A file moved or renamed: Recent, Pinned and the list of notes to be named follow it.
    pub fn renamed(&mut self, old: &Path, new: &Path) {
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
        let _ = self.save();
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

/// `dir`/`stem.ext`, or `stem 2.ext` and so on: a name that neither a file, an assets folder nor a drawing (`stem.mtzy`) has
/// (`but`: the file being renamed, whose own name is free).
fn unique(dir: &Path, stem: &str, ext: &str, but: Option<&Path>) -> PathBuf {
    let mut n = 1;
    loop {
        let p = dir.join(numbered(stem, n, ext));
        if Some(p.as_path()) == but || (!p.exists() && !assets_of(&p).exists() && !mtzy::short_of(&p).exists()) {
            return p;
        }
        n += 1;
    }
}

/// The folder beside a note that holds the pictures its text links to: `Name.assets` for `Name.md`.
pub fn assets_of(note: &Path) -> PathBuf {
    note.with_file_name(format!("{}.assets", stem_of(note)))
}

/// A rename, or across disks a copy and then the original removed. Tags follow either way: a rename keeps the attribute, a
/// copy is given the original's tags, and entries in the fallback store move with the file. The file is moved by then, so a
/// fallback store that cannot be written does not undo it.
fn move_path(from: &Path, to: &Path, tags: &Tags) -> io::Result<()> {
    match fs::rename(from, to) {
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_path(from, to, tags)?;
            if from.is_dir() {
                fs::remove_dir_all(from)?;
            } else {
                fs::remove_file(from)?;
            }
        }
        r => r?,
    }
    let _ = tags.moved(from, to);
    Ok(())
}

/// A file or folder copied, with the tags of each file and folder in it.
fn copy_path(from: &Path, to: &Path, tags: &Tags) -> io::Result<()> {
    if from.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_path(&e.path(), &to.join(e.file_name()), tags)?;
        }
    } else {
        fs::copy(from, to)?;
    }
    tags.copy(from, to)
}

/// A note renamed in its folder, its assets folder and its drawing with it, and the note's links into that folder rewritten.
fn rename_with_assets(from: &Path, to: &Path, tags: &Tags) -> Result<(), String> {
    let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // (the note itself has its new name by then)
    let partly = |e: io::Error| format!("Couldn't rename all of {name}: {e}");
    let links = pictures_of(from);
    let drawing = drawing_of(from);
    move_path(from, to, tags).map_err(|e| format!("Couldn't rename {name}: {e}"))?;
    let assets = assets_of(from);
    if assets.is_dir() {
        move_path(&assets, &assets_of(to), tags).map_err(partly)?;
    }
    carry_drawing(drawing, to, Mode::Move, tags).map_err(partly)?;
    rewrite(to, from, &links, false)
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

/// A note's container (`drawing_of`, taken before the note moved) moved or copied beside the note now at `to`, renamed with
/// it (`Name.mtzy`) and its manifest naming the note's new name; a container that cannot be read goes as it is.
fn carry_drawing(drawing: Option<(PathBuf, bool)>, to: &Path, mode: Mode, tags: &Tags) -> io::Result<()> {
    let Some((from, readable)) = drawing else { return Ok(()) };
    let dest = match mtzy::find(to) {
        mtzy::Found::Missing { create } => create,
        _ => {
            let why = "its drawing was left behind because there's already another one with that name";
            return Err(io::Error::other(why));
        }
    };
    match mode {
        Mode::Move => move_path(&from, &dest, tags)?,
        Mode::Copy => copy_path(&from, &dest, tags)?,
    }
    if readable {
        mtzy::retarget(&dest, to).map_err(io::Error::other)?;
    }
    Ok(())
}

/// Moves or copies the note `src` into the folder `dest` (made if it is not there): the new path. The name stays, numbered when
/// the folder already has one like it; its `<name>.assets` folder comes along; links into it are rewritten when the name
/// changed; and a local picture the note links to that would not be found from the new place (for a file from outside the
/// Notes folder, `outside`: every local picture) is copied into the assets folder and its link rewritten. On a copy the original
/// and its pictures are not touched; on a move only the note and its assets folder move (pictures elsewhere are copied, as
/// other files may show them too). The note's tags (and those of its assets) come along.
pub fn relocate(src: &Path, dest: &Path, mode: Mode, outside: bool, tags: &Tags) -> Result<PathBuf, String> {
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !src.is_file() {
        return Err(format!("Couldn't find {name}"));
    }
    if mode == Mode::Move && src.parent().map(real) == Some(real(dest)) {
        return Ok(src.to_path_buf());
    }
    fs::create_dir_all(dest).map_err(|e| format!("Couldn't create {}: {e}", dest.display()))?;
    let target = unique(dest, &stem_of(src), &ext_of(src), None);
    let links = pictures_of(src);
    let verb = if mode == Mode::Move { "move" } else { "copy" };
    let failed = |e: io::Error| format!("Couldn't {verb} {name}: {e}");
    // (the note itself is there by then)
    let partly = |e: io::Error| format!("Couldn't {verb} all of {name}: {e}");
    let assets = assets_of(src);
    let drawing = drawing_of(src);
    match mode {
        Mode::Move => {
            move_path(src, &target, tags).map_err(failed)?;
            if assets.is_dir() {
                move_path(&assets, &assets_of(&target), tags).map_err(partly)?;
            }
        }
        Mode::Copy => {
            copy_path(src, &target, tags).map_err(failed)?;
            if assets.is_dir() {
                copy_path(&assets, &assets_of(&target), tags).map_err(partly)?;
            }
        }
    }
    carry_drawing(drawing, &target, mode, tags).map_err(partly)?;
    rewrite(&target, src, &links, outside)?;
    Ok(target)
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
/// `relocate`), the pictures copied into the note's assets folder, and the note written only if a link changed.
fn rewrite(note: &Path, src: &Path, read: &Option<(files::Read, Vec<Link>)>, outside: bool) -> Result<(), String> {
    let Some((r, links)) = read else { return Ok(()) };
    let (old_assets, new_assets) = (tidy(&assets_of(src)), assets_of(note));
    let new_dir = note.parent();
    let mut text = r.text.clone();
    let mut copied: Vec<(PathBuf, String)> = vec![];
    // from the end, so the places of the links before stay right
    for l in links.iter().rev() {
        let Some(file) = &l.file else { continue };
        let file = tidy(file);
        let from_here = local_target(new_dir, &l.raw).map(|p| tidy(&p));
        let new_link = if let Ok(rest) = file.strip_prefix(&old_assets) {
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
                None => {
                    fs::create_dir_all(&new_assets).map_err(|e| format!("Couldn't create {}: {e}", new_assets.display()))?;
                    let (stem, ext) = (stem_of(&file), ext_of(&file));
                    let to = unique_plain(&new_assets, &stem, &ext);
                    fs::copy(&file, &to).map_err(|e| format!("Couldn't copy {}: {e}", file.display()))?;
                    let n = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    copied.push((file.clone(), n.clone()));
                    n
                }
            };
            relative_link(&new_assets, Path::new(&name))
        };
        text.replace_range(l.at.clone(), &new_link);
    }
    if text != r.text {
        files::write(note, &text, r.crlf, r.bom)?;
    }
    Ok(())
}

/// `dir`/`stem.ext`, or `stem 2.ext` and so on, the first that is not there.
fn unique_plain(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    (1..).map(|n| dir.join(numbered(stem, n, ext))).find(|p| !p.exists()).unwrap_or_else(|| dir.join(stem))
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
        assert_eq!(l.name_from(&p, "").unwrap(), None, "no first line yet: it keeps its name");
        let named = l.name_from(&p, "# Shopping list\nmilk\n").unwrap().unwrap();
        assert_eq!(named, l.root.join("Shopping list.md"));
        assert!(!p.exists() && named.is_file());
        assert_eq!(l.name_from(&named, "Something else\n").unwrap(), None, "named once only");
        // a second one with the same first line is numbered
        let q = l.new_note(None).unwrap();
        assert_eq!(l.name_from(&q, "Shopping list\n").unwrap().unwrap(), l.root.join("Shopping list 2.md"));
        // a user's rename is never over another file
        assert!(l.rename(&named, "Shopping list 2").is_err());
        assert_eq!(l.rename(&named, "Groceries").unwrap(), l.root.join("Groceries.md"));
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
            let named = l.name_from(&p, "# Plan\n").unwrap().unwrap();
            assert_eq!(t.get(&named).unwrap(), ["Red", "Trip"], "named from its first line");
            std::fs::create_dir(assets_of(&named)).unwrap();
            let pic = assets_of(&named).join("map.png");
            std::fs::write(&pic, "png").unwrap();
            t.set(&pic, &["Green".into()]).unwrap();

            let renamed = l.rename(&named, "Holiday").unwrap();
            assert_eq!(t.get(&renamed).unwrap(), ["Red", "Trip"], "renamed");
            let moved = relocate(&renamed, &work, Mode::Move, false, &t).unwrap();
            assert_eq!(t.get(&moved).unwrap(), ["Red", "Trip"], "moved");
            assert_eq!(t.get(&assets_of(&moved).join("map.png")).unwrap(), ["Green"], "its picture too");
            let copy = relocate(&moved, &l.root, Mode::Copy, false, &t).unwrap();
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
        let moved = relocate(&note, &work, Mode::Move, false, &l.tags).unwrap();
        assert_eq!(moved, work.join("Trip plan 2.md"));
        assert!(!mtzy::short_of(&note).exists(), "nothing left behind");
        assert_eq!(mtzy::find(&moved), mtzy::Found::Ours(work.join("Trip plan 2.mtzy")));
        assert_eq!(mtzy::manifest(&work.join("Trip plan 2.mtzy")).unwrap().text, "Trip plan 2.md");
        assert_eq!(mtzy::read(&work.join("Trip plan 2.mtzy"), &moved).unwrap().ink.strokes.len(), 1);
        assert!(matches!(mtzy::find(&work.join("Trip plan.md")), mtzy::Found::Missing { .. }), "the other one has none");
        let copy = relocate(&moved, &l.root, Mode::Copy, false, &l.tags).unwrap();
        assert_eq!(mtzy::find(&copy), mtzy::Found::Ours(l.root.join("Trip plan 2.mtzy")));
        assert_eq!(mtzy::find(&moved), mtzy::Found::Ours(work.join("Trip plan 2.mtzy")), "the original keeps its own");
        let renamed = l.rename(&copy, "Holiday").unwrap();
        assert_eq!(mtzy::find(&renamed), mtzy::Found::Ours(l.root.join("Holiday.mtzy")));
        assert_eq!(mtzy::manifest(&l.root.join("Holiday.mtzy")).unwrap().text, "Holiday.md");
        assert_eq!(std::fs::read_to_string(&renamed).unwrap(), text, "the text itself untouched");
        // a damaged one goes as it is
        std::fs::write(l.root.join("Holiday.mtzy"), b"damaged").unwrap();
        let back = l.rename(&renamed, "Away").unwrap();
        assert_eq!(std::fs::read(l.root.join("Away.mtzy")).unwrap(), b"damaged");
        // a new note's name is never one whose container is there
        std::fs::write(l.root.join("Untitled.mtzy"), b"x").unwrap();
        assert_eq!(l.new_note(None).unwrap(), l.root.join("Untitled 2.md"));
        // the note has its new name, only its drawing could not follow
        std::fs::write(l.root.join("Beach.mtzy"), b"x").unwrap();
        let e = l.rename(&back, "Beach").unwrap_err();
        assert!(e.starts_with("Couldn't rename all of Away.md: its drawing was left behind"), "{e}");
        assert!(l.root.join("Beach.md").is_file() && l.root.join("Away.mtzy").is_file());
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
        let copy = relocate(&readme, &dest, Mode::Copy, true, &l.tags).unwrap();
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
        let moved = relocate(&copy, &other, Mode::Move, false, &l.tags).unwrap();
        assert_eq!(moved, other.join("README 2.md"));
        assert!(!copy.exists() && !dest.join("README.assets").exists());
        assert!(other.join("README 2.assets/own.png").is_file());
        let got = std::fs::read_to_string(&moved).unwrap();
        assert!(got.contains("![shot](README%202.assets/shot.png)") && got.contains("src=\"README%202.assets/pic%20one.png\""), "{got}");
        assert_eq!(picture_files(&moved).len(), 4);
        assert_eq!(std::fs::read_to_string(other.join("README.md")).unwrap(), "another");
    }
}
