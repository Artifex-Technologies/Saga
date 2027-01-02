//! The files a tab is opened from and saved to, and the desktop's file chooser for picking them.

use crate::cache::{self, Stamp};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Larger files are not opened: a page that size is not a note, and the editor lays out the whole text at each change.
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

pub struct Read {
    pub text: String,
    pub crlf: bool,
    pub bom: bool,
    pub stamp: Option<Stamp>,
}

/// A text file: UTF-8 without NUL bytes. CR LF line ends and a byte order mark are taken off (and put back by `write`).
pub fn read(path: &Path) -> Result<Read, String> {
    let name = path.display();
    let meta = fs::metadata(path).map_err(|e| format!("Couldn't open {name}: {e}"))?;
    if meta.is_dir() {
        return Err(format!("Couldn't open {name}: it's a folder"));
    }
    if meta.len() > MAX_BYTES {
        return Err(format!("Couldn't open {name}: it's over {} MB", MAX_BYTES >> 20));
    }
    let stamp = Stamp::of(path);
    let bytes = fs::read(path).map_err(|e| format!("Couldn't open {name}: {e}"))?;
    let text = match String::from_utf8(bytes) {
        Ok(t) if !t.contains('\0') => t,
        _ => return Err(format!("Couldn't open {name}: it isn't plain text (UTF-8)")),
    };
    let (bom, text) = match text.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest.to_string()),
        None => (false, text),
    };
    let crlf = text.contains("\r\n");
    let text = if crlf { text.replace("\r\n", "\n") } else { text };
    Ok(Read { text, crlf, bom, stamp })
}

/// Whether this account may not write to the file: marked read-only, somebody else's, or on a disk that cannot be written.
/// Saving puts a new copy in the file's place, which only the folder has to allow, so it has to be asked for first.
pub fn read_only(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else { return false };
    let Ok(p) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    // SAFETY: `p` ends in NUL and outlives the call
    meta.permissions().readonly() || unsafe { libc::access(p.as_ptr(), libc::W_OK) } != 0
}

/// A tab saved to its file: as `write`, but a read-only file stays as it is and the reason is given.
pub fn save(path: &Path, text: &str, crlf: bool, bom: bool) -> Result<Option<Stamp>, String> {
    if read_only(path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return Err(format!("Couldn't save {name}: it's read-only. Press Ctrl+Shift+S to save your text to another file."));
    }
    write(path, text, crlf, bom)
}

/// Saves by writing a new copy beside the file (flushed to the disk) and renaming it over the file, so a crash never leaves
/// half a file; the file keeps its permissions and its extended attributes (its tags, `user.xdg.tags`, among them: the copy is
/// given them before the rename). Where the folder cannot take a new file, or the copy cannot take the attributes, the file
/// itself is written (which keeps them). On a disk without attributes the tags are in the shared fallback store, by the file's
/// path, which a save does not change.
pub fn write(path: &Path, text: &str, crlf: bool, bom: bool) -> Result<Option<Stamp>, String> {
    let mut out = String::with_capacity(text.len() + 3);
    if bom {
        out.push('\u{feff}');
    }
    if crlf {
        out.push_str(&text.replace('\n', "\r\n"));
    } else {
        out.push_str(text);
    }
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().unwrap_or(Path::new("/"));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mode = fs::metadata(&target).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o644);
    let failed = |e: std::io::Error| format!("Couldn't save {name}: {e}");
    match cache::stage(dir, &format!(".{name}.notes-{}.tmp", std::process::id()), out.as_bytes(), mode) {
        Ok(tmp) => {
            if target.exists() && yggdrasil_tags::xattr::carry(&target, &tmp).is_err() {
                let _ = fs::remove_file(&tmp);
                fs::write(&target, out).map_err(failed)?;
                return Ok(Stamp::of(&target));
            }
            cache::publish(&tmp, &target).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                failed(e)
            })?
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => fs::write(&target, out).map_err(failed)?,
        Err(e) => return Err(failed(e)),
    }
    Ok(Stamp::of(&target))
}

/// The name offered when an untitled tab is saved: its title, without what a file name cannot hold.
pub fn suggested_name(title: &str) -> String {
    let base: String = title.trim_end_matches('…').chars().filter(|c| !c.is_control() && *c != '/').collect();
    let base = base.trim().trim_start_matches('.');
    format!("{}.txt", if base.is_empty() { "Untitled" } else { base })
}

/// The kinds of pictures a page takes, by the ending of their names.
const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];

pub fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| PICTURES.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// What the file chooser is asked for.
#[derive(Clone, Copy, PartialEq)]
pub enum Choose<'a> {
    /// Notes to open.
    Open,
    /// Pictures for a page.
    Pictures,
    /// Where to save: the name offered, and the folder it begins in.
    Save(&'a str, Option<&'a Path>),
}

