//! Interactive pointer, wheel, keyboard, and blur JSX event lowering.
pub(super) mod callbacks;

use super::{err, state};
use crate::application::carriers::{
    INPUT_BLUR_ATTRIBUTE, INTERACTIVE_BLUR_ATTRIBUTE, STATE_BLUR_ATTRIBUTE,
    interactive_event_attribute, interactive_event_kind, state_event_attribute,
};
use crate::domain::{
    Attribute, Diagnostic, Value,
    interaction_events::{InteractiveEventBinding, InteractiveEventKind},
};
use oxc_ast::ast::*;

/// Lowers `onPointerDown`, `onPointerMove`, `onPointerUp`, `onPointerCancel`,
/// `onPointerEnter`, `onPointerLeave`, `onWheel`, `onKeyDown`, `onKeyUp`, and `onBlur`.
pub(super) fn lower_event_attribute(
    tag: &str,
    name: &str,
    expr: &Expression<'_>,
) -> Result<Option<Attribute>, Diagnostic> {
    if name == "onBlur" {
        return lower_blur(tag, expr).map(Some);
    }
    let Some(kind) = interactive_event_kind(name) else {
        return Ok(None);
    };
    lower_interactive(kind, expr).map(Some)
}

fn lower_blur(tag: &str, expr: &Expression<'_>) -> Result<Attribute, Diagnostic> {
    match expr {
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            let binding = InteractiveEventBinding {
                kind: InteractiveEventKind::KeyUp,
                target: member.property.name.to_string(),
                capture_pointer: false,
                prevent_default: false,
                stop_propagation: false,
            };
            Ok(Attribute {
                name: INTERACTIVE_BLUR_ATTRIBUTE.into(),
                value: Value::String(serde_json::to_string(&binding).unwrap()),
            })
        }
        Expression::ArrowFunctionExpression(arrow) => {
            if arrow.params.items.is_empty() {
                if let Some(Expression::CallExpression(call)) = arrow.body.as_expression()
                    && let Expression::StaticMemberExpression(member) = &call.callee
                    && !member.optional
                    && !call.optional
                    && call.arguments.is_empty()
                    && matches!(&member.object, Expression::Identifier(id) if id.name == "props")
                {
                    let binding = InteractiveEventBinding {
                        kind: InteractiveEventKind::KeyUp,
                        target: member.property.name.to_string(),
                        capture_pointer: false,
                        prevent_default: false,
                        stop_propagation: false,
                    };
                    return Ok(Attribute {
                        name: INTERACTIVE_BLUR_ATTRIBUTE.into(),
                        value: Value::String(serde_json::to_string(&binding).unwrap()),
                    });
                }
                let Value::Event(event) = state::event(arrow)? else {
                    return Err(err(
                        expr,
                        "onBlur handler requires a state setter or prop callback",
                    ));
                };
                return Ok(Attribute {
                    name: STATE_BLUR_ATTRIBUTE.into(),
                    value: Value::String(serde_json::to_string(&event).unwrap()),
                });
            }
            if !["input", "Input", "textarea", "select"].contains(&tag) {
                return Err(err(
                    expr,
                    "parameterized onBlur input handler requires input, textarea, or select",
                ));
            }
            let Value::Input(binding) = state::event(arrow)? else {
                return Err(err(expr, "onBlur handler requires a typed input setter"));
            };
            Ok(Attribute {
                name: INPUT_BLUR_ATTRIBUTE.into(),
                value: Value::String(serde_json::to_string(&binding).unwrap()),
            })
        }
        Expression::ParenthesizedExpression(inner) => lower_blur(tag, &inner.expression),
        _ => Err(err(
            expr,
            "onBlur requires a state updater, input setter, or declared props callback",
        )),
    }
}

fn lower_interactive(
    kind: InteractiveEventKind,
    expr: &Expression<'_>,
) -> Result<Attribute, Diagnostic> {
    match expr {
        Expression::ParenthesizedExpression(inner) => lower_interactive(kind, &inner.expression),
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            let binding = InteractiveEventBinding {
                kind,
                target: member.property.name.to_string(),
                capture_pointer: false,
                prevent_default: false,
                stop_propagation: false,
            };
            Ok(Attribute {
                name: interactive_event_attribute(kind),
                value: Value::String(serde_json::to_string(&binding).unwrap()),
            })
        }
        Expression::ArrowFunctionExpression(arrow) => {
            if arrow.r#async
                || arrow.type_parameters.is_some()
                || arrow.return_type.is_some()
                || arrow.params.rest.is_some()
                || arrow.params.items.len() > 1
            {
                return Err(err(
                    arrow.as_ref(),
                    "interactive event handler requires a synchronous plain arrow",
                ));
            }
            if let Some(binding) = parse_interactive_callback_arrow(kind, arrow)? {
                return Ok(Attribute {
                    name: interactive_event_attribute(kind),
                    value: Value::String(serde_json::to_string(&binding).unwrap()),
                });
            }
            if arrow.params.items.is_empty()
                && let Some(Expression::CallExpression(call)) = arrow.body.as_expression()
            {
                let event = state::setter_call(call)?;
                return Ok(Attribute {
                    name: state_event_attribute(kind),
                    value: Value::String(serde_json::to_string(&event).unwrap()),
                });
            }
            Err(err(
                arrow.as_ref(),
                "interactive event handler requires a declared props callback or state updater",
            ))
        }
        _ => Err(err(
            expr,
            "interactive event attribute requires a declared props callback or state updater",
        )),
    }
}

