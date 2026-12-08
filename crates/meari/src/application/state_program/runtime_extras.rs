//! Runtime helpers for structured object-array lists, payload reducers, and carrier projection.
use super::hooks_runtime::{
    ERROR_BOUNDARY_ATTRIBUTE, ErrorBoundaryAttachment, FORWARD_REF_ATTRIBUTE, ForwardRefAttachment,
    HOOK_RUNTIME_ATTRIBUTE, MEMO_BIND_ATTRIBUTE, boundary_state_str, render_memo_value,
};
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, INPUT_BLUR_ATTRIBUTE, INTERACTIVE_BLUR_ATTRIBUTE,
    INTERACTIVE_EVENT_PREFIX, ITEM_CLICK_ATTRIBUTE, REF_ATTRIBUTE, STATE_BLUR_ATTRIBUTE,
    STATE_CLICK_ATTRIBUTE, STATE_EVENT_PREFIX, decode_interactive_event,
    interactive_kind_from_slug, merge_class_attribute,
};
use crate::domain::{
    Attribute, Node, NodeKind, Prop, PropType, Value,
    array_value::ArrayValue,
    component_state::{StateAction, StateValue},
    effects::AsyncBoundaryState,
    hook_expression::{Entry, Expression, Kind},
    input_event::InputStateBinding,
    interaction_events::{InteractiveEventBinding, InteractiveEventKind},
    record_value::RecordValue,
    state_program::{ReducerActionPayload, ReducerSpec, StateEvent},
};
use std::collections::BTreeMap;

/// Collects state binding names referenced as a `Value::Repeat` source.
pub(super) fn repeat_state_sources(
    node: &crate::domain::Node,
) -> std::collections::BTreeSet<String> {
    use crate::domain::{Node, NodeKind, node_slots::NodeSlot};
    fn visit(node: &Node, out: &mut std::collections::BTreeSet<String>) {
        match &node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => {
                if let Value::State(name) = &repeat.source {
                    out.insert(name.clone());
                }
                visit(&repeat.template, out);
            }
            NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
                nodes.iter().for_each(|c| visit(c, out));
            }
            NodeKind::Text(_) => {}
            NodeKind::Element {
                attributes,
                children,
                ..
            } => {
                for attribute in attributes {
                    if let Value::NodeSlot(NodeSlot::Content(nodes)) = &attribute.value {
                        nodes.iter().for_each(|c| visit(c, out));
                    }
                }
                children.iter().for_each(|c| visit(c, out));
            }
        }
    }
    let mut out = std::collections::BTreeSet::new();
    visit(node, &mut out);
    out
}

/// Converts a structured literal `StateValue` into a JSON `StateValue` suitable for `StateSchema`
/// ONLY when admitted as a repeat object-array source or reducer slot.
pub(super) fn schema_initial(value: &StateValue, admit_object_array: bool) -> StateValue {
    match value {
        StateValue::Structured(expr) if admit_object_array && is_object_array(value) => {
            hook_expr_to_json(expr)
                .map(StateValue::Json)
                .unwrap_or_else(|| value.clone())
        }
        other => other.clone(),
    }
}

fn hook_expr_to_json(expr: &Expression) -> Option<serde_json::Value> {
    match &expr.kind {
        Kind::Null => Some(serde_json::Value::Null),
        Kind::Boolean(b) => Some(serde_json::Value::Bool(*b)),
        Kind::Text(s) => Some(serde_json::Value::String(s.clone())),
        Kind::Number(bits) => {
            serde_json::Number::from_f64(f64::from_bits(*bits)).map(serde_json::Value::Number)
        }
        Kind::Array(items) => items
            .iter()
            .map(hook_expr_to_json)
            .collect::<Option<Vec<_>>>()
            .map(serde_json::Value::Array),
        Kind::Record(entries) => {
            let mut map = serde_json::Map::new();
            for entry in entries {
                let Entry::Field { key, value } = entry else {
                    return None;
                };
                map.insert(key.clone(), hook_expr_to_json(value)?);
            }
            Some(serde_json::Value::Object(map))
        }
        _ => None,
    }
}

pub(super) fn is_object_array(value: &StateValue) -> bool {
    object_array_items(value).is_some()
}

/// Converts a state value holding an array of flat scalar objects into an `ArrayValue`
/// plus raw typed scalar fields for each item.
pub(super) fn object_array_items(
    value: &StateValue,
) -> Option<(ArrayValue, Vec<BTreeMap<String, StateValue>>)> {
    match value {
        StateValue::Json(serde_json::Value::Array(items)) if !items.is_empty() => {
            json_object_array(items)
        }
        StateValue::Structured(expr) => {
            let json = hook_expr_to_json(expr)?;
            let serde_json::Value::Array(items) = json else {
                return None;
            };
            if items.is_empty() {
                return None;
            }
            json_object_array(&items)
        }
        _ => None,
    }
}

