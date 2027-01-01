//! The editor of large files (`LARGE` and over). egui's text box lays out every line of the whole text at each change and keeps
//! some 200 bytes for each letter; this one lays out the lines in view. Smaller files stay in egui's, whose behaviour this one
//! follows: the keys, the mouse, the clipboard, input methods, Undo's steps and what a screen reader is told (the tests give both
//! the same input and compare them).
//!
//! The tab's text is the only text there is. What is known about it here (its pieces, its lines) is made from it, by comparing
//! after each change, and is never written back. Only Undo and Redo write, and what they write is a whole earlier text.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::{
    self,
    accesskit::{self, Action, ActionData, ActionRequest},
    epaint::text::FontsView,
    output::IMEOutput,
    text::{ByteIndex, CCursor, CCursorRange, CharIndex, LayoutJob, LayoutSection, TextFormat},
    text_edit::TextEditState,
    text_selection::{
        text_cursor_state::{ccursor_next_word, ccursor_previous_word, cursor_rect, is_word_char},
        visuals::{paint_text_cursor, paint_text_selection},
    },
    util::undoer::Undoer,
    vec2, Align, Color32, Event, EventFilter, FontId, Galley, Id, ImeEvent, Key, Modifiers, Pos2, Rect, Response, Sense, Ui, Vec2,
};
use eframe::emath::GuiRounding as _;
use yggdrasil_ui::theme::Palette;

use crate::{find, select};

/// From this many bytes on a text is edited here.
pub const LARGE: usize = 512 * 1024;
/// Between the text and the editor's edge.
pub const MARGIN: Vec2 = vec2(16.0, 12.0);
/// How long a piece of a text's copy is, in bytes (`Pieces`).
const PIECE: usize = 8 * 1024;
/// How many letters one text run has at most (AccessKit counts its words' beginnings in a byte).
const RUN: usize = 255;
/// How many spaces Shift+Tab takes away.
const INDENT: usize = 4;

/// The text as it was at one moment, in pieces that later copies share: a step of Undo costs the piece that changed and the list
/// of the pieces.
#[derive(Clone)]
struct Pieces(Arc<Vec<Arc<str>>>);

/// Where two texts differ: the bytes `start..old_end` of the one are `start..new_end` of the other.
#[derive(Debug, PartialEq)]
struct Change {
    start: usize,
    old_end: usize,
    new_end: usize,
}

impl PartialEq for Pieces {
    fn eq(&self, other: &Pieces) -> bool {
        let (a, b) = (&self.0[..], &other.0[..]);
        let same = a.iter().zip(b).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
        let (a, b) = (&a[same..], &b[same..]);
        let same = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
        let (a, b) = (&a[..a.len() - same], &b[..b.len() - same]);
        let len = |p: &[Arc<str>]| p.iter().map(|p| p.len()).sum::<usize>();
        len(a) == len(b) && a.iter().flat_map(|p| p.bytes()).eq(b.iter().flat_map(|p| p.bytes()))
    }
}

impl Pieces {
    fn of(text: &str) -> Pieces {
        Pieces(Arc::new(pieces(text)))
    }

    fn text(&self) -> String {
        self.0.iter().map(|p| &**p).collect()
    }

    /// Made a copy of `text`, and where it was not one. The pieces that are the same stay.
    fn follow(&mut self, text: &str) -> Option<Change> {
        let t = text.as_bytes();
        let (mut first, mut start) = (0, 0);
        while let Some(p) = self.0.get(first).filter(|p| t[start..].starts_with(p.as_bytes())) {
            start += p.len();
            first += 1;
        }
        let (mut last, mut end) = (self.0.len(), t.len());
        while let Some(p) = self.0[first..last].last().filter(|p| t[start..end].ends_with(p.as_bytes())) {
            end -= p.len();
            last -= 1;
        }
        if first == last && start == end {
            return None;
        }
        // something put in between two pieces goes into the one before, so that typing does not make a piece for each letter
        if first == last && first > 0 {
            first -= 1;
            start -= self.0[first].len();
        }
        let old: String = self.0[first..last].iter().map(|p| &**p).collect();
        let new = &text[start..end];
        let same = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        let same = (0..=same).rev().find(|&n| new.is_char_boundary(n)).unwrap_or(0);
        let rest = old[same..].bytes().rev().zip(new[same..].bytes().rev()).take_while(|(a, b)| a == b).count();
        let rest = (0..=rest).rev().find(|&n| new.is_char_boundary(new.len() - n)).unwrap_or(0);
        let change = Change { start: start + same, old_end: start + old.len() - rest, new_end: end - rest };
        Arc::make_mut(&mut self.0).splice(first..last, pieces(new));
        Some(change)
    }
}

fn pieces(mut text: &str) -> Vec<Arc<str>> {
    let mut out = vec![];
    while text.len() > 2 * PIECE {
        let cut = (0..=PIECE).rev().find(|&n| text.is_char_boundary(n)).unwrap_or(0);
        let (piece, rest) = text.split_at(cut);
        out.push(piece.into());
        text = rest;
    }
    if !text.is_empty() {
        out.push(text.into());
    }
    out
}

/// A line of the text (up to a newline, which it has with it), where it begins and how much room it takes. The size is reckoned
/// from the letters' widths until the line has been laid out near the view, and is exact from then on.
#[derive(Clone, Copy, Default, Debug)]
struct Line {
    byte: usize,
    chr: usize,
    top: f64,
    bytes: u32,
    chars: u32,
    height: f32,
    width: f32,
}

/// What the lines' sizes depend on. The letters' widths are in it, so another font with the same name is noticed.
#[derive(Clone, PartialEq)]
struct Look {
    font: FontId,
    /// Where lines wrap (infinite: they do not).
    wrap: f32,
    /// A row's height, and the cursor's (not rounded to pixels).
    row: f32,
    letter: f32,
    ppp: f32,
    ascii: Vec<f32>,
}

impl Look {
    fn new(f: &mut FontsView<'_>, font: &FontId, wrap: f32, ppp: f32) -> Look {
        let ascii = (0..128u8).map(|c| if c == b'\t' { 4.0 * f.glyph_width(font, ' ') } else { f.glyph_width(font, c as char) }).collect();
        let letter = f.row_height(font);
        // (egui rounds the width lines wrap at, and lets them be half a point wider)
        Look { font: font.clone(), wrap: wrap.round() + 0.5, row: letter.round_to_pixels(ppp), letter, ppp, ascii }
    }

    /// The width and height of `line` (without its newline), from its letters' widths and egui's rules for where a line breaks.
    fn reckon(&self, f: &mut FontsView<'_>, line: &str) -> Vec2 {
        let mut width_of = |c: char| match self.ascii.get(c as usize) {
            Some(w) => *w,
            // (a box stands for a letter no font has)
            None if !f.has_glyph(&self.font, c) => self.font.size / 2.0,
            None => f.glyph_width(&self.font, c),
        };
        let (mut x, mut row_start, mut rows, mut widest) = (0.0f32, 0.0f32, 1, 0.0f32);
        // where the next row would begin: after a space or an ideograph, after a dash, after a sign, after any letter
        let mut breaks = [None::<f32>; 4];
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            let w = width_of(c);
            if x + w - row_start > self.wrap {
                if let Some(at) = breaks.iter().flatten().next().copied() {
                    widest = widest.max(at - row_start);
                    (row_start, rows) = (at, rows + 1);
                    breaks = breaks.map(|b| b.filter(|b| *b > at));
                }
            }
            x += w;
            let kind = match c {
                '\u{a0}' | '\u{2007}' | '\u{202f}' => 3,
                c if c.is_whitespace() || (is_cjk(c) && chars.peek().is_none_or(|c| !NOT_FIRST.contains(*c))) => 0,
                '-' => 1,
                c if c.is_ascii_punctuation() => 2,
                _ if chars.peek().is_some_and(|c| is_cjk(*c)) => 0,
                _ => 3,
            };
            (breaks[kind], breaks[3]) = (Some(x), Some(x));
        }
        vec2(widest.max(x - row_start), self.row * rows as f32)
    }
}

