//! The formatted view of a Markdown tab: headings, bold and italic in the system font, lists and task lists, tables, quotes and
//! GitHub's alerts, code blocks coloured by their language with a Copy button, footnotes and pictures from the file's own folder,
//! drawn from md.rs's tree of blocks. Ctrl+E switches a tab between this page and its source (the text box in main.rs).
//!
//! Links to web pages open in the browser, links to other Markdown and text files open in a tab of their own (Alt+Left goes
//! back), `#anchors` scroll to their heading, and links to anything else open in its own program. Nothing is fetched from the
//! web: a picture on the web shows as a link. HTML in a file is never run (md.rs). The page's text is selected and copied there
//! (select.rs).

use crate::find;
use crate::highlight;
use crate::ink::Place;
use crate::md::{slug, Alert, Block, Inline, Item, Style};
use crate::select::{Runs, Selection};
use eframe::egui::{
    self, pos2, scroll_area::DragScroll, scroll_area::ScrollSource, vec2, Align, Align2, Color32, CornerRadius, CursorIcon, FontFamily,
    FontId, Label, Layout, Margin, Rect, RichText, Sense, Stroke,
};
use std::path::{Path, PathBuf};
use yggdrasil_ui::theme::{self, Palette};

/// The widest the page's text runs (at 100 %), so lines stay readable in a wide window.
pub const MAX_WIDTH: f32 = 860.0;
/// The page's text size at 100 %.
pub const BASE_SIZE: f32 = 15.5;

// ---------------------------------------------------------------- links and files

/// What a link points at.
#[derive(Debug, PartialEq)]
pub enum Target {
    Anchor(String),
    Web(String),
    File(PathBuf, Option<String>),
    Missing(String),
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            let hex = |c: u8| (c as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A link's target, relative links taken from the file's own folder.
pub fn resolve(dir: Option<&Path>, url: &str) -> Target {
    let url = url.trim();
    if let Some(a) = url.strip_prefix('#') {
        return Target::Anchor(percent_decode(a).to_lowercase());
    }
    let lower = url.to_ascii_lowercase();
    let local = lower.starts_with("file://");
    let scheme = url.find(':').filter(|&i| i > 1 && url[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)));
    if scheme.is_some() && !local {
        return Target::Web(url.to_string());
    }
    let rest = if local { &url[7..] } else { url };
    let (p, frag) = match rest.split_once('#') {
        Some((p, f)) => (p, Some(percent_decode(f).to_lowercase()).filter(|f| !f.is_empty())),
        None => (rest, None),
    };
    let p = percent_decode(p.split('?').next().unwrap_or(""));
    let path = if p.starts_with('/') {
        PathBuf::from(&p)
    } else if let Some(r) = p.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(r)
    } else {
        dir.map(|d| d.join(&p)).unwrap_or_else(|| PathBuf::from(&p))
    };
    if path.exists() {
        Target::File(path, frag)
    } else {
        Target::Missing(path.display().to_string())
    }
}

