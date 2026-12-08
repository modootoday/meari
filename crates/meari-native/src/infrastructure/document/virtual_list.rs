//! Keyed DOM slice reconciliation for `VirtualList` and pointer-captured `SplitPane` wiring.
use super::InteractiveDocument;
use super::name as attr_name;
use super::ui_events::InteractiveEventContext;
use crate::application::virtual_list::{VirtualList, VirtualRowMeta};
use crate::domain::widgets::split_pane::{CaptureCommand, SplitPaneOutcome};
use blitz_dom::{
    Attribute, BaseDocument, DocumentMutator, LocalName, NodeId, QualName, ScrollBehavior,
};
use meari::domain::interaction_events::KeyEventData;
use meari::domain::virtual_list::SplitPaneOrientation;
use std::collections::BTreeMap;

/// Row content binder invoked when mounting or updating a materialized row's active state.
pub type RowBinder<'a> =
    dyn FnMut(&mut DocumentMutator<'_>, NodeId, Option<NodeId>, &VirtualRowMeta) + 'a;

/// Configuration for projecting a `VirtualList` window into a `BaseDocument` scroll container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VirtualListDomConfig {
    pub container_role: String,
    pub row_role: String,
    pub key_prefix: String,
    pub row_class: String,
    pub row_style: String,
    pub apply_row_height: bool,
}

impl Default for VirtualListDomConfig {
    fn default() -> Self {
        Self {
            container_role: "listbox".into(),
            row_role: "option".into(),
            key_prefix: "vrow-".into(),
            row_class: "meari-virtual-row".into(),
            row_style: String::new(),
            apply_row_height: true,
        }
    }
}

/// Summary of DOM operations performed during one window reconciliation pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub mounted_rows: usize,
    pub kept_rows: usize,
    pub created_rows: usize,
    pub removed_rows: usize,
    pub updated_rows: usize,
}

#[derive(Clone, Copy, Debug)]
struct MountedVirtualRow {
    node_id: NodeId,
    text_id: Option<NodeId>,
    offset_top_px: u64,
    height_px: u32,
    aria_setsize: usize,
    is_active: bool,
}

/// Keyed DOM projection maintaining only the active `VirtualList` window inside a scroll container.
pub struct VirtualListDomProjection {
    container_id: NodeId,
    track_id: NodeId,
    config: VirtualListDomConfig,
    mounted: BTreeMap<usize, MountedVirtualRow>,
    last_total_height_px: Option<u64>,
}

impl VirtualListDomProjection {
    /// Mounts the track element and initial window slice inside `container_id`.
    pub fn mount(
        doc: &mut BaseDocument,
        container_id: NodeId,
        list: &VirtualList,
        config: VirtualListDomConfig,
    ) -> Result<Self, String> {
        Self::mount_with(doc, container_id, list, config, &mut default_bind_row)
    }

    /// Mounts the track element and initial window slice using a custom row binder callback.
    pub fn mount_with(
        doc: &mut BaseDocument,
        container_id: NodeId,
        list: &VirtualList,
        config: VirtualListDomConfig,
        bind_row: &mut RowBinder<'_>,
    ) -> Result<Self, String> {
        if doc.get_node(container_id).is_none() {
            return Err("virtual list container DOM node does not exist".into());
        }
        let track_id = {
            let mut mutator = doc.mutate();
            if !config.container_role.is_empty() {
                mutator.set_attribute(container_id, attr_name("role"), &config.container_role);
            }
            let track =
                mutator.create_element(html_tag("div"), vec![attr("data-virtual-track", "true")]);
            mutator.append_children(container_id, &[track]);
            track
        };
        let mut projection = Self {
            container_id,
            track_id,
            config,
            mounted: BTreeMap::new(),
            last_total_height_px: None,
        };
        projection.reconcile_with(doc, list, bind_row)?;
        Ok(projection)
    }

