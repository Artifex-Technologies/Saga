//! Drawing on a page (ink.rs holds what is drawn): the tools, what the pen (or the mouse, or a finger when Notes is set to
//! draw with one) does with each, and how the ink is painted.
//!
//! Each frame the page (page.rs) is laid out first; then this draws over it in the page's own scroll area, in page units
//! scaled to the window: the paper, the pictures behind the text and the highlighter's strokes go under the text (into a
//! place page.rs keeps in the painter), the rest over it. A finished stroke is turned into triangles once and kept (by the
//! stroke, the scale and the text colour): a long page redraws by copying them, and only what is in view is copied. Nothing
//! is drawn while nothing changes; holding the pen still at the end of a stroke is the one wait (to straighten it).

use crate::ink::{self, Colour, Kind, Label, Paper, Picture, Place, Sheet, Stroke};
use crate::page::Laid;
use eframe::egui::{
    self,
    epaint::{Mesh, PathShape, PathStroke, TessellationOptions, Tessellator, Vertex},
    pos2, vec2, Color32, FontId, Key, Pos2, Rect, Sense, Shape, Vec2,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use yggdrasil_ui::theme::Palette;

/// Held this long (seconds) without moving at the end of a stroke, the stroke is straightened.
const HOLD: f64 = 0.55;
/// Moving less than this (screen points) counts as holding still.
const STILL: f32 = 3.0;
/// A stroke begun this close (screen points) to the ruler's edge runs along it.
const SNAP: f32 = 26.0;
/// The ruler: half its length and half its width (page units).
const RULER_HALF: f32 = 320.0;
const RULER_BAND: f32 = 34.0;
/// The paper's squares and dots, this far apart (page units).
const PAPER_STEP: f32 = 24.0;
/// A selection's and a picture's corner handles, this big (screen points).
const HANDLE: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Pencil,
    Marker,
    Highlighter,
    Eraser,
    Lasso,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Fill,
    Text,
}

impl Tool {
    /// Each tool, its name on the toolbar and what it does.
    pub const ALL: [(Tool, &'static str, &'static str); 12] = [
        (Tool::Pen, "Pen", "Pen: an even line"),
        (Tool::Pencil, "Pencil", "Pencil: a thinner, lighter line"),
        (Tool::Marker, "Marker", "Marker: a broad line"),
        (Tool::Highlighter, "Highlighter", "Highlighter: a broad see-through line under the text"),
        (Tool::Eraser, "Eraser", "Eraser: whole strokes, or the part of a stroke it passes over"),
        (Tool::Lasso, "Lasso", "Lasso: draw round ink to select it, then drag it or its corners; drag a picture or its corners"),
        (Tool::Line, "Line", "Straight line (or hold the pen still at the end of a stroke)"),
        (Tool::Arrow, "Arrow", "Arrow"),
        (Tool::Rect, "Rectangle", "Rectangle"),
        (Tool::Ellipse, "Ellipse", "Ellipse"),
        (Tool::Fill, "Fill", "Fill: tap inside a closed shape to fill it with the colour"),
        (Tool::Text, "Text", "Text: tap the page to put a label there, or a label to change it"),
    ];

    fn kind(self) -> Option<Kind> {
        Some(match self {
            Tool::Pen => Kind::Pen,
            Tool::Pencil => Kind::Pencil,
            Tool::Marker => Kind::Marker,
            Tool::Highlighter => Kind::Highlighter,
            Tool::Line => Kind::Line,
            Tool::Arrow => Kind::Arrow,
            Tool::Rect => Kind::Rect,
            Tool::Ellipse => Kind::Ellipse,
            _ => return None,
        })
    }

    /// Draws in a colour (the palette shows for it).
    pub fn coloured(self) -> bool {
        !matches!(self, Tool::Eraser | Tool::Lasso)
    }

    /// Has widths (or sizes) to choose from.
    pub fn sized(self) -> bool {
        !matches!(self, Tool::Lasso | Tool::Fill)
    }
}

/// The widths (or the eraser's and a label's sizes) to choose from.
pub const SIZES: [&str; 3] = ["Thin", "Medium", "Thick"];

/// The width of a tool's line (page units; the eraser: how far it reaches each way; text: its size).
pub fn width(tool: Tool, size: usize) -> f32 {
    let w: [f32; 3] = match tool {
        Tool::Pencil => [1.0, 1.8, 3.0],
        Tool::Marker => [5.0, 8.0, 12.0],
        Tool::Highlighter => [12.0, 18.0, 26.0],
        Tool::Eraser => [5.0, 10.0, 22.0],
        Tool::Text => [14.0, 18.0, 26.0],
        _ => [1.5, 2.5, 4.0],
    };
    w[size.min(2)]
}

/// The palette: the page's text colour first (light on a dark page, dark on a light one), then colours that read on both.
pub const PALETTE: [(Colour, &str); 7] = [
    (Colour::Text, "Ink"),
    (Colour::Rgba([0xe5, 0x48, 0x4d, 0xff]), "Red"),
    (Colour::Rgba([0xf5, 0x9e, 0x0b, 0xff]), "Orange"),
    (Colour::Rgba([0xfa, 0xcc, 0x15, 0xff]), "Yellow"),
    (Colour::Rgba([0x22, 0xc5, 0x5e, 0xff]), "Green"),
    (Colour::Rgba([0x3b, 0x82, 0xf6, 0xff]), "Blue"),
    (Colour::Rgba([0xa8, 0x55, 0xf7, 0xff]), "Purple"),
];

/// The ruler on the page: its middle (page units) and its angle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ruler {
    pub center: Pos2,
    pub angle: f32,
}

impl Ruler {
    fn dir(self) -> Vec2 {
        vec2(self.angle.cos(), self.angle.sin())
    }
    fn normal(self) -> Vec2 {
        vec2(-self.angle.sin(), self.angle.cos())
    }
    /// How far along it and across it `p` is.
    fn local(self, p: Pos2) -> (f32, f32) {
        ((p - self.center).dot(self.dir()), (p - self.center).dot(self.normal()))
    }
    fn knob(self) -> Pos2 {
        self.center + self.dir() * (RULER_HALF - 26.0)
    }
    /// The edge a stroke begun at `p` runs along (its side), when `p` is just outside one.
    fn edge_near(self, p: Pos2, reach: f32) -> Option<f32> {
        let (along, across) = self.local(p);
        (along.abs() <= RULER_HALF && across.abs() > RULER_BAND && across.abs() - RULER_BAND <= reach).then(|| across.signum())
    }
    /// `p` put on the edge on `side`.
    fn onto(self, p: Pos2, side: f32) -> Pos2 {
        let (along, _) = self.local(p);
        self.center + self.dir() * along.clamp(-RULER_HALF, RULER_HALF) + self.normal() * side * RULER_BAND
    }
}