/// `FILE#heading` as the command line names it: the file, and the heading as its anchor. None when a file has that whole name, or
/// there is none before the #.
pub fn file_and_heading(named: &Path) -> Option<(PathBuf, String)> {
    if named.exists() {
        return None;
    }
    let named = named.to_str()?;
    // (either may have a # of its own)
    named.rmatch_indices('#').find_map(|(at, _)| {
        let (file, heading) = (PathBuf::from(&named[..at]), slug(&named[at + 1..]));
        (file.is_file() && !heading.is_empty()).then_some((file, heading))
    })
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// A Markdown file, by its name: these open formatted, every other file as its text.
pub fn is_markdown(p: &Path) -> bool {
    let e = ext(p);
    matches!(e.as_str(), "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn" | "mdtxt" | "mdtext" | "rmd")
        || (e.is_empty() && p.file_name().map(|n| n.to_string_lossy().to_uppercase().starts_with("README")).unwrap_or(false))
}

/// Files a link opens here rather than in another program.
pub fn readable_here(p: &Path) -> bool {
    is_markdown(p) || matches!(ext(p).as_str(), "txt" | "text" | "log")
}

/// A web page, or a file Notes does not show, in its own program.
pub fn open_external(target: &str) {
    if let Ok(mut child) = std::process::Command::new("xdg-open")
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// The fonts pages were made with that are not the system's font now, in the order they were first asked for (`page_fonts`).
static PAGE_FONTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The page's own fonts (the system's sans and mono, with real bold and italic), as named families beside the window's (which
/// follow the system font through yggdrasil_ui::fonts, like every Yggdrasil app). Added with every reload of the fonts, so a font
/// chosen in Settings shows on the page too; all five or none (the page then shows bold as brighter text, `has_doc_fonts`).
/// Then the fonts of pages made in another font (`page_fonts`), each as `page<n>`, `page<n>-b`, `-i` and `-bi`.
pub fn doc_fonts(defs: &mut egui::FontDefinitions) {
    system_doc_fonts(defs);
    let wanted = PAGE_FONTS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for (n, family) in wanted.iter().enumerate() {
        let pats: Vec<String> = ["regular", "bold", "italic", "bold:italic"].iter().map(|s| format!("{family}:{s}")).collect();
        let files = yggdrasil_ui::fonts::fc_files(&pats.iter().map(String::as_str).collect::<Vec<_>>());
        let names = [format!("page{n}"), format!("page{n}-b"), format!("page{n}-i"), format!("page{n}-bi")];
        let faces: Vec<_> =
            files.into_iter().zip([400.0, 700.0, 400.0, 700.0]).filter_map(|(f, w)| Some((std::fs::read(f?).ok()?, w))).collect();
        if faces.len() == 4 {
            for (name, (bytes, w)) in names.iter().zip(faces) {
                yggdrasil_ui::fonts::add_family(defs, name, yggdrasil_ui::fonts::face(bytes, w));
            }
        }
    }
}

/// The families a page made in `font` is drawn in: None for the system's font now (the page's usual fonts), else `page<n>`
/// once it is loaded (the first time, it is asked for and loaded; until then the usual fonts stand in).
pub fn page_fonts(ctx: &egui::Context, font: &str, system: &str) -> Option<String> {
    if font == system || font.is_empty() {
        return None;
    }
    let n = {
        let mut list = PAGE_FONTS.lock().unwrap_or_else(|e| e.into_inner());
        match list.iter().position(|f| f == font) {
            Some(n) => n,
            None => {
                list.push(font.to_string());
                drop(list);
                yggdrasil_ui::fonts::set_extra(ctx, doc_fonts);
                return None;
            }
        }
    };
    let name = format!("page{n}");
    yggdrasil_ui::fonts::has_family(ctx, &name).then_some(name)
}

fn system_doc_fonts(defs: &mut egui::FontDefinitions) {
    let want = [
        ("doc", "sans:regular", 400.0),
        ("doc-b", "sans:bold", 700.0),
        ("doc-i", "sans:italic", 400.0),
        ("doc-bi", "sans:bold:italic", 700.0),
        ("doc-mono", "monospace:regular", 400.0),
    ];
    let files = yggdrasil_ui::fonts::fc_files(&want.map(|w| w.1));
    let mut faces = vec![];
    for ((name, _, weight), file) in want.into_iter().zip(files) {
        let Some(bytes) = file.and_then(|f| std::fs::read(f).ok()) else { return };
        faces.push((name, yggdrasil_ui::fonts::face(bytes, weight)));
    }
    let mono = defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    for (name, face) in faces {
        yggdrasil_ui::fonts::add_family(defs, name, face);
        if name == "doc-mono" {
            defs.families.insert(FontFamily::Name(name.into()), [vec![name.to_string()], mono.clone()].concat());
        }
    }
}

fn has_doc_fonts(ctx: &egui::Context) -> bool {
    yggdrasil_ui::fonts::has_family(ctx, "doc-mono")
}

// ---------------------------------------------------------------- drawing the page

struct Page<'a> {
    pal: &'a Palette,
    fonts: bool,
    size: f32,
    width: f32,
    dir: Option<&'a Path>,
    text: Color32,
    depth: usize,
    n: usize,
    anchor: &'a mut Option<String>,
    clicked: &'a mut Option<String>,
    copied: &'a mut bool,
    /// what Find looks for (empty: nothing), the current match, and where each match was drawn, in page order
    find: &'a str,
    current: usize,
    hits: &'a mut Vec<Rect>,
    /// how deep in `blocks` the drawing is (1: the page's own blocks), the scroll content's top, and where each of the page's
    /// own blocks was drawn from that top
    nest: usize,
    origin: f32,
    tops: &'a mut Vec<f32>,
    /// A page's own fonts (`page_fonts`), its scale, the pictures the text makes room for, the ones being wrapped around
    /// (their side, the room they take and where they end), where each was put, and the column's left and right
    own: Option<&'a str>,
    scale: f32,
    floats: &'a [Float],
    active: Vec<(Place, f32, f32)>,
    float_rects: &'a mut Vec<(usize, Rect)>,
    column: (f32, f32),
    /// The text as it is drawn, to select in, and what the page's scroll areas are scrolled by.
    runs: Runs,
    scroll: ScrollSource,
}

