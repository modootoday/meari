//! Bounded conditional `className` lowering (`cond ? "a" : "b"` and template literals).
use super::super::err;
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, ConditionOperand, ConditionRoot, ConditionTest,
};
use crate::domain::{Attribute, Diagnostic, Value};
use oxc_ast::ast::*;
use oxc_syntax::operator::{BinaryOperator, UnaryOperator};

pub(in super::super) fn lower_class_attribute(
    expr: &Expression<'_>,
) -> Result<Option<Attribute>, Diagnostic> {
    let expr = unwrap(expr);
    let condition = match expr {
        Expression::ConditionalExpression(ternary) => parse_ternary(ternary)?,
        Expression::TemplateLiteral(template) => parse_template(template)?,
        _ => return Ok(None),
    };
    Ok(Some(Attribute {
        name: CLASS_CONDITION_ATTRIBUTE.into(),
        value: Value::String(condition.encode()),
    }))
}

fn unwrap<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    while let Expression::ParenthesizedExpression(inner) = expr {
        expr = &inner.expression;
    }
    expr
}

fn parse_template(template: &TemplateLiteral<'_>) -> Result<ClassCondition, Diagnostic> {
    if template.expressions.is_empty() && template.quasis.len() == 1 {
        let text = template.quasis[0]
            .value
            .cooked
            .as_ref()
            .ok_or_else(|| err(template, "invalid template literal escape"))?;
        return Ok(ClassCondition {
            test: ConditionTest::Bool { value: true },
            when_true: text.to_string(),
            when_false: text.to_string(),
        });
    }
    if template.expressions.len() != 1 || template.quasis.len() != 2 {
        return Err(err(
            template,
            "template className supports at most one conditional interpolation",
        ));
    }
    let prefix = template.quasis[0]
        .value
        .cooked
        .as_ref()
        .ok_or_else(|| err(template, "invalid template prefix"))?
        .as_str();
    let suffix = template.quasis[1]
        .value
        .cooked
        .as_ref()
        .ok_or_else(|| err(template, "invalid template suffix"))?
        .as_str();
    let Expression::ConditionalExpression(ternary) = unwrap(&template.expressions[0]) else {
        return Err(err(
            &template.expressions[0],
            "template className interpolation requires `cond ? \"a\" : \"b\"`",
        ));
    };
    let mut inner = parse_ternary(ternary)?;
    inner.when_true = format!("{prefix}{}{suffix}", inner.when_true)
        .trim()
        .to_owned();
    inner.when_false = format!("{prefix}{}{suffix}", inner.when_false)
        .trim()
        .to_owned();
    Ok(inner)
}

fn parse_ternary(ternary: &ConditionalExpression<'_>) -> Result<ClassCondition, Diagnostic> {
    let when_true = string_branch(&ternary.consequent)?;
    let when_false = string_branch(&ternary.alternate)?;
    let test = parse_test(&ternary.test, 0)?;
    Ok(ClassCondition {
        test,
        when_true,
        when_false,
    })
}

fn string_branch(expr: &Expression<'_>) -> Result<String, Diagnostic> {
    match unwrap(expr) {
        Expression::StringLiteral(literal) => Ok(literal.value.to_string()),
        other => Err(err(
            other,
            "conditional className branches must be string literals",
        )),
    }
}

fn parse_test(expr: &Expression<'_>, depth: usize) -> Result<ConditionTest, Diagnostic> {
    if depth > 32 {
        return Err(err(expr, "conditional className test exceeds depth budget"));
    }
    match unwrap(expr) {
        Expression::BooleanLiteral(b) => Ok(ConditionTest::Bool { value: b.value }),
        Expression::Identifier(ident) => Ok(ConditionTest::StateBool {
            name: ident.name.to_string(),
        }),
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            Ok(ConditionTest::PropBool {
                name: member.property.name.to_string(),
            })
        }
        Expression::StaticMemberExpression(member) if !member.optional => {
            let (root, path) = parse_member_chain(member)?;
            Ok(ConditionTest::MemberBool { root, path })
        }
        Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::LogicalNot => {
            Ok(ConditionTest::Not {
                operand: Box::new(parse_test(&unary.argument, depth + 1)?),
            })
        }
        Expression::BinaryExpression(binary) => {
            let left = parse_operand(&binary.left)?;
            let right = parse_operand(&binary.right)?;
            match binary.operator {
                BinaryOperator::StrictEquality => Ok(ConditionTest::Equal { left, right }),
                BinaryOperator::StrictInequality => Ok(ConditionTest::NotEqual { left, right }),
                _ => Err(err(
                    binary.as_ref(),
                    "conditional className comparison requires === or !==",
                )),
            }
        }
        other => Err(err(
            other,
            "conditional className test supports ===, !==, !, boolean state, prop, or item fields",
        )),
    }
}

