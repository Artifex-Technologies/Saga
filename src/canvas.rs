//! Drawing on a page (ink.rs holds what is drawn): the tools, what the pen (or the mouse, or a finger when Notes is set to
//! draw with one) does with each, and how the ink is painted.
//!
//! Each frame the page (page.rs) is laid out first; then this draws over it in the page's own scroll area, in page units
//! scaled to the window: the paper, the pictures behind the text and the highlighter's strokes go under the text (into a
//! place page.rs keeps in the painter), the rest over it. A finished stroke is turned into triangles once and kept (by the
//! stroke, the scale and the text colour): a long page redraws by copying them, and only what is in view is copied. Where a pen
//! has drawn with the pencil, or there is very much ink, it is kept as pictures instead (tiles.rs). Nothing is drawn while
//! nothing changes; holding the pen still at the end of a stroke is the one wait (to straighten it).
//!
//! A pen that is read as one (pen.rs) gives its pressure and tilt with each of its moves: they shape the Pen's, the Pencil's
//! and the Marker's line (nib.rs). The mouse's and a finger's line is even, and so is every tool's along the ruler.

use crate::ink::{self, Colour, Kind, Label, Paper, Picture, Place, Sheet, Stroke};
use crate::nib::{self, Nib};
use crate::page::Laid;
use crate::pen::{InHand, Press};
use crate::tiles::{self, Growing, Tiles};
use eframe::egui::{
    self,
    epaint::{Mesh, PathShape, PathStroke, TessellationOptions, Tessellator, Vertex},
    pos2, vec2, Color32, FontId, Key, Pos2, Rect, Sense, Shape, Vec2,
};
use std::collections::HashMap;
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
        (Tool::Pen, "Pen", "Pen: a line that a pen makes thicker as you press harder"),
        (Tool::Pencil, "Pencil", "Pencil: a thinner, lighter line; with a pen, darker as you press harder and broad when you tilt it"),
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
    /// The pen's eraser end is near: it erases, whichever tool is chosen.
    pub flipped: bool,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools { tool: Tool::Pen, colour: Colour::Text, size: 1, whole: true, ruler: None, flipped: false }
    }
}

impl Tools {
    /// The tool in hand: the one chosen, or the Eraser while the pen is turned round.
    pub fn in_hand(&self) -> Tool {
        if self.flipped {
            Tool::Eraser
        } else {
            self.tool
        }
    }
}

/// What the page is drawn with this frame: the Draw switch, whether the press now is a finger (and fingers draw), which press
/// it is, whether the one before was the hand's (`Touches::palm`), and the pen.
#[derive(Clone, Copy, Debug)]
pub struct Input<'a> {
    pub draw: bool,
    pub finger: bool,
    pub finger_draws: bool,
    pub gesture: u64,
    pub palm: bool,
    pub pen: &'a InHand,
}

enum Live {
    Ink {
        kind: Kind,
        pts: Vec<Pos2>,
        /// What the pen makes of the line at each point (none: it is even).
        nibs: Vec<Nib>,
        /// The line as drawn so far, when it is see-through.
        growing: Growing,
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

/// The scale, the pixels and the text colour that a stroke's triangles were made for.
type Look = (u32, u32, Color32);

/// The strokes' triangles, by the stroke, with how much they cover.
#[derive(Default)]
struct Kept {
    of: HashMap<u64, (Look, Arc<Mesh>, f32)>,
    /// How many corners they have (`size_of`), all together.
    size: usize,
}

/// One layer of the page's ink as it is drawn: the strokes' triangles or, where those do not do, pictures.
#[derive(Default)]
struct Layer {
    cache: Kept,
    tiles: Tiles,
    /// The selection's own while it is moved.
    held: Tiles,
    /// More than `MANY` corners were in view; and more than `MOST`.
    many: bool,
    most: bool,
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
    /// The pointer is over the page itself (no menu or box between).
    over: bool,
    /// The ink under the text and over it.
    back: Layer,
    front: Layer,
    /// The page's column, its scale and the part in view (screen), as last laid out.
    pub view: Option<(Rect, f32, Rect)>,
    /// Where the text's blocks began then (page units).
    pub tops: Vec<f32>,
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

    /// Something is being drawn or written that is not on the page yet.
    pub fn busy(&self) -> bool {
        self.live.is_some() || self.writing.is_some()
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
        bottom = bottom.max(sheet.origin(s.anchor) + s.bbox().max.y + s.reach() * 2.0);
    }
    for l in &sheet.ink.labels {
        bottom = bottom.max(sheet.origin(l.anchor) + l.at.y + l.shown_size() * 1.5);
    }
    for p in &sheet.ink.pictures {
        if !p.place.in_layout() || p.anchor.is_none() {
            bottom = bottom.max(sheet.origin(p.anchor) + p.at.y + p.size.y);
        }
    }
    bottom.min(ink::FAR)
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
            Some(crate::page::Float { block, place: p.place, size: p.size.min(Vec2::splat(ink::FAR)), x: p.at.x, pic: k })
        })
        .collect()
}

/// So many corners of triangles in view are copied in each frame; a page with more is kept as pictures, which cost nothing more in
/// a frame however much ink there is.
const MANY: usize = 1 << 20;
/// Never more than this in a frame's layer, not even until the pictures are done. All that egui draws in a frame goes into one
/// buffer for the corners (20 bytes each) and one for the triangles (as much), of 256 MiB at the most, which it doubles when it
/// needs more: past 128 MiB the program could end. This is 50 for each layer.
const MOST: usize = 5 << 19;

/// Nor so many triangles that they cover the window more often than this, all put together: a few broad lines that lie over
/// themselves a thousand times would keep the graphics card busy for seconds. (Dense shading all over it covers it 50 times.)
const COVERS: f32 = 200.0;
/// The triangles that are kept have so many corners (`size_of`) at the most.
const KEPT: usize = 1 << 22;

