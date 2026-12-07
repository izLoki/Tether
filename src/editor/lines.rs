//! Line commands: move / copy / delete lines, insert a line, indent, comments, join,
//! sort, trim and case. Each is one undo step and works on every cursor.

use std::collections::BTreeSet;
use std::ops::Range;

use super::buffer::{Bias, Edit};
use super::doc::{Doc, Sel};
use super::history::Kind;

const WS: [char; 2] = [' ', '\t'];

impl Doc {
    /// Index of the block (from `line_blocks`) holding `line`.
    fn block_of(blocks: &[(usize, usize)], line: usize) -> usize {
        blocks.partition_point(|b| b.1 < line).min(blocks.len().saturating_sub(1))
    }

    /// Moves the selected lines one line up or down.
    pub fn move_lines(&mut self, down: bool) {
        self.end_gestures();
        let blocks = self.line_blocks();
        let last = self.buf.line_count() - 1;
        let mut edits = Vec::new();
        // Bytes each block's selections shift by (0 when the block cannot move).
        let mut shifts = vec![0isize; blocks.len()];
        for (i, &(a, b)) in blocks.iter().enumerate() {
            let block = self.buf.slice(self.buf.line_start(a)..self.buf.line_end(b));
            if down && b < last {
                let other = self.buf.line(b + 1);
                edits.push(Edit::new(self.buf.line_start(a)..self.buf.line_end(b + 1), format!("{other}\n{block}")));
                shifts[i] = other.len() as isize + 1;
            } else if !down && a > 0 {
                let other = self.buf.line(a - 1);
                edits.push(Edit::new(self.buf.line_start(a - 1)..self.buf.line_end(b), format!("{block}\n{other}")));
                shifts[i] = -(other.len() as isize + 1);
            }
        }
        // A block moved to the end of the text leaves its newline behind: clamp.
        let (sels, primary) = self.shifted(&blocks, &shifts);
        let len = self.buf.len();
        let sels = sels.iter().map(|s| Sel::new(s.anchor.min(len), s.head.min(len))).collect();
        self.transact(Kind::Other, edits, |_, _| Some((sels, primary)));
    }

    /// The selections with each block's shift applied.
    fn shifted(&self, blocks: &[(usize, usize)], shifts: &[isize]) -> (Vec<Sel>, usize) {
        let sels = self
            .sels()
            .iter()
            .map(|s| {
                let d = shifts[Self::block_of(blocks, self.buf.line_of(s.start()))];
                Sel::new((s.anchor as isize + d) as usize, (s.head as isize + d) as usize)
            })
            .collect();
        (sels, self.primary_index())
    }

    /// Duplicates the selected lines; the cursors end on the lower copy (`down`) or stay
    /// on the upper one.
    pub fn copy_lines(&mut self, down: bool) {
        self.end_gestures();
        let blocks = self.line_blocks();
        let mut edits = Vec::new();
        let mut shifts = Vec::with_capacity(blocks.len());
        let mut total = 0isize;
        for &(a, b) in &blocks {
            let block = self.buf.slice(self.buf.line_start(a)..self.buf.line_end(b));
            let grow = block.len() as isize + 1;
            if down {
                edits.push(Edit::insert(self.buf.line_start(a), format!("{block}\n")));
                total += grow;
                shifts.push(total);
            } else {
                edits.push(Edit::insert(self.buf.line_end(b), format!("\n{block}")));
                shifts.push(total);
                total += grow;
            }
        }
        let moved = self.shifted(&blocks, &shifts);
        self.transact(Kind::Other, edits, |_, _| Some(moved));
    }

