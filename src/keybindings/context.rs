//! Where each shortcut is listened for, and how the text editor's table and the rest of
//! the app's share keys: the editor's wins while the editor has keyboard focus.

use eframe::egui;

use super::{Action, Binding, Group, binding, editor};

/// Where an action's shortcut is listened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    /// Anywhere in the window.
    Global,
    /// The focused terminal.
    Terminal,
    /// The SFTP pane under the pointer.
    Sftp,
    /// The built-in text editor while it has keyboard focus.
    Editor,
}

impl Action {
    pub fn context(self) -> Context {
        match self.group() {
            Group::Editor => Context::Editor,
            Group::Sftp => Context::Sftp,
            _ if matches!(self, Action::FontBigger | Action::FontSmaller | Action::FontReset | Action::PrevPrompt | Action::NextPrompt) => Context::Terminal,
            _ => Context::Global,
        }
    }

    /// Whether two actions may not share a shortcut. Editor shortcuts form their own
    /// table: one may equal a shortcut from another context, and then the editor's wins
    /// while the editor has keyboard focus (see [`EditorShadow`]).
    pub fn clashes_with(self, other: Action) -> bool {
        (self.context() == Context::Editor) == (other.context() == Context::Editor)
    }
}

/// Other actions already using `binding` in a context where both would fire.
pub fn conflicts(action: Action, binding: &Binding) -> Vec<Action> {
    Action::ALL.into_iter().filter(|a| *a != action && a.clashes_with(action) && super::binding(*a).as_ref() == Some(binding)).collect()
}

/// Actions of the other table (editor vs the rest of the app) with the same shortcut:
/// the editor's hides the other one while the editor has keyboard focus.
pub fn overlaps(action: Action, binding: &Binding) -> Vec<Action> {
    let first = binding.first();
    Action::ALL.into_iter().filter(|a| !a.clashes_with(action) && super::binding(*a).is_some_and(|b| b.first() == first)).collect()
}

fn editor_focus_id() -> egui::Id {
    egui::Id::new("tether_editor_focus_frame")
}

/// Called by a text editor every frame it has keyboard focus.
pub fn note_editor_focus(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(editor_focus_id(), frame));
}

/// Whether a text editor had keyboard focus in the previous frame.
pub fn editor_focused(ctx: &egui::Context) -> bool {
    let noted: Option<u64> = ctx.data(|d| d.get_temp(editor_focus_id()));
    noted.and_then(|n| ctx.cumulative_frame_nr().checked_sub(n)).is_some_and(|d| d <= 1)
}

/// The key presses the focused text editor takes for itself: its effective bindings
/// (first strokes) and its fixed keys. App shortcuts on the same keys do not fire while
/// the editor has focus; this is the one place that decides it.
pub struct EditorShadow {
    strokes: Vec<Binding>,
}

impl EditorShadow {
    /// `None` when no editor has keyboard focus.
    pub fn current(ctx: &egui::Context) -> Option<Self> {
        editor_focused(ctx).then(|| Self { strokes: editor::ROWS.iter().filter_map(|r| binding(r.action)).map(|b| b.first()).collect() })
    }

    /// Whether the editor takes `binding`'s key press.
    pub fn hides(&self, binding: &Binding) -> bool {
        let first = binding.first();
        self.strokes.contains(&first) || first.egui_key().is_some_and(|k| editor::fixed_key(k, first.modifiers()).is_some())
    }
}
