//! A line whose width changes as it goes: what the pen's pressure and tilt make of a tool's line (`Nib`, kept for each point of
//! a stroke, ink.rs), and the shape of such a line.
//!
//! The shape is one strip from end to end: cuts across the line at each point, turning round the point in a sharp turn and
//! round the ends, so there is nothing to put together at the points: no beads, no gaps. A line that hides what is under it is
//! drawn as that strip. A pencil's is see-through and lies over itself wherever it crosses or turns: its picture is made with
//! each place as dark as the darkest of the strip there (tiles.rs).

use crate::ink::Kind;
use eframe::egui::{
    epaint::{Mesh, Vertex, WHITE_UV},
    vec2, Color32, Pos2, Vec2,
};

/// What the pen makes of its tool's line at one point: its width there (1: the stroke's own) and how dark it is (1: as dark as
/// the tool gets).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nib {
    pub wide: f32,
    pub dark: f32,
}

/// The pen leans this far (degrees from upright) before a pencil draws with the side of its lead, and this far when it draws
/// with all of it. A hand that writes leans it 30 to 45.
const LEANS: f32 = 46.0;
const LIES: f32 = 62.0;

impl Nib {
    /// Pressed with `press` (0 to 1) and leaning by `tilt` (degrees along x and y); None for a tool whose line stays even.
    pub fn of(kind: Kind, press: f32, tilt: Vec2) -> Option<Nib> {
        // a light hand already changes the line a good deal, a firm one less
        let p = press.clamp(0.0, 1.0).powf(0.7);
        Some(match kind {
            Kind::Pen => Nib { wide: 0.25 + 1.35 * p, dark: 1.0 },
            Kind::Marker => Nib { wide: 0.85 + 0.25 * p, dark: 1.0 },
            Kind::Pencil => {
                let t = |deg: f32| deg.clamp(-85.0, 85.0).to_radians().tan();
                let lean = t(tilt.x).hypot(t(tilt.y)).atan().to_degrees();
                let k = ((lean - LEANS) / (LIES - LEANS)).clamp(0.0, 1.0);
                let side = k * k * (3.0 - 2.0 * k);
                Nib { wide: (0.75 + 0.4 * p) * (1.0 + 6.0 * side), dark: (0.25 + 0.75 * p) * (1.0 - 0.5 * side) }
            }
            _ => return None,
        })
    }

    fn mix(self, o: Nib, t: f32) -> Nib {
        Nib { wide: self.wide + (o.wide - self.wide) * t, dark: self.dark + (o.dark - self.dark) * t }
    }
}

/// The nib between points `a` and `b` of a stroke, `t` of the way (`nibs` empty: an even line's).
pub fn between(nibs: &[Nib], a: usize, b: usize, t: f32) -> Nib {
    match (nibs.get(a), nibs.get(b)) {
        (Some(a), Some(b)) => a.mix(*b, t),
        _ => Nib { wide: 1.0, dark: 1.0 },
    }
}

// ---------------------------------------------------------------- the points as drawn

/// The pen's points made the line that is kept: the hand's and the glass's trembling smoothed a little (the width more than
/// the way, its two ends as the pen gave them), the long steps of a quick stroke rounded, and the points left out that the
/// line does without. `s`: screen points to a page's point.
pub fn refine(pts: &[Pos2], nibs: &[Nib], s: f32) -> (Vec<Pos2>, Vec<Nib>) {
    let s = s.max(0.1);
    let pts = crate::ink::smooth(pts);
    let mut nibs = nibs.to_vec();
    for _ in 0..3 {
        nibs = smooth_nibs(&nibs);
    }
    let (pts, nibs, knots) = rounded(&pts, &nibs, 3.0 / s);
    // by stretches, so that a stroke's beginning stays as it is while it goes on (tiles.rs)
    let (mut out, mut out_n) = (vec![], vec![]);
    for w in knots.windows(2) {
        let (p, n) = thinned(&pts[w[0]..=w[1]], &nibs[w[0]..=w[1]], (0.12 / s).max(0.06));
        out.truncate(out.len().saturating_sub(1));
        out_n.truncate(out.len());
        out.extend(p);
        out_n.extend(n);
    }
    if knots.len() < 2 {
        return (pts, nibs);
    }
    (out, out_n)
}

