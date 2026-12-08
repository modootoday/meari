mod background;
// Meari modification: bounded SVG tiling failures propagate to the owning host.
mod border;
mod effects;
mod form_controls;

use std::cell::RefCell;
use std::collections::HashMap;

use super::kurbo_css::CssBox;
use crate::CustomWidgetSceneMap;
use crate::layers::LayerManager;
use crate::text::DrawTextContext;
use anyrender::Scene;
use blitz_dom::node::{ListItemLayout, TextInputData};
use blitz_dom::{BaseDocument, ElementData, Node, NodeId};
use blitz_traits::devtools::DevtoolSettings;

use style::properties::ComputedValues;

use kurbo::{self, Affine};
use peniko::{self};

thread_local! {
    /// Text contexts for placeholder layout; system fonts until the host registers its own.
    static PLACEHOLDER_CONTEXT: RefCell<(
        parley::FontContext,
        parley::LayoutContext<blitz_dom::node::TextBrush>,
    )> = RefCell::new((parley::FontContext::new(), parley::LayoutContext::new()));
}

/// Fonts the host registered for placeholder layout (the document's own collection).
static PLACEHOLDER_FONTS: std::sync::Mutex<Option<parley::FontContext>> =
    std::sync::Mutex::new(None);

/// Lay out `::placeholder` text with `fonts` (the document's font context) instead of system
/// fonts only, so bundled faces such as Noto Sans resolve on hosts that lack them.
pub fn set_placeholder_fonts(fonts: parley::FontContext) {
    *PLACEHOLDER_FONTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(fonts);
}

/// A view of the track positions reported by taffy in physical (left-to-right /
/// top-to-bottom) order. Taffy reports tracks in logical order, which for RTL grid
/// containers is physically reversed.
#[derive(Clone, Copy)]
pub(crate) struct PhysicalTracks<'a> {
    positions: &'a [taffy::Line<f32>],
    reversed: bool,
}

impl<'a> PhysicalTracks<'a> {
    pub(crate) fn from_tracks<S: taffy::CheapCloneStr>(
        tracks: &'a taffy::DetailedGridTracksInfo<S>,
    ) -> Self {
        let positions = tracks.positions.as_slice();
        let reversed = positions
            .first()
            .zip(positions.last())
            .is_some_and(|(first, last)| first.start > last.start);
        Self {
            positions,
            reversed,
        }
    }

    fn get(self, index: usize) -> taffy::Line<f32> {
        if self.reversed {
            self.positions[self.positions.len() - 1 - index]
        } else {
            self.positions[index]
        }
    }

    /// Iterate track positions in physical order
    pub(crate) fn iter(self) -> impl ExactSizeIterator<Item = taffy::Line<f32>> + 'a {
        (0..self.positions.len()).map(move |index| self.get(index))
    }

    /// The physical start position of the first track
    pub(crate) fn origin(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(0).start
        }
    }

    /// Total distance from the start of the first track to the end of the last track
    pub(crate) fn span(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(self.positions.len() - 1).end - self.get(0).start
        }
    }
}

/// A short-lived struct which holds a bunch of parameters for rendering a scene so
/// that we don't have to pass them down as parameters
pub struct BlitzDomPainter<'dom, 'a> {
    surface_observer: Option<crate::surface_observation::Shared>,
    pub(crate) failure: RefCell<Option<&'static str>>,
    pub(crate) vector_tiles: std::cell::Cell<u64>,
    /// Input parameters (read only) for generating the Scene
    pub(crate) dom: &'dom BaseDocument,
    pub(crate) scale: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) initial_x: f64,
    pub(crate) initial_y: f64,
    /// The id of the document's root element (cached to avoid re-resolving it for every element)
    pub(crate) root_element_id: Option<NodeId>,
    /// Scrollbar hover/drag state, resolved once per scene like the root element
    #[cfg(feature = "scrollbars")]
    pub(crate) hovered_scrollbar: Option<blitz_dom::node::ScrollbarRef>,
    #[cfg(feature = "scrollbars")]
    pub(crate) scrollbar_drag_target: Option<blitz_dom::node::ScrollbarRef>,
    pub(crate) layer_manager: LayerManager,
    /// Reusable scratch allocations shared by all text layouts painted for this document.
    pub(crate) draw_text_context: RefCell<DrawTextContext>,
    /// Cached selection ranges for O(1) lookup: node_id -> (start_offset, end_offset)
    pub(crate) selection_ranges: HashMap<NodeId, (usize, usize)>,

    // Pre-computed `Scene`s for each CustomWidget
    pub(crate) custom_widget_scenes: &'a CustomWidgetSceneMap,
    // Optional inline retained 2D custom paint surface lookup
    pub(crate) custom_paint_lookup: Option<crate::custom_paint::compositor::SurfaceLookup<'a>>,
}

/// A context of loaded and hot data to draw the element from
struct ElementCx<'dom, 'a> {
    context: &'dom BlitzDomPainter<'dom, 'a>,
    frame: CssBox,
    style: style::servo_arc::Arc<ComputedValues>,
    scale: f64,
    node: &'dom Node,
    element: &'dom ElementData,
    transform: Affine,
    #[cfg(feature = "svg")]
    svg: Option<&'dom blitz_dom::node::SvgImageData>,
    text_input: Option<&'dom TextInputData>,
    list_item: Option<&'dom ListItemLayout>,
    devtools: &'dom DevtoolSettings,
    #[cfg_attr(not(feature = "custom-widget"), expect(unused))]
    custom_widget_scene: Option<&'a Scene>,
}

mod element_tree;
mod inline_content;
mod scene;
use self::inline_content::*;
mod replaced_content;
use self::replaced_content::*;
