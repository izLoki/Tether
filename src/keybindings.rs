//! Rebindable keyboard shortcuts. Defaults live here; the user's overrides are stored
//! in `settings.keybindings` (an action mapped to `None` is unbound).

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, Key, Modifiers};
use serde::{Deserialize, Serialize};

mod context;
pub mod editor;

pub use context::{Context, EditorShadow, conflicts, editor_focused, note_editor_focus, overlaps};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    ToggleSidebar,
    OpenSettings,
    KeyManager,
    NewHost,
    NewFolder,
    QuickConnect,
    SearchHosts,
    NewLocalTerminal,
    SplitRight,
    SplitDown,
    OpenSftp,
    ToggleBroadcast,
    CloseTab,
    NextTab,
    PrevTab,
    NextAttention,
    ToggleAgents,
    ToggleCodex,
    FontBigger,
    FontSmaller,
    FontReset,
    SftpBack,
    SftpForward,
    SftpUp,
    SftpRefresh,
    CommandPalette,
    FocusPaneLeft,
    FocusPaneRight,
    FocusPaneUp,
    FocusPaneDown,
    ZoomPane,
    CycleTabPosition,
    MoveSidebar,
    RenameTab,
    PrevPrompt,
    NextPrompt,
    ToggleSecondarySidebar,
    TogglePanel,
    FocusSessionsView,
    FocusWorkspacesView,
    ResetLayout,
    // The text editor (`keybindings::editor` has their titles and default keys).
    EditorSave,
    EditorUndo,
    EditorRedo,
    EditorRedoAlt,
    EditorFind,
    EditorReplace,
    EditorFindNext,
    EditorFindPrevious,
    EditorMatchCase,
    EditorWholeWord,
    EditorRegex,
    EditorFindInSelection,
    EditorPreserveCase,
    EditorReplaceOne,
    EditorReplaceAll,
    EditorGotoLine,
    EditorSelectAll,
    EditorSelectLine,
    EditorExpandSelection,
    EditorShrinkSelection,
    EditorAddNextOccurrence,
    EditorSkipOccurrence,
    EditorSelectAllOccurrences,
    EditorChangeAllOccurrences,
    EditorAddCursorAbove,
    EditorAddCursorBelow,
    EditorColumnSelectLeft,
    EditorColumnSelectRight,
    EditorColumnSelectUp,
    EditorColumnSelectDown,
    EditorMoveLinesUp,
    EditorMoveLinesDown,
    EditorCopyLinesUp,
    EditorCopyLinesDown,
    EditorDeleteLines,
    EditorInsertLineBelow,
    EditorInsertLineAbove,
    EditorIndent,
    EditorOutdent,
    EditorLineComment,
    EditorBlockComment,
    EditorJumpToBracket,
    EditorJoinLines,
    EditorUppercase,
    EditorLowercase,
    EditorTrimWhitespace,
    EditorSortAscending,
    EditorSortDescending,
    EditorWordWrap,
    EditorZoomIn,
    EditorZoomOut,
    EditorZoomReset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    General,
    Sessions,
    Panes,
    Terminal,
    Sftp,
    Editor,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::General, Group::Sessions, Group::Panes, Group::Terminal, Group::Sftp, Group::Editor];

    pub fn title(self) -> &'static str {
        match self {
            Group::General => "General",
            Group::Sessions => "Sessions & tabs",
            Group::Panes => "Panes & layout",
            Group::Terminal => "Terminal",
            Group::Sftp => "SFTP",
            Group::Editor => "Text editor",
        }
    }
}

