//! Every editor command a key binding or the command palette can run.

use super::doc::Doc;
use super::motion::Dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cmd {
    // Handled by the editor tab (they need the view, the find widget or the server).
    Save,
    Find,
    Replace,
    FindNext,
    FindPrevious,
    ToggleMatchCase,
    ToggleWholeWord,
    ToggleRegex,
    ToggleFindInSelection,
    TogglePreserveCase,
    ReplaceOne,
    ReplaceAll,
    GotoLine,
    ToggleWordWrap,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Uses the find widget's matches when it is open.
    SelectAllOccurrences,
    // Pure buffer + cursor commands.
    Undo,
    Redo,
    SelectAll,
    SelectLine,
    ExpandSelection,
    ShrinkSelection,
    AddNextOccurrence,
    SkipOccurrence,
    ChangeAllOccurrences,
    AddCursorAbove,
    AddCursorBelow,
    ColumnSelect(Dir),
    MoveLinesUp,
    MoveLinesDown,
    CopyLinesUp,
    CopyLinesDown,
    DeleteLines,
    InsertLineBelow,
    InsertLineAbove,
    Indent,
    Outdent,
    ToggleLineComment,
    ToggleBlockComment,
    JumpToBracket,
    JoinLines,
    Uppercase,
    Lowercase,
    TrimTrailingWhitespace,
    SortAscending,
    SortDescending,
}

impl Cmd {
    /// Whether the command changes the text (refused on a read-only document).
    pub fn edits(self) -> bool {
        use Cmd::*;
        matches!(
            self,
            Undo | Redo
                | ReplaceOne
                | ReplaceAll
                | MoveLinesUp
                | MoveLinesDown
                | CopyLinesUp
                | CopyLinesDown
                | DeleteLines
                | InsertLineBelow
                | InsertLineAbove
                | Indent
                | Outdent
                | ToggleLineComment
                | ToggleBlockComment
                | JoinLines
                | Uppercase
                | Lowercase
                | TrimTrailingWhitespace
                | SortAscending
                | SortDescending
        )
    }
}

impl Doc {
    /// Runs a pure command. Returns false for the ones the editor tab handles.
    pub fn run(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Undo => {
                self.undo();
            }
            Cmd::Redo => {
                self.redo();
            }
            Cmd::SelectAll => self.select_all(),
            Cmd::SelectLine => self.select_lines(),
            Cmd::ExpandSelection => self.expand_selection(),
            Cmd::ShrinkSelection => self.shrink_selection(),
            Cmd::AddNextOccurrence => self.add_next_occurrence(),
            Cmd::SkipOccurrence => self.skip_occurrence(),
            Cmd::SelectAllOccurrences => {
                self.select_all_occurrences(false);
            }
            Cmd::ChangeAllOccurrences => {
                self.select_all_occurrences(true);
            }
            Cmd::AddCursorAbove => self.add_cursor_vertical(false),
            Cmd::AddCursorBelow => self.add_cursor_vertical(true),
            Cmd::ColumnSelect(dir) => self.column_select(dir),
            Cmd::MoveLinesUp => self.move_lines(false),
            Cmd::MoveLinesDown => self.move_lines(true),
            Cmd::CopyLinesUp => self.copy_lines(false),
            Cmd::CopyLinesDown => self.copy_lines(true),
            Cmd::DeleteLines => self.delete_lines(),
            Cmd::InsertLineBelow => self.insert_line(false),
            Cmd::InsertLineAbove => self.insert_line(true),
            Cmd::Indent => self.indent_lines(),
            Cmd::Outdent => self.outdent_lines(),
            Cmd::ToggleLineComment => self.toggle_line_comment(),
            Cmd::ToggleBlockComment => self.toggle_block_comment(),
            Cmd::JumpToBracket => self.jump_to_bracket(),
            Cmd::JoinLines => self.join_lines(),
            Cmd::Uppercase => self.transform_case(true),
            Cmd::Lowercase => self.transform_case(false),
            Cmd::TrimTrailingWhitespace => self.trim_trailing_whitespace(),
            Cmd::SortAscending => self.sort_lines(false),
            Cmd::SortDescending => self.sort_lines(true),
            Cmd::Save
            | Cmd::Find
            | Cmd::Replace
            | Cmd::FindNext
            | Cmd::FindPrevious
            | Cmd::ToggleMatchCase
            | Cmd::ToggleWholeWord
            | Cmd::ToggleRegex
            | Cmd::ToggleFindInSelection
            | Cmd::TogglePreserveCase
            | Cmd::ReplaceOne
            | Cmd::ReplaceAll
            | Cmd::GotoLine
            | Cmd::ToggleWordWrap
            | Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomReset => return false,
        }
        true
    }
}
