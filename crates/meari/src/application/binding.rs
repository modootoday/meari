//! Resolve consumer props and bounded document IDs before runtime projection.
use crate::domain::{Component, Node, NodeKind, Value};
use std::collections::BTreeMap;

pub fn bind(component: &Component, props: &BTreeMap<String, Value>) -> Result<Component, String> {
    bind_with_scope(component, props, None)
}

/// A host sharing one DOM across mounts supplies a unique stable document scope.
pub fn bind_with_scope(
    component: &Component,
    props: &BTreeMap<String, Value>,
    scope: Option<&str>,
) -> Result<Component, String> {
    crate::domain::validation::validate(component).map_err(|error| error.message)?;
    if props.len() != component.props.len() {
        return Err("exact declared bindings required".into());
    }
    for prop in &component.props {
        let valid = props
            .get(&prop.name)
            .is_some_and(|value| prop.kind.accepts(value));
        if !valid {
            return Err(format!("invalid binding: {}", prop.name));
        }
    }
    fn visit(
        node: &mut Node,
        props: &BTreeMap<String, Value>,
        scope: Option<&str>,
        depth: usize,
        count: &mut usize,
    ) -> Result<(), String> {
        *count += 1;
        if depth > 128 || *count > 100000 {
            return Err("slot binding cycle or node/depth budget exceeded".into());
        }
        let resolve = |value: &mut Value| -> Result<(), String> {
            match value {
                Value::Predicate(expression) => {
                    *value = if expression.contains_state() || expression.contains_local() {
                        Value::Predicate(Box::new(
                            expression
                                .bind_props(props)
                                .map_err(|error| error.message)?,
                        ))
                    } else {
                        Value::Bool(expression.evaluate(props).map_err(|error| error.message)?)
                    };
                }
                Value::NotProp(name) => {
                    let Value::Bool(value_) = props[name] else {
                        unreachable!("validated boolean binding");
                    };
                    *value = Value::Bool(!value_);
                }
                Value::Callback(handler) => {
                    let Value::CallbackReference(reference) = &props[&handler.prop] else {
                        unreachable!("validated callback binding");
                    };
                    let captured_text = match &handler.capture_prop {
                        None => None,
                        Some(name) if handler.capture_path.is_empty() => {
                            let Value::String(value) = &props[name] else {
                                unreachable!("validated string capture binding");
                            };
                            Some(value.clone())
                        }
                        Some(name) => {
                            let resolved = crate::domain::member_value::MemberValue {
                                root: Box::new(props[name].clone()),
                                path: handler.capture_path.clone(),
                            }
                            .bound()?
                            .ok_or("captured callback member was not bound")?;
                            let Value::String(value) = resolved else {
                                return Err("captured callback member must be a string".into());
                            };
                            Some(value)
                        }
                    };
                    *value = Value::BoundCallback(crate::domain::host_callbacks::BoundCallback {
                        reference: reference.clone(),
                        source: handler.source,
                        span: handler.span,
                        captured_text,
                    });
                }
                Value::Prop(name) => *value = props[name].clone(),
                Value::Member(member) => {
                    if let Value::Prop(name) = member.root.as_ref() {
                        *member.root = props
                            .get(name)
                            .ok_or("record member prop was not bound")?
                            .clone();
                    }
                    if let Some(resolved) = member.bound()? {
                        *value = resolved;
                    }
                }
                Value::Id(name) => {
                    *value = Value::String(match scope {
                        Some(scope) => format!("meari-{scope}-{name}"),
                        None => crate::domain::hooks::stable_id(name),
                    })
                }
                _ => {}
            };
            Ok(())
        };
        match &mut node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => {
                resolve(&mut repeat.source)?;
                visit(&mut repeat.template, props, scope, depth + 1, count)?;
            }
            NodeKind::Text(value) => {
                resolve(value)?;
                if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) = value
                {
                    for child in nodes {
                        visit(child, props, scope, depth + 1, count)?;
                    }
                }
            }
            NodeKind::Element {
                attributes,
                children,
                ..
            } => {
                let mut resolved_classes = Vec::new();
                let mut remove_indices = Vec::new();
                for (index, attribute) in attributes.iter_mut().enumerate() {
                    if attribute.name == super::carriers::CLASS_CONDITION_ATTRIBUTE
                        && let Value::String(raw) = &mut attribute.value
                    {
                        let mut cond = super::carriers::ClassCondition::decode(raw)?;
                        cond.test.bind_props(props)?;
                        if !cond.test.is_unresolved() && !cond.test.contains_state() {
                            if let Some(chosen) = cond.evaluate_if_ready(&BTreeMap::new())? {
                                resolved_classes.push(chosen.to_owned());
                            }
                            remove_indices.push(index);
                        } else {
                            *raw = cond.encode();
                        }
                        continue;
                    }
                    resolve(&mut attribute.value)?;
                    if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) =
                        &mut attribute.value
                    {
                        for child in nodes {
                            visit(child, props, scope, depth + 1, count)?;
                        }
                    }
                }
                for index in remove_indices.into_iter().rev() {
                    attributes.remove(index);
                }
                for cls in resolved_classes {
                    super::carriers::merge_class_attribute(attributes, &cls);
                }
                for child in children {
                    visit(child, props, scope, depth + 1, count)?;
                }
            }
        }
        Ok(())
    }
    let mut bound = component.clone();
    if scope
        .is_some_and(|scope| scope.is_empty() || !scope.chars().all(|ch| ch.is_ascii_hexdigit()))
    {
        return Err("runtime ID scope must be nonempty hexadecimal".into());
    }
    visit(&mut bound.root, props, scope, 0, &mut 0)?;
    super::repeat::expand(&mut bound, scope)?;
    bound.props.clear();
    bound.hook_order.clear();
    Ok(bound)
}
