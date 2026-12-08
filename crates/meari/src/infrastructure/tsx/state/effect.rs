//! Dependency-tracked `useEffect` lowering with optional cleanup handlers.
use super::super::{
    err,
    hooks::memo::{DepEnv, parse_deps_array, unwrap_parens},
    location,
};
use crate::application::state_program::hooks_runtime::EffectRuntimeSpec;
use crate::domain::{
    Diagnostic, Prop, PropType,
    component_state::StateValue,
    effects::{EffectCleanupKind, EffectNode},
    state_program::{StateBinding, StateEvent, StateUpdate},
};
use oxc_ast::ast::*;
use std::collections::BTreeSet;

pub(in super::super) fn is_effect(statement: &Statement<'_>) -> bool {
    matches!(statement, Statement::ExpressionStatement(expression)
        if matches!(&expression.expression, Expression::CallExpression(call)
            if matches!(&call.callee, Expression::Identifier(name) if name.name == "useEffect")))
}

pub(in super::super) fn parse_effect(
    statement: &Statement<'_>,
    effect_index: usize,
    states: &[StateBinding],
    props: &[Prop],
    env: &DepEnv<'_>,
) -> Result<(EffectNode, EffectRuntimeSpec, Vec<StateEvent>), Diagnostic> {
    let Statement::ExpressionStatement(expression) = statement else {
        return Err(err(statement, "useEffect statement required"));
    };
    let Expression::CallExpression(call) = &expression.expression else {
        return Err(err(statement, "useEffect call required"));
    };
    if call.optional || call.type_arguments.is_some() {
        return Err(err(call.as_ref(), "plain useEffect(fn, [deps]) required"));
    }
    let [effect, dependencies] = call.arguments.as_slice() else {
        return Err(err(
            call.as_ref(),
            "useEffect requires a callback and dependency array",
        ));
    };
    let deps_expr = dependencies
        .as_expression()
        .ok_or_else(|| err(call.as_ref(), "useEffect dependency array required"))?;
    let (mount_only, deps) = parse_deps_array(deps_expr, env)?;

    let Some(Expression::ArrowFunctionExpression(arrow)) =
        effect.as_expression().map(unwrap_parens)
    else {
        return Err(err(
            call.as_ref(),
            "useEffect callback must be an arrow function",
        ));
    };
    if arrow.r#async
        || arrow.type_parameters.is_some()
        || arrow.return_type.is_some()
        || arrow.params.rest.is_some()
        || !arrow.params.items.is_empty()
    {
        return Err(err(
            arrow.as_ref(),
            "plain synchronous zero-argument effect required",
        ));
    }
    let ArrowFunctionBody::FunctionBody(body) = &arrow.body else {
        return Err(err(arrow.as_ref(), "effect requires a block body {...}"));
    };
    if !body.directives.is_empty() {
        return Err(err(arrow.as_ref(), "effect body directives unsupported"));
    }
    if mount_only && body.statements.is_empty() {
        return Err(err(
            arrow.as_ref(),
            "mount-only useEffect(..., []) requires a non-empty body",
        ));
    }

    let mut actions = Vec::new();
    let mut timers = BTreeSet::new();
    let mut subscriptions = BTreeSet::new();
    let mut cleanup = EffectCleanupKind::None;
    let mut cleanup_actions = Vec::new();
    let mut has_non_setter_stmt = false;

    for (idx, stmt) in body.statements.iter().enumerate() {
        let is_last = idx + 1 == body.statements.len();
        if let Statement::ReturnStatement(ret) = stmt {
            if !is_last {
                return Err(err(
                    stmt,
                    "effect cleanup return must be the final statement",
                ));
            }
            let Some(ret_expr) = ret.argument.as_ref().map(unwrap_parens) else {
                return Err(err(stmt, "effect return must be a cleanup arrow () => ..."));
            };
            let (kind, c_actions) =
                parse_cleanup(ret_expr, states, props, env, &timers, &subscriptions)?;
            cleanup = kind;
            cleanup_actions = c_actions;
            continue;
        }
        match stmt {
            Statement::VariableDeclaration(var_decl) => {
                has_non_setter_stmt = true;
                parse_resource_decl(
                    var_decl,
                    states,
                    env,
                    &mut timers,
                    &mut subscriptions,
                    &mut actions,
                )?;
            }
            Statement::ExpressionStatement(es) => {
                match parse_effect_expr(&es.expression, states, props, env)? {
                    EffectExprAction::Setter(event) => actions.push(event),
                    EffectExprAction::SideEffectOnly => has_non_setter_stmt = true,
                }
            }
            _ => {
                return Err(err(
                    stmt,
                    "effect body supports only state setter calls, timer/subscription setup, and cleanup return",
                ));
            }
        }
    }

    let id = format!("effect_{effect_index}");
    let node = EffectNode {
        id: id.clone(),
        mount_only,
        dependencies: deps,
        cleanup: cleanup.clone(),
        span: location(statement),
    };
    node.validate().map_err(|msg| err(statement, &msg))?;

    // Preserve parse-time state folding for mount-only `[]` pure-setter effects without cleanup.
    let folded_at_parse = mount_only
        && cleanup == EffectCleanupKind::None
        && !has_non_setter_stmt
        && !actions.is_empty();
    let fold_events = if folded_at_parse {
        std::mem::take(&mut actions)
    } else {
        Vec::new()
    };

    let spec = EffectRuntimeSpec {
        id,
        folded_at_parse,
        actions,
        cleanup_actions,
    };
    Ok((node, spec, fold_events))
}

