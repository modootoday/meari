//! Top-layer `Portal` / `OverlayLayer` mounting, focus restoration, clamping, and Escape/outside dismissal.
use super::{Inner, WebDocument, frame::error, listener::Listener};
use crate::{
    domain::{
        Component, Node, NodeKind, Value,
        overlays::{FocusTrapPolicy, OverlayKind, OverlayLayer, PortalTarget},
    },
    infrastructure::web_host::{ViewportBounds, clamp_overlay_position},
};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, KeyboardEvent, Node as DomNodeRef};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayDismissTrigger {
    Escape,
    OutsidePointer,
    Manual,
}

struct MountedOverlay {
    layer: OverlayLayer,
    seq: u64,
    element: Element,
    previous_focus: Option<Element>,
}

#[derive(Default)]
pub(super) struct OverlayManager {
    portal_root: Option<Element>,
    named_targets: std::collections::BTreeMap<String, Element>,
    layers: Vec<MountedOverlay>,
    next_seq: u64,
}

impl OverlayManager {
    pub fn ensure_top_layer(&mut self, shell: &Element) -> Result<Element, String> {
        if let Some(root) = &self.portal_root
            && shell.contains(Some(root.as_ref()))
        {
            return Ok(root.clone());
        }
        let doc = shell
            .owner_document()
            .ok_or("Web overlay document missing")?;
        let root = doc.create_element("div").map_err(error)?;
        root.set_attribute("data-meari-top-layer", "")
            .map_err(error)?;
        root.set_attribute(
            "style",
            "position:fixed;inset:0;pointer-events:none;z-index:2147483000",
        )
        .map_err(error)?;
        shell.append_child(&root).map_err(error)?;
        self.portal_root = Some(root.clone());
        Ok(root)
    }

    pub fn mount(
        &mut self,
        shell: &Element,
        layer: OverlayLayer,
        element: Element,
        viewport: ViewportBounds,
        anchor_pos: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), String> {
        layer.validate()?;
        if self.layers.iter().any(|entry| entry.layer.id == layer.id) {
            return Err(format!("duplicate active overlay layer: {}", layer.id));
        }
        let root = self.ensure_top_layer(shell)?;
        let target_container = match &layer.target {
            PortalTarget::RootTopLayer => root,
            PortalTarget::Named(name) => {
                if let Some(existing) = self.named_targets.get(name)
                    && shell.contains(Some(existing.as_ref()))
                {
                    existing.clone()
                } else {
                    let doc = shell
                        .owner_document()
                        .ok_or("Web portal target document missing")?;
                    let slot = doc.create_element("div").map_err(error)?;
                    slot.set_attribute("data-meari-portal", name)
                        .map_err(error)?;
                    root.append_child(&slot).map_err(error)?;
                    self.named_targets.insert(name.clone(), slot.clone());
                    slot
                }
            }
        };

        element
            .set_attribute("data-meari-overlay-id", &layer.id)
            .map_err(error)?;
        element
            .set_attribute("data-meari-overlay-kind", kind_slug(layer.kind))
            .map_err(error)?;
        if layer.kind == OverlayKind::Modal || layer.modal_backdrop {
            element.set_attribute("role", "dialog").map_err(error)?;
            element.set_attribute("aria-modal", "true").map_err(error)?;
        } else if layer.kind == OverlayKind::ContextMenu {
            element.set_attribute("role", "menu").map_err(error)?;
        }

        let (left, top) = if let Some((x, y, w, h)) = anchor_pos {
            clamp_overlay_position(x, y, w, h, viewport, layer.clamp)
        } else {
            (0.0, 0.0)
        };
        element
            .set_attribute(
                "style",
                &format!(
                    "position:fixed;left:{left}px;top:{top}px;z-index:{};pointer-events:auto",
                    layer.z_index
                ),
            )
            .map_err(error)?;

        let previous_focus = if matches!(
            layer.focus_trap,
            FocusTrapPolicy::Contain | FocusTrapPolicy::TrapAndRestore
        ) {
            shell.owner_document().and_then(|doc| doc.active_element())
        } else {
            None
        };

        target_container.append_child(&element).map_err(error)?;
        if matches!(
            layer.focus_trap,
            FocusTrapPolicy::Contain | FocusTrapPolicy::TrapAndRestore
        ) && let Some(html) = element.dyn_ref::<HtmlElement>()
        {
            if !element.has_attribute("tabindex") {
                element.set_attribute("tabindex", "-1").map_err(error)?;
            }
            let _ = html.focus();
        }

        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.layers.push(MountedOverlay {
            layer,
            seq,
            element,
            previous_focus,
        });
        self.layers
            .sort_by_key(|entry| (entry.layer.z_index, entry.seq));
        Ok(())
    }

