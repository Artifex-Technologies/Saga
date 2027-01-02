//! Pages and their ink, without a window: what a page holds (its width, the font and text size it was made with, its paper,
//! the strokes, text labels and pictures on it), how that is written as a container's `page.json` (mtzy.rs keeps the
//! container), how ink follows the text's blocks as the text changes, and the geometry the drawing tools need (hit tests,
//! the lasso, straightening, filling, SVG).
//!
//! **page.json.** `w` is the page's width, `font` and `size` the font and text size it was made with, `paper` its paper,
//! `tops` where each top-level block began when the page was last laid out (so ink of a block deleted before the page is
//! shown again stays where it was), and `h` a fingerprint of each of those blocks' text (FNV-1a, 64 bits, of the block's
//! source trimmed, as 16 hex digits): read again against a text changed elsewhere, each block is found again by its
//! fingerprint. Each stroke (`s`) has its kind `k`, colour `c` ("text": the page's text colour; else `rrggbbaa`), width `w`,
//! fill `f`, closed `z`, the top-level block it belongs to `a` (its index; none: the page itself) and its points `p`: x and y
//! in quarters of a point, the first from its block's top, the rest as differences, zigzag varints in base64. A stroke drawn
//! with a pen has the line's width at each point as well (`v`) and a pencil's how dark it is there (`d`), in hundredths and
//! written the same way. Labels (`l`) and pictures (`i`, a file in the container's `pictures/`, its place: in line, wrapped left
//! or right, behind or in front of the text) are anchored the same way. docs/MTZY.md has the whole format.

use crate::md;
use crate::nib::{self, Nib};
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// A page's width (at 100 %), as the formatted view's widest text.
pub const PAGE_WIDTH: f32 = crate::page::MAX_WIDTH;
/// Points are kept in quarters of a point.
const QUANTUM: f32 = 4.0;
/// What a pen made of a line is kept in hundredths: its width up to ten times the stroke's own, its darkness up to all of it.
const NIB_QUANTUM: f32 = 100.0;
const WIDEST: i64 = 1000;
const DARKEST: i64 = 100;
/// A part of a line shaped by the pen (`Stroke::part`) goes over this many points.
const PART: usize = 128;
/// A line shaped by the pen with more points than this is a `long` one (ten minutes without lifting the pen); an even one, which is
/// drawn with more triangles, with this many.
const LONG: usize = 1 << 16;
const LONG_EVEN: usize = 1 << 13;
/// So is one whose points, each a square as wide as the line, cover more than this (page units): it lies over itself so often that
/// its triangles would keep the graphics card busy for seconds.
const HEAVY: f32 = (1 << 26) as f32;
/// A line is drawn at most this wide, whatever its file says. (The broadest line there is, made as large as a selection can be made
/// four times over, is 10,400.)
const WIDEST_LINE: f32 = 12_000.0;
/// A page is not drawn on further away than this from its corner.
pub const FAR: f32 = 1e7;
/// Points are looked at in runs of so many when a line is made simpler: what is done for each of a run's points grows with the run.
const RUN: usize = 1024;
/// A shape with more corners than this is filled in rows. (Saga's own have four or 48.)
const EARS: usize = 64;
/// So many rows and so many crossings of a row with a side at the most (`rows_of`).
const ROWS: f32 = 4096.0;
const CROSSINGS: usize = 1 << 18;
/// Undo keeps at most this many steps of a page's ink.
const UNDO_MAX: usize = 100;

// ---------------------------------------------------------------- what a page holds

/// A colour of ink: the page's text colour (light on a dark page, dark on a light one), or a colour of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Colour {
    Text,
    Rgba([u8; 4]),
}

impl Colour {
    fn hex(self) -> String {
        match self {
            Colour::Text => "text".into(),
            Colour::Rgba([r, g, b, a]) => format!("{r:02x}{g:02x}{b:02x}{a:02x}"),
        }
    }

    fn parse(s: &str) -> Option<Colour> {
        if s == "text" {
            return Some(Colour::Text);
        }
        if s.len() != 8 || !s.is_ascii() {
            return None;
        }
        let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        Some(Colour::Rgba([b(0)?, b(2)?, b(4)?, b(6)?]))
    }

    /// The colour drawn, `text` being the page's text colour now.
    pub fn resolve(self, text: Color32) -> Color32 {
        match self {
            Colour::Text => text,
            Colour::Rgba([r, g, b, a]) => Color32::from_rgba_unmultiplied(r, g, b, a),
        }
    }
}

/// What made a stroke: a pen of some kind, or a shape tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Pen,
    Pencil,
    Marker,
    Highlighter,
    Line,
    Arrow,
    Rect,
    Ellipse,
}

impl Kind {
    const ALL: [(Kind, &'static str); 8] = [
        (Kind::Pen, "pen"),
        (Kind::Pencil, "pencil"),
        (Kind::Marker, "marker"),
        (Kind::Highlighter, "highlighter"),
        (Kind::Line, "line"),
        (Kind::Arrow, "arrow"),
        (Kind::Rect, "rect"),
        (Kind::Ellipse, "ellipse"),
    ];

    fn name(self) -> &'static str {
        Kind::ALL.iter().find(|(k, _)| *k == self).map(|(_, n)| *n).unwrap_or("pen")
    }

    fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.iter().find(|(_, n)| *n == s).map(|(k, _)| *k)
    }

    /// How much of its colour shows: a pencil a little less than a pen, a highlighter a third (it lies behind the text).
    pub fn alpha(self) -> f32 {
        match self {
            Kind::Pencil => 0.78,
            Kind::Highlighter => 0.36,
            _ => 1.0,
        }
    }

    /// Drawn freely with the pen, the mouse or a finger (not a shape).
    pub fn freehand(self) -> bool {
        matches!(self, Kind::Pen | Kind::Pencil | Kind::Marker | Kind::Highlighter)
    }

    /// Drawn behind the text rather than over it.
    pub fn behind(self) -> bool {
        self == Kind::Highlighter
    }
}

/// One stroke: its points from the top of the block it belongs to (`anchor`, a block's id), or from the page's top, and, when a
/// pen's pressure shaped it, what it made of the line at each of them (`nibs`; none: a line of an even width). Its `uid`
/// names this very stroke while Notes runs (the drawn shape of it is kept by that name, canvas.rs); every changed stroke is a
/// new one.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub kind: Kind,
    pub colour: Colour,
    pub width: f32,
    pub fill: Option<Colour>,
    pub closed: bool,
    pub anchor: Option<u32>,
    pub pts: Vec<Pos2>,
    nibs: Vec<Nib>,
    bbox: Rect,
    /// How far the line reaches from its points, at its widest.
    reach: f32,
    /// The pen shaped it and it is see-through, or it is `long`.
    pictured: bool,
    long: bool,
    uid: u64,
}

impl PartialEq for Stroke {
    fn eq(&self, o: &Stroke) -> bool {
        (self.kind, self.colour, self.width, self.fill, self.closed, self.anchor) == (o.kind, o.colour, o.width, o.fill, o.closed, o.anchor)
            && self.pts == o.pts
            && self.nibs == o.nibs
    }
}

static UIDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Stroke {
    /// A stroke, its points kept to the quarter point the file keeps.
    pub fn new(kind: Kind, colour: Colour, width: f32, pts: Vec<Pos2>, closed: bool, anchor: Option<u32>) -> Stroke {
        let (nibs, bbox) = (vec![], Rect::NOTHING);
        let mut s = Stroke {
            kind,
            colour,
            width: round2(width),
            fill: None,
            closed,
            anchor,
            pts,
            nibs,
            bbox,
            reach: 0.0,
            pictured: false,
            long: false,
            uid: 0,
        };
        s.settle();
        s
    }

    /// The same stroke shaped by the pen: a nib for each of its points, kept to the hundredths the file keeps (none: even).
    pub fn with_nibs(mut self, nibs: Vec<Nib>) -> Stroke {
        debug_assert!(nibs.is_empty() || nibs.len() == self.pts.len());
        let keep = |v: f32, least: i64, most: i64| ((v * NIB_QUANTUM).round() as i64).clamp(least, most) as f32 / NIB_QUANTUM;
        self.nibs = nibs.iter().map(|n| Nib { wide: keep(n.wide, 1, WIDEST), dark: keep(n.dark, 1, DARKEST) }).collect();
        self.settle();
        self
    }

    /// Points quantized and the bounds found again, after the points changed: a new stroke.
    fn settle(&mut self) {
        for p in &mut self.pts {
            *p = pos2(quant(p.x), quant(p.y));
        }
        self.bbox = Rect::from_points(&self.pts);
        self.reach = self.dots(1.0).iter().map(|d| d.half * (1.0 + d.soft / 2.0)).fold(self.wide() / 2.0, f32::max);
        let most = if self.nibs.is_empty() { LONG_EVEN } else { LONG };
        self.long = self.pts.len() > most || self.pts.len() as f32 * (self.reach * 2.0).powi(2) > HEAVY;
        let see_through = self.ink(Color32::BLACK).a() < 255 || self.nibs.iter().any(|n| n.dark < 1.0);
        self.pictured = !self.nibs.is_empty() && see_through || self.long;
        self.uid = UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How wide it is drawn. (Its `width` is what its file says, which is kept.)
    pub fn wide(&self) -> f32 {
        self.width.clamp(0.0, WIDEST_LINE)
    }

    /// Where it lies, from its block's top (or the page's).
    pub fn bbox(&self) -> Rect {
        self.bbox
    }

    pub fn uid(&self) -> u64 {
        self.uid
    }

    /// How far the line reaches from its points, at its widest.
    pub fn reach(&self) -> f32 {
        self.reach
    }

    /// How far what is drawn of it may lie outside its points' bounds, in the window's points at `scale` (an arrow shorter than its
    /// head has the head behind it: `arrow_head`).
    pub fn margin(&self, scale: f32) -> f32 {
        let reach = self.reach * scale;
        reach + if self.kind == Kind::Arrow { (reach * 9.0).max(11.5) } else { reach * 3.0 }
    }

    /// The line as a pen shaped it, at `scale` (none: it is even).
    pub fn dots(&self, scale: f32) -> Vec<nib::Dot> {
        nib::dots(self.kind, self.wide() * scale, self.pts.iter().map(|p| pos2(p.x * scale, p.y * scale)), &self.nibs)
    }

    /// The pen shaped it and it is shown as a picture (tiles.rs): it is see-through, and as a mere strip (nib.rs) would be darker
    /// where it lies over itself; or it is `long`.
    pub fn pictured(&self) -> bool {
        self.pictured
    }

    /// It has so many points, or lies over itself so often, that it is never made one piece: it is drawn in its `parts`.
    pub fn long(&self) -> bool {
        self.long
    }

    /// Its colour on the page, `text` being the text's.
    pub fn ink(&self, text: Color32) -> Color32 {
        self.colour.resolve(text).gamma_multiply(self.kind.alpha())
    }

    /// It is drawn as a line alone, by its dots.
    pub fn dotted(&self) -> bool {
        self.parts() > 0 && !self.triangles()
    }

    /// Something of it is triangles (canvas.rs): all of it, or what a `long` one has beside its line.
    pub fn triangles(&self) -> bool {
        self.parts() == 0 || self.nibs.is_empty() && (self.kind == Kind::Arrow || self.closed && self.fill.is_some())
    }

    /// How dark it is where it is darkest.
    pub fn darkest(&self) -> f32 {
        self.nibs.iter().map(|n| n.dark).reduce(f32::max).unwrap_or(1.0)
    }

    /// In how many parts it is drawn, one after the other, when the pen shaped it or it is `long` (none: in one piece).
    pub fn parts(&self) -> usize {
        if self.nibs.is_empty() && !self.long || self.pts.is_empty() {
            return 0;
        }
        self.steps().div_ceil(PART).max(1)
    }

    /// How many lines there are between its points.
    fn steps(&self) -> usize {
        self.pts.len() - usize::from(!self.closed)
    }

    /// The points of its part `k`, by their numbers: each begins where the one before ends.
    fn numbers(&self, k: usize) -> impl Iterator<Item = usize> + '_ {
        (k * PART..=(k * PART + PART).min(self.steps())).map(|i| i % self.pts.len())
    }

    pub fn part(&self, k: usize) -> impl Iterator<Item = Pos2> + '_ {
        self.numbers(k).map(|i| self.pts[i])
    }

    /// `dots` of its part `k` alone.
    pub fn part_dots(&self, k: usize, scale: f32) -> Vec<nib::Dot> {
        let pts = self.part(k).map(|p| pos2(p.x * scale, p.y * scale));
        let nibs: Vec<Nib> = self.numbers(k).map(|i| nib::between(&self.nibs, i, i, 0.0)).collect();
        nib::dots(self.kind, self.wide() * scale, pts, &nibs)
    }

    /// Half the line's width between its points `i` and `j`, `t` of the way.
    fn half(&self, i: usize, j: usize, t: f32) -> f32 {
        self.wide() / 2.0 * nib::between(&self.nibs, i, j, t).wide
    }

    /// The same stroke filled with `fill` (or not).
    pub fn filled(&self, fill: Option<Colour>) -> Stroke {
        let mut s = self.clone();
        s.fill = fill;
        s.settle();
        s
    }

    /// The same stroke belonging to `anchor` instead, its points moved down by `dy` (the old block's top less the new one's).
    pub fn shifted(&self, anchor: Option<u32>, dy: f32) -> Stroke {
        let mut s = self.clone();
        s.anchor = anchor;
        for p in &mut s.pts {
            p.y += dy;
        }
        s.settle();
        s
    }

    /// The same stroke moved by `d` and scaled by `k` about `pivot`, both from its block's top.
    pub fn transformed(&self, pivot: Pos2, k: f32, d: Vec2) -> Stroke {
        let mut s = self.clone();
        for p in &mut s.pts {
            *p = pivot + (*p - pivot) * k + d;
        }
        // (never so wide that it is no number any more)
        s.width = round2((s.width * k.sqrt()).clamp(0.5, s.width.max(1e30)));
        s.settle();
        s
    }
}

/// A line of text put on the page with the Text tool.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub anchor: Option<u32>,
    pub at: Pos2,
    pub text: String,
    pub colour: Colour,
    pub size: f32,
}

/// The size of a label's text goes no further than this, made larger with its corners or read from a file.
pub const LARGEST_LABEL: f32 = 200.0;
/// So much of a label is drawn: more than a window's width has room for.
const LABEL_CHARS: usize = 10_000;

impl Label {
    /// How large it is drawn. (Its `size` is what its file says, which is kept.)
    pub fn shown_size(&self) -> f32 {
        self.size.clamp(1.0, LARGEST_LABEL)
    }

    /// What of its text is drawn.
    pub fn shown_text(&self) -> &str {
        self.text.char_indices().nth(LABEL_CHARS).map_or(&self.text, |(end, _)| &self.text[..end])
    }
}

/// Where a picture sits: in line (on its own between two blocks), with the text wrapped on its right (`Left`) or its left
/// (`Right`), behind the text, or in front of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    Inline,
    Left,
    Right,
    Behind,
    Front,
}

impl Place {
    pub const ALL: [(Place, &'static str, &'static str); 5] = [
        (Place::Inline, "inline", "In line with the text"),
        (Place::Left, "left", "Left of the text"),
        (Place::Right, "right", "Right of the text"),
        (Place::Behind, "behind", "Behind the text"),
        (Place::Front, "front", "In front of the text"),
    ];

    fn name(self) -> &'static str {
        Place::ALL.iter().find(|(p, ..)| *p == self).map(|(_, n, _)| *n).unwrap_or("inline")
    }

    fn parse(s: &str) -> Option<Place> {
        Place::ALL.iter().find(|(_, n, _)| *n == s).map(|(p, ..)| *p)
    }

    /// Part of the text's layout (the text makes room for it) rather than lying over or under it.
    pub fn in_layout(self) -> bool {
        matches!(self, Place::Inline | Place::Left | Place::Right)
    }
}

/// A picture on the page: its file's name (its bytes are the page's `files`, in the container's `pictures/`), where it is and
/// how big.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub file: String,
    pub anchor: Option<u32>,
    pub at: Pos2,
    pub size: Vec2,
    pub place: Place,
}

/// The paper under the ink.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    Blank,
    Grid,
    Dots,
}

impl Paper {
    pub const ALL: [(Paper, &'static str, &'static str); 3] =
        [(Paper::Blank, "blank", "Blank"), (Paper::Grid, "grid", "Grid"), (Paper::Dots, "dots", "Dots")];

    fn name(self) -> &'static str {
        Paper::ALL.iter().find(|(p, ..)| *p == self).map(|(_, n, _)| *n).unwrap_or("blank")
    }

    fn parse(s: &str) -> Paper {
        Paper::ALL.iter().find(|(_, n, _)| *n == s).map(|(p, ..)| *p).unwrap_or_default()
    }
}

/// The ink of a page as it was at one step (Undo goes back to it). Strokes are shared between steps, not copied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snap {
    pub strokes: Vec<Arc<Stroke>>,
    pub labels: Vec<Label>,
    pub pictures: Vec<Picture>,
}

/// A page: its look, its ink, and which block of the text each id stands for now.
#[derive(Clone, Debug)]
pub struct Sheet {
    pub width: f32,
    pub font: String,
    pub size: f32,
    pub paper: Paper,
    pub ink: Snap,
    /// The text is plain (a `.txt` file): its blocks are its paragraphs, not Markdown's.
    pub plain: bool,
    /// The pictures' bytes by file name (what the container's `pictures/` holds). A deleted picture's bytes stay while the
    /// page is open, so Undo can bring it back; only the pictures on the page are written.
    pub files: BTreeMap<String, Arc<[u8]>>,
    /// Names this page's pictures for the window's image loader (`bytes://` addresses), unique in the process.
    key: u64,
    /// The ids of the text's top-level blocks, in order.
    ids: Vec<u32>,
    /// What each of those blocks' source was (a hash), to find them again after the text changed.
    hashes: Vec<u64>,
    /// Where each block's top was when the page was last laid out (page units), kept for blocks gone too.
    tops: HashMap<u32, f32>,
    next_id: u32,
    /// The text's generation `ids` were found for.
    generation: Option<u64>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
}

impl PartialEq for Sheet {
    /// The same page and ink (what the file keeps), whatever the undo steps.
    fn eq(&self, o: &Sheet) -> bool {
        self.width == o.width && self.font == o.font && self.size == o.size && self.paper == o.paper && self.ink == o.ink
    }
}

impl Sheet {
    /// A new page, in `font` at `size`, for a text whose blocks are `hashes` (`hashes_at`, `block_hashes`) at `generation`.
    pub fn new(font: &str, size: f32, hashes: Vec<u64>, generation: u64, plain: bool) -> Sheet {
        let n = hashes.len() as u32;
        Sheet {
            width: PAGE_WIDTH,
            font: font.to_string(),
            size,
            paper: Paper::Blank,
            ink: Snap::default(),
            plain,
            files: BTreeMap::new(),
            key: UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ids: (0..n).collect(),
            hashes,
            tops: HashMap::new(),
            next_id: n,
            generation: Some(generation),
            undo: vec![],
            redo: vec![],
        }
    }

    /// The page as it is now, for the thread that writes it (keeper.rs): the strokes and the pictures' bytes are shared, and the
    /// steps of Undo stay here.
    pub fn still(&self) -> Sheet {
        Sheet {
            font: self.font.clone(),
            ink: self.ink.clone(),
            files: self.files.clone(),
            ids: self.ids.clone(),
            hashes: self.hashes.clone(),
            tops: self.tops.clone(),
            undo: vec![],
            redo: vec![],
            ..*self
        }
    }

    /// Its blocks are those of the text's `generation`.
    pub fn knows(&self, generation: u64) -> bool {
        self.generation == Some(generation)
    }

    /// Nothing drawn or placed on it.
    pub fn is_empty(&self) -> bool {
        self.ink.strokes.is_empty() && self.ink.labels.is_empty() && self.ink.pictures.is_empty()
    }

    /// The address a picture of this page is loaded by (its bytes given with it).
    pub fn picture_uri(&self, file: &str) -> String {
        format!("bytes://notes-page/{}/{file}", self.key)
    }

    /// `bytes` kept as a picture of this page under a name of its own made from `stem` and `ext`: the name.
    pub fn add_file(&mut self, stem: &str, ext: &str, bytes: Vec<u8>) -> String {
        let clean: String = stem.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\') { '_' } else { c }).collect();
        let clean = clean.trim().trim_start_matches('.');
        let stem = if clean.is_empty() { "picture" } else { clean };
        let dot = if ext.is_empty() { String::new() } else { format!(".{ext}") };
        let mut name = format!("{stem}{dot}");
        let mut n = 2;
        while self.files.contains_key(&name) {
            name = format!("{stem} {n}{dot}");
            n += 1;
        }
        self.files.insert(name.clone(), bytes.into());
        name
    }

