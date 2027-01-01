//! Text selected on a formatted page: dragged over with the mouse through any blocks, a word by a double click, a paragraph (a line
//! of code) by a triple one, all of it by Ctrl+A; and what of it is copied, as plain text in reading order.
//!
//! egui's own selection of labels is not used: it ends as soon as either of its ends is scrolled out of view, so a page longer
//! than the window could not be taken whole, and it puts a space between a bold word and the letters after it. Here the page
//! (page.rs) notes each piece of text as it draws it (`Runs`), and a selection is a range of the page's characters, which stays
//! where it is when the page is scrolled, zoomed or laid out at another width.

use eframe::egui::{
    self,
    epaint::{text::CharIndex, Shape},
    layers::ShapeIdx,
    pos2,
    text::{CCursor, CCursorRange},
    text_selection::{
        text_cursor_state::{ccursor_next_word, ccursor_previous_word, is_word_char, slice_char_range},
        visuals::paint_text_selection,
    },
    vec2, Color32, CursorIcon, Event, Galley, PointerButton, Pos2, Rangef, Rect,
};
use std::ops::Range;
use std::sync::Arc;
use yggdrasil_ui::theme::{contrast, Palette};

/// What a press takes, and a drag after it grows by.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unit {
    Char,
    Word,
    Para,
}

/// A selection: what was pressed on and what the pointer is at now, in the page's characters, and whether the button is held.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    from: Range<usize>,
    to: Range<usize>,
    held: Option<Unit>,
}

impl Selection {
    pub fn all() -> Selection {
        Selection { from: 0..0, to: usize::MAX..usize::MAX, held: None }
    }

    /// Nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.range().is_empty()
    }

    /// Nothing is selected and nothing is being selected.
    pub fn is_over(&self) -> bool {
        self.held.is_none() && self.is_empty()
    }

    fn range(&self) -> Range<usize> {
        self.from.start.min(self.to.start)..self.from.end.max(self.to.end)
    }
}

/// A piece of the page's text as it was drawn: where, its first character's number on the page, and what a copy has before it
/// (line ends, a list's mark, a table's tab). `para` is its paragraph, `cell` its table cell.
struct Run {
    galley: Arc<Galley>,
    pos: Pos2,
    clip: Rect,
    shape: Option<ShapeIdx>,
    start: usize,
    len: usize,
    before: String,
    para: usize,
    code: bool,
    cell: Option<usize>,
}

/// Where a point is in the text: the run, the place between two letters of it that is nearest, and the letter.
struct Spot {
    run: usize,
    between: usize,
    letter: usize,
}

/// The text of a page, noted while the page is drawn.
#[derive(Default)]
pub struct Runs {
    runs: Vec<Run>,
    len: usize,
    /// What a copy has before the next run, and how far the list it is in is set in.
    before: String,
    indent: usize,
    para: usize,
    cells: Vec<Rect>,
    cell: Option<usize>,
    /// A link was pressed: a drag from it selects too.
    link_pressed: bool,
}

/// How far `v` is outside of `r`.
fn outside(r: Rangef, v: f32) -> f32 {
    (r.min - v).max(v - r.max).max(0.0)
}

impl Runs {
    /// A paragraph, a heading or a code block begins.
    pub fn paragraph(&mut self) {
        self.para += 1;
    }

    /// A copy has at least `n` line ends here.
    pub fn lines(&mut self, n: usize) {
        self.before.truncate(self.before.trim_end_matches(' ').len());
        let have = self.before.len() - self.before.trim_end_matches('\n').len();
        self.before.extend(std::iter::repeat_n('\n', n.saturating_sub(have)));
    }

    /// The list's indentation, on a new line.
    pub fn indent(&mut self) {
        self.before.extend(std::iter::repeat_n(' ', self.indent));
    }

    /// A line goes on in the next one (a hard line break).
    pub fn line_break(&mut self) {
        self.before.push('\n');
        self.indent();
    }

    /// A list's mark or a footnote's label, which the page draws beside the text.
    pub fn mark(&mut self, mark: &str) {
        self.before.push_str(mark);
    }

    /// What follows is in a list's item, `by` further in (negative: the item ends).
    pub fn set_in(&mut self, by: isize) {
        self.indent = self.indent.saturating_add_signed(by);
    }