/// What is chosen on the toolbar (the same for every tab, while Notes runs).
pub struct Tools {
    pub tool: Tool,
    pub colour: Colour,
    pub size: usize,
    /// The eraser takes whole strokes (else the part it passes over).
    pub whole: bool,
    pub ruler: Option<Ruler>,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools { tool: Tool::Pen, colour: Colour::Text, size: 1, whole: true, ruler: None }
    }
}

/// What the page is drawn with this frame: the Draw switch, whether the press now is a finger (and fingers draw), which press
/// it is, and whether this is a page (pictures and paper) or a drawing on a file outside the Notes folder.
#[derive(Clone, Copy, Debug, Default)]
pub struct Input {
    pub draw: bool,
    pub finger: bool,
    pub finger_draws: bool,
    pub gesture: u64,
    pub page: bool,
}

enum Live {
    Ink {
        kind: Kind,
        pts: Vec<Pos2>,
        still_at: Pos2,
        still_since: f64,
        straight: Option<Kind>,
        edge: Option<f32>,
    },
    Shape {
        kind: Kind,
        a: Pos2,
        b: Pos2,
        edge: Option<f32>,
    },
    Erase {
        any: bool,
        last: Pos2,
    },
    Lasso(Vec<Pos2>),
    Move {
        from: Pos2,
        to: Pos2,
    },
    Scale {
        pivot: Pos2,
        from: Pos2,
        to: Pos2,
    },
    Ruler {
        from: Pos2,
        was: Ruler,
        turn: bool,
    },
    /// A finger on the page when fingers do not draw: it scrolls.
    Scroll,
}

/// A label being written: which one (none: a new one), where (page units), its text.
struct Writing {
    index: Option<usize>,
    at: Pos2,
    text: String,
    focus: bool,
}

/// A tab's drawing as it goes: the stroke being drawn, the selection, a label being written, the strokes' shapes kept, and
/// where the page was last laid out.
#[derive(Default)]
pub struct Canvas {
    live: Option<Live>,
    gesture: u64,
    sel: Vec<usize>,
    sel_labels: Vec<usize>,
    /// The picture picked (the Lasso tool): its outline and corner handles show.
    pub picture: Option<usize>,
    /// A picture being dragged (its index and how far) or resized (its index and by how much).
    pic_move: Option<(usize, Vec2)>,
    pic_scale: Option<(usize, f32)>,
    writing: Option<Writing>,
    cache: HashMap<u64, (u64, Arc<Mesh>)>,
    /// The page's column, its scale and the part in view (screen), as last laid out.
    pub view: Option<(Rect, f32, Rect)>,
}

impl Canvas {
    /// The selection and a label being written let go (the ink changed under them).
    pub fn forget(&mut self) {
        self.sel.clear();
        self.sel_labels.clear();
        self.picture = None;
        self.writing = None;
        self.live = None;
    }

    /// Something is selected (Delete removes it).
    pub fn has_selection(&self) -> bool {
        !self.sel.is_empty() || !self.sel_labels.is_empty() || self.picture.is_some()
    }

    /// The point on the page (page units) under screen point `p`, as last laid out.
    pub fn page_point(&self, p: Pos2) -> Option<Pos2> {
        let (col, s, _) = self.view?;
        Some(((p - col.min) / s).to_pos2())
    }

    /// The middle of the page in view (page units).
    pub fn view_center(&self) -> Option<Pos2> {
        let (col, s, clip) = self.view?;
        Some(((pos2(col.center().x, clip.center().y) - col.min) / s).to_pos2())
    }
}

/// What a frame of drawing did to the page.
#[derive(Default)]
pub struct Outcome {
    /// The page's ink changed (to be saved).
    pub changed: bool,
}

/// How tall the page's ink reaches (page units from its top), for the page to be at least that tall.
pub fn extent(sheet: &Sheet) -> f32 {
    let mut bottom: f32 = 0.0;
    for s in &sheet.ink.strokes {
        bottom = bottom.max(sheet.origin(s.anchor) + s.bbox().max.y + s.width);
    }
    for l in &sheet.ink.labels {
        bottom = bottom.max(sheet.origin(l.anchor) + l.at.y + l.size * 1.5);
    }
    for p in &sheet.ink.pictures {
        if !p.place.in_layout() || p.anchor.is_none() {
            bottom = bottom.max(sheet.origin(p.anchor) + p.at.y + p.size.y);
        }
    }
    bottom
}

/// The pictures the text makes room for, for page.rs: by the index of their block now.
pub fn floats(sheet: &Sheet) -> Vec<crate::page::Float> {
    sheet
        .ink
        .pictures
        .iter()
        .enumerate()
        .filter(|(_, p)| p.place.in_layout())
        .filter_map(|(k, p)| {
            let block = sheet.index_of(p.anchor?)?;
            Some(crate::page::Float { block, place: p.place, size: p.size, x: p.at.x, pic: k })
        })
        .collect()
}

/// Copies `m` into `out`, moved by `d`.
fn append_moved(out: &mut Mesh, m: &Mesh, d: Vec2) {
    let base = out.vertices.len() as u32;
    out.indices.extend(m.indices.iter().map(|i| i + base));
    out.vertices.extend(m.vertices.iter().map(|v| Vertex { pos: v.pos + d, ..*v }));
}

