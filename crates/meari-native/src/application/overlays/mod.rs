//! Top-layer overlay stacking manager for Portals, Popovers, ContextMenus, and Modals.
mod geometry;
#[cfg(test)]
mod tests;

pub use geometry::{AnchorRect, OverlayBounds, clamp_bounds};
pub use meari::domain::overlays::{
    DismissPolicy, FocusTrapPolicy, OverlayKind, OverlayLayer, PortalTarget, ViewportClampPolicy,
};
use meari::domain::viewport::Viewport;
use std::collections::BTreeMap;

/// Live entry held in [`OverlayStack`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayEntry {
    pub layer: OverlayLayer,
    pub requested_bounds: OverlayBounds,
    pub resolved_bounds: OverlayBounds,
    pub anchor: Option<AnchorRect>,
    pub focusable_ids: Vec<String>,
    pub focused_id: Option<String>,
    pub restore_focus_id: Option<String>,
    pub insertion_order: u64,
}

/// Configuration for opening a floating overlay layer in [`OverlayManager`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayOpenRequest {
    pub layer: OverlayLayer,
    pub bounds: OverlayBounds,
    pub anchor: Option<AnchorRect>,
    pub focusable_ids: Vec<String>,
    pub initial_focus_id: Option<String>,
}

/// Reason an overlay layer was removed from the stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayDismissReason {
    Escape,
    OutsidePointer,
    Programmatic,
}

/// Record emitted whenever an overlay layer is dismissed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayDismissed {
    pub id: String,
    pub kind: OverlayKind,
    pub reason: OverlayDismissReason,
    pub restore_focus_id: Option<String>,
}

/// Outcome of routing a pointer down event through the active overlay stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayHit {
    HitOverlay { id: String, kind: OverlayKind },
    BlockedByBackdrop { modal_id: String },
    PassThrough,
}

/// Outcome of handling `Tab` / `Shift+Tab` under an active [`FocusTrapPolicy`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FocusTrapStep {
    MovedTo(String),
    Unchanged,
}

/// Ordered top-layer overlay stack sorted ascending by `(z_index, insertion_order)`.
#[derive(Clone, Debug, Default)]
pub struct OverlayStack {
    entries: Vec<OverlayEntry>,
    next_sequence: u64,
}

impl OverlayStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn top(&self) -> Option<&OverlayEntry> {
        self.entries.last()
    }

    pub fn get(&self, id: &str) -> Option<&OverlayEntry> {
        self.entries.iter().find(|entry| entry.layer.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut OverlayEntry> {
        self.entries.iter_mut().find(|entry| entry.layer.id == id)
    }

    pub fn iter_bottom_to_top(&self) -> impl DoubleEndedIterator<Item = &OverlayEntry> {
        self.entries.iter()
    }

    pub fn iter_top_to_bottom(&self) -> impl Iterator<Item = &OverlayEntry> {
        self.entries.iter().rev()
    }

    pub fn layers_for_target<'a>(
        &'a self,
        target: &'a PortalTarget,
    ) -> impl Iterator<Item = &'a OverlayEntry> {
        self.entries
            .iter()
            .filter(move |entry| &entry.layer.target == target)
    }

    /// Inserts a validated entry in `(z_index, insertion_order)` order.
    pub fn push(&mut self, mut entry: OverlayEntry) -> Result<(), String> {
        entry.layer.validate()?;
        if self.get(&entry.layer.id).is_some() {
            return Err(format!("duplicate overlay layer `{}`", entry.layer.id));
        }
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .ok_or_else(|| "overlay sequence exhausted".to_owned())?;
        entry.insertion_order = self.next_sequence;
        self.entries.push(entry);
        self.entries
            .sort_by_key(|item| (item.layer.z_index, item.insertion_order));
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Option<OverlayEntry> {
        let index = self.entries.iter().position(|entry| entry.layer.id == id)?;
        Some(self.entries.remove(index))
    }

    pub fn pop_top(&mut self) -> Option<OverlayEntry> {
        self.entries.pop()
    }
}

/// Top-layer overlay coordinator managing portal containers, viewport clamping,
/// dismissal policies, and modal focus containment/restoration.
#[derive(Clone, Debug)]
pub struct OverlayManager {
    viewport: Viewport,
    stack: OverlayStack,
    portal_containers: BTreeMap<String, OverlayBounds>,
    active_focus_id: Option<String>,
}

