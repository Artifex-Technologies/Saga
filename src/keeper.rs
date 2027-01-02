//! The drawings on their way to the disk, written by one thread of their own, so that no frame waits for a write.
//!
//! What is written is a page as it was at one moment (`Page`). Taking it is cheap: the strokes and the pictures' bytes are shared
//! with the page that is drawn on, never copied. Each change hands a page over at once, and the thread writes it half a second
//! after the last change (at least every two seconds while changes keep coming); one that a newer page of the same note
//! overtakes before that is never written. With one thread, two writes of a file never run at once or change places.
//!
//! A page that could not be written stays here, is told of, and is tried again, first soon and then less and less often. Before a
//! note's files are moved, or read by anybody else, its page is waited for (`flush`), and nothing is written while they move
//! (`still`). `finish` returns once everything was tried a last time: Saga ends after that.

use crate::ink::Sheet;
use crate::library;
use crate::mtzy::{self, Refused};
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// When a page is written: so long after the last change, at least this often while changes keep coming, and again so long after
/// it could not be written (twice as long each time, a minute at the most).
#[derive(Clone, Copy)]
pub struct Beat {
    pub after: Duration,
    pub at_least: Duration,
    pub again: Duration,
}

impl Default for Beat {
    fn default() -> Beat {
        Beat { after: crate::WRITE_AFTER, at_least: crate::WRITE_AT_LEAST, again: Duration::from_secs(2) }
    }
}

const AGAIN_AT_LEAST: Duration = Duration::from_secs(60);

/// A note's page as it was at one moment.
pub struct Page {
    pub note: PathBuf,
    pub sheet: Sheet,
    /// The note's text of that moment, unless the page has met it already (its paragraphs' fingerprints are written with it).
    text: String,
    generation: u64,
}

impl Page {
    pub fn of(note: &Path, sheet: &Sheet, text: &str, generation: u64) -> Page {
        let text = if sheet.knows(generation) { String::new() } else { text.to_string() };
        Page { note: note.to_path_buf(), sheet: sheet.still(), text, generation }
    }

    pub fn write(&mut self) -> Result<(), Refused> {
        mtzy::keep(&self.note, &mut self.sheet, &self.text, self.generation)
    }
}

/// What the window is told of a note's drawing.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// It could not be written and waits (why).
    Failed(String),
    /// Its container cannot be read (the whole sentence): it is left alone, and so is the page.
    Damaged(String),
    /// It is written, after it could not be.
    Kept,
}

type Write = Box<dyn Fn(&mut Page) -> Result<(), Refused> + Send + Sync>;

/// A page that waits to be written.
struct Waiting {
    page: Page,
    since: Instant,
    due: Instant,
    /// Somebody waits for it.
    hurry: bool,
    /// How often it could not be written, and why the last time.
    failed: u32,
    why: String,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<Waiting>,
    writing: Option<PathBuf>,
    /// The notes that the window was last told have failed.
    failing: Vec<PathBuf>,
    news: Vec<(PathBuf, News)>,
    /// Nothing is written while this is not 0 (`still`).
    stopped: usize,
    ending: bool,
    /// The thread is gone: what is handed over from now on is written at once.
    ended: bool,
}

struct Shared {
    q: Mutex<Queue>,
    changed: Condvar,
    write: Write,
    beat: Beat,
    ctx: egui::Context,
}