    pub fn in_list(&self) -> bool {
        self.indent > 0
    }

    /// A table's cell begins: column `col` of a row, the table's `first` or not.
    pub fn cell(&mut self, col: usize, first: bool) {
        if col > 0 {
            self.before.push('\t');
        } else if !first {
            self.before.push('\n');
            self.indent();
        }
        self.cell = Some(self.cells.len());
        self.cells.push(Rect::NOTHING);
    }

    /// The row's cells were drawn here: each is as tall as its row.
    pub fn row(&mut self, drawn: &[Rect]) {
        let tall = drawn.iter().fold(Rangef::NOTHING, |t, r| Rangef::new(t.min.min(r.top()), t.max.max(r.bottom())));
        let first = self.cells.len() - drawn.len();
        for (cell, r) in self.cells[first..].iter_mut().zip(drawn) {
            *cell = Rect::from_x_y_ranges(r.x_range(), tall);
        }
        self.cell = None;
    }

    /// A piece of text was drawn at `pos` as `shape` (none: out of sight), one that is a link `link_pressed` or not.
    pub fn add(&mut self, galley: Arc<Galley>, pos: Pos2, clip: Rect, shape: Option<ShapeIdx>, code: bool, link_pressed: bool) {
        self.link_pressed |= link_pressed;
        let len = galley.end().index.0;
        if len > 0 {
            let before = std::mem::take(&mut self.before);
            self.runs.push(Run { galley, pos, clip, shape, start: self.len, len, before, para: self.para, code, cell: self.cell });
            self.len += len;
        }
    }

    /// The text nearest to `p`: in the table's cell there, else in the line at its height.
    fn spot(&self, p: Pos2) -> Option<Spot> {
        let mut best = ([f32::INFINITY; 4], 0);
        // (a code block or a table scrolled sideways: the nearest that shows)
        let seen = |r: &Run| pos2(p.x.max(r.clip.left()).min(r.clip.right()), p.y);
        for (k, r) in self.runs.iter().enumerate() {
            let q = seen(r);
            let cell = r.cell.map(|c| [outside(self.cells[c].y_range(), q.y), outside(self.cells[c].x_range(), q.x)]);
            for row in &r.galley.rows {
                let b = row.rect_without_leading_space().translate(r.pos.to_vec2());
                // (words in another font on the same line are a little higher or lower)
                let dy = (outside(b.y_range(), q.y) - b.height() * 0.1).max(0.0);
                let area = cell.unwrap_or([dy, 0.0]);
                let far = [area[0], area[1], dy, outside(b.x_range(), q.x)];
                if far < best.0 {
                    best = (far, k);
                }
            }
        }
        let r = self.runs.get(best.1)?;
        let q = seen(r) - r.pos;
        let at = r.galley.cursor_from_pos(q);
        let between = at.index.0.min(r.len);
        let letter = if r.galley.pos_from_cursor(at).left() > q.x { between.saturating_sub(1) } else { between };
        Some(Spot { run: best.1, between, letter: letter.min(r.len - 1) })
    }

    /// The characters of `unit` at `p`.
    fn unit_at(&self, p: Pos2, unit: Unit) -> Range<usize> {
        let Some(s) = self.spot(p) else { return 0..0 };
        let r = &self.runs[s.run];
        if unit == Unit::Char {
            // above and below all of the text: its beginning and its end
            let body = |r: &Run| r.galley.rect.translate(r.pos.to_vec2());
            let i = if self.runs.iter().all(|r| p.y < body(r).top()) {
                0
            } else if self.runs.iter().all(|r| p.y > body(r).bottom()) {
                self.len
            } else {
                r.start + s.between
            };
            return i..i;
        }
        let letter = r.start + s.letter;
        let line = if r.code {
            let (mut from, mut to) = (0, r.len);
            for (n, _) in r.galley.text().chars().enumerate().filter(|(_, c)| *c == '\n') {
                if n < s.letter {
                    from = n + 1;
                } else {
                    to = n;
                    break;
                }
            }
            r.start + from..r.start + to
        } else {
            // the paragraph's runs; a word does not go on over a line break in it
            let goes_on = |r: &Run| unit == Unit::Para || r.before.is_empty();
            let mut first = s.run;
            while first > 0 && self.runs[first - 1].para == r.para && goes_on(&self.runs[first]) {
                first -= 1;
            }
            let more = self.runs[s.run + 1..].iter().take_while(|n| n.para == r.para && goes_on(n)).last().unwrap_or(r);
            self.runs[first].start..more.start + more.len
        };
        if unit == Unit::Para || letter >= line.end {
            return line;
        }
        let text: String = self.pieces(&line).map(|(_, t)| t).collect();
        let at = letter - line.start;
        if !text.chars().nth(at).is_some_and(is_word_char) {
            return letter..letter + 1;
        }
        let (from, to) = (ccursor_previous_word(&text, CCursor::new(at + 1)), ccursor_next_word(&text, CCursor::new(at)));
        line.start + from.index.0..line.start + to.index.0
    }

