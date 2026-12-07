//! Where a file opened for editing lands in the dock: under the file browser it was
//! opened from, the editor taking most of the height; later files join that editor
//! area as tabs instead of splitting the workspace again.
//!
//! Pure over the dock's shape (generic in the tab type), so every rule is unit tested.

use egui_dock::{DockState, NodePath};

/// Share of the split pane the file browser keeps; the editor below gets the rest.
pub const BROWSER_FRACTION: f32 = 0.4;

/// What a tab is to a file being opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// An editor tab; `same_host`: of a file on the same host.
    Editor {
        same_host: bool,
    },
    /// Shows that host's files: an SFTP tab, or a terminal with its SFTP pane.
    Browser,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spot {
    /// A pane that already holds editors: the file becomes one more tab there.
    Join(NodePath),
    /// Split this pane; the editor goes below it.
    Below(NodePath),
    /// An empty dock: the tab makes its first pane.
    Focused,
}

/// Picks the spot for a new editor tab. An editor area is reused when there is one
/// (the one with this host's files first); otherwise the editor opens below the host's
/// file browser (the focused pane when it is one), else below the focused pane (the
/// first one when none has the focus).
pub fn spot<T>(dock: &DockState<T>, role: impl Fn(&T) -> Role) -> Spot {
    let leaves: Vec<(NodePath, Vec<Role>)> = dock.iter_leaves().map(|(path, leaf)| (path, leaf.tabs.iter().map(&role).collect())).collect();
    let holding = |wanted: fn(Role) -> bool| leaves.iter().find(|(_, roles)| roles.iter().any(|r| wanted(*r))).map(|(path, _)| *path);
    if let Some(path) = holding(|r| r == Role::Editor { same_host: true }).or_else(|| holding(|r| matches!(r, Role::Editor { .. }))) {
        return Spot::Join(path);
    }
    let focused = dock.focused_leaf().filter(|f| leaves.iter().any(|(path, _)| path == f));
    let is_browser = |path: &NodePath| leaves.iter().any(|(p, roles)| p == path && roles.contains(&Role::Browser));
    let is_empty = |path: &NodePath| leaves.iter().any(|(p, roles)| p == path && roles.is_empty());
    match focused.filter(is_browser).or_else(|| holding(|r| r == Role::Browser)).or(focused).or_else(|| leaves.first().map(|(path, _)| *path)) {
        // A pane with no tabs is not worth keeping above the editor.
        Some(path) if is_empty(&path) => Spot::Join(path),
        Some(path) => Spot::Below(path),
        None => Spot::Focused,
    }
}

#[cfg(test)]
mod tests {
    use egui_dock::{Node, NodeIndex, Split, SurfaceIndex};

    use super::*;

    const SFTP_A: &str = "sftp:a";
    const SFTP_B: &str = "sftp:b";
    const TERM: &str = "term";

    /// Roles as seen when opening a file of host `a`.
    fn role(tab: &&str) -> Role {
        match *tab {
            "sftp:a" => Role::Browser,
            "edit:a" => Role::Editor { same_host: true },
            "edit:b" => Role::Editor { same_host: false },
            _ => Role::Other,
        }
    }

    fn root() -> NodePath {
        NodePath { surface: SurfaceIndex::main(), node: NodeIndex::root() }
    }

    fn leaf_of(dock: &DockState<&'static str>, tab: &str) -> NodePath {
        dock.iter_leaves().find(|(_, leaf)| leaf.tabs.contains(&tab)).map(|(path, _)| path).expect("tab is in the dock")
    }

    /// Applies `spot` the way the app does; returns the new tab's pane.
    fn open(dock: &mut DockState<&'static str>, tab: &'static str) -> NodePath {
        match spot(dock, role) {
            Spot::Join(path) => dock.leaf_mut(path).unwrap().append_tab(tab),
            Spot::Below(path) => {
                dock.split(path, Split::Below, BROWSER_FRACTION, Node::leaf_with(vec![tab]));
            }
            Spot::Focused => dock.push_to_focused_leaf(tab),
        }
        leaf_of(dock, tab)
    }

    /// The pane's rect in a 1000 x 1000 dock area, from the split tree's fractions.
    fn rect_of(dock: &DockState<&'static str>, target: NodePath) -> [f32; 4] {
        fn walk(dock: &DockState<&'static str>, node: NodeIndex, rect: [f32; 4], target: NodeIndex) -> Option<[f32; 4]> {
            if node == target {
                return Some(rect);
            }
            let [x, y, w, h] = rect;
            let (first, second) = match &dock.main_surface()[node] {
                Node::Horizontal(split) => ([x, y, w * split.fraction, h], [x + w * split.fraction, y, w * (1.0 - split.fraction), h]),
                Node::Vertical(split) => ([x, y, w, h * split.fraction], [x, y + h * split.fraction, w, h * (1.0 - split.fraction)]),
                _ => return None,
            };
            walk(dock, node.left(), first, target).or_else(|| walk(dock, node.right(), second, target))
        }
        walk(dock, NodeIndex::root(), [0.0, 0.0, 1000.0, 1000.0], target.node).expect("pane is in the main surface")
    }

