use super::*;

#[test]
fn secondary_windows_are_window_stamp_isolated_and_share_app_state() {
    let mut registry = MultiWindowRegistry::new();
    let root_stamp = WindowStamp {
        owner: 1,
        epoch: 1,
        surface: 1,
    };
    registry
        .register_root(1, "Main".into(), 1024, 768, root_stamp)
        .unwrap();

    let child_id = registry
        .create_window(&SecondaryWindowDescriptor {
            title: "Inspector".into(),
            width: 420,
            height: 640,
            resizable: true,
            ownership: WindowOwnership::OwnedBy(1),
        })
        .unwrap();
    let child_stamp = registry.stamp_for(child_id).unwrap();
    assert_ne!(child_stamp.owner(), root_stamp.owner());

    // Root writes shared state; secondary window reads and updates it under its own WindowStamp.
    let rev1 = registry
        .write_state(root_stamp, "theme".into(), Value::String("dark".into()))
        .unwrap();
    assert_eq!(rev1, 1);
    assert_eq!(
        registry.read_state(child_stamp, "theme").unwrap(),
        Some(Value::String("dark".into()))
    );

    let rev2 = registry
        .write_state(child_stamp, "inspector_open".into(), Value::Bool(true))
        .unwrap();
    assert_eq!(rev2, 2);
    assert_eq!(
        registry.read_state(root_stamp, "inspector_open").unwrap(),
        Some(Value::Bool(true))
    );

    // Advancing the surface generation invalidates the previous WindowStamp.
    let next_child_stamp = registry.advance_surface(child_id).unwrap();
    assert!(
        registry
            .write_state(child_stamp, "x".into(), Value::Bool(false))
            .is_err()
    );
    assert!(registry.read_state(next_child_stamp, "theme").is_ok());
}

#[test]
fn closing_owner_cascades_to_owned_secondary_windows_and_emits_lifecycle_events() {
    let mut registry = MultiWindowRegistry::new();
    let root_stamp = WindowStamp {
        owner: 10,
        epoch: 1,
        surface: 1,
    };
    registry
        .register_root(10, "Root".into(), 800, 600, root_stamp)
        .unwrap();

    let tool_id = registry
        .create_window(&SecondaryWindowDescriptor {
            title: "Palette".into(),
            width: 300,
            height: 500,
            resizable: false,
            ownership: WindowOwnership::OwnedBy(10),
        })
        .unwrap();
    let detached_id = registry
        .create_window(&SecondaryWindowDescriptor {
            title: "Detached".into(),
            width: 600,
            height: 400,
            resizable: true,
            ownership: WindowOwnership::Root,
        })
        .unwrap();

    registry.focus_window(tool_id).unwrap();
    assert_eq!(registry.focused_window(), Some(tool_id));

    assert_eq!(
        registry.list_windows().unwrap(),
        vec![
            (10, WindowOwnership::Root),
            (tool_id, WindowOwnership::OwnedBy(10)),
            (detached_id, WindowOwnership::Root),
        ]
    );

    let tool_stamp = registry.stamp_for(tool_id).unwrap();
    registry.close_window(10).unwrap();

    // Owned child closed alongside owner; detached root window remains open.
    assert_eq!(
        registry.list_windows().unwrap(),
        vec![(detached_id, WindowOwnership::Root)]
    );
    assert!(registry.validate_stamp(tool_stamp).is_err());
    assert!(registry.validate_stamp(root_stamp).is_err());

    let mut events = Vec::new();
    while let Some(ev) = registry.poll_event() {
        events.push(ev);
    }
    assert!(events.contains(&MultiWindowEvent::Focused { window_id: tool_id }));
    assert!(events.contains(&MultiWindowEvent::Closed { window_id: tool_id }));
    assert!(events.contains(&MultiWindowEvent::Closed { window_id: 10 }));
    assert!(!events.contains(&MultiWindowEvent::Closed {
        window_id: detached_id
    }));
}

#[test]
fn rejects_invalid_descriptors_and_missing_owners() {
    let mut registry = MultiWindowRegistry::new();
    assert!(
        registry
            .create_window(&SecondaryWindowDescriptor {
                title: "   ".into(),
                width: 400,
                height: 300,
                resizable: true,
                ownership: WindowOwnership::Root,
            })
            .is_err()
    );
    assert!(
        registry
            .create_window(&SecondaryWindowDescriptor {
                title: "Empty".into(),
                width: 0,
                height: 300,
                resizable: true,
                ownership: WindowOwnership::Root,
            })
            .is_err()
    );
    assert!(
        registry
            .create_window(&SecondaryWindowDescriptor {
                title: "Orphan".into(),
                width: 400,
                height: 300,
                resizable: true,
                ownership: WindowOwnership::OwnedBy(999),
            })
            .is_err()
    );
}

