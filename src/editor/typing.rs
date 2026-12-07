//! Typing, Enter, Tab, deletion and the clipboard: auto-indent, auto-closing pairs,
//! surround, type-over, and paste that distributes one line per cursor.

use std::ops::Range;

use super::buffer::{Bias, Edit, Mapper};
use super::doc::{Doc, Sel};
use super::history::Kind;
use super::wrap;

const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')];

pub(super) fn closer_of(open: char) -> Option<char> {
    PAIRS.iter().find(|p| p.0 == open).map(|p| p.1)
}

fn is_closer(c: char) -> bool {
    PAIRS.iter().any(|p| p.1 == c)
}

pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where a selection ends up after an edit, in terms of the mapper.
enum Place {
    /// A caret `add` bytes after where old position `base` maps to.
    Caret { base: usize, add: usize },
    /// The old range, still selected (surround).
    Range { start: usize, end: usize, reversed: bool },
}

impl Place {
    fn resolve(&self, m: &Mapper) -> Sel {
        match *self {
            Place::Caret { base, add } => Sel::caret(m.map(base, Bias::Before) + add),
            Place::Range { start, end, reversed } => {
                let (a, b) = (m.map(start, Bias::After), m.map(end, Bias::Before));
                if reversed { Sel::new(b, a) } else { Sel::new(a, b) }
            }
        }
    }
}