impl Page<'_> {
    fn family(&self, s: Style) -> FontFamily {
        if let (Some(own), false) = (self.own, s.code) {
            let suffix = match (s.bold, s.italic) {
                (true, true) => "-bi",
                (true, false) => "-b",
                (false, true) => "-i",
                _ => "",
            };
            return FontFamily::Name(format!("{own}{suffix}").into());
        }
        if !self.fonts {
            return if s.code { FontFamily::Monospace } else { FontFamily::Proportional };
        }
        FontFamily::Name(
            match (s.code, s.bold, s.italic) {
                (true, ..) => "doc-mono",
                (_, true, true) => "doc-bi",
                (_, true, false) => "doc-b",
                (_, false, true) => "doc-i",
                _ => "doc",
            }
            .into(),
        )
    }
    fn link(&self) -> Color32 {
        theme::readable_on_dark(self.pal.accent)
    }
    fn code_bg(&self) -> Color32 {
        self.pal.field
    }
}

/// How the page is drawn: the palette, the text size (1.0 is 100 %), the file's folder (for pictures and links), and what Find
/// looks for, its current match and whether to scroll to it.
pub struct Look<'a> {
    pub pal: &'a Palette,
    pub zoom: f32,
    pub dir: Option<&'a Path>,
    pub find: &'a str,
    pub current: usize,
    pub jump: bool,
    /// A page (ink.rs): laid out at its own width and text size, scaled as a whole.
    pub fixed: Option<Fixed<'a>>,
    /// The selection in the page's text (None: it is drawn on, and its text cannot be selected).
    pub select: Option<Select<'a>>,
}

/// The selection, whether the press now is a finger's (it scrolls), and whether the selected text is asked for (`Out::text`).
pub struct Select<'a> {
    pub sel: &'a mut Selection,
    pub finger: bool,
    pub copy: bool,
}

/// How a page is laid out: its width and text size (page units), its own fonts (`page_fonts`, None: the usual ones), the
/// pictures its text makes room for, and how tall it is at least (page units: its ink below the text, room to draw on).
pub struct Fixed<'a> {
    pub width: f32,
    pub size: f32,
    pub own: Option<&'a str>,
    pub floats: &'a [Float],
    pub min_height: f32,
}

/// A picture the text makes room for: after top-level block `block` (in line, `x` from the left) or beside it and the blocks
/// after it (wrapped, on the left or the right), `size` in page units; `pic` names it in `Laid::floats`.
pub struct Float {
    pub block: usize,
    pub place: Place,
    pub size: egui::Vec2,
    pub x: f32,
    pub pic: usize,
}

/// Where the page was laid out this frame, for what is drawn on it (canvas.rs): its column (its left and top are the page's
/// origin), its scale (screen points per page unit), where each top-level block begins (page units from the column's top),
/// where the pictures the text made room for went, and a place in the painter under the text.
pub struct Laid {
    pub column: Rect,
    pub scale: f32,
    pub tops: Vec<f32>,
    pub floats: Vec<(usize, Rect)>,
    pub behind: egui::layers::ShapeIdx,
}

/// What draws on a page once its text is laid out (`show`).
pub type Overlay<'a> = dyn FnMut(&mut egui::Ui, &Laid) + 'a;

/// The gap between a wrapped picture and the text beside it (page units).
const WRAP_GAP: f32 = 14.0;

/// What a frame of the page gave back: a link clicked, a code block copied, the selected text when it was asked for, where each of
/// Find's matches was drawn, where each of the page's own (top-level) blocks begins from the top of the page, how far the page is
/// scrolled, and how tall it is.
#[derive(Default)]
pub struct Out {
    pub clicked: Option<String>,
    pub copied: bool,
    pub text: Option<String>,
    pub hits: Vec<Rect>,
    pub tops: Vec<f32>,
    pub offset: f32,
    pub height: f32,
}

