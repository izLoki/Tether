//! Keyboard and mouse of the code area: rebindable editor actions (with chords), the
//! fixed navigation keys, clipboard and IME events, clicks and drags.

use eframe::egui::{self, Event, EventFilter, Id, ImeEvent, Key, Modifiers, Response, Ui};

use super::{CodeOutput, CodeView, Geom, Look, paint};
use crate::editor::doc::BoxSel;
use crate::editor::{Doc, Sel};
use crate::keybindings::editor::{self as keys, Fixed, Hit, Scope};
use crate::keybindings::{self, Binding};

/// A mouse drag in progress.
pub(super) enum Drag {
    /// Selecting from `anchor`; `base` are the cursors that were there before (Alt+click).
    Text { anchor: usize, base: Vec<Sel> },
    /// Column selection from (line, column).
    Column { anchor: (usize, usize) },
}

/// Keeps Tab, the arrows and Esc for the editor instead of moving egui's focus, and
/// marks the id as a text field so hover shortcuts elsewhere (SFTP panes) stay quiet.
pub(super) fn hold_focus(ui: &Ui, id: Id) {
    ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
    if egui::TextEdit::load_state(ui.ctx(), id).is_none() {
        egui::text_edit::TextEditState::default().store(ui.ctx(), id);
    }
    keybindings::note_editor_focus(ui.ctx());
}

/// What a key press means to the editor.
pub(crate) enum Pressed {
    Action(&'static keys::Row),
    Fixed(Fixed, bool),
    /// Part of a chord (its first key, or a second key that completes nothing).
    Swallowed,
    None,
}

/// Resolves a key press against the editor's bindings, tracking a pending chord.
pub(crate) fn resolve(chord: &mut Option<Binding>, key: Key, m: Modifiers) -> Pressed {
    if keybindings::is_recording() {
        return Pressed::None;
    }
    match keys::action_for(key, m, chord.as_ref()) {
        Hit::Action(row) => {
            *chord = None;
            Pressed::Action(row)
        }
        Hit::ChordStart(first) => {
            *chord = Some(first);
            Pressed::Swallowed
        }
        Hit::None if chord.take().is_some() => Pressed::Swallowed,
        Hit::None => keys::fixed_key(key, m).map_or(Pressed::None, |(f, extend)| Pressed::Fixed(f, extend)),
    }
}

fn is_text_event(e: &Event) -> bool {
    matches!(e, Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Ime(_))
}

pub(super) fn keyboard(view: &mut CodeView, ui: &Ui, doc: &mut Doc, read_only: bool, out: &mut CodeOutput) {
    // The focused editor takes every key: nothing later in the frame acts on them.
    let events: Vec<Event> = ui.input_mut(|i| {
        let (mine, rest) = std::mem::take(&mut i.events).into_iter().partition(is_text_event);
        i.events = rest;
        mine
    });
    // An Option+key shortcut on macOS also types a character: drop it.
    let mut swallow_text = false;
    for event in events {
        match event {
            Event::Key { key, pressed: true, modifiers, .. } => match resolve(&mut view.chord, key, modifiers) {
                Pressed::Action(row) => {
                    swallow_text = modifiers.alt;
                    if read_only && row.cmd.edits() {
                        continue;
                    }
                    // "Select all occurrences" is the tab's while the find widget is open.
                    if row.cmd == crate::editor::Cmd::SelectAllOccurrences || !doc.run(row.cmd) {
                        out.cmds.push(row.cmd);
                    }
                }
                Pressed::Fixed(fixed, extend) => {
                    swallow_text |= modifiers.alt;
                    run_fixed(view, doc, fixed, extend, read_only, out);
                }
                Pressed::Swallowed => swallow_text = true,
                Pressed::None => {}
            },
            Event::Text(text) if !swallow_text && !read_only => doc.type_text(&text),
            Event::Copy => {
                let (text, whole_line) = doc.copy_text();
                view.line_clip = whole_line.then(|| text.clone());
                ui.ctx().copy_text(text);
            }
            Event::Cut if !read_only => {
                let (text, whole_line) = doc.cut();
                view.line_clip = whole_line.then(|| text.clone());
                ui.ctx().copy_text(text);
            }
            Event::Paste(text) if !read_only => {
                let unix = text.replace("\r\n", "\n");
                let whole_line = view.line_clip.as_deref() == Some(unix.as_str());
                doc.paste(&unix, whole_line);
            }
            Event::Ime(ImeEvent::Preedit { text, .. }) => view.preedit = text,
            Event::Ime(ImeEvent::Commit(text)) => {
                view.preedit.clear();
                if !read_only && text != "\n" && text != "\r" {
                    doc.insert_text(&text);
                }
            }
            _ => {}
        }
    }
}

fn run_fixed(view: &mut CodeView, doc: &mut Doc, fixed: Fixed, extend: bool, read_only: bool, out: &mut CodeOutput) {
    match fixed {
        Fixed::Move(m) => doc.move_by(m, extend),
        Fixed::Escape => out.escape = true,
        Fixed::ScrollUp => view.scroll_rows -= 1.0,
        Fixed::ScrollDown => view.scroll_rows += 1.0,
        _ if read_only => {}
        Fixed::DeleteLeft => doc.backspace(),
        Fixed::DeleteRight => doc.delete_forward(),
        Fixed::DeleteWordLeft => doc.delete_word_left(),
        Fixed::DeleteWordRight => doc.delete_word_right(),
        Fixed::DeleteToLineStart => doc.delete_to_line_start(),
        Fixed::DeleteToLineEnd => doc.delete_to_line_end(),
        Fixed::Enter => doc.enter(),
        Fixed::Tab => doc.tab(),
        Fixed::Outdent => doc.outdent_lines(),
    }
}

/// Editor actions that also work while the find / replace widget has focus. Returns
/// their commands and removes the key presses so the text field does not see them.
pub(crate) fn widget_keys(ui: &Ui, chord: &mut Option<Binding>) -> Vec<crate::editor::Cmd> {
    keybindings::note_editor_focus(ui.ctx());
    let mut cmds = Vec::new();
    ui.input_mut(|i| {
        let mut swallow_text = false;
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } => match keys::action_for(*key, *modifiers, chord.as_ref()) {
                Hit::Action(row) if row.scope == Scope::Widget && !keybindings::is_recording() => {
                    *chord = None;
                    swallow_text = modifiers.alt;
                    cmds.push(row.cmd);
                    false
                }
                _ => true,
            },
            Event::Text(_) => !swallow_text,
            _ => true,
        });
    });
    cmds
}

