use super::*;
#[test]
fn initial_real_events_publish_once_only_after_same_window_ready() {
    let window = WindowId::from_raw(7);
    let mut activity = InputActivity::new(1);
    activity
        .record_pending(
            window,
            WindowInputKind::FocusGained,
            Duration::from_millis(1),
        )
        .unwrap();
    activity
        .record_pending(
            window,
            WindowInputKind::PointerEntered,
            Duration::from_millis(2),
        )
        .unwrap();
    activity
        .record_pending(
            window,
            WindowInputKind::PointerMotion,
            Duration::from_millis(3),
        )
        .unwrap();
    assert_eq!(activity.latest(scope(1)).unwrap(), None);
    activity.invalidate(ActionError::NotReady);
    assert!(activity.publish_initial(scope(1), window).unwrap());
    let original = activity.latest(scope(1)).unwrap().unwrap();
    assert_eq!(original.sequence, 3);
    assert_eq!(original.observed_at, Duration::from_millis(3));
    assert_eq!(original.focused, Some(true));
    assert_eq!(original.pointer_inside, Some(true));
    assert!(!activity.publish_initial(scope(1), window).unwrap());
    assert_eq!(activity.latest(scope(1)).unwrap(), Some(original));
    activity
        .record(scope(1), WindowInputKind::Key, Duration::from_millis(4))
        .unwrap();
    assert_eq!(activity.latest(scope(1)).unwrap().unwrap().sequence, 4);
    assert_eq!(
        activity.latest(scope(1)).unwrap().unwrap().focused,
        Some(true)
    );
}
#[test]
fn initial_facts_do_not_cross_foreign_host_or_replaced_window() {
    let first = WindowId::from_raw(7);
    let second = WindowId::from_raw(8);
    let mut activity = InputActivity::new(1);
    activity
        .record_pending(first, WindowInputKind::FocusGained, Duration::ZERO)
        .unwrap();
    assert_eq!(
        activity.record_pending(second, WindowInputKind::PointerEntered, Duration::ZERO),
        Err(ActionError::StaleWindow)
    );
    let mut foreign = scope(1);
    foreign.host = 2;
    assert_eq!(
        activity.publish_initial(foreign, first),
        Err(ActionError::ForeignHost)
    );
    assert_eq!(
        activity.publish_initial(scope(2), second),
        Err(ActionError::StaleWindow)
    );
    assert_eq!(activity.latest(scope(2)).unwrap(), None);
    assert_eq!(
        activity.record_pending(first, WindowInputKind::Key, Duration::ZERO),
        Err(ActionError::NotReady)
    );
}
#[test]
fn suspend_and_close_discard_initial_facts_without_resume_inheritance() {
    let window = WindowId::from_raw(7);
    let mut activity = InputActivity::new(1);
    activity
        .record_pending(window, WindowInputKind::FocusGained, Duration::ZERO)
        .unwrap();
    activity.retire();
    assert!(!activity.publish_initial(scope(2), window).unwrap());
    assert_eq!(
        activity.record_pending(window, WindowInputKind::PointerEntered, Duration::ZERO),
        Err(ActionError::NotReady)
    );
    activity
        .record(scope(2), WindowInputKind::PointerMotion, Duration::ZERO)
        .unwrap();
    let actual = activity.latest(scope(2)).unwrap().unwrap();
    assert_eq!(actual.focused, None);
    assert_eq!(actual.pointer_inside, None);
    let mut closing = InputActivity::new(1);
    closing
        .record_pending(window, WindowInputKind::FocusGained, Duration::ZERO)
        .unwrap();
    closing.invalidate(ActionError::Closed);
    assert_eq!(
        closing.publish_initial(scope(1), window),
        Err(ActionError::Closed)
    );
    assert_eq!(closing.latest(scope(1)), Err(ActionError::Closed));
}
#[test]
fn pending_counter_and_time_errors_do_not_replace_original_event() {
    let window = WindowId::from_raw(7);
    let mut activity = InputActivity::new(1);
    activity
        .record_pending(window, WindowInputKind::FocusGained, Duration::from_secs(1))
        .unwrap();
    assert_eq!(
        activity.record_pending(window, WindowInputKind::FocusLost, Duration::ZERO),
        Err(ActionError::StaleObservation)
    );
    activity.sequence = u64::MAX;
    assert_eq!(
        activity.record_pending(window, WindowInputKind::FocusLost, Duration::from_secs(2)),
        Err(ActionError::CounterExhausted)
    );
    assert!(activity.publish_initial(scope(1), window).unwrap());
    let original = activity.latest(scope(1)).unwrap().unwrap();
    assert_eq!(original.sequence, 1);
    assert_eq!(original.focused, Some(true));
    assert_eq!(original.observed_at, Duration::from_secs(1));
}
use crate::domain::window_lifecycle::WindowStamp;
fn scope(surface: u64) -> ActionScope {
    ActionScope {
        host: 1,
        window: WindowStamp {
            owner: 2,
            epoch: 1,
            surface,
        },
    }
}
#[test]
fn actual_event_mapping_does_not_manufacture_activity_for_render_or_close() {
    assert_eq!(
        kind(&WindowEvent::Focused(true)),
        Some(WindowInputKind::FocusGained)
    );
    assert_eq!(
        kind(&WindowEvent::Focused(false)),
        Some(WindowInputKind::FocusLost)
    );
    assert_eq!(kind(&WindowEvent::RedrawRequested), None);
    assert_eq!(kind(&WindowEvent::CloseRequested), None);
}
#[test]
fn coalesced_activity_retains_focus_inside_and_monotonic_sequence() {
    let mut activity = InputActivity::new(1);
    assert_eq!(activity.latest(scope(1)).unwrap(), None);
    for (index, kind) in [
        WindowInputKind::FocusGained,
        WindowInputKind::PointerEntered,
        WindowInputKind::PointerMotion,
        WindowInputKind::FocusLost,
        WindowInputKind::PointerLeft,
        WindowInputKind::Key,
    ]
    .into_iter()
    .enumerate()
    {
        activity
            .record(scope(1), kind, Duration::from_millis(index as u64))
            .unwrap();
    }
    let latest = activity.latest(scope(1)).unwrap().unwrap();
    assert_eq!(latest.sequence, 6);
    assert_eq!(latest.kind, WindowInputKind::Key);
    assert_eq!(latest.focused, Some(false));
    assert_eq!(latest.pointer_inside, Some(false));
    assert_eq!(activity.latest(scope(1)).unwrap(), Some(latest));
}
#[test]
fn activity_scope_replacement_does_not_reuse_original_metadata() {
    let mut activity = InputActivity::new(1);
    activity
        .record(scope(1), WindowInputKind::FocusGained, Duration::ZERO)
        .unwrap();
    assert_eq!(activity.latest(scope(2)), Err(ActionError::StaleWindow));
    let mut foreign = scope(1);
    foreign.host = 2;
    assert_eq!(
        activity.record(foreign, WindowInputKind::Key, Duration::ZERO),
        Err(ActionError::ForeignHost)
    );
    activity
        .record(scope(2), WindowInputKind::PointerMotion, Duration::ZERO)
        .unwrap();
    let latest = activity.latest(scope(2)).unwrap().unwrap();
    assert_eq!(latest.sequence, 2);
    assert_eq!(latest.focused, None);
    assert_eq!(latest.pointer_inside, None);
    assert_eq!(activity.latest(scope(1)), Err(ActionError::StaleWindow));
}
#[test]
fn close_and_counter_overflow_preserve_bounded_activity_failure() {
    let mut activity = InputActivity::new(1);
    activity
        .record(scope(1), WindowInputKind::Key, Duration::from_secs(1))
        .unwrap();
    let previous = activity.latest(scope(1)).unwrap();
    assert_eq!(
        activity.record(scope(1), WindowInputKind::Key, Duration::ZERO),
        Err(ActionError::StaleObservation)
    );
    assert_eq!(activity.latest(scope(1)).unwrap(), previous);
    activity.sequence = u64::MAX;
    assert_eq!(
        activity.record(scope(1), WindowInputKind::Key, Duration::from_secs(1)),
        Err(ActionError::CounterExhausted)
    );
    assert_eq!(activity.latest(scope(1)).unwrap(), previous);
    activity.invalidate(ActionError::Closing);
    assert_eq!(
        activity.record(scope(1), WindowInputKind::Key, Duration::from_secs(2)),
        Err(ActionError::Closing)
    );
    assert_eq!(activity.latest(scope(1)), Err(ActionError::Closing));
}

