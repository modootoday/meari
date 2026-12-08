//! Split from the parent module to keep files under the 600-line structure limit.
use super::*;
use crate::domain::widgets::{self, Session};
use meari::domain::{Node, NodeKind, Value, design::components};
use std::{collections::BTreeMap, fmt::Write};

#[allow(clippy::too_many_arguments)]
pub(super) fn visit(
    node: &Node,
    path: String,
    item_value: Option<String>,
    select_value: Option<String>,
    session: &Session,
    ids: &BTreeMap<String, String>,
    out: &mut Markup,
) -> Result<(), String> {
    let composed = composition::prepare(node, &path)?;
    let node = composed
        .as_ref()
        .map(|composed| &composed.node)
        .unwrap_or(node);
    let content_path = composed
        .as_ref()
        .map(|composed| composed.child_path.as_str())
        .unwrap_or(&path);
    let NodeKind::Element {
        tag,
        attributes,
        children,
    } = &node.kind
    else {
        if let NodeKind::Text(Value::String(text)) = &node.kind {
            out.html.push_str(&escape(text));
            return Ok(());
        }
        return Err("native DOM requires bound string text".into());
    };
    let mut html_tag =
        html_tag(tag).ok_or_else(|| format!("native widget implementation unavailable: {tag}"))?;
    let file_input = html_tag == "input"
        && widgets::string(node, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("file"));
    if file_input {
        html_tag = "button";
    }
    let id = ids[&path].clone();
    let mut attrs = BTreeMap::from([
        ("id".into(), id.clone()),
        ("data-bridge-path".into(), path.clone()),
    ]);
    let mut class = match composed.as_ref().map(|composed| &composed.child) {
        Some(child) => match &child.kind {
            NodeKind::Element { tag, .. } => recipe(tag, child),
            _ => unreachable!("composition validates its element child"),
        },
        None => recipe(tag, node),
    };
    for attribute in attributes {
        if attribute.name == meari::application::carriers::REF_ATTRIBUTE
            && let Value::String(ref_name) = &attribute.value
        {
            out.refs.insert(ref_name.clone(), path.clone());
            attrs.insert(attribute.name.clone(), ref_name.clone());
            continue;
        }
        if attribute.name == meari::application::state_program::FORWARD_REF_ATTRIBUTE
            && let Value::String(raw) = &attribute.value
        {
            let attachment: meari::application::state_program::ForwardRefAttachment =
                serde_json::from_str(raw)
                    .map_err(|e| format!("invalid forwardRef carrier: {e}"))?;
            out.refs.insert(attachment.ref_name.clone(), path.clone());
            out.forward_refs
                .insert(attachment.ref_name.clone(), attachment);
            continue;
        }
        if meari::application::state_program::hooks_runtime::is_internal_hook_carrier(
            &attribute.name,
        ) {
            continue;
        }
        if tag == "ErrorBoundary"
            && matches!(
                attribute.name.as_str(),
                "fallback"
                    | "pendingFallback"
                    | "resetKeys"
                    | "status"
                    | "boundaryState"
                    | "fallbackName"
            )
        {
            continue;
        }
        if attribute
            .name
            .starts_with(meari::application::carriers::INTERACTIVE_EVENT_PREFIX)
            && let Value::String(raw) = &attribute.value
        {
            let binding = meari::application::carriers::decode_interactive_event(raw)?;
            out.interactive_events
                .entry(path.clone())
                .or_default()
                .push(binding);
            continue;
        }
        if attribute
            .name
            .starts_with(meari::application::carriers::STATE_EVENT_PREFIX)
            || attribute.name == meari::application::carriers::INPUT_BLUR_ATTRIBUTE
            || attribute.name == meari::application::carriers::ITEM_CLICK_ATTRIBUTE
        {
            continue;
        }
        if attribute.name == meari::application::carriers::CLASS_CONDITION_ATTRIBUTE
            && let Value::String(raw) = &attribute.value
        {
            let cond = meari::application::carriers::ClassCondition::decode(raw)?;
            if let Some(chosen) = cond.evaluate_if_ready(&BTreeMap::new())?
                && !chosen.is_empty()
            {
                write!(class, " {chosen}").unwrap();
            }
            continue;
        }
        if attribute.name == "forceMount" {
            continue; // Validated and inherited by the mount adapter before rendering.
        }
        if ["asChild", "forceMount"].contains(&attribute.name.as_str()) {
            match attribute.value {
                Value::Bool(false) => continue,
                Value::Bool(true) => {
                    return Err(format!(
                        "native {tag}.{} requires its semantic adapter",
                        attribute.name
                    ));
                }
                _ => {
                    return Err(format!(
                        "native {tag}.{} requires bound bool",
                        attribute.name
                    ));
                }
            }
        }
        if ["Switch", "Checkbox"].contains(&tag.as_str()) && attribute.name == "checked" {
            continue;
        }
        if ["Dialog", "AlertDialog"].contains(&tag.as_str()) && attribute.name == "open" {
            continue; // The widget session owns this property; the root DOM is not <dialog>.
        }
        if tag == "RadioGroup" && attribute.name == "loop" {
            continue;
        }
        if tag == "Icon"
            && ["name", "size", "tone", "stroke", "label", "decorative"]
                .contains(&attribute.name.as_str())
        {
            continue;
        }
        if let Value::Prop(_) = &attribute.value {
            return Err(format!("unbound native prop: {}", attribute.name));
        }
        if attribute.name == "className" {
            let Value::String(value) = &attribute.value else {
                return Err("className requires string".into());
            };
            write!(class, " {value}").unwrap();
            continue;
        }
        // Host `<input defaultChecked>`: React writes the initial checkedness as the `checked`
        // content attribute, which seeds `:checked` (component Checkbox/Switch handle it above).
        if tag == "input"
            && attribute.name == "defaultChecked"
            && attribute.value == Value::Bool(true)
        {
            attrs.insert("checked".into(), String::new());
            continue;
        }
        if [
            "id",
            "variant",
            "size",
            "defaultValue",
            "defaultOpen",
            "orientation",
            "decorative",
            "modal",
            "collapsible",
            "defaultChecked",
        ]
        .contains(&attribute.name.as_str())
        {
            continue;
        }
        if attribute.name == "value" && components::module(tag).is_some() && tag != "Input" {
            continue;
        }
        let name = match attribute.name.as_str() {
            "htmlFor" => "for",
            "readOnly" => "readonly",
            "tabIndex" => "tabindex",
            "autoFocus" => "autofocus",
            name => name,
        };
        if name.starts_with("on") || !safe_attribute(name) {
            return Err(format!("native DOM prop not implemented: {tag}.{name}"));
        }
        match &attribute.value {
            Value::String(value) => {
                attrs.insert(name.into(), value.clone());
            }
            Value::Bool(value) if name.starts_with("aria-") || name.starts_with("data-") => {
                attrs.insert(name.into(), value.to_string());
            }
            Value::Bool(true)
                if [
                    "disabled",
                    "readonly",
                    "checked",
                    "selected",
                    "multiple",
                    "required",
                    "autofocus",
                    "hidden",
                    "inert",
                    "open",
                ]
                .contains(&name) =>
            {
                attrs.insert(name.into(), String::new());
            }
            Value::Bool(false) => {}
            _ => return Err(format!("incorrect native DOM prop type: {tag}.{name}")),
        }
    }
    super::super::groups::attributes(tag, node, &mut attrs)?;
    let icon = if tag == "Icon" {
        let (spec, classes) = super::super::icons::from_node(node, &mut attrs)?;
        write!(class, " {classes}").unwrap();
        Some(spec)
    } else {
        None
    };
    if matches!(tag.as_ref(), "Input" | "input" | "textarea" | "select")
        && !attrs.contains_key("value")
        && let Some(value) = widgets::string(node, "defaultValue")
    {
        attrs.insert("value".into(), value);
    }
    let next_select_value = if html_tag == "select" {
        attrs.get("value").cloned()
    } else {
        select_value.clone()
    };
    if html_tag == "option"
        && let Some(selected_val) = &select_value
    {
        let option_val = attrs.get("value").cloned().or_else(|| {
            let text: String = children
                .iter()
                .filter_map(|child| match &child.kind {
                    NodeKind::Text(Value::String(s)) => Some(s.as_str()),
                    _ => None,
                })
                .collect();
            (!text.is_empty()).then_some(text)
        });
        if option_val.as_deref() == Some(selected_val.as_str()) {
            attrs.insert("selected".into(), String::new());
        }
    }
    let item_value = if tag == "AccordionItem" {
        widgets::string(node, "value")
    } else {
        item_value
    };
    let mut text_override = None;
    if html_tag == "textarea" {
        text_override = attrs.get("value").cloned();
    }
    if super::super::toggles::attributes(tag, node, &mut attrs)?.is_some() {
        class.push_str(" inline-flex items-center h-5 border border-input bg-background text-foreground data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground disabled:opacity-50");
        class.push_str(if tag == "Switch" {
            " w-9 rounded-full justify-start data-[state=checked]:justify-end"
        } else {
            " w-5 rounded justify-center [&[data-state=unchecked]>svg]:invisible"
        });
        class.push_str(" [&>svg]:shrink-0 [&>svg]:pointer-events-none");
    }
    if file_input {
        if attrs.contains_key("value") || widgets::string(node, "defaultValue").is_some() {
            return Err("file input value cannot be assigned by source".into());
        }
        attrs.insert("type".into(), "button".into());
        attrs.insert("data-file-input".into(), "true".into());
        text_override = Some("Choose files — No file chosen".into());
    }
    widget_attrs::apply_widget_attributes(
        tag,
        node,
        &path,
        &item_value,
        session,
        ids,
        out,
        &mut attrs,
        &mut text_override,
    )?;
    if html_tag == "button" {
        attrs.entry("type".into()).or_insert("button".into());
    }
    if let Some(modal) = session.top_modal()
        && let Some(content) = &modal.content
    {
        let inside = path == *content || path.starts_with(&format!("{content}/"));
        let ancestor = content.starts_with(&format!("{path}/"));
        let dismiss_surface = tag == "DialogOverlay"
            && session
                .owner(&path)
                .is_some_and(|owner| owner.root == modal.root);
        if !inside && !ancestor && !dismiss_surface {
            attrs.insert("aria-hidden".into(), "true".into());
            attrs.insert("inert".into(), String::new());
        }
    }
    if tag == "Separator" || tag == "DropdownMenuSeparator" {
        attrs.insert("role".into(), "separator".into());
        attrs.insert(
            "aria-orientation".into(),
            widgets::string(node, "orientation").unwrap_or("horizontal".into()),
        );
    }
    if !class.trim().is_empty() {
        attrs.insert("class".into(), class.clone());
        write!(out.classes, " {class}").unwrap();
    }
    write!(out.html, "<{html_tag}").unwrap();
    for (name, value) in &attrs {
        write!(out.html, " {name}=\"{}\"", escape(value)).unwrap();
    }
    out.html.push('>');
    let mut text_runs = Vec::new();
    if text_override.is_none() && icon.is_none() && !matches!(tag.as_str(), "Checkbox" | "Switch") {
        let mut text = String::new();
        let mut present = false;
        for (index, child) in children.iter().enumerate() {
            match &child.kind {
                NodeKind::Text(Value::String(value)) => {
                    text.push_str(value);
                    present = true;
                }
                NodeKind::Element { .. } => {
                    if present {
                        text_runs.push(TextRun {
                            before: Some(format!("{content_path}/{index}")),
                            text: std::mem::take(&mut text),
                        });
                        present = false;
                    }
                }
                _ => return Err("unbound native text run".into()),
            }
        }
        if present {
            text_runs.push(TextRun { before: None, text });
        }
    }
    out.elements.push(Element {
        path: path.clone(),
        aliases: composed
            .as_ref()
            .map(|composed| vec![composed.child_path.clone()])
            .unwrap_or_default(),
        dom_tag: html_tag.into(),
        id,
        attributes: attrs,
        text_override: text_override.clone(),
        text_runs,
        preserve_dirty_value: matches!(html_tag, "input" | "textarea" | "select")
            && !attributes.iter().any(|attribute| attribute.name == "value"),
        controlled_checked: if html_tag == "input" {
            attributes
                .iter()
                .find(|attribute| attribute.name == "checked")
                .and_then(|attribute| match attribute.value {
                    Value::Bool(value) => Some(value),
                    _ => None,
                })
        } else {
            None
        },
    });
    if matches!(tag.as_str(), "Checkbox" | "Switch") {
        let spec = super::super::toggles::icon(tag);
        write!(out.classes, " {} {}", spec.size.class(), spec.tone.class()).unwrap();
        out.html.push_str(&super::super::icons::render(spec)?);
    } else if let Some(spec) = icon {
        out.html.push_str(&super::super::icons::render(spec)?);
    } else if let Some(text) = text_override {
        out.html.push_str(&escape(&text));
    } else {
        for (index, child) in children.iter().enumerate() {
            visit(
                child,
                format!("{content_path}/{index}"),
                item_value.clone(),
                next_select_value.clone(),
                session,
                ids,
                out,
            )?;
        }
    }
    if !["input", "hr", "img", "br"].contains(&html_tag) {
        write!(out.html, "</{html_tag}>").unwrap();
    } else if !children.is_empty() {
        return Err(format!("{tag} cannot have children"));
    }
    Ok(())
}
