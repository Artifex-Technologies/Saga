//! The sidebar, as iPad's Notes has it: a search box, Pinned, Recent and the folders of the Notes folder (library.rs), shown or
//! hidden with its button at the left of the menu bar or Ctrl+Shift+L. A note in a list opens in a tab with a click; right-click
//! pins it, renames it (a note in the Notes folder), moves it into a folder or takes it off Recent; dragging it onto a folder
//! moves it there. A note from outside the Notes folder is moved only after a question (Move, Copy instead or Cancel) that says
//! where it lives now.
//!
//! Notes in the Notes folder are saved as they are typed (with the tabs' own write, half a second after the last change); a note
//! made with New note is a real Markdown file at once and named from its first line once that line is done (or its tab is left).
//! Files anywhere else are saved with Ctrl+S as before.
//!
//! Light: the lists are read from the disk only when something changed them (a note opened, moved or made, the window back in
//! front, the sidebar opened), never every frame; the search reads the notes once per query.

use crate::library::{self, Library, Mode, Preview};
use crate::{files, App};
use eframe::egui::{self, vec2, Align, Button, CornerRadius, Frame, Key, Layout, Margin, RichText, ScrollArea, Sense, Stroke, TextEdit};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use yggdrasil_ui::theme::Palette;
use yggdrasil_ui::widgets::{self, Glyph};

/// The sidebar's width at first; it can be dragged between these.
const WIDTH: f32 = 270.0;
const WIDTH_RANGE: std::ops::RangeInclusive<f32> = 200.0..=440.0;

/// What a click in the sidebar or one of its questions asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Side {
    Open(PathBuf),
    NewNote,
    /// A folder's notes listed (again: hidden).
    Select(PathBuf),
    Pin(PathBuf, bool),
    /// Off Recent.
    Forget(PathBuf),
    AskClear,
    Clear,
    AskRename(PathBuf),
    Rename(PathBuf, String),
    AskFolder,
    NewFolder(PathBuf, String),
    /// A note into a folder: at once inside the Notes folder, else after the question.
    Move(PathBuf, PathBuf),
    /// The question's answer for a note from outside.
    Relocate(PathBuf, PathBuf, Mode),
    Cancel,
}

/// A question over the window.
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog {
    Rename {
        path: PathBuf,
        name: String,
        focus: bool,
    },
    NewFolder {
        parent: PathBuf,
        name: String,
        focus: bool,
    },
    Clear,
    /// A note from outside the Notes folder to be moved into `dest`.
    Outside {
        src: PathBuf,
        dest: PathBuf,
    },
}

/// A note being dragged onto a folder.
struct Dragged(PathBuf);

#[derive(Default)]
pub struct Sidebar {
    pub open: bool,
    pub query: String,
    /// The notes found for a query, and the query.
    found: Option<(String, Vec<PathBuf>)>,
    /// The folder whose notes are listed (and where New note and New folder put theirs).
    pub folder: Option<PathBuf>,
    folders: Vec<(PathBuf, usize)>,
    listed: Vec<PathBuf>,
    previews: HashMap<PathBuf, Preview>,
    /// The lists are to be read again before they are drawn.
    pub stale: bool,
    pub dialog: Option<Dialog>,
}

impl Sidebar {
    pub fn new(open: bool) -> Sidebar {
        Sidebar { open, stale: true, ..Sidebar::default() }
    }
}

