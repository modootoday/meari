use super::*;

fn viewport() -> Viewport {
    Viewport {
        width: 800,
        height: 600,
        dark: false,
    }
}

fn layer(id: &str, kind: OverlayKind, z_index: i32) -> OverlayLayer {
    OverlayLayer {
        id: id.into(),
        kind,
        target: PortalTarget::RootTopLayer,
        z_index,
        modal_backdrop: kind == OverlayKind::Modal,
        dismiss: match kind {
            OverlayKind::Modal => DismissPolicy::modal_default(),
            OverlayKind::Popover | OverlayKind::ContextMenu => DismissPolicy::popover_default(),
            OverlayKind::Portal => DismissPolicy::manual_only(),
        },
        focus_trap: if kind == OverlayKind::Modal {
            FocusTrapPolicy::TrapAndRestore
        } else {
            FocusTrapPolicy::None
        },
        clamp: if matches!(kind, OverlayKind::Popover | OverlayKind::ContextMenu) {
            ViewportClampPolicy::ClampEdges { margin_px: 8 }
        } else {
            ViewportClampPolicy::None
        },
        anchor_node: None,
    }
}

#[test]
fn stacks_layers_by_z_index_and_insertion_order() {
    let mut mgr = OverlayManager::new(viewport());
    mgr.open(OverlayOpenRequest {
        layer: layer("portal-a", OverlayKind::Portal, 100),
        bounds: OverlayBounds::new(10, 10, 100, 100),
        anchor: None,
        focusable_ids: vec![],
        initial_focus_id: None,
    })
    .unwrap();
    mgr.open(OverlayOpenRequest {
        layer: layer("popover-b", OverlayKind::Popover, 50),
        bounds: OverlayBounds::new(10, 10, 100, 100),
        anchor: None,
        focusable_ids: vec![],
        initial_focus_id: None,
    })
    .unwrap();
    mgr.open(OverlayOpenRequest {
        layer: layer("ctx-c", OverlayKind::ContextMenu, 100),
        bounds: OverlayBounds::new(20, 20, 120, 120),
        anchor: None,
        focusable_ids: vec![],
        initial_focus_id: None,
    })
    .unwrap();

    let order: Vec<&str> = mgr
        .stack()
        .iter_bottom_to_top()
        .map(|entry| entry.layer.id.as_str())
        .collect();
    assert_eq!(order, vec!["popover-b", "portal-a", "ctx-c"]);
    assert_eq!(mgr.stack().top().unwrap().layer.id, "ctx-c");
}

#[test]
fn clamps_popover_and_context_menu_inside_viewport_and_named_portal() {
    let mut mgr = OverlayManager::new(viewport());

    // ClampEdges near right/bottom edges keeps 8px margin.
    let ctx = mgr
        .open(OverlayOpenRequest {
            layer: layer("ctx-edge", OverlayKind::ContextMenu, 300),
            bounds: OverlayBounds::new(760, 570, 140, 100),
            anchor: None,
            focusable_ids: vec![],
            initial_focus_id: None,
        })
        .unwrap();
    assert_eq!(ctx.resolved_bounds, OverlayBounds::new(652, 492, 140, 100));

    // FlipAndShift flips above/left of anchor when overflowing.
    let mut flip_layer = layer("pop-flip", OverlayKind::Popover, 200);
    flip_layer.clamp = ViewportClampPolicy::FlipAndShift;
    let pop = mgr
        .open(OverlayOpenRequest {
            layer: flip_layer,
            bounds: OverlayBounds::new(740, 540, 120, 90),
            anchor: Some(AnchorRect::new(700, 500, 40, 40)),
            focusable_ids: vec![],
            initial_focus_id: None,
        })
        .unwrap();
    assert_eq!(pop.resolved_bounds, OverlayBounds::new(620, 410, 120, 90));

    // Named portal container clamps independently of full viewport.
    let target = PortalTarget::Named("inspector-pane".into());
    mgr.register_portal_target(target.clone(), OverlayBounds::new(400, 50, 300, 300))
        .unwrap();
    let mut scoped_layer = layer("scoped-pop", OverlayKind::Popover, 250);
    scoped_layer.target = target;
    let scoped = mgr
        .open(OverlayOpenRequest {
            layer: scoped_layer,
            bounds: OverlayBounds::new(650, 320, 100, 80),
            anchor: None,
            focusable_ids: vec![],
            initial_focus_id: None,
        })
        .unwrap();
    assert_eq!(
        scoped.resolved_bounds,
        OverlayBounds::new(592, 262, 100, 80)
    );
}

