//! JSX element, attribute, Provider, and children lowering for TSX.
use super::{err, events, expr, hooks, location};
use crate::application::carriers::{
    INPUT_BLUR_ATTRIBUTE, INTERACTIVE_EVENT_PREFIX, REF_ATTRIBUTE, STATE_CLICK_ATTRIBUTE,
    STATE_EVENT_PREFIX,
};
use crate::domain::{
    Attribute, Diagnostic, Node, NodeKind, Prop, PropType, Value,
    input_event::{InputKind, InputStateBinding},
    node_slots,
    state_program::{ReducerSpec, StateBinding, StateEvent},
};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;

pub(super) fn jsx_text(text: &str) -> String {
    let allocator = Allocator::default();
    let mut decoded = None;
    oxc_syntax::xml_entities::decode_entities(text, &mut decoded, text.len(), &allocator);
    decoded.map_or_else(|| text.to_owned(), |value| value.as_str().to_owned())
}

fn literal_text(text: &str) -> String {
    use oxc_syntax::{identifier::is_white_space_single_line, line_terminator::is_line_terminator};
    let lines: Vec<_> = text.split(is_line_terminator).collect();
    lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let line = if index == 0 {
                *line
            } else {
                line.trim_start_matches(is_white_space_single_line)
            };
            let line = if index + 1 == lines.len() {
                line
            } else {
                line.trim_end_matches(is_white_space_single_line)
            };
            (!line.is_empty()).then(|| jsx_text(line))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn element(e: &JSXElement<'_>) -> Result<Node, Diagnostic> {
    let mut empty = hooks::context::ContextRegistry::default();
    element_with_context(e, &mut empty)
}

pub(super) fn root_element_with_context<'a>(
    e: &JSXElement<'a>,
    contexts: &mut hooks::context::ContextRegistry<'a>,
) -> Result<Node, Diagnostic> {
    if let Some(mut nodes) = try_lower_provider(e, contexts)? {
        let mut elements = nodes
            .drain(..)
            .filter(|n| !matches!(&n.kind, NodeKind::Text(Value::String(s)) if s.trim().is_empty()))
            .collect::<Vec<_>>();
        if elements.len() != 1 || !matches!(elements[0].kind, NodeKind::Element { .. }) {
            return Err(err(
                e,
                "root Context.Provider must wrap a single JSX element",
            ));
        }
        return Ok(elements.remove(0));
    }
    element_with_context(e, contexts)
}