/// A stretch of a stroke that is thinned by itself, in the pen's points.
const STRETCH: usize = 32;

fn smooth_nibs(n: &[Nib]) -> Vec<Nib> {
    let mut out = n.to_vec();
    for (o, w) in out.iter_mut().skip(1).zip(n.windows(3)) {
        *o = w[0].mix(w[2], 0.5).mix(w[1], 0.5);
    }
    out
}

/// Points put between those further apart than `step`, on a curve through them all (Catmull-Rom, centripetal: it makes no
/// loops where the points are uneven). With them, where each stretch begins and the last one ends.
fn rounded(pts: &[Pos2], nibs: &[Nib], step: f32) -> (Vec<Pos2>, Vec<Nib>, Vec<usize>) {
    let (mut out, mut out_n, mut knots) = (Vec::with_capacity(pts.len()), Vec::with_capacity(pts.len()), vec![]);
    for i in 0..pts.len() {
        if i % STRETCH == 0 || i + 1 == pts.len() {
            knots.push(out.len());
        }
        out.push(pts[i]);
        out_n.push(nibs[i]);
        let Some(&b) = pts.get(i + 1) else { break };
        let a = pts[i];
        let n = ((a.distance(b) / step).ceil() as usize).min(16);
        if n < 2 {
            continue;
        }
        let gap = |p: Pos2, q: Pos2| p.distance(q).sqrt().max(1e-3);
        let g = gap(a, b);
        let way = |p: Pos2, m: Pos2, q: Pos2, g0: f32, g1: f32| ((m - p) / g0 - (q - p) / (g0 + g1) + (q - m) / g1) * g;
        let from = (i > 0).then(|| way(pts[i - 1], a, b, gap(pts[i - 1], a), g));
        let to = pts.get(i + 2).map(|&c| way(a, b, c, g, gap(b, c)));
        // (an end goes on bending as its other side does)
        let end = |other: Option<Vec2>| (b - a) * 1.5 - other.unwrap_or(b - a) * 0.5;
        let (from, to) = (from.unwrap_or_else(|| end(to)), to.unwrap_or_else(|| end(from)));
        for k in 1..n {
            let t = k as f32 / n as f32;
            let (t2, t3) = (t * t, t * t * t);
            let p = a.to_vec2() * (2.0 * t3 - 3.0 * t2 + 1.0)
                + from * (t3 - 2.0 * t2 + t)
                + b.to_vec2() * (3.0 * t2 - 2.0 * t3)
                + to * (t3 - t2);
            out.push(p.to_pos2());
            out_n.push(nibs[i].mix(nibs[i + 1], t));
        }
    }
    (out, out_n, knots)
}

/// `ink::simplify` for a line whose width changes: a point stays when without it the line would lie, or its edge or darkness
/// would be, further off than `tol`.
pub fn thinned(pts: &[Pos2], nibs: &[Nib], tol: f32) -> (Vec<Pos2>, Vec<Nib>) {
    let keep = crate::ink::kept(pts, tol, |i, a, b, t| {
        let (n, m) = (nibs[i], nibs[a].mix(nibs[b], t));
        // (a twentieth of the width or of the darkness shows about as much as the line lying off by `tol`)
        ((n.wide - m.wide).abs() / m.wide.max(1.0)).max((n.dark - m.dark).abs()) / 0.05 * tol
    });
    (0..pts.len()).filter(|&i| keep[i]).map(|i| (pts[i], nibs[i])).unzip()
}

// ---------------------------------------------------------------- the strip

/// A point of the line as it is drawn: where, half its width there, how dark, and how soft its edges.
#[derive(Clone, Copy, Debug)]
pub struct Dot {
    pub at: Pos2,
    pub half: f32,
    pub dark: f32,
    pub soft: f32,
}

/// The line through `pts` of a stroke of `kind`, `width` wide, as its `nibs` shape it (none: no dots, it is even).
pub fn dots(kind: Kind, width: f32, pts: impl Iterator<Item = Pos2>, nibs: &[Nib]) -> Vec<Dot> {
    // the broad side of a pencil's lead fades out towards its edges
    let soft = |wide: f32| if kind == Kind::Pencil { ((wide - 1.3) / 3.0).clamp(0.0, 1.0) } else { 0.0 };
    pts.zip(nibs).map(|(at, n)| Dot { at, half: width * n.wide / 2.0, dark: n.dark, soft: soft(n.wide) }).collect()
}

