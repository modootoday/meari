//! End-to-end Wave C studio integration tests: multi-window, native menus, overlays +
//! z-index hit-testing, 20k VirtualList in SplitPane with inline CustomPaintSurface,
//! custom hooks/useEffect/forwardRef, @container + backdrop-filter + TimelineClock, and
//! two-host Native+Web synchronized HMR.

#[path = "studio_e2e/effects_hmr.rs"]
mod effects_hmr;
#[path = "studio_e2e/hosts.rs"]
mod hosts;

use anyrender::PaintScene;
use blitz_dom::{Document, EventDriver, EventHandler, NodeId};
use blitz_paint::{
    CustomPaintCallback, CustomPaintCommand,
    custom_paint::{Affine, Rect, peniko},
};
use blitz_traits::events::{
    BlitzPointerEvent, BlitzPointerId, DomEvent, DomEventData, EventState, MouseEventButton,
    MouseEventButtons, PointerCoords, PointerDetails, UiEvent,
};
use hosts::StudioWindows;
use keyboard_types::Modifiers;
use meari::{
    application::{
        Language,
        state_program::{EffectLifecycleEvent, StateProgram},
    },
    domain::{
        effects::EffectCleanupKind,
        interaction_events::CursorKind,
        virtual_list::{
            SplitPaneOrientation, SplitPaneSpec, VirtualListRowHeight, VirtualListSpec,
        },
    },
};
use meari_native::{
    application::{
        Renderer, markup,
        overlays::{
            AnchorRect, DismissPolicy, FocusTrapPolicy, OverlayBounds, OverlayKind, OverlayLayer,
            OverlayManager, OverlayOpenRequest, PortalTarget, ViewportClampPolicy,
        },
        virtual_list::VirtualList,
    },
    domain::{
        Viewport,
        widgets::{Session, split_pane::SplitPane},
    },
    infrastructure::document::{
        InteractiveDocument, InteractiveEvent,
        virtual_list::{VirtualListDomConfig, apply_split_pane_layout, apply_split_pane_outcome},
    },
};
use meari_platform::{
    MenuEvent, MenuItemKind, MenuItemSpec, MenuSpec, MultiWindowEvent, MultiWindowPort,
    NativeMenuPort, SecondaryWindowDescriptor, WindowOwnership, adapter::menu::HeadlessNativeMenu,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Instant,
};

fn build_doc(tsx: &str, css: &str, width: u32, height: u32) -> InteractiveDocument {
    let component = meari::parse(tsx, Language::Tsx).unwrap();
    InteractiveDocument::new(
        component,
        css,
        Viewport {
            width,
            height,
            dark: false,
        },
    )
    .unwrap()
}

fn ptr(x: f32, y: f32, button: MouseEventButton, buttons: MouseEventButtons) -> BlitzPointerEvent {
    BlitzPointerEvent {
        id: BlitzPointerId::Mouse,
        is_primary: true,
        coords: PointerCoords {
            page_x: x,
            page_y: y,
            screen_x: x,
            screen_y: y,
            client_x: x,
            client_y: y,
        },
        button,
        buttons,
        mods: Modifiers::empty(),
        details: PointerDetails::default(),
        element: Default::default(),
        active_pointers: Default::default(),
    }
}

struct CtxRecorder(Rc<RefCell<Vec<NodeId>>>);
impl EventHandler for CtxRecorder {
    fn handle_event(
        &mut self,
        _: &[NodeId],
        event: &mut DomEvent,
        _: &mut dyn Document,
        _: &mut EventState,
    ) {
        if let DomEventData::ContextMenu(_) = &event.data {
            self.0.borrow_mut().push(event.target);
        }
    }
}

fn overlay_req(
    id: &str,
    kind: OverlayKind,
    z_index: i32,
    bounds: OverlayBounds,
    anchor: Option<AnchorRect>,
) -> OverlayOpenRequest {
    OverlayOpenRequest {
        layer: OverlayLayer {
            id: id.into(),
            kind,
            target: PortalTarget::RootTopLayer,
            z_index,
            modal_backdrop: false,
            dismiss: DismissPolicy::popover_default(),
            focus_trap: FocusTrapPolicy::None,
            clamp: ViewportClampPolicy::ClampEdges { margin_px: 8 },
            anchor_node: None,
        },
        bounds,
        anchor,
        focusable_ids: vec![],
        initial_focus_id: None,
    }
}

