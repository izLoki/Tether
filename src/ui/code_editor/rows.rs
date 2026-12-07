//! Visual rows: which line (and which part of it, with soft wrap) each row of the editor
//! shows, and the mapping between buffer bytes and the characters of the drawn text
//! (tabs are drawn as spaces up to the next tab stop).

use std::ops::Range;

use crate::editor::{Doc, wrap};

/// A line longer than this forces soft wrap (one huge row cannot be laid out per frame).
pub const LONG_LINE: usize = 10_000;

/// One visual row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub line: usize,
    /// Bytes of the buffer shown on the row.
    pub range: Range<usize>,
    /// First row of its line (the one that gets the line number).
    pub first: bool,
}

#[derive(Default)]
pub struct RowMap {
    key: Option<(u64, Option<usize>, usize)>,
    /// With soft wrap: the first visual row of each line.
    first_row: Vec<u32>,
    total: usize,
    /// Byte length of the longest line.
    pub max_len: usize,
}

impl RowMap {
    /// Recomputes the map when the text, the wrap width or the tab size changed.
    pub fn update(&mut self, doc: &Doc, cols: Option<usize>, tab: usize) {
        let key = (doc.revision(), cols, tab);
        if self.key == Some(key) {
            return;
        }
        let lines = doc.buf.line_count();
        if self.key.map(|k| k.0) != Some(key.0) {
            self.max_len = (0..lines).map(|l| doc.buf.line_end(l) - doc.buf.line_start(l)).max().unwrap_or(0);
        }
        self.key = Some(key);
        self.first_row.clear();
        match cols {
            None => self.total = lines,
            Some(cols) => {
                self.first_row.reserve(lines);
                let mut row = 0u32;
                for l in 0..lines {
                    self.first_row.push(row);
                    let text = doc.buf.line(l);
                    row += if wrap::fits(text, cols, tab) { 1 } else { wrap::wrap_starts(text, cols, tab).len() as u32 };
                }
                self.total = row as usize;
            }
        }
    }

    pub fn total(&self) -> usize {
        self.total.max(1)
    }

    fn wrapped(&self) -> Option<usize> {
        self.key.and_then(|k| k.1)
    }

    fn tab(&self) -> usize {
        self.key.map_or(4, |k| k.2)
    }

    /// The first visual row of `line`.
    pub fn row_of_line(&self, line: usize) -> usize {
        match self.wrapped() {
            Some(_) => self.first_row.get(line).map_or(self.total(), |r| *r as usize),
            None => line,
        }
    }

    pub fn segment(&self, doc: &Doc, row: usize) -> Segment {
        let last = doc.buf.line_count() - 1;
        let Some(cols) = self.wrapped() else {
            let line = row.min(last);
            return Segment { line, range: doc.buf.line_start(line)..doc.buf.line_end(line), first: true };
        };
        let line = self.first_row.partition_point(|r| *r as usize <= row).saturating_sub(1).min(last);
        let (start, text) = (doc.buf.line_start(line), doc.buf.line(line));
        let starts = wrap::wrap_starts(text, cols, self.tab());
        let i = (row - self.first_row[line] as usize).min(starts.len() - 1);
        let end = starts.get(i + 1).copied().unwrap_or(text.len());
        Segment { line, range: start + starts[i]..start + end, first: i == 0 }
    }

    /// The visual row showing byte `pos`.
    pub fn row_of_pos(&self, doc: &Doc, pos: usize) -> usize {
        let line = doc.buf.line_of(pos);
        match self.wrapped() {
            None => line,
            Some(cols) => {
                let starts = wrap::wrap_starts(doc.buf.line(line), cols, self.tab());
                self.row_of_line(line) + wrap::row_of(&starts, pos - doc.buf.line_start(line))
            }
        }
    }
}

/// Chars of the drawn text before byte `byte` of `seg`.
pub fn disp_index(seg: &str, byte: usize, tab: usize) -> usize {
    let mut col = 0;
    for (i, c) in seg.char_indices() {
        if i >= byte {
            break;
        }
        col += if c == '\t' { tab - col % tab } else { 1 };
    }
    col
}

/// Byte of `seg` at char `index` of the drawn text (a position inside a tab rounds to
/// its nearer edge).
pub fn byte_index(seg: &str, index: usize, tab: usize) -> usize {
    let mut col = 0;
    for (i, c) in seg.char_indices() {
        let w = if c == '\t' { tab - col % tab } else { 1 };
        if col + w > index {
            return if index - col > w / 2 { i + c.len_utf8() } else { i };
        }
        col += w;
    }
    seg.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_lines_without_wrap() {
        let doc = Doc::new("ab\ncdef\n");
        let mut m = RowMap::default();
        m.update(&doc, None, 4);
        assert_eq!((m.total(), m.max_len), (3, 4));
        assert_eq!(m.segment(&doc, 1), Segment { line: 1, range: 3..7, first: true });
        assert_eq!(m.segment(&doc, 99).line, 2, "rows past the end clamp to the last line");
        assert_eq!((m.row_of_pos(&doc, 5), m.row_of_line(2)), (1, 2));
    }

    #[test]
    fn wrapped_lines_take_several_rows() {
        let doc = Doc::new("aaaa bbbb cccc\nzz");
        let mut m = RowMap::default();
        m.update(&doc, Some(10), 4);
        assert_eq!(m.total(), 3);
        assert_eq!(m.segment(&doc, 0), Segment { line: 0, range: 0..10, first: true });
        assert_eq!(m.segment(&doc, 1), Segment { line: 0, range: 10..14, first: false });
        assert_eq!(m.segment(&doc, 2), Segment { line: 1, range: 15..17, first: true });
        assert_eq!((m.row_of_pos(&doc, 9), m.row_of_pos(&doc, 10), m.row_of_pos(&doc, 16)), (0, 1, 2));
        assert_eq!(m.row_of_line(1), 2);
    }

    #[test]
    fn tabs_are_drawn_as_spaces_to_the_next_stop() {
        assert_eq!((disp_index("a\tb", 1, 4), disp_index("a\tb", 2, 4), disp_index("a\tb", 3, 4)), (1, 4, 5));
        assert_eq!(
            (byte_index("a\tb", 1, 4), byte_index("a\tb", 2, 4), byte_index("a\tb", 3, 4), byte_index("a\tb", 4, 4), byte_index("a\tb", 9, 4)),
            (1, 1, 2, 2, 3)
        );
        assert_eq!(byte_index("ñx", 1, 4), 2);
    }
}