/// The page of `blocks`, centred and at most `MAX_WIDTH` wide (a page: its own width, scaled to the window), in a scroll area of
/// its own per tab (`id`), scrolled to `scroll_to` if given. The heading named by `anchor` is scrolled to. `overlay` draws on the
/// page once its text is laid out (ink, pictures), in the page's scroll area.
pub fn show(
    ui: &mut egui::Ui,
    id: u64,
    blocks_: &[Block],
    mut look: Look,
    anchor: &mut Option<String>,
    scroll_to: Option<f32>,
    overlay: Option<&mut Overlay>,
) -> Out {
    let mut out = Out::default();
    // (egui scrolls by dragging once it has seen a finger, also with the mouse: that selects)
    let selecting =
        look.select.as_ref().is_some_and(|s| !s.finger) && ui.input(|i| i.pointer.primary_down() || i.pointer.primary_released());
    let scroll = ScrollSource { drag: if selecting { DragScroll::Never } else { DragScroll::OnTouch }, ..Default::default() };
    let mut area = egui::ScrollArea::vertical().id_salt(("notes-page", id)).auto_shrink([false, false]).scroll_source(scroll);
    if let Some(y) = scroll_to {
        area = area.vertical_scroll_offset(y);
    }
    let mut overlay = overlay;
    let shown = area.show(ui, |ui| {
        let origin = ui.min_rect().top();
        let avail = ui.available_width();
        let (scale, width, size) = match &look.fixed {
            Some(f) => {
                let scale = look.zoom.min((avail - 48.0) / f.width).max(0.1);
                (scale, f.width * scale, f.size * scale)
            }
            None => (look.zoom, (avail - 48.0).min(MAX_WIDTH * look.zoom).max(160.0), BASE_SIZE * look.zoom),
        };
        let pad = ((avail - width) / 2.0).max(0.0);
        ui.add_space(26.0);
        let mut float_rects = vec![];
        let mut runs = Runs::default();
        ui.horizontal_top(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(width);
                let top_left = ui.cursor().min;
                let behind = ui.painter().add(egui::Shape::Noop);
                let mut page = Page {
                    pal: look.pal,
                    fonts: has_doc_fonts(ui.ctx()),
                    size,
                    width,
                    dir: look.dir,
                    text: look.pal.text,
                    depth: 0,
                    n: 0,
                    anchor,
                    clicked: &mut out.clicked,
                    copied: &mut out.copied,
                    find: look.find,
                    current: look.current,
                    hits: &mut out.hits,
                    nest: 0,
                    origin,
                    tops: &mut out.tops,
                    own: look.fixed.as_ref().and_then(|f| f.own),
                    scale,
                    floats: look.fixed.as_ref().map(|f| f.floats).unwrap_or_default(),
                    active: vec![],
                    float_rects: &mut float_rects,
                    column: (top_left.x, top_left.x + width),
                    runs: Runs::default(),
                    scroll,
                };
                if blocks_.is_empty() {
                    if look.fixed.is_none() {
                        ui.label(RichText::new("This file is empty.").color(look.pal.dim));
                    }
                } else {
                    blocks(ui, &mut page, blocks_);
                }
                runs = page.runs;
                if let Some(f) = &look.fixed {
                    let used = ui.cursor().top() - top_left.y;
                    if used < f.min_height * scale {
                        ui.add_space(f.min_height * scale - used);
                    }
                }
                if look.jump {
                    if let Some(r) = out.hits.get(look.current) {
                        ui.scroll_to_rect(*r, Some(Align::Center));
                    }
                }
                if let Some(draw) = overlay.as_mut() {
                    let column = Rect::from_min_max(top_left, pos2(top_left.x + width, ui.cursor().top().max(top_left.y + 1.0)));
                    let tops = out.tops.iter().map(|t| (origin + t - top_left.y) / scale).collect();
                    let laid = Laid { column, scale, tops, floats: std::mem::take(&mut float_rects), behind };
                    draw(ui, &laid);
                }
            });
        });
        ui.add_space(60.0);
        if let Some(s) = look.select.as_mut() {
            runs.work(ui, s.sel, s.finger, look.pal);
            if s.copy {
                out.text = Some(runs.text(s.sel)).filter(|t| !t.is_empty());
            }
        }
    });
    out.offset = shown.state.clamped_offset().y;
    out.height = shown.content_size.y;
    out
}

/// Where Find's query is in a run of the page's text, in bytes (find.rs: the same matches as in the source).
fn find_ranges(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    find::find_all(text, query).into_iter().map(|m| m.bytes).collect()
}

fn blocks(ui: &mut egui::Ui, c: &mut Page, bs: &[Block]) {
    c.nest += 1;
    for (i, b) in bs.iter().enumerate() {
        if i > 0 {
            ui.add_space(if matches!(b, Block::Heading { .. }) { c.size * 1.25 } else { c.size * 0.75 });
            // copied, a list inside an item begins on the next line, and every other block after an empty one
            let list = matches!(b, Block::List { .. });
            c.runs.lines(if list && c.runs.in_list() { 1 } else { 2 });
            if !list && !matches!(b, Block::Code { .. }) {
                c.runs.indent();
            }
        }
        if c.nest == 1 {
            c.tops.push(ui.cursor().top() - c.origin);
            top_block(ui, c, b, c.tops.len() - 1);
        } else {
            block(ui, c, b);
        }
    }
    if c.nest == 1 {
        // the text ends beside a wrapped picture: the page goes on below it
        let bottom = c.active.iter().map(|a| a.2).fold(f32::MIN, f32::max);
        let top = ui.cursor().top();
        if bottom > top {
            ui.add_space(bottom - top);
        }
    }
    c.nest -= 1;
}

