//! Rendered tests of the editor tab: real key events through a headless egui harness,
//! and (with a GPU adapter) review screenshots of the find / replace widget and
//! multi-cursor editing: `cargo test --lib editor_screens -- --ignored`; PNGs land in
//! `target/ui-shots/editor-*.png`.

#![allow(clippy::single_range_in_vec_init)] // lists of selection ranges

use eframe::egui::{self, Event, Key, Vec2};
use egui_kittest::Harness;

use super::EditorView;
use crate::commands::EditorDoc;
use crate::keybindings::{self, Action};
use crate::profile::Profile;

const SAMPLE: &str = "use std::collections::HashMap;\n\n/// Counts the words of `text`.\nfn count(text: &str) -> HashMap<&str, usize> {\n    let mut counts = HashMap::new();\n    for word in text.split_whitespace() {\n        *counts.entry(word).or_insert(0) += 1;\n    }\n    counts\n}\n\nfn main() {\n    let counts = count(\"a b a\");\n    println!(\"{counts:?}\");\n}\n";

struct Rig {
    h: Harness<'static, EditorView>,
    _rt: tokio::runtime::Runtime,
}

fn view(name: &str, text: &str, rt: &tokio::runtime::Runtime) -> EditorView {
    let mut profile = Profile::new();
    profile.name = "api-prod-01".into();
    let doc = EditorDoc { profile, remote_path: format!("/srv/app/src/{name}"), bytes: text.as_bytes().to_vec(), sftp: None, pipeline_kb: 0 };
    EditorView::new(doc, rt.handle().clone(), egui::Context::default())
}

fn rig(name: &str, text: &str, theme: Option<&str>) -> Rig {
    let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
    let theme = theme.map(str::to_string);
    let mut themed = false;
    let builder = Harness::builder().with_size(Vec2::new(980.0, 520.0));
    let builder = if theme.is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_ui_state(
        move |ui, view: &mut EditorView| {
            if let Some(theme) = theme.as_deref().filter(|_| !std::mem::replace(&mut themed, true)) {
                crate::themes::apply(ui.ctx(), theme);
            }
            ui.painter().rect_filled(ui.max_rect(), 0.0, crate::theme::surface());
            view.ui(ui);
        },
        view(name, text, &rt),
    );
    h.run_steps(3);
    Rig { h, _rt: rt }
}

impl Rig {
    /// Presses the effective shortcut of `action` (both strokes of a chord).
    fn press(&mut self, action: Action) {
        let b = keybindings::binding(action).unwrap_or_else(|| panic!("{action:?} has no shortcut"));
        self.h.key_press_modifiers(b.first().modifiers(), b.first().egui_key().unwrap());
        self.h.run_steps(2);
        if let Some(second) = &b.chord {
            self.h.key_press_modifiers(second.modifiers(), second.egui_key().unwrap());
            self.h.run_steps(2);
        }
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run_steps(2);
    }

    fn keys(&mut self, modifiers: egui::Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run_steps(2);
    }

    fn text(&mut self, text: &str) {
        self.h.event(Event::Text(text.into()));
        self.h.run_steps(2);
    }

    fn doc_text(&self) -> String {
        self.h.state().doc().text().to_string()
    }

    fn selections(&self) -> Vec<std::ops::Range<usize>> {
        self.h.state().doc().sels().iter().map(|s| s.range()).collect()
    }
}