fn parse_operand(expr: &Expression<'_>) -> Result<ConditionOperand, Diagnostic> {
    match unwrap(expr) {
        Expression::StringLiteral(s) => Ok(ConditionOperand::String {
            value: s.value.to_string(),
        }),
        Expression::BooleanLiteral(b) => Ok(ConditionOperand::Bool { value: b.value }),
        Expression::NumericLiteral(n) if n.value.is_finite() => Ok(ConditionOperand::Number {
            value: ryu_js::Buffer::new().format(n.value).to_owned(),
        }),
        Expression::UnaryExpression(u) if u.operator == UnaryOperator::UnaryNegation => {
            let Expression::NumericLiteral(n) = unwrap(&u.argument) else {
                return Err(err(
                    u.as_ref(),
                    "numeric literal required after unary minus",
                ));
            };
            if !n.value.is_finite() {
                return Err(err(u.as_ref(), "finite numeric literal required"));
            }
            Ok(ConditionOperand::Number {
                value: ryu_js::Buffer::new().format(-n.value).to_owned(),
            })
        }
        Expression::Identifier(ident) => Ok(ConditionOperand::State {
            name: ident.name.to_string(),
        }),
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            Ok(ConditionOperand::Prop {
                name: member.property.name.to_string(),
            })
        }
        Expression::StaticMemberExpression(member) if !member.optional => {
            let (root, path) = parse_member_chain(member)?;
            Ok(ConditionOperand::Member { root, path })
        }
        other => Err(err(
            other,
            "conditional className operand must be a scalar literal, state, prop, or item field",
        )),
    }
}

fn parse_member_chain(
    member: &StaticMemberExpression<'_>,
) -> Result<(ConditionRoot, Vec<String>), Diagnostic> {
    let mut path = vec![member.property.name.to_string()];
    let mut current = unwrap(&member.object);
    while let Expression::StaticMemberExpression(inner) = current {
        if inner.optional {
            return Err(err(
                inner.as_ref(),
                "optional chaining unsupported in className",
            ));
        }
        if matches!(&inner.object, Expression::Identifier(id) if id.name == "props") {
            path.reverse();
            return Ok((
                ConditionRoot::Prop {
                    name: inner.property.name.to_string(),
                },
                path,
            ));
        }
        path.push(inner.property.name.to_string());
        if path.len() > 32 {
            return Err(err(inner.as_ref(), "member path exceeds depth budget"));
        }
        current = unwrap(&inner.object);
    }
    let Expression::Identifier(ident) = current else {
        return Err(err(
            member,
            "conditional className member requires a props or repeat item root",
        ));
    };
    path.reverse();
    Ok((
        ConditionRoot::Local {
            name: ident.name.to_string(),
        },
        path,
    ))
}

/// Rewrites `ConditionOperand::State { name }` matching `item` to `ConditionOperand::Local { name }`.
pub(super) fn bind_local_item(condition: &mut ClassCondition, item: &str) {
    fn visit_operand(operand: &mut ConditionOperand, item: &str) {
        if let ConditionOperand::State { name } = operand
            && name == item
        {
            *operand = ConditionOperand::Local { name: item.into() };
        }
    }
    fn visit_test(test: &mut ConditionTest, item: &str) {
        match test {
            ConditionTest::Not { operand } => visit_test(operand, item),
            ConditionTest::Equal { left, right } | ConditionTest::NotEqual { left, right } => {
                visit_operand(left, item);
                visit_operand(right, item);
            }
            _ => {}
        }
    }
    visit_test(&mut condition.test, item);
}