/// The same file, by whatever way it is named.
fn same(a: &Path, b: &Path) -> bool {
    a == b || library::real(a) == library::real(b)
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.q.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'a>(&self, q: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed.wait(q).unwrap_or_else(|e| e.into_inner())
    }

    fn run(&self) {
        let mut q = self.lock();
        loop {
            let now = Instant::now();
            // (nothing is before anything: who is waited for comes first)
            let due = |w: &Waiting| (!w.hurry && !q.ending).then_some(w.due);
            let next = (0..q.waiting.len()).min_by_key(|&k| due(&q.waiting[k]));
            q = match next.map(|k| (k, due(&q.waiting[k]))) {
                None if q.ending => {
                    q.ended = true;
                    self.changed.notify_all();
                    return;
                }
                Some((_, Some(due))) if q.stopped == 0 && due > now => {
                    self.changed.wait_timeout(q, due - now).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0)
                }
                Some((k, _)) if q.stopped == 0 => {
                    let mut w = q.waiting.remove(k);
                    q.writing = Some(w.page.note.clone());
                    drop(q);
                    let done = self.write(&mut w.page);
                    let mut q = self.lock();
                    q.writing = None;
                    self.done(&mut q, w, done);
                    self.changed.notify_all();
                    q
                }
                _ => self.wait(q),
            };
        }
    }

    fn write(&self, page: &mut Page) -> Result<(), Refused> {
        // (whatever is wrong with one page, the others are still written)
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.write)(page)));
        done.unwrap_or_else(|_| Err(Refused::Failed("it couldn't be packed".into())))
    }

    fn done(&self, q: &mut Queue, mut w: Waiting, done: Result<(), Refused>) {
        let note = w.page.note.clone();
        let was = q.failing.iter().position(|n| *n == note);
        let news = match done {
            Ok(()) => was.map(|k| {
                q.failing.remove(k);
                News::Kept
            }),
            Err(Refused::Damaged(why)) => {
                q.waiting.retain(|o| o.page.note != note);
                q.failing.retain(|n| *n != note);
                Some(News::Damaged(why))
            }
            Err(Refused::Failed(why)) => {
                let told = w.failed > 0 && w.why == why;
                if was.is_none() {
                    q.failing.push(note.clone());
                }
                let newer = q.waiting.iter().any(|o| o.page.note == note);
                if q.ending {
                    eprintln!("yggdrasil-notes: couldn't save the drawing of {}: {why}", note.display());
                } else if !newer {
                    let again = (self.beat.again * 2u32.saturating_pow(w.failed.min(16))).min(AGAIN_AT_LEAST);
                    (w.failed, w.why, w.hurry, w.due) = (w.failed + 1, why.clone(), false, Instant::now() + again);
                    q.waiting.push(w);
                }
                (!told).then_some(News::Failed(why))
            }
        };
        if let Some(n) = news {
            q.news.push((note, n));
            self.ctx.request_repaint();
        }
    }

    fn finish(&self) {
        let mut q = self.lock();
        q.ending = true;
        self.changed.notify_all();
        while !q.ended {
            q = self.wait(q);
        }
    }
}

pub struct Keeper(Arc<Shared>);

impl Keeper {
    pub fn start(ctx: egui::Context) -> Keeper {
        Keeper::with(ctx, Beat::default(), Page::write)
    }

    /// (`write`: what a page is written with; the tests have others.)
    pub fn with(ctx: egui::Context, beat: Beat, write: impl Fn(&mut Page) -> Result<(), Refused> + Send + Sync + 'static) -> Keeper {
        let shared = Arc::new(Shared { q: Mutex::default(), changed: Condvar::new(), write: Box::new(write), beat, ctx });
        let own = shared.clone();
        if std::thread::Builder::new().name("notes-drawings".into()).spawn(move || own.run()).is_err() {
            shared.lock().ended = true;
        }
        Keeper(shared)
    }

    /// `page` is to be written, in place of an older one of its note that still waits.
    pub fn hand(&self, mut page: Page) {
        let mut q = self.0.lock();
        let now = Instant::now();
        if q.ended {
            drop(q);
            let done = self.0.write(&mut page);
            let mut q = self.0.lock();
            q.ending = true;
            return self.0.done(&mut q, Waiting { page, since: now, due: now, hurry: false, failed: 0, why: String::new() }, done);
        }
        let old = q.waiting.iter().position(|w| same(&w.page.note, &page.note)).map(|k| q.waiting.remove(k));
        let since = old.as_ref().filter(|o| o.failed == 0).map_or(now, |o| o.since);
        let due = (now + self.0.beat.after).min(since + self.0.beat.at_least);
        q.waiting.push(Waiting { page, since, due, hurry: false, failed: 0, why: String::new() });
        self.0.changed.notify_all();
        drop(q);
        // (what only the old page still had is let go without the lock)
        drop(old);
    }

