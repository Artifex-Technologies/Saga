//! A note's drawing, kept beside it: `Name.mtzy` for `Name.md` or `Name.txt` (said "mitzee": M = Markdown, T = text,
//! Z = zip, Y = Yggdrasil). The note's own file is never changed by drawing; everything drawn on it (the page's width, font
//! and paper, the ink, the labels, the pictures placed on it, a fingerprint of each paragraph) is in this zip. The whole
//! format is in docs/MTZY.md.
//!
//! Inside, in this order: `mimetype` (stored, uncompressed, first, as ODF and EPUB have it: `application/x-yggdrasil-mtzy`),
//! `manifest.json` (the format's version and the text file it belongs to), `page.json` (ink.rs), `pictures/…` (the
//! pictures placed on the page) and `preview.svg` (the ink alone, dark on light, for viewers that want a glance).
//!
//! **Which note.** `Name.mtzy` belongs to the file its manifest names. When `x.md` and `x.txt` lie side by side, the first
//! drawn on takes `x.mtzy` and the other one's is `x.txt.mtzy` (its whole name), which is always that file's. A note renamed
//! together with its container by another program (the manifest naming a file no longer there) takes it back, unless a
//! second note of the same name is beside it.
//!
//! **Never lost.** A container that cannot be read (damaged, from a newer Notes, too big, or with a name in it that points
//! out of it) never stops its note from opening and is never written over: drawing on that note is refused, with a word why.
//! Reading is capped (`MAX_FILE`, `MAX_ENTRIES`, `MAX_TOTAL`), so a zip bomb is refused before it is unpacked. A write goes
//! to a temporary file in the same folder, flushed to the disk, renamed over the old one, and the folder is flushed too: a
//! crash or a power cut at any moment leaves the old container or the new one, never half of one. keeper.rs does the writing, on a
//! thread of its own.

use crate::cache;
use crate::files;
use crate::ink::{self, Sheet};
use crate::page;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// The file ending.
pub const EXT: &str = "mtzy";
/// The `mimetype` entry, and the type the desktop knows these files by (yggdrasil-mtzy.xml).
pub const MIMETYPE: &str = "application/x-yggdrasil-mtzy";
/// The manifest's `format`.
const FORMAT: &str = "yggdrasil-mtzy";
/// The format's version this Notes writes and reads; a container of a higher version is left alone.
pub const VERSION: u32 = 1;
/// A container larger than this on the disk is not read.
const MAX_FILE: u64 = 256 << 20;
/// At most this many entries.
const MAX_ENTRIES: usize = 2000;
/// At most this much unpacked, all entries together.
const MAX_TOTAL: u64 = 256 << 20;
/// `manifest.json` and `page.json` at most this big unpacked.
const MAX_MANIFEST: u64 = 64 << 10;
const MAX_PAGE: u64 = 32 << 20;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    /// The text file's name (in the same folder).
    pub text: String,
    pub created_by: String,
}

/// Where a note's drawing is.
#[derive(Debug, PartialEq)]
pub enum Found {
    /// None yet: the first drawing makes `create`.
    Missing { create: PathBuf },
    /// Its container, read and its own.
    Ours(PathBuf),
    /// A container that may be its own but cannot be read (`why`); never written over. `shared`: another note of the same name
    /// lies beside it, so whose it is cannot be told.
    Damaged { path: PathBuf, why: String, shared: bool },
}

/// Files that can be drawn on: Markdown and `.txt`.
pub fn drawable(p: &Path) -> bool {
    page::is_markdown(p) || is_plain(p)
}

/// A plain text file (its page's blocks are its paragraphs).
pub fn is_plain(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))
}

/// A container, by its name.
pub fn is_container(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXT))
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `Name.mtzy` beside `note`.
pub fn short_of(note: &Path) -> PathBuf {
    note.with_file_name(format!("{}.{EXT}", stem_of(note)))
}

