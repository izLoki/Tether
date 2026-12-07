//! The editor's find / replace widget (an overlay at the top right of the code, as in
//! VS Code) and the "go to line" box. Searching is debounced on large files and only
//! re-runs when the text, the query or an option changed.

use std::ops::Range;

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Id, Key, Layout, Modifiers, Rect, RichText, Stroke, Ui, Vec2};

use super::code_editor::Marks;
use crate::editor::find::{self, MAX_MATCHES, Matcher, Query, Replacement};
use crate::editor::{Cmd, Doc};
use crate::keybindings::{self, Action};
use crate::theme;

const WIDTH: f32 = 470.0;
const ROW_H: f32 = 30.0;
/// Above this size a search waits for a pause in typing.
const DEBOUNCE_ABOVE: usize = 512 * 1024;
const DEBOUNCE_SECS: f64 = 0.15;
const NOTE_SECS: f64 = 3.0;
/// A selection longer than this (or spanning lines) does not seed the query.
const MAX_SEED: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Query,
    Replace,
}

type SearchKey = (u64, Query, Vec<Range<usize>>);

/// What the widget asks of the editor tab after a frame.
#[derive(Default)]
pub struct FindOutcome {
    /// Give the keyboard back to the text.
    pub focus_text: bool,
    /// The selection jumped to a match: centre it.
    pub reveal: bool,
}

pub struct FindWidget {
    n: u64,
    pub open: bool,
    pub replace_open: bool,
    pub query: String,
    pub replace: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    pub preserve_case: bool,
    pub in_selection: bool,
    matcher: Option<Matcher>,
    error: Option<String>,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    key: Option<SearchKey>,
    /// The search waiting for a pause, and when it was first wanted.
    pending: Option<(SearchKey, f64)>,
    focus: Option<Field>,
    /// Typing in the query jumps to the first match from here.
    origin: usize,
    seek: bool,
    note: Option<(String, f64)>,
}

impl FindWidget {
    pub fn new(n: u64) -> Self {
        Self {
            n,
            open: false,
            replace_open: false,
            query: String::new(),
            replace: String::new(),
            case: false,
            word: false,
            regex: false,
            preserve_case: false,
            in_selection: false,
            matcher: None,
            error: None,
            matches: Vec::new(),
            current: None,
            key: None,
            pending: None,
            focus: None,
            origin: 0,
            seek: false,
            note: None,
        }
    }

