use super::*;
use super::{
    lifecycle::Lifecycle,
    preparation::{
        NativeAttachFailure, NativeAttachProblem, NativeAttachStage, NativeWindowPreparation,
    },
};
use crate::application::window_lifecycle::NativeChild;
use crate::infrastructure::native_host::{
    ChildWindowHost, NativeDocumentHandle, NativeHostRuntime, NativeWindowHost,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicU8},
};

/// Attach to the caller's pinned winit loop. This does not import an eframe renderer/context.
pub struct NativeWindowDriver {
    pub(super) application: Application,
    pub(super) wake: NativeWindowWake,
}
/// Checked renderer submission, not an OS compositor presentation acknowledgement.
#[derive(Clone, Debug)]
pub struct NativeFrameSubmission {
    pub ticket: crate::domain::graphics::FrameTicket,
    pub width: u32,
    pub height: u32,
    pub commands: usize,
}
impl NativeWindowDriver {
    pub fn attach_prepared<H: NativeWindowHost, C: NativeChild>(
        preparation: NativeWindowPreparation<C>,
        runtime: Rc<RefCell<NativeHostRuntime<ChildWindowHost<H, C>>>>,
    ) -> Result<Self, Box<NativeAttachFailure<H, C>>> {
        Self::attach_prepared_owned(preparation, runtime, None)
    }
    pub(super) fn attach_prepared_owned<H: NativeWindowHost, C: NativeChild>(
        mut preparation: NativeWindowPreparation<C>,
        runtime: Rc<RefCell<NativeHostRuntime<ChildWindowHost<H, C>>>>,
        authority: Option<&Rc<super::startup::Authority>>,
    ) -> Result<Self, Box<NativeAttachFailure<H, C>>> {
        if let Some(expected) = &preparation.startup_authority
            && !authority.is_some_and(|actual| Rc::ptr_eq(expected, actual))
        {
            preparation.handoff_attempted = true;
            return Err(Box::new(NativeAttachFailure {
                stage: NativeAttachStage::Validation,
                problem: NativeAttachProblem::NotPristine,
                preparation,
                runtime,
            }));
        }
        let validation = if preparation.handoff_attempted {
            Err(NativeAttachProblem::NotPristine)
        } else {
            preparation.validate(&runtime)
        };
        preparation.handoff_attempted = true;
        if let Err(problem) = validation {
            return Err(Box::new(NativeAttachFailure {
                stage: NativeAttachStage::Validation,
                problem,
                preparation,
                runtime,
            }));
        }
        if let Err(error) = preparation.binding.seed.bind_once(
            preparation.document.id(),
            preparation.wake.lifecycle_waker(),
        ) {
            return Err(Box::new(NativeAttachFailure {
                stage: NativeAttachStage::SinkBinding,
                problem: NativeAttachProblem::Lifecycle(error),
                preparation,
                runtime,
            }));
        }
        // No fallible assembly after port() marks the existing runtime attached.
        let port = match native_host::window_port::port(runtime.clone()) {
            Ok(port) => port,
            Err(error) => {
                return Err(Box::new(NativeAttachFailure {
                    stage: NativeAttachStage::RuntimeHandoff,
                    problem: NativeAttachProblem::Host(error),
                    preparation,
                    runtime,
                }));
            }
        };
        let host = preparation.document.id();
        let lifecycle: Box<dyn super::lifecycle::WindowLifecyclePort> = Box::new(Lifecycle::new(
            preparation.binding.clone(),
            preparation.children.clone(),
            preparation.clock,
        ));
        let wake = preparation.wake.clone();
        let inner = preparation
            .inner
            .take()
            .expect("validated single-use preparation");
        Ok(Self {
            application: Application {
                inner,
                adapters: HashMap::new(),
                input_states: HashMap::new(),
                errors: Arc::new(std::sync::Mutex::new(Vec::new())),
                frames: HashMap::new(),
                hosts: HashMap::from([(host, port)]),
                actions: HashMap::from([(host, preparation.actions.clone())]),
                wakes: HashMap::from([(host, wake.clone())]),
                lifecycles: HashMap::from([(host, lifecycle)]),
                clock: scheduling::NativeClock::new(),
                turns: HashMap::new(),
                closes: HashMap::new(),
                pending_removals: HashSet::new(),
                multi_window: init_multi_window(host),
                #[cfg(test)]
                timer_destroy_traces: HashMap::new(),
                lifecycle_deadline: None,
                exit_when_empty: false,
            },
            wake,
        })
    }
    pub(super) fn from_shell(
        inner: BlitzApplication<NativeWindowRenderer>,
        wake: NativeWindowWake,
        port: Box<dyn native_host::window_port::WindowHostPort>,
    ) -> Self {
        let host = wake.host;
        Self {
            application: Application {
                inner,
                adapters: HashMap::new(),
                input_states: HashMap::new(),
                errors: Arc::new(std::sync::Mutex::new(Vec::new())),
                frames: HashMap::new(),
                hosts: HashMap::from([(host, port)]),
                actions: HashMap::new(),
                wakes: HashMap::from([(host, wake.clone())]),
                lifecycles: HashMap::new(),
                clock: scheduling::NativeClock::new(),
                turns: HashMap::new(),
                closes: HashMap::new(),
                pending_removals: HashSet::new(),
                multi_window: init_multi_window(host),
                #[cfg(test)]
                timer_destroy_traces: HashMap::new(),
                lifecycle_deadline: None,
                exit_when_empty: false,
            },
            wake,
        }
    }
    pub fn attach<H: NativeWindowHost>(
        event_loop: &blitz_shell::EventLoop,
        runtime: Rc<RefCell<NativeHostRuntime<H>>>,
        options: crate::application::WindowOptions,
    ) -> Result<Self, String> {
        Self::build(event_loop, runtime, options, false)
    }
    pub(super) fn build<H: NativeWindowHost>(
        event_loop: &blitz_shell::EventLoop,
        runtime: Rc<RefCell<NativeHostRuntime<H>>>,
        options: crate::application::WindowOptions,
        exit_when_empty: bool,
    ) -> Result<Self, String> {
        Self::build_with_renderer(
            event_loop,
            runtime,
            options,
            exit_when_empty,
            super::WindowRendererChoice::Cpu,
        )
    }
    pub(super) fn build_with_renderer<H: NativeWindowHost>(
        event_loop: &blitz_shell::EventLoop,
        runtime: Rc<RefCell<NativeHostRuntime<H>>>,
        options: crate::application::WindowOptions,
        exit_when_empty: bool,
        choice: super::WindowRendererChoice,
    ) -> Result<Self, String> {
        let handle: NativeDocumentHandle = runtime
            .try_borrow()
            .map_err(|_| "native host is borrowed".to_owned())?
            .document();
        let (mut inner, wake) = shell(event_loop, &handle, options)?;
        inner
            .pending_windows
            .first_mut()
            .ok_or("missing pending window")?
            .renderer_mut()
            .select(choice)?;
        // Reject unavailable choices before marking the caller's runtime attached.
        let port = native_host::window_port::port(runtime)?;
        Ok(Self {
            application: Application {
                inner,
                adapters: HashMap::new(),
                input_states: HashMap::new(),
                errors: Arc::new(std::sync::Mutex::new(Vec::new())),
                frames: HashMap::new(),
                hosts: HashMap::from([(handle.id(), port)]),
                actions: HashMap::new(),
                wakes: HashMap::from([(handle.id(), wake.clone())]),
                lifecycles: HashMap::new(),
                clock: scheduling::NativeClock::new(),
                turns: HashMap::new(),
                closes: HashMap::new(),
                pending_removals: HashSet::new(),
                multi_window: init_multi_window(handle.id()),
                #[cfg(test)]
                timer_destroy_traces: HashMap::new(),
                lifecycle_deadline: None,
                exit_when_empty,
            },
            wake,
        })
    }
    /// Select a real-window renderer for a plain runtime attachment.
    pub fn attach_with_renderer<H: NativeWindowHost>(
        event_loop: &blitz_shell::EventLoop,
        runtime: Rc<RefCell<NativeHostRuntime<H>>>,
        options: crate::application::WindowOptions,
        choice: super::WindowRendererChoice,
    ) -> Result<Self, String> {
        Self::build_with_renderer(event_loop, runtime, options, false, choice)
    }

