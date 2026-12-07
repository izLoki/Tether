//! Selection commands: lines, words, occurrences (multi-cursor), expand / shrink and
//! bracket matching. Brackets and quotes are matched textually (there is no parser).

use std::ops::Range;

use super::doc::{Doc, Occurrence, Sel};
use super::find::Query;
use super::typing::is_word;

/// Bytes scanned each way when looking for a bracket.
const BRACKET_SCAN: usize = 200_000;
/// Cursors "select all occurrences" creates at most.
pub const MAX_CURSORS: usize = 10_000;

fn pair_of(b: u8) -> Option<(u8, bool)> {
    match b {
        b'(' => Some((b')', true)),
        b'[' => Some((b']', true)),
        b'{' => Some((b'}', true)),
        b')' => Some((b'(', false)),
        b']' => Some((b'[', false)),
        b'}' => Some((b'{', false)),
        _ => None,
    }
}

impl Doc {
    pub fn select_all(&mut self) {
        let len = self.buf.len();
        self.set_sels(vec![Sel::new(0, len)], 0);
    }

    /// Selects the whole line(s) of every cursor, newline included; again extends by a line.
    pub fn select_lines(&mut self) {
        let sels = self
            .sels()
            .iter()
            .map(|s| {
                let start = self.buf.line_start(self.buf.line_of(s.start()));
                Sel::new(start, self.buf.line_full_end(self.buf.line_of(s.end())))
            })
            .collect();
        let primary = self.primary_index();
        self.set_sels(sels, primary);
    }

    /// The word touching `pos` (before or after it).
    pub fn word_at(&self, pos: usize) -> Option<Range<usize>> {
        let line = self.buf.line_of(pos);
        let (ls, le) = (self.buf.line_start(line), self.buf.line_end(line));
        let before: usize = self.buf.slice(ls..pos).chars().rev().take_while(|c| is_word(*c)).map(char::len_utf8).sum();
        let after: usize = self.buf.slice(pos..le).chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum();
        (before + after > 0).then(|| pos - before..pos + after)
    }

    /// Ctrl+D: selects the word under each empty cursor; afterwards adds the next
    /// occurrence of the selected text as a new cursor.
    pub fn add_next_occurrence(&mut self) {
        self.next_occurrence(false);
    }

    /// Moves the selection added last to the next occurrence instead of keeping it.
    pub fn skip_occurrence(&mut self) {
        self.next_occurrence(true);
    }

    fn next_occurrence(&mut self, skip: bool) {
        if self.sels().iter().any(Sel::is_empty) {
            let sels: Vec<Sel> =
                self.sels().iter().map(|s| if s.is_empty() { self.word_at(s.head).map_or(*s, |w| Sel::new(w.start, w.end)) } else { *s }).collect();
            let primary = self.primary_index();
            self.set_sels(sels, primary);
            self.occurrence = Some(Occurrence { whole_word: true, last: self.primary_index() });
            return;
        }
        let occ = self.occurrence.unwrap_or(Occurrence { whole_word: false, last: self.primary_index() });
        let last = self.sels()[occ.last.min(self.sels().len() - 1)];
        let query = Query::literal(self.selected_text(&last), occ.whole_word || self.occurrence_case, occ.whole_word);
        let Ok(Some(matcher)) = query.compile() else { return };
        let taken = |r: &Range<usize>| self.sels().iter().any(|s| s.range() == *r);
        let mut from = last.end();
        let mut found = None;
        for _ in 0..=self.sels().len() {
            match matcher.next_from(self.text(), from) {
                Some(r) if !taken(&r) => {
                    found = Some(r);
                    break;
                }
                Some(r) => from = r.end,
                None => break,
            }
        }
        let Some(r) = found else { return };
        let mut sels = self.sels().to_vec();
        if skip {
            sels.remove(occ.last.min(sels.len() - 1));
        }
        sels.push(Sel::new(r.start, r.end));
        let primary = sels.len() - 1;
        self.set_sels(sels, primary);
        self.occurrence = Some(Occurrence { whole_word: occ.whole_word, last: self.primary_index() });
    }

    /// Selects every occurrence of the selection, or of the word under the cursor
    /// (`word_only`: always the whole word, matching case). Returns how many.
    pub fn select_all_occurrences(&mut self, word_only: bool) -> usize {
        let p = self.primary();
        let (range, word) = match self.word_at(p.head) {
            Some(w) if p.is_empty() || word_only => (w, true),
            _ if !p.is_empty() => (p.range(), self.occurrence.is_some_and(|o| o.whole_word)),
            _ => return 0,
        };
        let query = Query::literal(self.buf.slice(range.clone()), word || self.occurrence_case, word);
        let Ok(Some(matcher)) = query.compile() else { return 0 };
        let matches = matcher.find_all(self.text(), &[], MAX_CURSORS);
        self.select_ranges(&matches, range.start)
    }

    /// One selection per range; the primary is the one at or after `near`.
    pub fn select_ranges(&mut self, ranges: &[Range<usize>], near: usize) -> usize {
        if ranges.is_empty() {
            return 0;
        }
        let sels: Vec<Sel> = ranges.iter().take(MAX_CURSORS).map(|r| Sel::new(r.start, r.end)).collect();
        let primary = sels.iter().position(|s| s.end() >= near).unwrap_or(0);
        let n = sels.len();
        self.set_sels(sels, primary);
        n
    }

    // ---- brackets ------------------------------------------------------------------