    #[cfg(test)]
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// The index of block `id` in the text now.
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.ids.iter().position(|&i| i == id)
    }

    /// Where block `id`'s top was last laid out (page units); a block never laid out: none.
    pub fn top_of(&self, id: u32) -> Option<f32> {
        self.tops.get(&id).copied()
    }

    /// The top of what `anchor` names: a block's top, or the page's (0).
    pub fn origin(&self, anchor: Option<u32>) -> f32 {
        anchor.and_then(|a| self.top_of(a)).unwrap_or(0.0)
    }

    /// The blocks' tops as the page was just laid out, by index (page units).
    pub fn set_tops(&mut self, tops: &[f32]) {
        for (&id, &t) in self.ids.iter().zip(tops) {
            self.tops.insert(id, t);
        }
    }

    /// The block `y` (page units, from the page's top) is in, from the tops just laid out: the last block beginning at or
    /// above it (the first one above every block), and that block's top. None on a page without blocks.
    pub fn anchor_at(&self, y: f32) -> Option<(u32, f32)> {
        let mut found = None;
        for &id in &self.ids {
            let Some(t) = self.top_of(id) else { continue };
            if found.is_none() || t <= y {
                found = Some((id, t));
            }
            if t > y {
                break;
            }
        }
        found
    }

    /// The ids made to follow `text` (its generation): blocks found again keep their ids, so ink stays with its paragraph
    /// when text above it changes; a block no longer there lets its ink go free where it last was.
    pub fn sync(&mut self, text: &str, generation: u64) {
        if self.generation != Some(generation) {
            self.sync_hashes(&block_hashes(text, self.plain), generation);
        }
    }

    /// As `sync`, with the blocks' hashes already found (`hashes_at`).
    pub fn sync_hashes(&mut self, hashes: &[u64], generation: u64) {
        if self.generation == Some(generation) {
            return;
        }
        // just read from its container, `hashes` are the fingerprints kept there: the text may have been changed elsewhere
        // since, and its blocks are found again by them as after any edit
        let hashes = hashes.to_vec();
        self.ids = remap(&self.hashes, &hashes, &self.ids, &mut self.next_id);
        self.hashes = hashes;
        self.generation = Some(generation);
        self.free_lost();
    }

    /// Ink, labels and pictures of blocks no longer in the text: on the page itself, where their block last was.
    fn free_lost(&mut self) {
        let live: std::collections::HashSet<u32> = self.ids.iter().copied().collect();
        let lost = |a: Option<u32>| a.is_some_and(|a| !live.contains(&a));
        let tops = &self.tops;
        let top = |a: Option<u32>| a.and_then(|a| tops.get(&a).copied()).unwrap_or(0.0);
        for s in &mut self.ink.strokes {
            if lost(s.anchor) {
                let d = vec2(0.0, top(s.anchor));
                let mut moved = (**s).clone();
                moved.anchor = None;
                for p in &mut moved.pts {
                    *p += d;
                }
                moved.settle();
                *s = Arc::new(moved);
            }
        }
        for l in &mut self.ink.labels {
            if lost(l.anchor) {
                l.at.y += top(l.anchor);
                l.anchor = None;
            }
        }
        for p in &mut self.ink.pictures {
            if lost(p.anchor) {
                p.at.y += top(p.anchor);
                p.anchor = None;
            }
        }
    }

    /// The ink before a change, for Undo; Redo's steps go.
    pub fn checkpoint(&mut self) {
        self.undo.push(self.ink.clone());
        if self.undo.len() > UNDO_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// The last checkpoint taken back, when the change after it came to nothing.
    pub fn drop_checkpoint(&mut self) {
        self.undo.pop();
    }

    /// The change since the last checkpoint undone for good.
    pub fn take_back(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.ink = s;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.ink, s));
        self.free_lost();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.ink, s));
        self.free_lost();
        true
    }

    /// The page as a container's `page.json` (`text`, of generation `generation`, is the text it is kept with: its blocks'
    /// fingerprints are written with it).
    pub fn page_json(&mut self, text: &str, generation: u64) -> String {
        self.sync(text, generation);
        let index = |a: Option<u32>| a.and_then(|a| self.index_of(a));
        let wire = Wire {
            w: round2(self.width),
            font: self.font.clone(),
            size: round2(self.size),
            paper: self.paper.name().into(),
            tops: self.ids.iter().map(|id| round2(self.top_of(*id).unwrap_or(0.0))).collect(),
            h: self.hashes.iter().map(|h| format!("{h:016x}")).collect(),
            s: self
                .ink
                .strokes
                .iter()
                .map(|s| WStroke {
                    k: s.kind.name().into(),
                    c: s.colour.hex(),
                    w: s.width,
                    f: s.fill.map(Colour::hex),
                    z: s.closed,
                    a: index(s.anchor),
                    p: encode_points(&s.pts),
                    v: (!s.nibs.is_empty()).then(|| encode_nibs(&s.nibs, |n| n.wide)),
                    d: s.nibs.iter().any(|n| n.dark < 1.0).then(|| encode_nibs(&s.nibs, |n| n.dark)),
                })
                .collect(),
            l: self
                .ink
                .labels
                .iter()
                .map(|l| WLabel {
                    a: index(l.anchor),
                    x: round2(l.at.x),
                    y: round2(l.at.y),
                    t: l.text.clone(),
                    c: l.colour.hex(),
                    s: round2(l.size),
                })
                .collect(),
            i: self
                .ink
                .pictures
                .iter()
                .map(|p| WPicture {
                    f: p.file.clone(),
                    a: index(p.anchor),
                    x: round2(p.at.x),
                    y: round2(p.at.y),
                    w: round2(p.size.x),
                    h: round2(p.size.y),
                    m: p.place.name().into(),
                })
                .collect(),
        };
        serde_json::to_string(&wire).unwrap_or_default()
    }

    /// The page from a container's `page.json` (`plain`: its text file is plain text); None when it cannot be read whole.
    /// Its pictures' bytes are given after (`files`).
    pub fn from_json(json: &str, plain: bool) -> Option<Sheet> {
        let w: Wire = serde_json::from_str(json).ok()?;
        if !(w.w.is_finite() && w.w > 50.0 && w.w < 100_000.0 && w.size.is_finite() && w.size > 4.0 && w.size < 1000.0) {
            return None;
        }
        if w.h.len() != w.tops.len() || w.tops.iter().any(|t| !t.is_finite()) {
            return None;
        }
        let hashes =
            w.h.iter().map(|h| (h.len() == 16).then(|| u64::from_str_radix(h, 16).ok()).flatten()).collect::<Option<Vec<u64>>>()?;
        let n = w.tops.len() as u32;
        let id = |a: Option<usize>| -> Option<Option<u32>> {
            match a {
                None => Some(None),
                Some(i) if (i as u32) < n => Some(Some(i as u32)),
                Some(_) => None,
            }
        };
        let mut sheet = Sheet {
            width: w.w,
            font: w.font,
            size: w.size,
            paper: Paper::parse(&w.paper),
            ink: Snap::default(),
            plain,
            files: BTreeMap::new(),
            key: UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ids: (0..n).collect(),
            hashes,
            tops: w.tops.iter().enumerate().map(|(i, t)| (i as u32, *t)).collect(),
            next_id: n,
            generation: None,
            undo: vec![],
            redo: vec![],
        };
        // (a number too large for its kind is read as infinite, and could not be written again)
        let finite = |of: &[f32]| of.iter().all(|v| v.is_finite());
        for s in w.s {
            if !finite(&[s.w]) {
                return None;
            }
            let mut st = Stroke::new(Kind::parse(&s.k)?, Colour::parse(&s.c)?, s.w, decode_points(&s.p)?, s.z, id(s.a)?);
            if s.v.is_some() || s.d.is_some() {
                let nibs = decode_nibs(s.v.as_deref(), s.d.as_deref(), st.pts.len())?;
                if st.kind.freehand() && !st.kind.behind() && !st.closed {
                    st = st.with_nibs(nibs);
                }
            }
            st.fill = match s.f {
                Some(f) => Some(Colour::parse(&f)?),
                None => None,
            };
            sheet.ink.strokes.push(Arc::new(st));
        }
        for l in w.l {
            if !finite(&[l.x, l.y, l.s]) {
                return None;
            }
            sheet.ink.labels.push(Label { anchor: id(l.a)?, at: pos2(l.x, l.y), text: l.t, colour: Colour::parse(&l.c)?, size: l.s });
        }
        for p in w.i {
            if !safe_name(&p.f) || !finite(&[p.x, p.y, p.w, p.h]) {
                return None;
            }
            sheet.ink.pictures.push(Picture {
                file: p.f,
                anchor: id(p.a)?,
                at: pos2(p.x, p.y),
                size: vec2(p.w.max(4.0), p.h.max(4.0)),
                place: Place::parse(&p.m)?,
            });
        }
        Some(sheet)
    }
}

/// A picture's file name as kept: a plain name in the container's `pictures/`, never a path out of it.
pub fn safe_name(f: &str) -> bool {
    !f.is_empty() && !f.contains(['/', '\\', '\0']) && f != "." && f != ".."
}

#[derive(Serialize, Deserialize)]
struct Wire {
    w: f32,
    font: String,
    size: f32,
    #[serde(default)]
    paper: String,
    #[serde(default)]
    tops: Vec<f32>,
    #[serde(default)]
    h: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    s: Vec<WStroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    l: Vec<WLabel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    i: Vec<WPicture>,
}

#[derive(Serialize, Deserialize)]
struct WStroke {
    k: String,
    c: String,
    w: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    f: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    z: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<usize>,
    p: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    v: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    d: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct WLabel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<usize>,
    x: f32,
    y: f32,
    t: String,
    c: String,
    s: f32,
}

#[derive(Serialize, Deserialize)]
struct WPicture {
    f: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    a: Option<usize>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    m: String,
}

/// (Numbers this large have no fraction, and times a hundred they could be none any more.)
const WHOLE: f32 = 1e9;

fn round2(v: f32) -> f32 {
    if v.abs() > WHOLE {
        return v;
    }
    (v * 100.0).round() / 100.0
}

fn quant(v: f32) -> f32 {
    if v.abs() > WHOLE {
        return v;
    }
    (v * QUANTUM).round() / QUANTUM
}

