//! Split from the parent module to keep files under the 600-line structure limit.
use super::super::*;
use crate::infrastructure::{
    accessibility,
    native_host::{self, access},
};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, TreeUpdate};
use accesskit_xplat::{Adapter, WindowEvent as AccessibilityEvent};
use blitz_shell::BlitzShellEvent;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use winit::{event_loop::ActiveEventLoop, raw_window_handle::HasWindowHandle, window::WindowId};

const RESIZE_A11Y_THROTTLE: Duration = Duration::from_millis(80);

#[derive(Default)]
struct ResizeThrottle {
    dirty: bool,
    last_resize_at: Option<Instant>,
    last_update_at: Option<Instant>,
}

impl ResizeThrottle {
    fn note_resize(&mut self, now: Instant) {
        self.dirty = true;
        self.last_resize_at = Some(now);
    }

    fn deadline(&self) -> Option<Instant> {
        self.dirty
            .then_some(self.last_resize_at)
            .flatten()
            .map(|resize_at| resize_at + RESIZE_A11Y_THROTTLE)
    }

    fn should_defer_update(&mut self, now: Instant) -> bool {
        if let Some(resize_at) = self.last_resize_at
            && now.saturating_duration_since(resize_at) < RESIZE_A11Y_THROTTLE
        {
            self.dirty = true;
            return true;
        }
        self.last_resize_at = None;
        false
    }

    fn ready_to_flush(&self, now: Instant) -> bool {
        self.dirty
            && self
                .last_resize_at
                .is_none_or(|at| now.saturating_duration_since(at) >= RESIZE_A11Y_THROTTLE)
    }

    fn mark_updated(&mut self, now: Instant) {
        self.dirty = false;
        self.last_resize_at = None;
        self.last_update_at = Some(now);
    }

    fn clear(&mut self) {
        self.dirty = false;
        self.last_resize_at = None;
    }
}

pub(in super::super) struct WindowAccessibility {
    pub(super) adapter: Adapter,
    active: Arc<AtomicBool>,
    latest_tree: Arc<Mutex<Option<TreeUpdate>>>,
    throttle: ResizeThrottle,
}

struct SyncActivationHandler {
    window: WindowId,
    proxy: BlitzShellProxy,
    active: Arc<AtomicBool>,
    latest_tree: Arc<Mutex<Option<TreeUpdate>>>,
}

impl ActivationHandler for SyncActivationHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.active.store(true, Ordering::Release);
        let initial = self.latest_tree.lock().ok().and_then(|guard| guard.clone());
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(A11yEvent {
                window: self.window,
                event: AccessibilityEvent::InitialTreeRequested,
            }));
        initial
    }
}

struct ActionDeactivationHandler {
    window: WindowId,
    proxy: BlitzShellProxy,
    active: Arc<AtomicBool>,
}

impl ActionHandler for ActionDeactivationHandler {
    fn do_action(&mut self, request: ActionRequest) {
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(A11yEvent {
                window: self.window,
                event: AccessibilityEvent::ActionRequested(request),
            }));
    }
}

impl DeactivationHandler for ActionDeactivationHandler {
    fn deactivate_accessibility(&mut self) {
        self.active.store(false, Ordering::Release);
        self.proxy
            .send_event(BlitzShellEvent::embedder_event(A11yEvent {
                window: self.window,
                event: AccessibilityEvent::AccessibilityDeactivated,
            }));
    }
}

pub(in super::super) fn sync_adapter_window_bounds(
    adapter: &mut Adapter,
    window: &dyn winit::window::Window,
) {
    let position = window.outer_position().unwrap_or_default().cast::<f64>();
    let outer = window.outer_size().cast::<f64>();
    let inner_position = window.surface_position().cast::<f64>();
    let inner = window.surface_size().cast::<f64>();
    adapter.set_window_bounds(
        accesskit::Rect::from_origin_size((position.x, position.y), (outer.width, outer.height)),
        accesskit::Rect::from_origin_size(
            (inner_position.x, inner_position.y),
            (inner.width, inner.height),
        ),
    );
}