#[test]
fn shortcut_and_multichar_key_translation_handles_layouts_altgr_and_composition() {
    use keyboard_types::{Key, NamedKey};
    use winit::keyboard::{
        Key as WinitKey, KeyCode, ModifiersState, NamedKey as WinitNamed, PhysicalKey,
    };

    // Korean 2-bulsik / shifted / CapsLock normalization for Ctrl+A/C/V/X
    assert_eq!(
        editing::resolve_key_parts(
            &WinitKey::Character("ㅁ".into()),
            &PhysicalKey::Code(KeyCode::KeyA),
            Some("ㅁ"),
            ModifiersState::CONTROL,
            false,
        ),
        Key::Character("a".into())
    );
    assert_eq!(
        editing::resolve_key_parts(
            &WinitKey::Character("V".into()),
            &PhysicalKey::Code(KeyCode::KeyV),
            Some("\u{16}"),
            ModifiersState::CONTROL | ModifiersState::SHIFT,
            false,
        ),
        Key::Character("v".into())
    );
    // AltGr (Ctrl+Alt) must not be hijacked as a Ctrl shortcut.
    assert_eq!(
        editing::resolve_key_parts(
            &WinitKey::Character("á".into()),
            &PhysicalKey::Code(KeyCode::KeyA),
            Some("á"),
            ModifiersState::CONTROL | ModifiersState::ALT,
            false,
        ),
        Key::Character("á".into())
    );
    // Printable multi-char text promotes cleanly when not composing; control text does not.
    assert_eq!(
        editing::resolve_key_parts(
            &WinitKey::Unidentified(winit::keyboard::NativeKey::Unidentified),
            &PhysicalKey::Code(KeyCode::KeyA),
            Some("한글"),
            ModifiersState::empty(),
            false,
        ),
        Key::Character("한글".into())
    );
    assert_eq!(
        editing::resolve_key_parts(
            &WinitKey::Named(WinitNamed::Backspace),
            &PhysicalKey::Code(KeyCode::Backspace),
            Some("\u{8}"),
            ModifiersState::empty(),
            false,
        ),
        Key::Named(NamedKey::Backspace)
    );
}

