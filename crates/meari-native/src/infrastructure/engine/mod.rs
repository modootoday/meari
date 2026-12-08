use crate::{
    application::Renderer,
    domain::{LayoutBox, Viewport},
};
use blitz_html::HtmlDocument;
mod custom_surfaces;
pub mod filter_fallback;
pub mod generic_fonts;
mod input_width;
mod progress;
#[cfg(feature = "window")]
pub(crate) mod surface_slots;
mod timeline;

pub struct NativeRenderer {
    #[cfg(feature = "window")]
    surface_identity: std::rc::Rc<()>,
    #[cfg(feature = "window")]
    surface_observation: std::cell::RefCell<surface_slots::SurfaceObservationState>,
    pub document: HtmlDocument,
    layout_time: f64,
    timeline: timeline::RendererTimeline,
    pub last_paint: Option<crate::domain::graphics::FrameReceipt>,
    asset_host: Option<std::sync::Arc<super::asset_provider::AssetProvider>>,
    input_fonts: parley::FontContext,
    input_widths: std::collections::HashMap<(blitz_dom::NodeId, bool), String>,
    input_width_cache: input_width::FontMetricCache,
    progress_fills: std::collections::HashMap<blitz_dom::NodeId, String>,
    custom_surfaces: blitz_paint::CustomPaintRegistry,
    custom_surface_dirty: bool,
    layout_settled: bool,
    resolve_passes: u64,
    #[cfg(feature = "gl")]
    gl_host: Option<std::rc::Rc<std::cell::RefCell<super::gl::GlHost>>>,
}

impl Renderer for NativeRenderer {
    fn layout(&mut self, viewport: &Viewport, time_seconds: f64) -> Result<(), String> {
        viewport.validate()?;
        if !time_seconds.is_finite() || time_seconds < 0.0 {
            return Err("finite nonnegative animation time required".into());
        }
        self.document
            .set_viewport(blitz_traits::shell::Viewport::new(
                viewport.width,
                viewport.height,
                1.0,
                if viewport.dark {
                    blitz_traits::shell::ColorScheme::Dark
                } else {
                    blitz_traits::shell::ColorScheme::Light
                },
            ));
        if !self.layout_settled && time_seconds > 0.0 {
            self.resolve_assets(0.0)?;
        }
        self.resolve_assets(time_seconds)?;
        self.timeline.record_time_seconds(time_seconds);
        self.layout_time = time_seconds;
        self.layout_settled = true;
        Ok(())
    }
    fn bounds(&self, id: &str) -> Result<LayoutBox, String> {
        let node = self
            .document
            .get_element_by_id(id)
            .ok_or_else(|| format!("missing node: {id}"))?;
        let rect = self
            .document
            .get_client_bounding_rect(node)
            .ok_or("node has no layout")?;
        Ok(LayoutBox {
            id: id.into(),
            x: rect.x as f32,
            y: rect.y as f32,
            width: rect.width as f32,
            height: rect.height as f32,
        })
    }
    fn rasterize(&mut self, viewport: &Viewport) -> Result<Vec<u8>, String> {
        viewport.validate()?;
        // resolve() refreshes hover after clearing damage and can queue another restyle.
        // Settle that work at the same clock instant before the offscreen paint receipt.
        self.resolve_assets(self.layout_time)?;
        self.layout_settled = true;
        #[cfg(feature = "gl")]
        if let Some(host) = &self.gl_host {
            let mut host = host.borrow_mut();
            let ticket = host.next_ticket()?;
            let (bytes, receipt) = host.render(&mut self.document, viewport, ticket)?;
            self.last_paint = Some(receipt);
            return Ok(bytes);
        }
        self.rasterize_settled(viewport)
    }
}