    pub fn container_node(&self) -> NodeId {
        self.container_id
    }

    pub fn track_node(&self) -> NodeId {
        self.track_id
    }

    pub fn mounted_count(&self) -> usize {
        self.mounted.len()
    }

    pub fn mounted_node(&self, index: usize) -> Option<NodeId> {
        self.mounted.get(&index).map(|row| row.node_id)
    }

    /// Reconciles mounted DOM rows against `list.window_rows()` using default text labels.
    pub fn reconcile(
        &mut self,
        doc: &mut BaseDocument,
        list: &VirtualList,
    ) -> Result<ReconcileStats, String> {
        self.reconcile_with(doc, list, &mut default_bind_row)
    }

    /// Reconciles mounted DOM rows against `list.window_rows()`, preserving surviving keyed nodes.
    pub fn reconcile_with(
        &mut self,
        doc: &mut BaseDocument,
        list: &VirtualList,
        bind_row: &mut RowBinder<'_>,
    ) -> Result<ReconcileStats, String> {
        if doc.get_node(self.track_id).is_none() {
            return Err("virtual list track DOM node disappeared".into());
        }
        let rows = list.window_rows();
        let total_height = list.total_height_px();
        let new_start = rows.first().map_or(0, |r| r.index);
        let new_end = rows.last().map_or(0, |r| r.index + 1);

        let mut stats = ReconcileStats::default();
        let mut mutator = doc.mutate();

        if self.last_total_height_px != Some(total_height) {
            mutator.set_attribute(
                self.track_id,
                attr_name("style"),
                &format!("position:relative;width:100%;height:{total_height}px;"),
            );
            self.last_total_height_px = Some(total_height);
        }

        let stale_indices: Vec<usize> = self
            .mounted
            .keys()
            .copied()
            .filter(|&idx| idx < new_start || idx >= new_end)
            .collect();
        for idx in stale_indices {
            if let Some(removed) = self.mounted.remove(&idx) {
                mutator.remove_node(removed.node_id);
                stats.removed_rows += 1;
            }
        }

        let first_surviving = self
            .mounted
            .iter()
            .next()
            .map(|(&idx, row)| (idx, row.node_id));
        let mut prepend_nodes = Vec::new();
        let mut append_nodes = Vec::new();

        for meta in &rows {
            if let Some(existing) = self.mounted.get_mut(&meta.index) {
                stats.kept_rows += 1;
                let changed =
                    update_existing_row(&mut mutator, &self.config, existing, meta, bind_row);
                if changed {
                    stats.updated_rows += 1;
                }
                continue;
            }

            let (node_id, text_id) = create_row_node(&mut mutator, &self.config, meta, bind_row);
            self.mounted.insert(
                meta.index,
                MountedVirtualRow {
                    node_id,
                    text_id: Some(text_id),
                    offset_top_px: meta.offset_top_px,
                    height_px: meta.height_px,
                    aria_setsize: meta.aria_setsize,
                    is_active: meta.is_active,
                },
            );
            if let Some((surviving_idx, _)) = first_surviving
                && meta.index < surviving_idx
            {
                prepend_nodes.push(node_id);
            } else {
                append_nodes.push(node_id);
            }
            stats.created_rows += 1;
        }

        if let Some((_, anchor)) = first_surviving
            && !prepend_nodes.is_empty()
        {
            mutator.insert_nodes_before(anchor, &prepend_nodes);
        }
        if !append_nodes.is_empty() {
            mutator.append_children(self.track_id, &append_nodes);
        }

        stats.mounted_rows = self.mounted.len();
        Ok(stats)
    }

