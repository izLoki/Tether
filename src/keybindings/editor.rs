//! The text editor's keys: the rebindable editor actions with their VS Code defaults on
//! Windows / Linux and macOS, and the fixed navigation keys (arrows, Home / End,
//! Backspace...). `docs/editor.md` is generated from these tables.

use eframe::egui::{Key, Modifiers};

use super::{Action, Binding};
use crate::editor::Cmd;
use crate::editor::motion::{Dir, Motion};

/// The platform's application modifier: Ctrl on Windows / Linux, Command on macOS.
pub const P: u8 = 1;
/// The physical Control key on every platform.
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;
pub const SHIFT: u8 = 8;

/// One key press: a key and modifier bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke(pub Key, pub u8);

impl Stroke {
    pub fn binding(self, mac: bool) -> Binding {
        let has = |bit: u8| self.1 & bit != 0;
        Binding { key: self.0.name().to_string(), ctrl: has(CTRL) || (has(P) && !mac), mac_cmd: has(P) && mac, shift: has(SHIFT), alt: has(ALT), chord: None }
    }

    fn matches(self, key: Key, m: Modifiers, mac: bool, ignore_shift: bool) -> bool {
        let b = self.binding(mac);
        key == self.0 && m.ctrl == b.ctrl && m.mac_cmd == b.mac_cmd && m.alt == b.alt && (ignore_shift || m.shift == b.shift)
    }
}

/// Default keys of an editor action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    None,
    One(Stroke),
    /// Two presses in a row (`Ctrl+K Ctrl+D`).
    Chord(Stroke, Stroke),
}

impl Keys {
    pub fn binding(self, mac: bool) -> Option<Binding> {
        match self {
            Keys::None => None,
            Keys::One(s) => Some(s.binding(mac)),
            Keys::Chord(a, b) => Some(a.binding(mac).then(b.binding(mac))),
        }
    }
}

/// Where an editor action applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only while the text has keyboard focus.
    Text,
    /// Also while the find / replace widget has it.
    Widget,
}

pub struct Row {
    pub action: Action,
    pub cmd: Cmd,
    pub title: &'static str,
    /// Extra words that find the action in the command palette.
    pub keywords: &'static str,
    pub scope: Scope,
    pub win: Keys,
    /// `None` here means "the same as Windows / Linux" (with ⌘ for Ctrl).
    pub mac: Option<Keys>,
}

impl Row {
    pub fn keys(&self, mac: bool) -> Keys {
        if mac { self.mac.unwrap_or(self.win) } else { self.win }
    }
}

const fn one(key: Key, mods: u8) -> Keys {
    Keys::One(Stroke(key, mods))
}

const fn chord(a: Key, b: Key) -> Keys {
    Keys::Chord(Stroke(a, P), Stroke(b, P))
}

const fn row(action: Action, cmd: Cmd, title: &'static str, win: Keys) -> Row {
    Row { action, cmd, title, keywords: "", scope: Scope::Text, win, mac: None }
}

impl Row {
    const fn mac(mut self, keys: Keys) -> Self {
        self.mac = Some(keys);
        self
    }

    const fn widget(mut self) -> Self {
        self.scope = Scope::Widget;
        self
    }

    const fn words(mut self, keywords: &'static str) -> Self {
        self.keywords = keywords;
        self
    }
}

use Action as A;

