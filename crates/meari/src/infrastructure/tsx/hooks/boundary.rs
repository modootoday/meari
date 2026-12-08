//! Declarative `<ErrorBoundary>` and `AsyncBoundaryState` lowering.
use super::super::err;
use super::memo::DepEnv;
use crate::application::state_program::hooks_runtime::{
    ERROR_BOUNDARY_ATTRIBUTE, ErrorBoundaryAttachment, parse_boundary_state,
};
use crate::domain::{
    Attribute, Diagnostic, Node, NodeKind, Value,
    effects::{AsyncBoundaryState, EffectDependency, ErrorBoundarySpec},
    node_slots::NodeSlot,
};
use oxc_ast::ast::*;

pub(in super::super) const RAW_RESET_KEYS_ATTR: &str = "data-meari-raw-reset-keys";

pub(in super::super) fn extract_raw_reset_keys(
    expr: &Expression<'_>,
) -> Result<Vec<String>, Diagnostic> {
    let Expression::ArrayExpression(arr) = super::memo::unwrap_parens(expr) else {
        return Err(err(
            expr,
            "ErrorBoundary resetKeys must be an array literal [...]",
        ));
    };
    let mut keys = Vec::with_capacity(arr.elements.len());
    for elem in &arr.elements {
        let e = elem
            .as_expression()
            .map(super::memo::unwrap_parens)
            .ok_or_else(|| err(elem, "spread or hole in resetKeys unsupported"))?;
        match e {
            Expression::Identifier(id) => keys.push(id.name.to_string()),
            Expression::StaticMemberExpression(member)
                if !member.optional
                    && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
            {
                keys.push(format!("props.{}", member.property.name));
            }
            _ => {
                return Err(err(
                    e,
                    "ErrorBoundary resetKeys entries must be identifiers or props.name",
                ));
            }
        }
    }
    Ok(keys)
}

pub(in super::super) fn finalize_boundaries(
    node: &mut Node,
    env: &DepEnv<'_>,
    out: &mut Vec<ErrorBoundarySpec>,
) -> Result<(), Diagnostic> {
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            finalize_boundaries(&mut repeat.template, env, out)
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                finalize_boundaries(child, env, out)?;
            }
            Ok(())
        }
        NodeKind::Text(_) => Ok(()),
        NodeKind::Element {
            tag,
            attributes,
            children,
        } => {
            if tag == "ErrorBoundary" {
                let spec = build_boundary_spec(node.span, attributes, env, out.len())?;
                out.push(spec);
            }
            for attr in attributes {
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attr.value {
                    for child in nodes {
                        finalize_boundaries(child, env, out)?;
                    }
                }
            }
            for child in children {
                finalize_boundaries(child, env, out)?;
            }
            Ok(())
        }
    }
}

fn build_boundary_spec(
    span: crate::domain::Span,
    attributes: &mut Vec<Attribute>,
    env: &DepEnv<'_>,
    index: usize,
) -> Result<ErrorBoundarySpec, Diagnostic> {
    let mut id = None;
    let mut fallback_node = None;
    let mut has_fallback = false;
    let mut initial_state = AsyncBoundaryState::Idle;
    let mut state_slot = None;
    let mut prop_name = None;
    let mut reset_keys = Vec::new();

    for attr in attributes.iter() {
        match attr.name.as_str() {
            "id" => {
                let Value::String(s) = &attr.value else {
                    return Err(Diagnostic::unsupported(
                        span,
                        "ErrorBoundary id must be a string literal",
                    ));
                };
                id = Some(s.clone());
            }
            "fallback" => {
                has_fallback = true;
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &attr.value
                    && let Some(Node {
                        kind: NodeKind::Element { tag, .. },
                        ..
                    }) = nodes.first()
                {
                    fallback_node = Some(tag.clone());
                }
            }
            "fallbackName" => {
                if let Value::String(s) = &attr.value {
                    fallback_node = Some(s.clone());
                }
            }
            "status" | "boundaryState" => match &attr.value {
                Value::String(s) => {
                    initial_state =
                        parse_boundary_state(s).map_err(|m| Diagnostic::unsupported(span, m))?;
                }
                Value::State(s) => {
                    state_slot = Some(s.clone());
                }
                Value::Id(s) => {
                    let resolved = env.resolve_name(s);
                    if env.states.iter().any(|st| st.name == resolved) {
                        state_slot = Some(resolved);
                    } else {
                        return Err(Diagnostic::unsupported(
                            span,
                            "ErrorBoundary status identifier must be a declared state",
                        ));
                    }
                }
                Value::Prop(p) => {
                    prop_name = Some(p.clone());
                }
                _ => {
                    return Err(Diagnostic::unsupported(
                        span,
                        "ErrorBoundary status must be a string literal, state, or prop",
                    ));
                }
            },
            RAW_RESET_KEYS_ATTR => {
                if let Value::String(raw) = &attr.value {
                    let names: Vec<String> = serde_json::from_str(raw)
                        .map_err(|e| Diagnostic::unsupported(span, e.to_string()))?;
                    for name in names {
                        reset_keys.push(resolve_dep_name(&name, env, span)?);
                    }
                }
            }
            _ => {}
        }
    }

    if !has_fallback {
        return Err(Diagnostic::unsupported(
            span,
            "<ErrorBoundary> requires a declarative `fallback` prop",
        ));
    }

    let boundary_id = id.unwrap_or_else(|| format!("errorBoundary_{index}"));
    attributes.retain(|attr| {
        attr.name != RAW_RESET_KEYS_ATTR && attr.name != "status" && attr.name != "boundaryState"
    });
    let attachment = ErrorBoundaryAttachment {
        id: boundary_id.clone(),
        initial_state,
        state_slot,
        prop_name,
        fallback_node: fallback_node.clone(),
        reset_keys: reset_keys.clone(),
    };
    attributes.push(Attribute {
        name: ERROR_BOUNDARY_ATTRIBUTE.into(),
        value: Value::String(serde_json::to_string(&attachment).unwrap()),
    });

    let spec = ErrorBoundarySpec {
        id: boundary_id,
        fallback_node,
        reset_keys,
        span,
    };
    spec.validate()
        .map_err(|msg| Diagnostic::unsupported(span, msg))?;
    Ok(spec)
}

fn resolve_dep_name(
    raw: &str,
    env: &DepEnv<'_>,
    span: crate::domain::Span,
) -> Result<EffectDependency, Diagnostic> {
    if let Some(prop) = raw.strip_prefix("props.") {
        return Ok(EffectDependency::Prop(prop.to_owned()));
    }
    let resolved = env.resolve_name(raw);
    if env.states.iter().any(|s| s.name == resolved)
        || env.memos.iter().any(|m| m.name == resolved)
        || env.callbacks.iter().any(|c| c.name == resolved)
    {
        Ok(EffectDependency::State(resolved))
    } else if env.contexts.iter().any(|c| c.binding == resolved) {
        Ok(EffectDependency::Context(resolved))
    } else if env.refs.iter().any(|r| r.name == resolved) {
        Ok(EffectDependency::Ref(resolved))
    } else {
        Err(Diagnostic::unsupported(
            span,
            "ErrorBoundary resetKeys entry must reference a declared state, memo, context, ref, or prop",
        ))
    }
}
