//! Dynamic mapping from domain [`CursorKind`] to `winit::cursor::CursorIcon` and native window
//! cursor application.
use super::super::{Application, access};
use meari::domain::interaction_events::CursorKind;
use winit::{
    cursor::{Cursor, CursorIcon},
    window::{Window, WindowId},
};

/// Maps a portable domain [`CursorKind`] to a `winit` [`CursorIcon`].
/// Returns `None` when the cursor should be hidden ([`CursorKind::None`]).
pub fn map_cursor_kind(kind: CursorKind) -> Option<CursorIcon> {
    match kind {
        CursorKind::Auto | CursorKind::Default => Some(CursorIcon::Default),
        CursorKind::Pointer => Some(CursorIcon::Pointer),
        CursorKind::Text => Some(CursorIcon::Text),
        CursorKind::Grab => Some(CursorIcon::Grab),
        CursorKind::Grabbing => Some(CursorIcon::Grabbing),
        CursorKind::Crosshair => Some(CursorIcon::Crosshair),
        CursorKind::Move => Some(CursorIcon::Move),
        CursorKind::NotAllowed => Some(CursorIcon::NotAllowed),
        CursorKind::Wait => Some(CursorIcon::Wait),
        CursorKind::Progress => Some(CursorIcon::Progress),
        CursorKind::Help => Some(CursorIcon::Help),
        CursorKind::EwResize => Some(CursorIcon::EwResize),
        CursorKind::NsResize => Some(CursorIcon::NsResize),
        CursorKind::NeswResize => Some(CursorIcon::NeswResize),
        CursorKind::NwseResize => Some(CursorIcon::NwseResize),
        CursorKind::ColResize => Some(CursorIcon::ColResize),
        CursorKind::RowResize => Some(CursorIcon::RowResize),
        CursorKind::ZoomIn => Some(CursorIcon::ZoomIn),
        CursorKind::ZoomOut => Some(CursorIcon::ZoomOut),
        CursorKind::None => None,
    }
}

/// Applies a domain [`CursorKind`] update directly to a native `winit` window.
pub fn apply_cursor_kind(window: &dyn Window, kind: CursorKind) {
    match map_cursor_kind(kind) {
        Some(icon) => {
            window.set_cursor_visible(true);
            window.set_cursor(Cursor::Icon(icon));
        }
        None => {
            window.set_cursor(Cursor::Icon(CursorIcon::Default));
            window.set_cursor_visible(false);
        }
    }
}

impl Application {
    /// Synchronizes any pending or active non-auto [`CursorKind`] from the document onto the
    /// native OS window.
    pub(in super::super) fn sync_cursor_for_window(&mut self, id: WindowId) {
        let Some(view) = self.inner.windows.get_mut(&id) else {
            return;
        };
        let cursor_state = access::with_mut(view.doc.as_mut(), |document| {
            let pending = document.take_cursor_update();
            let current = document.cursor();
            (pending, current)
        });
        let Ok((pending, current)) = cursor_state else {
            return;
        };
        let state = self.input_states.entry(id).or_default();
        let to_apply = if let Some(kind) = pending {
            Some(kind)
        } else if current != CursorKind::Auto && state.last_cursor != Some(current) {
            Some(current)
        } else {
            None
        };
        if let Some(kind) = to_apply {
            apply_cursor_kind(view.window.as_ref(), kind);
            state.last_cursor = Some(kind);
        }
    }
}