/// Seconds since 1970.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// When, as iPad's list says it: the time today, "Yesterday", the weekday within the week, else the date (with the year when it
/// is not this one). In the system's own time zone.
pub fn when(t: i64, now: i64) -> String {
    fn local(t: i64) -> Option<libc::tm> {
        let tt: libc::time_t = t as libc::time_t;
        // SAFETY: a zeroed tm is a valid value to be filled in
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are valid for the call; localtime_r is the reentrant form
        let r = unsafe { libc::localtime_r(&tt, &mut tm) };
        (!r.is_null()).then_some(tm)
    }
    let (Some(a), Some(n)) = (local(t), local(now)) else { return String::new() };
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let days_ago = if a.tm_year == n.tm_year { n.tm_yday - a.tm_yday } else { ((now - t) / 86400 + 1) as i32 };
    if days_ago == 0 {
        let h = match a.tm_hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{h}:{:02} {}", a.tm_min, if a.tm_hour < 12 { "AM" } else { "PM" })
    } else if days_ago == 1 {
        "Yesterday".into()
    } else if (2..7).contains(&days_ago) {
        DAYS[a.tm_wday.rem_euclid(7) as usize].into()
    } else if a.tm_year == n.tm_year {
        format!("{} {}", MONTHS[a.tm_mon.rem_euclid(12) as usize], a.tm_mday)
    } else {
        format!("{} {}, {}", MONTHS[a.tm_mon.rem_euclid(12) as usize], a.tm_mday, a.tm_year + 1900)
    }
}

/// The button at the left of the menu bar that shows or hides the sidebar: a window with its left pane, drawn as lines.
pub fn toggle_button(ui: &mut egui::Ui, pal: &Palette, open: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 22.0), Sense::click());
    let name = if open { "Hide sidebar" } else { "Show sidebar" };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, name));
    let p = ui.painter();
    if resp.hovered() || open {
        p.rect_filled(rect, CornerRadius::same(4), if open { pal.select } else { pal.hover });
    }
    if resp.has_focus() {
        p.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
    }
    let r = egui::Rect::from_center_size(rect.center(), vec2(15.0, 11.0));
    let ink = Stroke::new(1.3, pal.text);
    p.rect_stroke(r, CornerRadius::same(2), ink, egui::StrokeKind::Middle);
    p.line_segment([egui::pos2(r.left() + 5.0, r.top()), egui::pos2(r.left() + 5.0, r.bottom())], ink);
    resp.on_hover_text(format!("{name} (Ctrl+Shift+L)"))
}

/// A note in a list: its name, and under it the date and its first line, as one button for screen readers. It can be dragged
/// onto a folder.
fn note_row(ui: &mut egui::Ui, pal: &Palette, path: &Path, p: &Preview, date: &str, current: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click_and_drag());
    let name = if p.first.is_empty() { format!("{}, {date}", p.title) } else { format!("{}, {date}, {}", p.title, p.first) };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, current, &name));
    resp.dnd_set_drag_payload(Dragged(path.to_path_buf()));
    let painter = ui.painter().with_clip_rect(rect.shrink(1.0));
    if current || resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), if current { pal.select } else { pal.hover });
    }
    if resp.has_focus() {
        painter.rect_stroke(rect.shrink(1.0), CornerRadius::same(6), Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
    }
    let (x, top) = (rect.left() + 10.0, rect.top() + 5.0);
    let title = egui::FontId::proportional(14.0);
    let small = egui::FontId::proportional(12.0);
    painter.text(egui::pos2(x, top), egui::Align2::LEFT_TOP, &p.title, title, pal.text);
    let sub = if p.first.is_empty() { date.to_string() } else { format!("{date}   {}", p.first) };
    painter.text(egui::pos2(x, top + 18.0), egui::Align2::LEFT_TOP, sub, small, pal.dim);
    resp.on_hover_text(path.display().to_string())
}

