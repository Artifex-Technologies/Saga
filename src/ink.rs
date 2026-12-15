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
//! in quarters of a point, the first from its block's top, the rest as differences, zigzag varints in base64. Labels (`l`)
//! and pictures (`i`, a file in the container's `pictures/`, its place: in line, wrapped left or right, behind or in front of
//! the text) are anchored the same way. docs/MTZY.md has the whole format.

use crate::md;
use eframe::egui::{pos2, vec2, Color32, Pos2, Rect, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// A page's width (at 100 %), as the formatted view's widest text.
pub const PAGE_WIDTH: f32 = crate::page::MAX_WIDTH;
/// Points are kept in quarters of a point.
const QUANTUM: f32 = 4.0;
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

    /// Drawn behind the text rather than over it.
    pub fn behind(self) -> bool {
        self == Kind::Highlighter
    }
}

/// One stroke: its points from the top of the block it belongs to (`anchor`, a block's id), or from the page's top. Its `uid`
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
    bbox: Rect,
    uid: u64,
}

impl PartialEq for Stroke {
    fn eq(&self, o: &Stroke) -> bool {
        (self.kind, self.colour, self.width, self.fill, self.closed, self.anchor) == (o.kind, o.colour, o.width, o.fill, o.closed, o.anchor)
            && self.pts == o.pts
    }
}

static UIDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl Stroke {
    /// A stroke, its points kept to the quarter point the file keeps.
    pub fn new(kind: Kind, colour: Colour, width: f32, pts: Vec<Pos2>, closed: bool, anchor: Option<u32>) -> Stroke {
        let mut s = Stroke { kind, colour, width: round2(width), fill: None, closed, anchor, pts, bbox: Rect::NOTHING, uid: 0 };
        s.settle();
        s
    }

    /// Points quantized and the bounds found again, after the points changed: a new stroke.
    fn settle(&mut self) {
        for p in &mut self.pts {
            *p = pos2(quant(p.x), quant(p.y));
        }
        self.bbox = Rect::from_points(&self.pts);
        self.uid = UIDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// Where it lies, from its block's top (or the page's).
    pub fn bbox(&self) -> Rect {
        self.bbox
    }

    pub fn uid(&self) -> u64 {
        self.uid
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
        s.width = round2((s.width * k.sqrt()).max(0.5));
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
        (Place::Inline, "inline", "In line"),
        (Place::Left, "left", "Wrapped, on the left"),
        (Place::Right, "right", "Wrapped, on the right"),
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
        for s in w.s {
            let mut st = Stroke::new(Kind::parse(&s.k)?, Colour::parse(&s.c)?, s.w, decode_points(&s.p)?, s.z, id(s.a)?);
            st.fill = match s.f {
                Some(f) => Some(Colour::parse(&f)?),
                None => None,
            };
            sheet.ink.strokes.push(Arc::new(st));
        }
        for l in w.l {
            sheet.ink.labels.push(Label { anchor: id(l.a)?, at: pos2(l.x, l.y), text: l.t, colour: Colour::parse(&l.c)?, size: l.s });
        }
        for p in w.i {
            if !safe_name(&p.f) {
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

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

fn quant(v: f32) -> f32 {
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
        varint(&mut bytes, x - px);
        varint(&mut bytes, y - py);
        (px, py) = (x, y);
    }
    let mut s = String::with_capacity(bytes.len() * 4 / 3 + 3);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..=c.len() {
            s.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
    }
    s
}

fn decode_points(s: &str) -> Option<Vec<Pos2>> {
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
    if shift != 0 || vals.len() % 2 != 0 || vals.is_empty() {
        return None;
    }
    let (mut x, mut y) = (0i64, 0i64);
    Some(
        vals.chunks(2)
            .map(|d| {
                x += d[0];
                y += d[1];
                pos2(x as f32 / QUANTUM, y as f32 / QUANTUM)
            })
            .collect(),
    )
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

/// How far `p` is from the segment `a`-`b`.
pub fn dist_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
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
    let reach = r + s.width / 2.0;
    if !s.bbox.expand(reach).contains(p) {
        return false;
    }
    if s.fill.is_some() && s.closed && inside(&s.pts, p) {
        return true;
    }
    match s.pts.len() {
        0 => false,
        1 => s.pts[0].distance(p) <= reach,
        n => {
            let segs = if s.closed { n } else { n - 1 };
            (0..segs).any(|i| dist_to_segment(p, s.pts[i], s.pts[(i + 1) % n]) <= reach)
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
    let reach = r + s.width / 2.0;
    // the line in short steps, so a cut falls where the eraser is
    let step = (r / 2.0).max(0.5);
    let mut pts = s.pts.clone();
    if s.closed && pts.len() > 2 {
        pts.push(pts[0]);
    }
    let mut dense = vec![];
    for w in pts.windows(2) {
        let n = ((w[0].distance(w[1]) / step).ceil() as usize).max(1);
        for k in 0..n {
            dense.push(w[0] + (w[1] - w[0]) * (k as f32 / n as f32));
        }
    }
    if let Some(l) = pts.last() {
        dense.push(*l);
    }
    let kind = match s.kind {
        Kind::Line | Kind::Arrow | Kind::Rect | Kind::Ellipse => Kind::Pen,
        k => k,
    };
    let mut pieces = vec![];
    let mut cur: Vec<Pos2> = vec![];
    for q in dense {
        if q.distance(p) <= reach {
            if cur.len() >= 2 {
                pieces.push(std::mem::take(&mut cur));
            }
            cur.clear();
        } else {
            cur.push(q);
        }
    }
    if cur.len() >= 2 {
        pieces.push(cur);
    }
    Some(pieces.into_iter().map(|pts| Stroke::new(kind, s.colour, s.width, simplify(&pts, 0.2), false, s.anchor)).collect())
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
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (mut best, mut at) = (0.0, 0);
        for i in a + 1..b {
            let d = dist_to_segment(pts[i], pts[a], pts[b]);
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
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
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

/// Triangles filling the polygon `poly` (ear clipping; any simple polygon, either way round): indices into it.
pub fn triangulate(poly: &[Pos2]) -> Vec<u32> {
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
        bb = bb.union(s.bbox().translate(vec2(0.0, *top)).expand(s.width));
    }
    for (l, top) in labels {
        let at = l.at + vec2(0.0, *top);
        bb = bb.union(Rect::from_min_size(at, vec2(l.size * 0.6 * l.text.chars().count() as f32, l.size * 1.3)));
    }
    if !bb.is_positive() {
        return None;
    }
    let bb = bb.expand(4.0);
    let f = |v: f32| format!("{:.2}", v).trim_end_matches('0').trim_end_matches('.').to_string();
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n",
        w = f(bb.width()),
        h = f(bb.height())
    );
    let at = |p: Pos2, top: f32| (p.x - bb.min.x, p.y + top - bb.min.y);
    for (s, top) in strokes {
        let (col, op) = svg_colour(s.colour, text, s.kind.alpha());
        let mut d = String::new();
        for (k, p) in s.pts.iter().enumerate() {
            let (x, y) = at(*p, *top);
            d.push_str(&format!("{}{} {} ", if k == 0 { "M" } else { "L" }, f(x), f(y)));
        }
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
            f(s.width)
        ));
        if s.kind == Kind::Arrow && s.pts.len() >= 2 {
            let (a, b) = (s.pts[s.pts.len() - 2], s.pts[s.pts.len() - 1]);
            let [l, r] = arrow_head(a, b, s.width);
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
            f(y + l.size),
            f(l.size),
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
            String::new(),
        ];
        for f in damaged {
            assert!(Sheet::from_json(&f, false).is_none(), "{f}");
        }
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
}