/// What no row begins with after an ideograph or a kana.
const NOT_FIRST: &str = "!)]｝〕〉》」』】〙〗〟'\"｠»ヽヾーァィゥェォッャュョヮヵヶぁぃぅぇぉっゃゅょゎゕゖㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ々〻‐゠–〜?!‼⁇⁈⁉・、:;,。.！％），．：；？］”’…";

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{2b740}'..='\u{2b81f}')
}

/// What the mouse selects by, after one, two and three presses.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Unit {
    Char,
    Word,
    Line,
}

/// Where the editor is and what it shows.
pub struct Ask<'a> {
    pub id: Id,
    pub font: &'a FontId,
    pub pal: &'a Palette,
    pub wrap: bool,
    /// The room there is: the editor is at least as large.
    pub size: Vec2,
    /// Find's matches, and the current one.
    pub hits: &'a [find::Match],
    pub current: usize,
    /// The character to bring to the middle of the view.
    pub target: Option<usize>,
    /// The characters whose lines are asked for (`Shown::ys`).
    pub marks: &'a [usize],
    /// The text's generation: it changed elsewhere when this is another one than last time.
    pub generation: u64,
}

pub struct Shown {
    pub response: Response,
    /// The cursor and the other end of the selection, while the editor has the keyboard.
    pub cursor: Option<[usize; 2]>,
    /// The text's end and the lines of the characters asked for, from the top of the scroll area.
    pub height: f32,
    pub ys: Vec<f32>,
}

pub struct Editor {
    copy: Pieces,
    /// The text's lines, and after them one with the whole text's sums. There is always a line.
    lines: Vec<Line>,
    widest: f32,
    color: Color32,
    look: Option<Look>,
    /// The generation `copy` and `lines` were made for (none: this editor changed the text since).
    generation: Option<u64>,
    cursor: Option<CCursorRange>,
    /// A word being composed by an input method: it is the selection, with this part of it marked.
    composing: Option<Option<Range<usize>>>,
    /// What the mouse selects by and the word or line it began with.
    held: Option<(Unit, CCursorRange)>,
    undo: Undoer<(CCursorRange, Pieces)>,
    touched: f64,
    reported: Option<CCursorRange>,
    /// How much further down what is in view is than last frame, now that the lines above it are known better.
    shift: f32,
    /// What the view is on its way to: the cursor, or a character to have in the middle.
    bound_for: Option<(CCursor, Option<Align>)>,
    offset: f32,
    /// The lines laid out last, and for each how many letters each of its rows has (a screen reader was told of these rows).
    rows: (usize, Vec<Vec<usize>>),
    /// Every line laid out as soon as it changed, so that none's size is only reckoned.
    #[cfg(test)]
    pub exact: bool,
}

impl Editor {
    /// For `text`, with the steps of Undo of egui's text box when the text was in one until now.
    pub fn new(text: &str, before: Option<TextEditState>) -> Editor {
        let copy = Pieces::of(text);
        let mut undo = Undoer::default();
        let mut cursor = None;
        if let Some(state) = before {
            cursor = state.cursor.char_range();
            let mut theirs = state.undoer();
            let mut now = (cursor.unwrap_or_default(), text.to_string());
            let mut steps = vec![];
            while let Some(step) = theirs.undo(&now) {
                now = step.clone();
                steps.push(now.clone());
            }
            let mut copy = Pieces::of("");
            for (at, text) in steps.into_iter().rev() {
                copy.follow(&text);
                undo.add_undo(&(at, copy.clone()));
            }
        }
        Editor {
            copy,
            lines: vec![Line::default(); 2],
            widest: 0.0,
            color: Color32::PLACEHOLDER,
            look: None,
            generation: None,
            cursor,
            composing: None,
            held: None,
            undo,
            touched: 0.0,
            reported: None,
            shift: 0.0,
            bound_for: None,
            offset: 0.0,
            rows: (0, vec![]),
            #[cfg(test)]
            exact: false,
        }
    }

    pub fn select(&mut self, from: usize, to: usize) {
        (self.cursor, self.held) = (Some(CCursorRange::two(CCursor::new(from), CCursor::new(to))), None);
    }

    /// Where the scroll area is to be when it was at `offset`: lines above the view turned out taller or shorter.
    pub fn settle(&mut self, offset: f32) -> Option<f32> {
        let shift = std::mem::take(&mut self.shift);
        (shift != 0.0).then_some(offset + shift)
    }

    fn all(&self) -> Line {
        self.lines[self.lines.len() - 1]
    }

    /// The last line that begins where `before` is still true.
    fn line_where(&self, before: impl Fn(&Line) -> bool) -> usize {
        self.lines[..self.lines.len() - 1].partition_point(before).saturating_sub(1)
    }

    fn line_of(&self, chr: usize) -> usize {
        self.line_where(|l| l.chr <= chr)
    }

    fn line_at(&self, y: f64) -> usize {
        self.line_where(|l| l.top < y)
    }