    fn id(&self, field: Field) -> Id {
        Id::new(("editor_find", self.n, field == Field::Replace))
    }

    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        let focused = ctx.memory(|m| m.focused());
        self.open && (focused == Some(self.id(Field::Query)) || focused == Some(self.id(Field::Replace)))
    }

    pub fn marks(&self) -> Marks<'_> {
        if self.open { Marks { matches: &self.matches, current: self.current } } else { Marks::default() }
    }

    pub fn matches(&self) -> &[Range<usize>] {
        &self.matches
    }

    /// Opens the widget, seeding the query from the selection or the word at the cursor.
    pub fn show(&mut self, doc: &Doc, replace: bool) {
        self.seed(doc);
        self.open = true;
        self.replace_open |= replace;
        self.focus = Some(Field::Query);
        self.origin = doc.primary().start();
    }

    fn seed(&mut self, doc: &Doc) {
        let p = doc.primary();
        let range = if p.is_empty() { doc.word_at(p.head) } else { Some(p.range()) };
        if let Some(text) = range.map(|r| doc.buf.slice(r)).filter(|t| !t.is_empty() && t.len() <= MAX_SEED && !t.contains('\n')) {
            self.query = if self.regex { regex::escape(text) } else { text.to_string() };
        }
    }

    pub fn close(&mut self, doc: &mut Doc) {
        self.open = false;
        self.in_selection = false;
        doc.marks.clear();
    }

    fn query(&self) -> Query {
        Query { text: self.query.clone(), case: self.case, word: self.word, regex: self.regex }
    }

    fn replacement(&self) -> Replacement {
        Replacement { template: self.replace.clone(), regex: self.regex, preserve_case: self.preserve_case }
    }

    fn scopes(&self, doc: &Doc) -> Vec<Range<usize>> {
        if self.in_selection { doc.marks.clone() } else { Vec::new() }
    }

    /// Brings the matches up to date. Large files wait for a pause in the changes
    /// unless `now` is `None` (a command needs the matches right away).
    pub fn refresh(&mut self, doc: &mut Doc, now: Option<f64>, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let key: SearchKey = (doc.revision(), self.query(), self.scopes(doc));
        if self.key.as_ref() != Some(&key) {
            if let Some(now) = now.filter(|_| doc.buf.len() > DEBOUNCE_ABOVE) {
                let since = match &self.pending {
                    Some((wanted, since)) if *wanted == key => *since,
                    _ => now,
                };
                if now - since < DEBOUNCE_SECS {
                    self.pending = Some((key, since));
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(DEBOUNCE_SECS));
                    return;
                }
            }
            self.pending = None;
            (self.matcher, self.error) = match key.1.compile() {
                Ok(m) => (m, None),
                Err(e) => (None, Some(e)),
            };
            self.matches = self.matcher.as_ref().map(|m| m.find_all(doc.text(), &key.2, MAX_MATCHES)).unwrap_or_default();
            self.key = Some(key);
            if std::mem::take(&mut self.seek)
                && let Some(m) = self.matches.get(self.matches.partition_point(|m| m.start < self.origin) % self.matches.len().max(1)).cloned()
            {
                doc.select(m);
            }
        }
        self.sync_current(doc);
    }

    /// The match the primary selection is exactly on, if any.
    fn sync_current(&mut self, doc: &Doc) {
        let p = doc.primary().range();
        self.current = self.matches.binary_search_by_key(&p.start, |m| m.start).ok().filter(|i| self.matches[*i] == p);
    }

    /// Selects the next / previous match (wrapping). Returns false when there is none.
    pub fn step(&mut self, doc: &mut Doc, forward: bool, ctx: &egui::Context) -> bool {
        if self.query.is_empty() {
            self.seed(doc);
        }
        let was_open = std::mem::replace(&mut self.open, true);
        self.refresh(doc, None, ctx);
        self.open = was_open;
        let n = self.matches.len();
        if n == 0 {
            return false;
        }
        let i = match self.current {
            Some(c) if forward => (c + 1) % n,
            Some(c) => (c + n - 1) % n,
            None => {
                let after = self.matches.partition_point(|m| m.start < doc.primary().start());
                if forward { after % n } else { (after + n - 1) % n }
            }
        };
        doc.select(self.matches[i].clone());
        self.current = Some(i);
        self.origin = self.matches[i].start;
        true
    }

    /// Replaces the match the selection is on and moves to the next one; with no match
    /// selected it just finds the next.
    pub fn replace_one(&mut self, doc: &mut Doc, ctx: &egui::Context) -> bool {
        self.refresh(doc, None, ctx);
        let (Some(c), Some(matcher)) = (self.current, &self.matcher) else { return self.step(doc, true, ctx) };
        let m = self.matches[c].clone();
        let text = self.replacement().expand(matcher, doc.text(), &m);
        let end = m.start + text.len();
        doc.replace_and_select(m, &text);
        doc.set_caret(end);
        self.refresh(doc, None, ctx);
        if !self.step(doc, true, ctx) {
            doc.set_caret(end);
        }
        true
    }

    /// Replaces every match as one undo step.
    pub fn replace_all(&mut self, doc: &mut Doc, now: f64, ctx: &egui::Context) {
        self.refresh(doc, None, ctx);
        let Some(matcher) = &self.matcher else { return };
        let n = find::replace_all(doc, matcher, &self.replacement(), &self.scopes(doc));
        self.note = Some((format!("Replaced {n} occurrence{}", if n == 1 { "" } else { "s" }), now));
        self.refresh(doc, None, ctx);
    }

    /// One cursor per match (Ctrl+Shift+L while finding). Returns false with no matches.
    pub fn select_all(&mut self, doc: &mut Doc, ctx: &egui::Context) -> bool {
        self.refresh(doc, None, ctx);
        let near = doc.primary().start();
        doc.select_ranges(&self.matches, near) > 0
    }

    /// Flips a find option. Returns false for commands that are not toggles.
    pub fn toggle(&mut self, cmd: Cmd, doc: &mut Doc) -> bool {
        match cmd {
            Cmd::ToggleMatchCase => self.case = !self.case,
            Cmd::ToggleWholeWord => self.word = !self.word,
            Cmd::ToggleRegex => self.regex = !self.regex,
            Cmd::TogglePreserveCase => self.preserve_case = !self.preserve_case,
            Cmd::ToggleFindInSelection => {
                let ranges: Vec<Range<usize>> = doc.sels().iter().filter(|s| !s.is_empty()).map(|s| s.range()).collect();
                self.in_selection = !self.in_selection && !ranges.is_empty();
                doc.marks = if self.in_selection { ranges } else { Vec::new() };
            }
            _ => return false,
        }
        true
    }

    fn counter(&self) -> (String, Color32) {
        let n = self.matches.len();
        let total = if n >= MAX_MATCHES { format!("{n}+") } else { n.to_string() };
        match (&self.error, self.current) {
            (Some(_), _) => ("Invalid regex".into(), theme::danger()),
            _ if self.query.is_empty() => (String::new(), theme::text_dim()),
            _ if n == 0 => ("No results".into(), theme::danger()),
            (_, Some(c)) => (format!("{} of {total}", c + 1), theme::text_dim()),
            _ => (format!("{total} result{}", if n == 1 { "" } else { "s" }), theme::text_dim()),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, body: Rect, doc: &mut Doc, now: f64) -> FindOutcome {
        let mut out = FindOutcome::default();
        let ctx = ui.ctx().clone();
        let w = WIDTH.min(body.width() - 24.0).max(260.0);
        let rows = if self.replace_open { 2.0 } else { 1.0 };
        let rect = Rect::from_min_size(egui::pos2(body.right() - w - 20.0, body.top() + 6.0), Vec2::new(w, ROW_H * rows + 6.0));
        self.keys(ui, doc, &mut out);
        if !self.open {
            out.focus_text = true;
            return out;
        }
        let p = ui.painter();
        let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(90) };
        p.add(shadow.as_shape(rect, CornerRadius::same(theme::RADIUS_SM)));
        p.rect(rect, CornerRadius::same(theme::RADIUS_SM), theme::surface_3(), Stroke::new(1.0, theme::border()), egui::StrokeKind::Inside);
        // Blocks clicks from reaching the text underneath.
        ui.interact(rect, Id::new(("editor_find_bg", self.n)), egui::Sense::click());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(4.0, 3.0))).layout(Layout::top_down(Align::Min)));
        child.spacing_mut().item_spacing = Vec2::new(2.0, 0.0);
        let before = (self.query.clone(), self.case, self.word, self.regex);
        let field_w = w - 262.0;
        child.allocate_ui_with_layout(Vec2::new(w - 8.0, ROW_H), Layout::left_to_right(Align::Center), |ui| {
            let chevron = if self.replace_open { Icon::ChevronDown } else { Icon::ChevronRight };
            if icon_button(ui, chevron, false, &keybindings::hint("Toggle replace", Action::EditorReplace)) {
                self.replace_open = !self.replace_open;
            }
            let hint = if self.in_selection { "Find in selection" } else { "Find" };
            let error = self.error.clone();
            let resp = self.field(ui, Field::Query, hint, field_w, error.is_some());
            if let Some(e) = error {
                resp.on_hover_text(e);
            }
            if small_button(ui, "Aa", self.case, &keybindings::hint("Match case", Action::EditorMatchCase)) {
                self.case = !self.case;
            }
            if small_button(ui, "ab", self.word, &keybindings::hint("Match whole word", Action::EditorWholeWord)) {
                self.word = !self.word;
            }
            if small_button(ui, ".*", self.regex, &keybindings::hint("Use regular expression", Action::EditorRegex)) {
                self.regex = !self.regex;
            }
            let (count, color) = self.counter();
            ui.add_sized(Vec2::new(70.0, 20.0), egui::Label::new(RichText::new(count).size(11.0).color(color)).truncate());
            if icon_button(ui, Icon::Up, false, &keybindings::hint("Previous match (Shift+Enter)", Action::EditorFindPrevious)) {
                out.reveal |= self.step(doc, false, &ctx);
            }
            if icon_button(ui, Icon::Down, false, &keybindings::hint("Next match (Enter)", Action::EditorFindNext)) {
                out.reveal |= self.step(doc, true, &ctx);
            }
            if icon_button(ui, Icon::InSelection, self.in_selection, &keybindings::hint("Find in selection", Action::EditorFindInSelection)) {
                self.toggle(Cmd::ToggleFindInSelection, doc);
            }
            if icon_button(ui, Icon::Close, false, "Close (Esc)") {
                self.close(doc);
                out.focus_text = true;
            }
        });
        if self.replace_open && self.open {
            child.allocate_ui_with_layout(Vec2::new(w - 8.0, ROW_H), Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(24.0);
                self.field(ui, Field::Replace, "Replace", field_w, false);
                if small_button(ui, "AB", self.preserve_case, &keybindings::hint("Preserve case", Action::EditorPreserveCase)) {
                    self.preserve_case = !self.preserve_case;
                }
                if text_button(ui, "Replace", &keybindings::hint("Replace this match (Enter)", Action::EditorReplaceOne)) {
                    out.reveal |= self.replace_one(doc, &ctx);
                }
                if text_button(ui, "All", &keybindings::hint("Replace all matches", Action::EditorReplaceAll)) {
                    self.replace_all(doc, now, &ctx);
                }
                if let Some((note, at)) = &self.note {
                    if now - at < NOTE_SECS {
                        ui.label(RichText::new(note).size(11.0).color(theme::text_dim()));
                    } else {
                        self.note = None;
                    }
                }
            });
        }
        if before != (self.query.clone(), self.case, self.word, self.regex) {
            self.seek = true;
            ctx.request_repaint();
        }
        out
    }

    /// Enter / Shift+Enter / Esc while one of the fields has focus (taken before the
    /// field would lose focus on Enter).
    fn keys(&mut self, ui: &Ui, doc: &mut Doc, out: &mut FindOutcome) {
        let focused = ui.memory(|m| m.focused());
        let field = [Field::Query, Field::Replace].into_iter().find(|f| focused == Some(self.id(*f)));
        let Some(field) = field else { return };
        let ctx = ui.ctx().clone();
        let (back, enter, escape) = ui.input_mut(|i| {
            (i.consume_key(Modifiers::SHIFT, Key::Enter), i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape))
        });
        // Tab goes between the two fields, not to the toggle buttons.
        let (other, mods) = if field == Field::Query { (Field::Replace, Modifiers::NONE) } else { (Field::Query, Modifiers::SHIFT) };
        if self.replace_open && ui.input_mut(|i| i.consume_key(mods, Key::Tab)) {
            self.focus = Some(other);
        }
        if escape {
            self.close(doc);
        } else if back {
            out.reveal |= self.step(doc, false, &ctx);
        } else if enter && field == Field::Replace {
            out.reveal |= self.replace_one(doc, &ctx);
        } else if enter {
            out.reveal |= self.step(doc, true, &ctx);
        }
    }

    fn field(&mut self, ui: &mut Ui, field: Field, hint: &str, width: f32, error: bool) -> egui::Response {
        let id = self.id(field);
        let text = match field {
            Field::Query => &mut self.query,
            Field::Replace => &mut self.replace,
        };
        let chars = text.chars().count();
        let edit = egui::TextEdit::singleline(text).id(id).hint_text(hint).desired_width(width).font(FontId::proportional(12.5));
        let resp = ui.add(edit);
        if resp.has_focus() {
            hold_keys(ui, id);
        }
        if error {
            ui.painter().rect_stroke(resp.rect.expand(1.0), CornerRadius::same(3), Stroke::new(1.0, theme::danger()), egui::StrokeKind::Outside);
        }
        if self.focus == Some(field) {
            self.focus = None;
            resp.request_focus();
            // Select the seeded text so typing replaces it.
            let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(chars))));
            state.store(ui.ctx(), id);
        }
        resp
    }
}