    /// The bracket at or just before `pos` and its partner: `(bracket, partner)`.
    pub fn matching_bracket(&self, pos: usize) -> Option<(usize, usize)> {
        let bytes = self.text().as_bytes();
        let at = [Some(pos), pos.checked_sub(1)].into_iter().flatten().find(|p| bytes.get(*p).is_some_and(|b| pair_of(*b).is_some()))?;
        let (partner, forward) = pair_of(bytes[at])?;
        let mut depth = 0usize;
        if forward {
            for (i, b) in bytes.iter().enumerate().skip(at + 1).take(BRACKET_SCAN) {
                if *b == bytes[at] {
                    depth += 1;
                } else if *b == partner {
                    if depth == 0 {
                        return Some((at, i));
                    }
                    depth -= 1;
                }
            }
        } else {
            for i in (at.saturating_sub(BRACKET_SCAN)..at).rev() {
                if bytes[i] == bytes[at] {
                    depth += 1;
                } else if bytes[i] == partner {
                    if depth == 0 {
                        return Some((at, i));
                    }
                    depth -= 1;
                }
            }
        }
        None
    }

    /// The innermost bracket pair around `range`: positions of the opener and the closer.
    pub fn enclosing_brackets(&self, range: &Range<usize>) -> Option<(usize, usize)> {
        let bytes = self.text().as_bytes();
        let mut depth = 0usize;
        let mut open = None;
        for i in (range.start.saturating_sub(BRACKET_SCAN)..range.start).rev() {
            match pair_of(bytes[i]) {
                Some((_, false)) => depth += 1,
                Some((_, true)) if depth == 0 => {
                    open = Some(i);
                    break;
                }
                Some((_, true)) => depth -= 1,
                None => {}
            }
        }
        let open = open?;
        let (_, close) = self.matching_bracket(open).filter(|(b, _)| *b == open)?;
        (close >= range.end).then_some((open, close))
    }

    /// Jumps each cursor to the bracket matching the one next to it (or to the closer of
    /// the pair around it), staying on the same side of the bracket.
    pub fn jump_to_bracket(&mut self) {
        let sels = self
            .sels()
            .iter()
            .map(|s| {
                let p = s.head;
                let target = match self.matching_bracket(p) {
                    // Inside the pair stays inside, outside stays outside.
                    Some((b, m)) => Some(if p > b { m } else { m + 1 }),
                    None => self.enclosing_brackets(&(p..p)).map(|(_, close)| close),
                };
                target.map_or(*s, Sel::caret)
            })
            .collect();
        let primary = self.primary_index();
        self.set_sels(sels, primary);
    }

    // ---- expand / shrink -----------------------------------------------------------

    /// The quoted string on the line around `r`: `(inner, outer)` ranges.
    fn enclosing_quotes(&self, r: &Range<usize>) -> Option<(Range<usize>, Range<usize>)> {
        let line = self.buf.line_of(r.start);
        let (ls, le) = (self.buf.line_start(line), self.buf.line_end(line));
        if r.end > le {
            return None;
        }
        let mut open: Option<(char, usize)> = None;
        let mut chars = self.buf.slice(ls..le).char_indices();
        while let Some((i, c)) = chars.next() {
            let at = ls + i;
            match (open, c) {
                (_, '\\') => {
                    chars.next();
                }
                (None, '"' | '\'' | '`') => open = Some((c, at)),
                (Some((q, start)), c) if c == q => {
                    if start < r.start && r.end <= at {
                        return Some((start + 1..at, start..at + 1));
                    }
                    open = None;
                }
                _ => {}
            }
        }
        None
    }

    /// The next larger range around `r`: word, string, brackets, line, everything.
    fn grow(&self, r: &Range<usize>) -> Range<usize> {
        let mut candidates: Vec<Range<usize>> = Vec::new();
        candidates.extend(self.word_at(r.start));
        if let Some((inner, outer)) = self.enclosing_quotes(r) {
            candidates.extend([inner, outer]);
        }
        let mut around = r.clone();
        for _ in 0..64 {
            let Some((open, close)) = self.enclosing_brackets(&around) else { break };
            candidates.extend([open + 1..close, open..close + 1]);
            if open < r.start || close + 1 > r.end {
                break;
            }
            around = open..close + 1;
        }
        let (l0, l1) = (self.buf.line_of(r.start), self.buf.line_of(r.end));
        candidates.push(self.buf.line_start(l0) + self.indent_of(l0).len()..self.buf.line_end(l1));
        candidates.push(self.buf.line_start(l0)..self.buf.line_full_end(l1));
        candidates.push(0..self.buf.len());
        candidates.into_iter().filter(|c| c.start <= r.start && c.end >= r.end && c != r).min_by_key(|c| c.len()).unwrap_or_else(|| r.clone())
    }

    pub fn expand_selection(&mut self) {
        let before = self.cursors();
        let sels: Vec<Sel> = self
            .sels()
            .iter()
            .map(|s| {
                let g = self.grow(&s.range());
                Sel::new(g.start, g.end)
            })
            .collect();
        if sels == before.0 {
            return;
        }
        let mut stack = std::mem::take(&mut self.expand_stack);
        stack.push(before);
        let primary = self.primary_index();
        self.set_sels(sels, primary);
        self.expand_stack = stack;
    }

    pub fn shrink_selection(&mut self) {
        let mut stack = std::mem::take(&mut self.expand_stack);
        if let Some((sels, primary)) = stack.pop() {
            self.set_sels(sels, primary);
            self.expand_stack = stack;
        }
    }
}
