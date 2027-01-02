//! The tabs: their text, file, cursor and scroll, what closing one does, and what the cache (`cache.rs`) is given to write.
//! The window can be split into two tab groups side by side (`Split`): each tab belongs to the left or the right one, each group
//! shows a tab of its own, and keys act on the group in front (the one last clicked). Closing the last tab of a group joins the
//! two again. Nothing here draws (main.rs does), so all of it is tested without a window.

pub use crate::cache::Split;
use crate::cache::{Entry, Index, Job, Loaded, Stamp};
use crate::files;
use crate::ink;
use crate::mtzy;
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
/// The divider between two tab groups stays between these shares of the width.
pub const RATIO_MIN: f32 = 0.2;
pub const RATIO_MAX: f32 = 0.8;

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
    /// Shown as both views, its text on the left and the formatted page on the right (Ctrl+Shift+E); never with `formatted`.
    pub both: bool,
    /// In the right-hand group of a split window.
    pub right: bool,
    /// A page (ink.rs): its look, ink and pictures, kept beside the file in its `Name.mtzy` (mtzy.rs), never in the text.
    pub sheet: Option<ink::Sheet>,
    /// The page's ink changed since it was last handed over to be written to its container (keeper.rs).
    pub ink_unsaved: bool,
    /// Its container could not be written: the last ink is in memory only, and is tried again.
    pub ink_failed: bool,
    /// The note's container could not be read (why, in words): it is left as it is, and the note is not drawn on.
    pub ink_error: Option<String>,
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

    /// Something that is nowhere else: an untitled tab's text, a file's tab's edits not saved, or ink that could not be written.
    pub fn unsaved(&self) -> bool {
        if self.path.is_some() {
            self.dirty || self.ink_failed
        } else {
            !self.text.is_empty()
        }
    }

    fn blank(&self) -> bool {
        self.path.is_none() && self.text.is_empty()
    }

    /// The page read again from its container when the tab has none (its file read again, or the container was put right);
    /// a page the tab has is newer than its container (it is written as drawn) and stays.
    fn reload_ink(&mut self) {
        if self.sheet.is_none() {
            (self.sheet, self.ink_error) = load_ink(self.path.as_deref());
        }
    }
}