/// One of the page's own blocks (`k`), beside the pictures wrapped around it and before the ones in line after it.
fn top_block(ui: &mut egui::Ui, c: &mut Page, b: &Block, k: usize) {
    let top = ui.cursor().top();
    let (scale, (left_x, right_x)) = (c.scale, c.column);
    for f in c.floats.iter().filter(|f| f.block == k && matches!(f.place, Place::Left | Place::Right)) {
        let (w, h) = ((f.size.x * scale).min(right_x - left_x), f.size.y * scale);
        let x = if f.place == Place::Left { left_x } else { right_x - w };
        c.float_rects.push((f.pic, Rect::from_min_size(pos2(x, top), vec2(w, h))));
        c.active.push((f.place, w + WRAP_GAP * scale, top + h));
    }
    c.active.retain(|a| a.2 > top);
    let room = |side: Place| c.active.iter().filter(|a| a.0 == side).map(|a| a.1).fold(0.0, f32::max);
    let (left, right) = (room(Place::Left), room(Place::Right));
    if left + right > 0.0 {
        let old = c.width;
        c.width = (old - left - right).max(80.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(left);
            ui.vertical(|ui| {
                ui.set_width(c.width);
                block(ui, c, b);
            });
        });
        c.width = old;
    } else {
        block(ui, c, b);
    }
    for f in c.floats.iter().filter(|f| f.block == k && f.place == Place::Inline) {
        let (w, h) = ((f.size.x * scale).min(right_x - left_x), f.size.y * scale);
        ui.add_space(c.size * 0.5);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let x = (left_x + f.x * scale).clamp(left_x, (right_x - w).max(left_x));
        c.float_rects.push((f.pic, Rect::from_min_size(pos2(x, r.top()), vec2(w, h))));
    }
}

fn block(ui: &mut egui::Ui, c: &mut Page, b: &Block) {
    match b {
        Block::Heading { level, text, slug } => {
            let scale = [2.0, 1.55, 1.28, 1.12, 1.0, 0.94][(*level as usize).clamp(1, 6) - 1];
            let resp = ui.scope(|ui| inlines(ui, c, text, c.size * scale, true, c.text)).response;
            if *level <= 2 {
                ui.add_space(c.size * 0.3);
                rule(ui, c);
            }
            if c.anchor.as_deref() == Some(slug.as_str()) {
                ui.scroll_to_rect(resp.rect, Some(Align::TOP));
            }
        }
        Block::Para(inl) => {
            let color = c.text;
            inlines(ui, c, inl, c.size, false, color);
        }
        Block::Center(inl) => {
            let color = c.text;
            ui.with_layout(Layout::top_down(Align::Center), |ui| inlines(ui, c, inl, c.size, false, color));
        }
        Block::Code { lang, text } => code_block(ui, c, lang, text),
        Block::Quote { alert, blocks: inner } => quote(ui, c, *alert, inner),
        Block::List { start, items } => list(ui, c, *start, items),
        Block::Table { head, rows, .. } => table(ui, c, head, rows),
        Block::Footnote { label, blocks: inner } => {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(format!("[{label}]")).size(c.size * 0.85).color(c.pal.dim));
                ui.add_space(6.0);
                c.runs.mark(&format!("[{label}] "));
                ui.vertical(|ui| {
                    let old = c.size;
                    c.size *= 0.92;
                    blocks(ui, c, inner);
                    c.size = old;
                });
            });
        }
        Block::Rule => {
            ui.add_space(c.size * 0.2);
            rule(ui, c);
            ui.add_space(c.size * 0.2);
        }
    }
}

fn rule(ui: &mut egui::Ui, c: &Page) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, c.pal.border));
}

/// A piece of the page's text, drawn as egui draws a label and noted for the selection (`code`: a code block's).
fn text(ui: &mut egui::Ui, c: &mut Page, label: Label, code: bool) -> egui::Response {
    let (pos, galley, resp) = label.layout_in_ui(ui);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
    let shape = ui.is_rect_visible(resp.rect).then(|| {
        // (a link the Tab key has reached)
        let line = if resp.has_focus() { Stroke::new(1.0, ui.style().interact(&resp).text_color()) } else { Stroke::NONE };
        ui.painter().add(egui::epaint::TextShape::new(pos, galley.clone(), c.text).with_underline(line))
    });
    c.runs.add(galley, pos, ui.clip_rect(), shape, code, resp.is_pointer_button_down_on());
    resp
}

