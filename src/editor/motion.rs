//! Cursor movement (every cursor moves), adding cursors above / below and column
//! (box) selection.

use super::doc::{BoxSel, Doc, Sel};
use super::typing::is_word;
use super::wrap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    /// First non-blank character, then column 0 (smart Home).
    Home,
    LineStart,
    LineEnd,
    DocStart,
    DocEnd,
    PageUp,
    PageDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if is_word(c) {
        Class::Word
    } else {
        Class::Punct
    }
}

impl Doc {
    /// Start of the word before `pos` (the end of the previous line at column 0).
    pub fn word_left(&self, pos: usize) -> usize {
        let start = self.buf.line_start(self.buf.line_of(pos));
        if pos == start {
            return self.buf.prev(pos);
        }
        let mut chars = self.buf.slice(start..pos).char_indices().rev().peekable();
        let mut at = pos;
        while let Some((i, _)) = chars.next_if(|(_, c)| c.is_whitespace()) {
            at = start + i;
        }
        if let Some(kind) = chars.peek().map(|(_, c)| class(*c)) {
            while let Some((i, _)) = chars.next_if(|(_, c)| class(*c) == kind) {
                at = start + i;
            }
        }
        at
    }

    /// End of the word after `pos` (the start of the next line at the end of a line).
    pub fn word_right(&self, pos: usize) -> usize {
        let end = self.buf.line_end(self.buf.line_of(pos));
        if pos == end {
            return self.buf.next(pos);
        }
        let mut chars = self.buf.slice(pos..end).char_indices().peekable();
        let mut at = pos;
        while let Some((i, c)) = chars.next_if(|(_, c)| c.is_whitespace()) {
            at = pos + i + c.len_utf8();
        }
        if let Some(kind) = chars.peek().map(|(_, c)| class(*c)) {
            while let Some((i, c)) = chars.next_if(|(_, c)| class(*c) == kind) {
                at = pos + i + c.len_utf8();
            }
        }
        at
    }

    /// Byte offsets (in the line) where each visual row of `line` starts.
    fn rows(&self, line: usize) -> Vec<usize> {
        match self.view.wrap_cols {
            Some(cols) => wrap::wrap_starts(self.buf.line(line), cols, self.opts.tab_width),
            None => vec![0],
        }
    }

    /// One visual row up or down from `pos`, aiming for display column `goal`.
    /// Returns the new position and the goal column to keep.
    pub fn vertical(&self, pos: usize, goal: Option<usize>, down: bool) -> (usize, usize) {
        let tab = self.opts.tab_width;
        let line = self.buf.line_of(pos);
        let (start, text) = (self.buf.line_start(line), self.buf.line(line));
        let rows = self.rows(line);
        let row = wrap::row_of(&rows, pos - start);
        let row_end = |rows: &[usize], r: usize, len: usize| rows.get(r + 1).copied().unwrap_or(len);
        let col = goal.unwrap_or_else(|| wrap::col_of(&text[rows[row]..], pos - start - rows[row], tab));
        let (line2, rows2, row2) = if down && row + 1 < rows.len() {
            (line, rows, row + 1)
        } else if !down && row > 0 {
            (line, rows, row - 1)
        } else if down && line + 1 < self.buf.line_count() {
            (line + 1, self.rows(line + 1), 0)
        } else if !down && line > 0 {
            let r = self.rows(line - 1);
            let last = r.len() - 1;
            (line - 1, r, last)
        } else {
            return (if down { self.buf.len() } else { 0 }, col);
        };
        let (start2, text2) = (self.buf.line_start(line2), self.buf.line(line2));
        let (a, b) = (rows2[row2], row_end(&rows2, row2, text2.len()));
        let mut at = a + wrap::byte_at_col(&text2[a..b], col, tab);
        // The end of a wrapped row is the start of the next one: stay on this row.
        if at == b && row2 + 1 < rows2.len() && at > a {
            at = self.buf.prev(start2 + at) - start2;
        }
        (start2 + at, col)
    }