pub(super) fn element_with_context<'a>(
    e: &JSXElement<'a>,
    contexts: &mut hooks::context::ContextRegistry<'a>,
) -> Result<Node, Diagnostic> {
    let tag = match &e.opening_element.name {
        JSXElementName::Identifier(i) => i.name.to_string(),
        JSXElementName::IdentifierReference(i) => i.name.to_string(),
        JSXElementName::MemberExpression(member) => {
            if member.property.name == "Consumer" {
                return Err(err(
                    e,
                    "Context.Consumer is unsupported; use useContext instead",
                ));
            }
            if member.property.name == "Provider" {
                return Err(err(
                    e,
                    "Context.Provider must be a root element or direct JSX child",
                ));
            }
            return Err(err(e, "namespaced/member JSX names unsupported"));
        }
        _ => return Err(err(e, "namespaced/member JSX names unsupported")),
    };
    if e.opening_element.type_arguments.is_some() {
        return Err(err(e, "generic JSX components unsupported"));
    }
    if let Some(expanded) = contexts.expand_local_component(&tag, e)? {
        return Ok(expanded);
    }
    if let Some(expanded) = hooks::forward_ref::expand_local_forward_ref(&tag, e, contexts)? {
        return Ok(expanded);
    }
    let mut attributes = Vec::new();
    for attr in &e.opening_element.attributes {
        let JSXAttributeItem::Attribute(a) = attr else {
            return Err(err(attr, "spread attributes unsupported"));
        };
        let JSXAttributeName::Identifier(name) = &a.name else {
            return Err(err(a.as_ref(), "namespaced attributes unsupported"));
        };
        if name.name == "ref" {
            let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value else {
                return Err(err(
                    a.as_ref(),
                    "ref requires a declared useRef identifier such as ref={surfaceRef}",
                ));
            };
            let Some(Expression::Identifier(ident)) = container.expression.as_expression() else {
                return Err(err(
                    a.as_ref(),
                    "callback or expression refs are unsupported; use ref={handle}",
                ));
            };
            attributes.push(Attribute {
                name: REF_ATTRIBUTE.into(),
                value: Value::String(ident.name.to_string()),
            });
            continue;
        }
        if name.name == "className"
            && let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value
            && let Some(expression) = container.expression.as_expression()
            && let Some(cond_attr) = expr::conditional_attr::lower_class_attribute(expression)?
        {
            attributes.push(cond_attr);
            continue;
        }
        if tag == "ErrorBoundary" && name.name == "resetKeys" {
            let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value else {
                return Err(err(
                    a.as_ref(),
                    "ErrorBoundary resetKeys requires an array expression",
                ));
            };
            let expr = container
                .expression
                .as_expression()
                .ok_or_else(|| err(a.as_ref(), "ErrorBoundary resetKeys array required"))?;
            let raw_keys = hooks::boundary::extract_raw_reset_keys(expr)?;
            attributes.push(Attribute {
                name: hooks::boundary::RAW_RESET_KEYS_ATTR.into(),
                value: Value::String(serde_json::to_string(&raw_keys).unwrap()),
            });
            continue;
        }
        let is_callback_ref = a.value.as_ref().is_some_and(|val| {
            let JSXAttributeValue::ExpressionContainer(container) = val else {
                return false;
            };
            let Some(expr) = container.expression.as_expression() else {
                return false;
            };
            match expr {
                Expression::Identifier(id) => contexts.callback_names.contains(id.name.as_str()),
                Expression::StaticMemberExpression(member) => {
                    matches!(&member.object, Expression::Identifier(id) if contexts.custom_obj_names.contains(id.name.as_str()))
                }
                _ => false,
            }
        });
        if !is_callback_ref
            && let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value
            && let Some(expression) = container.expression.as_expression()
            && let Some(event_attr) = events::lower_event_attribute(&tag, &name.name, expression)?
        {
            attributes.push(event_attr);
            continue;
        }
        let value = match &a.value {
            None => Value::Bool(true),
            Some(JSXAttributeValue::StringLiteral(s)) => Value::String(jsx_text(s.value.as_str())),
            Some(JSXAttributeValue::ExpressionContainer(c)) => expr::jsx_value(&c.expression)?,
            _ => {
                return Err(err(
                    a.as_ref(),
                    "only primitive JSX attribute values supported",
                ));
            }
        };
        let value =
            events::callbacks::normalize_attribute(&tag, &name.name, location(a.as_ref()), value);
        attributes.push(Attribute {
            name: name.name.to_string(),
            value,
        });
    }
    specialize_input_bindings(&tag, &mut attributes, e)?;
    let children = jsx_children_with_context(&e.children, contexts)?;
    Ok(Node {
        kind: NodeKind::Element {
            tag,
            attributes,
            children,
        },
        span: location(e),
    })
}

fn specialize_input_bindings(
    tag: &str,
    attributes: &mut [Attribute],
    source: &JSXElement<'_>,
) -> Result<(), Diagnostic> {
    let input_type =
        attributes
            .iter()
            .find(|attr| attr.name == "type")
            .and_then(|attr| match &attr.value {
                Value::String(value) => Some(value.clone()),
                _ => None,
            });
    let refine = |binding: &mut InputStateBinding| -> Result<(), Diagnostic> {
        match tag {
            "select" => {
                if binding.kind == InputKind::Text {
                    binding.kind = InputKind::Select;
                } else {
                    return Err(err(
                        source,
                        "select onChange/onBlur requires a string value payload",
                    ));
                }
            }
            "textarea" => {
                if binding.kind == InputKind::Text {
                    binding.kind = InputKind::Textarea;
                } else {
                    return Err(err(
                        source,
                        "textarea onChange/onBlur requires a string value payload",
                    ));
                }
            }
            "input" | "Input" => match input_type.as_deref() {
                Some("color") => {
                    if binding.kind == InputKind::Text {
                        binding.kind = InputKind::Color;
                    } else {
                        return Err(err(source, "color input requires a string value payload"));
                    }
                }
                Some("number") => {
                    if matches!(binding.kind, InputKind::Text | InputKind::Number) {
                        binding.kind = InputKind::Number;
                    } else {
                        return Err(err(
                            source,
                            "number input requires a string or numeric value payload",
                        ));
                    }
                }
                Some("range") => {
                    if binding.kind == InputKind::Number {
                        binding.kind = InputKind::Range;
                    } else if binding.kind != InputKind::Text {
                        return Err(err(
                            source,
                            "range input requires a string or numeric value payload",
                        ));
                    }
                }
                _ => {
                    if binding.kind == InputKind::Number {
                        return Err(err(
                            source,
                            "numeric input payload requires input type=\"number\" or \"range\"",
                        ));
                    }
                }
            },
            _ => {}
        }
        Ok(())
    };
    for attr in attributes.iter_mut() {
        if let Value::Input(binding) = &mut attr.value {
            refine(binding)?;
        } else if attr.name == INPUT_BLUR_ATTRIBUTE
            && let Value::String(raw) = &mut attr.value
        {
            let mut binding: InputStateBinding =
                serde_json::from_str(raw).map_err(|e| err(source, &e.to_string()))?;
            refine(&mut binding)?;
            *raw = serde_json::to_string(&binding).unwrap();
        }
    }
    Ok(())
}

