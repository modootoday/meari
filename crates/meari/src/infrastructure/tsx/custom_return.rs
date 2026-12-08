//! Custom hook return-shape destructuring, state param binding, and member alias resolution.
use super::{err, hooks::memo::unwrap_parens, location, state};
use crate::domain::{
    Diagnostic, Node, NodeKind, Value, component_state::StateValue, node_slots::NodeSlot,
    state_program::StateBinding,
};
use oxc_ast::ast::*;
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) enum ReturnShape {
    Ident(String),
    Tuple(Vec<String>),
    Object(BTreeMap<String, String>),
}

pub(super) fn is_use_state_decl(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(declaration)
            if declaration.declarations.iter().any(|binding| {
                matches!(binding.id, BindingPattern::ArrayPattern(_))
                    && matches!(
                        &binding.init,
                        Some(Expression::CallExpression(call))
                            if matches!(&call.callee, Expression::Identifier(id) if id.name == "useState")
                    )
            })
    )
}

pub(super) fn parse_use_state_with_params(
    statement: &Statement<'_>,
    params: &BTreeMap<String, StateValue>,
) -> Result<StateBinding, Diagnostic> {
    if let Statement::VariableDeclaration(decl) = statement
        && decl.declarations.len() == 1
        && let Some(Expression::CallExpression(call)) = &decl.declarations[0].init
        && call.arguments.len() == 1
        && let Some(Expression::Identifier(param_id)) =
            call.arguments[0].as_expression().map(unwrap_parens)
        && let Some(val) = params.get(param_id.name.as_str())
    {
        let binding = &decl.declarations[0];
        let BindingPattern::ArrayPattern(pattern) = &binding.id else {
            return Err(err(statement, "useState requires array destructuring"));
        };
        let [
            Some(BindingPattern::BindingIdentifier(name)),
            Some(BindingPattern::BindingIdentifier(setter)),
        ] = pattern.elements.as_slice()
        else {
            return Err(err(
                statement,
                "useState requires value and setter identifiers",
            ));
        };
        return Ok(StateBinding {
            name: name.name.to_string(),
            setter: setter.name.to_string(),
            initial: val.clone(),
            span: location(statement),
        });
    }
    state::declaration(statement)
}

pub(super) fn parse_return_shape(expr: &Expression<'_>) -> Result<ReturnShape, Diagnostic> {
    match unwrap_parens(expr) {
        Expression::Identifier(id) => Ok(ReturnShape::Ident(id.name.to_string())),
        Expression::ArrayExpression(arr) => {
            let mut items = Vec::with_capacity(arr.elements.len());
            for elem in &arr.elements {
                let Some(Expression::Identifier(id)) = elem.as_expression().map(unwrap_parens)
                else {
                    return Err(err(
                        elem,
                        "custom hook tuple return elements must be identifiers",
                    ));
                };
                items.push(id.name.to_string());
            }
            Ok(ReturnShape::Tuple(items))
        }
        Expression::ObjectExpression(obj) => {
            let mut fields = BTreeMap::new();
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                    return Err(err(prop, "spread in custom hook return is unsupported"));
                };
                if prop.kind != PropertyKind::Init || prop.computed {
                    return Err(err(
                        prop.as_ref(),
                        "custom hook object return requires static identifier properties",
                    ));
                }
                let PropertyKey::StaticIdentifier(key) = &prop.key else {
                    return Err(err(
                        prop.as_ref(),
                        "custom hook object return key must be an identifier",
                    ));
                };
                let Expression::Identifier(val_id) = unwrap_parens(&prop.value) else {
                    return Err(err(
                        &prop.value,
                        "custom hook object return values must be bound hook identifiers",
                    ));
                };
                fields.insert(key.name.to_string(), val_id.name.to_string());
            }
            Ok(ReturnShape::Object(fields))
        }
        _ => Err(err(
            expr,
            "custom hook must return an identifier, tuple [...], or object {...}",
        )),
    }
}

