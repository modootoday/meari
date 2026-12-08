//! `useRef(initial)` declaration and `ref={handle}` JSX attribute lowering.
use super::super::{err, location, state};
use crate::application::carriers::REF_ATTRIBUTE;
use crate::domain::{
    Diagnostic, Node, NodeKind, Value,
    node_slots::NodeSlot,
    ref_handle::{RefBinding, RefKind},
};
use oxc_ast::ast::*;
use std::collections::BTreeSet;

pub(in super::super) fn is_declaration(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(decl)
            if decl.declarations.iter().any(|binding| matches!(
                &binding.init,
                Some(Expression::CallExpression(call))
                    if matches!(&call.callee, Expression::Identifier(name) if name.name == "useRef")
            ))
    )
}

pub(in super::super) fn declaration(statement: &Statement<'_>) -> Result<RefBinding, Diagnostic> {
    let Statement::VariableDeclaration(decl) = statement else {
        return Err(err(statement, "useRef declaration required"));
    };
    if decl.kind != VariableDeclarationKind::Const || decl.declare || decl.declarations.len() != 1 {
        return Err(err(
            statement,
            "plain const handle = useRef(initial) required",
        ));
    }
    let binding = &decl.declarations[0];
    let BindingPattern::BindingIdentifier(name) = &binding.id else {
        return Err(err(statement, "useRef requires an identifier binding"));
    };
    let Some(Expression::CallExpression(call)) = &binding.init else {
        return Err(err(statement, "useRef call expression required"));
    };
    if binding.definite
        || call.optional
        || call.arguments.len() > 1
        || !matches!(&call.callee, Expression::Identifier(callee) if callee.name == "useRef")
    {
        return Err(err(
            statement,
            "useRef requires zero or one literal/null initializer",
        ));
    }
    let (kind, initial) = match call.arguments.as_slice() {
        [] => (RefKind::Element, None),
        [arg] => {
            let expr = arg
                .as_expression()
                .ok_or_else(|| err(statement, "spread useRef initializer unsupported"))?;
            match unwrap(expr) {
                Expression::NullLiteral(_) => (RefKind::Element, None),
                other => (RefKind::Value, Some(state::literal(other)?)),
            }
        }
        _ => unreachable!(),
    };
    Ok(RefBinding {
        name: name.name.to_string(),
        kind,
        initial,
        span: location(statement),
    })
}

fn unwrap<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    while let Expression::ParenthesizedExpression(inner) = expr {
        expr = &inner.expression;
    }
    expr
}

/// Validates every `data-meari-ref` attribute points to a declared `RefBinding`,
/// rejects duplicate attachment of the same ref handle, and classifies custom-paint targets.
pub(in super::super) fn resolve(
    root: &mut Node,
    refs: &mut [RefBinding],
) -> Result<(), Diagnostic> {
    let mut attached = BTreeSet::new();
    fn visit(
        node: &Node,
        refs: &mut [RefBinding],
        attached: &mut BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        match &node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => visit(&repeat.template, refs, attached),
            NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
                nodes.iter().try_for_each(|c| visit(c, refs, attached))
            }
            NodeKind::Text(_) => Ok(()),
            NodeKind::Element {
                tag,
                attributes,
                children,
            } => {
                for attribute in attributes {
                    if attribute.name == REF_ATTRIBUTE {
                        let Value::String(name) = &attribute.value else {
                            return Err(Diagnostic::unsupported(
                                node.span,
                                "ref attribute requires a declared useRef identifier",
                            ));
                        };
                        let binding = refs
                            .iter_mut()
                            .find(|binding| binding.name == *name)
                            .ok_or_else(|| {
                                Diagnostic::unsupported(
                                    node.span,
                                    format!("ref target `{name}` is not a declared useRef binding"),
                                )
                            })?;
                        if !attached.insert(name.clone()) {
                            return Err(Diagnostic::unsupported(
                                node.span,
                                format!("useRef `{name}` cannot be attached to multiple elements"),
                            ));
                        }
                        let is_custom_paint = tag == "canvas"
                            || attributes.iter().any(|attr| {
                                matches!(
                                    attr.name.as_str(),
                                    "data-custom-paint" | "data-meari-custom-paint"
                                )
                            });
                        binding.kind = if is_custom_paint {
                            RefKind::CustomPaint
                        } else {
                            RefKind::Element
                        };
                    }
                    if let Value::NodeSlot(NodeSlot::Content(nodes)) = &attribute.value {
                        nodes.iter().try_for_each(|c| visit(c, refs, attached))?;
                    }
                }
                children.iter().try_for_each(|c| visit(c, refs, attached))
            }
        }
    }
    visit(root, refs, &mut attached)
}
