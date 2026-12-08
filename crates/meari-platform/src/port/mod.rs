//! Platform port: what Meari needs to know about the host OS. Implemented by the adapters in
//! [`crate::adapter`]; selected once by [`crate::CurrentOs`].

/// OS family reported by an adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsFamily {
    Windows,
    MacOs,
    Unix,
}

/// Host font families tried after the bundled faces (names only; the engine resolves them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostFallbacks {
    pub sans: &'static [&'static str],
    pub serif: &'static [&'static str],
}

/// Where Chromium's text-control `avgCharWidth` comes from on this OS.
///
/// Skia's FreeType/Fontations backends report OS/2 `xAvgCharWidth`; Skia's DirectWrite
/// backend (Windows) leaves `fAvgCharWidth` at 0, so Blink falls back to the advance of `x`
/// (`SimpleFontData::PlatformInit`). On Apple, Blink always takes the `x` advance and sets
/// the max char width to `max(avg, ascent)` instead of the head bbox width (crbug.com/420901).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvgCharWidthSource {
    Os2XAvgCharWidth,
    XGlyphAdvance,
    /// Apple: avg = advance of `x`, max = `max(avg, hhea ascent)`.
    XGlyphAdvanceAscentMax,
}

/// Implemented by one adapter per OS.
pub trait PlatformHost {
    fn os_family(&self) -> OsFamily;
    /// Host fallbacks for the CSS generic families on this OS.
    fn font_fallbacks(&self) -> HostFallbacks;
    /// Source of the average char width that sizes `size=20` text inputs.
    fn avg_char_width_source(&self) -> AvgCharWidthSource {
        AvgCharWidthSource::Os2XAvgCharWidth
    }
}

pub use raw_window_handle::RawWindowHandle;

/// Raw client rectangle and its screen origin, as the OS reports them (unvalidated).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientArea {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub screen_origin: (i32, i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientAreaError {
    /// This OS (or this handle kind) has no client-area readback adapter.
    Unsupported,
    OsReadback(String),
}

/// Native window state read back from the OS (`None` fields are unknown).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WindowState {
    pub minimized: Option<bool>,
    pub maximized: Option<bool>,
    /// `Some(true)` when an undecorated window covers its whole monitor; `None` if unreadable.
    pub borderless_monitor_coverage: Option<bool>,
}

/// OS operations; implemented by the live adapter (`adapter::{unix,windows}::sys`,
/// `adapter::portable`) and reached through [`crate::CurrentOs`].
pub trait OsPolicy {
    /// Artifact-store check: no setuid/setgid/sticky, executables executable (no-op w/o modes).
    fn executable_mode_matches(
        &self,
        path: &std::path::Path,
        executable: bool,
    ) -> std::io::Result<bool>;
    /// Marks an artifact executable (no-op without POSIX mode bits).
    fn mark_executable(&self, path: &std::path::Path) -> std::io::Result<()>;
    /// True for symlinks (Unix) or any reparse point incl. junctions (Windows).
    fn is_link(&self, metadata: &std::fs::Metadata) -> bool;
    /// Whether [`Self::client_area`] can succeed on this OS.
    fn supports_client_area(&self) -> bool;
    /// Client rectangle and screen origin of a native window handle.
    fn client_area(&self, handle: RawWindowHandle) -> Result<ClientArea, ClientAreaError>;
    /// UI Automation verification of process `pid` (`tabs` selects the tab probe);
    /// `None` where the OS has no UI Automation adapter.
    fn ui_automation_probe(
        &self,
        pid: u32,
        tabs: bool,
    ) -> Option<Result<serde_json::Value, String>>;
    /// Window-state probe of a live native window (UI thread only; the handle is not stored).
    /// `None` where this OS (or this handle kind) has no window-state adapter.
    fn window_state(&self, _handle: RawWindowHandle) -> Option<WindowState> {
        None
    }
    /// Asks process `pid` to terminate gracefully (Unix `SIGTERM`); best effort, no-op where
    /// the OS has no graceful request (callers still kill after their grace period).
    fn request_terminate(&self, _pid: u32) {}
}

/// Current GL context with a proc-address loader, owned by the OS adapter (GL feature).
pub trait GlContextHost {
    /// Makes the bootstrap context current on this thread.
    fn make_current(&self) -> Result<(), String>;
    /// GL function address, or null when unknown.
    fn address(&self, name: &str) -> *const std::ffi::c_void;
}

/// Errors returned by host OS ports (clipboard, file dialogs, file drop normalization).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlatformPortError {
    Unsupported,
    Cancelled,
    Unavailable(String),
    Io(String),
}