    /// Reads the DOM container scroll offset into `list` and reconciles the mounted window.
    pub fn sync_scroll_from_document(
        &mut self,
        doc: &mut BaseDocument,
        list: &mut VirtualList,
    ) -> Result<ReconcileStats, String> {
        let scroll_y = doc
            .get_node(self.container_id)
            .ok_or_else(|| "virtual list container DOM node disappeared".to_string())?
            .scroll_offset()
            .y;
        let offset_px = if scroll_y.is_finite() && scroll_y > 0.0 {
            scroll_y.round() as u64
        } else {
            0
        };
        list.scroll_to(offset_px);
        self.reconcile(doc, list)
    }

    /// Applies `list.scroll_offset_px()` to the DOM container and triggers overlay scrollbar feedback.
    pub fn apply_scroll_to_document(&self, doc: &mut BaseDocument, list: &VirtualList) {
        doc.scroll_to(
            self.container_id,
            0.0,
            list.scroll_offset_px() as f64,
            ScrollBehavior::Instant,
        );
    }

    /// Handles a keyboard navigation event, updates scroll offset on the DOM container, and reconciles.
    pub fn handle_key_event(
        &mut self,
        doc: &mut BaseDocument,
        list: &mut VirtualList,
        key: &KeyEventData,
    ) -> Result<bool, String> {
        if !list.handle_key_event(key) {
            return Ok(false);
        }
        self.apply_scroll_to_document(doc, list);
        self.reconcile(doc, list)?;
        Ok(true)
    }

    /// Measures laid-out heights of mounted rows and feeds changed measurements into `list`.
    pub fn measure_mounted_rows(
        &self,
        doc: &BaseDocument,
        list: &mut VirtualList,
    ) -> Result<usize, String> {
        let mut changed = 0usize;
        for (&index, row) in &self.mounted {
            let Some(node) = doc.get_node(row.node_id) else {
                continue;
            };
            let height = node.final_layout().size.height.round();
            if height.is_finite() && height >= 1.0 {
                let px = height as u32;
                if list.measure_row(index, px)? {
                    changed += 1;
                }
            }
        }
        Ok(changed)
    }
}

impl InteractiveDocument {
    /// Mounts a `VirtualListDomProjection` onto an existing container element by its HTML `id`.
    pub fn mount_virtual_list(
        &mut self,
        container_element_id: &str,
        list: &VirtualList,
        config: VirtualListDomConfig,
    ) -> Result<VirtualListDomProjection, String> {
        let container_id = self
            .renderer
            .document
            .get_element_by_id(container_element_id)
            .ok_or_else(|| format!("missing virtual list container `{container_element_id}`"))?;
        VirtualListDomProjection::mount(&mut self.renderer.document, container_id, list, config)
    }
}

/// Applies pointer-capture and cursor updates from a `SplitPaneOutcome` to `InteractiveEventContext`.
pub fn apply_split_pane_outcome(
    ctx: &mut InteractiveEventContext<'_>,
    handle_node: NodeId,
    outcome: SplitPaneOutcome,
) {
    match outcome.capture {
        CaptureCommand::Acquire { pointer_id } => ctx.set_pointer_capture(pointer_id, handle_node),
        CaptureCommand::Release { pointer_id } => ctx.release_pointer_capture(pointer_id),
        CaptureCommand::None => {}
    }
    ctx.set_cursor(outcome.cursor);
}

/// Updates primary and secondary pane inline sizes inside a `BaseDocument`.
pub fn apply_split_pane_layout(
    doc: &mut BaseDocument,
    orientation: SplitPaneOrientation,
    primary_node: NodeId,
    secondary_node: NodeId,
    primary_px: u32,
    secondary_px: u32,
) {
    let prop = match orientation {
        SplitPaneOrientation::Horizontal => "width",
        SplitPaneOrientation::Vertical => "height",
    };
    let mut mutator = doc.mutate();
    mutator.set_attribute(
        primary_node,
        attr_name("style"),
        &format!("{prop}:{primary_px}px;"),
    );
    mutator.set_attribute(
        secondary_node,
        attr_name("style"),
        &format!("{prop}:{secondary_px}px;"),
    );
}

