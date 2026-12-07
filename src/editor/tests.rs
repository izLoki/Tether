//! Command tests on the buffer + cursor model. Documents are written with `|` for a
//! caret and `«…»` for a selection (the head is at `»`).

use std::time::Instant;

use super::doc::{BoxSel, Doc, Sel};
use super::find::{self, MAX_MATCHES, Query, Replacement};
use super::lang::{self, Indent};
use super::motion::{Dir, Motion};
use super::{Cmd, Edit};

fn doc(marked: &str) -> Doc {
    let mut text = String::new();
    let mut sels = Vec::new();
    let mut open = None;
    for c in marked.chars() {
        match c {
            '|' => sels.push(Sel::caret(text.len())),
            '«' => open = Some(text.len()),
            '»' => sels.push(Sel::new(open.take().expect("« before »"), text.len())),
            c => text.push(c),
        }
    }
    let mut d = Doc::new(text);
    if !sels.is_empty() {
        d.set_sels(sels, 0);
    }
    d
}

fn show(d: &Doc) -> String {
    let mut marks: Vec<(usize, u8, &str)> = Vec::new();
    for s in d.sels() {
        if s.is_empty() {
            marks.push((s.head, 1, "|"));
        } else {
            marks.push((s.start(), 2, "«"));
            marks.push((s.end(), 0, "»"));
        }
    }
    marks.sort();
    let mut out = String::new();
    let mut at = 0;
    for (pos, _, m) in marks {
        out.push_str(&d.text()[at..pos]);
        out.push_str(m);
        at = pos;
    }
    out.push_str(&d.text()[at..]);
    out
}

/// Runs `f` on the marked document and returns the marked result.
fn run(marked: &str, f: impl FnOnce(&mut Doc)) -> String {
    let mut d = doc(marked);
    f(&mut d);
    show(&d)
}

fn cmd(marked: &str, c: Cmd) -> String {
    run(marked, |d| assert!(d.run(c), "{c:?} is a model command"))
}

fn lang_doc(marked: &str, file: &str) -> Doc {
    let mut d = doc(marked);
    d.opts.lang = lang::for_file(file);
    d
}

// ---- typing ------------------------------------------------------------------------

#[test]
fn typing_applies_to_every_cursor() {
    assert_eq!(run("a| b| c|", |d| d.type_text("x")), "ax| bx| cx|");
    assert_eq!(run("«one» two «three»", |d| d.type_text("z")), "z| two z|");
    assert_eq!(run("ñ|ñ|", |d| d.type_text("é")), "ñé|ñé|");
}

#[test]
fn brackets_and_quotes_auto_close_and_type_over() {
    assert_eq!(run("f|", |d| d.type_text("(")), "f(|)");
    assert_eq!(run("f|", |d| ["(", ")"].iter().for_each(|t| d.type_text(t))), "f()|", "types over the auto-inserted closer");
    assert_eq!(run("f|)", |d| d.type_text(")")), "f)|)", "a closer the user typed is not stepped over");
    assert_eq!(run("x = |", |d| d.type_text("\"")), "x = \"|\"");
    assert_eq!(run("don|", |d| d.type_text("'")), "don'|", "no auto-close inside a word");
    assert_eq!(run("f|oo", |d| d.type_text("(")), "f(|oo", "no auto-close before a word");
    assert_eq!(run("a| b|", |d| d.type_text("[")), "a[|] b[|]");
    let mut d = doc("f|");
    d.opts.auto_close = false;
    d.type_text("(");
    assert_eq!(show(&d), "f(|");
}

#[test]
fn typing_a_bracket_or_quote_surrounds_the_selection() {
    assert_eq!(run("say «hi» and «bye»", |d| d.type_text("\"")), "say \"«hi»\" and \"«bye»\"");
    assert_eq!(run("«a»", |d| ["(", "["].iter().for_each(|t| d.type_text(t))), "([«a»])");
}

#[test]
fn backspace_removes_pairs_soft_tabs_and_merges_cursors() {
    assert_eq!(run("f|", |d| ["("].iter().for_each(|t| d.type_text(t))), "f(|)");
    let mut d = doc("f|");
    d.type_text("(");
    d.backspace();
    assert_eq!(show(&d), "f|", "the auto-inserted pair goes together");
    assert_eq!(run("(|)", |d| d.backspace()), "|)", "a pair the user typed does not");
    assert_eq!(run("        |x", |d| d.backspace()), "    |x", "one indentation step");
    assert_eq!(run("      |x", |d| d.backspace()), "    |x");
    assert_eq!(run("a  |x", |d| d.backspace()), "a |x", "only inside leading whitespace");
    assert_eq!(run("a|b|c", |d| (0..2).for_each(|_| d.backspace())), "|c", "cursors that meet merge into one");
    assert_eq!(run("|abc", |d| d.backspace()), "|abc");
    assert_eq!(run("a«bc»d|", |d| d.backspace()), "a|", "selection deleted, caret deletes a char, and they meet");
    assert_eq!(run("añ|", |d| d.backspace()), "a|");
}

