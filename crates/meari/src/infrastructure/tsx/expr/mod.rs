//! Expression, boolean predicate, conditional, and `.map()` lowering for TSX.
pub(super) mod bool_expression;
pub(super) mod conditional;
pub(super) mod conditional_attr;
pub(super) mod repeat;
mod repeat_static;

use super::{err, jsx, state};
use crate::domain::{Diagnostic, Value, member_value, node_slots};
use oxc_ast::ast::*;

pub(super) fn value(expr: &Expression<'_>) -> Result<Value, Diagnostic> {
    match expr {
        Expression::NullLiteral(_) => Ok(Value::NodeSlot(node_slots::NodeSlot::Empty)),
        Expression::JSXElement(node) => Ok(Value::NodeSlot(node_slots::NodeSlot::Content(vec![
            jsx::element(node)?,
        ]))),
        Expression::JSXFragment(fragment) => Ok(Value::NodeSlot(node_slots::NodeSlot::Content(
            jsx::jsx_children(&fragment.children)?,
        ))),
        Expression::StringLiteral(s) => Ok(Value::String(s.value.to_string())),
        Expression::BooleanLiteral(b) => Ok(Value::Bool(b.value)),
        Expression::LogicalExpression(_) | Expression::BinaryExpression(_) => {
            bool_expression::parse(expr)
                .map(Box::new)
                .map(Value::Predicate)
        }
        Expression::ParenthesizedExpression(value_) => value(&value_.expression),
        Expression::UnaryExpression(unary)
            if unary.operator == oxc_syntax::operator::UnaryOperator::LogicalNot =>
        {
            match value(&unary.argument)? {
                Value::Prop(prop) => Ok(Value::NotProp(prop)),
                _ => bool_expression::parse(expr)
                    .map(Box::new)
                    .map(Value::Predicate),
            }
        }
        Expression::ArrowFunctionExpression(arrow) => {
            if matches!(
                arrow.body.as_expression(),
                Some(Expression::CallExpression(call))
                    if matches!(
                        &call.callee,
                        Expression::StaticMemberExpression(member)
                            if matches!(&member.object, Expression::Identifier(name) if name.name == "props")
                    )
            ) {
                crate::infrastructure::source_callbacks::lower(expr).map(Value::Callback)
            } else {
                state::event(arrow)
            }
        }
        Expression::Identifier(i) => Ok(Value::Id(i.name.to_string())),
        Expression::StaticMemberExpression(m)
            if !m.optional
                && matches!(&m.object, Expression::Identifier(i) if i.name == "props") =>
        {
            Ok(Value::Prop(m.property.name.to_string()))
        }
        Expression::StaticMemberExpression(member) if !member.optional => {
            let (root, mut path) = match value(&member.object)? {
                Value::Id(name) => (Value::Local(name), Vec::new()),
                Value::Prop(name) => (Value::Prop(name), Vec::new()),
                Value::Member(member) => (*member.root, member.path),
                _ => {
                    return Err(err(
                        expr,
                        "member requires a declared record prop or repeat item",
                    ));
                }
            };
            if path.len() >= 32 {
                return Err(err(expr, "record member exceeds depth budget"));
            }
            path.push(member.property.name.to_string());
            Ok(Value::Member(member_value::MemberValue {
                root: Box::new(root),
                path,
            }))
        }
        Expression::AwaitExpression(_) => Err(err(
            expr,
            "async/await expressions are unsupported; use declarative AsyncBoundaryState",
        )),
        Expression::NewExpression(new_expr) if matches!(&new_expr.callee, Expression::Identifier(id) if id.name == "Promise") => {
            Err(err(
                expr,
                "arbitrary JS Promises are unsupported; use declarative AsyncBoundaryState",
            ))
        }
        Expression::CallExpression(_) => Err(err(
            expr,
            "arbitrary JS function calls are unsupported; use supported hooks or declarative bindings",
        )),
        _ => Err(err(
            expr,
            "only string/bool literals and props.name supported; hooks/effects/expressions unsupported",
        )),
    }
}

pub(super) fn jsx_value(expr: &JSXExpression<'_>) -> Result<Value, Diagnostic> {
    expr.as_expression()
        .ok_or_else(|| err(expr, "empty JSX expression unsupported"))
        .and_then(value)
}
