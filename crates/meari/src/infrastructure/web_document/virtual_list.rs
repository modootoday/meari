//! Viewport-windowed `VirtualList` slice computation and DOM projection for `WebDocument`.
use super::WebDocument;
use crate::domain::{
    Attribute, Component, Node, NodeKind, Value,
    controls::virtual_list::{VirtualListRowHeight, VirtualListSpec, VirtualWindowSlice},
};
use std::collections::BTreeMap;

/// Windowing calculator supporting fixed and measured row heights with `O(log N)` scroll lookup.
#[derive(Clone, Debug)]
pub struct VirtualListWindow {
    spec: VirtualListSpec,
    measured: BTreeMap<usize, u32>,
    offsets: Vec<u64>,
    scroll_top_px: u64,
}

impl VirtualListWindow {
    pub fn new(spec: VirtualListSpec) -> Result<Self, String> {
        spec.validate()?;
        let mut window = Self {
            spec,
            measured: BTreeMap::new(),
            offsets: Vec::new(),
            scroll_top_px: 0,
        };
        window.rebuild_offsets();
        Ok(window)
    }

    pub fn spec(&self) -> VirtualListSpec {
        self.spec
    }

    pub fn scroll_top_px(&self) -> u64 {
        self.scroll_top_px
    }

    pub fn set_scroll_top(&mut self, scroll_top_px: u64) -> VirtualWindowSlice {
        let total = self.total_height_px();
        let max_scroll = total.saturating_sub(self.spec.viewport_height_px as u64);
        self.scroll_top_px = scroll_top_px.min(max_scroll);
        self.slice()
    }

    pub fn measure_row(
        &mut self,
        index: usize,
        height_px: u32,
    ) -> Result<VirtualWindowSlice, String> {
        if index >= self.spec.item_count {
            return Err("measured virtual row index out of range".into());
        }
        if height_px == 0 {
            return Err("measured virtual row height must be greater than zero".into());
        }
        if matches!(self.spec.row_height, VirtualListRowHeight::Measured { .. }) {
            self.measured.insert(index, height_px);
            self.rebuild_offsets();
        }
        Ok(self.slice())
    }

    pub fn total_height_px(&self) -> u64 {
        match self.spec.row_height {
            VirtualListRowHeight::Fixed(h) => {
                (self.spec.item_count as u64).saturating_mul(h as u64)
            }
            VirtualListRowHeight::Measured { .. } => self.offsets.last().copied().unwrap_or(0),
        }
    }

    pub fn slice(&self) -> VirtualWindowSlice {
        if self.spec.item_count == 0 {
            return VirtualWindowSlice::default();
        }
        let total_height_px = self.total_height_px();
        let viewport_bottom = self
            .scroll_top_px
            .saturating_add(self.spec.viewport_height_px as u64);
        let (first_visible, last_visible) = match self.spec.row_height {
            VirtualListRowHeight::Fixed(h) => {
                let row_h = h as u64;
                let first = (self.scroll_top_px / row_h) as usize;
                let last = viewport_bottom.div_ceil(row_h) as usize;
                (
                    first.min(self.spec.item_count),
                    last.min(self.spec.item_count),
                )
            }
            VirtualListRowHeight::Measured { .. } => {
                let first = self
                    .offsets
                    .partition_point(|&offset| offset <= self.scroll_top_px)
                    .saturating_sub(1);
                let last = self
                    .offsets
                    .partition_point(|&offset| offset < viewport_bottom);
                (
                    first.min(self.spec.item_count),
                    last.min(self.spec.item_count),
                )
            }
        };
        let start_index = first_visible.saturating_sub(self.spec.overscan);
        let end_index = last_visible
            .saturating_add(self.spec.overscan)
            .min(self.spec.item_count);
        let offset_top_px = match self.spec.row_height {
            VirtualListRowHeight::Fixed(h) => (start_index as u64).saturating_mul(h as u64),
            VirtualListRowHeight::Measured { .. } => self.offsets[start_index],
        };
        VirtualWindowSlice {
            start_index,
            end_index,
            offset_top_px,
            total_height_px,
        }
    }

    fn rebuild_offsets(&mut self) {
        let VirtualListRowHeight::Measured { estimated } = self.spec.row_height else {
            self.offsets.clear();
            return;
        };
        self.offsets = Vec::with_capacity(self.spec.item_count + 1);
        let mut acc = 0u64;
        self.offsets.push(0);
        for index in 0..self.spec.item_count {
            let h = self.measured.get(&index).copied().unwrap_or(estimated) as u64;
            acc = acc.saturating_add(h);
            self.offsets.push(acc);
        }
    }
}