fn try_lower_provider<'a>(
    e: &JSXElement<'a>,
    contexts: &mut hooks::context::ContextRegistry<'a>,
) -> Result<Option<Vec<Node>>, Diagnostic> {
    let JSXElementName::MemberExpression(member) = &e.opening_element.name else {
        return Ok(None);
    };
    let JSXMemberExpressionObject::IdentifierReference(ctx_id) = &member.object else {
        return Err(err(e, "namespaced/member JSX names unsupported"));
    };
    if member.property.name == "Consumer" {
        return Err(err(
            e,
            "Context.Consumer is unsupported; use useContext instead",
        ));
    }
    if member.property.name != "Provider" {
        return Err(err(e, "namespaced/member JSX names unsupported"));
    }
    if !contexts.declarations.contains_key(ctx_id.name.as_str()) {
        return Err(err(e, "Context.Provider references an undeclared context"));
    }
    if e.opening_element.type_arguments.is_some() {
        return Err(err(e, "generic Context.Provider unsupported"));
    }
    let mut provided = None;
    for attr in &e.opening_element.attributes {
        let JSXAttributeItem::Attribute(a) = attr else {
            return Err(err(
                attr,
                "spread attributes on Context.Provider unsupported",
            ));
        };
        let JSXAttributeName::Identifier(name) = &a.name else {
            return Err(err(a.as_ref(), "namespaced attribute unsupported"));
        };
        if name.name != "value" {
            return Err(err(a.as_ref(), "Context.Provider supports only `value`"));
        }
        let val = match &a.value {
            Some(JSXAttributeValue::StringLiteral(s)) => {
                hooks::context::ContextValue::Scalar(Value::String(jsx_text(s.value.as_str())))
            }
            Some(JSXAttributeValue::ExpressionContainer(c)) => {
                let expr = c
                    .expression
                    .as_expression()
                    .ok_or_else(|| err(a.as_ref(), "empty Context.Provider value unsupported"))?;
                contexts.evaluate_provider_value(expr)?
            }
            _ => {
                return Err(err(
                    a.as_ref(),
                    "Context.Provider requires an explicit value",
                ));
            }
        };
        provided = Some(val);
    }
    let value = provided.ok_or_else(|| err(e, "Context.Provider requires a `value` prop"))?;
    contexts.stack.push((ctx_id.name.to_string(), value));
    let children = jsx_children_with_context(&e.children, contexts);
    contexts.stack.pop();
    children.map(Some)
}

