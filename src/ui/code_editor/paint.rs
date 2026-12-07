//! Painting of the code area. Each visible row is laid out on its own (a few dozen
//! short galleys a frame, cached by egui), never the whole text.

use std::ops::Range;
use std::sync::Arc;

use eframe::egui::text::{CCursor, LayoutJob, TextFormat};
use eframe::egui::{self, Color32, CornerRadius, FontId, Galley, Rect, Stroke, Ui, pos2};

use super::highlight::Span;
use super::rows::{self, RowMap, Segment};
use super::{CodeView, Geom, Look, Marks};
use crate::editor::{Doc, Sel};
use crate::theme;

/// Marks drawn on the scrollbar at most (matches are sampled above this).
const MAX_OVERVIEW_MARKS: usize = 1500;
const OVERVIEW_W: f32 = 4.0;

/// A row on screen with its laid-out text.
struct Row {
    seg: Segment,
    galley: Arc<Galley>,
    y: f32,
}

impl Row {
    /// Screen x of buffer byte `pos` (clamped into the row).
    fn x(&self, doc: &Doc, geom: &Geom, pos: usize) -> f32 {
        let text = doc.buf.slice(self.seg.range.clone());
        let byte = pos.clamp(self.seg.range.start, self.seg.range.end) - self.seg.range.start;
        geom.text_x + self.galley.pos_from_cursor(CCursor::new(rows::disp_index(text, byte, geom.tab))).min.x
    }

    fn rect(&self, geom: &Geom, x0: f32, x1: f32) -> Rect {
        Rect::from_min_max(pos2(x0, self.y), pos2(x1, self.y + geom.row_h))
    }
}

fn format(font: &FontId, color: Color32, italics: bool) -> TextFormat {
    TextFormat { font_id: font.clone(), color, italics, ..Default::default() }
}

/// Appends `piece` with tabs expanded to the next stop; `col` is the running column.
fn push(job: &mut LayoutJob, piece: &str, col: &mut usize, tab: usize, fmt: TextFormat) {
    if piece.is_empty() {
        return;
    }
    if !piece.contains('\t') {
        *col += piece.chars().count();
        job.append(piece, 0.0, fmt);
        return;
    }
    let mut out = String::with_capacity(piece.len() + 8);
    for c in piece.chars() {
        let n = if c == '\t' { tab - *col % tab } else { 1 };
        if c == '\t' {
            out.extend(std::iter::repeat_n(' ', n));
        } else {
            out.push(c);
        }
        *col += n;
    }
    job.append(&out, 0.0, fmt);
}

/// The layout job of one row: `text` is the row's slice of the line, `offset` its byte
/// offset in the line (spans are in line bytes).
pub(super) fn row_job(text: &str, offset: usize, spans: Option<&[Span]>, font: &FontId, tab: usize) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    job.break_on_newline = false;
    let plain = format(font, theme::text(), false);
    let (mut col, mut at) = (0, 0);
    for s in spans.unwrap_or_default() {
        if s.range.end <= offset + at {
            continue;
        }
        if s.range.start >= offset + text.len() {
            break;
        }
        let (a, b) = (s.range.start.max(offset + at) - offset, s.range.end.min(offset + text.len()) - offset);
        if !text.is_char_boundary(a) || !text.is_char_boundary(b) {
            continue;
        }
        push(&mut job, &text[at..a], &mut col, tab, plain.clone());
        push(&mut job, &text[a..b], &mut col, tab, format(font, s.color, s.italics));
        at = b;
    }
    push(&mut job, &text[at..], &mut col, tab, plain);
    job
}

