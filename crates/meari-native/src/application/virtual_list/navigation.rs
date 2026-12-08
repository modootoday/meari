//! Keyboard navigation and scroll-into-view policy for `VirtualList`.
use super::VirtualList;
use meari::domain::interaction_events::KeyEventData;

/// Normalized navigation command for a virtualized list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VirtualListKey {
    ArrowUp,
    ArrowDown,
    PageUp,
    PageDown,
    Home,
    End,
}

impl VirtualListKey {
    /// Parses a DOM/keyboard key name (`"ArrowUp"`, `"ArrowDown"`, `"PageUp"`, `"PageDown"`, `"Home"`, `"End"`).
    pub fn from_key_name(key: &str) -> Option<Self> {
        match key {
            "ArrowUp" => Some(Self::ArrowUp),
            "ArrowDown" => Some(Self::ArrowDown),
            "PageUp" => Some(Self::PageUp),
            "PageDown" => Some(Self::PageDown),
            "Home" => Some(Self::Home),
            "End" => Some(Self::End),
            _ => None,
        }
    }
}

impl VirtualList {
    /// Handles a normalized keyboard event payload, moving `active_index` and scrolling into view.
    /// Returns `true` when the key was handled by virtual-list navigation.
    pub fn handle_key_event(&mut self, event: &KeyEventData) -> bool {
        if event.modifiers.ctrl || event.modifiers.alt || event.modifiers.meta {
            return false;
        }
        let Some(command) = VirtualListKey::from_key_name(&event.key) else {
            return false;
        };
        self.navigate(command)
    }

    /// Executes a keyboard navigation command, updating `active_index` and keeping it visible.
    /// Returns `true` when the list is non-empty and navigation ran.
    pub fn navigate(&mut self, command: VirtualListKey) -> bool {
        let count = self.item_count();
        if count == 0 {
            return false;
        }
        let current = self.active_index().unwrap_or(0).min(count - 1);
        let next = match command {
            VirtualListKey::ArrowUp => {
                if self.active_index().is_none() {
                    0
                } else {
                    current.saturating_sub(1)
                }
            }
            VirtualListKey::ArrowDown => {
                if self.active_index().is_none() {
                    0
                } else {
                    (current + 1).min(count - 1)
                }
            }
            VirtualListKey::Home => 0,
            VirtualListKey::End => count - 1,
            VirtualListKey::PageDown => {
                let page_px = u64::from(self.viewport_height_px());
                let row_top = self.row_offset_px(current);
                let target_y = row_top.saturating_add(page_px);
                let total = self.total_height_px();
                let candidate = if target_y >= total {
                    count - 1
                } else {
                    self.index_at_offset(target_y)
                };
                if candidate == current && current + 1 < count {
                    current + 1
                } else {
                    candidate
                }
            }
            VirtualListKey::PageUp => {
                let page_px = u64::from(self.viewport_height_px());
                let row_top = self.row_offset_px(current);
                let target_y = row_top.saturating_sub(page_px);
                let candidate = self.index_at_offset(target_y);
                if candidate == current && current > 0 {
                    current - 1
                } else {
                    candidate
                }
            }
        };
        self.set_active_index(Some(next));
        self.ensure_index_visible(next);
        true
    }

    /// Scrolls minimally so that row `index` is fully visible inside the viewport.
    pub fn ensure_index_visible(&mut self, index: usize) -> bool {
        let count = self.item_count();
        if index >= count {
            return false;
        }
        let row_top = self.row_offset_px(index);
        let row_height = u64::from(self.row_height_px(index).unwrap_or(1));
        let row_bottom = row_top.saturating_add(row_height);
        let viewport_h = u64::from(self.viewport_height_px());
        let current_scroll = self.scroll_offset_px();
        let viewport_bottom = current_scroll.saturating_add(viewport_h);

        let next_scroll = if row_top < current_scroll {
            row_top
        } else if row_bottom > viewport_bottom {
            if row_height >= viewport_h {
                row_top
            } else {
                row_bottom - viewport_h
            }
        } else {
            return false;
        };

        let before = self.scroll_offset_px();
        self.scroll_to(next_scroll);
        self.scroll_offset_px() != before
    }
}