/// Every rebindable editor action, in the order the shortcut list shows them.
pub static ROWS: &[Row] = &[
    row(A::EditorSave, Cmd::Save, "Save file to the server", one(Key::S, P)).widget().words("upload write"),
    row(A::EditorUndo, Cmd::Undo, "Undo", one(Key::Z, P)),
    row(A::EditorRedo, Cmd::Redo, "Redo", one(Key::Y, P)).mac(one(Key::Z, P | SHIFT)),
    row(A::EditorRedoAlt, Cmd::Redo, "Redo (second shortcut)", one(Key::Z, P | SHIFT)).mac(Keys::None),
    // Find and replace.
    row(A::EditorFind, Cmd::Find, "Find", one(Key::F, P)).widget().words("search"),
    row(A::EditorReplace, Cmd::Replace, "Replace", one(Key::H, P)).mac(one(Key::F, P | ALT)).widget().words("find substitute"),
    row(A::EditorFindNext, Cmd::FindNext, "Find next", one(Key::F3, 0)).mac(one(Key::G, P)).widget().words("match"),
    row(A::EditorFindPrevious, Cmd::FindPrevious, "Find previous", one(Key::F3, SHIFT)).mac(one(Key::G, P | SHIFT)).widget().words("match"),
    row(A::EditorMatchCase, Cmd::ToggleMatchCase, "Find: toggle match case", one(Key::C, ALT)).mac(one(Key::C, P | ALT)).widget(),
    row(A::EditorWholeWord, Cmd::ToggleWholeWord, "Find: toggle whole word", one(Key::W, ALT)).mac(one(Key::W, P | ALT)).widget(),
    row(A::EditorRegex, Cmd::ToggleRegex, "Find: toggle regular expression", one(Key::R, ALT)).mac(one(Key::R, P | ALT)).widget().words("regex"),
    row(A::EditorFindInSelection, Cmd::ToggleFindInSelection, "Find: toggle find in selection", one(Key::L, ALT)).mac(one(Key::L, P | ALT)).widget(),
    row(A::EditorPreserveCase, Cmd::TogglePreserveCase, "Replace: toggle preserve case", one(Key::P, ALT)).mac(one(Key::P, P | ALT)).widget(),
    row(A::EditorReplaceOne, Cmd::ReplaceOne, "Replace this match", one(Key::Num1, P | SHIFT)).widget(),
    row(A::EditorReplaceAll, Cmd::ReplaceAll, "Replace all matches", one(Key::Enter, P | ALT)).widget(),
    row(A::EditorGotoLine, Cmd::GotoLine, "Go to line / column", one(Key::G, P)).mac(one(Key::G, CTRL)).widget().words("jump"),
    // Selection and multi-cursor.
    row(A::EditorSelectAll, Cmd::SelectAll, "Select all", one(Key::A, P)),
    row(A::EditorSelectLine, Cmd::SelectLine, "Select line", one(Key::L, P)),
    row(A::EditorExpandSelection, Cmd::ExpandSelection, "Expand selection", one(Key::ArrowRight, SHIFT | ALT))
        .mac(one(Key::ArrowRight, CTRL | SHIFT | P))
        .words("grow smart"),
    row(A::EditorShrinkSelection, Cmd::ShrinkSelection, "Shrink selection", one(Key::ArrowLeft, SHIFT | ALT)).mac(one(Key::ArrowLeft, CTRL | SHIFT | P)),
    row(A::EditorAddNextOccurrence, Cmd::AddNextOccurrence, "Add next occurrence to the selection", one(Key::D, P)).words("multi cursor match"),
    row(A::EditorSkipOccurrence, Cmd::SkipOccurrence, "Skip this occurrence, select the next", chord(Key::K, Key::D)).words("multi cursor match"),
    row(A::EditorSelectAllOccurrences, Cmd::SelectAllOccurrences, "Select all occurrences", one(Key::L, P | SHIFT)).widget().words("multi cursor matches"),
    row(A::EditorChangeAllOccurrences, Cmd::ChangeAllOccurrences, "Select all occurrences of the word", one(Key::F2, P)).words("change rename multi cursor"),
    row(A::EditorAddCursorAbove, Cmd::AddCursorAbove, "Add cursor above", one(Key::ArrowUp, P | ALT)).words("multi"),
    row(A::EditorAddCursorBelow, Cmd::AddCursorBelow, "Add cursor below", one(Key::ArrowDown, P | ALT)).words("multi"),
    row(A::EditorColumnSelectLeft, Cmd::ColumnSelect(Dir::Left), "Column selection: left", one(Key::ArrowLeft, P | SHIFT | ALT)).words("box block"),
    row(A::EditorColumnSelectRight, Cmd::ColumnSelect(Dir::Right), "Column selection: right", one(Key::ArrowRight, P | SHIFT | ALT)).words("box block"),
    row(A::EditorColumnSelectUp, Cmd::ColumnSelect(Dir::Up), "Column selection: up", one(Key::ArrowUp, P | SHIFT | ALT)).words("box block"),
    row(A::EditorColumnSelectDown, Cmd::ColumnSelect(Dir::Down), "Column selection: down", one(Key::ArrowDown, P | SHIFT | ALT)).words("box block"),
    // Lines.
    row(A::EditorMoveLinesUp, Cmd::MoveLinesUp, "Move line up", one(Key::ArrowUp, ALT)),
    row(A::EditorMoveLinesDown, Cmd::MoveLinesDown, "Move line down", one(Key::ArrowDown, ALT)),
    row(A::EditorCopyLinesUp, Cmd::CopyLinesUp, "Copy line up", one(Key::ArrowUp, SHIFT | ALT)).words("duplicate"),
    row(A::EditorCopyLinesDown, Cmd::CopyLinesDown, "Copy line down", one(Key::ArrowDown, SHIFT | ALT)).words("duplicate"),
    row(A::EditorDeleteLines, Cmd::DeleteLines, "Delete line", one(Key::K, P | SHIFT)).words("remove"),
    row(A::EditorInsertLineBelow, Cmd::InsertLineBelow, "Insert line below", one(Key::Enter, P)),
    row(A::EditorInsertLineAbove, Cmd::InsertLineAbove, "Insert line above", one(Key::Enter, P | SHIFT)),
    row(A::EditorIndent, Cmd::Indent, "Indent line", one(Key::CloseBracket, P)),
    row(A::EditorOutdent, Cmd::Outdent, "Outdent line", one(Key::OpenBracket, P)).words("unindent dedent"),
    row(A::EditorLineComment, Cmd::ToggleLineComment, "Toggle line comment", one(Key::Slash, P)),
    row(A::EditorBlockComment, Cmd::ToggleBlockComment, "Toggle block comment", one(Key::A, SHIFT | ALT)),
    row(A::EditorJumpToBracket, Cmd::JumpToBracket, "Go to matching bracket", one(Key::Backslash, P | SHIFT)).words("jump brace parenthesis"),
    // Ctrl+J is VS Code's panel toggle on Windows / Linux; join lines is unbound there too.
    row(A::EditorJoinLines, Cmd::JoinLines, "Join lines", Keys::None).mac(one(Key::J, CTRL)),
    row(A::EditorUppercase, Cmd::Uppercase, "Transform to uppercase", Keys::None).words("case capital"),
    row(A::EditorLowercase, Cmd::Lowercase, "Transform to lowercase", Keys::None).words("case"),
    row(A::EditorTrimWhitespace, Cmd::TrimTrailingWhitespace, "Trim trailing whitespace", chord(Key::K, Key::X)).words("spaces"),
    row(A::EditorSortAscending, Cmd::SortAscending, "Sort lines ascending", Keys::None),
    row(A::EditorSortDescending, Cmd::SortDescending, "Sort lines descending", Keys::None),
    // View.
    row(A::EditorWordWrap, Cmd::ToggleWordWrap, "Toggle word wrap", one(Key::Z, ALT)).widget().words("soft wrap"),
    row(A::EditorZoomIn, Cmd::ZoomIn, "Editor: larger font", one(Key::Equals, P)).widget().words("zoom in bigger"),
    row(A::EditorZoomOut, Cmd::ZoomOut, "Editor: smaller font", one(Key::Minus, P)).widget().words("zoom out"),
    row(A::EditorZoomReset, Cmd::ZoomReset, "Editor: reset font size", one(Key::Num0, P)).widget().words("zoom"),
];

