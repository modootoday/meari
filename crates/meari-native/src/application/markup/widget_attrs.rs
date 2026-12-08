//! Composite widget ARIA and state attribute synthesis, split from `visitor.rs`.
use super::*;
use crate::domain::widgets::{self, Family, Session};
use meari::domain::Node;
use std::collections::BTreeMap;

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_widget_attributes(
    tag: &str,
    node: &Node,
    path: &str,
    item_value: &Option<String>,
    session: &Session,
    ids: &BTreeMap<String, String>,
    out: &Markup,
    attrs: &mut BTreeMap<String, String>,
    text_override: &mut Option<String>,
) -> Result<(), String> {
    let Some(widget) = session.owner(path) else {
        return Ok(());
    };
    let content_id = widget
        .content
        .as_ref()
        .and_then(|p| ids.get(p))
        .cloned()
        .unwrap_or_default();
    let is_open = widget.open;
    match tag {
        "RadioGroup" => {
            attrs.insert("role".into(), "radiogroup".into());
            if widgets::boolean(node, "disabled") {
                attrs.insert("aria-disabled".into(), "true".into());
            }
            if widgets::boolean(node, "required") {
                attrs.insert("aria-required".into(), "true".into());
            }
            use meari::domain::radio_group::Orientation;
            match widget.radio_orientation {
                Orientation::Horizontal => {
                    attrs.insert("aria-orientation".into(), "horizontal".into());
                }
                Orientation::Vertical => {
                    attrs.insert("aria-orientation".into(), "vertical".into());
                }
                Orientation::Unspecified => {}
            }
        }
        "RadioGroupItem" => {
            let item = widget
                .items
                .iter()
                .find(|item| item.path == path)
                .ok_or("radio item missing")?;
            let selected = !widget.value.is_empty() && widget.value == item.value;
            attrs.insert("type".into(), "button".into());
            attrs.insert("role".into(), "radio".into());
            attrs.insert("aria-checked".into(), selected.to_string());
            attrs.insert(
                "data-state".into(),
                if selected { "checked" } else { "unchecked" }.into(),
            );
            attrs.insert("data-meari-radio-value".into(), item.value.clone());
            attrs.insert(
                "tabindex".into(),
                if !item.disabled && widget.active.as_deref() == Some(path) {
                    "0"
                } else {
                    "-1"
                }
                .into(),
            );
            if item.disabled {
                attrs.insert("disabled".into(), String::new());
                attrs.insert("aria-disabled".into(), "true".into());
            }
        }
        "TabsList" => {
            attrs.insert("role".into(), "tablist".into());
            attrs.insert(
                "aria-orientation".into(),
                if widget.vertical {
                    "vertical"
                } else {
                    "horizontal"
                }
                .into(),
            );
        }
        "TabsTrigger" | "AccordionTrigger" => {
            let item = widget
                .items
                .iter()
                .find(|i| i.path == path)
                .ok_or("missing widget item")?;
            let selected = widget.value == item.value;
            if item.disabled {
                attrs.insert("disabled".into(), String::new());
                attrs.insert("aria-disabled".into(), "true".into());
            }
            if let Some(panel) = out.panels.get(&(widget.root.clone(), item.value.clone())) {
                attrs.insert("aria-controls".into(), ids[panel].clone());
            }
            attrs.insert(
                "data-state".into(),
                if selected { "active" } else { "inactive" }.into(),
            );
            if tag == "TabsTrigger" {
                attrs.insert("role".into(), "tab".into());
                attrs.insert("aria-selected".into(), selected.to_string());
                attrs.insert(
                    "tabindex".into(),
                    if widget.active.as_deref() == Some(path) && !item.disabled {
                        "0"
                    } else {
                        "-1"
                    }
                    .into(),
                );
            } else {
                attrs.insert("aria-expanded".into(), selected.to_string());
            }
        }
        "TabsContent" | "AccordionContent" => {
            let value = widgets::string(node, "value")
                .or_else(|| item_value.clone())
                .ok_or("panel requires value")?;
            let selected = widget.value == value;
            attrs.insert(
                "role".into(),
                if tag == "TabsContent" {
                    "tabpanel"
                } else {
                    "region"
                }
                .into(),
            );
            attrs.insert(
                "data-state".into(),
                if selected { "active" } else { "inactive" }.into(),
            );
            if !selected {
                attrs.insert("hidden".into(), String::new());
            }
            if let Some(item) = widget.items.iter().find(|i| i.value == value) {
                attrs.insert("aria-labelledby".into(), ids[&item.path].clone());
            }
            attrs.insert("tabindex".into(), "0".into());
        }
        "DialogTrigger"
        | "AlertDialogTrigger"
        | "PopoverTrigger"
        | "SelectTrigger"
        | "DropdownMenuTrigger" => {
            attrs.insert("aria-expanded".into(), is_open.to_string());
            attrs.insert("aria-controls".into(), content_id.clone());
            attrs.insert(
                "aria-haspopup".into(),
                match widget.family {
                    Family::Select => "listbox",
                    Family::Menu => "menu",
                    _ => "dialog",
                }
                .into(),
            );
            attrs.insert(
                "data-state".into(),
                if is_open { "open" } else { "closed" }.into(),
            );
            if widget.family == Family::Select {
                attrs.insert("role".into(), "combobox".into());
            }
        }
        "DialogContent"
        | "AlertDialogContent"
        | "PopoverContent"
        | "SelectContent"
        | "DropdownMenuContent" => {
            attrs.insert(
                "role".into(),
                match widget.family {
                    Family::Select => "listbox",
                    Family::Menu => "menu",
                    Family::AlertDialog => "alertdialog",
                    _ => "dialog",
                }
                .into(),
            );
            attrs.insert(
                "data-state".into(),
                if is_open { "open" } else { "closed" }.into(),
            );
            attrs.insert("tabindex".into(), "-1".into());
            if !is_open && !out.force_mounted.contains(path) {
                attrs.insert("hidden".into(), String::new());
            }
            if [Family::Dialog, Family::AlertDialog].contains(&widget.family) {
                if widget.modal {
                    attrs.insert("aria-modal".into(), "true".into());
                } else {
                    attrs.remove("aria-modal");
                }
                if let Some(title) = descendant(node, "Title", path) {
                    attrs.insert("aria-labelledby".into(), ids[&title].clone());
                } else if !attrs.contains_key("aria-label") {
                    return Err("modal content requires Title or aria-label".into());
                }
                if let Some(description) = descendant(node, "Description", path) {
                    attrs.insert("aria-describedby".into(), ids[&description].clone());
                }
            }
        }
        "DialogOverlay" => {
            if !is_open && !out.force_mounted.contains(path) {
                attrs.insert("hidden".into(), String::new());
            }
            attrs.insert("aria-hidden".into(), "true".into());
        }
        "SelectItem" | "DropdownMenuItem" => {
            let item = widget
                .items
                .iter()
                .find(|i| i.path == path)
                .ok_or("missing widget item")?;
            attrs.insert(
                "role".into(),
                if tag == "SelectItem" {
                    "option"
                } else {
                    "menuitem"
                }
                .into(),
            );
            attrs.insert(
                "tabindex".into(),
                if widget.active.as_deref() == Some(path) && !item.disabled {
                    "0"
                } else {
                    "-1"
                }
                .into(),
            );
            attrs.insert("aria-disabled".into(), item.disabled.to_string());
            if tag == "SelectItem" {
                attrs.insert(
                    "aria-selected".into(),
                    (widget.value == item.value).to_string(),
                );
            }
        }
        "SelectValue" => {
            *text_override = Some(if widget.value.is_empty() {
                widgets::string(node, "placeholder").unwrap_or_default()
            } else {
                widget.value.clone()
            });
        }
        _ => {}
    }
    Ok(())
}