    pub fn renderer_status(&self) -> Option<super::WindowRendererStatus> {
        self.application
            .inner
            .windows
            .values()
            .next()
            .map(|view| view.renderer.status())
    }
    pub fn last_frame_timings(&self) -> Option<super::WindowFrameTimings> {
        self.application
            .inner
            .windows
            .values()
            .next()
            .map(|view| view.renderer.last_frame_timings())
    }
    pub fn wake_handle(&self) -> NativeWindowWake {
        self.wake.clone()
    }
    /// Legacy plain attachments have no prepared coordinator and return None.
    pub fn window_actions(&self) -> Option<super::NativeWindowActions> {
        self.application
            .actions
            .get(&self.wake.host)
            .map(|binding| binding.handle())
    }
    pub fn last_submission(&self) -> Option<NativeFrameSubmission> {
        self.application
            .frames
            .values()
            .find_map(|frames| frames.submission())
    }
    pub fn presentation_errors(&self) -> Vec<String> {
        self.application.errors.lock().map_or_else(
            |_| vec!["native diagnostics lock poisoned".into()],
            |errors| errors.clone(),
        )
    }
    pub fn multi_window(&self) -> &MultiWindowRegistry {
        &self.application.multi_window
    }
    pub fn multi_window_mut(&mut self) -> &mut MultiWindowRegistry {
        &mut self.application.multi_window
    }
    pub fn shared_state(&self) -> &SharedAppState {
        self.application.multi_window.shared_state()
    }
    /// Queues a `WindowStamp`-isolated secondary window sharing this driver's [`SharedAppState`].
    pub fn open_secondary_window<H: NativeWindowHost>(
        &mut self,
        runtime: Rc<RefCell<NativeHostRuntime<H>>>,
        descriptor: &meari_platform::SecondaryWindowDescriptor,
    ) -> Result<
        (u64, crate::domain::window_lifecycle::WindowStamp),
        meari_platform::PlatformPortError,
    > {
        let handle = runtime
            .try_borrow()
            .map_err(|_| {
                meari_platform::PlatformPortError::Unavailable("native host is borrowed".into())
            })?
            .document();
        let host_id = handle.id();
        let stamp = self
            .application
            .multi_window
            .register_secondary_with_id(host_id, descriptor)?;
        let port = match native_host::window_port::port(runtime) {
            Ok(port) => port,
            Err(error) => {
                let _ = self.application.multi_window.close_cascade(host_id);
                return Err(meari_platform::PlatformPortError::Unavailable(error));
            }
        };
        let proxy = self.application.inner.proxy.clone();
        let mut renderer = NativeWindowRenderer::new();
        renderer.set_host_id(host_id);
        self.application
            .inner
            .add_window(WindowConfig::with_attributes(
                access::facade(handle),
                renderer,
                WindowAttributes::default()
                    .with_title(descriptor.title.clone())
                    .with_surface_size(winit::dpi::LogicalSize::new(
                        f64::from(descriptor.width),
                        f64::from(descriptor.height),
                    ))
                    .with_resizable(descriptor.resizable)
                    .with_visible(false),
            ));
        let wake = NativeWindowWake {
            host: host_id,
            proxy,
            pending: Arc::new(AtomicU8::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
            timers: Default::default(),
            user_close: Default::default(),
        };
        self.application.hosts.insert(host_id, port);
        self.application.wakes.insert(host_id, wake);
        Ok((host_id, stamp))
    }
}
impl ApplicationHandler for NativeWindowDriver {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.application.can_create_surfaces(event_loop);
    }
    fn destroy_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.application.destroy_surfaces(event_loop);
    }
    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.application.window_event(event_loop, id, event);
    }
    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.application.proxy_wake_up(event_loop);
    }
    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.application.about_to_wait(event_loop);
    }
}
impl Drop for NativeWindowDriver {
    fn drop(&mut self) {
        self.application.restore_window_cursors();
        self.application.frames.clear();
        for lifecycle in self.application.lifecycles.values() {
            lifecycle.abandon();
        }
        for wake in self.application.wakes.values() {
            wake.close();
        }
        self.application.inner.windows.clear();
        self.application.adapters.clear();
        self.application.input_states.clear();
        for port in self.application.hosts.values() {
            let _ = port.removed(true);
        }
    }
}