#[test]
fn studio_multi_window_native_menu_overlays_and_z_index_context_menu() {
    let mut windows = StudioWindows::new(1);
    let insp = windows
        .create_window(&SecondaryWindowDescriptor {
            title: "Inspector".into(),
            width: 420,
            height: 600,
            resizable: true,
            ownership: WindowOwnership::OwnedBy(1),
        })
        .unwrap();
    windows.focus_window(insp).unwrap();
    assert_eq!(
        windows.list_windows().unwrap(),
        vec![
            (1, WindowOwnership::Root),
            (insp, WindowOwnership::OwnedBy(1))
        ]
    );

    let mut menu = HeadlessNativeMenu::new();
    let item = |id: &str, label: &str, kind: MenuItemKind| MenuItemSpec {
        id: id.into(),
        label: label.into(),
        kind,
        enabled: true,
        accelerator: None,
    };
    menu.set_menubar(
        1,
        &MenuSpec {
            id: "studio.bar".into(),
            items: vec![item(
                "view.insp",
                "Inspector",
                MenuItemKind::Checkbox { checked: false },
            )],
        },
    )
    .unwrap();
    menu.show_context_menu(
        insp,
        240,
        180,
        &MenuSpec {
            id: "studio.ctx".into(),
            items: vec![item("ctx.inspect", "Inspect", MenuItemKind::Action)],
        },
    )
    .unwrap();
    assert_eq!(
        menu.activate_item(insp, "ctx.inspect").unwrap().item_id,
        "ctx.inspect"
    );
    assert_eq!(
        menu.poll_menu_event().unwrap(),
        Some(MenuEvent {
            menu_id: "studio.ctx".into(),
            item_id: "ctx.inspect".into(),
            window_id: Some(insp),
            checked: None,
        })
    );

    let mut overlays = OverlayManager::new(Viewport {
        width: 800,
        height: 600,
        dark: false,
    });
    overlays
        .open(overlay_req(
            "pop",
            OverlayKind::Popover,
            20,
            OverlayBounds::new(100, 100, 200, 160),
            Some(AnchorRect::new(80, 80, 40, 20)),
        ))
        .unwrap();
    overlays
        .open(overlay_req(
            "ctx",
            OverlayKind::ContextMenu,
            40,
            OverlayBounds::new(740, 540, 140, 100),
            None,
        ))
        .unwrap();
    assert_eq!(overlays.stack().top().unwrap().layer.id, "ctx");
    assert_eq!(
        overlays.stack().top().unwrap().resolved_bounds,
        OverlayBounds::new(652, 492, 140, 100)
    );
    overlays.handle_escape();
    assert_eq!(overlays.stack().top().unwrap().layer.id, "pop");

    let tsx = r#"export function Stage() { return <div id="stage"><div id="base">B</div><div id="pop">P</div><div id="ctx">C</div></div>; }"#;
    let css = "body{margin:0}#stage{position:relative;width:400px;height:300px}#base{position:absolute;left:20px;top:20px;width:200px;height:200px;z-index:2}#pop{position:absolute;left:40px;top:40px;width:140px;height:120px;z-index:20}#ctx{position:fixed;left:60px;top:60px;width:100px;height:80px;z-index:40}";
    let mut doc = build_doc(tsx, css, 400, 300);
    doc.renderer
        .layout(
            &Viewport {
                width: 400,
                height: 300,
                dark: false,
            },
            0.0,
        )
        .unwrap();
    let ctx_node = doc.renderer.document.get_element_by_id("ctx").unwrap();
    assert_eq!(
        doc.renderer.document.hit(90.0, 90.0).unwrap().node_id,
        ctx_node
    );

    let targets = Rc::new(RefCell::new(Vec::new()));
    let mut driver = EventDriver::new(&mut doc.renderer.document, CtxRecorder(Rc::clone(&targets)));
    driver.handle_ui_event(UiEvent::PointerDown(ptr(
        90.0,
        90.0,
        MouseEventButton::Secondary,
        MouseEventButtons::Secondary,
    )));
    driver.handle_ui_event(UiEvent::PointerUp(ptr(
        90.0,
        90.0,
        MouseEventButton::Secondary,
        MouseEventButtons::None,
    )));
    assert_eq!(targets.borrow().as_slice(), &[ctx_node]);

    windows.close_window(1).unwrap();
    assert!(windows.list_windows().unwrap().is_empty());
    assert!(
        windows
            .events
            .contains(&MultiWindowEvent::Closed { window_id: insp })
    );
}