#[test]
fn delete_and_word_deletion() {
    assert_eq!(run("a|bc", |d| d.delete_forward()), "a|c");
    assert_eq!(run("foo bar| baz", |d| d.delete_word_left()), "foo | baz");
    assert_eq!(run("foo |bar baz", |d| d.delete_word_right()), "foo | baz");
    assert_eq!(run("foo.bar|", |d| d.delete_word_left()), "foo.|");
    assert_eq!(run("a\n|b", |d| d.delete_word_left()), "a|b", "joins with the previous line at column 0");
    assert_eq!(run("one two| three", |d| d.delete_to_line_start()), "| three");
    assert_eq!(run("one two| three", |d| d.delete_to_line_end()), "one two|");
    assert_eq!(run("foo bar|baz|", |d| d.delete_word_left()), "foo |", "overlapping deletions merge");
}

#[test]
fn enter_keeps_indentation_and_indents_after_openers() {
    assert_eq!(run("    foo|", |d| d.enter()), "    foo\n    |");
    assert_eq!(run("fn a() {|", |d| d.enter()), "fn a() {\n    |");
    assert_eq!(run("fn a() {|}", |d| d.enter()), "fn a() {\n    |\n}");
    assert_eq!(run("  x = [|]", |d| d.enter()), "  x = [\n      |\n  ]");
    assert_eq!(run("  a|b", |d| d.enter()), "  a\n  |b");
    assert_eq!(run("  |ab", |d| d.enter()), "  \n  |ab");
    assert_eq!(run("key:|", |d| d.enter()), "key:\n|", "a colon only indents in Python / YAML");
    let mut d = lang_doc("  key:|", "a.yml");
    d.opts.indent = Indent { use_tabs: false, width: 2 };
    d.enter();
    assert_eq!(show(&d), "  key:\n    |");
    let mut d = lang_doc("def f():|", "a.py");
    d.enter();
    assert_eq!(show(&d), "def f():\n    |");
    let mut d = doc("a {|");
    d.opts.indent = Indent { use_tabs: true, width: 4 };
    d.enter();
    assert_eq!(show(&d), "a {\n\t|");
    assert_eq!(run("a|\nb|", |d| d.enter()), "a\n|\nb\n|");
}

#[test]
fn tab_inserts_to_the_next_stop_or_indents_lines() {
    assert_eq!(run("|x", |d| d.tab()), "    |x");
    assert_eq!(run("ab|x", |d| d.tab()), "ab  |x");
    assert_eq!(run("a«b\nc»d", |d| d.tab()), "    a«b\n    c»d");
    assert_eq!(run("    a«b\n  c»d\ne", |d| d.outdent_lines()), "a«b\nc»d\ne");
    let mut d = doc("|x");
    d.opts.indent = Indent { use_tabs: true, width: 4 };
    d.tab();
    assert_eq!(show(&d), "\t|x");
    assert_eq!(cmd("a|\n\nb|", Cmd::Indent), "    a|\n\n    b|", "empty lines stay empty");
    assert_eq!(cmd("\ta|\n  b|\nc|", Cmd::Outdent), "a|\nb|\nc|");
}

// ---- movement ----------------------------------------------------------------------

#[test]
fn word_movement_stops_like_vs_code() {
    assert_eq!(run("foo.bar  baz|", |d| d.move_by(Motion::WordLeft, false)), "foo.bar  |baz");
    assert_eq!(run("foo.bar|  baz", |d| d.move_by(Motion::WordLeft, false)), "foo.|bar  baz");
    assert_eq!(run("foo.|bar", |d| d.move_by(Motion::WordLeft, false)), "foo|.bar");
    assert_eq!(run("|foo.bar  baz", |d| d.move_by(Motion::WordRight, false)), "foo|.bar  baz");
    assert_eq!(run("foo.bar|  baz", |d| d.move_by(Motion::WordRight, false)), "foo.bar  baz|");
    assert_eq!(run("a\n|b", |d| d.move_by(Motion::WordLeft, false)), "a|\nb");
    assert_eq!(run("a|\nb", |d| d.move_by(Motion::WordRight, false)), "a\n|b");
    assert_eq!(run("foo |bar baz", |d| d.move_by(Motion::WordRight, true)), "foo «bar» baz");
}