    /// Returns once `note`'s last page is on the disk, or could not be written now either (why; it stays and is tried again).
    pub fn flush(&self, note: &Path) -> Result<(), String> {
        let mut q = self.0.lock();
        for w in q.waiting.iter_mut().filter(|w| same(&w.page.note, note)) {
            w.hurry = true;
        }
        self.0.changed.notify_all();
        while q.stopped == 0 && !q.ended {
            let on_its_way = q.writing.as_deref().is_some_and(|n| same(n, note));
            if !on_its_way && !q.waiting.iter().any(|w| w.hurry && same(&w.page.note, note)) {
                break;
            }
            q = self.0.wait(q);
        }
        match q.waiting.iter().find(|w| same(&w.page.note, note)) {
            Some(w) => Err(w.why.clone()),
            None => Ok(()),
        }
    }

    /// `flush` for every note.
    pub fn flush_all(&self) {
        for n in self.notes() {
            let _ = self.flush(&n);
        }
    }

    /// The notes whose pages are not on the disk yet.
    pub fn notes(&self) -> Vec<PathBuf> {
        let q = self.0.lock();
        q.waiting.iter().map(|w| w.page.note.clone()).chain(q.writing.clone()).collect()
    }

    /// Nothing is written until the answer is dropped: files change their names or places.
    pub fn still(&self) -> Still {
        let mut q = self.0.lock();
        q.stopped += 1;
        while q.writing.is_some() {
            q = self.0.wait(q);
        }
        Still(self.0.clone())
    }

    /// The note `old` is `new` now: a page of it that waits goes there.
    pub fn moved(&self, old: &Path, new: &Path) {
        let mut q = self.0.lock();
        let Queue { waiting, failing, .. } = &mut *q;
        for n in waiting.iter_mut().map(|w| &mut w.page.note).chain(failing) {
            if same(n, old) {
                *n = new.to_path_buf();
            }
        }
    }

    /// The page of `note` that could not be written yet: its container has an older one.
    pub fn unwritten(&self, note: &Path) -> Option<Sheet> {
        self.0.lock().waiting.iter().find(|w| same(&w.page.note, note)).map(|w| w.page.sheet.still())
    }

    pub fn news(&self) -> Vec<(PathBuf, News)> {
        std::mem::take(&mut self.0.lock().news)
    }

    /// Everything tried a last time.
    pub fn finish(&self) {
        self.0.finish();
    }

    /// `finish` for another thread, when the window does not come to it.
    pub fn finisher(&self) -> impl Fn() + Send + 'static {
        let shared = self.0.clone();
        move || shared.finish()
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.finish();
    }
}

pub struct Still(Arc<Shared>);