impl Action {
    pub const ALL: [Action; 93] = [
        Action::CommandPalette,
        Action::ToggleSidebar,
        Action::ToggleSecondarySidebar,
        Action::TogglePanel,
        Action::FocusSessionsView,
        Action::FocusWorkspacesView,
        Action::OpenSettings,
        Action::KeyManager,
        Action::NewHost,
        Action::NewFolder,
        Action::QuickConnect,
        Action::SearchHosts,
        Action::NewLocalTerminal,
        Action::SplitRight,
        Action::SplitDown,
        Action::OpenSftp,
        Action::ToggleBroadcast,
        Action::CloseTab,
        Action::NextTab,
        Action::PrevTab,
        Action::NextAttention,
        Action::ToggleAgents,
        Action::ToggleCodex,
        Action::FontBigger,
        Action::FontSmaller,
        Action::FontReset,
        Action::PrevPrompt,
        Action::NextPrompt,
        Action::SftpBack,
        Action::SftpForward,
        Action::SftpUp,
        Action::SftpRefresh,
        Action::FocusPaneLeft,
        Action::FocusPaneRight,
        Action::FocusPaneUp,
        Action::FocusPaneDown,
        Action::ZoomPane,
        Action::CycleTabPosition,
        Action::MoveSidebar,
        Action::ResetLayout,
        Action::RenameTab,
        Action::EditorSave,
        Action::EditorUndo,
        Action::EditorRedo,
        Action::EditorRedoAlt,
        Action::EditorFind,
        Action::EditorReplace,
        Action::EditorFindNext,
        Action::EditorFindPrevious,
        Action::EditorMatchCase,
        Action::EditorWholeWord,
        Action::EditorRegex,
        Action::EditorFindInSelection,
        Action::EditorPreserveCase,
        Action::EditorReplaceOne,
        Action::EditorReplaceAll,
        Action::EditorGotoLine,
        Action::EditorSelectAll,
        Action::EditorSelectLine,
        Action::EditorExpandSelection,
        Action::EditorShrinkSelection,
        Action::EditorAddNextOccurrence,
        Action::EditorSkipOccurrence,
        Action::EditorSelectAllOccurrences,
        Action::EditorChangeAllOccurrences,
        Action::EditorAddCursorAbove,
        Action::EditorAddCursorBelow,
        Action::EditorColumnSelectLeft,
        Action::EditorColumnSelectRight,
        Action::EditorColumnSelectUp,
        Action::EditorColumnSelectDown,
        Action::EditorMoveLinesUp,
        Action::EditorMoveLinesDown,
        Action::EditorCopyLinesUp,
        Action::EditorCopyLinesDown,
        Action::EditorDeleteLines,
        Action::EditorInsertLineBelow,
        Action::EditorInsertLineAbove,
        Action::EditorIndent,
        Action::EditorOutdent,
        Action::EditorLineComment,
        Action::EditorBlockComment,
        Action::EditorJumpToBracket,
        Action::EditorJoinLines,
        Action::EditorUppercase,
        Action::EditorLowercase,
        Action::EditorTrimWhitespace,
        Action::EditorSortAscending,
        Action::EditorSortDescending,
        Action::EditorWordWrap,
        Action::EditorZoomIn,
        Action::EditorZoomOut,
        Action::EditorZoomReset,
    ];

