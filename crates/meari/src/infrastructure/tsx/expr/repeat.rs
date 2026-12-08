//! Keyed `Array.map()` lowering for string arrays, prop record arrays, and object-array literals/states.
use super::super::{err, jsx, location};
use super::{conditional_attr, repeat_static, value};
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, ITEM_CLICK_ATTRIBUTE, ItemClickSpec, ItemClickUpdate,
};
use crate::domain::{
    Attribute, Diagnostic, Node, NodeKind, Value,
    component_state::StateValue,
    hook_expression::{Entry, Expression as HookExpr, Kind as HookKind},
    node_slots::NodeSlot,
    repeat::Repeat,
    state_expression::StateExpression,
    state_program::{StateEvent, StateUpdate},
};
use oxc_ast::ast::*;
use std::collections::BTreeMap;

pub(super) fn parse(expression: &Expression<'_>) -> Result<Repeat, Diagnostic> {
    let Expression::CallExpression(call) = expression else {
        return Err(err(expression, "repeat requires Array.map"));
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return Err(err(expression, "repeat requires Array.map"));
    };
    parse_with_source(expression, value(&member.object)?)
}

pub(super) fn parse_with_source(
    expression: &Expression<'_>,
    source: Value,
) -> Result<Repeat, Diagnostic> {
    let Expression::CallExpression(call) = expression else {
        return Err(err(expression, "repeat requires Array.map"));
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return Err(err(expression, "repeat requires Array.map"));
    };
    if call.optional
        || member.optional
        || member.property.name != "map"
        || call.arguments.len() != 1
        || call.type_arguments.is_some()
    {
        return Err(err(expression, "repeat requires one plain map callback"));
    }
    let Some(Expression::ArrowFunctionExpression(arrow)) = call.arguments[0].as_expression() else {
        return Err(err(expression, "map requires a plain arrow template"));
    };
    if arrow.r#async
        || arrow.type_parameters.is_some()
        || arrow.params.rest.is_some()
        || arrow.return_type.is_some()
    {
        return Err(err(expression, "map callback cannot be async or generic"));
    }
    let [parameter] = arrow.params.items.as_slice() else {
        return Err(err(expression, "map requires one lexical item binding"));
    };
    let BindingPattern::BindingIdentifier(binding) = &parameter.pattern else {
        return Err(err(expression, "map item must be an identifier"));
    };
    if parameter.type_annotation.is_some()
        || parameter.initializer.is_some()
        || parameter.optional
        || !parameter.decorators.is_empty()
    {
        return Err(err(expression, "plain map item binding required"));
    }
    let body = arrow
        .body
        .as_expression()
        .ok_or_else(|| err(expression, "map requires an expression template"))?;
    let body = match body {
        Expression::ParenthesizedExpression(inner) => &inner.expression,
        other => other,
    };
    let Expression::JSXElement(jsx_elem) = body else {
        return Err(err(body, "map template requires one keyed element"));
    };
    let mut template = jsx::element(jsx_elem)?;
    let NodeKind::Element { attributes, .. } = &mut template.kind else {
        unreachable!()
    };
    let position = attributes
        .iter()
        .position(|attribute| attribute.name == "key")
        .ok_or_else(|| {
            err(
                jsx_elem.as_ref(),
                "map template requires an explicit item key",
            )
        })?;
    let key_attribute = attributes.remove(position);
    let (key, key_path) = match key_attribute.value {
        Value::Id(key) => (key, Vec::new()),
        Value::Member(member) => {
            let Value::Local(key) = *member.root else {
                return Err(err(
                    jsx_elem.as_ref(),
                    "map key must belong to its lexical item",
                ));
            };
            (key, member.path)
        }
        _ => {
            return Err(err(
                jsx_elem.as_ref(),
                "map key requires its lexical item or record field",
            ));
        }
    };
    let item = binding.name.to_string();
    crate::domain::repeat::map_values(&mut template, &mut |value| {
        if matches!(value, Value::Id(name) if *name == item) {
            *value = Value::Local(item.clone());
        }
    });
    rewrite_item_carriers(&mut template, &item)?;
    let key_span = jsx_elem
        .opening_element
        .attributes
        .iter()
        .find_map(|attribute| match attribute {
            JSXAttributeItem::Attribute(attribute)
                if matches!(&attribute.name, JSXAttributeName::Identifier(name) if name.name == "key") =>
            {
                Some(location(attribute.as_ref()))
            }
            _ => None,
        })
        .unwrap_or_else(|| location(jsx_elem.as_ref()));
    Ok(Repeat {
        source,
        item,
        key,
        key_path,
        template,
        source_span: location(&member.object),
        key_span,
    })
}