#[test]
fn cursor_kind_maps_every_domain_variant_to_winit_cursor_icon() {
    use meari::domain::interaction_events::CursorKind;
    use winit::cursor::CursorIcon;

    let cases = [
        (CursorKind::Auto, Some(CursorIcon::Default)),
        (CursorKind::Default, Some(CursorIcon::Default)),
        (CursorKind::Pointer, Some(CursorIcon::Pointer)),
        (CursorKind::Text, Some(CursorIcon::Text)),
        (CursorKind::Grab, Some(CursorIcon::Grab)),
        (CursorKind::Grabbing, Some(CursorIcon::Grabbing)),
        (CursorKind::Crosshair, Some(CursorIcon::Crosshair)),
        (CursorKind::Move, Some(CursorIcon::Move)),
        (CursorKind::NotAllowed, Some(CursorIcon::NotAllowed)),
        (CursorKind::Wait, Some(CursorIcon::Wait)),
        (CursorKind::Progress, Some(CursorIcon::Progress)),
        (CursorKind::Help, Some(CursorIcon::Help)),
        (CursorKind::EwResize, Some(CursorIcon::EwResize)),
        (CursorKind::NsResize, Some(CursorIcon::NsResize)),
        (CursorKind::NeswResize, Some(CursorIcon::NeswResize)),
        (CursorKind::NwseResize, Some(CursorIcon::NwseResize)),
        (CursorKind::ColResize, Some(CursorIcon::ColResize)),
        (CursorKind::RowResize, Some(CursorIcon::RowResize)),
        (CursorKind::ZoomIn, Some(CursorIcon::ZoomIn)),
        (CursorKind::ZoomOut, Some(CursorIcon::ZoomOut)),
        (CursorKind::None, None),
    ];
    for (kind, expected) in cases {
        assert_eq!(cursor::map_cursor_kind(kind), expected, "variant {kind:?}");
    }
}

