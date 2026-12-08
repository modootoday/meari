//! Tree substitution helpers for `useContext` bindings and local helper component props.
use super::super::err;
use super::context::ContextValue;
use crate::application::carriers::{
    CLASS_CONDITION_ATTRIBUTE, ClassCondition, ConditionOperand, ConditionRoot, ConditionTest,
};
use crate::domain::{Diagnostic, Node, NodeKind, Value, node_slots::NodeSlot};
use oxc_ast::ast::JSXElement;
use std::collections::BTreeMap;

pub(in super::super) fn substitute_context_binding(
    node: &mut Node,
    binding: &str,
    value: &ContextValue,
) -> Result<(), Diagnostic> {
    let replace = |target: &mut Value, span: crate::domain::Span| -> Result<(), Diagnostic> {
        match (target.clone(), value) {
            (Value::Id(name), ContextValue::Scalar(replacement)) if name == binding => {
                *target = replacement.clone();
            }
            (Value::Id(name), ContextValue::Record(_)) if name == binding => {
                return Err(Diagnostic::unsupported(
                    span,
                    "object context value requires a scalar field read such as ctx.theme",
                ));
            }
            (Value::Member(member), ContextValue::Record(fields)) if matches!(member.root.as_ref(), Value::Local(name) if name == binding) =>
            {
                let [field] = member.path.as_slice() else {
                    return Err(Diagnostic::unsupported(
                        span,
                        "nested context member path is unsupported",
                    ));
                };
                let replacement = fields.get(field).ok_or_else(|| {
                    Diagnostic::unsupported(span, format!("unknown context field `{field}`"))
                })?;
                *target = replacement.clone();
            }
            (Value::Member(member), ContextValue::Scalar(_)) if matches!(member.root.as_ref(), Value::Local(name) if name == binding) =>
            {
                return Err(Diagnostic::unsupported(
                    span,
                    "cannot read a field from a scalar context value",
                ));
            }
            _ => {}
        }
        Ok(())
    };
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            replace(&mut repeat.source, node.span)?;
            if repeat.item != binding {
                substitute_context_binding(&mut repeat.template, binding, value)?;
            }
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                substitute_context_binding(child, binding, value)?;
            }
        }
        NodeKind::Text(val) => replace(val, node.span)?,
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            for attribute in attributes {
                if attribute.name == CLASS_CONDITION_ATTRIBUTE
                    && let Value::String(raw) = &mut attribute.value
                    && let Ok(mut cond) = ClassCondition::decode(raw)
                {
                    substitute_context_in_condition(&mut cond.test, binding, value);
                    *raw = cond.encode();
                    continue;
                }
                replace(&mut attribute.value, node.span)?;
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attribute.value {
                    for child in nodes {
                        substitute_context_binding(child, binding, value)?;
                    }
                }
            }
            for child in children {
                substitute_context_binding(child, binding, value)?;
            }
        }
    }
    Ok(())
}

pub(super) fn substitute_local_props(
    node: &mut Node,
    param: &str,
    props: &BTreeMap<String, Value>,
    source: &JSXElement<'_>,
) -> Result<(), Diagnostic> {
    let replace = |target: &mut Value| -> Result<(), Diagnostic> {
        if let Value::Prop(name) = target
            && param == "props"
        {
            *target = props
                .get(name)
                .cloned()
                .ok_or_else(|| err(source, "missing local component prop"))?;
        } else if let Value::Member(member) = target
            && matches!(member.root.as_ref(), Value::Local(root) if root == param)
        {
            let [field] = member.path.as_slice() else {
                return Err(err(source, "nested local component prop unsupported"));
            };
            *target = props
                .get(field)
                .cloned()
                .ok_or_else(|| err(source, "missing local component prop"))?;
        }
        Ok(())
    };
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            replace(&mut repeat.source)?;
            substitute_local_props(&mut repeat.template, param, props, source)
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
            for child in nodes {
                substitute_local_props(child, param, props, source)?;
            }
            Ok(())
        }
        NodeKind::Text(val) => replace(val),
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            for attribute in attributes {
                replace(&mut attribute.value)?;
            }
            for child in children {
                substitute_local_props(child, param, props, source)?;
            }
            Ok(())
        }
    }
}

fn substitute_context_in_condition(test: &mut ConditionTest, binding: &str, value: &ContextValue) {
    let resolve_val = |v: &Value| -> Option<ConditionOperand> {
        match v {
            Value::String(s) => Some(ConditionOperand::String { value: s.clone() }),
            Value::Bool(b) => Some(ConditionOperand::Bool { value: *b }),
            Value::Id(name) | Value::State(name) => {
                Some(ConditionOperand::State { name: name.clone() })
            }
            Value::Prop(name) => Some(ConditionOperand::Prop { name: name.clone() }),
            _ => None,
        }
    };
    let sub_operand = |op: &mut ConditionOperand| match (op.clone(), value) {
        (ConditionOperand::State { name }, ContextValue::Scalar(v)) if name == binding => {
            if let Some(next) = resolve_val(v) {
                *op = next;
            }
        }
        (
            ConditionOperand::Member {
                root: ConditionRoot::Local { name },
                path,
            },
            ContextValue::Record(fields),
        ) if name == binding => {
            if let [field] = path.as_slice()
                && let Some(v) = fields.get(field)
                && let Some(next) = resolve_val(v)
            {
                *op = next;
            }
        }
        _ => {}
    };
    match test {
        ConditionTest::StateBool { name } if name == binding => {
            if let ContextValue::Scalar(Value::Bool(flag)) = value {
                *test = ConditionTest::Bool { value: *flag };
            } else if let ContextValue::Scalar(Value::Id(s) | Value::State(s)) = value {
                *test = ConditionTest::StateBool { name: s.clone() };
            } else if let ContextValue::Scalar(Value::Prop(p)) = value {
                *test = ConditionTest::PropBool { name: p.clone() };
            }
        }
        ConditionTest::MemberBool {
            root: ConditionRoot::Local { name },
            path,
        } if name == binding => {
            if let ContextValue::Record(fields) = value
                && let [field] = path.as_slice()
                && let Some(Value::Bool(flag)) = fields.get(field)
            {
                *test = ConditionTest::Bool { value: *flag };
            }
        }
        ConditionTest::Not { operand } => substitute_context_in_condition(operand, binding, value),
        ConditionTest::Equal { left, right } | ConditionTest::NotEqual { left, right } => {
            sub_operand(left);
            sub_operand(right);
        }
        _ => {}
    }
}