    /// Deletes the lines of every cursor; each cursor keeps its column on the line that
    /// takes their place.
    pub fn delete_lines(&mut self) {
        self.end_gestures();
        let blocks = self.line_blocks();
        let count = self.buf.line_count();
        let mut edits = Vec::new();
        let mut carets = Vec::new();
        for &(a, b) in &blocks {
            let range = if b + 1 < count {
                self.buf.line_start(a)..self.buf.line_start(b + 1)
            } else if a > 0 {
                self.buf.line_end(a - 1)..self.buf.len()
            } else {
                0..self.buf.len()
            };
            let head = self.sels().iter().find(|s| (a..=b).contains(&self.buf.line_of(s.start()))).map_or(range.start, |s| s.head);
            carets.push((range.start, head - self.buf.line_start(self.buf.line_of(head))));
            edits.push(Edit::delete(range));
        }
        let primary = Self::block_of(&blocks, self.buf.line_of(self.primary().start()));
        self.transact(Kind::Other, edits, |m, buf| {
            let sels = carets
                .iter()
                .map(|&(base, col)| {
                    let line = buf.line_of(m.map(base, Bias::Before));
                    Sel::caret(buf.clamp(buf.line_start(line) + col.min(buf.line(line).len())))
                })
                .collect();
            Some((sels, primary))
        });
    }

    /// Opens an empty, indented line below (or above) each cursor and moves there.
    pub fn insert_line(&mut self, above: bool) {
        self.end_gestures();
        let unit = self.opts.indent.unit();
        let lines: BTreeSet<usize> = self.sels().iter().map(|s| self.buf.line_of(s.head)).collect();
        let primary_line = self.buf.line_of(self.primary().head);
        let primary = lines.iter().position(|l| *l == primary_line).unwrap_or(0);
        let mut edits = Vec::new();
        let mut places = Vec::new();
        for &line in &lines {
            let mut indent = self.indent_of(line).to_string();
            if above {
                let at = self.buf.line_start(line);
                places.push((at, indent.len()));
                edits.push(Edit::insert(at, format!("{indent}\n")));
            } else {
                let last = self.buf.line(line).trim_end().chars().next_back();
                if last.is_some_and(|c| matches!(c, '{' | '[' | '(') || (c == ':' && self.opts.lang.colon_indent)) {
                    indent.push_str(&unit);
                }
                let at = self.buf.line_end(line);
                places.push((at, indent.len() + 1));
                edits.push(Edit::insert(at, format!("\n{indent}")));
            }
        }
        self.transact(Kind::Other, edits, |m, _| Some((places.iter().map(|&(at, add)| Sel::caret(m.map(at, Bias::Before) + add)).collect(), primary)));
    }

    /// Every line the selections touch.
    fn block_lines(&self) -> Vec<usize> {
        self.line_blocks().into_iter().flat_map(|(a, b)| a..=b).collect()
    }

    pub fn indent_lines(&mut self) {
        self.end_gestures();
        let unit = self.opts.indent.unit();
        let edits =
            self.block_lines().into_iter().filter(|l| !self.buf.line(*l).is_empty()).map(|l| Edit::insert(self.buf.line_start(l), unit.clone())).collect();
        self.transact(Kind::Other, edits, |_, _| None);
    }

    pub fn outdent_lines(&mut self) {
        self.end_gestures();
        let width = self.opts.indent.width.clamp(1, 16);
        let edits = self
            .block_lines()
            .into_iter()
            .filter_map(|l| {
                let text = self.buf.line(l);
                let n = if text.starts_with('\t') { 1 } else { text.bytes().take(width).take_while(|b| *b == b' ').count() };
                let start = self.buf.line_start(l);
                (n > 0).then(|| Edit::delete(start..start + n))
            })
            .collect();
        self.transact(Kind::Other, edits, |_, _| None);
    }

