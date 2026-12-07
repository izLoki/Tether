//! Undo / redo: transactions grouped so a typing run undoes as one step.

use super::buffer::Edit;
use super::doc::Sel;

/// Selections and the index of the primary one.
pub type Cursors = (Vec<Sel>, usize);

/// What produced a transaction; consecutive ones of the same mergeable kind form a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Type,
    TypeSpace,
    Backspace,
    Delete,
    /// A command: always its own undo step.
    Other,
}

#[derive(Debug, Clone)]
pub struct Txn {
    pub forward: Vec<Edit>,
    pub inverse: Vec<Edit>,
    pub before: Cursors,
    pub after: Cursors,
}

#[derive(Debug, Clone)]
pub struct Group {
    kind: Kind,
    pub txns: Vec<Txn>,
}

const MAX_GROUPS: usize = 2000;
const MAX_RUN: usize = 400;

#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
}

impl History {
    pub fn record(&mut self, kind: Kind, txn: Txn) {
        self.redo.clear();
        if let Some(last) = self.undo.last_mut()
            && kind != Kind::Other
            && last.kind == kind
            && last.txns.len() < MAX_RUN
            && last.txns.last().is_some_and(|t| t.after == txn.before)
        {
            last.txns.push(txn);
            return;
        }
        self.undo.push(Group { kind, txns: vec![txn] });
        if self.undo.len() > MAX_GROUPS {
            self.undo.remove(0);
        }
    }

    /// Ends the current typing run (the next key starts a new undo step).
    pub fn seal(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.kind = Kind::Other;
        }
    }

    pub fn take_undo(&mut self) -> Option<Group> {
        self.undo.pop()
    }

    pub fn take_redo(&mut self) -> Option<Group> {
        self.redo.pop()
    }

    pub fn push_redo(&mut self, mut g: Group) {
        g.kind = Kind::Other;
        self.redo.push(g);
    }

    pub fn push_undo(&mut self, mut g: Group) {
        g.kind = Kind::Other;
        self.undo.push(g);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}
