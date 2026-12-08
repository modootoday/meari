//! Portable and headless native-menu adapters plus menu specification validation.
use crate::port::{
    MenuAccelerator, MenuEvent, MenuItemKind, MenuItemSpec, MenuSpec, NativeMenuPort,
    PlatformPortError,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Formats a menu item label with an optional accelerator suffix (`Label\tCtrl+Shift+K`).
pub fn format_menu_label(label: &str, accelerator: Option<&MenuAccelerator>) -> String {
    let Some(accel) = accelerator else {
        return label.to_owned();
    };
    let mut parts = Vec::new();
    if accel.ctrl {
        parts.push("Ctrl");
    }
    if accel.alt {
        parts.push("Alt");
    }
    if accel.shift {
        parts.push("Shift");
    }
    if accel.meta {
        parts.push("Meta");
    }
    if !accel.key.trim().is_empty() {
        parts.push(accel.key.trim());
    }
    if parts.is_empty() {
        label.to_owned()
    } else {
        format!("{label}\t{}", parts.join("+"))
    }
}

/// Validates that menu and item identifiers are non-empty, bounded, and unique.
pub fn validate_menu_spec(spec: &MenuSpec) -> Result<(), PlatformPortError> {
    if spec.id.trim().is_empty() || spec.id.len() > 128 || spec.id.chars().any(char::is_control) {
        return Err(PlatformPortError::Io("invalid menu spec id".into()));
    }
    let mut seen_ids = BTreeSet::new();
    validate_items(&spec.items, &mut seen_ids)
}

fn validate_items(
    items: &[MenuItemSpec],
    seen_ids: &mut BTreeSet<String>,
) -> Result<(), PlatformPortError> {
    for item in items {
        if item.id.trim().is_empty() || item.id.len() > 128 || item.id.chars().any(char::is_control)
        {
            return Err(PlatformPortError::Io("invalid menu item id".into()));
        }
        if !seen_ids.insert(item.id.clone()) {
            return Err(PlatformPortError::Io(format!(
                "duplicate menu item id `{}`",
                item.id
            )));
        }
        if !matches!(item.kind, MenuItemKind::Separator) && item.label.trim().is_empty() {
            return Err(PlatformPortError::Io(format!(
                "menu item `{}` requires a non-empty label",
                item.id
            )));
        }
        if let MenuItemKind::Submenu(children) = &item.kind {
            validate_items(children, seen_ids)?;
        }
    }
    Ok(())
}

/// Deterministic headless [`NativeMenuPort`] adapter for tests and non-GUI hosts.
#[derive(Debug, Default, Clone)]
pub struct HeadlessNativeMenu {
    menubars: BTreeMap<u64, MenuSpec>,
    last_context_menu: Option<(u64, i32, i32, MenuSpec)>,
    events: VecDeque<MenuEvent>,
}

impl HeadlessNativeMenu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn menubar_for(&self, window_id: u64) -> Option<&MenuSpec> {
        self.menubars.get(&window_id)
    }

    pub fn last_context_menu(&self) -> Option<(u64, i32, i32, &MenuSpec)> {
        self.last_context_menu
            .as_ref()
            .map(|(window_id, x, y, spec)| (*window_id, *x, *y, spec))
    }

    /// Simulates user activation of `item_id` in the active context menu (or window menubar),
    /// toggling checkboxes when enabled and queueing a [`MenuEvent`].
    pub fn activate_item(
        &mut self,
        window_id: u64,
        item_id: &str,
    ) -> Result<MenuEvent, PlatformPortError> {
        if let Some((ctx_win, _, _, spec)) = &mut self.last_context_menu
            && *ctx_win == window_id
            && let Some(event) = activate_in_spec(spec, window_id, item_id)?
        {
            self.events.push_back(event.clone());
            return Ok(event);
        }
        if let Some(spec) = self.menubars.get_mut(&window_id)
            && let Some(event) = activate_in_spec(spec, window_id, item_id)?
        {
            self.events.push_back(event.clone());
            return Ok(event);
        }
        Err(PlatformPortError::Unavailable(format!(
            "menu item `{item_id}` not found for window {window_id}"
        )))
    }
}

fn activate_in_spec(
    spec: &mut MenuSpec,
    window_id: u64,
    item_id: &str,
) -> Result<Option<MenuEvent>, PlatformPortError> {
    let menu_id = spec.id.clone();
    activate_in_items(&mut spec.items, &menu_id, window_id, item_id)
}