/// `Name.ext.mtzy` beside `note`.
pub fn full_of(note: &Path) -> PathBuf {
    note.with_file_name(format!("{}.{EXT}", name_of(note)))
}

/// Another note beside `note` with the same name before its ending (`x.txt` beside `x.md`).
fn has_twin(note: &Path) -> bool {
    let (dir, name, stem) = (note.parent().unwrap_or(Path::new(".")), name_of(note), stem_of(note));
    fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        name_of(&p) != name && stem_of(&p) == stem && drawable(&p) && !is_container(&p)
    })
}

/// Where `note`'s drawing is, or is to be made.
pub fn find(note: &Path) -> Found {
    let (full, short) = (full_of(note), short_of(note));
    if full != short && fs::symlink_metadata(&full).is_ok() {
        return match manifest(&full) {
            Ok(_) => Found::Ours(full),
            Err(why) => Found::Damaged { path: full, why, shared: false },
        };
    }
    if fs::symlink_metadata(&short).is_err() {
        return Found::Missing { create: short };
    }
    let dir = note.parent().unwrap_or(Path::new("."));
    match manifest(&short) {
        Ok(m) if m.text == name_of(note) => Found::Ours(short),
        Ok(m) if !dir.join(&m.text).exists() && !has_twin(note) => Found::Ours(short),
        Ok(_) => Found::Missing { create: full },
        Err(why) => Found::Damaged { path: short, why, shared: has_twin(note) },
    }
}

/// The note a container belongs to: the one whose whole name it has (`Name.md.mtzy`, as in `find`), else the file its manifest names,
/// else (a container that cannot be read, or its note renamed) the note its own name points to, a Markdown one before a text one.
pub fn note_of(container: &Path) -> Result<PathBuf, String> {
    let dir = container.parent().unwrap_or(Path::new("."));
    let inner = Path::new(container.file_stem().unwrap_or_default());
    if inner.extension().is_some() && drawable(inner) && dir.join(inner).is_file() {
        return Ok(dir.join(inner));
    }
    if let Ok(m) = manifest(container) {
        let p = dir.join(&m.text);
        if p.is_file() {
            return Ok(p);
        }
    }
    let stem = name_of(inner);
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && stem_of(p) == stem && drawable(p) && !is_container(p))
        .collect();
    found.sort_by_key(|p| (!page::is_markdown(p), p.clone()));
    found.into_iter().next().ok_or_else(|| format!("Couldn't find the note for {}", name_of(container)))
}

// ---------------------------------------------------------------- reading

/// An entry's name as this format allows it: a plain relative path of plain names, never `..`, never absolute.
fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains(['\\', '\0', ':'])
        && name.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The container opened and checked: not too big, not too many entries, nothing unpacking past the cap, every name safe,
/// and `mimetype` first, stored and right.
fn open(path: &Path) -> Result<ZipArchive<fs::File>, String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("it isn't a file".into());
    }
    if meta.len() > MAX_FILE {
        return Err(format!("it's too big ({} MB)", meta.len() >> 20));
    }
    let f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = ZipArchive::new(f).map_err(|e| format!("it isn't a complete zip file ({e})"))?;
    if z.len() > MAX_ENTRIES {
        return Err(format!("it has too many files in it ({})", z.len()));
    }
    let mut total = 0u64;
    for i in 0..z.len() {
        let e = z.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = std::str::from_utf8(e.name_raw()).map_err(|_| "a name in it isn't UTF-8".to_string())?;
        if !safe_entry(name) {
            return Err(format!("a name in it points outside it ({name})"));
        }
        if e.encrypted() {
            return Err("it's encrypted".into());
        }
        total = total.saturating_add(e.size());
        if total > MAX_TOTAL {
            return Err("it's too big when unpacked".into());
        }
    }
    {
        let mut first = z.by_index(0).map_err(|e| e.to_string())?;
        if first.name_raw() != b"mimetype" || first.compression() != CompressionMethod::Stored {
            return Err("it isn't a .mtzy file (no mimetype first)".into());
        }
        let mut m = String::new();
        first.by_ref().take(256).read_to_string(&mut m).map_err(|e| e.to_string())?;
        if m != MIMETYPE {
            return Err("it isn't a .mtzy file (another mimetype)".into());
        }
    }
    Ok(z)
}