/// A folder of the Notes folder: its name, indented by how deep it lies; a note dropped on it moves there.
fn folder_row(ui: &mut egui::Ui, pal: &Palette, name: &str, depth: usize, selected: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("Folder {name}")));
    let dropping = resp.dnd_hover_payload::<Dragged>().is_some();
    let painter = ui.painter().with_clip_rect(rect);
    if selected || resp.hovered() || dropping {
        painter.rect_filled(rect, CornerRadius::same(6), if selected { pal.select } else { pal.hover });
    }
    if dropping || resp.has_focus() {
        painter.rect_stroke(rect.shrink(1.0), CornerRadius::same(6), Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
    }
    let x = rect.left() + 10.0 + depth as f32 * 14.0;
    // a folder drawn as lines: its tab and its body
    let c = egui::pos2(x + 7.0, rect.center().y);
    let ink = Stroke::new(1.2, pal.dim);
    let body = egui::Rect::from_min_size(egui::pos2(c.x - 7.0, c.y - 4.0), vec2(14.0, 9.0));
    painter.rect_stroke(body, CornerRadius::same(1), ink, egui::StrokeKind::Middle);
    painter.line_segment([egui::pos2(c.x - 7.0, c.y - 4.0), egui::pos2(c.x - 6.0, c.y - 6.0)], ink);
    painter.line_segment([egui::pos2(c.x - 6.0, c.y - 6.0), egui::pos2(c.x - 1.0, c.y - 6.0)], ink);
    painter.line_segment([egui::pos2(c.x - 1.0, c.y - 6.0), egui::pos2(c.x, c.y - 4.0)], ink);
    painter.text(egui::pos2(x + 20.0, rect.center().y), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), pal.text);
    resp.on_hover_text("Click to list its notes; drop a note here to move it here")
}

fn heading(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.5).strong().color(pal.dim));
}

impl App {
    /// The lists read again from the disk: files no longer there drop off, the folders, the chosen folder's notes, and each
    /// listed note's name and first line.
    pub(crate) fn refresh_library(&mut self) {
        if let Err(e) = self.lib.prune() {
            self.say(format!("The sidebar's list could not be kept: {e}"));
        }
        let side = &mut self.side;
        side.folders = self.lib.folders();
        if side.folder.as_deref().is_some_and(|f| !f.is_dir()) {
            side.folder = None;
        }
        side.listed = side.folder.as_deref().map(Library::notes_in).unwrap_or_default();
        side.found = None;
        side.previews.clear();
        let mut shown: Vec<PathBuf> = self.lib.data.pins.clone();
        shown.extend(self.lib.data.recent.iter().map(|r| r.path.clone()));
        shown.extend(side.listed.iter().cloned());
        for p in shown {
            side.previews.entry(p).or_insert_with_key(|p| library::preview(p, None));
        }
        side.stale = false;
    }

    /// The notes with the query in their name or text, found once per query.
    fn search(&mut self) {
        let q = self.side.query.trim().to_string();
        if q.is_empty() || self.side.found.as_ref().is_some_and(|(fq, _)| *fq == q) {
            return;
        }
        let tabs: HashMap<PathBuf, &str> =
            self.s.tabs.iter().filter_map(|t| t.path.as_deref().map(|p| (library::real(p), t.text.as_str()))).collect();
        let found: Vec<PathBuf> =
            self.lib.all_notes().into_iter().filter(|p| library::matches(p, tabs.get(&library::real(p)).copied(), &q)).collect();
        for p in &found {
            if !self.side.previews.contains_key(p) {
                self.side.previews.insert(p.clone(), library::preview(p, None));
            }
        }
        self.side.found = Some((q, found));
    }