/// The page of the note at `path` from its container (`Name.mtzy`), if it has one; or why its container cannot be read.
pub fn load_ink(path: Option<&Path>) -> (Option<ink::Sheet>, Option<String>) {
    let Some(note) = path.filter(|p| mtzy::drawable(p)) else { return (None, None) };
    let unreadable = |c: &Path, why: &str| Some(mtzy::unreadable(c, why));
    match mtzy::find(note) {
        mtzy::Found::Missing { .. } => (None, None),
        mtzy::Found::Ours(c) => match mtzy::read(&c, note) {
            Ok(sh) => (Some(sh), None),
            Err(why) => (None, unreadable(&c, &why)),
        },
        mtzy::Found::Damaged { path, why, .. } => (None, unreadable(&path, &why)),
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
    /// The tab in front of the group in front: the one keys act on.
    pub active: usize,
    /// Two tab groups side by side, and the tab the other group shows.
    pub split: Option<Split>,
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
            split: None,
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
            let (sheet, ink_error) = load_ink(e.path.as_deref());
            s.tabs.push(Tab {
                id: e.id,
                formatted: formatted && !e.both,
                both: e.both,
                right: e.right,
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
                sheet,
                ink_error,
                ..Tab::default()
            });
        }
        if s.tabs.is_empty() {
            s.new_tab();
        }
        s.active = s.active.min(s.tabs.len() - 1);
        s.restore_split(index.split);
        s.check_files();
        s
    }

    /// The split as the index kept it, if both groups still have a tab (a tab whose text was lost may have been the last of
    /// one); else one group.
    fn restore_split(&mut self, split: Option<Split>) {
        let front = self.tabs[self.active].right;
        let other = split.and_then(|sp| {
            let kept = self.index_of(sp.other).filter(|&o| self.tabs[o].right != front);
            kept.or_else(|| self.tabs.iter().position(|t| t.right != front))
                .map(|o| Split { ratio: clamp_ratio(sp.ratio), other: self.tabs[o].id })
        });
        match other {
            Some(sp) => self.split = Some(sp),
            None => self.join(),
        }
    }

    /// Where the tab with `id` is now.
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// The tab the group not in front shows, when the window is split.
    pub fn other(&self) -> Option<usize> {
        self.split.and_then(|sp| self.index_of(sp.other))
    }

    /// The tabs shown, the left one first: the one in front, or one per group.
    pub fn shown(&self) -> Vec<usize> {
        match self.other() {
            Some(o) if self.tabs[self.active].right => vec![o, self.active],
            Some(o) => vec![self.active, o],
            None => vec![self.active],
        }
    }

    /// The tab group `right` shows (the left one when the window is not split).
    pub fn shown_in(&self, right: bool) -> Option<usize> {
        if self.tabs[self.active].right == right {
            Some(self.active)
        } else {
            self.other()
        }
    }

    /// The tab of group `right` nearest to place `at`, other than `not`: the one after it first, else the one before.
    fn nearest(&self, right: bool, at: usize, not: Option<usize>) -> Option<usize> {
        let ok = |j: &usize| self.tabs[*j].right == right && Some(*j) != not;
        (at..self.tabs.len()).find(ok).or_else(|| (0..at.min(self.tabs.len())).rev().find(ok))
    }

    /// One group again: every tab in it, in the order they had.
    fn join(&mut self) {
        self.split = None;
        for t in &mut self.tabs {
            t.right = false;
        }
    }

    /// Tab `i` in front, its group the one in front (the group left keeps showing the tab it had in front).
    fn bring(&mut self, i: usize) {
        if let Some(sp) = &mut self.split {
            if self.tabs[i].right != self.tabs[self.active].right {
                sp.other = self.tabs[self.active].id;
            }
        }
        self.active = i;
    }

    /// Tab `i` into the other group (right-click > Open to the side, a tab dragged to the right edge, Ctrl+\): a window not
    /// split yet splits, the tab on the right and in front. The only tab of its group moves too, and the groups join; a window's
    /// only tab has no side to go to.
    pub fn send_aside(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let from = self.tabs[i].right;
        let mates = self.tabs.iter().filter(|t| t.right == from).count();
        if mates < 2 {
            if self.split.is_some() {
                self.join();
                self.active = i;
                self.touch();
            }
            return;
        }
        // the group left shows the tab it showed, or, if that was this one, its neighbour
        let stay = match self.shown_in(from) {
            Some(s) if s != i => s,
            _ => match self.nearest(from, i + 1, Some(i)) {
                Some(s) => s,
                None => return,
            },
        };
        self.tabs[i].right = !from;
        let other = self.tabs[stay].id;
        match &mut self.split {
            Some(sp) => sp.other = other,
            None => self.split = Some(Split { ratio: 0.5, other }),
        }
        self.active = i;
        self.touch();
    }

    /// Where the divider between the groups is (the left group's share of the width).
    pub fn set_ratio(&mut self, ratio: f32) {
        let r = clamp_ratio(ratio);
        if let Some(sp) = &mut self.split {
            if (sp.ratio - r).abs() > 0.001 {
                sp.ratio = r;
                self.touch();
            }
        }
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

    /// A new empty tab in the group in front.
    pub fn new_tab(&mut self) {
        let id = self.take_id();
        let right = self.split.is_some() && self.tabs.get(self.active).is_some_and(|t| t.right);
        // written at once, empty, so an empty tab comes back too
        self.tabs.push(Tab { id, right, unwritten: true, ..Tab::default() });
        self.active = self.tabs.len() - 1;
        self.touch();
    }

    /// `path` in a tab: the tab that already has it comes to the front, else a new tab in the group in front (in place of an empty
    /// untitled one in front, as Notepad does). A file that is not there yet opens empty and is made when the tab is saved.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        // a page's container opens the note it belongs to
        let note;
        let path = if mtzy::is_container(path) {
            note = mtzy::note_of(path)?;
            note.as_path()
        } else {
            path
        };
        if path.to_str().is_none() {
            return Err(format!("Couldn't open {}: its name isn't UTF-8", path.display()));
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
            (tab.crlf, tab.bom, tab.stamp) = (r.crlf, r.bom, r.stamp);
            tab.text = r.text;
        }
        (tab.sheet, tab.ink_error) = load_ink(Some(path));
        // a text file drawn on opens on its page, as a Markdown one does
        tab.formatted |= tab.sheet.is_some();
        tab.id = self.take_id();
        tab.right = self.tabs[self.active].right;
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

    /// Tab `i` in front; a tab of the other group brings that group in front.
    pub fn activate(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.active {
            self.bring(i);
            self.touch();
        }
    }

    /// The next tab (or the one before) of the group in front, round the end.
    pub fn cycle(&mut self, forward: bool) {
        let right = self.tabs[self.active].right;
        let group: Vec<usize> = (0..self.tabs.len()).filter(|&j| self.tabs[j].right == right).collect();
        let Some(at) = group.iter().position(|&j| j == self.active) else { return };
        let n = group.len();
        self.activate(group[if forward { (at + 1) % n } else { (at + n - 1) % n }]);
    }

    /// Closes tab `i`. One whose text would be lost (`Tab::unsaved`) can be brought back until `UNDO_FOR` has passed, and its
    /// text stays in the cache until then; any other goes at once. Closing the last tab leaves an empty one; closing the last tab
    /// of a group joins the two groups.
    pub fn close(&mut self, i: usize, now: Instant) {
        if i >= self.tabs.len() {
            return;
        }
        self.finish_close();
        let was_active = i == self.active;
        let tab = self.tabs.remove(i);
        let (right, id) = (tab.right, tab.id);
        if tab.unsaved() {
            self.closed = Some(Closed { tab, at: i, until: now + UNDO_FOR });
        } else {
            self.gone.push(tab.id);
        }
        if self.tabs.is_empty() {
            self.split = None;
            self.new_tab();
            self.touch();
            return;
        }
        if self.active > i {
            self.active -= 1;
        }
        match self.split {
            Some(sp) if !self.tabs.iter().any(|t| t.right == right) => {
                // the group's last tab: the other group, alone, fills the window
                let shown = if was_active { self.index_of(sp.other) } else { Some(self.active) };
                self.join();
                self.active = shown.unwrap_or(0);
            }
            Some(_) if was_active => self.active = self.nearest(right, i, None).unwrap_or(0),
            Some(sp) if sp.other == id => {
                if let Some(n) = self.nearest(right, i, None) {
                    let other = self.tabs[n].id;
                    self.split = Some(Split { other, ..sp });
                }
            }
            _ => self.active = self.active.min(self.tabs.len() - 1),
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
        // its group is gone (it was the last of it): it comes back in the group in front
        if self.split.is_none() {
            tab.right = false;
        } else if !self.tabs.iter().any(|t| t.right == tab.right) {
            tab.right = self.tabs[self.active].right;
        }
        let at = at.min(self.tabs.len());
        if !self.tabs.is_empty() && self.active >= at {
            self.active += 1;
        }
        self.tabs.insert(at, tab);
        if self.tabs.len() == 1 {
            self.active = 0;
        }
        self.bring(at);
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

    /// Tab `i`'s ink changed (its text did not): its container is to be written (its text file is not touched).
    pub fn ink_changed(&mut self, i: usize) {
        self.tabs[i].ink_unsaved = true;
        self.touch();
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
        // saved as another file: its drawing goes beside that one too (the old file keeps its own)
        t.ink_unsaved |= t.sheet.is_some() && t.path.as_deref() != Some(path.as_path());
        (t.path, t.stamp, t.dirty, t.notice) = (Some(path), stamp, false, None);
        self.touch();
    }

    /// The file `old` was moved or renamed to `new` (from the sidebar): its tab follows it. A tab with nothing on its page, or whose
    /// drawing could not be read, looks for the drawing of its new name (a page whose last change is still to be written stays).
    pub fn moved(&mut self, old: &Path, new: &Path) {
        let old = crate::library::real(old);
        let mut changed = false;
        for t in self.tabs.iter_mut().chain(self.closed.as_mut().map(|c| &mut c.tab)) {
            if t.path.as_deref().is_some_and(|p| crate::library::real(p) == old) {
                t.path = Some(new.to_path_buf());
                let blank = t.sheet.as_ref().is_none_or(ink::Sheet::is_empty) && !t.ink_failed;
                if blank || t.ink_error.is_some() {
                    let (sheet, error) = load_ink(Some(new));
                    t.ink_error = error;
                    if let Some(sheet) = sheet.filter(|_| blank) {
                        t.sheet = Some(sheet);
                    }
                }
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

    /// Tab `i` formatted or as its text (Ctrl+E); from both views, the formatted page. Back in the text, the editor takes its
    /// cursor and scroll again.
    pub fn toggle_formatted(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.formatted = t.both || !t.formatted;
        t.both = false;
        t.restore_view = !t.formatted;
        self.touch();
    }

    /// Tab `i` as both views, text and page side by side (Ctrl+Shift+E), or back to its text alone.
    pub fn toggle_both(&mut self, i: usize) {
        let t = &mut self.tabs[i];
        t.both = !t.both;
        t.formatted = false;
        t.restore_view = true;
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
                        (t.crlf, t.bom, t.stamp, t.notice) = (r.crlf, r.bom, r.stamp, None);
                        t.text = r.text;
                        t.reload_ink();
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

    /// What is to be said of tab `i`'s file before it is written: another program may have changed or removed it while the window
    /// stayed in front.
    pub fn before_write(&mut self, i: usize) -> Option<Notice> {
        let t = &self.tabs[i];
        if t.path.as_deref().is_some_and(|p| Stamp::of(p) != t.stamp) {
            self.check_files();
        }
        self.tabs[i].notice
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
        (t.crlf, t.bom, t.stamp, t.notice, t.dirty) = (r.crlf, r.bom, r.stamp, None, false);
        t.text = r.text;
        t.reload_ink();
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
                    right: t.right,
                    both: t.both,
                })
                .collect(),
            active: self.active,
            next_id: self.next_id,
            font_size: self.font_size,
            wrap: self.wrap,
            mono: self.mono,
            split: self.split,
            ..Index::default()
        }
    }
}

fn clamp_ratio(r: f32) -> f32 {
    if r.is_finite() {
        r.clamp(RATIO_MIN, RATIO_MAX)
    } else {
        0.5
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

    /// A note with a container beside it opens as its text exactly as the file has it, with its page from the container; one
    /// whose container is damaged opens as its text with no page and a word why (the container untouched); a `.txt` drawn on
    /// opens on its page; the container itself, opened, opens its note. The same from the tabs' cache. Ink drawn before the
    /// text was changed by another program follows its paragraph.
    #[test]
    fn a_note_opens_with_its_container_and_a_damaged_one_as_its_text() {
        let d = Scratch::new("pages");
        let store = d.store();
        let dir = d.0.clone();
        let text = "# A\n\nOne.\n\nTwo.\n";
        for (name, plain) in [("good.md", false), ("plain.txt", true)] {
            let note = dir.join(name);
            std::fs::write(&note, text).unwrap();
            mtzy::write(&mtzy::short_of(&note), &note, &mut mtzy::tests::drawn(text, plain), text, 1).unwrap();
        }
        std::fs::write(dir.join("damaged.md"), text).unwrap();
        std::fs::write(dir.join("damaged.mtzy"), b"PK\x03\x04 not really").unwrap();
        std::fs::write(dir.join("none.md"), text).unwrap();
        for (name, page, error, formatted) in [
            ("good.md", true, false, true),
            ("plain.txt", true, false, true),
            ("damaged.md", false, true, true),
            ("none.md", false, false, true),
        ] {
            let mut s = fresh(&store);
            s.open(&dir.join(name)).unwrap();
            let t = &s.tabs[s.active];
            assert_eq!((t.text.as_str(), t.sheet.is_some(), t.ink_error.is_some(), t.formatted), (text, page, error, formatted), "{name}");
            write(&mut s, &store);
            let back = Session::restore(store.load());
            let t = back.tabs.iter().find(|t| t.path.as_deref() == Some(dir.join(name).as_path())).unwrap();
            assert_eq!((t.text.as_str(), t.sheet.is_some(), t.ink_error.is_some()), (text, page, error), "{name} from the cache");
        }
        assert_eq!(std::fs::read(dir.join("damaged.mtzy")).unwrap(), b"PK\x03\x04 not really");
        assert!(fresh(&store).tabs.iter().all(|t| !t.ink_unsaved && !t.dirty), "opening writes nothing");
        // the container opened: its note in a tab (the one already open comes to the front)
        let mut s = fresh(&store);
        s.open(&dir.join("good.mtzy")).unwrap();
        assert_eq!(s.tabs[s.active].path.as_deref(), Some(dir.join("good.md").as_path()));
        s.open(&dir.join("plain.mtzy")).unwrap();
        assert_eq!(s.tabs[s.active].path.as_deref(), Some(dir.join("plain.txt").as_path()));
        assert!(s.open(&dir.join("nobody.mtzy")).is_err());
        // another program adds a paragraph above the ink's: read again, the ink is on its paragraph still
        let edited = "# A\n\nAdded elsewhere.\n\nOne.\n\nTwo.\n";
        std::fs::write(dir.join("good.md"), edited).unwrap();
        let mut s = fresh(&store);
        s.open(&dir.join("good.md")).unwrap();
        let t = &mut s.tabs[s.active];
        let (txt, generation) = (t.text.clone(), t.generation);
        let sheet = t.sheet.as_mut().unwrap();
        sheet.sync(&txt, generation);
        assert_eq!(sheet.index_of(sheet.ink.strokes[0].anchor.unwrap()), Some(2), "still One.'s");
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

    fn texts(s: &Session, right: bool) -> Vec<&str> {
        s.tabs.iter().filter(|t| t.right == right).map(|t| t.text.as_str()).collect()
    }

    fn three(store: &Store) -> Session {
        let mut s = fresh(store);
        for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
            if n > 0 {
                s.new_tab();
            }
            type_into(&mut s, text, [0, 0]);
        }
        s
    }

    /// Open to the side: two groups, each with a tab in front; keys act on the group in front; a new tab goes there; closing
    /// the last tab of a side joins the two again.
    #[test]
    fn open_to_the_side_makes_two_groups_and_the_last_tab_of_a_side_joins_them() {
        let d = Scratch::new("split");
        let store = d.store();
        let mut s = three(&store);
        s.activate(0);
        // a window's only tab has nowhere to go
        let mut alone = fresh(&Scratch::new("split-alone").store());
        alone.send_aside(0);
        assert!(alone.split.is_none() && !alone.tabs[0].right);

        s.send_aside(1);
        assert_eq!((texts(&s, false), texts(&s, true)), (vec!["one", "three"], vec!["two"]));
        assert_eq!(s.active, 1, "the tab moved is in front");
        assert_eq!(s.shown(), [0, 1], "the left group shows the tab it had in front");
        // a new tab joins the group in front; Ctrl+Tab goes round that group only
        s.new_tab();
        assert!(s.tabs[3].right && s.active == 3);
        s.cycle(true);
        assert_eq!(s.active, 1);
        s.cycle(true);
        assert_eq!(s.active, 3);
        // a click on the other group brings it in front; the right one keeps its tab
        s.activate(2);
        assert_eq!(s.shown(), [2, 3]);
        assert_eq!(s.shown_in(true), Some(3));
        s.set_ratio(0.95);
        assert_eq!(s.split.unwrap().ratio, RATIO_MAX);
        // closing the right group's tab in front shows its neighbour there; its last tab joins the groups
        s.close(3, Instant::now());
        assert_eq!(s.shown(), [2, 1]);
        s.close(1, Instant::now());
        assert!(s.split.is_none() && s.tabs.iter().all(|t| !t.right));
        assert_eq!(s.tabs[s.active].text, "three", "the left group's tab in front stays in front");
        // Undo brings the tab back into the group there is
        assert!(s.undo_close());
        assert!(s.split.is_none() && !s.tabs[1].right && s.active == 1);
        // the only tab of a group moved across joins the groups too
        s.send_aside(1);
        assert!(s.split.is_some());
        s.send_aside(1);
        assert!(s.split.is_none() && s.tabs.iter().all(|t| !t.right));
    }

    /// The split comes back after a restart: which tabs on which side, the tab each side shows, the one in front, the divider.
    #[test]
    fn the_split_survives_a_restart() {
        let d = Scratch::new("split-restart");
        let store = d.store();
        let mut s = three(&store);
        s.send_aside(0);
        s.activate(1);
        s.set_ratio(0.35);
        s.toggle_both(2);
        write(&mut s, &store);
        let (shown, active) = (s.shown(), s.active);
        drop(s);
        let back = fresh(&store);
        assert_eq!((texts(&back, false), texts(&back, true)), (vec!["two", "three"], vec!["one"]));
        assert_eq!((back.shown(), back.active), (shown, active));
        assert_eq!(back.split.unwrap().ratio, 0.35);
        assert!(back.tabs[2].both && !back.tabs[2].formatted, "both views kept per tab");
    }

    /// An index written before tabs could sit side by side (no split, no sides, no both views) loads as one group, as it was.
    #[test]
    fn an_index_from_before_the_split_loads() {
        let d = Scratch::new("old-index");
        let store = d.store();
        let old = r#"{"version":1,"tabs":[
            {"id":1,"title":"a","path":null,"dirty":true,"cursor":[1,1],"scroll":[0.0,0.0],"stamp":null,"crlf":false,"bom":false,"formatted":true},
            {"id":2,"title":"b","path":null,"dirty":true,"cursor":[0,0],"scroll":[0.0,0.0],"stamp":null,"crlf":false,"bom":false}
        ],"active":1,"next_id":3,"font_size":16.0,"wrap":true,"mono":false}"#;
        std::fs::write(store.dir().join("index.json"), old).unwrap();
        std::fs::write(store.dir().join("tab-1.txt"), "# a").unwrap();
        std::fs::write(store.dir().join("tab-2.txt"), "b").unwrap();
        let s = fresh(&store);
        assert_eq!(s.tabs.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["# a", "b"]);
        assert!(s.split.is_none() && s.tabs.iter().all(|t| !t.right && !t.both));
        assert!(s.tabs[0].formatted && s.active == 1 && s.font_size == 16.0);
        // a split whose group lost every tab (their texts gone) is one group again
        let d = Scratch::new("old-index-lost");
        let store = d.store();
        let mut s = three(&store);
        s.send_aside(2);
        write(&mut s, &store);
        let lost = s.tabs[2].id;
        std::fs::remove_file(store.dir().join(format!("tab-{lost}.txt"))).unwrap();
        let back = fresh(&store);
        assert!(back.split.is_none() && back.tabs.iter().all(|t| !t.right));
    }

    /// Ctrl+E flips the text and the page; both views is a mode of its own, and Ctrl+E from it shows the page.
    #[test]
    fn both_views_is_a_third_mode() {
        let d = Scratch::new("both");
        let mut s = fresh(&d.store());
        s.toggle_both(0);
        assert!(s.tabs[0].both && !s.tabs[0].formatted);
        s.toggle_formatted(0);
        assert!(!s.tabs[0].both && s.tabs[0].formatted);
        s.toggle_formatted(0);
        assert!(!s.tabs[0].both && !s.tabs[0].formatted);
        s.toggle_both(0);
        s.toggle_both(0);
        assert!(!s.tabs[0].both && !s.tabs[0].formatted, "off again: the text");
    }
}
