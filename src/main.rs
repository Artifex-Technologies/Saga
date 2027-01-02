//! Notes, Yggdrasil's notepad, after Windows 11's Notepad: tabs of plain text, every one kept on disk as you type, saved to a
//! file or not, named or untitled (cache.rs). Closing the window never asks to save: the tabs come back after closing, a
//! restart, logging off and on, an update or a crash. Paste is always plain text (clean.rs). There is one window: starting
//! Notes again, or opening a file with it, brings that window to the front with the file in a tab (instance.rs). Markdown
//! files open formatted (page.rs, md.rs); Ctrl+E switches a tab between that page and its text, and Ctrl+Shift+E shows both
//! side by side, scrolling together. The sidebar (sidebar.rs, library.rs) lists Pinned, Recent and the folders of
//! `~/Documents/Notes`; notes in that folder are saved as they are typed. A tab dragged to the window's right edge (or
//! right-click > Open to the side, Ctrl+\) splits the window into two tab groups with a divider between them (session.rs).
//! With the Draw switch on (Ctrl+Shift+D), the pen draws on the page of a Markdown or `.txt` tab (canvas.rs); the note becomes
//! a page at its first drawing (ink.rs), kept beside its file in `Name.mtzy` (mtzy.rs), which is written as it is drawn; the
//! text file itself is never changed by drawing. A pen is read with its pressure and tilt (pen.rs), which shape its lines
//! (nib.rs), and its other end erases. A finger scrolls and never draws unless View > Draw with finger is on, and touches are
//! ignored while the pen is near (touch.rs).
//!
//! Light: nothing runs while nothing changes. The window is drawn on input only; the cache is written by a thread of its own
//! half a second after the last change (and at least every two seconds while changes keep coming), and so are the drawings
//! (keeper.rs); besides that only the Undo bar's and a message's end wake it. Told to end by a signal (signals.rs), it closes its
//! window as a click on × does, and everything is written first.

mod cache;
mod canvas;
mod clean;
mod files;
mod find;
mod highlight;
mod ink;
mod instance;
mod keeper;
mod large;
mod library;
mod md;
mod mtzy;
mod nib;
mod page;
mod pen;
mod select;
mod session;
mod sidebar;
mod signals;
mod tiles;
mod touch;

use cache::Store;
use eframe::egui::{
    self,
    text::{CCursor, CCursorRange},
    vec2, Align, Align2, Button, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Sense,
    TextEdit, ViewportCommand,
};
use session::{Notice, Session, DEFAULT_FONT_SIZE};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use yggdrasil_ui::chrome;
use yggdrasil_ui::theme::{self, Palette};
use yggdrasil_ui::widgets::{self, Glyph};

const APP_ID: &str = "yggdrasil-notes";
const APP_NAME: &str = "Notes";
/// The cache is written this long after the last change, and at least this often while changes keep coming.
const WRITE_AFTER: Duration = Duration::from_millis(500);
const WRITE_AT_LEAST: Duration = Duration::from_secs(2);
/// A window that was told to end by a signal has begun to within this.
const CLOSES_WITHIN: Duration = Duration::from_secs(5);
/// How long a message (Saved, a file that could not be opened) stays in the status bar.
const NOTE_FOR: Duration = Duration::from_secs(4);
/// The most that the zoom, the wrap, the line ends and the encoding take at the right of the status bar.
const STATUS_RIGHT: f32 = 290.0;
/// The window is resized by its edge, this wide (yggdrasil-ui's chrome).
const FRAME_EDGE: f32 = 6.0;
/// A picture larger than this is not put on a page (it would be copied into the page's container).
const MAX_PICTURE: u64 = 64 << 20;
/// A tab's title in the strip, at most this long.
const TAB_CHARS: usize = 22;
/// The divider between two tab groups, this wide.
const DIVIDER: f32 = 6.0;
/// A tab dragged into this share of the text's width at its right edge opens to the side.
const EDGE_SHARE: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    New,
    Close(usize),
    Activate(usize),
    Cycle(bool),
    Reopen,
    Open,
    Save,
    SaveAs,
    CloseWindow,
    Find,
    Replace,
    CloseFind,
    FindStep(bool),
    ReplaceOne,
    ReplaceAll,
    ZoomBy(f32),
    ZoomReset,
    Wrap,
    Mono,
    KeepMine,
    Reload,
    /// The tab formatted or as its text (Ctrl+E).
    ToggleView,
    /// Back to the tab a link was followed from (Alt+Left).
    Back,
    /// The tab's file read again if another program changed it (F5).
    Reread,
    /// The sidebar shown or hidden (Ctrl+Shift+L).
    Sidebar,
    /// A Markdown tab as both views, its text and its page side by side (Ctrl+Shift+E), or back to its text.
    ToggleBoth,
    /// The tab into the other tab group, splitting the window if it is not yet (Ctrl+\, right-click > Open to the side).
    ToSide(usize),
    /// The divider between the tab groups moved (the left group's share of the width).
    Ratio(f32),
    /// The Draw switch (Ctrl+Shift+D): the pen draws on a page, or points.
    Draw,
    /// "Draw with finger" on or off.
    Finger,
    /// The page's ink a step back (Ctrl+Z) or forward again (`true`: Ctrl+Shift+Z, Ctrl+Y).
    InkUndo(bool),
    /// The page's paper.
    Paper(ink::Paper),
    /// Pictures from files onto the page (the file chooser).
    InsertPicture,
    /// The Edit menu's entries that work on the tab in front as their keys do.
    Edit(Edit),
    /// All of a formatted page's text selected, what is selected there copied, or let go (Esc).
    SelectPage,
    CopyPage,
    Unselect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Undo,
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// How a tab's page is drawn on: not at all; a page (its ink in its container); or, with the Draw switch on, a note not drawn
/// on yet, laid out as a page already and a page from its first drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InkMode {
    Off,
    Page,
    Fresh,
}

/// A picture for the page: a file, or one pasted.
enum PictureFrom {
    File(PathBuf),
    Pasted(Arc<egui::ColorImage>),
}

/// What is selected on a formatted page: the tab, its text's generation, and the selection. There is one in the window at most.
struct Selected {
    tab: u64,
    generation: u64,
    sel: select::Selection,
}

/// A tab being dragged by its title (its id): dropped at the window's right edge, or on the other group, it goes there.
struct TabDrag(u64);

/// A Markdown tab's page: the text's generation it was made from, its blocks, and where each top-level block begins in the
/// text (in characters).
struct Parsed {
    id: u64,
    generation: u64,
    blocks: Vec<md::Block>,
    marks: Vec<usize>,
    /// Each top-level block's source, hashed (a page finds its blocks again by these, ink.rs).
    hashes: Vec<u64>,
}

/// Both views of a tab, as they were drawn last frame: where each top-level block begins on either side and how tall each side
/// is (from the top of its scroll area), how far each was scrolled, and where the text is to be scrolled next frame (the page
/// was scrolled). The side scrolled by hand leads; the other follows, block by block.
#[derive(Default)]
struct Twin {
    text: Vec<f32>,
    text_h: f32,
    page: Vec<f32>,
    page_h: f32,
    text_off: f32,
    page_off: f32,
    text_to: Option<f32>,
    synced: bool,
}

/// What the text box drew: how far it is scrolled, how tall its text is, and where each asked-for character's line is (all from
/// the top of its scroll area).
#[derive(Default)]
struct Drawn {
    offset: f32,
    height: f32,
    ys: Vec<f32>,
}

/// Find (Ctrl+F) and replace (Ctrl+H), in the tab in front: a box at the top right of the text, as VS Code has it. Letters
/// match in either case.
struct FindBar {
    query: String,
    with: String,
    /// The Replace row shown (the chevron, or Ctrl+H).
    replace: bool,
    hits: Vec<find::Match>,
    current: usize,
    /// What `hits` were found for: the tab, its text's generation and the query.
    key: Option<(u64, u64, String)>,
    /// Where the next search starts (after a replacement), instead of the cursor.
    from: Option<usize>,
    /// How many matches the formatted page drew last frame (a Markdown tab shown formatted counts these, not the text's).
    page_hits: usize,
    focus: bool,
    jump: bool,
}

/// What the file chooser answered.
enum Picked {
    Open(Vec<PathBuf>),
    SaveAs(u64, PathBuf),
    /// Pictures for tab (id)'s page.
    Pictures(u64, Vec<PathBuf>),
    Failed(String),
}

/// The cache's writer: a thread asleep until it is given a job.
struct Saver {
    tx: Option<mpsc::Sender<cache::Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    failed: Arc<Mutex<Option<String>>>,
}

impl Saver {
    fn start(store: Store, ctx: egui::Context) -> Saver {
        let (tx, rx) = mpsc::channel::<cache::Job>();
        let failed = Arc::new(Mutex::new(None));
        let f = failed.clone();
        let thread = std::thread::Builder::new()
            .name("notes-cache".into())
            .spawn(move || {
                for job in rx {
                    if let Err(e) = store.apply(&job) {
                        *f.lock().unwrap() = Some(e.to_string());
                        ctx.request_repaint();
                    }
                }
            })
            .ok();
        Saver { tx: Some(tx), thread, failed }
    }