fn json_object_array(
    items: &[serde_json::Value],
) -> Option<(ArrayValue, Vec<BTreeMap<String, StateValue>>)> {
    let mut records = Vec::with_capacity(items.len());
    let mut raw_list = Vec::with_capacity(items.len());
    let mut element_schema: Option<Vec<Prop>> = None;
    for item in items {
        let serde_json::Value::Object(map) = item else {
            return None;
        };
        let mut schema = Vec::with_capacity(map.len());
        let mut fields = BTreeMap::new();
        let mut raw_fields = BTreeMap::new();
        for (key, val) in map {
            let (kind, rendered, raw) = match val {
                serde_json::Value::String(s) => (
                    PropType::String,
                    Value::String(s.clone()),
                    StateValue::String(s.clone()),
                ),
                serde_json::Value::Bool(b) => {
                    (PropType::Bool, Value::Bool(*b), StateValue::Bool(*b))
                }
                serde_json::Value::Number(n) => {
                    let state_val = StateValue::Number(n.clone());
                    let rendered = crate::domain::state_program::render_value(&state_val).ok()?;
                    (PropType::String, rendered, state_val)
                }
                _ => return None,
            };
            schema.push(Prop {
                name: key.clone(),
                kind,
            });
            fields.insert(key.clone(), rendered);
            raw_fields.insert(key.clone(), raw);
        }
        let record = RecordValue::new(schema.clone(), fields).ok()?;
        match &element_schema {
            None => element_schema = Some(schema),
            Some(expected) => {
                if PropType::Record(expected.clone()) != record.kind() {
                    return None;
                }
            }
        }
        records.push(Value::Record(record));
        raw_list.push(raw_fields);
    }
    let element = PropType::Record(element_schema?);
    let array = ArrayValue {
        element,
        items: records,
    };
    array.validate().ok()?;
    Some((array, raw_list))
}

/// Evaluates a `StateUpdate::DispatchPayload` against declared `Component.reducers`.
pub(super) fn dispatch_reducer_payload(
    setter: &str,
    payload: &ReducerActionPayload,
    reducers: &[ReducerSpec],
    values: &BTreeMap<String, StateValue>,
) -> Result<StateAction, String> {
    payload.validate()?;
    let spec = reducers
        .iter()
        .find(|spec| spec.dispatch == setter)
        .ok_or("unknown reducer dispatch setter")?;
    let branch = spec
        .branches
        .iter()
        .find(|branch| branch.action_type == payload.action_type)
        .ok_or("unknown reducer action_type")?;
    branch.matches_payload(payload)?;
    let previous = values.get(&spec.name).unwrap_or(&spec.initial);
    let next = eval_reducer_expression(&branch.next_state, previous, payload, values, 0)?;
    let expected = schema_initial(&spec.initial, false);
    if next.kind() != expected.kind() {
        return Err("reducer transition produced a mismatched state type".into());
    }
    Ok(StateAction::Set {
        slot: spec.name.clone(),
        value: next,
    })
}

fn eval_reducer_expression(
    expr: &Expression,
    previous: &StateValue,
    payload: &ReducerActionPayload,
    values: &BTreeMap<String, StateValue>,
    depth: usize,
) -> Result<StateValue, String> {
    if depth > 64 {
        return Err("reducer expression depth exceeds 64".into());
    }
    match &expr.kind {
        Kind::Boolean(b) => Ok(StateValue::Bool(*b)),
        Kind::Text(s) => Ok(StateValue::String(s.clone())),
        Kind::Number(bits) => serde_json::Number::from_f64(f64::from_bits(*bits))
            .map(StateValue::Number)
            .ok_or_else(|| "non-finite reducer number".into()),
        Kind::Previous => Ok(previous.clone()),
        Kind::State(name) => {
            if let Some(val) = payload.fields.get(name) {
                Ok(val.clone())
            } else if let Some(val) = values.get(name) {
                Ok(val.clone())
            } else {
                Err(format!("unknown reducer state or payload field: {name}"))
            }
        }
        Kind::Field { target, key } => {
            if matches!(&target.kind, Kind::State(name) if name == "action") {
                if key == "type" {
                    return Ok(StateValue::String(payload.action_type.clone()));
                }
                return payload
                    .fields
                    .get(key)
                    .cloned()
                    .ok_or_else(|| format!("missing reducer payload field: {key}"));
            }
            Err("unsupported field access in reducer branch".into())
        }
        Kind::Not(inner) => {
            let val = eval_reducer_expression(inner, previous, payload, values, depth + 1)?;
            let StateValue::Bool(flag) = val else {
                return Err("reducer logical not requires bool".into());
            };
            Ok(StateValue::Bool(!flag))
        }
        Kind::Add { left, right } => {
            let l = eval_reducer_expression(left, previous, payload, values, depth + 1)?;
            let r = eval_reducer_expression(right, previous, payload, values, depth + 1)?;
            match (l, r) {
                (StateValue::Number(a), StateValue::Number(b)) => {
                    let sum =
                        a.as_f64().ok_or("invalid number")? + b.as_f64().ok_or("invalid number")?;
                    serde_json::Number::from_f64(sum)
                        .map(StateValue::Number)
                        .ok_or_else(|| "non-finite reducer sum".into())
                }
                (StateValue::String(a), StateValue::String(b)) => {
                    Ok(StateValue::String(format!("{a}{b}")))
                }
                _ => Err("reducer addition requires matching numeric or string operands".into()),
            }
        }
        Kind::Array(_) | Kind::Record(_) => hook_expr_to_json(expr)
            .map(StateValue::Json)
            .ok_or_else(|| "structured reducer result must be plain data".into()),
        Kind::Null | Kind::Undefined | Kind::Element { .. } => {
            Err("unsupported expression kind in reducer branch".into())
        }
    }
}