    #[test]
    fn a_file_opens_below_the_browser_with_most_of_the_height() {
        let mut dock = DockState::new(vec![SFTP_A]);
        assert_eq!(spot(&dock, role), Spot::Below(root()));
        let editor = open(&mut dock, "edit:a");
        let [bx, by, bw, bh] = rect_of(&dock, leaf_of(&dock, SFTP_A));
        let [ex, ey, ew, eh] = rect_of(&dock, editor);
        assert_eq!((bx, by, bw), (0.0, 0.0, 1000.0), "the browser keeps the top, full width");
        assert_eq!((ex, ew), (0.0, 1000.0), "the editor is under it, not beside it");
        assert!((ey - bh).abs() < 0.5 && ey > 0.0, "directly below: {ey} vs {bh}");
        assert!((eh - 600.0).abs() < 0.5, "the editor gets about 60% of the height: {eh}");
    }

    #[test]
    fn more_files_become_tabs_of_the_editor_area() {
        let mut dock = DockState::new(vec![SFTP_A]);
        let first = open(&mut dock, "edit:a");
        let leaves = dock.iter_leaves().count();
        assert_eq!(spot(&dock, role), Spot::Join(first));
        let second = open(&mut dock, "edit:a2");
        assert_eq!(second, first, "same pane, one more tab");
        assert_eq!(dock.iter_leaves().count(), leaves, "no further split");
        assert_eq!(dock.leaf(first).unwrap().tabs, vec!["edit:a", "edit:a2"]);
        assert_eq!(dock.leaf(first).unwrap().active.0, 1, "the new file is the one shown");
    }

    #[test]
    fn the_editor_goes_under_the_browser_not_under_the_whole_workspace() {
        // A terminal on the left, the browser on the right; the terminal has the focus.
        let mut dock = DockState::new(vec![TERM]);
        dock.split(root(), Split::Right, 0.5, Node::leaf_with(vec![SFTP_A]));
        let (terminal, browser) = (leaf_of(&dock, TERM), leaf_of(&dock, SFTP_A));
        dock.set_focused_node_and_surface(terminal);
        assert_eq!(spot(&dock, role), Spot::Below(browser));
        let editor = open(&mut dock, "edit:a");
        let [tx, _, tw, th] = rect_of(&dock, leaf_of(&dock, TERM));
        let [ex, ey, ew, eh] = rect_of(&dock, editor);
        assert_eq!((tx, tw, th), (0.0, 500.0, 1000.0), "the terminal keeps its whole column");
        assert_eq!((ex, ew), (500.0, 500.0), "the editor shares the browser's column");
        assert!((ey - 400.0).abs() < 0.5 && (eh - 600.0).abs() < 0.5);
    }

    #[test]
    fn the_focused_browser_is_the_anchor_and_an_editor_area_is_shared() {
        // Two browsers of the same host side by side: the focused one is split.
        let mut dock = DockState::new(vec![SFTP_A]);
        dock.split(root(), Split::Right, 0.5, Node::leaf_with(vec![SFTP_A]));
        let panes: Vec<NodePath> = dock.iter_leaves().map(|(path, _)| path).collect();
        dock.set_focused_node_and_surface(panes[1]);
        assert_eq!(spot(&dock, role), Spot::Below(panes[1]));
        // Another host's editor area exists: the file joins it rather than splitting again.
        let mut dock = DockState::new(vec![SFTP_B]);
        dock.split(root(), Split::Below, BROWSER_FRACTION, Node::leaf_with(vec!["edit:b"]));
        dock.split(leaf_of(&dock, SFTP_B), Split::Right, 0.5, Node::leaf_with(vec![SFTP_A]));
        assert_eq!(spot(&dock, role), Spot::Join(leaf_of(&dock, "edit:b")));
        // With one of each, this host's editor area wins.
        dock.split(leaf_of(&dock, SFTP_A), Split::Below, BROWSER_FRACTION, Node::leaf_with(vec!["edit:a"]));
        assert_eq!(spot(&dock, role), Spot::Join(leaf_of(&dock, "edit:a")));
    }

    #[test]
    fn without_a_browser_the_focused_pane_is_split_and_an_empty_dock_gets_a_tab() {
        // Opened from a terminal link: no browser of that host anywhere.
        let mut dock = DockState::new(vec![TERM]);
        assert_eq!(spot(&dock, role), Spot::Below(root()));
        let editor = open(&mut dock, "edit:a");
        assert!(rect_of(&dock, editor)[1] > 0.0, "below the terminal");
        let mut empty: DockState<&'static str> = DockState::new(Vec::new());
        assert!(matches!(spot(&empty, role), Spot::Join(_) | Spot::Focused), "an empty pane is filled, not split");
        open(&mut empty, "edit:a");
        assert_eq!((empty.iter_all_tabs().count(), empty.iter_leaves().count()), (1, 1));
    }
}