    pub fn dismiss(&mut self, id: &str) -> Result<bool, String> {
        let Some(pos) = self.layers.iter().position(|entry| entry.layer.id == id) else {
            return Ok(false);
        };
        let removed = self.layers.remove(pos);
        Self::teardown_overlay(removed);
        Ok(true)
    }

    pub fn dismiss_top(&mut self, trigger: OverlayDismissTrigger) -> Result<bool, String> {
        let Some(top) = self.layers.last() else {
            return Ok(false);
        };
        let allowed = match trigger {
            OverlayDismissTrigger::Escape => top.layer.dismiss.escape,
            OverlayDismissTrigger::OutsidePointer => top.layer.dismiss.outside_pointer,
            OverlayDismissTrigger::Manual => true,
        };
        if !allowed {
            return Ok(false);
        }
        let removed = self.layers.pop().expect("top overlay verified");
        Self::teardown_overlay(removed);
        Ok(true)
    }

    pub fn handle_outside_pointer(&mut self, target: Option<&DomNodeRef>) -> Result<bool, String> {
        let Some(top) = self.layers.last() else {
            return Ok(false);
        };
        if target.is_some_and(|node| top.element.contains(Some(node))) {
            return Ok(false);
        }
        self.dismiss_top(OverlayDismissTrigger::OutsidePointer)
    }

    pub fn top_blocks_underlying(&self) -> bool {
        self.layers.last().is_some_and(|entry| {
            entry.layer.kind == OverlayKind::Modal || entry.layer.modal_backdrop
        })
    }

    pub fn active_layers(&self) -> Vec<OverlayLayer> {
        self.layers
            .iter()
            .map(|entry| entry.layer.clone())
            .collect()
    }

    pub fn clear(&mut self) {
        while let Some(removed) = self.layers.pop() {
            Self::teardown_overlay(removed);
        }
        self.named_targets.clear();
        if let Some(root) = self.portal_root.take() {
            root.remove();
        }
    }

    fn teardown_overlay(removed: MountedOverlay) {
        removed.element.remove();
        if removed.layer.focus_trap == FocusTrapPolicy::TrapAndRestore
            && let Some(prev) = removed.previous_focus
            && let Some(html) = prev.dyn_ref::<HtmlElement>()
        {
            let _ = html.focus();
        }
    }
}

fn kind_slug(kind: OverlayKind) -> &'static str {
    match kind {
        OverlayKind::Portal => "portal",
        OverlayKind::Popover => "popover",
        OverlayKind::ContextMenu => "context_menu",
        OverlayKind::Modal => "modal",
    }
}

/// Normalize declarative `<Portal>` / `<OverlayLayer>` elements before `dom::prepare`.
pub(super) fn normalize_declarative_overlays(component: &mut Component) -> Result<(), String> {
    fn visit(node: &mut Node) -> Result<(), String> {
        if let NodeKind::Text(Value::Repeat(repeat)) = &mut node.kind {
            visit(&mut repeat.template)?;
        }
        if let NodeKind::Element {
            tag,
            attributes,
            children,
        } = &mut node.kind
        {
            if matches!(tag.as_str(), "Portal" | "OverlayLayer") {
                *tag = "div".to_owned();
                if !attributes
                    .iter()
                    .any(|attr| attr.name == "data-meari-overlay-kind")
                {
                    attributes.push(crate::domain::Attribute {
                        name: "data-meari-overlay-kind".into(),
                        value: Value::String("portal".into()),
                    });
                }
            }
            for child in children {
                visit(child)?;
            }
        }
        Ok(())
    }
    visit(&mut component.root)
}