#[test]
fn home_is_smart_and_end_goes_to_the_line_end() {
    assert_eq!(run("    foo|", |d| d.move_by(Motion::Home, false)), "    |foo");
    assert_eq!(run("    |foo", |d| d.move_by(Motion::Home, false)), "|    foo");
    assert_eq!(run("|    foo", |d| d.move_by(Motion::Home, false)), "    |foo");
    assert_eq!(run("a\n  b|c\nd", |d| d.move_by(Motion::LineEnd, false)), "a\n  bc|\nd");
    assert_eq!(run("a\n  b|c\nd", |d| d.move_by(Motion::LineStart, true)), "a\n«  b»c\nd");
    assert_eq!(run("a\nb|c", |d| d.move_by(Motion::DocStart, false)), "|a\nbc");
    assert_eq!(run("a|\nbc", |d| d.move_by(Motion::DocEnd, true)), "a«\nbc»");
}

#[test]
fn vertical_movement_keeps_the_goal_column() {
    let mut d = doc("long line|\nx\nanother one");
    d.move_by(Motion::Down, false);
    assert_eq!(show(&d), "long line\nx|\nanother one");
    d.move_by(Motion::Down, false);
    assert_eq!(show(&d), "long line\nx\nanother o|ne");
    d.move_by(Motion::Down, false);
    assert_eq!(show(&d), "long line\nx\nanother one|", "the last line goes to its end");
    assert_eq!(run("a|b\ncd", |d| d.move_by(Motion::Up, false)), "|ab\ncd");
    assert_eq!(run("a\tb\n   |x", |d| d.move_by(Motion::Up, false)), "a\t|b\n   x", "columns count tab stops");
    assert_eq!(run("ab|\ncd\nef", |d| d.move_by(Motion::Down, true)), "ab«\ncd»\nef");
    assert_eq!(run("a«b»c", |d| d.move_by(Motion::Left, false)), "a|bc");
    assert_eq!(run("a«b»c", |d| d.move_by(Motion::Right, false)), "ab|c");
}

#[test]
fn vertical_movement_follows_soft_wrap_and_pages() {
    let mut d = doc("|aaaa bbbb cccc\nzz");
    d.view.wrap_cols = Some(10);
    d.move_by(Motion::Right, false);
    d.move_by(Motion::Right, false);
    d.move_by(Motion::Down, false);
    assert_eq!(show(&d), "aaaa bbbb cc|cc\nzz", "second visual row of the same line");
    d.move_by(Motion::Down, false);
    assert_eq!(show(&d), "aaaa bbbb cccc\nzz|");
    d.move_by(Motion::Up, false);
    d.move_by(Motion::Up, false);
    assert_eq!(show(&d), "aa|aa bbbb cccc\nzz");
    let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut d = Doc::new(text);
    d.view.page_rows = 10;
    d.move_by(Motion::PageDown, false);
    assert_eq!(d.line_col(), (11, 1));
    d.move_by(Motion::PageUp, true);
    assert_eq!((d.primary().anchor, d.primary().head), (d.buf.line_start(10), 0));
}

// ---- multi-cursor ------------------------------------------------------------------

#[test]
fn cursors_are_added_above_and_below() {
    assert_eq!(cmd("ab|c\nabc\nabc", Cmd::AddCursorBelow), "ab|c\nab|c\nabc");
    assert_eq!(run("ab|c\nabc\nabc", |d| (0..2).for_each(|_| d.add_cursor_vertical(true))), "ab|c\nab|c\nab|c");
    assert_eq!(cmd("abc\nabc\nab|c", Cmd::AddCursorAbove), "abc\nab|c\nab|c");
    assert_eq!(cmd("ab|c", Cmd::AddCursorBelow), "ab|c", "nothing below the last line");
    assert_eq!(run("abcd|\nx\nabcd", |d| (0..2).for_each(|_| d.add_cursor_vertical(true))), "abcd|\nx|\nabcd|", "short lines keep the column");
    let mut d = doc("a|\na\na");
    d.add_cursor_vertical(true);
    d.add_cursor_vertical(true);
    d.type_text("x");
    assert_eq!(show(&d), "ax|\nax|\nax|");
    assert!(d.collapse());
    assert_eq!(d.sels().len(), 1, "Esc keeps one cursor");
}