/// A choice in the chooser's list of file types, as the portal takes it: its name, and its patterns (0) and MIME types (1).
type Filter = (&'static str, Vec<(u32, String)>);

impl Choose<'_> {
    /// The chooser opens with the first.
    fn filters(self) -> Vec<Filter> {
        let globs = |ends: &[&str]| ends.iter().map(|e| (0, format!("*.{e}"))).collect::<Vec<_>>();
        let first = match self {
            // (no types: image/jpeg is *.jfif as well, which a page doesn't take; but a chooser may tell *.png from *.PNG)
            Choose::Pictures => {
                let capitals = PICTURES.map(str::to_uppercase);
                ("Pictures", [globs(&PICTURES), globs(&capitals.each_ref().map(String::as_str))].concat())
            }
            _ => {
                let types = ["text/plain", "text/markdown"].map(|t| (1, t.to_string()));
                ("Text and Markdown", [globs(&["txt", "md", "markdown"]), types.to_vec()].concat())
            }
        };
        vec![first, ("All files", vec![(0, "*".into())])]
    }
}

/// The desktop's file chooser (the FileChooser portal; in Yggdrasil it is Minos), as the Event Viewer asks it:
/// `OpenFile` for files to open, or `SaveFile` for where to save. The files chosen; none when it was cancelled.
pub fn choose(what: Choose) -> Result<Vec<PathBuf>, String> {
    use std::collections::HashMap;
    use zbus::zvariant::{OwnedValue, Value};
    let failed = |e: zbus::Error| format!("Couldn't use the file chooser: {e}");
    let conn = zbus::blocking::Connection::session().map_err(failed)?;
    let token = format!("yggdrasil_notes_{}", std::process::id());
    let sender = conn.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    let request = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let proxy =
        zbus::blocking::Proxy::new(&conn, "org.freedesktop.portal.Desktop", request, "org.freedesktop.portal.Request").map_err(failed)?;
    let mut answers = proxy.receive_signal("Response").map_err(failed)?;
    let mut opts: HashMap<&str, Value> = HashMap::new();
    opts.insert("handle_token", Value::from(token.as_str()));
    opts.insert("filters", Value::from(what.filters()));
    let (method, title) = match what {
        Choose::Save(name, folder) => {
            opts.insert("current_name", Value::from(name));
            if let Some(f) = folder {
                // a byte string ending in NUL, as the portal takes a folder
                opts.insert("current_folder", Value::from([f.as_os_str().as_bytes(), b"\0"].concat()));
            }
            ("SaveFile", "Save as")
        }
        Choose::Open | Choose::Pictures => {
            opts.insert("multiple", Value::from(true));
            ("OpenFile", if what == Choose::Open { "Open" } else { "Add pictures" })
        }
    };
    conn.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.FileChooser"),
        method,
        &("", title, opts),
    )
    .map_err(failed)?;
    let Some(msg) = answers.next() else { return Ok(vec![]) };
    let (code, results): (u32, HashMap<String, OwnedValue>) = msg.body().deserialize().map_err(failed)?;
    if code != 0 {
        return Ok(vec![]);
    }
    let uris: Vec<String> = results.get("uris").and_then(|v| Vec::<String>::try_from(v.clone()).ok()).unwrap_or_default();
    Ok(yggdrasil_ui::dnd::parse_uri_list(&uris.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::Scratch;

    #[test]
    fn line_ends_and_the_byte_order_mark_come_back_on_save() {
        let d = Scratch::new("files");
        let p = d.0.join("win.txt");
        fs::write(&p, "\u{feff}one\r\ntwo\r\n").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
        let r = read(&p).unwrap();
        assert_eq!((r.text.as_str(), r.crlf, r.bom), ("one\ntwo\n", true, true));
        let stamp = write(&p, "one\ntwo\nthree\n", r.crlf, r.bom).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "\u{feff}one\r\ntwo\r\nthree\r\n");
        assert_eq!(stamp, Stamp::of(&p));
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(fs::read_dir(&d.0).unwrap().count() == 1, "no temporary file is left");
    }

    /// A file marked read-only is not replaced by a save, though its folder would allow it; a moved note's links are still
    /// rewritten in it (`write`), and it stays read-only.
    #[test]
    fn a_read_only_file_is_not_saved_over() {
        let d = Scratch::new("files-read-only");
        let p = d.0.join("plan.md");
        fs::write(&p, "kept\n").unwrap();
        assert!(!read_only(&p) && !read_only(&d.0.join("none.md")));
        fs::set_permissions(&p, fs::Permissions::from_mode(0o444)).unwrap();
        let e = save(&p, "other\n", false, false).unwrap_err();
        assert!(e.starts_with("Couldn't save plan.md: it's read-only."), "{e}");
        assert_eq!(fs::read_to_string(&p).unwrap(), "kept\n");
        assert_eq!(fs::read_dir(&d.0).unwrap().count(), 1, "no temporary file is left");
        write(&p, "links rewritten\n", false, false).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "links rewritten\n");
        assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o444);
        // and one that may be written, or is not there yet, is saved
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        save(&p, "mine\n", false, false).unwrap();
        save(&d.0.join("new.md"), "new\n", false, false).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine\n");
    }

    /// A tagged note saved (a new copy renamed over it) keeps its tags, and any other `user.` attribute it had.
    #[test]
    fn a_tagged_note_keeps_its_tags_after_a_save() {
        let d = Scratch::new("files-tags");
        let p = d.0.join("plan.md");
        fs::write(&p, "# Plan\n").unwrap();
        let tags = yggdrasil_tags::Tags::at(d.0.join("tags"));
        if tags.set(&p, &["Red".to_string(), "Work".to_string()]).unwrap() != yggdrasil_tags::Where::Attribute {
            eprintln!("no user extended attributes in {}; skipped", d.0.display());
            return;
        }
        yggdrasil_tags::xattr::set(&p, "user.other", b"kept").unwrap();
        write(&p, "# Plan\nmore\n", false, false).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "# Plan\nmore\n");
        assert_eq!(yggdrasil_tags::xattr::get(&p, yggdrasil_tags::ATTR).unwrap().unwrap(), b"Red,Work");
        assert_eq!(yggdrasil_tags::xattr::get(&p, "user.other").unwrap().unwrap(), b"kept");
        assert_eq!(tags.get(&p).unwrap(), ["Red", "Work"]);
        // a new file saved for the first time has nothing to carry
        let q = d.0.join("new.md");
        write(&q, "x", false, false).unwrap();
        assert!(tags.get(&q).unwrap().is_empty());
    }

    /// On a disk without attributes (forced) the tags are kept by path in the fallback store, and a save keeps the path.
    #[test]
    fn a_save_keeps_tags_in_the_fallback_store() {
        let d = Scratch::new("files-fallback");
        let p = d.0.join("plan.md");
        fs::write(&p, "# Plan\n").unwrap();
        let tags = yggdrasil_tags::Tags::fallback_only(d.0.join("tags"));
        tags.set(&p, &["Blue".to_string()]).unwrap();
        write(&p, "# Plan\nmore\n", false, false).unwrap();
        assert_eq!(tags.get(&p).unwrap(), ["Blue"]);
    }

    #[test]
    fn binary_files_and_folders_are_not_opened() {
        let d = Scratch::new("binary");
        let p = d.0.join("x.bin");
        fs::write(&p, [0x66, 0x00, 0x67]).unwrap();
        assert!(read(&p).err().unwrap().contains("isn't plain text"));
        fs::write(&p, [0xff, 0xfe, 0x41]).unwrap();
        assert!(read(&p).err().unwrap().contains("isn't plain text"));
        assert!(read(&d.0).err().unwrap().contains("it's a folder"));
    }

    /// "Picture…" opens the chooser with the pictures shown, in every kind a page takes; everything else with the notes.
    #[test]
    fn the_chooser_shows_what_is_looked_for() {
        let names = |c: Choose| c.filters().into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(names(Choose::Pictures), ["Pictures", "All files"]);
        assert_eq!(names(Choose::Open), ["Text and Markdown", "All files"]);
        assert_eq!(names(Choose::Save("x.txt", None)), ["Text and Markdown", "All files"]);
        // (and nothing that a page doesn't take)
        let shown = Choose::Pictures.filters().remove(0).1;
        assert!(shown.iter().all(|(kind, p)| *kind == 0 && is_picture(Path::new(&p.replace('*', "x")))), "{shown:?}");
        assert!(PICTURES.iter().all(|e| [e.to_string(), e.to_uppercase()].iter().all(|e| shown.contains(&(0, format!("*.{e}"))))));
        assert!(is_picture(Path::new("PHOTO.JPG")) && !is_picture(Path::new("notes.md")) && !is_picture(Path::new("png")));
        let signature = zbus::zvariant::Value::from(Choose::Pictures.filters()).value_signature().to_string();
        assert_eq!(signature, "a(sa(us))", "as the portal takes them");
    }

    #[test]
    fn an_untitled_tab_is_offered_under_its_title() {
        assert_eq!(suggested_name("Shopping list"), "Shopping list.txt");
        assert_eq!(suggested_name("a/b: notes…"), "ab: notes.txt");
        assert_eq!(suggested_name("..."), "Untitled.txt");
        assert_eq!(suggested_name("Untitled"), "Untitled.txt");
    }
}
