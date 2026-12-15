//! Notes, Yggdrasil's notepad, after Windows 11's Notepad: tabs of plain text, every one kept on disk as you type, saved to a
//! file or not, named or untitled (cache.rs). Closing the window never asks to save: the tabs come back after closing, a
//! restart, logging off and on, an update or a crash. Paste is always plain text (clean.rs). There is one window: starting
//! Notes again, or opening a file with it, brings that window to the front with the file in a tab (instance.rs). Markdown
//! files open formatted (page.rs, md.rs); Ctrl+E switches a tab between that page and its text. The sidebar (sidebar.rs,
//! library.rs) lists Pinned, Recent and the folders of `~/Documents/Notes`; notes in that folder are saved as they are typed.
//!
//! Light: nothing runs while nothing changes. The window is drawn on input only; the cache is written by a thread of its own
//! half a second after the last change (and at least every two seconds while changes keep coming); besides that only the Undo
//! bar's and a message's end wake it.

mod cache;
mod clean;
mod files;
mod find;
mod highlight;
mod instance;
mod library;
mod md;
mod page;
mod session;
mod sidebar;

use cache::Store;
use eframe::egui::{
    self,
    text::{ByteIndex, CCursor, CCursorRange, LayoutJob, LayoutSection, TextFormat},
    vec2, Align, Align2, Button, CornerRadius, FontFamily, FontId, Frame, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Sense,
    TextEdit, ViewportCommand,
};
use session::{Notice, Session, DEFAULT_FONT_SIZE};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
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
/// How long a message (Saved, a file that could not be opened) stays in the status bar.
const NOTE_FOR: Duration = Duration::from_secs(4);
/// A tab's title in the strip, at most this long.
const TAB_CHARS: usize = 22;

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

struct App {
    s: Session,
    /// Recent, the pins and the Notes folder (library.rs), and the sidebar that shows them.
    lib: library::Library,
    side: sidebar::Sidebar,
    saver: Saver,
    _instance: Option<instance::Guard>,
    /// Where the text (or the formatted page) was drawn last frame: Find's box sits at its top right.
    text_rect: egui::Rect,
    /// Files other starts of Notes handed over, one list per start.
    inbox: Arc<Mutex<Vec<Vec<PathBuf>>>>,
    picked: Arc<Mutex<Option<Picked>>>,
    picking: bool,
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
    /// The formatted page of a tab: its id, the text's generation it was made from, and its blocks.
    page: Option<(u64, u64, Vec<md::Block>)>,
    /// The heading a link asked for, and until when the page keeps scrolling to it (pictures load a moment after the page and
    /// push it down).
    anchor: Option<String>,
    anchor_until: Option<Instant>,
    /// The tabs links were followed from, the last one last (Alt+Left goes back to it).
    back: Vec<u64>,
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
            seen_rev: s.rev(),
            s,
            lib,
            side: sidebar::Sidebar::new(false),
            _instance: instance,
            inbox,
            text_rect: egui::Rect::NOTHING,
            picked: Arc::default(),
            picking: false,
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
            page: None,
            anchor: None,
            anchor_until: None,
            back: Vec::new(),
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

    fn open(&mut self, path: &Path) {
        match self.s.open(path) {
            Ok(()) => {
                self.focus_editor = true;
                self.remember(path);
            }
            Err(e) => self.say(e),
        }
    }

    /// A file opened (or saved) here goes first in the sidebar's Recent.
    fn remember(&mut self, path: &Path) {
        if path.is_file() {
            if let Err(e) = self.lib.opened(path, sidebar::now_secs()) {
                self.say(format!("The sidebar's list could not be kept: {e}"));
            }
            self.side.stale = true;
        }
    }

