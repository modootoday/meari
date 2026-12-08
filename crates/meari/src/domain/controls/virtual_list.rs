//! Viewport windowing and pointer-captured split-pane domain contracts.
use serde::{Deserialize, Serialize};

/// Row height strategy for virtualized lists and flattened trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VirtualListRowHeight {
    Fixed(u32),
    Measured { estimated: u32 },
}

impl VirtualListRowHeight {
    pub const fn nominal_px(self) -> u32 {
        match self {
            Self::Fixed(height) | Self::Measured { estimated: height } => height,
        }
    }

    pub fn validate(self) -> Result<(), String> {
        if self.nominal_px() == 0 {
            return Err("virtual list row height must be greater than zero".into());
        }
        Ok(())
    }
}

/// Portable configuration for windowing large lists or flattened trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtualListSpec {
    pub item_count: usize,
    pub row_height: VirtualListRowHeight,
    pub overscan: usize,
    pub viewport_height_px: u32,
}

impl VirtualListSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.row_height.validate()?;
        if self.viewport_height_px == 0 {
            return Err("virtual list viewport height must be greater than zero".into());
        }
        Ok(())
    }
}

/// Materialized window slice bounds and scroll-geometry offsets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VirtualWindowSlice {
    pub start_index: usize,
    pub end_index: usize,
    pub offset_top_px: u64,
    pub total_height_px: u64,
}

impl VirtualWindowSlice {
    pub const fn len(&self) -> usize {
        self.end_index.saturating_sub(self.start_index)
    }

    pub const fn is_empty(&self) -> bool {
        self.end_index <= self.start_index
    }

    pub fn validate(&self, item_count: usize) -> Result<(), String> {
        if self.start_index > self.end_index || self.end_index > item_count {
            return Err("virtual window slice bounds exceed item count".into());
        }
        if self.offset_top_px > self.total_height_px {
            return Err("virtual window top offset exceeds total height".into());
        }
        Ok(())
    }
}

/// Split-pane divider orientation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitPaneOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Pointer-captured split-pane resize specification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplitPaneSpec {
    pub orientation: SplitPaneOrientation,
    pub min_primary_px: u32,
    pub min_secondary_px: u32,
    /// Initial split ratio in basis points (`0..=10_000`, where `5_000` is 50%).
    pub initial_ratio_bp: u16,
}

impl SplitPaneSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.initial_ratio_bp > 10_000 {
            return Err("split pane initial_ratio_bp must be in 0..=10_000".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_list_and_split_pane_specs_validate() {
        let list = VirtualListSpec {
            item_count: 10_000,
            row_height: VirtualListRowHeight::Fixed(28),
            overscan: 4,
            viewport_height_px: 560,
        };
        list.validate().unwrap();

        let slice = VirtualWindowSlice {
            start_index: 0,
            end_index: 24,
            offset_top_px: 0,
            total_height_px: 280_000,
        };
        slice.validate(list.item_count).unwrap();
        assert_eq!(slice.len(), 24);
        assert!(!slice.is_empty());

        let split = SplitPaneSpec {
            orientation: SplitPaneOrientation::Horizontal,
            min_primary_px: 180,
            min_secondary_px: 240,
            initial_ratio_bp: 3_500,
        };
        split.validate().unwrap();
    }
}