#[cfg(feature = "window")]
#[test]
fn studio_multi_window_registry_uses_window_stamp_isolation() {
    use meari::domain::Value;
    use meari_native::infrastructure::window::MultiWindowRegistry;

    let mut reg = MultiWindowRegistry::new();
    let root_id = reg
        .create_window(&SecondaryWindowDescriptor {
            title: "Studio".into(),
            width: 1200,
            height: 800,
            resizable: true,
            ownership: WindowOwnership::Root,
        })
        .unwrap();
    let root_stamp = reg.stamp_for(root_id).unwrap();
    let tool = reg
        .create_window(&SecondaryWindowDescriptor {
            title: "Inspector".into(),
            width: 360,
            height: 600,
            resizable: true,
            ownership: WindowOwnership::OwnedBy(root_id),
        })
        .unwrap();
    let tool_stamp = reg.stamp_for(tool).unwrap();
    reg.write_state(
        root_stamp,
        "panel".into(),
        Value::String("inspector".into()),
    )
    .unwrap();
    assert_eq!(
        reg.read_state(tool_stamp, "panel").unwrap(),
        Some(Value::String("inspector".into()))
    );
    reg.close_window(root_id).unwrap();
    assert!(reg.validate_stamp(tool_stamp).is_err());
}

struct InlinePlotSurface(Arc<AtomicU8>);
impl CustomPaintCallback for InlinePlotSurface {
    fn paint(&self, scene: &mut impl PaintScene, _: &CustomPaintCommand) {
        let color = if self.0.load(Ordering::SeqCst) == 0 {
            peniko::Color::from_rgb8(16, 185, 129)
        } else {
            peniko::Color::from_rgb8(245, 158, 11)
        };
        scene.fill(
            peniko::Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &Rect::new(4.0, 4.0, 44.0, 44.0),
        );
    }
}

#[test]
fn studio_virtual_list_in_split_pane_with_inline_custom_paint_surface() {
    let tsx = r#"export function Workspace() { return <div id="split" className="split"><div id="primary" className="primary"><div id="scroller" className="scroller" tabIndex="0"></div></div><div id="divider" className="divider"></div><div id="secondary" className="secondary"><canvas id="plot" width="120" height="120"></canvas></div></div>; }"#;
    let css = "body{margin:0;background:#fff}.split{display:flex;flex-direction:row;width:608px;height:480px}.primary{width:300px;height:480px;flex-shrink:0}.scroller{position:relative;width:100%;height:480px;overflow-y:auto}.divider{width:8px;height:480px;flex-shrink:0}.secondary{width:300px;height:480px;flex-shrink:0}";
    let vp = Viewport {
        width: 620,
        height: 500,
        dark: false,
    };
    let mut doc = build_doc(tsx, css, vp.width, vp.height);

    let mode = Arc::new(AtomicU8::new(0));
    doc.renderer.register_custom_surface_for_element(
        7,
        "plot",
        InlinePlotSurface(Arc::clone(&mode)),
    );
    let mut list = VirtualList::new(VirtualListSpec {
        item_count: 20_000,
        row_height: VirtualListRowHeight::Fixed(24),
        overscan: 4,
        viewport_height_px: 480,
    })
    .unwrap();
    let mut proj = doc
        .mount_virtual_list("scroller", &list, VirtualListDomConfig::default())
        .unwrap();

    let primary_node = doc.renderer.document.get_element_by_id("primary").unwrap();
    let divider_node = doc.renderer.document.get_element_by_id("divider").unwrap();
    let secondary_node = doc
        .renderer
        .document
        .get_element_by_id("secondary")
        .unwrap();
    let pane = Rc::new(RefCell::new(
        SplitPane::with_divider_thickness(
            SplitPaneSpec {
                orientation: SplitPaneOrientation::Horizontal,
                min_primary_px: 120,
                min_secondary_px: 150,
                initial_ratio_bp: 5_000,
            },
            608,
            8,
        )
        .unwrap(),
    ));
    let pane_ref = Rc::clone(&pane);
    doc.add_target_interactive_handler("divider", move |event, ctx| {
        if let InteractiveEvent::Pointer(data) = event {
            let outcome = pane_ref.borrow_mut().handle_pointer_event(data);
            apply_split_pane_outcome(ctx, divider_node, outcome);
            if outcome.dragging {
                ctx.prevent_default();
            }
        }
    });

    doc.renderer.layout(&vp, 0.0).unwrap();
    assert!(proj.mounted_count() < 100);

    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerDown(ptr(
            304.0,
            120.0,
            MouseEventButton::Main,
            MouseEventButtons::Primary,
        )),
    );
    assert_eq!(doc.pointer_capture_target(1), Some(divider_node));
    assert_eq!(doc.cursor(), CursorKind::ColResize);
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerMove(ptr(
            444.0,
            120.0,
            MouseEventButton::Main,
            MouseEventButtons::Primary,
        )),
    );
    Document::handle_ui_event(
        &mut doc,
        UiEvent::PointerUp(ptr(
            444.0,
            120.0,
            MouseEventButton::Main,
            MouseEventButtons::None,
        )),
    );
    assert_eq!(doc.pointer_capture_target(1), None);
    {
        let p = pane.borrow();
        assert_eq!((p.primary_px(), p.secondary_px()), (440, 160));
        apply_split_pane_layout(
            &mut doc.renderer.document,
            p.orientation(),
            primary_node,
            secondary_node,
            p.primary_px(),
            p.secondary_px(),
        );
    }
    doc.renderer.layout(&vp, 0.0).unwrap();
    assert_eq!(doc.renderer.bounds("primary").unwrap().width, 440.0);
    assert_eq!(doc.renderer.bounds("secondary").unwrap().width, 160.0);

    let px0 = doc.renderer.rasterize_custom_surface_update(&vp).unwrap();
    let idx0 = ((20 * vp.width + 468) * 4) as usize;
    assert_eq!(&px0[idx0..idx0 + 4], &[16, 185, 129, 255]);
    mode.store(1, Ordering::SeqCst);
    doc.renderer.invalidate_custom_surface(7);
    let px1 = doc.renderer.rasterize_custom_surface_update(&vp).unwrap();
    assert_eq!(&px1[idx0..idx0 + 4], &[245, 158, 11, 255]);

    for offset in [48_000u64, 240_000, 479_520, 1_200, 0] {
        let start = Instant::now();
        list.scroll_to(offset);
        let stats = proj.reconcile(&mut doc.renderer.document, &list).unwrap();
        proj.apply_scroll_to_document(&mut doc.renderer.document, &list);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        assert!(stats.mounted_rows < 100);
        assert!(ms < 2.0, "scroll jump {ms:.3}ms");
    }
}