fn plain_galley(ui: &Ui, text: &str, font: &FontId, tab: usize) -> Arc<Galley> {
    let job = row_job(text, 0, None, font, tab);
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Screen x of byte `pos` on visual row `row` (for rows that may be off screen).
pub(super) fn x_of(ui: &Ui, doc: &Doc, map: &RowMap, geom: &Geom, font: &FontId, row: usize, pos: usize) -> f32 {
    let seg = map.segment(doc, row);
    let text = doc.buf.slice(seg.range.clone());
    let byte = pos.clamp(seg.range.start, seg.range.end) - seg.range.start;
    geom.text_x + plain_galley(ui, text, font, geom.tab).pos_from_cursor(CCursor::new(rows::disp_index(text, byte, geom.tab))).min.x
}

/// The buffer position under screen point `p`, and its (line, display column).
pub(super) fn hit(ui: &Ui, doc: &Doc, map: &RowMap, geom: &Geom, font: &FontId, p: egui::Pos2) -> (usize, (usize, usize)) {
    let row = geom.row_at(p.y).min(map.total() - 1);
    let seg = map.segment(doc, row);
    let text = doc.buf.slice(seg.range.clone());
    let index = plain_galley(ui, text, font, geom.tab).cursor_from_pos(egui::vec2(p.x - geom.text_x, 0.0)).index.0;
    let mut pos = seg.range.start + rows::byte_index(text, index, geom.tab);
    // The end of a wrapped row is the start of the next: stay on the clicked row.
    if pos == seg.range.end && pos < doc.buf.line_end(seg.line) && pos > seg.range.start {
        pos = doc.buf.prev(pos);
    }
    let col = ((p.x - geom.text_x) / geom.char_w).round().max(0.0) as usize;
    let line_col = crate::editor::wrap::col_of(doc.buf.line(seg.line), seg.range.start - doc.buf.line_start(seg.line), geom.tab);
    (pos, (seg.line, if seg.first { col } else { line_col + col }))
}

/// Ranges of `items` (sorted, non-overlapping) that touch `range`.
fn touching<T>(items: &[T], range: &Range<usize>, span: impl Fn(&T) -> Range<usize>) -> Range<usize> {
    let from = items.partition_point(|i| span(i).end < range.start);
    let to = from + items[from..].partition_point(|i| span(i).start <= range.end);
    from..to
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint(
    view: &mut CodeView,
    ui: &Ui,
    doc: &Doc,
    look: &Look,
    marks: &Marks<'_>,
    geom: &Geom,
    clip: Rect,
    visible: Range<usize>,
    focused: bool,
    now: f64,
) {
    // Colours first: parse down to the bottom of the viewport within the frame budget.
    let (top_line, bottom_line) = (view.rows.segment(doc, visible.start).line, view.rows.segment(doc, visible.end.saturating_sub(1)).line);
    if !view.hl.advance(doc, top_line, bottom_line + 1) {
        ui.ctx().request_repaint();
    }
    let mut rows_on_screen: Vec<Row> = Vec::with_capacity(visible.len());
    for r in visible {
        let seg = view.rows.segment(doc, r);
        let text = doc.buf.slice(seg.range.clone());
        let spans = view.hl.spans(doc, seg.line);
        let job = row_job(text, seg.range.start - doc.buf.line_start(seg.line), spans.as_deref(), &look.font, geom.tab);
        rows_on_screen.push(Row { galley: ui.fonts_mut(|f| f.layout_job(job)), y: geom.row_y(r), seg });
    }
    let Some(shown) = rows_on_screen.first().map(|f| f.seg.range.start..rows_on_screen.last().map_or(0, |l| l.seg.range.end)) else { return };
    let p = ui.painter_at(clip);
    let primary = doc.primary();
    let sels = doc.sels();

    // Current line.
    if focused && primary.is_empty() && sels.len() == 1 {
        let line = doc.buf.line_of(primary.head);
        for row in rows_on_screen.iter().filter(|r| r.seg.line == line) {
            p.rect_filled(row.rect(geom, clip.left(), clip.right()), CornerRadius::ZERO, theme::surface_2().gamma_multiply(0.7));
        }
    }
    // "Find in selection" scope, matches, then selections.
    let scope = theme::blue().gamma_multiply(0.10);
    let soft = theme::warn().gamma_multiply(0.22);
    let selection = ui.visuals().selection.bg_fill;
    let selection = if focused { selection } else { selection.gamma_multiply(0.6) };
    for row in &rows_on_screen {
        let r = &row.seg.range;
        let band = |s: &Range<usize>, tail: bool| {
            let x1 = row.x(doc, geom, s.end) + if tail && s.end > r.end { geom.char_w * 0.6 } else { 0.0 };
            row.rect(geom, row.x(doc, geom, s.start), x1.max(row.x(doc, geom, s.start) + 2.0))
        };
        for m in &doc.marks[touching(&doc.marks, r, Clone::clone)] {
            p.rect_filled(band(m, true), CornerRadius::ZERO, scope);
        }
        let hits = touching(marks.matches, r, Clone::clone);
        for (i, m) in marks.matches[hits.clone()].iter().enumerate() {
            let rect = band(m, false);
            if Some(hits.start + i) == marks.current {
                p.rect_filled(rect, CornerRadius::same(2), theme::warn().gamma_multiply(0.32));
                p.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, theme::warn()), egui::StrokeKind::Inside);
            } else {
                p.rect_filled(rect, CornerRadius::same(2), soft);
            }
        }
        for s in sels[touching(sels, r, Sel::range)].iter().filter(|s| !s.is_empty()) {
            p.rect_filled(band(&s.range(), true), CornerRadius::ZERO, selection);
        }
    }
    // Bracket pair at the cursor.
    let key = (doc.revision(), primary.head);
    if view.bracket.as_ref().map(|b| b.0) != Some(key) {
        view.bracket = Some((key, (sels.len() == 1 && primary.is_empty()).then(|| doc.matching_bracket(primary.head)).flatten()));
    }
    if let Some((_, Some((a, b)))) = view.bracket {
        for at in [a, b] {
            if let Some(row) = rows_on_screen.iter().find(|r| r.seg.range.start <= at && at < r.seg.range.end) {
                let rect = row.rect(geom, row.x(doc, geom, at), row.x(doc, geom, at + 1));
                p.rect_filled(rect, CornerRadius::same(2), theme::accent().gamma_multiply(0.18));
                p.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, theme::accent().gamma_multiply(0.8)), egui::StrokeKind::Inside);
            }
        }
    }
    // Text.
    for row in &rows_on_screen {
        p.galley(pos2(geom.text_x, row.y), row.galley.clone(), theme::text());
    }
    // Carets (blinking while focused) and the IME composition at the primary one.
    let blink_on = !focused || ((now - view.blink_from) % 1.0) < 0.5;
    if focused {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    let caret = if focused { theme::text() } else { theme::text_faint() };
    for s in &sels[touching(sels, &shown, Sel::range)] {
        // A caret at the end of a wrapped row belongs to the next row's start.
        let Some(row) = rows_on_screen.iter().rev().find(|r| r.seg.range.start <= s.head && s.head <= r.seg.range.end) else { continue };
        let x = row.x(doc, geom, s.head);
        if blink_on {
            p.rect_filled(row.rect(geom, x - 0.75, x + 0.75), CornerRadius::ZERO, caret);
        }
        if focused && *s == primary {
            if !view.preedit.is_empty() {
                let g = p.layout_no_wrap(view.preedit.clone(), look.font.clone(), theme::text());
                let rect = Rect::from_min_size(pos2(x, row.y), g.size());
                p.rect_filled(rect, CornerRadius::ZERO, theme::surface_3());
                p.galley(rect.min, g, theme::text());
                p.hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0, theme::text()));
            }
            let cursor_rect = row.rect(geom, x, x + 1.0);
            ui.ctx().output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect: clip, cursor_rect, should_interrupt_composition: false });
            });
        }
    }
    gutter(&p, doc, look, geom, clip, &rows_on_screen, focused.then(|| doc.buf.line_of(primary.head)));
}

