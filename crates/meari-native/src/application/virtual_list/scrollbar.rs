//! Overlay scrollbar metrics, clamping, and thumb-drag mapping for virtual lists.
use serde::{Deserialize, Serialize};

/// Minimum thumb length in CSS pixels, matching `meari-dom` overlay scrollbars.
pub const DEFAULT_MIN_THUMB_PX: f64 = 32.0;

/// Overlay scrollbar geometry derived from a `VirtualList` viewport and content height.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScrollbarMetrics {
    pub content_height_px: u64,
    pub viewport_height_px: u32,
    pub scroll_offset_px: u64,
    pub max_scroll_px: u64,
    /// Visible fraction of total content height (`0.0..=1.0`, `1.0` when non-scrollable).
    pub thumb_proportion: f64,
    /// Thumb length in CSS pixels within a track of `viewport_height_px`.
    pub thumb_length_px: f64,
    /// Thumb top offset in CSS pixels within the track.
    pub thumb_offset_px: f64,
    /// Normalized scroll progress in `0.0..=1.0`.
    pub scroll_progress: f64,
    pub scrollable: bool,
}

impl ScrollbarMetrics {
    /// Computes scrollbar metrics for `content_height_px`, `viewport_height_px`, and `scroll_offset_px`.
    pub fn compute(
        content_height_px: u64,
        viewport_height_px: u32,
        scroll_offset_px: u64,
        min_thumb_px: f64,
    ) -> Self {
        let viewport_f = f64::from(viewport_height_px);
        let max_scroll_px = content_height_px.saturating_sub(u64::from(viewport_height_px));
        let clamped_offset = scroll_offset_px.min(max_scroll_px);
        if max_scroll_px == 0 || content_height_px == 0 {
            return Self {
                content_height_px,
                viewport_height_px,
                scroll_offset_px: clamped_offset,
                max_scroll_px: 0,
                thumb_proportion: 1.0,
                thumb_length_px: viewport_f,
                thumb_offset_px: 0.0,
                scroll_progress: 0.0,
                scrollable: false,
            };
        }
        let content_f = content_height_px as f64;
        let thumb_proportion = (viewport_f / content_f).clamp(0.0, 1.0);
        let min_thumb = if min_thumb_px.is_finite() && min_thumb_px > 0.0 {
            min_thumb_px
        } else {
            DEFAULT_MIN_THUMB_PX
        };
        let thumb_length_px = (viewport_f * thumb_proportion)
            .max(min_thumb)
            .min(viewport_f);
        let scroll_progress = (clamped_offset as f64 / max_scroll_px as f64).clamp(0.0, 1.0);
        let track_play = (viewport_f - thumb_length_px).max(0.0);
        let thumb_offset_px = scroll_progress * track_play;
        Self {
            content_height_px,
            viewport_height_px,
            scroll_offset_px: clamped_offset,
            max_scroll_px,
            thumb_proportion,
            thumb_length_px,
            thumb_offset_px,
            scroll_progress,
            scrollable: true,
        }
    }

    /// Maps a signed thumb drag delta (in CSS pixels along the track) to a clamped scroll offset.
    pub fn offset_for_thumb_delta(&self, thumb_delta_px: f64) -> u64 {
        if !self.scrollable || !thumb_delta_px.is_finite() {
            return self.scroll_offset_px;
        }
        let track_play = (f64::from(self.viewport_height_px) - self.thumb_length_px).max(0.0);
        if track_play <= f64::EPSILON {
            return self.scroll_offset_px;
        }
        let ratio = self.max_scroll_px as f64 / track_play;
        let target = (self.scroll_offset_px as f64 + thumb_delta_px * ratio).round();
        if target <= 0.0 {
            0
        } else if target >= self.max_scroll_px as f64 {
            self.max_scroll_px
        } else {
            target as u64
        }
    }
}