pub(super) fn bind_return_pattern(
    pattern: &BindingPattern<'_>,
    shape: &ReturnShape,
    inner_aliases: &BTreeMap<String, String>,
    caller_aliases: &mut BTreeMap<String, String>,
    member_aliases: &mut BTreeMap<(String, String), String>,
    statement: &Statement<'_>,
) -> Result<(), Diagnostic> {
    let resolve = |inner: &str| {
        inner_aliases
            .get(inner)
            .cloned()
            .unwrap_or_else(|| inner.to_owned())
    };
    match (pattern, shape) {
        (BindingPattern::BindingIdentifier(ident), ReturnShape::Ident(inner)) => {
            caller_aliases.insert(ident.name.to_string(), resolve(inner));
            Ok(())
        }
        (BindingPattern::BindingIdentifier(ident), ReturnShape::Object(fields)) => {
            let obj_name = ident.name.to_string();
            for (k, inner) in fields {
                member_aliases.insert((obj_name.clone(), k.clone()), resolve(inner));
            }
            Ok(())
        }
        (BindingPattern::ArrayPattern(arr), ReturnShape::Tuple(items)) => {
            if arr.rest.is_some() || arr.elements.len() > items.len() {
                return Err(err(statement, "custom hook tuple destructuring mismatch"));
            }
            for (elem, inner) in arr.elements.iter().zip(items) {
                if let Some(elem_pat) = elem {
                    let BindingPattern::BindingIdentifier(ident) = elem_pat else {
                        return Err(err(
                            statement,
                            "nested custom hook destructuring unsupported",
                        ));
                    };
                    caller_aliases.insert(ident.name.to_string(), resolve(inner));
                }
            }
            Ok(())
        }
        (BindingPattern::ObjectPattern(obj), ReturnShape::Object(fields)) => {
            if obj.rest.is_some() {
                return Err(err(
                    statement,
                    "rest destructuring on custom hook unsupported",
                ));
            }
            for prop in &obj.properties {
                if prop.computed {
                    return Err(err(statement, "computed destructuring key unsupported"));
                }
                let PropertyKey::StaticIdentifier(key) = &prop.key else {
                    return Err(err(statement, "identifier destructuring key required"));
                };
                let BindingPattern::BindingIdentifier(local) = &prop.value else {
                    return Err(err(statement, "nested object destructuring unsupported"));
                };
                let inner = fields.get(key.name.as_str()).ok_or_else(|| {
                    err(
                        statement,
                        &format!("custom hook return does not expose `{}`", key.name),
                    )
                })?;
                caller_aliases.insert(local.name.to_string(), resolve(inner));
            }
            Ok(())
        }
        _ => Err(err(
            statement,
            "custom hook caller destructuring does not match hook return shape",
        )),
    }
}

/// Rewrites `obj.field` member accesses from non-destructured custom hook returns into `Value::Id(actual_slot)`.
pub(super) fn resolve_member_aliases(
    node: &mut Node,
    member_aliases: &BTreeMap<(String, String), String>,
    aliases: &BTreeMap<String, String>,
) {
    if member_aliases.is_empty() && aliases.is_empty() {
        return;
    }
    let rewrite = |val: &mut Value| {
        if let Value::Member(member) = val
            && let Value::Local(root) = member.root.as_ref()
            && member.path.len() == 1
            && let Some(actual) = member_aliases.get(&(root.clone(), member.path[0].clone()))
        {
            *val = Value::Id(actual.clone());
        } else if let Value::Id(name) = val
            && let Some(actual) = aliases.get(name)
        {
            *val = Value::Id(actual.clone());
        }
    };
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            rewrite(&mut repeat.source);
            resolve_member_aliases(&mut repeat.template, member_aliases, aliases);
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                resolve_member_aliases(child, member_aliases, aliases);
            }
        }
        NodeKind::Text(val) => rewrite(val),
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            for attr in attributes {
                rewrite(&mut attr.value);
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attr.value {
                    for child in nodes {
                        resolve_member_aliases(child, member_aliases, aliases);
                    }
                }
            }
            for child in children {
                resolve_member_aliases(child, member_aliases, aliases);
            }
        }
    }
}
