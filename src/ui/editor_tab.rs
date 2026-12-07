//! Editor dock tab for one remote file: breadcrumb bar, code area, find / replace
//! widget, "go to line" and the status bar; Ctrl+S uploads the file.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Id, Layout, Rect, RichText, Sense, Ui, Vec2};
use uuid::Uuid;

use super::code_editor::{self, CodeView, Look};
use super::editor_find::{FindWidget, GotoLine};
use super::sftp_chrome::icon_button;
use crate::commands::EditorDoc;
use crate::editor::lang::{self, Indent};
use crate::editor::{Cmd, Doc};
use crate::keybindings::{self, Action};
use crate::remote_edit::{self, Refusal};
use crate::settings::{self, EditorSettings};
use crate::ssh::sftp::Sftp;
use crate::theme;

#[cfg(test)]
mod shots;

static NEXT_EDITOR: AtomicU64 = AtomicU64::new(1);
const STATUS_H: f32 = 24.0;
const TOP_H: f32 = 28.0;
const FLASH_SECS: f64 = 2.4;

#[derive(Debug, Clone, PartialEq)]
enum SaveStatus {
    Idle,
    Saving,
    Saved(f64),
    Failed(String),
}

/// Result of an upload, with the text and line ending that were uploaded.
type SaveSlot = Arc<Mutex<Option<(Result<(), String>, String, bool)>>>;

pub struct EditorView {
    n: u64,
    host: Uuid,
    host_label: String,
    remote_path: String,
    file_name: String,
    language: Option<String>,
    doc: Doc,
    saved: String,
    saved_crlf: bool,
    crlf: bool,
    bom: bool,
    /// Decode failed; the text is a lossy preview and cannot be saved.
    read_only: Option<Refusal>,
    /// The text differs from `saved` (checked when the revision changes).
    text_dirty: bool,
    dirty_revision: u64,
    /// `None` for a scratch document (no server to save to).
    sftp: Option<Arc<Sftp>>,
    pipeline_kb: u32,
    status: SaveStatus,
    slot: SaveSlot,
    word_wrap: bool,
    code: CodeView,
    find: FindWidget,
    goto: Option<GotoLine>,
    /// Commands from the command palette, run on the next frame.
    queued: Vec<Cmd>,
    /// (selection revision, text revision) → characters selected, for the status bar.
    selected_chars: ((u64, u64), usize),
    confirm_close: bool,
    close_after_save: bool,
    rt: tokio::runtime::Handle,
    ctx: egui::Context,
}

/// What the tab asks of its host after a frame.
#[derive(Default)]
pub struct EditorOutcome {
    pub close: bool,
}

impl EditorView {
    pub fn new(doc: EditorDoc, rt: tokio::runtime::Handle, ctx: egui::Context) -> Self {
        let file_name = doc.remote_path.rsplit('/').next().unwrap_or(&doc.remote_path).to_string();
        let (text, crlf, bom, read_only) = match remote_edit::decode(&doc.bytes) {
            Ok(d) => (d.text, d.crlf, d.bom, None),
            Err(r) => (String::from_utf8_lossy(&doc.bytes).into_owned(), false, false, Some(r)),
        };
        let first_line = text.lines().next().unwrap_or("");
        let language = code_editor::language_for(&file_name, first_line);
        let prefs = settings::get().editor;
        let tab = prefs.tab_size.clamp(1, 16);
        let n = NEXT_EDITOR.fetch_add(1, Ordering::Relaxed);
        let mut model = Doc::new(text.clone());
        model.opts.lang = lang::for_file(&file_name);
        model.opts.tab_width = tab;
        // The file's own indentation wins over the setting.
        model.opts.indent = match lang::detect_indent(&text) {
            Some(i) if i.use_tabs => Indent { use_tabs: true, width: tab },
            Some(i) => i,
            None => Indent { use_tabs: false, width: tab },
        };
        let mut code = CodeView::new(Id::new(("editor_text", n)), language.as_deref(), theme::palette().dark);
        code.focus();
        Self {
            n,
            host: doc.profile.id,
            host_label: doc.profile.display_name().to_string(),
            remote_path: doc.remote_path,
            file_name,
            language,
            doc: model,
            saved: text,
            saved_crlf: crlf,
            crlf,
            bom,
            read_only,
            text_dirty: false,
            dirty_revision: 0,
            sftp: doc.sftp,
            pipeline_kb: doc.pipeline_kb,
            status: SaveStatus::Idle,
            slot: SaveSlot::default(),
            word_wrap: prefs.word_wrap,
            code,
            find: FindWidget::new(n),
            goto: None,
            queued: Vec::new(),
            selected_chars: ((u64::MAX, u64::MAX), 0),
            confirm_close: false,
            close_after_save: false,
            rt,
            ctx,
        }
    }

