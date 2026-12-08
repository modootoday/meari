//! Headless HTML + CSS layout resolution and computed tree snapshot convenience API.

use crate::HtmlDocument;
use blitz_dom::{ComputedTreeSnapshot, DocumentConfig, QualName, local_name, ns};
use blitz_traits::shell::{ColorScheme, Viewport};

fn sanitized_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn inject_stylesheet(doc: &mut HtmlDocument, css: &str) {
    if css.trim().is_empty() {
        return;
    }
    let parent_id = doc
        .find_head_node()
        .or_else(|| doc.try_root_element())
        .map(|node| node.id)
        .unwrap_or_else(|| doc.root_node().id);
    let mut mutr = doc.mutate();
    let style_id = mutr.create_element(
        QualName::new(None, ns!(html), local_name!("style")),
        Vec::new(),
    );
    let text_id = mutr.create_text_node(css);
    mutr.append_children(style_id, &[text_id]);
    mutr.append_children(parent_id, &[style_id]);
}

impl HtmlDocument {
    /// Sets the headless viewport, runs CSS style + Taffy layout resolution, and returns a
    /// [`ComputedTreeSnapshot`].
    pub fn resolve_and_snapshot(
        &mut self,
        width: u32,
        height: u32,
        scale: f32,
    ) -> ComputedTreeSnapshot {
        let viewport = Viewport::new(width, height, sanitized_scale(scale), ColorScheme::Light);
        self.set_viewport(viewport);
        self.resolve(0.0);
        self.computed_tree_snapshot()
    }
}

/// Parses HTML with optional author CSS into a headless [`HtmlDocument`], resolves layout
/// for the requested viewport, and returns its [`ComputedTreeSnapshot`].
pub fn headless_computed_tree(
    html: &str,
    css: Option<&str>,
    width: u32,
    height: u32,
    scale: f32,
) -> ComputedTreeSnapshot {
    let viewport = Viewport::new(width, height, sanitized_scale(scale), ColorScheme::Light);
    let mut doc = HtmlDocument::from_html(
        html,
        DocumentConfig {
            viewport: Some(viewport),
            ..Default::default()
        },
    );
    if let Some(css) = css {
        inject_stylesheet(&mut doc, css);
    }
    doc.resolve_and_snapshot(width, height, scale)
}