fn activate_in_items(
    items: &mut [MenuItemSpec],
    menu_id: &str,
    window_id: u64,
    target_id: &str,
) -> Result<Option<MenuEvent>, PlatformPortError> {
    for item in items {
        if item.id == target_id {
            if !item.enabled {
                return Err(PlatformPortError::Unavailable(format!(
                    "menu item `{target_id}` is disabled"
                )));
            }
            let checked = match &mut item.kind {
                MenuItemKind::Action => None,
                MenuItemKind::Checkbox { checked } => {
                    *checked = !*checked;
                    Some(*checked)
                }
                MenuItemKind::Separator | MenuItemKind::Submenu(_) => {
                    return Err(PlatformPortError::Unsupported);
                }
            };
            return Ok(Some(MenuEvent {
                menu_id: menu_id.to_owned(),
                item_id: item.id.clone(),
                window_id: Some(window_id),
                checked,
            }));
        }
        if let MenuItemKind::Submenu(children) = &mut item.kind
            && let Some(event) = activate_in_items(children, menu_id, window_id, target_id)?
        {
            return Ok(Some(event));
        }
    }
    Ok(None)
}

impl NativeMenuPort for HeadlessNativeMenu {
    fn set_menubar(&mut self, window_id: u64, spec: &MenuSpec) -> Result<(), PlatformPortError> {
        validate_menu_spec(spec)?;
        self.menubars.insert(window_id, spec.clone());
        Ok(())
    }

    fn show_context_menu(
        &mut self,
        window_id: u64,
        x: i32,
        y: i32,
        spec: &MenuSpec,
    ) -> Result<(), PlatformPortError> {
        validate_menu_spec(spec)?;
        self.last_context_menu = Some((window_id, x, y, spec.clone()));
        Ok(())
    }

    fn poll_menu_event(&mut self) -> Result<Option<MenuEvent>, PlatformPortError> {
        Ok(self.events.pop_front())
    }
}

/// Adapter returning [`PlatformPortError::Unsupported`] on hosts without native menu integration.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnsupportedNativeMenu;

impl NativeMenuPort for UnsupportedNativeMenu {
    fn set_menubar(&mut self, _window_id: u64, _spec: &MenuSpec) -> Result<(), PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }

    fn show_context_menu(
        &mut self,
        _window_id: u64,
        _x: i32,
        _y: i32,
        _spec: &MenuSpec,
    ) -> Result<(), PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }

    fn poll_menu_event(&mut self) -> Result<Option<MenuEvent>, PlatformPortError> {
        Err(PlatformPortError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_menu() -> MenuSpec {
        MenuSpec {
            id: "app-menu".into(),
            items: vec![MenuItemSpec {
                id: "file".into(),
                label: "File".into(),
                kind: MenuItemKind::Submenu(vec![
                    MenuItemSpec {
                        id: "save".into(),
                        label: "Save".into(),
                        kind: MenuItemKind::Action,
                        enabled: true,
                        accelerator: Some(MenuAccelerator {
                            ctrl: true,
                            alt: false,
                            shift: false,
                            meta: false,
                            key: "S".into(),
                        }),
                    },
                    MenuItemSpec {
                        id: "sep-1".into(),
                        label: String::new(),
                        kind: MenuItemKind::Separator,
                        enabled: false,
                        accelerator: None,
                    },
                    MenuItemSpec {
                        id: "autosave".into(),
                        label: "Auto Save".into(),
                        kind: MenuItemKind::Checkbox { checked: false },
                        enabled: true,
                        accelerator: None,
                    },
                ]),
                enabled: true,
                accelerator: None,
            }],
        }
    }

    #[test]
    fn formats_accelerator_labels_and_validates_specs() {
        let menu = sample_menu();
        validate_menu_spec(&menu).unwrap();
        let MenuItemKind::Submenu(children) = &menu.items[0].kind else {
            panic!("expected submenu");
        };
        assert_eq!(
            format_menu_label(&children[0].label, children[0].accelerator.as_ref()),
            "Save\tCtrl+S"
        );
    }

    #[test]
    fn headless_native_menu_dispatches_and_toggles_items() {
        let mut menu = HeadlessNativeMenu::new();
        let spec = sample_menu();
        menu.set_menubar(7, &spec).unwrap();
        assert_eq!(menu.menubar_for(7), Some(&spec));

        let ctx = MenuSpec {
            id: "ctx".into(),
            items: vec![MenuItemSpec {
                id: "copy".into(),
                label: "Copy".into(),
                kind: MenuItemKind::Action,
                enabled: true,
                accelerator: None,
            }],
        };
        menu.show_context_menu(7, 120, 80, &ctx).unwrap();
        assert_eq!(menu.last_context_menu(), Some((7, 120, 80, &ctx)));

        let ev = menu.activate_item(7, "copy").unwrap();
        assert_eq!(ev.menu_id, "ctx");
        assert_eq!(ev.item_id, "copy");
        assert_eq!(ev.window_id, Some(7));
        assert_eq!(menu.poll_menu_event().unwrap(), Some(ev));
        assert_eq!(menu.poll_menu_event().unwrap(), None);

        let toggle = menu.activate_item(7, "autosave").unwrap();
        assert_eq!(toggle.checked, Some(true));
        let toggle2 = menu.activate_item(7, "autosave").unwrap();
        assert_eq!(toggle2.checked, Some(false));
    }
}