/// Entry `name` unpacked, at most `cap` bytes (and never more than it says it holds). None when it is not there.
fn entry(z: &mut ZipArchive<fs::File>, name: &str, cap: u64) -> Result<Option<Vec<u8>>, String> {
    let mut f = match z.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let limit = f.size().min(cap);
    if f.size() > cap {
        return Err(format!("{name} is too big"));
    }
    let mut out = Vec::with_capacity(limit as usize);
    f.by_ref().take(limit + 1).read_to_end(&mut out).map_err(|e| format!("{name}: {e}"))?;
    if out.len() as u64 != f.size() {
        return Err(format!("{name} isn't the size it says"));
    }
    Ok(Some(out))
}

fn read_manifest(z: &mut ZipArchive<fs::File>) -> Result<Manifest, String> {
    let bytes = entry(z, "manifest.json", MAX_MANIFEST)?.ok_or("it has no manifest")?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(|e| format!("its manifest can't be read ({e})"))?;
    if m.format != FORMAT || m.version == 0 {
        return Err("it isn't a .mtzy file (another format)".into());
    }
    if m.version > VERSION {
        return Err(format!("it was made with a newer version of Notes (format {})", m.version));
    }
    if !ink::safe_name(&m.text) {
        return Err("its manifest names no file".into());
    }
    Ok(m)
}

/// A container's manifest, the container checked on the way.
pub fn manifest(path: &Path) -> Result<Manifest, String> {
    read_manifest(&mut open(path)?)
}

/// The page kept in `path` for the text file `note`, with the bytes of the pictures on it.
pub fn read(path: &Path, note: &Path) -> Result<Sheet, String> {
    let mut z = open(path)?;
    read_manifest(&mut z)?;
    let json = entry(&mut z, "page.json", MAX_PAGE)?.ok_or("it has no page")?;
    let json = String::from_utf8(json).map_err(|_| "its page isn't UTF-8".to_string())?;
    let mut sheet = Sheet::from_json(&json, is_plain(note)).ok_or("its page can't be read")?;
    let names: Vec<String> = sheet.ink.pictures.iter().map(|p| p.file.clone()).collect();
    for name in names {
        if sheet.files.contains_key(&name) {
            continue;
        }
        // a picture the page names but the zip lacks shows as missing; the rest of the page is kept
        if let Some(bytes) = entry(&mut z, &format!("pictures/{name}"), MAX_TOTAL)? {
            sheet.files.insert(name, bytes.into());
        }
    }
    Ok(sheet)
}

// ---------------------------------------------------------------- writing

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(method).unix_permissions(0o644)
}

fn new_manifest(note: &Path) -> Manifest {
    Manifest { format: FORMAT.into(), version: VERSION, text: name_of(note), created_by: format!("Saga {}", env!("CARGO_PKG_VERSION")) }
}