pub(super) struct ProjectionCarriers<'a> {
    pub(super) events: &'a mut BTreeMap<String, StateEvent>,
    pub(super) refs: &'a mut BTreeMap<String, String>,
    pub(super) interactive_events: &'a mut BTreeMap<String, Vec<InteractiveEventBinding>>,
    pub(super) interactive_state_events:
        &'a mut BTreeMap<String, Vec<(InteractiveEventKind, StateEvent)>>,
    pub(super) blur_events: &'a mut BTreeMap<String, StateEvent>,
    pub(super) blur_inputs: &'a mut BTreeMap<String, InputStateBinding>,
}

/// Extracts and strips carrier attributes on an element during `StateProgram::project_bindings`.
pub(super) fn project_element_carriers(
    path: &str,
    attributes: &mut Vec<Attribute>,
    values: &BTreeMap<String, StateValue>,
    defer_hook_events: bool,
    out: &mut ProjectionCarriers<'_>,
) -> Result<(), String> {
    let mut resolved_classes = Vec::new();
    for attribute in attributes.iter() {
        let Value::String(raw) = &attribute.value else {
            continue;
        };
        if attribute.name == REF_ATTRIBUTE {
            out.refs.insert(raw.clone(), path.to_owned());
        } else if attribute.name == CLASS_CONDITION_ATTRIBUTE {
            let cond = ClassCondition::decode(raw)?;
            let chosen = cond
                .evaluate_if_ready(values)?
                .ok_or("unresolved className condition in projection")?;
            resolved_classes.push(chosen.to_owned());
        } else if attribute.name == STATE_CLICK_ATTRIBUTE {
            let event: StateEvent = serde_json::from_str(raw).map_err(|error| error.to_string())?;
            let captured = if defer_hook_events {
                event
            } else {
                event.capture(values)?
            };
            out.events.insert(path.to_owned(), captured);
        } else if attribute.name == STATE_BLUR_ATTRIBUTE {
            let event: StateEvent = serde_json::from_str(raw).map_err(|error| error.to_string())?;
            let captured = if defer_hook_events {
                event
            } else {
                event.capture(values)?
            };
            out.blur_events.insert(path.to_owned(), captured);
        } else if attribute.name == INPUT_BLUR_ATTRIBUTE {
            let binding: InputStateBinding =
                serde_json::from_str(raw).map_err(|error| error.to_string())?;
            out.blur_inputs.insert(path.to_owned(), binding);
        } else if let Some(slug) = attribute.name.strip_prefix(STATE_EVENT_PREFIX) {
            if let Some(kind) = interactive_kind_from_slug(slug) {
                let event: StateEvent =
                    serde_json::from_str(raw).map_err(|error| error.to_string())?;
                let captured = if defer_hook_events {
                    event
                } else {
                    event.capture(values)?
                };
                out.interactive_state_events
                    .entry(path.to_owned())
                    .or_default()
                    .push((kind, captured));
            }
        } else if attribute.name == INTERACTIVE_BLUR_ATTRIBUTE {
            let binding = decode_interactive_event(raw)?;
            out.interactive_events
                .entry(path.to_owned())
                .or_default()
                .push(binding);
        } else if let Some(slug) = attribute.name.strip_prefix(INTERACTIVE_EVENT_PREFIX)
            && let Some(_kind) = interactive_kind_from_slug(slug)
        {
            let binding = decode_interactive_event(raw)?;
            out.interactive_events
                .entry(path.to_owned())
                .or_default()
                .push(binding);
        }
    }
    attributes.retain(|attribute| {
        attribute.name != CLASS_CONDITION_ATTRIBUTE
            && attribute.name != ITEM_CLICK_ATTRIBUTE
            && attribute.name != INPUT_BLUR_ATTRIBUTE
            && !attribute.name.starts_with(STATE_EVENT_PREFIX)
            && !attribute.name.starts_with(INTERACTIVE_EVENT_PREFIX)
    });
    for cls in resolved_classes {
        merge_class_attribute(attributes, &cls);
    }
    Ok(())
}

