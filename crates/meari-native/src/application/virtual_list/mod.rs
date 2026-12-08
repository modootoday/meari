//! Viewport-windowed virtual list state, geometry, accessibility metadata, and scrollbar integration.
mod heights;
mod navigation;
mod scrollbar;

pub use heights::RowHeightTable;
use meari::domain::virtual_list::{VirtualListRowHeight, VirtualListSpec, VirtualWindowSlice};
pub use navigation::VirtualListKey;
pub use scrollbar::{DEFAULT_MIN_THUMB_PX, ScrollbarMetrics};

/// Accessibility and layout metadata for one materialized row in the active window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualRowMeta {
    pub index: usize,
    pub offset_top_px: u64,
    pub height_px: u32,
    pub aria_setsize: usize,
    pub aria_posinset: usize,
    pub is_active: bool,
}

/// Viewport-windowed virtual list controller supporting fixed and measured row heights.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualList {
    row_height: VirtualListRowHeight,
    heights: RowHeightTable,
    overscan: usize,
    viewport_height_px: u32,
    scroll_offset_px: u64,
    active_index: Option<usize>,
}

impl VirtualList {
    /// Creates a new `VirtualList` from a validated `VirtualListSpec`.
    pub fn new(spec: VirtualListSpec) -> Result<Self, String> {
        spec.validate()?;
        let heights = RowHeightTable::new(spec.item_count, spec.row_height)?;
        Ok(Self {
            row_height: spec.row_height,
            heights,
            overscan: spec.overscan,
            viewport_height_px: spec.viewport_height_px,
            scroll_offset_px: 0,
            active_index: None,
        })
    }

    pub fn spec(&self) -> VirtualListSpec {
        VirtualListSpec {
            item_count: self.heights.item_count(),
            row_height: self.row_height,
            overscan: self.overscan,
            viewport_height_px: self.viewport_height_px,
        }
    }

    pub fn item_count(&self) -> usize {
        self.heights.item_count()
    }

    pub fn overscan(&self) -> usize {
        self.overscan
    }

    pub fn viewport_height_px(&self) -> u32 {
        self.viewport_height_px
    }

    pub fn scroll_offset_px(&self) -> u64 {
        self.scroll_offset_px
    }

    pub fn total_height_px(&self) -> u64 {
        self.heights.total_height_px()
    }

    pub fn max_scroll_px(&self) -> u64 {
        self.total_height_px()
            .saturating_sub(u64::from(self.viewport_height_px))
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active_index
    }

    pub fn set_active_index(&mut self, index: Option<usize>) {
        let count = self.item_count();
        self.active_index = index.filter(|&i| i < count);
    }

    pub fn row_height_px(&self, index: usize) -> Result<u32, String> {
        self.heights.row_height_px(index)
    }

    pub fn row_offset_px(&self, index: usize) -> u64 {
        self.heights.offset_of(index)
    }

    pub fn index_at_offset(&self, offset_px: u64) -> usize {
        self.heights.index_at_offset(offset_px)
    }

    /// Updates `viewport_height_px`, clamping `scroll_offset_px` to the new scrollable extent.
    pub fn set_viewport_height_px(&mut self, viewport_height_px: u32) -> Result<(), String> {
        if viewport_height_px == 0 {
            return Err("virtual list viewport height must be greater than zero".into());
        }
        self.viewport_height_px = viewport_height_px;
        self.clamp_scroll();
        Ok(())
    }

    pub fn set_overscan(&mut self, overscan: usize) {
        self.overscan = overscan;
    }

    /// Resizes the logical item count, clamping active index and scroll offset.
    pub fn set_item_count(&mut self, item_count: usize) {
        self.heights.resize(item_count);
        if let Some(active) = self.active_index
            && active >= item_count
        {
            self.active_index = item_count.checked_sub(1);
        }
        self.clamp_scroll();
    }

    /// Records a measured height for row `index` in O(log N) and clamps the scroll offset.
    pub fn measure_row(&mut self, index: usize, height_px: u32) -> Result<bool, String> {
        let delta = self.heights.set_row_height_px(index, height_px)?;
        self.clamp_scroll();
        Ok(delta != 0)
    }

    /// Records a measured height for row `index`, anchoring scroll when `index` sits above viewport top.
    pub fn measure_row_anchored(&mut self, index: usize, height_px: u32) -> Result<bool, String> {
        let row_top = self.heights.offset_of(index);
        let delta = self.heights.set_row_height_px(index, height_px)?;
        if delta != 0 && row_top < self.scroll_offset_px {
            self.scroll_offset_px = self.scroll_offset_px.saturating_add_signed(delta);
        }
        self.clamp_scroll();
        Ok(delta != 0)
    }