impl WebDocument {
    pub fn mount_overlay(
        &mut self,
        layer: OverlayLayer,
        content: &Component,
        props: &std::collections::BTreeMap<String, Value>,
        anchor_pos: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), String> {
        let mut bound = crate::application::binding::bind(content, props)?;
        normalize_declarative_overlays(&mut bound)?;
        let plan = crate::application::dom::prepare(&bound)?;
        let shell = {
            let inner = self.inner.borrow();
            if inner.closed || inner.poisoned {
                return Err("Web document is closed or poisoned".into());
            }
            inner.shell.clone()
        };
        let doc = shell
            .owner_document()
            .ok_or("Web overlay document missing")?;
        let frame = super::frame::Frame::build(&doc, plan)?;
        let element: Element = frame
            .root
            .dyn_into()
            .map_err(|_| "overlay root must be an element".to_owned())?;
        let viewport = crate::infrastructure::web_host::snapshot()
            .map(|env| ViewportBounds {
                width: env.layout.width as f64,
                height: env.layout.height as f64,
            })
            .unwrap_or(ViewportBounds {
                width: 1280.0,
                height: 720.0,
            });
        self.inner
            .borrow_mut()
            .overlays
            .mount(&shell, layer, element, viewport, anchor_pos)
    }

    pub fn dismiss_overlay(&mut self, id: &str) -> Result<bool, String> {
        self.inner.borrow_mut().overlays.dismiss(id)
    }

    pub fn dismiss_top_overlay(&mut self) -> Result<bool, String> {
        self.inner
            .borrow_mut()
            .overlays
            .dismiss_top(OverlayDismissTrigger::Manual)
    }

    pub fn active_overlays(&self) -> Vec<OverlayLayer> {
        self.inner.borrow().overlays.active_layers()
    }

    pub(super) fn install_overlay_dismiss_dispatcher(&mut self) -> Result<(), String> {
        let shell = self.inner.borrow().shell.clone();
        let target: web_sys::EventTarget = shell.unchecked_into();
        {
            let weak = Rc::downgrade(&self.inner);
            self.listeners.push(Listener::capture(
                target.clone(),
                "keydown",
                move |event| {
                    let Some(owner) = weak.upgrade() else { return };
                    let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
                        return;
                    };
                    if key.key() == "Escape"
                        && let Ok(mut inner) = owner.try_borrow_mut()
                    {
                        match inner.overlays.dismiss_top(OverlayDismissTrigger::Escape) {
                            Ok(true) => event.prevent_default(),
                            Ok(false) => {}
                            Err(err) => inner.last_error = Some(err),
                        }
                    }
                },
            )?);
        }
        {
            let weak = Rc::downgrade(&self.inner);
            self.listeners
                .push(Listener::capture(target, "pointerdown", move |event| {
                    let Some(owner) = weak.upgrade() else { return };
                    if let Ok(mut inner) = owner.try_borrow_mut() {
                        let node = event.target().and_then(|t| t.dyn_into::<DomNodeRef>().ok());
                        if let Err(err) = inner.overlays.handle_outside_pointer(node.as_ref()) {
                            inner.last_error = Some(err);
                        }
                    }
                })?);
        }
        Ok(())
    }
}

impl Inner {
    pub(super) fn overlay_blocks_event(&self, event: &web_sys::Event) -> bool {
        if !self.overlays.top_blocks_underlying() {
            return false;
        }
        let target = event.target().and_then(|t| t.dyn_into::<DomNodeRef>().ok());
        let Some(top) = self.overlays.layers.last() else {
            return false;
        };
        target.is_none_or(|node| !top.element.contains(Some(&node)))
    }
}
