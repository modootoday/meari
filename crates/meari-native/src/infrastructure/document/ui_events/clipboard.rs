//! Text-input clipboard normalization and shortcut handling.
use super::super::InteractiveDocument;
use super::keyboard::{has_action_modifier, shortcut_letter};
use blitz_dom::NodeId;
use blitz_traits::events::BlitzKeyEvent;
use keyboard_types::{Key, NamedKey};
use std::collections::BTreeSet;

pub(super) fn normalize_clipboard_paste(raw: &str, is_multiline: bool) -> String {
    if is_multiline {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.chars().filter(|&ch| ch != '\r' && ch != '\n').collect()
    }
}

impl InteractiveDocument {
    pub(super) fn read_clipboard_text(&self) -> Option<String> {
        if let Some(clipboard) = self.interaction.clipboard.as_deref() {
            return clipboard.read_text().ok();
        }
        self.renderer
            .document
            .shell_provider
            .get_clipboard_text()
            .ok()
    }

    pub(super) fn write_clipboard_text(&self, text: String) {
        if let Some(clipboard) = self.interaction.clipboard.as_deref() {
            let _ = clipboard.write_text(&text);
            return;
        }
        let _ = self
            .renderer
            .document
            .shell_provider
            .set_clipboard_text(text);
    }

    /// Handles platform text-editing shortcuts (Select All, Copy, Cut, Paste) on a focused
    /// text input. Returns `true` when the key event was consumed.
    pub(super) fn handle_text_input_shortcut(
        &mut self,
        key: &BlitzKeyEvent,
        focus_id: NodeId,
        is_multiline: bool,
        readonly: bool,
        callback_inputs: &BTreeSet<String>,
    ) -> bool {
        if key.key == Key::Named(NamedKey::Tab) || !has_action_modifier(key) {
            return false;
        }
        match shortcut_letter(key) {
            Some("a") => {
                let shift = key.modifiers.shift();
                self.renderer
                    .document
                    .with_text_input(focus_id, |mut driver| {
                        if shift {
                            driver.collapse_selection();
                        } else {
                            driver.select_all();
                        }
                    });
                self.renderer.document.shell_provider.request_redraw();
                true
            }
            Some("c") => {
                let mut copied = None;
                self.renderer.document.with_text_input(focus_id, |driver| {
                    copied = driver.editor.selected_text().map(str::to_owned);
                });
                if let Some(text) = copied {
                    self.write_clipboard_text(text);
                }
                true
            }
            Some("x") => {
                if readonly {
                    return true;
                }
                let mut cut: Option<(Option<String>, String)> = None;
                self.renderer
                    .document
                    .with_text_input(focus_id, |mut driver| {
                        let selected = driver.editor.selected_text().map(str::to_owned);
                        if selected.is_some() {
                            if driver.editor.is_composing() {
                                driver.clear_compose();
                            }
                            driver.delete_selection();
                        }
                        cut = Some((selected, driver.editor.raw_text().to_string()));
                    });
                if let Some((Some(selected), new_text)) = cut {
                    self.write_clipboard_text(selected);
                    self.record_direct_text_edit(focus_id, new_text, callback_inputs);
                }
                true
            }
            Some("v") => {
                if readonly {
                    return true;
                }
                if let Some(raw) = self.read_clipboard_text() {
                    let text = normalize_clipboard_paste(&raw, is_multiline);
                    let mut new_text = None;
                    self.renderer
                        .document
                        .with_text_input(focus_id, |mut driver| {
                            if driver.editor.is_composing() {
                                driver.clear_compose();
                            }
                            driver.insert_or_replace_selection(&text);
                            new_text = Some(driver.editor.raw_text().to_string());
                        });
                    if let Some(new_text) = new_text {
                        self.record_direct_text_edit(focus_id, new_text, callback_inputs);
                    }
                }
                true
            }
            _ => false,
        }
    }
}
