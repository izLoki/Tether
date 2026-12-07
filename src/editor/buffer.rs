//! Text storage: one `String` plus the byte offset of every line start.
//!
//! Positions everywhere in the editor model are byte offsets on char boundaries. The
//! editor refuses files above `remote_edit::MAX_EDITOR_BYTES` (10 MiB), so an edit is at
//! worst one `memmove` of that size plus a `memchr` re-scan of the tail (about a
//! millisecond); in exchange search and regex run on the text directly with no copy and
//! there is no char-index conversion anywhere. A rope would make edits `O(log n)` but
//! would need a contiguous copy of the text for every search.

use std::ops::Range;

/// Replace `range` (old coordinates) with `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

impl Edit {
    pub fn new(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }

    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self::new(at..at, text)
    }

    pub fn delete(range: Range<usize>) -> Self {
        Self::new(range, "")
    }
}

/// Which side of an insertion a position landing exactly on it moves to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bias {
    Before,
    After,
}

/// Maps positions of the text before a batch of edits to the text after it.
#[derive(Debug, Clone, Default)]
pub struct Mapper {
    /// (old start, old len, new len), sorted by old start.
    spans: Vec<(usize, usize, usize)>,
}

impl Mapper {
    pub fn new(edits: &[Edit]) -> Self {
        Self { spans: edits.iter().map(|e| (e.range.start, e.range.len(), e.text.len())).collect() }
    }

    pub fn map(&self, pos: usize, bias: Bias) -> usize {
        let mut delta = 0isize;
        for &(start, old, new) in &self.spans {
            if pos < start {
                break;
            }
            if pos <= start + old {
                let at = (start as isize + delta) as usize;
                // The ends of a replaced range lie outside it; only an insertion point or a
                // position strictly inside follows the bias.
                let after = if old > 0 && pos == start {
                    false
                } else if old > 0 && pos == start + old {
                    true
                } else {
                    bias == Bias::After
                };
                return if after { at + new } else { at };
            }
            delta += new as isize - old as isize;
        }
        (pos as isize + delta) as usize
    }

    /// New position of the start of edit `i`'s replacement text.
    pub fn new_start(&self, i: usize) -> usize {
        let delta: isize = self.spans[..i].iter().map(|&(_, old, new)| new as isize - old as isize).sum();
        (self.spans[i].0 as isize + delta) as usize
    }

    pub fn map_range(&self, r: &Range<usize>) -> Range<usize> {
        let start = self.map(r.start, Bias::After);
        start..self.map(r.end, Bias::Before).max(start)
    }
}

/// Sorts edits and merges the ones that overlap (two cursors deleting the same word).
pub fn normalize(mut edits: Vec<Edit>) -> Vec<Edit> {
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let mut out: Vec<Edit> = Vec::with_capacity(edits.len());
    for e in edits {
        match out.last_mut() {
            Some(last) if e.range.start < last.range.end || (e.range == last.range && e.range.is_empty() && e.text.is_empty()) => {
                last.range.end = last.range.end.max(e.range.end);
                last.text.push_str(&e.text);
            }
            _ => out.push(e),
        }
    }
    out.retain(|e| !(e.range.is_empty() && e.text.is_empty()));
    out
}

#[derive(Debug, Clone, Default)]
pub struct Buffer {
    text: String,
    /// Byte offset of the first char of each line; never empty.
    starts: Vec<usize>,
}

impl Buffer {
    pub fn new(text: String) -> Self {
        let mut b = Self { text, starts: vec![0] };
        b.reindex(0);
        b
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.starts[line.min(self.starts.len() - 1)]
    }

    /// End of the line, before its `\n`.
    pub fn line_end(&self, line: usize) -> usize {
        match self.starts.get(line + 1) {
            Some(next) => next - 1,
            None => self.text.len(),
        }
    }

    /// End of the line including its `\n` (the start of the next line).
    pub fn line_full_end(&self, line: usize) -> usize {
        self.starts.get(line + 1).copied().unwrap_or(self.text.len())
    }

    pub fn line(&self, line: usize) -> &str {
        &self.text[self.line_start(line)..self.line_end(line)]
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.starts.partition_point(|s| *s <= pos).saturating_sub(1)
    }

    pub fn slice(&self, r: Range<usize>) -> &str {
        &self.text[r]
    }