/// The triangles of stroke `s` at `scale` (screen points from its block's top-left), the text colour being `text`.
fn mesh_of(s: &Stroke, scale: f32, text: Color32, ppp: f32) -> Mesh {
    let mut tess = Tessellator::new(ppp, TessellationOptions::default(), [1, 1], vec![]);
    let mut mesh = Mesh::default();
    let colour = s.colour.resolve(text).gamma_multiply(s.kind.alpha());
    let pts: Vec<Pos2> = s.pts.iter().map(|p| pos2(p.x * scale, p.y * scale)).collect();
    let w = (s.width * scale).max(0.6);
    if let (Some(f), true) = (s.fill, s.closed && pts.len() >= 3) {
        let fc = f.resolve(text);
        let base = mesh.vertices.len() as u32;
        for p in &pts {
            mesh.colored_vertex(*p, fc);
        }
        mesh.indices.extend(ink::triangulate(&pts).into_iter().map(|i| base + i));
    }
    let disc = |tess: &mut Tessellator, mesh: &mut Mesh, at: Pos2| {
        tess.tessellate_circle(egui::epaint::CircleShape::filled(at, w / 2.0, colour), mesh);
    };
    let size = s.bbox().width().max(s.bbox().height()) * scale;
    if pts.len() < 2 || size < 0.5 {
        if let Some(p) = pts.first() {
            disc(&mut tess, &mut mesh, *p);
        }
        return mesh;
    }
    let path = PathShape { points: pts.clone(), closed: s.closed, fill: Color32::TRANSPARENT, stroke: PathStroke::new(w, colour) };
    tess.tessellate_path(&path, &mut mesh);
    // round ends, and round sharp turns, on the inks that are not see-through (a disc would show twice on those)
    if s.kind.alpha() >= 1.0 && w >= 2.0 {
        if !s.closed {
            disc(&mut tess, &mut mesh, pts[0]);
            disc(&mut tess, &mut mesh, pts[pts.len() - 1]);
        }
        for t in pts.windows(3) {
            let (a, b) = ((t[1] - t[0]).normalized(), (t[2] - t[1]).normalized());
            if a.dot(b) < 0.85 {
                disc(&mut tess, &mut mesh, t[1]);
            }
        }
    }
    if s.kind == Kind::Arrow {
        let (a, b) = (pts[pts.len() - 2], pts[pts.len() - 1]);
        let [l, r] = ink::arrow_head(a, b, w);
        tess.tessellate_path(&PathShape::convex_polygon(vec![b, l, r], colour, egui::Stroke::NONE), &mut mesh);
    }
    mesh
}

/// A stroke being drawn, as a shape (not kept).
fn live_shape(kind: Kind, colour: Color32, w: f32, pts: Vec<Pos2>, closed: bool) -> Shape {
    let colour = colour.gamma_multiply(kind.alpha());
    let mut shapes =
        vec![Shape::Path(PathShape { points: pts.clone(), closed, fill: Color32::TRANSPARENT, stroke: PathStroke::new(w, colour) })];
    if kind == Kind::Arrow && pts.len() >= 2 {
        let (a, b) = (pts[pts.len() - 2], pts[pts.len() - 1]);
        let [l, r] = ink::arrow_head(a, b, w);
        shapes.push(Shape::convex_polygon(vec![b, l, r], colour, egui::Stroke::NONE));
    }
    Shape::Vec(shapes)
}

fn shape_points(kind: Kind, a: Pos2, b: Pos2) -> (Vec<Pos2>, bool) {
    match kind {
        Kind::Rect => (ink::rect_points(a, b), true),
        Kind::Ellipse => (ink::ellipse_points(a, b), true),
        _ => (vec![a, b], false),
    }
}

/// A label's place on the page (page units), roughly as drawn.
fn label_rect(l: &Label, top: f32) -> Rect {
    Rect::from_min_size(l.at + vec2(0.0, top), vec2((l.text.chars().count().max(1) as f32) * l.size * 0.56, l.size * 1.3))
}

/// Where picture `k` is on screen: where the text made room for it, else its own place.
fn picture_rect(sheet: &Sheet, laid: &Laid, k: usize) -> Rect {
    if let Some((_, r)) = laid.floats.iter().find(|(p, _)| *p == k) {
        return *r;
    }
    let p = &sheet.ink.pictures[k];
    let at = laid.column.min + (p.at.to_vec2() + vec2(0.0, sheet.origin(p.anchor))) * laid.scale;
    Rect::from_min_size(at, p.size * laid.scale)
}

/// The bounds of the selection (page units).
fn selection_rect(sheet: &Sheet, cv: &Canvas) -> Rect {
    let mut r = Rect::NOTHING;
    for &k in &cv.sel {
        if let Some(s) = sheet.ink.strokes.get(k) {
            r = r.union(s.bbox().translate(vec2(0.0, sheet.origin(s.anchor))).expand(s.width / 2.0));
        }
    }
    for &k in &cv.sel_labels {
        if let Some(l) = sheet.ink.labels.get(k) {
            r = r.union(label_rect(l, sheet.origin(l.anchor)));
        }
    }
    r
}