pub(in super::super) fn fold_mount_updates(
    states: &mut [StateBinding],
    events: &[StateEvent],
    statement: &Statement<'_>,
) -> Result<(), Diagnostic> {
    for event in events {
        let binding = states
            .iter_mut()
            .find(|binding| binding.setter == event.setter)
            .ok_or_else(|| err(statement, "effect calls an unknown state setter"))?;
        binding.initial = apply_static_mount_update(&binding.initial, &event.update, statement)?;
    }
    Ok(())
}

enum EffectExprAction {
    Setter(StateEvent),
    SideEffectOnly,
}

fn parse_effect_expr(
    expr: &Expression<'_>,
    states: &[StateBinding],
    props: &[Prop],
    env: &DepEnv<'_>,
) -> Result<EffectExprAction, Diagnostic> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return Err(err(
            expr,
            "effect body supports only state setter calls or declared callbacks",
        ));
    };
    if let Expression::Identifier(id) = &call.callee {
        let resolved_setter = env.resolve_name(id.name.as_str());
        if states.iter().any(|s| s.setter == resolved_setter) {
            let mut event = super::setter_call(call)?;
            event.setter = resolved_setter;
            // Verify literal/type compatibility eagerly for Set updates.
            if let StateUpdate::Set(val) = &event.update {
                let binding = states.iter().find(|s| s.setter == event.setter).unwrap();
                if val.kind() != binding.initial.kind() {
                    return Err(err(
                        expr,
                        "effect setter value type does not match state slot type",
                    ));
                }
            }
            return Ok(EffectExprAction::Setter(event));
        }
    }
    if let Expression::StaticMemberExpression(member) = &call.callee
        && !member.optional
        && !call.optional
        && call.arguments.is_empty()
        && matches!(&member.object, Expression::Identifier(id) if id.name == "props")
        && props.iter().any(|p| {
            p.name == member.property.name.as_str() && matches!(p.kind, PropType::Callback(_))
        })
    {
        return Ok(EffectExprAction::SideEffectOnly);
    }
    if is_ref_method_call(call, env) {
        return Ok(EffectExprAction::SideEffectOnly);
    }
    Err(err(
        expr,
        "effect body supports only state setter calls or declared prop/ref callbacks",
    ))
}