/// How much `m` covers, its triangles put together.
fn area_of(m: &Mesh) -> f32 {
    let at = |k: u32| m.vertices[k as usize].pos;
    let area = |t: &[u32; 3]| {
        let (p, q) = (at(t[1]) - at(t[0]), at(t[2]) - at(t[0]));
        (p.x * q.y - p.y * q.x).abs() / 2.0
    };
    m.indices.as_chunks::<3>().0.iter().map(area).sum()
}

/// What `m` counts for that. (A corner is in few triangles; a file from elsewhere is not asked to keep to that.)
fn size_of(m: &Mesh) -> usize {
    m.vertices.len().max(m.indices.len() / 5)
}

/// Copies `m` into `out`, moved by `d`.
fn append_moved(out: &mut Mesh, m: &Mesh, d: Vec2) {
    let base = out.vertices.len() as u32;
    out.indices.extend(m.indices.iter().map(|i| i + base));
    out.vertices.extend(m.vertices.iter().map(|v| Vertex { pos: v.pos + d, ..*v }));
}

/// The triangles of stroke `s` at `scale` (screen points from its block's top-left), the text colour being `text`. (A see-through
/// line that a pen shaped is darker in them where it crosses itself.) Of a `long` one only what is not its line: its fill and an
/// arrow's head.
fn mesh_of(s: &Stroke, scale: f32, text: Color32, ppp: f32) -> Mesh {
    let mut tess = Tessellator::new(ppp, TessellationOptions::default(), [1, 1], vec![]);
    let mut mesh = Mesh::default();
    let colour = s.ink(text);
    if !s.long() {
        let dots = s.dots(scale);
        if !dots.is_empty() {
            return nib::strip(&dots, colour, 1.0 / ppp);
        }
    }
    let pts: Vec<Pos2> = s.pts.iter().map(|p| pos2(p.x * scale, p.y * scale)).collect();
    let w = (s.wide() * scale).max(0.6);
    if let (Some(f), true) = (s.fill, s.closed && pts.len() >= 3) {
        let fc = f.resolve(text);
        let (corners, triangles) = ink::filling(&pts, 1.0 / ppp);
        for p in corners {
            mesh.colored_vertex(p, fc);
        }
        mesh.indices.extend(triangles);
    }
    let disc = |tess: &mut Tessellator, mesh: &mut Mesh, at: Pos2| {
        tess.tessellate_circle(egui::epaint::CircleShape::filled(at, w / 2.0, colour), mesh);
    };
    let size = s.bbox().width().max(s.bbox().height()) * scale;
    let line = !s.long();
    if pts.len() < 2 || size < 0.5 {
        if let Some(p) = pts.first().filter(|_| line) {
            disc(&mut tess, &mut mesh, *p);
        }
        return mesh;
    }
    if line {
        let path = PathShape { points: pts.clone(), closed: s.closed, fill: Color32::TRANSPARENT, stroke: PathStroke::new(w, colour) };
        tess.tessellate_path(&path, &mut mesh);
    }
    // round ends, and round sharp turns, on the inks that are not see-through (a disc would show twice on those)
    if line && s.kind.alpha() >= 1.0 && w >= 2.0 {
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
    let (size, chars) = (l.shown_size(), l.shown_text().chars().count().max(1));
    Rect::from_min_size(l.at + vec2(0.0, top), vec2(chars as f32 * size * 0.56, size * 1.3))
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
            r = r.union(s.bbox().translate(vec2(0.0, sheet.origin(s.anchor))).expand(s.reach()));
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

/// A stroke drawn at `abs` (page units from the page's top; `nibs`: as a pen shaped it) added to the page, belonging to the
/// block it begins in.
fn add_stroke(sheet: &mut Sheet, kind: Kind, colour: Colour, width: f32, abs: Vec<Pos2>, nibs: Vec<Nib>, closed: bool) {
    let Some(first) = abs.first() else { return };
    let (anchor, top) = anchor_for(sheet, first.y);
    let pts = abs.into_iter().map(|p| p - vec2(0.0, top)).collect();
    sheet.checkpoint();
    sheet.ink.strokes.push(Arc::new(Stroke::new(kind, colour, width, pts, closed, anchor).with_nibs(nibs)));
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
        // (one that is only moved keeps what its file says)
        let size = if k == 1.0 { l.size } else { (l.shown_size() * k).clamp(6.0, ink::LARGEST_LABEL) };
        sheet.ink.labels[i] = Label { anchor, at: new - vec2(0.0, top), size, ..l };
    }
}

/// The page's ink and pictures drawn over the laid-out page, and the pen's (or mouse's, or finger's) work on them.
#[allow(clippy::too_many_arguments)]
pub fn show(ui: &mut egui::Ui, laid: &Laid, sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, input: Input, pal: &Palette) -> Outcome {
    let mut out = Outcome::default();
    sheet.set_tops(&laid.tops);
    let clip = ui.clip_rect();
    cv.view = Some((laid.column, laid.scale, clip));
    cv.tops.clone_from(&laid.tops);
    if input.draw {
        handle(ui, laid, sheet, cv, tools, input, &mut out);
    } else {
        out = let_go(sheet, cv, tools);
        cv.sel.clear();
        cv.sel_labels.clear();
    }
    paint(ui, laid, sheet, cv, tools, input, pal);
    pictures(ui, laid, sheet, cv, tools, input, &mut out);
    write_label(ui, laid, sheet, cv, tools, &mut out);
    out
}

/// What is being drawn or written is on the page as it is now, as if the pen had been lifted: Draw is switched off, or the note is
/// closed.
pub fn let_go(sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools) -> Outcome {
    let mut out = Outcome::default();
    finish(sheet, cv, tools, cv.view.map_or(1.0, |v| v.1), &mut out);
    commit_label(sheet, cv, tools, &mut out);
    out
}

/// What of this frame's input draws: how the pen is pressed where it comes down (none: not the pen's press), and the moves
/// while it is `down`, each with its press (a hand coming down or lifting leaves no hook at a stroke's ends). `presses`: one
/// for each move (`InHand::moves`).
fn drawn(events: &[egui::Event], presses: &[Option<Press>], mut down: bool) -> (Option<Press>, Vec<(Pos2, Option<Press>)>) {
    let mut presses = presses.iter().copied();
    let (mut now, mut start, mut out) = (None, None, vec![]);
    for e in events {
        match e {
            egui::Event::PointerMoved(p) => {
                now = presses.next().flatten();
                if down {
                    out.push((*p, now));
                }
            }
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed, .. } => {
                down = *pressed;
                if down {
                    start = now;
                    out.clear();
                }
            }
            _ => {}
        }
    }
    (start, out)
}