    /// The sidebar, when it is open. What was clicked is returned, to be done after the frame's other bars.
    pub(crate) fn sidebar(&mut self, ui: &mut egui::Ui, pal: &Palette) -> Vec<Side> {
        let mut out = vec![];
        if !self.side.open {
            return out;
        }
        if self.side.stale {
            self.refresh_library();
        }
        self.search();
        let now = now_secs();
        let active = self.s.tabs.get(self.s.active).and_then(|t| t.path.as_deref()).map(library::real);
        // a note open in a tab shows the first line it has now
        let live: HashMap<PathBuf, String> =
            self.s.tabs.iter().filter_map(|t| t.path.as_deref().map(|p| (library::real(p), library::first_line(&t.text)))).collect();
        let lib = &self.lib;
        let side = &mut self.side;
        let row_of = |p: &Path| -> Preview {
            let mut pv = side.previews.get(p).cloned().unwrap_or_else(|| Preview {
                title: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                ..Preview::default()
            });
            if let Some(f) = live.get(p) {
                pv.first = f.clone();
            }
            pv
        };
        let pins: Vec<(PathBuf, Preview)> = lib.data.pins.iter().map(|p| (p.clone(), row_of(p))).collect();
        let recent: Vec<(PathBuf, Preview, i64)> = lib.data.recent.iter().map(|r| (r.path.clone(), row_of(&r.path), r.opened)).collect();
        let listed: Vec<(PathBuf, Preview)> = side.listed.iter().map(|p| (p.clone(), row_of(p))).collect();
        let found: Option<Vec<(PathBuf, Preview)>> =
            side.found.as_ref().filter(|_| !side.query.trim().is_empty()).map(|(_, f)| f.iter().map(|p| (p.clone(), row_of(p))).collect());
        let folders = side.folders.clone();
        let root_there = lib.root.is_dir();
        let targets: Vec<(PathBuf, String)> = std::iter::once((lib.root.clone(), "Notes".to_string()))
            .chain(folders.iter().map(|(f, _)| (f.clone(), folder_label(&lib.root, f))))
            .collect();
        let menu = RowMenu { lib, targets: &targets };

        let frame = Frame::new().fill(pal.strip).inner_margin(Margin { left: 8, right: 8, top: 8, bottom: 4 });
        egui::Panel::left("sidebar").frame(frame).resizable(true).default_size(WIDTH).size_range(WIDTH_RANGE).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut side.query).hint_text("Search").desired_width(ui.available_width() - 30.0));
                r.accessible_name("Search notes").on_hover_text("Notes by name or text");
                if !side.query.is_empty() && widgets::icon_button(ui, pal, Glyph::Close, "Clear search", "Clear search").clicked() {
                    side.query.clear();
                }
            });
            ui.add_space(4.0);
            let new_note = ui.add(Button::new("New note").min_size(vec2(ui.available_width(), 26.0)));
            let into = side.folder.as_deref().map(|f| folder_label(&lib.root, f)).unwrap_or_else(|| "Notes".into());
            if new_note.on_hover_text(format!("A new Markdown note in {into}, saved as you type")).clicked() {
                out.push(Side::NewNote);
            }
            ScrollArea::vertical().id_salt("sidebar-lists").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(8.0);
                if let Some(found) = &found {
                    heading(ui, pal, "Found");
                    if found.is_empty() {
                        ui.label(RichText::new("No notes have that").color(pal.dim));
                    }
                    for (p, pv) in found {
                        let date = when(pv.modified, now);
                        let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p));
                        menu.attach(&r, p, false, &mut out);
                    }
                    return;
                }
                if !pins.is_empty() {
                    heading(ui, pal, "Pinned");
                    ui.add_space(2.0);
                    for (p, pv) in &pins {
                        let date = when(pv.modified, now);
                        let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p));
                        menu.attach(&r, p, false, &mut out);
                    }
                    ui.add_space(8.0);
                }
                ui.horizontal(|ui| {
                    heading(ui, pal, "Recent");
                    if !recent.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                            let r = ui.add(Button::new(RichText::new("Clear all history").size(12.0)).frame(false));
                            if r.on_hover_text("Empty Recent (asks first; no file is touched)").clicked() {
                                out.push(Side::AskClear);
                            }
                        });
                    }
                });
                if recent.is_empty() {
                    ui.label(RichText::new("Notes and files opened here show up here").size(12.5).color(pal.dim));
                }
                for (p, pv, opened) in &recent {
                    let date = when(*opened, now);
                    let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p));
                    menu.attach(&r, p, true, &mut out);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    heading(ui, pal, "Folders");
                    ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                        let r = ui.add(Button::new(RichText::new("New folder").size(12.0)).frame(false));
                        if r.on_hover_text(format!("A new folder in {into}")).clicked() {
                            out.push(Side::AskFolder);
                        }
                    });
                });
                if !root_there {
                    ui.label(RichText::new("The Notes folder is made with the first note").size(12.5).color(pal.dim));
                    return;
                }
                let rows = std::iter::once((lib.root.clone(), 0usize, true)).chain(folders.iter().map(|(f, d)| (f.clone(), d + 1, false)));
                for (f, depth, is_root) in rows {
                    let name = if is_root {
                        "Notes".to_string()
                    } else {
                        f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                    };
                    let selected = side.folder.as_ref() == Some(&f);
                    let r = folder_row(ui, pal, &name, depth, selected);
                    if r.clicked() {
                        out.push(Side::Select(f.clone()));
                    }
                    if let Some(d) = r.dnd_release_payload::<Dragged>() {
                        out.push(Side::Move(d.0.clone(), f.clone()));
                    }
                    if selected {
                        if listed.is_empty() {
                            ui.label(RichText::new("    No notes in this folder").size(12.5).color(pal.dim));
                        }
                        ui.indent(("sidebar-folder", &f), |ui| {
                            for (p, pv) in &listed {
                                let date = when(pv.modified, now);
                                let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p));
                                menu.attach(&r, p, false, &mut out);
                            }
                        });
                    }
                }
            });
        });
        out
    }

    /// The question over the window, if one is asked. Its answer is returned.
    pub(crate) fn dialog(&mut self, ctx: &egui::Context, pal: &Palette) -> Vec<Side> {
        let mut out = vec![];
        let root = self.lib.root.clone();
        let Some(d) = &mut self.side.dialog else { return out };
        let frame = Frame::popup(&ctx.global_style()).fill(pal.strip).inner_margin(Margin::same(16)).corner_radius(10);
        let shown = egui::Modal::new(egui::Id::unique("notes-dialog")).frame(frame).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            match d {
                Dialog::Rename { path, name, focus } | Dialog::NewFolder { parent: path, name, focus } => {
                    let renaming = path.is_file();
                    ui.label(RichText::new(if renaming { "Rename" } else { "New folder" }).size(16.0).strong());
                    let r = ui.add(TextEdit::singleline(name).desired_width(380.0)).accessible_name("Name");
                    if std::mem::take(focus) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        let ok = ui.add(Button::new(if renaming { "Rename" } else { "Create" }));
                        if ok.clicked() || enter {
                            out.push(if renaming {
                                Side::Rename(path.clone(), name.clone())
                            } else {
                                Side::NewFolder(path.clone(), name.clone())
                            });
                        }
                        if ui.button("Cancel").clicked() {
                            out.push(Side::Cancel);
                        }
                    });
                }
                Dialog::Clear => {
                    ui.label(RichText::new("Clear all history?").size(16.0).strong());
                    ui.label("Recent is emptied. No file is touched: the notes and files stay where they are.");
                    ui.horizontal(|ui| {
                        if ui.button("Clear").clicked() {
                            out.push(Side::Clear);
                        }
                        if ui.button("Cancel").clicked() {
                            out.push(Side::Cancel);
                        }
                    });
                }
                Dialog::Outside { src, dest } => {
                    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let lives = src.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    ui.label(RichText::new(format!("Move {name} into {}?", folder_label(&root, dest))).size(16.0).strong());
                    ui.label(format!(
                        "{name} lives in {lives}, outside the Notes folder. Move takes it (and its pictures) out of there; Copy \
                         instead leaves it where it is and puts a copy in the folder."
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Move").clicked() {
                            out.push(Side::Relocate(src.clone(), dest.clone(), Mode::Move));
                        }
                        if ui.button("Copy instead").clicked() {
                            out.push(Side::Relocate(src.clone(), dest.clone(), Mode::Copy));
                        }
                        if ui.button("Cancel").clicked() {
                            out.push(Side::Cancel);
                        }
                    });
                }
            }
        });
        if out.is_empty() && shown.should_close() {
            out.push(Side::Cancel);
        }
        out
    }

    pub(crate) fn side_act(&mut self, a: Side) {
        match a {
            Side::Open(p) => self.open(&p),
            Side::NewNote => match self.lib.new_note(self.side.folder.as_deref()) {
                Ok(p) => {
                    self.open(&p);
                    // typed in its text; Ctrl+E shows the page
                    let i = self.s.active;
                    if self.s.tabs[i].formatted {
                        self.s.toggle_formatted(i);
                    }
                    self.focus_editor = true;
                }
                Err(e) => self.say(format!("No new note: {e}")),
            },
            Side::Select(f) => {
                self.side.folder = if self.side.folder.as_ref() == Some(&f) { None } else { Some(f) };
                self.side.stale = true;
            }
            Side::Pin(p, on) => {
                let r = self.lib.pin(&p, on);
                self.kept(r);
            }
            Side::Forget(p) => {
                let r = self.lib.remove_recent(&p);
                self.kept(r);
            }
            Side::AskClear => self.side.dialog = Some(Dialog::Clear),
            Side::Clear => {
                self.side.dialog = None;
                let r = self.lib.clear_recent();
                self.kept(r);
            }
            Side::AskRename(p) => {
                let name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.side.dialog = Some(Dialog::Rename { path: p, name, focus: true });
            }
            Side::Rename(p, name) => {
                // its text written first, so the renamed file has it
                self.keep_notes(false, None);
                match self.lib.rename(&p, &name) {
                    Ok(new) => {
                        self.s.moved(&p, &new);
                        self.side.dialog = None;
                        self.side.stale = true;
                    }
                    Err(e) => self.say(e),
                }
            }
            Side::AskFolder => {
                let parent = self.side.folder.clone().unwrap_or_else(|| self.lib.root.clone());
                self.side.dialog = Some(Dialog::NewFolder { parent, name: String::new(), focus: true });
            }
            Side::NewFolder(parent, name) => match self.lib.new_folder(&parent, &name) {
                Ok(_) => {
                    self.side.dialog = None;
                    self.side.stale = true;
                }
                Err(e) => self.say(e),
            },
            Side::Move(src, dest) => {
                if src.parent().map(library::real) == Some(library::real(&dest)) {
                    return;
                }
                if self.lib.in_notes(&src) {
                    self.relocate(&src, &dest, Mode::Move, false);
                } else {
                    self.side.dialog = Some(Dialog::Outside { src, dest });
                }
            }
            Side::Relocate(src, dest, mode) => {
                self.side.dialog = None;
                self.relocate(&src, &dest, mode, true);
            }
            Side::Cancel => self.side.dialog = None,
        }
    }

    fn kept(&mut self, r: std::io::Result<()>) {
        if let Err(e) = r {
            self.say(format!("The sidebar's list could not be kept: {e}"));
        }
        self.side.stale = true;
    }

    /// A note moved or copied into `dest` (library::relocate); its tab, Recent and Pinned follow a move.
    fn relocate(&mut self, src: &Path, dest: &Path, mode: Mode, outside: bool) {
        self.keep_notes(false, None);
        match library::relocate(src, dest, mode, outside) {
            Ok(new) => {
                if mode == Mode::Move {
                    self.s.moved(src, &new);
                    self.lib.renamed(src, &new);
                }
                // a note whose links were rewritten: an open tab without edits of its own shows the new text
                self.s.check_files();
                let verb = if mode == Mode::Move { "Moved" } else { "Copied" };
                self.say(format!("{verb} to {}", folder_label(&self.lib.root, dest)));
            }
            Err(e) => self.say(e),
        }
        self.side.stale = true;
    }

    /// The notes in the Notes folder written to their files as they are typed (no Ctrl+S), unless another program changed or
    /// removed the file meanwhile (the tab's bar asks then). A note made from the sidebar is named from its first line once that
    /// line is done, or its tab is no longer in front or is `leaving` (closed), or `all` (the window closes).
    pub(crate) fn keep_notes(&mut self, all: bool, leaving: Option<usize>) {
        let active = self.s.active;
        for i in 0..self.s.tabs.len() {
            let Some(mut path) = self.s.tabs[i].path.clone() else { continue };
            if !self.lib.in_notes(&path) {
                continue;
            }
            if self.lib.is_unnamed(&path) {
                let text = &self.s.tabs[i].text;
                let line_done = text.trim_start().contains('\n');
                if all || i != active || leaving == Some(i) || line_done {
                    match self.lib.name_from(&path, &text.clone()) {
                        Ok(Some(new)) => {
                            self.s.moved(&path, &new);
                            path = new;
                            self.side.stale = true;
                        }
                        Ok(None) => {}
                        Err(e) => self.say(e),
                    }
                }
            }
            let t = &self.s.tabs[i];
            if t.dirty && t.notice.is_none() {
                match files::write(&path, &t.text, t.crlf, t.bom) {
                    Ok(stamp) => self.s.saved(i, path, stamp),
                    Err(e) => self.say(e),
                }
            }
        }
    }

    /// Before tab `i` closes: a note in the Notes folder named and written; one made from the sidebar and never written to goes.
    pub(crate) fn settle_tab(&mut self, i: usize) {
        let Some(path) = self.s.tabs.get(i).and_then(|t| t.path.clone()) else { return };
        if !self.lib.in_notes(&path) {
            return;
        }
        if self.s.tabs[i].text.is_empty() && self.lib.drop_if_empty(&path) {
            self.side.stale = true;
            return;
        }
        self.keep_notes(false, Some(i));
    }
}

