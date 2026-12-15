//! The tabs: their text, file, cursor and scroll, what closing one does, and what the cache (`cache.rs`) is given to write.
//! Nothing here draws (main.rs does), so all of it is tested without a window.

use crate::cache::{Entry, Index, Job, Loaded, Stamp};
use crate::files;
use crate::page;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const DEFAULT_FONT_SIZE: f32 = 15.0;
pub const FONT_MIN: f32 = 8.0;
pub const FONT_MAX: f32 = 48.0;
/// How long a closed tab whose text would be lost can be brought back (the bar's Undo, or Ctrl+Shift+T).
pub const UNDO_FOR: Duration = Duration::from_secs(5);
/// An untitled tab is named after its first line, at most this long.
const TITLE_CHARS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// Another program changed the file while the tab had edits of its own.
    Changed,
    /// The file is no longer there.
    Missing,
}

#[derive(Clone, Debug, Default)]
pub struct Tab {
    pub id: u64,
    pub text: String,
    pub path: Option<PathBuf>,
    /// Edits not saved to the file (an untitled tab: edits at all).
    pub dirty: bool,
    /// The cursor and the other end of the selection, in characters.
    pub cursor: [usize; 2],
    pub scroll: [f32; 2],
    pub stamp: Option<Stamp>,
    pub crlf: bool,
    pub bom: bool,
    pub notice: Option<Notice>,
    /// Counts the text's changes (Find keeps its matches per change).
    pub generation: u64,
    /// The cursor and scroll are still to be given to the editor (after a restore or an Undo).
    pub restore_view: bool,
    /// Shown formatted (Markdown) rather than as its text; Ctrl+E switches.
    pub formatted: bool,
    /// The text changed since it was last given to the cache.
    unwritten: bool,
}

impl Tab {
    /// The file's name, or an untitled tab's first line.
    pub fn title(&self) -> String {
        if let Some(p) = &self.path {
            return p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
        }
        let Some(line) = self.text.lines().map(str::trim).find(|l| !l.is_empty()) else { return "Untitled".into() };
        let mut t: String = line.chars().take(TITLE_CHARS).collect();
        if line.chars().nth(TITLE_CHARS).is_some() {
            t.push('…');
        }
        t
    }

    /// Text that is nowhere else: an untitled tab with text in it, or a file's tab with edits not saved.
    pub fn unsaved(&self) -> bool {
        if self.path.is_some() {
            self.dirty
        } else {
            !self.text.is_empty()
        }
    }

    fn blank(&self) -> bool {
        self.path.is_none() && self.text.is_empty()
    }
}

/// A closed tab that Undo can still bring back to where it was.
pub struct Closed {
    pub tab: Tab,
    pub at: usize,
    pub until: Instant,
}

pub struct Session {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub closed: Option<Closed>,
    pub font_size: f32,
    pub wrap: bool,
    pub mono: bool,
    next_id: u64,
    index_changed: bool,
    /// Closed tabs whose files in the cache go once an index without them is written.
    gone: Vec<u64>,
    /// Counts every change, so the window knows when the last one was.
    rev: u64,
}

