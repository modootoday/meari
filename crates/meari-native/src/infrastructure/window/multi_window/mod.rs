//! `MultiWindowPort` implementation with `WindowStamp`-isolated secondary windows
//! sharing a single [`SharedAppState`] store without modifying `meari-shell`.
mod store;
#[cfg(test)]
mod tests;

pub use store::SharedAppState;

use crate::domain::window_lifecycle::WindowStamp;
use meari::domain::Value;
use meari_platform::{
    MultiWindowEvent, MultiWindowPort, PlatformPortError, SecondaryWindowDescriptor,
    WindowOwnership,
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug)]
struct ManagedWindow {
    stamp: WindowStamp,
    descriptor: SecondaryWindowDescriptor,
    focused: bool,
}

/// Registry managing root and secondary windows with per-window [`WindowStamp`] isolation
/// over one [`SharedAppState`] store.
pub struct MultiWindowRegistry {
    windows: BTreeMap<u64, ManagedWindow>,
    next_id: u64,
    shared_state: SharedAppState,
    events: VecDeque<MultiWindowEvent>,
}

impl Default for MultiWindowRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MultiWindowRegistry {
    pub fn new() -> Self {
        Self {
            windows: BTreeMap::new(),
            next_id: 1,
            shared_state: SharedAppState::new(),
            events: VecDeque::new(),
        }
    }

    pub fn with_shared_state(shared_state: SharedAppState) -> Self {
        Self {
            windows: BTreeMap::new(),
            next_id: 1,
            shared_state,
            events: VecDeque::new(),
        }
    }

    pub fn shared_state(&self) -> &SharedAppState {
        &self.shared_state
    }

    /// Registers an existing root window host id with its minted [`WindowStamp`].
    pub fn register_root(
        &mut self,
        root_id: u64,
        title: String,
        width: u32,
        height: u32,
        stamp: WindowStamp,
    ) -> Result<(), PlatformPortError> {
        if root_id == 0 || stamp.owner() != root_id {
            return Err(PlatformPortError::Io(
                "root WindowStamp owner must match root window id".into(),
            ));
        }
        let descriptor = SecondaryWindowDescriptor {
            title,
            width: width.max(1),
            height: height.max(1),
            resizable: true,
            ownership: WindowOwnership::Root,
        };
        validate_descriptor(&descriptor)?;
        if self.windows.contains_key(&root_id) {
            return Err(PlatformPortError::Unavailable(format!(
                "window {root_id} is already registered"
            )));
        }
        if root_id >= self.next_id {
            self.next_id = root_id.saturating_add(1);
        }
        self.windows.insert(
            root_id,
            ManagedWindow {
                stamp,
                descriptor,
                focused: false,
            },
        );
        self.events
            .push_back(MultiWindowEvent::Opened { window_id: root_id });
        Ok(())
    }

    /// Registers an externally assigned `window_id` (such as a `NativeDocumentHandle::id()`)
    /// as a secondary window with its own isolated [`WindowStamp`].
    pub fn register_secondary_with_id(
        &mut self,
        window_id: u64,
        descriptor: &SecondaryWindowDescriptor,
    ) -> Result<WindowStamp, PlatformPortError> {
        validate_descriptor(descriptor)?;
        if window_id == 0 {
            return Err(PlatformPortError::Io("window_id must be positive".into()));
        }
        if self.windows.contains_key(&window_id) {
            return Err(PlatformPortError::Unavailable(format!(
                "window {window_id} is already registered"
            )));
        }
        if let WindowOwnership::OwnedBy(owner_id) = descriptor.ownership
            && !self.windows.contains_key(&owner_id)
        {
            return Err(PlatformPortError::Unavailable(format!(
                "owner window {owner_id} is not open"
            )));
        }
        if window_id >= self.next_id {
            self.next_id = window_id.saturating_add(1);
        }
        let stamp = WindowStamp {
            owner: window_id,
            epoch: 1,
            surface: 1,
        };
        self.windows.insert(
            window_id,
            ManagedWindow {
                stamp,
                descriptor: descriptor.clone(),
                focused: false,
            },
        );
        self.events
            .push_back(MultiWindowEvent::Opened { window_id });
        Ok(stamp)
    }

    pub fn stamp_for(&self, window_id: u64) -> Result<WindowStamp, PlatformPortError> {
        self.windows
            .get(&window_id)
            .map(|entry| entry.stamp)
            .ok_or_else(|| PlatformPortError::Unavailable(format!("unknown window {window_id}")))
    }

    pub fn validate_stamp(&self, stamp: WindowStamp) -> Result<(), PlatformPortError> {
        let Some(entry) = self.windows.get(&stamp.owner()) else {
            return Err(PlatformPortError::Unavailable(format!(
                "window {} is closed or unknown",
                stamp.owner()
            )));
        };
        if entry.stamp != stamp {
            return Err(PlatformPortError::Unavailable(format!(
                "stale WindowStamp for window {}",
                stamp.owner()
            )));
        }
        Ok(())
    }