    pub fn title(self) -> &'static str {
        if let Some(row) = editor::row_of(self) {
            return row.title;
        }
        match self {
            Action::ToggleSidebar => "Toggle primary side bar",
            Action::ToggleSecondarySidebar => "Toggle secondary side bar",
            Action::TogglePanel => "Toggle panel",
            Action::FocusSessionsView => "Show the Sessions view",
            Action::FocusWorkspacesView => "Show the Workspaces view",
            Action::ResetLayout => "Reset view layout",
            Action::OpenSettings => "Open settings",
            Action::KeyManager => "Open key manager",
            Action::NewHost => "New host",
            Action::NewFolder => "New folder",
            Action::QuickConnect => "Quick connect",
            Action::SearchHosts => "Search hosts",
            Action::NewLocalTerminal => "New local terminal (default shell)",
            Action::SplitRight => "New terminal, split right",
            Action::SplitDown => "New terminal, split down",
            Action::OpenSftp => "SFTP pane for the focused host",
            Action::ToggleBroadcast => "Toggle broadcast input",
            Action::CloseTab => "Close tab",
            Action::NextTab => "Next tab",
            Action::PrevTab => "Previous tab",
            Action::NextAttention => "Next agent session needing attention",
            Action::ToggleAgents => "Toggle the agents panel",
            Action::ToggleCodex => "Toggle the Codex panel",
            Action::FontBigger => "Larger font",
            Action::FontSmaller => "Smaller font",
            Action::FontReset => "Reset font size",
            Action::SftpBack => "Back",
            Action::SftpForward => "Forward",
            Action::SftpUp => "Parent folder",
            Action::SftpRefresh => "Refresh listing",
            Action::CommandPalette => "Command palette",
            Action::FocusPaneLeft => "Focus pane to the left",
            Action::FocusPaneRight => "Focus pane to the right",
            Action::FocusPaneUp => "Focus pane above",
            Action::FocusPaneDown => "Focus pane below",
            Action::ZoomPane => "Maximize / restore pane",
            Action::CycleTabPosition => "Cycle tab position (top, left, right)",
            Action::MoveSidebar => "Swap side bars (left / right)",
            Action::RenameTab => "Rename tab",
            Action::PrevPrompt => "Previous command (prompt)",
            Action::NextPrompt => "Next command (prompt)",
            // Editor actions returned above.
            _ => "",
        }
    }

    pub fn group(self) -> Group {
        if editor::row_of(self).is_some() {
            return Group::Editor;
        }
        match self {
            Action::CommandPalette
            | Action::ToggleSidebar
            | Action::ToggleSecondarySidebar
            | Action::TogglePanel
            | Action::FocusSessionsView
            | Action::FocusWorkspacesView
            | Action::OpenSettings
            | Action::KeyManager
            | Action::NewHost
            | Action::NewFolder
            | Action::QuickConnect
            | Action::SearchHosts => Group::General,
            Action::NewLocalTerminal
            | Action::SplitRight
            | Action::SplitDown
            | Action::OpenSftp
            | Action::ToggleBroadcast
            | Action::CloseTab
            | Action::NextTab
            | Action::PrevTab
            | Action::NextAttention
            | Action::ToggleAgents
            | Action::ToggleCodex
            | Action::RenameTab => Group::Sessions,
            Action::FocusPaneLeft
            | Action::FocusPaneRight
            | Action::FocusPaneUp
            | Action::FocusPaneDown
            | Action::ZoomPane
            | Action::CycleTabPosition
            | Action::MoveSidebar
            | Action::ResetLayout => Group::Panes,
            Action::FontBigger | Action::FontSmaller | Action::FontReset | Action::PrevPrompt | Action::NextPrompt => Group::Terminal,
            Action::SftpBack | Action::SftpForward | Action::SftpUp | Action::SftpRefresh => Group::Sftp,
            _ => Group::Editor,
        }
    }

    pub fn default_binding(self) -> Option<Binding> {
        if let Some(row) = editor::row_of(self) {
            let mac = cfg!(target_os = "macos");
            return row.keys(mac).binding(mac);
        }
        let cs = |k| Some(Binding::primary(k, true, false));
        let c = |k| Some(Binding::primary(k, false, false));
        let a = |k| Some(Binding::new(k, false, false, true));
        // Alt+Shift, not Ctrl+Alt: Windows reports AltGr as Ctrl+Alt, and Ctrl+Alt+arrows
        // rotate the screen on some Intel graphics drivers.
        let sa = |k| Some(Binding::new(k, false, true, true));
        if cfg!(target_os = "macos") {
            let native = match self {
                // Finder uses Command-Shift-N for new folders in SFTP.
                Action::NewHost => c(Key::N),
                Action::ToggleSidebar => c(Key::B),
                Action::ToggleSecondarySidebar => Some(Binding::primary(Key::B, false, true)),
                Action::TogglePanel => c(Key::J),
                Action::NewLocalTerminal => c(Key::T),
                Action::CloseTab => c(Key::W),
                Action::SplitRight => c(Key::D),
                Action::SplitDown => cs(Key::D),
                Action::FontSmaller => c(Key::Minus),
                Action::SftpBack => c(Key::OpenBracket),
                Action::SftpForward => c(Key::CloseBracket),
                Action::SftpUp => c(Key::ArrowUp),
                Action::SftpRefresh => c(Key::R),
                Action::NextTab => Some(Binding::new(Key::Tab, true, false, false)),
                Action::PrevTab => Some(Binding::new(Key::Tab, true, true, false)),
                Action::FocusPaneLeft => Some(Binding::primary(Key::ArrowLeft, false, true)),
                Action::FocusPaneRight => Some(Binding::primary(Key::ArrowRight, false, true)),
                Action::FocusPaneUp => Some(Binding::primary(Key::ArrowUp, false, true)),
                Action::FocusPaneDown => Some(Binding::primary(Key::ArrowDown, false, true)),
                _ => None,
            };
            if native.is_some() {
                return native;
            }
        }
        match self {
            Action::ToggleSidebar => cs(Key::B),
            // Not Ctrl+Alt+B (VS Code): Windows reports AltGr as Ctrl+Alt.
            Action::ToggleSecondarySidebar => sa(Key::B),
            // Not Ctrl+J / Ctrl+` (VS Code): terminals need Ctrl+J (newline) and `
            // is a dead key on many layouts.
            Action::TogglePanel => cs(Key::Y),
            Action::FocusSessionsView => cs(Key::S),
            Action::FocusWorkspacesView | Action::ToggleCodex | Action::ResetLayout => None,
            Action::OpenSettings => c(Key::Comma),
            Action::KeyManager => cs(Key::K),
            Action::NewHost => cs(Key::N),
            Action::NewFolder => None,
            Action::QuickConnect => cs(Key::L),
            // Ctrl+Shift+P is the command palette (as in Warp and VS Code).
            Action::SearchHosts => cs(Key::H),
            Action::NewLocalTerminal => cs(Key::T),
            Action::SplitRight => cs(Key::D),
            Action::SplitDown => cs(Key::E),
            Action::OpenSftp => cs(Key::F),
            Action::ToggleBroadcast => cs(Key::I),
            Action::CloseTab => cs(Key::W),
            Action::NextTab => c(Key::Tab),
            Action::PrevTab => cs(Key::Tab),
            Action::NextAttention => cs(Key::A),
            Action::ToggleAgents => cs(Key::J),
            Action::FontBigger => c(Key::Equals),
            Action::FontSmaller => cs(Key::Minus),
            Action::FontReset => c(Key::Num0),
            // Steps between shell-integration command blocks (the shell gets the keys
            // when the terminal has no blocks).
            Action::PrevPrompt => cs(Key::ArrowUp),
            Action::NextPrompt => cs(Key::ArrowDown),
            Action::SftpBack => a(Key::ArrowLeft),
            Action::SftpForward => a(Key::ArrowRight),
            Action::SftpUp => a(Key::ArrowUp),
            Action::SftpRefresh => Some(Binding::new(Key::F5, false, false, false)),
            Action::CommandPalette => cs(Key::P),
            Action::FocusPaneLeft => sa(Key::ArrowLeft),
            Action::FocusPaneRight => sa(Key::ArrowRight),
            Action::FocusPaneUp => sa(Key::ArrowUp),
            Action::FocusPaneDown => sa(Key::ArrowDown),
            Action::ZoomPane => cs(Key::Enter),
            Action::CycleTabPosition | Action::MoveSidebar | Action::RenameTab => None,
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    /// egui key name (`Key::name`), e.g. `B`, `Comma`, `F5`.
    pub key: String,
    #[serde(default)]
    pub ctrl: bool,
    /// Physical Command key; absent in settings written before macOS support.
    #[serde(default)]
    pub mac_cmd: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub alt: bool,
    /// Second key press of a chord (`Ctrl+K Ctrl+D`); absent for a single shortcut and in
    /// settings written before chords existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chord: Option<Box<Binding>>,
}

impl Binding {
    pub fn new(key: Key, ctrl: bool, shift: bool, alt: bool) -> Self {
        Self { key: key.name().to_string(), ctrl, mac_cmd: false, shift, alt, chord: None }
    }

    /// Platform application modifier. Control stays independently bindable.
    pub fn primary(key: Key, shift: bool, alt: bool) -> Self {
        let mut binding = Self::new(key, !cfg!(target_os = "macos"), shift, alt);
        binding.mac_cmd = cfg!(target_os = "macos");
        binding
    }

    pub fn from_event(key: Key, m: Modifiers) -> Self {
        let mut binding = Self::new(key, m.ctrl, m.shift, m.alt);
        binding.mac_cmd = m.mac_cmd;
        binding
    }

    /// This shortcut followed by a second key press.
    pub fn then(mut self, second: Binding) -> Self {
        self.chord = Some(Box::new(second));
        self
    }

    /// The first key press (the binding itself unless it is a chord).
    pub fn first(&self) -> Binding {
        Binding { chord: None, ..self.clone() }
    }

    pub fn egui_key(&self) -> Option<Key> {
        Key::from_name(&self.key)
    }

    pub fn modifiers(&self) -> Modifiers {
        Modifiers {
            alt: self.alt,
            ctrl: self.ctrl,
            shift: self.shift,
            mac_cmd: self.mac_cmd,
            command: if cfg!(target_os = "macos") { self.mac_cmd } else { self.ctrl },
        }
    }

    /// Whether a key event is this binding (`=` and `+` count as the same key, so
    /// "Ctrl =" also fires on keyboards that report Ctrl + Plus).
    pub fn matches(&self, key: Key, m: Modifiers) -> bool {
        let Some(own) = self.egui_key() else { return false };
        let same_key = own == key || (matches!(own, Key::Equals | Key::Plus) && matches!(key, Key::Equals | Key::Plus));
        same_key && m.ctrl == self.ctrl && m.mac_cmd == self.mac_cmd && m.alt == self.alt && (m.shift == self.shift || (own == Key::Equals && key == Key::Plus))
    }

    /// Key caps for display: `["Ctrl", "Shift", "D"]`.
    pub fn caps(&self) -> Vec<String> {
        self.caps_for(cfg!(target_os = "macos"))
    }

    /// Key caps as shown on macOS (`mac`) or on Windows / Linux.
    pub fn caps_for(&self, mac: bool) -> Vec<String> {
        let mut out = Vec::new();
        if self.ctrl {
            out.push("Ctrl".to_string());
        }
        if self.mac_cmd {
            out.push("⌘".to_string());
        }
        if self.alt {
            out.push(if mac { "Option" } else { "Alt" }.to_string());
        }
        if self.shift {
            out.push("Shift".to_string());
        }
        out.push(self.egui_key().map_or_else(|| self.key.clone(), key_label));
        if let Some(second) = &self.chord {
            out.extend(second.caps_for(mac));
        }
        out
    }

    pub fn label(&self) -> String {
        self.label_for(cfg!(target_os = "macos"))
    }

    /// `Ctrl+Shift+D`; a chord reads `Ctrl+K Ctrl+D`.
    pub fn label_for(&self, mac: bool) -> String {
        let first = self.first().caps_for(mac).join("+");
        match &self.chord {
            Some(second) => format!("{first} {}", second.label_for(mac)),
            None => first,
        }
    }
}

/// Short printable name of a key.
pub fn key_label(key: Key) -> String {
    match key {
        Key::Comma => ",".into(),
        Key::Period => ".".into(),
        Key::Minus => "−".into(),
        Key::Equals => "=".into(),
        Key::Plus => "+".into(),
        Key::Slash => "/".into(),
        Key::Backslash => "\\".into(),
        Key::Semicolon => ";".into(),
        Key::Quote => "'".into(),
        Key::Backtick => "`".into(),
        Key::OpenBracket => "[".into(),
        Key::CloseBracket => "]".into(),
        Key::ArrowLeft => "←".into(),
        Key::ArrowRight => "→".into(),
        Key::ArrowUp => "↑".into(),
        Key::ArrowDown => "↓".into(),
        Key::PageUp => "PgUp".into(),
        Key::PageDown => "PgDn".into(),
        k => {
            let name = k.name();
            name.strip_prefix("Num").filter(|d| d.len() == 1).unwrap_or(name).to_string()
        }
    }
}

/// The effective binding of `action` (user override, else default).
pub fn binding(action: Action) -> Option<Binding> {
    crate::settings::snapshot().keybindings.get(&action).cloned().unwrap_or_else(|| action.default_binding())
}

/// `Ctrl+Shift+D`, or an empty string when unbound.
pub fn label(action: Action) -> String {
    binding(action).map(|b| b.label()).unwrap_or_default()
}

/// "Tooltip text (Ctrl+Shift+B)".
pub fn hint(text: &str, action: Action) -> String {
    match binding(action) {
        Some(b) => format!("{text} ({})", b.label()),
        None => text.to_string(),
    }
}

static RECORDING: AtomicBool = AtomicBool::new(false);

/// While the Settings screen records a new binding, shortcuts must not fire.
pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::Relaxed);
}