/// What `press` makes of a line of `kind` (none: it stays even).
fn nib_of(kind: Kind, press: Option<Press>) -> Option<Nib> {
    let p = press?;
    Nib::of(kind, p.hard?, p.tilt)
}

/// What the hand was doing on the page when the pen came near leaves no mark.
fn take_back(sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, out: &mut Outcome) {
    match cv.live.take() {
        // (it may have been written meanwhile without what is back now)
        Some(Live::Erase { any, .. }) => {
            sheet.take_back();
            out.changed |= any;
        }
        Some(Live::Ruler { was, .. }) => tools.ruler = Some(was),
        _ => {}
    }
    (cv.pic_move, cv.pic_scale) = (None, None);
}

/// The pen's work this frame.
fn handle(ui: &mut egui::Ui, laid: &Laid, sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, input: Input, out: &mut Outcome) {
    let (o, s) = (laid.column.min, laid.scale);
    let to_page = |p: Pos2| ((p - o) / s).to_pos2();
    let clip = ui.clip_rect();
    let id = ui.scope_id().with("notes-ink");
    let resp = ui.interact(clip, id, Sense::click_and_drag()).accessible_name("Page to draw on");
    cv.over = resp.contains_pointer();
    if input.palm {
        take_back(sheet, cv, tools, out);
    }
    let (start, moves) = ui.input(|i| drawn(&i.events, &input.pen.moves, cv.live.is_some()));
    let (down, press, latest, delta, time) =
        ui.input(|i| (i.pointer.primary_down(), i.pointer.press_origin(), i.pointer.latest_pos(), i.pointer.delta(), i.time));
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
            if !finger_only && cv.writing.is_some() && tools.in_hand() != Tool::Text {
                commit_label(sheet, cv, tools, out);
            }
            cv.live = if finger_only { Some(Live::Scroll) } else { begin(sheet, cv, tools, to_page(p), start, s, time) };
        }
    }
    let mut points: Vec<(Pos2, Option<Press>)> = moves.into_iter().map(|(p, press)| (to_page(p), press)).collect();
    if points.is_empty() {
        if let (true, Some(p)) = (down, latest) {
            points.push((to_page(p), None));
        }
    }
    if matches!(cv.live, Some(Live::Scroll)) {
        if down {
            ui.scroll_with_delta_animation(delta, egui::style::ScrollAnimation::none());
        }
    } else if cv.live.is_some() {
        for (p, press) in points {
            update(sheet, cv, tools, p, press, s, time);
        }
    }
    // held still at the end of a stroke: straightened
    if let Some(Live::Ink { pts, nibs, still_since, straight, kind, .. }) = &mut cv.live {
        if down && straight.is_none() && pts.len() >= 3 {
            let held = time - *still_since;
            if held >= HOLD {
                let (k, p, _) = ink::straighten(pts);
                *pts = p;
                nibs.clear();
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
            match tools.in_hand() {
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

fn begin(sheet: &mut Sheet, cv: &mut Canvas, tools: &Tools, p: Pos2, press: Option<Press>, s: f32, time: f64) -> Option<Live> {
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
    match tools.in_hand() {
        Tool::Pen | Tool::Pencil | Tool::Marker | Tool::Highlighter => {
            let p = on_edge(p);
            let kind = tools.tool.kind()?;
            let nibs = nib_of(kind, press.filter(|_| edge.is_none())).into_iter().collect();
            Some(Live::Ink { kind, pts: vec![p], nibs, growing: Growing::default(), still_at: p, still_since: time, straight: None, edge })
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

fn update(sheet: &mut Sheet, cv: &mut Canvas, tools: &mut Tools, p: Pos2, press: Option<Press>, s: f32, time: f64) {
    let Some(live) = &mut cv.live else { return };
    // (no place on a page, but what a broken device may say)
    if !(p.x.abs() < ink::FAR && p.y.abs() < ink::FAR) {
        return;
    }
    match live {
        Live::Ink { kind, pts, nibs, still_at, still_since, straight, edge, .. } => {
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
                    let nib = nib_of(*kind, press);
                    if pts.last().is_none_or(|l| l.distance(p) * s >= 0.75) {
                        pts.push(p);
                        nibs.extend(nibs.last().copied().map(|l| nib.unwrap_or(l)));
                    } else if let (Some(l), Some(n)) = (nibs.last_mut(), nib) {
                        // pressed harder in one place
                        *l = Nib { wide: l.wide.max(n.wide), dark: l.dark.max(n.dark) };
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
            let n = ((last.distance(p) / (r / 2.0).max(0.5)).ceil() as usize).clamp(1, 4096);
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
        Live::Ink { kind, pts, nibs, straight, .. } => {
            let (pts, nibs, closed) = match straight {
                Some(Kind::Line) | None if pts.len() < 2 => (vec![pts[0]; 2], nibs.repeat(2), false),
                Some(Kind::Line) => (pts, nibs, false),
                Some(_) => (pts, nibs, true),
                None if nibs.is_empty() => (ink::simplify(&ink::smooth(&pts), 0.25 / s.max(0.1)), nibs, false),
                None => {
                    let (pts, nibs) = nib::refine(&pts, &nibs, s);
                    (pts, nibs, false)
                }
            };
            let tool = Tool::ALL.iter().map(|t| t.0).find(|t| t.kind() == Some(kind)).unwrap_or(tools.tool);
            let w = width(if matches!(kind, Kind::Rect | Kind::Ellipse) { tools.tool } else { tool }, tools.size);
            add_stroke(sheet, kind, tools.colour, w, pts, nibs, closed);
            out.changed = true;
        }
        Live::Shape { kind, a, b, .. } => {
            if a.distance(b) * s >= 2.0 {
                let (pts, closed) = shape_points(kind, a, b);
                add_stroke(sheet, kind, tools.colour, width(tools.tool, tools.size), pts, vec![], closed);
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

/// The page's ink as it is to be drawn now: the page's top-left on the screen, screen points to a page's point, pixels to a screen's
/// point, the text's colour, the part in view, and what is selected and how it is being moved (about where, how much larger,
/// how far).
struct Ink<'a> {
    sheet: &'a Sheet,
    o: Pos2,
    s: f32,
    ppp: f32,
    text: Color32,
    clip: Rect,
    moving: Option<(Pos2, f32, Vec2)>,
    sel: &'a [usize],
}

/// `p` moved to where whole pixels begin (a picture is sharp there, and it is where the text is put too).
fn on_pixels(p: Pos2, ppp: f32) -> Pos2 {
    ((p.to_vec2() * ppp).round() / ppp).to_pos2()
}

impl Ink<'_> {
    /// The layer's strokes with their numbers, and the tops of their blocks.
    fn strokes(&self, behind: bool) -> impl Iterator<Item = (usize, &Arc<Stroke>, Vec2)> {
        let of_it = self.sheet.ink.strokes.iter().enumerate().filter(move |(_, s)| s.kind.behind() == behind);
        of_it.map(|(k, s)| (k, s, vec2(0.0, self.sheet.origin(s.anchor))))
    }

    fn moves(&self, k: usize) -> bool {
        self.moving.is_some() && self.sel.contains(&k)
    }

    /// Where the page's top-left is on whole pixels, for what is being `moved` or for the rest, and how much larger that is.
    fn origin(&self, moved: bool) -> (Pos2, f32) {
        let (pivot, f, d) = self.moving.filter(|_| moved).unwrap_or((Pos2::ZERO, 1.0, Vec2::ZERO));
        (on_pixels(self.o + (pivot.to_vec2() * (1.0 - f) + d) * self.s, self.ppp), f)
    }
}

/// The triangles of `s` made once, for as long as they look the same.
fn mesh_kept(cache: &mut Kept, s: &Stroke, ink: &Ink) -> (Arc<Mesh>, f32) {
    let look = (ink.s.to_bits(), ink.ppp.to_bits(), ink.text);
    match cache.of.get(&s.uid()) {
        Some((k, m, area)) if *k == look => (m.clone(), *area),
        _ => {
            let m = Arc::new(mesh_of(s, ink.s, ink.text, ink.ppp));
            let area = area_of(&m);
            if cache.size + size_of(&m) > KEPT {
                *cache = Kept::default();
            }
            cache.size += size_of(&m);
            cache.of.insert(s.uid(), (look, m.clone(), area));
            (m, area)
        }
    }
}

impl Layer {
    /// The layer as shapes, each with the part of the window it is for.
    fn draw(&mut self, ctx: &egui::Context, ink: &Ink, behind: bool) -> Vec<(Rect, Shape)> {
        // (strokes out of view keep their triangles while they are on the page; gone ones go)
        let there: std::collections::HashSet<u64> = ink.strokes(behind).map(|(_, s, _)| s.uid()).collect();
        self.cache.of.retain(|u, _| there.contains(u));
        self.cache.size = self.cache.of.values().map(|(_, m, _)| size_of(m)).sum();
        if !self.many && !ink.strokes(behind).any(|(_, s, _)| s.pictured()) {
            if let Some(m) = self.triangles(ink, ink.o, ink.clip, MANY, ink.strokes(behind)) {
                (self.tiles, self.held) = Default::default();
                return if m.is_empty() { vec![] } else { vec![(ink.clip, Shape::mesh(m))] };
            }
            self.many = true;
        }
        // what is made larger or smaller by its corner is triangles, as it will be when it is let go: a line's width does not grow as
        // its length does
        let moved = || ink.strokes(behind).filter(|(k, ..)| ink.moves(*k));
        let resized = match ink.moving {
            Some((_, f, _)) if f != 1.0 && !moved().any(|(_, s, _)| s.long()) => {
                self.triangles(ink, ink.origin(false).0, ink.clip, MANY, moved())
            }
            _ => None,
        };
        let left = [false, true].map(|moved| match (moved, &resized) {
            (true, Some(_)) => {
                self.held = Tiles::default();
                None
            }
            _ => self.pictures(ctx, ink, behind, moved),
        });
        if left == [None, None] {
            self.cache = Kept::default();
        }
        let (mut shapes, mut room) = (vec![], MOST);
        for (moved, left) in [false, true].into_iter().zip(left) {
            let (o, f) = ink.origin(moved);
            let to = |p: Pos2| o + p.to_vec2() * f / ink.ppp;
            // (what is under the text goes into one place of its own, and is not cut)
            let mut left = left.map(|r| if behind { Rect::EVERYTHING } else { r }).filter(|_| !self.most);
            if let Some(r) = left {
                // what is not done in this frame is triangles until then
                let part = Rect::from_min_max(to(r.min), to(r.max)).intersect(ink.clip);
                let strokes = ink.strokes(behind).filter(|(k, ..)| ink.moves(*k) == moved);
                match self.triangles(ink, ink.origin(false).0, part, room, strokes) {
                    Some(m) => {
                        room = room.saturating_sub(size_of(&m));
                        shapes.push((part, Shape::mesh(m)));
                    }
                    None => (self.most, left) = (true, None),
                }
            }
            let tiles = if moved { &self.held } else { &self.tiles };
            shapes.extend(tiles.shapes(left, to).into_iter().map(|s| (ink.clip, s)));
        }
        shapes.extend(resized.map(|m| (ink.clip, Shape::mesh(m))));
        shapes
    }

    /// The strokes in view as pictures, those being moved apart from the others, worked on for a frame's time. What is not done yet.
    fn pictures(&mut self, ctx: &egui::Context, ink: &Ink, behind: bool, moved: bool) -> Option<Rect> {
        let Layer { cache, tiles, held, .. } = self;
        let tiles = if moved { held } else { tiles };
        if moved && ink.moving.is_none() {
            *tiles = Tiles::default();
            return None;
        }
        let ((o, f), scale) = (ink.origin(moved), ink.s * ink.ppp);
        let px = |r: Rect, o: Pos2, f: f32| {
            let at = |p: Pos2| ((p - o) / f * ink.ppp).to_pos2();
            Rect::from_min_max(at(r.min), at(r.max))
        };
        let mut seen = px(ink.clip, o, f);
        if f < 1.0 {
            // (made much smaller by its corner it would have the whole page in view: what was near the window before does)
            seen = seen.intersect(px(ink.clip.expand2(ink.clip.size() / 2.0), ink.origin(false).0, 1.0));
        }
        if !seen.is_positive() {
            // (none of it: what is in view now was far from the window before)
            *tiles = Tiles::default();
            return None;
        }
        let area = Tiles::area(seen);
        let strokes = ink.strokes(behind).filter(|(k, ..)| ink.moves(*k) == moved);
        let items = strokes.map(|(_, st, top)| tiles::Item::new(st, top * scale, scale, ink.ppp));
        let items: Vec<tiles::Item> = items.filter(|i| i.bounds.intersects(area)).collect();
        let mut mesh = |s: &Stroke| mesh_kept(cache, s, ink).0;
        tiles.fill(ctx, seen, &items, tiles::Look { scale, ppp: ink.ppp, text: ink.text, mesh: &mut mesh })
    }

    /// Those of `strokes` that lie on `part` of the window as triangles: each made once, copied where its block is now (the page's
    /// top-left being at `o`). None when they are more than `most` (`size_of`), or `COVERS`.
    fn triangles<'a>(
        &mut self,
        ink: &Ink,
        o: Pos2,
        part: Rect,
        most: usize,
        strokes: impl Iterator<Item = (usize, &'a Arc<Stroke>, Vec2)>,
    ) -> Option<Mesh> {
        let (mut out, mut covered) = (Mesh::default(), 0.0);
        // (a long one is there as its pictures get done)
        for (k, st, mut top) in strokes.filter(|(_, s, _)| !s.long()) {
            let to_screen = |p: Pos2| o + p.to_vec2() * ink.s;
            let mut scaled = None;
            if let (Some((pivot, f, d)), true) = (ink.moving, ink.moves(k)) {
                if f == 1.0 {
                    top += d;
                } else {
                    scaled = Some(mesh_of(&st.transformed(pivot - top, f, d), ink.s, ink.text, ink.ppp));
                }
            }
            let r = Rect::from_min_max(to_screen(st.bbox().min + top), to_screen(st.bbox().max + top)).expand(st.margin(ink.s));
            let (mesh, area) = match scaled {
                Some(m) => {
                    let area = area_of(&m);
                    (Arc::new(m), area)
                }
                None if !r.intersects(part) => continue,
                None => mesh_kept(&mut self.cache, st, ink),
            };
            covered += area;
            // (what is no number is too much as well)
            if size_of(&out) + size_of(&mesh) > most || covered.is_nan() || covered > COVERS * ink.clip.area() {
                return None;
            }
            append_moved(&mut out, &mesh, to_screen(top.to_pos2()).to_vec2());
        }
        Some(out)
    }
}

/// The paper, the pictures, the ink, the labels, the selection, the stroke being drawn and the ruler.
#[allow(clippy::too_many_arguments)]
fn paint(ui: &egui::Ui, laid: &Laid, sheet: &Sheet, cv: &mut Canvas, tools: &Tools, input: Input, pal: &Palette) {
    let (o, s) = (laid.column.min, laid.scale);
    let to_screen = |p: Pos2| o + p.to_vec2() * s;
    let clip = ui.clip_rect();
    let painter = ui.painter();
    let text = pal.text;
    let ppp = ui.ctx().pixels_per_point();
    let mut under: Vec<Shape> = vec![];
    // the paper, over the page's width and the part in view
    if sheet.paper != Paper::Blank {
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
        let shape = picture_shape(ui, sheet, p, r, pal);
        if p.place == Place::Behind {
            under.push(shape);
        } else {
            over.push(shape);
        }
    }
    // the ink
    let moving = match &cv.live {
        Some(Live::Move { from, to }) => Some((*from, 1.0, *to - *from)),
        Some(Live::Scale { pivot, from, to }) => Some((*pivot, scale_of(*pivot, *from, *to), Vec2::ZERO)),
        _ => None,
    };
    let ink = Ink { sheet, o, s, ppp, text, clip, moving, sel: &cv.sel };
    under.extend(cv.back.draw(ui.ctx(), &ink, true).into_iter().map(|(_, s)| s));
    let front = cv.front.draw(ui.ctx(), &ink, false);
    painter.set(laid.behind, Shape::Vec(under));
    painter.extend(over);
    for (part, s) in front {
        painter.with_clip_rect(part).add(s);
    }
    // labels
    for (k, l) in sheet.ink.labels.iter().enumerate() {
        if cv.writing.as_ref().is_some_and(|w| w.index == Some(k)) {
            continue;
        }
        let mut at = l.at + vec2(0.0, sheet.origin(l.anchor));
        let mut size = l.shown_size();
        if let (Some((pivot, f, d)), true) = (moving, cv.sel_labels.contains(&k)) {
            at = pivot + (at - pivot) * f + d;
            size = (size * f).min(ink::LARGEST_LABEL);
        }
        let at = to_screen(at);
        if at.y > clip.bottom() || at.y + size * s * 2.0 < clip.top() {
            continue;
        }
        painter.text(at, egui::Align2::LEFT_TOP, l.shown_text(), FontId::proportional(size * s), l.colour.resolve(text));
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
    match &mut cv.live {
        Some(Live::Ink { kind, pts, nibs, growing, straight, .. }) => {
            let closed = matches!(straight, Some(Kind::Rect | Kind::Ellipse));
            let w = width(Tool::ALL.iter().map(|t| t.0).find(|t| t.kind() == Some(*kind)).unwrap_or(tools.tool), tools.size);
            if !nibs.is_empty() {
                // the line as it will be kept
                let (pts, nibs) = nib::refine(pts, nibs, s);
                let colour = colour.gamma_multiply(kind.alpha());
                if colour.a() < 255 {
                    let o = on_pixels(o, ppp);
                    let line = nib::dots(*kind, w * s * ppp, pts.into_iter().map(|p| (p.to_vec2() * s * ppp).to_pos2()), &nibs);
                    growing.show(painter, &line, colour, |p| o + p.to_vec2() / ppp);
                } else {
                    let line = nib::dots(*kind, w * s, pts.into_iter().map(to_screen), &nibs);
                    painter.add(Shape::mesh(nib::strip(&line, colour, 1.0 / ppp)));
                }
            } else {
                painter.add(live_shape(*kind, colour, w * s, pts.iter().map(|p| to_screen(*p)).collect(), closed));
            }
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
    let tool = tools.in_hand();
    let pen = input.draw && input.pen.near && cv.over;
    if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| input.draw && clip.contains(*p)) {
        if tool == Tool::Eraser {
            painter.circle_stroke(p, width(tool, tools.size), egui::Stroke::new(1.0, pal.dim));
        }
        // over the page the pen has its tool's own mark for a pointer: the eraser's ring, or a dot as broad as the line
        if let (true, Some(kind)) = (pen, tool.kind().filter(|k| k.freehand())) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            if cv.live.is_none() {
                painter.circle_filled(p, (width(tool, tools.size) * s / 2.0).max(1.5), colour.gamma_multiply(kind.alpha()));
            }
        } else if pen && tool == Tool::Eraser {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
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

/// A drawing (SVG) is painted with at most so many pixels a side (and no more than the graphics card takes), and stretched from there.
const SHARPEST: f32 = 4096.0;

/// A picture of the page drawn into `r` from the bytes the page keeps: the picture once it is loaded; a frame with its name
/// when it is missing or cannot be read.
fn picture_shape(ui: &egui::Ui, sheet: &Sheet, p: &Picture, r: Rect, pal: &Palette) -> Shape {
    let loaded = match sheet.files.get(&p.file) {
        Some(bytes) => {
            let source =
                egui::ImageSource::Bytes { uri: sheet.picture_uri(&p.file).into(), bytes: egui::load::Bytes::Shared(bytes.clone()) };
            let most = SHARPEST.min(ui.input(|i| i.max_texture_side) as f32) / ui.pixels_per_point();
            egui::Image::new(source).load_for_size(ui.ctx(), r.size().min(Vec2::splat(most)))
        }
        None => Err(egui::load::LoadError::NotSupported),
    };
    match loaded {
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
    let lasso = input.draw && tools.in_hand() == Tool::Lasso;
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
    let size = w.index.and_then(|k| sheet.ink.labels.get(k)).map_or(width(Tool::Text, tools.size), Label::shown_size);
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

    /// Two thousand strokes of 600 points each: the Pen's (every other one shaped by it) and the Highlighter's.
    fn very_much_ink() -> Sheet {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        sheet.ink.strokes = (0..4000)
            .map(|k| {
                let (x, y) = ((k % 40) as f32 * 18.0, (k / 40) as f32 * 6.0);
                let pts: Vec<Pos2> = (0..600).map(|i| pos2(x + 40.0 * (i as f32 * 0.9).sin(), y + i as f32 * 0.25)).collect();
                let nibs = if k % 4 == 0 { vec![Nib { wide: 1.0, dark: 1.0 }; 600] } else { vec![] };
                let kind = if k % 2 == 0 { Kind::Pen } else { Kind::Highlighter };
                Arc::new(Stroke::new(kind, Colour::Text, 2.0, pts, false, None).with_nibs(nibs))
            })
            .collect();
        sheet
    }

    /// However much ink a page holds, what it hands over in a frame fits the graphics card's buffers, with the room that egui takes
    /// when they grow, and none of its layers needs more than its share, before its pictures are done and after.
    #[test]
    fn no_page_is_too_much_for_the_graphics_card() {
        // (egui asks for the buffers that every card has to offer: eframe does not start without)
        let largest = eframe::wgpu::Limits::default().max_buffer_size;
        assert_eq!(largest, eframe::wgpu::Limits::downlevel_webgl2_defaults().max_buffer_size);
        assert!(2 * 2 * (MOST * std::mem::size_of::<Vertex>()) as u64 <= largest * 4 / 5);
        assert!(2 * 2 * (MOST * 5 * std::mem::size_of::<u32>()) as u64 <= largest * 4 / 5);
        let sheet = very_much_ink();
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let ink = Ink { sheet: &sheet, o: Pos2::ZERO, s: 1.0, ppp: 1.0, text: Color32::WHITE, clip, moving: None, sel: &[] };
        let ctx = egui::Context::default();
        for behind in [false, true] {
            let mut layer = Layer::default();
            for _ in 0..3 {
                for (_, shape) in layer.draw(&ctx, &ink, behind) {
                    let Shape::Mesh(m) = shape else { continue };
                    assert!(m.vertices.len() <= MOST && m.indices.len() <= MOST * 5, "{} corners, {}", m.vertices.len(), m.indices.len());
                }
            }
            assert!(layer.many && layer.most, "more than ever may be handed over is on the page");
        }
    }

    /// While the pictures are not done, what is missing of them is there as triangles: each place is shown by the one or the other.
    #[test]
    fn what_is_not_done_yet_is_there_as_triangles() {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        let at = |i: usize| pos2(450.0 + 400.0 * (i as f32 * 0.7).sin(), 10.0 + i as f32 * 0.17);
        let nibs = vec![Nib { wide: 8.0, dark: 0.5 }; 4000];
        sheet.ink.strokes =
            vec![Arc::new(Stroke::new(Kind::Pencil, Colour::Text, 3.0, (0..4000).map(at).collect(), false, None).with_nibs(nibs))];
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let ink = Ink { sheet: &sheet, o: Pos2::ZERO, s: 1.0, ppp: 1.0, text: Color32::WHITE, clip, moving: None, sel: &[] };
        let (ctx, mut layer, mut frames) = (egui::Context::default(), Layer::default(), 0);
        let mut last = f32::INFINITY;
        loop {
            frames += 1;
            let shapes = layer.draw(&ctx, &ink, false);
            let is_picture = |s: &Shape| matches!(s, Shape::Mesh(m) if m.texture_id != egui::TextureId::default());
            let pictures: Vec<Rect> = shapes.iter().filter(|(_, s)| is_picture(s)).map(|(_, s)| s.visual_bounding_rect()).collect();
            let triangles: Vec<Rect> = shapes.iter().filter(|(_, s)| !is_picture(s)).map(|(part, _)| *part).collect();
            let area = |r: &Rect| r.intersect(clip).area();
            let (shown, missing) = (pictures.iter().map(area).sum::<f32>(), triangles.iter().map(area).sum::<f32>());
            assert_eq!(shown + missing, clip.area(), "frame {frames}: {pictures:?} {triangles:?}");
            assert!(pictures.iter().all(|p| triangles.iter().all(|t| p.intersect(*t).area() <= 0.0)), "frame {frames}: some place twice");
            assert!(missing <= last, "frame {frames}: less than before");
            last = missing;
            if triangles.is_empty() {
                break;
            }
        }
        assert!(frames > 1, "all of it in one frame");
    }

    /// A line with very many points is never made triangles, which would take a while: its pictures come one by one.
    #[test]
    fn a_very_long_line_is_not_made_triangles() {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        let pts: Vec<Pos2> = (0..70_000).map(|i| pos2(300.0 + 200.0 * (i as f32 * 0.01).sin(), i as f32 * 0.01)).collect();
        let nibs = vec![Nib { wide: 1.0, dark: 1.0 }; pts.len()];
        sheet.ink.strokes = vec![Arc::new(Stroke::new(Kind::Pen, Colour::Text, 1.0, pts, false, None).with_nibs(nibs))];
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let ink = Ink { sheet: &sheet, o: Pos2::ZERO, s: 1.0, ppp: 1.0, text: Color32::WHITE, clip, moving: None, sel: &[] };
        let (ctx, mut layer) = (egui::Context::default(), Layer::default());
        loop {
            let shapes = layer.draw(&ctx, &ink, false);
            assert!(layer.cache.of.is_empty());
            let empty = |s: &Shape| matches!(s, Shape::Mesh(m) if m.is_empty());
            if !shapes.iter().any(|(_, s)| empty(s)) {
                return assert!(shapes.len() > 3, "{} pictures", shapes.len());
            }
        }
    }

    /// What is selected and moved is shown where it is moved to, and no longer where it was, as triangles and as pictures.
    #[test]
    fn a_pencils_line_is_moved_with_the_selection() {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        let line = |y: f32| {
            let (pts, nibs) = (vec![pos2(20.0, y), pos2(80.0, y)], vec![Nib { wide: 2.0, dark: 0.5 }; 2]);
            Arc::new(Stroke::new(Kind::Pencil, Colour::Text, 2.0, pts, false, None).with_nibs(nibs))
        };
        sheet.ink.strokes = vec![line(20.0), line(60.0)];
        let clip = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let ink = Ink { sheet: &sheet, o: Pos2::ZERO, s: 1.0, ppp: 1.0, text: Color32::WHITE, clip, moving: None, sel: &[1] };
        let (ctx, mut layer) = (egui::Context::default(), Layer::default());
        let mut places = |ink: &Ink| {
            let shapes: Vec<Shape> = layer.draw(&ctx, ink, false).into_iter().map(|(_, s)| s).collect();
            let picture = |s: &Shape| matches!(s, Shape::Mesh(m) if m.texture_id != egui::TextureId::default());
            assert!(shapes.iter().all(picture), "by pictures");
            shapes.iter().map(Shape::visual_bounding_rect).collect::<Vec<_>>()
        };
        let tile = Rect::from_min_size(Pos2::ZERO, vec2(256.0, 256.0));
        assert_eq!(places(&ink), [tile], "both lines in one picture");
        let moved = Ink { moving: Some((pos2(20.0, 60.0), 1.0, vec2(30.4, 100.0))), ..ink };
        assert_eq!(places(&moved), [tile, tile.translate(vec2(30.0, 100.0))], "the one moved, on whole pixels");
        assert_eq!(places(&Ink { moving: None, ..moved }), [tile]);
        // by a corner, four times as large: as wide meanwhile as it is afterwards
        let larger = Ink { moving: Some((pos2(20.0, 60.0), 4.0, Vec2::ZERO)), ..moved };
        let shapes = layer.draw(&ctx, &larger, false);
        let of = |s: &Stroke| mesh_of(s, 1.0, Color32::WHITE, 1.0).calc_bounds();
        let after = of(&sheet.ink.strokes[1].transformed(pos2(20.0, 60.0), 4.0, Vec2::ZERO));
        assert_eq!(shapes.last().unwrap().1.visual_bounding_rect(), after);
    }

    /// A pencil's line that a pen shaped, across block `block` from `x`.
    fn pencils(x: f32, block: Option<u32>) -> Arc<Stroke> {
        let (pts, nibs) = (vec![pos2(x, 20.0), pos2(x + 60.0, 30.0)], vec![Nib { wide: 2.0, dark: 0.5 }; 2]);
        Arc::new(Stroke::new(Kind::Pencil, Colour::Text, 2.0, pts, false, block).with_nibs(nibs))
    }

    /// Scrolled, zoomed, its blocks moved, the theme changed, ink rubbed out and brought back: the pictures are always those that a
    /// page shown for the first time gets.
    #[test]
    fn the_pictures_follow_the_page() {
        let (ctx, mut layer, mut known) = (egui::Context::default(), Layer::default(), HashMap::new());
        let mut sheet = Sheet::new("A", 15.5, vec![1, 2], 0, false);
        sheet.set_tops(&[0.0, 300.0]);
        sheet.ink.strokes = vec![pencils(20.0, None), pencils(20.0, Some(1)), pencils(400.0, Some(1))];
        let all = sheet.ink.strokes.clone();
        let (mut o, mut s, mut ppp, mut text) = (Pos2::ZERO, 1.0, 1.0, Color32::WHITE);
        for step in
            ["shown", "a block moved", "the theme", "scrolled", "the last ink of a tile gone", "back again", "zoomed", "a screen's scale"]
        {
            match step {
                "a block moved" => sheet.set_tops(&[0.0, 340.0]),
                "the theme" => text = Color32::BLACK,
                "scrolled" => o.y = -90.0,
                "the last ink of a tile gone" => _ = sheet.ink.strokes.pop(),
                "back again" => sheet.ink.strokes = all.clone(),
                "zoomed" => s = 1.7,
                "a screen's scale" => ppp = 1.5,
                _ => {}
            }
            let ink =
                Ink { sheet: &sheet, o, s, ppp, text, clip: Rect::from_min_size(Pos2::ZERO, vec2(700.0, 600.0)), moving: None, sel: &[] };
            let mut seen = |layer: &mut Layer| {
                let shapes = layer.draw(&ctx, &ink, false);
                let mut delta = ctx.tex_manager().write().take_delta();
                for (id, set) in std::mem::take(&mut delta.set) {
                    known.extend(set.into_iter().map(|d| (id, d.image)));
                }
                delta.clear();
                let of = |s: Shape| {
                    if let Shape::Mesh(m) = s {
                        (format!("{:?}", m.calc_bounds()), known[&m.texture_id].clone())
                    } else {
                        panic!()
                    }
                };
                let mut all: Vec<_> = shapes.into_iter().map(|(_, s)| of(s)).collect();
                all.sort_by(|a, b| a.0.cmp(&b.0));
                all
            };
            let (is, want) = (seen(&mut layer), seen(&mut Layer::default()));
            assert!(!is.is_empty() && is == want, "{step}: {} pictures, not {}", is.len(), want.len());
        }
    }

    /// A picture has all of a stroke, a short arrow's head and a sharp turn's corner too.
    #[test]
    fn a_stroke_lies_within_its_bounds() {
        let v = [(10.0, 10.0), (60.0, 60.0), (10.0, 62.0)].map(|(x, y)| pos2(x, y)).to_vec();
        for (kind, width, pts) in [
            (Kind::Arrow, 4.0, v[1..].to_vec()),
            (Kind::Arrow, 4.0, vec![v[0], v[0] + vec2(3.0, 2.0)]),
            (Kind::Arrow, 0.5, vec![v[0], v[0] + vec2(3.0, 0.0)]),
            (Kind::Marker, 12.0, v),
        ] {
            let s = Stroke::new(kind, Colour::Text, width, pts, false, None);
            for (scale, ppp) in [(0.5, 1.0), (1.0, 2.0), (3.0, 1.5)] {
                let r = mesh_of(&s, scale, Color32::WHITE, ppp).calc_bounds();
                let r = Rect::from_min_max((r.min.to_vec2() * ppp).to_pos2(), (r.max.to_vec2() * ppp).to_pos2());
                let b = tiles::Item::new(&s, Vec2::ZERO, scale * ppp, ppp).bounds;
                assert!(b.contains_rect(r), "{kind:?} {width} at {scale} x{ppp}: {r:?} is not in {b:?}");
            }
        }
    }

    /// Made much smaller by its corner while the other corner is far out of view.
    #[test]
    fn a_selection_is_made_small_far_from_its_corner() {
        let mut sheet = Sheet::new("A", 15.5, vec![], 0, false);
        let long = |n: usize| {
            let pts = (0..n).map(|i| pos2(50.0 + (i % 200) as f32, i as f32 * 5000.0 / n as f32)).collect();
            Arc::new(Stroke::new(Kind::Pencil, Colour::Text, 2.0, pts, false, None).with_nibs(vec![Nib { wide: 1.0, dark: 0.5 }; n]))
        };
        for n in [100, 70_000] {
            sheet.ink.strokes = vec![long(n)];
            let clip = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 400.0));
            let moving = Some((Pos2::ZERO, 0.1, Vec2::ZERO));
            let ink = Ink { sheet: &sheet, o: pos2(0.0, -400.0), s: 1.0, ppp: 1.0, text: Color32::WHITE, clip, moving, sel: &[0] };
            Layer::default().draw(&egui::Context::default(), &ink, false);
        }
    }
}