#[test]
fn column_selection_makes_one_selection_per_line() {
    let mut d = doc("abcd\nab\nabcd");
    d.set_box(BoxSel { anchor: (0, 1), head: (2, 3) });
    assert_eq!(show(&d), "a«bc»d\na«b»\na«bc»d");
    d.type_text("X");
    assert_eq!(show(&d), "aX|d\naX|\naX|d");
    let mut d = doc("abcd\n\nabcd");
    d.set_box(BoxSel { anchor: (0, 2), head: (2, 3) });
    assert_eq!(show(&d), "ab«c»d\n\nab«c»d", "lines shorter than the box are skipped");
    let mut d = doc("a|bc\nabc\nabc");
    for dir in [Dir::Down, Dir::Down, Dir::Right] {
        d.run(Cmd::ColumnSelect(dir));
    }
    assert_eq!(show(&d), "a«b»c\na«b»c\na«b»c");
    d.run(Cmd::ColumnSelect(Dir::Up));
    assert_eq!(show(&d), "a«b»c\na«b»c\nabc");
}

// ---- line commands -----------------------------------------------------------------

#[test]
fn lines_move_up_and_down_with_their_cursors() {
    assert_eq!(cmd("a\nb|b\nc", Cmd::MoveLinesUp), "b|b\na\nc");
    assert_eq!(cmd("a\nb|b\nc", Cmd::MoveLinesDown), "a\nc\nb|b");
    assert_eq!(cmd("a|\nb\nc", Cmd::MoveLinesUp), "a|\nb\nc", "the first line stays");
    assert_eq!(cmd("a\nb\nc|", Cmd::MoveLinesDown), "a\nb\nc|");
    assert_eq!(cmd("a\n«b\nc»\nd", Cmd::MoveLinesDown), "a\nd\n«b\nc»");
    assert_eq!(cmd("a\n«b\nc»\nd", Cmd::MoveLinesUp), "«b\nc»\na\nd");
    assert_eq!(cmd("a\nb|\nc\nd|\ne", Cmd::MoveLinesUp), "b|\na\nd|\nc\ne", "two separate blocks");
    assert_eq!(cmd("a\n«b\n»c", Cmd::MoveLinesDown), "a\nc\n«b»", "a selection ending at column 0 excludes that line");
}

#[test]
fn lines_are_copied_up_and_down() {
    assert_eq!(cmd("a\nb|b\nc", Cmd::CopyLinesDown), "a\nbb\nb|b\nc");
    assert_eq!(cmd("a\nb|b\nc", Cmd::CopyLinesUp), "a\nb|b\nbb\nc");
    assert_eq!(cmd("a|", Cmd::CopyLinesDown), "a\na|");
    assert_eq!(cmd("a|", Cmd::CopyLinesUp), "a|\na");
    assert_eq!(cmd("«a\nb»\nc", Cmd::CopyLinesDown), "a\nb\n«a\nb»\nc");
    assert_eq!(cmd("x|\ny\nz|", Cmd::CopyLinesDown), "x\nx|\ny\nz\nz|");
}

#[test]
fn delete_line_removes_every_cursor_line() {
    assert_eq!(cmd("a\nbb|b\ncde", Cmd::DeleteLines), "a\ncd|e");
    assert_eq!(cmd("a\nb|", Cmd::DeleteLines), "a|", "the last line takes its newline with it");
    assert_eq!(cmd("only|", Cmd::DeleteLines), "|");
    assert_eq!(cmd("a|\nb\nc|\nd", Cmd::DeleteLines), "b|\nd|");
    assert_eq!(cmd("a\n«b\nc»\nd", Cmd::DeleteLines), "a\nd|", "the cursor keeps its column");
}

#[test]
fn lines_are_inserted_below_and_above() {
    assert_eq!(cmd("  fo|o\nbar", Cmd::InsertLineBelow), "  foo\n  |\nbar");
    assert_eq!(cmd("  fo|o\nbar", Cmd::InsertLineAbove), "  |\n  foo\nbar");
    assert_eq!(cmd("if x {|\n}", Cmd::InsertLineBelow), "if x {\n    |\n}");
    assert_eq!(cmd("a|\nb|", Cmd::InsertLineBelow), "a\n|\nb\n|");
}