fn parse_interactive_callback_arrow(
    kind: InteractiveEventKind,
    arrow: &ArrowFunctionExpression<'_>,
) -> Result<Option<InteractiveEventBinding>, Diagnostic> {
    let event_param = match arrow.params.items.as_slice() {
        [] => None,
        [param] => {
            let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
                return Err(err(param, "event parameter must be a plain identifier"));
            };
            if param.initializer.is_some() || param.optional || !param.decorators.is_empty() {
                return Err(err(param, "plain event parameter identifier required"));
            }
            Some(ident.name.as_str())
        }
        _ => {
            return Err(err(
                arrow,
                "interactive event supports at most one parameter",
            ));
        }
    };
    if let Some(expr) = arrow.body.as_expression() {
        let Some(target) = props_callback_call(expr, event_param)? else {
            return Ok(None);
        };
        return Ok(Some(InteractiveEventBinding {
            kind,
            target,
            capture_pointer: false,
            prevent_default: false,
            stop_propagation: false,
        }));
    }
    let mut capture_pointer = false;
    let mut prevent_default = false;
    let mut stop_propagation = false;
    let mut target = None;
    let ArrowFunctionBody::FunctionBody(body) = &arrow.body else {
        return Ok(None);
    };
    for statement in &body.statements {
        let Statement::ExpressionStatement(stmt) = statement else {
            return Err(err(
                statement,
                "interactive event block supports only event flags and one props callback call",
            ));
        };
        if let Some(param) = event_param
            && let Some(flag) = parse_event_flag(&stmt.expression, param)
        {
            match flag {
                EventFlag::PreventDefault => prevent_default = true,
                EventFlag::StopPropagation => stop_propagation = true,
                EventFlag::CapturePointer => capture_pointer = true,
            }
            continue;
        }
        if let Some(prop) = props_callback_call(&stmt.expression, event_param)? {
            if target.replace(prop).is_some() {
                return Err(err(
                    statement,
                    "interactive event supports at most one props callback call",
                ));
            }
            continue;
        }
        return Err(err(
            statement,
            "unsupported statement inside interactive event handler",
        ));
    }
    Ok(target.map(|target| InteractiveEventBinding {
        kind,
        target,
        capture_pointer,
        prevent_default,
        stop_propagation,
    }))
}

enum EventFlag {
    PreventDefault,
    StopPropagation,
    CapturePointer,
}

fn parse_event_flag(expr: &Expression<'_>, param: &str) -> Option<EventFlag> {
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    if call.optional || member.optional {
        return None;
    }
    if call.arguments.is_empty()
        && matches!(&member.object, Expression::Identifier(id) if id.name == param)
    {
        return match member.property.name.as_str() {
            "preventDefault" => Some(EventFlag::PreventDefault),
            "stopPropagation" => Some(EventFlag::StopPropagation),
            _ => None,
        };
    }
    if member.property.name == "setPointerCapture"
        && call.arguments.len() == 1
        && let Expression::StaticMemberExpression(target) = &member.object
        && !target.optional
        && target.property.name == "currentTarget"
        && matches!(&target.object, Expression::Identifier(id) if id.name == param)
        && let Some(Expression::StaticMemberExpression(arg)) = call.arguments[0].as_expression()
        && !arg.optional
        && arg.property.name == "pointerId"
        && matches!(&arg.object, Expression::Identifier(id) if id.name == param)
    {
        return Some(EventFlag::CapturePointer);
    }
    None
}

fn props_callback_call(
    expr: &Expression<'_>,
    event_param: Option<&str>,
) -> Result<Option<String>, Diagnostic> {
    let Expression::CallExpression(call) = expr else {
        return Ok(None);
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return Ok(None);
    };
    if !matches!(&member.object, Expression::Identifier(id) if id.name == "props") {
        return Ok(None);
    }
    if call.optional || call.type_arguments.is_some() || member.optional {
        return Err(err(
            call.as_ref(),
            "optional/generic event callback unsupported",
        ));
    }
    match call.arguments.as_slice() {
        [] => Ok(Some(member.property.name.to_string())),
        [arg] => {
            if let Some(param) = event_param
                && matches!(arg.as_expression(), Some(Expression::Identifier(id)) if id.name == param)
            {
                Ok(Some(member.property.name.to_string()))
            } else {
                Err(err(
                    call.as_ref(),
                    "interactive callback call may forward only its event parameter or no arguments",
                ))
            }
        }
        _ => Err(err(
            call.as_ref(),
            "interactive callback supports at most one event argument",
        )),
    }
}
