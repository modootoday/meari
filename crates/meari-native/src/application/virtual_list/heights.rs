//! Row-height storage and O(log N) prefix-sum / offset lookup for virtualized lists.
use meari::domain::virtual_list::VirtualListRowHeight;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RowHeightStorage {
    Fixed {
        item_count: usize,
        row_height_px: u32,
    },
    Measured {
        estimated_px: u32,
        heights: Vec<u32>,
        fenwick: Vec<u64>,
        total_height_px: u64,
    },
}

/// Fixed-height (O(1)) or Fenwick-backed measured-height (O(log N)) row geometry table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowHeightTable {
    storage: RowHeightStorage,
}

impl RowHeightTable {
    /// Constructs a height table for `item_count` rows using `strategy`.
    pub fn new(item_count: usize, strategy: VirtualListRowHeight) -> Result<Self, String> {
        strategy.validate()?;
        let storage = match strategy {
            VirtualListRowHeight::Fixed(row_height_px) => RowHeightStorage::Fixed {
                item_count,
                row_height_px,
            },
            VirtualListRowHeight::Measured { estimated } => {
                let heights = vec![estimated; item_count];
                let fenwick = build_fenwick(&heights);
                let total_height_px = (item_count as u64).saturating_mul(u64::from(estimated));
                RowHeightStorage::Measured {
                    estimated_px: estimated,
                    heights,
                    fenwick,
                    total_height_px,
                }
            }
        };
        Ok(Self { storage })
    }

    pub fn item_count(&self) -> usize {
        match &self.storage {
            RowHeightStorage::Fixed { item_count, .. } => *item_count,
            RowHeightStorage::Measured { heights, .. } => heights.len(),
        }
    }

    pub fn is_measured(&self) -> bool {
        matches!(self.storage, RowHeightStorage::Measured { .. })
    }

    pub fn total_height_px(&self) -> u64 {
        match &self.storage {
            RowHeightStorage::Fixed {
                item_count,
                row_height_px,
            } => (*item_count as u64).saturating_mul(u64::from(*row_height_px)),
            RowHeightStorage::Measured {
                total_height_px, ..
            } => *total_height_px,
        }
    }

    /// Returns the height in CSS pixels of row `index`.
    pub fn row_height_px(&self, index: usize) -> Result<u32, String> {
        match &self.storage {
            RowHeightStorage::Fixed {
                item_count,
                row_height_px,
            } => {
                if index >= *item_count {
                    return Err(format!(
                        "row index {index} out of bounds for {item_count} items"
                    ));
                }
                Ok(*row_height_px)
            }
            RowHeightStorage::Measured { heights, .. } => {
                heights.get(index).copied().ok_or_else(|| {
                    format!(
                        "row index {index} out of bounds for {} items",
                        heights.len()
                    )
                })
            }
        }
    }

    /// Updates a measured row height in O(log N) and returns the signed height delta.
    pub fn set_row_height_px(&mut self, index: usize, height_px: u32) -> Result<i64, String> {
        if height_px == 0 {
            return Err("virtual list row height must be greater than zero".into());
        }
        match &mut self.storage {
            RowHeightStorage::Fixed { .. } => {
                Err("cannot assign variable row height on a Fixed virtual list".into())
            }
            RowHeightStorage::Measured {
                heights,
                fenwick,
                total_height_px,
                ..
            } => {
                let len = heights.len();
                let slot = heights
                    .get_mut(index)
                    .ok_or_else(|| format!("row index {index} out of bounds for {len} items"))?;
                let old = *slot;
                if old == height_px {
                    return Ok(0);
                }
                *slot = height_px;
                let delta = i64::from(height_px) - i64::from(old);
                *total_height_px = total_height_px
                    .checked_add_signed(delta)
                    .ok_or_else(|| "virtual list total height underflow".to_string())?;
                add_fenwick(fenwick, index, delta);
                Ok(delta)
            }
        }
    }

    /// Resizes the logical row count, preserving measured heights for surviving indices.
    pub fn resize(&mut self, new_item_count: usize) {
        match &mut self.storage {
            RowHeightStorage::Fixed { item_count, .. } => *item_count = new_item_count,
            RowHeightStorage::Measured {
                estimated_px,
                heights,
                fenwick,
                total_height_px,
            } => {
                if heights.len() == new_item_count {
                    return;
                }
                heights.resize(new_item_count, *estimated_px);
                *fenwick = build_fenwick(heights);
                *total_height_px = heights.iter().map(|&h| u64::from(h)).sum();
            }
        }
    }

    /// Returns the top pixel offset of `index` (or `total_height_px()` when `index >= item_count`).
    pub fn offset_of(&self, index: usize) -> u64 {
        match &self.storage {
            RowHeightStorage::Fixed {
                item_count,
                row_height_px,
            } => {
                let clamped = index.min(*item_count);
                (clamped as u64).saturating_mul(u64::from(*row_height_px))
            }
            RowHeightStorage::Measured {
                heights,
                fenwick,
                total_height_px,
                ..
            } => {
                if index >= heights.len() {
                    return *total_height_px;
                }
                prefix_sum(fenwick, index)
            }
        }
    }

    /// Returns the 0-based index of the row covering `offset_px` in O(1) (fixed) or O(log N) (measured).
    pub fn index_at_offset(&self, offset_px: u64) -> usize {
        let count = self.item_count();
        if count == 0 {
            return 0;
        }
        let total = self.total_height_px();
        if offset_px >= total {
            return count - 1;
        }
        match &self.storage {
            RowHeightStorage::Fixed { row_height_px, .. } => {
                (offset_px / u64::from(*row_height_px)).min((count - 1) as u64) as usize
            }
            RowHeightStorage::Measured { fenwick, .. } => {
                let mut pos = 0usize;
                let mut accum = 0u64;
                let mut bit = 1usize << (usize::BITS - 1 - count.leading_zeros());
                while bit > 0 {
                    let next = pos + bit;
                    if next <= count && accum + fenwick[next] <= offset_px {
                        pos = next;
                        accum += fenwick[next];
                    }
                    bit >>= 1;
                }
                pos.min(count - 1)
            }
        }
    }
}

fn build_fenwick(heights: &[u32]) -> Vec<u64> {
    let n = heights.len();
    let mut tree = vec![0u64; n + 1];
    for (i, &h) in heights.iter().enumerate() {
        let idx = i + 1;
        tree[idx] += u64::from(h);
        let parent = idx + idx.isolate_lowest_one();
        if parent <= n {
            tree[parent] += tree[idx];
        }
    }
    tree
}

fn add_fenwick(tree: &mut [u64], index: usize, delta: i64) {
    let mut idx = index + 1;
    let len = tree.len();
    while idx < len {
        tree[idx] = tree[idx]
            .checked_add_signed(delta)
            .expect("fenwick height sum remains non-negative");
        idx += idx.isolate_lowest_one();
    }
}

fn prefix_sum(tree: &[u64], count: usize) -> u64 {
    let mut sum = 0u64;
    let mut idx = count;
    while idx > 0 {
        sum += tree[idx];
        idx -= idx.isolate_lowest_one();
    }
    sum
}