/// The container's bytes: `sheet` (laid against `text`, of `generation`) for the text file `note`.
pub fn pack(note: &Path, sheet: &mut Sheet, text: &str, generation: u64) -> Result<Vec<u8>, String> {
    let page = sheet.page_json(text, generation);
    let fail = |e: zip::result::ZipError| e.to_string();
    let io = |e: std::io::Error| e.to_string();
    let mut z = ZipWriter::new(Cursor::new(Vec::new()));
    z.start_file("mimetype", options(CompressionMethod::Stored)).map_err(fail)?;
    z.write_all(MIMETYPE.as_bytes()).map_err(io)?;
    z.start_file("manifest.json", options(CompressionMethod::Deflated)).map_err(fail)?;
    z.write_all(&serde_json::to_vec_pretty(&new_manifest(note)).map_err(|e| e.to_string())?).map_err(io)?;
    z.start_file("page.json", options(CompressionMethod::Deflated)).map_err(fail)?;
    z.write_all(page.as_bytes()).map_err(io)?;
    let mut written = std::collections::HashSet::new();
    for p in &sheet.ink.pictures {
        let Some(bytes) = sheet.files.get(&p.file) else { continue };
        if !written.insert(p.file.clone()) {
            continue;
        }
        // pictures are mostly packed already; an SVG is text and packs well
        let svg = p.file.to_ascii_lowercase().ends_with(".svg");
        let method = if svg { CompressionMethod::Deflated } else { CompressionMethod::Stored };
        z.start_file(format!("pictures/{}", p.file), options(method)).map_err(fail)?;
        z.write_all(bytes).map_err(io)?;
    }
    if let Some(svg) = preview(sheet) {
        z.start_file("preview.svg", options(CompressionMethod::Deflated)).map_err(fail)?;
        z.write_all(svg.as_bytes()).map_err(io)?;
    }
    Ok(z.finish().map_err(fail)?.into_inner())
}

/// The ink alone as an SVG picture, dark on light (as other viewers mostly show it), without the text or the pictures.
fn preview(sheet: &Sheet) -> Option<String> {
    let text_colour = yggdrasil_ui::theme::palette_for(false, None).text;
    let strokes: Vec<(&ink::Stroke, f32)> = sheet.ink.strokes.iter().map(|s| (&**s, sheet.origin(s.anchor))).collect();
    let labels: Vec<(&ink::Label, f32)> = sheet.ink.labels.iter().map(|l| (l, sheet.origin(l.anchor))).collect();
    ink::svg(&strokes, &labels, text_colour)
}

/// `bytes` written to `path` so that a crash at any moment leaves the old file or the new one: a temporary file in the same
/// folder, flushed to the disk, renamed over the old one, and the folder flushed. It keeps the old container's permissions
/// and extended attributes; a new one takes the note's permissions (a private note's drawing is private too), but beside a
/// read-only note it can be written: the drawing is not the note.
fn put(path: &Path, note: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = name_of(path);
    let mode_of = |p: &Path| fs::metadata(p).map(|m| m.permissions().mode() & 0o666);
    let mode = mode_of(path).or_else(|_| mode_of(note).map(|m| m | 0o200)).unwrap_or(0o644);
    let tmp = cache::stage(dir, &format!(".{name}.notes-{}.tmp", std::process::id()), bytes, mode).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = yggdrasil_tags::xattr::carry(path, &tmp);
    }
    cache::publish(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// `sheet` kept in `path` for the text file `note`.
pub fn write(path: &Path, note: &Path, sheet: &mut Sheet, text: &str, generation: u64) -> Result<(), String> {
    let bytes = pack(note, sheet, text, generation)?;
    put(path, note, &bytes)
}

/// Why a page was not written.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// Its container cannot be read (`unreadable`): it is left as it is, and the note is not drawn on.
    Damaged(String),
    /// This time it did not go (why).
    Failed(String),
}

/// What a person is told of a container that cannot be read.
pub fn unreadable(container: &Path, why: &str) -> String {
    format!("The drawing in {} can't be read: {why}. You can't draw on this note, and the file won't be changed.", name_of(container))
}

/// The page of `note` in its container beside it: made at the first drawing, written again as it is drawn, and removed once
/// nothing is left on the page. One that cannot be read, or is marked read-only, is never written over.
pub fn keep(note: &Path, sheet: &mut Sheet, text: &str, generation: u64) -> Result<(), Refused> {
    let kept = match find(note) {
        Found::Damaged { path, why, .. } => return Err(Refused::Damaged(unreadable(&path, &why))),
        Found::Ours(c) if files::read_only(&c) => Err(format!("{} is read-only", name_of(&c))),
        Found::Ours(c) if sheet.is_empty() => fs::remove_file(&c).map_err(|e| e.to_string()),
        Found::Missing { .. } if sheet.is_empty() => Ok(()),
        Found::Ours(c) | Found::Missing { create: c } => write(&c, note, sheet, text, generation),
    };
    kept.map_err(Refused::Failed)
}