pub fn row_of(action: Action) -> Option<&'static Row> {
    ROWS.iter().find(|r| r.action == action)
}

/// A key the editor always handles itself (not rebindable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fixed {
    /// Moves every cursor; Shift extends the selections.
    Move(Motion),
    DeleteLeft,
    DeleteRight,
    DeleteWordLeft,
    DeleteWordRight,
    DeleteToLineStart,
    DeleteToLineEnd,
    Enter,
    Tab,
    Outdent,
    /// One cursor, then no selection; closes the find widget first.
    Escape,
    ScrollUp,
    ScrollDown,
}

pub struct FixedRow {
    pub what: Fixed,
    pub title: &'static str,
    /// Shift is not part of the key: it extends the selection.
    pub shift_extends: bool,
    pub win: &'static [Stroke],
    pub mac: &'static [Stroke],
}

const fn moves(m: Motion, title: &'static str, win: &'static [Stroke], mac: &'static [Stroke]) -> FixedRow {
    FixedRow { what: Fixed::Move(m), title, shift_extends: true, win, mac }
}

const fn fixed(what: Fixed, title: &'static str, win: &'static [Stroke], mac: &'static [Stroke]) -> FixedRow {
    FixedRow { what, title, shift_extends: false, win, mac }
}

use Key as K;