pub(super) fn project_error_boundary(
    tag: &mut String,
    attributes: &mut Vec<Attribute>,
    children: &mut Vec<Node>,
    boundary_states: &BTreeMap<String, AsyncBoundaryState>,
) -> Result<(), String> {
    let mut attachment: Option<ErrorBoundaryAttachment> = None;
    let mut fallback_nodes: Option<Vec<Node>> = None;
    let mut pending_nodes: Option<Vec<Node>> = None;
    for attr in attributes.iter() {
        if attr.name == ERROR_BOUNDARY_ATTRIBUTE
            && let Value::String(raw) = &attr.value
        {
            attachment = Some(
                serde_json::from_str(raw)
                    .map_err(|e| format!("invalid error boundary carrier: {e}"))?,
            );
        } else if attr.name == "fallback"
            && let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) =
                &attr.value
        {
            fallback_nodes = Some(nodes.clone());
        } else if attr.name == "pendingFallback"
            && let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) =
                &attr.value
        {
            pending_nodes = Some(nodes.clone());
        }
    }
    attributes.retain(|attr| {
        !matches!(
            attr.name.as_str(),
            "fallback"
                | "pendingFallback"
                | "resetKeys"
                | "status"
                | "boundaryState"
                | "fallbackName"
        ) && attr.name != ERROR_BOUNDARY_ATTRIBUTE
    });
    let state = attachment
        .as_ref()
        .and_then(|att| boundary_states.get(&att.id).copied())
        .unwrap_or(AsyncBoundaryState::Idle);
    *tag = "div".into();
    if let Some(att) = &attachment {
        attributes.push(Attribute {
            name: "data-boundary-id".into(),
            value: Value::String(att.id.clone()),
        });
    }
    attributes.push(Attribute {
        name: "data-boundary-state".into(),
        value: Value::String(boundary_state_str(state).into()),
    });
    if state == AsyncBoundaryState::Failed
        && let Some(nodes) = fallback_nodes
    {
        *children = nodes;
    } else if state == AsyncBoundaryState::Pending
        && let Some(nodes) = pending_nodes
    {
        *children = nodes;
    }
    Ok(())
}

pub(super) fn project_hook_carriers(
    path: &str,
    attributes: &mut Vec<Attribute>,
    children: &mut Vec<Node>,
    memo_values: &BTreeMap<String, StateValue>,
    refs: &mut BTreeMap<String, String>,
    forward_refs: &mut BTreeMap<String, ForwardRefAttachment>,
) -> Result<(), String> {
    let mut memo_bind: Option<super::hooks_runtime::MemoElementBindings> = None;
    for attr in attributes.iter() {
        let Value::String(raw) = &attr.value else {
            continue;
        };
        if attr.name == MEMO_BIND_ATTRIBUTE {
            memo_bind = Some(
                serde_json::from_str(raw).map_err(|e| format!("invalid memo bind carrier: {e}"))?,
            );
        } else if attr.name == FORWARD_REF_ATTRIBUTE {
            let fwd: ForwardRefAttachment = serde_json::from_str(raw)
                .map_err(|e| format!("invalid forwardRef carrier: {e}"))?;
            refs.insert(fwd.ref_name.clone(), path.to_owned());
            forward_refs.insert(fwd.ref_name.clone(), fwd);
        }
    }
    attributes
        .retain(|attr| attr.name != HOOK_RUNTIME_ATTRIBUTE && attr.name != MEMO_BIND_ATTRIBUTE);
    if let Some(bind) = memo_bind {
        if let Some(memo_name) = bind.text_memo
            && let Some(val) = memo_values.get(&memo_name)
        {
            let rendered = render_memo_value(val)?;
            if let Some(first_text) = children
                .iter_mut()
                .find(|child| matches!(child.kind, NodeKind::Text(_)))
            {
                first_text.kind = NodeKind::Text(rendered);
            } else {
                children.insert(
                    0,
                    Node {
                        kind: NodeKind::Text(rendered),
                        span: crate::domain::Span::default(),
                    },
                );
            }
        }
        for (attr_name, memo_name) in bind.attr_memos {
            if let Some(val) = memo_values.get(&memo_name) {
                let rendered = render_memo_value(val)?;
                if let Some(existing) = attributes.iter_mut().find(|a| a.name == attr_name) {
                    existing.value = rendered;
                } else {
                    attributes.push(Attribute {
                        name: attr_name,
                        value: rendered,
                    });
                }
            }
        }
    }
    Ok(())
}
