//! Ink kept as pictures: drawn once, by the processor, into squares of the page (`TILE` pixels a side), which the graphics card
//! then only shows. For the pages whose ink cannot well be handed over as triangles in each frame (canvas.rs):
//!
//! - **A line that is see-through and shaped by a pen** (a pencil's) lies over itself in every turn and crossing. Here each of
//!   its pixels is as dark as the darkest of the line there (`darken`), whatever the line does; triangles could only say so by being
//!   cut up along each other, which takes seconds for a dense scribble.
//! - **A page with very much ink** would need more triangles in a frame than the graphics card takes in one piece.
//!
//! The pixels are those the card would draw from the same triangles (`rows`), so a page looks the same either way. The work goes on
//! from where it stopped when a frame's time is over (`Tiles::fill`), in the middle of a stroke too: no page holds the window up,
//! however much is on it. A stroke put on top is only added; a tile is begun again when what is under that has changed.
//!
//! It costs memory for what is in view and a row of tiles above and below, where there is ink: four bytes for a pixel here and four
//! in the card.

use crate::ink::Stroke;
use crate::nib::{self, Corner, Dot};
use eframe::egui::{
    self,
    epaint::{Mesh, Vertex},
    pos2, vec2, Color32, Pos2, Rect, Shape, Vec2,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A tile is this many pixels wide and high.
const TILE: usize = 256;
/// So long the tiles in view are worked on in a frame, and so long the rows beside them, for when the page is scrolled.
const FRAME: Duration = Duration::from_millis(16);
const AHEAD: Duration = Duration::from_millis(4);

/// A tile's place: its column and row.
type Place = (i32, i32);

/// The tiles that `r` lies on (pixels): the first and the last.
fn places(r: Rect) -> (Place, Place) {
    let at = |v: f32| (v / TILE as f32).floor() as i32;
    ((at(r.min.x), at(r.min.y)), (at(r.max.x), at(r.max.y)))
}

fn corner_of(at: Place) -> Vec2 {
    vec2(at.0 as f32, at.1 as f32) * TILE as f32
}

// ---------------------------------------------------------------- pixels

/// The pixels of a tile that a triangle covers, row by row: those whose middle is inside it, and of those on a side the ones left
/// of it or over it, so that of two triangles side by side one has each of them.
fn rows(t: [Pos2; 3], mut row: impl FnMut(usize, Range<usize>)) {
    let from = |v: f64| (v - 0.5).ceil().clamp(0.0, TILE as f64) as usize;
    let mut v = t.map(|p| (f64::from(p.x), f64::from(p.y)));
    v.sort_by(|a, b| (a.1, a.0).partial_cmp(&(b.1, b.0)).unwrap_or(std::cmp::Ordering::Equal));
    let [a, b, c] = v;
    // (a side is reckoned from its upper end, the same for the triangles on both its sides)
    let side = |p: (f64, f64), q: (f64, f64)| (p, (q.0 - p.0) / (q.1 - p.1));
    let (long, upper, lower) = (side(a, c), side(a, b), side(b, c));
    for y in from(a.1)..from(c.1) {
        let m = y as f64 + 0.5;
        let at = |(p, k): ((f64, f64), f64)| p.0 + k * (m - p.1);
        let (p, q) = (at(long), at(if m < b.1 { upper } else { lower }));
        let x = from(p.min(q))..from(p.max(q));
        if !x.is_empty() {
            row(y, x);
        }
    }
}

/// How a value goes over a triangle from corner to corner: what it is in the middle of the pixel `x`, `y`, and how much more in
/// the next one of the row.
fn plane(t: [Pos2; 3], v: [f32; 3]) -> (impl Fn(usize, usize) -> f32, f32) {
    let (p, q) = (t[1] - t[0], t[2] - t[0]);
    let area = p.x * q.y - p.y * q.x;
    let (dp, dq) = (v[1] - v[0], v[2] - v[0]);
    let slope = if area.abs() > 1e-6 { vec2(dp * q.y - dq * p.y, dq * p.x - dp * q.x) / area } else { Vec2::ZERO };
    let at = move |x: usize, y: usize| v[0] + slope.dot(pos2(x as f32 + 0.5, y as f32 + 0.5) - t[0]);
    (at, slope.x)
}

/// The least and the most of a triangle's three. (In the middle of a pixel a sliver would else be far beyond them.)
fn within(v: [f32; 3]) -> (f32, f32) {
    (v[0].min(v[1]).min(v[2]), v[0].max(v[1]).max(v[2]))
}

/// The triangle `t` of a line on the tile `mask`: each pixel as dark as it is, or as it already was. What was looked at.
fn darken(mask: &mut [u8], t: [Corner; 3], tile: Vec2) -> usize {
    let (at, dark) = (t.map(|c| c.at - tile), t.map(|c| c.dark.clamp(0.0, 1.0) * 255.0));
    let ((value, more), (least, most)) = (plane(at, dark), within(dark));
    let mut looked = 0;
    rows(at, |y, x| {
        looked += x.len();
        let first = value(x.start, y);
        for (k, m) in mask[y * TILE..][x].iter_mut().enumerate() {
            *m = (*m).max(((first + more * k as f32).clamp(least, most) + 0.5) as u8);
        }
    });
    looked
}

/// `src` drawn over `dst`.
fn over(dst: &mut Color32, src: [f32; 4]) {
    let through = 1.0 - src[3] / 255.0;
    let d = dst.to_array();
    let mix = |k: usize| (src[k] + f32::from(d[k]) * through + 0.5) as u8;
    *dst = Color32::from_rgba_premultiplied(mix(0), mix(1), mix(2), mix(3));
}

/// The triangle `t`, drawn over the tile `px`. What was looked at.
fn lay(px: &mut [Color32], t: [Vertex; 3], tile: Vec2, scale: f32) -> usize {
    let at = t.map(|v| v.pos * scale - tile);
    let colours = t.map(|v| v.color.to_array().map(f32::from));
    let mut looked = 0;
    if t[0].color == t[1].color && t[1].color == t[2].color {
        rows(at, |y, x| {
            looked += x.len();
            let row = &mut px[y * TILE..][x];
            if t[0].color.a() == 255 {
                row.fill(t[0].color);
            } else {
                row.iter_mut().for_each(|p| over(p, colours[0]));
            }
        });
        return looked;
    }
    let one = |k: usize| colours.map(|c| c[k]);
    let planes = [0, 1, 2, 3].map(|k| (plane(at, one(k)), within(one(k))));
    rows(at, |y, x| {
        looked += x.len();
        let first = [0, 1, 2, 3].map(|k| planes[k].0 .0(x.start, y));
        for (n, p) in px[y * TILE..][x].iter_mut().enumerate() {
            over(p, std::array::from_fn(|k| (first[k] + planes[k].0 .1 * n as f32).clamp(planes[k].1 .0, planes[k].1 .1)));
        }
    });
    looked
}

/// What each darkness of a line is in `colour`.
fn shades(colour: Color32) -> [Color32; 256] {
    let c = colour.to_array().map(|v| f32::from(v) / 255.0);
    std::array::from_fn(|k| {
        let [r, g, b, a] = c.map(|v| (v * k as f32 + 0.5) as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    })
}

/// A tile's picture where `to` puts its pixels.
fn shape(at: Place, picture: &egui::TextureHandle, to: &impl Fn(Pos2) -> Pos2) -> Shape {
    let min = corner_of(at).to_pos2();
    let r = Rect::from_min_max(to(min), to(min + Vec2::splat(TILE as f32)));
    Shape::image(picture.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE)
}

fn hand_over(ctx: &egui::Context, picture: &mut Option<egui::TextureHandle>, px: Vec<Color32>) {
    let image = egui::ColorImage::new([TILE, TILE], px);
    match picture {
        Some(p) => p.set(image, egui::TextureOptions::LINEAR),
        None => *picture = Some(ctx.load_texture("ink", image, egui::TextureOptions::LINEAR)),
    }
}

// ---------------------------------------------------------------- the strokes at rest

/// A stroke for the tiles, its block's top-left at `at` (pixels, as `bounds` is). `id` names the stroke and its place.
pub struct Item<'a> {
    stroke: &'a Stroke,
    id: u64,
    at: Vec2,
    pub bounds: Rect,
}

impl<'a> Item<'a> {
    /// (`scale`, `ppp`: as in `Look`.)
    pub fn new(stroke: &'a Stroke, at: Vec2, scale: f32, ppp: f32) -> Item<'a> {
        let id = joined(stroke.uid(), u64::from(at.x.to_bits()) << 32 | u64::from(at.y.to_bits()));
        let reach = if stroke.dotted() { stroke.reach() * scale } else { stroke.margin(scale / ppp) * ppp } + 2.0;
        let b = stroke.bbox();
        let bounds = Rect::from_min_max((b.min.to_vec2() * scale + at).to_pos2(), (b.max.to_vec2() * scale + at).to_pos2()).expand(reach);
        Item { stroke, id, at, bounds }
    }
}

/// How the strokes are drawn: pixels to a page's point, to a screen's point, and the text colour. `mesh`: an even stroke's
/// triangles, in the screen's points (of a `long` one: those of what is not its line).
pub struct Look<'a> {
    pub scale: f32,
    pub ppp: f32,
    pub text: Color32,
    pub mesh: &'a mut dyn FnMut(&Stroke) -> Arc<Mesh>,
}

#[derive(Default)]
struct Tile {
    /// What is drawn so far (nothing yet: empty), of how many strokes, and which (their ids put together).
    px: Vec<Color32>,
    done: usize,
    sum: u64,
    doing: Option<Doing>,
    /// `px` as it was when it was last whole, unless there was no ink; and whether it ever was.
    picture: Option<egui::TextureHandle>,
    known: bool,
    /// `px` is not what `picture` shows.
    fresh: bool,
}

/// A stroke in the middle of being drawn.
struct Doing {
    id: u64,
    /// Some of it is on the tile already.
    on_tile: bool,
    /// What of it is triangles is done, or there is nothing like that.
    laid: bool,
    /// Where it goes on: the stroke's part, and the step in it (in what is triangles: the triangle).
    part: usize,
    step: usize,
    /// How dark the line is at each pixel (empty: there is none beside the triangles).
    mask: Vec<u8>,
    /// So many of the mask's pixels were looked at since it was seen to have some that the line can still make darker.
    looked: usize,
}

/// A frame's time for the work, looked at now and then (a clock costs more than a small triangle).
struct Clock {
    end: Instant,
    since: usize,
    over: bool,
}

impl Clock {
    /// Whether the time is over, after `looked` pixels more.
    fn over(&mut self, looked: usize) -> bool {
        self.since += looked + 40;
        if self.since > 100_000 {
            (self.since, self.over) = (0, Instant::now() >= self.end);
        }
        self.over
    }
}

fn joined(sum: u64, id: u64) -> u64 {
    (sum.rotate_left(5) ^ id).wrapping_mul(0x517c_c1b7_2722_0a95)
}

impl Tile {
    /// Goes on until the strokes `of` are drawn (true) or the time is over.
    fn work(&mut self, place: Place, items: &[Item], of: &[u32], look: &mut Look, clock: &mut Clock) -> bool {
        let id = |k: &u32| items[*k as usize].id;
        let same = of.get(..self.done).is_some_and(|of| of.iter().fold(0, |sum, k| joined(sum, id(k))) == self.sum);
        let other = self.doing.as_ref().is_some_and(|d| Some(d.id) != of.get(self.done).map(id));
        if !same || other && self.doing.as_ref().is_some_and(|d| d.on_tile) {
            *self = Tile { picture: self.picture.take(), known: self.known, fresh: true, ..Tile::default() };
        } else if other {
            self.doing = None;
        }
        while let Some(&k) = of.get(self.done) {
            if clock.over {
                return false;
            }
            if self.px.is_empty() {
                self.px = vec![Color32::TRANSPARENT; TILE * TILE];
            }
            let item = &items[k as usize];
            if !self.draw(item, corner_of(place), look, clock) {
                return false;
            }
            (self.doing, self.fresh) = (None, true);
            (self.done, self.sum) = (self.done + 1, joined(self.sum, item.id));
        }
        true
    }

    fn draw(&mut self, item: &Item, tile: Vec2, look: &mut Look, clock: &mut Clock) -> bool {
        let (parts, triangles) = (item.stroke.parts() > 0, item.stroke.triangles());
        let mask = if parts { TILE * TILE } else { 0 };
        let doing = self.doing.get_or_insert_with(|| Doing {
            id: item.id,
            on_tile: triangles,
            laid: !triangles,
            part: 0,
            step: 0,
            mask: vec![0; mask],
            looked: 0,
        });
        if !doing.laid {
            if !doing.even(&mut self.px, item, tile, look, clock) {
                return false;
            }
            (doing.laid, doing.step) = (true, 0);
        }
        if !parts {
            return true;
        }
        if !doing.line(item, tile, look.scale, clock) {
            return false;
        }
        let shades = shades(item.stroke.ink(look.text));
        let r = item.bounds.translate(-tile).intersect(Rect::from_min_size(Pos2::ZERO, Vec2::splat(TILE as f32)));
        let x = r.min.x as usize..(r.max.x.ceil() as usize).max(r.min.x as usize);
        for y in r.min.y as usize..r.max.y.ceil() as usize {
            for (p, &m) in self.px[y * TILE..][x.clone()].iter_mut().zip(&doing.mask[y * TILE..][x.clone()]).filter(|(_, m)| **m > 0) {
                over(p, shades[m as usize].to_array().map(f32::from));
            }
        }
        true
    }
}

impl Doing {
    /// A line in its parts, onto the mask.
    fn line(&mut self, item: &Item, tile: Vec2, scale: f32, clock: &mut Clock) -> bool {
        let (off, here) = (tile - item.at, Rect::from_min_size(Pos2::ZERO, Vec2::splat(TILE as f32)));
        let (reach, darkest) = (item.stroke.reach() * scale + 1.0, (item.stroke.darkest().clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        while self.part < item.stroke.parts() {
            let (mut bounds, mut points) = (Rect::NOTHING, 0);
            for p in item.stroke.part(self.part) {
                (bounds, points) = (bounds.union(Rect::from_pos((p.to_vec2() * scale).to_pos2())), points + 1);
            }
            if bounds.expand(reach).translate(-off).intersects(here) {
                let corners = nib::corners(&item.stroke.part_dots(self.part, scale), 1.0);
                for r in self.step..(corners.len() / 4).max(1) - 1 {
                    let looked = add_step(&mut self.mask, &corners, r, off);
                    self.looked += looked;
                    // a broad line soon has all of the tile, however long it goes on
                    if self.looked > 2 * TILE * TILE {
                        self.looked = 0;
                        if self.mask.iter().all(|m| *m >= darkest) {
                            self.part = item.stroke.parts();
                            return true;
                        }
                    }
                    if clock.over(looked) {
                        self.step = r + 1;
                        return false;
                    }
                }
            }
            (self.part, self.step) = (self.part + 1, 0);
            if clock.over(points) {
                return false;
            }
        }
        true
    }

    /// An even stroke, onto the tile.
    fn even(&mut self, px: &mut [Color32], item: &Item, tile: Vec2, look: &mut Look, clock: &mut Clock) -> bool {
        let mesh = (look.mesh)(item.stroke);
        for t in mesh.indices[self.step * 3..].as_chunks::<3>().0 {
            self.step += 1;
            if clock.over(lay(px, [0, 1, 2].map(|k| mesh.vertices[t[k] as usize]), tile - item.at, look.ppp)) {
                return self.step * 3 == mesh.indices.len();
            }
        }
        true
    }
}

/// The strip's step from its cut `r`, onto the mask. What was looked at.
fn add_step(mask: &mut [u8], corners: &[Corner], r: usize, tile: Vec2) -> usize {
    nib::step(r).into_iter().map(|t| darken(mask, t.map(|k| corners[k as usize]), tile)).sum()
}

/// The strokes at rest of a page, as pictures.
#[derive(Default)]
pub struct Tiles {
    /// The look they were made in.
    look: Option<(u32, u32, Color32)>,
    tiles: HashMap<Place, Tile>,
    /// What was asked for when all was done: nothing to do while it is the same.
    rests: Option<(Place, Place, u64)>,
}

impl Tiles {
    /// The part of the page whose strokes `fill` wants to know, when `seen` is in view (pixels).
    pub fn area(seen: Rect) -> Rect {
        let ((x0, y0), (x1, y1)) = places(seen);
        Rect::from_min_max(corner_of((x0, y0 - 1)).to_pos2(), corner_of((x1 + 1, y1 + 2)).to_pos2())
    }

    /// Works on the tiles for `seen` as long as a frame has time, `items` being all strokes in `area(seen)`, the lowest first. What
    /// of that is not done yet (none: all of it is there).
    pub fn fill(&mut self, ctx: &egui::Context, seen: Rect, items: &[Item], mut look: Look) -> Option<Rect> {
        let (from, to) = places(seen);
        let made_in = Some((look.scale.to_bits(), look.ppp.to_bits(), look.text));
        if self.look != made_in {
            *self = Tiles { look: made_in, ..Tiles::default() };
        }
        let asked = (from, to, items.iter().fold(items.len() as u64, |sum, i| joined(sum, i.id)));
        if self.rests == Some(asked) {
            return None;
        }
        let (columns, all) = ((to.0 - from.0 + 1) as usize, from.1 - 1..to.1 + 2);
        self.tiles.retain(|(x, y), _| (from.0..=to.0).contains(x) && all.contains(y));
        let mut of: Vec<Vec<u32>> = vec![vec![]; columns * all.len()];
        for (k, i) in items.iter().enumerate() {
            let (a, b) = places(i.bounds);
            for y in a.1.max(all.start)..=b.1.min(all.end - 1) {
                for x in a.0.max(from.0)..=b.0.min(to.0) {
                    of[(y - all.start) as usize * columns + (x - from.0) as usize].push(k as u32);
                }
            }
        }
        let mut each = |y: i32, clock: &mut Clock| {
            (from.0..=to.0).fold(true, |whole, x| {
                let of = &of[(y - all.start) as usize * columns + (x - from.0) as usize];
                self.tiles.entry((x, y)).or_default().work((x, y), items, of, &mut look, clock) && whole
            })
        };
        let mut clock = Clock { end: Instant::now() + FRAME, since: 0, over: false };
        let mut whole = true;
        for y in from.1..=to.1 {
            whole &= each(y, &mut clock);
        }
        clock = Clock { end: Instant::now() + AHEAD, ..clock };
        let ahead = whole && each(from.1 - 1, &mut clock) && each(to.1 + 1, &mut clock);
        self.rests = ahead.then_some(asked);
        let mut left = Rect::NOTHING;
        for (at, t) in &mut self.tiles {
            let ready = t.done == of[(at.1 - all.start) as usize * columns + (at.0 - from.0) as usize].len();
            if ready && (t.fresh || !t.known) {
                if t.px.is_empty() {
                    t.picture = None;
                } else {
                    hand_over(ctx, &mut t.picture, t.px.clone());
                }
                (t.known, t.fresh) = (true, false);
            } else if !ready && (from.1..=to.1).contains(&at.1) {
                left = left.union(Rect::from_min_size(corner_of(*at).to_pos2(), Vec2::splat(TILE as f32)));
            }
        }
        if !ahead {
            ctx.request_repaint();
        }
        (!whole).then_some(left)
    }

    /// The pictures there are, but for those in `but`, each pixel (of the page's) where `to` puts it.
    pub fn shapes(&self, but: Option<Rect>, to: impl Fn(Pos2) -> Pos2) -> Vec<Shape> {
        let there = |at: Place| but.is_none_or(|but| !but.contains((corner_of(at) + Vec2::splat(TILE as f32 / 2.0)).to_pos2()));
        self.tiles.iter().filter(|(at, _)| there(**at)).filter_map(|(at, t)| Some(shape(*at, t.picture.as_ref()?, &to))).collect()
    }
}

// ---------------------------------------------------------------- the line being drawn

/// A see-through line while the pen draws it: what is behind its last steps stays as it is, so a long line costs no more in a frame
/// than a short one.
#[derive(Default)]
pub struct Growing {
    colour: Color32,
    corners: Vec<Corner>,
    /// So many of its steps are on the masks for good.
    firm: usize,
    tiles: HashMap<Place, Grown>,
}

#[derive(Default)]
struct Grown {
    mask: Vec<u8>,
    picture: Option<egui::TextureHandle>,
    /// The mask is not what the picture shows: it is newer, or the picture has the line's end too.
    stale: bool,
}

/// The steps that the next points may still change: those of the last stretch and the one before (nib.rs).
const LOOSE: usize = 500;

impl Growing {
    /// The line as it is now, `line` being in the page's pixels, shown where `to` puts them.
    pub fn show(&mut self, painter: &egui::Painter, line: &[Dot], colour: Color32, to: impl Fn(Pos2) -> Pos2) {
        let corners = nib::corners(line, 1.0);
        let same = self.corners.iter().zip(&corners).take_while(|(a, b)| a == b).count() / 4;
        if same < self.firm + 1 || colour != self.colour {
            *self = Growing { colour, ..Growing::default() };
        }
        let steps = (corners.len() / 4).max(1) - 1;
        let firm = same.saturating_sub(1).min(steps.saturating_sub(LOOSE)).max(self.firm);
        let mut fresh: HashMap<Place, Vec<u8>> = HashMap::new();
        for r in self.firm..steps {
            let (from, till) = places(Rect::from_points(&std::array::from_fn::<Pos2, 8, _>(|k| corners[r * 4 + k].at)));
            for at in (from.0..=till.0).flat_map(|x| (from.1..=till.1).map(move |y| (x, y))) {
                let t = self.tiles.entry(at).or_default();
                if t.mask.is_empty() {
                    t.mask = vec![0; TILE * TILE];
                }
                let mask = if r < firm { &mut t.mask } else { fresh.entry(at).or_insert_with(|| t.mask.clone()) };
                add_step(mask, &corners, r, corner_of(at));
                t.stale |= r < firm;
            }
        }
        let shades = shades(colour);
        for (at, t) in &mut self.tiles {
            let end = fresh.get(at);
            if end.is_some() || t.stale {
                hand_over(painter.ctx(), &mut t.picture, end.unwrap_or(&t.mask).iter().map(|&m| shades[m as usize]).collect());
                t.stale = end.is_some();
            }
            if let Some(p) = &t.picture {
                painter.add(shape(*at, p, &to));
            }
        }
        (self.firm, self.corners) = (firm, corners);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ink::{Colour, Kind};
    use crate::nib::tests::{drawn, even};
    use crate::nib::{dots, refine, Nib};

    const SIDE: usize = TILE;

    /// `line` on the first tile: how dark it is at each pixel.
    fn mask(line: &[Dot]) -> Vec<u8> {
        let (mut mask, corners) = (vec![0; SIDE * SIDE], nib::corners(line, 1.0));
        for r in 1..corners.len() / 4 {
            add_step(&mut mask, &corners, r - 1, Vec2::ZERO);
        }
        mask
    }

    fn at(mask: &[u8]) -> impl Fn(f32, f32) -> f32 + '_ {
        |x, y| f32::from(mask[y as usize * SIDE + x as usize]) / 255.0
    }

    /// Numbers that look like chance, the same in every run.
    fn chance() -> impl FnMut(f32, f32) -> f32 {
        let mut seed = 7u32;
        move |least, most| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            least + (most - least) * ((seed >> 16) & 0x7fff) as f32 / 32767.0
        }
    }

    fn pencil(n: usize, at: impl Fn(usize) -> Pos2, tilt: Vec2) -> Stroke {
        let nibs = (0..n).map(|i| Nib::of(Kind::Pencil, 0.5 + 0.3 * (i as f32 * 0.05).sin(), tilt).unwrap()).collect();
        Stroke::new(Kind::Pencil, Colour::Text, 2.0, (0..n).map(at).collect(), false, None).with_nibs(nibs)
    }

    /// The strokes put on tiles for a view of `seen`, with as many calls as it takes; how many it took.
    fn fill(t: &mut Tiles, seen: Rect, strokes: &[Stroke]) -> usize {
        let ctx = egui::Context::default();
        let items: Vec<Item> = strokes.iter().map(|s| Item::new(s, Vec2::ZERO, 1.0, 1.0)).collect();
        for n in 1.. {
            let mut mesh = |_: &Stroke| -> Arc<Mesh> { panic!("no even stroke here") };
            if t.fill(&ctx, seen, &items, Look { scale: 1.0, ppp: 1.0, text: Color32::BLACK, mesh: &mut mesh }).is_none() {
                return n;
            }
        }
        unreachable!()
    }

    fn view(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(w, h))
    }

    #[test]
    fn a_pencil_is_no_darker_where_it_crosses_itself() {
        // a loop, hatching that turns back on itself, and a light part over a dark one
        let mut line: Vec<Dot> = (0..=60)
            .map(|i| {
                let t = i as f32 / 60.0 * std::f32::consts::TAU;
                Dot { at: pos2(100.0 + 70.0 * t.sin(), 60.0 + 40.0 * (2.0 * t).sin()), half: 4.0, dark: 0.5, soft: 0.0 }
            })
            .collect();
        line.extend((0..12).map(|i| Dot {
            at: pos2(if i % 2 == 0 { 40.0 } else { 160.0 }, 120.0 + i as f32 * 4.0),
            half: 4.0,
            dark: 0.5,
            soft: 0.0,
        }));
        let m = mask(&line);
        assert_eq!(m.iter().max(), Some(&128), "the line is half as dark as it can be");
        for d in line.windows(2).flat_map(|w| (0..10).map(|k| w[0].at + (w[1].at - w[0].at) * (k as f32 / 10.0))) {
            assert!(at(&m)(d.x, d.y) > 0.46, "lighter at {d:?}: {}", at(&m)(d.x, d.y));
        }
        // dark over light and light over dark: the darker shows
        for (first, second) in [(0.3, 0.8), (0.8, 0.3)] {
            let mut cross = even(&[(20.0, 50.0), (80.0, 50.0), (80.0, 20.0), (50.0, 20.0)], 5.0, first);
            cross.extend(even(&[(50.0, 21.0), (50.0, 80.0)], 5.0, second));
            assert!((at(&mask(&cross))(50.0, 50.0) - 0.8).abs() < 0.03, "{first} then {second}");
        }
    }

    /// Scribbles of every kind, looked at pixel by pixel: each is as dark as the darkest of the line's triangles over it, as a
    /// graphics card draws them one by one.
    #[test]
    fn a_pencils_scribble_covers_each_pixel_once() {
        let mut any = chance();
        let (mut inked, mut wrong) = (0, vec![]);
        for round in 0..16 {
            let broad = round % 4 == 3;
            let (mut at, mut way) = (pos2(any(30.0, 130.0), any(30.0, 130.0)), any(0.0, 6.0));
            let line: Vec<Dot> = (0..60)
                .map(|_| {
                    way += any(-1.2, 1.4);
                    at += vec2(way.cos(), way.sin()) * any(1.0, 14.0);
                    // (kept to the quarter point, as a stroke's points are)
                    at = pos2((at.x.clamp(20.0, 140.0) * 4.0).round() / 4.0, (at.y.clamp(20.0, 140.0) * 4.0).round() / 4.0);
                    let (half, soft) = if broad { (any(5.0, 8.0), 1.0) } else { (any(0.4, 3.0), 0.0) };
                    Dot { at, half, dark: any(0.2, 0.8), soft }
                })
                .collect();
            let is = mask(&line);
            let corners = nib::corners(&line, 1.0);
            let mut want = vec![0.0f32; SIDE * SIDE];
            for t in (1..corners.len() / 4).flat_map(|r| nib::step(r - 1)) {
                let one = t.map(|k| corners[k as usize]).map(|c| Vertex {
                    pos: c.at,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::WHITE.gamma_multiply(c.dark),
                });
                let card = drawn(&Mesh { indices: vec![0, 1, 2], vertices: one.to_vec(), ..Mesh::default() }, SIDE, SIDE);
                rows(one.map(|v| v.pos), |y, x| x.for_each(|x| want[y * SIDE + x] = want[y * SIDE + x].max(card(x as f32, y as f32))));
            }
            for (k, (is, want)) in is.iter().zip(want).enumerate() {
                inked += usize::from(want > 0.0);
                if (f32::from(*is) / 255.0 - want).abs() > 0.02 {
                    wrong.push(format!("scribble {round}, at {}, {}: {is}, not {want}", k % SIDE, k / SIDE));
                }
            }
        }
        // (a corner is a 256th of a pixel off in the card, so a pixel right on a side can be another triangle's)
        assert!(wrong.len() * 500 < inked, "{} of {inked} pixels:\n{}", wrong.len(), wrong.join("\n"));
    }

    /// An even stroke's triangles look on a tile as the graphics card draws them.
    #[test]
    fn an_even_stroke_looks_the_same_as_a_picture() {
        let line = even(&[(20.0, 20.0), (120.0, 28.0), (22.0, 40.0), (120.0, 52.5), (124.0, 100.0)], 2.3, 1.0);
        for colour in [Color32::WHITE, Color32::from_white_alpha(90)] {
            let mesh = nib::strip(&line, colour, 1.0);
            let mut px = vec![Color32::TRANSPARENT; SIDE * SIDE];
            for t in mesh.indices.chunks(3) {
                lay(&mut px, [0, 1, 2].map(|k| mesh.vertices[t[k] as usize]), Vec2::ZERO, 1.0);
            }
            let card = drawn(&mesh, SIDE, SIDE);
            let off = |k: &usize| (f32::from(px[*k].a()) / 255.0 - card((k % SIDE) as f32, (k / SIDE) as f32)).abs() > 0.02;
            let (inked, wrong) = (px.iter().filter(|p| p.a() > 0).count(), (0..SIDE * SIDE).filter(off).count());
            assert!(inked > 1500 && wrong * 200 < inked, "{wrong} of {inked} pixels are others");
        }
    }

    /// Stopped again and again in the middle of strokes, the work ends in the same picture; a stroke put on top is only added; and
    /// one taken away is gone.
    #[test]
    fn the_work_goes_on_where_it_stopped() {
        let strokes: Vec<Stroke> = (0..6)
            .map(|k| {
                pencil(1500, |i| pos2(40.0 + k as f32 * 30.0 + i as f32 * 0.08, 100.0 + 60.0 * (i as f32 * 0.7).sin()), vec2(50.0, 0.0))
            })
            .collect();
        let items: Vec<Item> = strokes.iter().map(|s| Item::new(s, Vec2::ZERO, 1.0, 1.0)).collect();
        let mut mesh = |_: &Stroke| -> Arc<Mesh> { panic!("no even stroke here") };
        let mut look = Look { scale: 1.0, ppp: 1.0, text: Color32::BLACK, mesh: &mut mesh };
        let long = || Clock { end: Instant::now() + Duration::from_secs(600), since: 0, over: false };
        let mut whole = Tile::default();
        assert!(whole.work((0, 0), &items, &[0, 1, 2, 3, 4, 5], &mut look, &mut long()));
        let (mut t, mut calls) = (Tile::default(), 1);
        // (its time is over whenever the clock is looked at)
        while !t.work((0, 0), &items, &[0, 1, 2, 3, 4], &mut look, &mut Clock { end: Instant::now(), since: 0, over: false }) {
            calls += 1;
        }
        assert!(calls > 5, "{calls} calls");
        let (four, before) = (t.done, t.px.clone());
        assert!(t.work((0, 0), &items, &[0, 1, 2, 3, 4, 5], &mut look, &mut long()) && t.px == whole.px && four == 5);
        assert!(t.work((0, 0), &items, &[0, 1, 2, 3, 4], &mut look, &mut long()) && t.px == before, "the last one is gone again");
        // another one in the place of one half drawn
        t.work((0, 0), &items, &[0, 1, 2, 3, 4, 5], &mut look, &mut Clock { end: Instant::now(), since: 0, over: false });
        assert!(t.work((0, 0), &items, &[0, 1, 2, 3, 4], &mut look, &mut long()) && t.px == before);
        // and what of a long line is not on the tile takes its time too
        let far = pencil(100_000, |i| pos2(10.0 + i as f32, 10.0), Vec2::ZERO);
        let mut now = Clock { end: Instant::now(), since: 0, over: false };
        assert!(!Tile::default().work((0, 0), &[Item::new(&far, Vec2::ZERO, 1.0, 1.0)], &[0], &mut look, &mut now));
    }

    /// A stroke meant to do harm, hundreds of thousands of broad lines criss-cross, takes no frame longer than any other.
    #[test]
    fn no_stroke_holds_a_frame_up() {
        let mut any = chance();
        let pts: Vec<Pos2> = (0..400_000).map(|_| pos2(any(0.0, 900.0), any(0.0, 700.0))).collect();
        let nibs = (0..400_000).map(|_| Nib { wide: 10.0, dark: any(0.1, 1.0) }).collect();
        let bad = [Stroke::new(Kind::Pencil, Colour::Text, 3.0, pts, false, None).with_nibs(nibs)];
        let items = [Item::new(&bad[0], Vec2::ZERO, 1.0, 1.0)];
        let (ctx, mut t) = (egui::Context::default(), Tiles::default());
        // (the time this thread worked: a busy computer makes it wait as well)
        let worked = || {
            let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            // SAFETY: a clock every thread has, and ours to write to.
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
            Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
        };
        for _ in 0..20 {
            let mut mesh = |_: &Stroke| -> Arc<Mesh> { panic!("no even stroke here") };
            let start = worked();
            assert!(t
                .fill(&ctx, view(900.0, 700.0), &items, Look { scale: 1.0, ppp: 1.0, text: Color32::BLACK, mesh: &mut mesh })
                .is_some());
            let took = worked() - start;
            assert!(took < Duration::from_millis(100), "{took:?} in one frame");
        }
    }

    /// Only what is in view is kept, and a row more above and below.
    #[test]
    fn the_pictures_are_those_in_view() {
        let long = [pencil(4000, |i| pos2(100.0 + 50.0 * (i as f32 * 0.1).sin(), i as f32 * 2.0), Vec2::ZERO)];
        let mut t = Tiles::default();
        for y in [0.0, 3000.0, 6000.0] {
            fill(&mut t, view(800.0, 500.0).translate(vec2(0.0, y)), &long);
            // (its ink is in one column)
            let pictures = t.shapes(None, |p| p).len();
            assert!((3..=5).contains(&pictures) && t.tiles.len() <= 4 * 5, "{pictures} pictures");
        }
    }

    /// While a line is drawn only its end is done again, and it looks as if all of it had been.
    #[test]
    fn a_growing_line_does_only_its_end_again() {
        let n = 3000;
        let way = |i: usize| {
            let t = i as f32 * 0.13;
            pos2(100.0 + i as f32 * 0.03 + 40.0 * t.sin(), 80.0 + 30.0 * (t * 0.9).cos())
        };
        let pts: Vec<Pos2> = (0..n).map(way).collect();
        let nibs: Vec<Nib> = (0..n).map(|i| Nib::of(Kind::Pencil, 0.5 + 0.3 * (i as f32 * 0.05).sin(), vec2(58.0, 0.0)).unwrap()).collect();
        let painter = egui::Painter::new(egui::Context::default(), egui::LayerId::background(), Rect::EVERYTHING);
        let colour = Color32::from_black_alpha(200);
        let (mut line, mut firm, mut marked) = (Growing::default(), 0, false);
        for k in (1..n).step_by(37) {
            let (p, w) = refine(&pts[..k], &nibs[..k], 1.0);
            let d = dots(Kind::Pencil, 2.0, p.into_iter(), &w);
            line.show(&painter, &d, colour, |p| p);
            assert!(line.firm >= firm, "at {k} points it began anew");
            firm = line.firm;
            assert!(line.corners.len() / 4 < firm + LOOSE + 200, "{firm} steps of {} are done", line.corners.len() / 4);
            // what is there for good is the same as the line's beginning made at once
            let mut whole = vec![0; SIDE * SIDE];
            for r in 0..firm {
                add_step(&mut whole, &line.corners, r, Vec2::ZERO);
            }
            let Some(t) = line.tiles.get_mut(&(0, 0)) else { continue };
            assert!(t.mask[1..] == whole[1..], "at {k} points it is another line");
            // (a mark where no line is: it stays as long as nothing is begun anew)
            assert!(t.mask[0] == 7 || !marked, "at {k} points all of it was done again");
            if firm > 0 {
                (t.mask[0], marked) = (7, true);
            }
        }
        assert!(firm > 1000 && marked);
    }
}