    /// Comments or uncomments the selected lines with the language's line comment (or
    /// its block comment around each line when it has no line comment).
    pub fn toggle_line_comment(&mut self) {
        self.end_gestures();
        let lang = self.opts.lang;
        let (open, close) = match (lang.line_comment, lang.block_comment) {
            (Some(t), _) => (t, ""),
            (None, Some((o, c))) => (o, c),
            (None, None) => ("#", ""),
        };
        let lines = self.block_lines();
        let content: Vec<usize> = lines.iter().copied().filter(|l| !self.buf.line(*l).trim().is_empty()).collect();
        let mut edits = Vec::new();
        let mut closes: Vec<usize> = Vec::new();
        if content.is_empty() {
            for &l in &lines {
                let close = if close.is_empty() { String::new() } else { format!(" {close}") };
                edits.push(Edit::insert(self.buf.line_end(l), format!("{open} {close}")));
            }
            let lens = (open.len() + 1, lines.len());
            let primary = self.primary_index();
            let ends: Vec<usize> = lines.iter().map(|l| self.buf.line_end(*l)).collect();
            self.transact(Kind::Other, edits, |m, _| {
                Some((ends.iter().map(|e| Sel::caret(m.map(*e, Bias::Before) + lens.0)).collect(), primary.min(lens.1 - 1)))
            });
            return;
        }
        let is_commented = |l: usize| {
            let t = self.buf.line(l).trim();
            t.starts_with(open) && t.ends_with(close)
        };
        if content.iter().all(|l| is_commented(*l)) {
            for &l in &content {
                let (start, text) = (self.buf.line_start(l), self.buf.line(l));
                let at = start + self.indent_of(l).len();
                let space = usize::from(text[at - start + open.len()..].starts_with(' '));
                edits.push(Edit::delete(at..at + open.len() + space));
                if !close.is_empty() {
                    let end = start + text.trim_end().len();
                    let body = &text[..end - start - close.len()];
                    let space = usize::from(body.ends_with(' ') && end - close.len() > at + open.len() + space);
                    edits.push(Edit::delete(end - close.len() - space..end));
                }
            }
        } else {
            let col = content.iter().map(|l| self.indent_of(*l).len()).min().unwrap_or(0);
            for &l in &content {
                let (start, text) = (self.buf.line_start(l), self.buf.line(l));
                edits.push(Edit::insert(start + col, format!("{open} ")));
                if !close.is_empty() {
                    closes.push(start + text.trim_end().len());
                    edits.push(Edit::insert(start + text.trim_end().len(), format!(" {close}")));
                }
            }
        }
        if closes.is_empty() {
            self.transact(Kind::Other, edits, |_, _| None);
            return;
        }
        // A cursor at the end of the line stays inside the comment.
        let (sels, primary) = (self.sels().to_vec(), self.primary_index());
        self.transact(Kind::Other, edits, |m, _| {
            let at = |p: usize| m.map(p, if closes.contains(&p) { Bias::Before } else { Bias::After });
            Some((sels.iter().map(|s| Sel::new(at(s.anchor), at(s.head))).collect(), primary))
        });
    }

    /// Wraps each selection (or the cursor's line) in the block comment, or removes it.
    pub fn toggle_block_comment(&mut self) {
        let Some((open, close)) = self.opts.lang.block_comment else { return self.toggle_line_comment() };
        self.end_gestures();
        let mut edits = Vec::new();
        for s in self.sels() {
            let r: Range<usize> = if s.is_empty() {
                let l = self.buf.line_of(s.head);
                self.buf.line_start(l) + self.indent_of(l).len()..self.buf.line_start(l) + self.buf.line(l).trim_end().len()
            } else {
                s.range()
            };
            let r = r.start..r.end.max(r.start);
            let text = self.buf.slice(r.clone());
            let (lead, trail) = (text.len() - text.trim_start().len(), text.len() - text.trim_end().len());
            let inner = text.trim();
            let (before, after) = (self.buf.slice(0..r.start), self.buf.slice(r.end..self.buf.len()));
            if inner.len() >= open.len() + close.len() && inner.starts_with(open) && inner.ends_with(close) {
                let a = r.start + lead;
                let b = r.end - trail;
                let sp_a = usize::from(inner[open.len()..].starts_with(' '));
                let sp_b = usize::from(inner[..inner.len() - close.len()].ends_with(' ') && b - close.len() > a + open.len() + sp_a);
                edits.push(Edit::delete(a..a + open.len() + sp_a));
                edits.push(Edit::delete(b - close.len() - sp_b..b));
            } else if before.trim_end_matches(' ').ends_with(open) && after.trim_start_matches(' ').starts_with(close) {
                let a = before.trim_end_matches(' ').len() - open.len();
                let pad = before.len() - before.trim_end_matches(' ').len();
                edits.push(Edit::delete(a..a + open.len() + pad.min(1)));
                let lead = after.len() - after.trim_start_matches(' ').len();
                edits.push(Edit::delete(r.end + lead - lead.min(1)..r.end + lead + close.len()));
            } else {
                edits.push(Edit::insert(r.start, format!("{open} ")));
                edits.push(Edit::insert(r.end, format!(" {close}")));
            }
        }
        self.transact(Kind::Other, edits, |_, _| None);
    }