/// The editor's fixed keys. On macOS words move with Option and Command-arrows go to
/// the line / document edges, as in every Mac text field.
pub static FIXED: &[FixedRow] = &[
    moves(Motion::Left, "Cursor left", &[Stroke(K::ArrowLeft, 0)], &[Stroke(K::ArrowLeft, 0)]),
    moves(Motion::Right, "Cursor right", &[Stroke(K::ArrowRight, 0)], &[Stroke(K::ArrowRight, 0)]),
    moves(Motion::Up, "Cursor up", &[Stroke(K::ArrowUp, 0)], &[Stroke(K::ArrowUp, 0)]),
    moves(Motion::Down, "Cursor down", &[Stroke(K::ArrowDown, 0)], &[Stroke(K::ArrowDown, 0)]),
    moves(Motion::WordLeft, "Word left", &[Stroke(K::ArrowLeft, P)], &[Stroke(K::ArrowLeft, ALT)]),
    moves(Motion::WordRight, "Word right", &[Stroke(K::ArrowRight, P)], &[Stroke(K::ArrowRight, ALT)]),
    moves(Motion::Home, "Line start (first non-blank, then column 1)", &[Stroke(K::Home, 0)], &[Stroke(K::Home, 0), Stroke(K::ArrowLeft, P)]),
    moves(Motion::LineEnd, "Line end", &[Stroke(K::End, 0)], &[Stroke(K::End, 0), Stroke(K::ArrowRight, P)]),
    moves(Motion::DocStart, "Start of the file", &[Stroke(K::Home, P)], &[Stroke(K::ArrowUp, P), Stroke(K::Home, P)]),
    moves(Motion::DocEnd, "End of the file", &[Stroke(K::End, P)], &[Stroke(K::ArrowDown, P), Stroke(K::End, P)]),
    moves(Motion::PageUp, "Page up", &[Stroke(K::PageUp, 0)], &[Stroke(K::PageUp, 0)]),
    moves(Motion::PageDown, "Page down", &[Stroke(K::PageDown, 0)], &[Stroke(K::PageDown, 0)]),
    fixed(Fixed::DeleteLeft, "Delete left", &[Stroke(K::Backspace, 0), Stroke(K::Backspace, SHIFT)], &[Stroke(K::Backspace, 0), Stroke(K::Backspace, SHIFT)]),
    fixed(Fixed::DeleteRight, "Delete right", &[Stroke(K::Delete, 0)], &[Stroke(K::Delete, 0)]),
    fixed(Fixed::DeleteWordLeft, "Delete word left", &[Stroke(K::Backspace, P)], &[Stroke(K::Backspace, ALT)]),
    fixed(Fixed::DeleteWordRight, "Delete word right", &[Stroke(K::Delete, P)], &[Stroke(K::Delete, ALT)]),
    fixed(Fixed::DeleteToLineStart, "Delete to the line start", &[Stroke(K::Backspace, P | SHIFT)], &[Stroke(K::Backspace, P)]),
    fixed(Fixed::DeleteToLineEnd, "Delete to the line end", &[Stroke(K::Delete, P | SHIFT)], &[Stroke(K::Delete, P)]),
    fixed(Fixed::Enter, "New line (keeps the indentation)", &[Stroke(K::Enter, 0), Stroke(K::Enter, SHIFT)], &[Stroke(K::Enter, 0), Stroke(K::Enter, SHIFT)]),
    fixed(Fixed::Tab, "Indent (the lines of a multi-line selection)", &[Stroke(K::Tab, 0)], &[Stroke(K::Tab, 0)]),
    fixed(Fixed::Outdent, "Outdent", &[Stroke(K::Tab, SHIFT)], &[Stroke(K::Tab, SHIFT)]),
    fixed(Fixed::Escape, "Close find, then one cursor, then no selection", &[Stroke(K::Escape, 0)], &[Stroke(K::Escape, 0)]),
    fixed(Fixed::ScrollUp, "Scroll one line up", &[Stroke(K::ArrowUp, P)], &[Stroke(K::PageUp, CTRL)]),
    fixed(Fixed::ScrollDown, "Scroll one line down", &[Stroke(K::ArrowDown, P)], &[Stroke(K::PageDown, CTRL)]),
];