    /// Scrolls to `offset_px` (clamped to `0..=max_scroll_px()`) and returns the active window slice.
    pub fn scroll_to(&mut self, offset_px: u64) -> VirtualWindowSlice {
        self.scroll_offset_px = offset_px.min(self.max_scroll_px());
        self.window_slice()
    }

    /// Scrolls by signed `delta_px` (clamped) and returns the active window slice.
    pub fn scroll_by(&mut self, delta_px: i64) -> VirtualWindowSlice {
        let next = self.scroll_offset_px.saturating_add_signed(delta_px);
        self.scroll_to(next)
    }

    /// Scrolls to normalized `progress` in `0.0..=1.0` and returns the active window slice.
    pub fn set_scroll_progress(&mut self, progress: f64) -> VirtualWindowSlice {
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target = (p * self.max_scroll_px() as f64).round() as u64;
        self.scroll_to(target)
    }

    /// Scrolls proportionally to an overlay scrollbar thumb drag delta in CSS pixels.
    pub fn scroll_from_thumb_delta(&mut self, thumb_delta_px: f64) -> VirtualWindowSlice {
        let target = self
            .scrollbar_metrics()
            .offset_for_thumb_delta(thumb_delta_px);
        self.scroll_to(target)
    }

    /// Returns overlay scrollbar metrics using `DEFAULT_MIN_THUMB_PX`.
    pub fn scrollbar_metrics(&self) -> ScrollbarMetrics {
        self.scrollbar_metrics_with_min_thumb(DEFAULT_MIN_THUMB_PX)
    }

    /// Returns overlay scrollbar metrics with a custom minimum thumb length.
    pub fn scrollbar_metrics_with_min_thumb(&self, min_thumb_px: f64) -> ScrollbarMetrics {
        ScrollbarMetrics::compute(
            self.total_height_px(),
            self.viewport_height_px,
            self.scroll_offset_px,
            min_thumb_px,
        )
    }

    /// Computes the currently visible + overscanned `VirtualWindowSlice`.
    pub fn window_slice(&self) -> VirtualWindowSlice {
        let count = self.item_count();
        if count == 0 {
            return VirtualWindowSlice {
                start_index: 0,
                end_index: 0,
                offset_top_px: 0,
                total_height_px: 0,
            };
        }
        let total_height_px = self.total_height_px();
        let clamped_scroll = self.scroll_offset_px.min(self.max_scroll_px());
        let vis_start = self.heights.index_at_offset(clamped_scroll);
        let vis_bottom = clamped_scroll.saturating_add(u64::from(self.viewport_height_px));
        let vis_end = if vis_bottom == 0 {
            1
        } else {
            (self.heights.index_at_offset(vis_bottom - 1) + 1).min(count)
        };
        let start_index = vis_start.saturating_sub(self.overscan);
        let end_index = vis_end.saturating_add(self.overscan).min(count);
        let offset_top_px = self.heights.offset_of(start_index);
        VirtualWindowSlice {
            start_index,
            end_index,
            offset_top_px,
            total_height_px,
        }
    }

    /// Materializes per-row layout & ARIA metadata for the active window slice.
    pub fn window_rows(&self) -> Vec<VirtualRowMeta> {
        let slice = self.window_slice();
        let count = self.item_count();
        let mut rows = Vec::with_capacity(slice.len());
        let mut offset = slice.offset_top_px;
        for index in slice.start_index..slice.end_index {
            let height_px = self.heights.row_height_px(index).unwrap_or(1);
            rows.push(VirtualRowMeta {
                index,
                offset_top_px: offset,
                height_px,
                aria_setsize: count,
                aria_posinset: index + 1,
                is_active: self.active_index == Some(index),
            });
            offset = offset.saturating_add(u64::from(height_px));
        }
        rows
    }