/// Keeps Esc and Tab for the widget: egui would otherwise drop the focus on Esc and move
/// it to the nearest button on Tab before the widget sees the key.
fn hold_keys(ui: &Ui, id: Id) {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
}

/// A square toggle / icon button; `on` tints it with the accent colour.
fn small_button(ui: &mut Ui, label: &str, on: bool, tip: &str) -> bool {
    let color = if on { theme::accent() } else { theme::text_dim() };
    let mut button = egui::Button::new(RichText::new(label).size(11.5).color(color)).min_size(Vec2::splat(22.0)).frame(on);
    if on {
        button = button.fill(theme::accent().gamma_multiply(0.18)).stroke(Stroke::new(1.0, theme::accent().gamma_multiply(0.6)));
    }
    ui.add(button).on_hover_text(tip).clicked()
}

#[derive(Clone, Copy)]
enum Icon {
    ChevronRight,
    ChevronDown,
    Up,
    Down,
    InSelection,
    Close,
}

/// A square button whose icon is drawn with lines, so it does not depend on which
/// symbols the UI font has.
fn icon_button(ui: &mut Ui, icon: Icon, on: bool, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
    let p = ui.painter();
    if on {
        p.rect(
            rect.shrink(1.0),
            CornerRadius::same(3),
            theme::accent().gamma_multiply(0.18),
            Stroke::new(1.0, theme::accent().gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        p.rect_filled(rect.shrink(1.0), CornerRadius::same(3), theme::surface_2());
    }
    let color = if on {
        theme::accent()
    } else if resp.hovered() {
        theme::text()
    } else {
        theme::text_dim()
    };
    let s = Stroke::new(1.4, color);
    let c = rect.center();
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let lines: &[[(f32, f32); 2]] = match icon {
        Icon::ChevronRight => &[[(-2.0, -4.0), (2.0, 0.0)], [(2.0, 0.0), (-2.0, 4.0)]],
        Icon::ChevronDown => &[[(-4.0, -2.0), (0.0, 2.0)], [(0.0, 2.0), (4.0, -2.0)]],
        Icon::Up => &[[(0.0, 5.0), (0.0, -5.0)], [(-4.0, -1.0), (0.0, -5.0)], [(4.0, -1.0), (0.0, -5.0)]],
        Icon::Down => &[[(0.0, -5.0), (0.0, 5.0)], [(-4.0, 1.0), (0.0, 5.0)], [(4.0, 1.0), (0.0, 5.0)]],
        Icon::InSelection => &[[(-5.0, -4.0), (5.0, -4.0)], [(-5.0, 0.0), (2.0, 0.0)], [(-5.0, 4.0), (5.0, 4.0)]],
        Icon::Close => &[[(-4.0, -4.0), (4.0, 4.0)], [(-4.0, 4.0), (4.0, -4.0)]],
    };
    for [a, b] in lines {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], s);
    }
    resp.on_hover_text(tip).clicked()
}