pub(super) fn init_multi_window(host: u64) -> MultiWindowRegistry {
    let root_stamp = crate::domain::window_lifecycle::WindowStamp {
        owner: host,
        epoch: 1,
        surface: 1,
    };
    let mut multi_window = MultiWindowRegistry::new();
    let _ = multi_window.register_root(host, "Meari Native".into(), 800, 600, root_stamp);
    multi_window
}

pub(super) fn shell(
    event_loop: &blitz_shell::EventLoop,
    handle: &NativeDocumentHandle,
    options: crate::application::WindowOptions,
) -> Result<(BlitzApplication<NativeWindowRenderer>, NativeWindowWake), String> {
    let (proxy, events) = BlitzShellProxy::new(event_loop.create_proxy());
    let mut inner = BlitzApplication::new(proxy, events);
    let wake = configure_shell(&mut inner, handle, options)?;
    Ok((inner, wake))
}
pub(super) fn configure_shell(
    inner: &mut BlitzApplication<NativeWindowRenderer>,
    handle: &NativeDocumentHandle,
    options: crate::application::WindowOptions,
) -> Result<NativeWindowWake, String> {
    if !inner.pending_windows.is_empty() || !inner.windows.is_empty() {
        return Err("native shell already owns a document".into());
    }
    options.validate()?;
    let viewport = handle
        .try_with(|document| document.viewport.clone())
        .map_err(|error| error.to_string())?;
    let proxy = inner.proxy.clone();
    let mut renderer = NativeWindowRenderer::new();
    renderer.set_host_id(handle.id());
    inner.add_window(WindowConfig::with_attributes(
        access::facade(handle.clone()),
        renderer,
        WindowAttributes::default()
            .with_title(options.title)
            .with_surface_size(winit::dpi::LogicalSize::new(
                f64::from(viewport.width),
                f64::from(viewport.height),
            ))
            .with_visible(false),
    ));
    let wake = NativeWindowWake {
        host: handle.id(),
        proxy,
        pending: Arc::new(AtomicU8::new(0)),
        closed: Arc::new(AtomicBool::new(false)),
        timers: Default::default(),
        user_close: Default::default(),
    };
    Ok(wake)
}