/// Line numbers, pinned to the visible left edge so they stay put while scrolling sideways.
fn gutter(p: &egui::Painter, doc: &Doc, look: &Look, geom: &Geom, clip: Rect, rows_on_screen: &[Row], cursor_line: Option<usize>) {
    let _ = doc;
    let rect = Rect::from_min_max(clip.min, pos2(clip.left() + geom.gutter_w - 8.0, clip.bottom()));
    p.rect_filled(rect, CornerRadius::ZERO, theme::surface());
    if !look.line_numbers {
        return;
    }
    for row in rows_on_screen.iter().filter(|r| r.seg.first) {
        let color = if Some(row.seg.line) == cursor_line { theme::text_dim() } else { theme::text_faint().gamma_multiply(0.85) };
        p.text(pos2(rect.right() - 10.0, row.y), egui::Align2::RIGHT_TOP, (row.seg.line + 1).to_string(), look.font.clone(), color);
    }
    p.vline(rect.right(), rect.y_range(), Stroke::new(1.0, theme::border().gamma_multiply(0.5)));
}

/// Where the matches are in the file, as marks along the right edge (over the scrollbar).
pub(super) fn overview(ui: &Ui, doc: &Doc, marks: &Marks<'_>, area: Rect) {
    if marks.matches.is_empty() {
        return;
    }
    let p = ui.painter_at(area);
    let lines = doc.buf.line_count().max(1) as f32;
    let step = marks.matches.len().div_ceil(MAX_OVERVIEW_MARKS);
    let y_of = |m: &Range<usize>| area.top() + (doc.buf.line_of(m.start) as f32 + 0.5) / lines * area.height();
    for m in marks.matches.iter().step_by(step) {
        let y = y_of(m);
        p.rect_filled(
            Rect::from_min_max(pos2(area.right() - OVERVIEW_W, y - 1.0), pos2(area.right(), y + 1.0)),
            CornerRadius::ZERO,
            theme::warn().gamma_multiply(0.75),
        );
    }
    if let Some(m) = marks.current.and_then(|c| marks.matches.get(c)) {
        let y = y_of(m);
        p.rect_filled(Rect::from_min_max(pos2(area.right() - OVERVIEW_W - 2.0, y - 1.5), pos2(area.right(), y + 1.5)), CornerRadius::ZERO, theme::warn());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_jobs_colour_spans_and_expand_tabs() {
        let font = FontId::monospace(13.0);
        let span = |r: Range<usize>| Span { range: r, color: Color32::RED, italics: false };
        let job = row_job("\tlet x", 0, Some(&[span(1..4)]), &font, 4);
        assert_eq!(job.text, "    let x");
        assert_eq!(job.sections.len(), 3);
        let bytes = |i: usize| job.sections[i].byte_range.start.0..job.sections[i].byte_range.end.0;
        assert_eq!(bytes(1), 4..7);
        assert_eq!(job.sections[1].format.color, Color32::RED);
        // The second row of a wrapped line: spans are in line bytes.
        let job = row_job("world", 6, Some(&[span(0..8), Span { italics: true, ..span(8..11) }]), &font, 4);
        assert_eq!(job.text, "world");
        let bytes = |i: usize| job.sections[i].byte_range.start.0..job.sections[i].byte_range.end.0;
        assert_eq!((bytes(0), bytes(1)), (0..2, 2..5));
        assert_eq!(row_job("plain", 0, None, &font, 4).sections.len(), 1);
    }

    #[test]
    fn touching_finds_the_overlapping_items() {
        let items = [0..2, 5..7, 9..9, 12..20];
        assert_eq!(touching(&items, &(6..10), Clone::clone), 1..3);
        assert_eq!(touching(&items, &(3..4), Clone::clone), 1..1);
        assert_eq!(touching(&items, &(2..5), Clone::clone), 0..2, "touching ends count");
    }
}
