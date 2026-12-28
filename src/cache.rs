//! The tabs kept on disk, in `~/.local/state/yggdrasil/notes` (XDG_STATE_HOME respected; never a temporary folder): a file per
//! tab with its text (`tab-ID.txt`) and a small index (`index.json`: the tabs' order, the one in front, each tab's cursor and
//! selection, scroll, title, file and whether it has unsaved edits). The folder is its owner's alone (0700), and so is every
//! file in it (0600).
//!
//! Every write is atomic: the bytes go to a temporary file in the same folder, which is flushed to the disk, renamed over the
//! old file, and the folder is flushed too, so a crash at any moment leaves the old file or the new one, never a mix. A `Job`
//! writes the tabs' texts first, then the index, then removes closed tabs' files: the index never names a file that is not
//! there, and a crash loses at most the change that was being written.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const INDEX: &str = "index.json";
const VERSION: u32 = 1;

/// When a file was last changed and how long it was, to tell whether another program changed it since.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub secs: i64,
    pub nanos: i64,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Stamp> {
        let m = fs::metadata(path).ok()?;
        Some(Stamp { secs: m.mtime(), nanos: m.mtime_nsec(), len: m.size() })
    }
}

/// One tab in the index.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    /// The file the tab was opened from or saved to.
    pub path: Option<PathBuf>,
    /// Edits not saved to that file (an untitled tab: edits at all).
    pub dirty: bool,
    /// The cursor and the other end of the selection, in characters from the start.
    pub cursor: [usize; 2],
    pub scroll: [f32; 2],
    /// The file as it was when it was last read or saved.
    pub stamp: Option<Stamp>,
    /// The file's lines end in CR LF, and it starts with a byte order mark: both are kept when it is saved.
    pub crlf: bool,
    pub bom: bool,
    /// A Markdown tab shown formatted (true) or as its source (false); none: by the file's name (`page::is_markdown`).
    pub formatted: Option<bool>,
    /// The tab is in the right-hand group of a window split in two (`Index::split`).
    pub right: bool,
    /// A Markdown tab shown as both views: its text on the left, the formatted page on the right.
    pub both: bool,
}

/// A window split into two tab groups side by side (tabs with `Entry::right` on the right).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Split {
    /// The left group's share of the width (the divider's place).
    pub ratio: f32,
    /// The tab shown in the group not in front, by its id (indexes move as tabs open and close).
    pub other: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Index {
    pub version: u32,
    pub tabs: Vec<Entry>,
    pub active: usize,
    pub next_id: u64,
    pub font_size: f32,
    pub wrap: bool,
    pub mono: bool,
    /// Two tab groups side by side; none (and in every index older than the split): one group.
    pub split: Option<Split>,
}

impl Default for Index {
    fn default() -> Index {
        Index {
            version: VERSION,
            tabs: vec![],
            active: 0,
            next_id: 1,
            font_size: crate::session::DEFAULT_FONT_SIZE,
            wrap: true,
            mono: false,
            split: None,
        }
    }
}

/// One write of the cache, done in this order: the tabs' texts that changed, the index, then the files of tabs closed for good.
pub struct Job {
    pub texts: Vec<(u64, String)>,
    pub index: Index,
    pub remove: Vec<u64>,
}

