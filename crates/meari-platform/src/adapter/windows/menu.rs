//! Win32 native menubar and popup context menu adapter (`HMENU` / `CreateMenu` /
//! `CreatePopupMenu` / `TrackPopupMenuEx`).
use crate::adapter::menu::{format_menu_label, validate_menu_spec};
use crate::port::{
    MenuEvent, MenuItemKind, MenuItemSpec, MenuSpec, NativeMenuPort, PlatformPortError,
    RawWindowHandle,
};
use std::collections::{BTreeMap, VecDeque};
use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::ClientToScreen,
        UI::WindowsAndMessaging::{
            AppendMenuW, CheckMenuItem, CreateMenu, CreatePopupMenu, DestroyMenu, DrawMenuBar,
            HMENU, IsWindow, MENU_ITEM_FLAGS, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED,
            MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetMenu, TPM_NONOTIFY, TPM_RETURNCMD,
            TPM_RIGHTBUTTON, TrackPopupMenuEx,
        },
    },
    core::PCWSTR,
};

#[derive(Clone, Debug)]
struct CommandTarget {
    menu_id: String,
    item_id: String,
    window_id: u64,
    checked: Option<bool>,
}

struct BuiltMenu {
    hmenu: HMENU,
    commands: BTreeMap<u32, CommandTarget>,
}

struct OwnedMenubar {
    hmenu: HMENU,
    attached_hwnd: Option<HWND>,
    commands: BTreeMap<u32, CommandTarget>,
}

/// Win32 [`NativeMenuPort`] implementation backed by `HMENU`, `CreateMenu`,
/// `CreatePopupMenu`, and `TrackPopupMenuEx`.
#[derive(Default)]
pub struct WindowsNativeMenu {
    windows: BTreeMap<u64, HWND>,
    menubars: BTreeMap<u64, OwnedMenubar>,
    events: VecDeque<MenuEvent>,
    next_command_id: u32,
}

impl WindowsNativeMenu {
    pub fn new() -> Self {
        Self {
            windows: BTreeMap::new(),
            menubars: BTreeMap::new(),
            events: VecDeque::new(),
            next_command_id: 1000,
        }
    }