impl Drop for Still {
    fn drop(&mut self) {
        self.0.lock().stopped -= 1;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{Colour, Kind, Stroke};
    use std::sync::mpsc::{channel, Receiver, Sender};

    const LONG: Duration = Duration::from_secs(120);
    const AT_ONCE: Beat = Beat { after: Duration::ZERO, at_least: Duration::ZERO, again: Duration::from_millis(1) };
    /// Nothing is written that is not waited for.
    const NEVER: Beat = Beat { after: Duration::from_secs(3600), at_least: Duration::from_secs(3600), again: Duration::from_secs(3600) };

    /// A page of `n` strokes for `note`.
    fn page(note: &str, n: usize) -> Page {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        let line = || Stroke::new(Kind::Pen, Colour::Text, 2.0, vec![egui::pos2(0.0, 0.0), egui::pos2(9.0, 9.0)], false, None);
        sheet.ink.strokes = (0..n).map(|_| Arc::new(line())).collect();
        Page::of(Path::new(note), &sheet, "", 0)
    }

    type Written = (PathBuf, usize);
    type Answer = Result<(), Refused>;

    /// A keeper whose every write says what it writes, and ends as it is told to.
    fn told(beat: Beat) -> (Keeper, Receiver<Written>, Sender<Answer>) {
        let ((wrote, writes), (say, said)) = (channel(), channel::<Answer>());
        let said = Mutex::new(said);
        let k = Keeper::with(egui::Context::default(), beat, move |p| {
            let _ = wrote.send((p.note.clone(), p.sheet.ink.strokes.len()));
            said.lock().unwrap().recv_timeout(LONG).unwrap_or(Ok(()))
        });
        (k, writes, say)
    }

    fn of(note: &str, n: usize) -> Written {
        (note.into(), n)
    }

    fn failed(why: &str) -> Answer {
        Err(Refused::Failed(why.into()))
    }

    #[test]
    fn a_newer_page_overtakes_one_that_waits_and_never_one_being_written() {
        let (k, writes, say) = told(AT_ONCE);
        k.hand(page("/x/a", 1));
        assert_eq!(writes.recv_timeout(LONG).unwrap(), of("/x/a", 1));
        for n in 2..6 {
            k.hand(page("/x/a", n));
        }
        k.hand(page("/x/b", 9));
        k.hand(page("/x/a", 6));
        assert!(writes.try_recv().is_err(), "one at a time");
        for _ in 0..3 {
            say.send(Ok(())).unwrap();
        }
        k.finish();
        let mut rest: Vec<Written> = writes.try_iter().collect();
        rest.sort();
        assert_eq!(rest, [of("/x/a", 6), of("/x/b", 9)]);
        assert!(k.news().is_empty(), "nothing to tell of what went well");
    }

    #[test]
    fn the_end_waits_for_the_write_under_way_and_for_what_waits() {
        let (k, writes, say) = told(NEVER);
        k.hand(page("/x/a", 1));
        k.hand(page("/x/b", 1));
        std::thread::scope(|s| {
            let end = s.spawn(|| k.finish());
            let first = writes.recv_timeout(LONG).unwrap();
            k.hand(page(first.0.to_str().unwrap(), 2));
            assert!(!end.is_finished());
            say.send(Ok(())).unwrap();
            let next = [writes.recv_timeout(LONG).unwrap(), {
                assert!(!end.is_finished(), "two still wait");
                say.send(Ok(())).unwrap();
                writes.recv_timeout(LONG).unwrap()
            }];
            assert!(!end.is_finished(), "one is being written");
            assert!(next.contains(&(first.0, 2)), "{next:?}");
            say.send(Ok(())).unwrap();
            end.join().unwrap();
        });
        // from now on it is written at once
        say.send(Ok(())).unwrap();
        k.hand(page("/x/c", 3));
        assert_eq!(writes.try_recv(), Ok(of("/x/c", 3)));
    }

    #[test]
    fn a_page_that_keeps_changing_is_written_in_between() {
        let beat = Beat { after: Duration::from_secs(3600), at_least: Duration::from_millis(30), again: Duration::from_secs(3600) };
        let (k, writes, say) = told(beat);
        let start = Instant::now();
        let mut n = 0;
        while writes.try_recv().is_err() {
            assert!(start.elapsed() < LONG);
            n += 1;
            k.hand(page("/x/a", n));
            std::thread::sleep(Duration::from_millis(1));
        }
        say.send(Ok(())).unwrap();
    }

    #[test]
    fn a_page_that_fails_stays_is_told_of_once_and_tried_again() {
        let (k, writes, say) = told(AT_ONCE);
        k.hand(page("/x/a", 1));
        for _ in 0..3 {
            writes.recv_timeout(LONG).unwrap();
            assert_eq!(k.news(), []);
            say.send(failed("full")).unwrap();
            // (tried again: it is what it was)
            assert_eq!(writes.recv_timeout(LONG).unwrap(), of("/x/a", 1));
            assert_eq!(k.news(), [("/x/a".into(), News::Failed("full".into()))]);
            say.send(failed("full")).unwrap();
            assert_eq!(writes.recv_timeout(LONG).unwrap(), of("/x/a", 1));
            assert_eq!(k.news(), [], "the same is not said twice");
            // a newer page in its place
            k.hand(page("/x/a", 1));
            say.send(failed("full")).unwrap();
        }
        writes.recv_timeout(LONG).unwrap();
        k.news();
        say.send(Ok(())).unwrap();
        assert_eq!(k.flush(Path::new("/x/a")), Ok(()));
        assert_eq!(k.news(), [("/x/a".into(), News::Kept)]);
        assert!(k.unwritten(Path::new("/x/a")).is_none());
    }

    #[test]
    fn who_waits_for_a_page_that_fails_is_told_and_does_not_wait_for_ever() {
        let (k, writes, say) = told(NEVER);
        k.hand(page("/x/a", 4));
        k.hand(page("/x/b", 1));
        say.send(failed("read-only")).unwrap();
        assert_eq!(k.flush(Path::new("/x/a")), Err("read-only".into()));
        assert_eq!(k.unwritten(Path::new("/x/a")).unwrap().ink.strokes.len(), 4);
        assert_eq!(writes.try_iter().collect::<Vec<_>>(), [of("/x/a", 4)], "and only for its own");
        // moved meanwhile, it goes to the new place
        k.moved(Path::new("/x/a"), Path::new("/y/a"));
        say.send(Ok(())).unwrap();
        assert_eq!(k.flush(Path::new("/y/a")), Ok(()));
        assert_eq!(writes.try_iter().collect::<Vec<_>>(), [of("/y/a", 4)]);
        assert_eq!(k.news(), [("/x/a".into(), News::Failed("read-only".into())), ("/y/a".into(), News::Kept)]);
        say.send(Ok(())).unwrap();
        k.flush_all();
        assert_eq!(writes.try_iter().collect::<Vec<_>>(), [of("/x/b", 1)]);
    }

    #[test]
    fn nothing_is_written_while_files_move() {
        let (k, writes, say) = told(AT_ONCE);
        k.hand(page("/x/a", 1));
        writes.recv_timeout(LONG).unwrap();
        std::thread::scope(|s| {
            let still = s.spawn(|| k.still());
            std::thread::sleep(Duration::from_millis(30));
            assert!(!still.is_finished(), "the write under way is waited for");
            say.send(Ok(())).unwrap();
            let still = still.join().unwrap();
            k.hand(page("/x/a", 2));
            assert!(writes.recv_timeout(Duration::from_millis(50)).is_err());
            k.moved(Path::new("/x/a"), Path::new("/x/new"));
            drop(still);
        });
        assert_eq!(writes.recv_timeout(LONG).unwrap(), of("/x/new", 2));
        say.send(Ok(())).unwrap();
    }

    #[test]
    fn a_damaged_container_is_not_tried_again_and_a_page_that_breaks_the_packing_holds_up_no_other() {
        let k = Keeper::with(egui::Context::default(), AT_ONCE, |p| match p.sheet.ink.strokes.len() {
            1 => Err(Refused::Damaged("torn".into())),
            2 => panic!("(meant to be)"),
            _ => Ok(()),
        });
        k.hand(page("/x/a", 1));
        let _ = k.flush(Path::new("/x/a"));
        assert_eq!(k.news(), [("/x/a".into(), News::Damaged("torn".into()))]);
        assert!(k.unwritten(Path::new("/x/a")).is_none());
        k.hand(page("/x/b", 2));
        assert!(k.flush(Path::new("/x/b")).is_err());
        k.hand(page("/x/c", 3));
        assert_eq!(k.flush(Path::new("/x/c")), Ok(()));
    }
}