/// Words, styles, links and pictures, wrapping at the page's width.
fn inlines(ui: &mut egui::Ui, c: &mut Page, inl: &[Inline], size: f32, heading: bool, color: Color32) {
    c.runs.paragraph();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, size * 0.32);
        for i in inl {
            match i {
                Inline::Text { text, style, link } => {
                    let mut st = *style;
                    st.bold |= heading;
                    let (family, code_bg, fonts) = (c.family(st), c.code_bg(), c.fonts);
                    let make = |t: &str| {
                        let mut rt = RichText::new(t).size(if st.code { size * 0.9 } else { size }).family(family.clone()).color(color);
                        if st.code {
                            rt = rt.background_color(code_bg);
                        }
                        if st.strike {
                            rt = rt.strikethrough();
                        }
                        if !fonts {
                            if st.bold {
                                rt = rt.strong();
                            }
                            if st.italic {
                                rt = rt.italics();
                            }
                        }
                        rt
                    };
                    // the run in pieces around Find's matches (a match is marked, the current one in the accent)
                    let hits = find_ranges(text, c.find);
                    let mut pieces: Vec<(std::ops::Range<usize>, bool)> = vec![];
                    let mut at = 0;
                    for h in &hits {
                        if h.start > at {
                            pieces.push((at..h.start, false));
                        }
                        pieces.push((h.clone(), true));
                        at = h.end;
                    }
                    if at < text.len() || pieces.is_empty() {
                        pieces.push((at..text.len(), false));
                    }
                    for (r, hit) in pieces {
                        let mut rt = make(&text[r]);
                        let current = hit && c.hits.len() == c.current;
                        if hit {
                            rt = rt.background_color(if current { c.pal.accent } else { c.pal.amber.gamma_multiply(0.45) });
                            if current {
                                rt = rt.color(c.pal.on_accent());
                            }
                        }
                        let resp = match link {
                            Some(url) => {
                                let rt = if current { rt.underline() } else { rt.color(c.link()).underline() };
                                let r = self::text(ui, c, Label::new(rt).sense(Sense::click()), false)
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(url.as_str());
                                if r.clicked() {
                                    *c.clicked = Some(url.clone());
                                }
                                r
                            }
                            None => self::text(ui, c, Label::new(rt), false),
                        };
                        if hit {
                            c.hits.push(resp.rect);
                        }
                    }
                }
                Inline::Image { url, alt, link } => picture(ui, c, url, alt, link.as_deref(), size),
                Inline::Break => {
                    c.runs.line_break();
                    ui.end_row();
                }
            }
        }
    });
}

/// A picture from the file's folder, drawn; one from the web is not fetched, only offered as a link.
fn picture(ui: &mut egui::Ui, c: &mut Page, url: &str, alt: &str, link: Option<&str>, size: f32) {
    let local = match resolve(c.dir, url) {
        Target::File(p, _) if p.is_file() => Some(p),
        _ => None,
    };
    match local {
        Some(p) => {
            let img = egui::Image::new(format!("file://{}", p.display()))
                .fit_to_original_size(1.0)
                .max_width(c.width)
                .max_height(720.0)
                .corner_radius(6);
            let r = ui.add(img.sense(if link.is_some() { Sense::click() } else { Sense::hover() }));
            let r = if alt.is_empty() { r } else { r.on_hover_text(alt) };
            if let (Some(l), true) = (link, r.clicked()) {
                *c.clicked = Some(l.to_string());
            }
        }
        None => {
            let web = matches!(resolve(None, url), Target::Web(_));
            let label = if alt.trim().is_empty() { "picture" } else { alt.trim() };
            let rt = RichText::new(format!("[{label}]")).size(size * 0.9).color(if web { c.link() } else { c.pal.dim });
            if web {
                let r = text(ui, c, Label::new(rt.underline()).sense(Sense::click()), false)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!("A picture on the web (not loaded): {url}"));
                if r.clicked() {
                    *c.clicked = Some(link.unwrap_or(url).to_string());
                }
            } else {
                text(ui, c, Label::new(rt), false).on_hover_text(format!("Picture not found: {url}"));
            }
        }
    }
}

fn code_block(ui: &mut egui::Ui, c: &mut Page, lang: &str, text: &str) {
    c.n += 1;
    let id = c.n;
    egui::Frame::new().fill(c.code_bg()).corner_radius(8).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(lang).size(c.size * 0.72).color(c.pal.dim));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(egui::Button::new(RichText::new("Copy").size(c.size * 0.72).color(c.pal.dim)).frame(false))
                    .on_hover_text("Copy this code")
                    .clicked()
                {
                    ui.ctx().copy_text(text.to_string());
                    *c.copied = true;
                }
            });
        });
        c.runs.paragraph();
        egui::ScrollArea::horizontal().id_salt(("code", id)).scroll_source(c.scroll).show(ui, |ui| {
            let font = FontId::new(c.size * 0.86, c.family(Style { code: true, ..Default::default() }));
            // coloured by the block's language (highlight.rs); one it does not know is plain
            let mut job = egui::text::LayoutJob::default();
            let spans = highlight::spans(lang, text);
            let hits = find_ranges(text, c.find);
            // pieces cut at both the colours' and Find's edges
            let mut cuts: Vec<usize> =
                spans.iter().flat_map(|(_, r)| [r.start, r.end]).chain(hits.iter().flat_map(|r| [r.start, r.end])).collect();
            cuts.sort_unstable();
            cuts.dedup();
            let base = c.hits.len();
            for w in cuts.windows(2) {
                let (a, b) = (w[0], w[1]);
                let kind = spans.iter().find(|(_, r)| r.contains(&a)).map(|(k, _)| *k).unwrap_or(highlight::Kind::Plain);
                let mut color = match kind {
                    highlight::Kind::Plain => c.text,
                    highlight::Kind::Keyword => c.pal.accent,
                    highlight::Kind::Str => c.pal.green,
                    highlight::Kind::Number => c.pal.amber,
                    highlight::Kind::Comment => c.pal.dim,
                };
                let mut format = egui::TextFormat::simple(font.clone(), color);
                if let Some(k) = hits.iter().position(|r| r.start <= a && a < r.end) {
                    let current = base + k == c.current;
                    if current {
                        color = c.pal.on_accent();
                        format.color = color;
                    }
                    format.background = if current { c.pal.accent } else { c.pal.amber.gamma_multiply(0.45) };
                }
                job.append(&text[a..b], 0.0, format);
            }
            let resp = self::text(ui, c, Label::new(job).extend(), true);
            // the block's place for each of its matches (Find scrolls to it)
            c.hits.extend(std::iter::repeat_n(resp.rect, hits.len()));
        });
    });
}

