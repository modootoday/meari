#![cfg(all(windows, feature = "window"))]
//! Live Windows OS UIA ControlView verification for native window chrome and interactive controls.

use meari::application::Language;
use meari_native::{
    application::{WindowOptions, window_lifecycle::*},
    domain::Viewport,
    infrastructure::{document::InteractiveDocument, native_host::*, window::*},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            Variant::VARIANT,
        },
        UI::{Accessibility::*, WindowsAndMessaging::*},
    },
    core::{BOOL, BSTR},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    platform::windows::EventLoopBuilderExtWindows,
    window::WindowId,
};

struct NoChild;
impl NativeChild for NoChild {
    type Error = std::io::Error;
    fn parent_lost(&mut self) {}
    fn begin_cleanup(
        &mut self,
        _: CleanupRequest,
        _: CompletionSignal,
    ) -> Result<CleanupProgress, Self::Error> {
        Ok(CleanupProgress::Complete)
    }
    fn observe_cleanup(&mut self, _: CleanupRequest) -> Result<CleanupProgress, Self::Error> {
        Ok(CleanupProgress::Complete)
    }
}

#[derive(Default)]
struct NoopHost;
impl NativeWindowHost for NoopHost {
    type Error = std::io::Error;
    type CloseCheckpoint = u8;
    fn admit_callback(
        &mut self,
        _: &HostStamp,
        _: &meari::application::host_callbacks::PendingCallback,
    ) -> IntentAdmission<Self::Error> {
        unreachable!("fixture has no callbacks")
    }
    fn after_dispatch(&mut self, _: HostTurn) -> Result<HostEffects, Self::Error> {
        Ok(Default::default())
    }
    fn can_close(&mut self, _: &HostStamp, _: CloseCause) -> Result<bool, Self::Error> {
        Ok(true)
    }
    fn close(&mut self, _: CloseRequest<u8>) -> CloseDecision<u8, Self::Error> {
        CloseDecision::HostCleanupComplete { checkpoint: 0 }
    }
    fn observe_close(&mut self, _: CloseRequest<u8>) -> CloseDecision<u8, Self::Error> {
        CloseDecision::HostCleanupComplete { checkpoint: 0 }
    }
    fn next_close_observation(&self, _: &u8) -> HostRetry {
        HostRetry::After(Duration::from_millis(5))
    }
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

struct TargetSearch<'a> {
    pid: u32,
    title: &'a str,
    found: Option<HWND>,
}