    /// Associates a live Win32 window handle with `window_id` and attaches any
    /// previously configured menubar `HMENU`.
    pub fn register_window_handle(
        &mut self,
        window_id: u64,
        handle: RawWindowHandle,
    ) -> Result<(), PlatformPortError> {
        let RawWindowHandle::Win32(raw) = handle else {
            return Err(PlatformPortError::Unsupported);
        };
        let hwnd = HWND(raw.hwnd.get() as *mut std::ffi::c_void);
        // SAFETY: `hwnd` was supplied by the caller's live window handle borrow.
        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return Err(PlatformPortError::Unavailable(
                "Win32 HWND is not a valid live window".into(),
            ));
        }
        self.windows.insert(window_id, hwnd);
        if let Some(menubar) = self.menubars.get_mut(&window_id) {
            attach_menubar(hwnd, menubar)?;
        }
        Ok(())
    }

    /// Detaches and destroys any owned menubar `HMENU` for `window_id`.
    pub fn unregister_window(&mut self, window_id: u64) {
        self.windows.remove(&window_id);
        if let Some(menubar) = self.menubars.remove(&window_id) {
            destroy_menubar(menubar);
        }
    }

    /// Dispatches a `WM_COMMAND` identifier emitted by a window's Win32 menubar.
    pub fn handle_wm_command(&mut self, window_id: u64, command_id: u32) -> Option<MenuEvent> {
        let menubar = self.menubars.get_mut(&window_id)?;
        let target = menubar.commands.get_mut(&command_id)?;
        let checked = if let Some(state) = &mut target.checked {
            *state = !*state;
            let flag = if *state { MF_CHECKED } else { MF_UNCHECKED };
            // SAFETY: `menubar.hmenu` is a live menu owned by `self` and `command_id` belongs to it.
            unsafe {
                let _ = CheckMenuItem(menubar.hmenu, command_id, (MF_BYCOMMAND | flag).0);
            }
            Some(*state)
        } else {
            None
        };
        let event = MenuEvent {
            menu_id: target.menu_id.clone(),
            item_id: target.item_id.clone(),
            window_id: Some(window_id),
            checked,
        };
        self.events.push_back(event.clone());
        Some(event)
    }

    fn alloc_command_id(&mut self) -> Result<u32, PlatformPortError> {
        if self.next_command_id == 0 {
            self.next_command_id = 1000;
        }
        let id = self.next_command_id;
        // Win32 menu command identifiers are 16-bit (`1..=0xFFFF`).
        self.next_command_id = if id >= u16::MAX as u32 { 1000 } else { id + 1 };
        Ok(id)
    }

    fn build_hmenu(
        &mut self,
        window_id: u64,
        spec: &MenuSpec,
        popup: bool,
    ) -> Result<BuiltMenu, PlatformPortError> {
        validate_menu_spec(spec)?;
        // SAFETY: `CreatePopupMenu`/`CreateMenu` creates a fresh owned HMENU handle.
        let root = unsafe {
            if popup {
                CreatePopupMenu()
            } else {
                CreateMenu()
            }
        }
        .map_err(|err| PlatformPortError::Io(err.to_string()))?;

        let mut commands = BTreeMap::new();
        if let Err(err) = self.populate_items(root, window_id, &spec.id, &spec.items, &mut commands)
        {
            // SAFETY: Destroy partially constructed menu on error to prevent leaking GDI handles.
            unsafe {
                let _ = DestroyMenu(root);
            }
            return Err(err);
        }
        Ok(BuiltMenu {
            hmenu: root,
            commands,
        })
    }

    fn populate_items(
        &mut self,
        parent: HMENU,
        window_id: u64,
        menu_id: &str,
        items: &[MenuItemSpec],
        commands: &mut BTreeMap<u32, CommandTarget>,
    ) -> Result<(), PlatformPortError> {
        for item in items {
            match &item.kind {
                MenuItemKind::Separator => {
                    // SAFETY: `parent` is a valid HMENU; separator takes no string payload.
                    unsafe { AppendMenuW(parent, MF_SEPARATOR, 0, PCWSTR::null()) }
                        .map_err(|err| PlatformPortError::Io(err.to_string()))?;
                }
                MenuItemKind::Submenu(children) => {
                    // SAFETY: Create a child popup menu attached as `MF_POPUP`.
                    let child_hmenu = unsafe { CreatePopupMenu() }
                        .map_err(|err| PlatformPortError::Io(err.to_string()))?;
                    if let Err(err) =
                        self.populate_items(child_hmenu, window_id, menu_id, children, commands)
                    {
                        // SAFETY: Child has not been attached to `parent` yet, so destroy directly.
                        unsafe {
                            let _ = DestroyMenu(child_hmenu);
                        }
                        return Err(err);
                    }
                    let wide = encode_wide(&item.label);
                    let mut flags = MF_POPUP | MF_STRING;
                    if !item.enabled {
                        flags |= MF_GRAYED;
                    }
                    // SAFETY: `child_hmenu` ownership transfers to `parent` on success.
                    if let Err(err) = unsafe {
                        AppendMenuW(parent, flags, child_hmenu.0 as usize, PCWSTR(wide.as_ptr()))
                    } {
                        // SAFETY: Attachment failed; free `child_hmenu`.
                        unsafe {
                            let _ = DestroyMenu(child_hmenu);
                        }
                        return Err(PlatformPortError::Io(err.to_string()));
                    }
                }
                MenuItemKind::Action | MenuItemKind::Checkbox { .. } => {
                    let cmd_id = self.alloc_command_id()?;
                    let checked = match item.kind {
                        MenuItemKind::Checkbox { checked } => Some(checked),
                        _ => None,
                    };
                    let mut flags: MENU_ITEM_FLAGS = MF_STRING;
                    flags |= if item.enabled { MF_ENABLED } else { MF_GRAYED };
                    if checked == Some(true) {
                        flags |= MF_CHECKED;
                    } else if checked == Some(false) {
                        flags |= MF_UNCHECKED;
                    }
                    let text = format_menu_label(&item.label, item.accelerator.as_ref());
                    let wide = encode_wide(&text);
                    // SAFETY: `parent` is a live HMENU and `wide` is NUL-terminated UTF-16.
                    unsafe { AppendMenuW(parent, flags, cmd_id as usize, PCWSTR(wide.as_ptr())) }
                        .map_err(|err| PlatformPortError::Io(err.to_string()))?;
                    commands.insert(
                        cmd_id,
                        CommandTarget {
                            menu_id: menu_id.to_owned(),
                            item_id: item.id.clone(),
                            window_id,
                            checked,
                        },
                    );
                }
            }
        }
        Ok(())
    }
}