#[test]
fn line_comments_toggle_per_language() {
    let toggle = |marked: &str, file: &str| {
        let mut d = lang_doc(marked, file);
        d.run(Cmd::ToggleLineComment);
        show(&d)
    };
    assert_eq!(toggle("a: 1|", "x.yml"), "# a: 1|");
    assert_eq!(toggle("# a: 1|", "x.yml"), "a: 1|");
    assert_eq!(toggle("#a|", "x.sh"), "a|", "a comment without the space still uncomments");
    assert_eq!(toggle("  let x;|", "x.rs"), "  // let x;|");
    assert_eq!(toggle("  // let x;|", "x.rs"), "  let x;|");
    assert_eq!(toggle("select 1|", "q.sql"), "-- select 1|");
    assert_eq!(toggle("x = 1|", "q.lua"), "-- x = 1|");
    assert_eq!(toggle("key=1|", "php.ini"), "; key=1|");
    assert_eq!(toggle("<p>hi</p>|", "a.html"), "<!-- <p>hi</p>| -->");
    assert_eq!(toggle("<!-- <p>hi</p>| -->", "a.html"), "<p>hi</p>|");
    assert_eq!(toggle("x|", "unknown.zzz"), "# x|", "unknown files fall back to #");
    assert_eq!(toggle("«  a\n\n    b»", "x.py"), "«  # a\n\n  #   b»", "aligned at the least indentation, blank lines skipped");
    assert_eq!(toggle("«# a\nb»", "x.py"), "# «# a\n# b»", "a mixed block is commented again");
    assert_eq!(toggle("«  # a\n  #   b»", "x.py"), "«  a\n    b»");
    assert_eq!(toggle("|", "x.py"), "# |", "an empty line gets the token");
    assert_eq!(toggle("a|\nb\nc|", "x.py"), "# a|\nb\n# c|");
}

#[test]
fn block_comments_wrap_and_unwrap() {
    let toggle = |marked: &str, file: &str| {
        let mut d = lang_doc(marked, file);
        d.run(Cmd::ToggleBlockComment);
        show(&d)
    };
    assert_eq!(toggle("a «b c» d", "x.rs"), "a /* «b c» */ d");
    assert_eq!(toggle("a /* «b c» */ d", "x.rs"), "a «b c» d");
    assert_eq!(toggle("a «/* b c */» d", "x.rs"), "a «b c» d");
    assert_eq!(toggle("  let x|;", "x.ts"), "  /* let x|; */");
    assert_eq!(toggle("«<b>»", "a.xml"), "<!-- «<b>» -->");
    assert_eq!(toggle("«x»", "a.lua"), "--[[ «x» ]]");
    assert_eq!(toggle("x = 1|", "a.py"), "# x = 1|", "no block comment: the line comment is used");
}

#[test]
fn join_sort_trim_and_case() {
    assert_eq!(cmd("a|  \n   b\nc", Cmd::JoinLines), "a| b\nc");
    assert_eq!(cmd("«a\n  b\n  c»\nd", Cmd::JoinLines), "«a b c»\nd");
    assert_eq!(cmd("a|\n\nb", Cmd::JoinLines), "a|\nb", "an empty next line adds no space");
    assert_eq!(cmd("a|", Cmd::JoinLines), "a|");
    assert_eq!(cmd("«b\nC\na»\nz", Cmd::SortAscending), "«a\nb\nC»\nz");
    assert_eq!(cmd("«b\nC\na»\nz", Cmd::SortDescending), "«C\nb\na»\nz");
    assert_eq!(cmd("b|\nc\na\n", Cmd::SortAscending), "«a\nb\nc»\n", "no selection sorts the file, keeping the final newline");
    assert_eq!(cmd("a  \n\tb\t \nc|", Cmd::TrimTrailingWhitespace), "a\n\tb\nc|");
    assert_eq!(cmd("«héllo» wor|ld", Cmd::Uppercase), "«HÉLLO» WORLD|");
    assert_eq!(cmd("«HeLLo»", Cmd::Lowercase), "«hello»");
}

// ---- selection ---------------------------------------------------------------------

#[test]
fn select_line_and_all() {
    assert_eq!(cmd("a\nb|c\nd", Cmd::SelectLine), "a\n«bc\n»d");
    assert_eq!(run("a\nb|c\nd\ne", |d| (0..2).for_each(|_| d.select_lines())), "a\n«bc\nd\n»e", "again extends by a line");
    assert_eq!(cmd("a\nb|", Cmd::SelectLine), "a\n«b»");
    assert_eq!(cmd("a|\nb", Cmd::SelectAll), "«a\nb»");
}

#[test]
fn occurrences_become_cursors() {
    let mut d = doc("fo|o bar foo foobar Foo foo");
    d.add_next_occurrence();
    assert_eq!(show(&d), "«foo» bar foo foobar Foo foo", "first the word under the cursor");
    d.add_next_occurrence();
    assert_eq!(show(&d), "«foo» bar «foo» foobar Foo foo");
    d.add_next_occurrence();
    assert_eq!(show(&d), "«foo» bar «foo» foobar Foo «foo»", "whole word, matching case");
    d.add_next_occurrence();
    assert_eq!(d.sels().len(), 3, "nothing left to add");
    d.type_text("x");
    assert_eq!(show(&d), "x| bar x| foobar Foo x|");

    let mut d = doc("a «foo» foobar FOO");
    d.add_next_occurrence();
    assert_eq!(show(&d), "a «foo» «foo»bar FOO", "from a selection: substring");
    d.add_next_occurrence();
    assert_eq!(show(&d), "a «foo» «foo»bar «FOO»", "and case-insensitive unless match case is on");
    let mut d = doc("a «foo» FOO foo");
    d.occurrence_case = true;
    d.add_next_occurrence();
    assert_eq!(show(&d), "a «foo» FOO «foo»");
}