    /// `pos` clamped into the text and moved back onto a char boundary.
    pub fn clamp(&self, pos: usize) -> usize {
        let mut p = pos.min(self.text.len());
        while !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    pub fn char_at(&self, pos: usize) -> Option<char> {
        self.text.get(pos..)?.chars().next()
    }

    pub fn char_before(&self, pos: usize) -> Option<char> {
        self.text.get(..pos)?.chars().next_back()
    }

    pub fn next(&self, pos: usize) -> usize {
        self.char_at(pos).map_or(pos, |c| pos + c.len_utf8())
    }

    pub fn prev(&self, pos: usize) -> usize {
        self.char_before(pos).map_or(pos, |c| pos - c.len_utf8())
    }

    /// Applies sorted, non-overlapping edits. Returns the edits that undo them (in the
    /// new text's coordinates, sorted).
    pub fn apply(&mut self, edits: &[Edit]) -> Vec<Edit> {
        let Some(first) = edits.first() else { return Vec::new() };
        let first_line = self.line_of(first.range.start);
        let mapper = Mapper::new(edits);
        let inverse: Vec<Edit> = edits
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let at = mapper.new_start(i);
                Edit::new(at..at + e.text.len(), &self.text[e.range.clone()])
            })
            .collect();
        if let [e] = edits {
            self.text.replace_range(e.range.clone(), &e.text);
        } else {
            let grow: usize = edits.iter().map(|e| e.text.len()).sum();
            let mut out = String::with_capacity(self.text.len() + grow);
            let mut at = 0;
            for e in edits {
                out.push_str(&self.text[at..e.range.start]);
                out.push_str(&e.text);
                at = e.range.end;
            }
            out.push_str(&self.text[at..]);
            self.text = out;
        }
        self.reindex(first_line);
        inverse
    }

    /// Rebuilds the line index from `line` on.
    fn reindex(&mut self, line: usize) {
        self.starts.truncate(line + 1);
        let from = self.starts[line];
        self.starts.extend(memchr::memchr_iter(b'\n', &self.text.as_bytes()[from..]).map(|i| from + i + 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_indexed_and_reindexed_after_edits() {
        let mut b = Buffer::new("ab\ncd\n".into());
        assert_eq!(b.line_count(), 3);
        assert_eq!((b.line(0), b.line(1), b.line(2)), ("ab", "cd", ""));
        assert_eq!((b.line_of(0), b.line_of(2), b.line_of(3), b.line_of(6)), (0, 0, 1, 2));
        assert_eq!((b.line_end(1), b.line_full_end(1), b.line_full_end(2)), (5, 6, 6));
        let inv = b.apply(&[Edit::insert(1, "X\nY"), Edit::delete(3..5)]);
        assert_eq!(b.as_str(), "aX\nYb\n\n");
        assert_eq!(b.line_count(), 4);
        b.apply(&inv);
        assert_eq!(b.as_str(), "ab\ncd\n");
        assert_eq!(b.line_count(), 3);
    }

    #[test]
    fn positions_map_through_edits() {
        let edits = [Edit::new(2..4, "xyz"), Edit::insert(6, "!")];
        let m = Mapper::new(&edits);
        assert_eq!(m.map(1, Bias::After), 1);
        assert_eq!((m.map(2, Bias::Before), m.map(2, Bias::After), m.map(4, Bias::Before)), (2, 2, 5));
        assert_eq!((m.map(3, Bias::Before), m.map(3, Bias::After)), (2, 5));
        assert_eq!(m.map(5, Bias::Before), 6);
        assert_eq!((m.map(6, Bias::Before), m.map(6, Bias::After)), (7, 8));
        assert_eq!(m.map(9, Bias::Before), 11);
        assert_eq!(Mapper::new(&[Edit::delete(2..5)]).map(5, Bias::Before), 2);
    }

    #[test]
    fn overlapping_edits_merge() {
        let e = normalize(vec![Edit::delete(4..8), Edit::delete(2..6), Edit::insert(10, "a"), Edit::delete(3..3)]);
        assert_eq!(e, [Edit::delete(2..8), Edit::insert(10, "a")]);
    }

    #[test]
    fn char_steps_respect_utf8() {
        let b = Buffer::new("añb".into());
        assert_eq!((b.next(1), b.prev(3), b.clamp(2), b.clamp(99)), (3, 1, 1, 4));
        assert_eq!((b.char_at(1), b.char_before(1), b.char_at(4)), (Some('ñ'), Some('a'), None));
    }
}
