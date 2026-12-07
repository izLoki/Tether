//! The document: buffer, selections (one per cursor), undo history and editing options.
//! Every edit goes through [`Doc::transact`], which records it for undo with the
//! selections before and after.

use std::ops::Range;

use super::buffer::{Bias, Buffer, Edit, Mapper, normalize};
use super::history::{Cursors, History, Kind, Txn};
use super::lang::{Indent, Lang};

/// One cursor: `head` is the caret, `anchor` the other end of its selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
    /// Display column vertical moves aim for.
    pub goal: Option<usize>,
}

impl Sel {
    pub fn caret(at: usize) -> Self {
        Self { anchor: at, head: at, goal: None }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }
}

/// What the view tells the model about itself (soft wrap changes vertical movement).
#[derive(Debug, Clone, Copy)]
pub struct ViewInfo {
    /// Columns per visual row when soft wrap is on.
    pub wrap_cols: Option<usize>,
    /// Rows a Page Up / Page Down moves.
    pub page_rows: usize,
}

#[derive(Debug, Clone)]
pub struct Options {
    pub indent: Indent,
    /// Columns of a tab character.
    pub tab_width: usize,
    /// Auto-close brackets and quotes, surround selections, type over closers.
    pub auto_close: bool,
    pub lang: Lang,
}

impl Default for Options {
    fn default() -> Self {
        Self { indent: Indent::default(), tab_width: 4, auto_close: true, lang: Lang::default() }
    }
}

/// The "add next occurrence" run in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Occurrence {
    pub whole_word: bool,
    /// Index of the selection added last (the one "skip" moves).
    pub last: usize,
}

/// A column (box) selection in line / display-column space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoxSel {
    pub anchor: (usize, usize),
    pub head: (usize, usize),
}

pub struct Doc {
    pub buf: Buffer,
    sels: Vec<Sel>,
    primary: usize,
    history: History,
    pub opts: Options,
    pub view: ViewInfo,
    revision: u64,
    /// Bumps whenever a selection changes (the view follows the primary cursor).
    sel_revision: u64,
    /// Ranges kept in step with edits (the find widget's "find in selection" scope).
    pub marks: Vec<Range<usize>>,
    /// Closers inserted by auto-close that typing may still step over.
    pub(super) autoclosed: Vec<usize>,
    pub(super) occurrence: Option<Occurrence>,
    /// Match case for "add next occurrence" started from a selection (the find toggle).
    pub occurrence_case: bool,
    pub(super) expand_stack: Vec<Cursors>,
    pub(super) column: Option<BoxSel>,
    /// First line changed since the view last asked (it re-highlights from there).
    changed_from: Option<usize>,
}