fn text_button(ui: &mut Ui, label: &str, tip: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(label).size(11.5)).min_size(Vec2::new(0.0, 22.0))).on_hover_text(tip).clicked()
}

/// `12`, `12:5` or `12,5` → 1-based (line, column).
pub fn parse_goto(text: &str) -> Option<(usize, usize)> {
    let mut parts = text.trim().splitn(2, [':', ',']);
    let line = parts.next()?.trim().parse::<usize>().ok()?;
    let col = match parts.next().map(str::trim) {
        Some("") | None => 1,
        Some(c) => c.parse::<usize>().ok()?,
    };
    Some((line.max(1), col.max(1)))
}

/// Byte position of a 1-based line and column (in chars), clamped into the text.
pub fn goto_pos(doc: &Doc, line: usize, col: usize) -> usize {
    let line = line.clamp(1, doc.buf.line_count()) - 1;
    let text = doc.buf.line(line);
    doc.buf.line_start(line) + text.char_indices().nth(col.saturating_sub(1)).map_or(text.len(), |(i, _)| i)
}

/// The "go to line" box.
pub struct GotoLine {
    n: u64,
    text: String,
    focus: bool,
}

impl GotoLine {
    pub fn new(n: u64) -> Self {
        Self { n, text: String::new(), focus: true }
    }