    /// The runs `range` touches, each with its text in it.
    fn pieces<'a>(&'a self, range: &Range<usize>) -> impl Iterator<Item = (&'a Run, &'a str)> {
        let range = range.clone();
        self.runs.iter().filter_map(move |r| {
            let part = r.part(&range)?;
            Some((r, slice_char_range(r.galley.text(), CharIndex(part.start)..CharIndex(part.end))))
        })
    }

    /// What is copied of the selection: its text with an empty line between blocks, a list's items on their lines with their
    /// marks, a table's cells with tabs between them.
    pub fn text(&self, sel: &Selection) -> String {
        let range = sel.range();
        let mut out = String::new();
        let mut first: Option<&Run> = None;
        let mut more = false;
        for (r, t) in self.pieces(&range) {
            match first {
                None => first = Some(r),
                Some(f) => {
                    out.push_str(&r.before);
                    more |= r.para != f.para;
                }
            }
            out.push_str(t);
        }
        // the first item's mark, when other items follow it
        if let Some(f) = first.filter(|f| more && range.start <= f.start) {
            out.insert_str(0, f.before.rsplit(['\n', '\t']).next().unwrap_or_default());
        }
        out
    }

    /// The pointer's work on the selection this frame (`finger`: the press is a finger's, which scrolls), once all of the page is
    /// drawn in `ui`, its scroll area; then the selection is drawn.
    pub fn work(&self, ui: &egui::Ui, sel: &mut Selection, finger: bool, pal: &Palette) {
        let clip = ui.clip_rect();
        let ctx = ui.ctx();
        let (pressed, down, tapped, origin, at, hover) = ui.input(|i| {
            let p = &i.pointer;
            (p.primary_pressed(), p.primary_down(), p.primary_clicked(), p.press_origin(), p.interact_pos(), p.hover_pos())
        });
        // the pointer over other text: not when the page alone was laid out anew
        let mut moved = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.smooth_scroll_delta != egui::Vec2::ZERO);
        // on the page itself: not on a menu over it, the scroll bar, a button, or the window's edge
        let on_page = |p: Pos2| {
            clip.contains(p)
                && ctx.content_rect().shrink(crate::FRAME_EDGE).contains(p)
                && ctx.layer_id_at(p).is_none_or(|l| l == ui.layer_id())
                && (self.link_pressed || ctx.viewport(|v| v.hits.click.is_none()))
        };
        if let Some(p) = origin.or(at).filter(|p| pressed && !finger && on_page(*p)) {
            let unit = match presses(ui, p) {
                0 | 1 => Unit::Char,
                2 => Unit::Word,
                _ => Unit::Para,
            };
            let from = self.unit_at(p, unit);
            *sel = Selection { to: from.clone(), from, held: Some(unit) };
            // Ctrl+C and Ctrl+A are the page's now
            ctx.memory_mut(|m| m.stop_text_input());
        } else if finger && tapped && at.is_some_and(on_page) {
            *sel = Selection::default();
        }
        if let (Some(unit), Some(p)) = (sel.held, at) {
            if down {
                // dragged out at the top or the bottom: the page comes along
                let past = (p.y - clip.bottom()).max(0.0) + (p.y - clip.top()).min(0.0);
                let page = ui.min_rect();
                if (past > 0.0 && page.bottom() > clip.bottom()) || (past < 0.0 && page.top() < clip.top()) {
                    let dt = ui.input(|i| i.stable_dt).min(0.1);
                    ui.scroll_with_delta_animation(vec2(0.0, -past * 10.0 * dt), egui::style::ScrollAnimation::none());
                    ctx.request_repaint();
                    moved = true;
                }
            }
            if moved {
                sel.to = self.unit_at(p, unit);
            }
        }
        if !down {
            sel.held = None;
        }
        let over_text = |p: Pos2| self.runs.iter().any(|r| r.galley.rect.translate(r.pos.to_vec2()).intersect(r.clip).contains(p));
        if sel.held.is_some() || (!finger && hover.is_some_and(|p| on_page(p) && over_text(p))) {
            ctx.set_cursor_icon(CursorIcon::Text);
        }
        self.paint(ui, sel, pal);
    }

    /// The selected text on the selection's color.
    fn paint(&self, ui: &egui::Ui, sel: &Selection, pal: &Palette) {
        let range = sel.range();
        if range.is_empty() {
            return;
        }
        let mut visuals = ui.visuals().clone();
        (visuals.selection.bg_fill, visuals.selection.stroke.color) = (ground(pal), pal.text);
        ui.ctx().graphics_mut(|g| {
            let Some(list) = g.get_mut(ui.layer_id()) else { return };
            for r in &self.runs {
                let (Some(shape), Some(part)) = (r.shape, r.part(&range)) else { continue };
                let from = CCursor { index: CharIndex(part.start), prefer_next_row: true };
                let part = CCursorRange::two(from, CCursor::new(part.end));
                list.mutate_shape(shape, |s| {
                    if let Shape::Text(t) = &mut s.shape {
                        paint_text_selection(&mut t.galley, &visuals, &part, None);
                    }
                });
            }
        });
    }
}