    fn send(&self, job: cache::Job) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }

    fn failed(&self) -> Option<String> {
        self.failed.lock().unwrap().take()
    }

    /// Returns once every job given is written.
    fn finish(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The window in front, also when it is minimized, once another start handed its files over. A Wayland window cannot raise
/// itself, so Yggdrasil's compositor is asked, on a thread (it answers over a socket); the window's own request is for other
/// desktops.
fn to_front(ctx: &egui::Context) {
    ctx.send_viewport_cmd(ViewportCommand::Focus);
    std::thread::spawn(|| {
        if let Some(d) = yggdrasil_wm::Desk::detect() {
            d.focus_class(APP_ID);
        }
    });
}

struct App {
    s: Session,
    /// Recent, the pins and the Notes folder (library.rs), and the sidebar that shows them.
    lib: library::Library,
    side: sidebar::Sidebar,
    saver: Saver,
    keeper: keeper::Keeper,
    /// The session or the person ended Notes by a signal.
    told_to_end: Arc<AtomicBool>,
    /// The window is closing and everything is being written.
    ending: Arc<AtomicBool>,
    _instance: Option<instance::Guard>,
    /// Where the text (or the formatted page) was drawn last frame: Find's box sits at its top right.
    text_rect: egui::Rect,
    /// Files other starts of Notes handed over, one list per start.
    inbox: Arc<Mutex<Vec<Vec<PathBuf>>>>,
    picked: Arc<Mutex<Option<Picked>>>,
    picking: bool,
    /// The desktop's file chooser (the tests have their own).
    choose: fn(files::Choose) -> Result<Vec<PathBuf>, String>,
    dark: bool,
    accent: Option<[u8; 3]>,
    find: Option<FindBar>,
    note: Option<(String, Instant)>,
    had_focus: bool,
    focus_editor: bool,
    title: String,
    seen_rev: u64,
    last_change: Instant,
    pending_since: Option<Instant>,
    /// Input held for the next frame (`split_input`).
    held: Vec<egui::Event>,
    /// The formatted pages of the tabs shown.
    pages: Vec<Parsed>,
    /// Both views of the tabs shown that way, by tab id.
    twins: HashMap<u64, Twin>,
    /// The editors of the tabs whose text is large, by tab id (the others have egui's text box).
    large: HashMap<u64, large::Editor>,
    /// What is selected on a page, and whether it is to be copied as the page is drawn.
    selected: Option<Selected>,
    copy_page: bool,
    /// The heading a link asked for, and until when the page keeps scrolling to it (pictures load a moment after the page and
    /// push it down).
    anchor: Option<String>,
    anchor_until: Option<Instant>,
    /// The tabs links were followed from, the last one last (Alt+Left goes back to it).
    back: Vec<u64>,
    /// The drawing tools chosen, each shown tab's drawing as it goes, the pen, and a finger told from it.
    tools: canvas::Tools,
    canvases: HashMap<u64, canvas::Canvas>,
    pen: pen::Pen,
    touches: touch::Touches,
    /// The pen went to the window's frame (`take_pen`).
    on_frame: bool,
    /// How tall the drawing tools were with the chosen tool's options.
    bar_height: f32,
    /// The system's font now (a new page is made in it), read again when the font settings change.
    font: Option<(u64, String)>,
}

impl App {
    fn new(ctx: &egui::Context, store: Store, s: Session, lib: library::Library, first: Option<instance::First>) -> App {
        // Ctrl+plus and minus size the text, not the whole window
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let inbox: Arc<Mutex<Vec<Vec<PathBuf>>>> = Arc::default();
        let instance = first.map(|f| {
            let (inbox, ctx) = (inbox.clone(), ctx.clone());
            f.serve(move |files| {
                inbox.lock().unwrap().push(files);
                ctx.request_repaint();
            })
        });
        App {
            saver: Saver::start(store, ctx.clone()),
            keeper: keeper::Keeper::start(ctx.clone()),
            told_to_end: Arc::default(),
            ending: Arc::default(),
            seen_rev: s.rev(),
            s,
            lib,
            side: sidebar::Sidebar::new(false),
            _instance: instance,
            inbox,
            text_rect: egui::Rect::NOTHING,
            picked: Arc::default(),
            picking: false,
            choose: files::choose,
            dark: true,
            accent: None,
            find: None,
            note: None,
            had_focus: false,
            focus_editor: true,
            title: String::new(),
            last_change: Instant::now(),
            pending_since: None,
            held: Vec::new(),
            pages: Vec::new(),
            twins: HashMap::new(),
            large: HashMap::new(),
            selected: None,
            copy_page: false,
            anchor: None,
            anchor_until: None,
            back: Vec::new(),
            tools: canvas::Tools::default(),
            canvases: HashMap::new(),
            pen: pen::Pen::default(),
            touches: touch::Touches::default(),
            on_frame: false,
            bar_height: 0.0,
            font: None,
        }
    }

    /// This frame's input, with what came in since the last frame before it. A key that acts on the window (a new tab, another
    /// tab, save, find) goes first in a frame of its own, and what follows it waits for the next frame: the keys act before the
    /// text box reads the frame's input, so without the cut, letters typed just before Ctrl+T would land in the new tab, and
    /// two Ctrl+T in one frame would open one tab.
    fn split_input(&mut self, events: &mut Vec<egui::Event>) {
        if !self.held.is_empty() {
            events.splice(0..0, std::mem::take(&mut self.held));
        }
        if let Some(cut) = frame_cut(events) {
            self.held = events.split_off(cut);
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), Instant::now()));
    }

    /// A file this start or another one names: its tab, or for `FILE#heading` its page at that heading.
    fn open_named(&mut self, named: &Path) {
        let Some((file, heading)) = page::file_and_heading(named) else {
            self.open(named);
            return;
        };
        if self.open(&file) && self.has_views(self.s.active) && !mtzy::is_plain(&file) {
            let i = self.s.active;
            if !self.s.tabs[i].formatted && !self.s.tabs[i].both {
                self.s.toggle_formatted(i);
            }
            (self.anchor, self.anchor_until) = (Some(heading), None);
        }
    }

    /// `path` in a tab, in front; false (and why, in the status bar) when it cannot be opened.
    fn open(&mut self, path: &Path) -> bool {
        // a note closed while its drawing could not be written: it opens with what is in memory still
        let note = mtzy::is_container(path).then(|| mtzy::note_of(path).ok()).flatten().unwrap_or_else(|| path.to_path_buf());
        let _ = self.keeper.flush(&note);
        // (a heading still to be scrolled to is of the file opened before)
        (self.anchor, self.anchor_until) = (None, None);
        let tabs: Vec<u64> = self.s.tabs.iter().map(|t| t.id).collect();
        match self.s.open(path) {
            Ok(()) => {
                let t = &mut self.s.tabs[self.s.active];
                if let Some(sheet) = self.keeper.unwritten(&note).filter(|_| !tabs.contains(&t.id)) {
                    (t.sheet, t.ink_error, t.ink_failed, t.formatted) = (Some(sheet), None, true, true);
                }
                self.focus_editor = true;
                self.remember(path);
            }
            Err(e) => {
                self.say(e);
                return false;
            }
        }
        true
    }

    /// A file opened (or saved) here goes first in the sidebar's Recent.
    fn remember(&mut self, path: &Path) {
        if path.is_file() {
            if let Err(e) = self.lib.opened(path, sidebar::now_secs()) {
                self.say(library::unlisted(e));
            }
            self.side.stale = true;
        }
    }

    fn save_to(&mut self, i: usize, path: PathBuf) {
        // (what was drawn before belongs to the old file as well)
        self.hand_pages();
        let (crlf, bom) = (self.s.tabs[i].crlf, self.s.tabs[i].bom);
        match files::save(&path, &self.s.tabs[i].text, crlf, bom) {
            Ok(stamp) => {
                self.s.saved(i, path.clone(), stamp);
                self.remember(&path);
                self.say("Saved");
            }
            Err(e) => self.say(e),
        }
    }

    /// The file chooser, on a thread of its own so the window keeps drawing: files to open, or where to save tab `save`.
    fn pick(&mut self, ctx: &egui::Context, save: Option<usize>) {
        if self.picking {
            return;
        }
        self.picking = true;
        let save = save.map(|i| {
            let t = &self.s.tabs[i];
            let name = t.path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
            (
                t.id,
                name.unwrap_or_else(|| files::suggested_name(&t.title())),
                t.path.as_deref().and_then(Path::parent).map(Path::to_path_buf),
            )
        });
        let (slot, choose, ctx) = (self.picked.clone(), self.choose, ctx.clone());
        std::thread::spawn(move || {
            let answer = match &save {
                Some((id, name, folder)) => choose(files::Choose::Save(name, folder.as_deref())).map(|p| match p.into_iter().next() {
                    Some(p) => Picked::SaveAs(*id, p),
                    None => Picked::Open(vec![]),
                }),
                None => choose(files::Choose::Open).map(Picked::Open),
            };
            *slot.lock().unwrap() = Some(answer.unwrap_or_else(Picked::Failed));
            ctx.request_repaint();
        });
    }

    /// Files handed over by other starts of Notes, and the file chooser's answer.
    fn intake(&mut self, ctx: &egui::Context) {
        let handed = std::mem::take(&mut *self.inbox.lock().unwrap());
        for files in handed {
            for f in files {
                self.open_named(&f);
            }
            to_front(ctx);
        }
        let Some(picked) = self.picked.lock().unwrap().take() else { return };
        self.picking = false;
        match picked {
            Picked::Open(files) => {
                for f in files {
                    self.open(&f);
                }
            }
            Picked::SaveAs(id, path) => {
                if let Some(i) = self.s.tabs.iter().position(|t| t.id == id) {
                    self.save_to(i, path);
                }
            }
            Picked::Pictures(id, files) => {
                if let Some(i) = self.s.tabs.iter().position(|t| t.id == id) {
                    for f in files {
                        if files::is_picture(&f) {
                            self.add_picture(i, PictureFrom::File(f), None);
                        } else {
                            let name = f.file_name().unwrap_or_default().to_string_lossy();
                            self.say(format!("Couldn't add {name}. Choose a PNG, JPEG, GIF, WebP or SVG picture."));
                        }
                    }
                }
            }
            Picked::Failed(e) => self.say(e),
        }
    }

    fn keys(&self, ctx: &egui::Context) -> Vec<Act> {
        let (cmd, cs, ctrl) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::CTRL);
        let active = self.s.active;
        let find_open = self.find.is_some();
        let can_go_back = !self.back.is_empty();
        let ink_keys = self.ink_keys(ctx);
        let can_draw = self.can_draw(active);
        // a page's text has the keys that no text box and no dialog takes
        let page_keys = !ctx.text_edit_focused() && self.side.dialog.is_none();
        let selects = page_keys && self.can_select(active);
        let unselects = page_keys && self.selected.is_some() && !egui::Popup::is_any_open(ctx);
        let mut acts: Vec<Act> = ctx.input_mut(|i| {
            // the ones with Shift (or Alt) first: Ctrl+S would also take Ctrl+Shift+S
            [
                (find_open && i.consume_key(ctrl | Modifiers::ALT, Key::Enter), Act::ReplaceAll),
                (i.consume_key(cs, Key::S), Act::SaveAs),
                (i.consume_key(cs, Key::T), Act::Reopen),
                (i.consume_key(cs, Key::W), Act::CloseWindow),
                (i.consume_key(cs, Key::L), Act::Sidebar),
                (i.consume_key(cs, Key::E), Act::ToggleBoth),
                (can_draw && i.consume_key(cs, Key::D), Act::Draw),
                (ink_keys && (i.consume_key(cs, Key::Z) || i.consume_key(cmd, Key::Y)), Act::InkUndo(true)),
                (ink_keys && i.consume_key(cmd, Key::Z), Act::InkUndo(false)),
                (i.consume_key(ctrl | Modifiers::SHIFT, Key::Tab), Act::Cycle(false)),
                (i.consume_key(Modifiers::SHIFT, Key::F3), Act::FindStep(false)),
                (i.consume_key(cmd, Key::N) | i.consume_key(cmd, Key::T), Act::New),
                (i.consume_key(cmd, Key::W), Act::Close(active)),
                (i.consume_key(cmd, Key::S), Act::Save),
                (i.consume_key(cmd, Key::O), Act::Open),
                (i.consume_key(cmd, Key::F), Act::Find),
                (i.consume_key(cmd, Key::H), Act::Replace),
                (i.consume_key(ctrl, Key::Tab) | i.consume_key(ctrl, Key::PageDown), Act::Cycle(true)),
                (i.consume_key(ctrl, Key::PageUp), Act::Cycle(false)),
                (i.consume_key(Modifiers::NONE, Key::F3), Act::FindStep(true)),
                (i.consume_key(cmd, Key::Plus) | i.consume_key(cmd, Key::Equals), Act::ZoomBy(1.1)),
                (i.consume_key(cmd, Key::Minus), Act::ZoomBy(1.0 / 1.1)),
                (i.consume_key(cmd, Key::Num0), Act::ZoomReset),
                (i.consume_key(Modifiers::ALT, Key::Z), Act::Wrap),
                (i.consume_key(cmd, Key::E), Act::ToggleView),
                (i.consume_key(cmd, Key::Backslash), Act::ToSide(active)),
                (can_go_back && i.consume_key(Modifiers::ALT, Key::ArrowLeft), Act::Back),
                (i.consume_key(Modifiers::NONE, Key::F5), Act::Reread),
                (find_open && i.consume_key(Modifiers::NONE, Key::Escape), Act::CloseFind),
                (selects && i.consume_key(cmd, Key::A), Act::SelectPage),
                // (whatever is selected once the page is drawn: a slow frame has Ctrl+A and Ctrl+C)
                (page_keys && i.events.iter().any(|e| matches!(e, egui::Event::Copy)), Act::CopyPage),
                (unselects && i.consume_key(Modifiers::NONE, Key::Escape), Act::Unselect),
            ]
            .into_iter()
            .filter_map(|(pressed, a)| pressed.then_some(a))
            .collect()
        });
        // Ctrl+wheel and a pinch size the text too
        let pinch = ctx.input(|i| i.zoom_delta());
        if pinch != 1.0 {
            acts.push(Act::ZoomBy(pinch));
        }
        acts
    }

    fn act(&mut self, ctx: &egui::Context, a: Act, now: Instant) {
        let i = self.s.active;
        match a {
            Act::New => {
                self.s.new_tab();
                self.focus_editor = true;
            }
            Act::Close(t) => {
                self.lift_pens(Some(t));
                let asks = |app: &App| app.s.tabs.get(t).is_some_and(|t| t.notice == Some(Notice::Changed));
                let asked = asks(self);
                self.settle_tab(t);
                if !asked && asks(self) {
                    // (not written, as its file was changed meanwhile: it stays and asks, and closes when told again)
                    self.s.activate(t);
                } else {
                    self.s.close(t, now);
                }
                self.focus_editor = true;
            }
            Act::Activate(t) => {
                self.s.activate(t);
                // (a press on its page, beside its text, is at work there)
                self.focus_editor = self.selected.as_ref().is_none_or(|s| s.tab != self.s.tabs[self.s.active].id);
            }
            Act::Cycle(forward) => {
                self.s.cycle(forward);
                self.focus_editor = true;
            }
            Act::Reopen => self.focus_editor |= self.s.undo_close(),
            Act::Open => self.pick(ctx, None),
            Act::Save => match self.s.tabs[i].path.clone() {
                // (changed by another program and not said yet: the tab's bar asks first)
                Some(_) if self.s.tabs[i].notice != Some(Notice::Changed) && self.s.before_write(i) == Some(Notice::Changed) => {}
                Some(p) => self.save_to(i, p),
                None => self.pick(ctx, Some(i)),
            },
            Act::SaveAs => self.pick(ctx, Some(i)),
            Act::CloseWindow => ctx.send_viewport_cmd(ViewportCommand::Close),
            Act::Find | Act::Replace => self.open_find(a == Act::Replace),
            Act::CloseFind => {
                // the editor takes the keyboard back with the current match selected
                if let Some(m) = self.find.take().and_then(|f| f.hits.get(f.current).cloned()) {
                    let t = &mut self.s.tabs[i];
                    if m.chars.end <= t.text.chars().count() {
                        t.cursor = [m.chars.end, m.chars.start];
                        t.restore_view = true;
                    }
                }
                self.focus_editor = true;
            }
            Act::FindStep(forward) => match &mut self.find {
                Some(f) if find_count(f, self.s.tabs[i].formatted) > 0 => {
                    f.current = find::step(f.current, find_count(f, self.s.tabs[i].formatted), forward);
                    f.jump = true;
                }
                Some(_) => {}
                None => self.open_find(false),
            },
            Act::ReplaceOne | Act::ReplaceAll if self.s.tabs[i].formatted => {
                // replacing works in the text: the tab shows it, and Replace all goes ahead there
                self.act(ctx, Act::ToggleView, now);
                self.say("Switched to the source to replace text. Press Ctrl+E to go back to the page.");
                if a == Act::ReplaceAll {
                    self.replace_all();
                }
            }
            Act::ReplaceOne => self.replace_one(),
            Act::ReplaceAll => self.replace_all(),
            Act::ZoomBy(f) => self.s.set_font_size(self.s.font_size * f),
            Act::ZoomReset => self.s.set_font_size(DEFAULT_FONT_SIZE),
            Act::Wrap => self.s.toggle_wrap(),
            Act::Mono => self.s.toggle_mono(),
            Act::KeepMine => self.s.keep_mine(i),
            Act::Reload => {
                if let Err(e) = self.s.reload(i) {
                    self.say(e);
                }
            }
            Act::ToggleView | Act::ToggleBoth => {
                if a == Act::ToggleView {
                    self.s.toggle_formatted(i);
                } else if self.has_views(i) {
                    self.s.toggle_both(i);
                } else {
                    return;
                }
                self.focus_editor = !self.s.tabs[i].formatted;
                if let Some(f) = &mut self.find {
                    // the matches are counted again in the view now shown
                    (f.key, f.current, f.page_hits, f.jump) = (None, 0, 0, true);
                }
            }
            Act::ToSide(t) => {
                self.s.send_aside(t);
                self.focus_editor = true;
            }
            Act::Ratio(r) => self.s.set_ratio(r),
            Act::Back => {
                while let Some(id) = self.back.pop() {
                    if let Some(t) = self.s.tabs.iter().position(|t| t.id == id) {
                        self.s.activate(t);
                        break;
                    }
                }
            }
            Act::Reread => self.s.check_files(),
            Act::Draw => {
                if self.lib.data.draw {
                    self.lift_pens(None);
                }
                self.lib.data.draw = !self.lib.data.draw;
                let r = self.lib.save();
                self.kept_setting(r);
            }
            Act::Finger => {
                self.lib.data.finger = !self.lib.data.finger;
                let r = self.lib.save();
                self.kept_setting(r);
            }
            Act::InkUndo(redo) => {
                let id = self.s.tabs[i].id;
                if let Some(cv) = self.canvases.get_mut(&id) {
                    cv.forget();
                }
                if let Some(sh) = self.s.tabs[i].sheet.as_mut() {
                    if if redo { sh.redo() } else { sh.undo() } {
                        self.s.ink_changed(i);
                    }
                }
            }
            Act::Paper(p) => {
                if let Some(sh) = self.s.tabs[i].sheet.as_mut() {
                    if sh.paper != p {
                        sh.paper = p;
                        self.s.ink_changed(i);
                    }
                }
            }
            Act::InsertPicture => self.pick_pictures(ctx),
            Act::Edit(e) => self.edit(ctx, e, now),
            Act::SelectPage => {
                let t = &self.s.tabs[i];
                self.selected = Some(Selected { tab: t.id, generation: t.generation, sel: select::Selection::all() });
            }
            Act::CopyPage => self.copy_page = true,
            Act::Unselect => self.selected = None,
            Act::Sidebar => {
                self.side.open = !self.side.open;
                self.side.stale = true;
                if let Err(e) = self.lib.set_open(self.side.open) {
                    self.say(library::unlisted(e));
                }
            }
        }
    }

    /// A link on the formatted page: a heading on it, a web page (the browser), another Markdown or text file (a tab of its
    /// own; Alt+Left comes back), or another file (its own program).
    fn follow(&mut self, url: &str) {
        let t = &self.s.tabs[self.s.active];
        let (from, dir) = (t.id, t.path.as_deref().and_then(Path::parent).map(Path::to_path_buf));
        match page::resolve(dir.as_deref(), url) {
            page::Target::Anchor(a) => (self.anchor, self.anchor_until) = (Some(a), None),
            page::Target::Web(u) => page::open_external(&u),
            page::Target::File(p, frag) if p.is_file() && page::readable_here(&p) => {
                self.open(&p);
                if self.s.tabs[self.s.active].id != from {
                    self.back.push(from);
                }
                (self.anchor, self.anchor_until) = (frag, None);
            }
            page::Target::File(p, _) => {
                // (it may be a drawing, or beside one)
                self.keep_pages(None);
                page::open_external(&p.to_string_lossy())
            }
            page::Target::Missing(p) => self.say(format!("Couldn't find {p}")),
        }
    }

    /// An entry of the Edit menu. In the text it is its key, given to the text box in the next frame: the press on the menu took
    /// the keyboard and the selection from it, and both are put back first. A formatted page has its ink, and room for a picture.
    fn edit(&mut self, ctx: &egui::Context, e: Edit, now: Instant) {
        let t = &mut self.s.tabs[self.s.active];
        let formatted = t.formatted;
        if !formatted {
            t.restore_view = true;
            self.focus_editor = true;
            self.selected = None;
        }
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        match e {
            // (only the window can read the clipboard: it gives what is on it as Ctrl+V does)
            Edit::Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
            Edit::Undo if formatted => self.act(ctx, Act::InkUndo(false), now),
            Edit::Undo => self.held.push(key(Key::Z)),
            Edit::Cut => self.held.push(egui::Event::Cut),
            Edit::Copy => self.held.push(egui::Event::Copy),
            Edit::SelectAll => self.held.push(key(Key::A)),
        }
    }

    fn open_find(&mut self, replace: bool) {
        let t = &self.s.tabs[self.s.active];
        let (a, b) = (t.cursor[0].min(t.cursor[1]), t.cursor[0].max(t.cursor[1]));
        // a selection of a few words on one line is what is looked for
        let picked: String = if b > a && b - a <= 200 { t.text.chars().skip(a).take(b - a).collect() } else { String::new() };
        let f = self.find.get_or_insert_with(|| FindBar {
            query: String::new(),
            with: String::new(),
            replace,
            hits: vec![],
            current: 0,
            key: None,
            from: None,
            page_hits: 0,
            focus: true,
            jump: true,
        });
        if !picked.is_empty() && !picked.contains('\n') {
            f.query = picked;
        }
        // Ctrl+H opens the Replace row; Ctrl+F leaves it as it is
        f.replace |= replace;
        f.focus = true;
        f.jump = true;
    }

    fn replace_one(&mut self) {
        let i = self.s.active;
        let Some(f) = &mut self.find else { return };
        let Some(m) = f.hits.get(f.current) else { return };
        let Some((text, next)) = find::replace_one(&self.s.tabs[i].text, m, &f.with) else { return };
        f.from = Some(next);
        f.jump = true;
        self.s.set_text(i, text);
    }

    fn replace_all(&mut self) {
        let i = self.s.active;
        let Some(f) = &self.find else { return };
        let (text, n) = find::replace_all(&self.s.tabs[i].text, &f.query, &f.with);
        if n > 0 {
            self.s.set_text(i, text);
        }
        self.say(match n {
            0 => "Nothing to replace".into(),
            1 => "Replaced 1 match".into(),
            n => format!("Replaced {} matches", group(n)),
        });
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        // with the Draw switch on, a picture pasted onto a page goes on it (anything else pasted is plain text, as ever)
        let drawing = self.lib.data.draw && self.can_draw(self.s.active) && !self.s.tabs[self.s.active].both;
        if drawing {
            let pasted: Vec<Arc<egui::ColorImage>> = ctx.input_mut(|i| {
                let mut out = vec![];
                i.events.retain(|e| match e {
                    egui::Event::PasteImage(img) => {
                        out.push(img.clone());
                        false
                    }
                    _ => true,
                });
                out
            });
            for img in pasted {
                self.add_picture(self.s.active, PictureFrom::Pasted(img), None);
            }
        }
        ctx.input_mut(|i| clean::clean_events(&mut i.events));
        for a in self.keys(&ctx) {
            self.act(&ctx, a, now);
        }
        self.intake(&ctx);
        // files dropped on the window open in tabs
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        let at = ctx.input(|i| i.pointer.hover_pos());
        for p in dropped {
            // a picture dropped on a page while drawing goes on it, where it was dropped
            if self.lib.data.draw && self.can_draw(self.s.active) && files::is_picture(&p) {
                self.add_picture(self.s.active, PictureFrom::File(p), at);
            } else {
                self.open(&p);
            }
        }
        if let Some(e) = self.saver.failed() {
            self.s.rewrite_all();
            self.say(format!("Couldn't save your tabs: {e}"));
        }
        // back in front: files another program changed meanwhile
        let focused = ctx.input(|i| i.focused);
        if focused && !self.had_focus {
            self.s.check_files();
            self.side.stale = true;
        }
        self.had_focus = focused;
        self.s.expire(now);

        let pal = theme::palette_for(self.dark, self.accent);
        let mut acts = vec![];
        let strip = self.tab_strip(ui, &pal, &mut acts);
        self.menu_bar(ui, &pal, &mut acts);
        self.draw_bar(ui, &pal, &mut acts);
        self.status_bar(ui, &pal);
        // beside the text, under the menus: a tab's notice and the Undo bar stay over the text
        let side = self.sidebar(ui, &pal);
        self.notice_bar(ui, &pal, &mut acts);
        self.undo_bar(ui, &pal, &mut acts);
        if !acts.is_empty() {
            for a in acts {
                self.act(&ctx, a, now);
            }
            // the bars above were drawn before the change
            ctx.request_repaint();
        }
        if !side.is_empty() {
            for a in side {
                self.side_act(a);
            }
            ctx.request_repaint();
        }
        self.find_hits();
        let acts = self.panes(ui, &pal);
        if !acts.is_empty() {
            for a in acts {
                self.act(&ctx, a, now);
            }
            ctx.request_repaint();
        }
        // Find's box over the text's top right corner, drawn after the text so it lies on top
        let mut acts = vec![];
        self.find_box(&ctx, &pal, &mut acts);
        if !acts.is_empty() {
            for a in acts {
                self.act(&ctx, a, now);
            }
            ctx.request_repaint();
        }
        if let Some(a) = self.dialog(&ctx, &pal) {
            self.side_act(a);
            ctx.request_repaint();
        }
        chrome::outline(&ctx, &pal);
        self.window_title(&ctx);
        self.take_pen(&ctx, strip);
        self.schedule(&ctx, now);
    }

    /// The pen is read by Notes (pen.rs) while a page with the Draw switch on shows, and is the desktop's pointer otherwise.
    /// So it is over the window's title strip and edges: only the pointer moves and resizes a window.
    fn take_pen(&mut self, ctx: &egui::Context, strip: egui::Rect) {
        let page = self.lib.data.draw && self.s.shown().into_iter().any(|i| self.can_draw(i));
        // (no pointer at all: as it was, the desktop's comes a moment after Notes let go)
        if let Some(p) = ctx.input(|i| i.pointer.hover_pos()) {
            let frame = strip.contains(p) || !ctx.content_rect().shrink(FRAME_EDGE).contains(p);
            self.on_frame = frame && (self.on_frame || self.pen.in_hand().near);
        }
        self.pen.take(page && !self.on_frame, ctx);
        self.pen.look(ctx.output(|o| o.cursor_icon));
    }

    /// The top strip: the tabs (when the window is split, each group has its own bar over its side, and the strip names the
    /// tab in front), the window's drag area and its buttons. Its place.
    fn tab_strip(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) -> egui::Rect {
        let strip = Frame::new().fill(pal.strip).inner_margin(Margin { left: 8, right: 8, top: 5, bottom: 0 });
        let shown = egui::Panel::top("tabs").frame(strip).show(ui, |ui| {
            ui.horizontal(|ui| {
                chrome::strip_start(ui, pal);
                let room = (ui.available_width() - chrome::end_width(ui) - 40.0).max(80.0);
                if self.s.split.is_some() {
                    let t = &self.s.tabs[self.s.active];
                    ui.add_space(4.0);
                    ui.label(RichText::new(short(&t.title(), 60)).color(pal.dim));
                } else {
                    self.tab_row(ui, pal, None, room, acts);
                }
                chrome::strip_end(ui, pal);
            });
        });
        shown.response.rect
    }

    /// A row of tabs and the New tab button: every tab, or those of one group (`Some(true)`: the right one).
    fn tab_row(&self, ui: &mut egui::Ui, pal: &Palette, group: Option<bool>, room: f32, acts: &mut Vec<Act>) {
        let split = self.s.split.is_some();
        let shown = group.and_then(|g| self.s.shown_in(g)).unwrap_or(self.s.active);
        ScrollArea::horizontal()
            .id_salt(("tab-strip", group))
            .max_width(room)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let mine = |t: &session::Tab| group.is_none_or(|g| t.right == g);
                    // a tab can go to the other side when its group keeps a tab, or the window is split already
                    let mates = self.s.tabs.iter().filter(|t| mine(t)).count();
                    let side = if split { Some("Move to the other side") } else { (mates > 1).then_some("Open to the side") };
                    for (i, t) in self.s.tabs.iter().enumerate().filter(|(_, t)| mine(t)) {
                        tab_button(ui, pal, t, i == shown, i, side, acts);
                    }
                    let plus = ui.add(Button::new(RichText::new("+").size(17.0)).frame(false));
                    if plus.on_hover_text("New tab (Ctrl+T)").accessible_name("New tab").clicked() {
                        // a new tab goes into the group in front: this one first
                        if shown != self.s.active {
                            acts.push(Act::Activate(shown));
                        }
                        acts.push(Act::New);
                    }
                });
            });
    }

    /// A Markdown or `.txt` tab (or one shown formatted) has its views: formatted (a `.txt` as its paragraphs, plain), source and
    /// both.
    fn has_views(&self, i: usize) -> bool {
        let t = &self.s.tabs[i];
        t.formatted || t.both || t.path.as_deref().is_some_and(mtzy::drawable)
    }

    fn menu_bar(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let (active, wrap, mono, closed) = (self.s.active, self.s.wrap, self.s.mono, self.s.closed.is_some());
        let t = &self.s.tabs[active];
        let (formatted, both) = (t.formatted, t.both);
        // the switch shows on Markdown tabs (and on any tab shown formatted), as plain text has no other look
        let switch = self.has_views(active);
        // to the side: when the tab's group keeps a tab, or the window is split already
        let side = match self.s.split {
            Some(_) => Some("Move to the other side"),
            None => (self.s.tabs.len() > 1).then_some("Open to the side"),
        };
        let back = !self.back.is_empty();
        let side_open = self.side.open;
        let (can_draw, drawing, finger) = (self.can_draw(active), self.lib.data.draw, self.lib.data.finger);
        let ink_undo = t.sheet.as_ref().is_some_and(|s| s.can_undo());
        let (can_select, selected) = (self.can_select(active), self.selected.as_ref().is_some_and(|s| s.tab == t.id));
        egui::Panel::top("menus").frame(Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(6, 3))).show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                if sidebar::toggle_button(ui, pal, side_open).clicked() {
                    acts.push(Act::Sidebar);
                }
                ui.menu_button("File", |ui| {
                    item(ui, acts, "New tab", "Ctrl+N", Act::New);
                    item(ui, acts, "Open…", "Ctrl+O", Act::Open);
                    item(ui, acts, "Save", "Ctrl+S", Act::Save);
                    item(ui, acts, "Save as…", "Ctrl+Shift+S", Act::SaveAs);
                    ui.separator();
                    item(ui, acts, "Close tab", "Ctrl+W", Act::Close(active));
                    if closed {
                        item(ui, acts, "Reopen closed tab", "Ctrl+Shift+T", Act::Reopen);
                    }
                    item(ui, acts, "Close window", "Ctrl+Shift+W", Act::CloseWindow);
                });
                ui.menu_button("Edit", |ui| {
                    // a formatted page shows only what works there: its text is not edited, and not selected while it is drawn on
                    let (undo, picture) = (!formatted || ink_undo, formatted && can_draw && drawing);
                    if undo {
                        item(ui, acts, "Undo", "Ctrl+Z", Act::Edit(Edit::Undo));
                    }
                    if picture {
                        item(ui, acts, "Paste picture", "Ctrl+V", Act::Edit(Edit::Paste));
                    }
                    if !formatted {
                        item(ui, acts, "Cut", "Ctrl+X", Act::Edit(Edit::Cut));
                    }
                    // in both views the text's, but for a selection on the page
                    if selected {
                        item(ui, acts, "Copy", "Ctrl+C", Act::CopyPage);
                    } else if !formatted {
                        item(ui, acts, "Copy", "Ctrl+C", Act::Edit(Edit::Copy));
                    }
                    if !formatted {
                        item(ui, acts, "Paste", "Ctrl+V", Act::Edit(Edit::Paste));
                        item(ui, acts, "Select all", "Ctrl+A", Act::Edit(Edit::SelectAll));
                    } else if can_select {
                        item(ui, acts, "Select all", "Ctrl+A", Act::SelectPage);
                    }
                    ui.separator();
                    item(ui, acts, "Find", "Ctrl+F", Act::Find);
                    item(ui, acts, "Find next", "F3", Act::FindStep(true));
                    item(ui, acts, "Find previous", "Shift+F3", Act::FindStep(false));
                    item(ui, acts, "Replace", "Ctrl+H", Act::Replace);
                });
                ui.menu_button("View", |ui| {
                    item(ui, acts, "Zoom in", "Ctrl+Plus", Act::ZoomBy(1.1));
                    item(ui, acts, "Zoom out", "Ctrl+Minus", Act::ZoomBy(1.0 / 1.1));
                    item(ui, acts, "Default zoom", "Ctrl+0", Act::ZoomReset);
                    ui.separator();
                    let mut sb = side_open;
                    if ui.checkbox(&mut sb, "Sidebar (Ctrl+Shift+L)").clicked() {
                        acts.push(Act::Sidebar);
                    }
                    if can_draw {
                        let mut d = drawing;
                        if ui.checkbox(&mut d, "Draw (Ctrl+Shift+D)").clicked() {
                            acts.push(Act::Draw);
                        }
                    }
                    let mut f = finger;
                    if ui.checkbox(&mut f, "Draw with finger").on_hover_text("When this is off, your finger only scrolls").clicked() {
                        acts.push(Act::Finger);
                    }
                    let (mut w, mut m) = (wrap, mono);
                    if ui.checkbox(&mut w, "Word wrap (Alt+Z)").clicked() {
                        acts.push(Act::Wrap);
                    }
                    if ui.checkbox(&mut m, "Monospace font").clicked() {
                        acts.push(Act::Mono);
                    }
                    let mut f = formatted;
                    if ui.checkbox(&mut f, "Formatted Markdown (Ctrl+E)").clicked() {
                        acts.push(Act::ToggleView);
                    }
                    if switch {
                        let mut b = both;
                        if ui.checkbox(&mut b, "Both views (Ctrl+Shift+E)").clicked() {
                            acts.push(Act::ToggleBoth);
                        }
                    }
                    if let Some(label) = side {
                        ui.separator();
                        item(ui, acts, label, "Ctrl+\\", Act::ToSide(active));
                    }
                    if back {
                        ui.separator();
                        item(ui, acts, "Back", "Alt+Left", Act::Back);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if switch {
                        Frame::new().fill(pal.field).corner_radius(7).inner_margin(Margin::same(2)).show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            // right to left: Source first
                            let src = ui.add(Button::selectable(!formatted && !both, "Source"));
                            if src.on_hover_text("Edit the text (Ctrl+E)").clicked() {
                                if both {
                                    acts.push(Act::ToggleBoth);
                                } else if formatted {
                                    acts.push(Act::ToggleView);
                                }
                            }
                            let page = ui.add(Button::selectable(formatted, "Formatted"));
                            if page.on_hover_text("See the text with its formatting (Ctrl+E)").clicked() && !formatted {
                                acts.push(Act::ToggleView);
                            }
                        });
                        // next to the switch: the text and the page side by side
                        let r = ui.add(Button::selectable(both, "Both views"));
                        if r.on_hover_text("See the source and the formatted page side by side (Ctrl+Shift+E)").clicked() {
                            acts.push(Act::ToggleBoth);
                        }
                    }
                    if back
                        && ui
                            .button("‹ Back")
                            .on_hover_text("Go back to the tab with the link (Alt+Left)")
                            .accessible_name("Back")
                            .clicked()
                    {
                        acts.push(Act::Back);
                    }
                });
            });
        });
    }

    fn notice_bar(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let t = &self.s.tabs[self.s.active];
        let Some(n) = t.notice else { return };
        let name = t.title();
        egui::Panel::top("notice").frame(Frame::new().fill(pal.hover).inner_margin(Margin::symmetric(14, 7))).show(ui, |ui| {
            // (where the window is narrow the buttons go below the words)
            ui.horizontal_wrapped(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, pal.amber);
                match n {
                    Notice::Changed => {
                        ui.label(format!("Another app changed {name}. Which version do you want to keep?"));
                        if ui.button("Keep mine").on_hover_text("Keep your text. Saving it replaces the file.").clicked() {
                            acts.push(Act::KeepMine);
                        }
                        if ui.button("Reload").on_hover_text("Show the file as it is now. You'll lose your changes here.").clicked() {
                            acts.push(Act::Reload);
                        }
                    }
                    Notice::Missing => {
                        ui.label(format!("Couldn't find {name}. Your text is still here, and saving it creates the file again."));
                        if ui.button("Keep my text").clicked() {
                            acts.push(Act::KeepMine);
                        }
                    }
                }
            });
        });
    }

    /// Find's matches in the tab's text, found again when the tab, its text or the query changed (the current one is then the
    /// first after the cursor, or after the last replacement).
    fn find_hits(&mut self) {
        let Some(f) = &mut self.find else { return };
        let t = &self.s.tabs[self.s.active];
        let key = (t.id, t.generation, f.query.clone());
        if f.key.as_ref() != Some(&key) {
            f.hits = find::find_all(&t.text, &f.query);
            f.current = find::first_from(&f.hits, f.from.take().unwrap_or(t.cursor[0].min(t.cursor[1])));
            f.key = Some(key);
        }
    }

    /// Find's box, as VS Code has it, at the top right of the text: the chevron that shows or hides the Replace row, the Find
    /// field, "1 of 2" (or "No results"), the previous and next match, and Close; below it the Replace field with Replace and
    /// Replace all. Every button is named for screen readers, and every one is reached with Tab.
    fn find_box(&mut self, ctx: &egui::Context, pal: &Palette, acts: &mut Vec<Act>) {
        let formatted = self.s.tabs[self.s.active].formatted;
        let Some(f) = &mut self.find else { return };
        let count = find_count(f, formatted);
        let area = if self.text_rect.is_positive() { self.text_rect } else { ctx.content_rect() };
        let offset = area.right_top() - ctx.content_rect().right_top() + vec2(-22.0, 6.0);
        egui::Area::new(egui::Id::unique("notes-find")).order(egui::Order::Foreground).anchor(Align2::RIGHT_TOP, offset).show(ctx, |ui| {
            let frame = Frame::new()
                .fill(pal.strip)
                .stroke(egui::Stroke::new(1.0, pal.border))
                .corner_radius(6)
                .inner_margin(Margin::same(5))
                .shadow(ui.style().visuals.popup_shadow);
            frame.show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                ui.horizontal(|ui| {
                    let (glyph, name, tip) = if f.replace {
                        (Glyph::ChevronDown, "Hide replace", "Hide replace")
                    } else {
                        (Glyph::ChevronRight, "Show replace", "Show replace (Ctrl+H)")
                    };
                    if widgets::icon_button(ui, pal, glyph, name, tip).clicked() {
                        f.replace = !f.replace;
                    }
                    let r = ui.add(TextEdit::singleline(&mut f.query).hint_text("Find").desired_width(210.0)).accessible_name("Find");
                    if std::mem::take(&mut f.focus) {
                        r.request_focus();
                    }
                    f.jump |= r.changed();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        acts.push(Act::FindStep(!ui.input(|i| i.modifiers.shift)));
                        f.focus = true;
                    }
                    // a fixed width, so the buttons do not move as the count changes
                    let said = find::count_label(f.current, count);
                    let color = if count == 0 && !f.query.is_empty() { pal.red } else { pal.dim };
                    ui.add_sized(vec2(74.0, 20.0), egui::Label::new(RichText::new(said).size(12.5).color(color)).truncate());
                    ui.add_enabled_ui(count > 0, |ui| {
                        let up = widgets::icon_button(ui, pal, Glyph::ArrowUp, "Previous match", "Previous match (Shift+Enter, Shift+F3)");
                        if up.clicked() {
                            acts.push(Act::FindStep(false));
                        }
                        let down = widgets::icon_button(ui, pal, Glyph::ArrowDown, "Next match", "Next match (Enter, F3)");
                        if down.clicked() {
                            acts.push(Act::FindStep(true));
                        }
                    });
                    if widgets::icon_button(ui, pal, Glyph::Close, "Close", "Close (Escape)").clicked() {
                        acts.push(Act::CloseFind);
                    }
                });
                if f.replace {
                    ui.horizontal(|ui| {
                        // under the Find field, past the chevron
                        ui.add_space(24.0);
                        let r = ui
                            .add(TextEdit::singleline(&mut f.with).hint_text("Replace").desired_width(210.0))
                            .accessible_name("Replace with");
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.alt) {
                            acts.push(Act::ReplaceOne);
                            r.request_focus();
                        }
                        ui.add_enabled_ui(count > 0, |ui| {
                            if ui.button("Replace").on_hover_text("Replace (Enter)").clicked() {
                                acts.push(Act::ReplaceOne);
                            }
                            if ui.button("Replace all").on_hover_text("Replace all (Ctrl+Alt+Enter)").clicked() {
                                acts.push(Act::ReplaceAll);
                            }
                        });
                    });
                }
            });
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui, pal: &Palette) {
        let t = &self.s.tabs[self.s.active];
        let (line, col) = line_col(&t.text, t.cursor[0]);
        let total = t.text.chars().count();
        let selected = t.cursor[0].abs_diff(t.cursor[1]);
        let small = |s: String| RichText::new(s).size(12.5).color(pal.dim);
        let mut said = self.note.as_ref().map(|(n, _)| n.clone());
        egui::Panel::bottom("status").frame(Frame::new().fill(pal.strip).inner_margin(Margin::symmetric(14, 4))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(small(format!("Ln {line}, Col {col}")));
                ui.separator();
                ui.label(small(if selected > 0 {
                    format!("{} of {} characters", group(selected), group(total))
                } else {
                    format!("{} {}", group(total), if total == 1 { "character" } else { "characters" })
                }));
                // (what stands at the right takes this much at most)
                let wide = |n: &String| ui.painter().layout_no_wrap(n.clone(), FontId::proportional(12.5), pal.text).size().x;
                if let Some(n) = said.take_if(|n| wide(n) < ui.available_width() - STATUS_RIGHT) {
                    ui.separator();
                    ui.label(RichText::new(n).size(12.5).color(pal.text));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(small("UTF-8".into()));
                    ui.separator();
                    ui.label(small(if t.crlf { "Windows (CRLF)" } else { "Unix (LF)" }.into()));
                    ui.separator();
                    ui.label(small(if self.s.wrap { "Word wrap" } else { "No wrap" }.into()));
                    ui.separator();
                    ui.label(small(format!("{:.0}%", self.s.font_size / DEFAULT_FONT_SIZE * 100.0)));
                });
            });
            // a message that has no room beside the rest is below it
            if let Some(n) = said {
                ui.add(egui::Label::new(RichText::new(n).size(12.5).color(pal.text)).wrap());
            }
        });
    }

    fn undo_bar(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let Some(c) = &self.s.closed else { return };
        egui::Panel::bottom("undo").frame(Frame::new().fill(pal.select).inner_margin(Margin::symmetric(14, 6))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("Tab closed: {}", short(&c.tab.title(), 40)));
                if ui.button("Undo").on_hover_text("Ctrl+Shift+T").clicked() {
                    acts.push(Act::Reopen);
                }
            });
        });
    }

    /// The text area under the bars: the tab in front, or, when the window is split, each group's tab bar and tab with the
    /// divider between them. A tab dragged to the right edge (or onto the other group) goes there; a click on the other group
    /// brings it in front.
    fn panes(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Vec<Act> {
        let ctx = ui.ctx().clone();
        let mut acts = vec![];
        let shown = self.s.shown();
        let ids: Vec<u64> = shown.iter().map(|&i| self.s.tabs[i].id).collect();
        self.pages.retain(|p| ids.contains(&p.id));
        self.twins.retain(|id, _| ids.contains(id));
        self.canvases.retain(|id, _| ids.contains(id));
        // (a closed tab's Undo brings its steps back too)
        self.large.retain(|id, _| self.s.tabs.iter().chain(self.s.closed.as_ref().map(|c| &c.tab)).any(|t| t.id == *id));
        if self.selected.as_ref().is_some_and(|s| !shown.iter().any(|&i| self.s.tabs[i].id == s.tab && self.can_select(i))) {
            self.selected = None;
        }
        let area = ui.available_rect_before_wrap();
        let mut rects = vec![];
        if let [one] = shown[..] {
            rects.push((one, area));
            self.pane(ui, pal, one);
        } else {
            let ratio = self.s.split.map_or(0.5, |sp| sp.ratio);
            let x = (area.left() + area.width() * ratio).round();
            let sides = [
                (shown[0], egui::Rect::from_min_max(area.min, egui::pos2(x - DIVIDER / 2.0, area.max.y))),
                (shown[1], egui::Rect::from_min_max(egui::pos2(x + DIVIDER / 2.0, area.min.y), area.max)),
            ];
            // a press on the group not in front brings it in front (after it is drawn, so the press also does its own work)
            let pressed = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None });
            for (k, (i, rect)) in sides.into_iter().enumerate() {
                let right = k == 1;
                let front = i == self.s.active;
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                    let bar = Frame::new().fill(pal.strip).inner_margin(Margin { left: 6, right: 6, top: 4, bottom: 0 });
                    let shown_bar = egui::Panel::top(("group-tabs", right)).frame(bar).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let room = ui.available_width();
                            self.tab_row(ui, pal, Some(right), room, &mut acts);
                        });
                    });
                    // the group in front is marked by an accent line under its tabs
                    if front {
                        let r = shown_bar.response.rect;
                        ui.painter().hline(r.x_range(), r.bottom() - 1.0, egui::Stroke::new(2.0, pal.accent));
                    }
                    self.pane(ui, pal, i);
                });
                if !front && pressed.is_some_and(|p| rect.contains(p)) {
                    acts.insert(0, Act::Activate(i));
                }
                rects.push((i, rect));
            }
            self.divider(ui, pal, area, x, &mut acts);
        }
        self.copy_page = false;
        self.tab_drop(&ctx, pal, area, &rects, &mut acts);
        ui.advance_cursor_after_rect(area);
        acts
    }

    /// The divider between the groups: dragged, or moved with the arrow keys once it has the keyboard; named for screen readers.
    fn divider(&self, ui: &mut egui::Ui, pal: &Palette, area: egui::Rect, x: f32, acts: &mut Vec<Act>) {
        let ratio = self.s.split.map_or(0.5, |sp| sp.ratio);
        let rect = egui::Rect::from_min_max(egui::pos2(x - DIVIDER / 2.0, area.top()), egui::pos2(x + DIVIDER / 2.0, area.bottom()));
        let r = ui.interact(rect, egui::Id::unique("notes-divider"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        r.widget_info(|| egui::WidgetInfo::slider(true, (ratio * 100.0).round() as f64, "Divider between the tab groups"));
        let lit = r.hovered() || r.dragged() || r.has_focus();
        ui.painter().rect_filled(rect, 0.0, if lit { pal.accent } else { pal.border });
        if r.dragged() {
            if let Some(p) = r.interact_pointer_pos() {
                acts.push(Act::Ratio((p.x - area.left()) / area.width().max(1.0)));
            }
        }
        if r.has_focus() {
            let step = ui.input(|i| f32::from(i.key_pressed(Key::ArrowRight)) - f32::from(i.key_pressed(Key::ArrowLeft)));
            if step != 0.0 {
                acts.push(Act::Ratio(ratio + step * 0.05));
            }
        }
    }

    /// A tab dragged over the text: at the right edge of a window not split (or over the other group of a split one) the side it
    /// would go to is lit, and dropped there it goes.
    fn tab_drop(&self, ctx: &egui::Context, pal: &Palette, area: egui::Rect, rects: &[(usize, egui::Rect)], acts: &mut Vec<Act>) {
        let Some(drag) = egui::DragAndDrop::payload::<TabDrag>(ctx) else { return };
        let Some(i) = self.s.index_of(drag.0) else { return };
        let right = self.s.tabs[i].right;
        let (zone, lit) = match rects {
            [_] if self.s.tabs.len() > 1 => {
                let edge = egui::Rect::from_min_max(egui::pos2(area.right() - area.width() * EDGE_SHARE, area.top()), area.max);
                (edge, egui::Rect::from_min_max(egui::pos2(area.center().x, area.top()), area.max))
            }
            [(_, l), (_, r)] => {
                let other = if right { *l } else { *r };
                (other, other)
            }
            _ => return,
        };
        let Some(at) = ctx.input(|inp| inp.pointer.latest_pos()) else { return };
        if !zone.contains(at) {
            return;
        }
        let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("notes-tab-drop")));
        paint.rect_filled(lit, 6.0, pal.accent.gamma_multiply(0.18));
        paint.rect_stroke(lit.shrink(1.0), 6.0, egui::Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
        if ctx.input(|inp| inp.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(ctx);
            acts.push(Act::ToSide(i));
        }
        ctx.request_repaint();
    }

    /// Tab `i` in the space left: its text, its page, or both views.
    fn pane(&mut self, ui: &mut egui::Ui, pal: &Palette, i: usize) {
        let front = i == self.s.active;
        let t = &self.s.tabs[i];
        if t.both {
            self.both_views(ui, pal, i);
        } else if t.formatted {
            if front {
                self.focus_editor = false;
            }
            self.page_view(ui, pal, i, None, front);
        } else {
            self.editor(ui, pal, i, None, &[]);
        }
    }

    /// Both views of tab `i`: its text on the left, its page on the right, scrolling together. The side scrolled (by the wheel,
    /// the scroll bar, or the cursor moving as you type) leads and the other follows: both keep the same top-level block (a
    /// heading, a paragraph, a list) at the top, at the same share of its height. The page is made again as the text changes.
    fn both_views(&mut self, ui: &mut egui::Ui, pal: &Palette, i: usize) {
        let ctx = ui.ctx().clone();
        let id = self.s.tabs[i].id;
        self.parsed(i);
        let marks = self.pages.iter().find(|p| p.id == id).map(|p| p.marks.clone()).unwrap_or_default();
        let mut tw = self.twins.remove(&id).unwrap_or_default();
        let area = ui.available_rect_before_wrap();
        let mid = area.center().x.round();
        let left = egui::Rect::from_min_max(area.min, egui::pos2(mid - 1.0, area.max.y));
        let right = egui::Rect::from_min_max(egui::pos2(mid + 1.0, area.min.y), area.max);
        let text_to = tw.text_to.take();
        let drawn = ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| self.editor(ui, pal, i, text_to, &marks)).inner;
        // the text moved by itself (not made to follow the page): the page follows, this frame
        let led = text_to.is_none() && (drawn.offset - tw.text_off).abs() > 0.5;
        let page_to = if (led || !tw.synced) && !tw.page.is_empty() {
            tw.synced = true;
            Some(twin_offset(&drawn.ys, drawn.height, &tw.page, tw.page_h, drawn.offset))
        } else {
            None
        };
        let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| self.page_view(ui, pal, i, page_to, false)).inner;
        ui.painter().vline(mid, area.y_range(), egui::Stroke::new(1.0, pal.border));
        // the page moved by itself: the text follows, next frame
        if text_to.is_none() && page_to.is_none() && tw.synced && (shown.offset - tw.page_off).abs() > 0.5 {
            tw.text_to = Some(twin_offset(&shown.tops, shown.height, &drawn.ys, drawn.height, shown.offset));
            ctx.request_repaint();
        }
        if page_to.is_some() && !tw.synced {
            ctx.request_repaint();
        }
        (tw.text, tw.text_h, tw.page, tw.page_h) = (drawn.ys, drawn.height, shown.tops, shown.height);
        (tw.text_off, tw.page_off) = (drawn.offset, shown.offset);
        if !tw.synced && !tw.page.is_empty() {
            // the first frame drew the page without its places: the next one puts it where the text is
            ctx.request_repaint();
        }
        ui.advance_cursor_after_rect(area);
        self.twins.insert(id, tw);
    }

    /// Tab `i`'s text in the editor, scrolled to `scroll_to` if given. The tab in front takes the keyboard when asked, shows
    /// Find's matches and places Find's box. Where the lines of the characters `marks` are is given back.
    fn editor(&mut self, ui: &mut egui::Ui, pal: &Palette, i: usize, scroll_to: Option<f32>, marks: &[usize]) -> Drawn {
        let ctx = ui.ctx().clone();
        let font = FontId::new(self.s.font_size, if self.s.mono { FontFamily::Monospace } else { FontFamily::Proportional });
        let wrap = self.s.wrap;
        let front = i == self.s.active;
        let name = self.s.tabs[i].title();
        let tab = &mut self.s.tabs[i];
        let id = egui::Id::unique(("notes-editor", tab.id));
        let restore = std::mem::take(&mut tab.restore_view);
        let (hits, current, jump): (&[find::Match], usize, bool) = match &mut self.find {
            Some(f) if front && f.key.as_ref().is_some_and(|k| k.0 == tab.id) => (&f.hits, f.current, std::mem::take(&mut f.jump)),
            _ => (&[], 0, false),
        };
        let target = hits.get(current).filter(|_| jump).map(|m| m.chars.clone());
        let range = match &target {
            Some(r) => Some([r.end, r.start]),
            None => restore.then_some(tab.cursor),
        };
        let had = TextEdit::load_state(&ctx, id);
        // (not while something is selected: an input method may be composing it)
        if tab.text.len() >= large::LARGE && !self.large.contains_key(&tab.id) && (had.is_none() || tab.cursor[0] == tab.cursor[1]) {
            self.large.insert(tab.id, large::Editor::new(&tab.text, had));
            // (or egui keeps its steps of Undo, each a whole copy of the text, as long as the window is open)
            ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(id));
        }
        let mut big = self.large.get_mut(&tab.id);
        if let Some([to, from]) = range {
            if let Some(big) = &mut big {
                big.select(from, to);
            } else {
                let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
                state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))));
                TextEdit::store_state(&ctx, id, state);
            }
        }
        let focus = front && std::mem::take(&mut self.focus_editor);
        if focus {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let mut changed = false;
        let mut cursor = tab.cursor;
        let mut scroll = tab.scroll;
        let mut drawn = Drawn::default();
        let shown = egui::CentralPanel::default().frame(Frame::new().fill(pal.field)).show(ui, |ui| {
            let size = ui.available_size();
            let area = if wrap { ScrollArea::vertical() } else { ScrollArea::both() };
            let mut area = area.id_salt(("notes-scroll", tab.id)).auto_shrink([false, false]);
            if let Some(y) = scroll_to {
                area = area.vertical_scroll_offset(y);
            } else if restore {
                area = area.scroll_offset(vec2(tab.scroll[0], tab.scroll[1]));
            } else if let Some(y) = big.as_mut().and_then(|big| big.settle(tab.scroll[1])) {
                area = area.vertical_scroll_offset(y);
            }
            let out = area.show(ui, |ui| {
                if let Some(big) = big {
                    let (target, generation) = (target.as_ref().map(|r| r.start), tab.generation);
                    let shown = big.show(
                        ui,
                        &mut tab.text,
                        &large::Ask { id, font: &font, pal, wrap, size, hits, current, target, marks, generation },
                    );
                    (drawn.ys, drawn.height) = (shown.ys, shown.height);
                    return (shown.response, shown.cursor);
                }
                let origin = ui.min_rect().top();
                let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, width: f32| {
                    let hits = hits.iter().enumerate().map(|(n, m)| (m.bytes.clone(), n == current));
                    let width = if wrap { width } else { f32::INFINITY };
                    ui.fonts_mut(|f| f.layout_job(large::layout(buf.as_str(), &font, pal, width, hits)))
                };
                let edit = TextEdit::multiline(&mut tab.text)
                    .id(id)
                    .font(font.clone())
                    // the frame's own margin: a frame given to a text box replaces its margin
                    .frame(Frame::NONE.inner_margin(large::MARGIN))
                    .desired_width(f32::INFINITY)
                    .min_size(size)
                    .lock_focus(true)
                    .cursor_at_end(false)
                    .layouter(&mut layouter)
                    .show(ui);
                if let Some(r) = &target {
                    let at = edit.galley.pos_from_cursor(CCursor::new(r.start)).translate(edit.galley_pos.to_vec2());
                    ui.scroll_to_rect(at, Some(Align::Center));
                }
                let top = edit.galley_pos.y - origin;
                drawn.ys = marks.iter().map(|&c| top + edit.galley.pos_from_cursor(CCursor::new(c)).top()).collect();
                drawn.height = top + edit.galley.rect.height();
                (edit.response.response, edit.cursor_range.map(|r| [r.primary.index.0, r.secondary.index.0]))
            });
            let (response, at) = out.inner;
            let _ = response.clone().accessible_name(format!("Text of {name}"));
            changed = response.changed();
            // the window has one selection: the text's, once the cursor is in it
            if response.has_focus() {
                self.selected = None;
            }
            cursor = at.unwrap_or(cursor);
            let offset = out.state.clamped_offset();
            drawn.offset = offset.y;
            scroll = [offset.x, offset.y];
        });
        if focus && ctx.memory(|m| m.focused()) != Some(id) {
            // (the click on a menu or a button that asked for it took the keyboard and the selection away: again, in the next frame)
            ctx.memory_mut(|m| m.request_focus(id));
            self.s.tabs[i].restore_view |= restore;
        }
        if front {
            self.text_rect = shown.response.rect;
        }
        if changed {
            self.s.edited(i);
        }
        self.s.view(i, cursor, scroll);
        drawn
    }

    /// Tab `i`'s page made again from its text when the text changed.
    fn parsed(&mut self, i: usize) {
        let t = &self.s.tabs[i];
        let (id, generation) = (t.id, t.generation);
        if self.pages.iter().any(|p| (p.id, p.generation) == (id, generation)) {
            return;
        }
        let plain = t.path.as_deref().is_some_and(mtzy::is_plain);
        let (blocks, starts) = md::parse_as(&t.text, plain);
        let marks = chars_at(&t.text, &starts);
        let hashes = ink::hashes_at(&t.text, &starts);
        self.pages.retain(|p| p.id != id);
        self.pages.push(Parsed { id, generation, blocks, marks, hashes });
    }

    /// Tab `i`'s formatted page (page.rs), scrolled to `scroll_to` if given, with its ink (canvas.rs). On the tab in front (shown
    /// formatted, `find`) Find's matches are counted and its box placed; a link clicked on any is followed from its tab.
    fn page_view(&mut self, ui: &mut egui::Ui, pal: &Palette, i: usize, scroll_to: Option<f32>, find: bool) -> page::Out {
        let ctx = ui.ctx().clone();
        self.parsed(i);
        let mode = self.ink_mode(i);
        let can_select = self.can_select(i);
        let system = self.system_font();
        let input = canvas::Input {
            draw: self.lib.data.draw,
            finger: self.touches.finger,
            finger_draws: self.lib.data.finger,
            gesture: self.touches.gesture,
            palm: self.touches.palm,
            pen: self.pen.in_hand(),
        };
        let t = &mut self.s.tabs[i];
        let (id, front, generation) = (t.id, i == self.s.active, t.generation);
        let parsed = self.pages.iter().find(|p| p.id == id);
        let blocks = parsed.map(|p| p.blocks.as_slice()).unwrap_or_default();
        // the page's ink, taken out while it is drawn on (a new page for a note not drawn on yet, kept from its first drawing)
        let plain = t.path.as_deref().is_some_and(mtzy::is_plain);
        let mut sheet = match (mode, parsed) {
            (InkMode::Off, _) => None,
            (InkMode::Page, _) => t.sheet.take(),
            (InkMode::Fresh, p) => {
                Some(ink::Sheet::new(&system, page::BASE_SIZE, p.map(|p| p.hashes.clone()).unwrap_or_default(), generation, plain))
            }
        };
        if let (Some(sh), Some(p)) = (sheet.as_mut(), parsed) {
            sh.sync_hashes(&p.hashes, generation);
        }
        let floats = sheet.as_ref().map(canvas::floats).unwrap_or_default();
        let own = sheet.as_ref().and_then(|sh| page::page_fonts(&ctx, &sh.font, &system));
        let fixed = sheet.as_ref().map(|sh| page::Fixed {
            width: sh.width,
            size: sh.size,
            own: own.as_deref(),
            floats: &floats,
            min_height: canvas::extent(sh) + if input.draw { 360.0 } else { 24.0 },
        });
        let (query, current, jump) = match &mut self.find {
            Some(f) if find => (f.query.clone(), f.current, std::mem::take(&mut f.jump)),
            // both views: the text's matches are marked on the page too, none of them current
            Some(f) if front => (f.query.clone(), usize::MAX, false),
            _ => (String::new(), 0, false),
        };
        let kept = self.selected.take_if(|s| s.tab == id).filter(|s| s.generation == generation);
        let mut sel = kept.map(|s| s.sel).unwrap_or_default();
        let copy = !sel.is_empty() && std::mem::take(&mut self.copy_page);
        let look = page::Look {
            pal,
            zoom: self.s.font_size / DEFAULT_FONT_SIZE,
            dir: t.path.as_deref().and_then(Path::parent),
            find: &query,
            current,
            jump,
            fixed,
            select: can_select.then_some(page::Select { sel: &mut sel, finger: input.finger, copy }),
        };
        let mut none = None;
        let anchor = if front { &mut self.anchor } else { &mut none };
        let mut cv = self.canvases.remove(&id).unwrap_or_default();
        let mut outcome = canvas::Outcome::default();
        let tools = &mut self.tools;
        let has_ink = sheet.is_some();
        let mut ink_on = |ui: &mut egui::Ui, laid: &page::Laid| {
            if let Some(sh) = sheet.as_mut() {
                outcome = canvas::show(ui, laid, sh, &mut cv, tools, input, pal);
            }
        };
        let overlay: Option<&mut page::Overlay> = if has_ink { Some(&mut ink_on) } else { None };
        let shown = egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.bg))
            .show(ui, |ui| page::show(ui, id, blocks, look, anchor, scroll_to, overlay));
        self.canvases.insert(id, cv);
        match (mode, sheet) {
            (InkMode::Page, Some(sh)) => {
                self.s.tabs[i].sheet = Some(sh);
                if outcome.changed {
                    self.s.ink_changed(i);
                }
            }
            // a note's first drawing: it is a page from now on, kept in its container
            (InkMode::Fresh, Some(sh)) if outcome.changed && !sh.is_empty() => {
                self.s.tabs[i].sheet = Some(sh);
                self.s.ink_changed(i);
            }
            _ => {}
        }
        if find {
            self.text_rect = shown.response.rect;
        }
        let mut out = shown.inner;
        if let Some(text) = out.text.take() {
            ctx.copy_text(text);
        }
        if !sel.is_over() && out.clicked.is_none() {
            self.selected = Some(Selected { tab: id, generation, sel });
        }
        if front && self.anchor.is_some() {
            let now = Instant::now();
            let until = *self.anchor_until.get_or_insert(now + Duration::from_millis(1500));
            if now >= until || ctx.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO || i.pointer.any_pressed()) {
                (self.anchor, self.anchor_until) = (None, None);
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if let Some(f) = self.find.as_mut().filter(|_| find) {
            if f.page_hits != out.hits.len() {
                // the bar above was drawn with last frame's count
                f.page_hits = out.hits.len();
                ctx.request_repaint();
            }
            if f.page_hits > 0 && f.current >= f.page_hits {
                f.current = 0;
            }
        }
        if out.copied {
            self.say("Copied");
        }
        if let Some(url) = &out.clicked {
            // followed from the tab it is on
            self.s.activate(i);
            self.follow(url);
            ctx.request_repaint();
        }
        out
    }

    /// Tab `i` can be drawn on: a Markdown or `.txt` file (its drawing goes beside it), shown formatted or as both views, whose
    /// container, if it has one, could be read.
    fn can_draw(&self, i: usize) -> bool {
        let t = &self.s.tabs[i];
        (t.formatted || t.both) && t.ink_error.is_none() && t.path.as_deref().is_some_and(mtzy::drawable)
    }

    /// The text on tab `i`'s page can be selected: it has one, and the Draw switch is off.
    fn can_select(&self, i: usize) -> bool {
        let t = &self.s.tabs[i];
        (t.formatted || t.both) && !(self.lib.data.draw && self.can_draw(i))
    }

    /// How tab `i`'s page is drawn on.
    fn ink_mode(&self, i: usize) -> InkMode {
        let t = &self.s.tabs[i];
        if !self.can_draw(i) {
            return InkMode::Off;
        }
        if t.sheet.is_some() {
            InkMode::Page
        } else if self.lib.data.draw {
            InkMode::Fresh
        } else {
            InkMode::Off
        }
    }

    /// Ctrl+Z and Ctrl+Shift+Z act on the ink of the tab in front: its page is shown (alone, or beside its text when the text
    /// does not have the keyboard) and it has ink.
    fn ink_keys(&self, ctx: &egui::Context) -> bool {
        let t = &self.s.tabs[self.s.active];
        let editor = egui::Id::unique(("notes-editor", t.id));
        let shown = t.formatted || (t.both && ctx.memory(|m| m.focused()) != Some(editor));
        shown && t.sheet.is_some()
    }

    /// The system's font family now (fontconfig's sans-serif, as Settings chose it).
    fn system_font(&mut self) -> String {
        let sig = yggdrasil_conf::fonts::signature();
        if self.font.as_ref().is_none_or(|f| f.0 != sig) {
            self.font = Some((sig, yggdrasil_conf::fonts::load().sans_choice().family.to_string()));
        }
        self.font.as_ref().map(|f| f.1.clone()).unwrap_or_default()
    }

    fn kept_setting(&mut self, r: std::io::Result<()>) {
        if let Err(e) = r {
            self.say(format!("Couldn't save the setting: {e}"));
        }
    }

    /// The file chooser for pictures to put on the page in front.
    fn pick_pictures(&mut self, ctx: &egui::Context) {
        if self.picking {
            return;
        }
        self.picking = true;
        let id = self.s.tabs[self.s.active].id;
        let (slot, choose, ctx) = (self.picked.clone(), self.choose, ctx.clone());
        std::thread::spawn(move || {
            let answer = choose(files::Choose::Pictures).map(|p| Picked::Pictures(id, p));
            *slot.lock().unwrap() = Some(answer.unwrap_or_else(Picked::Failed));
            ctx.request_repaint();
        });
    }

    /// A picture put on tab `i`'s page at screen point `at` (else the middle of what is in view): its bytes kept with the page
    /// (they go into its container's `pictures/`), placed in line under the block it was put on; the note becomes a page.
    fn add_picture(&mut self, i: usize, from: PictureFrom, at: Option<egui::Pos2>) {
        let Some(note) = self.s.tabs[i].path.clone() else { return };
        if !self.can_draw(i) {
            return;
        }
        let read = match &from {
            PictureFrom::File(src) => {
                let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                match std::fs::metadata(src) {
                    Ok(m) if m.len() > MAX_PICTURE => Err(format!("it's over {} MB", MAX_PICTURE >> 20)),
                    _ => std::fs::read(src).map(|b| (stem, ext, b)).map_err(|e| e.to_string()),
                }
            }
            PictureFrom::Pasted(img) => {
                let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                let [w, h] = img.resolution();
                let mut png = std::io::Cursor::new(Vec::new());
                image::write_buffer_with_format(
                    &mut png,
                    &bytes,
                    w as u32,
                    h as u32,
                    image::ExtendedColorType::Rgba8,
                    image::ImageFormat::Png,
                )
                .map(|()| ("pasted".to_string(), "png".to_string(), png.into_inner()))
                .map_err(|e| e.to_string())
            }
        };
        let (stem, ext, bytes) = match read {
            Ok(r) => r,
            Err(e) => return self.say(format!("Couldn't add the picture: {e}")),
        };
        let id = self.s.tabs[i].id;
        let cv = self.canvases.get(&id);
        let point =
            at.and_then(|p| cv.and_then(|c| c.page_point(p))).or_else(|| cv.and_then(|c| c.view_center())).unwrap_or(egui::Pos2::ZERO);
        let (generation, plain) = (self.s.tabs[i].generation, mtzy::is_plain(&note));
        let system = self.system_font();
        let t = &mut self.s.tabs[i];
        let mut sheet = t
            .sheet
            .take()
            .unwrap_or_else(|| ink::Sheet::new(&system, page::BASE_SIZE, ink::block_hashes(&t.text, plain), generation, plain));
        sheet.sync(&t.text, generation);
        let natural = picture_size(&ext, &bytes);
        let fit = (sheet.width * 0.6 / natural.x).min(1.0);
        let (anchor, _) = sheet.anchor_at(point.y).map_or((None, 0.0), |(a, t)| (Some(a), t));
        let name = sheet.add_file(&stem, &ext, bytes);
        sheet.checkpoint();
        sheet.ink.pictures.push(ink::Picture {
            file: name,
            anchor,
            at: egui::pos2(if anchor.is_some() { point.x.max(0.0) } else { 0.0 }, if anchor.is_some() { 0.0 } else { point.y }),
            size: natural * fit,
            place: if anchor.is_some() { ink::Place::Inline } else { ink::Place::Front },
        });
        t.sheet = Some(sheet);
        self.s.ink_changed(i);
    }

    /// A signal to end closes the window, which writes everything first (`on_exit`). A window that does not come to it (its screen is
    /// gone) is not waited for: then what was handed over is written, and Notes ends.
    fn listen(&self, ctx: &egui::Context) {
        let (told, ending, finish, ctx) = (self.told_to_end.clone(), self.ending.clone(), self.keeper.finisher(), ctx.clone());
        signals::listen(move || {
            told.store(true, Ordering::SeqCst);
            let since = Instant::now();
            while !ending.load(Ordering::SeqCst) && since.elapsed() < CLOSES_WITHIN {
                ctx.request_repaint();
                std::thread::sleep(Duration::from_millis(50));
            }
            finish();
            // (the window came to it: it ends Notes itself)
            while ending.load(Ordering::SeqCst) {
                std::thread::park();
            }
        });
    }

    /// Told to end by a signal: the window closes.
    fn heed(&self, ctx: &egui::Context) {
        if self.told_to_end.load(Ordering::SeqCst) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            ctx.request_repaint();
        }
    }

    /// The pages whose ink changed handed over to be written to their containers beside their notes (keeper.rs).
    fn hand_pages(&mut self) {
        for t in self.s.tabs.iter_mut().filter(|t| t.ink_unsaved) {
            t.ink_unsaved = false;
            if let (Some(note), Some(sheet)) = (&t.path, &t.sheet) {
                self.keeper.hand(keeper::Page::of(note, sheet, &t.text, t.generation));
            }
        }
    }

    /// The pages (only tab `only`'s, if given) as they are now are on the disk when this returns, or could not be written.
    pub(crate) fn keep_pages(&mut self, only: Option<usize>) {
        self.hand_pages();
        match only {
            Some(i) => {
                if let Some(note) = self.s.tabs.get(i).and_then(|t| t.path.as_deref()) {
                    let _ = self.keeper.flush(note);
                }
            }
            None => self.keeper.flush_all(),
        }
        self.hear_keeper();
    }

    /// The files of a note change their names or places in `change`, which gives its new path and what else it found out: its page
    /// is written first, and none is while they move. Its tab and a page that could not be written follow it.
    pub(crate) fn move_note<T, E>(
        &mut self,
        note: &Path,
        change: impl FnOnce(&mut library::Library, &library::Avoid) -> Result<T, E>,
        new: impl FnOnce(&T) -> Option<PathBuf>,
    ) -> Result<T, E> {
        self.hand_pages();
        let _ = self.keeper.flush(note);
        self.hear_keeper();
        let avoid = self.avoid(note);
        let still = self.keeper.still();
        let done = change(&mut self.lib, &avoid);
        if let Some(new) = done.as_ref().ok().and_then(new) {
            self.s.moved(note, &new);
            self.keeper.moved(note, &new);
        }
        drop(still);
        done
    }

    /// What `note` keeps clear of under its new name: the other notes that are open, closed a moment ago, or with a drawing still to be
    /// written. Two of one name would write their drawings over each other.
    fn avoid(&self, note: &Path) -> library::Avoid {
        const OPEN: &str = "is still open in another tab. Close it or choose another name.";
        const CLOSING: &str = "was open a moment ago. Try again in a few seconds or choose another name.";
        let open = self.s.tabs.iter().filter_map(|t| t.path.clone()).map(|p| (p, OPEN));
        let closed = self.s.closed.iter().filter_map(|c| c.tab.path.clone()).chain(self.keeper.notes()).map(|p| (p, CLOSING));
        let own = library::real(note);
        let held = open.chain(closed).map(|(p, why)| (library::real(&p), why)).filter(|(p, _)| *p != own).collect();
        library::Avoid { held, unwritten: self.keeper.unwritten(note).is_some_and(|s| !s.is_empty()) }
    }

    /// What became of the drawings that were handed over: a container that cannot be read is never written over, and the tab stops
    /// drawing and says why; one that could not be written is said too, and the tab's ink counts as unsaved until it is.
    fn hear_keeper(&mut self) {
        for (note, news) in self.keeper.news() {
            let closed = self.s.closed.as_mut().map(|c| &mut c.tab);
            for t in self.s.tabs.iter_mut().chain(closed).filter(|t| t.path.as_deref() == Some(&note)) {
                t.ink_failed = matches!(news, keeper::News::Failed(_));
                if let keeper::News::Damaged(why) = &news {
                    t.ink_error = Some(why.clone());
                }
            }
            match news {
                keeper::News::Failed(e) => self.say(format!("Couldn't save the drawing: {e}")),
                // (`e` is the whole sentence)
                keeper::News::Damaged(e) => self.say(format!("Couldn't save the drawing. {e}")),
                keeper::News::Kept => self.say("Drawing saved"),
            }
        }
    }

    /// What is being drawn (on tab `only`, or on any) is on its page as it is now, as if the pen had been lifted.
    fn lift_pens(&mut self, only: Option<usize>) {
        for i in (0..self.s.tabs.len()).filter(|i| only.is_none_or(|o| o == *i)) {
            let id = self.s.tabs[i].id;
            let kept = self.s.tabs[i].ink_error.is_none() && self.s.tabs[i].path.as_deref().is_some_and(mtzy::drawable);
            if !kept || !self.canvases.get(&id).is_some_and(canvas::Canvas::busy) {
                continue;
            }
            let system = self.system_font();
            let (t, cv) = (&mut self.s.tabs[i], self.canvases.entry(id).or_default());
            let plain = t.path.as_deref().is_some_and(mtzy::is_plain);
            // (a note's first drawing makes it a page)
            let mut sheet = t.sheet.take().unwrap_or_else(|| {
                let mut new = ink::Sheet::new(&system, page::BASE_SIZE, ink::block_hashes(&t.text, plain), t.generation, plain);
                new.set_tops(&cv.tops);
                new
            });
            let changed = canvas::let_go(&mut sheet, cv, &mut self.tools).changed;
            if changed || !sheet.is_empty() {
                t.sheet = Some(sheet);
            }
            if changed {
                self.s.ink_changed(i);
            }
        }
    }

    /// The drawing tools, under the menus of a Markdown or `.txt` tab shown formatted: the Draw switch, and while it is on the
    /// tools, widths, colours, the ruler, Undo and Redo, the paper (on a page) and pictures. Only what applies shows. While the
    /// pen is turned round the Eraser is the tool shown, and the bar keeps its height, so that the page does not move under
    /// the pen. A note whose container could not be read shows why instead.
    fn draw_bar(&mut self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let i = self.s.active;
        let t = &self.s.tabs[i];
        if let Some(e) = t.ink_error.as_ref().filter(|_| t.formatted || t.both) {
            egui::Panel::top("draw-tools").frame(Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(8, 5))).show(ui, |ui| {
                ui.label(RichText::new(e).color(pal.dim));
            });
            return;
        }
        if !self.can_draw(i) {
            return;
        }
        let (id, draw) = (t.id, self.lib.data.draw);
        let page = t.sheet.as_ref();
        let (undo, redo) = (page.is_some_and(|s| s.can_undo()), page.is_some_and(|s| s.can_redo()));
        let paper = page.map(|s| s.paper);
        let middle = self.canvases.get(&id).and_then(|c| c.view_center());
        let tools = &mut self.tools;
        let in_hand = tools.in_hand();
        let height = if tools.flipped { self.bar_height } else { 0.0 };
        let shown = egui::Panel::top("draw-tools").frame(Frame::new().fill(pal.bg).inner_margin(Margin::symmetric(8, 3))).show(ui, |ui| {
            ui.set_min_height(height);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                // (less than other buttons have, for one row in a window of usual width: a second one that comes and goes moves the page)
                ui.spacing_mut().button_padding.x = 4.0;
                let r = ui.add(Button::selectable(draw, "Draw"));
                if r.on_hover_text("Draw on the page with a pen or mouse. Turn this off to select text. (Ctrl+Shift+D)").clicked() {
                    acts.push(Act::Draw);
                }
                if !draw {
                    return;
                }
                ui.separator();
                for (tool, name, tip) in canvas::Tool::ALL {
                    if ui.add(Button::selectable(in_hand == tool, name)).on_hover_text(tip).clicked() {
                        tools.tool = tool;
                    }
                }
                if in_hand == canvas::Tool::Eraser {
                    ui.separator();
                    for (whole, name) in [(true, "Whole strokes"), (false, "Part of a stroke")] {
                        if ui.add(Button::selectable(tools.whole == whole, name)).clicked() {
                            tools.whole = whole;
                        }
                    }
                }
                if in_hand.sized() {
                    ui.separator();
                    for (k, name) in canvas::SIZES.iter().enumerate() {
                        if ui.add(Button::selectable(tools.size == k, *name)).on_hover_text("Width").clicked() {
                            tools.size = k;
                        }
                    }
                }
                if in_hand.coloured() {
                    ui.separator();
                    for (c, name) in canvas::PALETTE {
                        let (rect, r) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        let (fill, chosen) = (c.resolve(pal.text), tools.colour == c);
                        ui.painter().circle(rect.center(), 8.0, fill, egui::Stroke::new(1.0, pal.border));
                        if chosen {
                            ui.painter().circle_stroke(rect.center(), 10.5, egui::Stroke::new(2.0, pal.accent));
                        }
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, chosen, format!("Color: {name}")));
                        if r.on_hover_text(name).clicked() {
                            tools.colour = c;
                        }
                    }
                    let mut other = match tools.colour {
                        ink::Colour::Rgba([r, g, b, _]) => egui::Color32::from_rgb(r, g, b),
                        ink::Colour::Text => pal.text,
                    };
                    let r =
                        egui::widgets::color_picker::color_edit_button_srgba(ui, &mut other, egui::widgets::color_picker::Alpha::Opaque);
                    if r.on_hover_text("Another color").accessible_name("Another color").changed() {
                        tools.colour = ink::Colour::Rgba(other.to_srgba_unmultiplied());
                    }
                }
                ui.separator();
                let ruler = tools.ruler.is_some();
                if ui
                    .add(Button::selectable(ruler, "Ruler"))
                    .on_hover_text("Draw straight lines along a ruler. Drag it to move it, and drag its knob to turn it.")
                    .clicked()
                {
                    tools.ruler =
                        if ruler { None } else { Some(canvas::Ruler { center: middle.unwrap_or(egui::pos2(300.0, 200.0)), angle: 0.0 }) };
                }
                if undo && ui.button("Undo").on_hover_text("Undo the last change to the drawing (Ctrl+Z)").clicked() {
                    acts.push(Act::InkUndo(false));
                }
                if redo && ui.button("Redo").on_hover_text("Redo (Ctrl+Shift+Z, Ctrl+Y)").clicked() {
                    acts.push(Act::InkUndo(true));
                }
                if let Some(now) = paper {
                    ui.separator();
                    for (p, _, name) in ink::Paper::ALL {
                        if ui.add(Button::selectable(now == p, name)).on_hover_text(format!("Paper: {name}")).clicked() {
                            acts.push(Act::Paper(p));
                        }
                    }
                }
                ui.separator();
                if ui.button("Picture…").on_hover_text("Add a picture to the page. You can also drop or paste one.").clicked() {
                    acts.push(Act::InsertPicture);
                }
            });
            ui.min_rect().height()
        });
        if !self.tools.flipped {
            self.bar_height = shown.inner;
        }
    }

    fn window_title(&mut self, ctx: &egui::Context) {
        let t = &self.s.tabs[self.s.active];
        let title = format!("{}{} - {APP_NAME}", if t.unsaved() { "• " } else { "" }, t.title());
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// The cache written half a second after the last change (at least every two seconds while changes keep coming); a wake-up
    /// asked for only when something waits for its time: that write, the Undo bar's end, the message's end.
    fn schedule(&mut self, ctx: &egui::Context, now: Instant) {
        self.hand_pages();
        self.hear_keeper();
        if self.s.rev() != self.seen_rev {
            self.seen_rev = self.s.rev();
            self.last_change = now;
        }
        if self.s.needs_write() {
            let since = *self.pending_since.get_or_insert(now);
            let due = (self.last_change + WRITE_AFTER).min(since + WRITE_AT_LEAST);
            if now >= due {
                // the notes in the Notes folder go to their files with the same beat
                self.keep_notes(false, None);
                self.saver.send(self.s.take_job());
                self.pending_since = None;
            } else {
                ctx.request_repaint_after(due - now);
            }
        }
        if let Some(c) = &self.s.closed {
            ctx.request_repaint_after(c.until.saturating_duration_since(now));
        }
        if let Some((_, at)) = &self.note {
            let left = (*at + NOTE_FOR).saturating_duration_since(now);
            if left.is_zero() {
                self.note = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.held.is_empty() || self.pen.waits() {
            ctx.request_repaint();
        }
        theme::apply_accessibility(&ctx);
        chrome::resize_edges(&ctx);
        // dark or light and the accent, as the desktop is set; read again only when its settings change
        if theme::settings_changed(&ctx, "notes-look") {
            (self.dark, self.accent) = (theme::system_dark(), theme::system_accent());
            theme::apply(&ctx, self.dark, self.accent);
        }
        self.draw(ui);
    }

    /// (This runs for a window that is out of sight as well, whose `ui` does not.)
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.heed(ctx);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.split_input(&mut raw.events);
        self.touches.filter(&mut raw.events, self.pen.is_near());
        let (modifiers, held) = ctx.input(|i| (i.modifiers, i.pointer.primary_down()));
        if self.pen.give(ctx.zoom_factor(), modifiers, held, &mut raw.events) {
            self.touches.pressed();
        }
        self.tools.flipped = self.pen.in_hand().eraser;
    }

    /// Closing the window never asks: the tabs are written as they are (a closed tab's Undo ends with the window).
    fn on_exit(&mut self) {
        self.ending.store(true, Ordering::SeqCst);
        self.lift_pens(None);
        self.keep_notes(true, None);
        self.hand_pages();
        self.s.finish_close();
        if self.s.needs_write() {
            self.saver.send(self.s.take_job());
        }
        self.saver.finish();
        self.keeper.finish();
        self.pen.end();
    }
}

/// A key that may act on the window rather than on the text: one with Ctrl or Alt held, F3, F5 or Esc.
fn acts_on_window(e: &egui::Event) -> bool {
    matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. }
        if modifiers.command || modifiers.ctrl || modifiers.alt || matches!(key, Key::F3 | Key::F5 | Key::Escape))
}