impl Default for OverlayManager {
    fn default() -> Self {
        Self::new(Viewport {
            width: 800,
            height: 600,
            dark: false,
        })
    }
}

impl OverlayManager {
    pub fn new(viewport: Viewport) -> Self {
        Self {
            viewport,
            stack: OverlayStack::new(),
            portal_containers: BTreeMap::new(),
            active_focus_id: None,
        }
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    pub fn stack(&self) -> &OverlayStack {
        &self.stack
    }

    pub fn active_focus_id(&self) -> Option<&str> {
        self.active_focus_id.as_deref()
    }

    pub fn set_document_focus(&mut self, focus_id: Option<String>) -> Result<(), String> {
        if let Some(target) = focus_id.as_deref()
            && !self.can_focus(target)
        {
            return Err(format!(
                "focus `{target}` is blocked by an active modal focus trap"
            ));
        }
        if let Some(top_trapped) = self.top_trapped_mut() {
            top_trapped.focused_id = focus_id.clone();
        }
        self.active_focus_id = focus_id;
        Ok(())
    }

    pub fn register_portal_target(
        &mut self,
        target: PortalTarget,
        bounds: OverlayBounds,
    ) -> Result<(), String> {
        target.validate()?;
        if let PortalTarget::Named(name) = target {
            self.portal_containers.insert(name, bounds);
            self.reclamp_all();
        }
        Ok(())
    }

    pub fn container_bounds(&self, target: &PortalTarget) -> OverlayBounds {
        match target {
            PortalTarget::RootTopLayer => OverlayBounds::from_viewport(&self.viewport),
            PortalTarget::Named(name) => self
                .portal_containers
                .get(name)
                .copied()
                .unwrap_or_else(|| OverlayBounds::from_viewport(&self.viewport)),
        }
    }

    pub fn set_viewport(&mut self, viewport: Viewport) -> Result<(), String> {
        viewport.validate()?;
        self.viewport = viewport;
        self.reclamp_all();
        Ok(())
    }

    fn reclamp_all(&mut self) {
        for index in 0..self.stack.entries.len() {
            let target = self.stack.entries[index].layer.target.clone();
            let container = self.container_bounds(&target);
            let entry = &mut self.stack.entries[index];
            entry.resolved_bounds = clamp_bounds(
                entry.requested_bounds,
                entry.anchor,
                container,
                entry.layer.clamp,
            );
        }
    }

    /// Opens an overlay layer, clamping it into its portal/viewport container and
    /// applying any `FocusTrapPolicy`.
    pub fn open(&mut self, request: OverlayOpenRequest) -> Result<OverlayEntry, String> {
        request.layer.validate()?;
        if request.layer.kind == OverlayKind::Modal && request.layer.modal_backdrop {
            // Modal defaults are honored as provided, while allowing explicit descriptors.
        }
        let container = self.container_bounds(&request.layer.target);
        let resolved_bounds = clamp_bounds(
            request.bounds,
            request.anchor,
            container,
            request.layer.clamp,
        );

        let trap_active = !matches!(request.layer.focus_trap, FocusTrapPolicy::None);
        let restore_focus_id =
            if matches!(request.layer.focus_trap, FocusTrapPolicy::TrapAndRestore) {
                self.active_focus_id.clone()
            } else {
                None
            };
        let focused_id = if trap_active {
            request
                .initial_focus_id
                .filter(|id| request.focusable_ids.is_empty() || request.focusable_ids.contains(id))
                .or_else(|| request.focusable_ids.first().cloned())
        } else {
            None
        };

        let entry = OverlayEntry {
            layer: request.layer,
            requested_bounds: request.bounds,
            resolved_bounds,
            anchor: request.anchor,
            focusable_ids: request.focusable_ids,
            focused_id: focused_id.clone(),
            restore_focus_id,
            insertion_order: 0,
        };
        self.stack.push(entry.clone())?;
        if trap_active && let Some(next_focus) = focused_id {
            self.active_focus_id = Some(next_focus);
        }
        Ok(self.stack.get(&entry.layer.id).cloned().unwrap_or(entry))
    }

    /// Dismisses a specific overlay layer by `id`, restoring focus when `TrapAndRestore` is set.
    pub fn dismiss(&mut self, id: &str, reason: OverlayDismissReason) -> Option<OverlayDismissed> {
        let removed = self.stack.remove(id)?;
        let restore_focus_id =
            if matches!(removed.layer.focus_trap, FocusTrapPolicy::TrapAndRestore) {
                removed.restore_focus_id.clone()
            } else {
                None
            };
        if let Some(restored) = &restore_focus_id {
            self.active_focus_id = Some(restored.clone());
        } else if let Some(top_trapped) = self.top_trapped()
            && let Some(focused) = top_trapped.focused_id.clone()
        {
            self.active_focus_id = Some(focused);
        }
        Some(OverlayDismissed {
            id: removed.layer.id,
            kind: removed.layer.kind,
            reason,
            restore_focus_id,
        })
    }

    /// Handles an `Escape` key press against the topmost overlay's [`DismissPolicy`].
    pub fn handle_escape(&mut self) -> Option<OverlayDismissed> {
        let top = self.stack.top()?;
        if !top.layer.dismiss.escape {
            return None;
        }
        let id = top.layer.id.clone();
        self.dismiss(&id, OverlayDismissReason::Escape)
    }

    /// Routes a pointer-down at `(x, y)` from top-to-bottom across the overlay stack,
    /// dismissing any outer `outside_pointer` layers and blocking clicks on modal backdrops.
    pub fn handle_pointer_down(&mut self, x: i32, y: i32) -> (OverlayHit, Vec<OverlayDismissed>) {
        let mut to_dismiss = Vec::new();
        let mut outcome = OverlayHit::PassThrough;

        for entry in self.stack.iter_top_to_bottom() {
            if entry.resolved_bounds.contains_point(x, y) {
                outcome = OverlayHit::HitOverlay {
                    id: entry.layer.id.clone(),
                    kind: entry.layer.kind,
                };
                break;
            }
            if entry.layer.dismiss.outside_pointer {
                to_dismiss.push(entry.layer.id.clone());
            }
            if entry.layer.modal_backdrop {
                outcome = OverlayHit::BlockedByBackdrop {
                    modal_id: entry.layer.id.clone(),
                };
                break;
            }
        }

        let mut dismissed = Vec::with_capacity(to_dismiss.len());
        for id in to_dismiss {
            if let Some(record) = self.dismiss(&id, OverlayDismissReason::OutsidePointer) {
                dismissed.push(record);
            }
        }
        (outcome, dismissed)
    }

    /// Returns whether `node_id` is permitted to receive focus given active modal focus traps.
    pub fn can_focus(&self, node_id: &str) -> bool {
        let Some(top_trapped) = self.top_trapped() else {
            return true;
        };
        if top_trapped.layer.id == node_id {
            return true;
        }
        top_trapped.focusable_ids.iter().any(|id| id == node_id)
    }

    /// Cycles focus inside the topmost trapped overlay on `Tab` / `Shift+Tab`.
    pub fn handle_tab(&mut self, shift: bool) -> FocusTrapStep {
        let Some(top_id) = self.top_trapped().map(|e| e.layer.id.clone()) else {
            return FocusTrapStep::Unchanged;
        };
        let next = {
            let Some(entry) = self.stack.get_mut(&top_id) else {
                return FocusTrapStep::Unchanged;
            };
            if entry.focusable_ids.is_empty() {
                entry.focused_id = Some(entry.layer.id.clone());
                entry.layer.id.clone()
            } else {
                let len = entry.focusable_ids.len();
                let current_idx = entry
                    .focused_id
                    .as_deref()
                    .and_then(|id| entry.focusable_ids.iter().position(|item| item == id));
                let next_idx = match (current_idx, shift) {
                    (None, false) => 0,
                    (None, true) => len - 1,
                    (Some(idx), false) => (idx + 1) % len,
                    (Some(idx), true) => (idx + len - 1) % len,
                };
                let target = entry.focusable_ids[next_idx].clone();
                entry.focused_id = Some(target.clone());
                target
            }
        };
        self.active_focus_id = Some(next.clone());
        FocusTrapStep::MovedTo(next)
    }

    fn top_trapped(&self) -> Option<&OverlayEntry> {
        self.stack
            .iter_top_to_bottom()
            .find(|entry| !matches!(entry.layer.focus_trap, FocusTrapPolicy::None))
    }

    fn top_trapped_mut(&mut self) -> Option<&mut OverlayEntry> {
        self.stack
            .entries
            .iter_mut()
            .rev()
            .find(|entry| !matches!(entry.layer.focus_trap, FocusTrapPolicy::None))
    }
}