    pub fn advance_surface(&mut self, window_id: u64) -> Result<WindowStamp, PlatformPortError> {
        let entry = self
            .windows
            .get_mut(&window_id)
            .ok_or_else(|| PlatformPortError::Unavailable(format!("unknown window {window_id}")))?;
        let next_surface = entry
            .stamp
            .surface
            .checked_add(1)
            .ok_or_else(|| PlatformPortError::Io("surface generation exhausted".into()))?;
        entry.stamp = WindowStamp {
            owner: entry.stamp.owner,
            epoch: entry.stamp.epoch,
            surface: next_surface,
        };
        Ok(entry.stamp)
    }

    pub fn read_state(
        &self,
        stamp: WindowStamp,
        key: &str,
    ) -> Result<Option<Value>, PlatformPortError> {
        self.validate_stamp(stamp)?;
        Ok(self.shared_state.get(key))
    }

    pub fn write_state(
        &self,
        stamp: WindowStamp,
        key: String,
        value: Value,
    ) -> Result<u64, PlatformPortError> {
        self.validate_stamp(stamp)?;
        self.shared_state
            .set(key, value)
            .map_err(PlatformPortError::Io)
    }

    pub fn descriptor(&self, window_id: u64) -> Option<&SecondaryWindowDescriptor> {
        self.windows.get(&window_id).map(|entry| &entry.descriptor)
    }

    pub fn focused_window(&self) -> Option<u64> {
        self.windows
            .iter()
            .find_map(|(&id, entry)| entry.focused.then_some(id))
    }

    pub fn poll_event(&mut self) -> Option<MultiWindowEvent> {
        self.events.pop_front()
    }

    pub(crate) fn note_focus(&mut self, window_id: u64, focused: bool) {
        if !self.windows.contains_key(&window_id) {
            return;
        }
        if focused {
            for (&id, entry) in &mut self.windows {
                entry.focused = id == window_id;
            }
            self.events
                .push_back(MultiWindowEvent::Focused { window_id });
        } else if let Some(entry) = self.windows.get_mut(&window_id) {
            entry.focused = false;
        }
    }

    pub(crate) fn close_cascade(&mut self, window_id: u64) -> Result<Vec<u64>, PlatformPortError> {
        if !self.windows.contains_key(&window_id) {
            return Err(PlatformPortError::Unavailable(format!(
                "window {window_id} is not open"
            )));
        }
        let mut closing_order = Vec::new();
        let mut queue = VecDeque::from([window_id]);
        while let Some(target) = queue.pop_front() {
            if closing_order.contains(&target) {
                continue;
            }
            let owned: Vec<u64> = self
                .windows
                .iter()
                .filter_map(|(&id, entry)| {
                    (entry.descriptor.ownership == WindowOwnership::OwnedBy(target)).then_some(id)
                })
                .collect();
            for child_id in owned {
                queue.push_back(child_id);
            }
            closing_order.push(target);
        }
        // Close owned secondary windows before their owner.
        closing_order.reverse();
        for &id in &closing_order {
            if self.windows.remove(&id).is_some() {
                self.events
                    .push_back(MultiWindowEvent::CloseRequested { window_id: id });
                self.events
                    .push_back(MultiWindowEvent::Closed { window_id: id });
            }
        }
        Ok(closing_order)
    }
}

impl MultiWindowPort for MultiWindowRegistry {
    fn create_window(
        &mut self,
        descriptor: &SecondaryWindowDescriptor,
    ) -> Result<u64, PlatformPortError> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| PlatformPortError::Io("window id space exhausted".into()))?;
        self.register_secondary_with_id(id, descriptor)?;
        Ok(id)
    }

    fn focus_window(&mut self, window_id: u64) -> Result<(), PlatformPortError> {
        if !self.windows.contains_key(&window_id) {
            return Err(PlatformPortError::Unavailable(format!(
                "cannot focus unknown window {window_id}"
            )));
        }
        self.note_focus(window_id, true);
        Ok(())
    }

    fn close_window(&mut self, window_id: u64) -> Result<(), PlatformPortError> {
        self.close_cascade(window_id)?;
        Ok(())
    }

    fn list_windows(&self) -> Result<Vec<(u64, WindowOwnership)>, PlatformPortError> {
        Ok(self
            .windows
            .iter()
            .map(|(&id, entry)| (id, entry.descriptor.ownership))
            .collect())
    }
}

fn validate_descriptor(descriptor: &SecondaryWindowDescriptor) -> Result<(), PlatformPortError> {
    if descriptor.title.trim().is_empty()
        || descriptor.title.len() > 256
        || descriptor.title.chars().any(char::is_control)
    {
        return Err(PlatformPortError::Io(
            "secondary window title must be a non-empty bounded string".into(),
        ));
    }
    if descriptor.width == 0 || descriptor.height == 0 {
        return Err(PlatformPortError::Io(
            "secondary window dimensions must be positive".into(),
        ));
    }
    Ok(())
}