fn corners(r: Rect) -> [Pos2; 4] {
    [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// The block under `y` (page units) and its top: what something put there belongs to (none: the page itself).
fn anchor_for(sheet: &Sheet, y: f32) -> (Option<u32>, f32) {
    match sheet.anchor_at(y) {
        Some((id, top)) => (Some(id), top),
        None => (None, 0.0),
    }
}

/// A stroke drawn at `abs` (page units from the page's top) added to the page, belonging to the block it begins in.
fn add_stroke(sheet: &mut Sheet, kind: Kind, colour: Colour, width: f32, abs: Vec<Pos2>, closed: bool) {
    let Some(first) = abs.first() else { return };
    let (anchor, top) = anchor_for(sheet, first.y);
    let pts = abs.into_iter().map(|p| p - vec2(0.0, top)).collect();
    sheet.checkpoint();
    sheet.ink.strokes.push(Arc::new(Stroke::new(kind, colour, width, pts, closed, anchor)));
}

/// The eraser at `p` (page units), reaching `r`.
fn erase_at(sheet: &mut Sheet, p: Pos2, r: f32, whole: bool) -> bool {
    let mut any = false;
    let mut k = 0;
    while k < sheet.ink.strokes.len() {
        let s = sheet.ink.strokes[k].clone();
        let top = sheet.origin(s.anchor);
        if whole {
            if ink::touches(&s, top, p, r) {
                sheet.ink.strokes.remove(k);
                any = true;
                continue;
            }
        } else if let Some(pieces) = ink::erase_part(&s, top, p, r) {
            sheet.ink.strokes.remove(k);
            let n = pieces.len();
            for (j, piece) in pieces.into_iter().enumerate() {
                sheet.ink.strokes.insert(k + j, Arc::new(piece));
            }
            k += n;
            any = true;
            continue;
        }
        k += 1;
    }
    let before = sheet.ink.labels.len();
    let origins: Vec<f32> = sheet.ink.labels.iter().map(|l| sheet.origin(l.anchor)).collect();
    let mut i = 0;
    sheet.ink.labels.retain(|l| {
        let keep = !label_rect(l, origins[i]).expand(r).contains(p);
        i += 1;
        keep
    });
    any || sheet.ink.labels.len() != before
}

/// The selection moved by `d` and scaled by `k` about `pivot` (page units); each piece belongs to the block it is over now.
fn transform_selection(sheet: &mut Sheet, cv: &Canvas, pivot: Pos2, k: f32, d: Vec2) {
    sheet.checkpoint();
    for &i in &cv.sel {
        let Some(s) = sheet.ink.strokes.get(i).cloned() else { continue };
        let top = sheet.origin(s.anchor);
        let t = s.transformed(pivot - vec2(0.0, top), k, d);
        let first = t.pts.first().map(|p| p.y + top).unwrap_or(top);
        let (anchor, top2) = anchor_for(sheet, first);
        sheet.ink.strokes[i] = Arc::new(t.shifted(anchor, top - top2));
    }
    for &i in &cv.sel_labels {
        let Some(l) = sheet.ink.labels.get(i).cloned() else { continue };
        let abs = l.at + vec2(0.0, sheet.origin(l.anchor));
        let new = pivot + (abs - pivot) * k + d;
        let (anchor, top) = anchor_for(sheet, new.y);
        sheet.ink.labels[i] = Label { anchor, at: new - vec2(0.0, top), size: (l.size * k).clamp(6.0, 200.0), ..l };
    }
}

/// The page's ink and pictures drawn over the laid-out page, and the pen's (or mouse's, or finger's) work on them.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut egui::Ui,
    laid: &Laid,
    sheet: &mut Sheet,
    cv: &mut Canvas,
    tools: &mut Tools,
    input: Input,
    pal: &Palette,
    assets: Option<&Path>,
) -> Outcome {
    let mut out = Outcome::default();
    sheet.set_tops(&laid.tops);
    let clip = ui.clip_rect();
    cv.view = Some((laid.column, laid.scale, clip));
    if input.draw {
        handle(ui, laid, sheet, cv, tools, input, &mut out);
    } else {
        cv.live = None;
        cv.sel.clear();
        cv.sel_labels.clear();
        commit_label(sheet, cv, tools, &mut out);
    }
    paint(ui, laid, sheet, cv, tools, input, pal, assets);
    if input.page {
        pictures(ui, laid, sheet, cv, tools, input, &mut out);
    }
    write_label(ui, laid, sheet, cv, tools, &mut out);
    out
}

/// The pen's work this frame.
fn handle(ui: &mut egui::Ui, laid: &Laid, sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, input: Input, out: &mut Outcome) {
    let (o, s) = (laid.column.min, laid.scale);
    let to_page = |p: Pos2| ((p - o) / s).to_pos2();
    let clip = ui.clip_rect();
    let id = ui.scope_id().with("notes-ink");
    let resp = ui.interact(clip, id, Sense::click_and_drag()).accessible_name("Page to draw on");
    let (down, press, latest, moves, delta, time) = ui.input(|i| {
        let moves: Vec<Pos2> = i.events.iter().filter_map(|e| if let egui::Event::PointerMoved(p) = e { Some(*p) } else { None }).collect();
        (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos(), moves, i.pointer.delta(), i.time)
    });
    // a press of its own (the pen after a finger): what was going on ends here
    if cv.gesture != input.gesture {
        cv.gesture = input.gesture;
        if !matches!(cv.live, Some(Live::Scroll) | None) {
            finish(sheet, cv, tools, s, out);
        }
        cv.live = None;
    }
    let finger_only = input.finger && !input.finger_draws;
    if cv.live.is_none() && down && resp.is_pointer_button_down_on() {
        if let Some(p) = press.or(latest) {
            if !finger_only && cv.writing.is_some() && tools.tool != Tool::Text {
                commit_label(sheet, cv, tools, out);
            }
            cv.live = if finger_only { Some(Live::Scroll) } else { begin(sheet, cv, tools, to_page(p), s, time) };
        }
    }
    let mut points: Vec<Pos2> = moves.into_iter().map(to_page).collect();
    if points.is_empty() {
        if let (true, Some(p)) = (down, latest) {
            points.push(to_page(p));
        }
    }
    if matches!(cv.live, Some(Live::Scroll)) {
        if down {
            ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
        }
    } else if cv.live.is_some() {
        for p in points {
            update(sheet, cv, tools, p, s, time);
        }
    }
    // held still at the end of a stroke: straightened
    if let Some(Live::Ink { pts, still_since, straight, kind, .. }) = &mut cv.live {
        if down && straight.is_none() && pts.len() >= 3 {
            let held = time - *still_since;
            if held >= HOLD {
                let (k, p, _) = ink::straighten(pts);
                *pts = p;
                *straight = Some(k);
                if k != Kind::Line {
                    *kind = k;
                }
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(HOLD - held + 0.01));
            }
        }
    }
    if !down && cv.live.is_some() {
        finish(sheet, cv, tools, s, out);
    }
    // a tap: fill a shape, or write a label
    if resp.clicked() && !finger_only {
        if let Some(p) = resp.interact_pointer_pos().map(to_page) {
            match tools.tool {
                Tool::Fill => fill_at(sheet, tools, p, out),
                Tool::Text => {
                    commit_label(sheet, cv, tools, out);
                    let hit = sheet.ink.labels.iter().rposition(|l| label_rect(l, sheet.origin(l.anchor)).contains(p));
                    cv.writing = Some(match hit {
                        Some(k) => {
                            let l = &sheet.ink.labels[k];
                            Writing { index: Some(k), at: l.at + vec2(0.0, sheet.origin(l.anchor)), text: l.text.clone(), focus: true }
                        }
                        None => Writing { index: None, at: p, text: String::new(), focus: true },
                    });
                }
                _ => {}
            }
        }
    }
    // Delete takes the selection away; Esc lets it go
    let typing = ui.ctx().memory(|m| m.focused().is_some());
    if cv.has_selection() && !typing {
        let (del, esc) = ui.input(|i| (i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace), i.key_pressed(Key::Escape)));
        if del {
            sheet.checkpoint();
            let (strokes, labels) = (std::mem::take(&mut cv.sel), std::mem::take(&mut cv.sel_labels));
            let mut k = 0;
            sheet.ink.strokes.retain(|_| {
                k += 1;
                !strokes.contains(&(k - 1))
            });
            let mut k = 0;
            sheet.ink.labels.retain(|_| {
                k += 1;
                !labels.contains(&(k - 1))
            });
            if let Some(p) = cv.picture.take() {
                if p < sheet.ink.pictures.len() {
                    sheet.ink.pictures.remove(p);
                }
            }
            out.changed = true;
        } else if esc {
            cv.sel.clear();
            cv.sel_labels.clear();
            cv.picture = None;
        }
    }
}