impl Doc {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            buf: Buffer::new(text.into()),
            sels: vec![Sel::caret(0)],
            primary: 0,
            history: History::default(),
            opts: Options::default(),
            view: ViewInfo { wrap_cols: None, page_rows: 20 },
            revision: 0,
            sel_revision: 0,
            marks: Vec::new(),
            autoclosed: Vec::new(),
            occurrence: None,
            occurrence_case: false,
            expand_stack: Vec::new(),
            column: None,
            changed_from: None,
        }
    }

    /// The first line edited since the last call.
    pub fn take_changed_from(&mut self) -> Option<usize> {
        self.changed_from.take()
    }

    /// Applies edits to the buffer, noting the first changed line and keeping the
    /// marks in step. Returns the inverse edits.
    fn apply(&mut self, edits: &[Edit]) -> Vec<Edit> {
        let Some(first) = edits.first() else { return Vec::new() };
        let line = self.buf.line_of(first.range.start);
        self.changed_from = Some(self.changed_from.map_or(line, |l| l.min(line)));
        let inverse = self.buf.apply(edits);
        self.remap(&Mapper::new(edits));
        inverse
    }

    pub fn text(&self) -> &str {
        self.buf.as_str()
    }

    /// Bumps on every text change.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn sel_revision(&self) -> u64 {
        self.sel_revision
    }

    pub fn sels(&self) -> &[Sel] {
        &self.sels
    }

    pub fn primary(&self) -> Sel {
        self.sels[self.primary]
    }

    pub fn primary_index(&self) -> usize {
        self.primary
    }

    pub fn cursors(&self) -> Cursors {
        (self.sels.clone(), self.primary)
    }

    /// 1-based line and column (in chars) of the primary caret.
    pub fn line_col(&self) -> (usize, usize) {
        let head = self.primary().head;
        let line = self.buf.line_of(head);
        (line + 1, self.buf.slice(self.buf.line_start(line)..head).chars().count() + 1)
    }

    pub fn selected_text(&self, s: &Sel) -> &str {
        self.buf.slice(s.range())
    }

    /// Replaces the selections; cursors that overlap merge. Ends any multi-step gesture
    /// (occurrence run, expand stack, column selection, type-over closers).
    pub fn set_sels(&mut self, sels: Vec<Sel>, primary: usize) {
        self.autoclosed.clear();
        self.occurrence = None;
        self.expand_stack.clear();
        self.column = None;
        self.put_sels(sels, primary);
    }

    pub fn set_caret(&mut self, at: usize) {
        self.set_sels(vec![Sel::caret(self.buf.clamp(at))], 0);
    }

    pub fn select(&mut self, range: Range<usize>) {
        self.set_sels(vec![Sel::new(self.buf.clamp(range.start), self.buf.clamp(range.end))], 0);
    }

    /// Like [`Doc::set_sels`] without ending gestures.
    pub(super) fn put_sels(&mut self, sels: Vec<Sel>, primary: usize) {
        let (sels, primary) = merge(sels, primary);
        if sels != self.sels || primary != self.primary {
            self.sel_revision += 1;
        }
        self.sels = sels;
        self.primary = primary;
    }

    /// Keeps only the primary cursor (Esc); a second call drops its selection.
    pub fn collapse(&mut self) -> bool {
        if self.sels.len() > 1 {
            let p = self.primary();
            self.set_sels(vec![p], 0);
            true
        } else if !self.primary().is_empty() {
            let head = self.primary().head;
            self.set_caret(head);
            true
        } else {
            false
        }
    }

    /// Applies `edits` as one undoable transaction of `kind`. `place` returns the new
    /// selections (from the mapper and the edited buffer); `None` maps the current ones.
    /// Returns false when nothing changed.
    pub(super) fn transact(&mut self, kind: Kind, edits: Vec<Edit>, place: impl FnOnce(&Mapper, &Buffer) -> Option<Cursors>) -> bool {
        let edits = normalize(edits);
        let before = self.cursors();
        let mapper = Mapper::new(&edits);
        let changed = !edits.is_empty();
        let inverse = self.apply(&edits);
        let (sels, primary) = place(&mapper, &self.buf).unwrap_or_else(|| (before.0.iter().map(|s| map_sel(s, &mapper)).collect(), before.1));
        self.put_sels(sels, primary);
        if changed {
            self.revision += 1;
            self.history.record(kind, Txn { forward: edits, inverse, before, after: self.cursors() });
        }
        changed
    }

    /// Replaces each range with its text in one undo step, mapping the selections.
    pub fn replace_ranges(&mut self, edits: Vec<Edit>) -> bool {
        self.end_gestures();
        self.transact(Kind::Other, edits, |_, _| None)
    }

    /// Replaces `range` and selects the replacement.
    pub fn replace_and_select(&mut self, range: Range<usize>, text: &str) {
        self.end_gestures();
        let (start, len) = (range.start, text.len());
        self.transact(Kind::Other, vec![Edit::new(range, text)], |_, _| Some((vec![Sel::new(start, start + len)], 0)));
    }

    pub(super) fn end_gestures(&mut self) {
        self.autoclosed.clear();
        self.occurrence = None;
        self.expand_stack.clear();
        self.column = None;
    }

    fn remap(&mut self, mapper: &Mapper) {
        for m in &mut self.marks {
            *m = mapper.map_range(m);
        }
        for p in &mut self.autoclosed {
            *p = mapper.map(*p, Bias::After);
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// The next edit starts a new undo step (called on save and on cursor moves).
    pub fn seal_undo(&mut self) {
        self.history.seal();
    }

    pub fn undo(&mut self) -> bool {
        let Some(group) = self.history.take_undo() else { return false };
        self.end_gestures();
        for txn in group.txns.iter().rev() {
            self.apply(&txn.inverse);
        }
        if let Some(first) = group.txns.first() {
            self.put_sels(first.before.0.clone(), first.before.1);
        }
        self.revision += 1;
        self.sel_revision += 1;
        self.history.push_redo(group);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(group) = self.history.take_redo() else { return false };
        self.end_gestures();
        for txn in &group.txns {
            self.apply(&txn.forward);
        }
        if let Some(last) = group.txns.last() {
            self.put_sels(last.after.0.clone(), last.after.1);
        }
        self.revision += 1;
        self.sel_revision += 1;
        self.history.push_undo(group);
        true
    }

    /// Leading whitespace of `line`.
    pub(super) fn indent_of(&self, line: usize) -> &str {
        let text = self.buf.line(line);
        &text[..text.len() - text.trim_start_matches([' ', '\t']).len()]
    }

    /// First and last line each selection touches (a selection ending at column 0 of a
    /// line does not include that line), merged when they overlap or touch.
    pub(super) fn line_blocks(&self) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for s in &self.sels {
            let a = self.buf.line_of(s.start());
            let mut b = self.buf.line_of(s.end());
            if b > a && s.end() == self.buf.line_start(b) {
                b -= 1;
            }
            match out.last_mut() {
                Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        out
    }
}

/// A selection moved through an edit: a caret follows text inserted at it.
pub(super) fn map_sel(s: &Sel, m: &Mapper) -> Sel {
    if s.is_empty() {
        return Sel::caret(m.map(s.head, Bias::After));
    }
    let r = m.map_range(&s.range());
    if s.head >= s.anchor { Sel::new(r.start, r.end) } else { Sel::new(r.end, r.start) }
}

/// Sorts selections and merges the ones that overlap (or a caret touching a selection).
fn merge(mut sels: Vec<Sel>, primary: usize) -> Cursors {
    if sels.is_empty() {
        return (vec![Sel::caret(0)], 0);
    }
    let primary_sel = sels[primary.min(sels.len() - 1)];
    if sels.len() == 1 {
        return (sels, 0);
    }
    sels.sort_by_key(|s| (s.start(), s.end()));
    let mut out: Vec<Sel> = Vec::with_capacity(sels.len());
    let mut primary_at = 0;
    for s in sels {
        let is_primary = s == primary_sel;
        match out.last_mut() {
            Some(last) if s.start() < last.end() || (s.start() == last.end() && (s.is_empty() || last.is_empty())) => {
                let (start, end) = (last.start(), last.end().max(s.end()));
                let reversed = if last.is_empty() { s.head < s.anchor } else { last.head < last.anchor };
                let goal = if last.is_empty() && s.is_empty() { last.goal } else { None };
                *last = if reversed { Sel::new(end, start) } else { Sel::new(start, end) };
                last.goal = goal;
            }
            _ => out.push(s),
        }
        if is_primary {
            primary_at = out.len() - 1;
        }
    }
    (out, primary_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_cursors_merge_and_keep_the_primary() {
        let (sels, primary) = merge(vec![Sel::new(5, 9), Sel::caret(2), Sel::new(7, 12), Sel::caret(2), Sel::caret(12)], 2);
        assert_eq!(sels, [Sel::caret(2), Sel::new(5, 12)]);
        assert_eq!(primary, 1);
        let (sels, _) = merge(vec![Sel::new(0, 3), Sel::new(3, 6)], 0);
        assert_eq!(sels.len(), 2, "selections that only touch stay separate");
    }

    #[test]
    fn line_and_column_count_chars() {
        let mut d = Doc::new("añb\ncd");
        d.set_caret(3);
        assert_eq!(d.line_col(), (1, 3));
        d.set_caret(6);
        assert_eq!(d.line_col(), (2, 2));
    }
}