// ---------------------------------------------------------------- points, compactly

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn varint(out: &mut Vec<u8>, v: i64) {
    let mut z = ((v << 1) ^ (v >> 63)) as u64;
    loop {
        let b = (z & 0x7f) as u8;
        z >>= 7;
        if z == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn encode_points(pts: &[Pos2]) -> String {
    let mut bytes = Vec::with_capacity(pts.len() * 3);
    let (mut px, mut py) = (0i64, 0i64);
    for p in pts {
        let (x, y) = ((p.x * QUANTUM).round() as i64, (p.y * QUANTUM).round() as i64);
        // (from one end of the numbers to the other it goes round, and round again when it is read)
        varint(&mut bytes, x.wrapping_sub(px));
        varint(&mut bytes, y.wrapping_sub(py));
        (px, py) = (x, y);
    }
    base64(&bytes)
}

fn decode_points(s: &str) -> Option<Vec<Pos2>> {
    let vals = varints(s)?;
    if vals.len() % 2 != 0 || vals.is_empty() {
        return None;
    }
    let (mut x, mut y) = (0i64, 0i64);
    Some(
        vals.chunks(2)
            .map(|d| {
                x = x.wrapping_add(d[0]);
                y = y.wrapping_add(d[1]);
                pos2(x as f32 / QUANTUM, y as f32 / QUANTUM)
            })
            .collect(),
    )
}

/// One value of each nib, as the points are written: the first, then the differences.
fn encode_nibs(nibs: &[Nib], of: impl Fn(&Nib) -> f32) -> String {
    let mut bytes = Vec::with_capacity(nibs.len());
    let mut last = 0i64;
    for n in nibs {
        let v = (of(n) * NIB_QUANTUM).round() as i64;
        varint(&mut bytes, v - last);
        last = v;
    }
    base64(&bytes)
}

/// The nibs of a stroke of `n` points from its widths and, if it has them, its darknesses; None when either is not whole.
fn decode_nibs(wide: Option<&str>, dark: Option<&str>, n: usize) -> Option<Vec<Nib>> {
    let read = |s: &str, most: i64| -> Option<Vec<f32>> {
        let mut last = 0i64;
        let vals: Option<Vec<f32>> = varints(s)?
            .into_iter()
            .map(|d| {
                last = last.checked_add(d)?;
                (1..=most).contains(&last).then_some(last as f32 / NIB_QUANTUM)
            })
            .collect();
        vals.filter(|v| v.len() == n)
    };
    let wide = read(wide?, WIDEST)?;
    let dark = dark.map_or(Some(vec![1.0; n]), |d| read(d, DARKEST))?;
    Some(wide.into_iter().zip(dark).map(|(wide, dark)| Nib { wide, dark }).collect())
}

fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..=c.len() {
            s.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
    }
    s
}

/// The numbers written in `s`; None when it is not base64 or ends inside one.
fn varints(s: &str) -> Option<Vec<i64>> {
    let mut bits = 0u32;
    let mut nbits = 0;
    let mut bytes = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.bytes() {
        let v = B64.iter().position(|&b| b == c)? as u32;
        bits = bits << 6 | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            bytes.push((bits >> nbits) as u8);
            bits &= (1 << nbits) - 1;
        }
    }
    let mut vals = vec![];
    let (mut z, mut shift) = (0u64, 0);
    for b in bytes {
        if shift > 63 {
            return None;
        }
        z |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            vals.push((z >> 1) as i64 ^ -((z & 1) as i64));
            (z, shift) = (0, 0);
        } else {
            shift += 7;
        }
    }
    (shift == 0).then_some(vals)
}

// ---------------------------------------------------------------- blocks: finding them again after an edit

/// The fingerprint of each top-level block's source, in order (`plain`: a plain text, whose blocks are its paragraphs).
pub fn block_hashes(text: &str, plain: bool) -> Vec<u64> {
    hashes_at(text, &md::parse_as(text, plain).1)
}

/// The same, given where each top-level block begins (bytes).
pub fn hashes_at(text: &str, starts: &[usize]) -> Vec<u64> {
    starts
        .iter()
        .enumerate()
        .map(|(k, &s)| {
            let e = starts.get(k + 1).copied().unwrap_or(text.len()).max(s);
            fingerprint(text.get(s..e).unwrap_or("").trim())
        })
        .collect()
}