impl Session {
    /// The tabs as the cache kept them, each file's tab checked against its file (`check_files`); one empty tab when there
    /// were none.
    pub fn restore(loaded: Loaded) -> Session {
        let Loaded { index, mut texts } = loaded;
        let mut s = Session {
            tabs: vec![],
            active: index.active,
            closed: None,
            font_size: index.font_size.clamp(FONT_MIN, FONT_MAX),
            wrap: index.wrap,
            mono: index.mono,
            next_id: index.next_id,
            index_changed: false,
            gone: vec![],
            rev: 0,
        };
        for e in index.tabs {
            let (text, unwritten) = match texts.remove(&e.id) {
                Some(t) => (t, false),
                // its text lost from the cache: what its file holds
                None => match e.path.as_deref().map(files::read) {
                    Some(Ok(r)) => (r.text, true),
                    _ => continue,
                },
            };
            let formatted = e.formatted.unwrap_or_else(|| e.path.as_deref().is_some_and(page::is_markdown));
            s.tabs.push(Tab {
                id: e.id,
                formatted,
                text,
                path: e.path,
                dirty: e.dirty,
                cursor: e.cursor,
                scroll: e.scroll,
                stamp: e.stamp,
                crlf: e.crlf,
                bom: e.bom,
                restore_view: true,
                unwritten,
                ..Tab::default()
            });
        }
        if s.tabs.is_empty() {
            s.new_tab();
        }
        s.active = s.active.min(s.tabs.len() - 1);
        s.check_files();
        s
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    fn touch(&mut self) {
        self.rev += 1;
        self.index_changed = true;
    }

    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn new_tab(&mut self) {
        let id = self.take_id();
        // written at once, empty, so an empty tab comes back too
        self.tabs.push(Tab { id, unwritten: true, ..Tab::default() });
        self.active = self.tabs.len() - 1;
        self.touch();
    }

    /// `path` in a tab: the tab that already has it comes to the front, else a new tab (in place of an empty untitled one in
    /// front, as Notepad does). A file that is not there yet opens empty and is made when the tab is saved.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        if path.to_str().is_none() {
            return Err(format!("{}: Notes cannot keep a file name that is not UTF-8", path.display()));
        }
        let same = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let want = same(path);
        if let Some(i) = self.tabs.iter().position(|t| t.path.as_deref().is_some_and(|p| same(p) == want)) {
            self.activate(i);
            return Ok(());
        }
        let mut tab = Tab { path: Some(path.to_path_buf()), unwritten: true, formatted: page::is_markdown(path), ..Tab::default() };
        if path.exists() {
            let r = files::read(path)?;
            (tab.text, tab.crlf, tab.bom, tab.stamp) = (r.text, r.crlf, r.bom, r.stamp);
        }
        tab.id = self.take_id();
        if self.tabs[self.active].blank() {
            let old = std::mem::replace(&mut self.tabs[self.active], tab);
            self.gone.push(old.id);
        } else {
            self.tabs.push(tab);
            self.active = self.tabs.len() - 1;
        }
        self.touch();
        Ok(())
    }

    pub fn activate(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.active {
            self.active = i;
            self.touch();
        }
    }

    /// The next tab (or the one before), round the end.
    pub fn cycle(&mut self, forward: bool) {
        let n = self.tabs.len();
        self.activate(if forward { (self.active + 1) % n } else { (self.active + n - 1) % n });
    }

    /// Closes tab `i`. One whose text would be lost (`Tab::unsaved`) can be brought back until `UNDO_FOR` has passed, and its
    /// text stays in the cache until then; any other goes at once. Closing the last tab leaves an empty one.
    pub fn close(&mut self, i: usize, now: Instant) {
        if i >= self.tabs.len() {
            return;
        }
        self.finish_close();
        let tab = self.tabs.remove(i);
        if tab.unsaved() {
            self.closed = Some(Closed { tab, at: i, until: now + UNDO_FOR });
        } else {
            self.gone.push(tab.id);
        }
        if self.tabs.is_empty() {
            self.new_tab();
        } else {
            if self.active > i {
                self.active -= 1;
            }
            self.active = self.active.min(self.tabs.len() - 1);
        }
        self.touch();
    }

    /// The closed tab back where it was, in front; false when there is none to bring back.
    pub fn undo_close(&mut self) -> bool {
        let Some(Closed { mut tab, at, .. }) = self.closed.take() else { return false };
        // the empty tab that took the last one's place goes again
        if self.tabs.len() == 1 && self.tabs[0].blank() {
            let b = self.tabs.remove(0);
            self.gone.push(b.id);
        }
        tab.restore_view = true;
        let at = at.min(self.tabs.len());
        self.tabs.insert(at, tab);
        self.active = at;
        self.touch();
        true
    }

    /// The closed tab is gone for good once its time is up.
    pub fn expire(&mut self, now: Instant) {
        if self.closed.as_ref().is_some_and(|c| now >= c.until) {
            self.finish_close();
        }
    }

    /// The closed tab gone for good now (another tab is closed, or the window).
    pub fn finish_close(&mut self) {
        if let Some(c) = self.closed.take() {
            self.gone.push(c.tab.id);
            self.touch();
        }
    }

    /// Tab `i`'s text was edited.
    pub fn edited(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.dirty = true;
        t.unwritten = true;
        t.generation += 1;
        self.touch();
    }

    pub fn set_text(&mut self, i: usize, text: String) {
        self.tabs[i].text = text;
        self.edited(i);
    }

    /// Where tab `i`'s cursor and scroll are now.
    pub fn view(&mut self, i: usize, cursor: [usize; 2], scroll: [f32; 2]) {
        let t = &mut self.tabs[i];
        let moved = (t.scroll[0] - scroll[0]).abs() > 0.5 || (t.scroll[1] - scroll[1]).abs() > 0.5;
        if t.cursor != cursor || moved {
            t.cursor = cursor;
            t.scroll = scroll;
            self.touch();
        }
    }

    /// Tab `i` was saved to `path`.
    pub fn saved(&mut self, i: usize, path: PathBuf, stamp: Option<Stamp>) {
        let t = &mut self.tabs[i];
        (t.path, t.stamp, t.dirty, t.notice) = (Some(path), stamp, false, None);
        self.touch();
    }

    /// The file `old` was moved or renamed to `new` (from the sidebar): its tab follows it.
    pub fn moved(&mut self, old: &Path, new: &Path) {
        let old = crate::library::real(old);
        let mut changed = false;
        for t in &mut self.tabs {
            if t.path.as_deref().is_some_and(|p| crate::library::real(p) == old) {
                t.path = Some(new.to_path_buf());
                changed = true;
            }
        }
        if changed {
            self.touch();
        }
    }

    pub fn set_font_size(&mut self, size: f32) {
        let size = size.clamp(FONT_MIN, FONT_MAX).round();
        if size != self.font_size {
            self.font_size = size;
            self.touch();
        }
    }

    pub fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        self.touch();
    }

    /// Tab `i` formatted or as its text (Ctrl+E). Back in the text, the editor takes its cursor and scroll again.
    pub fn toggle_formatted(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.formatted = !t.formatted;
        t.restore_view = !t.formatted;
        self.touch();
    }

    pub fn toggle_mono(&mut self) {
        self.mono = !self.mono;
        self.touch();
    }

    /// Each file's tab compared with its file on disk: an untouched tab follows the file; one with edits of its own keeps them
    /// and says the file changed (`Notice::Changed`: keep mine or reload); one whose file is gone keeps its text and says so
    /// (saving writes the file again). Nothing is dropped without a word. At the start, and when the window comes back to the
    /// front.
    pub fn check_files(&mut self) {
        let mut changed = false;
        for t in &mut self.tabs {
            let Some(path) = &t.path else { continue };
            let now = Stamp::of(path);
            if now == t.stamp {
                continue;
            }
            changed = true;
            match now {
                None => (t.notice, t.stamp, t.dirty) = (Some(Notice::Missing), None, true),
                Some(_) if t.dirty => t.notice = Some(Notice::Changed),
                Some(_) => match files::read(path) {
                    Ok(r) => {
                        (t.text, t.crlf, t.bom, t.stamp, t.notice) = (r.text, r.crlf, r.bom, r.stamp, None);
                        t.generation += 1;
                        t.unwritten = true;
                    }
                    Err(_) => t.notice = Some(Notice::Changed),
                },
            }
        }
        if changed {
            self.touch();
        }
    }

    /// Answers a notice by keeping the tab's text (it stays unsaved; saving overwrites the file).
    pub fn keep_mine(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.notice = None;
        t.stamp = t.path.as_deref().and_then(Stamp::of);
        self.touch();
    }

    /// Answers a notice by reading the file again (the tab's edits go).
    pub fn reload(&mut self, i: usize) -> Result<(), String> {
        let Some(path) = self.tabs[i].path.clone() else { return Ok(()) };
        let r = files::read(&path)?;
        let t = &mut self.tabs[i];
        (t.text, t.crlf, t.bom, t.stamp, t.notice, t.dirty) = (r.text, r.crlf, r.bom, r.stamp, None, false);
        t.generation += 1;
        t.unwritten = true;
        self.touch();
        Ok(())
    }

    pub fn needs_write(&self) -> bool {
        self.index_changed || !self.gone.is_empty() || self.tabs.iter().any(|t| t.unwritten)
    }

    /// What the cache must write now; from here on the session counts as written.
    pub fn take_job(&mut self) -> Job {
        let texts = self
            .tabs
            .iter_mut()
            .filter(|t| t.unwritten)
            .map(|t| {
                t.unwritten = false;
                (t.id, t.text.clone())
            })
            .collect();
        self.index_changed = false;
        Job { texts, index: self.index(), remove: std::mem::take(&mut self.gone) }
    }

    /// After a write failed: the next one writes everything again.
    pub fn rewrite_all(&mut self) {
        for t in &mut self.tabs {
            t.unwritten = true;
        }
        self.index_changed = true;
    }

    fn index(&self) -> Index {
        Index {
            tabs: self
                .tabs
                .iter()
                .map(|t| Entry {
                    id: t.id,
                    title: t.title(),
                    path: t.path.clone(),
                    dirty: t.dirty,
                    cursor: t.cursor,
                    scroll: t.scroll,
                    stamp: t.stamp,
                    crlf: t.crlf,
                    bom: t.bom,
                    formatted: Some(t.formatted),
                })
                .collect(),
            active: self.active,
            next_id: self.next_id,
            font_size: self.font_size,
            wrap: self.wrap,
            mono: self.mono,
            ..Index::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::tests::Scratch;
    use crate::cache::Store;

    fn fresh(store: &Store) -> Session {
        Session::restore(store.load())
    }

    fn write(s: &mut Session, store: &Store) {
        store.apply(&s.take_job()).unwrap();
        assert!(!s.needs_write());
    }

    fn type_into(s: &mut Session, text: &str, cursor: [usize; 2]) {
        let i = s.active;
        s.tabs[i].text.push_str(text);
        s.edited(i);
        s.view(i, cursor, [0.0, 40.0 * cursor[0] as f32]);
    }

    /// Three tabs (a saved file with edits of its own, two untitled), the session dropped without a word, as a kill does:
    /// all three come back exactly, text, cursor, selection, scroll, order and the tab in front.
    #[test]
    fn three_tabs_come_back_exactly() {
        let d = Scratch::new("three");
        let store = d.store();
        let file = d.0.join("todo.txt");
        std::fs::write(&file, "milk\n").unwrap();
        let mut s = fresh(&store);
        s.open(&file).unwrap();
        type_into(&mut s, "bread\n", [7, 5]);
        s.new_tab();
        type_into(&mut s, "Call the garage\nabout the brakes", [4, 4]);
        s.new_tab();
        type_into(&mut s, "ünïcödé ☕ line\n\tindented", [9, 2]);
        s.activate(1);
        s.set_font_size(18.0);
        s.toggle_wrap();
        write(&mut s, &store);
        let before: Vec<_> = s.tabs.iter().map(|t| (t.id, t.text.clone(), t.path.clone(), t.dirty, t.cursor, t.scroll)).collect();
        drop(s);

        let back = fresh(&store);
        let after: Vec<_> = back.tabs.iter().map(|t| (t.id, t.text.clone(), t.path.clone(), t.dirty, t.cursor, t.scroll)).collect();
        assert_eq!(after, before);
        assert_eq!(back.active, 1);
        assert_eq!((back.font_size, back.wrap), (18.0, false));
        assert_eq!(back.tabs.iter().map(Tab::title).collect::<Vec<_>>(), ["todo.txt", "Call the garage", "ünïcödé ☕ line"]);
        assert!(back.tabs.iter().all(|t| t.restore_view && t.notice.is_none()));
        // the saved file itself was not touched: its edits are in the cache only
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "milk\n");
        assert!(!back.needs_write());
    }

    /// A Markdown file opens formatted and a text file as its text; Ctrl+E's choice comes back with the tabs.
    #[test]
    fn markdown_opens_formatted_and_the_choice_is_kept() {
        let d = Scratch::new("formatted");
        let store = d.store();
        let (md, txt) = (d.0.join("README.md"), d.0.join("list.txt"));
        std::fs::write(&md, "# Title\n").unwrap();
        std::fs::write(&txt, "# not a heading\n").unwrap();
        let mut s = fresh(&store);
        s.open(&md).unwrap();
        s.open(&txt).unwrap();
        assert_eq!(s.tabs.iter().map(|t| t.formatted).collect::<Vec<_>>(), [true, false]);
        s.toggle_formatted(0);
        assert!(!s.tabs[0].formatted && s.tabs[0].restore_view, "back in the text, the editor takes its cursor again");
        s.toggle_formatted(1);
        write(&mut s, &store);
        let back = fresh(&store);
        assert_eq!(back.tabs.iter().map(|t| t.formatted).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn a_closed_tab_with_text_can_be_brought_back_until_its_time_is_up() {
        let d = Scratch::new("undo");
        let store = d.store();
        let mut s = fresh(&store);
        type_into(&mut s, "keep me", [7, 7]);
        s.new_tab();
        type_into(&mut s, "second", [3, 3]);
        write(&mut s, &store);
        let first = s.tabs[0].id;
        let t0 = Instant::now();

        s.close(0, t0);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.closed.as_ref().unwrap().tab.text, "keep me");
        write(&mut s, &store);
        // the index no longer names it, but its text is still there for Undo
        assert!(store.dir().join(format!("tab-{first}.txt")).exists());
        assert!(s.undo_close());
        assert_eq!((s.tabs[0].text.as_str(), s.active, s.tabs[0].cursor), ("keep me", 0, [7, 7]));

        s.close(0, t0);
        s.expire(t0 + UNDO_FOR / 2);
        assert!(s.closed.is_some());
        s.expire(t0 + UNDO_FOR);
        assert!(s.closed.is_none() && !s.undo_close());
        write(&mut s, &store);
        assert!(!store.dir().join(format!("tab-{first}.txt")).exists());
        assert_eq!(fresh(&store).tabs.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["second"]);
    }

    #[test]
    fn closing_an_empty_or_saved_tab_needs_no_undo_and_the_last_leaves_an_empty_one() {
        let d = Scratch::new("close");
        let store = d.store();
        let file = d.0.join("saved.txt");
        std::fs::write(&file, "on disk").unwrap();
        let mut s = fresh(&store);
        s.open(&file).unwrap();
        assert_eq!(s.tabs.len(), 1, "the empty tab gave its place to the file");
        s.close(0, Instant::now());
        assert!(s.closed.is_none());
        assert_eq!(s.tabs.len(), 1);
        assert!(s.tabs[0].path.is_none() && s.tabs[0].text.is_empty());
        // the last tab, with text: Undo takes the empty one away again
        type_into(&mut s, "x", [1, 1]);
        s.close(0, Instant::now());
        assert!(s.undo_close());
        assert_eq!(s.tabs.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["x"]);
    }

    #[test]
    fn a_file_changed_elsewhere_is_never_dropped_silently() {
        let d = Scratch::new("changed");
        let store = d.store();
        let (edited, clean, gone) = (d.0.join("edited.txt"), d.0.join("clean.txt"), d.0.join("gone.txt"));
        for f in [&edited, &clean, &gone] {
            std::fs::write(f, "first\n").unwrap();
        }
        let mut s = fresh(&store);
        for f in [&edited, &clean, &gone] {
            s.open(f).unwrap();
        }
        s.activate(0);
        type_into(&mut s, "mine\n", [0, 0]);
        write(&mut s, &store);
        drop(s);
        // another program writes two of the files (a size change: the test need not wait for a new modification time)
        // and deletes the third
        std::fs::write(&edited, "theirs, longer\n").unwrap();
        std::fs::write(&clean, "theirs, longer\n").unwrap();
        std::fs::remove_file(&gone).unwrap();

        let mut s = fresh(&store);
        assert_eq!((s.tabs[0].text.as_str(), s.tabs[0].notice), ("first\nmine\n", Some(Notice::Changed)));
        assert_eq!((s.tabs[1].text.as_str(), s.tabs[1].notice, s.tabs[1].dirty), ("theirs, longer\n", None, false));
        assert_eq!((s.tabs[2].text.as_str(), s.tabs[2].notice, s.tabs[2].unsaved()), ("first\n", Some(Notice::Missing), true));
        // keep mine: no question again until the file changes again; reload: the file's text
        s.keep_mine(0);
        s.check_files();
        assert_eq!(s.tabs[0].notice, None);
        assert!(s.tabs[0].dirty);
        s.reload(0).unwrap();
        assert_eq!((s.tabs[0].text.as_str(), s.tabs[0].dirty), ("theirs, longer\n", false));
    }

    #[test]
    fn an_open_file_comes_to_the_front_instead_of_twice() {
        let d = Scratch::new("twice");
        let store = d.store();
        let file = d.0.join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let mut s = fresh(&store);
        s.open(&file).unwrap();
        s.new_tab();
        s.open(&d.0.join(".").join("a.txt")).unwrap();
        assert_eq!((s.tabs.len(), s.active), (2, 0));
        // a file that is not there yet opens empty (in place of the empty tab in front), to be made by Save
        s.activate(1);
        s.open(&d.0.join("new.txt")).unwrap();
        assert_eq!((s.tabs.len(), s.tabs[1].title().as_str(), s.tabs[1].text.as_str()), (2, "new.txt", ""));
    }
}