/// What `Store::load` found: the index and each tab's text by its id.
pub struct Loaded {
    pub index: Index,
    pub texts: HashMap<u64, String>,
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir }
    }

    pub fn default_dir() -> PathBuf {
        yggdrasil_conf::dirs::state().join("notes")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Makes the folder, for its owner only.
    pub fn prepare(&self) -> io::Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
        fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))
    }

    fn tab_file(id: u64) -> String {
        format!("tab-{id}.txt")
    }

    pub fn apply(&self, job: &Job) -> io::Result<()> {
        for (id, text) in &job.texts {
            write_atomic(&self.dir, &Self::tab_file(*id), text.as_bytes())?;
        }
        write_atomic(&self.dir, INDEX, &serde_json::to_vec_pretty(&job.index).map_err(io::Error::other)?)?;
        for id in &job.remove {
            match fs::remove_file(self.dir.join(Self::tab_file(*id))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        if !job.remove.is_empty() {
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    /// The tabs as last written. Temporary files a crash left are removed (the files they were to replace are whole), and so are
    /// the files of tabs the index no longer names (closed ones). Without a readable index nothing is removed: every tab's text
    /// found comes back as an untitled tab.
    pub fn load(&self) -> Loaded {
        let mut files: HashMap<u64, PathBuf> = HashMap::new();
        for e in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.starts_with('.') && name.ends_with(".tmp") {
                let _ = fs::remove_file(e.path());
            } else if let Some(id) = name.strip_prefix("tab-").and_then(|r| r.strip_suffix(".txt")).and_then(|n| n.parse().ok()) {
                files.insert(id, e.path());
            }
        }
        let read = |p: &PathBuf| fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
        let mut texts = HashMap::new();
        let index = match fs::read(self.dir.join(INDEX)).ok().and_then(|b| serde_json::from_slice::<Index>(&b).ok()) {
            Some(mut index) => {
                for e in &index.tabs {
                    if let Some(t) = files.get(&e.id).and_then(read) {
                        texts.insert(e.id, t);
                    }
                }
                // a tab with neither its text here nor a file to read it from has nothing left to show
                index.tabs.retain(|e| texts.contains_key(&e.id) || e.path.is_some());
                for (id, p) in &files {
                    if !index.tabs.iter().any(|e| e.id == *id) {
                        let _ = fs::remove_file(p);
                    }
                }
                index
            }
            None => {
                let mut ids: Vec<u64> = files.keys().copied().collect();
                ids.sort_unstable();
                let mut index = Index::default();
                for id in ids {
                    if let Some(t) = read(&files[&id]) {
                        texts.insert(id, t);
                        index.tabs.push(Entry { id, dirty: true, ..Entry::default() });
                    }
                }
                index
            }
        };
        let next = index.tabs.iter().map(|e| e.id + 1).max().unwrap_or(1);
        Loaded {
            index: Index { next_id: index.next_id.max(next), active: index.active.min(index.tabs.len().saturating_sub(1)), ..index },
            texts,
        }
    }
}

/// `bytes` into `dir`/`name` so that a crash leaves the old file or the new one: `stage`, then `publish`.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = stage(dir, &format!(".{name}.tmp"), bytes, 0o600)?;
    publish(&tmp, &dir.join(name)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// The first half of an atomic write: the bytes in the temporary file `dir`/`tmp_name` (made with `mode`), flushed to the disk.
pub fn stage(dir: &Path, tmp_name: &str, bytes: &[u8], mode: u32) -> io::Result<PathBuf> {
    let tmp = dir.join(tmp_name);
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&tmp)?;
    let whole = f.set_permissions(fs::Permissions::from_mode(mode)).and_then(|()| f.write_all(bytes)).and_then(|()| f.sync_all());
    if let Err(e) = whole {
        // (half a file would only keep a full disk full)
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(tmp)
}

/// The second half: the temporary file renamed over `dest`, then its folder flushed so the rename itself is on the disk.
pub fn publish(tmp: &Path, dest: &Path) -> io::Result<()> {
    fs::rename(tmp, dest)?;
    sync_dir(dest.parent().unwrap_or(Path::new(".")))
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A folder of the test's own (removed when dropped); never the real cache.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Scratch {
            let d = std::env::temp_dir().join(format!("ygg-notes-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }
        pub fn store(&self) -> Store {
            let s = Store::new(self.0.join("notes"));
            s.prepare().unwrap();
            s
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn index_with(ids: &[u64]) -> Index {
        Index {
            tabs: ids.iter().map(|&id| Entry { id, title: format!("tab {id}"), dirty: true, ..Entry::default() }).collect(),
            next_id: ids.iter().max().map_or(1, |m| m + 1),
            ..Index::default()
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_index_round_trips() {
        let d = Scratch::new("roundtrip");
        let s = d.store();
        let index = Index {
            tabs: vec![
                Entry {
                    id: 3,
                    title: "todo.txt".into(),
                    path: Some("/home/example/todo.txt".into()),
                    dirty: true,
                    cursor: [12, 4],
                    scroll: [0.0, 120.5],
                    stamp: Some(Stamp { secs: 1_796_000_000, nanos: 5, len: 42 }),
                    crlf: true,
                    bom: false,
                    formatted: Some(false),
                    right: false,
                    both: true,
                },
                Entry { id: 7, title: "Shopping".into(), cursor: [2, 2], right: true, ..Entry::default() },
            ],
            active: 1,
            next_id: 9,
            font_size: 18.0,
            wrap: false,
            mono: true,
            split: Some(Split { ratio: 0.4, other: 3 }),
            ..Index::default()
        };
        s.apply(&Job { texts: vec![(3, "a".into()), (7, "Shopping\neggs".into())], index: index.clone(), remove: vec![] }).unwrap();
        let back = s.load();
        assert_eq!(back.index, index);
        assert_eq!(back.texts[&7], "Shopping\neggs");
    }

    #[test]
    fn the_folder_and_its_files_are_the_owners_alone() {
        let d = Scratch::new("modes");
        let s = d.store();
        s.apply(&Job { texts: vec![(1, "secret".into())], index: index_with(&[1]), remove: vec![] }).unwrap();
        assert_eq!(mode(s.dir()), 0o700);
        assert_eq!(mode(&s.dir().join("tab-1.txt")), 0o600);
        assert_eq!(mode(&s.dir().join(INDEX)), 0o600);
    }

    #[test]
    fn a_crash_between_the_temporary_file_and_the_rename_keeps_the_old_state() {
        let d = Scratch::new("crash");
        let s = d.store();
        s.apply(&Job { texts: vec![(1, "old text".into())], index: index_with(&[1]), remove: vec![] }).unwrap();
        // the next write gets as far as its temporary files, flushed, and stops before the renames (a crash or a power cut)
        stage(s.dir(), ".tab-1.txt.tmp", b"new text, never published", 0o600).unwrap();
        let newer = serde_json::to_vec(&index_with(&[1, 2])).unwrap();
        stage(s.dir(), ".index.json.tmp", &newer, 0o600).unwrap();
        let back = s.load();
        assert_eq!(back.texts[&1], "old text");
        assert_eq!(back.index, index_with(&[1]));
        // and the half-done files are cleared away
        let left: Vec<_> = fs::read_dir(s.dir()).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        assert!(left.iter().all(|n| !n.ends_with(".tmp")), "{left:?}");
        // a write that completes replaces the old state whole
        s.apply(&Job { texts: vec![(1, "new".into())], index: index_with(&[1]), remove: vec![] }).unwrap();
        assert_eq!(s.load().texts[&1], "new");
    }

    #[test]
    fn closed_tabs_files_go_and_without_an_index_nothing_is_lost() {
        let d = Scratch::new("orphans");
        let s = d.store();
        s.apply(&Job { texts: vec![(1, "one".into()), (2, "two".into())], index: index_with(&[1, 2]), remove: vec![] }).unwrap();
        // tab 2 closed: the index without it is written, and a crash comes before its file is removed
        s.apply(&Job { texts: vec![], index: index_with(&[1]), remove: vec![] }).unwrap();
        let back = s.load();
        assert_eq!(back.index.tabs.len(), 1);
        assert!(!s.dir().join("tab-2.txt").exists());
        // the index lost: every text found comes back as an untitled tab
        s.apply(&Job { texts: vec![(5, "five".into())], index: index_with(&[1, 5]), remove: vec![] }).unwrap();
        fs::remove_file(s.dir().join(INDEX)).unwrap();
        let back = s.load();
        assert_eq!(back.index.tabs.iter().map(|e| e.id).collect::<Vec<_>>(), [1, 5]);
        assert_eq!(back.texts[&5], "five");
        assert_eq!(back.index.next_id, 6);
    }
}