    fn id(&self) -> Id {
        Id::new(("editor_goto", self.n))
    }

    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        ctx.memory(|m| m.focused()) == Some(self.id())
    }

    /// Returns `Some(jumped)` when the box should close.
    pub fn ui(&mut self, ui: &mut Ui, body: Rect, doc: &mut Doc) -> Option<bool> {
        let (enter, escape) = if self.has_focus(ui.ctx()) {
            ui.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)))
        } else {
            (false, false)
        };
        let target = parse_goto(&self.text);
        if enter {
            if let Some((line, col)) = target {
                let at = goto_pos(doc, line, col);
                doc.set_caret(at);
            }
            return Some(target.is_some());
        }
        if escape {
            return Some(false);
        }
        let w = 300.0_f32.min(body.width() - 24.0);
        let rect = Rect::from_min_size(egui::pos2(body.center().x - w / 2.0, body.top() + 6.0), Vec2::new(w, 58.0));
        let p = ui.painter();
        let shadow = egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha(90) };
        p.add(shadow.as_shape(rect, CornerRadius::same(theme::RADIUS_SM)));
        p.rect(rect, CornerRadius::same(theme::RADIUS_SM), theme::surface_3(), Stroke::new(1.0, theme::border()), egui::StrokeKind::Inside);
        ui.interact(rect, Id::new(("editor_goto_bg", self.n)), egui::Sense::click());
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(8.0)).layout(Layout::top_down(Align::Min)));
        let id = self.id();
        let resp = child
            .add(egui::TextEdit::singleline(&mut self.text).id(id).hint_text("Line or line:column").desired_width(w - 24.0).font(FontId::proportional(12.5)));
        if std::mem::take(&mut self.focus) {
            resp.request_focus();
        }
        if resp.has_focus() {
            hold_keys(ui, id);
        }
        let (line, col) = doc.line_col();
        let help = match target {
            Some((l, c)) => format!("Go to line {}, column {c}", l.min(doc.buf.line_count())),
            None if self.text.trim().is_empty() => format!("Current: line {line}, column {col}  ·  1 – {}", doc.buf.line_count()),
            None => "Type a line number, optionally :column".to_string(),
        };
        child.add_space(4.0);
        child.label(RichText::new(help).size(11.0).color(theme::text_dim()));
        (resp.lost_focus() && !enter).then_some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(doc: &mut Doc, query: &str) -> (FindWidget, egui::Context) {
        let ctx = egui::Context::default();
        let mut f = FindWidget::new(1);
        f.show(doc, true);
        f.query = query.to_string();
        f.refresh(doc, None, &ctx);
        (f, ctx)
    }

    #[test]
    fn stepping_wraps_and_counts() {
        let mut doc = Doc::new("ab ab ab");
        let (mut f, ctx) = widget(&mut doc, "ab");
        assert_eq!(f.counter().0, "3 results");
        assert!(f.step(&mut doc, true, &ctx));
        assert_eq!((doc.primary().range(), f.counter().0), (0..2, "1 of 3".to_string()));
        f.step(&mut doc, true, &ctx);
        f.step(&mut doc, true, &ctx);
        assert_eq!(f.counter().0, "3 of 3");
        f.step(&mut doc, true, &ctx);
        assert_eq!(doc.primary().range(), 0..2, "wraps to the first");
        f.step(&mut doc, false, &ctx);
        assert_eq!(doc.primary().range(), 6..8, "and back to the last");
        doc.set_caret(4);
        f.refresh(&mut doc, None, &ctx);
        assert_eq!(f.counter().0, "3 results", "the cursor is not on a match");
        f.step(&mut doc, false, &ctx);
        assert_eq!(doc.primary().range(), 3..5, "previous from inside a match is that match");
    }

    #[test]
    fn seeds_from_the_selection_or_the_word() {
        let mut doc = Doc::new("alpha beta\ngamma");
        doc.set_caret(7);
        let mut f = FindWidget::new(1);
        f.show(&doc, false);
        assert_eq!((f.query.as_str(), f.replace_open), ("beta", false));
        doc.select(0..5);
        f.show(&doc, true);
        assert_eq!((f.query.as_str(), f.replace_open), ("alpha", true));
        doc.select(6..14);
        f.show(&doc, false);
        assert_eq!(f.query, "alpha", "a multi-line selection does not seed");
        assert!(f.replace_open, "replace stays open");
        f.regex = true;
        doc.select(0..5);
        doc.replace_and_select(0..5, "a.b");
        f.show(&doc, false);
        assert_eq!(f.query, r"a\.b", "regex mode escapes the seed");
    }

    #[test]
    fn replace_one_then_all_with_regex_groups() {
        let mut doc = Doc::new("x=1 y=2 z=3");
        let (mut f, ctx) = widget(&mut doc, r"(\w)=(\d)");
        f.regex = true;
        f.replace = "$2=$1".into();
        f.step(&mut doc, true, &ctx);
        assert!(f.replace_one(&mut doc, &ctx));
        assert_eq!(doc.text(), "1=x y=2 z=3");
        assert_eq!(doc.primary().range(), 4..7, "moved on to the next match");
        f.replace_all(&mut doc, 0.0, &ctx);
        assert_eq!(doc.text(), "1=x 2=y 3=z");
        assert_eq!(f.note.as_ref().unwrap().0, "Replaced 2 occurrences");
        doc.undo();
        assert_eq!(doc.text(), "1=x y=2 z=3", "replace all is one undo step");
    }

    #[test]
    fn invalid_regex_is_an_error_state() {
        let mut doc = Doc::new("a(b");
        let (mut f, ctx) = widget(&mut doc, "(");
        assert_eq!(f.counter().0, "1 result");
        f.regex = true;
        f.refresh(&mut doc, None, &ctx);
        assert!(f.error.is_some());
        assert_eq!(f.counter().0, "Invalid regex");
        assert!(f.matches().is_empty());
        assert!(!f.step(&mut doc, true, &ctx));
        f.replace_all(&mut doc, 0.0, &ctx);
        assert_eq!(doc.text(), "a(b");
    }

    #[test]
    fn find_in_selection_limits_matches_and_replace_all() {
        let mut doc = Doc::new("a a a a a");
        doc.select(2..7);
        let (mut f, ctx) = widget(&mut doc, "a");
        assert_eq!(f.matches().len(), 5);
        assert!(f.toggle(Cmd::ToggleFindInSelection, &mut doc));
        f.refresh(&mut doc, None, &ctx);
        assert_eq!(f.matches(), [2..3, 4..5, 6..7]);
        f.replace = "bb".into();
        f.replace_all(&mut doc, 0.0, &ctx);
        assert_eq!(doc.text(), "a bb bb bb a");
        assert!(f.select_all(&mut doc, &ctx) || f.matches().is_empty());
        f.close(&mut doc);
        assert!(doc.marks.is_empty() && !f.in_selection);
    }

    #[test]
    fn typing_in_the_query_jumps_to_the_first_match_after_the_cursor() {
        let mut doc = Doc::new("foo bar foo bar");
        doc.set_caret(5);
        let ctx = egui::Context::default();
        let mut f = FindWidget::new(1);
        f.show(&doc, false);
        f.query = "foo".into();
        f.seek = true;
        f.refresh(&mut doc, Some(0.0), &ctx);
        assert_eq!(doc.primary().range(), 8..11);
        assert_eq!(f.counter().0, "2 of 2");
    }

    #[test]
    fn large_files_debounce_the_search() {
        let mut doc = Doc::new("needle\n".repeat(DEBOUNCE_ABOVE / 7 + 10));
        let ctx = egui::Context::default();
        let mut f = FindWidget::new(1);
        f.open = true;
        f.query = "needle".into();
        f.refresh(&mut doc, Some(10.0), &ctx);
        assert!(f.matches().is_empty(), "waits for a pause");
        f.refresh(&mut doc, Some(10.05), &ctx);
        assert!(f.matches().is_empty());
        f.refresh(&mut doc, Some(10.2), &ctx);
        assert_eq!(f.matches().len(), MAX_MATCHES);
        assert_eq!(f.counter().0, format!("{MAX_MATCHES}+ results"));
    }

    #[test]
    fn goto_parses_line_and_column() {
        assert_eq!(parse_goto("12"), Some((12, 1)));
        assert_eq!(parse_goto(" 12:5 "), Some((12, 5)));
        assert_eq!(parse_goto("3,0"), Some((3, 1)));
        assert_eq!(parse_goto("7:"), Some((7, 1)));
        assert_eq!(parse_goto("x"), None);
        assert_eq!(parse_goto("3:y"), None);
        let doc = Doc::new("añb\ncd\n");
        assert_eq!(goto_pos(&doc, 1, 3), 3);
        assert_eq!(goto_pos(&doc, 2, 99), 7, "the column clamps to the line end");
        assert_eq!(goto_pos(&doc, 99, 1), 8, "the line clamps to the last");
    }
}