fn begin(sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, p: Pos2, s: f32, time: f64) -> Option<Live> {
    // the ruler moves (by its middle) or turns (by its knob) under any tool
    if let Some(r) = tools.ruler {
        if r.knob().distance(p) * s <= 18.0 {
            return Some(Live::Ruler { from: p, was: r, turn: true });
        }
        let (along, across) = r.local(p);
        if along.abs() <= RULER_HALF && across.abs() <= RULER_BAND {
            return Some(Live::Ruler { from: p, was: r, turn: false });
        }
    }
    let edge = tools.ruler.and_then(|r| r.edge_near(p, SNAP / s));
    let on_edge = |p: Pos2| match (tools.ruler, edge) {
        (Some(r), Some(side)) => r.onto(p, side),
        _ => p,
    };
    match tools.tool {
        Tool::Pen | Tool::Pencil | Tool::Marker | Tool::Highlighter => {
            let p = on_edge(p);
            Some(Live::Ink { kind: tools.tool.kind()?, pts: vec![p], still_at: p, still_since: time, straight: None, edge })
        }
        Tool::Line | Tool::Arrow | Tool::Rect | Tool::Ellipse => {
            let p = on_edge(p);
            Some(Live::Shape { kind: tools.tool.kind()?, a: p, b: p, edge })
        }
        Tool::Eraser => {
            sheet.checkpoint();
            let any = erase_at(sheet, p, width(Tool::Eraser, tools.size) / s.max(0.1), tools.whole);
            Some(Live::Erase { any, last: p })
        }
        Tool::Lasso => {
            if cv.sel.is_empty() && cv.sel_labels.is_empty() {
                return Some(Live::Lasso(vec![p]));
            }
            let r = selection_rect(sheet, cv);
            let near = |c: Pos2| c.distance(p) * s <= HANDLE;
            let cs = corners(r);
            if let Some(i) = cs.iter().position(|&c| near(c)) {
                return Some(Live::Scale { pivot: cs[(i + 2) % 4], from: cs[i], to: cs[i] });
            }
            if r.expand(HANDLE / s).contains(p) {
                return Some(Live::Move { from: p, to: p });
            }
            cv.sel.clear();
            cv.sel_labels.clear();
            Some(Live::Lasso(vec![p]))
        }
        Tool::Fill | Tool::Text => None,
    }
}

fn update(sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, p: Pos2, s: f32, time: f64) {
    let Some(live) = &mut cv.live else { return };
    match live {
        Live::Ink { pts, still_at, still_since, straight, edge, .. } => {
            let p = match (tools.ruler, *edge) {
                (Some(r), Some(side)) => r.onto(p, side),
                _ => p,
            };
            if p.distance(*still_at) * s > STILL {
                (*still_at, *still_since) = (p, time);
            }
            match straight {
                // straightened into a line: its end still follows the pen
                Some(Kind::Line) => {
                    if let Some(end) = pts.last_mut() {
                        *end = p;
                    }
                }
                Some(_) => {}
                None => {
                    if pts.last().is_none_or(|l| l.distance(p) * s >= 0.75) {
                        pts.push(p);
                    }
                }
            }
        }
        Live::Shape { b, edge, kind, .. } => {
            *b = match (tools.ruler, *edge, *kind) {
                (Some(r), Some(side), Kind::Line | Kind::Arrow) => r.onto(p, side),
                _ => p,
            };
        }
        Live::Erase { any, last } => {
            let r = width(Tool::Eraser, tools.size) / s.max(0.1);
            let n = ((last.distance(p) / (r / 2.0).max(0.5)).ceil() as usize).max(1);
            for k in 1..=n {
                let q = *last + (p - *last) * (k as f32 / n as f32);
                *any |= erase_at(sheet, q, r, tools.whole);
            }
            *last = p;
        }
        Live::Lasso(pts) => {
            if pts.last().is_none_or(|l| l.distance(p) * s >= 2.0) {
                pts.push(p);
            }
        }
        Live::Move { to, .. } | Live::Scale { to, .. } => *to = p,
        Live::Ruler { from, was, turn } => {
            let mut r = *was;
            if *turn {
                let v = p - r.center;
                r.angle = v.y.atan2(v.x);
                // close to level or upright: exactly so
                let step = std::f32::consts::FRAC_PI_4;
                let snapped = (r.angle / step).round() * step;
                if (r.angle - snapped).abs() < 0.03 {
                    r.angle = snapped;
                }
            } else {
                r.center = was.center + (p - *from);
            }
            tools.ruler = Some(r);
        }
        Live::Scroll => {}
    }
}

fn finish(sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, s: f32, out: &mut Outcome) {
    let Some(live) = cv.live.take() else { return };
    match live {
        Live::Ink { kind, pts, straight, .. } => {
            let (pts, closed) = match straight {
                Some(Kind::Line) | None if pts.len() < 2 => (vec![pts[0], pts[0]], false),
                Some(Kind::Line) => (pts, false),
                Some(_) => (pts, true),
                None => (ink::simplify(&ink::smooth(&pts), 0.25 / s.max(0.1)), false),
            };
            let tool = Tool::ALL.iter().map(|t| t.0).find(|t| t.kind() == Some(kind)).unwrap_or(tools.tool);
            let w = width(if matches!(kind, Kind::Rect | Kind::Ellipse) { tools.tool } else { tool }, tools.size);
            add_stroke(sheet, kind, tools.colour, w, pts, closed);
            out.changed = true;
        }
        Live::Shape { kind, a, b, .. } => {
            if a.distance(b) * s >= 2.0 {
                let (pts, closed) = shape_points(kind, a, b);
                add_stroke(sheet, kind, tools.colour, width(tools.tool, tools.size), pts, closed);
                out.changed = true;
            }
        }
        Live::Erase { any, .. } => {
            if any {
                out.changed = true;
            } else {
                sheet.drop_checkpoint();
            }
        }
        Live::Lasso(poly) => {
            if poly.len() >= 3 {
                cv.sel = (0..sheet.ink.strokes.len())
                    .filter(|&k| ink::lassoed(&poly, &sheet.ink.strokes[k], sheet.origin(sheet.ink.strokes[k].anchor)))
                    .collect();
                cv.sel_labels = (0..sheet.ink.labels.len())
                    .filter(|&k| ink::inside(&poly, label_rect(&sheet.ink.labels[k], sheet.origin(sheet.ink.labels[k].anchor)).center()))
                    .collect();
            }
        }
        Live::Move { from, to } => {
            if from.distance(to) * s >= 1.0 {
                transform_selection(sheet, cv, from, 1.0, to - from);
                out.changed = true;
            }
        }
        Live::Scale { pivot, from, to } => {
            let k = scale_of(pivot, from, to);
            if (k - 1.0).abs() > 0.005 {
                transform_selection(sheet, cv, pivot, k, Vec2::ZERO);
                out.changed = true;
            }
        }
        Live::Ruler { .. } | Live::Scroll => {}
    }
}