#[test]
fn escape_and_outside_click_honor_dismiss_and_modal_backdrop_policies() {
    let mut mgr = OverlayManager::new(viewport());

    let mut locked_modal = layer("locked-modal", OverlayKind::Modal, 100);
    locked_modal.dismiss = DismissPolicy::manual_only();
    mgr.open(OverlayOpenRequest {
        layer: locked_modal,
        bounds: OverlayBounds::new(200, 150, 400, 300),
        anchor: None,
        focusable_ids: vec!["confirm-btn".into()],
        initial_focus_id: None,
    })
    .unwrap();

    // Locked modal ignores Escape and blocks outside clicks.
    assert!(mgr.handle_escape().is_none());
    let (hit, dismissed) = mgr.handle_pointer_down(10, 10);
    assert_eq!(
        hit,
        OverlayHit::BlockedByBackdrop {
            modal_id: "locked-modal".into()
        }
    );
    assert!(dismissed.is_empty());

    // Open a context menu above the modal; Escape & outside click dismiss only the menu.
    mgr.open(OverlayOpenRequest {
        layer: layer("ctx", OverlayKind::ContextMenu, 200),
        bounds: OverlayBounds::new(250, 200, 120, 80),
        anchor: None,
        focusable_ids: vec![],
        initial_focus_id: None,
    })
    .unwrap();

    let (hit, dismissed) = mgr.handle_pointer_down(50, 50);
    assert_eq!(
        hit,
        OverlayHit::BlockedByBackdrop {
            modal_id: "locked-modal".into()
        }
    );
    assert_eq!(dismissed.len(), 1);
    assert_eq!(dismissed[0].id, "ctx");
    assert_eq!(dismissed[0].reason, OverlayDismissReason::OutsidePointer);
    assert_eq!(mgr.stack().len(), 1);

    // Re-open menu and dismiss via Escape.
    mgr.open(OverlayOpenRequest {
        layer: layer("ctx-2", OverlayKind::ContextMenu, 200),
        bounds: OverlayBounds::new(250, 200, 120, 80),
        anchor: None,
        focusable_ids: vec![],
        initial_focus_id: None,
    })
    .unwrap();
    let esc = mgr.handle_escape().unwrap();
    assert_eq!(esc.id, "ctx-2");
    assert_eq!(esc.reason, OverlayDismissReason::Escape);
}

#[test]
fn modal_focus_trap_wraps_tab_and_restores_previous_focus() {
    let mut mgr = OverlayManager::new(viewport());
    mgr.set_document_focus(Some("open-modal-trigger".into()))
        .unwrap();

    mgr.open(OverlayOpenRequest {
        layer: layer("settings-modal", OverlayKind::Modal, 100),
        bounds: OverlayBounds::new(150, 100, 500, 400),
        anchor: None,
        focusable_ids: vec![
            "modal-input".into(),
            "modal-cancel".into(),
            "modal-save".into(),
        ],
        initial_focus_id: None,
    })
    .unwrap();

    assert_eq!(mgr.active_focus_id(), Some("modal-input"));
    assert!(!mgr.can_focus("open-modal-trigger"));
    assert!(mgr.can_focus("modal-save"));
    assert!(mgr.set_document_focus(Some("outside-node".into())).is_err());

    assert_eq!(
        mgr.handle_tab(false),
        FocusTrapStep::MovedTo("modal-cancel".into())
    );
    assert_eq!(
        mgr.handle_tab(false),
        FocusTrapStep::MovedTo("modal-save".into())
    );
    assert_eq!(
        mgr.handle_tab(false),
        FocusTrapStep::MovedTo("modal-input".into())
    );
    assert_eq!(
        mgr.handle_tab(true),
        FocusTrapStep::MovedTo("modal-save".into())
    );

    let closed = mgr.handle_escape().unwrap();
    assert_eq!(
        closed.restore_focus_id.as_deref(),
        Some("open-modal-trigger")
    );
    assert_eq!(mgr.active_focus_id(), Some("open-modal-trigger"));
    assert!(mgr.can_focus("outside-node"));
}