#[test]
fn skip_and_select_all_occurrences() {
    let mut d = doc("x|y xy xy xy");
    d.add_next_occurrence();
    d.add_next_occurrence();
    d.skip_occurrence();
    assert_eq!(show(&d), "«xy» xy «xy» xy", "the last added selection moved on");
    assert_eq!(cmd("a b|b a bb Bb bbb", Cmd::SelectAllOccurrences), "a «bb» a «bb» Bb bbb");
    assert_eq!(cmd("a «b»b a bb", Cmd::SelectAllOccurrences), "a «b»«b» a «b»«b»");
    assert_eq!(cmd("a «b»b a bb b", Cmd::ChangeAllOccurrences), "a «bb» a «bb» b", "always the whole word under the cursor");
    assert_eq!(cmd("| x", Cmd::SelectAllOccurrences), "| x");
}

#[test]
fn selection_expands_and_shrinks() {
    let mut d = doc("call(foo, \"ba|r baz\") + 1\nnext");
    let mut steps = Vec::new();
    for _ in 0..8 {
        d.expand_selection();
        steps.push(show(&d));
    }
    assert_eq!(
        steps,
        [
            "call(foo, \"«bar» baz\") + 1\nnext",
            "call(foo, \"«bar baz»\") + 1\nnext",
            "call(foo, «\"bar baz\"») + 1\nnext",
            "call(«foo, \"bar baz\"») + 1\nnext",
            "call«(foo, \"bar baz\")» + 1\nnext",
            "«call(foo, \"bar baz\") + 1»\nnext",
            "«call(foo, \"bar baz\") + 1\n»next",
            "«call(foo, \"bar baz\") + 1\nnext»",
        ]
    );
    for expected in steps.iter().rev().skip(1) {
        d.shrink_selection();
        assert_eq!(&show(&d), expected);
    }
    d.shrink_selection();
    assert_eq!(show(&d), "call(foo, \"ba|r baz\") + 1\nnext");
    d.shrink_selection();
    assert_eq!(show(&d), "call(foo, \"ba|r baz\") + 1\nnext", "nothing left to shrink");
    assert_eq!(cmd("{ a: [1, |2] }", Cmd::ExpandSelection), "{ a: [1, «2»] }");
}

#[test]
fn brackets_match_and_jump() {
    let d = doc("a(b[c]d)e");
    assert_eq!(d.matching_bracket(1), Some((1, 7)));
    assert_eq!(d.matching_bracket(8), Some((7, 1)), "the bracket just before the cursor");
    assert_eq!(d.matching_bracket(3), Some((3, 5)));
    assert_eq!(d.matching_bracket(0), None);
    assert_eq!(doc("(()").matching_bracket(0), None, "unbalanced");
    assert_eq!(d.enclosing_brackets(&(4..4)), Some((3, 5)));
    assert_eq!(d.enclosing_brackets(&(2..2)), Some((1, 7)));
    assert_eq!(cmd("a|(b[c]d)e", Cmd::JumpToBracket), "a(b[c]d)|e");
    assert_eq!(cmd("a(|b[c]d)e", Cmd::JumpToBracket), "a(b[c]d|)e");
    assert_eq!(cmd("a(b[c]d)|e", Cmd::JumpToBracket), "a|(b[c]d)e");
    assert_eq!(cmd("a(b[|c]d)e", Cmd::JumpToBracket), "a(b[c|]d)e");
    assert_eq!(cmd("a(b|[c]d)e", Cmd::JumpToBracket), "a(b[c]|d)e");
}

// ---- clipboard ---------------------------------------------------------------------

#[test]
fn copy_and_cut_without_a_selection_take_the_line() {
    let mut d = doc("one\ntw|o\nthree");
    assert_eq!(d.copy_text(), ("two\n".to_string(), true));
    assert_eq!(d.cut(), ("two\n".to_string(), true));
    assert_eq!(show(&d), "one\nth|ree");
    d.paste("two\n", true);
    assert_eq!(show(&d), "one\ntwo\nth|ree", "a copied line pastes above the cursor's line");
    d.undo();
    assert_eq!(show(&d), "one\nth|ree");
    let mut d = doc("a «b» c «d»");
    assert_eq!(d.copy_text(), ("b\nd".to_string(), false));
    assert_eq!(d.cut().0, "b\nd");
    assert_eq!(show(&d), "a | c |");
}