/// A block's fingerprint as page.json keeps it: FNV-1a, 64 bits, of its UTF-8 bytes (the same in every build and on every
/// machine, unlike the standard library's hasher).
pub fn fingerprint(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// The ids for the blocks `new`, the blocks `old` having had `ids`: a block found unchanged keeps its id (the longest run of
/// them in order), and between two found blocks changed ones take the old ones' ids in turn (an edited paragraph keeps its
/// ink); the rest are new.
fn remap(old: &[u64], new: &[u64], ids: &[u32], next: &mut u32) -> Vec<u32> {
    let mut out = vec![u32::MAX; new.len()];
    let ids_of = |i: usize| ids.get(i).copied();
    // the same at both ends
    let mut pre = 0;
    while pre < old.len() && pre < new.len() && old[pre] == new[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < old.len() - pre && suf < new.len() - pre && old[old.len() - 1 - suf] == new[new.len() - 1 - suf] {
        suf += 1;
    }
    let mut pairs: Vec<(usize, usize)> = (0..pre).map(|i| (i, i)).collect();
    let (o, n) = (&old[pre..old.len() - suf], &new[pre..new.len() - suf]);
    if o.len() * n.len() <= 4_000_000 {
        // the longest common run, in order
        let mut dp = vec![0u32; (o.len() + 1) * (n.len() + 1)];
        let w = n.len() + 1;
        for i in (0..o.len()).rev() {
            for j in (0..n.len()).rev() {
                dp[i * w + j] = if o[i] == n[j] { dp[(i + 1) * w + j + 1] + 1 } else { dp[(i + 1) * w + j].max(dp[i * w + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < o.len() && j < n.len() {
            if o[i] == n[j] {
                pairs.push((pre + i, pre + j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * w + j] >= dp[i * w + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    pairs.extend((0..suf).map(|k| (old.len() - suf + k, new.len() - suf + k)));
    // the changed blocks between two found ones, paired in turn
    let mut last = (0usize, 0usize);
    let mut gaps = vec![];
    for &(a, b) in pairs.iter().chain([(old.len(), new.len())].iter()) {
        gaps.push((last.0..a, last.1..b));
        last = (a + 1, b + 1);
    }
    for &(a, b) in &pairs {
        if let Some(id) = ids_of(a) {
            out[b] = id;
        }
    }
    for (og, ng) in gaps {
        for (a, b) in og.zip(ng) {
            if let Some(id) = ids_of(a) {
                out[b] = id;
            }
        }
    }
    for v in &mut out {
        if *v == u32::MAX {
            *v = *next;
            *next += 1;
        }
    }
    out
}

// ---------------------------------------------------------------- geometry

/// How far `p` is from the segment `a`-`b`, and how far along it the nearest place is (0 to 1).
fn to_segment(p: Pos2, a: Pos2, b: Pos2) -> (f32, f32) {
    // (in numbers so large that the square of any place is one)
    let less = |v: Pos2, w: Pos2| (f64::from(v.x) - f64::from(w.x), f64::from(v.y) - f64::from(w.y));
    let (ab, ap) = (less(b, a), less(p, a));
    let len2 = ab.0 * ab.0 + ab.1 * ab.1;
    let t = if len2 < 1e-6 { 0.0 } else { ((ap.0 * ab.0 + ap.1 * ab.1) / len2).clamp(0.0, 1.0) };
    ((ap.0 - ab.0 * t).hypot(ap.1 - ab.1 * t) as f32, t as f32)
}

/// Between which places of the line from `a` to `b` (0 to 1) it lies within reach of `p`, the reach going evenly from the first of
/// `reach` to the second; None when nowhere. What is within reach is always one stretch.
fn passed(a: Pos2, b: Pos2, reach: (f32, f32), p: Pos2) -> Option<(f64, f64)> {
    let far = |v: f32, w: f32| f64::from(v) - f64::from(w);
    let (d, w) = ((far(a.x, p.x), far(a.y, p.y)), (far(b.x, a.x), far(b.y, a.y)));
    let (r, more) = (f64::from(reach.0), far(reach.1, reach.0));
    // squared, how far it is beyond the reach: (d + w t)² - (r + more t)²
    let (x, y, z) = (w.0 * w.0 + w.1 * w.1 - more * more, 2.0 * (d.0 * w.0 + d.1 * w.1 - r * more), d.0 * d.0 + d.1 * d.1 - r * r);
    let root = (y * y - 4.0 * x * z).sqrt();
    // (the root that is no difference of two like numbers, and the other from it)
    let q = -(y + root.copysign(y)) / 2.0;
    let mut at = [0.0, q / x, z / q, 1.0].map(|t| if t > 0.0 && t < 1.0 { t } else { f64::from(u8::from(t >= 1.0)) });
    at.sort_by(f64::total_cmp);
    let within = |t: f64| (x * t + y) * t + z <= 0.0;
    let mut found: Option<(f64, f64)> = None;
    for k in at.windows(2).filter(|k| k[1] > k[0] && within((k[0] + k[1]) / 2.0)) {
        found = Some((found.map_or(k[0], |f| f.0), k[1]));
    }
    found
}

/// How far `p` is from the segment `a`-`b`.
pub fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    to_segment(p, a, b).0
}

/// Whether `p` is inside the polygon `poly` (even-odd).
pub fn inside(poly: &[Pos2], p: Pos2) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
    }
    c
}

/// Whether the eraser at `p` (page units, from the page's top), `r` wide each way, touches stroke `s` whose block's top is
/// `top`: its line, or inside it when it is filled.
pub fn touches(s: &Stroke, top: f32, p: Pos2, r: f32) -> bool {
    let p = p - vec2(0.0, top);
    if !s.bbox.expand(r + s.reach).contains(p) {
        return false;
    }
    if s.fill.is_some() && s.closed && inside(&s.pts, p) {
        return true;
    }
    match s.pts.len() {
        0 => false,
        1 => s.pts[0].distance(p) <= r + s.half(0, 0, 0.0),
        n => {
            let segs = if s.closed { n } else { n - 1 };
            (0..segs).any(|i| {
                let j = (i + 1) % n;
                let (d, t) = to_segment(p, s.pts[i], s.pts[j]);
                d <= r + s.half(i, j, t)
            })
        }
    }
}

/// The partial eraser at `p` on stroke `s`: what is left of it (no piece, one or several), or None when it is not touched.
/// A closed shape opens where it is cut; a cut shape is ink like any other.
pub fn erase_part(s: &Stroke, top: f32, p: Pos2, r: f32) -> Option<Vec<Stroke>> {
    if !touches(s, top, p, r) {
        return None;
    }
    let p = p - vec2(0.0, top);
    let n = s.pts.len();
    let ends = if s.closed && n > 2 { n } else { n.max(1) - 1 };
    let kind = match s.kind {
        Kind::Line | Kind::Arrow | Kind::Rect | Kind::Ellipse => Kind::Pen,
        k => k,
    };
    let mut pieces: Vec<(Vec<Pos2>, Vec<Nib>)> = vec![];
    let mut cur = (vec![], vec![]);
    let put = |cur: &mut (Vec<Pos2>, Vec<Nib>), i: usize, j: usize, t: f64| {
        let at = |a: f32, b: f32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t) as f32;
        cur.0.push(pos2(at(s.pts[i].x, s.pts[j].x), at(s.pts[i].y, s.pts[j].y)));
        if !s.nibs.is_empty() {
            cur.1.push(nib::between(&s.nibs, i, j, t as f32));
        }
    };
    // (a little further than it reaches: its points are kept to the quarter, and it would find the end that it left itself)
    let r = r + 0.25;
    for i in 0..ends.max(1) {
        // (a stroke of one point is a line to its own place)
        let j = (i + 1) % n;
        let Some((from, to)) = passed(s.pts[i], s.pts[j], (s.half(i, j, 0.0) + r, s.half(i, j, 1.0) + r), p) else {
            put(&mut cur, i, j, 0.0);
            continue;
        };
        if from > 0.0 || !cur.0.is_empty() {
            put(&mut cur, i, j, 0.0);
        }
        if from > 0.0 {
            put(&mut cur, i, j, from);
        }
        pieces.push(std::mem::take(&mut cur));
        if to < 1.0 {
            put(&mut cur, i, j, to);
        }
    }
    if !cur.0.is_empty() {
        put(&mut cur, ends % n, ends % n, 0.0);
    }
    pieces.push(cur);
    let stroke = |(pts, nibs): (Vec<Pos2>, Vec<Nib>)| {
        let (pts, nibs) = if nibs.is_empty() { (simplify(&pts, 0.2), nibs) } else { nib::thinned(&pts, &nibs, 0.2) };
        Stroke::new(kind, s.colour, s.width, pts, false, s.anchor).with_nibs(nibs)
    };
    Some(pieces.into_iter().filter(|p| p.0.len() >= 2).map(stroke).collect())
}

/// Whether the lasso `poly` takes stroke `s` (whose block's top is `top`): most of its points inside.
pub fn lassoed(poly: &[Pos2], s: &Stroke, top: f32) -> bool {
    if s.pts.is_empty() {
        return false;
    }
    let d = vec2(0.0, top);
    let n = s.pts.iter().filter(|&&q| inside(poly, q + d)).count();
    n * 5 >= s.pts.len() * 3
}

/// The points without the ones a straight line through their neighbours would draw as well (Ramer-Douglas-Peucker, `tol`).
pub fn simplify(pts: &[Pos2], tol: f32) -> Vec<Pos2> {
    pts.iter().zip(kept(pts, tol, |_, _, _, _| 0.0)).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// Which points `simplify` keeps. `off(i, a, b, t)`: what else of point `i` would be wrong without it, and by how much, with
/// `a` and `b` the points kept beside it and `t` how far it is between them.
pub fn kept(pts: &[Pos2], tol: f32, off: impl Fn(usize, usize, usize, f32) -> f32) -> Vec<bool> {
    if pts.len() < 3 {
        return vec![true; pts.len()];
    }
    let mut keep = vec![false; pts.len()];
    let last = pts.len() - 1;
    let mut stack: Vec<(usize, usize)> = (0..last).step_by(RUN).map(|a| (a, (a + RUN).min(last))).collect();
    for (a, b) in &stack {
        (keep[*a], keep[*b]) = (true, true);
    }
    while let Some((a, b)) = stack.pop() {
        let (mut best, mut at) = (0.0, 0);
        for i in a + 1..b {
            let (d, t) = to_segment(pts[i], pts[a], pts[b]);
            let d = d.max(off(i, a, b, t));
            if d > best {
                (best, at) = (d, i);
            }
        }
        if best > tol {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }
    keep
}

/// A hand-drawn line made a little smoother (each point with its neighbours), its ends kept.
pub fn smooth(pts: &[Pos2]) -> Vec<Pos2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(pts.len());
    out.push(pts[0]);
    for w in pts.windows(3) {
        out.push(pos2((w[0].x + 2.0 * w[1].x + w[2].x) / 4.0, (w[0].y + 2.0 * w[1].y + w[2].y) / 4.0));
    }
    out.push(pts[pts.len() - 1]);
    out
}

/// The points of a rectangle with corners `a` and `b`.
pub fn rect_points(a: Pos2, b: Pos2) -> Vec<Pos2> {
    let r = Rect::from_two_pos(a, b);
    vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
}

/// The points of an ellipse inside the rectangle with corners `a` and `b`.
pub fn ellipse_points(a: Pos2, b: Pos2) -> Vec<Pos2> {
    let r = Rect::from_two_pos(a, b);
    let (c, rx, ry) = (r.center(), r.width() / 2.0, r.height() / 2.0);
    let n = 48;
    (0..n)
        .map(|k| {
            let t = k as f32 / n as f32 * std::f32::consts::TAU;
            pos2(c.x + rx * t.cos(), c.y + ry * t.sin())
        })
        .collect()
}

/// A hand-drawn stroke held still at its end, made what it was meant to be: a closed one a rectangle or an ellipse (the one
/// it is nearer), any other a straight line from its start to its end.
pub fn straighten(pts: &[Pos2]) -> (Kind, Vec<Pos2>, bool) {
    let (Some(&a), Some(&b)) = (pts.first(), pts.last()) else { return (Kind::Line, pts.to_vec(), false) };
    let bb = Rect::from_points(pts);
    let size = bb.width().max(bb.height());
    let closed = pts.len() > 8 && size > 12.0 && a.distance(b) < size * 0.25;
    if !closed {
        return (Kind::Line, vec![a, b], false);
    }
    // how far the points are from either shape's outline, on average
    let rect = rect_points(bb.min, bb.max);
    let ell = ellipse_points(bb.min, bb.max);
    let off = |shape: &[Pos2]| {
        let n = shape.len();
        pts.iter().map(|&p| (0..n).map(|i| dist_to_segment(p, shape[i], shape[(i + 1) % n])).fold(f32::MAX, f32::min)).sum::<f32>()
            / pts.len() as f32
    };
    if off(&rect) < off(&ell) {
        (Kind::Rect, rect, true)
    } else {
        (Kind::Ellipse, ell, true)
    }
}

/// The head of an arrow from `a` to `b`: its two wing points (the tip is `b`).
pub fn arrow_head(a: Pos2, b: Pos2, width: f32) -> [Pos2; 2] {
    let dir = (b - a).normalized();
    let len = (width * 4.0).max(10.0);
    let back = b - dir * len;
    let side = vec2(-dir.y, dir.x) * len * 0.5;
    [back + side, back - side]
}

/// Triangles filling the polygon `poly`: their corners, and three numbers of them for each. `px`: the size of a pixel.
pub fn filling(poly: &[Pos2], px: f32) -> (Vec<Pos2>, Vec<u32>) {
    if poly.len() <= EARS {
        return (poly.to_vec(), triangulate(poly));
    }
    let corners = rows_of(poly, px);
    let two = |k: usize| [0, 1, 2, 0, 2, 3].map(|c| (k * 4 + c) as u32);
    let triangles = (0..corners.len() / 4).flat_map(two).collect();
    (corners, triangles)
}

/// The inside of `poly` (even-odd, as `inside` has it) in rows a pixel high, higher ones when that would be too many: four corners
/// for each stretch of a row. It takes no longer than there are sides and crossings, however the sides lie.
fn rows_of(poly: &[Pos2], px: f32) -> Vec<Pos2> {
    let b = Rect::from_points(poly);
    if !poly.iter().all(|p| p.is_finite()) || !b.is_positive() {
        return vec![];
    }
    let sides = || (0..poly.len()).map(|i| (poly[i], poly[(i + 1) % poly.len()])).map(|(p, q)| if p.y <= q.y { (p, q) } else { (q, p) });
    let mut rows = (b.height() / px.max(1e-3)).ceil().clamp(1.0, ROWS);
    // the rows whose middle a side crosses
    let crossed = |p: Pos2, q: Pos2, rows: f32| {
        let at = |y: f32| ((y - b.min.y) / b.height() * rows - 0.5).ceil().max(0.0) as usize;
        at(p.y)..at(q.y).min(rows as usize)
    };
    let all = sides().map(|(p, q)| crossed(p, q, rows).len()).sum::<usize>();
    if all > CROSSINGS {
        rows = (rows * (CROSSINGS as f32 / all as f32)).floor().max(1.0);
    }
    let high = b.height() / rows;
    let mut of: Vec<Vec<[f32; 3]>> = vec![vec![]; rows as usize];
    for (p, q) in sides() {
        for k in crossed(p, q, rows) {
            let top = b.min.y + k as f32 * high;
            let x = |y: f32| p.x + (q.x - p.x) * ((y.clamp(p.y, q.y) - p.y) / (q.y - p.y));
            of[k].push([x(top + high / 2.0), x(top), x(top + high)]);
        }
    }
    let mut out = vec![];
    for (k, row) in of.iter_mut().enumerate() {
        row.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        // (two rows have the same number for the line between them, so that there is no gap)
        let (top, end) = (b.min.y + k as f32 * high, b.min.y + (k + 1) as f32 * high);
        for s in row.as_chunks::<2>().0 {
            out.extend([pos2(s[0][1], top), pos2(s[1][1], top), pos2(s[1][2], end), pos2(s[0][2], end)]);
        }
    }
    out
}

/// Triangles filling the polygon `poly` (ear clipping; any simple polygon, either way round): indices into it.
fn triangulate(poly: &[Pos2]) -> Vec<u32> {
    let n = poly.len();
    if n < 3 {
        return vec![];
    }
    let area: f32 = (0..n).map(|i| poly[i].x * poly[(i + 1) % n].y - poly[(i + 1) % n].x * poly[i].y).sum();
    let ccw = area > 0.0;
    let mut idx: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity((n - 2) * 3);
    let cross = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let mut guard = 0;
    while idx.len() > 3 && guard < n * n {
        guard += 1;
        let m = idx.len();
        let mut cut = None;
        for k in 0..m {
            let (ia, ib, ic) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            let turn = cross(a, b, c);
            if (turn > 0.0) != ccw || turn.abs() < 1e-6 {
                continue;
            }
            let tri = [a, b, c];
            if idx.iter().all(|&j| j == ia || j == ib || j == ic || !inside(&tri, poly[j])) {
                cut = Some(k);
                out.extend([ia as u32, ib as u32, ic as u32]);
                break;
            }
        }
        match cut {
            Some(k) => {
                idx.remove(k);
            }
            // not simple (it crosses itself): the rest as a fan
            None => break,
        }
    }
    for k in 1..idx.len().saturating_sub(1) {
        out.extend([idx[0] as u32, idx[k] as u32, idx[k + 1] as u32]);
    }
    out
}

// ---------------------------------------------------------------- a drawing as a picture (SVG)

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn svg_colour(c: Colour, text: Color32, alpha: f32) -> (String, f32) {
    let c = c.resolve(text);
    (format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()), c.a() as f32 / 255.0 * alpha)
}

/// Strokes and labels (their points from the page's top, `origin` of each given) as an SVG picture of just their size, the
/// text colour drawn as `text`. Empty when there is nothing to draw.
pub fn svg(strokes: &[(&Stroke, f32)], labels: &[(&Label, f32)], text: Color32) -> Option<String> {
    let mut bb = Rect::NOTHING;
    for (s, top) in strokes {
        bb = bb.union(s.bbox().translate(vec2(0.0, *top)).expand(s.reach * 2.0));
    }
    for (l, top) in labels {
        let at = l.at + vec2(0.0, *top);
        bb = bb.union(Rect::from_min_size(at, vec2(l.shown_size() * 0.6 * l.text.chars().count() as f32, l.shown_size() * 1.3)));
    }
    if !bb.is_positive() {
        return None;
    }
    let bb = bb.expand(4.0);
    let f = |v: f32| format!("{:.2}", v).trim_end_matches('0').trim_end_matches('.').to_string();
    // (a page has hundreds of thousands of these)
    let put = |d: &mut String, v: f32| {
        use std::fmt::Write;
        let n = (v * 100.0).round() as i64;
        let (whole, rest, sign) = (n.abs() / 100, n.abs() % 100, if n < 0 { "-" } else { "" });
        let _ = match (rest, rest % 10) {
            (0, _) => write!(d, "{sign}{whole} "),
            (_, 0) => write!(d, "{sign}{whole}.{} ", rest / 10),
            _ => write!(d, "{sign}{whole}.{rest:02} "),
        };
    };
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n",
        w = f(bb.width()),
        h = f(bb.height())
    );
    let at = |p: Pos2, top: f32| (p.x - bb.min.x, p.y + top - bb.min.y);
    for (s, top) in strokes {
        let (col, op) = svg_colour(s.colour, text, s.kind.alpha());
        let path = |pts: &[Pos2]| {
            let mut d = String::new();
            for (k, p) in pts.iter().enumerate() {
                let (x, y) = at(*p, *top);
                d.push_str(if k == 0 { "M" } else { "L" });
                put(&mut d, x);
                put(&mut d, y);
            }
            d
        };
        // SVG has no line of a changing width: even pieces instead, in a group that is see-through as a whole, so that nothing shows
        // where two meet and a pencil's line is no darker where it crosses itself. (It is made whenever the page is written, so it
        // has to be cheap, and with the points that a small picture needs.)
        if !s.nibs.is_empty() {
            let dark = s.nibs.iter().map(|n| n.dark).sum::<f32>() / s.nibs.len() as f32;
            let (pts, nibs) = nib::thinned(&s.pts, &s.nibs, 0.4);
            out.push_str(&format!(
                "<g fill=\"none\" stroke=\"{col}\" opacity=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n",
                f(op * dark)
            ));
            for (pts, wide) in nib::runs(&pts, &nibs) {
                let mut d = path(&pts);
                if let [dot] = pts[..] {
                    d.push_str(&path(&[dot]).replace('M', "L")); // (a line to its own place)
                }
                out.push_str(&format!("<path d=\"{}\" stroke-width=\"{}\"/>\n", d.trim_end(), f(s.wide() * wide)));
            }
            out.push_str("</g>\n");
            continue;
        }
        let mut d = path(&s.pts);
        if s.closed {
            d.push('Z');
        }
        let fill = match s.fill {
            Some(c) => {
                let (fc, fo) = svg_colour(c, text, 1.0);
                format!("fill=\"{fc}\" fill-opacity=\"{}\"", f(fo))
            }
            None => "fill=\"none\"".into(),
        };
        let cap = if s.kind == Kind::Highlighter { "butt" } else { "round" };
        out.push_str(&format!(
            "<path d=\"{}\" {fill} stroke=\"{col}\" stroke-opacity=\"{}\" stroke-width=\"{}\" stroke-linecap=\"{cap}\" stroke-linejoin=\"round\"/>\n",
            d.trim_end(),
            f(op),
            f(s.wide())
        ));
        if s.kind == Kind::Arrow && s.pts.len() >= 2 {
            let (a, b) = (s.pts[s.pts.len() - 2], s.pts[s.pts.len() - 1]);
            let [l, r] = arrow_head(a, b, s.wide());
            let ((tx, ty), (lx, ly), (rx, ry)) = (at(b, *top), at(l, *top), at(r, *top));
            out.push_str(&format!(
                "<path d=\"M{} {} L{} {} L{} {} Z\" fill=\"{col}\" fill-opacity=\"{}\"/>\n",
                f(tx),
                f(ty),
                f(lx),
                f(ly),
                f(rx),
                f(ry),
                f(op)
            ));
        }
    }
    for (l, top) in labels {
        let (col, op) = svg_colour(l.colour, text, 1.0);
        let (x, y) = at(l.at, *top);
        out.push_str(&format!(
            "<text x=\"{}\" y=\"{}\" font-family=\"sans-serif\" font-size=\"{}\" fill=\"{col}\" fill-opacity=\"{}\">{}</text>\n",
            f(x),
            f(y + l.shown_size()),
            f(l.shown_size()),
            f(op),
            xml(&l.text)
        ));
    }
    out.push_str("</svg>\n");
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[(f32, f32)]) -> Vec<Pos2> {
        v.iter().map(|&(x, y)| pos2(x, y)).collect()
    }

    fn page(text: &str) -> Sheet {
        let mut s = Sheet::new("Atkinson Hyperlegible", 15.5, block_hashes(text, false), 1, false);
        s.set_tops(&[0.0, 40.0, 80.0, 120.0][..s.ids().len().min(4)]);
        s
    }

    #[test]
    fn points_round_trip_compactly() {
        let p = pts(&[(0.0, 0.0), (10.25, -3.5), (10.25, -3.5), (-400.75, 9000.0), (3.0, 2.0)]);
        let e = encode_points(&p);
        assert!(e.bytes().all(|b| B64.contains(&b)) && !e.contains('-'), "{e}");
        assert_eq!(decode_points(&e).unwrap(), p);
        assert!(decode_points("!!").is_none() && decode_points("").is_none());
        // a hundred points of a hand-drawn line take about three bytes each
        let line: Vec<Pos2> = (0..100).map(|i| pos2(i as f32 * 1.5, (i as f32 * 0.3).sin() * 20.0)).collect();
        assert!(encode_points(&line).len() < 400, "{}", encode_points(&line).len());
    }

    #[test]
    fn page_json_round_trips() {
        let text = "# Map\n\nThe river -- and the bridge.\n\n- one\n- two\n";
        let mut s = page(text);
        s.paper = Paper::Grid;
        let a = Stroke::new(Kind::Pen, Colour::Text, 2.5, pts(&[(1.0, 2.0), (30.0, 4.25)]), false, Some(1));
        let mut b = Stroke::new(Kind::Rect, Colour::Rgba([200, 30, 40, 255]), 3.0, rect_points(pos2(0.0, 0.0), pos2(9.0, 9.0)), true, None);
        b.fill = Some(Colour::Rgba([1, 2, 3, 128]));
        s.ink.strokes = vec![Arc::new(a), Arc::new(b)];
        s.ink.labels.push(Label { anchor: Some(2), at: pos2(5.0, 6.0), text: "North \"here\"".into(), colour: Colour::Text, size: 16.0 });
        s.ink.pictures.push(Picture {
            file: "pic 1.png".into(),
            anchor: Some(0),
            at: pos2(0.0, 0.0),
            size: vec2(320.0, 200.0),
            place: Place::Left,
        });
        let json = s.page_json(text, 1);
        assert!(json.contains("\"h\":[\"") && json.contains("\"tops\":[0.0,40.0,80.0]"), "{json}");
        let mut back = Sheet::from_json(&json, false).expect("the page comes back");
        assert_eq!(back, s);
        assert_eq!(back.top_of(2), Some(80.0));
        back.sync(text, 5);
        assert_eq!(back.ink.strokes[0].anchor.and_then(|a| back.index_of(a)), Some(1), "found again by its fingerprint");
        // fingerprints are fixed: the same on every machine and in every build
        assert_eq!(fingerprint(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fingerprint("a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn a_damaged_page_is_refused() {
        let text = "# Map\n\nWords.\n";
        let mut s = page(text);
        s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 0.0), (5.0, 5.0)]), false, Some(1))));
        s.ink.labels.push(Label { anchor: None, at: pos2(7.0, 8.0), text: "l".into(), colour: Colour::Text, size: 18.0 });
        s.ink.pictures.push(Picture {
            file: "p.png".into(),
            anchor: None,
            at: pos2(1.0, 2.0),
            size: vec2(22.0, 33.0),
            place: Place::Front,
        });
        let good = s.page_json(text, 1);
        assert!(Sheet::from_json(&good, false).is_some());
        let damaged = [
            good.replace("\"k\":\"pen\"", "\"k\":\"brush\""),
            good.replacen('{', "{{", 1),
            good.replace("\"p\":\"", "\"p\":\"%"),
            good.replace("\"h\":[\"", "\"h\":[\"zz"),
            good.replace("\"w\":860.0", "\"w\":1e30"),
            good.replace("\"tops\":[0.0,40.0]", "\"tops\":[0.0]"),
            good.replace("\"a\":1", "\"a\":99"),
            // (infinite as it is read, and nothing a file can have)
            good.replace("\"w\":2.0", "\"w\":1e39"),
            good.replace("\"x\":7.0", "\"x\":-1e39"),
            good.replace("\"s\":18.0", "\"s\":1e39"),
            good.replace("\"h\":33.0", "\"h\":1e39"),
            String::new(),
        ];
        for f in damaged {
            assert_ne!(f, good);
            assert!(Sheet::from_json(&f, false).is_none(), "{f}");
        }
    }

    /// What is past a limit is drawn within it, and written as it was read.
    #[test]
    fn what_a_file_says_beyond_the_limits_is_written_again_as_it_is() {
        let text = "# Map\n\nWords.\n";
        let mut s = page(text);
        let far = pts(&[(0.0, 0.0), (3e15, -1e15), (5.0, 5.0)]);
        for wide in [1e30f32, 30_000.0, -4.0] {
            s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, wide, far.clone(), false, Some(1))));
        }
        for size in [1e30f32, 5000.0, -3.0] {
            let text = "x".repeat(20_000);
            s.ink.labels.push(Label { anchor: None, at: pos2(-1e30, 1e20), text, colour: Colour::Text, size });
        }
        s.ink.pictures.push(Picture {
            file: "p.png".into(),
            anchor: None,
            at: pos2(1e25, 2.0),
            size: vec2(1e30, 9e9),
            place: Place::Front,
        });
        let wide: Vec<f32> = s.ink.strokes.iter().map(|s| s.wide()).collect();
        assert_eq!(wide, [WIDEST_LINE, WIDEST_LINE, 0.0]);
        let first = s.page_json(text, 1);
        let mut back = Sheet::from_json(&first, false).unwrap();
        assert_eq!(back.ink, s.ink);
        assert_eq!(back.page_json(text, 1), first);
    }

    #[test]
    fn ink_stays_with_its_paragraph_when_one_is_added_above() {
        let text = "# Map\n\nThe river.\n\nThe bridge.\n";
        let mut s = page(text);
        let bridge = s.ids()[2];
        s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 3.0), (50.0, 3.0)]), false, Some(bridge))));
        let edited = "# Map\n\nA new paragraph.\n\nThe river.\n\nThe bridge.\n";
        s.sync(edited, 2);
        assert_eq!(s.index_of(bridge), Some(3), "the bridge is the fourth block now, and keeps its ink");
        // written as the text was then, read again against a text changed meanwhile (another paragraph above, elsewhere)
        let json = s.page_json(edited, 2);
        let mut back = Sheet::from_json(&json, false).unwrap();
        let later = "# Map\n\nFirst.\n\nA new paragraph.\n\nThe river.\n\nThe bridge.\n";
        back.sync(later, 7);
        let anchor = back.ink.strokes[0].anchor.unwrap();
        assert_eq!(back.index_of(anchor), Some(4));
        // an edited paragraph keeps its ink too
        let worded = "# Map\n\nFirst.\n\nA new paragraph.\n\nThe river.\n\nThe old bridge.\n";
        back.sync(worded, 8);
        assert_eq!(back.index_of(back.ink.strokes[0].anchor.unwrap()), Some(4));
        // a plain text's blocks are its paragraphs, Markdown or not
        let mut p = Sheet::new("F", 15.5, block_hashes("# not a heading\n\n- nor a list\n", true), 0, true);
        assert_eq!(p.ids().len(), 2);
        p.sync("new\n\n# not a heading\n\n- nor a list\n", 1);
        assert_eq!(p.ids().len(), 3);
    }

    #[test]
    fn ink_of_a_deleted_paragraph_stays_where_it_was() {
        let text = "# Map\n\nThe river.\n\nThe bridge.\n";
        let mut s = page(text);
        let river = s.ids()[1];
        s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 3.0), (50.0, 5.0)]), false, Some(river))));
        s.ink.labels.push(Label { anchor: Some(river), at: pos2(1.0, 2.0), text: "here".into(), colour: Colour::Text, size: 14.0 });
        s.sync("# Map\n\nThe bridge.\n", 2);
        let st = &s.ink.strokes[0];
        assert_eq!(st.anchor, None, "on the page itself now");
        assert_eq!(st.pts, pts(&[(0.0, 43.0), (50.0, 45.0)]), "where the river's paragraph was (its top 40)");
        assert_eq!((s.ink.labels[0].anchor, s.ink.labels[0].at), (None, pos2(1.0, 42.0)));
    }

    #[test]
    fn blocks_are_found_again_in_order() {
        let mut next = 10;
        let ids = remap(&[1, 2, 3, 4], &[9, 1, 2, 4], &[0, 1, 2, 3], &mut next);
        assert_eq!(ids, [10, 0, 1, 3], "one added above, one deleted");
        let ids = remap(&[1, 2, 3], &[1, 7, 3], &[0, 1, 2], &mut next);
        assert_eq!(ids, [0, 1, 2], "an edited one keeps its id");
        let ids = remap(&[], &[5, 6], &[], &mut next);
        assert_eq!(ids, [11, 12]);
    }

    #[test]
    fn the_eraser_finds_strokes_and_cuts_them() {
        let s = Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 0.0), (100.0, 0.0)]), false, Some(1));
        // its block's top is 40: the line is at y 40 on the page
        assert!(touches(&s, 40.0, pos2(50.0, 44.0), 4.0));
        assert!(!touches(&s, 40.0, pos2(50.0, 50.0), 4.0));
        assert!(!touches(&s, 0.0, pos2(50.0, 44.0), 2.0));
        let pieces = erase_part(&s, 40.0, pos2(50.0, 40.0), 5.0).unwrap();
        assert_eq!(pieces.len(), 2, "cut in two");
        assert!(pieces[0].pts.last().unwrap().x < 45.0 && pieces[1].pts[0].x > 55.0);
        assert!(pieces.iter().all(|p| p.anchor == Some(1)));
        assert!(erase_part(&s, 40.0, pos2(50.0, 90.0), 5.0).is_none());
        // the end erased: one piece left; all of it: none
        assert_eq!(erase_part(&s, 40.0, pos2(100.0, 40.0), 5.0).unwrap().len(), 1);
        let dot = Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 0.0), (1.0, 0.0)]), false, None);
        assert!(erase_part(&dot, 0.0, pos2(0.5, 0.0), 5.0).unwrap().is_empty());
        // a filled shape is erased from inside it too
        let mut sq = Stroke::new(Kind::Rect, Colour::Text, 2.0, rect_points(pos2(0.0, 0.0), pos2(50.0, 50.0)), true, None);
        assert!(!touches(&sq, 0.0, pos2(25.0, 25.0), 2.0));
        sq.fill = Some(Colour::Text);
        assert!(touches(&sq, 0.0, pos2(25.0, 25.0), 2.0));
    }

    #[test]
    fn the_lasso_takes_what_is_mostly_inside() {
        let lasso = rect_points(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let inner = Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(10.0, 10.0), (50.0, 50.0), (90.0, 20.0)]), false, None);
        let half = Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(50.0, 50.0), (150.0, 50.0), (160.0, 60.0)]), false, None);
        assert!(lassoed(&lasso, &inner, 0.0));
        assert!(!lassoed(&lasso, &half, 0.0));
        assert!(!lassoed(&lasso, &inner, 200.0), "its block lower on the page");
        assert!(inside(&lasso, pos2(1.0, 99.0)) && !inside(&lasso, pos2(-1.0, 50.0)));
    }

    #[test]
    fn holding_at_the_end_straightens() {
        let wobbly: Vec<Pos2> = (0..20).map(|i| pos2(i as f32 * 5.0, (i as f32).sin() * 2.0)).collect();
        let (k, p, closed) = straighten(&wobbly);
        assert_eq!((k, p.len(), closed), (Kind::Line, 2, false));
        let square: Vec<Pos2> = rect_points(pos2(0.0, 0.0), pos2(80.0, 60.0))
            .iter()
            .cycle()
            .take(5)
            .collect::<Vec<_>>()
            .windows(2)
            .flat_map(|w| (0..10).map(move |k| *w[0] + (*w[1] - *w[0]) * (k as f32 / 10.0)))
            .collect();
        assert_eq!(straighten(&square).0, Kind::Rect);
        let ring = ellipse_points(pos2(0.0, 0.0), pos2(80.0, 60.0));
        assert_eq!(straighten(&ring).0, Kind::Ellipse);
    }

    #[test]
    fn concave_shapes_are_filled_whole() {
        // an L: six corners, four triangles, covering its area (2 + 1 = 3 squares of 10)
        let l = pts(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)]);
        for poly in [l.clone(), l.iter().rev().copied().collect()] {
            let t = triangulate(&poly);
            assert_eq!(t.len(), 12);
            let area: f32 = t
                .chunks(3)
                .map(|c| {
                    let (a, b, d) = (poly[c[0] as usize], poly[c[1] as usize], poly[c[2] as usize]);
                    ((b.x - a.x) * (d.y - a.y) - (b.y - a.y) * (d.x - a.x)).abs() / 2.0
                })
                .sum();
            assert!((area - 300.0).abs() < 0.01, "{area}");
        }
    }

    #[test]
    fn a_drawing_becomes_an_svg_picture() {
        let a = Stroke::new(Kind::Arrow, Colour::Rgba([255, 0, 0, 255]), 3.0, pts(&[(10.0, 10.0), (60.0, 10.0)]), false, Some(0));
        let l = Label { anchor: None, at: pos2(10.0, 30.0), text: "A & <B>".into(), colour: Colour::Text, size: 14.0 };
        let svg = svg(&[(&a, 100.0)], &[(&l, 0.0)], Color32::BLACK).unwrap();
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""), "{svg}");
        assert!(svg.contains("stroke=\"#ff0000\"") && svg.contains("A &amp; &lt;B&gt;") && svg.contains("fill=\"#000000\""), "{svg}");
        assert_eq!(svg.matches("<path").count(), 2, "the line and its head");
        assert!(super::svg(&[], &[], Color32::BLACK).is_none());
    }

    /// A pen's stroke of `kind` along y 5: thin, thick, thin, and for a pencil light, dark, light.
    fn pressed(kind: Kind) -> Stroke {
        let p = pts(&[(0.0, 5.0), (50.0, 5.0), (100.0, 5.0)]);
        let dark = |d: f32| if kind == Kind::Pencil { d } else { 1.0 };
        let nibs = [(0.3, 0.25), (4.0, 0.9), (0.3, 0.25)].map(|(wide, d)| Nib { wide, dark: dark(d) });
        Stroke::new(kind, Colour::Text, 4.0, p, false, Some(1)).with_nibs(nibs.to_vec())
    }

    /// A page without a pen's strokes is written as it was before there were any, byte for byte; with them, each has its widths
    /// (and a pencil its darkness) beside its points, and comes back the same.
    #[test]
    fn a_pens_line_is_kept_beside_its_points() {
        let text = "# Map\n\nWords.\n";
        let mut s = page(text);
        s.ink.strokes.push(Arc::new(Stroke::new(Kind::Pen, Colour::Text, 2.5, pts(&[(1.0, 2.0), (30.0, 4.25)]), false, Some(1))));
        let before = "{\"w\":860.0,\"font\":\"Atkinson Hyperlegible\",\"size\":15.5,\"paper\":\"blank\",\"tops\":[0.0,40.0],\"h\":[\"b250bdaa84b78010\",\"1006c3917fab060c\"],\"s\":[{\"k\":\"pen\",\"c\":\"text\",\"w\":2.5,\"a\":1,\"p\":\"CBDoARI\"}]}";
        assert_eq!(s.page_json(text, 1), before);
        s.ink.strokes.extend([Kind::Pen, Kind::Pencil, Kind::Marker].map(|k| Arc::new(pressed(k))));
        let json = s.page_json(text, 1);
        assert_eq!((json.matches("\"v\":").count(), json.matches("\"d\":").count()), (3, 1), "{json}");
        let back = Sheet::from_json(&json, false).expect("the page comes back");
        assert_eq!(back, s);
        assert_eq!(back.ink.strokes[2].nibs[1], Nib { wide: 4.0, dark: 0.9 });
        assert!(back.ink.strokes[2].nibs != back.ink.strokes[1].nibs && back.ink.strokes[2] != back.ink.strokes[1]);
        // a hundred points of a hand's line: two bytes more for each
        let nibs = |n: &Nib| n.wide;
        let hand: Vec<Nib> = (0..100).map(|i| Nib { wide: 0.8 + (i as f32 * 0.1).sin() * 0.5, dark: 1.0 }).collect();
        assert!(encode_nibs(&hand, nibs).len() < 270, "{}", encode_nibs(&hand, nibs).len());
    }

    #[test]
    fn a_damaged_line_of_a_pen_is_refused() {
        let text = "# Map\n\nWords.\n";
        let mut s = page(text);
        s.ink.strokes.push(Arc::new(pressed(Kind::Pencil)));
        let good = s.page_json(text, 1);
        let wide = |v: &[f32]| encode_nibs(&v.iter().map(|&wide| Nib { wide, dark: 1.0 }).collect::<Vec<_>>(), |n| n.wide);
        let v = wide(&[0.3, 4.0, 0.3]);
        let d = wide(&[0.25, 0.9, 0.25]);
        assert!(good.contains(&format!("\"v\":\"{v}\",\"d\":\"{d}\"")), "{good}");
        assert!(Sheet::from_json(&good.replace(&v, &wide(&[0.01, 10.0, 10.0])), false).is_some(), "the widest and the thinnest there is");
        for (what, bad) in [
            ("a width too few", good.replace(&v, &wide(&[0.3, 4.0]))),
            ("a width too many", good.replace(&v, &wide(&[0.3; 4]))),
            ("too wide", good.replace(&v, &wide(&[0.3, 10.01, 0.3]))),
            ("no width", good.replace(&v, &wide(&[0.3, 0.0, 0.3]))),
            ("less than none", good.replace(&v, &wide(&[0.3, -1.0, 0.3]))),
            ("darker than dark", good.replace(&d, &wide(&[0.25, 1.01, 0.25]))),
            ("a number cut short", good.replace(&d, "/w")),
            ("not base64", good.replace(&d, "%%%%")),
            ("a sum past the numbers there are", good.replace(&d, "/v//////////AQ/+//////////8B")),
            ("darkness without width", good.replace(&format!("\"v\":\"{v}\","), "")),
        ] {
            assert_ne!(bad, good, "{what}");
            assert!(Sheet::from_json(&bad, false).is_none(), "{what}: {bad}");
        }
        // on a shape they mean nothing, and are passed over
        let shape = Sheet::from_json(&good.replace("\"k\":\"pencil\"", "\"k\":\"line\""), false).unwrap();
        assert!(shape.ink.strokes[0].nibs.is_empty());
    }

    /// Whatever is done to a pen's stroke, the line stays as the pen made it.
    #[test]
    fn a_pens_line_stays_with_its_stroke() {
        let s = pressed(Kind::Pencil);
        for t in [s.transformed(pos2(0.0, 0.0), 2.0, vec2(5.0, 0.0)), s.shifted(None, 40.0), s.filled(None), s.clone()] {
            assert_eq!(t.nibs, s.nibs);
        }
        assert!(s.transformed(pos2(0.0, 0.0), 4.0, Vec2::ZERO).reach() > 1.9 * s.reach());
        // its paragraph gone
        let mut page = page("# Map\n\nThe river.\n");
        let river = page.ids()[1];
        page.ink.strokes.push(Arc::new(s.shifted(Some(river), 0.0)));
        page.sync("# Map\n", 2);
        assert_eq!((page.ink.strokes[0].anchor, &page.ink.strokes[0].nibs), (None, &s.nibs));
        // part of it erased: the rest as thick and as dark as it was there
        let cut = erase_part(&s, 0.0, pos2(50.0, 5.0), 2.0).unwrap();
        assert_eq!(cut.len(), 2);
        for c in &cut {
            assert_eq!(c.nibs.len(), c.pts.len());
            for (p, n) in c.pts.iter().zip(&c.nibs) {
                let k = 1.0 - (p.x - 50.0).abs() / 50.0;
                assert!((n.wide - (0.3 + 3.7 * k)).abs() < 0.03 && (n.dark - (0.25 + 0.65 * k)).abs() < 0.02, "{p:?} {n:?}");
            }
        }
        // the eraser finds the line where it is thick, and passes beside it where it is thin
        assert!(touches(&s, 0.0, pos2(50.0, 14.0), 2.0) && !touches(&s, 0.0, pos2(3.0, 14.0), 2.0));
        assert!((s.reach() - 11.6).abs() < 0.1, "{} (8, and its soft edge)", s.reach());
    }

    #[test]
    fn a_pens_line_is_even_pieces_in_an_svg_picture() {
        let (pen, pencil) = (pressed(Kind::Pen), pressed(Kind::Pencil));
        let of = |s: &Stroke| svg(&[(s, 0.0)], &[], Color32::BLACK).unwrap();
        for (s, dark) in [(&pen, "\"1\""), (&pencil, "\"0.")] {
            let t = of(s);
            assert!(t.matches("<g ").count() == 1 && t.contains(&format!(" opacity={dark}")) && !t.contains("stroke-opacity"), "{t}");
            let wide: Vec<f32> =
                t.split("stroke-width=\"").skip(1).map(|r| r.split('"').next().unwrap().parse::<f32>().unwrap() / s.width).collect();
            assert!((3..=60).contains(&wide.len()) && wide.len() == t.matches("<path").count(), "{t}");
            // as wide as the line there, within a step
            assert!((wide[0] - s.nibs[0].wide).abs() < 0.16 && (wide[wide.len() - 1] - s.nibs[2].wide).abs() < 0.16, "{t}");
            assert!(wide.windows(2).all(|w| (w[1] - w[0]).abs() < 0.16) && wide.iter().any(|w| *w > 3.8), "{t}");
            // each piece begins where the one before it ended
            let ways: Vec<Vec<&str>> =
                t.split(" d=\"").skip(1).map(|r| r.split('"').next().unwrap().split(['M', 'L']).map(str::trim).collect()).collect();
            assert!(ways.windows(2).all(|w| w[0].last() == w[1].get(1)), "{t}");
        }
        let dot =
            Stroke::new(Kind::Pencil, Colour::Text, 2.0, vec![pos2(5.0, 5.0)], false, None).with_nibs(vec![Nib { wide: 1.0, dark: 1.0 }]);
        assert!(of(&dot).contains("stroke-linecap=\"round\"") && of(&dot).matches('L').count() == 1, "{}", of(&dot));
    }

    /// The eraser on a line between places that are very far away, or no places at all: it takes what it passes over, at once and
    /// without filling the memory.
    #[test]
    fn a_far_line_is_cut_like_any_other() {
        let far = |v: f32| Stroke::new(Kind::Pen, Colour::Text, 2.0, pts(&[(0.0, 0.0), (v, 0.0)]), false, None);
        for v in [1e4, 1e9, 1e18, 1e30, f32::MAX] {
            let cut = erase_part(&far(v), 0.0, pos2(100.0, 0.0), 5.0).expect("touched");
            assert_eq!(cut.len(), 2, "{v}: cut in two");
            assert!((90.0..95.0).contains(&cut[0].bbox().max.x) && (105.0..110.0).contains(&cut[1].bbox().min.x), "{v}: {cut:?}");
            assert!((cut[1].bbox().max.x / v - 1.0).abs() < 1e-3, "{v}: the rest is there");
        }
        for v in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            if let Some(cut) = erase_part(&far(v), 0.0, pos2(100.0, 0.0), 5.0) {
                assert!(cut.iter().map(|c| c.pts.len()).sum::<usize>() < 100);
            }
            erase_part(&far(1000.0), 0.0, pos2(v, 0.0), 5.0);
        }
        // as wide as the world, and with a great many points
        let mut wide = far(1e18);
        wide.width = 1e6;
        wide.settle();
        assert!(erase_part(&wide, 0.0, pos2(100.0, 0.0), 5.0).expect("touched").len() <= 2);
        let many: Vec<Pos2> = (0..100_000).map(|i| pos2(if i % 2 == 0 { -1e6 } else { 1e6 }, i as f32 * 0.25)).collect();
        let cut = erase_part(&Stroke::new(Kind::Pen, Colour::Text, 2.0, many, false, None), 0.0, pos2(0.0, 500.0), 5.0).unwrap();
        assert!(cut.len() > 20 && cut.iter().map(|c| c.pts.len()).sum::<usize>() < 110_000, "{}", cut.len());
    }
}