impl Application {
    pub(in super::super) fn refresh_host(&mut self, id: WindowId) {
        let Some(view) = self.inner.windows.get_mut(&id) else {
            return;
        };
        if view.window.surface_size().width == 0 || view.window.surface_size().height == 0 {
            return;
        }
        let result = access::with_mut(view.doc.as_mut(), |document| {
            let zoom = f64::from(document.renderer.document.get_viewport().zoom);
            let result = super::super::super::host::snapshot_with_zoom_and_theme(
                view.window.as_ref(),
                zoom,
                view.theme_override,
            )
            .and_then(|environment| document.commit_host_environment(environment));
            if let Err(error) = &result {
                document.last_error = Some(error.clone());
            }
            result
        })
        .map_err(|error| error.to_string())
        .and_then(|result| result);
        if let Err(error) = result {
            self.errors
                .lock()
                .expect("native diagnostics lock")
                .push(error);
        }
        self.observe_host_geometry(id);
    }

    // Keep lightweight parent/child geometry notices timely even when document work coalesces.
    pub(in super::super) fn observe_host_geometry(&self, id: WindowId) {
        // A separate observation after the mutable document guard has been released.
        let observation = self.inner.windows.get(&id).and_then(|view| {
            let handle = access::handle(view.doc.as_ref())?;
            let zoom = handle
                .try_with(|document| f64::from(document.renderer.document.get_viewport().zoom));
            Some((
                handle.id(),
                zoom.map_err(|error| error.to_string()).and_then(|zoom| {
                    super::super::super::host::snapshot_with_zoom_and_theme(
                        view.window.as_ref(),
                        zoom,
                        view.theme_override,
                    )
                }),
            ))
        });
        if let Some((host, environment)) = observation {
            let result = environment.and_then(|environment| {
                self.lifecycles
                    .get(&host)
                    .map_or(Ok(()), |lifecycle| lifecycle.geometry(environment))
            });
            if let Err(error) = result {
                self.report(error);
            }
        }
    }

    pub(in super::super) fn lifecycle_turn(&mut self, event_loop: &dyn ActiveEventLoop, host: u64) {
        if let Some(lifecycle) = self.lifecycles.get(&host)
            && let Err(error) = lifecycle.poll()
        {
            self.report(error);
        }
        // Completion may continue Pending, but never automatically retry a failed business/child close.
        if self.close_observation_pending(host) {
            self.observe_close(event_loop, host, native_host::CloseCause::Host, false);
        }
    }

    pub(in super::super) fn close_observation_pending(&self, host: u64) -> bool {
        self.hosts
            .get(&host)
            .is_some_and(|port| port.document().lifecycle() == native_host::HostLifecycle::Closing)
            || self
                .closes
                .get(&host)
                .is_some_and(|schedule| schedule.dirty && !schedule.failed)
    }

    pub(in super::super) fn creation_failed(&self, host: u64, error: String) {
        self.report(error);
        if let Some(lifecycle) = self.lifecycles.get(&host)
            && let Err(error) = lifecycle.failed()
        {
            self.report(error);
        }
    }

