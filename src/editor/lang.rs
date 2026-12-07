//! Per-file conventions the editor needs without a parser: comment tokens (by file
//! extension) and the indentation the file already uses.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indent {
    pub use_tabs: bool,
    /// Columns of one indentation level.
    pub width: usize,
}

impl Default for Indent {
    fn default() -> Self {
        Self { use_tabs: false, width: 4 }
    }
}

impl Indent {
    /// The text of one indentation level.
    pub fn unit(&self) -> String {
        if self.use_tabs { "\t".into() } else { " ".repeat(self.width.clamp(1, 16)) }
    }

    pub fn label(&self) -> String {
        if self.use_tabs { format!("Tab Size: {}", self.width) } else { format!("Spaces: {}", self.width) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lang {
    pub line_comment: Option<&'static str>,
    pub block_comment: Option<(&'static str, &'static str)>,
    /// A line ending in `:` indents the next one (Python, YAML).
    pub colon_indent: bool,
}

impl Default for Lang {
    fn default() -> Self {
        HASH
    }
}

const HASH: Lang = Lang { line_comment: Some("#"), block_comment: None, colon_indent: false };
const SLASH: Lang = Lang { line_comment: Some("//"), block_comment: Some(("/*", "*/")), colon_indent: false };
const MARKUP: Lang = Lang { line_comment: None, block_comment: Some(("<!--", "-->")), colon_indent: false };

/// Comment tokens for a file name (lower-cased extension; `#` when unknown).
pub fn for_file(name: &str) -> Lang {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or(lower.as_str(), |(_, e)| e);
    match ext {
        "py" | "pyw" | "yml" | "yaml" => Lang { colon_indent: true, ..HASH },
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "java" | "rs" | "json" | "json5" | "jsonc" | "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "cs" | "go"
        | "kt" | "kts" | "swift" | "scala" | "php" | "dart" | "groovy" | "gradle" | "scss" | "less" | "proto" => SLASH,
        "css" => Lang { line_comment: None, ..SLASH },
        "sql" => Lang { line_comment: Some("--"), block_comment: Some(("/*", "*/")), colon_indent: false },
        "lua" => Lang { line_comment: Some("--"), block_comment: Some(("--[[", "]]")), colon_indent: false },
        "hs" => Lang { line_comment: Some("--"), block_comment: Some(("{-", "-}")), colon_indent: false },
        "html" | "htm" | "xhtml" | "xml" | "svg" | "md" | "markdown" | "vue" | "plist" => MARKUP,
        "ini" | "asm" | "s" => Lang { line_comment: Some(";"), block_comment: None, colon_indent: false },
        "bat" | "cmd" => Lang { line_comment: Some("REM"), block_comment: None, colon_indent: false },
        "ps1" | "psm1" => Lang { block_comment: Some(("<#", "#>")), ..HASH },
        "vim" => Lang { line_comment: Some("\""), block_comment: None, colon_indent: false },
        "tex" | "erl" => Lang { line_comment: Some("%"), block_comment: None, colon_indent: false },
        _ => HASH,
    }
}

/// Lines sampled when detecting indentation.
const SAMPLE_LINES: usize = 5000;

/// Tabs or spaces, and the width of one level, from the leading whitespace the text
/// already has. `None` when no line is indented.
pub fn detect_indent(text: &str) -> Option<Indent> {
    let (mut tabs, mut spaces) = (0usize, 0usize);
    let mut deltas = [0usize; 9];
    let mut prev = 0usize;
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(SAMPLE_LINES) {
        if line.starts_with('\t') {
            tabs += 1;
            prev = 0;
            continue;
        }
        let n = line.len() - line.trim_start_matches(' ').len();
        if n > 0 {
            spaces += 1;
        }
        let d = n.abs_diff(prev);
        if (1..=8).contains(&d) {
            deltas[d] += 1;
        }
        prev = n;
    }
    if tabs == 0 && spaces == 0 {
        return None;
    }
    if tabs > spaces {
        return Some(Indent { use_tabs: true, width: 4 });
    }
    // The most common step between consecutive lines; ties go to the wider one (a file
    // indented by 4 also has deltas of 4 only, one indented by 2 has both 2 and 4).
    let width = (2..=8).max_by_key(|w| (deltas[*w], *w == 4, *w == 2)).filter(|w| deltas[*w] > 0).unwrap_or(4);
    Some(Indent { use_tabs: false, width })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_tokens_follow_the_extension() {
        for name in ["a.yml", "b.yaml", "run.sh", "x.py", "Cargo.toml", "app.properties", "nginx.conf", "Dockerfile", "notes"] {
            assert_eq!(for_file(name).line_comment, Some("#"), "{name}");
        }
        for name in ["a.js", "b.ts", "C.java", "main.rs", "x.json5", "y.c", "z.cpp", "m.go", "k.kt"] {
            assert_eq!(for_file(name).line_comment, Some("//"), "{name}");
            assert_eq!(for_file(name).block_comment, Some(("/*", "*/")));
        }
        assert_eq!(for_file("q.sql").line_comment, Some("--"));
        assert_eq!(for_file("q.lua").line_comment, Some("--"));
        for name in ["index.html", "pom.XML", "README.md"] {
            assert_eq!(for_file(name).line_comment, None);
            assert_eq!(for_file(name).block_comment, Some(("<!--", "-->")));
        }
        assert_eq!(for_file("php.ini").line_comment, Some(";"));
        assert!(for_file("a.py").colon_indent && for_file("a.yaml").colon_indent && !for_file("a.rs").colon_indent);
    }

    #[test]
    fn indentation_is_detected_from_the_text() {
        assert_eq!(detect_indent("a:\n  b:\n    c: 1\n  d: 2\n"), Some(Indent { use_tabs: false, width: 2 }));
        assert_eq!(detect_indent("fn a() {\n    if x {\n        y();\n    }\n}\n"), Some(Indent { use_tabs: false, width: 4 }));
        assert_eq!(detect_indent("a {\n\tb {\n\t\tc\n\t}\n}\n"), Some(Indent { use_tabs: true, width: 4 }));
        assert_eq!(detect_indent("a\nb\n\nc"), None);
        assert_eq!(detect_indent("x:\n        y: 1\n        z: 2\n"), Some(Indent { use_tabs: false, width: 8 }));
    }
}