impl NativeRenderer {
    pub fn from_html_with_assets(
        html: &str,
        assets: meari::application::assets::VerifiedAssets,
    ) -> Result<Self, String> {
        let provider = super::asset_provider::AssetProvider::new(assets)?;
        let fonts = generic_fonts::context();
        let config = blitz_dom::DocumentConfig {
            base_url: Some(super::asset_provider::BASE_URL.into()),
            net_provider: Some(provider.clone()),
            font_ctx: Some(fonts.clone()),
            ..Default::default()
        };
        Ok(Self {
            #[cfg(feature = "window")]
            surface_identity: std::rc::Rc::new(()),
            #[cfg(feature = "window")]
            surface_observation: std::cell::RefCell::new(
                surface_slots::SurfaceObservationState::default(),
            ),
            document: configure(HtmlDocument::from_html(html, config)),
            layout_time: 0.0,
            timeline: timeline::RendererTimeline::default(),
            last_paint: None,
            asset_host: Some(provider),
            input_fonts: fonts,
            input_widths: Default::default(),
            input_width_cache: Default::default(),
            progress_fills: Default::default(),
            custom_surfaces: blitz_paint::CustomPaintRegistry::new(),
            custom_surface_dirty: false,
            layout_settled: false,
            resolve_passes: 0,
            #[cfg(feature = "gl")]
            gl_host: super::gl::current(),
        })
    }
    pub fn asset_report(&self) -> Result<Option<super::AssetLoadReport>, String> {
        self.asset_host
            .as_ref()
            .map(|host| host.report())
            .transpose()
    }
    pub(crate) fn validate_asset_css(&self, css: &str) -> Result<(), String> {
        if let Some(host) = &self.asset_host {
            host.validate_css(css)?;
        }
        Ok(())
    }
    pub(crate) fn validate_asset_references<'a>(
        &self,
        references: impl Iterator<Item = &'a str>,
    ) -> Result<(), String> {
        if let Some(host) = &self.asset_host {
            for reference in references {
                host.validate_reference(reference)?;
            }
        }
        Ok(())
    }
    pub(crate) fn resolve_assets(&mut self, time: f64) -> Result<(), String> {
        self.resolve_passes = self.resolve_passes.saturating_add(1);
        self.settle_assets(time)?;
        // Intrinsic input widths read resolved fonts and progress looks read resolved borders
        // and backgrounds; publishing either restyles. Input minimums need the published
        // width, so this settles in up to three rounds.
        for _ in 0..3 {
            let inputs = input_width::refresh(
                &mut self.document,
                &mut self.input_fonts,
                &mut self.input_width_cache,
                &mut self.input_widths,
            );
            let bars = progress::refresh(&mut self.document, &mut self.progress_fills);
            if !inputs && !bars {
                break;
            }
            self.settle_assets(time)?;
        }
        Ok(())
    }
    fn settle_assets(&mut self, time: f64) -> Result<(), String> {
        super::range_input::refresh(&mut self.document)?;
        let Some(host) = &self.asset_host else {
            self.document.resolve(time);
            return Ok(());
        };
        // Synchronous responses from prior rounds have been ingested when a round
        // creates no new requests. This does not certify font shaping or UI parity.
        for _ in 0..16 {
            let before = host.request_count()?;
            self.document.resolve(time);
            host.ensure_success()?;
            if host.request_count()? == before && !self.document.has_pending_critical_resources() {
                return Ok(());
            }
        }
        Err("declared asset resolution did not settle within its round budget".into())
    }
    pub fn layout_environment(
        &mut self,
        environment: &meari::domain::host::HostEnvironment,
    ) -> Result<(), String> {
        use meari::domain::host::HostTarget;
        environment.validate()?;
        if environment.target != HostTarget::Native {
            return Err("native renderer requires native host".into());
        }
        let zoom = environment
            .layout_zoom
            .ok_or("native document zoom is not observed")?;
        let scale = environment.device_scale;
        let physical = |css: u32| -> Result<u32, String> {
            let pixels = f64::from(css) * scale * zoom;
            if !pixels.is_finite() || !(1.0..=8192.0).contains(&pixels) {
                return Err("native physical viewport exceeds 1..=8192 rendering budget".into());
            }
            Ok(pixels.round() as u32)
        };
        let mut viewport = blitz_traits::shell::Viewport::new(
            physical(environment.layout.width)?,
            physical(environment.layout.height)?,
            scale as f32,
            if environment.layout.dark {
                blitz_traits::shell::ColorScheme::Dark
            } else {
                blitz_traits::shell::ColorScheme::Light
            },
        );
        viewport.zoom = zoom as f32;
        if !viewport.scale().is_finite() || viewport.scale() <= 0.0 {
            return Err("native scale cannot be represented".into());
        }
        let root = self.document.root_element().id;
        let expected_class = if environment.layout.dark { "dark" } else { "" };
        let current_class = self
            .document
            .get_node(root)
            .and_then(|node| node.attr(blitz_dom::LocalName::from("class")))
            .unwrap_or("");
        if current_class != expected_class {
            self.document.mutate().set_attribute(
                root,
                blitz_dom::QualName::new(
                    None,
                    blitz_dom::Namespace::from(""),
                    blitz_dom::LocalName::from("class"),
                ),
                expected_class,
            );
        }
        self.document.set_viewport(viewport);
        self.resolve_assets(self.layout_time)?;
        self.layout_settled = true;
        Ok(())
    }
    pub(crate) fn snapshot_stylesheet_change(&mut self) {
        // Stylo 0.22 stylesheet invalidation reads class/id snapshots even when
        // Blitz created a state-only snapshot for a pending focus/hover change.
        let mut pending = vec![self.document.root_node().id];
        let mut elements = Vec::new();
        while let Some(id) = pending.pop() {
            if let Some(node) = self.document.get_node(id) {
                pending.extend(node.children.iter().copied());
                if node.is_element() {
                    elements.push(id);
                }
            }
        }
        for id in elements {
            self.document.snapshot_node(id);
        }
    }

    pub(crate) fn refresh_styles(&mut self) {
        self.document.resolve(self.layout_time);
    }

    pub fn from_html(html: &str) -> Self {
        let fonts = generic_fonts::context();
        Self {
            #[cfg(feature = "window")]
            surface_identity: std::rc::Rc::new(()),
            #[cfg(feature = "window")]
            surface_observation: std::cell::RefCell::new(
                surface_slots::SurfaceObservationState::default(),
            ),
            document: configure(HtmlDocument::from_html(
                html,
                blitz_dom::DocumentConfig {
                    font_ctx: Some(fonts.clone()),
                    ..Default::default()
                },
            )),
            layout_time: 0.0,
            timeline: timeline::RendererTimeline::default(),
            last_paint: None,
            asset_host: None,
            input_fonts: fonts,
            input_widths: Default::default(),
            input_width_cache: Default::default(),
            progress_fills: Default::default(),
            custom_surfaces: blitz_paint::CustomPaintRegistry::new(),
            custom_surface_dirty: false,
            layout_settled: false,
            resolve_passes: 0,
            #[cfg(feature = "gl")]
            gl_host: super::gl::current(),
        }
    }
}

fn configure(mut doc: HtmlDocument) -> HtmlDocument {
    doc.add_user_agent_stylesheet(blitz_dom::UserAgentStylesheet::parse(input_width::CSS));
    doc.add_user_agent_stylesheet(blitz_dom::UserAgentStylesheet::parse(progress::CSS));
    super::range_input::configure(doc)
}