/// The fixed key for a key press on the given platform, and whether Shift extends.
pub fn fixed_for(key: Key, m: Modifiers, mac: bool) -> Option<(Fixed, bool)> {
    FIXED.iter().find_map(|r| {
        let strokes = if mac { r.mac } else { r.win };
        strokes.iter().any(|s| s.matches(key, m, mac, r.shift_extends)).then_some((r.what, r.shift_extends && m.shift))
    })
}

/// [`fixed_for`] on this platform.
pub fn fixed_key(key: Key, m: Modifiers) -> Option<(Fixed, bool)> {
    fixed_for(key, m, cfg!(target_os = "macos"))
}

/// The editor action bound to a key press, honouring chords: `pending` is the first
/// stroke of a chord pressed just before.
pub enum Hit {
    Action(&'static Row),
    /// First stroke of a chord: wait for the second.
    ChordStart(Binding),
    None,
}

pub fn action_for(key: Key, m: Modifiers, pending: Option<&Binding>) -> Hit {
    let mut chord_start = None;
    for r in ROWS {
        let Some(b) = super::binding(r.action) else { continue };
        match (&b.chord, pending) {
            (Some(second), Some(first)) if b.first() == *first && second.matches(key, m) => return Hit::Action(r),
            (None, None) if b.matches(key, m) => return Hit::Action(r),
            (Some(_), None) if b.matches(key, m) => chord_start = Some(b.first()),
            _ => {}
        }
    }
    chord_start.map_or(Hit::None, Hit::ChordStart)
}

/// The markdown shortcut tables of `docs/editor.md`.
pub fn docs_tables() -> String {
    let label = |k: Keys, mac: bool| k.binding(mac).map_or_else(|| "—".to_string(), |b| format!("`{}`", b.label_for(mac)));
    let mut out = String::from("| Action | Windows / Linux | macOS |\n|---|---|---|\n");
    for r in ROWS {
        out.push_str(&format!("| {} | {} | {} |\n", r.title, label(r.keys(false), false), label(r.keys(true), true)));
    }
    out.push_str("\n| Fixed key | Windows / Linux | macOS |\n|---|---|---|\n");
    for r in FIXED {
        let list = |strokes: &[Stroke], mac: bool| {
            let mut labels: Vec<String> = strokes.iter().map(|s| format!("`{}`", s.binding(mac).label_for(mac))).collect();
            labels.dedup();
            labels.join(", ")
        };
        let shift = if r.shift_extends { " (+`Shift` selects)" } else { "" };
        out.push_str(&format!("| {}{shift} | {} | {} |\n", r.title, list(r.win, false), list(r.mac, true)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Context, Group, conflicts, overlaps};
    use super::*;

    #[test]
    fn the_table_covers_every_editor_action_once() {
        let editor: Vec<Action> = Action::ALL.into_iter().filter(|a| a.group() == Group::Editor).collect();
        assert_eq!(editor.len(), ROWS.len());
        for a in editor {
            assert_eq!(ROWS.iter().filter(|r| r.action == a).count(), 1, "{a:?}");
            assert_eq!(a.context(), Context::Editor);
        }
        for mac in [false, true] {
            let mut seen = std::collections::HashSet::new();
            for r in ROWS {
                if let Some(b) = r.keys(mac).binding(mac) {
                    assert!(seen.insert(b.label_for(mac)), "duplicate editor default {} (mac: {mac})", b.label_for(mac));
                }
            }
        }
    }

    /// Every editor default that equals a shortcut of the rest of the app: the editor's
    /// wins while the editor has keyboard focus. A new overlap must be added here (and
    /// to `docs/editor.md`) on purpose.
    #[test]
    fn overlaps_with_app_shortcuts_are_the_documented_ones() {
        let mut found: Vec<(Action, Action)> = ROWS
            .iter()
            .flat_map(|r| r.action.default_binding().map(|b| overlaps(r.action, &b)).unwrap_or_default().into_iter().map(|o| (r.action, o)))
            .collect();
        found.sort_by_key(|p| format!("{p:?}"));
        #[cfg(not(target_os = "macos"))]
        let mut expected = vec![
            (A::EditorDeleteLines, A::KeyManager),
            (A::EditorSelectAllOccurrences, A::QuickConnect),
            (A::EditorInsertLineAbove, A::ZoomPane),
            (A::EditorCopyLinesUp, A::FocusPaneUp),
            (A::EditorCopyLinesDown, A::FocusPaneDown),
            (A::EditorExpandSelection, A::FocusPaneRight),
            (A::EditorShrinkSelection, A::FocusPaneLeft),
            (A::EditorMoveLinesUp, A::SftpUp),
            (A::EditorZoomIn, A::FontBigger),
            (A::EditorZoomReset, A::FontReset),
        ];
        #[cfg(target_os = "macos")]
        let mut expected = vec![
            (A::EditorAddNextOccurrence, A::SplitRight),
            (A::EditorDeleteLines, A::KeyManager),
            (A::EditorSelectAllOccurrences, A::QuickConnect),
            (A::EditorInsertLineAbove, A::ZoomPane),
            (A::EditorAddCursorAbove, A::FocusPaneUp),
            (A::EditorAddCursorBelow, A::FocusPaneDown),
            (A::EditorIndent, A::SftpForward),
            (A::EditorOutdent, A::SftpBack),
            (A::EditorZoomIn, A::FontBigger),
            (A::EditorZoomOut, A::FontSmaller),
            (A::EditorZoomReset, A::FontReset),
        ];
        expected.sort_by_key(|p| format!("{p:?}"));
        assert_eq!(found, expected);
        // Sharing a key across the two tables is not a conflict; inside one it is.
        let delete = A::EditorDeleteLines.default_binding().unwrap();
        assert!(conflicts(A::EditorDeleteLines, &delete).is_empty());
        assert_eq!(conflicts(A::EditorSave, &delete), [A::EditorDeleteLines]);
    }

    #[test]
    fn fixed_keys_follow_each_platform() {
        let m = |ctrl: bool, cmd: bool, alt: bool, shift: bool| Modifiers { ctrl, mac_cmd: cmd, alt, shift, command: ctrl || cmd };
        // Windows / Linux: Ctrl moves by word, Ctrl+Home / End go to the file edges.
        assert_eq!(fixed_for(Key::ArrowLeft, m(true, false, false, false), false), Some((Fixed::Move(Motion::WordLeft), false)));
        assert_eq!(fixed_for(Key::ArrowRight, m(true, false, false, true), false), Some((Fixed::Move(Motion::WordRight), true)));
        assert_eq!(fixed_for(Key::Home, m(true, false, false, false), false), Some((Fixed::Move(Motion::DocStart), false)));
        assert_eq!(fixed_for(Key::Backspace, m(true, false, false, false), false), Some((Fixed::DeleteWordLeft, false)));
        assert_eq!(fixed_for(Key::ArrowLeft, m(false, false, true, false), false), None, "Alt+Left is not an editor key on Windows");
        // macOS: Option moves by word, Command goes to the line / file edges.
        assert_eq!(fixed_for(Key::ArrowLeft, m(false, false, true, false), true), Some((Fixed::Move(Motion::WordLeft), false)));
        assert_eq!(fixed_for(Key::ArrowLeft, m(false, true, false, true), true), Some((Fixed::Move(Motion::Home), true)));
        assert_eq!(fixed_for(Key::ArrowRight, m(false, true, false, false), true), Some((Fixed::Move(Motion::LineEnd), false)));
        assert_eq!(fixed_for(Key::ArrowUp, m(false, true, false, false), true), Some((Fixed::Move(Motion::DocStart), false)));
        assert_eq!(fixed_for(Key::ArrowDown, m(false, true, false, true), true), Some((Fixed::Move(Motion::DocEnd), true)));
        assert_eq!(fixed_for(Key::Backspace, m(false, false, true, false), true), Some((Fixed::DeleteWordLeft, false)));
        assert_eq!(fixed_for(Key::Backspace, m(false, true, false, false), true), Some((Fixed::DeleteToLineStart, false)));
        assert_eq!(fixed_for(Key::ArrowLeft, m(true, false, false, false), true), None, "Control-arrows are left to macOS");
        for mac in [false, true] {
            assert_eq!(fixed_for(Key::Tab, m(false, false, false, true), mac), Some((Fixed::Outdent, false)));
            assert_eq!(fixed_for(Key::PageDown, m(false, false, false, true), mac), Some((Fixed::Move(Motion::PageDown), true)));
            assert_eq!(fixed_for(Key::A, m(false, false, false, false), mac), None);
        }
    }

    #[test]
    fn defaults_use_the_platform_modifier_and_vs_code_keys() {
        let label = |a: Action, mac: bool| row_of(a).unwrap().keys(mac).binding(mac).map(|b| b.label_for(mac)).unwrap_or_default();
        assert_eq!((label(A::EditorFind, false), label(A::EditorFind, true)), ("Ctrl+F".into(), "⌘+F".into()));
        assert_eq!((label(A::EditorReplace, false), label(A::EditorReplace, true)), ("Ctrl+H".into(), "⌘+Option+F".into()));
        assert_eq!((label(A::EditorSkipOccurrence, false), label(A::EditorSkipOccurrence, true)), ("Ctrl+K Ctrl+D".into(), "⌘+K ⌘+D".into()));
        assert_eq!((label(A::EditorRedo, false), label(A::EditorRedo, true)), ("Ctrl+Y".into(), "⌘+Shift+Z".into()));
        assert_eq!((label(A::EditorJoinLines, false), label(A::EditorJoinLines, true)), (String::new(), "Ctrl+J".into()));
        assert_eq!(label(A::EditorExpandSelection, true), "Ctrl+⌘+Shift+→");
        assert_eq!(A::EditorFind.default_binding(), Some(Binding::primary(Key::F, false, false)), "the table's P is Binding::primary");
        assert_eq!(A::EditorDeleteLines.default_binding(), Some(Binding::primary(Key::K, true, false)));
    }

    #[test]
    fn chords_serialize_and_old_bindings_still_load() {
        let chord = A::EditorSkipOccurrence.default_binding().unwrap();
        assert!(chord.chord.is_some());
        let text = serde_json::to_string(&chord).unwrap();
        assert_eq!(serde_json::from_str::<Binding>(&text).unwrap(), chord);
        let single = serde_json::to_string(&Binding::new(Key::D, true, false, false)).unwrap();
        assert!(!single.contains("chord"), "single shortcuts are written as before: {single}");
        let old: Binding = serde_json::from_str(r#"{"key":"D","ctrl":true,"shift":true}"#).unwrap();
        assert_eq!(old, Binding::new(Key::D, true, true, false));
        // A settings file from before the editor actions, and one with an editor override.
        #[derive(serde::Deserialize)]
        struct S {
            #[serde(deserialize_with = "crate::keybindings::deserialize_overrides")]
            keys: std::collections::BTreeMap<Action, Option<Binding>>,
        }
        let s: S = serde_json::from_str(r#"{"keys":{"CloseTab":null,"EditorFind":{"key":"F","ctrl":true,"alt":true},"EditorGone":{"key":"Q"}}}"#).unwrap();
        assert_eq!(s.keys.len(), 2);
        assert_eq!(s.keys[&A::EditorFind], Some(Binding::new(Key::F, true, false, true)));
    }

    #[test]
    fn chord_lookup_waits_for_the_second_key() {
        let p = Binding::primary(Key::K, false, false);
        let Hit::ChordStart(first) = action_for(Key::K, p.modifiers(), None) else { panic!("Ctrl+K starts a chord") };
        assert_eq!(first, p);
        let d = Binding::primary(Key::D, false, false);
        assert!(matches!(action_for(Key::D, d.modifiers(), Some(&first)), Hit::Action(r) if r.action == A::EditorSkipOccurrence));
        assert!(matches!(action_for(Key::D, d.modifiers(), None), Hit::Action(r) if r.action == A::EditorAddNextOccurrence));
        assert!(matches!(action_for(Key::Q, d.modifiers(), Some(&first)), Hit::None));
    }

    /// `docs/editor.md` carries the tables generated from this file between two markers.
    /// Run with `TETHER_WRITE_DOCS=1` to rewrite them after changing a default.
    #[test]
    fn the_user_doc_matches_the_binding_table() {
        const BEGIN: &str = "<!-- shortcuts:begin (generated by `cargo test --lib the_user_doc_matches`, do not edit) -->\n";
        const END: &str = "<!-- shortcuts:end -->";
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/editor.md");
        let doc = std::fs::read_to_string(&path).expect("docs/editor.md").replace("\r\n", "\n");
        let (head, rest) = doc.split_once(BEGIN).expect("begin marker");
        let (current, tail) = rest.split_once(END).expect("end marker");
        let tables = docs_tables();
        if std::env::var_os("TETHER_WRITE_DOCS").is_some() && current != tables {
            std::fs::write(&path, format!("{head}{BEGIN}{tables}{END}{tail}")).unwrap();
            return;
        }
        assert_eq!(current, tables, "docs/editor.md is out of date: run the test with TETHER_WRITE_DOCS=1");
    }
}