    /// Lines `range` of the text, without the last one's newline.
    fn slice<'t>(&self, text: &'t str, range: Range<usize>) -> &'t str {
        let part = &text[self.lines[range.start].byte..self.lines[range.end].byte];
        if range.end + 1 < self.lines.len() {
            part.strip_suffix('\n').unwrap_or(part)
        } else {
            part
        }
    }

    fn byte_of(&self, text: &str, chr: usize) -> usize {
        let l = &self.lines[self.line_of(chr)];
        let (line, n) = (&text[l.byte..l.byte + l.bytes as usize], chr - l.chr);
        l.byte + if l.bytes == l.chars { n.min(line.len()) } else { line.char_indices().nth(n).map_or(line.len(), |(b, _)| b) }
    }

    /// The copy and the lines made to follow the text: what changed, or everything when `all`.
    fn follow(&mut self, f: &mut FontsView<'_>, text: &str, all: bool) {
        let change = self.copy.follow(text);
        let Some(look) = &self.look else { return };
        let (lines, from, to) = match change {
            _ if all => (0..self.lines.len() - 1, 0, text.len()),
            None => return,
            Some(c) => {
                let (first, last) = (self.line_where(|l| l.byte <= c.start), self.line_where(|l| l.byte <= c.old_end));
                (first..last + 1, self.lines[first].byte, self.lines[last + 1].byte - c.old_end + c.new_end)
            }
        };
        let part = &text[from..to];
        let size = |line: &str, f: &mut FontsView<'_>| {
            let room = look.reckon(f, line.strip_suffix('\n').unwrap_or(line));
            Line { bytes: line.len() as u32, chars: line.chars().count() as u32, width: room.x, height: room.y, ..Default::default() }
        };
        let mut new: Vec<Line> = part.split_inclusive('\n').map(|l| size(l, f)).collect();
        // (the text's last line is the one without a newline, though it be empty)
        if lines.end + 1 == self.lines.len() && (part.is_empty() || part.ends_with('\n')) {
            new.push(size("", f));
        }
        let first = lines.start;
        self.lines.splice(lines, new);
        self.add_up(first);
        #[cfg(test)]
        if self.exact {
            self.learn_all(f, text);
        }
    }

    /// Where the lines from `first` on begin, now that the sizes from there on changed.
    fn add_up(&mut self, first: usize) {
        for i in first..self.lines.len() {
            let (byte, chr, top) = match i.checked_sub(1).map(|i| &self.lines[i]) {
                Some(l) => (l.byte + l.bytes as usize, l.chr + l.chars as usize, l.top + l.height as f64),
                None => (0, 0, 0.0),
            };
            let l = &mut self.lines[i];
            (l.byte, l.chr, l.top) = (byte, chr, top);
        }
        self.widest = self.lines.iter().map(|l| l.width).fold(0.0, f32::max);
    }

    /// The sizes `galley` has for the lines from `first` on.
    fn learn(&mut self, first: usize, galley: &Galley) {
        let (mut i, mut top, mut width, mut changed) = (first, 0.0f32, 0.0f32, None);
        for (n, row) in galley.rows.iter().enumerate() {
            width = width.max(row.rect().right());
            let next = galley.rows.get(n + 1);
            if row.ends_with_newline || next.is_none() {
                let end = next.map_or_else(|| row.rect().bottom().round_to_pixels(galley.pixels_per_point), |r| r.pos.y);
                let l = &mut self.lines[i];
                if (l.height, l.width) != (end - top, width) {
                    (l.height, l.width) = (end - top, width);
                    changed = changed.or(Some(i));
                }
                (i, top, width) = (i + 1, end, 0.0);
            }
        }
        if let Some(i) = changed {
            self.add_up(i);
        }
    }

    /// Lines `range` laid out as egui's text box does, without Find's marks.
    fn plain(&self, ui: &Ui, text: &str, range: Range<usize>) -> Arc<Galley> {
        let look = self.look.as_ref().expect("set before anything is laid out");
        let wrap = look.wrap - 0.5;
        let mut job = LayoutJob::simple(self.slice(text, range).to_owned(), look.font.clone(), self.color, wrap);
        job.keep_trailing_whitespace = true;
        ui.fonts_mut(|f| f.layout_job(job))
    }

    /// The line of a character with its neighbours, and its first character. No key but those to the text's ends goes further.
    fn near(&self, ui: &Ui, text: &str, chr: usize) -> (usize, Arc<Galley>) {
        let line = self.line_of(chr);
        let first = line.saturating_sub(1);
        (self.lines[first].chr, self.plain(ui, text, first..(line + 2).min(self.lines.len() - 1)))
    }

    /// Where a cursor is drawn: from the text's top left corner.
    fn place(&self, ui: &Ui, text: &str, c: CCursor) -> (f64, Rect) {
        let line = self.line_of(c.index.0);
        let l = &self.lines[line];
        let letter = self.look.as_ref().map_or(0.0, |l| l.letter);
        (l.top, cursor_rect(&self.plain(ui, text, line..line + 1), &(c - l.chr), letter))
    }

    /// A cursor between two rows of a line is at the end of the one or the beginning of the other, whatever it was before the text
    /// around it changed.
    fn on_row(&self, ui: &Ui, text: &str, c: CCursor) -> CCursor {
        let line = self.line_of(c.index.0);
        let from = self.lines[line].chr;
        self.plain(ui, text, line..line + 1).clamp_cursor(&(c - from)) + from
    }

    fn cursor_at(&self, ui: &Ui, text: &str, x: f32, y: f64) -> CCursor {
        // (as far outside as egui still takes the nearest letter of the first and the last row)
        const NEAR: f64 = 5.0;
        if y < -NEAR {
            return CCursor::default();
        } else if y > self.all().top + NEAR {
            return self.end();
        }
        let line = self.line_at(y);
        let l = &self.lines[line];
        self.plain(ui, text, line..line + 1).cursor_from_pos(vec2(x, (y - l.top) as f32)) + l.chr
    }

    fn end(&self) -> CCursor {
        CCursor { index: CharIndex(self.all().chr), prefer_next_row: true }
    }

    fn within(&self, r: CCursorRange) -> CCursorRange {
        let all = CharIndex(self.all().chr);
        let end = |c: CCursor| CCursor { index: c.index.min(all), ..c };
        CCursorRange { primary: end(r.primary), secondary: end(r.secondary), h_pos: r.h_pos }
    }

    fn selected<'t>(&self, text: &'t str, r: &CCursorRange) -> &'t str {
        let c = r.as_sorted_char_range();
        &text[self.byte_of(text, c.start.0)..self.byte_of(text, c.end.0)]
    }

    /// `new` in the place of the characters `range`, and the cursor after it.
    fn replace(&mut self, ui: &Ui, text: &mut String, range: Range<CharIndex>, new: &str) -> CCursor {
        let (from, to) = (self.byte_of(text, range.start.0), self.byte_of(text, range.end.0));
        text.replace_range(from..to, new);
        ui.fonts_mut(|f| self.follow(f, text, false));
        CCursor { index: range.start + new.chars().count(), prefer_next_row: true }
    }

    /// The cursor moved by a key, as egui moves it. False for any other key.
    fn travel(&self, ui: &Ui, text: &str, r: &mut CCursorRange, key: Key, m: &Modifiers) -> bool {
        match key {
            Key::A if m.command => *r = CCursorRange::two(CCursor::default(), self.end()),
            Key::ArrowLeft if m.is_none() && !r.is_empty() => *r = CCursorRange::one(r.sorted_cursors()[0]),
            Key::ArrowRight if m.is_none() && !r.is_empty() => *r = CCursorRange::one(r.sorted_cursors()[1]),
            Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Home | Key::End => {
                (r.primary, r.h_pos) = match key {
                    Key::ArrowUp if m.command => (CCursor::default(), None),
                    Key::Home if m.ctrl => (CCursor::default(), None),
                    Key::ArrowDown if m.command => (self.end(), None),
                    Key::End if m.ctrl => (self.end(), None),
                    _ => {
                        let (from, galley) = self.near(ui, text, r.primary.index.0);
                        let mut near = CCursorRange { h_pos: r.h_pos, ..CCursorRange::one(r.primary - from) };
                        near.on_key_press(ui.os(), &galley, m, key);
                        (near.primary + from, near.h_pos)
                    }
                };
                if !m.shift {
                    r.secondary = r.primary;
                }
            }
            _ => return false,
        }
        true
    }

    /// The text changed by a key that takes something away, and where the cursor is then. None for any other key.
    fn take_away(&mut self, ui: &Ui, text: &mut String, r: &CCursorRange, key: Key, m: &Modifiers) -> Option<CCursorRange> {
        let at = r.primary;
        let word = m.alt || m.ctrl;
        let near = |me: &Editor| {
            let (from, galley) = me.near(ui, text, at.index.0);
            (from, at - from, galley)
        };
        let [min, max] = r.sorted_cursors();
        let (from, to) = match key {
            Key::Backspace | Key::Delete if !r.is_empty() => (min, max),
            Key::Backspace if word => {
                let (from, c, galley) = near(self);
                (ccursor_previous_word(galley.text(), c) + from, at)
            }
            Key::Backspace => (at - 1, at),
            Key::Delete if word => {
                let (from, c, galley) = near(self);
                (at, ccursor_next_word(galley.text(), c) + from)
            }
            Key::Delete => (at, at + 1),
            // to the line's end, or its beginning; there, the newline
            Key::K if m.ctrl => {
                let line = self.line_of(max.index.0);
                let end = CCursor::new(self.lines[line].chr + self.slice(text, line..line + 1).chars().count());
                (min, if min == end { end + 1 } else { end })
            }
            Key::U if m.ctrl => {
                let start = CCursor::new(self.lines[self.line_of(min.index.0)].chr);
                (if start == max { start - 1 } else { start }, max)
            }
            _ => return None,
        };
        Some(CCursorRange::one(self.replace(ui, text, from.index..to.index, "")))
    }

    /// Shift+Tab: a tab or four spaces less at the beginning of the cursor's line.
    fn indent_less(&mut self, ui: &Ui, text: &mut String, c: CCursor) -> CCursor {
        let l = self.lines[self.line_of(c.index.0)];
        let line = &text[l.byte..];
        let spaces = line.bytes().take(INDENT).take_while(|b| *b == b' ').count();
        let n = match spaces {
            _ if line.starts_with('\t') => 1,
            // (at the text's end fewer will do)
            _ if spaces == INDENT || spaces == line.len() => spaces,
            _ => return c,
        };
        self.replace(ui, text, CharIndex(l.chr)..CharIndex(l.chr + n), "");
        CCursor { index: CharIndex((c.index.0.max(l.chr + n)) - n), ..c }
    }

    /// What was typed, pasted or asked for by a screen reader since the last frame. True when the text changed.
    fn events(&mut self, ui: &Ui, text: &mut String, id: Id) -> bool {
        let filter = EventFilter { horizontal_arrows: true, vertical_arrows: true, tab: true, escape: false };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let (time, events) = ui.input(|i| (i.time, i.filtered_events(&filter)));
        let mut r = self.within(self.cursor.unwrap_or_default());
        if !events.is_empty() {
            (r.primary, r.secondary) = (self.on_row(ui, text, r.primary), self.on_row(ui, text, r.secondary));
        }
        self.undo.feed_state(time, &(r, self.copy.clone()));
        let mut changed = false;
        for event in &events {
            let typed = match event {
                Event::Key { key, pressed: true, modifiers, .. } if self.travel(ui, text, &mut r, *key, modifiers) => None,
                Event::AccessKitActionRequest(ActionRequest {
                    action: Action::SetTextSelection,
                    target_node,
                    data: Some(ActionData::SetTextSelection(s)),
                    ..
                }) if *target_node == id.accesskit_id() => {
                    if let (Some(primary), Some(secondary)) = (self.cursor_of(id, &s.focus), self.cursor_of(id, &s.anchor)) {
                        r = CCursorRange { primary, secondary, h_pos: None };
                    }
                    None
                }
                Event::Copy | Event::Cut if r.is_empty() => None,
                Event::Copy => {
                    ui.copy_text(self.selected(text, &r).to_owned());
                    None
                }
                Event::Cut => {
                    ui.copy_text(self.selected(text, &r).to_owned());
                    Some(self.replace(ui, text, r.as_sorted_char_range(), ""))
                }
                Event::Paste(new) if !new.is_empty() => Some(self.replace(ui, text, r.as_sorted_char_range(), new)),
                Event::AccessKitActionRequest(ActionRequest {
                    action: Action::ReplaceSelectedText,
                    target_node,
                    data: Some(ActionData::Value(new)),
                    ..
                }) if *target_node == id.accesskit_id() => Some(self.replace(ui, text, r.as_sorted_char_range(), new)),
                // (Enter comes as a key)
                Event::Text(new) if !matches!(new.as_str(), "" | "\n" | "\r") => {
                    Some(self.replace(ui, text, r.as_sorted_char_range(), new))
                }
                Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.shift => {
                    let c = self.replace(ui, text, r.as_sorted_char_range(), "");
                    Some(self.indent_less(ui, text, c))
                }
                Event::Key { key: Key::Tab, pressed: true, .. } => Some(self.replace(ui, text, r.as_sorted_char_range(), "\t")),
                Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.matches_logically(Modifiers::NONE) => {
                    Some(self.replace(ui, text, r.as_sorted_char_range(), "\n"))
                }
                Event::Key { key, pressed: true, modifiers, .. } => {
                    let shift = Modifiers::SHIFT | Modifiers::COMMAND;
                    let redo = (*key == Key::Y && modifiers.matches_logically(Modifiers::COMMAND))
                        || (*key == Key::Z && modifiers.matches_logically(shift));
                    let undo = *key == Key::Z && modifiers.matches_logically(Modifiers::COMMAND);
                    let after = if redo || undo {
                        let now = (r, self.copy.clone());
                        let step = if redo { self.undo.redo(&now) } else { self.undo.undo(&now) };
                        step.cloned().map(|(at, then)| {
                            *text = then.text();
                            ui.fonts_mut(|f| self.follow(f, text, false));
                            self.copy = then;
                            self.within(at)
                        })
                    } else {
                        self.take_away(ui, text, &r, *key, modifiers)
                    };
                    if let Some(after) = after {
                        (r, changed, self.composing) = (after, true, None);
                    }
                    None
                }
                Event::Ime(e) => self.compose(ui, text, &mut r, e, &mut changed),
                _ => None,
            };
            if let Some(c) = typed {
                (r, changed, self.composing) = (CCursorRange::one(c), true, None);
            }
        }
        if changed {
            // (the line typed in may be out of view still, and a neighbour may have been reckoned anew with it)
            let first = self.line_of(r.primary.index.0).saturating_sub(1);
            let (_, galley) = self.near(ui, text, r.primary.index.0);
            self.learn(first, &galley);
        }
        self.cursor_is(Some(r));
        self.undo.feed_state(time, &(r, self.copy.clone()));
        changed
    }

    /// The cursor, moved by something else than the mouse.
    fn cursor_is(&mut self, r: Option<CCursorRange>) {
        if r.map(|r| r.as_sorted_char_range()) != self.cursor.map(|r| r.as_sorted_char_range()) {
            self.held = None;
        }
        self.cursor = r;
    }

    /// An input method's word: while it is composed it is in the text and is the selection, so the next one takes its place. The
    /// cursor after something that ends it.
    fn compose(&mut self, ui: &Ui, text: &mut String, r: &mut CCursorRange, e: &ImeEvent, changed: &mut bool) -> Option<CCursor> {
        match e {
            // (sent without a word being composed, too: what is selected stays then)
            ImeEvent::Preedit { text: new, .. } | ImeEvent::Commit(new) if new.is_empty() && self.composing.is_none() => None,
            ImeEvent::Preedit { text: new, .. } | ImeEvent::Commit(new) if new == "\n" || new == "\r" => None,
            ImeEvent::Preedit { text: new, active_range_chars } if !new.is_empty() => {
                let start = CCursor { prefer_next_row: true, ..r.sorted_cursors()[0] };
                let end = self.replace(ui, text, r.as_sorted_char_range(), new);
                (*r, *changed) = (CCursorRange::two(start, end), true);
                self.composing = Some(active_range_chars.clone());
                None
            }
            ImeEvent::Preedit { text: new, .. } | ImeEvent::Commit(new) => Some(self.replace(ui, text, r.as_sorted_char_range(), new)),
            ImeEvent::DeleteSurrounding { before_chars, after_chars } => {
                let [min, max] = r.sorted_cursors();
                self.replace(ui, text, max.index..(max + *after_chars).index, "");
                let from = min - *before_chars;
                self.replace(ui, text, from.index..min.index, "");
                let gone = min.index.0 - from.index.0;
                (r.primary, r.secondary, *changed) = (r.primary - gone, r.secondary - gone, true);
                None
            }
            #[allow(deprecated)]
            ImeEvent::Enabled | ImeEvent::Disabled => None,
        }
    }

    /// The letter, word or line at a cursor.
    fn unit_at(&self, text: &str, unit: Unit, c: CCursor) -> CCursorRange {
        let line = self.line_of(c.index.0);
        let (from, t) = (self.lines[line].chr, self.slice(text, line..line + 1));
        match unit {
            Unit::Char => CCursorRange::one(c),
            Unit::Word if t.is_empty() => CCursorRange::one(c),
            Unit::Word => {
                let ends = [ccursor_previous_word(t, c - from), ccursor_next_word(t, c - from)];
                let [start, end] = ends.map(|c| CCursor::new(from + c.index.0));
                CCursorRange::two(start, end)
            }
            Unit::Line => CCursorRange::two(CCursor::new(from), CCursor::new(from + t.chars().count())),
        }
    }

    /// The selection from where the mouse began to where it is, by letters, words or lines.
    fn reach(&self, text: &str, unit: Unit, anchor: CCursorRange, c: CCursor) -> CCursorRange {
        let [from, to] = self.unit_at(text, unit, c).sorted_cursors();
        let [first, last] = anchor.sorted_cursors();
        if c.index < first.index {
            CCursorRange::two(last, from)
        } else if last.index < c.index || anchor.is_empty() {
            CCursorRange::two(first, to)
        } else {
            anchor
        }
    }

    /// The mouse's press or drag at cursor `c`. True when it did something.
    fn mouse(&mut self, ui: &Ui, text: &str, response: &Response, at: Pos2, c: CCursor) -> bool {
        let shift = ui.input(|i| i.modifiers.shift);
        if (response.double_clicked() || response.triple_clicked()) && !shift {
            let unit = if response.double_clicked() { Unit::Word } else { Unit::Line };
            self.cursor_is(Some(self.unit_at(text, unit, c)));
        } else if !response.sense.senses_drag() {
            return false;
        } else if response.hovered() && ui.input(|i| i.pointer.any_pressed()) {
            let unit = match select::presses(ui, at) {
                0 | 1 => Unit::Char,
                2 => Unit::Word,
                _ => Unit::Line,
            };
            let old = self.cursor.filter(|_| shift).map(|r| self.within(r));
            if let Some(old) = old {
                // what is selected reaches further; the word or line it began with stays in it
                let old_range = old.as_sorted_char_range();
                let anchor = self.held.map(|(_, a)| a).filter(|a| {
                    let a = a.as_sorted_char_range();
                    !a.is_empty() && old_range.start <= a.start && a.end <= old_range.end
                });
                let anchor = anchor.unwrap_or(CCursorRange::one(old.secondary));
                if unit == Unit::Char && anchor.is_empty() {
                    (self.held, self.cursor) = (None, Some(CCursorRange { primary: c, ..old }));
                } else {
                    (self.held, self.cursor) = (Some((unit, anchor)), Some(self.reach(text, unit, anchor, c)));
                }
            } else {
                let here = self.unit_at(text, unit, c);
                (self.held, self.cursor) = ((unit != Unit::Char).then_some((unit, here)), Some(here));
            }
        } else if ui.ctx().is_being_dragged(response.id) {
            if let Some((unit, anchor)) = self.held {
                self.cursor = Some(self.reach(text, unit, anchor, c));
            } else if let Some(r) = self.cursor {
                self.cursor_is(Some(CCursorRange { primary: c, ..self.within(r) }));
            }
        } else {
            return false;
        }
        true
    }

    /// The editor in `ui`, its scroll area.
    pub fn show(&mut self, ui: &mut Ui, text: &mut String, ask: &Ask<'_>) -> Shown {
        let (ctx, id) = (ui.ctx().clone(), ask.id);
        let (origin, clip, ppp) = (ui.min_rect().min, ui.clip_rect(), ui.pixels_per_point());
        let width = ui.available_width().max(ask.size.x);
        let wrap = if ask.wrap { width - 2.0 * MARGIN.x } else { f32::INFINITY };
        ui.fonts_mut(|f| {
            let look = Look::new(f, ask.font, wrap, ppp);
            let anew = self.look.as_ref() != Some(&look);
            self.look = Some(look);
            if anew || self.generation != Some(ask.generation) {
                self.follow(f, text, anew);
            }
        });
        (self.generation, self.color) = (Some(ask.generation), ask.pal.text);

        let mut changed = false;
        let focused = ctx.memory(|m| m.has_focus(id));
        if !focused {
            self.composing = None;
            self.cursor_is(self.cursor.map(|r| CCursorRange::one(r.primary)));
        }
        let set = ui.input(|i| {
            let value = |r: &ActionRequest| if let Some(ActionData::Value(v)) = &r.data { Some(v.to_string()) } else { None };
            i.accesskit_action_requests(id, Action::SetValue).filter_map(value).last()
        });
        if let Some(new) = set {
            let c = self.replace(ui, text, CharIndex(0)..CharIndex(self.all().chr), &new);
            self.cursor_is(Some(CCursorRange::one(c)));
            changed = true;
        }
        let before = self.cursor.map(|r| self.within(r));
        if focused {
            changed |= self.events(ui, text, id);
        }
        let moved = focused && before.is_some() && before != self.cursor;
        // (what the mouse does to it is told in the next frame: a press that went through something in front takes the keyboard away)
        let told = self.cursor.filter(|_| focused);

        let wide = if ask.wrap { width } else { self.widest + 2.0 * MARGIN.x };
        let (_, rect) = ui.allocate_space(vec2(wide, self.all().top as f32 + 2.0 * MARGIN.y).max(vec2(width, ask.size.y)));
        // (on a touch screen a finger scrolls until the text has the keyboard)
        let drags = focused || !ui.input(|i| i.has_touch_screen());
        let mut response = ui.interact(rect, id, if drags { Sense::click_and_drag() } else { Sense::click() });
        let corner = (rect.min + MARGIN).round_to_pixels(ppp);
        let cursor_at = |me: &Editor, text: &str, p: Pos2| me.cursor_at(ui, text, p.x - corner.x, (p.y - corner.y) as f64);

        let time = ui.input(|i| i.time);
        if let Some(p) = response.interact_pointer_pos() {
            if response.hovered() {
                ui.output_mut(|o| o.mutable_text_under_cursor = true);
            }
            let c = cursor_at(self, text, p);
            if self.mouse(ui, text, &response, p, c) || response.clicked() {
                let pressed = ui.input(|i| i.pointer.any_pressed());
                ctx.memory_mut(|m| {
                    m.request_focus(id);
                    if pressed {
                        m.interrupt_ime();
                    }
                });
                (self.composing, self.touched, self.bound_for) = (None, time, None);
            }
        }
        // the middle button pastes what was selected last, where it clicks
        let pasted = ui.input(|i| {
            let paste = |e: &Event| if let Event::MiddleClickPaste { pos, text } = e { Some((*pos, text.clone())) } else { None };
            i.events.iter().find_map(paste).filter(|_| response.contains_pointer())
        });
        if let Some((p, new)) = pasted {
            let c = cursor_at(self, text, p);
            let c = self.replace(ui, text, c.index..c.index, &new);
            self.cursor_is(Some(CCursorRange::one(c)));
            (self.composing, self.touched, changed) = (None, time, true);
            ctx.memory_mut(|m| {
                m.request_focus(id);
                m.interrupt_ime();
            });
            ctx.request_repaint();
        }
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
        }

        // the lines in view and half a view around it, so that a line's size is known before it is seen
        let above = (clip.top() - corner.y) as f64;
        let around = clip.height() as f64 / 2.0;
        let seen = self.line_at(above);
        let (first, last) = (self.line_at(above - around), self.line_at(above + clip.height() as f64 + around));
        let mut galley = {
            let from = self.lines[first].byte;
            let t = self.slice(text, first..last + 1);
            let a = ask.hits.partition_point(|m| m.bytes.end <= from);
            let b = a + ask.hits[a..].partition_point(|m| m.bytes.start < from + t.len());
            let hits = ask.hits[a..b].iter().enumerate().filter(|(_, m)| m.bytes.start >= from);
            let hits = hits.map(|(n, m)| (m.bytes.start - from..m.bytes.end - from, a + n == ask.current));
            let job = layout(t, ask.font, ask.pal, wrap, hits);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let was = self.lines[seen].top;
        self.learn(first, &galley);
        let rows = galley.rows.split_inclusive(|r| r.ends_with_newline);
        self.rows = (first, rows.map(|r| r.iter().map(|r| r.glyphs.len()).collect()).collect());
        self.shift = (self.lines[seen].top - was) as f32;
        if self.shift != 0.0 {
            ctx.request_repaint();
        }
        // (this frame everything stays where it was)
        let shift = self.shift;
        let y_of = |top: f64| (corner.y as f64 + top) as f32 - shift;
        let pos = egui::pos2(corner.x, y_of(self.lines[first].top)).round_to_pixels(ppp);

        let focused = ctx.memory(|m| m.has_focus(id));
        let cursor = self.cursor.map(|r| self.within(r));
        let painter = ui.painter_at(rect.shrink2(MARGIN).expand(1.0));
        let (from, to) = (self.lines[first].chr, self.lines[last].chr + self.slice(text, last..last + 1).chars().count());
        // a part of the text as cursors in the galley
        let part = |r: Range<CharIndex>| (r.start.0.clamp(from, to) - from, r.end.0.clamp(from, to) - from);
        if let Some(r) = cursor.filter(|_| focused && self.composing.is_none()) {
            let (a, b) = part(r.as_sorted_char_range());
            // (at a wrapped row's end or the next one's beginning, as the cursor is)
            let [start, end] = r.sorted_cursors();
            let selected = CCursorRange::two(CCursor { index: CharIndex(a), ..start }, CCursor { index: CharIndex(b), ..end });
            paint_text_selection(&mut galley, ui.visuals(), &selected, None);
        }
        painter.galley(pos, galley.clone(), ask.pal.text);

        // (egui's text box leaves the view alone when so much was taken away that the text ends above it)
        let goes = (moved || changed) && ui.is_rect_visible(rect.shrink2(MARGIN));
        if goes {
            self.touched = time;
        }
        if let Some(r) = cursor.filter(|_| focused) {
            let (top, at) = self.place(ui, text, r.primary);
            let at = at.translate(vec2(corner.x, y_of(top)));
            if goes {
                self.bound_for = Some((r.primary, None));
                ui.scroll_to_rect(at, None);
            }
            if ui.input(|i| i.focused) {
                let since = time - self.touched;
                match &self.composing {
                    None if clip.expand(at.height()).intersects(at) => paint_text_cursor(ui, &painter, at, since),
                    None => {}
                    Some(active) => {
                        let (a, b) = part(r.as_sorted_char_range());
                        let [start, end] = r.sorted_cursors();
                        let (a, b) = (CCursor { index: CharIndex(a), ..start }, CCursor { index: CharIndex(b), ..end });
                        let long = b.index.0 - a.index.0;
                        let marked = active.clone().map(|m| (a + m.start.min(long), a + m.end.min(long)));
                        let style = ui.visuals().ime_composition;
                        let (thick, thin) = (style.active_underline_stroke, style.inactive_underline_stroke);
                        match marked {
                            Some((c, d)) if c != d => {
                                underline(&painter, pos, &galley, a, c, thin);
                                underline(&painter, pos, &galley, c, d, thick);
                                underline(&painter, pos, &galley, d, b, thin);
                            }
                            _ => underline(&painter, pos, &galley, a, b, thin),
                        }
                        if let Some((c, _)) = marked.filter(|(c, d)| c == d) {
                            let letter = self.look.as_ref().map_or(0.0, |l| l.letter);
                            paint_text_cursor(ui, &painter, cursor_rect(&galley, &c, letter).translate(pos.to_vec2()), since);
                        }
                    }
                }
            }
            let to_global = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default();
            ui.output_mut(|o| {
                o.ime = Some(IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: to_global * rect.shrink2(MARGIN),
                    cursor_rect: to_global * at,
                    should_interrupt_composition: false,
                });
            });
        }
        if let Some(t) = ask.target {
            self.bound_for = Some((CCursor::new(t), Some(Align::Center)));
            self.bring(ui, text, corner.x, &y_of);
        } else if shift != 0.0 {
            self.bring(ui, text, corner.x, &y_of);
        }
        let offset = clip.top() - origin.y;
        if ui.input(|i| i.pointer.any_down() || i.smooth_scroll_delta() != Vec2::ZERO) || (offset == self.offset && shift == 0.0) {
            self.bound_for = self.bound_for.filter(|_| goes || ask.target.is_some());
        }
        self.offset = offset;

        // what is selected goes to the other programs' middle button once the mouse lets go
        let selection = self.cursor.filter(|r| !r.is_empty()).map(|r| self.within(r));
        if selection != self.reported && !ui.input(|i| i.pointer.any_down()) {
            self.reported = selection;
            if let Some(r) = selection {
                ctx.send_cmd(egui::OutputCommand::TextSelectionSettled(self.selected(text, &r).to_owned()));
            }
        }
        if changed {
            response.mark_changed();
            self.generation = None;
        }
        // (egui asks whether a text box has the keyboard by this)
        if TextEditState::load(&ctx, id).is_none() {
            TextEditState::default().store(&ctx, id);
        }
        self.tell_reader(&ctx, text, id, first, &galley, pos, &y_of);
        // (the marks are of the text before this frame's change, so one may be within a line: its share of the line's rows then)
        let row_of = |c: usize| {
            let l = &self.lines[self.line_of(c)];
            let row = self.look.as_ref().map_or(1.0, |l| l.row);
            let share = c.saturating_sub(l.chr) as f32 / l.chars.max(1) as f32;
            l.top + (row * (share.min(1.0) * (l.height / row - 0.5)).floor()) as f64
        };
        let ys = ask.marks.iter().map(|&c| y_of(row_of(c)) - origin.y).collect();
        Shown {
            response,
            cursor: told.filter(|_| focused).map(|r| [r.primary.index.0, r.secondary.index.0]),
            height: y_of(self.all().top) - origin.y,
            ys,
        }
    }

    /// The view sent (again) to where it is on its way to, whose place is known better now.
    fn bring(&self, ui: &Ui, text: &str, x: f32, y_of: &impl Fn(f64) -> f32) {
        if let Some((c, align)) = self.bound_for {
            let c = CCursor { index: c.index.min(CharIndex(self.all().chr)), ..c };
            let (top, at) = if align.is_some() {
                // (the character itself: a cursor is drawn a little taller)
                let line = self.line_of(c.index.0);
                let l = &self.lines[line];
                (l.top, self.plain(ui, text, line..line + 1).pos_from_cursor(c - l.chr))
            } else {
                self.place(ui, text, c)
            };
            ui.scroll_to_rect(at.translate(vec2(x, y_of(top))), align);
        }
    }

    /// How many letters each row of a line has, as a screen reader was told last: a line out of view is one row.
    fn rows_of(&self, line: usize) -> Vec<usize> {
        let l = &self.lines[line];
        let known = line.checked_sub(self.rows.0).and_then(|i| self.rows.1.get(i)).cloned();
        known.unwrap_or_else(|| vec![(l.chars as usize).saturating_sub(usize::from(line + 2 < self.lines.len()))])
    }

    /// How many text runs a row is: `newline` when it ends with one.
    fn runs(letters: usize, newline: bool) -> usize {
        (letters + usize::from(newline)).div_ceil(RUN).max(1)
    }

    /// A cursor as a place in the text runs.
    fn position_of(&self, id: Id, c: CCursor) -> accesskit::TextPosition {
        let line = self.line_of(c.index.0);
        let rows = self.rows_of(line);
        let (mut column, mut run) = (c.index.0 - self.lines[line].chr, 0);
        for (n, &letters) in rows.iter().enumerate() {
            let last = n + 1 == rows.len();
            if last || column < letters || (column == letters && !c.prefer_next_row) {
                break;
            }
            column -= letters;
            run += Self::runs(letters, false);
        }
        // (between two runs: the end of the first)
        let at = column.saturating_sub(1) / RUN;
        accesskit::TextPosition { node: id.with(line).with(run + at).accesskit_id(), character_index: column - at * RUN }
    }

    fn cursor_of(&self, id: Id, p: &accesskit::TextPosition) -> Option<CCursor> {
        for line in 0..self.lines.len() - 1 {
            let rows = self.rows_of(line);
            let (mut chr, mut run) = (self.lines[line].chr, 0);
            for (n, &letters) in rows.iter().enumerate() {
                let last = n + 1 == rows.len();
                for k in 0..Self::runs(letters, last && line + 2 < self.lines.len()) {
                    if id.with(line).with(run).accesskit_id() == p.node {
                        let column = k * RUN + p.character_index;
                        return Some(CCursor { index: CharIndex(chr + column), prefer_next_row: last || column != letters });
                    }
                    run += 1;
                }
                chr += letters;
            }
        }
        None
    }

    /// The text for a screen reader, if there is one: all of it, as egui's text box gives it, in runs of a row each. The places of
    /// the letters are told of the rows laid out (`galley`, at `pos`, from line `first` on); a line further away is one row.
    #[allow(clippy::too_many_arguments)]
    fn tell_reader(&self, ctx: &egui::Context, text: &str, id: Id, first: usize, galley: &Galley, pos: Pos2, y_of: &impl Fn(f64) -> f32) {
        let focused = ctx.memory(|m| m.has_focus(id));
        let told = ctx.accesskit_node_builder(id, |n| {
            n.set_role(accesskit::Role::MultilineTextInput);
            n.set_value(text);
            n.add_action(Action::SetValue);
            n.add_action(Action::ReplaceSelectedText);
            if let Some(r) = self.cursor.filter(|_| focused) {
                let r = self.within(r);
                n.set_text_selection(accesskit::TextSelection {
                    anchor: self.position_of(id, r.secondary),
                    focus: self.position_of(id, r.primary),
                });
            }
        });
        if told.is_none() {
            return;
        }
        let root = egui::accesskit_root_id();
        let others = ctx.accesskit_node_builder(root, |n| n.children().len()).unwrap_or(0);
        let mut ids = Vec::with_capacity(self.lines.len());
        let mut laid = galley.rows.iter();
        for (line, l) in self.lines[..self.lines.len() - 1].iter().enumerate() {
            let t = &text[l.byte..l.byte + l.bytes as usize];
            let rows = self.rows_of(line);
            let here = (first..first + self.rows.1.len()).contains(&line);
            let mut chars = t.chars();
            let mut run = 0;
            for (n, &letters) in rows.iter().enumerate() {
                let row = if here { laid.next() } else { None };
                let newline = n + 1 == rows.len() && t.ends_with('\n');
                let count = Self::runs(letters, newline);
                let bounds = match row {
                    Some(r) => r.rect_without_leading_space().translate(pos.to_vec2()),
                    None => Rect::from_min_size(egui::pos2(pos.x, y_of(l.top)), vec2(l.width, l.height)),
                };
                // (a word begins the line without being told of, a wrapped row not)
                let mut word_ended = n > 0;
                let mut left = letters + usize::from(newline);
                for k in 0..count {
                    let (mut value, mut lengths, mut words) = (String::new(), vec![], vec![]);
                    for c in chars.by_ref().take(left.min(RUN)) {
                        let word = is_word_char(c);
                        if word && word_ended {
                            words.push(lengths.len() as u8);
                        }
                        word_ended = !word;
                        value.push(c);
                        lengths.push(c.len_utf8() as u8);
                    }
                    left -= lengths.len();
                    let run_id = id.with(line).with(run);
                    ids.push(run_id.accesskit_id());
                    ctx.accesskit_node_builder(run_id, |node| {
                        node.set_role(accesskit::Role::TextRun);
                        node.set_text_direction(accesskit::TextDirection::LeftToRight);
                        if k > 0 {
                            node.set_previous_on_line(id.with(line).with(run - 1).accesskit_id());
                        }
                        if k + 1 < count {
                            node.set_next_on_line(id.with(line).with(run + 1).accesskit_id());
                        }
                        let mut bounds = bounds;
                        if let Some(r) = row {
                            let glyph = |i: usize| r.glyphs.get(k * RUN + i).map_or((r.size.x, 0.0), |g| (g.pos.x, g.advance_width));
                            let (x, _) = glyph(0);
                            let (xs, widths): (Vec<f32>, Vec<f32>) = (0..lengths.len()).map(glyph).map(|(at, w)| (at - x, w)).unzip();
                            if count > 1 {
                                let end = xs.last().zip(widths.last()).map_or(0.0, |(x, w)| x + w);
                                bounds = bounds.with_min_x(pos.x + r.pos.x + x).with_max_x(pos.x + r.pos.x + x + end);
                            }
                            node.set_character_positions(xs);
                            node.set_character_widths(widths);
                        }
                        let (x0, y0, x1, y1) = (bounds.min.x.into(), bounds.min.y.into(), bounds.max.x.into(), bounds.max.y.into());
                        node.set_bounds(accesskit::Rect { x0, y0, x1, y1 });
                        node.set_value(value);
                        node.set_character_lengths(lengths);
                        node.set_word_starts(words);
                    });
                    run += 1;
                }
            }
        }
        // egui puts what it does not know the place of under the window: these are the editor's
        ctx.accesskit_node_builder(root, |n| n.set_children(n.children()[..others].to_vec()));
        ctx.accesskit_node_builder(id, |n| n.set_children(ids));
    }
}

