//! The code area of the built-in editor: draws a [`Doc`] (only the rows on screen),
//! with syntax colours, a pinned line-number gutter, every cursor and selection, find
//! matches, bracket pairs and marks on the scrollbar, and turns keys and the mouse into
//! editor commands.

mod highlight;
mod input;
mod paint;
mod rows;

use std::ops::Range;

use eframe::egui::{self, FontId, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

use highlight::Highlighter;
pub use highlight::language_for;
pub(crate) use input::widget_keys;
use rows::RowMap;

use crate::editor::{Cmd, Doc};
use crate::keybindings::Binding;

const GUTTER_PAD: f32 = 26.0;
const NO_GUTTER: f32 = 10.0;
const MAX_GUTTER: f32 = 120.0;
const MIN_DIGITS: usize = 3;
const TOP_PAD: f32 = 6.0;
const RIGHT_PAD: f32 = 24.0;
/// Width kept free for the vertical scrollbar when wrapping.
const SCROLLBAR: f32 = 14.0;

pub struct Look {
    pub font: FontId,
    pub dark: bool,
    pub wrap: bool,
    pub line_numbers: bool,
}

/// Find matches to highlight (sorted) and the one the find widget is on.
#[derive(Default)]
pub struct Marks<'a> {
    pub matches: &'a [Range<usize>],
    pub current: Option<usize>,
}

/// What the code area asks of the editor tab after a frame.
#[derive(Default)]
pub struct CodeOutput {
    /// Commands the tab handles (find, save, zoom...).
    pub cmds: Vec<Cmd>,
    /// Esc was pressed in the text.
    pub escape: bool,
    pub has_focus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reveal {
    No,
    /// Scroll just enough to show the primary cursor.
    Minimal,
    /// Centre it when it is off screen (jumping to a find match or a line).
    Center,
}

/// Screen geometry of a frame.
#[derive(Clone, Copy)]
struct Geom {
    /// Top-left of the scrolled content.
    origin: egui::Pos2,
    /// Screen x of text column 0.
    text_x: f32,
    row_h: f32,
    char_w: f32,
    gutter_w: f32,
    tab: usize,
}

impl Geom {
    fn row_y(&self, row: usize) -> f32 {
        self.origin.y + TOP_PAD + row as f32 * self.row_h
    }

    fn row_at(&self, y: f32) -> usize {
        ((y - self.origin.y - TOP_PAD) / self.row_h).floor().max(0.0) as usize
    }
}

/// (text revision, cursor) → the bracket pair at the cursor, if any.
type BracketCache = ((u64, usize), Option<(usize, usize)>);

/// The view state of one editor, kept across frames.
pub struct CodeView {
    id: Id,
    hl: Highlighter,
    rows: RowMap,
    seen_sels: u64,
    drag: Option<input::Drag>,
    /// First key of a chord (`Ctrl+K`) waiting for the second.
    chord: Option<Binding>,
    /// The last whole-line copy: pasting exactly this inserts above the line.
    line_clip: Option<String>,
    preedit: String,
    blink_from: f64,
    reveal: Reveal,
    scroll_rows: f32,
    want_focus: bool,
    bracket: Option<BracketCache>,
}

impl CodeView {
    pub fn new(id: Id, language: Option<&str>, dark: bool) -> Self {
        Self {
            id,
            hl: Highlighter::new(language, dark),
            rows: RowMap::default(),
            seen_sels: u64::MAX,
            drag: None,
            chord: None,
            line_clip: None,
            preedit: String::new(),
            blink_from: 0.0,
            reveal: Reveal::No,
            scroll_rows: 0.0,
            want_focus: false,
            bracket: None,
        }
    }

    pub fn id(&self) -> Id {
        self.id
    }

    /// Gives the text keyboard focus on the next frame.
    pub fn focus(&mut self) {
        self.want_focus = true;
    }

    /// Centres the primary cursor on the next frame if it is off screen.
    pub fn reveal_center(&mut self) {
        self.reveal = Reveal::Center;
    }

    /// "Ctrl+K" while the second key of a chord is awaited.
    pub fn chord_label(&self) -> Option<String> {
        self.chord.as_ref().map(Binding::label)
    }

    pub(super) fn chord_mut(&mut self) -> &mut Option<Binding> {
        &mut self.chord
    }

    /// Whether soft wrap is on this frame (a very long line forces it).
    fn wraps(&self, look: &Look) -> bool {
        look.wrap || self.rows.max_len > rows::LONG_LINE
    }