/// A cut across the line at a dot: the ways to its two edges (opposite each other, but round an end, where both bend towards
/// it).
struct Cut {
    dot: Dot,
    left: Vec2,
    right: Vec2,
}

/// A turn sharper than this (radians) goes round its point.
const SHARP: f32 = 0.35;

fn turned(v: Vec2, a: f32) -> Vec2 {
    let (s, c) = a.sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

/// The cuts along the line, `px` being the size of a pixel.
fn cuts(line: &[Dot], px: f32) -> Vec<Cut> {
    let mut dots: Vec<Dot> = Vec::with_capacity(line.len());
    for d in line {
        match dots.last_mut() {
            Some(l) if l.at.distance(d.at) < px * 0.05 => l.half = l.half.max(d.half),
            _ => dots.push(*d),
        }
    }
    let Some(&first) = dots.first() else { return vec![] };
    let last = dots[dots.len() - 1];
    let ways: Vec<Vec2> = dots.windows(2).map(|w| (w[1].at - w[0].at).normalized()).collect();
    let across = |w: Vec2| vec2(-w.y, w.x);
    // steps round a point so short that the edge looks round
    let step = |d: Dot| (2.0 * (1.0 - 0.15 * px / d.half.max(0.15 * px)).acos()).clamp(0.2, 0.8);
    let quarter = std::f32::consts::FRAC_PI_2;
    let mut out = Vec::with_capacity(dots.len() + 8);
    let (start, end) = (*ways.first().unwrap_or(&vec2(1.0, 0.0)), *ways.last().unwrap_or(&vec2(1.0, 0.0)));
    let n = (quarter / step(first)).ceil();
    for k in 0..n as usize {
        let a = quarter * (1.0 - k as f32 / n);
        out.push(Cut { dot: first, left: turned(across(start), a), right: turned(-across(start), -a) });
    }
    out.push(Cut { dot: first, left: across(start), right: -across(start) });
    for (i, w) in ways.windows(2).enumerate() {
        let dot = dots[i + 1];
        let turn = (w[0].x * w[1].y - w[0].y * w[1].x).atan2(w[0].dot(w[1]));
        let n = if turn.abs() <= SHARP { 0 } else { (turn.abs() / step(dot)).ceil() as usize };
        for k in 0..=n {
            let l = turned(across(w[0]), turn * if n == 0 { 0.5 } else { k as f32 / n as f32 });
            out.push(Cut { dot, left: l, right: -l });
        }
    }
    if dots.len() > 1 {
        out.push(Cut { dot: last, left: across(end), right: -across(end) });
    }
    let n = (quarter / step(last)).ceil();
    for k in 1..=n as usize {
        let a = quarter * k as f32 / n;
        out.push(Cut { dot: last, left: turned(across(end), -a), right: turned(-across(end), a) });
    }
    out
}

/// A corner of the strip, and how dark the line is there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub at: Pos2,
    pub dark: f32,
}

/// The strip's corners, four for each cut: the fading edge, the line, the line, the other edge. `px`: the size of a pixel (the
/// edges fade over one, as egui's do).
pub fn corners(line: &[Dot], px: f32) -> Vec<Corner> {
    let row = |c: &Cut| {
        let d = c.dot;
        let fade = px.max(d.soft * d.half);
        // thinner than its fading edges: fainter instead
        let (inner, outer, dark) = if d.half * 2.0 >= fade {
            (d.half - fade / 2.0, d.half + fade / 2.0, d.dark)
        } else {
            (0.0, fade, d.dark * d.half * 2.0 / fade)
        };
        [(c.left, outer, 0.0), (c.left, inner, dark), (c.right, inner, dark), (c.right, outer, 0.0)]
            .map(|(way, r, dark)| Corner { at: d.at + way * r, dark })
    };
    cuts(line, px).iter().flat_map(row).collect()
}

