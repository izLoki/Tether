//! Incremental syntax highlighting with syntect: only the lines on screen are coloured.
//!
//! Syntect parses line by line with a state carried from the previous line, so the
//! state at the start of every `STEP`th line is kept as a checkpoint. A frame parses
//! forward from the nearest checkpoint to the bottom of the viewport within a time
//! budget (lines it has not reached yet are drawn plain and a repaint is requested); an
//! edit drops the checkpoints after the edited line.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use eframe::egui::Color32;
use egui_extras::syntax_highlighting::SyntectSettings;
use syntect::highlighting::{FontStyle, HighlightState, Highlighter as Theme, RangedHighlightIterator};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference};

use crate::editor::Doc;

pub static SYNTAX: LazyLock<SyntectSettings> = LazyLock::new(SyntectSettings::default);

const STEP: usize = 32;
/// Parsing time a frame may spend catching up.
const BUDGET: Duration = Duration::from_millis(5);
/// Longer lines (minified files) are drawn plain: parsing them stalls a frame.
const MAX_LINE: usize = 2000;
const MAX_CACHED_LINES: usize = 4000;
const DARK_THEME: &str = "base16-mocha.dark";
const LIGHT_THEME: &str = "Solarized (light)";

/// Syntect syntax name for a file (by extension, then whole name, then first line).
pub fn language_for(file_name: &str, first_line: &str) -> Option<String> {
    let ps = &SYNTAX.ps;
    let ext = file_name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    ext.as_deref()
        .and_then(|e| ps.find_syntax_by_extension(e))
        .or_else(|| ps.find_syntax_by_extension(file_name))
        .or_else(|| ps.find_syntax_by_first_line(first_line))
        .filter(|s| s.name != "Plain Text")
        .map(|s| s.name.clone())
}

/// A coloured run of a line (byte range within the line).
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub range: Range<usize>,
    pub color: Color32,
    pub italics: bool,
}

type State = (ParseState, HighlightState);

pub struct Highlighter {
    syntax: Option<&'static SyntaxReference>,
    theme: Theme<'static>,
    dark: bool,
    /// State at the start of line `i * STEP`.
    checkpoints: Vec<State>,
    /// Lines parsed so far, and the state after them.
    frontier: usize,
    tail: Option<State>,
    cache: HashMap<usize, Rc<[Span]>>,
    scratch: String,
}

fn theme(dark: bool) -> Theme<'static> {
    let themes = &SYNTAX.ts.themes;
    let theme = themes.get(if dark { DARK_THEME } else { LIGHT_THEME }).or_else(|| themes.values().next()).expect("syntect ships themes");
    Theme::new(theme)
}

impl Highlighter {
    pub fn new(language: Option<&str>, dark: bool) -> Self {
        let syntax = language.and_then(|name| SYNTAX.ps.find_syntax_by_name(name));
        Self { syntax, theme: theme(dark), dark, checkpoints: Vec::new(), frontier: 0, tail: None, cache: HashMap::new(), scratch: String::new() }
    }

    #[cfg(test)]
    pub fn is_plain(&self) -> bool {
        self.syntax.is_none()
    }

    /// Switches between the dark and the light colours.
    pub fn set_dark(&mut self, dark: bool) {
        if dark != self.dark {
            self.dark = dark;
            self.theme = theme(dark);
            self.invalidate(0);
        }
    }

    /// The text changed from `line` on.
    pub fn invalidate(&mut self, line: usize) {
        let keep = line / STEP;
        self.cache.retain(|l, _| *l < line);
        if keep * STEP >= self.frontier {
            return;
        }
        self.checkpoints.truncate(keep + 1);
        self.frontier = keep * STEP;
        self.tail = self.checkpoints.get(keep).cloned();
        if self.tail.is_none() {
            self.frontier = 0;
            self.checkpoints.clear();
        }
    }

    fn initial(&self) -> Option<State> {
        let syntax = self.syntax?;
        Some((ParseState::new(syntax), HighlightState::new(&self.theme, ScopeStack::new())))
    }

    /// Parses one line from `state`, returning its spans.
    fn parse(&mut self, doc: &Doc, line: usize, state: &mut State) -> Rc<[Span]> {
        let text = doc.buf.line(line);
        if text.len() > MAX_LINE {
            return Rc::from([]);
        }
        self.scratch.clear();
        self.scratch.push_str(text);
        self.scratch.push('\n');
        let Ok(ops) = state.0.parse_line(&self.scratch, &SYNTAX.ps) else { return Rc::from([]) };
        RangedHighlightIterator::new(&mut state.1, &ops, &self.scratch, &self.theme)
            .filter(|(_, _, r)| r.start < text.len())
            .map(|(style, _, r)| {
                let c = style.foreground;
                Span { range: r.start..r.end.min(text.len()), color: Color32::from_rgb(c.r, c.g, c.b), italics: style.font_style.contains(FontStyle::ITALIC) }
            })
            .collect()
    }