pub(super) fn jsx_children(input: &[JSXChild<'_>]) -> Result<Vec<Node>, Diagnostic> {
    let mut empty = hooks::context::ContextRegistry::default();
    jsx_children_with_context(input, &mut empty)
}

pub(super) fn jsx_children_with_context<'a>(
    input: &[JSXChild<'a>],
    contexts: &mut hooks::context::ContextRegistry<'a>,
) -> Result<Vec<Node>, Diagnostic> {
    let mut children = Vec::new();
    for child in input {
        match child {
            JSXChild::Element(e) => {
                if let Some(provided) = try_lower_provider(e, contexts)? {
                    children.extend(provided);
                } else {
                    children.push(element_with_context(e, contexts)?);
                }
            }
            JSXChild::Fragment(fragment) => children.push(Node {
                kind: NodeKind::Text(Value::NodeSlot(node_slots::NodeSlot::Content(
                    jsx_children_with_context(&fragment.children, contexts)?,
                ))),
                span: location(fragment.as_ref()),
            }),
            JSXChild::ExpressionContainer(c)
                if matches!(c.expression, JSXExpression::EmptyExpression(_)) => {}
            JSXChild::ExpressionContainer(c) => {
                if let Some(expression @ Expression::CallExpression(_)) =
                    c.expression.as_expression()
                {
                    children.extend(expr::repeat::nodes(expression)?);
                } else if let Some(nodes) = expr::conditional::nodes(c.expression.as_expression())?
                {
                    children.extend(nodes);
                } else {
                    children.push(Node {
                        kind: NodeKind::Text(expr::jsx_value(&c.expression)?),
                        span: location(c.as_ref()),
                    });
                }
            }
            JSXChild::Text(t) => {
                let text = literal_text(t.value.as_str());
                if !text.is_empty() {
                    children.push(Node {
                        kind: NodeKind::Text(Value::String(text)),
                        span: location(t.as_ref()),
                    });
                }
            }
            _ => return Err(err(child, "fragments/spread children unsupported")),
        }
    }
    Ok(children)
}

/// Validates and lowers non-button state `onClick` and carrier event attributes against declared props/states/reducers.
pub(super) fn finalize_events(
    node: &mut Node,
    props: &[Prop],
    states: &[StateBinding],
    reducers: &[ReducerSpec],
) -> Result<(), Diagnostic> {
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            finalize_events(&mut repeat.template, props, states, reducers)
        }
        NodeKind::Text(Value::NodeSlot(node_slots::NodeSlot::Content(nodes))) => nodes
            .iter_mut()
            .try_for_each(|c| finalize_events(c, props, states, reducers)),
        NodeKind::Text(_) => Ok(()),
        NodeKind::Element {
            tag,
            attributes,
            children,
        } => {
            let is_button = matches!(tag.as_str(), "button" | "Button");
            for attribute in attributes.iter_mut() {
                if attribute.name == "onClick"
                    && !is_button
                    && let Value::Event(event) = &attribute.value
                {
                    event
                        .validate_with_reducers(states, reducers)
                        .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                    let encoded = serde_json::to_string(event).unwrap();
                    attribute.name = STATE_CLICK_ATTRIBUTE.into();
                    attribute.value = Value::String(encoded);
                } else if attribute.name.starts_with(STATE_EVENT_PREFIX)
                    && let Value::String(raw) = &attribute.value
                {
                    let event: StateEvent = serde_json::from_str(raw)
                        .map_err(|e| Diagnostic::unsupported(node.span, e.to_string()))?;
                    event
                        .validate_with_reducers(states, reducers)
                        .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                } else if attribute.name == INPUT_BLUR_ATTRIBUTE
                    && let Value::String(raw) = &attribute.value
                {
                    let binding: InputStateBinding = serde_json::from_str(raw)
                        .map_err(|e| Diagnostic::unsupported(node.span, e.to_string()))?;
                    binding
                        .validate(states)
                        .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                } else if attribute.name.starts_with(INTERACTIVE_EVENT_PREFIX)
                    && let Value::String(raw) = &attribute.value
                {
                    let binding = crate::application::carriers::decode_interactive_event(raw)
                        .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                    let valid = props.iter().any(|prop| {
                        prop.name == binding.target && matches!(prop.kind, PropType::Callback(_))
                    });
                    if !valid {
                        return Err(Diagnostic::unsupported(
                            node.span,
                            format!(
                                "interactive event target `props.{}` requires a declared callback prop",
                                binding.target
                            ),
                        ));
                    }
                } else if let Value::NodeSlot(node_slots::NodeSlot::Content(nodes)) =
                    &mut attribute.value
                {
                    nodes
                        .iter_mut()
                        .try_for_each(|c| finalize_events(c, props, states, reducers))?;
                }
            }
            children
                .iter_mut()
                .try_for_each(|c| finalize_events(c, props, states, reducers))
        }
    }
}