pub fn is_recording() -> bool {
    RECORDING.load(Ordering::Relaxed)
}

/// Consumes the key press of `action` if it happened this frame. Modifiers must match
/// exactly: egui's logical matching would let Ctrl+Tab swallow Ctrl+Shift+Tab.
pub fn consume(ctx: &egui::Context, action: Action) -> bool {
    if is_recording() {
        return false;
    }
    let Some(b) = binding(action) else { return false };
    ctx.input_mut(|i| {
        let hit = i.events.iter().position(|e| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if b.matches(*key, *modifiers)));
        if let Some(at) = hit {
            i.events.remove(at);
        }
        hit.is_some()
    })
}

/// Whether `action` was pressed this frame, without consuming it (for widgets that
/// only act while hovered, like the SFTP panes).
pub fn pressed_in(i: &egui::InputState, action: Action) -> bool {
    if is_recording() {
        return false;
    }
    let Some(b) = binding(action) else { return false };
    i.events.iter().any(|e| matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. } if b.matches(*key, *modifiers)))
}

/// `settings.keybindings`, read leniently: an entry for an action this version doesn't
/// know (written by a newer tether) or with an unreadable binding is skipped, instead of
/// failing the whole settings file (which would reset everything to defaults).
pub fn deserialize_overrides<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::collections::BTreeMap<Action, Option<Binding>>, D::Error> {
    let raw: std::collections::BTreeMap<String, serde_json::Value> = Deserialize::deserialize(d)?;
    Ok(raw
        .into_iter()
        .filter_map(|(action, binding)| {
            let action: Action = serde_json::from_value(serde_json::Value::String(action)).ok()?;
            Some((action, serde_json::from_value(binding).ok()?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_and_control_are_independent_and_recorded_losslessly() {
        let control = Binding::new(Key::C, true, false, false);
        let mut command = Binding::new(Key::C, false, false, false);
        command.mac_cmd = true;
        assert_ne!(control, command);
        assert!(!control.matches(Key::C, command.modifiers()));
        assert!(!command.matches(Key::C, control.modifiers()));
        assert_eq!(Binding::from_event(Key::C, command.modifiers()), command);
        assert_eq!(Binding::from_event(Key::C, control.modifiers()), control);
        let old: Binding = serde_json::from_str(r#"{"key":"C","ctrl":true}"#).unwrap();
        assert_eq!(old, control, "existing physical Ctrl overrides retain their meaning");
        let back: Binding = serde_json::from_str(&serde_json::to_string(&command).unwrap()).unwrap();
        assert_eq!(back, command);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_defaults_follow_terminal_and_finder_conventions() {
        for (action, key, shift) in [
            (Action::NewLocalTerminal, Key::T, false),
            (Action::CloseTab, Key::W, false),
            (Action::OpenSettings, Key::Comma, false),
            (Action::SplitRight, Key::D, false),
            (Action::SplitDown, Key::D, true),
            (Action::SftpUp, Key::ArrowUp, false),
            (Action::SftpRefresh, Key::R, false),
        ] {
            assert_eq!(action.default_binding(), Some(Binding::primary(key, shift, false)));
        }
        assert_eq!(Action::NextTab.default_binding(), Some(Binding::new(Key::Tab, true, false, false)));
        for action in Action::ALL {
            let Some(b) = action.default_binding() else { continue };
            assert!(!(b.ctrl && matches!(b.egui_key(), Some(Key::C | Key::D | Key::L | Key::U | Key::Z))), "{action:?} steals a shell control");
        }
    }

    #[test]
    fn unknown_actions_in_saved_overrides_are_skipped() {
        #[derive(Deserialize)]
        struct S {
            #[serde(deserialize_with = "deserialize_overrides")]
            keys: std::collections::BTreeMap<Action, Option<Binding>>,
        }
        let text = r#"{"keys":{"CloseTab":null,"TeleportTab":{"key":"Q","ctrl":true},"NextTab":{"key":"Tab","ctrl":true},"PrevTab":42}}"#;
        let s: S = serde_json::from_str(text).unwrap();
        assert_eq!(s.keys.len(), 2);
        assert_eq!(s.keys[&Action::CloseTab], None);
        assert_eq!(s.keys[&Action::NextTab], Some(Binding::new(Key::Tab, true, false, false)));
    }

    #[test]
    fn prompt_steps_and_pane_focus_do_not_collide() {
        let up = Action::PrevPrompt.default_binding().unwrap();
        let focus_up = Action::FocusPaneUp.default_binding().unwrap();
        assert_eq!(up, Binding::primary(Key::ArrowUp, true, false));
        assert_ne!(up, focus_up);
        let cs = up.modifiers();
        assert!(up.matches(Key::ArrowUp, cs) && !focus_up.matches(Key::ArrowUp, cs));
    }

    #[test]
    fn pane_focus_defaults_avoid_ctrl_alt() {
        for a in [Action::FocusPaneLeft, Action::FocusPaneRight, Action::FocusPaneUp, Action::FocusPaneDown] {
            let b = a.default_binding().unwrap();
            assert!(!(b.ctrl && b.alt), "{a:?} uses Ctrl+Alt (AltGr on Windows)");
        }
    }

    #[test]
    fn every_action_has_metadata_and_unique_defaults() {
        // Editor shortcuts are their own table (they may equal an app shortcut).
        let mut seen = std::collections::HashSet::new();
        for a in Action::ALL {
            assert!(!a.title().is_empty(), "{a:?}");
            assert_eq!(Action::ALL.iter().filter(|b| **b == a).count(), 1, "{a:?} listed once");
            if let Some(b) = a.default_binding() {
                assert!(b.egui_key().is_some(), "{a:?}");
                assert!(seen.insert((a.context() == Context::Editor, b.label())), "duplicate default {}", b.label());
                assert!(conflicts(a, &b).is_empty(), "{a:?}");
            }
        }
        for g in Group::ALL {
            assert!(Action::ALL.iter().any(|a| a.group() == g));
        }
    }

    #[test]
    fn contexts_split_the_binding_table() {
        assert_eq!(Action::CloseTab.context(), Context::Global);
        assert_eq!(Action::FontBigger.context(), Context::Terminal);
        assert_eq!(Action::SftpUp.context(), Context::Sftp);
        assert_eq!(Action::EditorFind.context(), Context::Editor);
        assert!(Action::CloseTab.clashes_with(Action::SftpUp) && Action::EditorFind.clashes_with(Action::EditorSave));
        assert!(!Action::EditorDeleteLines.clashes_with(Action::KeyManager));
    }

    #[test]
    fn labels_and_matching() {
        let b = Binding::new(Key::D, true, true, false);
        assert_eq!(b.label(), "Ctrl+Shift+D");
        let cs = Modifiers { ctrl: true, shift: true, command: true, ..Modifiers::NONE };
        assert!(b.matches(Key::D, cs));
        assert!(!b.matches(Key::D, Modifiers::CTRL));
        let next = Binding::new(Key::Tab, true, false, false);
        assert!(!next.matches(Key::Tab, cs), "Ctrl+Shift+Tab is not Ctrl+Tab");
        let plus = Binding::new(Key::Equals, true, false, false);
        assert!(plus.matches(Key::Plus, Modifiers { ctrl: true, shift: true, ..Modifiers::NONE }));
        assert_eq!(Binding::new(Key::Num0, true, false, false).label(), "Ctrl+0");
        assert_eq!(Binding::new(Key::ArrowLeft, false, false, true).label(), if cfg!(target_os = "macos") { "Option+←" } else { "Alt+←" });
    }

    #[test]
    fn bindings_round_trip_through_json() {
        let b = Binding::new(Key::F5, false, true, false);
        let back: Binding = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
        let mut map = std::collections::BTreeMap::new();
        map.insert(Action::CloseTab, None::<Binding>);
        map.insert(Action::NextTab, Some(b.clone()));
        let text = serde_json::to_string(&map).unwrap();
        assert!(text.contains("CloseTab"));
        let back: std::collections::BTreeMap<Action, Option<Binding>> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, map);
    }
}