    /// Parses forward to line `upto` (exclusive) within the frame budget, keeping the
    /// spans of lines from `keep_from` on. Returns true when it got there.
    pub fn advance(&mut self, doc: &Doc, keep_from: usize, upto: usize) -> bool {
        let upto = upto.min(doc.buf.line_count());
        if self.syntax.is_none() || self.frontier >= upto {
            return true;
        }
        let started = Instant::now();
        let Some(mut state) = self.tail.take().or_else(|| self.initial()) else { return true };
        while self.frontier < upto {
            if self.frontier.is_multiple_of(STEP) && self.checkpoints.len() == self.frontier / STEP {
                self.checkpoints.push(state.clone());
            }
            let spans = self.parse(doc, self.frontier, &mut state);
            if self.frontier >= keep_from {
                self.remember(self.frontier, spans);
            }
            self.frontier += 1;
            if self.frontier.is_multiple_of(8) && started.elapsed() > BUDGET {
                break;
            }
        }
        self.tail = Some(state);
        self.frontier >= upto
    }

    fn remember(&mut self, line: usize, spans: Rc<[Span]>) {
        if self.cache.len() >= MAX_CACHED_LINES {
            self.cache.clear();
        }
        self.cache.insert(line, spans);
    }

    /// The spans of `line`, or `None` while the parser has not reached it (or for
    /// plain text).
    pub fn spans(&mut self, doc: &Doc, line: usize) -> Option<Rc<[Span]>> {
        if line >= self.frontier || line >= doc.buf.line_count() {
            return None;
        }
        if let Some(s) = self.cache.get(&line) {
            return Some(s.clone());
        }
        // Re-parse from the checkpoint before the line (at most STEP - 1 lines).
        let mut state = self.checkpoints.get(line / STEP)?.clone();
        for l in line / STEP * STEP..=line {
            let spans = self.parse(doc, l, &mut state);
            self.remember(l, spans);
        }
        self.cache.get(&line).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(h: &mut Highlighter, doc: &Doc, line: usize) -> Vec<(String, Color32)> {
        let text = doc.buf.line(line);
        h.spans(doc, line).unwrap().iter().map(|s| (text[s.range.clone()].to_string(), s.color)).collect()
    }

    fn run(h: &mut Highlighter, doc: &Doc, upto: usize) {
        while !h.advance(doc, 0, upto) {}
    }

    #[test]
    fn detects_languages() {
        assert_eq!(language_for("main.rs", "").as_deref(), Some("Rust"));
        assert_eq!(language_for("SETUP.PY", "").as_deref(), Some("Python"));
        assert!(language_for("deploy", "#!/bin/bash").is_some_and(|n| n.to_lowercase().contains("bash")));
        assert_eq!(language_for("notes", "hello"), None);
    }

    #[test]
    fn only_requested_lines_are_parsed_and_edits_reparse_from_the_edit() {
        let text: String = (0..500).map(|i| format!("let x{i} = \"s\"; // c\n")).collect();
        let mut doc = Doc::new(text);
        let mut h = Highlighter::new(Some("Rust"), true);
        assert!(h.spans(&doc, 0).is_none(), "nothing parsed yet");
        run(&mut h, &doc, 40);
        assert_eq!(h.frontier, 40);
        let line3 = colors(&mut h, &doc, 3);
        assert!(line3.iter().any(|(t, _)| t.contains("let")) && line3.len() > 3, "{line3:?}");
        let string = line3.iter().find(|(t, _)| t.contains("\"s\"") || t == "s").unwrap().1;
        let comment = line3.iter().find(|(t, _)| t.contains("// c") || t.contains("c")).unwrap().1;
        assert_ne!(string, comment);
        assert!(h.spans(&doc, 100).is_none(), "beyond the parsed part");
        // Open a block comment on line 35: the following lines change colour.
        let before = colors(&mut h, &doc, 36);
        doc.set_caret(doc.buf.line_start(35));
        doc.insert_text("/* ");
        h.invalidate(35);
        assert_eq!(h.frontier, 32, "back to the checkpoint before the edit");
        assert_eq!(colors(&mut h, &doc, 3), line3, "earlier lines stay cached");
        run(&mut h, &doc, 40);
        let after = colors(&mut h, &doc, 36);
        assert_ne!(before, after);
        assert!(after.iter().all(|(_, c)| *c == after[0].1), "the whole line is a comment now: {after:?}");
    }

    #[test]
    fn plain_text_and_theme_switches() {
        let doc = Doc::new("hello\n");
        let mut plain = Highlighter::new(None, true);
        assert!(plain.is_plain() && plain.advance(&doc, 0, 1) && plain.spans(&doc, 0).is_none());
        let doc = Doc::new("fn main() {}\n");
        let mut h = Highlighter::new(Some("Rust"), true);
        run(&mut h, &doc, 1);
        let dark = colors(&mut h, &doc, 0);
        h.set_dark(false);
        run(&mut h, &doc, 1);
        assert_ne!(colors(&mut h, &doc, 0), dark);
    }
}