pub(super) fn pointer(view: &mut CodeView, ui: &Ui, resp: &Response, doc: &mut Doc, geom: &Geom, look: &Look) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let (pressed, down, pos, mods) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.modifiers));
    if !down {
        view.drag = None;
    }
    let Some(pos) = pos else { return };
    let at = |doc: &Doc| paint::hit(ui, doc, &view.rows, geom, &look.font, pos);
    if pressed && resp.is_pointer_button_down_on() {
        ui.memory_mut(|m| m.request_focus(view.id));
        let (hit, cell) = at(doc);
        doc.seal_undo();
        if mods.alt && mods.shift {
            let anchor = doc.box_origin().anchor;
            doc.set_box(BoxSel { anchor, head: cell });
            view.drag = Some(Drag::Column { anchor });
        } else if mods.alt {
            let mut base = doc.sels().to_vec();
            // Alt+click on an existing cursor removes it.
            if let Some(i) = base.iter().position(|s| s.is_empty() && s.head == hit).filter(|_| base.len() > 1) {
                base.remove(i);
                let last = base.len() - 1;
                doc.set_sels(base, last);
                return;
            }
            let mut sels = base.clone();
            sels.push(Sel::caret(hit));
            let last = sels.len() - 1;
            doc.set_sels(sels, last);
            view.drag = Some(Drag::Text { anchor: hit, base });
        } else if mods.shift {
            let anchor = doc.primary().anchor;
            doc.set_sels(vec![Sel::new(anchor, hit)], 0);
            view.drag = Some(Drag::Text { anchor, base: Vec::new() });
        } else {
            doc.set_caret(hit);
            view.drag = Some(Drag::Text { anchor: hit, base: Vec::new() });
        }
        return;
    }
    if resp.triple_clicked() {
        let (hit, _) = at(doc);
        let line = doc.buf.line_of(hit);
        doc.select(doc.buf.line_start(line)..doc.buf.line_full_end(line));
        view.drag = None;
    } else if resp.double_clicked() {
        let (hit, _) = at(doc);
        if let Some(word) = doc.word_at(hit) {
            doc.select(word);
        }
        view.drag = None;
    } else if down && resp.dragged() {
        let (hit, cell) = at(doc);
        match &view.drag {
            Some(Drag::Text { anchor, base }) => {
                let mut sels = base.clone();
                sels.push(Sel::new(*anchor, hit));
                let last = sels.len() - 1;
                if doc.primary() != sels[last] || doc.sels().len() != sels.len() {
                    doc.set_sels(sels, last);
                }
            }
            Some(Drag::Column { anchor }) => {
                let b = BoxSel { anchor: *anchor, head: cell };
                if doc.box_origin() != b {
                    doc.set_box(b);
                }
            }
            None => {}
        }
    }
}