impl std::fmt::Display for PlatformPortError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "platform port operation is unsupported"),
            Self::Cancelled => write!(f, "platform port operation was cancelled"),
            Self::Unavailable(msg) => write!(f, "platform port unavailable: {msg}"),
            Self::Io(msg) => write!(f, "platform port I/O error: {msg}"),
        }
    }
}

impl std::error::Error for PlatformPortError {}

/// Multi-MIME OS clipboard port.
pub trait ClipboardPort {
    fn read_text(&self) -> Result<String, PlatformPortError>;
    fn write_text(&self, text: &str) -> Result<(), PlatformPortError>;
    fn read_mime(&self, mime: &str) -> Result<Vec<u8>, PlatformPortError>;
    fn write_mime(&self, mime: &str, bytes: &[u8]) -> Result<(), PlatformPortError>;
    fn available_mimes(&self) -> Result<Vec<String>, PlatformPortError>;
}

/// Extension filter entry passed to native file open/save dialogs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub name: String,
    pub extensions: Vec<String>,
}

/// Portable options for OS open/save file dialogs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FileDialogOptions {
    pub title: Option<String>,
    pub default_directory: Option<std::path::PathBuf>,
    pub default_file_name: Option<String>,
    pub filters: Vec<FileFilter>,
}

/// OS file open/save dialog port.
pub trait FileDialogPort {
    fn open_file(
        &self,
        options: &FileDialogOptions,
    ) -> Result<std::path::PathBuf, PlatformPortError>;
    fn open_files(
        &self,
        options: &FileDialogOptions,
    ) -> Result<Vec<std::path::PathBuf>, PlatformPortError>;
    fn save_file(
        &self,
        options: &FileDialogOptions,
    ) -> Result<std::path::PathBuf, PlatformPortError>;
}

/// OS drag-and-drop file path capability and normalization port.
pub trait FileDropSupport {
    fn supports_file_drop(&self) -> bool;
    fn normalize_dropped_path(
        &self,
        path: &std::path::Path,
    ) -> Result<std::path::PathBuf, PlatformPortError>;
}

/// Keyboard shortcut accelerator attached to a native menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuAccelerator {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: String,
}

/// Kind and state of a native menu bar or context menu item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItemKind {
    Action,
    Checkbox { checked: bool },
    Separator,
    Submenu(Vec<MenuItemSpec>),
}

/// Portable specification for one native menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItemSpec {
    pub id: String,
    pub label: String,
    pub kind: MenuItemKind,
    pub enabled: bool,
    pub accelerator: Option<MenuAccelerator>,
}

/// Top-level native menu bar or popup context menu specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuSpec {
    pub id: String,
    pub items: Vec<MenuItemSpec>,
}

/// Menu activation or toggle event emitted by a native menu host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuEvent {
    pub menu_id: String,
    pub item_id: String,
    pub window_id: Option<u64>,
    pub checked: Option<bool>,
}

/// OS native menu bar and context menu port.
pub trait NativeMenuPort {
    fn set_menubar(&mut self, window_id: u64, spec: &MenuSpec) -> Result<(), PlatformPortError>;
    fn show_context_menu(
        &mut self,
        window_id: u64,
        x: i32,
        y: i32,
        spec: &MenuSpec,
    ) -> Result<(), PlatformPortError>;
    fn poll_menu_event(&mut self) -> Result<Option<MenuEvent>, PlatformPortError>;
}

/// Ownership relationship for native windows managed by a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowOwnership {
    Root,
    OwnedBy(u64),
}

/// Descriptor used to request creation of a secondary native window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondaryWindowDescriptor {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub resizable: bool,
    pub ownership: WindowOwnership,
}

/// Lifecycle events emitted across root and secondary native windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MultiWindowEvent {
    Opened { window_id: u64 },
    Focused { window_id: u64 },
    CloseRequested { window_id: u64 },
    Closed { window_id: u64 },
}

/// OS multi-window creation, focus, close, and enumeration port.
pub trait MultiWindowPort {
    fn create_window(
        &mut self,
        descriptor: &SecondaryWindowDescriptor,
    ) -> Result<u64, PlatformPortError>;
    fn focus_window(&mut self, window_id: u64) -> Result<(), PlatformPortError>;
    fn close_window(&mut self, window_id: u64) -> Result<(), PlatformPortError>;
    fn list_windows(&self) -> Result<Vec<(u64, WindowOwnership)>, PlatformPortError>;
}