unsafe extern "system" fn match_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut TargetSearch<'_>) };
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == state.pid && unsafe { IsWindowVisible(hwnd).as_bool() } {
        let mut buf = [0u16; 256];
        let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
        let text = String::from_utf16_lossy(&buf[..len as usize]);
        if text == state.title {
            state.found = Some(hwnd);
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn verify_uia_on_worker(pid: u32, expected_title: &str) -> Result<(), String> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(|e| format!("CoInitializeEx: {e}"))?;
        let _com = ComGuard;
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("CoCreateInstance: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(5);
        let hwnd = loop {
            let mut search = TargetSearch {
                pid,
                title: expected_title,
                found: None,
            };
            let _ = EnumWindows(
                Some(match_window),
                LPARAM((&mut search as *mut TargetSearch<'_>) as isize),
            );
            if let Some(hwnd) = search.found {
                break hwnd;
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out finding visible HWND for '{expected_title}'"
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        };

        let root = automation
            .ElementFromHandle(hwnd)
            .map_err(|e| format!("ElementFromHandle: {e}"))?;
        let root_name = root.CurrentName().map_err(|e| e.to_string())?.to_string();
        if root_name != expected_title {
            return Err(format!(
                "UIA root name mismatch: expected '{expected_title}', got '{root_name}'"
            ));
        }

        let control_view = automation
            .ControlViewCondition()
            .map_err(|e| format!("ControlViewCondition: {e}"))?;
        let all_controls = root
            .FindAll(TreeScope_Descendants, &control_view)
            .map_err(|e| format!("FindAll ControlView: {e}"))?;
        let count = all_controls.Length().map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("UIA ControlView exposed zero descendants".into());
        }

        let find_named = |name: &str| -> Result<IUIAutomationElement, String> {
            let name_cond = automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(name))
                .map_err(|e| e.to_string())?;
            let and_cond = automation
                .CreateAndCondition(&control_view, &name_cond)
                .map_err(|e| e.to_string())?;
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Ok(el) = root.FindFirst(TreeScope_Descendants, &and_cond) {
                    return Ok(el);
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "UIA ControlView element '{name}' not found (total={count})"
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        };

        let assert_non_zero_bounds =
            |el: &IUIAutomationElement, label: &str| -> Result<(), String> {
                let rect = el.CurrentBoundingRectangle().map_err(|e| e.to_string())?;
                let width = rect.right - rect.left;
                let height = rect.bottom - rect.top;
                if width <= 0 || height <= 0 {
                    return Err(format!(
                        "UIA element '{label}' has non-positive bounds: {}x{}",
                        width, height
                    ));
                }
                Ok(())
            };

        let overview = find_named("Overview")?;
        if overview.CurrentControlType().map_err(|e| e.to_string())? != UIA_TabItemControlTypeId {
            return Err("Overview tab does not expose TabItem control type".into());
        }
        assert_non_zero_bounds(&overview, "Overview")?;

        let details = find_named("Details")?;
        if details.CurrentControlType().map_err(|e| e.to_string())? != UIA_TabItemControlTypeId {
            return Err("Details tab does not expose TabItem control type".into());
        }
        assert_non_zero_bounds(&details, "Details")?;
        let sel: IUIAutomationSelectionItemPattern = details
            .GetCurrentPatternAs(UIA_SelectionItemPatternId)
            .map_err(|e| format!("Details SelectionItemPattern: {e}"))?;
        sel.Select().map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(120));
        if !sel
            .CurrentIsSelected()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err("Details tab did not become selected via UIA SelectionItem".into());
        }

        let refresh = find_named("Refresh")?;
        if refresh.CurrentControlType().map_err(|e| e.to_string())? != UIA_ButtonControlTypeId {
            return Err("Refresh button does not expose Button control type".into());
        }
        assert_non_zero_bounds(&refresh, "Refresh")?;
        if !refresh
            .CurrentIsEnabled()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err("Refresh button expected enabled in UIA".into());
        }

        let address = find_named("Address")?;
        if address.CurrentControlType().map_err(|e| e.to_string())? != UIA_EditControlTypeId {
            return Err("Address input does not expose Edit control type".into());
        }
        assert_non_zero_bounds(&address, "Address")?;
        let val_pat: IUIAutomationValuePattern = address
            .GetCurrentPatternAs(UIA_ValuePatternId)
            .map_err(|e| format!("Address ValuePattern: {e}"))?;
        let initial_val = val_pat
            .CurrentValue()
            .map_err(|e| e.to_string())?
            .to_string();
        if initial_val != "https://example.test" {
            return Err(format!(
                "Address UIA initial value mismatch: '{initial_val}'"
            ));
        }
        val_pat
            .SetValue(&BSTR::from("https://updated.test"))
            .map_err(|e| e.to_string())?;
        std::thread::sleep(Duration::from_millis(120));
        let updated_val = val_pat
            .CurrentValue()
            .map_err(|e| e.to_string())?
            .to_string();
        if updated_val != "https://updated.test" {
            return Err(format!(
                "Address UIA updated value mismatch: '{updated_val}'"
            ));
        }

        let status = find_named("Ready")?;
        assert_non_zero_bounds(&status, "Ready")?;
        Ok(())
    }
}

struct UiaHarness {
    driver: NativeWindowDriver,
    wake: NativeWindowWake,
    expected_title: String,
    probe_started: bool,
    worker_done: Arc<AtomicBool>,
    worker_result: Arc<Mutex<Option<Result<(), String>>>>,
    deadline: Instant,
}