impl Drop for WindowsNativeMenu {
    fn drop(&mut self) {
        let menubars = std::mem::take(&mut self.menubars);
        for (_, menubar) in menubars {
            destroy_menubar(menubar);
        }
    }
}

impl NativeMenuPort for WindowsNativeMenu {
    fn set_menubar(&mut self, window_id: u64, spec: &MenuSpec) -> Result<(), PlatformPortError> {
        let built = self.build_hmenu(window_id, spec, false)?;
        if let Some(previous) = self.menubars.remove(&window_id) {
            destroy_menubar(previous);
        }
        let mut menubar = OwnedMenubar {
            hmenu: built.hmenu,
            attached_hwnd: None,
            commands: built.commands,
        };
        if let Some(&hwnd) = self.windows.get(&window_id) {
            attach_menubar(hwnd, &mut menubar)?;
        }
        self.menubars.insert(window_id, menubar);
        Ok(())
    }

    fn show_context_menu(
        &mut self,
        window_id: u64,
        x: i32,
        y: i32,
        spec: &MenuSpec,
    ) -> Result<(), PlatformPortError> {
        let built = self.build_hmenu(window_id, spec, true)?;
        let Some(&hwnd) = self.windows.get(&window_id) else {
            // SAFETY: No HWND is registered, so destroy the temporary popup HMENU cleanly.
            unsafe {
                let _ = DestroyMenu(built.hmenu);
            }
            return Err(PlatformPortError::Unavailable(format!(
                "no Win32 HWND registered for window {window_id}"
            )));
        };
        // SAFETY: `hwnd` was validated when registered; convert client coordinates to screen.
        let valid_window = unsafe { IsWindow(Some(hwnd)).as_bool() };
        if !valid_window {
            // SAFETY: Clean up temporary popup HMENU before returning error.
            unsafe {
                let _ = DestroyMenu(built.hmenu);
            }
            return Err(PlatformPortError::Unavailable(format!(
                "Win32 HWND for window {window_id} is no longer valid"
            )));
        }

        let mut pt = POINT { x, y };
        // SAFETY: `hwnd` is a valid live window and `pt` is writable.
        unsafe {
            let _ = ClientToScreen(hwnd, &mut pt);
        }
        let flags = (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0;
        // SAFETY: `built.hmenu` and `hwnd` are valid for the synchronous TrackPopupMenuEx call.
        let selected = unsafe { TrackPopupMenuEx(built.hmenu, flags, pt.x, pt.y, hwnd, None) };
        // SAFETY: Popup HMENU is no longer needed once TrackPopupMenuEx returns.
        unsafe {
            let _ = DestroyMenu(built.hmenu);
        }
        if selected.0 > 0
            && let Some(target) = built.commands.get(&(selected.0 as u32))
        {
            self.events.push_back(MenuEvent {
                menu_id: target.menu_id.clone(),
                item_id: target.item_id.clone(),
                window_id: Some(target.window_id),
                checked: target.checked.map(|was_checked| !was_checked),
            });
        }
        Ok(())
    }

    fn poll_menu_event(&mut self) -> Result<Option<MenuEvent>, PlatformPortError> {
        Ok(self.events.pop_front())
    }
}

fn attach_menubar(hwnd: HWND, menubar: &mut OwnedMenubar) -> Result<(), PlatformPortError> {
    // SAFETY: `hwnd` is a live window and `menubar.hmenu` is an unattached menubar HMENU.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err(PlatformPortError::Unavailable(
                "Win32 HWND is no longer valid".into(),
            ));
        }
        SetMenu(hwnd, Some(menubar.hmenu)).map_err(|err| PlatformPortError::Io(err.to_string()))?;
        let _ = DrawMenuBar(hwnd);
    }
    menubar.attached_hwnd = Some(hwnd);
    Ok(())
}

fn destroy_menubar(menubar: OwnedMenubar) {
    // SAFETY: Detach from still-live HWND before destroying so Windows does not double-free on HWND destruction.
    unsafe {
        if let Some(hwnd) = menubar.attached_hwnd
            && IsWindow(Some(hwnd)).as_bool()
        {
            let _ = SetMenu(hwnd, None);
            let _ = DrawMenuBar(hwnd);
        }
        let _ = DestroyMenu(menubar.hmenu);
    }
}