#[test]
fn paste_distributes_lines_over_cursors_when_counts_match() {
    assert_eq!(run("a| b| c|", |d| d.paste("1\n2\n3", false)), "a1| b2| c3|");
    assert_eq!(run("a| b| c|", |d| d.paste("1\r\n2\r\n3\r\n", false)), "a1| b2| c3|");
    assert_eq!(run("a| b|", |d| d.paste("1\n2\n3", false)), "a1\n2\n3| b1\n2\n3|", "otherwise every cursor gets all of it");
    assert_eq!(run("a«b»c", |d| d.paste("X\r\nY", false)), "aX\nY|c");
    assert_eq!(run("a«b»c", |d| d.paste("zz\n", true)), "azz\n|c", "a line pasted over a selection replaces it");
}

// ---- undo --------------------------------------------------------------------------

#[test]
fn undo_groups_typing_runs_and_restores_cursors() {
    let mut d = doc("|");
    for t in ["h", "e", "y", " ", "y", "o", "u"] {
        d.type_text(t);
    }
    assert!(d.undo());
    assert_eq!(show(&d), "hey |", "one word per step");
    d.undo();
    assert_eq!(show(&d), "hey|");
    d.undo();
    assert_eq!(show(&d), "|");
    assert!(!d.undo());
    assert!(d.redo() && d.redo() && d.redo());
    assert_eq!(show(&d), "hey you|");
    assert!(!d.redo());

    let mut d = doc("a|bc");
    d.type_text("x");
    d.move_by(Motion::Right, false);
    d.type_text("y");
    d.undo();
    assert_eq!(show(&d), "axb|c", "moving the cursor ends the typing run");

    let mut d = doc("a\nb|\nc|");
    d.run(Cmd::MoveLinesUp);
    d.type_text("!");
    d.run(Cmd::Undo);
    d.run(Cmd::Undo);
    assert_eq!(show(&d), "a\nb|\nc|", "every cursor comes back");
    d.run(Cmd::Redo);
    assert_eq!(show(&d), "b|\nc|\na");
    d.type_text("z");
    assert!(!d.can_redo(), "a new edit drops the redo stack");
}

// ---- find / replace ----------------------------------------------------------------

#[test]
fn replace_all_with_groups_is_one_undo_step() {
    let mut d = doc("host=a|\nport=b\nuser=c\n");
    let q = Query { text: r"^(\w+)=(\w+)$".into(), case: true, word: false, regex: true };
    let m = q.compile().unwrap().unwrap();
    let rep = Replacement { template: "$2: $1 ($&)".into(), regex: true, preserve_case: false };
    assert_eq!(find::replace_all(&mut d, &m, &rep, &[]), 3);
    assert_eq!(d.text(), "a: host (host=a)\nb: port (port=b)\nc: user (user=c)\n");
    assert!(d.undo());
    assert_eq!(show(&d), "host=a|\nport=b\nuser=c\n", "one step back, cursor restored");
    assert!(!d.can_undo());
    d.redo();
    assert_eq!(d.text(), "a: host (host=a)\nb: port (port=b)\nc: user (user=c)\n");
}

#[test]
fn replace_in_scope_and_marks_follow_edits() {
    let mut d = doc("a a a a");
    d.marks = vec![2..5];
    let m = Query::literal("a", true, false).compile().unwrap().unwrap();
    let rep = Replacement { template: "bbb".into(), ..Default::default() };
    let scope = d.marks.clone();
    assert_eq!(find::replace_all(&mut d, &m, &rep, &scope), 2);
    assert_eq!(d.text(), "a bbb bbb a");
    assert_eq!(d.marks, [2..9], "the scope grows with the replacements");
    d.undo();
    assert_eq!(d.marks, [2..5]);
    d.replace_and_select(0..1, "xyz");
    assert_eq!(show(&d), "«xyz» a a a");
    assert_eq!(d.marks, [4..7]);
    let preserve = Replacement { template: "tea".into(), preserve_case: true, ..Default::default() };
    let mut d = doc("Milk milk MILK");
    let m = Query::literal("milk", false, false).compile().unwrap().unwrap();
    find::replace_all(&mut d, &m, &preserve, &[]);
    assert_eq!(d.text(), "Tea tea TEA");
}

// ---- file conventions --------------------------------------------------------------