    /// Joins each cursor's line with the next one (or all the lines of a selection),
    /// leaving one space between them.
    pub fn join_lines(&mut self) {
        self.end_gestures();
        let last = self.buf.line_count() - 1;
        let mut joins = BTreeSet::new();
        for s in self.sels() {
            let (a, b) = (self.buf.line_of(s.start()), self.buf.line_of(s.end()));
            joins.extend(a..b.max(a + 1).min(last));
        }
        let mut edits = Vec::new();
        for &l in &joins {
            let (this, next) = (self.buf.line(l), self.buf.line(l + 1));
            let from = self.buf.line_start(l) + this.trim_end_matches(WS).len();
            let to = self.buf.line_start(l + 1) + self.indent_of(l + 1).len();
            let glue = if this.trim().is_empty() || next.trim().is_empty() { "" } else { " " };
            edits.push(Edit::new(from..to, glue));
        }
        let primary = self.primary_index();
        let old = self.sels().to_vec();
        let first_join: Vec<Option<usize>> = old
            .iter()
            .map(|s| {
                let l = self.buf.line_of(s.start());
                (s.is_empty() && joins.contains(&l)).then(|| self.buf.line_start(l) + self.buf.line(l).trim_end_matches(WS).len())
            })
            .collect();
        self.transact(Kind::Other, edits, |m, _| {
            let sels =
                old.iter().zip(&first_join).map(|(s, j)| j.map_or_else(|| super::doc::map_sel(s, m), |at| Sel::caret(m.map(at, Bias::Before)))).collect();
            Some((sels, primary))
        });
    }

    /// Sorts the selected lines (the whole file when the selection is on one line).
    pub fn sort_lines(&mut self, descending: bool) {
        self.end_gestures();
        let p = self.primary();
        let (mut a, mut b) = (self.buf.line_of(p.start()), self.buf.line_of(p.end()));
        if b > a && p.end() == self.buf.line_start(b) {
            b -= 1;
        }
        if a == b {
            (a, b) = (0, self.buf.line_count() - 1);
            if b > 0 && self.buf.line(b).is_empty() {
                b -= 1;
            }
        }
        let range = self.buf.line_start(a)..self.buf.line_end(b);
        let mut lines: Vec<&str> = self.buf.slice(range.clone()).split('\n').collect();
        lines.sort_by(|x, y| x.to_lowercase().cmp(&y.to_lowercase()).then_with(|| x.cmp(y)));
        if descending {
            lines.reverse();
        }
        let sorted = lines.join("\n");
        if sorted != self.buf.slice(range.clone()) {
            self.replace_and_select(range, &sorted);
        }
    }

    pub fn trim_trailing_whitespace(&mut self) {
        self.end_gestures();
        let edits = (0..self.buf.line_count())
            .filter_map(|l| {
                let text = self.buf.line(l);
                let keep = text.trim_end_matches(WS).len();
                (keep < text.len()).then(|| Edit::delete(self.buf.line_start(l) + keep..self.buf.line_end(l)))
            })
            .collect();
        self.transact(Kind::Other, edits, |_, _| None);
    }

    /// Upper- or lower-cases each selection (the word under an empty cursor).
    pub fn transform_case(&mut self, upper: bool) {
        self.end_gestures();
        let edits = self
            .sels()
            .iter()
            .filter_map(|s| if s.is_empty() { self.word_at(s.head) } else { Some(s.range()) })
            .map(|r| {
                let text = self.buf.slice(r.clone());
                Edit::new(r, if upper { text.to_uppercase() } else { text.to_lowercase() })
            })
            .collect();
        self.transact(Kind::Other, edits, |_, _| None);
    }
}