#[test]
fn file_drop_state_forwards_hovered_dropped_and_cancelled_with_normalization() {
    use meari::domain::interaction_events::FileDropEvent;
    use meari_platform::{FileDropSupport, PlatformPortError};
    use std::path::{Path, PathBuf};
    use winit::{data_transfer::DataTransferId, event_loop::AsyncRequestSerial};

    struct MockDropSupport {
        enabled: bool,
    }
    impl FileDropSupport for MockDropSupport {
        fn supports_file_drop(&self) -> bool {
            self.enabled
        }
        fn normalize_dropped_path(&self, path: &Path) -> Result<PathBuf, PlatformPortError> {
            if path.as_os_str().is_empty() {
                return Err(PlatformPortError::Io("empty".into()));
            }
            Ok(PathBuf::from(format!("normalized:{}", path.display())))
        }
    }

    let enabled = MockDropSupport { enabled: true };
    let disabled = MockDropSupport { enabled: false };
    let raw_paths = vec![PathBuf::from("/tmp/a.svg"), PathBuf::from("")];
    assert_eq!(
        file_drop::normalize_dropped_paths(&raw_paths, &enabled),
        vec!["normalized:/tmp/a.svg".to_owned()]
    );
    assert!(file_drop::normalize_dropped_paths(&raw_paths, &disabled).is_empty());

    let mut state = file_drop::FileDropState::default();
    let transfer = DataTransferId::from_raw(42);
    let hover_serial = AsyncRequestSerial::get();
    state.track_fetch(transfer, hover_serial, file_drop::DropPhase::Hovered);
    assert!(state.is_active(transfer));

    let hovered = file_drop::resolve_received_paths(
        &mut state,
        transfer,
        hover_serial,
        &[PathBuf::from("/tmp/scene.svg")],
        &enabled,
    );
    assert_eq!(
        hovered,
        Some(FileDropEvent::Hovered {
            paths: vec!["normalized:/tmp/scene.svg".into()]
        })
    );
    assert_eq!(
        state.take_hovered_paths(transfer),
        Some(vec!["normalized:/tmp/scene.svg".into()])
    );

    let drop_serial = AsyncRequestSerial::get();
    state.track_fetch(transfer, drop_serial, file_drop::DropPhase::Dropped);
    let dropped = file_drop::resolve_received_paths(
        &mut state,
        transfer,
        drop_serial,
        &[PathBuf::from("/tmp/scene.svg")],
        &enabled,
    );
    assert_eq!(
        dropped,
        Some(FileDropEvent::Dropped {
            paths: vec!["normalized:/tmp/scene.svg".into()]
        })
    );
    assert!(!state.is_active(transfer));

    let cancelled_transfer = DataTransferId::from_raw(43);
    state.note_active(cancelled_transfer);
    assert!(state.cancel(cancelled_transfer));
    assert!(!state.cancel(cancelled_transfer));
}