fn parse_resource_decl(
    decl: &VariableDeclaration<'_>,
    states: &[StateBinding],
    env: &DepEnv<'_>,
    timers: &mut BTreeSet<String>,
    subscriptions: &mut BTreeSet<String>,
    actions: &mut Vec<StateEvent>,
) -> Result<(), Diagnostic> {
    if decl.kind != VariableDeclarationKind::Const || decl.declare || decl.declarations.len() != 1 {
        return Err(err(
            decl,
            "effect resource declaration requires const handle = ...",
        ));
    }
    let binding = &decl.declarations[0];
    let BindingPattern::BindingIdentifier(ident) = &binding.id else {
        return Err(err(decl, "effect resource requires identifier binding"));
    };
    let Some(Expression::CallExpression(call)) = binding.init.as_ref().map(unwrap_parens) else {
        return Err(err(
            decl,
            "effect resource requires a timer or subscription call",
        ));
    };
    if let Expression::Identifier(callee) = &call.callee
        && matches!(callee.name.as_str(), "setTimeout" | "setInterval")
    {
        let [cb_arg, delay_arg] = call.arguments.as_slice() else {
            return Err(err(
                call.as_ref(),
                "timer requires callback and finite delay",
            ));
        };
        let Some(Expression::NumericLiteral(ms)) = delay_arg.as_expression().map(unwrap_parens)
        else {
            return Err(err(call.as_ref(), "timer delay must be a numeric literal"));
        };
        if !ms.value.is_finite() || ms.value < 0.0 {
            return Err(err(
                call.as_ref(),
                "timer delay must be finite non-negative",
            ));
        }
        let Some(Expression::ArrowFunctionExpression(arrow)) =
            cb_arg.as_expression().map(unwrap_parens)
        else {
            return Err(err(
                call.as_ref(),
                "timer callback must be a synchronous arrow",
            ));
        };
        if arrow.r#async || !arrow.params.items.is_empty() {
            return Err(err(
                arrow.as_ref(),
                "synchronous zero-arg timer callback required",
            ));
        }
        let Some(body_expr) = arrow.body.as_expression() else {
            return Err(err(
                arrow.as_ref(),
                "timer callback must be a single-expression arrow () => setter(...)",
            ));
        };
        if let EffectExprAction::Setter(event) = parse_effect_expr(body_expr, states, &[], env)? {
            actions.push(event);
        }
        timers.insert(ident.name.to_string());
        return Ok(());
    }
    if let Expression::Identifier(callee) = &call.callee
        && callee.name == "subscribe"
    {
        subscriptions.insert(ident.name.to_string());
        return Ok(());
    }
    Err(err(
        decl,
        "unsupported resource declaration inside useEffect",
    ))
}

fn parse_cleanup(
    expr: &Expression<'_>,
    states: &[StateBinding],
    props: &[Prop],
    env: &DepEnv<'_>,
    timers: &BTreeSet<String>,
    subscriptions: &BTreeSet<String>,
) -> Result<(EffectCleanupKind, Vec<StateEvent>), Diagnostic> {
    let Expression::ArrowFunctionExpression(arrow) = expr else {
        return Err(err(
            expr,
            "effect cleanup must be a synchronous arrow () => ...",
        ));
    };
    if arrow.r#async
        || arrow.type_parameters.is_some()
        || arrow.return_type.is_some()
        || arrow.params.rest.is_some()
        || !arrow.params.items.is_empty()
    {
        return Err(err(
            arrow.as_ref(),
            "effect cleanup must be a synchronous zero-argument arrow",
        ));
    }
    let mut cleanup_actions = Vec::new();
    let mut kind = EffectCleanupKind::Callback("cleanup".into());
    if let Some(body_expr) = arrow.body.as_expression() {
        classify_cleanup_expr(
            body_expr,
            states,
            props,
            env,
            timers,
            subscriptions,
            &mut kind,
            &mut cleanup_actions,
        )?;
    } else if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
        if !body.directives.is_empty() {
            return Err(err(arrow.as_ref(), "cleanup directives unsupported"));
        }
        for stmt in &body.statements {
            let Statement::ExpressionStatement(es) = stmt else {
                return Err(err(
                    stmt,
                    "effect cleanup supports only setter, timer, subscription, or callback calls",
                ));
            };
            classify_cleanup_expr(
                &es.expression,
                states,
                props,
                env,
                timers,
                subscriptions,
                &mut kind,
                &mut cleanup_actions,
            )?;
        }
    }
    Ok((kind, cleanup_actions))
}