fn quote(ui: &mut egui::Ui, c: &mut Page, alert: Option<Alert>, inner: &[Block]) {
    let (bar, name) = match alert {
        None => (c.pal.border, ""),
        Some(Alert::Note) => (c.pal.accent, "Note"),
        Some(Alert::Tip) => (c.pal.green, "Tip"),
        Some(Alert::Important) => (c.pal.accent, "Important"),
        Some(Alert::Warning) => (c.pal.amber, "Warning"),
        Some(Alert::Caution) => (c.pal.red, "Caution"),
    };
    let resp = egui::Frame::new().inner_margin(Margin { left: 16, right: 0, top: 2, bottom: 2 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if !name.is_empty() {
            let f = c.family(Style { bold: true, ..Default::default() });
            c.runs.paragraph();
            text(ui, c, Label::new(RichText::new(name).size(c.size).family(f).color(theme::readable_on_dark(bar))), false);
            c.runs.lines(1);
            c.runs.indent();
            ui.add_space(2.0);
        }
        let old = c.text;
        if alert.is_none() {
            c.text = c.pal.dim;
        }
        blocks(ui, c, inner);
        c.text = old;
    });
    let r = resp.response.rect;
    ui.painter().rect_filled(Rect::from_min_max(r.left_top(), pos2(r.left() + 3.0, r.bottom())), CornerRadius::same(2), bar);
}

fn list(ui: &mut egui::Ui, c: &mut Page, start: Option<u64>, items: &[Item]) {
    c.depth += 1;
    let bullet = (c.depth - 1).min(2);
    for (k, item) in items.iter().enumerate() {
        let mark = match (item.task, start) {
            (Some(done), _) => if done { "- [x] " } else { "- [ ] " }.to_string(),
            (None, Some(s)) => format!("{}. ", s + k as u64),
            (None, None) => "- ".to_string(),
        };
        // what is in the item is set in as far as its text, as Markdown has it (a checkbox is part of the text)
        let inside = if item.task.is_some() { 2 } else { mark.len() as isize };
        c.runs.lines(1);
        c.runs.indent();
        c.runs.mark(&mark);
        c.runs.set_in(inside);
        ui.horizontal_top(|ui| {
            let w = c.size * 1.7;
            let (rect, _) = ui.allocate_exact_size(vec2(w, c.size * 1.35), Sense::hover());
            let p = ui.painter();
            match item.task {
                Some(done) => {
                    let b = Rect::from_center_size(pos2(rect.left() + c.size * 0.6, rect.center().y), vec2(c.size * 0.82, c.size * 0.82));
                    if done {
                        p.rect_filled(b, CornerRadius::same(3), c.pal.accent);
                        let ink = Stroke::new(1.8, c.pal.on_accent());
                        let (l, m, r) = (
                            b.left_center() + vec2(b.width() * 0.2, 0.0),
                            b.center_bottom() + vec2(-b.width() * 0.08, -b.height() * 0.25),
                            b.right_top() + vec2(-b.width() * 0.2, b.height() * 0.25),
                        );
                        p.line_segment([l, m], ink);
                        p.line_segment([m, r], ink);
                    } else {
                        p.rect_stroke(b, CornerRadius::same(3), Stroke::new(1.4, c.pal.dim), egui::StrokeKind::Inside);
                    }
                }
                None => match start {
                    Some(s) => {
                        let f = FontId::new(c.size, c.family(Style::default()));
                        p.text(pos2(rect.right() - 6.0, rect.center().y), Align2::RIGHT_CENTER, format!("{}.", s + k as u64), f, c.pal.dim);
                    }
                    None => {
                        // drawn, not typed: a disc, a ring, a square (fonts often lack the ring)
                        let at = pos2(rect.left() + c.size * 0.6, rect.center().y + c.size * 0.04);
                        let r = c.size * 0.17;
                        match bullet {
                            0 => {
                                p.circle_filled(at, r, c.pal.dim);
                            }
                            1 => {
                                p.circle_stroke(at, r, Stroke::new(1.2, c.pal.dim));
                            }
                            _ => {
                                p.rect_filled(Rect::from_center_size(at, vec2(r * 1.7, r * 1.7)), CornerRadius::ZERO, c.pal.dim);
                            }
                        }
                    }
                },
            }
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width());
                blocks(ui, c, &item.blocks);
            });
        });
        c.runs.set_in(-inside);
        if k + 1 < items.len() {
            ui.add_space(c.size * 0.2);
        }
    }
    c.depth -= 1;
}