/// A line under the letters from `from` to `to`, in each of their rows.
fn underline(painter: &egui::Painter, pos: Pos2, galley: &Galley, from: CCursor, to: CCursor, stroke: egui::Stroke) {
    if from == to {
        return;
    }
    let (a, b) = (galley.layout_from_cursor(from), galley.layout_from_cursor(to));
    for (n, row) in galley.rows.iter().enumerate().take(b.row + 1).skip(a.row) {
        let left = if n == a.row { row.x_offset(a.column) } else { 0.0 };
        let right = if n == b.row { row.x_offset(b.column) } else { row.size.x };
        let y = row.pos.y + row.size.y;
        painter.line_segment([pos + vec2(left, y), pos + vec2(right, y)], stroke);
    }
}

/// `text` laid out in the font, wrapped at `width` (infinite: not wrapped), Find's matches (in bytes, whether it is the current
/// one) marked and the current one in the accent. A match the text no longer has (it changed this frame) is left out.
pub fn layout(text: &str, font: &FontId, pal: &Palette, width: f32, hits: impl Iterator<Item = (Range<usize>, bool)>) -> LayoutJob {
    let plain = TextFormat::simple(font.clone(), pal.text);
    let mut job = LayoutJob { text: text.to_owned(), keep_trailing_whitespace: true, ..Default::default() };
    job.wrap.max_width = width;
    let section = |r: Range<usize>, format| LayoutSection {
        leading_space: 0.0,
        wrap_indent: 0.0,
        byte_range: ByteIndex(r.start)..ByteIndex(r.end),
        format,
    };
    let mut at = 0;
    for (r, current) in hits {
        if r.start < at || r.end > text.len() || !text.is_char_boundary(r.start) || !text.is_char_boundary(r.end) {
            continue;
        }
        if r.start > at {
            job.sections.push(section(at..r.start, plain.clone()));
        }
        let format = if current {
            TextFormat { background: pal.accent, color: pal.on_accent(), ..plain.clone() }
        } else {
            TextFormat { background: pal.amber.gamma_multiply(0.45), ..plain.clone() }
        };
        job.sections.push(section(r.clone(), format));
        at = r.end;
    }
    if at < text.len() || job.sections.is_empty() {
        job.sections.push(section(at..text.len(), plain));
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Dice;

    impl Editor {
        pub fn learn_all(&mut self, f: &mut FontsView<'_>, text: &str) {
            let Some(look) = self.look.clone() else { return };
            for i in 0..self.lines.len() - 1 {
                let mut job = LayoutJob::simple(self.slice(text, i..i + 1).into(), look.font.clone(), self.color, look.wrap - 0.5);
                job.keep_trailing_whitespace = true;
                let size = f.layout_job(job).size();
                (self.lines[i].width, self.lines[i].height) = (size.x, size.y.round_to_pixels(look.ppp));
            }
            self.add_up(0);
        }
    }

    /// (no renderer here to take the font atlas)
    fn drop_atlas(mut out: egui::FullOutput) {
        out.textures_delta.clear();
    }

    /// After any change, made here or elsewhere, the pieces are the text, the change is told rightly, and the lines are the ones a
    /// new editor finds in it.
    #[test]
    fn the_pieces_and_the_lines_follow_any_change() {
        let words = ["a", "\n", "\n\n", "é", "🦊", "日本", "x\ny", " word word", "", "\r\n", "aaaa\naaaa\n"];
        let ctx = egui::Context::default();
        let font = FontId::new(15.0, egui::FontFamily::Proportional);
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|f| {
                let fresh = |f: &mut FontsView<'_>, text: &str| {
                    let mut e = Editor::new(text, None);
                    e.look = Some(Look::new(f, &font, 300.0, 1.0));
                    e.follow(f, text, true);
                    e
                };
                let mut dice = Dice(1);
                for start in ["", "a", "a\n", &"line é\n".repeat(4000), &"no newline 🦊 ".repeat(3000)] {
                    let mut text = start.to_string();
                    let mut e = fresh(f, &text);
                    for step in 0..400 {
                        let old = text.clone();
                        let mut ends = [0, 0].map(|_| text.floor_char_boundary(dice.roll(text.len() + 1)));
                        // (mostly near each other, often at the end)
                        match dice.roll(8) {
                            0 => {}
                            1 => ends = [text.len(), text.floor_char_boundary(text.len().saturating_sub(dice.roll(6)))],
                            _ => ends[1] = text.floor_char_boundary(ends[0] + dice.roll(12)),
                        }
                        let new: String = (0..dice.roll(4)).map(|_| *dice.pick(&words)).collect();
                        text.replace_range(ends[0].min(ends[1])..ends[0].max(ends[1]), &new);
                        match e.copy.clone().follow(&text) {
                            Some(c) => {
                                assert_eq!(text, [&old[..c.start], &text[c.start..c.new_end], &old[c.old_end..]].concat());
                            }
                            None => assert_eq!(old, text),
                        }
                        e.follow(f, &text, false);
                        assert!(e.copy.text() == text, "step {step}: the pieces");
                        assert!(e.copy == Pieces::of(&text), "the same text in other pieces is the same");
                        let lines = |e: &Editor| format!("{:?} {}", e.lines, e.widest);
                        assert!(lines(&e) == lines(&fresh(f, &text)), "step {step}: the lines of {:?}", &text[..text.len().min(80)]);
                        assert_eq!(e.lines.len() - 1, text.split('\n').count());
                    }
                    assert!(e.copy.0.iter().all(|p| p.len() <= 2 * PIECE), "a piece stays small");
                }
            });
        });
        drop_atlas(out);
    }

    /// A line's size as it is reckoned, without laying it out, is the one egui gives it, but for a row where the letters stand
    /// closer together than each alone.
    #[test]
    fn a_line_is_as_tall_as_reckoned() {
        let words = [
            "the",
            "early",
            "a.b",
            "well-known",
            "éà",
            "日本語の文章",
            "「はい」、",
            "🦊",
            "(and)",
            "\t",
            "  ",
            "https://a.example/b?d=e&f",
        ];
        let odd = (0..300).map(|n: usize| (0..n).map(|i| words[(i * i * 7 + n * 13 + i / 3) % words.len()]).collect::<Vec<_>>().join(" "));
        let prose = include_str!("../docs/FEATURES.md").split("\n\n").map(|p| p.replace('\n', " "));
        let (odd, prose): (Vec<String>, Vec<String>) = (odd.collect(), prose.collect());
        let ctx = egui::Context::default();
        let mut wrong = [0, 0];
        let out = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (k, lines) in [&odd, &prose].into_iter().enumerate() {
                for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                    for (line, wrap) in lines.iter().flat_map(|l| [300.0, 500.0, 900.0, f32::INFINITY].map(|w| (l, w))) {
                        let font = FontId::new(15.0, family.clone());
                        ui.fonts_mut(|f| {
                            let look = Look::new(f, &font, wrap, 1.0);
                            let size = look.reckon(f, line);
                            let mut job = LayoutJob::simple(line.clone(), font, Color32::WHITE, wrap);
                            job.keep_trailing_whitespace = true;
                            let off = ((f.layout_job(job).size().y - size.y) / look.row).round();
                            assert!(off.abs() <= (size.y / look.row / 5.0).max(1.0), "{off} rows more than reckoned at {wrap}: {line:?}");
                            wrong[k] += usize::from(off != 0.0);
                        });
                    }
                }
            }
        });
        drop_atlas(out);
        assert!(wrong[0] * 5 < odd.len() * 8 && wrong[1] * 50 < prose.len() * 8, "{wrong:?}");
    }
}