fn create_row_node(
    mutator: &mut DocumentMutator<'_>,
    config: &VirtualListDomConfig,
    meta: &VirtualRowMeta,
    bind_row: &mut RowBinder<'_>,
) -> (NodeId, NodeId) {
    let mut attrs = vec![
        attr("data-row-index", &meta.index.to_string()),
        attr(
            "data-row-key",
            &format!("{}{}", config.key_prefix, meta.index),
        ),
        attr("aria-setsize", &meta.aria_setsize.to_string()),
        attr("aria-posinset", &meta.aria_posinset.to_string()),
        attr(
            "aria-selected",
            if meta.is_active { "true" } else { "false" },
        ),
        attr("style", &row_inline_style(config, meta)),
    ];
    if !config.row_role.is_empty() {
        attrs.push(attr("role", &config.row_role));
    }
    if !config.row_class.is_empty() {
        attrs.push(attr("class", &config.row_class));
    }
    if meta.is_active {
        attrs.push(attr("data-active", "true"));
    }
    let node_id = mutator.create_element(html_tag("div"), attrs);
    let text_id = mutator.create_text_node("");
    mutator.append_children(node_id, &[text_id]);
    bind_row(mutator, node_id, Some(text_id), meta);
    (node_id, text_id)
}

fn update_existing_row(
    mutator: &mut DocumentMutator<'_>,
    config: &VirtualListDomConfig,
    existing: &mut MountedVirtualRow,
    meta: &VirtualRowMeta,
    bind_row: &mut RowBinder<'_>,
) -> bool {
    let mut changed = false;
    if existing.offset_top_px != meta.offset_top_px
        || (config.apply_row_height && existing.height_px != meta.height_px)
    {
        mutator.set_attribute(
            existing.node_id,
            attr_name("style"),
            &row_inline_style(config, meta),
        );
        existing.offset_top_px = meta.offset_top_px;
        existing.height_px = meta.height_px;
        changed = true;
    }
    if existing.aria_setsize != meta.aria_setsize {
        mutator.set_attribute(
            existing.node_id,
            attr_name("aria-setsize"),
            &meta.aria_setsize.to_string(),
        );
        existing.aria_setsize = meta.aria_setsize;
        changed = true;
    }
    if existing.is_active != meta.is_active {
        mutator.set_attribute(
            existing.node_id,
            attr_name("aria-selected"),
            if meta.is_active { "true" } else { "false" },
        );
        if meta.is_active {
            mutator.set_attribute(existing.node_id, attr_name("data-active"), "true");
        } else {
            mutator.clear_attribute(existing.node_id, attr_name("data-active"));
        }
        existing.is_active = meta.is_active;
        bind_row(mutator, existing.node_id, existing.text_id, meta);
        changed = true;
    }
    changed
}

fn default_bind_row(
    mutator: &mut DocumentMutator<'_>,
    _node_id: NodeId,
    text_id: Option<NodeId>,
    meta: &VirtualRowMeta,
) {
    if let Some(text_id) = text_id {
        mutator.set_node_text(text_id, &format!("Row {}", meta.index));
    }
}

fn row_inline_style(config: &VirtualListDomConfig, meta: &VirtualRowMeta) -> String {
    let mut style = if config.apply_row_height {
        format!(
            "position:absolute;left:0;right:0;top:{}px;height:{}px;",
            meta.offset_top_px, meta.height_px
        )
    } else {
        format!(
            "position:absolute;left:0;right:0;top:{}px;",
            meta.offset_top_px
        )
    };
    if !config.row_style.is_empty() {
        style.push_str(&config.row_style);
    }
    style
}

fn html_tag(tag: &str) -> QualName {
    QualName::new(None, blitz_dom::ns!(html), LocalName::from(tag))
}

fn attr(name: &str, value: &str) -> Attribute {
    Attribute {
        name: attr_name(name),
        value: value.to_owned(),
    }
}