/// The strip's triangles from its cut `r` to the next, as corners of it.
pub fn step(r: usize) -> [[u32; 3]; 6] {
    let a = r as u32 * 4;
    let lane = |k: u32| [[a + k, a + k + 1, a + k + 5], [a + k, a + k + 5, a + k + 4]];
    let ([p, q], [r, s], [t, u]) = (lane(0), lane(1), lane(2));
    [p, q, r, s, t, u]
}

fn ink(colour: Color32, c: Corner) -> Vertex {
    Vertex { pos: c.at, uv: WHITE_UV, color: colour.gamma_multiply(c.dark.clamp(0.0, 1.0)) }
}

/// The strip in `colour`, `px` being the size of a pixel. A see-through line is darker where it lies over itself (not so in tiles.rs).
pub fn strip(line: &[Dot], colour: Color32, px: f32) -> Mesh {
    let corners = corners(line, px);
    let indices = (1..corners.len() / 4).flat_map(|r| step(r - 1)).flatten().collect();
    Mesh { vertices: corners.into_iter().map(|c| ink(colour, c)).collect(), indices, ..Mesh::default() }
}

/// The line in pieces that are each about as wide all along (with that width, 1: the tool's own), for a picture that has no
/// lines of a changing width (an SVG): a new one begins where it is a quarter wider or narrower, a thin one by a seventh of the
/// tool's width. Each ends where the next one begins.
pub fn runs(pts: &[Pos2], nibs: &[Nib]) -> Vec<(Vec<Pos2>, f32)> {
    // how many steps lie between two widths
    let steps = |a: f32, b: f32| (a - b).abs() / (0.25 * a.min(b).max(0.6));
    let mut out: Vec<(Vec<Pos2>, f32)> = vec![];
    let mut first = 1.0;
    for (i, (&p, n)) in pts.iter().zip(nibs).enumerate() {
        let Some((run, wide)) = out.last_mut() else {
            first = n.wide;
            out.push((vec![p], first));
            continue;
        };
        if steps(first, n.wide) < 1.0 {
            run.push(p);
            *wide = (first + n.wide) / 2.0;
            continue;
        }
        // cut between the points too, where the line changes much from one to the next
        let (from, was) = (pts[i - 1], nibs[i - 1].wide);
        let k = steps(was, n.wide).ceil().clamp(1.0, 32.0);
        for j in 0..k as usize {
            let (t, u) = (j as f32 / k, (j + 1) as f32 / k);
            out.push((vec![from + (p - from) * t, from + (p - from) * u], was + (n.wide - was) * (t + u) / 2.0));
            first = was + (n.wide - was) * t;
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use eframe::egui::{pos2, Rect};

    /// How dark `m` leaves each pixel of a picture `w` by `h`, drawn over nothing as a graphics card draws it: corners on a grid
    /// of 256 to a pixel, a pixel drawn when its middle is inside, and one on a side only by the triangle left of or under it.
    pub fn drawn(m: &Mesh, w: usize, h: usize) -> impl Fn(f32, f32) -> f32 {
        let mut a = vec![0.0f32; w * h];
        for t in m.indices.chunks(3) {
            let mut v = [0, 1, 2].map(|k| m.vertices[t[k] as usize]);
            let snap = |p: Pos2| ((p.x * 256.0).round() as i64, (p.y * 256.0).round() as i64);
            let cross = |p: (i64, i64), q: (i64, i64), r: (i64, i64)| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
            if cross(snap(v[0].pos), snap(v[1].pos), snap(v[2].pos)) < 0 {
                v.swap(1, 2);
            }
            let c = v.map(|v| snap(v.pos));
            let area = cross(c[0], c[1], c[2]);
            let r = Rect::from_points(&v.map(|v| v.pos)).expand(1.0);
            for y in (r.min.y.max(0.0) as usize)..(r.max.y.max(0.0).ceil() as usize).min(h) {
                for x in (r.min.x.max(0.0) as usize)..(r.max.x.max(0.0).ceil() as usize).min(w) {
                    let p = (x as i64 * 256 + 128, y as i64 * 256 + 128);
                    let k = [(1, 2), (2, 0), (0, 1)].map(|(i, j)| {
                        let (d, e) = ((c[j].0 - c[i].0, c[j].1 - c[i].1), cross(c[i], c[j], p));
                        (e, e > 0 || e == 0 && (d.1 < 0 || d.1 == 0 && d.0 > 0))
                    });
                    if area > 0 && k.iter().all(|k| k.1) {
                        let c: f32 = (0..3).map(|i| k[i].0 as f32 / area as f32 * v[i].color.a() as f32 / 255.0).sum();
                        a[y * w + x] += c * (1.0 - a[y * w + x]);
                    }
                }
            }
        }
        move |x, y| a[y as usize * w + x as usize]
    }

    pub fn even(pts: &[(f32, f32)], half: f32, dark: f32) -> Vec<Dot> {
        pts.iter().map(|&(x, y)| Dot { at: pos2(x, y), half, dark, soft: 0.0 }).collect()
    }

    /// How wide the ink is down through column `x`.
    fn width_at(a: &impl Fn(f32, f32) -> f32, x: f32, h: usize) -> f32 {
        (0..h).map(|y| a(x, y as f32)).sum()
    }

    #[test]
    fn pressure_and_tilt_shape_each_tool_in_its_own_way() {
        let up = Vec2::ZERO;
        let of = |k, p, t| Nib::of(k, p, t).unwrap();
        for (kind, least, most) in [(Kind::Pen, 3.0, 6.0), (Kind::Pencil, 1.1, 1.6), (Kind::Marker, 1.1, 1.35)] {
            let (soft, hard) = (of(kind, 0.05, up), of(kind, 1.0, up));
            let k = hard.wide / soft.wide;
            assert!((least..most).contains(&k), "{kind:?} pressed hard is {k} times as wide");
            assert!((0..20).all(|i| of(kind, i as f32 / 20.0, up).wide < of(kind, (i + 1) as f32 / 20.0, up).wide), "{kind:?}");
        }
        assert!(of(Kind::Pencil, 1.0, up).dark > 2.0 * of(Kind::Pencil, 0.1, up).dark, "a pencil gets darker");
        assert_eq!((of(Kind::Pen, 0.1, up).dark, of(Kind::Marker, 0.1, up).dark), (1.0, 1.0));
        // the side of a pencil's lead: broad and softer, whichever way it leans; a hand that writes draws with the tip
        for t in [vec2(60.0, 0.0), vec2(0.0, -60.0), vec2(-52.0, 52.0)] {
            let (tip, side) = (of(Kind::Pencil, 0.5, up), of(Kind::Pencil, 0.5, t));
            assert!(side.wide > 5.0 * tip.wide && side.dark < 0.8 * tip.dark, "{t:?}: {side:?}");
        }
        assert_eq!(of(Kind::Pencil, 0.5, vec2(30.0, 30.0)), of(Kind::Pencil, 0.5, up));
        assert_eq!(of(Kind::Pen, 0.5, vec2(60.0, 0.0)), of(Kind::Pen, 0.5, up));
        for kind in [Kind::Highlighter, Kind::Line, Kind::Arrow, Kind::Rect, Kind::Ellipse] {
            assert_eq!(Nib::of(kind, 0.5, up), None, "{kind:?} stays even");
        }
    }

    #[test]
    fn a_trembling_hand_draws_a_calm_line_that_ends_as_the_pen_left_it() {
        let n = 80;
        let pts: Vec<Pos2> = (0..n).map(|i| pos2(i as f32 * 4.0, 50.0)).collect();
        let nibs: Vec<Nib> = (0..n)
            .map(|i| {
                // pressed and let go, with every other point 8 % off
                let p = (i as f32 / (n - 1) as f32 * std::f32::consts::PI).sin() + if i % 2 == 0 { 0.08 } else { -0.08 };
                Nib::of(Kind::Pen, if i == 0 || i == n - 1 { 0.0 } else { p }, Vec2::ZERO).unwrap()
            })
            .collect();
        let (out, w) = refine(&pts, &nibs, 1.0);
        assert_eq!(out.len(), w.len());
        assert_eq!((w[0], w[w.len() - 1]), (nibs[0], nibs[n - 1]), "the ends taper as the pen gave them");
        assert_eq!((out[0], out[out.len() - 1]), (pts[0], pts[n - 1]));
        let top = w.iter().map(|n| n.wide).fold(0.0, f32::max);
        let peak = w.iter().position(|n| n.wide == top).unwrap();
        let back = |w: &[Nib]| w.windows(2).map(|p| (p[0].wide - p[1].wide).max(0.0)).fold(0.0, f32::max);
        let mut fall: Vec<Nib> = w[peak..].to_vec();
        fall.reverse();
        assert!(back(&w[..peak]) < 0.02 && back(&fall) < 0.02, "it swells and thins without trembling: {w:?}");
        assert!(out.len() < n * 2 / 3, "{} points kept of {n}", out.len());
    }

    #[test]
    fn a_quick_stroke_is_a_curve_not_corners() {
        // a quarter of a circle in five points, as a quick hand leaves them
        let at = |a: f32| pos2(100.0 * a.cos(), 100.0 * a.sin());
        let pts: Vec<Pos2> = (0..5).map(|i| at(i as f32 / 4.0 * std::f32::consts::FRAC_PI_2)).collect();
        let (out, ..) = rounded(&pts, &[Nib { wide: 1.0, dark: 1.0 }; 5], 3.0);
        assert!(out.len() > 30);
        let off = out.windows(2).map(|w| (((w[0].to_vec2() + w[1].to_vec2()) / 2.0).length() - 100.0).abs()).fold(0.0, f32::max);
        assert!(off < 1.0, "{off} off the circle (the corners would be 1.9)");
    }

    #[test]
    fn the_line_is_one_shape_without_beads_gaps_or_blobs() {
        // level, thin to thick, a point every 3 pixels: at each column as wide as it should be
        let line: Vec<Dot> =
            (0..60).map(|i| Dot { at: pos2(10.0 + i as f32 * 3.0, 30.0), half: 1.0 + i as f32 / 10.0, dark: 1.0, soft: 0.0 }).collect();
        let a = drawn(&strip(&line, Color32::WHITE, 1.0), 200, 60);
        for x in 12..185 {
            let want = 2.0 * (1.0 + (x as f32 + 0.5 - 10.0) / 30.0);
            let is = width_at(&a, x as f32, 60);
            assert!((is - want).abs() < 0.35, "at {x} it is {is} wide, not {want}");
        }
        // sharp turns: whole on the way and round outside, no gap
        let zigzag = even(&[(20.0, 20.0), (120.0, 28.0), (22.0, 40.0), (120.0, 52.0), (124.0, 100.0)], 5.0, 1.0);
        let a = drawn(&strip(&zigzag, Color32::WHITE, 1.0), 160, 120);
        for w in zigzag.windows(2) {
            for k in 0..=50 {
                let p = w[0].at + (w[1].at - w[0].at) * (k as f32 / 50.0);
                assert!(a(p.x, p.y) > 0.98, "a gap at {p:?}: {}", a(p.x, p.y));
            }
        }
        for (x, y) in [(124.0, 28.0), (120.0, 24.0), (18.0, 40.0), (20.0, 43.0)] {
            assert!(a(x, y) > 0.75, "the turn is not round at {x}, {y}: {}", a(x, y));
        }
        // the ends are round and no wider than the line
        assert!(a(16.0, 20.0) > 0.9 && a(13.0, 20.0) < 0.1 && a(16.0, 15.5) < 0.1);
        // a tap is a round dot
        let a = drawn(&strip(&even(&[(20.0, 20.0), (20.0, 20.0)], 6.0, 1.0), Color32::WHITE, 1.0), 40, 40);
        let area: f32 = (0..40).flat_map(|y| (0..40).map(move |x| (x, y))).map(|(x, y)| a(x as f32, y as f32)).sum();
        assert!((area - 36.0 * std::f32::consts::PI).abs() < 5.0, "{area}");
    }

    #[test]
    fn a_pencils_darkness_costs_no_mesh_of_its_own() {
        let line: Vec<Dot> =
            (0..200).map(|i| Dot { at: pos2(i as f32 * 3.0, 0.0), half: 1.0, dark: 0.3 + i as f32 / 400.0, soft: 0.0 }).collect();
        let m = strip(&line, Color32::WHITE, 1.0);
        assert!(m.vertices.len() < 200 * 24, "{} corners for 200 points", m.vertices.len());
        let a = drawn(&m, 600, 10);
        assert!(a(580.0, 0.0) > a(20.0, 0.0) + 0.35, "it darkens along the way");
    }
}