    pub fn show(&mut self, ui: &mut Ui, doc: &mut Doc, look: &Look, marks: &Marks<'_>, read_only: bool, interactive: bool) -> CodeOutput {
        let mut out = CodeOutput::default();
        let outer = ui.available_rect_before_wrap();
        let (row_h, char_w) = ui.fonts_mut(|f| (f.row_height(&look.font), f.glyph_width(&look.font, '0')));
        let digits = doc.buf.line_count().to_string().len().max(MIN_DIGITS);
        let gutter_w = if look.line_numbers { (digits as f32 * char_w + GUTTER_PAD).min(MAX_GUTTER) } else { NO_GUTTER };
        let tab = doc.opts.tab_width.clamp(1, 16);
        self.hl.set_dark(look.dark);
        if self.rows.max_len == 0 {
            self.rows.update(doc, None, tab);
        }
        let wrap = self.wraps(look);
        let cols = wrap.then(|| (((outer.width() - gutter_w - RIGHT_PAD - SCROLLBAR) / char_w).floor() as usize).max(20));
        doc.view.wrap_cols = cols;
        doc.view.page_rows = ((outer.height() / row_h) as usize).saturating_sub(2).max(1);

        if std::mem::take(&mut self.want_focus) {
            ui.memory_mut(|m| m.request_focus(self.id));
        }
        let scroll = egui::ScrollArea::new([!wrap, true]).id_salt(self.id.with("scroll")).auto_shrink([false, false]);
        scroll.show_viewport(ui, |ui, viewport| {
            let clip = ui.clip_rect();
            let origin = ui.max_rect().min;
            let geom = Geom { origin, text_x: origin.x + gutter_w, row_h, char_w, gutter_w, tab };
            self.rows.update(doc, cols, tab);

            let resp = ui.interact(clip, self.id, Sense::click_and_drag());
            if interactive {
                input::pointer(self, ui, &resp, doc, &geom, look);
            }
            let has_focus = ui.memory(|m| m.has_focus(self.id));
            if has_focus {
                input::hold_focus(ui, self.id);
                if interactive {
                    input::keyboard(self, ui, doc, read_only, &mut out);
                }
            }
            out.has_focus = has_focus;
            if let Some(line) = doc.take_changed_from() {
                self.hl.invalidate(line);
            }
            self.rows.update(doc, cols, tab);

            let width = match cols {
                Some(_) => clip.width().max(1.0),
                None => (gutter_w + self.rows.max_len as f32 * char_w + RIGHT_PAD + SCROLLBAR).max(clip.width()),
            };
            let height = (self.rows.total() as f32 * row_h + TOP_PAD + clip.height() * 0.5).max(clip.height());
            ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

            let now = ui.input(|i| i.time);
            if doc.sel_revision() != self.seen_sels {
                self.seen_sels = doc.sel_revision();
                self.blink_from = now;
                if self.reveal == Reveal::No {
                    self.reveal = Reveal::Minimal;
                }
            }
            let first = geom.row_at(viewport.min.y + origin.y);
            let last = (geom.row_at(viewport.max.y + origin.y) + 1).min(self.rows.total());
            paint::paint(self, ui, doc, look, marks, &geom, clip, first..last, has_focus, now);
            self.follow_cursor(ui, doc, &geom, clip, look);
            if self.scroll_rows != 0.0 {
                ui.scroll_with_delta_animation(vec2(0.0, -self.scroll_rows * row_h), egui::style::ScrollAnimation::none());
                self.scroll_rows = 0.0;
            }
        });
        paint::overview(ui, doc, marks, outer);
        out
    }

    /// Scrolls to the primary cursor when a selection changed.
    fn follow_cursor(&mut self, ui: &Ui, doc: &Doc, geom: &Geom, clip: Rect, look: &Look) {
        let reveal = std::mem::replace(&mut self.reveal, Reveal::No);
        if reveal == Reveal::No {
            return;
        }
        let head = doc.primary().head;
        let row = self.rows.row_of_pos(doc, head);
        let x = paint::x_of(ui, doc, &self.rows, geom, &look.font, row, head);
        let y = geom.row_y(row);
        let rect = Rect::from_min_max(
            pos2(x - geom.gutter_w - geom.char_w * 2.0, y - geom.row_h * 0.5),
            pos2(x + geom.char_w * 4.0 + SCROLLBAR, y + geom.row_h * 1.5),
        );
        let visible = y >= clip.top() && y + geom.row_h <= clip.bottom();
        let align = (reveal == Reveal::Center && !visible).then_some(egui::Align::Center);
        ui.scroll_to_rect_animation(rect, align, egui::style::ScrollAnimation::none());
    }
}
