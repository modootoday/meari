//! Compile-time expansion of static literal string/object arrays in `.map()`.
use super::super::{err, state};
use super::repeat::parse_with_source;
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, ITEM_CLICK_ATTRIBUTE, ItemClickSpec,
    merge_class_attribute,
};
use crate::domain::{
    Attribute, Diagnostic, Node, NodeKind, Prop, PropType, Value, component_state::StateValue,
    node_slots::NodeSlot, record_value::RecordValue,
};
use oxc_ast::ast::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct StaticObjectItem {
    pub(super) record: Value,
    pub(super) raw_fields: BTreeMap<String, StateValue>,
}

pub(super) fn static_string_items(expression: &Expression<'_>) -> Option<Vec<String>> {
    let Expression::CallExpression(call) = expression else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::ArrayExpression(array) = &member.object else {
        return None;
    };
    array
        .elements
        .iter()
        .map(|item| match item.as_expression() {
            Some(Expression::StringLiteral(value)) => Some(value.value.to_string()),
            _ => None,
        })
        .collect()
}

pub(super) fn static_object_items(
    expression: &Expression<'_>,
) -> Result<Option<Vec<StaticObjectItem>>, Diagnostic> {
    let Expression::CallExpression(call) = expression else {
        return Ok(None);
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return Ok(None);
    };
    let Expression::ArrayExpression(array) = &member.object else {
        return Ok(None);
    };
    if array.elements.is_empty() {
        return Ok(None);
    }
    if !array
        .elements
        .iter()
        .all(|el| matches!(el.as_expression(), Some(Expression::ObjectExpression(_))))
    {
        return Ok(None);
    }
    let mut items = Vec::with_capacity(array.elements.len());
    for element in &array.elements {
        let Some(Expression::ObjectExpression(object)) = element.as_expression() else {
            unreachable!()
        };
        let mut schema = Vec::new();
        let mut fields = BTreeMap::new();
        let mut raw_fields = BTreeMap::new();
        for prop in &object.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                return Err(err(prop, "spread in static object array item unsupported"));
            };
            if prop.kind != PropertyKind::Init || prop.method || prop.computed || prop.shorthand {
                return Err(err(
                    prop.as_ref(),
                    "plain scalar property required in static object array",
                ));
            }
            let key = match &prop.key {
                PropertyKey::StaticIdentifier(id) => id.name.to_string(),
                PropertyKey::StringLiteral(s) => s.value.to_string(),
                _ => return Err(err(prop.as_ref(), "static identifier key required")),
            };
            let state_val = state::literal(&prop.value)?;
            let (kind, val) = match &state_val {
                StateValue::String(s) => (PropType::String, Value::String(s.clone())),
                StateValue::Bool(b) => (PropType::Bool, Value::Bool(*b)),
                StateValue::Number(_) => {
                    let rendered = crate::domain::state_program::render_value(&state_val)
                        .map_err(|msg| err(&prop.value, &msg))?;
                    (PropType::String, rendered)
                }
                _ => {
                    return Err(err(
                        &prop.value,
                        "static object array fields must be string, number, or boolean",
                    ));
                }
            };
            schema.push(Prop {
                name: key.clone(),
                kind,
            });
            fields.insert(key.clone(), val);
            raw_fields.insert(key, state_val);
        }
        let record = RecordValue::new(schema, fields).map_err(|msg| err(object.as_ref(), &msg))?;
        items.push(StaticObjectItem {
            record: Value::Record(record),
            raw_fields,
        });
    }
    Ok(Some(items))
}

pub(super) fn expand_strings(
    expression: &Expression<'_>,
    items: Vec<String>,
) -> Result<Vec<Node>, Diagnostic> {
    let Expression::CallExpression(call) = expression else {
        unreachable!()
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        unreachable!()
    };
    if items.len() > 1024 {
        return Err(err(expression, "static map exceeds 1024 items"));
    }
    let repeat = parse_with_source(expression, Value::String(String::new()))?;
    let mut seen = BTreeSet::new();
    let mut nodes = Vec::with_capacity(items.len());
    for item in items {
        if !repeat.key_path.is_empty() || !seen.insert(item.clone()) {
            return Err(err(
                &member.object,
                "static map requires unique string keys",
            ));
        }
        let mut node = repeat.template.clone();
        let val = Value::String(item.clone());
        crate::domain::repeat::substitute_local(&mut node, &repeat.item, &val);
        resolve_static_carriers(&mut node, &repeat.item, &val, None, expression)?;
        nodes.push(node);
    }
    Ok(nodes)
}

