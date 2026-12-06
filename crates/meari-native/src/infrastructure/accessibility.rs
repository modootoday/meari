//! AccessKit projection/action adapter fills the published shell's unimplemented action seam.
use crate::{domain::widgets, infrastructure::document::InteractiveDocument};
use accesskit::{Action, ActionData, ActionRequest, TreeUpdate};

pub fn tree(document: &InteractiveDocument) -> TreeUpdate {
    tree_with_title(document, None)
}

pub fn tree_with_title(document: &InteractiveDocument, title: Option<&str>) -> TreeUpdate {
    let mut update = document.renderer.document.build_accessibility_tree();
    let root_label = resolve_root_label(document, title);
    let (win_w, win_h) = document.renderer.document.get_viewport().window_size;
    if let Some((_, root)) = update.nodes.iter_mut().find(|(id, _)| id.0 == u64::MAX) {
        root.set_label(root_label);
        if win_w > 0 && win_h > 0 {
            root.set_bounds(accesskit::Rect::new(
                0.0,
                0.0,
                f64::from(win_w),
                f64::from(win_h),
            ));
        }
    }
    if let Some(info) = &mut update.tree {
        info.toolkit_name = Some("Meari Native".into());
        info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
    }
    let scale = f64::from(document.renderer.document.get_viewport().scale());
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let mut available = std::collections::BTreeSet::new();
    let mut node_indices = std::collections::HashMap::with_capacity(update.nodes.len());
    for (idx, (id, node)) in update.nodes.iter_mut().enumerate() {
        available.insert(id.0);
        node_indices.insert(id.0, idx);
        if id.0 == u64::MAX {
            continue;
        }
        let dom_id = blitz_dom::NodeId::from_u64(id.0);
        if let Some(dom) = document.renderer.document.get_node(dom_id) {
            if dom.attr(blitz_dom::LocalName::from("aria-hidden")) == Some("true") {
                node.set_hidden();
            }
            if dom.is_element()
                && dom.has_boxes()
                && let Some(rect) = document.renderer.document.get_client_bounding_rect(dom_id)
                && rect.width.is_finite()
                && rect.height.is_finite()
                && rect.width > 0.0
                && rect.height > 0.0
            {
                node.set_bounds(accesskit::Rect::new(
                    rect.x * scale,
                    rect.y * scale,
                    (rect.x + rect.width) * scale,
                    (rect.y + rect.height) * scale,
                ));
            }
            if node.role() == accesskit::Role::Status {
                node.set_live(accesskit::Live::Polite);
                if node.label().is_none()
                    && dom
                        .attr(blitz_dom::LocalName::from("aria-labelledby"))
                        .is_none()
                {
                    let text = dom.text_content();
                    if !text.trim().is_empty() {
                        node.set_label(text);
                    }
                }
            }
        }
    }
    let hidden_paths: Vec<&str> = document
        .elements()
        .iter()
        .filter(|ancestor| {
            ancestor
                .attributes
                .get("aria-hidden")
                .is_some_and(|v| v == "true")
        })
        .map(|ancestor| ancestor.path.as_str())
        .collect();
    let mut labelled_by_targets = Vec::new();
    for element in document.elements() {
        let Some(id) = document.renderer.document.get_element_by_id(&element.id) else {
            continue;
        };
        let Some(dom) = document.renderer.document.get_node(id) else {
            continue;
        };
        let Some(&node_idx) = node_indices.get(&id.as_u64()) else {
            continue;
        };
        let node = &mut update.nodes[node_idx].1;
        let disabled = element.attributes.contains_key("disabled")
            || element
                .attributes
                .get("aria-disabled")
                .is_some_and(|v| v == "true");
        let hidden = hidden_paths.iter().any(|ancestor| {
            element.path == *ancestor
                || (element.path.starts_with(ancestor)
                    && element.path.as_bytes().get(ancestor.len()) == Some(&b'/'))
        });
        if hidden {
            node.set_hidden();
            continue;
        }
        let current = element.attributes.get("aria-current").map(String::as_str);
        let current = match current {
            None | Some("") => None,
            Some(value)
                if value.eq_ignore_ascii_case("false")
                    || value.eq_ignore_ascii_case("undefined") =>
            {
                None
            }
            Some(value) if value.eq_ignore_ascii_case("page") => Some(accesskit::AriaCurrent::Page),
            Some(value) if value.eq_ignore_ascii_case("step") => Some(accesskit::AriaCurrent::Step),
            Some(value) if value.eq_ignore_ascii_case("location") => {
                Some(accesskit::AriaCurrent::Location)
            }
            Some(value) if value.eq_ignore_ascii_case("date") => Some(accesskit::AriaCurrent::Date),
            Some(value) if value.eq_ignore_ascii_case("time") => Some(accesskit::AriaCurrent::Time),
            Some(_) => Some(accesskit::AriaCurrent::True),
        };
        if let Some(current) = current {
            node.set_aria_current(current);
        } else {
            node.clear_aria_current();
        }
        let relation = |name: &str| -> Vec<accesskit::NodeId> {
            element
                .attributes
                .get(name)
                .into_iter()
                .flat_map(|value| value.split_whitespace())
                .filter_map(|id| document.renderer.document.get_element_by_id(id))
                .filter(|id| available.contains(&id.as_u64()))
                .map(|id| accesskit::NodeId(id.as_u64()))
                .collect()
        };
        let labels = relation("aria-labelledby");
        let explicit_labels = !labels.is_empty();
        if explicit_labels {
            node.clear_label();
            labelled_by_targets.extend(labels.iter().copied());
            node.set_labelled_by(labels);
        } else if let Some(label) = element
            .attributes
            .get("aria-label")
            .filter(|label| !label.trim().is_empty())
        {
            node.set_label(label.clone());
        } else if dom
            .element_data()
            .is_some_and(|data| data.name.local == blitz_dom::local_name!("img"))
            && let Some(alt) = element.attributes.get("alt")
        {
            if alt.is_empty()
                && !["role", "tabindex", "aria-describedby", "aria-labelledby"]
                    .iter()
                    .any(|name| element.attributes.contains_key(*name))
            {
                node.set_hidden();
                continue;
            }
            node.set_label(alt.clone());
        }
        let descriptions = relation("aria-describedby");
        if !descriptions.is_empty() {
            node.set_described_by(descriptions);
        }
        let role_attr = element.attributes.get("role").map(String::as_str);
        match role_attr {
            Some("img") => node.set_role(accesskit::Role::Image),
            Some("checkbox") | Some("switch") | Some("radio") => {
                node.set_role(if role_attr == Some("radio") {
                    accesskit::Role::RadioButton
                } else if role_attr == Some("switch") {
                    accesskit::Role::Switch
                } else {
                    accesskit::Role::CheckBox
                });
                node.set_toggled(
                    if element
                        .attributes
                        .get("aria-checked")
                        .is_some_and(|v| v == "true")
                    {
                        accesskit::Toggled::True
                    } else {
                        accesskit::Toggled::False
                    },
                );
            }
            Some("radiogroup") => node.set_role(accesskit::Role::RadioGroup),
            Some("group") => node.set_role(accesskit::Role::Group),
            Some("tab") => node.set_role(accesskit::Role::Tab),
            Some("tablist") => node.set_role(accesskit::Role::TabList),
            Some("tabpanel") => node.set_role(accesskit::Role::TabPanel),
            Some("status") => {
                node.set_role(accesskit::Role::Status);
                node.set_live(accesskit::Live::Polite);
            }
            Some("alert") => {
                node.set_role(accesskit::Role::Alert);
                node.set_live(accesskit::Live::Assertive);
            }
            _ => {}
        }
        match element
            .attributes
            .get("aria-orientation")
            .map(String::as_str)
        {
            Some("horizontal") => node.set_orientation(accesskit::Orientation::Horizontal),
            Some("vertical") => node.set_orientation(accesskit::Orientation::Vertical),
            _ => {}
        }
        if let Some(pressed) = element.attributes.get("aria-pressed").map(String::as_str)
            && matches!(pressed, "true" | "false")
        {
            node.set_toggled(if pressed == "true" {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            });
        }
        if element
            .attributes
            .get("aria-invalid")
            .is_some_and(|value| value == "true")
        {
            node.set_invalid(accesskit::Invalid::True);
        }
        if disabled {
            node.set_disabled();
        }
        let readonly = element.attributes.contains_key("readonly");
        if readonly {
            node.set_read_only();
        }
        if dom.is_focussable() && !disabled {
            node.add_action(Action::Focus);
        }
        let composite_action = document.session.owner(&element.path).is_some_and(|w| {
            w.trigger.as_ref() == Some(&element.path)
                || w.close_paths.contains(&element.path)
                || w.items.iter().any(|i| i.path == element.path)
        });
        let button = dom
            .element_data()
            .is_some_and(|element| element.name.local == blitz_dom::local_name!("button"));
        let tab = role_attr == Some("tab");
        let disclosure = document.disclosure_open(&element.path);
        if let Some(open) = disclosure {
            node.set_role(accesskit::Role::DisclosureTriangle);
            node.set_expanded(open);
            node.set_label(dom.text_content());
            if !disabled {
                node.add_action(Action::Click);
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
            }
        }
        let labelled_control = element.attributes.contains_key("data-toggle")
            || element.attributes.contains_key("data-file-input");
        if role_attr == Some("radio")
            && !explicit_labels
            && let Some(label) = document
                .elements()
                .iter()
                .find(|candidate| candidate.attributes.get("for") == Some(&element.id))
            && let Some(text) = document
                .renderer
                .document
                .get_element_by_id(&label.id)
                .and_then(|id| document.renderer.document.get_node(id))
                .map(|dom| dom.text_content())
        {
            node.set_label(text);
        }
        if (composite_action || button || tab)
            && !labelled_control
            && node.label().is_none()
            && !explicit_labels
        {
            node.set_label(dom.text_content());
        }
        if (composite_action || button || tab) && !disabled {
            node.add_action(Action::Focus);
            node.add_action(Action::Click);
            if element.attributes.contains_key("aria-expanded") {
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
            }
        }
        if matches!(
            node.role(),
            accesskit::Role::Status | accesskit::Role::Alert
        ) && node.label().is_none()
            && !explicit_labels
        {
            let text = dom.text_content();
            if !text.trim().is_empty() {
                node.set_label(text);
            }
        }
        let text_input = dom.element_data().and_then(|e| e.text_input_data());
        if text_input.is_some() || labelled_control {
            if node.label().is_none()
                && !explicit_labels
                && let Some(label) = document
                    .elements()
                    .iter()
                    .find(|e| e.attributes.get("for") == Some(&element.id))
                && let Some(text) = document
                    .renderer
                    .document
                    .get_element_by_id(&label.id)
                    .and_then(|id| document.renderer.document.get_node(id))
                    .map(|node| node.text_content())
            {
                node.set_label(text);
            }
            if let Some(placeholder) = element
                .attributes
                .get("placeholder")
                .filter(|value| !value.is_empty())
            {
                node.set_placeholder(placeholder.clone());
            }
            if let Some(input_data) = text_input {
                node.set_value(input_data.editor.raw_text().to_owned());
            } else if let Some(value) = document
                .input_values
                .get(&element.path)
                .or_else(|| element.attributes.get("value"))
            {
                node.set_value(value.clone());
            }
            if !disabled && !readonly && !labelled_control {
                node.add_action(Action::SetValue);
            }
            if let Some(files) = document.file_values.get(&element.path) {
                node.set_value(
                    files
                        .iter()
                        .map(|f| f.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
        }
    }
    for target_id in labelled_by_targets {
        let Some(&idx) = node_indices.get(&target_id.0) else {
            continue;
        };
        let Some(dom) = document
            .renderer
            .document
            .get_node(blitz_dom::NodeId::from_u64(target_id.0))
        else {
            continue;
        };
        let target = &mut update.nodes[idx].1;
        if target.role() == accesskit::Role::Label {
            if target.value().is_none() {
                let text = dom.text_content();
                if !text.trim().is_empty() {
                    target.set_value(text);
                }
            }
        } else if target.label().is_none() {
            let text = dom.text_content();
            if !text.trim().is_empty() {
                target.set_label(text);
            }
        }
    }
    if !available.contains(&update.focus.0) {
        update.focus = accesskit::NodeId(u64::MAX);
    }
    update
}

fn resolve_root_label(document: &InteractiveDocument, title: Option<&str>) -> String {
    title
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            document
                .window_title
                .as_deref()
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            document
                .renderer
                .document
                .find_title_node()
                .map(|node| node.text_content())
                .filter(|text| !text.trim().is_empty())
        })
        .unwrap_or_else(|| crate::application::WindowOptions::default().title)
}

pub fn act(document: &mut InteractiveDocument, request: &ActionRequest) -> Result<(), String> {
    let path = document
        .elements()
        .iter()
        .find(|e| {
            document
                .renderer
                .document
                .get_element_by_id(&e.id)
                .is_some_and(|id| id.as_u64() == request.target_node.0)
        })
        .map(|e| e.path.clone())
        .ok_or("accessibility target no longer exists")?;
    let supported = tree(document)
        .nodes
        .iter()
        .find(|(id, _)| *id == request.target_node)
        .is_some_and(|(_, node)| node.supports_action(request.action));
    if !supported {
        return Err("accessibility action is not supported by this target".into());
    }
    match request.action {
        Action::Expand | Action::Collapse => {
            let open = if let Some(open) = document.disclosure_open(&path) {
                open
            } else {
                document
                    .session
                    .owner(&path)
                    .ok_or("expand target has no widget")?
                    .open
            };
            if open != (request.action == Action::Expand) {
                document.dispatch(widgets::Action::Activate { path })?;
            }
        }
        Action::Click => {
            document.dispatch(widgets::Action::Activate { path })?;
        }
        Action::Focus => {
            document.focus_path(&path)?;
        }
        Action::SetValue => {
            let Some(ActionData::Value(value)) = &request.data else {
                return Err("SetValue requires a value payload".into());
            };
            document.set_input_value(&path, value)?;
        }
        _ => return Err("accessibility action adapter is not implemented".into()),
    }
    Ok(())
}