#[test]
fn driver_attaches_secondary_window_isolated_by_window_stamp_sharing_app_state() {
    use super::super::{NativeWindowDriver, driver};
    use crate::{
        application::WindowOptions,
        domain::Viewport,
        infrastructure::{document::InteractiveDocument, native_host::*},
    };
    use blitz_shell::{BlitzApplication, BlitzShellProxy};
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{Arc, atomic::AtomicUsize},
    };

    #[derive(Debug)]
    struct NoopProxy(Arc<AtomicUsize>);
    impl winit::event_loop::EventLoopProxyProvider for NoopProxy {
        fn wake_up(&self) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    struct NoopHost;
    impl NativeWindowHost for NoopHost {
        type Error = std::io::Error;
        type CloseCheckpoint = ();
        fn admit_callback(
            &mut self,
            _: &HostStamp,
            _: &meari::application::host_callbacks::PendingCallback,
        ) -> IntentAdmission<Self::Error> {
            IntentAdmission::Accepted
        }
        fn after_dispatch(&mut self, _: HostTurn) -> Result<HostEffects, Self::Error> {
            Ok(HostEffects::default())
        }
        fn close(&mut self, _: CloseRequest<()>) -> CloseDecision<(), Self::Error> {
            CloseDecision::HostCleanupComplete { checkpoint: () }
        }
    }

    fn doc_handle(tag: &str) -> NativeDocumentHandle {
        let src = format!(
            "type Props={{}};export function App(props:Props){{return <main>{tag}</main>;}}"
        );
        let parsed = meari::parse(&src, meari::application::Language::Tsx).unwrap();
        NativeDocumentHandle::new(
            InteractiveDocument::new(
                parsed,
                "",
                Viewport {
                    width: 400,
                    height: 300,
                    dark: false,
                },
            )
            .unwrap(),
            1,
        )
        .unwrap()
    }

    let root_doc = doc_handle("Root");
    let root_id = root_doc.id();
    let root_runtime = Rc::new(RefCell::new(NativeHostRuntime::new(
        root_doc.clone(),
        NoopHost,
    )));
    let (proxy, events) = BlitzShellProxy::new(winit::event_loop::EventLoopProxy::new(Arc::new(
        NoopProxy(Arc::new(AtomicUsize::new(0))),
    )));
    let mut inner = BlitzApplication::new(proxy, events);
    let wake = driver::configure_shell(&mut inner, &root_doc, WindowOptions::default()).unwrap();
    let port = window_port::port(root_runtime.clone()).unwrap();
    let mut driver = NativeWindowDriver::from_shell(inner, wake, port);

    let secondary_doc = doc_handle("Inspector");
    let secondary_runtime = Rc::new(RefCell::new(NativeHostRuntime::new(
        secondary_doc,
        NoopHost,
    )));
    let (secondary_id, secondary_stamp) = driver
        .open_secondary_window(
            secondary_runtime,
            &SecondaryWindowDescriptor {
                title: "Inspector".into(),
                width: 320,
                height: 480,
                resizable: true,
                ownership: WindowOwnership::OwnedBy(root_id),
            },
        )
        .unwrap();

    assert_ne!(secondary_id, root_id);
    assert_eq!(secondary_stamp.owner(), secondary_id);
    assert_eq!(driver.application.inner.pending_windows.len(), 2);

    let root_stamp = driver.multi_window().stamp_for(root_id).unwrap();
    driver
        .multi_window()
        .write_state(root_stamp, "counter".into(), Value::String("42".into()))
        .unwrap();
    assert_eq!(
        driver
            .multi_window()
            .read_state(secondary_stamp, "counter")
            .unwrap(),
        Some(Value::String("42".into()))
    );

    // Pre-surface cleanup of one host drops only its pending window, keeping the root entry.
    driver.application.drop_pending_window(secondary_id);
    assert_eq!(driver.application.inner.pending_windows.len(), 1);
    assert_eq!(
        driver.application.inner.pending_windows[0]
            .renderer_mut()
            .host_id(),
        Some(root_id)
    );
}