    /// True if this tab edits `remote_path` on host `profile_id`.
    pub fn edits(&self, profile_id: Uuid, remote_path: &str) -> bool {
        self.host == profile_id && self.remote_path == remote_path
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn remote_path(&self) -> &str {
        &self.remote_path
    }

    pub fn is_dirty(&self) -> bool {
        self.text_dirty || self.crlf != self.saved_crlf
    }

    /// The document (for tests and the command palette).
    pub fn doc(&self) -> &Doc {
        &self.doc
    }

    /// Colour of the tab's status dot.
    pub fn status_color(&self) -> Color32 {
        match self.status {
            SaveStatus::Failed(_) => theme::danger(),
            _ if self.is_dirty() => theme::warn(),
            SaveStatus::Saving => theme::blue(),
            _ => theme::accent(),
        }
    }

    /// Called when the tab's close button is pressed: closes at once unless there are
    /// unsaved changes, in which case a confirmation is shown.
    pub fn request_close(&mut self) -> bool {
        if self.is_dirty() {
            self.confirm_close = true;
            return false;
        }
        true
    }

    /// Runs an editor shortcut action chosen in the command palette.
    pub fn run_action(&mut self, action: Action) {
        if let Some(row) = keybindings::editor::row_of(action) {
            self.queued.push(row.cmd);
            self.code.focus();
        }
    }

    fn save(&mut self) {
        let Some(sftp) = self.sftp.clone() else { return };
        if self.read_only.is_some() || self.status == SaveStatus::Saving {
            return;
        }
        self.doc.seal_undo();
        let snapshot = self.doc.text().to_string();
        let crlf = self.crlf;
        let bytes = remote_edit::encode(&snapshot, crlf, self.bom);
        self.status = SaveStatus::Saving;
        let (path, kb, slot, ctx) = (self.remote_path.clone(), self.pipeline_kb, self.slot.clone(), self.ctx.clone());
        self.rt.spawn(async move {
            let result = remote_edit::upload_atomic(&sftp, &path, &bytes, kb).await.map_err(|e| format!("{e:#}"));
            if let Ok(mut s) = slot.lock() {
                *s = Some((result, snapshot, crlf));
            }
            ctx.request_repaint();
        });
    }

    /// Applies a finished upload. Returns true when a pending close may now happen.
    fn poll_save(&mut self, now: f64) -> bool {
        let Some((result, snapshot, crlf)) = self.slot.lock().ok().and_then(|mut s| s.take()) else { return false };
        match result {
            Ok(()) => {
                self.saved = snapshot;
                self.saved_crlf = crlf;
                self.text_dirty = self.doc.text() != self.saved;
                self.status = SaveStatus::Saved(now);
                std::mem::take(&mut self.close_after_save) && !self.is_dirty()
            }
            Err(e) => {
                self.status = SaveStatus::Failed(e);
                self.close_after_save = false;
                false
            }
        }
    }

    /// Re-checks the unsaved state after the text changed.
    fn sync_dirty(&mut self) {
        if self.dirty_revision != self.doc.revision() {
            self.dirty_revision = self.doc.revision();
            self.text_dirty = self.doc.text() != self.saved;
        }
        if matches!(self.status, SaveStatus::Saved(_) | SaveStatus::Failed(_)) && self.text_dirty {
            self.status = SaveStatus::Idle;
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> EditorOutcome {
        let now = ui.input(|i| i.time);
        let ctx = ui.ctx().clone();
        let mut outcome = EditorOutcome { close: self.poll_save(now) };
        let full = ui.available_rect_before_wrap();
        let top = Rect::from_min_size(full.min, Vec2::new(full.width(), TOP_H));
        let status = Rect::from_min_max(egui::pos2(full.left(), full.bottom() - STATUS_H), full.max);
        let body = Rect::from_min_max(egui::pos2(full.left(), top.bottom()), egui::pos2(full.right(), status.top()));

        self.top_bar(ui, top);
        // Shortcuts that also work from the find / replace and go-to-line fields.
        let mut cmds = std::mem::take(&mut self.queued);
        if !self.confirm_close && (self.find.has_focus(&ctx) || self.goto.as_ref().is_some_and(|g| g.has_focus(&ctx))) {
            cmds.extend(code_editor::widget_keys(ui, self.code.chord_mut()));
        }
        for cmd in cmds {
            self.run_cmd(cmd, now);
        }
        self.doc.occurrence_case = self.find.case;
        self.find.refresh(&mut self.doc, Some(now), &ctx);
        let out = self.code(ui, body);
        for cmd in out.cmds {
            self.run_cmd(cmd, now);
        }
        if out.escape {
            // Esc closes the go-to box, then the find widget, then extra cursors.
            if self.goto.take().is_some() {
            } else if self.find.open {
                self.find.close(&mut self.doc);
            } else {
                self.doc.collapse();
            }
        }
        if self.find.open {
            let o = self.find.ui(ui, body, &mut self.doc, now);
            if o.reveal {
                self.code.reveal_center();
            }
            if o.focus_text {
                self.code.focus();
            }
        }
        if let Some(goto) = &mut self.goto
            && let Some(jumped) = goto.ui(ui, body, &mut self.doc)
        {
            self.goto = None;
            self.code.focus();
            if jumped {
                self.code.reveal_center();
            }
        }
        self.sync_dirty();
        self.status_bar(ui, status, now);
        self.flash(ui, body, now);
        outcome.close |= self.close_dialog(ui.ctx());
        ui.allocate_rect(full, Sense::hover());
        outcome
    }

    /// Runs a command the code area leaves to the tab (and any palette command).
    fn run_cmd(&mut self, cmd: Cmd, now: f64) {
        let ctx = self.ctx.clone();
        let read_only = self.read_only.is_some();
        if read_only && cmd.edits() {
            return;
        }
        match cmd {
            Cmd::Save => self.save(),
            Cmd::Find | Cmd::Replace => {
                self.goto = None;
                self.find.show(&self.doc, cmd == Cmd::Replace);
            }
            Cmd::FindNext | Cmd::FindPrevious => {
                if self.find.step(&mut self.doc, cmd == Cmd::FindNext, &ctx) {
                    self.code.reveal_center();
                }
            }
            Cmd::ToggleMatchCase | Cmd::ToggleWholeWord | Cmd::ToggleRegex | Cmd::TogglePreserveCase | Cmd::ToggleFindInSelection => {
                self.find.toggle(cmd, &mut self.doc);
            }
            Cmd::ReplaceOne => {
                if self.find.open && self.find.replace_one(&mut self.doc, &ctx) {
                    self.code.reveal_center();
                }
            }
            Cmd::ReplaceAll => {
                if self.find.open {
                    self.find.replace_all(&mut self.doc, now, &ctx);
                }
            }
            Cmd::GotoLine => {
                self.goto = Some(GotoLine::new(self.n));
            }
            Cmd::ToggleWordWrap => self.word_wrap = !self.word_wrap,
            Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomReset => {
                let _ = settings::update(|s| {
                    let size = match cmd {
                        Cmd::ZoomIn => s.editor.font_size + 1.0,
                        Cmd::ZoomOut => s.editor.font_size - 1.0,
                        _ => EditorSettings::default().font_size,
                    };
                    s.editor.font_size = size.clamp(EditorSettings::FONT_MIN, EditorSettings::FONT_MAX);
                });
            }
            Cmd::SelectAllOccurrences => {
                // While finding, the matches of the query; otherwise of the selection.
                if self.find.open && !self.find.query.is_empty() {
                    if self.find.select_all(&mut self.doc, &ctx) {
                        self.code.focus();
                    }
                } else {
                    self.doc.select_all_occurrences(false);
                }
            }
            other => {
                self.doc.run(other);
            }
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, rect: Rect) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        child.spacing_mut().item_spacing.x = 4.0;
        child.label(RichText::new(&self.host_label).size(11.5).color(theme::text_faint()));
        let parts: Vec<&str> = self.remote_path.split('/').filter(|s| !s.is_empty()).collect();
        for (i, part) in parts.iter().enumerate() {
            child.label(RichText::new("›").size(11.5).color(theme::text_faint()));
            let color = if i + 1 == parts.len() { theme::text() } else { theme::text_dim() };
            child.label(RichText::new(*part).size(11.5).color(color));
        }
        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.read_only.is_none() && self.sftp.is_some() && icon_button(ui, "💾", &keybindings::hint("Save to server", Action::EditorSave)) {
                self.save();
            }
            if icon_button(ui, "🔍", &keybindings::hint("Find", Action::EditorFind)) {
                self.find.show(&self.doc, false);
            }
            let wrap_tip = keybindings::hint(if self.word_wrap { "Word wrap: on" } else { "Word wrap: off" }, Action::EditorWordWrap);
            let wrap = ui.add(
                egui::Button::new(RichText::new("↩").color(if self.word_wrap { theme::accent() } else { theme::text_dim() }))
                    .frame(false)
                    .min_size(Vec2::splat(24.0)),
            );
            if wrap.on_hover_text(wrap_tip).clicked() {
                self.word_wrap = !self.word_wrap;
            }
        });
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, theme::border()));
    }

    fn code(&mut self, ui: &mut Ui, rect: Rect) -> code_editor::CodeOutput {
        let prefs = settings::get().editor;
        let look = Look {
            font: FontId::monospace(prefs.font_size.clamp(8.0, 40.0)),
            dark: theme::palette().dark,
            wrap: self.word_wrap,
            line_numbers: prefs.line_numbers,
        };
        self.doc.opts.tab_width = prefs.tab_size.clamp(1, 16);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("editor_body", self.n)));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        child.painter().rect_filled(rect, CornerRadius::ZERO, theme::surface());
        let marks = self.find.marks();
        self.code.show(&mut child, &mut self.doc, &look, &marks, self.read_only.is_some(), !self.confirm_close)
    }

    fn status_bar(&mut self, ui: &mut Ui, rect: Rect, now: f64) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::ZERO, theme::bg());
        p.hline(rect.x_range(), rect.top() + 0.5, egui::Stroke::new(1.0, theme::border()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(Vec2::new(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        child.spacing_mut().item_spacing.x = 14.0;
        self.save_indicator(&mut child, now);
        if let Some(chord) = self.code.chord_label() {
            child.label(RichText::new(format!("({chord}) was pressed. Waiting for the second key…")).size(11.0).color(theme::text_dim()));
        }
        let small = |t: String| RichText::new(t).size(11.0).color(theme::text_dim());
        let (line, col) = self.doc.line_col();
        let selection = self.selection_label();
        child.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(small(self.language.clone().unwrap_or_else(|| "Plain Text".into()))).on_hover_text("Language (from the file name)");
            ui.label(small(if self.bom { "UTF-8 with BOM" } else { "UTF-8" }.into())).on_hover_text("Encoding");
            let eol = status_button(ui, if self.crlf { "CRLF" } else { "LF" }, "Line ending the file is saved with");
            egui::Popup::menu(&eol).show(|ui| {
                for (label, crlf) in [("LF  (Unix)", false), ("CRLF  (Windows)", true)] {
                    if ui.selectable_label(self.crlf == crlf, label).clicked() {
                        self.crlf = crlf;
                    }
                }
            });
            let indent = status_button(ui, &self.doc.opts.indent.label(), "Indentation (detected from the file)");
            egui::Popup::menu(&indent).show(|ui| self.indent_menu(ui));
            if let Some(sel) = selection {
                ui.label(small(sel));
            }
            if status_button(ui, &format!("Ln {line}, Col {col}"), &keybindings::hint("Go to line / column", Action::EditorGotoLine)).clicked() {
                self.goto = Some(GotoLine::new(self.n));
            }
        });
    }

    fn indent_menu(&mut self, ui: &mut Ui) {
        let current = self.doc.opts.indent;
        let tab = self.doc.opts.tab_width;
        for width in [2, 4, 8] {
            if ui.selectable_label(!current.use_tabs && current.width == width, format!("Indent using {width} spaces")).clicked() {
                self.doc.opts.indent = Indent { use_tabs: false, width };
            }
        }
        if ui.selectable_label(current.use_tabs, "Indent using tabs").clicked() {
            self.doc.opts.indent = Indent { use_tabs: true, width: tab };
        }
        ui.separator();
        if ui.button("Detect from the file").clicked()
            && let Some(found) = lang::detect_indent(self.doc.text())
        {
            self.doc.opts.indent = if found.use_tabs { Indent { use_tabs: true, width: tab } } else { found };
        }
    }

    /// "3 selections" / "(12 selected)", or nothing for a single bare cursor.
    fn selection_label(&mut self) -> Option<String> {
        let sels = self.doc.sels();
        if sels.len() == 1 && sels[0].is_empty() {
            return None;
        }
        let key = (self.doc.sel_revision(), self.doc.revision());
        if self.selected_chars.0 != key {
            self.selected_chars = (key, sels.iter().map(|s| self.doc.selected_text(s).chars().count()).sum());
        }
        let chars = self.selected_chars.1;
        Some(match sels.len() {
            1 => format!("({chars} selected)"),
            n if chars == 0 => format!("{n} selections"),
            n => format!("{n} selections ({chars} characters)"),
        })
    }

    fn save_indicator(&self, ui: &mut Ui, now: f64) {
        let (label, color, pulse, tip) = match &self.status {
            _ if self.read_only.is_some() => ("Read-only", theme::text_faint(), false, self.read_only.as_ref().map(ToString::to_string)),
            SaveStatus::Saving => ("Saving…", theme::blue(), true, None),
            SaveStatus::Failed(e) => ("Save failed", theme::danger(), false, Some(e.clone())),
            _ if self.is_dirty() => ("Unsaved", theme::warn(), false, Some(keybindings::hint("Save uploads the file to the server", Action::EditorSave))),
            _ => ("Saved", theme::accent(), false, None),
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(10.0, 10.0), Sense::hover());
        let alpha = if pulse {
            ui.ctx().request_repaint();
            0.45 + 0.55 * ((now * 5.0).sin() * 0.5 + 0.5) as f32
        } else {
            1.0
        };
        let r = if pulse { 3.0 + alpha } else { 3.5 };
        ui.painter().circle_filled(rect.center(), r, color.gamma_multiply(alpha));
        let label = ui.label(RichText::new(label).size(11.0).color(color));
        if let Some(t) = tip {
            resp.union(label).on_hover_text(t);
        }
    }

    /// Brief pill in the top-right corner after a save finishes.
    fn flash(&self, ui: &Ui, body: Rect, now: f64) {
        let (text, color, at) = match &self.status {
            SaveStatus::Saved(at) => (format!("✔  Saved to {}", self.host_label), theme::accent(), *at),
            _ => return,
        };
        let age = now - at;
        if age > FLASH_SECS {
            return;
        }
        ui.ctx().request_repaint();
        let alpha = (age / 0.18).min(1.0).min((FLASH_SECS - age) / 0.4) as f32;
        let p = ui.painter_at(body);
        let galley = p.layout_no_wrap(text, FontId::proportional(12.0), theme::text());
        let size = galley.size() + Vec2::new(24.0, 12.0);
        let below_find = if !self.find.open {
            0.0
        } else if self.find.replace_open {
            72.0
        } else {
            42.0
        };
        let y = body.top() + 8.0 + below_find - (1.0 - alpha) * 6.0;
        let rect = Rect::from_min_size(egui::pos2(body.right() - size.x - 18.0, y), size);
        p.rect_filled(rect, CornerRadius::same(12), theme::surface_3().gamma_multiply(alpha));
        p.rect_stroke(rect, CornerRadius::same(12), egui::Stroke::new(1.0, color.gamma_multiply(0.6 * alpha)), egui::StrokeKind::Inside);
        p.galley_with_override_text_color(rect.min + Vec2::new(12.0, 6.0), galley, theme::text().gamma_multiply(alpha));
    }

    /// "Save changes?" confirmation. Returns true when the tab should close now.
    fn close_dialog(&mut self, ctx: &egui::Context) -> bool {
        if !self.confirm_close {
            return false;
        }
        let mut close = false;
        let modal = egui::Modal::new(Id::new(("editor_close", self.n))).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(format!("Save changes to {}?", self.file_name));
            ui.label(RichText::new("Your changes will be lost if you don't save them.").color(theme::text_dim()));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let save = egui::Button::new(RichText::new("Save").color(Color32::WHITE)).fill(theme::accent().gamma_multiply(0.75));
                if ui.add(save).clicked() {
                    self.close_after_save = true;
                    self.confirm_close = false;
                    self.save();
                }
                if ui.button("Don't save").clicked() {
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    self.confirm_close = false;
                }
            });
        });
        if modal.should_close() {
            self.confirm_close = false;
        }
        if close {
            self.confirm_close = false;
        }
        close
    }
}

/// A status-bar entry that can be clicked.
fn status_button(ui: &mut Ui, text: &str, tip: &str) -> egui::Response {
    let resp = ui.add(egui::Label::new(RichText::new(text).size(11.0).color(theme::text_dim())).sense(Sense::click()).selectable(false));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(tip)
}