fn encode_wide(value: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    wide.push(0);
    wide
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::MenuAccelerator;
    use raw_window_handle::Win32WindowHandle;
    use std::num::NonZeroIsize;
    use windows::{
        Win32::{
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GetMenu, GetMenuItemCount, GetMenuState,
                GetSubMenu, MF_BYPOSITION, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
            },
        },
        core::w,
    };

    fn sample_menubar() -> MenuSpec {
        MenuSpec {
            id: "main-menubar".into(),
            items: vec![MenuItemSpec {
                id: "file".into(),
                label: "&File".into(),
                kind: MenuItemKind::Submenu(vec![
                    MenuItemSpec {
                        id: "open".into(),
                        label: "&Open".into(),
                        kind: MenuItemKind::Action,
                        enabled: true,
                        accelerator: Some(MenuAccelerator {
                            ctrl: true,
                            alt: false,
                            shift: false,
                            meta: false,
                            key: "O".into(),
                        }),
                    },
                    MenuItemSpec {
                        id: "sep".into(),
                        label: String::new(),
                        kind: MenuItemKind::Separator,
                        enabled: false,
                        accelerator: None,
                    },
                    MenuItemSpec {
                        id: "wrap".into(),
                        label: "Word Wrap".into(),
                        kind: MenuItemKind::Checkbox { checked: true },
                        enabled: true,
                        accelerator: None,
                    },
                    MenuItemSpec {
                        id: "disabled-item".into(),
                        label: "Disabled".into(),
                        kind: MenuItemKind::Action,
                        enabled: false,
                        accelerator: None,
                    },
                ]),
                enabled: true,
                accelerator: None,
            }],
        }
    }

    #[test]
    fn builds_win32_hmenu_attaches_to_hwnd_and_handles_commands() {
        let mut menu = WindowsNativeMenu::new();
        let spec = sample_menubar();
        menu.set_menubar(1, &spec).unwrap();

        let menubar = menu.menubars.get(&1).expect("menubar built");
        // SAFETY: `menubar.hmenu` is owned and live.
        unsafe {
            assert_eq!(GetMenuItemCount(Some(menubar.hmenu)), 1);
            let sub = GetSubMenu(menubar.hmenu, 0);
            assert!(!sub.is_invalid());
            assert_eq!(GetMenuItemCount(Some(sub)), 4);
            let wrap_state = GetMenuState(sub, 2, MF_BYPOSITION);
            assert_ne!(wrap_state & MF_CHECKED.0, 0);
            let disabled_state = GetMenuState(sub, 3, MF_BYPOSITION);
            assert_ne!(disabled_state & MF_GRAYED.0, 0);
        }

        // Attach to a real hidden Win32 window and verify SetMenu + WM_COMMAND dispatch.
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("Meari Menu Test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap()
        };
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(
            NonZeroIsize::new(hwnd.0 as isize).unwrap(),
        ));
        menu.register_window_handle(1, raw).unwrap();
        // SAFETY: `hwnd` is alive until DestroyWindow below.
        unsafe {
            assert_eq!(GetMenu(hwnd), menu.menubars[&1].hmenu);
        }

        let wrap_cmd = menu.menubars[&1]
            .commands
            .iter()
            .find_map(|(&cmd, target)| (target.item_id == "wrap").then_some(cmd))
            .unwrap();
        let event = menu.handle_wm_command(1, wrap_cmd).unwrap();
        assert_eq!(event.item_id, "wrap");
        assert_eq!(event.checked, Some(false));
        assert_eq!(menu.poll_menu_event().unwrap(), Some(event));

        menu.unregister_window(1);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    #[test]
    fn context_menu_without_registered_hwnd_returns_unavailable_without_leaking() {
        let mut menu = WindowsNativeMenu::new();
        let spec = MenuSpec {
            id: "ctx".into(),
            items: vec![MenuItemSpec {
                id: "paste".into(),
                label: "Paste".into(),
                kind: MenuItemKind::Action,
                enabled: true,
                accelerator: None,
            }],
        };
        let err = menu.show_context_menu(99, 10, 20, &spec).unwrap_err();
        assert!(matches!(err, PlatformPortError::Unavailable(_)));
    }
}