    fn clamp_scroll(&mut self) {
        self.scroll_offset_px = self.scroll_offset_px.min(self.max_scroll_px());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed_list(
        item_count: usize,
        row_px: u32,
        viewport_px: u32,
        overscan: usize,
    ) -> VirtualList {
        VirtualList::new(VirtualListSpec {
            item_count,
            row_height: VirtualListRowHeight::Fixed(row_px),
            overscan,
            viewport_height_px: viewport_px,
        })
        .unwrap()
    }

    #[test]
    fn fixed_window_and_overscan_clamp_to_bounds() {
        let mut list = fixed_list(20_000, 24, 480, 4);
        assert_eq!(list.total_height_px(), 480_000);
        assert_eq!(list.max_scroll_px(), 479_520);

        let top = list.window_slice();
        assert_eq!(top.start_index, 0);
        assert_eq!(top.end_index, 24);
        assert_eq!(top.offset_top_px, 0);

        let mid = list.scroll_to(240_012);
        assert_eq!(mid.start_index, 9_996);
        assert_eq!(mid.end_index, 10_025);
        assert_eq!(mid.offset_top_px, 9_996 * 24);
        assert!(mid.len() < 100);

        let end = list.scroll_to(u64::MAX);
        assert_eq!(list.scroll_offset_px(), 479_520);
        assert_eq!(end.start_index, 19_976);
        assert_eq!(end.end_index, 20_000);
    }

    #[test]
    fn measured_variable_heights_lookup_and_anchoring() {
        let mut list = VirtualList::new(VirtualListSpec {
            item_count: 500,
            row_height: VirtualListRowHeight::Measured { estimated: 20 },
            overscan: 2,
            viewport_height_px: 100,
        })
        .unwrap();
        assert_eq!(list.total_height_px(), 10_000);
        assert!(list.measure_row(0, 50).unwrap());
        assert!(list.measure_row(2, 40).unwrap());
        assert_eq!(list.total_height_px(), 10_050);
        assert_eq!(list.row_offset_px(0), 0);
        assert_eq!(list.row_offset_px(1), 50);
        assert_eq!(list.row_offset_px(2), 70);
        assert_eq!(list.row_offset_px(3), 110);
        assert_eq!(list.index_at_offset(0), 0);
        assert_eq!(list.index_at_offset(49), 0);
        assert_eq!(list.index_at_offset(50), 1);
        assert_eq!(list.index_at_offset(69), 1);
        assert_eq!(list.index_at_offset(70), 2);
        assert_eq!(list.index_at_offset(109), 2);
        assert_eq!(list.index_at_offset(110), 3);

        list.scroll_to(200);
        list.measure_row_anchored(1, 35).unwrap();
        assert_eq!(list.scroll_offset_px(), 215);
    }

    #[test]
    fn keyboard_navigation_and_aria_metadata() {
        let mut list = fixed_list(20_000, 25, 250, 2);
        assert!(list.navigate(VirtualListKey::ArrowDown));
        assert_eq!(list.active_index(), Some(0));
        assert_eq!(list.scroll_offset_px(), 0);

        assert!(list.navigate(VirtualListKey::PageDown));
        assert_eq!(list.active_index(), Some(10));
        assert_eq!(list.scroll_offset_px(), 25);

        assert!(list.navigate(VirtualListKey::ArrowUp));
        assert_eq!(list.active_index(), Some(9));
        assert_eq!(list.scroll_offset_px(), 25);

        assert!(list.navigate(VirtualListKey::End));
        assert_eq!(list.active_index(), Some(19_999));
        assert_eq!(list.scroll_offset_px(), list.max_scroll_px());

        let rows = list.window_rows();
        let last = rows.last().unwrap();
        assert_eq!(last.index, 19_999);
        assert_eq!(last.aria_setsize, 20_000);
        assert_eq!(last.aria_posinset, 20_000);
        assert!(last.is_active);

        assert!(list.navigate(VirtualListKey::Home));
        assert_eq!(list.active_index(), Some(0));
        assert_eq!(list.scroll_offset_px(), 0);
    }

    #[test]
    fn overlay_scrollbar_metrics_and_thumb_drag() {
        let mut list = fixed_list(1_000, 20, 200, 2);
        let metrics = list.scrollbar_metrics();
        assert!(metrics.scrollable);
        assert_eq!(metrics.max_scroll_px, 19_800);
        assert!((metrics.thumb_proportion - 0.01).abs() < 1e-9);
        assert_eq!(metrics.thumb_length_px, 32.0);
        assert_eq!(metrics.thumb_offset_px, 0.0);

        list.scroll_from_thumb_delta(84.0);
        let after = list.scrollbar_metrics();
        assert_eq!(after.scroll_offset_px, 9_900);
        assert!((after.scroll_progress - 0.5).abs() < 1e-9);
        assert!((after.thumb_offset_px - 84.0).abs() < 1e-9);
    }
}
