//! Find and replace on the buffer text: literal or regex queries with match-case and
//! whole-word, capture groups in the replacement and "preserve case".

use std::ops::Range;

use regex::{Regex, RegexBuilder};

use super::buffer::Edit;
use super::doc::Doc;
use super::typing::is_word;

/// Matches kept for highlighting and the "n of m" counter.
pub const MAX_MATCHES: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

#[derive(Debug, Clone)]
pub struct Matcher {
    re: Regex,
}

impl Query {
    pub fn literal(text: &str, case: bool, word: bool) -> Self {
        Self { text: text.to_string(), case, word, regex: false }
    }

    /// `Ok(None)` for an empty query; `Err` carries a one-line reason for a bad regex.
    pub fn compile(&self) -> Result<Option<Matcher>, String> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let mut pattern = if self.regex { self.text.clone() } else { regex::escape(&self.text) };
        if self.word {
            // `\b` only where the query itself has a word character at that end.
            let (first, last) = (self.text.chars().next().is_some_and(is_word), self.text.chars().next_back().is_some_and(is_word));
            pattern = format!("{}(?:{pattern}){}", if self.regex || first { r"\b" } else { "" }, if self.regex || last { r"\b" } else { "" });
        }
        RegexBuilder::new(&pattern)
            .case_insensitive(!self.case)
            .multi_line(true)
            .build()
            .map(|re| Some(Matcher { re }))
            .map_err(|e| e.to_string().lines().last().unwrap_or("Invalid regular expression").trim().trim_start_matches("error: ").to_string())
    }
}

impl Matcher {
    /// Matches inside `scopes` (the whole text when empty), in order, at most `limit`.
    pub fn find_all(&self, text: &str, scopes: &[Range<usize>], limit: usize) -> Vec<Range<usize>> {
        let whole = [0..text.len()];
        let scopes = if scopes.is_empty() { &whole[..] } else { scopes };
        let mut out = Vec::new();
        for scope in scopes {
            let mut at = scope.start;
            while at <= scope.end && out.len() < limit {
                let Some(m) = self.re.find_at(text, at) else { break };
                if m.end() > scope.end {
                    break;
                }
                out.push(m.range());
                at = if m.end() > m.start() { m.end() } else { next_boundary(text, m.end()) };
                if m.is_empty() && m.end() >= text.len() {
                    break;
                }
            }
        }
        out
    }

    /// First match starting at or after `from`, wrapping around to the start.
    pub fn next_from(&self, text: &str, from: usize) -> Option<Range<usize>> {
        self.re.find_at(text, from.min(text.len())).or_else(|| self.re.find(text)).map(|m| m.range())
    }

    /// Whether `range` is exactly a match.
    pub fn is_match(&self, text: &str, range: &Range<usize>) -> bool {
        self.re.find_at(text, range.start).is_some_and(|m| m.range() == *range)
    }
}

fn next_boundary(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at + 1, |c| at + c.len_utf8())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Replacement {
    pub template: String,
    /// Expand `$1`, `$&`, `$$`, `\n` and `\t` (regex mode).
    pub regex: bool,
    pub preserve_case: bool,
}

impl Replacement {
    /// The text that replaces the match at `m`.
    pub fn expand(&self, matcher: &Matcher, text: &str, m: &Range<usize>) -> String {
        let out = if self.regex { self.expand_groups(matcher, text, m) } else { self.template.clone() };
        if self.preserve_case { preserve_case(&text[m.clone()], out) } else { out }
    }

    fn expand_groups(&self, matcher: &Matcher, text: &str, m: &Range<usize>) -> String {
        let caps = matcher.re.captures_at(text, m.start).filter(|c| c.get(0).is_some_and(|g| g.range() == *m));
        let group = |i: usize| caps.as_ref().and_then(|c| c.get(i)).map_or("", |g| g.as_str());
        let groups = caps.as_ref().map_or(1, |c| c.len());
        let t: Vec<char> = self.template.chars().collect();
        let mut out = String::with_capacity(self.template.len());
        let mut i = 0;
        while i < t.len() {
            match (t[i], t.get(i + 1).copied()) {
                ('$', Some('$')) => {
                    out.push('$');
                    i += 2;
                }
                ('$', Some('&')) => {
                    out.push_str(&text[m.clone()]);
                    i += 2;
                }
                ('$', Some(d)) if d.is_ascii_digit() => {
                    let one = d as usize - '0' as usize;
                    // Two digits when that group exists (`$12`), else one (`$1` then `2`).
                    let two = t.get(i + 2).filter(|c| c.is_ascii_digit()).map(|c| one * 10 + (*c as usize - '0' as usize)).filter(|n| *n < groups);
                    match two {
                        Some(n) => {
                            out.push_str(group(n));
                            i += 3;
                        }
                        None => {
                            out.push_str(group(one));
                            i += 2;
                        }
                    }
                }
                ('\\', Some('n')) => {
                    out.push('\n');
                    i += 2;
                }
                ('\\', Some('t')) => {
                    out.push('\t');
                    i += 2;
                }
                ('\\', Some('\\')) => {
                    out.push('\\');
                    i += 2;
                }
                (c, _) => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }
}

/// Gives `replacement` the capitalisation of `matched`: ALL CAPS, lower or Title.
fn preserve_case(matched: &str, replacement: String) -> String {
    let letters: Vec<char> = matched.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return replacement;
    }
    if letters.iter().all(|c| c.is_uppercase()) && letters.len() > 1 {
        return replacement.to_uppercase();
    }
    if letters.iter().all(|c| c.is_lowercase()) {
        return replacement.to_lowercase();
    }
    if letters[0].is_uppercase() {
        let mut chars = replacement.chars();
        return match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => replacement,
        };
    }
    replacement
}