/// The container at `path` made to name `note` (after the note was moved or renamed with it): its manifest written again,
/// every other entry copied as it is.
pub fn retarget(path: &Path, note: &Path) -> Result<(), String> {
    let mut z = open(path)?;
    read_manifest(&mut z)?;
    let fail = |e: zip::result::ZipError| e.to_string();
    let mut w = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..z.len() {
        let f = z.by_index_raw(i).map_err(fail)?;
        if f.name_raw() == b"manifest.json" {
            drop(f);
            w.start_file("manifest.json", options(CompressionMethod::Deflated)).map_err(fail)?;
            w.write_all(&serde_json::to_vec_pretty(&new_manifest(note)).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        } else {
            w.raw_copy_file(f).map_err(fail)?;
        }
    }
    let bytes = w.finish().map_err(fail)?.into_inner();
    put(path, note, &bytes)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::cache::tests::Scratch;
    use crate::ink::{Colour, Kind, Label, Picture, Place, Stroke};
    use eframe::egui::{pos2, vec2};
    use std::sync::Arc;

    /// A page for `text` with a stroke on its second block, a label and a picture.
    pub fn drawn(text: &str, plain: bool) -> Sheet {
        let mut s = Sheet::new("Atkinson Hyperlegible", 15.5, ink::block_hashes(text, plain), 1, plain);
        s.set_tops(&[0.0, 40.0, 80.0]);
        let pts = vec![pos2(1.0, 2.0), pos2(30.0, 4.25), pos2(60.0, 1.0)];
        s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, 2.5, pts, false, Some(1))));
        s.ink.labels.push(Label { anchor: Some(0), at: pos2(5.0, 6.0), text: "North".into(), colour: Colour::Text, size: 16.0 });
        let name = s.add_file("photo", "png", b"\x89PNG not really".to_vec());
        s.ink.pictures.push(Picture { file: name, anchor: Some(1), at: pos2(0.0, 0.0), size: vec2(40.0, 20.0), place: Place::Inline });
        s
    }

    /// A zip of `entries` (name, bytes, stored), as another program might make one.
    fn zip_of(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes, stored) in entries {
            let m = if *stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
            z.start_file(*name, options(m)).unwrap();
            z.write_all(bytes).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn a_container_round_trips() {
        let d = Scratch::new("mtzy-round");
        let note = d.0.join("Trip plan.md");
        let text = "# Trip\n\nDay one.\n\nDay two.\n";
        fs::write(&note, text).unwrap();
        let mut s = drawn(text, false);
        let path = short_of(&note);
        assert_eq!(path, d.0.join("Trip plan.mtzy"));
        write(&path, &note, &mut s, text, 1).unwrap();
        // the layout: mimetype first and stored, then the rest
        let mut z = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let names: Vec<String> = (0..z.len()).map(|i| String::from_utf8(z.by_index(i).unwrap().name_raw().to_vec()).unwrap()).collect();
        assert_eq!(names, ["mimetype", "manifest.json", "page.json", "pictures/photo.png", "preview.svg"]);
        assert_eq!(z.by_index(0).unwrap().compression(), CompressionMethod::Stored);
        // the mimetype readable at a fixed place, as file(1) looks for it: after the 30-byte header and the 8-byte name
        let raw = fs::read(&path).unwrap();
        assert_eq!(&raw[38..38 + MIMETYPE.len()], MIMETYPE.as_bytes());
        let m = manifest(&path).unwrap();
        assert_eq!((m.format.as_str(), m.version, m.text.as_str()), ("yggdrasil-mtzy", 1, "Trip plan.md"));
        let back = read(&path, &note).unwrap();
        assert_eq!(back, s);
        assert_eq!(&*back.files["photo.png"], b"\x89PNG not really");
        assert_eq!(find(&note), Found::Ours(path.clone()));
        assert_eq!(note_of(&path).unwrap(), note);
        let mut z = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let mut svg = String::new();
        z.by_name("preview.svg").unwrap().read_to_string(&mut svg).unwrap();
        assert!(svg.starts_with("<svg") && svg.contains("<path") && svg.contains(">North<"), "{svg}");
    }

    #[test]
    fn permissions_are_kept_and_a_new_one_takes_the_notes() {
        let d = Scratch::new("mtzy-mode");
        let note = d.0.join("secret.txt");
        fs::write(&note, "a\n").unwrap();
        fs::set_permissions(&note, fs::Permissions::from_mode(0o600)).unwrap();
        let path = short_of(&note);
        write(&path, &note, &mut drawn("a\n", true), "a\n", 1).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        write(&path, &note, &mut drawn("a\n", true), "a\n", 2).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
        // no temporary file left behind
        let left: Vec<_> = fs::read_dir(&d.0).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }

    #[test]
    fn twins_of_one_name_each_get_their_own() {
        let d = Scratch::new("mtzy-twins");
        let (md, txt) = (d.0.join("x.md"), d.0.join("x.txt"));
        fs::write(&md, "# X\n").unwrap();
        fs::write(&txt, "x\n").unwrap();
        assert_eq!(find(&txt), Found::Missing { create: d.0.join("x.mtzy") });
        write(&d.0.join("x.mtzy"), &txt, &mut drawn("x\n", true), "x\n", 1).unwrap();
        assert_eq!(find(&txt), Found::Ours(d.0.join("x.mtzy")));
        assert_eq!(find(&md), Found::Missing { create: d.0.join("x.md.mtzy") }, "x.mtzy names x.txt");
        write(&d.0.join("x.md.mtzy"), &md, &mut drawn("# X\n", false), "# X\n", 1).unwrap();
        assert_eq!(find(&md), Found::Ours(d.0.join("x.md.mtzy")));
        assert_eq!(note_of(&d.0.join("x.mtzy")).unwrap(), txt);
        assert_eq!(note_of(&d.0.join("x.md.mtzy")).unwrap(), md);
        // Minos copied a note beside itself: its drawing has the copy's whole name, and still names the first one
        let (copy, its) = (d.0.join("x (2).md"), d.0.join("x (2).md.mtzy"));
        fs::copy(&md, &copy).unwrap();
        fs::copy(d.0.join("x.md.mtzy"), &its).unwrap();
        assert_eq!(manifest(&its).unwrap().text, "x.md");
        assert_eq!(find(&copy), Found::Ours(its.clone()));
        assert_eq!(read(&its, &copy).unwrap().ink.strokes.len(), 1);
        assert_eq!(note_of(&its).unwrap(), copy, "opened by itself it opens the copy");
        // a note renamed with its container elsewhere takes it back
        let e = d.0.join("solo");
        fs::create_dir(&e).unwrap();
        let (old, new) = (e.join("old.md"), e.join("new.md"));
        fs::write(&old, "# A\n").unwrap();
        write(&short_of(&old), &old, &mut drawn("# A\n", false), "# A\n", 1).unwrap();
        fs::rename(&old, &new).unwrap();
        fs::rename(short_of(&old), short_of(&new)).unwrap();
        assert_eq!(find(&new), Found::Ours(short_of(&new)));
        retarget(&short_of(&new), &new).unwrap();
        assert_eq!(manifest(&short_of(&new)).unwrap().text, "new.md");
        assert_eq!(read(&short_of(&new), &new).unwrap().ink.strokes.len(), 1, "everything else as it was");
    }

    /// The desktop knows the type: the shared-mime-info file names it with its glob and its place under zip, and opening one
    /// goes to Notes.
    #[test]
    fn the_type_is_registered() {
        let xml = include_str!("../yggdrasil-mtzy.xml");
        for want in [format!("type=\"{MIMETYPE}\""), "pattern=\"*.mtzy\"".into(), "sub-class-of type=\"application/zip\"".into()] {
            assert!(xml.contains(&want), "{want}");
        }
        let desktop = include_str!("../yggdrasil-notes.desktop");
        assert!(desktop.lines().any(|l| l.starts_with("MimeType=") && l.split(['=', ';']).any(|t| t == MIMETYPE)));
    }

    /// A damaged, newer, bomb-like or path-escaping container is refused, its bytes untouched, and found as damaged.
    #[test]
    fn bad_containers_are_refused() {
        let d = Scratch::new("mtzy-bad");
        let note = d.0.join("n.md");
        fs::write(&note, "# N\n").unwrap();
        let good = pack(&note, &mut drawn("# N\n", false), "# N\n", 1).unwrap();
        let manifest_v = |v: u32| format!("{{\"format\":\"yggdrasil-mtzy\",\"version\":{v},\"text\":\"n.md\",\"created_by\":\"x\"}}");
        let m1 = manifest_v(1);
        let page = b"{\"w\":860,\"font\":\"F\",\"size\":15,\"tops\":[],\"h\":[]}";
        // a page that unpacks past its cap (33 MB of zeros, 33 kB packed)
        let zeros = vec![0u8; (MAX_PAGE + 1) as usize];
        let bad: Vec<(&str, Vec<u8>)> = vec![
            ("cut short", good[..good.len() / 2].to_vec()),
            ("not a zip", b"hello".to_vec()),
            ("no mimetype", zip_of(&[("manifest.json", m1.as_bytes(), false), ("page.json", page, false)])),
            ("compressed mimetype", zip_of(&[("mimetype", MIMETYPE.as_bytes(), false), ("manifest.json", m1.as_bytes(), false)])),
            (
                "newer",
                zip_of(&[
                    ("mimetype", MIMETYPE.as_bytes(), true),
                    ("manifest.json", manifest_v(2).as_bytes(), false),
                    ("page.json", page, false),
                ]),
            ),
            (
                "escaping",
                zip_of(&[("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m1.as_bytes(), false), ("../evil", b"x", false)]),
            ),
            (
                "absolute",
                zip_of(&[("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m1.as_bytes(), false), ("/etc/evil", b"x", false)]),
            ),
            (
                "bomb",
                zip_of(&[("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m1.as_bytes(), false), ("page.json", &zeros, false)]),
            ),
            (
                "broken page",
                zip_of(&[("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m1.as_bytes(), false), ("page.json", b"{", false)]),
            ),
        ];
        for (why, bytes) in bad {
            let path = short_of(&note);
            fs::write(&path, &bytes).unwrap();
            assert!(read(&path, &note).is_err(), "{why} was read");
            if !matches!(why, "broken page" | "bomb") {
                assert!(matches!(find(&note), Found::Damaged { shared: false, .. }), "{why}");
            }
            assert_eq!(fs::read(&path).unwrap(), bytes, "{why}: untouched");
        }
        // only one that is newer is said to be
        for (v, newer) in [(0, false), (2, true)] {
            let m = manifest_v(v);
            fs::write(short_of(&note), zip_of(&[("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m.as_bytes(), false)])).unwrap();
            assert_eq!(manifest(&short_of(&note)).unwrap_err().contains("newer"), newer, "{v}");
        }
        // too many entries
        let many: Vec<String> = (0..=MAX_ENTRIES).map(|i| format!("pictures/{i}.png")).collect();
        let mut entries: Vec<(&str, &[u8], bool)> = vec![("mimetype", MIMETYPE.as_bytes(), true), ("manifest.json", m1.as_bytes(), false)];
        entries.extend(many.iter().map(|n| (n.as_str(), &b""[..], true)));
        fs::write(short_of(&note), zip_of(&entries)).unwrap();
        assert!(manifest(&short_of(&note)).unwrap_err().contains("too many"));
        assert!(safe_entry("pictures/a b.png") && !safe_entry("a/../b") && !safe_entry("a\\b") && !safe_entry("C:x"));
    }
}