/// Slice declarative `<VirtualList>` elements into `[start_index, end_index)` DOM nodes before `dom::prepare`.
pub(super) fn lower_virtual_lists(
    component: &mut Component,
    scroll_positions: &BTreeMap<String, u64>,
) -> Result<BTreeMap<String, VirtualListWindow>, String> {
    fn visit(
        node: &mut Node,
        scroll_positions: &BTreeMap<String, u64>,
        lists: &mut BTreeMap<String, VirtualListWindow>,
    ) -> Result<(), String> {
        if let NodeKind::Text(Value::Repeat(repeat)) = &mut node.kind {
            visit(&mut repeat.template, scroll_positions, lists)?;
        }
        if let NodeKind::Element {
            tag,
            attributes,
            children,
        } = &mut node.kind
        {
            if tag == "VirtualList" {
                let id = attr_string(attributes, "id")
                    .unwrap_or_else(|| format!("virtual-list-{}", lists.len()));
                let row_height_px = attr_u32(attributes, "rowHeight").unwrap_or(32);
                let overscan = attr_u32(attributes, "overscan").unwrap_or(2) as usize;
                let viewport_height_px = attr_u32(attributes, "viewportHeight").unwrap_or(320);
                let spec = VirtualListSpec {
                    item_count: children.len(),
                    row_height: VirtualListRowHeight::Fixed(row_height_px),
                    overscan,
                    viewport_height_px,
                };
                let mut window = VirtualListWindow::new(spec)?;
                if let Some(&scroll_top) = scroll_positions.get(&id) {
                    window.set_scroll_top(scroll_top);
                }
                let slice = window.slice();
                let total_count = children.len();
                let mut visible_children = children
                    .drain(slice.start_index..slice.end_index)
                    .collect::<Vec<_>>();
                for (offset, child) in visible_children.iter_mut().enumerate() {
                    let row_index = slice.start_index + offset;
                    if let NodeKind::Element { attributes, .. } = &mut child.kind {
                        if !attributes
                            .iter()
                            .any(|attr| attr.name == crate::application::repeat::IDENTITY_ATTRIBUTE)
                        {
                            attributes.push(Attribute {
                                name: crate::application::repeat::IDENTITY_ATTRIBUTE.into(),
                                value: Value::String(format!("virtual-row-{row_index}")),
                            });
                        }
                        attributes.push(Attribute {
                            name: "aria-setsize".into(),
                            value: Value::String(total_count.to_string()),
                        });
                        attributes.push(Attribute {
                            name: "aria-posinset".into(),
                            value: Value::String((row_index + 1).to_string()),
                        });
                    }
                }
                *tag = "div".to_owned();
                attributes.retain(|attr| {
                    !matches!(
                        attr.name.as_str(),
                        "rowHeight" | "overscan" | "viewportHeight"
                    )
                });
                attributes.push(Attribute {
                    name: "role".into(),
                    value: Value::String("list".into()),
                });
                attributes.push(Attribute {
                    name: "data-meari-virtual-list".into(),
                    value: Value::String(id.clone()),
                });
                attributes.push(Attribute {
                    name: "data-meari-virtual-slice".into(),
                    value: Value::String(format!("{}..{}", slice.start_index, slice.end_index)),
                });
                attributes.push(Attribute {
                    name: "data-meari-total-height".into(),
                    value: Value::String(slice.total_height_px.to_string()),
                });
                attributes.push(Attribute {
                    name: "data-meari-offset-top".into(),
                    value: Value::String(slice.offset_top_px.to_string()),
                });
                *children = visible_children;
                lists.insert(id, window);
            }
            for child in children {
                visit(child, scroll_positions, lists)?;
            }
        }
        Ok(())
    }
    let mut lists = BTreeMap::new();
    visit(&mut component.root, scroll_positions, &mut lists)?;
    Ok(lists)
}

fn attr_string(attributes: &[Attribute], name: &str) -> Option<String> {
    attributes.iter().find_map(|attr| {
        (attr.name == name)
            .then_some(&attr.value)
            .and_then(|val| match val {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
    })
}

fn attr_u32(attributes: &[Attribute], name: &str) -> Option<u32> {
    attr_string(attributes, name).and_then(|s| s.parse::<u32>().ok())
}

impl WebDocument {
    pub fn register_virtual_list(
        &mut self,
        id: impl Into<String>,
        spec: VirtualListSpec,
    ) -> Result<VirtualWindowSlice, String> {
        let window = VirtualListWindow::new(spec)?;
        let slice = window.slice();
        self.inner
            .borrow_mut()
            .virtual_lists
            .insert(id.into(), window);
        Ok(slice)
    }

    pub fn update_virtual_list_scroll(
        &mut self,
        id: &str,
        scroll_top_px: u64,
    ) -> Result<VirtualWindowSlice, String> {
        let mut inner = self.inner.borrow_mut();
        let window = inner
            .virtual_lists
            .get_mut(id)
            .ok_or("missing Web virtual list")?;
        let slice = window.set_scroll_top(scroll_top_px);
        let scroll_top = window.scroll_top_px();
        inner.virtual_scrolls.insert(id.to_owned(), scroll_top);
        Ok(slice)
    }

    pub fn measure_virtual_row(
        &mut self,
        id: &str,
        index: usize,
        height_px: u32,
    ) -> Result<VirtualWindowSlice, String> {
        let mut inner = self.inner.borrow_mut();
        let window = inner
            .virtual_lists
            .get_mut(id)
            .ok_or("missing Web virtual list")?;
        window.measure_row(index, height_px)
    }

    pub fn virtual_window_slice(&self, id: &str) -> Option<VirtualWindowSlice> {
        self.inner
            .borrow()
            .virtual_lists
            .get(id)
            .map(VirtualListWindow::slice)
    }
}