/// Replaces every match (inside `scopes`, or everywhere) as one undo step.
/// Returns how many were replaced.
pub fn replace_all(doc: &mut Doc, matcher: &Matcher, rep: &Replacement, scopes: &[Range<usize>]) -> usize {
    let text = doc.text();
    let edits: Vec<Edit> = matcher.find_all(text, scopes, usize::MAX).into_iter().map(|m| Edit::new(m.clone(), rep.expand(matcher, text, &m))).collect();
    let n = edits.len();
    doc.replace_ranges(edits);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, q: Query) -> Vec<Range<usize>> {
        q.compile().unwrap().unwrap().find_all(text, &[], MAX_MATCHES)
    }

    #[test]
    fn literal_search_honours_case_and_whole_word() {
        assert_eq!(find("abc ABC abcd", Query::literal("abc", false, false)), [0..3, 4..7, 8..11]);
        assert_eq!(find("abc ABC abcd", Query::literal("abc", true, false)), [0..3, 8..11]);
        assert_eq!(find("abc ABC abcd", Query::literal("abc", false, true)), [0..3, 4..7]);
        assert_eq!(find("a.b axb", Query::literal("a.b", true, false)), [0..3], "literal dots are not wildcards");
        assert_eq!(find("x (a) y", Query::literal("(a)", true, true)), [2..5], "no word boundary at a bracket");
        assert_eq!(find("aaaa", Query::literal("aa", true, false)), [0..2, 2..4], "non-overlapping");
        assert!(Query::literal("", true, false).compile().unwrap().is_none());
    }

    #[test]
    fn regex_search_is_multiline_and_reports_bad_patterns() {
        let q = |t: &str| Query { text: t.into(), case: true, word: false, regex: true };
        assert_eq!(find("ab\ncd\n", q("^.")), [0..1, 3..4]);
        assert_eq!(find("k1=v1\nk2=v2", q(r"(\w+)=(\w+)")), [0..5, 6..11]);
        assert_eq!(find("a\nb", q("^")), [0..0, 2..2], "empty matches advance");
        let err = q("(unclosed").compile().unwrap_err();
        assert!(!err.is_empty() && !err.contains('\n'), "{err}");
        assert!(q("[").compile().is_err());
    }

    #[test]
    fn scopes_limit_the_search() {
        let m = Query::literal("a", true, false).compile().unwrap().unwrap();
        assert_eq!(m.find_all("a a a a", &[2..5], MAX_MATCHES), [2..3, 4..5]);
        assert_eq!(m.find_all("a a a a", &[], 2).len(), 2);
        assert_eq!(m.next_from("a b a", 1), Some(4..5));
        assert_eq!(m.next_from("a b a", 5), Some(0..1), "wraps");
    }

    #[test]
    fn replacement_expands_groups_and_escapes() {
        let q = Query { text: r"(\w+)=(\w+)".into(), case: true, word: false, regex: true };
        let m = q.compile().unwrap().unwrap();
        let text = "key=val";
        let rep = |t: &str| Replacement { template: t.into(), regex: true, preserve_case: false }.expand(&m, text, &(0..7));
        assert_eq!(rep("$2=$1"), "val=key");
        assert_eq!(rep("[$&]"), "[key=val]");
        assert_eq!(rep("$0!"), "key=val!");
        assert_eq!(rep("$$1 $12 $9"), "$1 key2 ");
        assert_eq!(rep(r"a\nb\tc\\"), "a\nb\tc\\");
        let literal = Replacement { template: "$1".into(), regex: false, preserve_case: false };
        assert_eq!(literal.expand(&m, text, &(0..7)), "$1", "no expansion outside regex mode");
    }

    #[test]
    fn preserve_case_copies_the_shape_of_the_match() {
        assert_eq!(preserve_case("FOO", "bar".into()), "BAR");
        assert_eq!(preserve_case("foo", "Bar".into()), "bar");
        assert_eq!(preserve_case("Foo", "bar".into()), "Bar");
        assert_eq!(preserve_case("fOo", "bar".into()), "bar");
        assert_eq!(preserve_case("123", "bar".into()), "bar");
    }
}