#[test]
fn typing_and_multi_cursor_keys_reach_the_document() {
    let mut r = rig("notes.txt", "foo bar foo\nfoo\n", None);
    r.text("x");
    assert_eq!(r.doc_text(), "xfoo bar foo\nfoo\n");
    assert!(r.h.state().is_dirty());
    r.press(Action::EditorUndo);
    assert_eq!(r.doc_text(), "foo bar foo\nfoo\n");
    assert!(!r.h.state().is_dirty(), "undo back to the saved text clears the unsaved mark");
    // Ctrl+D three times: the word, then the next two occurrences.
    for _ in 0..3 {
        r.press(Action::EditorAddNextOccurrence);
    }
    assert_eq!(r.selections(), [0..3, 8..11, 12..15]);
    r.text("qux");
    assert_eq!(r.doc_text(), "qux bar qux\nqux\n");
    r.key(Key::Escape);
    assert_eq!(r.selections().len(), 1, "Esc collapses to one cursor");
    r.press(Action::EditorRedo);
    r.press(Action::EditorUndo);
    assert_eq!(r.doc_text(), "foo bar foo\nfoo\n", "the multi-cursor typing is one undo step");
    // A cursor below, then typing on both lines.
    r.keys(keybindings::Binding::primary(Key::Home, false, false).modifiers(), Key::Home);
    r.press(Action::EditorAddCursorBelow);
    r.text("- ");
    assert_eq!(r.doc_text(), "- foo bar foo\n- foo\n");
}

#[test]
fn line_commands_and_chords_run_from_their_shortcuts() {
    let mut r = rig("main.rs", "let a = 1;   \nlet b = 2;\n", None);
    r.press(Action::EditorLineComment);
    assert_eq!(r.doc_text(), "// let a = 1;   \nlet b = 2;\n");
    r.press(Action::EditorMoveLinesDown);
    assert_eq!(r.doc_text(), "let b = 2;\n// let a = 1;   \n");
    r.press(Action::EditorCopyLinesDown);
    assert_eq!(r.doc_text(), "let b = 2;\n// let a = 1;   \n// let a = 1;   \n");
    r.press(Action::EditorDeleteLines);
    assert_eq!(r.doc_text(), "let b = 2;\n// let a = 1;   \n");
    // Ctrl+K Ctrl+X: the first key waits for the second.
    let chord = keybindings::binding(Action::EditorTrimWhitespace).unwrap();
    r.keys(chord.first().modifiers(), chord.first().egui_key().unwrap());
    assert!(r.h.state().code.chord_label().is_some(), "the chord is pending");
    assert_eq!(r.doc_text(), "let b = 2;\n// let a = 1;   \n");
    let second = chord.chord.as_deref().unwrap();
    r.keys(second.modifiers(), second.egui_key().unwrap());
    assert_eq!(r.doc_text(), "let b = 2;\n// let a = 1;\n");
    assert!(r.h.state().code.chord_label().is_none());
    // Enter keeps the indentation; Tab indents with the detected unit.
    r.key(Key::Tab);
    r.text("x");
    r.key(Key::Enter);
    r.text("y");
    assert!(r.doc_text().contains("    x\n    y"), "{:?}", r.doc_text());
}

#[test]
fn find_and_replace_from_the_keyboard() {
    let mut r = rig("notes.txt", "one two one\nONE one\n", None);
    r.press(Action::EditorFind);
    assert!(r.h.state().find.open);
    assert_eq!(r.h.state().find.query, "one", "seeded from the word at the cursor");
    r.text("on");
    assert_eq!(r.selections(), [0..2], "typing jumps to the first match");
    r.text("e");
    assert_eq!(r.h.state().find.matches().len(), 4);
    assert_eq!(r.selections(), [0..3]);
    r.key(Key::Enter);
    assert_eq!(r.selections(), [8..11]);
    r.keys(egui::Modifiers::SHIFT, Key::Enter);
    assert_eq!(r.selections(), [0..3]);
    r.press(Action::EditorMatchCase);
    assert_eq!(r.h.state().find.matches().len(), 3, "match case drops ONE");
    r.press(Action::EditorFindNext);
    assert_eq!(r.selections(), [8..11]);
    // Esc closes the widget and keeps the selection in the text.
    r.key(Key::Escape);
    assert!(!r.h.state().find.open);
    assert_eq!(r.selections(), [8..11]);
    r.text("1");
    assert_eq!(r.doc_text(), "one two 1\nONE one\n", "the keyboard is back in the text");
    // Replace: Ctrl+H, type the replacement, replace all.
    r.press(Action::EditorReplace);
    assert!(r.h.state().find.replace_open);
    r.text("one");
    r.key(Key::Tab);
    r.text("uno");
    r.press(Action::EditorReplaceAll);
    assert_eq!(r.doc_text(), "uno two 1\nONE uno\n");
    r.key(Key::Escape);
    r.press(Action::EditorUndo);
    assert_eq!(r.doc_text(), "one two 1\nONE one\n", "replace all is one undo step");
}