    fn save_to(&mut self, i: usize, path: PathBuf) {
        let t = &self.s.tabs[i];
        match files::write(&path, &t.text, t.crlf, t.bom) {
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
        let (slot, ctx) = (self.picked.clone(), ctx.clone());
        std::thread::spawn(move || {
            let answer = match &save {
                Some((id, name, folder)) => files::choose(Some((name, folder.as_deref()))).map(|p| match p.into_iter().next() {
                    Some(p) => Picked::SaveAs(*id, p),
                    None => Picked::Open(vec![]),
                }),
                None => files::choose(None).map(Picked::Open),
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
                self.open(&f);
            }
            ctx.send_viewport_cmd(ViewportCommand::Focus);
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
            Picked::Failed(e) => self.say(e),
        }
    }

    fn keys(&self, ctx: &egui::Context) -> Vec<Act> {
        let (cmd, cs, ctrl) = (Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::CTRL);
        let active = self.s.active;
        let find_open = self.find.is_some();
        let can_go_back = !self.back.is_empty();
        let mut acts: Vec<Act> = ctx.input_mut(|i| {
            // the ones with Shift (or Alt) first: Ctrl+S would also take Ctrl+Shift+S
            [
                (find_open && i.consume_key(ctrl | Modifiers::ALT, Key::Enter), Act::ReplaceAll),
                (i.consume_key(cs, Key::S), Act::SaveAs),
                (i.consume_key(cs, Key::T), Act::Reopen),
                (i.consume_key(cs, Key::W), Act::CloseWindow),
                (i.consume_key(cs, Key::L), Act::Sidebar),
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
                (can_go_back && i.consume_key(Modifiers::ALT, Key::ArrowLeft), Act::Back),
                (i.consume_key(Modifiers::NONE, Key::F5), Act::Reread),
                (find_open && i.consume_key(Modifiers::NONE, Key::Escape), Act::CloseFind),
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
                self.settle_tab(t);
                self.s.close(t, now);
                self.focus_editor = true;
            }
            Act::Activate(t) => {
                self.s.activate(t);
                self.focus_editor = true;
            }
            Act::Cycle(forward) => {
                self.s.cycle(forward);
                self.focus_editor = true;
            }
            Act::Reopen => self.focus_editor |= self.s.undo_close(),
            Act::Open => self.pick(ctx, None),
            Act::Save => match self.s.tabs[i].path.clone() {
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
                self.say("Replace works in the text: Ctrl+E shows the page again");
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
            Act::ToggleView => {
                self.s.toggle_formatted(i);
                self.focus_editor = !self.s.tabs[i].formatted;
                if let Some(f) = &mut self.find {
                    // the matches are counted again in the view now shown
                    (f.key, f.current, f.page_hits, f.jump) = (None, 0, 0, true);
                }
            }
            Act::Back => {
                while let Some(id) = self.back.pop() {
                    if let Some(t) = self.s.tabs.iter().position(|t| t.id == id) {
                        self.s.activate(t);
                        break;
                    }
                }
            }
            Act::Reread => self.s.check_files(),
            Act::Sidebar => {
                self.side.open = !self.side.open;
                self.side.stale = true;
                if let Err(e) = self.lib.set_open(self.side.open) {
                    self.say(format!("The sidebar's list could not be kept: {e}"));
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
            page::Target::File(p, _) => page::open_external(&p.to_string_lossy()),
            page::Target::Missing(p) => self.say(format!("Not found: {p}")),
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
        self.say(format!("{n} replaced"));
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        ctx.input_mut(|i| clean::clean_events(&mut i.events));
        for a in self.keys(&ctx) {
            self.act(&ctx, a, now);
        }
        self.intake(&ctx);
        // files dropped on the window open in tabs
        let dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        for p in dropped {
            self.open(&p);
        }
        if let Some(e) = self.saver.failed() {
            self.s.rewrite_all();
            self.say(format!("The tabs could not be kept on disk: {e}"));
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
        self.tab_strip(ui, &pal, &mut acts);
        self.menu_bar(ui, &pal, &mut acts);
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
        self.editor(ui, &pal);
        // Find's box over the text's top right corner, drawn after the text so it lies on top
        let mut acts = vec![];
        self.find_box(&ctx, &pal, &mut acts);
        if !acts.is_empty() {
            for a in acts {
                self.act(&ctx, a, now);
            }
            ctx.request_repaint();
        }
        let answer = self.dialog(&ctx, &pal);
        if !answer.is_empty() {
            for a in answer {
                self.side_act(a);
            }
            ctx.request_repaint();
        }
        chrome::outline(&ctx, &pal);
        self.window_title(&ctx);
        self.schedule(&ctx, now);
    }

    fn tab_strip(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let strip = Frame::new().fill(pal.strip).inner_margin(Margin { left: 8, right: 8, top: 5, bottom: 0 });
        egui::Panel::top("tabs").frame(strip).show(ui, |ui| {
            ui.horizontal(|ui| {
                let room = (ui.available_width() - chrome::controls_width() - 40.0).max(80.0);
                ScrollArea::horizontal()
                    .id_salt("tab-strip")
                    .max_width(room)
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (i, t) in self.s.tabs.iter().enumerate() {
                                tab_button(ui, pal, t, i == self.s.active, i, acts);
                            }
                            let plus = ui.add(Button::new(RichText::new("+").size(17.0)).frame(false));
                            if plus.on_hover_text("New tab (Ctrl+T)").accessible_name("New tab").clicked() {
                                acts.push(Act::New);
                            }
                        });
                    });
                chrome::drag_area(ui, ui.available_width() - chrome::controls_width());
                chrome::window_controls(ui, pal);
            });
        });
    }

    fn menu_bar(&self, ui: &mut egui::Ui, pal: &Palette, acts: &mut Vec<Act>) {
        let (active, wrap, mono, closed) = (self.s.active, self.s.wrap, self.s.mono, self.s.closed.is_some());
        let t = &self.s.tabs[active];
        let formatted = t.formatted;
        // the switch shows on Markdown tabs (and on any tab shown formatted), as plain text has no other look
        let switch = formatted || t.path.as_deref().is_some_and(page::is_markdown);
        let back = !self.back.is_empty();
        let side_open = self.side.open;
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
                            let src = ui.add(Button::selectable(!formatted, "Source"));
                            if src.on_hover_text("The text itself, to read and edit (Ctrl+E switches)").clicked() && formatted {
                                acts.push(Act::ToggleView);
                            }
                            let page = ui.add(Button::selectable(formatted, "Formatted"));
                            if page.on_hover_text("The page as it is meant to look (Ctrl+E switches)").clicked() && !formatted {
                                acts.push(Act::ToggleView);
                            }
                        });
                    }
                    if back && ui.button("‹ Back").on_hover_text("The tab before the link (Alt+Left)").accessible_name("Back").clicked() {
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
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, pal.amber);
                match n {
                    Notice::Changed => {
                        ui.label(format!("{name} was changed by another program since your edits here."));
                        if ui.button("Keep mine").on_hover_text("Keep this text; saving writes it over the file").clicked() {
                            acts.push(Act::KeepMine);
                        }
                        if ui.button("Reload").on_hover_text("Show the file as it is now; the edits here go").clicked() {
                            acts.push(Act::Reload);
                        }
                    }
                    Notice::Missing => {
                        ui.label(format!("{name} is no longer there. The text is kept here, and saving writes the file again."));
                        if ui.button("OK").clicked() {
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
    /// Replace All. Every button is named for screen readers, and every one is reached with Tab.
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
                    let (glyph, name) =
                        if f.replace { (Glyph::ChevronDown, "Hide replace") } else { (Glyph::ChevronRight, "Show replace") };
                    if widgets::icon_button(ui, pal, glyph, name, "Toggle Replace (Ctrl+H)").clicked() {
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
                            if ui.button("Replace All").on_hover_text("Replace All (Ctrl+Alt+Enter)").clicked() {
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
        egui::Panel::bottom("status").frame(Frame::new().fill(pal.strip).inner_margin(Margin::symmetric(14, 4))).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(small(format!("Ln {line}, Col {col}")));
                ui.separator();
                ui.label(small(if selected > 0 {
                    format!("{} of {} characters", group(selected), group(total))
                } else {
                    format!("{} characters", group(total))
                }));
                if let Some((n, _)) = &self.note {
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
                    ui.label(small(format!("{:.0} %", self.s.font_size / DEFAULT_FONT_SIZE * 100.0)));
                });
            });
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

    fn editor(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let ctx = ui.ctx().clone();
        let font = FontId::new(self.s.font_size, if self.s.mono { FontFamily::Monospace } else { FontFamily::Proportional });
        let wrap = self.s.wrap;
        let i = self.s.active;
        if self.s.tabs[i].formatted {
            self.focus_editor = false;
            self.page_view(ui, pal);
            return;
        }
        let name = self.s.tabs[i].title();
        let tab = &mut self.s.tabs[i];
        let id = egui::Id::unique(("notes-editor", tab.id));
        let restore = std::mem::take(&mut tab.restore_view);
        let (hits, current, jump): (&[find::Match], usize, bool) = match &mut self.find {
            Some(f) if f.key.as_ref().is_some_and(|k| k.0 == tab.id) => (&f.hits, f.current, std::mem::take(&mut f.jump)),
            _ => (&[], 0, false),
        };
        let target = hits.get(current).filter(|_| jump).map(|m| m.chars.clone());
        if restore || target.is_some() {
            let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
            let range = match &target {
                Some(r) => CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end)),
                None => CCursorRange { primary: CCursor::new(tab.cursor[0]), secondary: CCursor::new(tab.cursor[1]), h_pos: None },
            };
            state.cursor.set_char_range(Some(range));
            TextEdit::store_state(&ctx, id, state);
        }
        if std::mem::take(&mut self.focus_editor) {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let mut changed = false;
        let mut cursor = tab.cursor;
        let mut scroll = tab.scroll;
        let shown = egui::CentralPanel::default().frame(Frame::new().fill(pal.field)).show(ui, |ui| {
            let size = ui.available_size();
            let area = if wrap { ScrollArea::vertical() } else { ScrollArea::both() };
            let mut area = area.id_salt(("notes-scroll", tab.id)).auto_shrink([false, false]);
            if restore {
                area = area.scroll_offset(vec2(tab.scroll[0], tab.scroll[1]));
            }
            let out = area.show(ui, |ui| {
                let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, width: f32| {
                    ui.fonts_mut(|f| {
                        f.layout_job(layout(buf.as_str(), &font, pal, if wrap { width } else { f32::INFINITY }, hits, current))
                    })
                };
                let edit = TextEdit::multiline(&mut tab.text)
                    .id(id)
                    .font(font.clone())
                    // the frame's own margin: a frame given to a text box replaces its margin
                    .frame(Frame::NONE.inner_margin(Margin::symmetric(16, 12)))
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
                edit
            });
            let edit = out.inner;
            let _ = edit.response.response.clone().accessible_name(format!("Text of {name}"));
            changed = edit.response.changed();
            if let Some(r) = edit.cursor_range {
                cursor = [r.primary.index.0, r.secondary.index.0];
            }
            let offset = out.state.clamped_offset();
            scroll = [offset.x, offset.y];
        });
        self.text_rect = shown.response.rect;
        if changed {
            self.s.edited(i);
        }
        self.s.view(i, cursor, scroll);
    }

    /// The formatted page of the tab in front (page.rs), made again from its text when the text changed. Its links are followed,
    /// and Find's matches on it counted.
    fn page_view(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let ctx = ui.ctx().clone();
        let t = &self.s.tabs[self.s.active];
        let (id, generation) = (t.id, t.generation);
        if !matches!(&self.page, Some((pid, g, _)) if (*pid, *g) == (id, generation)) {
            self.page = Some((id, generation, md::parse(&t.text)));
        }
        let blocks = self.page.as_ref().map(|p| p.2.as_slice()).unwrap_or_default();
        let (query, current, jump) = match &mut self.find {
            Some(f) => (f.query.clone(), f.current, std::mem::take(&mut f.jump)),
            None => (String::new(), 0, false),
        };
        let look = page::Look {
            pal,
            zoom: self.s.font_size / DEFAULT_FONT_SIZE,
            dir: t.path.as_deref().and_then(Path::parent),
            find: &query,
            current,
            jump,
        };
        let anchor = &mut self.anchor;
        let shown =
            egui::CentralPanel::default().frame(Frame::new().fill(pal.bg)).show(ui, |ui| page::show(ui, id, blocks, &look, anchor, false));
        self.text_rect = shown.response.rect;
        let out = shown.inner;
        if self.anchor.is_some() {
            let now = Instant::now();
            let until = *self.anchor_until.get_or_insert(now + Duration::from_millis(1500));
            if now >= until || ctx.input(|i| i.smooth_scroll_delta != egui::Vec2::ZERO || i.pointer.any_pressed()) {
                (self.anchor, self.anchor_until) = (None, None);
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        if let Some(f) = &mut self.find {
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
        if let Some(url) = out.clicked {
            self.follow(&url);
            ctx.request_repaint();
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
        if !self.held.is_empty() {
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

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.split_input(&mut raw.events);
    }

    /// Closing the window never asks: the tabs are written as they are (a closed tab's Undo ends with the window).
    fn on_exit(&mut self) {
        self.keep_notes(true, None);
        self.s.finish_close();
        if self.s.needs_write() {
            self.saver.send(self.s.take_job());
        }
        self.saver.finish();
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

/// A tab in the strip: its title (the tab), a dot while its text is not saved to a file, and its close button.
fn tab_button(ui: &mut egui::Ui, pal: &Palette, t: &session::Tab, active: bool, i: usize, acts: &mut Vec<Act>) {
    let title = t.title();
    let fill = if active { pal.bg } else { pal.strip };
    let shape = Frame::new().fill(fill).corner_radius(CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 });
    shape.inner_margin(Margin { left: 10, right: 4, top: 5, bottom: 5 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let text = RichText::new(short(&title, TAB_CHARS)).color(if active { pal.text } else { pal.dim });
        let hover = t.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Not saved to a file".into());
        let name = if t.unsaved() { format!("{title}, not saved") } else { title.clone() };
        let r = ui.add(Button::selectable(active, text).frame(false)).on_hover_text(hover).accessible_name(name);
        if r.clicked() {
            acts.push(Act::Activate(i));
        }
        if r.middle_clicked() {
            acts.push(Act::Close(i));
        }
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

/// The page's text laid out in the font, wrapped at `width` (infinite: not wrapped), Find's matches marked and the current one
/// in the accent. A match the text no longer has (it changed this frame) is left out.
fn layout(text: &str, font: &FontId, pal: &Palette, width: f32, hits: &[find::Match], current: usize) -> LayoutJob {
    let plain = TextFormat::simple(font.clone(), pal.text);
    let mut job = LayoutJob { text: text.to_owned(), keep_trailing_whitespace: true, ..Default::default() };
    job.wrap.max_width = width;
    let section = |r: std::ops::Range<usize>, format| LayoutSection {
        leading_space: 0.0,
        wrap_indent: 0.0,
        byte_range: ByteIndex(r.start)..ByteIndex(r.end),
        format,
    };
    let mut at = 0;
    for (n, m) in hits.iter().enumerate() {
        let r = m.bytes.clone();
        if r.start < at || r.end > text.len() || !text.is_char_boundary(r.start) || !text.is_char_boundary(r.end) {
            continue;
        }
        if r.start > at {
            job.sections.push(section(at..r.start, plain.clone()));
        }
        let format = if n == current {
            TextFormat { background: pal.accent, color: pal.on_accent(), ..plain.clone() }
        } else {
            TextFormat { background: pal.amber.gamma_multiply(0.45), ..plain.clone() }
        };
        job.sections.push(section(r.clone(), format));
        at = r.end;
    }
    if at < text.len() || job.sections.is_empty() {
        job.sections.push(section(at..text.len(), plain));
    }
    job
}

/// The line and column (from 1) of character `at`.
fn line_col(text: &str, at: usize) -> (usize, usize) {
    text.chars().take(at).fold((1, 1), |(l, c), ch| if ch == '\n' { (l + 1, 1) } else { (l, c + 1) })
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
    let run = eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| {
            yggdrasil_ui::fonts::install(&cc.egui_ctx);
            // the formatted page: pictures from the file's folder, and its own fonts with real bold and italic
            egui_extras::install_image_loaders(&cc.egui_ctx);
            yggdrasil_ui::fonts::set_extra(&cc.egui_ctx, page::doc_fonts);
            let mut app = App::new(&cc.egui_ctx, store, s, lib, first);
            app.side.open = side_open;
            for f in &files {
                app.open(f);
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
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 800.0))),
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
            "Replace All",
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
        for want in ["Tags", "New tag", "Red", "Orange", "Grey", "Errands"] {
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

    #[test]
    fn helpers() {
        assert_eq!(line_col("ab\ncd\n", 4), (2, 2));
        assert_eq!(line_col("", 0), (1, 1));
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(group(999), "999");
        assert_eq!(short("abcdef", 4), "abc…");
        assert_eq!(short("abcd", 4), "abcd");
    }
}