impl Doc {
    /// Text typed on the keyboard: a single bracket or quote may auto-close, surround the
    /// selection or step over a closer that auto-close inserted.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) if self.opts.auto_close => Some(c),
            _ => None,
        };
        let Some(c) = single else { return self.insert_with(text, kind_of(text)) };
        let (mut edits, mut places, mut closers) = (Vec::new(), Vec::new(), Vec::new());
        for (i, s) in self.sels().iter().enumerate() {
            let next = self.buf.char_at(s.end());
            if s.is_empty() && is_closer(c) && next == Some(c) && self.autoclosed.contains(&s.head) {
                places.push(Place::Caret { base: s.head, add: c.len_utf8() });
                closers.push((i, false));
            } else if let Some(close) = closer_of(c).filter(|_| !s.is_empty()) {
                edits.push(Edit::insert(s.start(), c));
                edits.push(Edit::insert(s.end(), close));
                places.push(Place::Range { start: s.start(), end: s.end(), reversed: s.head < s.anchor });
            } else if let Some(close) = closer_of(c).filter(|_| self.may_auto_close(c, s.head)) {
                edits.push(Edit::insert(s.head, format!("{c}{close}")));
                places.push(Place::Caret { base: s.head, add: c.len_utf8() });
                closers.push((i, true));
            } else {
                edits.push(Edit::new(s.range(), c));
                places.push(Place::Caret { base: s.start(), add: c.len_utf8() });
            }
        }
        let primary = self.primary_index();
        let stepped: Vec<usize> = closers.iter().filter(|c| !c.1).map(|c| self.sels()[c.0].head).collect();
        self.autoclosed.retain(|p| !stepped.contains(p));
        self.expand_stack.clear();
        self.occurrence = None;
        self.column = None;
        let mut new_sels = Vec::new();
        let changed = self.transact(kind_of(text), edits, |m, _| {
            new_sels = places.iter().map(|p| p.resolve(m)).collect();
            Some((new_sels.clone(), primary))
        });
        if !changed {
            self.put_sels(new_sels.clone(), primary);
        }
        for (i, opened) in closers {
            if opened && let Some(s) = new_sels.get(i) {
                self.autoclosed.push(s.head);
            }
        }
    }

    fn may_auto_close(&self, open: char, at: usize) -> bool {
        let next = self.buf.char_at(at);
        let room = next.is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';' | ':' | '.' | '>'));
        if closer_of(open) != Some(open) {
            return room;
        }
        // Quotes: not inside a word (don't) and not right after another quote.
        room && self.buf.char_before(at).is_none_or(|p| !is_word(p) && p != open)
    }

    /// Replaces every selection with `text` (no auto-close: IME commits, programmatic).
    pub fn insert_text(&mut self, text: &str) {
        self.insert_with(text, Kind::Other);
    }

    fn insert_with(&mut self, text: &str, kind: Kind) {
        self.end_gestures();
        let edits = self.sels().iter().map(|s| Edit::new(s.range(), text)).collect();
        let places: Vec<Place> = self.sels().iter().map(|s| Place::Caret { base: s.start(), add: text.len() }).collect();
        let primary = self.primary_index();
        self.transact(kind, edits, |m, _| Some((places.iter().map(|p| p.resolve(m)).collect(), primary)));
    }

    /// Enter: keeps the line's indentation, adds a level after an opening bracket (or a
    /// trailing `:` in Python / YAML) and puts a closing bracket on its own line.
    pub fn enter(&mut self) {
        self.end_gestures();
        let unit = self.opts.indent.unit();
        let (mut edits, mut places) = (Vec::new(), Vec::new());
        for s in self.sels() {
            let line = self.buf.line_of(s.start());
            let before = self.buf.slice(self.buf.line_start(line)..s.start());
            let indent = &before[..before.len() - before.trim_start_matches([' ', '\t']).len()];
            let last = before.trim_end().chars().next_back();
            let opens = last.is_some_and(|c| matches!(c, '{' | '[' | '(') || (c == ':' && self.opts.lang.colon_indent));
            let closes = last.and_then(closer_of).is_some_and(|close| self.buf.char_at(s.end()) == Some(close));
            let mut text = format!("\n{indent}");
            if opens {
                text.push_str(&unit);
            }
            let add = text.len();
            if opens && closes {
                text.push('\n');
                text.push_str(indent);
            }
            edits.push(Edit::new(s.range(), text));
            places.push(Place::Caret { base: s.start(), add });
        }
        let primary = self.primary_index();
        self.transact(Kind::Other, edits, |m, _| Some((places.iter().map(|p| p.resolve(m)).collect(), primary)));
    }

    /// Tab: indents the lines of a multi-line selection, else inserts up to the next
    /// indentation stop.
    pub fn tab(&mut self) {
        if self.sels().iter().any(|s| self.buf.line_of(s.start()) != self.buf.line_of(s.end())) {
            return self.indent_lines();
        }
        self.end_gestures();
        let (ind, tab) = (self.opts.indent, self.opts.tab_width);
        let (mut edits, mut places) = (Vec::new(), Vec::new());
        for s in self.sels() {
            let line = self.buf.line_of(s.start());
            let col = wrap::col_of(self.buf.line(line), s.start() - self.buf.line_start(line), tab);
            let width = ind.width.clamp(1, 16);
            let text = if ind.use_tabs { "\t".to_string() } else { " ".repeat(width - col % width) };
            places.push(Place::Caret { base: s.start(), add: text.len() });
            edits.push(Edit::new(s.range(), text));
        }
        let primary = self.primary_index();
        self.transact(Kind::Other, edits, |m, _| Some((places.iter().map(|p| p.resolve(m)).collect(), primary)));
    }

    /// Deletes what `range_of` returns for each cursor; carets land at the range starts.
    fn delete_with(&mut self, kind: Kind, range_of: impl Fn(&Doc, &Sel) -> Range<usize>) {
        let ranges: Vec<Range<usize>> = self.sels().iter().map(|s| if s.is_empty() { range_of(self, s) } else { s.range() }).collect();
        let primary = self.primary_index();
        let keep: Vec<usize> = self.autoclosed.clone();
        self.end_gestures();
        self.autoclosed = keep;
        let edits = ranges.iter().cloned().map(Edit::delete).collect();
        self.transact(kind, edits, |m, _| Some((ranges.iter().map(|r| Sel::caret(m.map(r.start, Bias::Before))).collect(), primary)));
        let carets: Vec<usize> = self.sels().iter().map(|s| s.head).collect();
        self.autoclosed.retain(|p| carets.contains(p));
    }

    /// Backspace: also removes an auto-inserted closer with its opener, and a whole
    /// indentation step inside leading spaces.
    pub fn backspace(&mut self) {
        self.delete_with(Kind::Backspace, |d, s| {
            let p = s.head;
            let before = d.buf.prev(p);
            if d.autoclosed.contains(&p) && d.buf.char_before(p).and_then(closer_of) == d.buf.char_at(p) && d.buf.char_at(p).is_some() {
                return before..d.buf.next(p);
            }
            let line_start = d.buf.line_start(d.buf.line_of(p));
            let lead = d.buf.slice(line_start..p);
            if !d.opts.indent.use_tabs && !lead.is_empty() && lead.bytes().all(|b| b == b' ') {
                let width = d.opts.indent.width.clamp(1, 16);
                return p - ((lead.len() - 1) % width + 1)..p;
            }
            before..p
        });
    }

    pub fn delete_forward(&mut self) {
        self.delete_with(Kind::Delete, |d, s| s.head..d.buf.next(s.head));
    }

    pub fn delete_word_left(&mut self) {
        self.delete_with(Kind::Other, |d, s| d.word_left(s.head)..s.head);
    }

    pub fn delete_word_right(&mut self) {
        self.delete_with(Kind::Other, |d, s| s.head..d.word_right(s.head));
    }

    pub fn delete_to_line_start(&mut self) {
        self.delete_with(Kind::Other, |d, s| d.buf.line_start(d.buf.line_of(s.head))..s.head);
    }

    pub fn delete_to_line_end(&mut self) {
        self.delete_with(Kind::Other, |d, s| s.head..d.buf.line_end(d.buf.line_of(s.head)));
    }

    /// Text for the clipboard and whether it is whole lines (copy with nothing selected
    /// takes each cursor's line; pasting that inserts above the current line).
    pub fn copy_text(&self) -> (String, bool) {
        if self.sels().iter().all(Sel::is_empty) {
            let mut lines: Vec<usize> = self.sels().iter().map(|s| self.buf.line_of(s.head)).collect();
            lines.dedup();
            return (lines.iter().map(|l| format!("{}\n", self.buf.line(*l))).collect(), true);
        }
        let parts: Vec<&str> = self.sels().iter().filter(|s| !s.is_empty()).map(|s| self.selected_text(s)).collect();
        (parts.join("\n"), false)
    }

    pub fn cut(&mut self) -> (String, bool) {
        let out = self.copy_text();
        if out.1 {
            self.delete_lines();
        } else {
            self.delete_with(Kind::Other, |_, s| s.range());
        }
        out
    }

    /// Paste. `whole_line` is true when the text is what a selection-less copy produced.
    pub fn paste(&mut self, text: &str, whole_line: bool) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if text.is_empty() {
            return;
        }
        self.end_gestures();
        let primary = self.primary_index();
        if whole_line && self.sels().iter().all(Sel::is_empty) {
            let mut starts: Vec<usize> = self.sels().iter().map(|s| self.buf.line_start(self.buf.line_of(s.head))).collect();
            starts.dedup();
            let edits = starts.into_iter().map(|at| Edit::insert(at, text.clone())).collect();
            self.transact(Kind::Other, edits, |_, _| None);
            return;
        }
        let lines: Vec<&str> = text.strip_suffix('\n').unwrap_or(&text).split('\n').collect();
        let per_cursor = self.sels().len() > 1 && lines.len() == self.sels().len();
        let piece = |i: usize| if per_cursor { lines[i] } else { text.as_str() };
        let edits = self.sels().iter().enumerate().map(|(i, s)| Edit::new(s.range(), piece(i))).collect();
        let places: Vec<Place> = self.sels().iter().enumerate().map(|(i, s)| Place::Caret { base: s.start(), add: piece(i).len() }).collect();
        self.transact(Kind::Other, edits, |m, _| Some((places.iter().map(|p| p.resolve(m)).collect(), primary)));
    }
}

fn kind_of(text: &str) -> Kind {
    if text.chars().all(char::is_whitespace) { Kind::TypeSpace } else { Kind::Type }
}