#[test]
fn go_to_line_takes_a_line_and_column() {
    let mut r = rig("notes.txt", "alpha\nbeta\ngamma\n", None);
    r.press(Action::EditorGotoLine);
    assert!(r.h.state().goto.is_some());
    r.text("3:4");
    r.key(Key::Enter);
    assert!(r.h.state().goto.is_none());
    assert_eq!(r.h.state().doc().line_col(), (3, 4));
    r.text("!");
    assert_eq!(r.doc_text(), "alpha\nbeta\ngam!ma\n");
}

#[test]
fn a_focused_editor_shadows_app_shortcuts_on_its_keys() {
    let mut r = rig("notes.txt", "a\n", None);
    r.h.run_steps(2);
    let shadow = keybindings::EditorShadow::current(&r.h.ctx).expect("the editor has focus");
    let delete_lines = keybindings::binding(Action::EditorDeleteLines).unwrap();
    assert!(shadow.hides(&delete_lines));
    assert!(!shadow.hides(&keybindings::binding(Action::CommandPalette).unwrap()), "the palette stays reachable");
    assert!(!shadow.hides(&keybindings::binding(Action::CloseTab).unwrap()));
}

fn save(r: &mut Rig, name: &str) {
    r.h.run_steps(4);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/ui-shots");
    std::fs::create_dir_all(&dir).unwrap();
    r.h.render().expect("render").save(dir.join(format!("editor-{name}.png"))).unwrap();
}

#[test]
#[ignore]
fn editor_screens() {
    for (tag, theme) in [("night", "Tether Night"), ("day", "Tether Day")] {
        // Find / replace with a regex, the current match and the counter.
        let mut r = rig("main.rs", SAMPLE, Some(theme));
        r.press(Action::EditorReplace);
        r.text("counts?");
        r.press(Action::EditorRegex);
        r.key(Key::Tab);
        r.text("total");
        r.key(Key::Enter);
        save(&mut r, &format!("find-replace-{tag}"));

        // An invalid regex.
        let mut r = rig("main.rs", SAMPLE, Some(theme));
        r.press(Action::EditorFind);
        r.press(Action::EditorRegex);
        r.text("count(");
        save(&mut r, &format!("find-invalid-regex-{tag}"));

        // Multi-cursor: every occurrence of a word.
        let mut r = rig("main.rs", SAMPLE, Some(theme));
        r.press(Action::EditorGotoLine);
        r.text("5:14");
        r.key(Key::Enter);
        r.press(Action::EditorSelectAllOccurrences);
        save(&mut r, &format!("multi-cursor-{tag}"));

        // Column selection and cursors added below.
        let mut r = rig("main.rs", SAMPLE, Some(theme));
        r.press(Action::EditorGotoLine);
        r.text("5:5");
        r.key(Key::Enter);
        for _ in 0..4 {
            r.press(Action::EditorColumnSelectDown);
        }
        for _ in 0..3 {
            r.press(Action::EditorColumnSelectRight);
        }
        save(&mut r, &format!("column-select-{tag}"));

        // Go to line.
        let mut r = rig("main.rs", SAMPLE, Some(theme));
        r.press(Action::EditorGotoLine);
        r.text("12:5");
        save(&mut r, &format!("goto-line-{tag}"));
    }
}