/// A folder as the sidebar names it: "Notes", or "Notes/Work/Plans".
pub fn folder_label(root: &Path, f: &Path) -> String {
    match f.strip_prefix(root) {
        Ok(rest) if rest.as_os_str().is_empty() => "Notes".into(),
        Ok(rest) => format!("Notes/{}", rest.display()),
        Err(_) => f.display().to_string(),
    }
}

/// A note's right-click menu: Pin or Unpin, Rename (a note in the Notes folder), Move to a folder, Remove from Recent (in
/// Recent).
struct RowMenu<'a> {
    lib: &'a Library,
    targets: &'a [(PathBuf, String)],
}

impl RowMenu<'_> {
    fn attach(&self, r: &egui::Response, p: &Path, in_recent: bool, out: &mut Vec<Side>) {
        if r.clicked() {
            out.push(Side::Open(p.to_path_buf()));
        }
        r.context_menu(|ui| {
            let pinned = self.lib.is_pinned(p);
            if ui.button(if pinned { "Unpin" } else { "Pin" }).clicked() {
                out.push(Side::Pin(p.to_path_buf(), !pinned));
                ui.close();
            }
            if self.lib.in_notes(p) && ui.button("Rename…").clicked() {
                out.push(Side::AskRename(p.to_path_buf()));
                ui.close();
            }
            let here = p.parent().map(library::real);
            ui.menu_button("Move to", |ui| {
                for (f, label) in self.targets {
                    if here.as_ref() == Some(&library::real(f)) {
                        continue;
                    }
                    if ui.button(label).clicked() {
                        out.push(Side::Move(p.to_path_buf(), f.clone()));
                        ui.close();
                    }
                }
            });
            if in_recent && ui.button("Remove from Recent").clicked() {
                out.push(Side::Forget(p.to_path_buf()));
                ui.close();
            }
        });
    }
}
