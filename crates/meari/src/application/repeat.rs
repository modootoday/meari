//! Expand validated source repeats only in the bound runtime projection.
use super::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, ITEM_CLICK_ATTRIBUTE, ItemClickSpec,
    STATE_CLICK_ATTRIBUTE, merge_class_attribute,
};
use crate::domain::{
    Attribute, Component, Node, NodeKind, Value, build::ContentHash, component_state::StateValue,
};
use std::collections::{BTreeMap, BTreeSet};

pub const IDENTITY_ATTRIBUTE: &str = "data-meari-repeat";

pub(super) fn expand(component: &mut Component, scope: Option<&str>) -> Result<(), String> {
    expand_with_raw_items(component, scope, &BTreeMap::new())
}

pub(super) fn expand_with_raw_items(
    component: &mut Component,
    scope: Option<&str>,
    raw_items: &BTreeMap<String, Vec<BTreeMap<String, StateValue>>>,
) -> Result<(), String> {
    fn slot(
        value: &mut Value,
        scope: &str,
        path: &str,
        count: &mut usize,
        depth: usize,
        raw_items: &BTreeMap<String, Vec<BTreeMap<String, StateValue>>>,
    ) -> Result<(), String> {
        if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) = value {
            let mut next = Vec::new();
            for (index, child) in std::mem::take(nodes).into_iter().enumerate() {
                next.extend(visit(
                    child,
                    scope,
                    &format!("{path}/{index}"),
                    count,
                    depth + 1,
                    raw_items,
                )?);
            }
            *nodes = next;
        }
        Ok(())
    }

    fn substitute_carriers(
        node: &mut Node,
        item: &str,
        value: &Value,
        raw_fields: Option<&BTreeMap<String, StateValue>>,
    ) -> Result<(), String> {
        match &mut node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => {
                if repeat.item != item {
                    substitute_carriers(&mut repeat.template, item, value, raw_fields)?;
                }
            }
            NodeKind::Text(Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(
                nodes,
            ))) => {
                for child in nodes {
                    substitute_carriers(child, item, value, raw_fields)?;
                }
            }
            NodeKind::Text(_) => {}
            NodeKind::Element {
                tag,
                attributes,
                children,
            } => {
                let is_button = matches!(tag.as_str(), "button" | "Button");
                let mut resolved_classes = Vec::new();
                let mut resolved_clicks = Vec::new();
                let mut remove_indices = Vec::new();
                for (index, attribute) in attributes.iter_mut().enumerate() {
                    if attribute.name == CLASS_CONDITION_ATTRIBUTE
                        && let Value::String(raw) = &mut attribute.value
                    {
                        let mut cond = ClassCondition::decode(raw)?;
                        cond.test.substitute_local(item, value)?;
                        if !cond.test.is_unresolved() && !cond.test.contains_state() {
                            if let Some(chosen) = cond.evaluate_if_ready(&BTreeMap::new())? {
                                resolved_classes.push(chosen.to_owned());
                            }
                            remove_indices.push(index);
                        } else {
                            *raw = cond.encode();
                        }
                    } else if attribute.name == ITEM_CLICK_ATTRIBUTE
                        && let Value::String(raw) = &attribute.value
                    {
                        let spec = ItemClickSpec::decode(raw)?;
                        if spec.item == item {
                            let event = spec.resolve_for_record(value, raw_fields)?;
                            resolved_clicks.push(event);
                            remove_indices.push(index);
                        }
                    } else if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(
                        nodes,
                    )) = &mut attribute.value
                    {
                        for child in nodes {
                            substitute_carriers(child, item, value, raw_fields)?;
                        }
                    }
                }
                for index in remove_indices.into_iter().rev() {
                    attributes.remove(index);
                }
                for cls in resolved_classes {
                    merge_class_attribute(attributes, &cls);
                }
                for event in resolved_clicks {
                    if is_button {
                        attributes.push(Attribute {
                            name: "onClick".into(),
                            value: Value::Event(event),
                        });
                    } else {
                        attributes.push(Attribute {
                            name: STATE_CLICK_ATTRIBUTE.into(),
                            value: Value::String(serde_json::to_string(&event).unwrap()),
                        });
                    }
                }
                for child in children {
                    substitute_carriers(child, item, value, raw_fields)?;
                }
            }
        }
        Ok(())
    }

    fn visit(
        mut node: Node,
        scope: &str,
        path: &str,
        count: &mut usize,
        depth: usize,
        raw_items: &BTreeMap<String, Vec<BTreeMap<String, StateValue>>>,
    ) -> Result<Vec<Node>, String> {
        *count += 1;
        if *count > 16384 || depth > 128 {
            return Err("repeat projection exceeds node/depth budget".into());
        }
        let resolve = |value: &mut Value| -> Result<(), String> {
            if let Value::Predicate(expression) = value
                && !expression.contains_local()
                && !expression.contains_state()
            {
                *value = Value::Bool(
                    expression
                        .evaluate(&BTreeMap::new())
                        .map_err(|error| error.message)?,
                );
            }
            if let Value::Member(member) = value {
                *value = member
                    .bound()?
                    .ok_or("repeat record member was not bound")?;
            }
            Ok(())
        };
        match &mut node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => resolve(&mut repeat.source)?,
            NodeKind::Text(value) => resolve(value)?,
            NodeKind::Element { attributes, .. } => {
                for attribute in attributes {
                    resolve(&mut attribute.value)?;
                }
            }
        }
        if let NodeKind::Text(Value::Repeat(repeat)) = &node.kind {
            if matches!(repeat.source, Value::State(_)) {
                return Ok(vec![node]);
            }
            let Value::Array(array) = &repeat.source else {
                return Err("repeat source was not bound".into());
            };
            array.validate()?;
            let raw_list = raw_items.get(path);
            let mut keys = BTreeSet::new();
            let mut key_bytes = 0usize;
            let mut output = Vec::with_capacity(array.items.len());
            for (item_index, value) in array.items.iter().enumerate() {
                let key_value = if repeat.key_path.is_empty() {
                    value.clone()
                } else {
                    crate::domain::member_value::MemberValue {
                        root: Box::new(value.clone()),
                        path: repeat.key_path.clone(),
                    }
                    .bound()?
                    .ok_or("repeat key record was not bound")?
                };
                let Value::String(key) = key_value else {
                    return Err("repeat item key requires string elements".into());
                };
                key_bytes = key_bytes
                    .checked_add(key.len())
                    .ok_or("repeat key bytes overflow")?;
                if key.len() > 4096 || key_bytes > 1024 * 1024 || !keys.insert(key.clone()) {
                    return Err("repeat keys must be unique and within byte budgets".into());
                }
                let mut template = repeat.template.clone();
                crate::domain::repeat::substitute_local(&mut template, &repeat.item, value);
                let raw_fields = raw_list.and_then(|list| list.get(item_index));
                substitute_carriers(&mut template, &repeat.item, value, raw_fields)?;
                let identity = ContentHash::of(
                    &serde_json::to_vec(&(scope, path, key)).map_err(|error| error.to_string())?,
                );
                let NodeKind::Element { attributes, .. } = &mut template.kind else {
                    return Err("repeat template requires an element".into());
                };
                if attributes
                    .iter()
                    .any(|attribute| attribute.name == IDENTITY_ATTRIBUTE)
                {
                    return Err("repeat identity attribute is reserved".into());
                }
                attributes.push(Attribute {
                    name: IDENTITY_ATTRIBUTE.into(),
                    value: Value::String(identity.as_str().into()),
                });
                output.extend(visit(
                    template,
                    scope,
                    &format!("{path}/key:{}", identity.as_str()),
                    count,
                    depth + 1,
                    raw_items,
                )?);
            }
            return Ok(output);
        }
        let mut node = node;
        if let NodeKind::Text(value) = &mut node.kind {
            slot(
                value,
                scope,
                &format!("{path}/slot"),
                count,
                depth,
                raw_items,
            )?;
        }
        if let NodeKind::Element {
            children,
            attributes,
            ..
        } = &mut node.kind
        {
            for attribute in attributes {
                slot(
                    &mut attribute.value,
                    scope,
                    &format!("{path}/slot:{}", attribute.name),
                    count,
                    depth,
                    raw_items,
                )?;
            }
            let mut next = Vec::new();
            for (index, child) in std::mem::take(children).into_iter().enumerate() {
                next.extend(visit(
                    child,
                    scope,
                    &format!("{path}/{index}"),
                    count,
                    depth + 1,
                    raw_items,
                )?);
            }
            *children = next;
        }
        Ok(vec![node])
    }
    let mut roots = visit(
        component.root.clone(),
        scope.unwrap_or(&component.name),
        "0",
        &mut 0,
        0,
        raw_items,
    )?;
    if roots.len() != 1 {
        return Err("component requires one root".into());
    }
    component.root = roots.remove(0);
    Ok(())
}