    fn target(&self, from: usize, goal: Option<usize>, m: Motion) -> (usize, Option<usize>) {
        let line = self.buf.line_of(from);
        match m {
            Motion::Left => (self.buf.prev(from), None),
            Motion::Right => (self.buf.next(from), None),
            Motion::WordLeft => (self.word_left(from), None),
            Motion::WordRight => (self.word_right(from), None),
            Motion::Home => {
                let start = self.buf.line_start(line);
                let first = start + self.indent_of(line).len();
                (if from == first { start } else { first }, None)
            }
            Motion::LineStart => (self.buf.line_start(line), None),
            Motion::LineEnd => (self.buf.line_end(line), None),
            Motion::DocStart => (0, None),
            Motion::DocEnd => (self.buf.len(), None),
            Motion::Up | Motion::Down => {
                let (p, g) = self.vertical(from, goal, m == Motion::Down);
                (p, Some(g))
            }
            Motion::PageUp | Motion::PageDown => {
                let (mut p, mut g) = (from, goal);
                for _ in 0..self.view.page_rows.max(1) {
                    let (np, ng) = self.vertical(p, g, m == Motion::PageDown);
                    (p, g) = (np, Some(ng));
                }
                (p, g)
            }
        }
    }

    /// Moves every cursor; `extend` keeps the anchors (Shift).
    pub fn move_by(&mut self, m: Motion, extend: bool) {
        let sels = self
            .sels()
            .iter()
            .map(|s| {
                if !extend && !s.is_empty() {
                    match m {
                        Motion::Left => return Sel::caret(s.start()),
                        Motion::Right => return Sel::caret(s.end()),
                        _ => {}
                    }
                }
                let from = match m {
                    Motion::Up | Motion::PageUp if !extend => s.start(),
                    Motion::Down | Motion::PageDown if !extend => s.end(),
                    _ => s.head,
                };
                let (head, goal) = self.target(from, s.goal, m);
                Sel { anchor: if extend { s.anchor } else { head }, head, goal }
            })
            .collect();
        let primary = self.primary_index();
        self.set_sels(sels, primary);
    }

    /// Adds a cursor on the row above / below every cursor.
    pub fn add_cursor_vertical(&mut self, down: bool) {
        let mut sels = Vec::with_capacity(self.sels().len() * 2);
        for s in self.sels() {
            let (at, goal) = self.vertical(s.head, s.goal, down);
            sels.push(Sel { goal: Some(goal), ..*s });
            // The first / last row cannot move further: `vertical` returns the text edge.
            let edge = if down { self.buf.line_of(s.head) + 1 >= self.buf.line_count() } else { self.buf.line_of(s.head) == 0 };
            if !(edge && self.view.wrap_cols.is_none()) && at != s.head {
                sels.push(Sel { anchor: at, head: at, goal: Some(goal) });
            }
        }
        sels.sort_by_key(Sel::start);
        let primary = if down { sels.len() - 1 } else { 0 };
        self.set_sels(sels, primary);
    }

    /// Sets a column selection: one selection per line of the box.
    pub fn set_box(&mut self, b: BoxSel) {
        let tab = self.opts.tab_width;
        let last = self.buf.line_count() - 1;
        let (l0, l1) = (b.anchor.0.min(b.head.0).min(last), b.anchor.0.max(b.head.0).min(last));
        let (left, wide) = (b.anchor.1.min(b.head.1), b.anchor.1 != b.head.1);
        let mut sels = Vec::new();
        let mut primary = 0;
        for line in l0..=l1 {
            let (start, text) = (self.buf.line_start(line), self.buf.line(line));
            let is_head = line == b.head.0.min(last);
            if wide && wrap::width(text, tab) < left && !is_head {
                continue;
            }
            if is_head {
                primary = sels.len();
            }
            sels.push(Sel::new(start + wrap::byte_at_col(text, b.anchor.1, tab), start + wrap::byte_at_col(text, b.head.1, tab)));
        }
        self.set_sels(sels, primary);
        self.column = Some(b);
    }

    /// The box a column selection continues from: the current one, else the primary cursor.
    pub fn box_origin(&self) -> BoxSel {
        self.column.unwrap_or_else(|| {
            let (tab, p) = (self.opts.tab_width, self.primary());
            let at = |pos: usize| {
                let line = self.buf.line_of(pos);
                (line, wrap::col_of(self.buf.line(line), pos - self.buf.line_start(line), tab))
            };
            BoxSel { anchor: at(p.anchor), head: at(p.head) }
        })
    }

    /// Grows / shrinks the column selection by one row or column.
    pub fn column_select(&mut self, dir: Dir) {
        let mut b = self.box_origin();
        match dir {
            Dir::Left => b.head.1 = b.head.1.saturating_sub(1),
            Dir::Right => b.head.1 += 1,
            Dir::Up => b.head.0 = b.head.0.saturating_sub(1),
            Dir::Down => b.head.0 = (b.head.0 + 1).min(self.buf.line_count() - 1),
        }
        self.set_box(b);
    }
}