/// Where a frame's input is cut (`App::split_input`): before the first key that acts on the window, or, when the input starts
/// with one, before the next.
fn frame_cut(events: &[egui::Event]) -> Option<usize> {
    let first = events.iter().position(acts_on_window)?;
    if first > 0 {
        return Some(first);
    }
    events.iter().skip(1).position(acts_on_window).map(|p| p + 1)
}

/// How many matches Find has: on the formatted page those it drew, in the text those in the text.
fn find_count(f: &FindBar, formatted: bool) -> usize {
    if formatted {
        f.page_hits
    } else {
        f.hits.len()
    }
}

/// Where `y` on one side of both views is on the other: block `k` begins at `from[k]` on this side and at `to[k]` on that one,
/// and between two blocks (and between the last and the end) the place is shared out evenly.
fn twin_offset(from: &[f32], from_h: f32, to: &[f32], to_h: f32, y: f32) -> f32 {
    let n = from.len().min(to.len());
    let mut pts = vec![(0.0f32, 0.0f32)];
    pts.extend(from[..n].iter().copied().zip(to[..n].iter().copied()));
    let (lx, ly) = pts[pts.len() - 1];
    pts.push((from_h.max(lx), to_h.max(ly)));
    for w in pts.windows(2) {
        let ((a0, b0), (a1, b1)) = (w[0], w[1]);
        if y < a1 {
            let t = if a1 - a0 > 0.5 { ((y - a0) / (a1 - a0)).clamp(0.0, 1.0) } else { 0.0 };
            return b0 + t * (b1 - b0);
        }
    }
    pts[pts.len() - 1].1
}

/// The characters at the byte offsets `bytes` (in order) of `text`.
fn chars_at(text: &str, bytes: &[usize]) -> Vec<usize> {
    let mut out = Vec::with_capacity(bytes.len());
    let (mut chars, mut it) = (0, text.char_indices().peekable());
    for &b in bytes {
        while it.peek().is_some_and(|(at, _)| *at < b) {
            it.next();
            chars += 1;
        }
        out.push(chars);
    }
    out
}

/// A tab in the strip: its title (the tab; dragged to the window's right edge or onto the other group, it goes there), a dot
/// while its text is not saved to a file, and its close button. Right-click: `side` (Open to the side, or Move to the other
/// side) when the tab can go there, and Close.
fn tab_button(ui: &mut egui::Ui, pal: &Palette, t: &session::Tab, active: bool, i: usize, side: Option<&str>, acts: &mut Vec<Act>) {
    let title = t.title();
    let fill = if active { pal.bg } else { pal.strip };
    let shape = Frame::new().fill(fill).corner_radius(CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 });
    shape.inner_margin(Margin { left: 10, right: 4, top: 5, bottom: 5 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let text = RichText::new(short(&title, TAB_CHARS)).color(if active { pal.text } else { pal.dim });
        let hover = t.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Not saved to a file".into());
        let name = if t.unsaved() { format!("{title}, not saved") } else { title.clone() };
        let button = Button::selectable(active, text).frame(false).sense(Sense::click_and_drag());
        let r = ui.add(button).on_hover_text(hover).accessible_name(name);
        r.dnd_set_drag_payload(TabDrag(t.id));
        if r.clicked() {
            acts.push(Act::Activate(i));
        }
        if r.middle_clicked() {
            acts.push(Act::Close(i));
        }
        r.context_menu(|ui| {
            if let Some(label) = side {
                if ui.button(label).clicked() {
                    acts.push(Act::ToSide(i));
                    ui.close();
                }
            }
            if ui.button("Close tab").clicked() {
                acts.push(Act::Close(i));
                ui.close();
            }
        });
        if t.unsaved() {
            let (dot, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, pal.accent);
        }
        let close = ui.add(Button::new(RichText::new("×").size(15.0).color(pal.dim)).frame(false));
        if close.on_hover_text("Close tab (Ctrl+W)").accessible_name(format!("Close {title}")).clicked() {
            acts.push(Act::Close(i));
        }
    });
}

fn item(ui: &mut egui::Ui, acts: &mut Vec<Act>, text: &str, keys: &str, a: Act) {
    if ui.add(Button::new(text).shortcut_text(keys)).clicked() {
        acts.push(a);
        ui.close();
    }
}

/// The line and column (from 1) of character `at`. (Asked for in every frame, so it goes through the bytes, several times as fast
/// in a large file as letter by letter.)
fn line_col(text: &str, at: usize) -> (usize, usize) {
    let mut rest = text.chars();
    if at > 0 {
        rest.nth(at - 1);
    }
    let before = &text[..text.len() - rest.as_str().len()];
    let line = before.rfind('\n').map_or(0, |n| n + 1);
    (before.bytes().filter(|b| *b == b'\n').count() + 1, before[line..].chars().count() + 1)
}

/// 12345 as "12,345".
fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn short(s: &str, n: usize) -> String {
    if s.chars().nth(n).is_none() {
        return s.to_string();
    }
    let mut t: String = s.chars().take(n - 1).collect();
    t.push('…');
    t
}

/// A picture's own size (points) from its bytes (`ext`: its file's ending), to put it on a page at; a guess when it cannot be
/// read.
fn picture_size(ext: &str, bytes: &[u8]) -> egui::Vec2 {
    let found = if ext == "svg" {
        std::str::from_utf8(bytes).ok().and_then(|t| {
            let tag = &t[t.find("<svg")?..];
            let tag = &tag[..tag.find('>')?];
            let num = |n: &str| md::attr(tag, n)?.trim_end_matches("px").parse::<f32>().ok();
            Some((num("width")?, num("height")?))
        })
    } else {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok())
            .map(|(w, h)| (w as f32, h as f32))
    };
    match found {
        Some((w, h)) if w > 0.0 && h > 0.0 => vec2(w, h),
        _ => vec2(400.0, 300.0),
    }
}

