//! Native drag-and-drop file event forwarding into [`FileDropEvent`].
use super::super::{Application, access};
use meari::domain::interaction_events::FileDropEvent;
use meari_platform::FileDropSupport;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use winit::{
    data_transfer::{DataTransferId, TypeHint},
    event::WindowEvent,
    event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction},
    window::WindowId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DropPhase {
    Hovered,
    Dropped,
}

#[derive(Default)]
pub(in super::super) struct FileDropState {
    active_transfers: HashSet<DataTransferId>,
    hovered_paths: HashMap<DataTransferId, Vec<String>>,
    pending_fetches: HashMap<(DataTransferId, AsyncRequestSerial), DropPhase>,
}

impl FileDropState {
    pub(super) fn note_active(&mut self, id: DataTransferId) {
        self.active_transfers.insert(id);
    }

    pub(super) fn is_active(&self, id: DataTransferId) -> bool {
        self.active_transfers.contains(&id)
    }

    pub(super) fn track_fetch(
        &mut self,
        id: DataTransferId,
        serial: AsyncRequestSerial,
        phase: DropPhase,
    ) {
        self.active_transfers.insert(id);
        self.pending_fetches.insert((id, serial), phase);
    }

    pub(super) fn take_hovered_paths(&mut self, id: DataTransferId) -> Option<Vec<String>> {
        self.hovered_paths.remove(&id)
    }

    pub(super) fn cancel(&mut self, id: DataTransferId) -> bool {
        let was_active = self.active_transfers.remove(&id);
        self.hovered_paths.remove(&id);
        self.pending_fetches.retain(|(tid, _), _| *tid != id);
        was_active
    }
}

/// Normalizes dropped file paths through the platform [`FileDropSupport`] port.
pub fn normalize_dropped_paths(paths: &[PathBuf], support: &dyn FileDropSupport) -> Vec<String> {
    if !support.supports_file_drop() {
        return Vec::new();
    }
    paths
        .iter()
        .filter_map(|path| support.normalize_dropped_path(path).ok())
        .map(|path| path.to_string_lossy().into_owned())
        .filter(|path| !path.is_empty())
        .collect()
}

pub(super) fn resolve_received_paths(
    state: &mut FileDropState,
    id: DataTransferId,
    serial: AsyncRequestSerial,
    paths: &[PathBuf],
    support: &dyn FileDropSupport,
) -> Option<FileDropEvent> {
    let phase = state.pending_fetches.remove(&(id, serial))?;
    let normalized = normalize_dropped_paths(paths, support);
    match phase {
        DropPhase::Hovered => {
            state.hovered_paths.insert(id, normalized.clone());
            Some(FileDropEvent::Hovered { paths: normalized })
        }
        DropPhase::Dropped => {
            state.active_transfers.remove(&id);
            state.hovered_paths.remove(&id);
            Some(FileDropEvent::Dropped { paths: normalized })
        }
    }
}

impl Application {
    /// Forwards `winit` drag-and-drop file events (`DragEntered`, `DragPosition`, `DragDropped`,
    /// `DragLeft`, `DataTransferReceived`) into domain [`FileDropEvent`]s on the active document.
    pub(in super::super) fn handle_file_drop_window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: &WindowEvent,
    ) -> bool {
        let support = meari_platform::file_drop();
        match event {
            WindowEvent::DragEntered { id, .. } => {
                if !support.supports_file_drop() {
                    return true;
                }
                let has_uris = event_loop
                    .data_transfer(*id)
                    .is_ok_and(|transfer| transfer.has_type(&TypeHint::UriList));
                if !has_uris {
                    return true;
                }
                let _ = event_loop.set_valid_dnd_actions(*id, &[DndAction::Copy]);
                let state = self.input_states.entry(window_id).or_default();
                state.file_drop.note_active(*id);
                if let Ok(serial) = event_loop.fetch_data_transfer(*id, &TypeHint::UriList) {
                    state.file_drop.track_fetch(*id, serial, DropPhase::Hovered);
                } else {
                    self.dispatch_file_drop(
                        window_id,
                        FileDropEvent::Hovered { paths: Vec::new() },
                    );
                }
                true
            }
            WindowEvent::DragPosition { id, .. } => {
                if self
                    .input_states
                    .get(&window_id)
                    .is_some_and(|state| state.file_drop.is_active(*id))
                {
                    let _ = event_loop.set_valid_dnd_actions(*id, &[DndAction::Copy]);
                }
                true
            }
            WindowEvent::DragDropped { id, .. } => {
                let cached = self
                    .input_states
                    .get_mut(&window_id)
                    .and_then(|state| state.file_drop.take_hovered_paths(*id));
                if let Some(paths) = cached {
                    if let Some(state) = self.input_states.get_mut(&window_id) {
                        state.file_drop.cancel(*id);
                    }
                    self.dispatch_file_drop(window_id, FileDropEvent::Dropped { paths });
                    return true;
                }
                if let Ok(serial) = event_loop.fetch_data_transfer(*id, &TypeHint::UriList) {
                    let state = self.input_states.entry(window_id).or_default();
                    state.file_drop.track_fetch(*id, serial, DropPhase::Dropped);
                } else if let Some(state) = self.input_states.get_mut(&window_id) {
                    state.file_drop.cancel(*id);
                }
                true
            }
            WindowEvent::DragLeft { id } => {
                let was_active = self
                    .input_states
                    .get_mut(&window_id)
                    .is_some_and(|state| state.file_drop.cancel(*id));
                if was_active {
                    self.dispatch_file_drop(window_id, FileDropEvent::Cancelled);
                }
                true
            }
            WindowEvent::DataTransferReceived { id, serial, value } => {
                let Ok(paths) = value.try_as_file_paths() else {
                    return true;
                };
                let forwarded = self.input_states.get_mut(&window_id).and_then(|state| {
                    resolve_received_paths(&mut state.file_drop, *id, *serial, &paths, &support)
                });
                if let Some(drop_event) = forwarded {
                    self.dispatch_file_drop(window_id, drop_event);
                }
                true
            }
            _ => false,
        }
    }

    fn dispatch_file_drop(&mut self, window_id: WindowId, drop_event: FileDropEvent) {
        let Some(view) = self.inner.windows.get_mut(&window_id) else {
            return;
        };
        let _ = access::with_mut(view.doc.as_mut(), |document| {
            document.handle_file_drop_event(drop_event);
        });
        view.window.request_redraw();
    }
}