#[test]
fn line_endings_bom_and_trailing_newline_survive_an_edit() {
    use crate::remote_edit::{decode, encode};
    for (raw, crlf) in [(&b"a\r\nb\r\n"[..], true), (b"a\r\nb", true), (b"a\nb\n", false), (b"a\nb", false), (b"\xEF\xBB\xBFa\r\nb\r\n", true)] {
        let dec = decode(raw).unwrap();
        assert_eq!(dec.crlf, crlf);
        let untouched = Doc::new(dec.text.clone());
        assert_eq!(encode(untouched.text(), dec.crlf, dec.bom), raw, "unchanged text saves byte for byte");
        let mut d = Doc::new(dec.text.clone());
        d.set_caret(1);
        d.enter();
        d.type_text("x");
        let out = encode(d.text(), dec.crlf, dec.bom);
        let text = String::from_utf8_lossy(&out);
        assert_eq!(text.contains("\r\n"), crlf);
        assert_eq!(text.matches('\r').count(), if crlf { text.matches('\n').count() } else { 0 }, "no mixed endings");
        assert_eq!(out.ends_with(b"\n"), raw.ends_with(b"\n"), "trailing newline kept as it was");
        assert_eq!(out.starts_with(b"\xEF\xBB\xBF"), dec.bom);
    }
}

// ---- large files -------------------------------------------------------------------

fn big(bytes: usize) -> String {
    let line = "    server_name example.com; # the quick brown fox jumps over the lazy dog\n";
    let mut s = String::with_capacity(bytes + line.len());
    let mut i = 0;
    while s.len() < bytes {
        s.push_str(line);
        if i % 1000 == 0 {
            s.push_str("needle_marker = 42\n");
        }
        i += 1;
    }
    s
}

#[test]
fn large_buffers_stay_fast() {
    let text = big(5 * 1024 * 1024);
    let started = Instant::now();
    let mut d = Doc::new(text);
    assert!(d.buf.line_count() > 60_000);
    let load = started.elapsed();

    let started = Instant::now();
    let literal = Query::literal("needle_marker", false, false).compile().unwrap().unwrap();
    let hits = literal.find_all(d.text(), &[], MAX_MATCHES);
    assert!(hits.len() > 60);
    let regex = Query { text: r"needle_(\w+) = (\d+)".into(), case: true, word: false, regex: true }.compile().unwrap().unwrap();
    assert_eq!(regex.find_all(d.text(), &[], MAX_MATCHES).len(), hits.len());
    let common = Query::literal("fox", true, true).compile().unwrap().unwrap();
    assert_eq!(common.find_all(d.text(), &[], MAX_MATCHES).len(), MAX_MATCHES, "capped");
    let search = started.elapsed();

    let started = Instant::now();
    d.set_caret(d.buf.len() / 2);
    for _ in 0..50 {
        d.type_text("x");
    }
    d.enter();
    d.run(Cmd::MoveLinesUp);
    d.run(Cmd::ToggleLineComment);
    let typing = started.elapsed();

    let started = Instant::now();
    let n = find::replace_all(&mut d, &regex, &Replacement { template: "$1=$2".into(), regex: true, preserve_case: false }, &[]);
    assert_eq!(n, hits.len());
    assert!(d.undo());
    let replace = started.elapsed();

    // Generous bounds (an unoptimised test build on a busy CI machine): the point is to
    // catch anything quadratic, which would take minutes.
    for (what, took, limit_ms) in [("load", load, 1500), ("search", search, 3000), ("53 edits", typing, 3000), ("replace all + undo", replace, 3000)] {
        assert!(took.as_millis() < limit_ms, "{what} took {took:?}");
    }
}

#[test]
fn many_cursors_edit_in_one_pass() {
    let text: String = (0..20_000).map(|i| format!("item {i}\n")).collect();
    let mut d = Doc::new(text);
    let started = Instant::now();
    d.select(0..4);
    assert_eq!(d.select_all_occurrences(false), 10_000, "capped at the cursor limit");
    d.type_text("row");
    d.type_text("s");
    d.backspace();
    assert!(d.text().starts_with("row 0\nrow 1\n"));
    d.undo();
    d.undo();
    assert!(d.text().starts_with("item 0\n"));
    // An unoptimised build on a slow CI machine took 6 s; a quadratic pass would take minutes.
    assert!(started.elapsed().as_millis() < 30_000, "{:?}", started.elapsed());
}

#[test]
fn replace_ranges_maps_cursors() {
    let mut d = doc("ab|c");
    d.replace_ranges(vec![Edit::new(0..1, "xyz")]);
    assert_eq!(show(&d), "xyzb|c");
}