fn rewrite_item_carriers(node: &mut Node, item: &str) -> Result<(), Diagnostic> {
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            if repeat.item != item {
                rewrite_item_carriers(&mut repeat.template, item)?;
            }
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                rewrite_item_carriers(child, item)?;
            }
        }
        NodeKind::Text(_) => {}
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            let mut extra = Vec::new();
            let mut remove_indices = Vec::new();
            for (index, attribute) in attributes.iter_mut().enumerate() {
                if attribute.name == CLASS_CONDITION_ATTRIBUTE
                    && let Value::String(raw) = &mut attribute.value
                    && let Ok(mut cond) = ClassCondition::decode(raw)
                {
                    conditional_attr::bind_local_item(&mut cond, item);
                    *raw = cond.encode();
                } else if attribute.name == "onClick"
                    && let Value::Event(event) = &attribute.value
                    && let Some(spec) = extract_item_click(event, item, node.span)?
                {
                    remove_indices.push(index);
                    extra.push(Attribute {
                        name: ITEM_CLICK_ATTRIBUTE.into(),
                        value: Value::String(spec.encode()),
                    });
                } else if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attribute.value {
                    for child in nodes {
                        rewrite_item_carriers(child, item)?;
                    }
                }
            }
            for index in remove_indices.into_iter().rev() {
                attributes.remove(index);
            }
            attributes.extend(extra);
            for child in children {
                rewrite_item_carriers(child, item)?;
            }
        }
    }
    Ok(())
}

fn extract_item_click(
    event: &StateEvent,
    item: &str,
    span: crate::domain::Span,
) -> Result<Option<ItemClickSpec>, Diagnostic> {
    match &event.update {
        StateUpdate::Capture(StateExpression::State { name }) if name == item => {
            Ok(Some(ItemClickSpec {
                setter: event.setter.clone(),
                item: item.into(),
                update: ItemClickUpdate::SetField { path: Vec::new() },
            }))
        }
        StateUpdate::HookCapture(expr) => {
            if let Some(path) = extract_item_member_path(expr, item) {
                return Ok(Some(ItemClickSpec {
                    setter: event.setter.clone(),
                    item: item.into(),
                    update: ItemClickUpdate::SetField { path },
                }));
            }
            if let HookKind::Record(entries) = &expr.kind {
                let mut action_type = None;
                let mut static_fields = BTreeMap::new();
                let mut item_fields = BTreeMap::new();
                let mut uses_item = false;
                for entry in entries {
                    let Entry::Field { key, value } = entry else {
                        return Err(Diagnostic::unsupported(
                            expr.span,
                            "spread in item dispatch payload is unsupported",
                        ));
                    };
                    if key == "type" {
                        let HookKind::Text(text) = &value.kind else {
                            return Err(Diagnostic::unsupported(
                                value.span,
                                "reducer action type must be a string literal",
                            ));
                        };
                        action_type = Some(text.clone());
                        continue;
                    }
                    if let Some(path) = extract_item_member_path(value, item) {
                        uses_item = true;
                        item_fields.insert(key.clone(), path);
                    } else if let Some(scalar) = hook_scalar_literal(value) {
                        static_fields.insert(key.clone(), scalar);
                    } else {
                        return Err(Diagnostic::unsupported(
                            value.span,
                            "item dispatch payload field must be a scalar literal or item field",
                        ));
                    }
                }
                if uses_item {
                    let action_type = action_type.ok_or_else(|| {
                        Diagnostic::unsupported(
                            span,
                            "item dispatch payload requires a string literal `type`",
                        )
                    })?;
                    return Ok(Some(ItemClickSpec {
                        setter: event.setter.clone(),
                        item: item.into(),
                        update: ItemClickUpdate::DispatchPayload {
                            action_type,
                            static_fields,
                            item_fields,
                        },
                    }));
                }
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

fn extract_item_member_path(expr: &HookExpr, item: &str) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut current = expr;
    while let HookKind::Field { target, key } = &current.kind {
        path.push(key.clone());
        current = target;
    }
    if matches!(&current.kind, HookKind::State(name) if name == item) {
        path.reverse();
        Some(path)
    } else {
        None
    }
}

fn hook_scalar_literal(expr: &HookExpr) -> Option<StateValue> {
    match &expr.kind {
        HookKind::Text(text) => Some(StateValue::String(text.clone())),
        HookKind::Boolean(flag) => Some(StateValue::Bool(*flag)),
        HookKind::Number(bits) => {
            serde_json::Number::from_f64(f64::from_bits(*bits)).map(StateValue::Number)
        }
        _ => None,
    }
}

pub(in super::super) fn nodes(expression: &Expression<'_>) -> Result<Vec<Node>, Diagnostic> {
    if let Some(items) = repeat_static::static_string_items(expression) {
        return repeat_static::expand_strings(expression, items);
    }
    if let Some(items) = repeat_static::static_object_items(expression)? {
        return repeat_static::expand_objects(expression, items);
    }
    Ok(vec![Node {
        kind: NodeKind::Text(Value::Repeat(Box::new(parse(expression)?))),
        span: location(expression),
    }])
}