fn table(ui: &mut egui::Ui, c: &mut Page, head: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) {
    c.n += 1;
    let id = c.n;
    let cols = head.len().max(rows.iter().map(|r| r.len()).max().unwrap_or(0)).max(1);
    let cell_w = ((c.width - 40.0) / cols as f32 - 18.0).max(110.0);
    egui::ScrollArea::horizontal().id_salt(("table", id)).scroll_source(c.scroll).show(ui, |ui| {
        egui::Frame::new().stroke(Stroke::new(1.0, c.pal.border)).corner_radius(6).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
            egui::Grid::new(("grid", id)).striped(true).spacing([18.0, 8.0]).show(ui, |ui| {
                for (k, row) in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)).enumerate() {
                    let mut drawn = vec![];
                    for (col, cell) in row.iter().enumerate() {
                        c.runs.cell(col, k == 0);
                        let r = ui.vertical(|ui| {
                            ui.set_max_width(cell_w);
                            inlines(ui, c, cell, c.size * 0.95, k == 0, c.text);
                        });
                        drawn.push(r.response.rect);
                    }
                    c.runs.row(&drawn);
                    ui.end_row();
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_go_where_they_point() {
        let d = std::env::temp_dir().join(format!("notes-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("other doc.md"), "# x").unwrap();
        assert_eq!(resolve(Some(&d), "#Some-Heading"), Target::Anchor("some-heading".into()));
        assert_eq!(resolve(Some(&d), "https://example.org/a"), Target::Web("https://example.org/a".into()));
        assert_eq!(resolve(Some(&d), "mailto:me@example.org"), Target::Web("mailto:me@example.org".into()));
        assert_eq!(resolve(Some(&d), "other%20doc.md#Part"), Target::File(d.join("other doc.md"), Some("part".into())));
        assert_eq!(resolve(Some(&d), &format!("file://{}/other%20doc.md", d.display())), Target::File(d.join("other doc.md"), None));
        assert!(matches!(resolve(Some(&d), "missing.md"), Target::Missing(_)));
        assert_eq!(percent_decode("a%20b%2"), "a b%2");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_heading_is_told_from_a_file_name_with_a_hash() {
        let d = std::env::temp_dir().join(format!("notes-heading-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("C#")).unwrap();
        for name in ["a.md", "b#part.md", "C#/a.md"] {
            std::fs::write(d.join(name), "# x").unwrap();
        }
        let of = |name: &str| file_and_heading(&d.join(name));
        assert_eq!(of("a.md#what-is-new"), Some((d.join("a.md"), "what-is-new".into())));
        assert_eq!(of("a.md#What is new?"), Some((d.join("a.md"), "what-is-new".into())), "the heading's own words");
        assert_eq!(of("C#/a.md#x"), Some((d.join("C#/a.md"), "x".into())));
        assert_eq!(of("a.md#C# and F#"), Some((d.join("a.md"), "c-and-f".into())), "a # in the heading");
        for whole in ["a.md", "b#part.md", "C#/a.md", "C#/new.md", "new#part.md", "a.md#"] {
            assert_eq!(of(whole), None, "{whole}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn markdown_files_are_known_by_their_name() {
        assert!(is_markdown(Path::new("/a/README.md")));
        assert!(is_markdown(Path::new("/a/notes.MARKDOWN")));
        assert!(is_markdown(Path::new("/a/README")));
        assert!(!is_markdown(Path::new("/a/answers.txt")));
        assert!(readable_here(Path::new("x.log")) && !readable_here(Path::new("x.png")));
    }

    #[test]
    fn the_page_finds_what_the_source_finds() {
        assert_eq!(find_ranges("Proteus reads proteus", "PROTEUS"), [0..7, 14..21]);
        assert_eq!(find_ranges("café Café", "café"), [0..5, 6..11]);
        assert!(find_ranges("anything", "").is_empty());
    }
}