/// How much a corner dragged from `from` to `to` scales what lies between it and `pivot`.
fn scale_of(pivot: Pos2, from: Pos2, to: Pos2) -> f32 {
    let d = from - pivot;
    let len = d.length().max(1.0);
    ((to - pivot).dot(d) / (len * len)).clamp(0.05, 20.0)
}

fn fill_at(sheet: &mut Sheet, tools: &Tools, p: Pos2, out: &mut Outcome) {
    let hit = sheet.ink.strokes.iter().rposition(|s| {
        let top = sheet.origin(s.anchor);
        s.closed && s.pts.len() >= 3 && ink::inside(&s.pts, p - vec2(0.0, top))
    });
    if let Some(k) = hit {
        sheet.checkpoint();
        let s = sheet.ink.strokes[k].filled(Some(tools.colour));
        sheet.ink.strokes[k] = Arc::new(s);
        out.changed = true;
    }
}

/// The paper, the pictures, the ink, the labels, the selection, the stroke being drawn and the ruler.
#[allow(clippy::too_many_arguments)]
fn paint(ui: &egui::Ui, laid: &Laid, sheet: &Sheet, cv: &mut Canvas, tools: &Tools, input: Input, pal: &Palette, assets: Option<&Path>) {
    let (o, s) = (laid.column.min, laid.scale);
    let to_screen = |p: Pos2| o + p.to_vec2() * s;
    let clip = ui.clip_rect();
    let painter = ui.painter();
    let text = pal.text;
    let ppp = ui.ctx().pixels_per_point();
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (s.to_bits(), text.to_array(), ppp.to_bits()).hash(&mut h);
        h.finish()
    };
    let mut under: Vec<Shape> = vec![];
    // the paper, over the page's width and the part in view
    if input.page && sheet.paper != Paper::Blank {
        let step = PAPER_STEP * s;
        let area = Rect::from_x_y_ranges(
            laid.column.left() - step..=laid.column.right() + step,
            laid.column.top()..=clip.bottom().max(laid.column.bottom()),
        );
        let area = area.intersect(clip);
        let ink_c = pal.border.gamma_multiply(0.7);
        let first = |from: f32, origin: f32| origin + ((from - origin) / step).ceil() * step;
        if step >= 4.0 {
            let mut x = first(area.left(), laid.column.left());
            while x <= area.right() {
                let mut y = first(area.top(), laid.column.top());
                if sheet.paper == Paper::Grid {
                    under.push(Shape::line_segment([pos2(x, area.top()), pos2(x, area.bottom())], egui::Stroke::new(1.0, ink_c)));
                } else {
                    while y <= area.bottom() {
                        under.push(Shape::circle_filled(pos2(x, y), 1.4, ink_c));
                        y += step;
                    }
                }
                x += step;
            }
            if sheet.paper == Paper::Grid {
                let mut y = first(area.top(), laid.column.top());
                while y <= area.bottom() {
                    under.push(Shape::line_segment([pos2(area.left(), y), pos2(area.right(), y)], egui::Stroke::new(1.0, ink_c)));
                    y += step;
                }
            }
        }
    }
    // pictures: their own rectangles, moved or resized as they are dragged
    let mut over: Vec<Shape> = vec![];
    if input.page {
        for (k, p) in sheet.ink.pictures.iter().enumerate() {
            let mut r = picture_rect(sheet, laid, k);
            if let Some((_, d)) = cv.pic_move.filter(|m| m.0 == k) {
                r = r.translate(d);
            }
            if let Some((_, f)) = cv.pic_scale.filter(|m| m.0 == k) {
                r = Rect::from_min_size(r.min, r.size() * f);
            }
            if !r.intersects(clip) {
                continue;
            }
            let shape = picture_shape(ui, assets, p, r, pal);
            if p.place == Place::Behind {
                under.push(shape);
            } else {
                over.push(shape);
            }
        }
    }
    // the ink: each stroke's triangles made once, copied where its block is now
    let (mut front, mut back) = (Mesh::default(), Mesh::default());
    let moving = match &cv.live {
        Some(Live::Move { from, to }) => Some((*from, 1.0, *to - *from)),
        Some(Live::Scale { pivot, from, to }) => Some((*pivot, scale_of(*pivot, *from, *to), Vec2::ZERO)),
        _ => None,
    };
    let mut seen = std::collections::HashSet::new();
    for (k, st) in sheet.ink.strokes.iter().enumerate() {
        let top = sheet.origin(st.anchor);
        let target = if st.kind.behind() { &mut back } else { &mut front };
        if let (Some((pivot, f, d)), true) = (moving, cv.sel.contains(&k)) {
            let t = st.transformed(pivot - vec2(0.0, top), f, d);
            append_moved(target, &mesh_of(&t, s, text, ppp), (o - Pos2::ZERO) + vec2(0.0, top * s));
            continue;
        }
        let r =
            Rect::from_min_max(to_screen(st.bbox().min + vec2(0.0, top)), to_screen(st.bbox().max + vec2(0.0, top))).expand(st.width * s);
        if !r.intersects(clip) {
            continue;
        }
        seen.insert(st.uid());
        let mesh = match cv.cache.get(&st.uid()) {
            Some((k2, m)) if *k2 == key => m.clone(),
            _ => {
                let m = Arc::new(mesh_of(st, s, text, ppp));
                cv.cache.insert(st.uid(), (key, m.clone()));
                m
            }
        };
        append_moved(target, &mesh, (o - Pos2::ZERO) + vec2(0.0, top * s));
    }
    // strokes out of view keep their shapes while they are on the page; gone ones go
    let live: std::collections::HashSet<u64> = sheet.ink.strokes.iter().map(|s| s.uid()).collect();
    cv.cache.retain(|u, _| live.contains(u));
    if !back.is_empty() {
        under.push(Shape::mesh(back));
    }
    painter.set(laid.behind, Shape::Vec(under));
    painter.extend(over);
    if !front.is_empty() {
        painter.add(Shape::mesh(front));
    }
    // labels
    for (k, l) in sheet.ink.labels.iter().enumerate() {
        if cv.writing.as_ref().is_some_and(|w| w.index == Some(k)) {
            continue;
        }
        let mut at = l.at + vec2(0.0, sheet.origin(l.anchor));
        let mut size = l.size;
        if let (Some((pivot, f, d)), true) = (moving, cv.sel_labels.contains(&k)) {
            at = pivot + (at - pivot) * f + d;
            size *= f;
        }
        painter.text(to_screen(at), egui::Align2::LEFT_TOP, &l.text, FontId::proportional(size * s), l.colour.resolve(text));
    }
    // the selection, with its corner handles
    if cv.has_selection() && (!cv.sel.is_empty() || !cv.sel_labels.is_empty()) {
        let mut r = selection_rect(sheet, cv);
        if let Some((pivot, f, d)) = moving {
            r = Rect::from_two_pos(pivot + (r.min - pivot) * f + d, pivot + (r.max - pivot) * f + d);
        }
        let r = Rect::from_min_max(to_screen(r.min), to_screen(r.max)).expand(4.0);
        painter.rect_stroke(r, 3.0, egui::Stroke::new(1.5, pal.accent), egui::StrokeKind::Outside);
        for c in corners(r) {
            painter.rect_filled(Rect::from_center_size(c, vec2(HANDLE * 0.7, HANDLE * 0.7)), 2.0, pal.accent);
        }
    }
    // what is being drawn
    let colour = tools.colour.resolve(text);
    match &cv.live {
        Some(Live::Ink { kind, pts, straight, .. }) => {
            let closed = matches!(straight, Some(Kind::Rect | Kind::Ellipse));
            let w = width(Tool::ALL.iter().map(|t| t.0).find(|t| t.kind() == Some(*kind)).unwrap_or(tools.tool), tools.size);
            painter.add(live_shape(*kind, colour, w * s, pts.iter().map(|p| to_screen(*p)).collect(), closed));
        }
        Some(Live::Shape { kind, a, b, .. }) => {
            let (pts, closed) = shape_points(*kind, *a, *b);
            painter.add(live_shape(*kind, colour, width(tools.tool, tools.size) * s, pts.into_iter().map(to_screen).collect(), closed));
        }
        Some(Live::Lasso(pts)) => {
            let pts: Vec<Pos2> = pts.iter().map(|p| to_screen(*p)).collect();
            painter.add(Shape::dashed_line(&pts, egui::Stroke::new(1.5, pal.accent), 6.0, 4.0));
        }
        _ => {}
    }
    if input.draw && tools.tool == Tool::Eraser {
        if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| clip.contains(*p)) {
            painter.circle_stroke(p, width(Tool::Eraser, tools.size), egui::Stroke::new(1.0, pal.dim));
        }
    }
    if let (Some(r), true) = (tools.ruler, input.draw) {
        let (d, n) = (r.dir(), r.normal());
        let c = |a: f32, b: f32| to_screen(r.center + d * a + n * b);
        let band = vec![c(-RULER_HALF, -RULER_BAND), c(RULER_HALF, -RULER_BAND), c(RULER_HALF, RULER_BAND), c(-RULER_HALF, RULER_BAND)];
        painter.add(Shape::convex_polygon(band, pal.field.gamma_multiply(0.88), egui::Stroke::new(1.0, pal.border)));
        let mut t = -RULER_HALF + 20.0;
        while t < RULER_HALF - 10.0 {
            let long = ((t + RULER_HALF) as i32 / 20) % 5 == 0;
            let len = if long { 12.0 } else { 6.0 };
            for side in [-1.0, 1.0] {
                painter.line_segment([c(t, side * RULER_BAND), c(t, side * (RULER_BAND - len))], egui::Stroke::new(1.0, pal.dim));
            }
            t += 20.0;
        }
        painter.circle(to_screen(r.knob()), 9.0, pal.hover, egui::Stroke::new(1.5, pal.accent));
        let deg = (r.angle.to_degrees().rem_euclid(180.0)).round();
        painter.text(to_screen(r.center), egui::Align2::CENTER_CENTER, format!("{deg:.0}°"), FontId::proportional(12.0), pal.dim);
    }
}

