//! The sidebar, as iPad's Notes has it: a search box, Pinned, Recent, the folders of the Notes folder (library.rs) and Tags,
//! shown or hidden with its button at the left of the menu bar or Ctrl+Shift+L. A note in a list opens in a tab with a click;
//! right-click pins it, renames it (a note in the Notes folder), moves it into a folder, tags it (checkmarks, and a box to type a
//! new tag) or takes it off Recent; dragging it onto a folder moves it there. A note's coloured tags show as dots on its row; Tags
//! lists every tag the notes of the Notes folder and Recent have, and a click lists the notes with it. The tags are the files'
//! own (`yggdrasil-tags`, shared with Minos). A note from outside the Notes folder is moved only after a question (Move, Copy
//! instead or Cancel) that says where it lives now.
//!
//! Notes in the Notes folder are saved as they are typed (with the tabs' own write, half a second after the last change); a note
//! made with New note is a real Markdown file at once and named from its first line once that line is done (or its tab is left).
//! Files anywhere else are saved with Ctrl+S as before.
//!
//! Light: the lists (and the listed notes' tags) are read from the disk only when something changed them (a note opened, moved,
//! made or tagged, the window back in front, the sidebar opened), never every frame; the search reads the notes once per query.

use crate::library::{self, Library, Mode, Preview};
use crate::{files, App};
use eframe::egui::containers::menu::{MenuConfig, SubMenuButton};
use eframe::egui::{
    self, vec2, Align, Button, CornerRadius, Frame, Key, Layout, Margin, PopupCloseBehavior, RichText, ScrollArea, Sense, Stroke, TextEdit,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use yggdrasil_tags::{Colour, Registry, Tag};
use yggdrasil_ui::smallwin;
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
    /// A tag put on a note (true) or taken off it.
    Tag(PathBuf, String, bool),
    /// A tag's notes listed (again: hidden).
    ShowTag(String),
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

/// Notes as a list shows them.
type Rows = Vec<(PathBuf, Preview)>;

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
    /// The tag whose notes are listed.
    pub tag: Option<String>,
    /// The tags of the listed notes (those with any), read with the lists.
    tags_of: HashMap<PathBuf, Vec<String>>,
    /// Every tag those notes have, in the known tags' order and then by name, each with its notes.
    tagged: Vec<(String, Vec<PathBuf>)>,
    registry: Option<Registry>,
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

/// A tag's dot: filled in its colour, or a ring for a tag without one.
fn dot(painter: &egui::Painter, pal: &Palette, at: egui::Pos2, colour: Option<Colour>) {
    match colour {
        Some(c) => {
            let [r, g, b] = c.rgb();
            painter.circle_filled(at, 4.0, egui::Color32::from_rgb(r, g, b));
        }
        None => {
            painter.circle_stroke(at, 3.5, Stroke::new(1.2, pal.dim));
        }
    }
}

/// A note in a list: its name, and under it the date and its first line, as one button for screen readers (with its tags). Its
/// coloured tags are dots at the right of its name. It can be dragged onto a folder.
#[allow(clippy::too_many_arguments)]
fn note_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    path: &Path,
    p: &Preview,
    date: &str,
    current: bool,
    tags: &[String],
    reg: &Registry,
) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click_and_drag());
    let mut name = if p.first.is_empty() { format!("{}, {date}", p.title) } else { format!("{}, {date}, {}", p.title, p.first) };
    if !tags.is_empty() {
        name.push_str(&format!(", tags: {}", tags.join(", ")));
    }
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
    let colours: Vec<Colour> = tags.iter().filter_map(|t| reg.colour(t)).take(6).collect();
    let dots_w = if colours.is_empty() { 0.0 } else { colours.len() as f32 * 7.0 + 12.0 };
    for (i, c) in colours.iter().enumerate() {
        dot(&painter, pal, egui::pos2(rect.right() - 12.0 - (colours.len() - 1 - i) as f32 * 7.0, top + 9.0), Some(*c));
    }
    let title_clip = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - dots_w, rect.bottom())).intersect(rect.shrink(1.0));
    painter.with_clip_rect(title_clip).text(egui::pos2(x, top), egui::Align2::LEFT_TOP, &p.title, title, pal.text);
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
    resp.on_hover_text("Click to see its notes, or drop a note here to move it")
}