impl UiaHarness {
    fn maybe_spawn(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.worker_done.load(Ordering::Acquire) {
            event_loop.exit();
            return;
        }
        if Instant::now() >= self.deadline {
            *self.worker_result.lock().unwrap() =
                Some(Err("OS UIA test timed out before worker completed".into()));
            event_loop.exit();
            return;
        }
        if !self.probe_started && self.driver.last_submission().is_some() {
            self.probe_started = true;
            let pid = std::process::id();
            let title = self.expected_title.clone();
            let done = self.worker_done.clone();
            let result = self.worker_result.clone();
            let wake = self.wake.clone();
            std::thread::spawn(move || {
                let outcome = verify_uia_on_worker(pid, &title);
                *result.lock().unwrap() = Some(outcome);
                done.store(true, Ordering::Release);
                let _ = wake.wake();
            });
        }
    }
}

impl ApplicationHandler for UiaHarness {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.driver.can_create_surfaces(event_loop);
        self.maybe_spawn(event_loop);
    }
    fn window_event(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.driver.window_event(event_loop, id, event);
        self.maybe_spawn(event_loop);
    }
    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.driver.proxy_wake_up(event_loop);
        self.maybe_spawn(event_loop);
    }
    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.driver.about_to_wait(event_loop);
        self.maybe_spawn(event_loop);
        if !self.worker_done.load(Ordering::Acquire) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                (Instant::now() + Duration::from_millis(10)).min(self.deadline),
            ));
        }
    }
}

#[test]
fn windows_uia_control_view_exposes_title_controls_states_values_and_bounds() {
    let source = meari::parse(
        r#"type Props = {};
export function Shell(props: Props) {
  return <main>
    <Tabs defaultValue="overview">
      <TabsList>
        <TabsTrigger id="tab-overview" value="overview">Overview</TabsTrigger>
        <TabsTrigger id="tab-details" value="details">Details</TabsTrigger>
      </TabsList>
      <TabsContent value="overview">Overview pane</TabsContent>
      <TabsContent value="details">Details pane</TabsContent>
    </Tabs>
    <Button id="refresh">Refresh</Button>
    <Label htmlFor="address">Address</Label>
    <Input id="address" defaultValue="https://example.test"/>
    <div id="status" role="status">Ready</div>
  </main>;
}"#,
        Language::Tsx,
    )
    .unwrap();
    let document = InteractiveDocument::new(
        source,
        "main{display:block;padding:12px}div,button,input{display:block;width:180px;height:32px;margin:4px}",
        Viewport {
            width: 640,
            height: 480,
            dark: false,
        },
    )
    .unwrap();
    let handle = NativeDocumentHandle::new(document, 1).unwrap();
    let expected_title = format!("Meari UIA ControlView {}", std::process::id());
    let mut builder = EventLoop::builder();
    builder.with_any_thread(true);
    let event_loop = builder.build().unwrap();
    let preparation = NativeWindowPreparation::<NoChild>::new(
        &event_loop,
        handle.clone(),
        LifecycleLimits::new(1, Duration::from_secs(2)).unwrap(),
        WindowOptions {
            title: expected_title.clone(),
        },
        None,
    )
    .unwrap();
    let runtime = Rc::new(RefCell::new(NativeHostRuntime::with_schedule_limits(
        handle,
        ChildWindowHost::new(NoopHost, preparation.children()),
        HostScheduleLimits::new(Duration::from_millis(5), Duration::from_millis(5), 1).unwrap(),
    )));
    let driver = preparation.attach(runtime).unwrap();
    let wake = driver.wake_handle();
    let worker_result = Arc::new(Mutex::new(None));
    event_loop
        .run_app(UiaHarness {
            driver,
            wake,
            expected_title,
            probe_started: false,
            worker_done: Arc::new(AtomicBool::new(false)),
            worker_result: worker_result.clone(),
            deadline: Instant::now() + Duration::from_secs(12),
        })
        .unwrap();
    worker_result
        .lock()
        .unwrap()
        .take()
        .expect("OS UIA worker produced no result")
        .unwrap();
}