impl Run {
    /// The characters of this run that are in `range`, from the run's first.
    fn part(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let (a, b) = (range.start.max(self.start), range.end.min(self.start + self.len));
        (a < b).then(|| a - self.start..b - self.start)
    }
}

/// The color under selected text: the theme's for what is selected, as much nearer to the text's as it takes to be seen on the page
/// and on a code block (an accent as dark as the page makes one that is not).
fn ground(pal: &Palette) -> Color32 {
    let nearer = |k: u8| pal.select.lerp_to_gamma(pal.text, k as f32 * 0.05);
    let seen = |k: &u8| contrast(nearer(*k), pal.bg).min(contrast(nearer(*k), pal.field)) >= 1.3;
    nearer((0..7).find(seen).unwrap_or(7))
}

/// Which press in quick succession at the same place this one is (egui tells of a double click only when it ends). A slow frame
/// has several presses.
pub fn presses(ui: &egui::Ui, p: Pos2) -> u32 {
    let press = |e: &&Event| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: true, .. });
    let (now, n) = ui.input(|i| (i.time, i.events.iter().filter(press).count() as u32));
    let o = ui.ctx().options(|o| o.input_options);
    ui.data_mut(|d| {
        let last = d.get_temp_mut_or(egui::Id::unique("notes-presses"), (f64::MIN, p, 0u32));
        let again = now - last.0 < o.max_double_click_delay && p.distance(last.1) < o.max_click_dist;
        *last = (now, p, if again { last.2 + n } else { n });
        last.2
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use yggdrasil_ui::theme::palette_for;

    /// The selection is seen on the page and on a code block, and text is read on it, dark and light, whatever the accent.
    #[test]
    fn the_selection_is_seen_and_read_on() {
        for dark in [true, false] {
            for accent in
                [None, Some([255, 230, 0]), Some([20, 20, 120]), Some([0, 0, 0]), Some([255; 3]), Some([128; 3]), Some([220, 30, 60])]
            {
                let p = palette_for(dark, accent);
                let c = ground(&p);
                let (text, page, code) = (contrast(p.text, c), contrast(c, p.bg), contrast(c, p.field));
                println!("dark {dark}, {accent:?}: text {text:.2}, page {page:.2}, code {code:.2}, as the theme's: {}", c == p.select);
                assert!(text >= 4.5 && page >= 1.29 && code >= 1.29, "dark {dark}, {accent:?}: text {text}, page {page}, code {code}");
            }
        }
    }
}