#[test]
fn studio_custom_hook_use_effect_cleanup_and_forward_ref() {
    let source = r#"
"use client";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState } from "react";
function useSelectionSync(initial: number) {
  const [selected, setSelected] = useState(initial);
  const [effectState, setEffectState] = useState("idle");
  useEffect(() => { setEffectState("synced"); return () => { setEffectState("cleaned"); }; }, [selected]);
  const label = useMemo(() => `Row #${selected}`, [selected]);
  const advance = useCallback(() => setSelected(v => v + 1), []);
  return { selected, effectState, label, advance };
}
const InspectorHost = forwardRef((props, ref) => {
  useImperativeHandle(ref, () => ({ focusInspector: () => {}, clearSelection: () => {} }), []);
  return <div className="host" data-target={props.target}>{props.label}</div>;
});
type Props = {};
export function StudioHookApp(props: Props) {
  const hostRef = useRef(null);
  const { effectState, label, advance } = useSelectionSync(10);
  return <div><InspectorHost ref={hostRef} target="layers" label={label} /><span data-effect={effectState}>{effectState}</span><button onClick={advance}>Next</button></div>;
}
"#;
    let component = meari::parse(source, Language::Tsx).unwrap();
    let mut program = StateProgram::mount(component, "studio-hooks".into(), 1).unwrap();
    let p0 = program.project().unwrap();
    let out0 = markup::build(
        &p0.component,
        &Session::from_tree(&p0.component.root).unwrap(),
    )
    .unwrap();
    assert!(out0.html.contains("Row #10") && out0.html.contains("data-effect=\"synced\""));
    assert_eq!(
        out0.forward_refs["hostRef"].methods,
        vec!["focusInspector".to_owned(), "clearSelection".to_owned()]
    );

    let p1 = program.dispatch(&p0.events["0/2"]).unwrap();
    assert_eq!(
        p1.effect_history,
        vec![
            EffectLifecycleEvent::Mount("effect_0".into()),
            EffectLifecycleEvent::Run("effect_0".into()),
            EffectLifecycleEvent::Cleanup(
                "effect_0".into(),
                EffectCleanupKind::Callback("setEffectState".into())
            ),
            EffectLifecycleEvent::Run("effect_0".into()),
        ]
    );
    let out1 = markup::build(
        &p1.component,
        &Session::from_tree(&p1.component.root).unwrap(),
    )
    .unwrap();
    assert!(out1.html.contains("Row #11"));
    program.unmount().unwrap();
    assert_eq!(
        program.scheduler().history().last(),
        Some(&EffectLifecycleEvent::Unmount(
            "effect_0".into(),
            EffectCleanupKind::Callback("setEffectState".into())
        ))
    );
}