#[allow(clippy::too_many_arguments)]
fn classify_cleanup_expr(
    expr: &Expression<'_>,
    states: &[StateBinding],
    props: &[Prop],
    env: &DepEnv<'_>,
    timers: &BTreeSet<String>,
    subscriptions: &BTreeSet<String>,
    kind: &mut EffectCleanupKind,
    cleanup_actions: &mut Vec<StateEvent>,
) -> Result<(), Diagnostic> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return Err(err(expr, "effect cleanup supports only call expressions"));
    };
    if let Expression::Identifier(id) = &call.callee {
        if matches!(id.name.as_str(), "clearTimeout" | "clearInterval")
            && call.arguments.len() == 1
            && let Some(Expression::Identifier(timer_id)) = call.arguments[0].as_expression()
            && timers.contains(timer_id.name.as_str())
        {
            *kind = EffectCleanupKind::Timer(timer_id.name.to_string());
            return Ok(());
        }
        let resolved = env.resolve_name(id.name.as_str());
        if states.iter().any(|s| s.setter == resolved) {
            let mut event = super::setter_call(call)?;
            event.setter = resolved.clone();
            *kind = EffectCleanupKind::Callback(resolved);
            cleanup_actions.push(event);
            return Ok(());
        }
    }
    if let Expression::StaticMemberExpression(member) = &call.callee
        && !member.optional
        && !call.optional
    {
        if matches!(&member.object, Expression::Identifier(id) if id.name == "props")
            && call.arguments.is_empty()
            && props.iter().any(|p| {
                p.name == member.property.name.as_str() && matches!(p.kind, PropType::Callback(_))
            })
        {
            *kind = EffectCleanupKind::Callback(member.property.name.to_string());
            return Ok(());
        }
        if member.property.name == "unsubscribe"
            && let Expression::Identifier(sub_id) = &member.object
            && subscriptions.contains(sub_id.name.as_str())
        {
            *kind = EffectCleanupKind::Subscription(sub_id.name.to_string());
            return Ok(());
        }
    }
    Err(err(
        expr,
        "unsupported arbitrary call inside useEffect cleanup",
    ))
}

fn is_ref_method_call(call: &CallExpression<'_>, env: &DepEnv<'_>) -> bool {
    let member_target = match &call.callee {
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::StaticMemberExpression(m) => Some(m.as_ref()),
            _ => None,
        },
        Expression::StaticMemberExpression(m) => Some(m.as_ref()),
        _ => None,
    };
    if let Some(member) = member_target
        && let Expression::StaticMemberExpression(current_member) = &member.object
        && current_member.property.name == "current"
        && let Expression::Identifier(ref_id) = &current_member.object
    {
        let resolved = env.resolve_name(ref_id.name.as_str());
        return env.refs.iter().any(|r| r.name == resolved);
    }
    false
}

fn apply_static_mount_update(
    current: &StateValue,
    update: &StateUpdate,
    statement: &Statement<'_>,
) -> Result<StateValue, Diagnostic> {
    match (current, update) {
        (current, StateUpdate::Set(value)) if value.kind() == current.kind() => Ok(value.clone()),
        (StateValue::Bool(value), StateUpdate::Toggle) => Ok(StateValue::Bool(!value)),
        (StateValue::Number(value), StateUpdate::Add(delta)) => {
            let sum = value.as_f64().unwrap_or(f64::NAN) + delta.as_f64().unwrap_or(f64::NAN);
            Ok(StateValue::Number(
                serde_json::Number::from_f64(sum)
                    .filter(|_| sum.is_finite())
                    .ok_or_else(|| err(statement, "non-finite effect state number"))?,
            ))
        }
        _ => Err(err(
            statement,
            "effect setter requires a literal, toggle or numeric add of the same type",
        )),
    }
}