pub(super) fn expand_objects(
    expression: &Expression<'_>,
    items: Vec<StaticObjectItem>,
) -> Result<Vec<Node>, Diagnostic> {
    let Expression::CallExpression(call) = expression else {
        unreachable!()
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        unreachable!()
    };
    if items.len() > 1024 {
        return Err(err(expression, "static map exceeds 1024 items"));
    }
    let repeat = parse_with_source(expression, Value::String(String::new()))?;
    if repeat.key_path.is_empty() {
        return Err(err(
            &member.object,
            "object array map requires a string field key such as key={item.id}",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut nodes = Vec::with_capacity(items.len());
    for item in items {
        let key_value = crate::domain::member_value::MemberValue {
            root: Box::new(item.record.clone()),
            path: repeat.key_path.clone(),
        }
        .bound()
        .map_err(|msg| err(&member.object, &msg))?;
        let Some(Value::String(key)) = key_value else {
            return Err(err(
                &member.object,
                "object array map key must resolve to a string",
            ));
        };
        if !seen.insert(key) {
            return Err(err(
                &member.object,
                "static object map requires unique string keys",
            ));
        }
        let mut node = repeat.template.clone();
        crate::domain::repeat::substitute_local(&mut node, &repeat.item, &item.record);
        resolve_static_members(&mut node, expression)?;
        resolve_static_carriers(
            &mut node,
            &repeat.item,
            &item.record,
            Some(&item.raw_fields),
            expression,
        )?;
        nodes.push(node);
    }
    Ok(nodes)
}

fn resolve_static_members(node: &mut Node, source: &Expression<'_>) -> Result<(), Diagnostic> {
    let resolve = |val: &mut Value| -> Result<(), Diagnostic> {
        if let Value::Member(member) = val
            && let Some(bound) = member.bound().map_err(|msg| err(source, &msg))?
        {
            *val = bound;
        }
        if let Value::Predicate(predicate) = val
            && !predicate.contains_local()
            && !predicate.contains_state()
        {
            *val = Value::Bool(predicate.evaluate(&BTreeMap::new())?);
        }
        Ok(())
    };
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            resolve_static_members(&mut repeat.template, source)
        }
        NodeKind::Text(val) => resolve(val),
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            for attribute in attributes {
                resolve(&mut attribute.value)?;
            }
            for child in children {
                resolve_static_members(child, source)?;
            }
            Ok(())
        }
    }
}

fn resolve_static_carriers(
    node: &mut Node,
    item: &str,
    record: &Value,
    raw_fields: Option<&BTreeMap<String, StateValue>>,
    source: &Expression<'_>,
) -> Result<(), Diagnostic> {
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            if repeat.item != item {
                resolve_static_carriers(&mut repeat.template, item, record, raw_fields, source)?;
            }
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                resolve_static_carriers(child, item, record, raw_fields, source)?;
            }
        }
        NodeKind::Text(_) => {}
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            let mut resolved_classes = Vec::new();
            let mut resolved_clicks = Vec::new();
            let mut remove_indices = Vec::new();
            for (index, attribute) in attributes.iter_mut().enumerate() {
                if attribute.name == CLASS_CONDITION_ATTRIBUTE
                    && let Value::String(raw) = &mut attribute.value
                {
                    let mut cond = ClassCondition::decode(raw).map_err(|msg| err(source, &msg))?;
                    cond.test
                        .substitute_local(item, record)
                        .map_err(|msg| err(source, &msg))?;
                    if !cond.test.is_unresolved() && !cond.test.contains_state() {
                        let chosen = cond
                            .evaluate_if_ready(&BTreeMap::new())
                            .map_err(|msg| err(source, &msg))?
                            .unwrap_or_default()
                            .to_owned();
                        resolved_classes.push(chosen);
                        remove_indices.push(index);
                    } else {
                        *raw = cond.encode();
                    }
                } else if attribute.name == ITEM_CLICK_ATTRIBUTE
                    && let Value::String(raw) = &attribute.value
                {
                    let spec = ItemClickSpec::decode(raw).map_err(|msg| err(source, &msg))?;
                    if spec.item == item {
                        let event = spec
                            .resolve_for_record(record, raw_fields)
                            .map_err(|msg| err(source, &msg))?;
                        resolved_clicks.push(event);
                        remove_indices.push(index);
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
                attributes.push(Attribute {
                    name: "onClick".into(),
                    value: Value::Event(event),
                });
            }
            for child in children {
                resolve_static_carriers(child, item, record, raw_fields, source)?;
            }
        }
    }
    Ok(())
}