/// A tag in the Tags section: its dot, its name and how many notes have it; a click lists them.
fn tag_row(ui: &mut egui::Ui, pal: &Palette, name: &str, colour: Option<Colour>, count: usize, selected: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let notes = if count == 1 { "1 note".to_string() } else { format!("{count} notes") };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("Tag {name}, {notes}")));
    let painter = ui.painter().with_clip_rect(rect);
    if selected || resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(6), if selected { pal.select } else { pal.hover });
    }
    if resp.has_focus() {
        painter.rect_stroke(rect.shrink(1.0), CornerRadius::same(6), Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
    }
    let y = rect.center().y;
    dot(&painter, pal, egui::pos2(rect.left() + 17.0, y), colour);
    painter.text(egui::pos2(rect.left() + 30.0, y), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), pal.text);
    painter.text(
        egui::pos2(rect.right() - 8.0, y),
        egui::Align2::RIGHT_CENTER,
        count.to_string(),
        egui::FontId::proportional(12.0),
        pal.dim,
    );
    resp.on_hover_text("Click to see its notes")
}

fn heading(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.5).strong().color(pal.dim));
}

impl App {
    /// The lists read again from the disk: files no longer there drop off, the folders, the chosen folder's notes, and each
    /// listed note's name and first line.
    pub(crate) fn refresh_library(&mut self) {
        if let Err(e) = self.lib.prune() {
            self.say(library::unlisted(e));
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
        // the tags of the notes in the Notes folder and Recent (never a scan of the home folder)
        let reg = self.lib.tags.registry();
        side.tags_of.clear();
        for p in self.lib.all_notes() {
            if let Ok(t) = self.lib.tags.get(&p) {
                if !t.is_empty() {
                    side.tags_of.insert(p, t);
                }
            }
        }
        side.tagged = tagged(&reg, &side.tags_of);
        for (_, notes) in &side.tagged {
            for p in notes {
                side.previews.entry(p.clone()).or_insert_with_key(|p| library::preview(p, None));
            }
        }
        if side.tag.as_ref().is_some_and(|t| !side.tagged.iter().any(|(n, _)| n == t)) {
            side.tag = None;
        }
        side.registry = Some(reg);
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
        let reg = side.registry.clone().unwrap_or_else(|| Registry { tags: vec![] });
        // the menu offers the known tags and any other tag a listed note has (set by another program)
        let known = reg.with(side.tagged.iter().map(|(n, _)| n.as_str()));
        let tagged: Vec<(String, Option<Colour>, Rows)> =
            side.tagged.iter().map(|(n, ps)| (n.clone(), reg.colour(n), ps.iter().map(|p| (p.clone(), row_of(p))).collect())).collect();
        let tags_of = &side.tags_of;
        let no_tags: Vec<String> = vec![];
        let tags_on = |p: &Path| tags_of.get(p).unwrap_or(&no_tags);
        let menu = RowMenu { lib, targets: &targets, tags_of, known: &known, pal };

        let frame = Frame::new().fill(pal.strip).inner_margin(Margin { left: 8, right: 8, top: 8, bottom: 4 });
        egui::Panel::left("sidebar").frame(frame).resizable(true).default_size(WIDTH).size_range(WIDTH_RANGE).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                let r = ui.add(TextEdit::singleline(&mut side.query).hint_text("Search").desired_width(ui.available_width() - 30.0));
                r.accessible_name("Search notes").on_hover_text("Search by name or text");
                if !side.query.is_empty() && widgets::icon_button(ui, pal, Glyph::Close, "Clear search", "Clear search").clicked() {
                    side.query.clear();
                }
            });
            ui.add_space(4.0);
            let new_note = ui.add(Button::new("New note").min_size(vec2(ui.available_width(), 26.0)));
            let into = side.folder.as_deref().map(|f| folder_label(&lib.root, f)).unwrap_or_else(|| "Notes".into());
            if new_note.on_hover_text(format!("Create a Markdown note in {into}. It's saved as you type.")).clicked() {
                out.push(Side::NewNote);
            }
            ScrollArea::vertical().id_salt("sidebar-lists").auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(8.0);
                if let Some(found) = &found {
                    heading(ui, pal, "Results");
                    if found.is_empty() {
                        ui.label(RichText::new("No notes found").color(pal.dim));
                    }
                    for (p, pv) in found {
                        let date = when(pv.modified, now);
                        let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p), tags_on(p), &reg);
                        menu.attach(&r, p, false, &mut out);
                    }
                    return;
                }
                if !pins.is_empty() {
                    heading(ui, pal, "Pinned");
                    ui.add_space(2.0);
                    for (p, pv) in &pins {
                        let date = when(pv.modified, now);
                        let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p), tags_on(p), &reg);
                        menu.attach(&r, p, false, &mut out);
                    }
                    ui.add_space(8.0);
                }
                ui.horizontal(|ui| {
                    heading(ui, pal, "Recent");
                    if !recent.is_empty() {
                        ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                            let r = ui.add(Button::new(RichText::new("Clear all history").size(12.0)).frame(false));
                            if r.on_hover_text("Clear the Recent list. Your files stay where they are.").clicked() {
                                out.push(Side::AskClear);
                            }
                        });
                    }
                });
                if recent.is_empty() {
                    ui.label(RichText::new("Notes and files you open show up here").size(12.5).color(pal.dim));
                }
                for (p, pv, opened) in &recent {
                    let date = when(*opened, now);
                    let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p), tags_on(p), &reg);
                    menu.attach(&r, p, true, &mut out);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    heading(ui, pal, "Folders");
                    ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                        let r = ui.add(Button::new(RichText::new("New folder").size(12.0)).frame(false));
                        if r.on_hover_text(format!("Create a folder in {into}")).clicked() {
                            out.push(Side::AskFolder);
                        }
                    });
                });
                let rows: Vec<(PathBuf, usize, bool)> = if root_there {
                    std::iter::once((lib.root.clone(), 0usize, true))
                        .chain(folders.iter().map(|(f, d)| (f.clone(), d + 1, false)))
                        .collect()
                } else {
                    ui.label(RichText::new("Your Notes folder is created with your first note").size(12.5).color(pal.dim));
                    vec![]
                };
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
                                let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p), tags_on(p), &reg);
                                menu.attach(&r, p, false, &mut out);
                            }
                        });
                    }
                }
                ui.add_space(8.0);
                heading(ui, pal, "Tags");
                if tagged.is_empty() {
                    ui.label(RichText::new("Right-click a note to tag it").size(12.5).color(pal.dim));
                }
                for (name, colour, notes) in &tagged {
                    let selected = side.tag.as_ref() == Some(name);
                    if tag_row(ui, pal, name, *colour, notes.len(), selected).clicked() {
                        out.push(Side::ShowTag(name.clone()));
                    }
                    if selected {
                        ui.indent(("sidebar-tag", name), |ui| {
                            for (p, pv) in notes {
                                let date = when(pv.modified, now);
                                let r = note_row(ui, pal, p, pv, &date, active.as_ref() == Some(p), tags_on(p), &reg);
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
    pub(crate) fn dialog(&mut self, ctx: &egui::Context, pal: &Palette) -> Option<Side> {
        let root = self.lib.root.clone();
        let d = self.side.dialog.as_mut()?;
        let renaming = matches!(d, Dialog::Rename { .. });
        let title = match d {
            Dialog::Rename { .. } => "Rename".into(),
            Dialog::NewFolder { .. } => "New folder".into(),
            Dialog::Clear => "Clear all history?".into(),
            Dialog::Outside { src, dest } => {
                let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                format!("Move {name} to {}?", folder_label(&root, dest))
            }
        };
        let id = egui::Id::unique("notes-dialog");
        // (a question without a field takes the keyboard as it opens: what is typed does not go into the note behind it)
        let opens = !ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, id)));
        let cancel = || smallwin::quiet("Cancel", Side::Cancel);
        let mut answer = None;
        let shown = smallwin::window(id, title).show(ctx, |ui| {
            let line = match d {
                Dialog::Rename { path, name, focus } | Dialog::NewFolder { parent: path, name, focus } => {
                    let r = ui.add(TextEdit::singleline(name).desired_width(f32::INFINITY)).accessible_name("Name");
                    if std::mem::take(focus) {
                        r.request_focus();
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let (path, name) = (path.clone(), name.clone());
                    let (words, done) =
                        if renaming { ("Rename", Side::Rename(path, name)) } else { ("Create", Side::NewFolder(path, name)) };
                    answer = enter.then(|| done.clone());
                    vec![cancel(), smallwin::main(words, done)]
                }
                Dialog::Clear => {
                    ui.label("This clears the Recent list. Your notes and files stay where they are.");
                    vec![cancel().focus(opens), smallwin::dangerous("Clear", Side::Clear)]
                }
                Dialog::Outside { src, dest } => {
                    let lives = src.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    ui.label(format!(
                        "It's in {lives}, outside your Notes folder. You can move it with its pictures and drawing, or copy it and leave \
                         the original where it is."
                    ));
                    let to = |mode| Side::Relocate(src.clone(), dest.clone(), mode);
                    vec![smallwin::aside("Copy instead", to(Mode::Copy)), cancel().focus(opens), smallwin::main("Move", to(Mode::Move))]
                }
            };
            answer = smallwin::answers(ui, pal, line).or(answer.take());
        });
        answer.or(shown.is_some_and(|s| s.escaped).then_some(Side::Cancel))
    }

    pub(crate) fn side_act(&mut self, a: Side) {
        match a {
            Side::Open(p) => {
                self.open(&p);
            }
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
                Err(e) => self.say(format!("Couldn't create a note: {e}")),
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
                match self.move_note(&p, |lib, avoid| lib.rename(&p, &name, avoid), |went| Some(went.note.clone())) {
                    Ok(went) => {
                        self.side.dialog = None;
                        self.side.stale = true;
                        // (its links may have been rewritten, as in `relocate`)
                        self.s.check_files();
                        self.tell("Renamed", &went.told);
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
            Side::Tag(p, name, on) => {
                let r = if on { self.lib.tags.add(&p, &name) } else { self.lib.tags.remove(&p, &name) };
                if let Err(e) = r {
                    let what = if on { "add the tag to" } else { "remove the tag from" };
                    let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.say(format!("Couldn't {what} {file}: {e}"));
                }
                self.side.stale = true;
            }
            Side::ShowTag(name) => {
                self.side.tag = if self.side.tag.as_ref() == Some(&name) { None } else { Some(name) };
            }
            Side::Cancel => self.side.dialog = None,
        }
    }

    /// Says that a note was renamed or moved, and what did not go along with it, if anything.
    fn tell(&mut self, done: &str, told: &[String]) {
        if !told.is_empty() {
            self.say(format!("{done}. {}", told.join(". ")));
        }
    }

    fn kept(&mut self, r: std::io::Result<()>) {
        if let Err(e) = r {
            self.say(library::unlisted(e));
        }
        self.side.stale = true;
    }

    /// A note moved or copied into `dest` (library::relocate); its tab, Recent and Pinned follow a move.
    fn relocate(&mut self, src: &Path, dest: &Path, mode: Mode, outside: bool) {
        self.keep_notes(false, None);
        let moves = mode == Mode::Move;
        let done = self.move_note(
            src,
            |lib, avoid| library::relocate(src, dest, mode, outside, &lib.tags, avoid),
            |went: &library::Went| moves.then(|| went.note.clone()),
        );
        match done {
            Ok(mut went) => {
                if moves {
                    went.told.extend(self.lib.renamed(src, &went.note).err().map(library::unlisted));
                }
                // a note whose links were rewritten: an open tab without edits of its own shows the new text
                self.s.check_files();
                let verb = if moves { "Moved" } else { "Copied" };
                let done = format!("{verb} to {}", folder_label(&self.lib.root, dest));
                self.say(done.clone());
                self.tell(&done, &went.told);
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
                // (without a line there is no name yet, and no reason to wait for its drawing)
                let names_it = !text.trim().is_empty();
                if names_it && (all || i != active || leaving == Some(i) || line_done) {
                    let text = text.clone();
                    let named =
                        self.move_note(&path, |lib, avoid| lib.name_from(&path, &text, avoid), |w| w.as_ref().map(|w| w.note.clone()));
                    match named {
                        Ok(Some(went)) => {
                            self.side.stale = true;
                            self.tell("Renamed", &went.told);
                            path = went.note;
                        }
                        Ok(None) => {}
                        Err(e) => self.say(e),
                    }
                }
            }
            if self.s.tabs[i].dirty && self.s.before_write(i).is_none() {
                let t = &self.s.tabs[i];
                match files::save(&path, &t.text, t.crlf, t.bom) {
                    Ok(stamp) => self.s.saved(i, path, stamp),
                    Err(e) => self.say(e),
                }
            }
        }
    }

    /// Before tab `i` closes: its drawing written to its container; a note in the Notes folder named and written; one made from
    /// the sidebar and never written to goes.
    pub(crate) fn settle_tab(&mut self, i: usize) {
        // its drawing goes to its container before the tab goes
        self.keep_pages(Some(i));
        let Some(path) = self.s.tabs.get(i).and_then(|t| t.path.clone()) else { return };
        if !self.lib.in_notes(&path) {
            return;
        }
        let t = &self.s.tabs[i];
        // (its drawing may be in memory only, when it could not be written)
        if t.text.is_empty() && !t.ink_failed && self.lib.drop_if_empty(&path) {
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

/// Every tag the notes have, in the known tags' order and then by name, each with the notes that have it (letters in either
/// case are the same tag, shown in the known spelling).
fn tagged(reg: &Registry, tags_of: &HashMap<PathBuf, Vec<String>>) -> Vec<(String, Vec<PathBuf>)> {
    let mut by: Vec<(String, Vec<PathBuf>)> = vec![];
    let mut notes: Vec<(&PathBuf, &Vec<String>)> = tags_of.iter().collect();
    notes.sort_by(|a, b| a.0.cmp(b.0));
    for (p, tags) in notes {
        for t in tags {
            let name = reg.find(t).map(|k| k.name.clone()).unwrap_or_else(|| t.clone());
            match by.iter_mut().find(|(n, _)| n.to_lowercase() == name.to_lowercase()) {
                Some((_, ps)) => ps.push(p.clone()),
                None => by.push((name, vec![p.clone()])),
            }
        }
    }
    let rank = |n: &str| reg.tags.iter().position(|k| k.name.to_lowercase() == n.to_lowercase()).unwrap_or(usize::MAX);
    by.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    by
}

/// A note's right-click menu: Pin or Unpin, Rename (a note in the Notes folder), Move to a folder, Tags, Remove from Recent (in
/// Recent).
struct RowMenu<'a> {
    lib: &'a Library,
    targets: &'a [(PathBuf, String)],
    tags_of: &'a HashMap<PathBuf, Vec<String>>,
    /// What Tags offers: the known tags and the others in use.
    known: &'a [Tag],
    pal: &'a Palette,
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
            // ticking a tag keeps the menu open, so several can be set at once; Enter in the box adds a new one
            let stay = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
            SubMenuButton::new("Tags").config(stay).ui(ui, |ui| {
                let has: &[String] = self.tags_of.get(p).map(Vec::as_slice).unwrap_or(&[]);
                for t in self.known {
                    let mut on = has.iter().any(|n| n.to_lowercase() == t.name.to_lowercase());
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
                        dot(ui.painter(), self.pal, rect.center(), t.colour);
                        if ui.checkbox(&mut on, &t.name).changed() {
                            out.push(Side::Tag(p.to_path_buf(), t.name.clone(), on));
                        }
                    });
                }
                ui.separator();
                let id = egui::Id::unique("notes-new-tag").with(p);
                let mut typed: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
                let r = ui.add(TextEdit::singleline(&mut typed).hint_text("New tag").desired_width(170.0)).accessible_name("New tag");
                let r = r.on_hover_text("Type a name and press Enter");
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(name) = yggdrasil_tags::clean(&typed) {
                        out.push(Side::Tag(p.to_path_buf(), name, true));
                    }
                    typed.clear();
                }
                ui.data_mut(|d| d.insert_temp(id, typed));
            });
            if in_recent && ui.button("Remove from Recent").clicked() {
                out.push(Side::Forget(p.to_path_buf()));
                ui.close();
            }
        });
    }
}
