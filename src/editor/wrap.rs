//! Display columns (tab stops, wide characters) and soft-wrap points of one line.

use unicode_width::UnicodeWidthChar;

/// Columns `c` takes when it starts at display column `col`.
pub fn char_cols(c: char, col: usize, tab: usize) -> usize {
    if c == '\t' { tab - col % tab } else { c.width().unwrap_or(1) }
}

/// Display width of `s` starting at column 0.
pub fn width(s: &str, tab: usize) -> usize {
    s.chars().fold(0, |col, c| col + char_cols(c, col, tab))
}

/// Display column of byte offset `byte` in `s`.
pub fn col_of(s: &str, byte: usize, tab: usize) -> usize {
    width(&s[..byte.min(s.len())], tab)
}

/// Byte offset in `s` closest to display column `col` (the end of `s` when it is shorter).
pub fn byte_at_col(s: &str, col: usize, tab: usize) -> usize {
    let mut at = 0;
    for (i, c) in s.char_indices() {
        let w = char_cols(c, at, tab);
        if at + w > col {
            return if col - at > w / 2 { i + c.len_utf8() } else { i };
        }
        at += w;
    }
    s.len()
}

/// True when the line certainly fits in one row of `cols` columns (cheap test on bytes:
/// every char is at least as many bytes as columns, except a tab).
pub fn fits(line: &str, cols: usize, tab: usize) -> bool {
    line.len() <= cols && (tab <= 1 || line.len() + memchr::memchr_iter(b'\t', line.as_bytes()).count() * (tab - 1) <= cols)
}

/// Byte offsets in `line` where each visual row starts when wrapped at `cols` columns
/// (the first is always 0). Breaks after whitespace when the row has any, else mid-word.
pub fn wrap_starts(line: &str, cols: usize, tab: usize) -> Vec<usize> {
    let mut starts = vec![0];
    if fits(line, cols, tab) {
        return starts;
    }
    let cols = cols.max(4);
    let (mut row_start, mut col, mut last_break) = (0, 0, 0);
    for (i, c) in line.char_indices() {
        let w = char_cols(c, col, tab);
        if col + w > cols && i > row_start {
            let at = if last_break > row_start { last_break } else { i };
            starts.push(at);
            row_start = at;
            col = width(&line[at..i], tab);
            col += char_cols(c, col, tab);
        } else {
            col += w;
        }
        if c == ' ' || c == '\t' {
            last_break = i + 1;
        }
    }
    starts
}

/// Index of the row (from [`wrap_starts`]) that holds byte offset `byte`.
pub fn row_of(starts: &[usize], byte: usize) -> usize {
    starts.partition_point(|s| *s <= byte).saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_follow_tab_stops_and_wide_chars() {
        assert_eq!(width("a\tb", 4), 5);
        assert_eq!(width("\t\t", 4), 8);
        assert_eq!(width("日本", 4), 4);
        assert_eq!(col_of("a\tb", 2, 4), 4);
        assert_eq!((byte_at_col("a\tb", 4, 4), byte_at_col("a\tb", 2, 4), byte_at_col("a\tb", 3, 4)), (2, 1, 2));
        assert_eq!(byte_at_col("ab", 9, 4), 2);
    }

    #[test]
    fn wraps_at_spaces_then_mid_word() {
        assert_eq!(wrap_starts("short", 10, 4), [0]);
        assert_eq!(wrap_starts("aaaa bbbb cccc", 10, 4), [0, 10]);
        assert_eq!(wrap_starts("aaaaaaaaaaaaaaa", 6, 4), [0, 6, 12]);
        assert_eq!(wrap_starts("aaa bbbbbbbbbbbb", 6, 4), [0, 4, 10]);
        let s = wrap_starts("aaaa bbbb cccc", 10, 4);
        assert_eq!((row_of(&s, 0), row_of(&s, 9), row_of(&s, 10), row_of(&s, 14)), (0, 0, 1, 1));
    }
}