fn main() -> ExitCode {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).filter_map(|a| std::path::absolute(a).ok()).collect();
    let store = Store::new(Store::default_dir());
    let first = match store.prepare().and_then(|()| instance::start(store.dir(), &instance::socket_path(store.dir()), &files)) {
        Ok(instance::Start::Handed) => return ExitCode::SUCCESS,
        Ok(instance::Start::First(f)) => Some(f),
        // a Notes holds the tabs but does not take the files: a second window writing the same tabs would undo its work
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
            eprintln!("yggdrasil-notes: {e}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("yggdrasil-notes: {}: {e}", store.dir().display());
            None
        }
    };
    let s = Session::restore(store.load());
    let lib = library::Library::load(store.dir(), library::Library::default_root(), yggdrasil_tags::Tags::open());
    let side_open = lib.start_open(!files.is_empty());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([920.0, 640.0])
            .with_min_inner_size([420.0, 300.0])
            .with_title(APP_NAME)
            .with_app_id(APP_ID)
            // draws its own title bar like Minos and Settings (yggdrasil-ui chrome)
            .with_decorations(false)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let run = yggdrasil_ui::drawing::run(
        APP_NAME,
        options,
        Box::new(move |cc| {
            yggdrasil_ui::fonts::install(&cc.egui_ctx);
            // the formatted page: pictures from the file's folder, and its own fonts with real bold and italic
            egui_extras::install_image_loaders(&cc.egui_ctx);
            yggdrasil_ui::fonts::set_extra(&cc.egui_ctx, page::doc_fonts);
            let mut app = App::new(&cc.egui_ctx, store, s, lib, first);
            app.side.open = side_open;
            app.pen = pen::Pen::of(cc);
            app.listen(&cc.egui_ctx);
            for f in &files {
                app.open_named(f);
            }
            Ok(Box::new(app))
        }),
    );
    match run {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("yggdrasil-notes: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cache::tests::Scratch;
    use egui::accesskit::{Action, NodeId};
    use std::collections::HashSet;

    /// The sidebar's list in the test's folder, and its Notes folder there too (never the real home).
    fn notes_lib(d: &Scratch) -> library::Library {
        library::Library::load(d.store().dir(), d.0.join("Notes"), yggdrasil_tags::Tags::at(d.0.join("tags")))
    }

    /// Notes with three tabs, the find bar with its replace row, a file's notice and the Undo bar showing: every control there is.
    fn busy(d: &Scratch, ctx: &egui::Context) -> App {
        let store = d.store();
        let file = d.0.join("todo.txt");
        std::fs::write(&file, "milk\nflour\nlemons\n").unwrap();
        let mut s = Session::restore(store.load());
        s.open(&file).unwrap();
        s.tabs[0].notice = Some(Notice::Changed);
        for text in ["Call the garage", "Shopping", "closed one"] {
            s.new_tab();
            s.set_text(s.active, text.into());
        }
        s.close(s.active, Instant::now());
        s.activate(0);
        // the look the window has (theme::apply), as it is set at its first frame
        theme::apply(ctx, true, None);
        let lib = notes_lib(d);
        let mut app = App::new(ctx, store, s, lib, None);
        app.act(ctx, Act::Replace, Instant::now());
        app.find.as_mut().unwrap().query = "l".into();
        app
    }

    fn key(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> egui::FullOutput {
        frame_in(ctx, app, vec2(1280.0, 800.0), events)
    }

    fn frame_in(ctx: &egui::Context, app: &mut App, size: egui::Vec2, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.draw(ui));
        // no renderer here to take the font atlas
        out.textures_delta.clear();
        out
    }

    #[test]
    fn keys_typed_faster_than_a_frame_act_in_the_order_they_came() {
        let d = Scratch::new("fast-keys");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        frame(&ctx, &mut app, vec![]);
        let text = |t: &str| egui::Event::Text(t.into());
        // all of it in one frame's input, as when the keys come faster than the frames
        let mut events = vec![
            text("one"),
            key(Key::T, Modifiers::COMMAND),
            text("two"),
            key(Key::T, Modifiers::COMMAND),
            text("three"),
            key(Key::PageUp, Modifiers::CTRL),
            text("!"),
        ];
        let mut frames = 0;
        loop {
            app.split_input(&mut events);
            frame(&ctx, &mut app, std::mem::take(&mut events));
            frames += 1;
            if app.held.is_empty() {
                break;
            }
        }
        let texts: Vec<&str> = app.s.tabs.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["one", "two!", "three"]);
        assert_eq!(frames, 4);
        assert_eq!(frame_cut(&[text("a"), text("b")]), None);
    }

    /// The controls a person can act on (focus or click; not a disabled one), by AccessKit id, with their names.
    fn controls(out: &egui::FullOutput) -> Vec<(NodeId, Option<String>)> {
        let update = out.platform_output.accesskit_update.as_ref().expect("AccessKit is on");
        update
            .nodes
            .iter()
            .filter(|(_, n)| (n.supports_action(Action::Focus) || n.supports_action(Action::Click)) && !n.is_disabled())
            .map(|(id, n)| {
                (*id, n.label().map(str::to_string).filter(|l| !l.trim().is_empty()).or((!n.labelled_by().is_empty()).then(String::new)))
            })
            .collect()
    }

    #[test]
    fn every_control_has_a_name_for_screen_readers() {
        let d = Scratch::new("a11y-names");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = busy(&d, &ctx);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let all = controls(&out);
        let unnamed: Vec<_> = all.iter().filter(|(_, l)| l.is_none()).collect();
        assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
        let names: HashSet<String> = all.into_iter().filter_map(|(_, l)| l).collect();
        for want in [
            "New tab",
            "Close todo.txt",
            "Call the garage, not saved",
            "File",
            "Keep mine",
            "Reload",
            "Find",
            "Previous match",
            "Next match",
            "Close",
            "Hide replace",
            "Replace with",
            "Replace",
            "Replace all",
            "Undo",
            "Minimize",
        ] {
            assert!(names.contains(want), "{want} missing from {names:?}");
        }
        // letters match in either case: there is no switch for it
        assert!(!names.iter().any(|n| n.to_lowercase().contains("case")), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("Text of ")), "the editor is named: {names:?}");
    }

    #[test]
    fn every_control_is_reached_with_the_keyboard() {
        let d = Scratch::new("a11y-keys");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = busy(&d, &ctx);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let all: HashSet<NodeId> = controls(&out).into_iter().map(|(id, _)| id).collect();
        let editor = egui::Id::unique(("notes-editor", app.s.tabs[app.s.active].id)).accesskit_id();
        // Tab, and Shift+Tab, from nothing focused, until the editor (which keeps Tab for itself; Esc leaves it)
        let mut reached = HashSet::new();
        for shift in [false, true] {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            for _ in 0..80 {
                frame(&ctx, &mut app, vec![key(Key::Tab, if shift { Modifiers::SHIFT } else { Modifiers::NONE })]);
                let Some(id) = ctx.memory(|m| m.focused()) else { continue };
                reached.insert(id.accesskit_id());
                if id.accesskit_id() == editor {
                    break;
                }
            }
        }
        assert!(reached.contains(&editor) && all.len() >= 25, "{} controls", all.len());
        let missed: Vec<_> = all.difference(&reached).collect();
        assert!(missed.is_empty(), "{} of {} controls not reached with Tab: {missed:?}", missed.len(), all.len());
    }

    /// A Markdown file opens as its page: Find counts the matches the page drew (not the ones in the markup), its controls have
    /// names, a link to another Markdown file opens it in a tab, Alt+Left comes back, and Ctrl+E shows the text.
    #[test]
    fn markdown_opens_formatted_and_its_links_open_tabs() {
        let d = Scratch::new("markdown");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let (a, b) = (d.0.join("a.md"), d.0.join("b.md"));
        std::fs::write(&a, "# Plan\n\nSee [the **other** page](b.md#part) and `plan`.\n\n```sh\necho plan\n```\n").unwrap();
        std::fs::write(&b, "# Part\n\ntext\n").unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&a).unwrap();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        assert!(app.s.tabs[0].formatted);
        app.act(&ctx, Act::Find, Instant::now());
        app.find.as_mut().unwrap().query = "plan".into();
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        // the heading, the inline code and the code block: three on the page (the text has the same three)
        assert_eq!(app.find.as_ref().unwrap().page_hits, 3);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        for want in ["Formatted", "Source", "Copy"] {
            assert!(names.contains(want), "{want} missing from {names:?}");
        }
        app.follow("b.md#Part");
        assert_eq!(app.s.tabs.len(), 2);
        assert_eq!(app.s.tabs[app.s.active].path.as_deref(), Some(b.as_path()));
        assert_eq!(app.anchor.as_deref(), Some("part"));
        frame(&ctx, &mut app, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
        assert_eq!(app.s.active, 0, "Alt+Left goes back to the tab the link was in");
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND)]);
        assert!(!app.s.tabs[0].formatted, "Ctrl+E shows the text");
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.find.as_ref().unwrap().hits.len(), 3);
    }

    /// Ctrl+F opens the box with the field to type in; F3 and Shift+F3 go round the end; Ctrl+H opens the Replace row, and
    /// Ctrl+Alt+Enter replaces every match, letters in either case; Esc closes it.
    #[test]
    fn the_find_box_finds_goes_round_and_replaces() {
        let d = Scratch::new("find-box");
        let ctx = egui::Context::default();
        let mut s = Session::restore(d.store().load());
        s.set_text(0, "Cat cat CAT dog".into());
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        frame(&ctx, &mut app, vec![key(Key::F, Modifiers::COMMAND)]);
        assert!(app.find.as_ref().is_some_and(|f| !f.replace), "Ctrl+F: the box without the Replace row");
        frame(&ctx, &mut app, vec![egui::Event::Text("cat".into())]);
        frame(&ctx, &mut app, vec![]);
        let f = app.find.as_ref().unwrap();
        assert_eq!((f.query.as_str(), f.hits.len(), f.current), ("cat", 3, 0), "typed into the field, three matches");
        let current = |app: &App| app.find.as_ref().unwrap().current;
        for want in [1, 2, 0] {
            frame(&ctx, &mut app, vec![key(Key::F3, Modifiers::NONE)]);
            assert_eq!(current(&app), want);
        }
        frame(&ctx, &mut app, vec![key(Key::F3, Modifiers::SHIFT)]);
        assert_eq!(current(&app), 2, "before the first comes the last");
        frame(&ctx, &mut app, vec![key(Key::H, Modifiers::COMMAND)]);
        assert!(app.find.as_ref().unwrap().replace, "Ctrl+H opens the Replace row");
        frame(&ctx, &mut app, vec![key(Key::F, Modifiers::COMMAND)]);
        assert!(app.find.as_ref().unwrap().replace, "Ctrl+F leaves it open");
        app.find.as_mut().unwrap().with = "bird".into();
        frame(&ctx, &mut app, vec![key(Key::Enter, Modifiers::CTRL | Modifiers::ALT)]);
        assert_eq!(app.s.tabs[0].text, "bird bird bird dog");
        assert_eq!(app.note.as_ref().unwrap().0, "Replaced 3 matches");
        frame(&ctx, &mut app, vec![]);
        assert!(app.find.as_ref().unwrap().hits.is_empty());
        frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.find.is_none(), "Esc closes the box");
    }

    /// New note in the sidebar: a real Markdown file in the Notes folder at once, written as it is typed (no Ctrl+S), named from
    /// its first line once that line is done, and never renamed by itself after that.
    #[test]
    fn a_new_note_is_a_markdown_file_before_any_save_key_and_is_named_once() {
        let d = Scratch::new("new-note");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        app.side_act(sidebar::Side::NewNote);
        let i = app.s.active;
        let first = app.s.tabs[i].path.clone().unwrap();
        assert!(first.is_file() && first.extension().unwrap() == "md", "{first:?}");
        assert_eq!(first.parent(), Some(d.0.join("Notes").as_path()));
        assert!(!app.s.tabs[i].formatted, "typed in its text");
        assert_eq!(app.lib.data.recent[0].path, library::real(&first), "in Recent");
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![egui::Event::Text("Shopping list".into())]);
        assert_eq!(app.s.tabs[i].text, "Shopping list");
        // the beat the tabs are kept with (half a second after the last change)
        app.keep_notes(false, None);
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "Shopping list", "written without a save key");
        assert!(!app.s.tabs[i].unsaved());
        assert_eq!(app.s.tabs[i].path.as_deref(), Some(first.as_path()), "the first line is not done yet: not named");
        frame(
            &ctx,
            &mut app,
            vec![egui::Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }],
        );
        frame(&ctx, &mut app, vec![egui::Event::Text("milk".into())]);
        app.keep_notes(false, None);
        let named = d.0.join("Notes/Shopping list.md");
        assert_eq!(app.s.tabs[i].path.as_deref(), Some(named.as_path()));
        assert!(!first.exists());
        assert_eq!(std::fs::read_to_string(&named).unwrap(), "Shopping list\nmilk");
        assert_eq!(app.lib.data.recent[0].path, library::real(&named), "Recent follows the name");
        // a new first line: the name stays
        app.s.set_text(i, "Groceries\nmilk".into());
        app.keep_notes(false, None);
        assert_eq!(app.s.tabs[i].path.as_deref(), Some(named.as_path()));
        assert_eq!(std::fs::read_to_string(&named).unwrap(), "Groceries\nmilk");
        // a note left before its first line is done is named when its tab is no longer in front
        app.side_act(sidebar::Side::NewNote);
        let j = app.s.active;
        app.s.set_text(j, "Plans".into());
        app.act(&ctx, Act::Activate(i), Instant::now());
        app.keep_notes(false, None);
        assert_eq!(app.s.tabs[j].path.as_deref(), Some(d.0.join("Notes/Plans.md").as_path()));
        // one closed without a word in it goes again
        app.side_act(sidebar::Side::NewNote);
        let empty = app.s.tabs[app.s.active].path.clone().unwrap();
        app.act(&ctx, Act::Close(app.s.active), Instant::now());
        assert!(!empty.exists());
        // a file outside the Notes folder keeps Ctrl+S
        let outside = d.0.join("todo.txt");
        std::fs::write(&outside, "a").unwrap();
        app.open(&outside);
        let k = app.s.active;
        app.s.set_text(k, "b".into());
        app.keep_notes(true, None);
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "a");
        assert!(app.s.tabs[k].unsaved());
    }

    /// A note from outside the Notes folder is moved only after the question, which names where it lives; Cancel leaves it,
    /// Copy instead leaves the original as it was, Move takes it (its tab follows). Inside the Notes folder a move is plain.
    #[test]
    fn moving_a_note_from_outside_asks_and_copy_leaves_the_original() {
        let d = Scratch::new("move-outside");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let work = app.lib.new_folder(&app.lib.root.clone(), "Work").unwrap();
        let elsewhere = d.0.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let src = elsewhere.join("plan.md");
        std::fs::write(&src, "# Plan\n").unwrap();
        app.open(&src);

        app.side_act(sidebar::Side::Move(src.clone(), work.clone()));
        assert!(matches!(&app.side.dialog, Some(sidebar::Dialog::Outside { src: s, .. }) if *s == src), "it asks first");
        assert!(src.is_file() && !work.join("plan.md").exists(), "nothing moved before the answer");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        for want in ["Move", "Copy instead", "Cancel"] {
            assert!(names.contains(want), "{want} missing from {names:?}");
        }
        let said = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_string));
        assert!(said.into_iter().any(|t| t.contains(&elsewhere.display().to_string())), "the question says where it lives");

        app.side_act(sidebar::Side::Cancel);
        assert!(app.side.dialog.is_none() && src.is_file() && !work.join("plan.md").exists());

        app.side_act(sidebar::Side::Move(src.clone(), work.clone()));
        app.side_act(sidebar::Side::Relocate(src.clone(), work.clone(), library::Mode::Copy));
        assert_eq!(std::fs::read_to_string(&src).unwrap(), "# Plan\n", "Copy instead leaves the original");
        assert_eq!(std::fs::read_to_string(work.join("plan.md")).unwrap(), "# Plan\n");
        assert_eq!(app.s.tabs[app.s.active].path.as_deref(), Some(src.as_path()), "the tab stays on the original");

        // Move: the file goes, its tab follows (numbered: the copy is there already)
        app.side_act(sidebar::Side::Relocate(src.clone(), work.clone(), library::Mode::Move));
        let moved = work.join("plan 2.md");
        assert!(!src.exists() && moved.is_file());
        assert_eq!(app.s.tabs[app.s.active].path.as_deref(), Some(moved.as_path()));
        assert_eq!(app.lib.data.recent[0].path, library::real(&moved));

        // inside the Notes folder: no question
        let root = app.lib.root.clone();
        app.side_act(sidebar::Side::Move(work.join("plan.md"), root.clone()));
        assert!(app.side.dialog.is_none() && root.join("plan.md").is_file() && !work.join("plan.md").exists());
    }

    /// A rename whose pictures can't follow is one in the whole window: the tab, Recent, Pinned and the folder's list have the new name,
    /// what is typed goes into the renamed file, the status bar says where the pictures are, and trying again takes them along.
    #[test]
    fn a_rename_that_leaves_pictures_behind_is_shown_everywhere() {
        let d = Scratch::new("rename-pictures");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        app.side.open = true;
        let at = |n: &str| d.0.join("Notes/Work").join(n);
        for (file, what) in
            [("Away.md", "# Trip\n\n![map](Away.assets/map.png)\n"), ("Away.assets/map.png", "map"), ("Beach.assets/other.png", "o")]
        {
            std::fs::create_dir_all(at(file).parent().unwrap()).unwrap();
            std::fs::write(at(file), what).unwrap();
        }
        app.open(&at("Away.md"));
        app.side_act(sidebar::Side::Pin(at("Away.md"), true));
        app.side_act(sidebar::Side::Select(at("")));
        app.side_act(sidebar::Side::AskRename(at("Away.md")));
        app.side_act(sidebar::Side::Rename(at("Away.md"), "Beach".into()));
        let beach = at("Beach.md");
        let shown = |app: &mut App| {
            app.refresh_library();
            assert!(app.side.dialog.is_none());
            assert_eq!(app.s.tabs[0].path.as_deref(), Some(beach.as_path()));
            assert_eq!((app.s.tabs[0].title().as_str(), app.s.tabs[0].notice.is_none()), ("Beach.md", true));
            assert_eq!((&app.lib.data.recent[0].path, &app.lib.data.pins[0]), (&library::real(&beach), &library::real(&beach)));
            let rows: Vec<String> = controls(&frame(&ctx, app, vec![])).into_iter().filter_map(|(_, l)| l).collect();
            assert!(rows.iter().filter(|r| r.starts_with("Beach")).count() >= 3 && !rows.iter().any(|r| r.contains("Away")), "{rows:?}");
            assert_eq!(app.s.tabs[0].text, std::fs::read_to_string(&beach).unwrap());
        };
        shown(&mut app);
        let said = app.note.take().unwrap().0;
        assert_eq!(said, "Renamed. Its pictures are still in Away.assets: Beach.assets already exists");
        assert!(app.s.tabs[0].text.contains("(Away.assets/map.png)"), "where the picture is");
        app.s.set_text(0, app.s.tabs[0].text.clone() + "More.\n");
        app.keep_notes(false, None);
        assert!(std::fs::read_to_string(&beach).unwrap().ends_with("More.\n") && !at("Away.md").exists());

        std::fs::remove_dir_all(at("Beach.assets")).unwrap();
        app.side_act(sidebar::Side::Rename(beach.clone(), "Away".into()));
        app.side_act(sidebar::Side::Rename(at("Away.md"), "Beach".into()));
        shown(&mut app);
        assert!(app.note.is_none(), "{:?}", app.note);
        assert!(app.s.tabs[0].text.contains("(Beach.assets/map.png)") && at("Beach.assets/map.png").is_file());
    }

    /// A note is named from its first line and moved although the sidebar's lists can't be saved, and that is said.
    #[test]
    fn what_a_move_or_a_first_name_leaves_undone_is_said() {
        let d = Scratch::new("side-told");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        app.side_act(sidebar::Side::NewNote);
        app.side_act(sidebar::Side::NewFolder(d.0.join("Notes"), "Work".into()));
        let list = d.store().dir().join("library.json");
        std::fs::remove_file(&list).unwrap();
        std::fs::create_dir(&list).unwrap();
        app.note = None;
        app.s.set_text(app.s.active, "Plan\nmilk\n".into());
        app.keep_notes(false, None);
        let said = |app: &mut App| app.note.take().unwrap().0;
        assert!(said(&mut app).starts_with("Renamed. Couldn't save the sidebar's lists: "));
        app.side_act(sidebar::Side::Move(d.0.join("Notes/Plan.md"), d.0.join("Notes/Work")));
        assert!(said(&mut app).starts_with("Moved to Notes/Work. Couldn't save the sidebar's lists: "));
        assert_eq!(app.s.tabs[app.s.active].path.as_deref(), Some(d.0.join("Notes/Work/Plan.md").as_path()));
    }

    /// What is said in the bars and in a question is in the window and over nothing else, also in the smallest one. The answer that
    /// does what the question is about is the last one.
    #[test]
    fn notices_messages_and_questions_fit_the_window() {
        for size in [vec2(420.0, 300.0), vec2(920.0, 640.0)] {
            let d = Scratch::new("texts-fit");
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            theme::apply(&ctx, true, None);
            let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
            let file = d.0.join("a list of what to bring.md");
            std::fs::write(&file, "milk\n").unwrap();
            app.open(&file);
            app.side.open = false;
            let whole = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let texts = |app: &mut App| {
                let mut out = egui::FullOutput::default();
                for _ in 0..4 {
                    out = frame_in(&ctx, app, size, vec![]);
                }
                let text = |s: &egui::epaint::ClippedShape| match &s.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.galley.rect.translate(t.pos.to_vec2()), s.clip_rect)),
                    _ => None,
                };
                let all: Vec<_> = out.shapes.iter().filter_map(text).collect();
                (out, all)
            };

            app.say("Couldn't save plan.md: it's read-only. Press Ctrl+Shift+S to save your text to another file.");
            let (_, all) = texts(&mut app);
            let (_, said, clip) = all.iter().find(|t| t.0.starts_with("Couldn't save plan.md")).unwrap();
            assert!(clip.contains_rect(*said), "{size}: {said:?} in {clip:?}");
            let over = all.iter().filter(|t| t.2 == *clip && t.1.intersects(*said)).count();
            assert_eq!(over, 1, "{size}: nothing else is there");

            for (notice, answers) in [(Notice::Changed, &["Keep mine", "Reload"][..]), (Notice::Missing, &["Keep my text"])] {
                let i = app.s.active;
                app.s.tabs[i].notice = Some(notice);
                let (out, _) = texts(&mut app);
                for a in answers {
                    assert!(whole.contains(place_of(&out, a)), "{size}: {a} at {:?}", place_of(&out, a));
                }
                app.s.tabs[i].notice = None;
            }

            let (src, dest) = (d.0.join("a folder with a long name").join("plan.md"), app.lib.root.clone());
            for (q, last) in [
                (sidebar::Dialog::Outside { src: src.clone(), dest: dest.clone() }, "Move"),
                (sidebar::Dialog::Clear, "Clear"),
                (sidebar::Dialog::NewFolder { parent: dest, name: "Work".into(), focus: true }, "Create"),
                (sidebar::Dialog::Rename { path: src, name: "plan".into(), focus: true }, "Rename"),
            ] {
                app.side.dialog = Some(q);
                let (out, all) = texts(&mut app);
                let at = place_of(&out, "Cancel");
                let (_, done, _) = all.iter().rev().find(|t| t.0 == last).unwrap();
                assert!(done.left() > at.x && whole.contains_rect(*done), "{size}: {last} at {done:?}, Cancel at {at:?}");
            }
        }
    }

    /// What is typed while a question is open does not go into the note behind it, and Esc still answers it.
    #[test]
    fn a_question_has_the_keyboard() {
        let d = Scratch::new("question-keys");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let typed = |t: &str| vec![egui::Event::Text(t.into())];
        for q in [sidebar::Dialog::Clear, sidebar::Dialog::Outside { src: d.0.join("plan.md"), dest: app.lib.root.clone() }] {
            app.s.new_tab();
            app.focus_editor = true;
            (0..2).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
            frame(&ctx, &mut app, typed("a"));
            app.side.dialog = Some(q);
            (0..3).for_each(|_| drop(frame(&ctx, &mut app, vec![])));
            frame(&ctx, &mut app, typed("b"));
            assert_eq!(app.s.tabs[app.s.active].text, "a");
            frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
            assert!(app.side.dialog.is_none());
            frame(&ctx, &mut app, vec![]);
        }
    }

    #[test]
    fn clear_all_history_asks_first_and_touches_no_file() {
        let d = Scratch::new("clear-history");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let f = d.0.join("a.txt");
        std::fs::write(&f, "keep").unwrap();
        app.open(&f);
        app.side_act(sidebar::Side::AskClear);
        assert_eq!(app.lib.data.recent.len(), 1, "nothing before the answer");
        app.side_act(sidebar::Side::Clear);
        assert!(app.lib.data.recent.is_empty() && app.side.dialog.is_none());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "keep");
    }

    /// The sidebar open with Pinned, Recent and folders, a folder's notes listed: every control in it has a name.
    #[test]
    fn every_sidebar_control_has_a_name() {
        let d = Scratch::new("a11y-sidebar");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let root = app.lib.root.clone();
        let work = app.lib.new_folder(&root, "Work").unwrap();
        std::fs::write(work.join("Budget.md"), "# Budget\nrent\n").unwrap();
        let (a, b) = (d.0.join("todo.txt"), root.join("Ideas.md"));
        std::fs::write(&a, "milk\n").unwrap();
        std::fs::write(&b, "# Ideas\n").unwrap();
        app.open(&a);
        app.open(&b);
        app.lib.pin(&a, true).unwrap();
        app.side.open = true;
        app.side_act(sidebar::Side::Select(work.clone()));
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let all = controls(&out);
        let unnamed: Vec<_> = all.iter().filter(|(_, l)| l.is_none()).collect();
        assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
        let names: HashSet<String> = all.into_iter().filter_map(|(_, l)| l).collect();
        for want in ["Hide sidebar", "Search notes", "New note", "Clear all history", "New folder", "Folder Notes", "Folder Work"] {
            assert!(names.contains(want), "{want} missing from {names:?}");
        }
        for note in ["todo, ", "Ideas, ", "Budget, "] {
            assert!(names.iter().any(|n| n.starts_with(note)), "{note} missing from {names:?}");
        }
        // a search lists the notes that have the word, by name or text
        app.side.query = "rent".into();
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        assert!(names.contains("Clear search") && names.iter().any(|n| n.starts_with("Budget, ")), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with("todo, ")), "{names:?}");
        // the button and Ctrl+Shift+L hide it
        frame(&ctx, &mut app, vec![key(Key::L, Modifiers::COMMAND | Modifiers::SHIFT)]);
        assert!(!app.side.open && app.lib.data.open == Some(false));
    }

    /// Where a control is on the window, by its name (the centre of its AccessKit bounds).
    fn place_of(out: &egui::FullOutput, starts: &str) -> egui::Pos2 {
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let (_, n) =
            update.nodes.iter().find(|(_, n)| n.label().is_some_and(|l| l.starts_with(starts))).unwrap_or_else(|| panic!("no {starts}"));
        let b = n.bounds().unwrap();
        egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    }

    /// Tags from the sidebar: a note's right-click has Tags with a checkmark for each tag and a box to type a new one (named for
    /// screen readers); a tag set reads back from the file's `user.xdg.tags`; Tags lists the tags of the notes in the Notes folder
    /// and Recent, a click lists the notes with it, and a note's row names its tags.
    #[test]
    fn notes_are_tagged_from_the_sidebar() {
        let d = Scratch::new("tags-sidebar");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let root = app.lib.root.clone();
        let work = app.lib.new_folder(&root, "Work").unwrap();
        let budget = work.join("Budget.md");
        std::fs::write(&budget, "# Budget\n").unwrap();
        let outside = d.0.join("todo.txt");
        std::fs::write(&outside, "milk\n").unwrap();
        let never_opened = d.0.join("elsewhere.md");
        std::fs::write(&never_opened, "x").unwrap();
        app.open(&outside);
        app.side.open = true;

        app.side_act(sidebar::Side::Tag(budget.clone(), "red".into(), true));
        app.side_act(sidebar::Side::Tag(outside.clone(), "Red".into(), true));
        app.side_act(sidebar::Side::Tag(outside.clone(), "Errands".into(), true));
        app.lib.tags.add(&never_opened, "Red").unwrap();
        assert_eq!(app.lib.tags.get(&budget).unwrap(), ["Red"], "in the known spelling");
        if app.lib.tags.location(&budget).unwrap() == yggdrasil_tags::Where::Attribute {
            assert_eq!(yggdrasil_tags::xattr::get(&budget, yggdrasil_tags::ATTR).unwrap().unwrap(), b"Red");
        }
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        // a file outside the Notes folder that was never opened here is not listed: no home-wide scan
        assert!(names.contains("Tag Red, 2 notes") && names.contains("Tag Errands, 1 note"), "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("todo, ") && n.ends_with("tags: Red, Errands")), "{names:?}");

        app.side_act(sidebar::Side::ShowTag("Red".into()));
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        assert!(names.iter().any(|n| n.starts_with("Budget, ")), "the tag's notes listed: {names:?}");

        // the right-click menu: Tags, its checkmarks and the box for a new tag
        let at = place_of(&out, "todo, ");
        let click =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at), click(true), click(false)]);
        let out = frame(&ctx, &mut app, vec![]);
        let tags_at = place_of(&out, "Tags");
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(tags_at)]);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let all = controls(&out);
        let unnamed: Vec<_> = all.iter().filter(|(_, l)| l.is_none()).collect();
        assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
        let names: HashSet<String> = all.into_iter().filter_map(|(_, l)| l).collect();
        for want in ["Tags", "New tag", "Red", "Orange", "Gray", "Errands"] {
            assert!(names.contains(want), "{want} missing from {names:?}");
        }

        // untagged: off the list
        app.side_act(sidebar::Side::Tag(outside.clone(), "errands".into(), false));
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let names: HashSet<String> = controls(&out).into_iter().filter_map(|(_, l)| l).collect();
        assert!(!names.iter().any(|n| n.starts_with("Tag Errands")), "{names:?}");
        assert_eq!(app.lib.tags.get(&outside).unwrap(), ["Red"]);
    }

    fn press(at: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }
    }

    fn names(out: &egui::FullOutput) -> HashSet<String> {
        controls(out).into_iter().filter_map(|(_, l)| l).collect()
    }

    /// The Edit menu opened with the mouse, and what is in it.
    fn open_edit_menu(ctx: &egui::Context, app: &mut App) -> egui::FullOutput {
        let at = place_of(&frame(ctx, app, vec![]), "Edit");
        input_frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        input_frame(ctx, app, vec![press(at, egui::PointerButton::Primary, true)]);
        input_frame(ctx, app, vec![press(at, egui::PointerButton::Primary, false)]);
        input_frame(ctx, app, vec![])
    }

    /// The Edit menu's `entry` clicked, and the frame after it: what was copied, and whether the window was asked to paste.
    fn from_edit_menu(ctx: &egui::Context, app: &mut App, entry: &str) -> (Option<String>, bool) {
        let at = place_of(&open_edit_menu(ctx, app), entry);
        let (mut copied, mut paste) = (None, false);
        for events in [
            vec![egui::Event::PointerMoved(at), press(at, egui::PointerButton::Primary, true)],
            vec![press(at, egui::PointerButton::Primary, false)],
            vec![],
            vec![],
        ] {
            let out = input_frame(ctx, app, events);
            for c in out.platform_output.commands {
                if let egui::OutputCommand::CopyText(t) = c {
                    copied = Some(t);
                }
            }
            paste |= out.viewport_output.values().any(|v| v.commands.contains(&ViewportCommand::RequestPaste));
        }
        assert!(!egui::Popup::is_any_open(ctx), "{entry} closes the menu");
        (copied, paste)
    }

    /// Undo, Cut, Copy, Paste and Select all in the Edit menu, named with their keys, do in the text of the tab in front what the
    /// keys do, though the click on the menu took the keyboard and the selection from it.
    #[test]
    fn the_edit_menu_works_on_the_text_in_front() {
        let d = Scratch::new("edit-menu");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let mut app = three_tabs(&d, &ctx);
        app.act(&ctx, Act::Activate(1), Instant::now());
        frame(&ctx, &mut app, vec![]);
        let have = names(&open_edit_menu(&ctx, &mut app));
        for want in ["Undo Ctrl+Z", "Cut Ctrl+X", "Copy Ctrl+C", "Paste Ctrl+V", "Select all Ctrl+A"] {
            assert!(have.contains(want), "{want} missing from {have:?}");
        }
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        let texts = |app: &App| app.s.tabs.iter().map(|t| t.text.clone()).collect::<Vec<_>>();

        from_edit_menu(&ctx, &mut app, "Select all");
        assert_eq!(app.s.tabs[1].cursor.iter().max(), Some(&3), "all of it is selected");
        assert_eq!(app.s.tabs[1].cursor.iter().min(), Some(&0));
        assert_eq!(from_edit_menu(&ctx, &mut app, "Copy").0.as_deref(), Some("two"));
        assert_eq!(texts(&app), ["one", "two", "three"]);
        assert_eq!(from_edit_menu(&ctx, &mut app, "Cut").0.as_deref(), Some("two"));
        assert_eq!(texts(&app), ["one", "", "three"]);
        from_edit_menu(&ctx, &mut app, "Undo");
        assert_eq!(texts(&app), ["one", "two", "three"]);

        // the window reads the clipboard and hands over what is on it, which goes where the cursor is
        from_edit_menu(&ctx, &mut app, "Select all");
        assert!(from_edit_menu(&ctx, &mut app, "Paste").1, "the window is asked for the clipboard");
        input_frame(&ctx, &mut app, vec![egui::Event::Paste("2\r\n".into())]);
        assert_eq!(texts(&app), ["one", "2\n", "three"]);
    }

    /// On a formatted page the Edit menu has only what works there: Select all, Copy once something is selected, neither while the
    /// Draw switch is on but Paste picture, and Undo once there is ink to undo.
    #[test]
    fn the_edit_menu_on_a_page_has_only_what_works_there() {
        let d = Scratch::new("edit-menu-page");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        theme::apply(&ctx, true, None);
        let note = d.0.join("plan.md");
        std::fs::write(&note, "lighthouse\n").unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&note).unwrap();
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        frame(&ctx, &mut app, vec![]);
        let have = |out: &egui::FullOutput| {
            let all = names(out);
            ["Undo", "Cut", "Copy", "Paste", "Select all"]
                .into_iter()
                .filter(|w| all.iter().any(|n| n.strip_prefix(w).is_some_and(|k| k.starts_with(" Ctrl+"))))
                .collect::<Vec<_>>()
        };
        assert_eq!(have(&open_edit_menu(&ctx, &mut app)), ["Select all"]);
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        from_edit_menu(&ctx, &mut app, "Select all");
        assert_eq!(have(&open_edit_menu(&ctx, &mut app)), ["Copy", "Select all"]);
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.selected.is_some(), "Esc closed the menu, and that alone");
        assert_eq!(from_edit_menu(&ctx, &mut app, "Copy").0.as_deref(), Some("lighthouse"));

        app.act(&ctx, Act::Draw, Instant::now());
        frame(&ctx, &mut app, vec![]);
        assert!(app.selected.is_none(), "drawing lets the selection go");
        let out = open_edit_menu(&ctx, &mut app);
        assert_eq!(have(&out), [""; 0]);
        assert!(names(&out).contains("Paste picture Ctrl+V") && !have(&out).contains(&"Undo"), "{:?}", names(&out));
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        let from = app.text_rect.center();
        for e in [
            egui::Event::PointerMoved(from),
            press(from, egui::PointerButton::Primary, true),
            egui::Event::PointerMoved(from + vec2(60.0, 0.0)),
            press(from + vec2(60.0, 0.0), egui::PointerButton::Primary, false),
        ] {
            input_frame(&ctx, &mut app, vec![e]);
        }
        let strokes = |app: &App| app.s.tabs[0].sheet.as_ref().map_or(0, |s| s.ink.strokes.len());
        assert_eq!(strokes(&app), 1);
        // in both views Undo is the text's, though the page beside it has ink
        app.act(&ctx, Act::ToggleBoth, Instant::now());
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![egui::Event::Text("x".into())]);
        assert_eq!(app.s.tabs[0].text.len(), "xlighthouse\n".len());
        from_edit_menu(&ctx, &mut app, "Undo");
        assert_eq!((app.s.tabs[0].text.as_str(), strokes(&app)), ("lighthouse\n", 1));
        app.act(&ctx, Act::ToggleView, Instant::now());
        from_edit_menu(&ctx, &mut app, "Undo");
        assert_eq!(strokes(&app), 0, "Undo takes the stroke back");
        assert_eq!(std::fs::read_to_string(&note).unwrap(), "lighthouse\n");
    }

    /// Notes with `text` as a note's formatted page.
    fn page_of(d: &Scratch, ctx: &egui::Context, text: &str) -> App {
        ctx.enable_accesskit();
        theme::apply(ctx, true, None);
        let note = d.0.join("page.md");
        std::fs::write(&note, text).unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&note).unwrap();
        let mut app = App::new(ctx, d.store(), s, notes_lib(d), None);
        input_frame(ctx, &mut app, vec![]);
        input_frame(ctx, &mut app, vec![]);
        app
    }

    /// Where the page's piece of text `label` is, as last drawn.
    fn piece(ctx: &egui::Context, app: &mut App, label: &str) -> egui::Rect {
        let out = input_frame(ctx, app, vec![]);
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        // (the text of a label is its value)
        let named = |n: &egui::accesskit::Node| n.role() == egui::accesskit::Role::Label && n.value().or(n.label()) == Some(label);
        let (_, n) = update.nodes.iter().find(|(_, n)| named(n)).unwrap_or_else(|| panic!("no {label}"));
        let b = n.bounds().unwrap();
        egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32))
    }

    /// The mouse pressed at the first of `pts`, drawn through the others and let go at the last, a frame for each.
    fn mouse_drag(ctx: &egui::Context, app: &mut App, pts: &[egui::Pos2]) {
        let last = pts[pts.len() - 1];
        input_frame(ctx, app, vec![egui::Event::PointerMoved(pts[0])]);
        input_frame(ctx, app, vec![press(pts[0], egui::PointerButton::Primary, true)]);
        for p in &pts[1..] {
            input_frame(ctx, app, vec![egui::Event::PointerMoved(*p)]);
        }
        input_frame(ctx, app, vec![press(last, egui::PointerButton::Primary, false)]);
    }

    /// What Ctrl+C puts on the clipboard, if anything.
    fn copied(ctx: &egui::Context, app: &mut App) -> Option<String> {
        input_frame(ctx, app, vec![egui::Event::Copy]).platform_output.commands.into_iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t),
            _ => None,
        })
    }

    const BLOCKS: &str = "# Coast in May\n\nTwo **nig**hts by the [sea](b.md),\nand a walk.  \nThen home.\n\n\
        - [x] book the room\n- [ ] the early train\n  1. seats\n  2. lunch\n\n> A quiet place.\n\n\
        | Day | Tide |\n| --- | --- |\n| Mon | low |\n| Tue | |\n\n```sh\necho low tide\n\n  date\n```\n\n- last\n\n  more of it\n";

    /// Ctrl+A takes all of a page, and the copy has it in reading order: an empty line between blocks, a list's items on their
    /// lines with their marks, a table's cells with tabs between them, code as it is, and no space in a word that is half bold.
    #[test]
    fn all_of_a_page_is_copied_as_plain_text() {
        let d = Scratch::new("page-copy");
        let ctx = egui::Context::default();
        let mut app = page_of(&d, &ctx, BLOCKS);
        assert_eq!(copied(&ctx, &mut app), None, "nothing is selected");
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert_eq!(
            copied(&ctx, &mut app).unwrap(),
            "Coast in May\n\nTwo nights by the sea, and a walk.\nThen home.\n\n\
             - [x] book the room\n- [ ] the early train\n  1. seats\n  2. lunch\n\nA quiet place.\n\n\
             Day\tTide\nMon\tlow\nTue\t\n\necho low tide\n\n  date\n\n- last\n\n  more of it"
        );
        assert_eq!(app.s.tabs[0].text, BLOCKS);
        // (a slow frame has both keys)
        app.act(&ctx, Act::Unselect, Instant::now());
        let out = input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND), egui::Event::Copy]);
        assert!(matches!(&out.platform_output.commands[..], [egui::OutputCommand::CopyText(t)] if t.starts_with("Coast in May")));
        // in a field to type in, both keys are the field's
        app.act(&ctx, Act::Unselect, Instant::now());
        app.act(&ctx, Act::Find, Instant::now());
        input_frame(&ctx, &mut app, vec![]);
        input_frame(&ctx, &mut app, vec![egui::Event::Text("tide".into())]);
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert!(app.selected.is_none());
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("tide"));
    }

    /// The mouse takes text across headings, paragraphs, lists, tables and code, down or up; a double click a word (half of it
    /// bold too), a triple click a paragraph or a line of code; a click elsewhere, or Esc, lets it go.
    #[test]
    fn text_on_a_page_is_selected_with_the_mouse() {
        let d = Scratch::new("page-mouse");
        let ctx = egui::Context::default();
        let mut app = page_of(&d, &ctx, BLOCKS);
        let heading = piece(&ctx, &mut app, "Coast in May");
        let code = piece(&ctx, &mut app, "echo low tide\n\n  date");
        let room = piece(&ctx, &mut app, "book the room");
        let quiet = piece(&ctx, &mut app, "A quiet place.");
        let (from, to) = (heading.left_center() + vec2(1.0, 0.0), quiet.right_center());
        let all = "Coast in May\n\nTwo nights by the sea, and a walk.\nThen home.\n\n- [x] book the room\n- [ ] the early train\n  \
                   1. seats\n  2. lunch\n\nA quiet place.";
        mouse_drag(&ctx, &mut app, &[from, room.center(), to]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some(all));
        mouse_drag(&ctx, &mut app, &[to, room.center(), from]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some(all), "upwards too");
        // from one item to the next: both have their marks; within one there is none
        let train = piece(&ctx, &mut app, "the early train");
        mouse_drag(&ctx, &mut app, &[room.left_center(), train.right_center()]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("- [x] book the room\n- [ ] the early train"));
        mouse_drag(&ctx, &mut app, &[room.left_center(), room.right_center()]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("book the room"));
        // a cell to the one below it, and on into the code
        let (tide, low) = (piece(&ctx, &mut app, "Tide"), piece(&ctx, &mut app, "low"));
        mouse_drag(&ctx, &mut app, &[tide.left_center(), low.right_center()]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("Tide\nMon\tlow"));
        mouse_drag(&ctx, &mut app, &[low.left_center(), code.left_top() + vec2(1.0, 4.0)]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("low\nTue"));

        let clicks = |app: &mut App, at: egui::Pos2, n: usize| {
            // (each time long after the last, so that the clicks are counted from one)
            ctx.data_mut(|d| d.clear());
            for _ in 0..n {
                mouse_drag(&ctx, app, &[at]);
            }
            copied(&ctx, app)
        };
        let nig = piece(&ctx, &mut app, "nig");
        assert_eq!(clicks(&mut app, nig.center(), 1), None, "a click lets it go");
        assert_eq!(clicks(&mut app, nig.center(), 2).as_deref(), Some("nights"));
        assert_eq!(clicks(&mut app, nig.center(), 3).as_deref(), Some("Two nights by the sea, and a walk.\nThen home."));
        // (a slow frame has both clicks)
        ctx.data_mut(|d| d.clear());
        let click = [true, false].map(|down| press(nig.center(), egui::PointerButton::Primary, down));
        input_frame(&ctx, &mut app, [click.clone(), click].concat());
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("nights"));
        let first_line = code.left_top() + vec2(6.0, 6.0);
        assert_eq!(clicks(&mut app, first_line, 2).as_deref(), Some("echo"));
        assert_eq!(clicks(&mut app, first_line, 3).as_deref(), Some("echo low tide"));
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert_eq!(copied(&ctx, &mut app), None, "Esc lets it go");
        // a question over the window has the keys: Esc answers it, and the selection stays
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        app.side.dialog = Some(sidebar::Dialog::Clear);
        input_frame(&ctx, &mut app, vec![]);
        assert_eq!(copied(&ctx, &mut app), None);
        input_frame(&ctx, &mut app, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.side.dialog.is_none() && app.selected.is_some());
    }

    /// A selection stays as the page is scrolled and zoomed, grows past the window's edge while the mouse is held there, and is
    /// gone when the text changes. With nothing going on the window does no work.
    #[test]
    fn a_selection_outlives_scrolling_and_asks_for_no_frames() {
        let d = Scratch::new("page-scroll");
        let ctx = egui::Context::default();
        let mut app = page_of(&d, &ctx, &long_readme());
        let top = piece(&ctx, &mut app, "Project");
        let at = app.text_rect.center();
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(top.left_center())]);
        input_frame(&ctx, &mut app, vec![press(top.left_center(), egui::PointerButton::Primary, true)]);
        for _ in 0..30 {
            input_frame(&ctx, &mut app, wheel(at, -400.0));
        }
        input_frame(&ctx, &mut app, vec![press(at, egui::PointerButton::Primary, false)]);
        for _ in 0..60 {
            input_frame(&ctx, &mut app, vec![]);
        }
        let text = copied(&ctx, &mut app).unwrap();
        assert!(text.starts_with("Project\n\nIntro paragraph.\n\nSection 1\n\n") && text.contains("\n\nSection 9\n\n"), "{text}");
        app.act(&ctx, Act::ZoomBy(1.3), Instant::now());
        input_frame(&ctx, &mut app, vec![]);
        assert_eq!(copied(&ctx, &mut app).as_ref(), Some(&text));
        // (the cache is written half a second after the zoom)
        frames_until(&ctx, &mut app, "the zoom kept", |app| !app.s.needs_write());
        let mut out = input_frame(&ctx, &mut app, vec![]);
        for _ in 0..10 {
            out = input_frame(&ctx, &mut app, vec![]);
        }
        assert!(app.selected.is_some());
        let soonest = out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
        assert!(soonest > Duration::from_secs(60), "a selection asks for no frame: {soonest:?}");

        // held below the page, the page comes along
        app.act(&ctx, Act::SelectPage, Instant::now());
        let p = egui::pos2(at.x, app.text_rect.top() + 100.0);
        let below = egui::pos2(at.x, app.text_rect.bottom() + 15.0);
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p), press(p, egui::PointerButton::Primary, true)]);
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(below)]);
        for _ in 0..5 {
            input_frame(&ctx, &mut app, vec![]);
        }
        let few = copied(&ctx, &mut app).unwrap().len();
        for _ in 0..200 {
            input_frame(&ctx, &mut app, vec![]);
        }
        assert!(copied(&ctx, &mut app).unwrap().len() > few + 300);
        app.s.set_text(0, "other\n".into());
        input_frame(&ctx, &mut app, vec![]);
        assert!(app.selected.is_none(), "another text");
    }

    /// Nothing is selected while the Draw switch is on, nor by a finger, which scrolls; on such a screen the mouse still selects
    /// and does not scroll.
    #[test]
    fn a_finger_scrolls_and_the_pen_draws_and_neither_selects() {
        let d = Scratch::new("page-finger");
        let ctx = egui::Context::default();
        let mut app = page_of(&d, &ctx, &long_readme());
        let at = app.text_rect.center();
        let up: Vec<egui::Pos2> = (0..8).map(|k| at - vec2(0.0, k as f32 * 20.0)).collect();
        let intro = |app: &mut App| piece(&ctx, app, "Intro paragraph.").top();
        let was = intro(&mut app);
        // (the first finger tells egui that there is a touch screen, the second scrolls)
        finger_stroke(&ctx, &mut app, 1, &up);
        finger_stroke(&ctx, &mut app, 2, &up);
        for _ in 0..200 {
            input_frame(&ctx, &mut app, vec![]);
        }
        let now = intro(&mut app);
        assert!(now < was - 60.0, "the finger scrolls: {was} {now}");
        assert!(app.selected.is_none() && copied(&ctx, &mut app).is_none(), "and selects nothing");
        mouse_drag(&ctx, &mut app, &up);
        for _ in 0..20 {
            input_frame(&ctx, &mut app, vec![]);
        }
        assert!((intro(&mut app) - now).abs() < 2.0, "the mouse does not scroll");
        assert!(copied(&ctx, &mut app).is_some_and(|t| t.len() > 100), "it selects");
        // the finger scrolls on with the selection there, and its tap lets it go
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        finger_stroke(&ctx, &mut app, 3, &up);
        assert!(intro(&mut app) < now - 60.0 && app.selected.is_some());
        for _ in 0..200 {
            input_frame(&ctx, &mut app, vec![]);
        }
        finger_stroke(&ctx, &mut app, 4, &[at]);
        assert!(app.selected.is_none());

        app.act(&ctx, Act::Draw, Instant::now());
        input_frame(&ctx, &mut app, vec![]);
        mouse_drag(&ctx, &mut app, &up);
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert!(app.selected.is_none() && copied(&ctx, &mut app).is_none());
        assert_eq!(strokes(&app).len(), 1, "the mouse draws");
        // the switch off again, the text under the ink is selected
        app.act(&ctx, Act::Draw, Instant::now());
        input_frame(&ctx, &mut app, vec![]);
        mouse_drag(&ctx, &mut app, &up);
        assert!(copied(&ctx, &mut app).is_some_and(|t| t.len() > 100) && strokes(&app).len() == 1);
    }

    /// A link opens by a click; a drag from it selects and opens nothing.
    #[test]
    fn a_link_on_a_page_opens_by_a_click_and_is_selected_by_a_drag() {
        let d = Scratch::new("page-link");
        let ctx = egui::Context::default();
        std::fs::write(d.0.join("b.md"), "# Sea\n").unwrap();
        let mut app = page_of(&d, &ctx, BLOCKS);
        let (sea, home) = (piece(&ctx, &mut app, "sea"), piece(&ctx, &mut app, "Then home."));
        mouse_drag(&ctx, &mut app, &[sea.left_center(), sea.center(), home.right_center()]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("sea, and a walk.\nThen home."));
        assert_eq!(app.s.tabs.len(), 1);
        mouse_drag(&ctx, &mut app, &[sea.center()]);
        assert_eq!(app.s.tabs.len(), 2, "the click opens it");
        assert!(app.selected.is_none());
    }

    /// In both views the window has one selection: the page's until the text has the cursor again. Ctrl+C and the menu's Copy
    /// take the one there is; the menu's Select all is the text's.
    #[test]
    fn both_views_have_one_selection() {
        let d = Scratch::new("page-both");
        let ctx = egui::Context::default();
        let mut app = page_of(&d, &ctx, "# Title\n\nlighthouse\n");
        app.act(&ctx, Act::ToggleBoth, Instant::now());
        input_frame(&ctx, &mut app, vec![]);
        input_frame(&ctx, &mut app, vec![]);
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("# Title\n\nlighthouse\n"), "the text has the keyboard");
        let word = piece(&ctx, &mut app, "lighthouse");
        mouse_drag(&ctx, &mut app, &[word.left_center(), word.right_center()]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("lighthouse"));
        assert_eq!(from_edit_menu(&ctx, &mut app, "Copy").0.as_deref(), Some("lighthouse"));
        input_frame(&ctx, &mut app, vec![key(Key::A, Modifiers::COMMAND)]);
        assert_eq!(copied(&ctx, &mut app).as_deref(), Some("Title\n\nlighthouse"), "the page has it");
        from_edit_menu(&ctx, &mut app, "Select all");
        assert!(app.selected.is_none());
        assert_eq!(from_edit_menu(&ctx, &mut app, "Copy").0.as_deref(), Some("# Title\n\nlighthouse\n"));
        // a press on the page of the tab group behind brings it in front and selects there, though its tools, which show now, move
        // the page down under the mouse
        app.s.new_tab();
        app.s.send_aside(1);
        for _ in 0..3 {
            input_frame(&ctx, &mut app, vec![]);
        }
        assert_eq!(app.s.active, 1);
        let word = piece(&ctx, &mut app, "lighthouse");
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(word.center())]);
        input_frame(&ctx, &mut app, vec![press(word.center(), egui::PointerButton::Primary, true)]);
        let moved = piece(&ctx, &mut app, "lighthouse");
        assert!(app.s.active == 0 && moved.top() > word.bottom(), "{word:?} {moved:?}");
        assert_eq!(copied(&ctx, &mut app), None, "the mouse has not moved");
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(moved.right_center())]);
        input_frame(&ctx, &mut app, vec![press(moved.right_center(), egui::PointerButton::Primary, false)]);
        let half = copied(&ctx, &mut app).unwrap();
        assert!("lighthouse".ends_with(&half) && (4..7).contains(&half.len()), "{half}");
    }

    /// `FILE#heading`, handed over by another start: the file's page in front, at that heading, also when its tab showed the text.
    #[test]
    fn a_file_named_with_a_heading_opens_at_it() {
        let d = Scratch::new("file-heading");
        let ctx = egui::Context::default();
        theme::apply(&ctx, true, None);
        let note = d.0.join("trip.md");
        std::fs::write(&note, format!("# Trip\n\n{}## The way back\n\n{}", "Walk.\n\n".repeat(80), "Sleep.\n\n".repeat(80))).unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&note).unwrap();
        s.toggle_formatted(0);
        s.new_tab();
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        frame(&ctx, &mut app, vec![]);
        app.inbox.lock().unwrap().push(vec![d.0.join("trip.md#The way back")]);
        app.intake(&ctx);
        assert_eq!((app.s.tabs.len(), app.s.active, app.s.tabs[0].formatted), (2, 0, true));
        let mut shown = page::Out::default();
        for _ in 0..40 {
            let mut out = ctx.run_ui(Default::default(), |ui| shown = app.page_view(ui, &theme::palette_for(true, None), 0, None, true));
            out.textures_delta.clear();
        }
        // (the 81st of the page's blocks, after the title and its eighty paragraphs)
        assert!(shown.offset > 500.0 && (shown.tops[81] - shown.offset).abs() < 10.0, "{} {}", shown.tops[81], shown.offset);
        // another file opened after it is not searched for that heading
        std::fs::write(d.0.join("other.md"), "# Other\n").unwrap();
        app.open_named(&d.0.join("trip.md#The way back"));
        app.open_named(&d.0.join("other.md"));
        assert_eq!(app.anchor, None);
        // a file that is not there has no heading to go to: it is a new file's whole name, as it always was
        app.open_named(&d.0.join("new.md#x"));
        assert_eq!((app.s.tabs[app.s.active].path.as_deref(), &app.anchor), (Some(d.0.join("new.md#x").as_path()), &None));
    }

    /// Another program writes a file while the window stays in front: neither the beat that keeps the notes nor the first Ctrl+S
    /// writes over it, and the tab asks. What was typed stays in the tab.
    #[test]
    fn a_file_changed_meanwhile_is_not_written_over_before_the_answer() {
        let d = Scratch::new("changed-meanwhile");
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        let root = app.lib.root.clone();
        std::fs::create_dir_all(&root).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        let (note, outside) = (root.join("list.md"), d.0.join("todo.txt"));
        for p in [&note, &outside] {
            std::fs::write(p, "milk\n").unwrap();
            app.open(p);
            let i = app.s.active;
            frame(&ctx, &mut app, vec![]);
            app.s.set_text(i, "milk, flour\n".into());
            std::fs::write(p, "milk, eggs, from elsewhere\n").unwrap();
            app.keep_notes(false, None);
            if p == &outside {
                app.act(&ctx, Act::Save, Instant::now());
            }
            assert_eq!((read(p).as_str(), app.s.tabs[i].notice), ("milk, eggs, from elsewhere\n", Some(Notice::Changed)));
            assert_eq!(app.s.tabs[i].text, "milk, flour\n");
            app.act(&ctx, Act::KeepMine, Instant::now());
            app.act(&ctx, Act::Save, Instant::now());
            assert_eq!(read(p), "milk, flour\n", "after the answer");
        }

        // gone, which the tab said, and there again with another text before Ctrl+S
        let i = app.s.active;
        std::fs::remove_file(&outside).unwrap();
        app.s.check_files();
        assert_eq!(app.s.tabs[i].notice, Some(Notice::Missing));
        std::fs::write(&outside, "made anew\n").unwrap();
        app.act(&ctx, Act::Save, Instant::now());
        assert_eq!((read(&outside).as_str(), app.s.tabs[i].notice), ("made anew\n", Some(Notice::Changed)));

        // the note closed before that was said: its tab stays, in front, and asks; closed again, it goes
        app.s.set_text(0, "milk, flour, salt\n".into());
        std::fs::write(&note, "from elsewhere\n").unwrap();
        app.act(&ctx, Act::Close(0), Instant::now());
        assert_eq!((app.s.tabs.len(), app.s.active, app.s.tabs[0].notice), (2, 0, Some(Notice::Changed)));
        app.act(&ctx, Act::Close(0), Instant::now());
        assert_eq!((app.s.tabs.len(), read(&note).as_str()), (1, "from elsewhere\n"));
        assert!(app.s.undo_close() && app.s.tabs[0].text == "milk, flour, salt\n", "Undo has the text");
    }

    /// Notes with three untitled tabs ("one", "two", "three"), the first in front.
    fn three_tabs(d: &Scratch, ctx: &egui::Context) -> App {
        let mut s = Session::restore(d.store().load());
        for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
            if n > 0 {
                s.new_tab();
            }
            s.set_text(s.active, text.into());
        }
        s.activate(0);
        theme::apply(ctx, true, None);
        App::new(ctx, d.store(), s, notes_lib(d), None)
    }

    fn group_texts(app: &App, right: bool) -> Vec<&str> {
        app.s.tabs.iter().filter(|t| t.right == right).map(|t| t.text.as_str()).collect()
    }

    /// A tab dragged by its title to the window's right edge: two tab groups, the dragged one on the right and in front, a
    /// divider between them; the tabs written as on closing and read again (a restart): the same two groups and divider.
    #[test]
    fn a_tab_dragged_to_the_right_edge_splits_the_window_and_a_restart_keeps_it() {
        let d = Scratch::new("drag-split");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = three_tabs(&d, &ctx);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let tab = place_of(&out, "two");
        let edge = egui::pos2(1270.0, 450.0);
        let left = egui::PointerButton::Primary;
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(tab)]);
        frame(&ctx, &mut app, vec![press(tab, left, true)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(tab + vec2(30.0, 40.0))]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(egui::pos2(900.0, 450.0))]);
        assert!(egui::DragAndDrop::has_payload_of_type::<TabDrag>(&ctx), "the tab is being dragged");
        assert!(app.s.split.is_none(), "nothing happens before it is dropped");
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(edge)]);
        frame(&ctx, &mut app, vec![press(edge, left, false)]);
        assert!(app.s.split.is_some(), "dropped at the right edge: two groups");
        assert_eq!((group_texts(&app, false), group_texts(&app, true)), (vec!["one", "three"], vec!["two"]));
        assert_eq!(app.s.tabs[app.s.active].text, "two");
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let all = controls(&out);
        let unnamed: Vec<_> = all.iter().filter(|(_, l)| l.is_none()).collect();
        assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
        let seen = names(&out);
        assert!(seen.contains("Divider between the tab groups"), "{seen:?}");
        for want in ["one", "two", "three"] {
            assert!(seen.contains(&format!("{want}, not saved")), "{want} missing from {seen:?}");
        }
        // the divider dragged: the left group gets a third of the width
        let div = place_of(&out, "Divider between the tab groups");
        let to = egui::pos2(div.x - 300.0, div.y);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(div)]);
        frame(&ctx, &mut app, vec![press(div, left, true)]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(div - vec2(20.0, 0.0))]);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(to)]);
        frame(&ctx, &mut app, vec![press(to, left, false)]);
        let ratio = app.s.split.unwrap().ratio;
        assert!(ratio < 0.4, "{ratio}");

        // as on closing the window, then a new start from what was written
        let (shown, active) = (app.s.shown(), app.s.active);
        eframe::App::on_exit(&mut app);
        drop(app);
        let mut back = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        assert_eq!((group_texts(&back, false), group_texts(&back, true)), (vec!["one", "three"], vec!["two"]));
        assert_eq!((back.s.shown(), back.s.active), (shown, active));
        assert!((back.s.split.unwrap().ratio - ratio).abs() < 0.001);
        frame(&ctx, &mut back, vec![]);
        let out = frame(&ctx, &mut back, vec![]);
        assert!(names(&out).contains("Divider between the tab groups"));
    }

    /// Right-click a tab > Open to the side: two groups. A click on the other group brings it in front, and keys act there
    /// (Ctrl+W closes its tab, Ctrl+T opens one in it); closing the last tab of a side joins the groups.
    #[test]
    fn open_to_the_side_from_the_menu_and_keys_follow_the_group_clicked() {
        let d = Scratch::new("menu-split");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = three_tabs(&d, &ctx);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let at = place_of(&out, "three");
        let right = egui::PointerButton::Secondary;
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at), press(at, right, true), press(at, right, false)]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(names(&out).contains("Close tab"), "the tab's menu: {:?}", names(&out));
        let item = place_of(&out, "Open to the side");
        let left = egui::PointerButton::Primary;
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(item), press(item, left, true), press(item, left, false)]);
        assert_eq!((group_texts(&app, false), group_texts(&app, true)), (vec!["one", "two"], vec!["three"]));
        assert_eq!(app.s.tabs[app.s.active].text, "three");

        // a click in the left group's text: keys act there now
        frame(&ctx, &mut app, vec![]);
        let spot = egui::pos2(200.0, 500.0);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(spot), press(spot, left, true), press(spot, left, false)]);
        assert_eq!(app.s.tabs[app.s.active].text, "one", "the group clicked is in front");
        frame(&ctx, &mut app, vec![key(Key::T, Modifiers::COMMAND)]);
        assert_eq!(group_texts(&app, false), ["one", "two", ""], "Ctrl+T: a new tab in the group clicked");
        frame(&ctx, &mut app, vec![key(Key::W, Modifiers::COMMAND)]);
        assert_eq!(group_texts(&app, false), ["one", "two"]);
        assert_eq!(group_texts(&app, true), ["three"], "the other group untouched");

        // the right group's last tab closed with its close button: one group again
        let out = frame(&ctx, &mut app, vec![]);
        let close = place_of(&out, "Close three");
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(close), press(close, left, true), press(close, left, false)]);
        assert!(app.s.split.is_none() && app.s.tabs.iter().all(|t| !t.right));
        assert_eq!(app.s.tabs.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(!names(&out).contains("Divider between the tab groups"));
    }

    /// A long Markdown file, as a README is: sections with a heading, paragraphs, a list and code.
    fn long_readme() -> String {
        let mut t = String::from("# Project\n\nIntro paragraph.\n\n");
        for n in 1..=40 {
            t.push_str(&format!("## Section {n}\n\n"));
            for p in 0..(1 + n % 4) {
                t.push_str(&format!("Paragraph {p} of section {n}, long enough to take a line or two of the page. ").repeat(3));
                t.push_str("\n\n");
            }
            if n % 3 == 0 {
                t.push_str("- one item\n- another item\n- a third\n\n");
            }
            if n % 5 == 0 {
                t.push_str("```sh\necho one\necho two\n```\n\n");
            }
        }
        t
    }

    /// How many headings come before the top of a side of both views (its blocks' places and its scroll).
    fn headings_above(blocks: &[md::Block], tops: &[f32], offset: f32) -> usize {
        blocks.iter().zip(tops).filter(|(b, y)| matches!(b, md::Block::Heading { .. }) && **y <= offset + 1.0).count()
    }

    fn wheel(at: egui::Pos2, dy: f32) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]
    }

    /// Both views: Ctrl+Shift+E shows a Markdown tab's text on the left and its page on the right. Scrolling either side
    /// keeps the other at the same heading; typing shows on the page at once; the mode comes back per tab. So it is in the
    /// editor of large files.
    #[test]
    fn both_views_keep_both_sides_at_the_same_heading_while_scrolling() {
        for large in [false, true] {
            both_views_scroll_together(large);
        }
    }

    fn both_views_scroll_together(large: bool) {
        let d = Scratch::new(&format!("both-views-{large}"));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let file = d.0.join("README.md");
        std::fs::write(&file, long_readme()).unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&file).unwrap();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        if large {
            app.large.insert(app.s.tabs[0].id, large::Editor::new(&app.s.tabs[0].text, None));
        }
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND | Modifiers::SHIFT)]);
        let t = &app.s.tabs[0];
        assert!(t.both && !t.formatted, "Ctrl+Shift+E: both views");
        let out = frame(&ctx, &mut app, vec![]);
        for want in ["Both views", "Formatted", "Source"] {
            assert!(names(&out).contains(want), "{want} missing");
        }
        let id = app.s.tabs[0].id;
        let at_same_heading = |app: &App| {
            let tw = &app.twins[&id];
            let blocks = &app.pages.iter().find(|p| p.id == id).unwrap().blocks;
            (headings_above(blocks, &tw.text, tw.text_off), headings_above(blocks, &tw.page, tw.page_off))
        };
        for (x, dy) in [(300.0, -2600.0), (1000.0, -1900.0), (300.0, 1200.0), (1000.0, -5000.0)] {
            frame(&ctx, &mut app, wheel(egui::pos2(x, 450.0), dy));
            for _ in 0..90 {
                frame(&ctx, &mut app, vec![]);
            }
            let (text, page) = at_same_heading(&app);
            assert!(text >= 3, "scrolled well into the file: {text}");
            assert_eq!(
                text,
                page,
                "the text and the page at the same heading (after a scroll on the {})",
                if x < 640.0 { "text" } else { "page" }
            );
        }
        // typed in the text: on the page at once
        let blocks = app.pages.iter().find(|p| p.id == id).unwrap().blocks.len();
        app.s.set_text(0, format!("{}\n## Added\n", app.s.tabs[0].text));
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.pages.iter().find(|p| p.id == id).unwrap().blocks.len(), blocks + 1);
        // Ctrl+E from both views: the page; Ctrl+E again: the text
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND)]);
        assert!(app.s.tabs[0].formatted && !app.s.tabs[0].both);
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND)]);
        assert!(!app.s.tabs[0].formatted && !app.s.tabs[0].both);
    }

    /// The new keys do what they say and nothing else, and no key is listed twice in docs/keys/notes.md.
    #[test]
    fn the_new_shortcuts_do_not_clash() {
        let d = Scratch::new("keys-clash");
        let ctx = egui::Context::default();
        let file = d.0.join("a.md");
        std::fs::write(&file, "# A\n").unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&file).unwrap();
        s.new_tab();
        s.activate(0);
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        let state = |app: &App| {
            let t = &app.s.tabs[app.s.active];
            (t.formatted, t.both, app.s.tabs.len(), app.s.split.is_some(), app.side.open, app.find.is_some())
        };
        assert_eq!(state(&app), (true, false, 2, false, false, false));
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND | Modifiers::SHIFT)]);
        assert_eq!(state(&app), (false, true, 2, false, false, false), "Ctrl+Shift+E: both views only");
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND)]);
        assert_eq!(state(&app), (true, false, 2, false, false, false), "Ctrl+E: the page only");
        frame(&ctx, &mut app, vec![key(Key::Backslash, Modifiers::COMMAND)]);
        assert_eq!(state(&app), (true, false, 2, true, false, false), "Ctrl+\\: to the side only");
        assert!(app.s.tabs[app.s.active].right);
        // on a text file Ctrl+Shift+E does nothing
        app.act(&ctx, Act::Activate(1), Instant::now());
        frame(&ctx, &mut app, vec![key(Key::E, Modifiers::COMMAND | Modifiers::SHIFT)]);
        assert!(!app.s.tabs[1].both);

        let doc = include_str!("../docs/KEYS.md");
        let mut seen = HashSet::new();
        for row in doc.lines().filter(|l| l.starts_with("| ") && !l.starts_with("| Keys") && !l.starts_with("| ---")) {
            let keys = row.split('|').nth(1).unwrap().trim();
            for k in keys.split([',', '/']).map(str::trim).filter(|k| !k.is_empty()) {
                assert!(seen.insert(k.to_string()), "{k} is listed twice");
            }
        }
        for want in ["Ctrl + Shift + E", "Ctrl + \\", "Ctrl + Shift + D", "Ctrl + Y"] {
            assert!(seen.contains(want), "{want} not in the keys doc");
        }
    }

    /// A frame with the input as the window gets it (the pen's added, touches told from it).
    fn input_frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut raw = egui::RawInput { events, ..Default::default() };
        eframe::App::raw_input_hook(app, ctx, &mut raw);
        frame(ctx, app, raw.events)
    }

    /// The pen near the glass at `at`, its tip down when it is pressed at all.
    fn near(at: egui::Pos2, hard: f32) -> pen::Heard {
        let press = pen::Press { hard: Some(hard), tilt: egui::Vec2::ZERO };
        pen::Heard { tool: 1, near: true, at, press, down: [hard > 0.0, false, false], ..Default::default() }
    }

    /// The pen, read as one, does what `heard` says, a frame for each; then a frame more.
    fn with_pen(ctx: &egui::Context, app: &mut App, heard: &[pen::Heard]) -> egui::FullOutput {
        for h in heard {
            app.pen.hear(*h);
            input_frame(ctx, app, vec![]);
        }
        input_frame(ctx, app, vec![])
    }

    fn strokes(app: &App) -> &[Arc<ink::Stroke>] {
        app.s.tabs[0].sheet.as_ref().map_or(&[], |s| &s.ink.strokes)
    }

    /// A stroke with the pen (the mouse) through `pts`, a frame per point.
    fn pen_stroke(ctx: &egui::Context, app: &mut App, pts: &[egui::Pos2]) {
        input_frame(ctx, app, touch::tests::pen(true, pts[0]));
        for p in &pts[1..] {
            input_frame(ctx, app, vec![egui::Event::PointerMoved(*p)]);
        }
        input_frame(ctx, app, touch::tests::pen(false, pts[pts.len() - 1]));
        frame(ctx, app, vec![]);
    }

    /// The same with a finger.
    fn finger_stroke(ctx: &egui::Context, app: &mut App, id: u64, pts: &[egui::Pos2]) {
        input_frame(ctx, app, touch::tests::touch(id, egui::TouchPhase::Start, pts[0]));
        for p in &pts[1..] {
            input_frame(ctx, app, touch::tests::touch(id, egui::TouchPhase::Move, *p));
        }
        input_frame(ctx, app, touch::tests::touch(id, egui::TouchPhase::End, pts[pts.len() - 1]));
        frame(ctx, app, vec![]);
    }

    /// Notes with `file` open formatted and the Draw switch on, laid out.
    fn drawing(d: &Scratch, ctx: &egui::Context, file: &Path, text: &str) -> App {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
        theme::apply(ctx, true, None);
        let mut app = App::new(ctx, d.store(), Session::restore(d.store().load()), notes_lib(d), None);
        app.open(file);
        app.lib.data.draw = true;
        frame(ctx, &mut app, vec![]);
        frame(ctx, &mut app, vec![]);
        app
    }

    /// The screen point `dx` in from the page's left and `dy` below the top of top-level block `k` (as last laid out).
    fn over_block(app: &App, k: usize, dx: f32, dy: f32) -> egui::Pos2 {
        let t = &app.s.tabs[app.s.active];
        let sheet = t.sheet.as_ref().expect("the page's ink");
        let top = sheet.top_of(sheet.ids()[k]).expect("laid out");
        let (col, s, _) = app.canvases[&t.id].view.unwrap();
        col.min + vec2(dx, top + dy) * s
    }

    /// The screen point `dx` in and `dy` down from the page's top-left corner (a page not drawn on yet has no ink to ask).
    fn on_page(app: &App, dx: f32, dy: f32) -> egui::Pos2 {
        let t = &app.s.tabs[app.s.active];
        let (col, s, _) = app.canvases[&t.id].view.unwrap();
        col.min + vec2(dx, dy) * s
    }

    /// A map drawn over a note's paragraph: the note becomes a page, kept in `map.mtzy` beside it while its file stays the same
    /// to the byte; the ink stays on its paragraph after another program added one above it and the file was read again, and
    /// after Notes starts again; when the last stroke goes, so does the container.
    #[test]
    fn ink_stays_on_its_paragraph_through_an_edit_and_a_reload() {
        let d = Scratch::new("ink-paragraph");
        let ctx = egui::Context::default();
        let note = d.0.join("Notes/map.md");
        let container = d.0.join("Notes/map.mtzy");
        let text = "# Map\n\nThe river runs here.\n\nThe bridge is here.\n";
        let mut app = drawing(&d, &ctx, &note, text);
        assert!(app.s.tabs[0].sheet.is_none(), "not a page before a drawing");
        assert!(!container.exists());
        // a first stroke makes the page (taken back, so the blocks can be aimed at)
        let a = on_page(&app, 10.0, 2.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(10.0, 0.0)]);
        app.act(&ctx, Act::InkUndo(false), Instant::now());
        frame(&ctx, &mut app, vec![]);
        let a = over_block(&app, 2, 10.0, 4.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(60.0, 2.0), a + vec2(140.0, -3.0), a + vec2(200.0, 0.0)]);
        let sheet = app.s.tabs[0].sheet.as_ref().expect("a page now");
        assert_eq!(sheet.ink.strokes.len(), 1);
        let anchor = sheet.ink.strokes[0].anchor.unwrap();
        assert_eq!(sheet.index_of(anchor), Some(2), "on the bridge's paragraph");
        let old_top = sheet.top_of(anchor).unwrap();
        assert!(!app.s.tabs[0].unsaved(), "drawing is not an edit of the text");
        app.keep_notes(false, None);
        app.keep_pages(None);
        assert_eq!(std::fs::read(&note).unwrap(), text.as_bytes(), "the text file untouched, byte for byte");
        assert_eq!(mtzy::read(&container, &note).unwrap().ink.strokes.len(), 1, "the ink in map.mtzy");

        // another program adds a paragraph above; Notes reads the file again (it comes to the front, or F5)
        let edited = "# Map\n\nA new paragraph above, long enough to take a line or two of its own on the page.\n\nThe river runs here.\n\nThe bridge is here.\n";
        std::fs::write(&note, edited).unwrap();
        app.s.check_files();
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        assert_eq!(app.s.tabs[0].text, edited);
        let sheet = app.s.tabs[0].sheet.as_ref().unwrap();
        let anchor = sheet.ink.strokes[0].anchor.unwrap();
        assert_eq!(sheet.index_of(anchor), Some(3), "still the bridge's");
        assert!(sheet.top_of(anchor).unwrap() > old_top + 10.0, "moved down with it");

        // the same when Notes starts again with the text changed meanwhile
        let later = format!("# Map\n\nOne more.\n\n{}", &edited[7..]);
        std::fs::write(&note, &later).unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&note).unwrap();
        let t = &mut s.tabs[s.active];
        assert_eq!(t.text, later);
        let (txt, generation) = (t.text.clone(), t.generation);
        let sheet = t.sheet.as_mut().expect("the page comes back");
        sheet.sync(&txt, generation);
        assert_eq!(sheet.index_of(sheet.ink.strokes[0].anchor.unwrap()), Some(4));

        // the last stroke taken back: the container goes
        app.act(&ctx, Act::InkUndo(false), Instant::now());
        assert!(app.s.tabs[0].sheet.as_ref().unwrap().is_empty());
        app.keep_pages(None);
        assert!(!container.exists(), "nothing drawn, no container");
        assert_eq!(std::fs::read(&note).unwrap(), later.as_bytes());
    }

    /// With "Draw with finger" off a finger on the page scrolls and leaves no mark; on, it draws.
    #[test]
    fn a_finger_draws_only_when_set_to() {
        let d = Scratch::new("ink-finger");
        let ctx = egui::Context::default();
        let note = d.0.join("Notes/plan.md");
        let mut app = drawing(&d, &ctx, &note, "# Plan\n\nThe garden.\n");
        assert!(!app.lib.data.finger, "off by default");
        let a = on_page(&app, 10.0, 40.0);
        let path = [a, a + vec2(50.0, 30.0), a + vec2(120.0, 40.0)];
        finger_stroke(&ctx, &mut app, 1, &path);
        let id = app.s.tabs[0].id;
        assert!(app.s.tabs[0].sheet.is_none(), "no page made, no mark");
        let _ = id;
        pen_stroke(&ctx, &mut app, &path);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 1, "the pen draws");
        app.act(&ctx, Act::Finger, Instant::now());
        assert!(app.lib.data.finger);
        let a = over_block(&app, 1, 10.0, 4.0);
        finger_stroke(&ctx, &mut app, 2, &[a, a + vec2(50.0, 30.0), a + vec2(120.0, 40.0)]);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 2, "now the finger draws too");
        // and a palm put down while the pen draws leaves nothing of its own
        let a = over_block(&app, 1, 10.0, 4.0);
        let mut down = touch::tests::pen(true, a);
        input_frame(&ctx, &mut app, std::mem::take(&mut down));
        input_frame(&ctx, &mut app, touch::tests::touch(9, egui::TouchPhase::Start, a + vec2(400.0, 300.0)));
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(80.0, 0.0))]);
        input_frame(&ctx, &mut app, touch::tests::touch(9, egui::TouchPhase::End, a + vec2(400.0, 300.0)));
        input_frame(&ctx, &mut app, touch::tests::pen(false, a + vec2(80.0, 0.0)));
        frame(&ctx, &mut app, vec![]);
        let sheet = app.s.tabs[0].sheet.as_ref().unwrap();
        assert_eq!(sheet.ink.strokes.len(), 3);
        let last = &sheet.ink.strokes[2];
        assert!(last.bbox().height() < 5.0, "the palm did not pull the line: {:?}", last.bbox());
    }

    /// Pressed harder on the way the pen's line gets thicker; the mouse's, the Highlighter's, one along the ruler and a
    /// straightened one are even.
    #[test]
    fn a_line_is_as_thick_as_the_pen_is_pressed() {
        let d = Scratch::new("ink-pressure");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/p.md"), "# P\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        let line = |y: f32| -> Vec<pen::Heard> {
            let on = (0..=20).map(|i| near(a + vec2(i as f32 * 10.0, y), 0.05 + i as f32 * 0.045));
            std::iter::once(near(a + vec2(0.0, y), 0.0)).chain(on).chain([near(a + vec2(200.0, y), 0.0)]).collect()
        };
        with_pen(&ctx, &mut app, &line(0.0));
        let half: Vec<f32> = strokes(&app)[0].dots(1.0).iter().map(|d| d.half).collect();
        assert!(half.len() > 2 && half[half.len() - 1] > 2.5 * half[0], "{half:?}");
        assert!(half.windows(2).all(|w| w[0] < w[1]), "thicker all the way: {half:?}");
        assert!((strokes(&app)[0].bbox().width() - 200.0).abs() < 1.0);
        app.tools.tool = canvas::Tool::Pencil;
        with_pen(&ctx, &mut app, &line(20.0));
        let dots = strokes(&app)[1].dots(1.0);
        assert!(dots[dots.len() - 1].dark > 2.0 * dots[0].dark, "the pencil darker");

        app.tools.tool = canvas::Tool::Highlighter;
        with_pen(&ctx, &mut app, &line(40.0));
        app.tools.tool = canvas::Tool::Pen;
        with_pen(&ctx, &mut app, &[pen::Heard { near: false, ..near(a, 0.0) }]);
        pen_stroke(&ctx, &mut app, &[a + vec2(0.0, 80.0), a + vec2(50.0, 85.0), a + vec2(90.0, 80.0)]);
        // along the ruler's lower edge
        let middle = app.canvases[&app.s.tabs[0].id].page_point(a + vec2(100.0, 100.0)).unwrap();
        app.tools.ruler = Some(canvas::Ruler { center: middle, angle: 0.0 });
        with_pen(&ctx, &mut app, &line(144.0));
        app.tools.ruler = None;
        // held still at its end: straightened, and even from then on
        let mut held = line(200.0);
        held.pop();
        with_pen(&ctx, &mut app, &held);
        for _ in 0..40 {
            input_frame(&ctx, &mut app, vec![]);
        }
        with_pen(&ctx, &mut app, &[near(a + vec2(210.0, 200.0), 0.9), near(a + vec2(210.0, 200.0), 0.0)]);
        let all = strokes(&app);
        assert_eq!(all.len(), 6);
        for (what, s) in ["the highlighter's", "the mouse's", "along the ruler", "straightened"].iter().zip(&all[2..]) {
            assert!(s.dots(1.0).is_empty(), "{what} is even");
        }
        assert_eq!(all[5].pts.len(), 2);
        // written and read again it is the same line
        app.keep_notes(false, None);
        app.keep_pages(None);
        let kept = mtzy::read(&d.0.join("Notes/p.mtzy"), &d.0.join("Notes/p.md")).unwrap();
        assert_eq!(kept.ink.strokes, strokes(&app));
    }

    #[test]
    fn a_dot_is_as_thick_as_the_pen_was_pressed_at_its_hardest() {
        let d = Scratch::new("ink-dot");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/d.md"), "# D\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        with_pen(&ctx, &mut app, &[0.0, 0.1, 0.9, 0.3, 0.0].map(|hard| near(a, hard)));
        let hardest = nib::Nib::of(ink::Kind::Pen, 0.9, egui::Vec2::ZERO).unwrap().wide;
        for dot in strokes(&app)[0].dots(1.0) {
            assert!((dot.half * 2.0 / strokes(&app)[0].width - hardest).abs() < 0.01, "{dot:?}");
        }
    }

    /// A page full of shading is there in the first frame, a little darker where its lines cross; the frames after it make the pictures
    /// it is shown by from then on, and then nothing is drawn any more.
    #[test]
    fn a_page_full_of_shading_is_there_at_once() {
        let d = Scratch::new("ink-shading");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/p.md"), "# P\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        with_pen(&ctx, &mut app, &[near(a, 0.5), near(a + vec2(5.0, 0.0), 0.5), near(a, 0.0)]);
        let shade = |k: usize| {
            let at = |i: usize| egui::pos2(50.0 + (k % 20) as f32 * 30.0 + 30.0 * (i as f32 * 0.7).sin(), 60.0 + k as f32 + i as f32);
            let nibs = vec![nib::Nib::of(ink::Kind::Pencil, 0.5, vec2(60.0, 0.0)).unwrap(); 120];
            Arc::new(ink::Stroke::new(ink::Kind::Pencil, ink::Colour::Text, 2.0, (0..120).map(at).collect(), false, None).with_nibs(nibs))
        };
        app.s.tabs[0].sheet.as_mut().unwrap().ink.strokes.extend((0..200).map(shade));
        let goes_on = |out: &egui::FullOutput| out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
        // (the ink's triangles by the corners there are; its pictures are of no more than a few)
        let corners = |out: &egui::FullOutput| -> usize {
            let of = |s: &egui::Shape| if let egui::Shape::Mesh(m) = s { m.vertices.len() } else { 0 };
            out.shapes.iter().map(|s| of(&s.shape)).sum()
        };
        let first = input_frame(&ctx, &mut app, vec![]);
        assert!(corners(&first) > 200 * 120 * 4 / 2, "all of it is there: {}", corners(&first));
        assert!(goes_on(&first), "it goes on without being asked");
        let (mut last, mut frames) = (first, 1);
        while goes_on(&last) {
            last = input_frame(&ctx, &mut app, vec![]);
            frames += 1;
            assert!(frames < 1000, "it never ends");
        }
        assert!(corners(&last) < 1000, "by pictures: {}", corners(&last));
    }

    /// A hand coming down and lifting: what the pen did in the air, in the same frame as its tip touched or left, is not drawn.
    #[test]
    fn a_stroke_has_no_hook_at_its_ends() {
        let d = Scratch::new("ink-hook");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/h.md"), "# H\n\nText.\n");
        let a = on_page(&app, 100.0, 60.0);
        for h in [near(a - vec2(0.0, 30.0), 0.0), near(a, 0.5), near(a + vec2(40.0, 0.0), 0.5)] {
            app.pen.hear(h);
        }
        input_frame(&ctx, &mut app, vec![]);
        for h in [near(a + vec2(80.0, 0.0), 0.5), near(a + vec2(81.0, 0.0), 0.0), near(a + vec2(80.0, 40.0), 0.0)] {
            app.pen.hear(h);
        }
        input_frame(&ctx, &mut app, vec![]);
        input_frame(&ctx, &mut app, vec![]);
        let b = strokes(&app)[0].bbox();
        assert!(b.height() < 0.5 && (b.width() - 81.0).abs() < 0.5, "{b:?}");
        // the mouse's likewise
        let m = a + vec2(0.0, 60.0);
        let mut down = vec![egui::Event::PointerMoved(m - vec2(0.0, 30.0))];
        down.extend(touch::tests::pen(true, m));
        input_frame(&ctx, &mut app, down);
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(m + vec2(50.0, 0.0))]);
        let mut up = touch::tests::pen(false, m + vec2(50.0, 0.0));
        up.push(egui::Event::PointerMoved(m + vec2(50.0, 30.0)));
        input_frame(&ctx, &mut app, up);
        assert!(strokes(&app)[1].bbox().height() < 0.5, "{:?}", strokes(&app)[1].bbox());
    }

    /// Turned round, the pen erases with the Eraser's own settings and the toolbar shows the Eraser; turned back, the chosen
    /// tool draws. The page does not move meanwhile, however much shorter the bar would be.
    #[test]
    fn the_pens_other_end_erases_whichever_tool_is_chosen() {
        let d = Scratch::new("ink-other-end");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/e.md"), "# E\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        let across = |app: &mut App| {
            with_pen(&ctx, app, &[near(a, 0.5), near(a + vec2(100.0, 0.0), 0.5), near(a + vec2(200.0, 0.0), 0.0)]);
        };
        across(&mut app);
        let away = pen::Heard { near: false, ..near(a, 0.0) };
        let end = |at, hard| pen::Heard { tool: 2, eraser: true, ..near(at, hard) };
        let on = |out: &egui::FullOutput| -> Vec<String> {
            let update = out.platform_output.accesskit_update.as_ref().unwrap();
            let on = update.nodes.iter().filter(|(_, n)| n.toggled() == Some(egui::accesskit::Toggled::True));
            on.filter_map(|(_, n)| n.label().map(str::to_string)).collect()
        };
        // a window so narrow that the pen's tools take more rows than the Eraser's
        let top = on_page(&app, 0.0, 0.0);
        let out = with_pen(&ctx, &mut app, &[away, end(a + vec2(50.0, -30.0), 0.0)]);
        assert!(on(&out).contains(&"Eraser".into()) && !on(&out).contains(&"Pen".into()), "{:?}", on(&out));
        assert!(names(&out).contains("Whole strokes") && !names(&out).contains("Color: Red"));
        assert_eq!(on_page(&app, 0.0, 0.0), top, "the page stays where it was");
        assert_eq!(app.tools.tool, canvas::Tool::Pen, "still the one chosen");
        // part of it, as the Eraser is set
        app.tools.whole = false;
        with_pen(&ctx, &mut app, &[end(a + vec2(100.0, -30.0), 0.4), end(a + vec2(100.0, 30.0), 0.4), end(a + vec2(100.0, 30.0), 0.0)]);
        assert_eq!(strokes(&app).len(), 2, "cut in two");
        assert!(strokes(&app).iter().all(|s| !s.dots(1.0).is_empty()));
        app.tools.whole = true;
        with_pen(&ctx, &mut app, &[end(a + vec2(20.0, -30.0), 0.4), end(a + vec2(20.0, 30.0), 0.4), end(a + vec2(20.0, 30.0), 0.0)]);
        assert_eq!(strokes(&app).len(), 1, "the whole of the first piece");
        let out = with_pen(&ctx, &mut app, &[pen::Heard { tool: 2, ..away }, near(a, 0.0)]);
        assert!(on(&out).contains(&"Pen".into()) && !on(&out).contains(&"Eraser".into()), "{:?}", on(&out));
        across(&mut app);
        assert_eq!(strokes(&app).len(), 2, "turned round again it draws");
    }

    /// The palm lies on the page before the pen comes, and fingers are set to draw: what it drew or rubbed out is taken back,
    /// and while the pen is near, its tip up, no other finger leaves a mark.
    #[test]
    fn a_palm_leaves_no_mark_while_the_pen_is_near() {
        let d = Scratch::new("ink-palm");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/f.md"), "# F\n\nText.\n");
        app.lib.data.finger = true;
        let a = on_page(&app, 10.0, 60.0);
        let palm = a + vec2(300.0, 200.0);
        let away = pen::Heard { near: false, ..near(a, 0.0) };
        with_pen(&ctx, &mut app, &[near(a, 0.5), near(a + vec2(100.0, 0.0), 0.5), near(a + vec2(100.0, 0.0), 0.0), away]);
        let before = strokes(&app).to_vec();
        for tool in [canvas::Tool::Pen, canvas::Tool::Eraser] {
            app.tools.tool = tool;
            input_frame(&ctx, &mut app, touch::tests::touch(5, egui::TouchPhase::Start, palm));
            input_frame(&ctx, &mut app, touch::tests::touch(5, egui::TouchPhase::Move, a + vec2(50.0, 0.0)));
            with_pen(&ctx, &mut app, &[near(a + vec2(0.0, 40.0), 0.0)]);
            assert_eq!(strokes(&app), before, "{tool:?}: taken back");
            input_frame(&ctx, &mut app, touch::tests::touch(5, egui::TouchPhase::Move, palm));
            input_frame(&ctx, &mut app, touch::tests::touch(5, egui::TouchPhase::End, palm));
            finger_stroke(&ctx, &mut app, 6, &[a, a + vec2(50.0, 0.0), a + vec2(90.0, 5.0)]);
            assert_eq!(strokes(&app), before, "{tool:?}: a finger beside the pen in the air");
            with_pen(&ctx, &mut app, &[away]);
        }
        app.tools.tool = canvas::Tool::Pen;
        finger_stroke(&ctx, &mut app, 7, &[a, a + vec2(50.0, 0.0), a + vec2(90.0, 5.0)]);
        assert_eq!(strokes(&app).len(), 2, "the pen gone, the finger draws again");
        assert!(strokes(&app)[1].dots(1.0).is_empty(), "with an even width");
    }

    /// Unplugged in the middle of a stroke: what was drawn is kept, and nothing is held afterwards.
    #[test]
    fn a_pen_that_goes_in_the_middle_of_a_stroke_leaves_it_there() {
        let d = Scratch::new("ink-gone");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/g.md"), "# G\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        let last = near(a + vec2(120.0, 0.0), 0.6);
        with_pen(&ctx, &mut app, &[near(a, 0.5), last, pen::Heard { near: false, down: [false; 3], ..last }]);
        assert_eq!(strokes(&app).len(), 1);
        assert!(ctx.input(|i| !i.pointer.any_down() && i.pointer.hover_pos().is_none()));
        input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(50.0, 50.0))]);
        input_frame(&ctx, &mut app, vec![]);
        assert_eq!(strokes(&app).len(), 1, "the mouse passing over draws nothing");
    }

    /// The desktop moves the window and keeps the release of what was pressed on the title strip to itself: that is not
    /// held any more when the pen comes to the page.
    #[test]
    fn the_first_stroke_after_the_window_was_moved_is_drawn() {
        let d = Scratch::new("ink-moved");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/w.md"), "# W\n\nText.\n");
        let (a, strip) = (on_page(&app, 10.0, 60.0), egui::pos2(600.0, 8.0));
        input_frame(&ctx, &mut app, touch::tests::pen(true, strip));
        let out = input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(strip + vec2(30.0, 0.0))]);
        assert!(out.viewport_output.values().any(|v| v.commands.contains(&ViewportCommand::StartDrag)), "it is moved");
        // (a quick move: gone and back in one frame)
        input_frame(&ctx, &mut app, vec![egui::Event::PointerGone, egui::Event::PointerMoved(strip)]);
        with_pen(&ctx, &mut app, &[near(a, 0.0)]);
        // (the tip down and on its way in one frame)
        app.pen.hear(near(a, 0.5));
        with_pen(&ctx, &mut app, &[near(a + vec2(50.0, 0.0), 0.5), near(a + vec2(50.0, 0.0), 0.0)]);
        assert_eq!(strokes(&app).len(), 1);
    }

    /// Where the pen hovers over the page its own mark is drawn and no pointer; over the toolbar it is a pointer.
    #[test]
    fn the_pen_has_its_tools_mark_over_the_page() {
        let d = Scratch::new("ink-mark");
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/m.md"), "# M\n\nText.\n");
        let a = on_page(&app, 10.0, 60.0);
        for (tool, hidden) in [(canvas::Tool::Pen, true), (canvas::Tool::Eraser, true), (canvas::Tool::Lasso, false)] {
            app.tools.tool = tool;
            let out = with_pen(&ctx, &mut app, &[near(a, 0.0)]);
            assert_eq!(out.platform_output.cursor_icon == egui::CursorIcon::None, hidden, "{tool:?}");
        }
        app.tools.tool = canvas::Tool::Pen;
        let out = with_pen(&ctx, &mut app, &[near(egui::pos2(a.x, 5.0), 0.0)]);
        assert_ne!(out.platform_output.cursor_icon, egui::CursorIcon::None);
        let out = input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a)]);
        assert_eq!(out.platform_output.cursor_icon, egui::CursorIcon::None, "the pen is still near");
        with_pen(&ctx, &mut app, &[pen::Heard { near: false, ..near(a, 0.0) }]);
        let out = input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a)]);
        assert_ne!(out.platform_output.cursor_icon, egui::CursorIcon::None, "the mouse has its pointer");
    }

    /// Any Markdown or text file, inside the Notes folder or not, gets its own container at its first drawing; its text file
    /// stays as it was (no Ctrl+S waiting). A `.txt` is drawn on as its paragraphs. A note whose container cannot be read opens
    /// as its text with a word why, cannot be drawn on, and its container is not written over. Opening a container opens its
    /// note.
    #[test]
    fn a_file_anywhere_gets_a_container_and_keeps_its_text() {
        let d = Scratch::new("ink-anywhere");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let readme = d.0.join("repo/README.md");
        let text = "# Readme\n\nOne.\n\nTwo.\n";
        let mut app = drawing(&d, &ctx, &readme, text);
        let a = on_page(&app, 10.0, 40.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(40.0, 20.0), a + vec2(90.0, 0.0)]);
        assert_eq!(app.s.tabs[0].sheet.as_ref().expect("a page now").ink.strokes.len(), 1);
        assert!(!app.s.tabs[0].unsaved(), "nothing waits for Ctrl+S");
        let out = frame(&ctx, &mut app, vec![]);
        assert!(!names(&out).contains("Place drawing"));
        app.keep_pages(None);
        assert_eq!(std::fs::read(&readme).unwrap(), text.as_bytes());
        assert_eq!(mtzy::manifest(&d.0.join("repo/README.mtzy")).unwrap().text, "README.md");
        assert!(!d.0.join("repo/README.assets").exists());

        // a text file: its page is its paragraphs, and it is drawn on the same way
        let txt = d.0.join("list.txt");
        let list = "milk\n# eggs\n\nflour\n";
        std::fs::write(&txt, list).unwrap();
        app.open(&txt);
        let i = app.s.active;
        assert!(!app.s.tabs[i].formatted, "a text file opens as its text");
        app.act(&ctx, Act::ToggleView, Instant::now());
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(app.can_draw(i) && names(&out).contains("Draw"));
        assert_eq!(app.pages.iter().find(|p| p.id == app.s.tabs[i].id).unwrap().blocks.len(), 2, "two paragraphs, no heading");
        let a = on_page(&app, 10.0, 10.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(40.0, 20.0)]);
        app.keep_pages(None);
        assert_eq!(std::fs::read(&txt).unwrap(), list.as_bytes());
        let sheet = mtzy::read(&d.0.join("list.mtzy"), &txt).unwrap();
        assert!(sheet.plain && sheet.ink.strokes.len() == 1);
        // the container opened from elsewhere (Minos, a second start): its note comes to the front
        app.act(&ctx, Act::Activate(0), Instant::now());
        app.open(&d.0.join("list.mtzy"));
        assert_eq!(app.s.tabs[app.s.active].path.as_deref(), Some(txt.as_path()));

        // a damaged container: the text opens, the bar says why, no Draw, and the container is left as it was
        let other = d.0.join("other.md");
        std::fs::write(&other, "# Other\n\nWords.\n").unwrap();
        std::fs::write(d.0.join("other.mtzy"), b"PK damaged").unwrap();
        app.open(&other);
        let i = app.s.active;
        assert_eq!(app.s.tabs[i].text, "# Other\n\nWords.\n");
        assert!(app.s.tabs[i].sheet.is_none() && !app.can_draw(i) && app.ink_mode(i) == InkMode::Off);
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        assert!(!names(&out).contains("Draw"));
        let said: String = out
            .platform_output
            .accesskit_update
            .iter()
            .flat_map(|u| u.nodes.iter())
            .filter_map(|(_, n)| n.value().or(n.label()).map(str::to_string))
            .collect();
        assert!(said.contains("The drawing in other.mtzy can't be read"), "{said}");
        pen_stroke(&ctx, &mut app, &[egui::pos2(500.0, 300.0), egui::pos2(560.0, 330.0)]);
        app.keep_pages(None);
        assert_eq!(std::fs::read(d.0.join("other.mtzy")).unwrap(), b"PK damaged");
        assert!(app.s.tabs[i].sheet.is_none());
    }

    /// Saving never replaces a file marked read-only: the tab keeps the text as unsaved and the message says why. A drawing's
    /// file is left the same way, and the drawing of a read-only note is kept, more than once.
    #[test]
    fn a_read_only_note_or_drawing_is_left_as_it_is() {
        use std::os::unix::fs::PermissionsExt;
        let lock = |p: &Path, mode| std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        let ctx = egui::Context::default();
        let d = Scratch::new("read-only");
        let md = d.0.join("plan.md");
        let mut app = drawing(&d, &ctx, &md, "# Plan\n\nWords.\n");
        lock(&md, 0o444);
        let i = app.s.active;
        let drawn = d.0.join("plan.mtzy");
        let a = on_page(&app, 10.0, 10.0);
        for n in 1..=2 {
            pen_stroke(&ctx, &mut app, &[a, a + vec2(40.0, 20.0 * n as f32)]);
            app.keep_pages(None);
            assert_eq!(mtzy::read(&drawn, &md).unwrap().ink.strokes.len(), n, "{:?}", app.note);
        }
        lock(&drawn, 0o444);
        let before = std::fs::read(&drawn).unwrap();
        pen_stroke(&ctx, &mut app, &[a, a + vec2(10.0, 50.0)]);
        app.keep_pages(None);
        assert_eq!(std::fs::read(&drawn).unwrap(), before);
        assert_eq!(app.note.as_ref().unwrap().0, "Couldn't save the drawing: plan.mtzy is read-only");
        app.s.set_text(i, "# Plan\n\nOther words.\n".into());
        app.act(&ctx, Act::Save, Instant::now());
        assert!(app.note.as_ref().unwrap().0.starts_with("Couldn't save plan.md: it's read-only."), "{:?}", app.note);
        assert!(app.s.tabs[i].unsaved());
        assert_eq!(std::fs::read_to_string(&md).unwrap(), "# Plan\n\nWords.\n");
    }

    /// The drawing tools are named for screen readers, and only those that apply show: no paper before a page, Undo once there
    /// is something to undo, the eraser's two ways only with the eraser.
    #[test]
    fn every_drawing_control_has_a_name() {
        let d = Scratch::new("ink-a11y");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let note = d.0.join("Notes/a.md");
        let mut app = drawing(&d, &ctx, &note, "# A\n\nText.\n");
        let out = frame(&ctx, &mut app, vec![]);
        let all = controls(&out);
        let unnamed: Vec<_> = all.iter().filter(|(_, l)| l.is_none()).collect();
        assert!(unnamed.is_empty(), "controls without a name: {unnamed:?}");
        let n = names(&out);
        for want in [
            "Draw",
            "Pen",
            "Pencil",
            "Marker",
            "Highlighter",
            "Eraser",
            "Lasso",
            "Line",
            "Arrow",
            "Rectangle",
            "Ellipse",
            "Fill",
            "Text",
            "Thin",
            "Thick",
            "Color: Ink",
            "Color: Red",
            "Another color",
            "Ruler",
            "Picture…",
            "Page to draw on",
        ] {
            assert!(n.contains(want), "{want} missing from {n:?}");
        }
        // a reader is told which colour is the chosen one
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let ink = update.nodes.iter().find(|(_, n)| n.label() == Some("Color: Ink")).unwrap();
        assert_eq!(ink.1.toggled(), Some(egui::accesskit::Toggled::True));
        for not in ["Undo", "Grid", "Whole strokes"] {
            assert!(!n.contains(not), "{not} shows before it applies");
        }
        let a = on_page(&app, 10.0, 40.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(40.0, 20.0)]);
        app.tools.tool = canvas::Tool::Eraser;
        frame(&ctx, &mut app, vec![]);
        let out = frame(&ctx, &mut app, vec![]);
        let n = names(&out);
        for want in ["Undo", "Blank", "Grid", "Dots", "Whole strokes", "Part of a stroke"] {
            assert!(n.contains(want), "{want} missing from {n:?}");
        }
        assert!(controls(&out).iter().all(|(_, l)| l.is_some()));
        // Ctrl+Z on the page takes the stroke back, Ctrl+Shift+Z brings it again
        frame(&ctx, &mut app, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.is_empty());
        frame(&ctx, &mut app, vec![key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT)]);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 1);
        // with the switch off the pen points again: no mark
        frame(&ctx, &mut app, vec![key(Key::D, Modifiers::COMMAND | Modifiers::SHIFT)]);
        app.tools.tool = canvas::Tool::Pen;
        let a = over_block(&app, 1, 10.0, 2.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(40.0, 20.0)]);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 1);
    }

    /// The lasso drawn round a stroke selects it, Delete takes it away, Undo brings it back.
    #[test]
    fn the_lasso_selects_and_delete_removes() {
        let d = Scratch::new("ink-lasso");
        let ctx = egui::Context::default();
        let note = d.0.join("Notes/l.md");
        let mut app = drawing(&d, &ctx, &note, "# L\n\nText.\n");
        let a = on_page(&app, 40.0, 40.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(30.0, 10.0), a + vec2(60.0, 0.0)]);
        pen_stroke(&ctx, &mut app, &[a + vec2(300.0, 0.0), a + vec2(340.0, 10.0)]);
        app.tools.tool = canvas::Tool::Lasso;
        let ring = [a + vec2(-20.0, -20.0), a + vec2(80.0, -20.0), a + vec2(80.0, 30.0), a + vec2(-20.0, 30.0), a + vec2(-20.0, -18.0)];
        pen_stroke(&ctx, &mut app, &ring);
        let id = app.s.tabs[0].id;
        assert!(app.canvases[&id].has_selection());
        frame(&ctx, &mut app, vec![key(Key::Delete, Modifiers::NONE)]);
        let sheet = app.s.tabs[0].sheet.as_ref().unwrap();
        assert_eq!(sheet.ink.strokes.len(), 1, "the one inside went, the other stayed");
        assert!(sheet.ink.strokes[0].bbox().min.x > 200.0);
        frame(&ctx, &mut app, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 2);
    }

    /// A picture put on a note goes on the page in line (the note a page now) and into its container's `pictures/` (no
    /// `Name.assets` folder is made); its place can be changed; a label written with the Text tool is kept.
    #[test]
    fn pictures_and_labels_go_on_the_page() {
        let d = Scratch::new("ink-pictures");
        let ctx = egui::Context::default();
        let note = d.0.join("Notes/trip.md");
        let mut app = drawing(&d, &ctx, &note, "# Trip\n\nDay one.\n\nDay two.\n");
        let png = d.0.join("photo.png");
        image::save_buffer(&png, &[200u8; 4 * 40 * 20], 40, 20, image::ExtendedColorType::Rgba8).unwrap();
        // the page is made by a first stroke, then taken back, so the blocks are laid out to aim at
        let a = on_page(&app, 10.0, 2.0);
        pen_stroke(&ctx, &mut app, &[a, a + vec2(20.0, 0.0)]);
        app.act(&ctx, Act::InkUndo(false), Instant::now());
        frame(&ctx, &mut app, vec![]);
        let before = over_block(&app, 2, 0.0, 0.0);
        let at = over_block(&app, 1, 10.0, 2.0);
        app.add_picture(0, PictureFrom::File(png), Some(at));
        assert!(!d.0.join("Notes/trip.assets").exists(), "no assets folder");
        let sheet = app.s.tabs[0].sheet.as_ref().expect("a page now");
        let pic = &sheet.ink.pictures[0];
        assert_eq!((pic.file.as_str(), pic.place, pic.size), ("photo.png", ink::Place::Inline, vec2(40.0, 20.0)));
        assert_eq!(sheet.index_of(pic.anchor.unwrap()), Some(1));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        assert!(over_block(&app, 2, 0.0, 0.0).y >= before.y + 19.0, "the text below makes room for it");
        // chosen with the Lasso it has a frame and four corners in the accent
        app.tools.tool = canvas::Tool::Lasso;
        let id = app.s.tabs[0].id;
        app.canvases.get_mut(&id).unwrap().picture = Some(0);
        let accent = theme::palette_for(app.dark, app.accent).accent;
        let out = frame(&ctx, &mut app, vec![]);
        let rects = |is: &dyn Fn(&egui::epaint::RectShape) -> bool| {
            out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if is(r))).count()
        };
        assert_eq!(rects(&|r| r.stroke == egui::Stroke::new(1.5, accent) && r.rect.size() == vec2(44.0, 24.0)), 1);
        assert_eq!(rects(&|r| r.fill == accent && r.rect.size() == vec2(8.0, 8.0)), 4);
        app.s.tabs[0].sheet.as_mut().unwrap().ink.pictures[0].place = ink::Place::Right;
        app.s.ink_changed(0);
        frame(&ctx, &mut app, vec![]);
        app.keep_pages(None);
        let back = mtzy::read(&d.0.join("Notes/trip.mtzy"), &note).unwrap();
        assert_eq!(back.ink.pictures[0].place, ink::Place::Right);
        assert_eq!(&*back.files["photo.png"], &std::fs::read(d.0.join("photo.png")).unwrap()[..], "the picture's bytes inside");
        // a label: a tap with the Text tool, typed, Enter
        app.tools.tool = canvas::Tool::Text;
        let at = over_block(&app, 2, 200.0, 0.0);
        input_frame(&ctx, &mut app, touch::tests::pen(true, at));
        input_frame(&ctx, &mut app, touch::tests::pen(false, at));
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![egui::Event::Text("North".into())]);
        frame(&ctx, &mut app, vec![key(Key::Enter, Modifiers::NONE)]);
        frame(&ctx, &mut app, vec![]);
        let labels = &app.s.tabs[0].sheet.as_ref().unwrap().ink.labels;
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].text, "North");
    }

    #[test]
    fn helpers() {
        assert_eq!(line_col("ab\ncd\n", 4), (2, 2));
        assert_eq!(line_col("", 0), (1, 1));
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(group(999), "999");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(short("abcd", 4), "abcd");
    }

    /// What is on the page is what is in its file, also when the file was written while something was being rubbed out: the pen
    /// comes and what the hand rubbed out is back, or Draw is switched off.
    #[test]
    fn what_was_being_rubbed_out_is_in_the_file_as_on_the_page() {
        for pen_comes in [true, false] {
            let d = Scratch::new("ink-rubbed");
            let ctx = egui::Context::default();
            let md = d.0.join("Notes/r.md");
            let mut app = drawing(&d, &ctx, &md, "# R\n\nText.\n");
            app.lib.data.finger = true;
            let a = on_page(&app, 10.0, 60.0);
            for y in [0.0, 60.0] {
                pen_stroke(&ctx, &mut app, &[a + vec2(0.0, y), a + vec2(100.0, y)]);
            }
            app.tools.tool = canvas::Tool::Eraser;
            input_frame(&ctx, &mut app, touch::tests::touch(5, egui::TouchPhase::Start, a + vec2(50.0, 0.0)));
            assert_eq!(strokes(&app).len(), 1);
            app.keep_pages(None);
            if pen_comes {
                with_pen(&ctx, &mut app, &[near(a + vec2(0.0, 200.0), 0.0)]);
            } else {
                input_frame(&ctx, &mut app, vec![key(Key::D, Modifiers::COMMAND | Modifiers::SHIFT)]);
                input_frame(&ctx, &mut app, vec![]);
            }
            assert_eq!(strokes(&app).len(), if pen_comes { 2 } else { 1 });
            app.keep_pages(None);
            assert_eq!(mtzy::read(&d.0.join("Notes/r.mtzy"), &md).unwrap().ink.strokes, strokes(&app), "the pen comes: {pen_comes}");
        }
    }

    // ---------------------------------------------------------------- broken and hostile drawings

    /// How long this thread has worked. (A busy computer makes it wait as well.)
    fn worked() -> Duration {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a clock every thread has, and ours to write to.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }

    /// How often a frame's ink covers the whole window, all its triangles put together: what the graphics card has to do.
    fn covered(out: &egui::FullOutput) -> f32 {
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0));
        fn meshes<'a>(s: &'a egui::Shape, out: &mut Vec<&'a egui::Mesh>) {
            match s {
                egui::Shape::Mesh(m) => out.push(m),
                egui::Shape::Vec(v) => v.iter().for_each(|s| meshes(s, out)),
                _ => {}
            }
        }
        let of = |m: &egui::Mesh| -> f32 {
            let area = |t: &[u32]| {
                let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
                let r = egui::Rect::from_points(&[a, b, c]).intersect(window);
                let whole = ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0;
                if r.is_positive() {
                    whole.min(r.area())
                } else {
                    0.0
                }
            };
            m.indices.chunks(3).map(area).sum::<f32>() / window.area()
        };
        let mut all = vec![];
        out.shapes.iter().for_each(|s| meshes(&s.shape, &mut all));
        all.into_iter().map(of).sum()
    }

    /// A note whose drawing has `strokes` is opened and looked at: the window can be used within five seconds, and from then on
    /// no frame takes long, neither here nor in the graphics card. The window with it.
    fn usable(name: &str, strokes: Vec<ink::Stroke>) -> (Scratch, egui::Context, App) {
        usable_with(name, |sheet| sheet.ink.strokes = strokes.into_iter().map(Arc::new).collect())
    }

    /// The same with whatever `draw` puts on the page.
    fn usable_with(name: &str, draw: impl FnOnce(&mut ink::Sheet)) -> (Scratch, egui::Context, App) {
        let start = worked();
        let (d, ctx, mut app) = opened_with(name, draw);
        // (unoptimized, everything takes many times as long)
        let slow = if cfg!(debug_assertions) { 5 } else { 1 };
        let mut most = 0.0f32;
        for k in 0..30 {
            let from = worked();
            let out = frame(&ctx, &mut app, vec![]);
            most = most.max(covered(&out));
            let (took, all) = (worked() - from, worked() - start);
            assert!(
                all < Duration::from_secs(5) * slow || took < Duration::from_millis(250) * slow,
                "{name}: frame {k} took {took:?}, {all:?} after it was opened"
            );
        }
        assert!(app.s.tabs[0].sheet.is_some(), "{name}: opened");
        assert!(most < 250.0, "{name}: a frame covers the window {most} times");
        (d, ctx, app)
    }

    /// A note with whatever `draw` puts on its page, opened with Draw on.
    fn opened_with(name: &str, draw: impl FnOnce(&mut ink::Sheet)) -> (Scratch, egui::Context, App) {
        let d = Scratch::new(name);
        let ctx = egui::Context::default();
        let note = d.0.join("Notes/h.md");
        std::fs::create_dir_all(note.parent().unwrap()).unwrap();
        let text = "# H\n\nText.\n";
        std::fs::write(&note, text).unwrap();
        let mut sheet = ink::Sheet::new("A", 15.5, ink::block_hashes(text, false), 0, false);
        draw(&mut sheet);
        egui_extras::install_image_loaders(&ctx);
        mtzy::write(&note.with_extension("mtzy"), &note, &mut sheet, text, 0).unwrap();
        theme::apply(&ctx, true, None);
        let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
        app.open(&note);
        app.lib.data.draw = true;
        (d, ctx, app)
    }

    /// A scribble of `n` points within a page's width.
    fn scribble(n: usize) -> Vec<egui::Pos2> {
        (0..n).map(|i| egui::pos2(400.0 + 380.0 * (i as f32 * 0.7).sin(), 300.0 + 280.0 * (i as f32 * 1.1).cos())).collect()
    }

    #[test]
    fn a_line_as_wide_as_the_world_does_not_hold_the_window_up() {
        for (k, wide) in [1e6f32, 1e30, 3000.0, 100.0].into_iter().enumerate() {
            for kind in [ink::Kind::Pen, ink::Kind::Highlighter] {
                let s = ink::Stroke::new(kind, ink::Colour::Text, wide, scribble(20_000), false, None);
                usable(&format!("wide-{k}-{kind:?}"), vec![s.clone()]);
                usable(&format!("wide-shaped-{k}-{kind:?}"), vec![s.with_nibs(vec![nib::Nib { wide: 10.0, dark: 1.0 }; 20_000])]);
            }
        }
    }

    #[test]
    fn many_broad_lines_over_each_other_do_not_hold_the_window_up() {
        let line = |k: usize| vec![egui::pos2(0.0, k as f32 / 10.0), egui::pos2(800.0, 500.0)];
        let broad = |k| ink::Stroke::new(ink::Kind::Marker, ink::Colour::Text, 2000.0, line(k), false, None);
        usable("many-broad", (0..3000).map(broad).collect());
    }

    #[test]
    fn numbers_beyond_any_page_do_not_hold_the_window_up() {
        let label = |at: egui::Pos2, text: String, size: f32| ink::Label { anchor: None, at, text, colour: ink::Colour::Text, size };
        for (k, size) in [1e30f32, 1e5, -5.0, 0.0].into_iter().enumerate() {
            usable_with(&format!("label-{k}"), |s| s.ink.labels = vec![label(egui::pos2(100.0, 50.0), "Large".into(), size)]);
        }
        usable_with("label-long", |s| {
            s.ink.labels =
                vec![label(egui::pos2(100.0, 50.0), "a word ".repeat(100_000), 18.0), label(egui::pos2(1e30, -1e30), "far".into(), 18.0)]
        });
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
        for (k, size) in [vec2(1e30, 1e30), vec2(1e5, 1e5), vec2(1e6, 4.0)].into_iter().enumerate() {
            for place in [ink::Place::Behind, ink::Place::Front] {
                usable_with(&format!("picture-{k}-{place:?}"), |s| {
                    let file = s.add_file("p", "svg", svg.to_vec());
                    s.ink.pictures = vec![ink::Picture { file, anchor: None, at: egui::pos2(-50.0, -50.0), size, place }];
                });
            }
        }
        usable_with("text", |s| {
            s.size = 999.0;
            s.ink.labels = vec![label(egui::pos2(100.0, 50.0), "On a page of large text".into(), 18.0)];
        });
        // where a block was
        let far = |i: usize| egui::pos2(i as f32 * 3.0, if i.is_multiple_of(2) { 1e30 } else { -1e30 });
        usable_with("tops", |s| {
            s.set_tops(&[1e38, -1e38]);
            let line = |a| ink::Stroke::new(ink::Kind::Pen, ink::Colour::Text, 2.0, scribble(200), false, a);
            s.ink.strokes = vec![Arc::new(line(Some(0))), Arc::new(line(Some(1)))];
        });
        usable("far", vec![ink::Stroke::new(ink::Kind::Pencil, ink::Colour::Text, 2.0, (0..2000).map(far).collect(), false, None)]);
    }

    #[test]
    fn a_filled_shape_of_very_many_points_does_not_hold_the_window_up() {
        let n = 100_000;
        let round = |i: usize| i as f32 / n as f32 * std::f32::consts::TAU;
        let star = |i: usize| {
            let r = if i.is_multiple_of(2) { 380.0 } else { 100.0 };
            egui::pos2(400.0 + r * round(i).cos(), 400.0 + r * round(i).sin())
        };
        let ring = |i: usize| egui::pos2(400.0 + 3000.0 * round(i).cos(), 3000.0 + 3000.0 * round(i).sin());
        let shapes = [("star", (0..n).map(star).collect()), ("ring", (0..n).map(ring).collect()), ("scribble", scribble(n))];
        for (name, pts) in shapes {
            let s = ink::Stroke::new(ink::Kind::Rect, ink::Colour::Text, 2.0, pts, true, None);
            usable(&format!("fill-{name}"), vec![s.filled(Some(ink::Colour::Rgba([200, 30, 30, 255])))]);
        }
    }

    #[test]
    fn a_stroke_still_being_drawn_when_draw_is_switched_off_is_kept() {
        for shape in [false, true] {
            for first in [true, false] {
                let d = Scratch::new("ink-draw-off");
                let ctx = egui::Context::default();
                let md = d.0.join("Notes/o.md");
                let mut app = drawing(&d, &ctx, &md, "# O\n\nText.\n");
                let a = on_page(&app, 10.0, 60.0);
                if !first {
                    pen_stroke(&ctx, &mut app, &[a + vec2(0.0, 90.0), a + vec2(100.0, 90.0)]);
                }
                let before = strokes(&app).len();
                app.tools.tool = if shape { canvas::Tool::Rect } else { canvas::Tool::Pen };
                input_frame(&ctx, &mut app, touch::tests::pen(true, a));
                input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(50.0, 10.0))]);
                input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(90.0, 30.0))]);
                input_frame(&ctx, &mut app, vec![key(Key::D, Modifiers::COMMAND | Modifiers::SHIFT)]);
                input_frame(&ctx, &mut app, vec![]);
                assert!(!app.lib.data.draw);
                assert_eq!(strokes(&app).len(), before + 1, "a shape: {shape}, the first: {first}");
                let b = strokes(&app)[before].bbox();
                assert!((b.width() - 90.0).abs() < 1.0 && (b.height() - 30.0).abs() < 1.0, "{b:?}");
                // (and the pen, still down, draws no more)
                input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(90.0, 60.0))]);
                input_frame(&ctx, &mut app, touch::tests::pen(false, a + vec2(90.0, 60.0)));
                assert_eq!(strokes(&app).len(), before + 1);
                app.keep_pages(None);
                assert_eq!(mtzy::read(&d.0.join("Notes/o.mtzy"), &md).unwrap().ink.strokes, strokes(&app));
            }
        }
    }

    // ---------------------------------------------------------------- drawings written by a thread of their own

    /// Frames until `done`, as the window draws them while something is on its way.
    fn frames_until(ctx: &egui::Context, app: &mut App, what: &str, mut done: impl FnMut(&App) -> bool) {
        let start = Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(120), "{what}: not within two minutes");
            input_frame(ctx, app, vec![]);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A stroke across the page, `k` lines down.
    fn line_down(ctx: &egui::Context, app: &mut App, k: usize) {
        let a = on_page(app, 10.0, 60.0 + 12.0 * k as f32);
        pen_stroke(ctx, app, &[a, a + vec2(60.0, 4.0), a + vec2(120.0, 0.0)]);
    }

    /// A page of 2000 strokes of shading.
    fn shaded(sheet: &mut ink::Sheet) {
        let one = |k: usize| {
            let (x, y) = ((k % 40) as f32 * 20.0, (k / 40) as f32 * 30.0);
            let pts = (0..120).map(|i| egui::pos2(x + 30.0 * (i as f32 * 0.7).sin(), y + i as f32)).collect();
            let nib = |i: usize| nib::Nib::of(ink::Kind::Pencil, 0.5 + 0.3 * (i as f32 * 0.3).sin(), vec2(60.0, 0.0)).unwrap();
            ink::Stroke::new(ink::Kind::Pencil, ink::Colour::Text, 1.8, pts, false, None).with_nibs((0..120).map(nib).collect())
        };
        sheet.ink.strokes = (0..2000).map(|k| Arc::new(one(k))).collect();
    }

    /// The window goes on while a page is being written, however long that takes; what is drawn meanwhile is in the next write,
    /// and all of it is on the disk when Notes has ended.
    #[test]
    fn ink_drawn_while_a_save_runs_is_in_the_next() {
        let d = Scratch::new("ink-meanwhile");
        let ctx = egui::Context::default();
        let md = d.0.join("Notes/w.md");
        let mut app = drawing(&d, &ctx, &md, "# W\n\nText.\n");
        let gate = Arc::new(Mutex::new(()));
        let (begun, begins) = mpsc::channel();
        let its = gate.clone();
        let slow = move |p: &mut keeper::Page| {
            begun.send(p.sheet.ink.strokes.len()).unwrap();
            let _open = its.lock().unwrap();
            p.write()
        };
        app.keeper = keeper::Keeper::with(ctx.clone(), keeper::Beat::default(), slow);
        let shut = gate.lock().unwrap();
        line_down(&ctx, &mut app, 0);
        let mut writing = None;
        frames_until(&ctx, &mut app, "the first write begins", |_| {
            writing = begins.try_recv().ok();
            writing.is_some()
        });
        assert_eq!(writing, Some(1));
        // (no frame waits: this would never end)
        for k in 1..4 {
            line_down(&ctx, &mut app, k);
        }
        assert!(!d.0.join("Notes/w.mtzy").exists());
        drop(shut);
        eframe::App::on_exit(&mut app);
        let now = mtzy::read(&d.0.join("Notes/w.mtzy"), &md).unwrap();
        assert_eq!((now.ink.strokes.len(), &now.ink.strokes[..]), (4, strokes(&app)));
        assert_eq!(begins.try_iter().last(), Some(4));
    }

    /// A stroke is on the disk a little after it was drawn, without anything else being done.
    #[test]
    fn a_drawing_is_written_by_itself() {
        let d = Scratch::new("ink-itself");
        let ctx = egui::Context::default();
        let md = d.0.join("Notes/i.md");
        let mut app = drawing(&d, &ctx, &md, "# I\n\nText.\n");
        line_down(&ctx, &mut app, 0);
        let container = d.0.join("Notes/i.mtzy");
        frames_until(&ctx, &mut app, "written", |_| container.exists());
        assert_eq!(mtzy::read(&container, &md).unwrap().ink.strokes, strokes(&app));
        assert!(app.note.is_none(), "and nothing is said of it");
    }

    /// Notes ends, or the note is closed, with a stroke under the pen: it is kept, a note's first one too.
    #[test]
    fn what_is_being_drawn_when_notes_ends_is_kept() {
        for close in [false, true] {
            let d = Scratch::new("ink-end");
            let ctx = egui::Context::default();
            let md = d.0.join("Notes/e.md");
            let mut app = drawing(&d, &ctx, &md, "# E\n\nText.\n");
            let a = on_page(&app, 10.0, 60.0);
            input_frame(&ctx, &mut app, touch::tests::pen(true, a));
            input_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(a + vec2(50.0, 10.0))]);
            if close {
                app.act(&ctx, Act::Close(0), Instant::now());
            } else {
                eframe::App::on_exit(&mut app);
            }
            assert_eq!(mtzy::read(&d.0.join("Notes/e.mtzy"), &md).unwrap().ink.strokes.len(), 1, "closed: {close}");
        }
    }

    /// The note's folder is gone for a while: the person is told, the drawing counts as unsaved and stays (closed and opened again
    /// too), and once the folder is back it is written without being asked for.
    #[test]
    fn a_drawing_that_cannot_be_written_stays_and_is_tried_again() {
        for closed in [false, true] {
            let d = Scratch::new("ink-fails");
            let ctx = egui::Context::default();
            // (not in the Notes folder: its text is not written by itself)
            let md = d.0.join("Else/f.md");
            let mut app = drawing(&d, &ctx, &md, "# F\n\nText.\n");
            line_down(&ctx, &mut app, 0);
            app.keep_pages(None);
            assert!(!app.s.tabs[0].unsaved());
            std::fs::rename(d.0.join("Else"), d.0.join("away")).unwrap();
            line_down(&ctx, &mut app, 1);
            frames_until(&ctx, &mut app, "told", |app| app.note.as_ref().is_some_and(|m| m.0.contains("Couldn't save the drawing")));
            assert!(app.s.tabs[0].unsaved());
            assert_eq!(mtzy::read(&d.0.join("away/f.mtzy"), &md).unwrap().ink.strokes.len(), 1, "the old one whole");
            if closed {
                app.act(&ctx, Act::Close(0), Instant::now());
                assert!(app.s.closed.is_some(), "can be brought back");
                app.s.finish_close();
            }
            std::fs::rename(d.0.join("away"), d.0.join("Else")).unwrap();
            if closed {
                // (opened again at once, or after it was written: the same)
                app.open(&md);
                assert_eq!(app.s.tabs[app.s.active].sheet.as_ref().unwrap().ink.strokes.len(), 2);
            }
            let there = || mtzy::read(&d.0.join("Else/f.mtzy"), &md).unwrap().ink.strokes.len();
            frames_until(&ctx, &mut app, "written after all", |app| there() == 2 && !app.s.tabs[app.s.active].unsaved());
        }
    }

    /// A keeper that does not write by itself, and fails while `full` is true.
    fn full_disk(ctx: &egui::Context, full: &Arc<AtomicBool>) -> keeper::Keeper {
        let (full, long) = (full.clone(), Duration::from_secs(3600));
        keeper::Keeper::with(ctx.clone(), keeper::Beat { after: long, at_least: long, again: long }, move |p| {
            if full.load(Ordering::SeqCst) {
                return Err(mtzy::Refused::Failed("No space left on device".into()));
            }
            p.write()
        })
    }

    /// The first thing after a stroke is a new name: the drawing is in the container of the new name, whole, and nothing comes back
    /// under the old one; the same with a write under way, and with a drawing that cannot be written until later.
    #[test]
    fn a_note_renamed_while_its_drawing_is_written() {
        for how in ["waiting", "under way", "failing"] {
            let d = Scratch::new("ink-rename");
            let ctx = egui::Context::default();
            let md = d.0.join("Notes/old.md");
            let mut app = drawing(&d, &ctx, &md, "# R\n\nText.\n");
            let full = Arc::new(AtomicBool::new(how == "failing"));
            app.keeper = full_disk(&ctx, &full);
            if how == "under way" {
                let at_once = keeper::Beat { after: Duration::ZERO, ..Default::default() };
                app.keeper = keeper::Keeper::with(ctx.clone(), at_once, |p| {
                    std::thread::sleep(Duration::from_millis(30));
                    p.write()
                });
            }
            for (k, name) in ["new", "newer", "newest"].into_iter().enumerate() {
                line_down(&ctx, &mut app, 2 * k);
                line_down(&ctx, &mut app, 2 * k + 1);
                let now = app.s.tabs[0].path.clone().unwrap();
                app.side_act(sidebar::Side::Rename(now, name.into()));
                let now = app.s.tabs[0].path.clone().unwrap();
                assert!(now.ends_with(format!("{name}.md")));
                if how != "failing" {
                    let kept = mtzy::read(&now.with_extension("mtzy"), &now).unwrap();
                    assert_eq!(kept.ink.strokes, strokes(&app), "{how}: written before the name changed");
                }
                line_down(&ctx, &mut app, 2 * k + 7);
            }
            app.side_act(sidebar::Side::NewFolder(d.0.join("Notes"), "Work".into()));
            app.side_act(sidebar::Side::Move(d.0.join("Notes/newest.md"), d.0.join("Notes/Work")));
            full.store(false, Ordering::SeqCst);
            eframe::App::on_exit(&mut app);
            let note = d.0.join("Notes/Work/newest.md");
            assert_eq!(app.s.tabs[0].path.as_deref(), Some(note.as_path()));
            assert_eq!(mtzy::read(&d.0.join("Notes/Work/newest.mtzy"), &note).unwrap().ink.strokes, strokes(&app), "{how}");
            assert_eq!(strokes(&app).len(), 9);
            let left: Vec<_> = std::fs::read_dir(d.0.join("Notes")).unwrap().map(|e| e.unwrap().file_name()).collect();
            assert_eq!(left, ["Work"], "{how}: nothing under an old name");
        }
    }

    /// Renamed to a name that another drawing has: what was drawn stays with the note and what is drawn next joins it, and the other
    /// drawing is as it was. A note with nothing drawn on it (or nothing any more) gets the one that has its new name, and shows it
    /// before it is drawn on.
    #[test]
    fn a_note_renamed_to_the_name_of_another_drawing() {
        for how in ["drawn", "undone", "never"] {
            let d = Scratch::new("ink-taken");
            let ctx = egui::Context::default();
            let at = |n: &str| d.0.join("Notes").join(n);
            let text = "# A\n\nText.\n";
            let mut app = drawing(&d, &ctx, &at("Away.md"), text);
            mtzy::write(&at("Beach.mtzy"), &at("Beach.md"), &mut mtzy::tests::drawn(text, false), text, 1).unwrap();
            let other = std::fs::read(at("Beach.mtzy")).unwrap();
            let drawn = how == "drawn";
            if how != "never" {
                line_down(&ctx, &mut app, 0);
                line_down(&ctx, &mut app, 1);
            }
            if how == "undone" {
                app.act(&ctx, Act::InkUndo(false), Instant::now());
                app.act(&ctx, Act::InkUndo(false), Instant::now());
                assert!(strokes(&app).is_empty());
            }
            app.side_act(sidebar::Side::Rename(at("Away.md"), "Beach".into()));
            assert_eq!(app.s.tabs[0].path.as_deref(), Some(at("Beach.md").as_path()));
            assert!(app.note.is_none() && !at("Away.mtzy").exists(), "{how}: {:?}", app.note);
            assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.labels.len(), if drawn { 0 } else { 1 }, "{how}");
            frame(&ctx, &mut app, vec![]);
            line_down(&ctx, &mut app, 4);
            app.keep_pages(None);
            assert_eq!(strokes(&app).len(), if drawn { 3 } else { 2 }, "{how}");
            let container = at(if drawn { "Beach.md.mtzy" } else { "Beach.mtzy" });
            assert_eq!(mtzy::find(&at("Beach.md")), mtzy::Found::Ours(container.clone()));
            assert_eq!(mtzy::read(&container, &at("Beach.md")).unwrap().ink.strokes, strokes(&app));
            assert_eq!(std::fs::read(at("Beach.mtzy")).unwrap() == other, drawn);
        }
    }

    /// A drawing that could not be written yet has no container to go along: its note doesn't get a name whose container is another's.
    #[test]
    fn a_drawing_still_to_be_written_goes_over_no_other() {
        let d = Scratch::new("ink-taken-later");
        let ctx = egui::Context::default();
        let at = |n: &str| d.0.join("Notes").join(n);
        let text = "# A\n\nText.\n";
        let mut app = drawing(&d, &ctx, &at("Away.md"), text);
        mtzy::write(&at("Beach.mtzy"), &at("Beach.md"), &mut mtzy::tests::drawn(text, false), text, 1).unwrap();
        let other = std::fs::read(at("Beach.mtzy")).unwrap();
        let full = Arc::new(AtomicBool::new(true));
        app.keeper = full_disk(&ctx, &full);
        line_down(&ctx, &mut app, 0);
        app.side_act(sidebar::Side::Rename(at("Away.md"), "Beach".into()));
        assert_eq!(app.note.take().unwrap().0, "Beach.mtzy already exists. Choose another name.");
        app.side_act(sidebar::Side::Rename(at("Away.md"), "Coast".into()));
        full.store(false, Ordering::SeqCst);
        eframe::App::on_exit(&mut app);
        assert_eq!(mtzy::read(&at("Coast.mtzy"), &at("Coast.md")).unwrap().ink.strokes, strokes(&app));
        assert_eq!(std::fs::read(at("Beach.mtzy")).unwrap(), other);

        // taken back, and that could not be written: it doesn't come back from the container with the new name
        let full = Arc::new(AtomicBool::new(true));
        app.keeper = full_disk(&ctx, &full);
        app.act(&ctx, Act::InkUndo(false), Instant::now());
        app.side_act(sidebar::Side::Rename(at("Coast.md"), "Dunes".into()));
        assert!(at("Dunes.mtzy").exists() && strokes(&app).is_empty());
    }

    /// No note gets the name of one that is still open though its file is gone, by Rename or from its first line: what is drawn on each
    /// stays its own. The same while the other one can be brought back, and while its drawing is still to be written.
    #[test]
    fn no_note_gets_the_name_of_one_still_open() {
        for how in ["open", "closed", "to be written"] {
            let d = Scratch::new("ink-still-open");
            let ctx = egui::Context::default();
            let at = |n: &str| d.0.join("Notes").join(n);
            let mut app = drawing(&d, &ctx, &at("Beach.md"), "# B\n\nText.\n");
            let full = Arc::new(AtomicBool::new(false));
            app.keeper = full_disk(&ctx, &full);
            line_down(&ctx, &mut app, 0);
            app.keep_pages(None);
            std::fs::write(at("Away.md"), "# A\n\nText.\n").unwrap();
            app.open(&at("Away.md"));
            frame(&ctx, &mut app, vec![]);
            frame(&ctx, &mut app, vec![]);
            line_down(&ctx, &mut app, 0);
            line_down(&ctx, &mut app, 1);
            app.keep_pages(None);
            std::fs::remove_file(at("Beach.md")).unwrap();
            app.s.check_files();
            if how == "to be written" {
                full.store(true, Ordering::SeqCst);
                app.s.activate(0);
                frame(&ctx, &mut app, vec![]);
                line_down(&ctx, &mut app, 1);
            }
            if how != "open" {
                app.act(&ctx, Act::Close(0), Instant::now());
                assert!(app.s.closed.is_some());
            }
            if how == "to be written" {
                app.s.finish_close();
            }
            app.side_act(sidebar::Side::Rename(at("Away.md"), "Beach".into()));
            let why = match how {
                "open" => "is still open in another tab. Close it or choose another name.",
                _ => "was open a moment ago. Try again in a few seconds or choose another name.",
            };
            assert_eq!(app.note.take().unwrap().0, format!("Beach.md {why}"));
            app.side_act(sidebar::Side::NewNote);
            let new = app.s.active;
            app.s.set_text(new, "Beach\nmore\n".into());
            app.keep_notes(false, None);
            assert_eq!(app.s.tabs[new].path.as_deref(), Some(at("Beach 2.md").as_path()), "{how}");
            full.store(false, Ordering::SeqCst);
            app.s.undo_close();
            if let Some(i) = app.s.tabs.iter().position(|t| t.title() == "Beach.md") {
                app.s.activate(i);
                frame(&ctx, &mut app, vec![]);
                line_down(&ctx, &mut app, 1);
            }
            eframe::App::on_exit(&mut app);
            for name in ["Away", "Beach"] {
                let note = at(&format!("{name}.md"));
                assert_eq!(mtzy::read(&mtzy::short_of(&note), &note).unwrap().ink.strokes.len(), 2, "{how}: {name}");
            }
        }
    }

    /// "Picture…" asks for pictures, and a chosen file that isn't one is told.
    #[test]
    fn the_picture_button_asks_for_pictures() {
        let d = Scratch::new("ink-choose");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/p.md"), "# P\n");
        app.choose = |what| match what {
            files::Choose::Pictures => Ok(vec!["/none/clip.mov".into()]),
            _ => Err("asked for something else".into()),
        };
        let at = place_of(&frame(&ctx, &mut app, vec![]), "Picture…");
        for pressed in [true, false] {
            frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at), press(at, egui::PointerButton::Primary, pressed)]);
        }
        assert!(app.picking);
        let start = Instant::now();
        while app.picked.lock().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(120));
            std::thread::sleep(Duration::from_millis(5));
        }
        app.intake(&ctx);
        assert_eq!(app.note.take().unwrap().0, "Couldn't add clip.mov. Choose a PNG, JPEG, GIF, WebP or SVG picture.");
    }

    /// A note closed while its drawing cannot be written: opened again it shows all of it, not what its container still has; and an
    /// empty note made from the sidebar does not go, as one that was never drawn on does.
    #[test]
    fn a_closed_note_whose_drawing_waits_is_not_lost() {
        let d = Scratch::new("ink-waits");
        let ctx = egui::Context::default();
        let md = d.0.join("Notes/c.md");
        let mut app = drawing(&d, &ctx, &md, "# C\n\nText.\n");
        let full = Arc::new(AtomicBool::new(false));
        app.keeper = full_disk(&ctx, &full);
        line_down(&ctx, &mut app, 0);
        app.keep_pages(None);
        full.store(true, Ordering::SeqCst);
        line_down(&ctx, &mut app, 1);
        app.act(&ctx, Act::Close(0), Instant::now());
        app.s.finish_close();
        assert_eq!(mtzy::read(&d.0.join("Notes/c.mtzy"), &md).unwrap().ink.strokes.len(), 1);
        app.open(&md);
        let t = &app.s.tabs[app.s.active];
        assert_eq!(t.sheet.as_ref().unwrap().ink.strokes.len(), 2);
        assert!(t.unsaved());

        app.side_act(sidebar::Side::NewNote);
        let i = app.s.active;
        let new = app.s.tabs[i].path.clone().unwrap();
        app.s.tabs[i].formatted = true;
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        line_down(&ctx, &mut app, 0);
        assert_eq!(app.s.tabs[i].sheet.as_ref().unwrap().ink.strokes.len(), 1);
        app.act(&ctx, Act::Close(i), Instant::now());
        assert!(new.exists());
        full.store(false, Ordering::SeqCst);
        eframe::App::on_exit(&mut app);
        assert_eq!(mtzy::read(&mtzy::short_of(&new), &new).unwrap().ink.strokes.len(), 1);
        assert_eq!(mtzy::read(&d.0.join("Notes/c.mtzy"), &md).unwrap().ink.strokes.len(), 2);
    }

    /// What a frame does for a page that is written, with 2000 strokes of shading on it, is nothing beside a frame's time. (The
    /// time is ten times what is asked for: this computer may be slow, and busy.)
    #[test]
    fn no_frame_waits_for_a_page_of_shading() {
        let (_d, ctx, mut app) = opened_with("shaded", shaded);
        frame(&ctx, &mut app, vec![]);
        for k in 0..5 {
            line_down(&ctx, &mut app, k);
            app.s.tabs[0].ink_unsaved = true;
            let from = worked();
            app.schedule(&ctx, Instant::now());
            let took = worked() - from;
            assert!(took < Duration::from_millis(160), "{took:?}");
        }
        let (now, held) = (&app.s.tabs[0].sheet.as_ref().unwrap().ink, app.s.tabs[0].sheet.as_ref().unwrap().still());
        assert!(now.strokes.iter().zip(&held.ink.strokes).all(|(a, b)| Arc::ptr_eq(a, b)), "shared, not copied");
        app.keep_pages(None);
        assert_eq!(app.s.tabs[0].sheet.as_ref().unwrap().ink.strokes.len(), 2005);
    }

    /// The program that `a_signal_to_end_writes_the_last_stroke` ends (nothing, when it is not started by it).
    #[test]
    fn a_window_that_waits_for_a_signal() {
        let Some(how) = std::env::var_os("NOTES_TEST_SIGNAL") else { return };
        let d = Scratch(std::env::var_os("NOTES_TEST_DIR").unwrap().into());
        let ctx = egui::Context::default();
        let mut app = drawing(&d, &ctx, &d.0.join("Notes/s.md"), "# S\n\nText.\n");
        // (written by itself not before the signal)
        let late = keeper::Beat { after: Duration::from_secs(600), at_least: Duration::from_secs(600), ..Default::default() };
        app.keeper = keeper::Keeper::with(ctx.clone(), late, keeper::Page::write);
        app.listen(&ctx);
        line_down(&ctx, &mut app, 0);
        std::fs::write(d.0.join("ready"), "").unwrap();
        loop {
            std::thread::sleep(Duration::from_millis(5));
            if how == "stuck" {
                continue;
            }
            app.heed(&ctx);
            let out = input_frame(&ctx, &mut app, vec![]);
            if out.viewport_output.values().any(|v| v.commands.contains(&ViewportCommand::Close)) {
                line_down(&ctx, &mut app, 1);
                eframe::App::on_exit(&mut app);
                std::process::exit(0);
            }
        }
    }

    /// Told to end by a signal, Notes closes its window and writes everything; a window that does not come to that ends all the
    /// same, by the signal, with what was handed over written.
    #[test]
    fn a_signal_to_end_writes_the_last_stroke() {
        use std::os::unix::process::ExitStatusExt;
        for (how, signal, kept) in [("closes", libc::SIGTERM, 2), ("closes", libc::SIGHUP, 2), ("stuck", libc::SIGTERM, 1)] {
            let d = Scratch::new(&format!("signal-{how}-{signal}"));
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "tests::a_window_that_waits_for_a_signal"])
                .envs([("NOTES_TEST_SIGNAL", how.as_ref()), ("NOTES_TEST_DIR", d.0.as_os_str())])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let start = Instant::now();
            while !d.0.join("ready").exists() && start.elapsed() < Duration::from_secs(120) {
                std::thread::sleep(Duration::from_millis(5));
            }
            // SAFETY: a signal to the child started above, which was not waited for yet.
            unsafe { libc::kill(child.id() as i32, signal) };
            let status = child.wait().unwrap();
            let ended = if how == "stuck" { status.signal() == Some(signal) } else { status.success() };
            assert!(ended, "{how}, {signal}: {status:?}");
            let note = d.0.join("Notes/s.md");
            assert_eq!(mtzy::read(&note.with_extension("mtzy"), &note).unwrap().ink.strokes.len(), kept, "{how}, {signal}");
        }
    }

    const ROUNDS: usize = 12;
    const STEPS: usize = 40;

    /// Numbers that look random and are the same at every run.
    pub struct Dice(pub u64);

    impl Dice {
        pub fn roll(&mut self, n: usize) -> usize {
            (self.0, _) = self.0.overflowing_mul(6364136223846793005);
            self.0 = self.0.wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }

        pub fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
            &of[self.roll(of.len())]
        }
    }

    /// What a frame showed of the text: its rows in view with their letters' places and colors, the lines drawn over it (the
    /// cursor, an input method's underline), what went to the clipboard, and where an input method's window goes.
    fn seen(app: &App, out: &egui::FullOutput) -> Vec<String> {
        let area = app.text_rect;
        let mut seen = vec![];
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Text(t) if area.contains_rect(s.clip_rect) && t.galley.job.wrap.max_rows == usize::MAX => {
                    for r in &t.galley.rows {
                        let at = r.pos + t.pos.to_vec2();
                        // (out of the view's edges: one editor lays out more there than the other)
                        if at.y + r.size.y < s.clip_rect.top() || at.y > s.clip_rect.bottom() || r.glyphs.is_empty() {
                            continue;
                        }
                        let letters: Vec<_> = r.visuals.mesh.vertices.iter().map(|v| (v.pos.x.round(), v.pos.y.round(), v.color)).collect();
                        seen.push(format!("{at:?} {} {:x?}", r.text(), letters));
                    }
                }
                egui::Shape::LineSegment { points, stroke } if area.contains_rect(s.clip_rect) && s.clip_rect.contains(points[0]) => {
                    seen.push(format!("line {points:.0?} {stroke:?}"));
                }
                _ => {}
            }
        }
        seen.extend(out.platform_output.commands.iter().map(|c| format!("{c:?}")));
        let ime = out.platform_output.ime.iter().filter(|i| area.intersects(i.cursor_rect));
        seen.extend(ime.map(|i| format!("ime {:.0?}", i.cursor_rect)));
        seen
    }

    /// What a frame told a screen reader of the text: all of it, what is selected, and the rows in view with the places of their
    /// letters and words. The text is in runs, the editor's children: together they are the text.
    fn told(app: &App, out: &egui::FullOutput) -> Vec<String> {
        let update = out.platform_output.accesskit_update.as_ref().expect("AccessKit is on");
        let nodes: HashMap<_, _> = update.nodes.iter().map(|(id, n)| (*id, n)).collect();
        let editor = nodes.values().find(|n| n.role() == egui::accesskit::Role::MultilineTextInput).expect("the editor");
        let (mut text, mut begins, mut rows) = (String::new(), HashMap::new(), vec![]);
        let mut chars = 0;
        for id in editor.children() {
            let n = nodes[id];
            begins.insert(*id, chars);
            chars += n.character_lengths().len();
            text += n.value().unwrap();
            let (b, lines) = (n.bounds().unwrap(), [n.previous_on_line().is_some(), n.next_on_line().is_some()]);
            if b.y0 >= app.text_rect.top() as f64 && b.y1 <= app.text_rect.bottom() as f64 {
                let places = n.character_positions().unwrap_or_default().iter().zip(n.character_widths().unwrap_or_default());
                let places: Vec<_> = places.map(|(x, w)| (x.round(), w.round())).collect();
                let (b, v) = ([b.x0, b.y0, b.x1, b.y1].map(f64::round), n.value().unwrap());
                rows.push(format!("{b:?} {v:?} {places:?} {lines:?} {:?} {:?}", n.word_starts(), n.character_lengths()));
            }
        }
        assert!(editor.value() == Some(&text), "the runs are not the text");
        let root = nodes.iter().filter(|(id, n)| n.children().iter().any(|c| begins.contains_key(c)) && !begins.contains_key(id));
        assert_eq!(root.count(), 1, "the runs belong to the editor alone");
        let selected = editor.text_selection().map(|s| [s.anchor, s.focus].map(|p| begins[&p.node] + p.character_index));
        let mut itself = (*editor).clone();
        itself.clear_children();
        itself.clear_value();
        // (egui says that there is none; the bounds may be reckoned)
        itself.clear_placeholder();
        itself.clear_bounds();
        itself.clear_text_selection();
        rows.extend([format!("{itself:?}"), format!("selected {selected:?}"), text]);
        rows
    }

    /// The editor of large files is given the same input as egui's text box, thousands of keys, clicks, drags, pastes, words of an
    /// input method, turns of the wheel and steps of Find, and shows, selects, copies, scrolls, writes and tells a screen reader
    /// the same, also beside the page.
    #[test]
    fn a_large_file_is_edited_as_a_small_one() {
        let mut elsewhere = 0;
        for round in 0..ROUNDS {
            let mut dice = Dice(round as u64 * 7919 + 1);
            let words = [
                "the",
                "early",
                "train",
                "x",
                "lighthouse",
                "a.b",
                "well-known",
                "éà",
                "日本語の文章",
                "🦊",
                "(and)",
                "\t",
                "  ",
                "snake_case",
            ];
            let text: String = (0..80)
                .map(|_| {
                    let n = *dice.pick(&[0, 0, 1, 2, 5, 9, 40, 120]);
                    (0..n).map(|_| *dice.pick(&words)).collect::<Vec<_>>().join(" ") + "\n"
                })
                .collect();
            let wrap = round % 3 != 2;
            // (how wide a text is that does not wrap shows in how far it scrolls)
            let (exact, find, beside) = (round % 2 == 0 || !wrap, round % 4 > 1, round % 6 == 4);
            let mut both: Vec<(Scratch, egui::Context, App)> = [false, true]
                .into_iter()
                .map(|large| {
                    let d = Scratch::new(&format!("same-{round}-{large}"));
                    let ctx = egui::Context::default();
                    ctx.enable_accesskit();
                    theme::apply(&ctx, true, None);
                    let mut s = Session::restore(d.store().load());
                    s.set_text(0, text.clone());
                    if s.wrap != wrap {
                        s.toggle_wrap();
                    }
                    let id = s.tabs[0].id;
                    if beside {
                        (s.tabs[0].path, s.tabs[0].both) = (Some(d.0.join("a.md")), true);
                    }
                    let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
                    if large {
                        let mut big = large::Editor::new(&text, None);
                        big.exact = exact;
                        app.large.insert(id, big);
                    }
                    if find {
                        app.open_find(true);
                        let find = app.find.as_mut().unwrap();
                        (find.query, find.with, find.focus) = ("train".into(), "ship\nx".into(), false);
                        app.focus_editor = true;
                    }
                    (d, ctx, app)
                })
                .collect();
            let mut time = 1.0;
            let mut log: Vec<String> = vec![];
            let mut composing = false;
            for step in 0..STEPS {
                let area = both[0].2.text_rect;
                // (a place on the scroll bar is a part of the whole height, which is only reckoned in the other rounds; the edge of
                // Find's box lets a click through to the text and takes the keyboard from it)
                let (bar, top) = (if exact { 0.0 } else { 16.0 }, if find { 90.0 } else { 0.0 });
                let room = vec2(area.width() - bar, area.height() - top);
                let at = if room.min_elem() > 0.0 {
                    area.min + vec2(dice.roll(room.x as usize) as f32, top + dice.roll(room.y as usize) as f32)
                } else {
                    egui::Pos2::ZERO
                };
                let m = *dice.pick(&[
                    Modifiers::NONE,
                    Modifiers::NONE,
                    Modifiers::SHIFT,
                    Modifiers::COMMAND | Modifiers::CTRL,
                    Modifiers::COMMAND | Modifiers::CTRL | Modifiers::SHIFT,
                ]);
                let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
                let click = |n: usize| {
                    let mut e = vec![egui::Event::PointerMoved(at)];
                    for _ in 0..n {
                        e.extend([press(at, egui::PointerButton::Primary, true), press(at, egui::PointerButton::Primary, false)]);
                    }
                    e
                };
                let preedit = |t: &str, r| egui::Event::Ime(egui::ImeEvent::Preedit { text: t.into(), active_range_chars: r });
                // each inner list is a frame's input
                let mut act = None;
                let frames: Vec<Vec<egui::Event>> = match dice.roll(38) {
                    _ if composing => {
                        composing = false;
                        vec![vec![match dice.roll(3) {
                            0 => egui::Event::Ime(egui::ImeEvent::Commit("日本".into())),
                            1 => preedit("", None),
                            _ => egui::Event::Ime(egui::ImeEvent::Commit(String::new())),
                        }]]
                    }
                    0..=5 => vec![vec![egui::Event::Text((*dice.pick(&words)).into())]],
                    6 | 7 => vec![vec![key(Key::Enter, Modifiers::NONE)]],
                    8..=14 => {
                        let keys = [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End];
                        vec![(0..1 + dice.roll(6)).map(|_| key(*dice.pick(&keys), m)).collect()]
                    }
                    15 | 16 => vec![vec![key(*dice.pick(&[Key::Backspace, Key::Delete]), m)]],
                    17 => vec![vec![key(*dice.pick(&[Key::K, Key::U]), ctrl)]],
                    18 => vec![vec![key(Key::Tab, Modifiers::NONE)]],
                    19 => vec![vec![key(Key::Home, Modifiers::NONE)], vec![key(Key::Tab, Modifiers::SHIFT)]],
                    20 => vec![vec![egui::Event::Copy], vec![egui::Event::Cut]],
                    21 => vec![vec![egui::Event::Paste("one\ntwo\n\nthree".into())]],
                    // (not beside the page: it comes to rest a little elsewhere when the text changes far from the cursor)
                    22 | 23 if !beside => vec![vec![key(Key::Z, ctrl)]; 1 + dice.roll(3)],
                    24 => vec![vec![key(Key::Y, ctrl)]],
                    25 | 26 => click(1).into_iter().map(|e| vec![e]).collect(),
                    27 => click(2).into_iter().map(|e| vec![e]).collect(),
                    28 => {
                        let to = at + vec2(dice.roll(400) as f32 - 200.0, dice.roll(900) as f32 - 450.0);
                        vec![
                            click(1)[..2].to_vec(),
                            vec![egui::Event::PointerMoved(at + (to - at) / 2.0)],
                            vec![egui::Event::PointerMoved(to)],
                            vec![],
                            vec![press(to, egui::PointerButton::Primary, false)],
                        ]
                    }
                    29 | 30 => vec![
                        vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::MouseWheel {
                                unit: egui::MouseWheelUnit::Point,
                                delta: vec2(0.0, dice.roll(1200) as f32 - 600.0),
                                phase: egui::TouchPhase::Move,
                                modifiers: Modifiers::NONE,
                                source: egui::MouseWheelSource::Wheel,
                            },
                        ],
                        vec![],
                        vec![],
                    ],
                    31 => {
                        composing = true;
                        vec![vec![preedit("に", None)], vec![preedit("にほん", Some(1..2))]]
                    }
                    // (at the text's beginning egui moves what is selected by letters that are not there)
                    32 if *both[0].2.s.tabs[0].cursor.iter().min().unwrap() >= 2 => {
                        vec![vec![egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 2, after_chars: 1 })]]
                    }
                    // (not at the view's edges, and not with Find: for a frame egui has the cursor where it would be without what
                    // was pasted)
                    33 if !find && wrap => {
                        let pos = area.center() + (at - area.center()) / 2.0;
                        let paste = egui::Event::MiddleClickPaste { pos, text: "middle".into() };
                        vec![vec![egui::Event::PointerMoved(pos)], vec![paste]]
                    }
                    34 | 35 if find => vec![vec![key(Key::F3, *dice.pick(&[Modifiers::NONE, Modifiers::SHIFT]))]],
                    // (Replace all changes lines above the view, which have to be laid out to be as tall as in the other)
                    n @ (36 | 37) if find && (n == 36 || exact) => {
                        act = Some(if n == 36 { Act::ReplaceOne } else { Act::ReplaceAll });
                        vec![vec![]]
                    }
                    _ => vec![vec![]],
                };
                for (_, ctx, app) in &mut both {
                    act.into_iter().for_each(|a| app.act(ctx, a, Instant::now()));
                }
                time += *dice.pick(&[0.5, 0.5, 1.2]);
                let count = frames.len();
                let clicks = frames.iter().flatten().filter(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. })).count();
                for (n, events) in frames.into_iter().chain([vec![], vec![], vec![]]).enumerate() {
                    time += if n >= count { 0.35 } else { 0.02 };
                    log.push(format!("{step}: {events:?}"));
                    let shown: Vec<Vec<String>> = both
                        .iter_mut()
                        .map(|(_, ctx, app)| {
                            // (always lit: when a blink begins is not the same for a text that left the view)
                            ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
                            let input = egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(700.0, 500.0))),
                                focused: true,
                                time: Some(time),
                                events: events.clone(),
                                ..Default::default()
                            };
                            let mut out = ctx.run_ui(input, |ui| app.draw(ui));
                            out.textures_delta.clear();
                            let mut all = seen(app, &out);
                            if n > count {
                                all.extend(told(app, &out));
                            }
                            all
                        })
                        .collect();
                    // (in a line of one letter or none egui's double click takes the line break and what follows, which helps nobody)
                    let b = &both[1].2.s.tabs[0];
                    let short = b.text.chars().skip(b.cursor[1].saturating_sub(1)).take(3).collect::<String>().contains('\n');
                    if clicks > 1 && short && n + 1 == count {
                        let c = both[0].2.s.tabs[0].cursor;
                        let big = &mut both[1].2;
                        (big.s.tabs[0].cursor, big.s.tabs[0].restore_view) = (c, true);
                        both[0].2.s.tabs[0].restore_view = true;
                    }
                    let (a, b) = (&both[0].2.s.tabs[0], &both[1].2.s.tabs[0]);
                    let last = || log[log.len().saturating_sub(12)..].join("\n");
                    let [f, g] = [0, 1].map(|i| both[i].2.find.as_ref().map(|f| (&f.query, &f.with, f.current, f.hits.len())));
                    assert_eq!(f, g, "round {round}: Find\n{}", last());
                    // (where the page's blocks begin in the text, by which both sides scroll; until the next frame a change puts them
                    // within a line, where this editor only reckons the row)
                    if let (Some(a), Some(b)) = (both[0].2.twins.get(&a.id), both[1].2.twins.get(&b.id)) {
                        let far = a.text.iter().zip(&b.text).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                        assert!(far < 90.0, "round {round}: a block {far} off\n{}", last());
                    }
                    assert!(a.text == b.text, "round {round}: the text\n{}\n{:?}\n{:?}", last(), a.text, b.text);
                    // (what is kept of a scroll is a part of a point behind until the cursor moves; `seen` has the real one)
                    let off = (0..2).map(|d| (a.scroll[d] - b.scroll[d]).abs()).fold(0.0, f32::max);
                    if n + 1 >= count && exact {
                        assert!(off < 1.0, "round {round}: the scroll, {:?} and {:?}\n{}", a.scroll, b.scroll, last());
                    }
                    if n > count {
                        assert_eq!(a.cursor, b.cursor, "round {round}: the cursor\n{}", last());
                        // in the other rounds a scroll may end a little elsewhere, when a line turned out taller than reckoned
                        // on the way: both go on from the same place
                        if !exact && off > 0.0 {
                            assert!(off < 60.0, "round {round}: the scroll, {:?} and {:?}\n{}", a.scroll, b.scroll, last());
                            elsewhere += 1;
                            let scroll = a.scroll;
                            for (_, ctx, app) in &mut both {
                                for big in app.large.values_mut() {
                                    ctx.fonts_mut(|f| big.learn_all(f, &app.s.tabs[0].text));
                                }
                                (app.s.tabs[0].scroll, app.s.tabs[0].restore_view) = (scroll, true);
                            }
                            continue;
                        }
                        let other = shown[0].iter().zip(&shown[1]).find(|(a, b)| a != b);
                        assert!(shown[0] == shown[1], "round {round}: what is shown\n{}\n{other:#?}", last());
                    }
                }
            }
        }
        assert!(elsewhere <= ROUNDS * STEPS / 100, "{elsewhere} times another scroll");
    }

    /// Shift with the mouse makes the selection reach to where it clicks, also far away, and Ctrl+A takes everything: what is
    /// selected, copied, cut, pasted and brought back is the same in both editors.
    #[test]
    fn everything_or_a_far_part_of_a_large_file_is_selected_as_in_a_small_one() {
        let text: String = (0..300).map(|n| format!("Day {n}: the early train, 日本 🦊, then the path.\n")).collect();
        let all = text.chars().count();
        let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
        let did = [false, true].map(|large| {
            let d = Scratch::new(&format!("shift-{large}"));
            let ctx = egui::Context::default();
            let mut s = Session::restore(d.store().load());
            s.set_text(0, text.clone());
            let id = s.tabs[0].id;
            let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
            if large {
                app.large.insert(id, large::Editor::new(&text, None));
            }
            let mut time = 1.0;
            let mut did = vec![];
            app.focus_editor = true;
            later(&ctx, &mut app, &mut time, vec![]);
            let (near, far) = (app.text_rect.min + vec2(150.0, 40.0), app.text_rect.min + vec2(260.0, 400.0));
            let click = |at, m| {
                let (down, up) = (press(at, egui::PointerButton::Primary, true), press(at, egui::PointerButton::Primary, false));
                [vec![egui::Event::ModifiersChanged(m), egui::Event::PointerMoved(at)], vec![down], vec![up]]
            };
            let mut input = [click(near, Modifiers::NONE), click(far, Modifiers::SHIFT), click(near, Modifiers::SHIFT)].concat();
            // (the anchor stays when the other end is out of view by now)
            input.extend([vec![egui::Event::ModifiersChanged(Modifiers::NONE)], wheel(near, -3000.0), vec![], vec![], vec![]]);
            input.extend(click(far, Modifiers::SHIFT));
            input.extend([vec![egui::Event::ModifiersChanged(Modifiers::NONE)], vec![egui::Event::Copy], vec![key(Key::A, ctrl)]]);
            input.extend([vec![egui::Event::Cut], vec![egui::Event::Paste("日本\n".into())], vec![key(Key::A, ctrl)]]);
            input.extend([vec![key(Key::ArrowLeft, Modifiers::NONE)]]);
            // (where the cursor was is a step of Undo, too)
            input.extend(vec![vec![key(Key::Z, ctrl)]; 6]);
            for events in input {
                let mut out = later(&ctx, &mut app, &mut time, events);
                let commands = std::mem::take(&mut out.platform_output.commands);
                later(&ctx, &mut app, &mut time, vec![]);
                let t = &app.s.tabs[0];
                did.push((t.cursor, t.text.clone(), format!("{commands:?}")));
            }
            did
        });
        for (n, (a, b)) in did[0].iter().zip(&did[1]).enumerate() {
            assert!(a == b, "step {n}: {:?} and {:?}", a.0, b.0);
        }
        let far = did[1].iter().map(|d| d.0[0].abs_diff(d.0[1])).filter(|n| *n < all).max().unwrap();
        assert!(far > 2000 && did[1].iter().any(|d| d.0 == [all, 0]), "{far}");
        assert!(did[1].iter().any(|d| d.1.is_empty()) && did[1].last().unwrap().1 == text, "cut, and back again");
    }

    /// A frame of a window with a large text in it, half a second after the last one (so that each is a step of Undo).
    fn later(ctx: &egui::Context, app: &mut App, time: &mut f64, events: Vec<egui::Event>) -> egui::FullOutput {
        *time += 1.5;
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0)));
        let mut out =
            ctx.run_ui(egui::RawInput { screen_rect, focused: true, time: Some(*time), events, ..Default::default() }, |ui| app.draw(ui));
        out.textures_delta.clear();
        out
    }

    /// A text that grows large while it is typed in goes over to the other editor with its cursor and every step of Undo and
    /// Redo, and not while a word is being composed or something is selected. Each step brings back its text to the letter.
    #[test]
    fn a_text_that_grows_large_keeps_its_cursor_and_its_steps() {
        let d = Scratch::new("grows-large");
        let ctx = egui::Context::default();
        let mut s = Session::restore(d.store().load());
        let start = "Fähre um 7 🦊, then the path along the cliffs.\n".repeat(large::LARGE / 49);
        let start = start[..start.floor_char_boundary(large::LARGE - 12)].to_string();
        let middle = start[..start.floor_char_boundary(start.len() / 2)].chars().count();
        s.set_text(0, start.clone());
        (s.tabs[0].cursor, s.tabs[0].restore_view) = ([middle; 2], true);
        let id = s.tabs[0].id;
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        let mut time = 1.0;
        app.focus_editor = true;
        for _ in 0..3 {
            later(&ctx, &mut app, &mut time, vec![]);
        }
        let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
        let mut steps = vec![start];
        let mut large = vec![];
        for word in ["one ", "twö ", "3 🦊", "four", "five"] {
            later(&ctx, &mut app, &mut time, vec![egui::Event::Text(word.into())]);
            later(&ctx, &mut app, &mut time, vec![]);
            steps.push(app.s.tabs[0].text.clone());
            large.push(app.large.contains_key(&id));
        }
        assert_eq!(large, [false, false, true, true, true], "over at the third word");
        let left = TextEdit::load_state(&ctx, egui::Id::unique(("notes-editor", id))).unwrap().undoer();
        assert!(!left.has_undo(&Default::default()), "egui keeps no copies of the text");
        assert_eq!(app.s.tabs[0].cursor, [middle + 19; 2], "every word went to the cursor");
        for _ in 0..2 {
            for want in steps.iter().rev().skip(1) {
                later(&ctx, &mut app, &mut time, vec![key(Key::Z, ctrl)]);
                assert!(app.s.tabs[0].text == *want, "Undo");
            }
            for want in &steps[1..] {
                later(&ctx, &mut app, &mut time, vec![key(Key::Y, ctrl)]);
                assert!(app.s.tabs[0].text == *want, "Redo");
            }
        }
    }

    /// A word being composed by an input method stays in the editor it was begun in, though the text grows large with it.
    #[test]
    fn a_word_being_composed_is_finished_before_the_editor_changes() {
        let d = Scratch::new("composed-large");
        let ctx = egui::Context::default();
        let mut s = Session::restore(d.store().load());
        let start = "a line\n".repeat(large::LARGE / 7);
        s.set_text(0, start.clone());
        let id = s.tabs[0].id;
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        app.focus_editor = true;
        let mut time = 1.0;
        let ime = |e| vec![egui::Event::Ime(e)];
        later(&ctx, &mut app, &mut time, vec![]);
        for text in ["に", "にほん", "日本"] {
            later(&ctx, &mut app, &mut time, ime(egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None }));
            later(&ctx, &mut app, &mut time, vec![]);
            assert_eq!(app.s.tabs[0].text, format!("{text}{start}"));
            assert!(app.s.tabs[0].text.len() >= large::LARGE && !app.large.contains_key(&id), "not while composing");
        }
        later(&ctx, &mut app, &mut time, ime(egui::ImeEvent::Commit("日本".into())));
        later(&ctx, &mut app, &mut time, vec![egui::Event::Text("x".into())]);
        assert!(app.large.contains_key(&id) && app.s.tabs[0].text == format!("日本x{start}"));
    }

    /// Scrolling up a large file, what is in view moves as far as the wheel turns, though the lines that come near the view turn
    /// out taller or shorter than they were reckoned.
    #[test]
    fn a_large_file_scrolls_evenly_over_lines_only_reckoned() {
        let d = Scratch::new("even-scroll");
        let ctx = egui::Context::default();
        // (letters that stand closer together in a word than each alone)
        let words = ["AVATAR", "WAVY", "To", "VAT", "LT", "Yo.", "AWAY", "the", "日本語の文章", "「はい」、"];
        let mut dice = Dice(5);
        let text: String =
            (0..400).map(|n| format!("{n} {}\n", (0..250).map(|_| *dice.pick(&words)).collect::<Vec<_>>().join(" "))).collect();
        let mut s = Session::restore(d.store().load());
        s.set_text(0, text.clone());
        (s.tabs[0].cursor, s.tabs[0].restore_view) = ([0; 2], true);
        let id = s.tabs[0].id;
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        app.large.insert(id, large::Editor::new(&text, None));
        let mut time = 1.0;
        later(&ctx, &mut app, &mut time, vec![]);
        app.s.tabs[0].scroll = [0.0, 30_000.0];
        app.s.tabs[0].restore_view = true;
        // the first row of each line in view, and how far down it is
        let heads = |app: &App, out: &egui::FullOutput| -> HashMap<String, f32> {
            let rows = seen(app, out).into_iter().filter_map(|r| {
                let (at, t) = r.strip_prefix('[')?.split_once("] ")?;
                let head = t.split(' ').next().filter(|n| n.parse::<u32>().is_ok())?;
                Some((head.to_string(), at.split(' ').nth(1)?.parse().ok()?))
            });
            rows.collect()
        };
        let mut rest = |app: &mut App, events| {
            ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
            let mut out = later(&ctx, app, &mut time, events);
            let mut at_once = 0;
            for n in 0..12 {
                out = later(&ctx, app, &mut time, vec![]);
                at_once += usize::from(n > 6 && out.viewport_output[&egui::ViewportId::ROOT].repaint_delay.is_zero());
            }
            assert!(at_once < 5, "nothing is drawn while nothing happens");
            heads(app, &out)
        };
        let mut before = rest(&mut app, vec![]);
        let mut height = app.s.tabs[0].scroll[1];
        let mut otherwise = 0;
        for _ in 0..40 {
            let turned = wheel(app.text_rect.center(), 300.0);
            let after = rest(&mut app, turned);
            let moved: Vec<f32> = before.iter().filter_map(|(n, y)| Some(after.get(n)? - y)).collect();
            assert!(!moved.is_empty() && moved.iter().all(|m| (m - 300.0).abs() < 1.5), "{moved:?}");
            otherwise += usize::from((height - app.s.tabs[0].scroll[1] - 300.0).abs() > 2.0);
            (before, height) = (after, app.s.tabs[0].scroll[1]);
        }
        // (or this tests nothing)
        assert!(otherwise > 2, "{otherwise}");
    }

    /// Where a line wraps, a cursor is at the one row's end or at the next one's beginning. When an input method takes letters away
    /// before the cursor just there, it is where egui's text box has it.
    #[test]
    fn a_cursor_where_a_line_wraps_is_drawn_where_it_was_before() {
        // (words so long that one with two letters less still does not fit on the row above)
        let text = "Donaudampfschifffahrtsgesellschaft ".repeat(25);
        let carets = [false, true].map(|large| {
            let d = Scratch::new(&format!("wraps-{large}"));
            let ctx = egui::Context::default();
            let mut app = App::new(&ctx, d.store(), Session::restore(d.store().load()), notes_lib(&d), None);
            let id = app.s.tabs[0].id;
            let mut time = 1.0;
            let mut carets = vec![];
            for at in 150..400 {
                app.s.set_text(0, text.clone());
                (app.s.tabs[0].cursor, app.s.tabs[0].restore_view, app.focus_editor) = ([at; 2], true, true);
                if large && app.large.is_empty() {
                    app.large.insert(id, large::Editor::new(&text, None));
                }
                later(&ctx, &mut app, &mut time, vec![]);
                let delete = egui::ImeEvent::DeleteSurrounding { before_chars: 2, after_chars: 0 };
                let out = later(&ctx, &mut app, &mut time, vec![egui::Event::Ime(delete)]);
                carets.push(out.platform_output.ime.map(|i| (at, i.cursor_rect.min.round())));
            }
            carets
        });
        assert!(carets[0].iter().all(|c| c.is_some()));
        assert_eq!(carets[0], carets[1]);
    }

    /// A large file comes back after a restart where it was left, follows what changes it elsewhere, and its editor goes with it.
    #[test]
    fn a_large_file_comes_back_where_it_was_and_follows_other_changes() {
        let d = Scratch::new("large-back");
        let ctx = egui::Context::default();
        let file = d.0.join("log.txt");
        let text: String = (0..20_000).map(|n| format!("Day {n}: the early train, 日本, then the path.\n")).collect();
        std::fs::write(&file, &text).unwrap();
        let mut s = Session::restore(d.store().load());
        s.open(&file).unwrap();
        let i = s.active;
        (s.tabs[i].cursor, s.tabs[i].scroll, s.tabs[i].restore_view) = ([400_000, 399_990], [0.0, 150_000.0], true);
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        let mut time = 1.0;
        for _ in 0..4 {
            later(&ctx, &mut app, &mut time, vec![]);
        }
        let t = &app.s.tabs[i];
        assert!(text.len() >= large::LARGE && app.large.contains_key(&t.id) && t.text == text && !t.dirty, "opened and untouched");
        assert_eq!((t.cursor, t.scroll), ([400_000, 399_990], [0.0, 150_000.0]));
        // the text becomes another one (Reload, Replace all): the next letter goes into that one
        let id = t.id;
        app.s.set_text(i, text.replace("train", "ship"));
        app.focus_editor = true;
        later(&ctx, &mut app, &mut time, vec![]);
        later(&ctx, &mut app, &mut time, vec![egui::Event::Text("X".into())]);
        let mut want: Vec<char> = text.replace("train", "ship").chars().collect();
        want.splice(399_990..400_000, ['X']);
        assert!(app.s.tabs[i].text.chars().eq(want), "typed over what was selected, in the new text");
        app.s.close(i, Instant::now());
        later(&ctx, &mut app, &mut time, vec![]);
        assert!(app.large.contains_key(&id), "Undo may bring the tab back");
        app.s.finish_close();
        later(&ctx, &mut app, &mut time, vec![]);
        assert!(app.large.is_empty(), "nothing of it is kept");
    }

    /// What a screen reader asks for in a large file: to select (in view and far from it), to put a text in the selection's place,
    /// and to put another text in the place of all of it.
    #[test]
    fn a_screen_reader_selects_and_writes_in_a_large_file() {
        use egui::accesskit::{Action, ActionData, ActionRequest, Role, TextPosition, TextSelection, TreeId};
        let d = Scratch::new("large-reader");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut s = Session::restore(d.store().load());
        // (the last line is longer than a run can be)
        let text: String =
            (0..15_000).map(|n| format!("Day {n}: 日本, then the path along the cliffs.\n")).collect::<String>() + &"long ".repeat(300);
        s.set_text(0, text.clone());
        let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
        let mut time = 1.0;
        app.focus_editor = true;
        let mut out = later(&ctx, &mut app, &mut time, vec![]);
        let all = text.chars().count();
        for (from, to) in [(3, 20), (250_000, 250_100), (all, all - 700), (all - 1000, all - 1245), (0, all)] {
            let (target_node, selection) = {
                let nodes: HashMap<_, _> =
                    out.platform_output.accesskit_update.as_ref().unwrap().nodes.iter().map(|(id, n)| (*id, n)).collect();
                let (id, editor) = nodes.iter().find(|(_, n)| n.role() == Role::MultilineTextInput).unwrap();
                let position = |at: usize| {
                    let mut begin = 0;
                    for id in editor.children() {
                        let len = nodes[id].character_lengths().len();
                        if at < begin + len || begin + len == all {
                            return TextPosition { node: *id, character_index: at - begin };
                        }
                        begin += len;
                    }
                    unreachable!()
                };
                (*id, TextSelection { anchor: position(from), focus: position(to) })
            };
            let data = Some(ActionData::SetTextSelection(selection));
            let ask = ActionRequest { action: Action::SetTextSelection, target_tree: TreeId::ROOT, target_node, data };
            out = later(&ctx, &mut app, &mut time, vec![egui::Event::AccessKitActionRequest(ask)]);
            assert_eq!(app.s.tabs[0].cursor, [to, from]);
            let told = told(&app, &out);
            assert!(told[told.len() - 2].ends_with(&format!("selected Some([{from}, {to}])")), "{}", told[told.len() - 2]);
            out = later(&ctx, &mut app, &mut time, vec![]);
            for (action, want) in [(Action::ReplaceSelectedText, "new 🦊"), (Action::SetValue, "all of it")] {
                let data = Some(ActionData::Value(want.into()));
                let ask = ActionRequest { action, target_tree: TreeId::ROOT, target_node, data };
                later(&ctx, &mut app, &mut time, vec![egui::Event::AccessKitActionRequest(ask)]);
                let (a, b) = (from.min(to), from.max(to));
                let chars = |r: std::ops::Range<usize>| text.chars().skip(r.start).take(r.len()).collect::<String>();
                let want = if action == Action::SetValue { want.into() } else { chars(0..a) + want + &chars(b..all) };
                assert!(app.s.tabs[0].text == want, "{action:?}");
                let ctrl = Modifiers::COMMAND | Modifiers::CTRL;
                later(&ctx, &mut app, &mut time, vec![]);
                out = later(&ctx, &mut app, &mut time, vec![key(Key::Z, ctrl)]);
                assert!(app.s.tabs[0].text == text, "Undo after {action:?}");
            }
        }
    }

    /// How long the window takes for a letter typed in the middle of a large file, from the key to the triangles for the graphics
    /// card, and the memory it takes (docs/BUILDING.md says how it is run). A measurement that only prints: it is no part of
    /// `cargo test`. "long lines" are paragraphs that wrap; the screen reader and Find make more work of a letter.
    #[test]
    #[ignore = "a measurement: cargo test --release -- --ignored --nocapture typing_in_a_large_file"]
    fn typing_in_a_large_file() {
        for (size, name, per_line) in [(1_000_000, "1 MB", 1), (5_000_000, "5 MB", 1), (5_000_000, "5 MB, long lines", 20)] {
            let d = Scratch::new("typing");
            let ctx = egui::Context::default();
            // (no two lines alike: egui lays out a line it has already only once)
            let sentence = |n| format!("Day {n}: the early train, then the path along the cliffs as far as the lighthouse.");
            let end = |n| if n % per_line == per_line - 1 { "\n" } else { " " };
            let text: String = (0..size / (sentence(10_000).len() + 1)).map(|n| sentence(n) + end(n)).collect();
            let mut s = Session::restore(d.store().load());
            s.set_text(0, text);
            s.tabs[0].cursor = [size / 2; 2];
            s.tabs[0].restore_view = true;
            let mut app = App::new(&ctx, d.store(), s, notes_lib(&d), None);
            let step = |app: &mut App, events: Vec<egui::Event>| {
                let start = Instant::now();
                let out = frame(&ctx, app, events);
                ctx.tessellate(out.shapes, out.pixels_per_point);
                start.elapsed()
            };
            println!("{name}, opened: {:.1?}", step(&mut app, vec![]));
            step(&mut app, vec![]);
            let measure = |app: &mut App, what: &str, letter: Option<&str>| {
                let mut took: Vec<_> =
                    (0..40).map(|_| step(app, letter.map(|l| egui::Event::Text(l.into())).into_iter().collect())).collect();
                took.sort();
                println!("{name}, {what}: {:.1?} at best, {:.1?} in the middle, {:.1?} at worst", took[0], took[20], took[39]);
            };
            measure(&mut app, "nothing typed", None);
            measure(&mut app, "a letter typed", Some("x"));
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            for l in status.lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM")) {
                println!("{name}, memory {l}");
            }
            app.find = None;
            app.open_find(false);
            app.find.as_mut().unwrap().query = "lighthouse".into();
            app.find.as_mut().unwrap().focus = false;
            measure(&mut app, "a letter typed, Find open", Some("x"));
            app.find = None;
            ctx.enable_accesskit();
            step(&mut app, vec![]);
            measure(&mut app, "nothing typed, with a screen reader", None);
            measure(&mut app, "a letter typed, with a screen reader", Some("x"));
        }
    }
}