/// A picture's file drawn into `r`: the picture once it is loaded; a frame with its name when it is missing.
fn picture_shape(ui: &egui::Ui, assets: Option<&Path>, p: &Picture, r: Rect, pal: &Palette) -> Shape {
    let Some(dir) = assets else { return Shape::Noop };
    let uri = format!("file://{}", dir.join(&p.file).display());
    match egui::Image::new(uri).load_for_size(ui.ctx(), r.size()) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            Shape::image(texture.id, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE)
        }
        Ok(egui::load::TexturePoll::Pending { .. }) => Shape::Noop,
        Err(_) => Shape::Vec(vec![
            Shape::rect_stroke(r, 4.0, egui::Stroke::new(1.0, pal.border), egui::StrokeKind::Inside),
            ui.fonts_mut(|f| {
                Shape::text(
                    f,
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("Picture not found: {}", p.file),
                    FontId::proportional(12.0),
                    pal.dim,
                )
            }),
        ]),
    }
}

/// The pictures as controls: right-click for their place and Delete; with the Lasso tool, dragged to move them and by their
/// corners to resize them.
fn pictures(ui: &mut egui::Ui, laid: &Laid, sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, input: Input, out: &mut Outcome) {
    let lasso = input.draw && tools.tool == Tool::Lasso;
    if input.draw && !lasso {
        return;
    }
    let (o, s) = (laid.column.min, laid.scale);
    let to_page = |p: Pos2| ((p - o) / s).to_pos2();
    enum Act {
        Place(usize, Place),
        Delete(usize),
        Move(usize, Vec2),
        Scale(usize, f32),
    }
    let mut acts = vec![];
    for k in 0..sheet.ink.pictures.len() {
        let r = picture_rect(sheet, laid, k);
        let p = &sheet.ink.pictures[k];
        let sense = if lasso { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(r, ui.scope_id().with(("notes-picture", k)), sense).accessible_name(format!("Picture {}", p.file));
        if resp.clicked() && lasso {
            cv.picture = Some(k);
            cv.sel.clear();
            cv.sel_labels.clear();
        }
        if lasso && resp.dragged() {
            cv.picture = Some(k);
            let d = cv.pic_move.filter(|m| m.0 == k).map_or(Vec2::ZERO, |m| m.1) + resp.drag_delta();
            cv.pic_move = Some((k, d));
        }
        if lasso && resp.drag_stopped() {
            if let Some((_, d)) = cv.pic_move.take() {
                acts.push(Act::Move(k, d));
            }
        }
        let place = p.place;
        resp.context_menu(|ui| {
            for (pl, _, label) in Place::ALL {
                if ui.add(egui::Button::selectable(place == pl, label)).clicked() {
                    acts.push(Act::Place(k, pl));
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Delete picture").clicked() {
                acts.push(Act::Delete(k));
                ui.close();
            }
        });
        if lasso && cv.picture == Some(k) {
            let shown = match cv.pic_scale.filter(|m| m.0 == k) {
                Some((_, f)) => Rect::from_min_size(r.min, r.size() * f),
                None => r,
            };
            ui.painter().rect_stroke(
                shown.expand(2.0),
                2.0,
                egui::Stroke::new(1.5, ui.visuals().selection.stroke.color),
                egui::StrokeKind::Outside,
            );
            for (i, c) in corners(shown).into_iter().enumerate() {
                let h = Rect::from_center_size(c, vec2(HANDLE, HANDLE));
                let hr =
                    ui.interact(h, ui.scope_id().with(("notes-picture-corner", k, i)), Sense::drag()).accessible_name("Resize the picture");
                ui.painter().rect_filled(h.shrink(2.0), 2.0, ui.visuals().selection.stroke.color);
                if hr.dragged() {
                    if let Some(at) = hr.interact_pointer_pos() {
                        let cs = corners(r);
                        cv.pic_scale = Some((k, scale_of(cs[(i + 2) % 4], cs[i], at).clamp(0.05, 10.0)));
                    }
                }
                if hr.drag_stopped() {
                    if let Some((_, f)) = cv.pic_scale.take() {
                        acts.push(Act::Scale(k, f));
                    }
                }
            }
        }
    }
    for a in acts {
        sheet.checkpoint();
        match a {
            Act::Place(k, pl) => {
                let r = picture_rect(sheet, laid, k);
                let at = to_page(r.min);
                let (anchor, top) = anchor_for(sheet, at.y);
                let p = &mut sheet.ink.pictures[k];
                p.place = pl;
                p.anchor = anchor;
                p.at = if pl.in_layout() { pos2(at.x, 0.0) } else { at - vec2(0.0, top) };
            }
            Act::Delete(k) => {
                sheet.ink.pictures.remove(k);
                cv.picture = None;
            }
            Act::Move(k, d) => {
                let at = to_page(picture_rect(sheet, laid, k).min + d);
                let (anchor, top) = anchor_for(sheet, at.y);
                let p = &mut sheet.ink.pictures[k];
                p.anchor = anchor;
                p.at = if p.place.in_layout() { pos2(at.x, 0.0) } else { at - vec2(0.0, top) };
            }
            Act::Scale(k, f) => {
                let p = &mut sheet.ink.pictures[k];
                p.size = (p.size * f).max(vec2(8.0, 8.0));
            }
        }
        out.changed = true;
    }
}

/// The label being written: a field on the page where it goes; Enter (or a tap elsewhere) keeps it, Esc drops the change, and
/// a label left empty goes.
fn write_label(ui: &mut egui::Ui, laid: &Laid, sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, out: &mut Outcome) {
    let Some(w) = &mut cv.writing else { return };
    let size = w.index.and_then(|k| sheet.ink.labels.get(k)).map_or(width(Tool::Text, tools.size), |l| l.size);
    let at = laid.column.min + w.at.to_vec2() * laid.scale;
    let r = Rect::from_min_size(at, vec2(320.0f32.max(size * laid.scale * 12.0), size * laid.scale * 1.7));
    let resp = ui.put(
        r,
        egui::TextEdit::singleline(&mut w.text).font(FontId::proportional(size * laid.scale)).hint_text("Label").desired_width(r.width()),
    );
    let resp = resp.accessible_name("Label text");
    if std::mem::take(&mut w.focus) {
        resp.request_focus();
        return;
    }
    if !resp.lost_focus() {
        return;
    }
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        cv.writing = None;
        return;
    }
    commit_label(sheet, cv, tools, out);
}

/// The label being written kept on the page (one left empty goes).
fn commit_label(sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, out: &mut Outcome) {
    let Some(w) = cv.writing.take() else { return };
    let size = w.index.and_then(|k| sheet.ink.labels.get(k)).map_or(width(Tool::Text, tools.size), |l| l.size);
    let text = w.text.trim().to_string();
    let (anchor, top) = anchor_for(sheet, w.at.y);
    let colour = tools.colour;
    match (w.index, text.is_empty()) {
        (Some(k), true) if k < sheet.ink.labels.len() => {
            sheet.checkpoint();
            sheet.ink.labels.remove(k);
        }
        (Some(k), false) if k < sheet.ink.labels.len() => {
            if sheet.ink.labels[k].text == text {
                return;
            }
            sheet.checkpoint();
            sheet.ink.labels[k].text = text;
        }
        (None, false) => {
            sheet.checkpoint();
            sheet.ink.labels.push(Label { anchor, at: w.at - vec2(0.0, top), text, colour, size });
        }
        _ => return,
    }
    out.changed = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ruler_puts_strokes_on_its_edge() {
        let r = Ruler { center: pos2(100.0, 100.0), angle: 0.0 };
        assert_eq!(r.edge_near(pos2(150.0, 100.0 + RULER_BAND + 5.0), 10.0), Some(1.0));
        assert_eq!(r.edge_near(pos2(150.0, 100.0 - RULER_BAND - 5.0), 10.0), Some(-1.0));
        assert_eq!(r.edge_near(pos2(150.0, 100.0), 10.0), None, "on the ruler itself: it moves");
        assert_eq!(r.edge_near(pos2(150.0, 300.0), 10.0), None, "far from it");
        assert_eq!(r.onto(pos2(150.0, 180.0), 1.0), pos2(150.0, 100.0 + RULER_BAND));
    }

    #[test]
    fn corners_scale_what_they_hold() {
        assert!((scale_of(pos2(0.0, 0.0), pos2(10.0, 10.0), pos2(20.0, 20.0)) - 2.0).abs() < 1e-5);
        assert!((scale_of(pos2(0.0, 0.0), pos2(10.0, 10.0), pos2(5.0, 5.0)) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_stroke_is_turned_into_triangles_once_per_look() {
        let s = Stroke::new(Kind::Marker, Colour::Text, 8.0, vec![pos2(0.0, 0.0), pos2(40.0, 0.0), pos2(40.0, 40.0)], false, None);
        let m = mesh_of(&s, 1.0, Color32::WHITE, 1.0);
        assert!(!m.vertices.is_empty() && m.indices.len().is_multiple_of(3));
        let mut f = Stroke::new(Kind::Ellipse, Colour::Text, 2.0, ink::ellipse_points(pos2(0.0, 0.0), pos2(40.0, 20.0)), true, None);
        f.fill = Some(Colour::Rgba([255, 0, 0, 255]));
        let m = mesh_of(&f, 2.0, Color32::WHITE, 1.0);
        assert!(m.vertices.iter().any(|v| v.color == Color32::RED), "filled");
        assert!(m.vertices.iter().all(|v| v.pos.x <= 84.0 && v.pos.y <= 44.0), "at its scale");
    }
}