    pub(in super::super) fn resume_window(&mut self, id: WindowId) {
        let host = self
            .inner
            .windows
            .get(&id)
            .and_then(|view| access::handle(view.doc.as_ref()))
            .map(|handle| handle.id());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
            || -> Result<Option<WindowAccessibility>, String> {
                let view = self
                    .inner
                    .windows
                    .get_mut(&id)
                    .ok_or("native view disappeared")?;
                // Resolve surface size and initial layout before building the first AccessKit tree
                // so root/child bounds and window title exist when the window first becomes visible.
                view.resume();
                let title = view.window.title();
                let initial_tree = access::with_mut(view.doc.as_mut(), |document| {
                    document.renderer.document.resolve(0.0);
                    accessibility::tree_with_title(document, Some(&title))
                })
                .ok();
                // AccessKit subclasses the native window once, before its first visibility.
                // Surface suspension does not end that window's accessibility lifetime.
                let state = if self.adapters.contains_key(&id) {
                    None
                } else {
                    let handle = view
                        .window
                        .window_handle()
                        .map_err(|error| error.to_string())?;
                    let active = Arc::new(AtomicBool::new(false));
                    let latest_tree = Arc::new(Mutex::new(initial_tree));
                    let mut adapter = Adapter::with_split_handlers(
                        handle.as_raw(),
                        SyncActivationHandler {
                            window: id,
                            proxy: self.inner.proxy.clone(),
                            active: active.clone(),
                            latest_tree: latest_tree.clone(),
                        },
                        ActionDeactivationHandler {
                            window: id,
                            proxy: self.inner.proxy.clone(),
                            active: active.clone(),
                        },
                        ActionDeactivationHandler {
                            window: id,
                            proxy: self.inner.proxy.clone(),
                            active: active.clone(),
                        },
                    );
                    sync_adapter_window_bounds(&mut adapter, view.window.as_ref());
                    Some(WindowAccessibility {
                        adapter,
                        active,
                        latest_tree,
                        throttle: ResizeThrottle::default(),
                    })
                };
                view.window.set_visible(true);
                view.is_visible = true;
                view.window.request_redraw();
                Ok(state)
            },
        ))
        .unwrap_or_else(|_| {
            Err(
                "native accessibility/renderer initialization panicked; partial owner retained"
                    .into(),
            )
        });
        match result {
            Ok(state) => {
                if let Some(state) = state {
                    self.adapters.insert(id, state);
                }
                self.sync_ime_for_window(id);
                self.refresh_host(id);
                self.update_immediate(id);
            }
            Err(error) => {
                if let Some(host) = host {
                    self.creation_failed(host, error);
                } else {
                    self.report(error);
                }
            }
        }
    }

    pub(in super::super) fn note_resize_for_accessibility(&mut self, window: WindowId) {
        if let Some(state) = self.adapters.get_mut(&window) {
            state.throttle.note_resize(Instant::now());
        }
    }

    pub(in super::super) fn next_accessibility_deadline(&self) -> Option<Instant> {
        self.adapters
            .values()
            .filter_map(|state| state.throttle.deadline())
            .min()
    }

    pub(in super::super) fn flush_throttled_accessibility(&mut self) {
        let now = Instant::now();
        let ready: Vec<WindowId> = self
            .adapters
            .iter()
            .filter(|(_, state)| state.throttle.ready_to_flush(now))
            .map(|(id, _)| *id)
            .collect();
        for id in ready {
            if let Some(state) = self.adapters.get_mut(&id) {
                state.throttle.clear();
            }
            self.update_immediate(id);
        }
    }

    pub(in super::super) fn update(&mut self, window: WindowId) {
        let Some(state) = self.adapters.get_mut(&window) else {
            return;
        };
        if state.throttle.should_defer_update(Instant::now()) {
            return;
        }
        self.update_immediate(window);
    }

    pub(in super::super) fn update_immediate(&mut self, window: WindowId) {
        let Some(view) = self.inner.windows.get(&window) else {
            return;
        };
        let Some(state) = self.adapters.get_mut(&window) else {
            return;
        };
        let now = Instant::now();
        if !state.active.load(Ordering::Acquire) {
            state.throttle.clear();
            return;
        }
        let title = view.window.title();
        let mut built_tree = None;
        let _ = access::with(view.doc.as_ref(), |document| {
            state.adapter.update_if_active(|| {
                let tree = accessibility::tree_with_title(document, Some(&title));
                built_tree = Some(tree.clone());
                tree
            });
        });
        if let Some(tree) = built_tree
            && let Ok(mut guard) = state.latest_tree.lock()
        {
            *guard = Some(tree);
        }
        state.throttle.mark_updated(now);
    }

    pub(in super::super) fn accessibility(&mut self, event: &A11yEvent) {
        if self
            .inner
            .windows
            .get(&event.window)
            .and_then(|view| access::handle(view.doc.as_ref()))
            .is_some_and(|handle| !handle.can_enter_engine())
        {
            return;
        }
        if let Some(view) = self.inner.windows.get_mut(&event.window)
            && view.apply_pending_native_resize()
        {
            self.refresh_host(event.window);
        }
        let mut dispatched = false;
        match &event.event {
            AccessibilityEvent::InitialTreeRequested => {
                self.update_immediate(event.window);
                return;
            }
            AccessibilityEvent::AccessibilityDeactivated => {
                if let Some(state) = self.adapters.get_mut(&event.window) {
                    state.active.store(false, Ordering::Release);
                    state.throttle.clear();
                }
                return;
            }
            AccessibilityEvent::ActionRequested(request) => {
                if let Some(view) = self.inner.windows.get_mut(&event.window) {
                    if access::handle(view.doc.as_ref())
                        .is_some_and(|handle| !handle.can_dispatch_input())
                    {
                        return;
                    }
                    let result = match access::handle(view.doc.as_ref()) {
                        Some(handle) => handle
                            .with_native_input(|document| accessibility::act(document, request))
                            .map_err(|error| error.to_string()),
                        None => access::with_mut(view.doc.as_mut(), |document| {
                            accessibility::act(document, request)
                        })
                        .map_err(|error| error.to_string())
                        .and_then(|result| result),
                    };
                    if let Err(error) = result {
                        let error = format!(
                            "accessibility {:?} target {:?}: {error}",
                            request.action, request.target_node
                        );
                        eprintln!("{error}");
                        self.errors
                            .lock()
                            .expect("native diagnostics lock")
                            .push(error);
                    } else if let Some(handle) = access::handle(view.doc.as_ref()) {
                        if let Err(error) = handle.note_native_action() {
                            eprintln!("native host action: {error}");
                        } else {
                            dispatched = true;
                        }
                    }
                    view.window.request_redraw();
                    if request.action == accesskit::Action::Focus {
                        view.window.focus_window();
                    }
                }
            }
        }
        if dispatched {
            self.files(event.window);
            self.after_dispatch(event.window, native_host::HostTurnReason::Accessibility);
        }
        self.sync_ime_for_window(event.window);
        self.update_immediate(event.window);
    }

    pub(in super::super) fn files(&mut self, id: WindowId) {
        if let Some(view) = self.inner.windows.get_mut(&id) {
            let result = access::with_mut(view.doc.as_mut(), |document| {
                if document.file_requests.is_empty() {
                    return Ok(false);
                }
                document.process_file_requests(
                    &mut super::super::super::file_picker::NativeFilePicker,
                )?;
                Ok::<_, String>(true)
            })
            .map_err(|error| error.to_string())
            .and_then(|result| result);
            if let Err(error) = &result {
                self.errors
                    .lock()
                    .expect("native diagnostics lock")
                    .push(error.clone());
            }
            if matches!(result, Ok(true)) {
                view.window.request_redraw();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forty_resizes_coalesce_within_throttle_window_and_flush_after_settle() {
        let mut throttle = ResizeThrottle::default();
        let start = Instant::now();
        let mut immediate_updates = 0usize;
        for step in 0..40u64 {
            let now = start + Duration::from_millis(step * 8);
            throttle.note_resize(now);
            if !throttle.should_defer_update(now) {
                immediate_updates += 1;
                throttle.mark_updated(now);
            }
            assert!(!throttle.ready_to_flush(now));
        }
        assert_eq!(immediate_updates, 0);
        let last_resize = start + Duration::from_millis(39 * 8);
        assert_eq!(
            throttle.deadline(),
            Some(last_resize + RESIZE_A11Y_THROTTLE)
        );
        assert!(!throttle.ready_to_flush(last_resize + Duration::from_millis(79)));
        let settled = last_resize + RESIZE_A11Y_THROTTLE;
        assert!(throttle.ready_to_flush(settled));
        throttle.mark_updated(settled);
        assert!(!throttle.ready_to_flush(settled));
        assert_eq!(throttle.deadline(), None);
    }
}
