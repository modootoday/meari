//! Dependency parsing and lowering for `useMemo`, `useCallback`, and hook dependency arrays.
use super::super::{err, location, state};
use crate::application::state_program::hooks_runtime::{
    CallbackRuntimeKind, CallbackRuntimeSpec, MEMO_BIND_ATTRIBUTE, MemoElementBindings, MemoExpr,
    MemoRuntimeSpec, render_memo_value,
};
use crate::domain::{
    Attribute, Diagnostic, Node, NodeKind, Value,
    component_state::StateValue,
    context::ContextConsumer,
    effects::{CallbackSlot, EffectDependency, MemoSlot},
    node_slots::NodeSlot,
    ref_handle::RefBinding,
    state_expression::{Binary, Unary},
    state_program::StateBinding,
};
use oxc_ast::ast::*;
use oxc_syntax::operator::{BinaryOperator as B, LogicalOperator as L, UnaryOperator as U};
use std::collections::BTreeMap;

pub(in super::super) struct DepEnv<'a> {
    pub(in super::super) states: &'a [StateBinding],
    pub(in super::super) refs: &'a [RefBinding],
    pub(in super::super) contexts: &'a [ContextConsumer],
    pub(in super::super) memos: &'a [MemoSlot],
    pub(in super::super) callbacks: &'a [CallbackSlot],
    pub(in super::super) aliases: &'a BTreeMap<String, String>,
    pub(in super::super) params: &'a BTreeMap<String, StateValue>,
}

impl<'a> DepEnv<'a> {
    pub(in super::super) fn resolve_name(&self, name: &str) -> String {
        self.aliases
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }
}

pub(in super::super) fn parse_deps_array(
    expr: &Expression<'_>,
    env: &DepEnv<'_>,
) -> Result<(bool, Vec<EffectDependency>), Diagnostic> {
    let Expression::ArrayExpression(array) = unwrap_parens(expr) else {
        return Err(err(expr, "dependency list must be an array literal [...]"));
    };
    if array.elements.is_empty() {
        return Ok((true, Vec::new()));
    }
    let mut deps = Vec::with_capacity(array.elements.len());
    for elem in &array.elements {
        let dep_expr = elem
            .as_expression()
            .ok_or_else(|| err(elem, "spread or hole in dependency array unsupported"))?;
        deps.push(parse_single_dep(dep_expr, env)?);
    }
    Ok((false, deps))
}

fn parse_single_dep(
    expr: &Expression<'_>,
    env: &DepEnv<'_>,
) -> Result<EffectDependency, Diagnostic> {
    match unwrap_parens(expr) {
        Expression::Identifier(id) => {
            let resolved = env.resolve_name(id.name.as_str());
            if env.states.iter().any(|s| s.name == resolved)
                || env.memos.iter().any(|m| m.name == resolved)
                || env.callbacks.iter().any(|c| c.name == resolved)
            {
                Ok(EffectDependency::State(resolved))
            } else if env.contexts.iter().any(|c| c.binding == resolved) {
                Ok(EffectDependency::Context(resolved))
            } else if env.refs.iter().any(|r| r.name == resolved) {
                Ok(EffectDependency::Ref(resolved))
            } else if env.params.contains_key(id.name.as_str()) {
                Ok(EffectDependency::Prop(id.name.to_string()))
            } else {
                Err(err(
                    expr,
                    "dependency must reference a declared state, memo, callback, context, ref, or prop",
                ))
            }
        }
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            Ok(EffectDependency::Prop(member.property.name.to_string()))
        }
        _ => Err(err(
            expr,
            "dependency array element must be an identifier or props.name",
        )),
    }
}

pub(in super::super) fn is_use_memo(statement: &Statement<'_>) -> bool {
    is_hook_var_decl(statement, "useMemo")
}

pub(in super::super) fn is_use_callback(statement: &Statement<'_>) -> bool {
    is_hook_var_decl(statement, "useCallback")
}

fn is_hook_var_decl(statement: &Statement<'_>, hook_name: &str) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(decl)
            if decl.declarations.iter().any(|binding| matches!(
                &binding.init,
                Some(Expression::CallExpression(call))
                    if matches!(&call.callee, Expression::Identifier(id) if id.name == hook_name)
            ))
    )
}

pub(in super::super) fn parse_use_memo(
    statement: &Statement<'_>,
    env: &DepEnv<'_>,
    slot_name_override: Option<String>,
) -> Result<(MemoSlot, MemoRuntimeSpec, StateValue), Diagnostic> {
    let (name, call) = extract_const_call(statement, "useMemo")?;
    let slot_name = slot_name_override.unwrap_or(name);
    let [factory, deps_expr] = call.arguments.as_slice() else {
        return Err(err(
            call,
            "useMemo requires a factory arrow and dependency array",
        ));
    };
    let (_, dependencies) = parse_deps_array(
        deps_expr
            .as_expression()
            .ok_or_else(|| err(call, "useMemo dependency array required"))?,
        env,
    )?;
    let Some(Expression::ArrowFunctionExpression(arrow)) =
        factory.as_expression().map(unwrap_parens)
    else {
        return Err(err(call, "useMemo factory must be an arrow function"));
    };
    if arrow.r#async
        || arrow.type_parameters.is_some()
        || arrow.return_type.is_some()
        || arrow.params.rest.is_some()
        || !arrow.params.items.is_empty()
    {
        return Err(err(
            arrow.as_ref(),
            "useMemo requires a synchronous zero-argument arrow",
        ));
    }
    let body_expr = if let Some(expr) = arrow.body.as_expression() {
        expr
    } else if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
        if !body.directives.is_empty() || body.statements.len() != 1 {
            return Err(err(
                arrow.as_ref(),
                "useMemo block body supports only a single return statement",
            ));
        }
        let Statement::ReturnStatement(ret) = &body.statements[0] else {
            return Err(err(
                &body.statements[0],
                "useMemo block body requires a return statement",
            ));
        };
        ret.argument
            .as_ref()
            .ok_or_else(|| err(ret.as_ref(), "useMemo return value required"))?
    } else {
        return Err(err(arrow.as_ref(), "useMemo body required"));
    };
    let expression = parse_memo_expr(body_expr, env, 0)?;
    let state_map: BTreeMap<String, StateValue> = env
        .states
        .iter()
        .map(|s| (s.name.clone(), s.initial.clone()))
        .collect();
    let initial = expression
        .evaluate(&state_map, &BTreeMap::new(), &BTreeMap::new())
        .unwrap_or_else(|_| StateValue::String(String::new()));
    let slot = MemoSlot {
        name: slot_name.clone(),
        dependencies,
        span: location(statement),
    };
    let spec = MemoRuntimeSpec {
        name: slot_name,
        expression,
    };
    Ok((slot, spec, initial))
}

pub(in super::super) fn parse_use_callback(
    statement: &Statement<'_>,
    env: &DepEnv<'_>,
    slot_name_override: Option<String>,
) -> Result<(CallbackSlot, CallbackRuntimeSpec), Diagnostic> {
    let (name, call) = extract_const_call(statement, "useCallback")?;
    let slot_name = slot_name_override.unwrap_or(name);
    let [fn_expr, deps_expr] = call.arguments.as_slice() else {
        return Err(err(
            call,
            "useCallback requires a callback arrow and dependency array",
        ));
    };
    let (_, dependencies) = parse_deps_array(
        deps_expr
            .as_expression()
            .ok_or_else(|| err(call, "useCallback dependency array required"))?,
        env,
    )?;
    let Some(Expression::ArrowFunctionExpression(arrow)) =
        fn_expr.as_expression().map(unwrap_parens)
    else {
        return Err(err(
            call,
            "useCallback requires a synchronous arrow function",
        ));
    };
    if arrow.r#async
        || arrow.type_parameters.is_some()
        || arrow.return_type.is_some()
        || arrow.params.rest.is_some()
        || arrow.params.items.len() > 1
    {
        return Err(err(
            arrow.as_ref(),
            "useCallback requires a synchronous arrow with at most one parameter",
        ));
    }
    let kind = lower_callback_arrow(arrow, env)?;
    let slot = CallbackSlot {
        name: slot_name.clone(),
        dependencies,
        span: location(statement),
    };
    let spec = CallbackRuntimeSpec {
        name: slot_name,
        kind,
    };
    Ok((slot, spec))
}

fn lower_callback_arrow(
    arrow: &ArrowFunctionExpression<'_>,
    env: &DepEnv<'_>,
) -> Result<CallbackRuntimeKind, Diagnostic> {
    if let Some(expr) = arrow.body.as_expression()
        && let Expression::CallExpression(call) = unwrap_parens(expr)
        && let Expression::StaticMemberExpression(member) = &call.callee
        && matches!(&member.object, Expression::Identifier(id) if id.name == "props")
    {
        let handler = crate::infrastructure::source_callbacks::lower(expr)?;
        return Ok(CallbackRuntimeKind::HostCallback(handler));
    }
    match state::event(arrow)? {
        Value::Event(mut event) => {
            event.setter = env.resolve_name(&event.setter);
            Ok(CallbackRuntimeKind::StateEvent(event))
        }
        Value::Input(mut binding) => {
            binding.setter = env.resolve_name(&binding.setter);
            Ok(CallbackRuntimeKind::InputEvent(binding))
        }
        _ => Err(err(
            arrow,
            "useCallback requires a supported state setter, input handler, or props callback",
        )),
    }
}

pub(in super::super) fn parse_memo_expr(
    expr: &Expression<'_>,
    env: &DepEnv<'_>,
    depth: u32,
) -> Result<MemoExpr, Diagnostic> {
    if depth > 64 {
        return Err(err(expr, "useMemo expression depth exceeds 64"));
    }
    let expr = unwrap_parens(expr);
    if let Ok(value) = state::literal(expr) {
        return Ok(MemoExpr::Literal { value });
    }
    match expr {
        Expression::Identifier(id) => {
            if let Some(val) = env.params.get(id.name.as_str()) {
                return Ok(MemoExpr::Literal { value: val.clone() });
            }
            let resolved = env.resolve_name(id.name.as_str());
            if env.states.iter().any(|s| s.name == resolved) {
                Ok(MemoExpr::State { name: resolved })
            } else if env.memos.iter().any(|m| m.name == resolved) {
                Ok(MemoExpr::Memo { name: resolved })
            } else {
                Err(err(
                    expr,
                    "useMemo identifier must reference a declared state, memo, or hook parameter",
                ))
            }
        }
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            Ok(MemoExpr::Prop {
                name: member.property.name.to_string(),
            })
        }
        Expression::TemplateLiteral(template) => {
            let mut acc: Option<MemoExpr> = None;
            for (index, quasi) in template.quasis.iter().enumerate() {
                let raw = quasi
                    .value
                    .cooked
                    .as_ref()
                    .map_or(quasi.value.raw.as_str(), |s| s.as_str());
                if !raw.is_empty() {
                    let lit = MemoExpr::Literal {
                        value: StateValue::String(raw.to_owned()),
                    };
                    acc = Some(match acc {
                        None => lit,
                        Some(prev) => MemoExpr::Binary {
                            operator: Binary::Add,
                            left: Box::new(prev),
                            right: Box::new(lit),
                        },
                    });
                }
                if let Some(sub) = template.expressions.get(index) {
                    let sub_expr = parse_memo_expr(sub, env, depth + 1)?;
                    acc = Some(match acc {
                        None => MemoExpr::Binary {
                            operator: Binary::Add,
                            left: Box::new(MemoExpr::Literal {
                                value: StateValue::String(String::new()),
                            }),
                            right: Box::new(sub_expr),
                        },
                        Some(prev) => MemoExpr::Binary {
                            operator: Binary::Add,
                            left: Box::new(prev),
                            right: Box::new(sub_expr),
                        },
                    });
                }
            }
            Ok(acc.unwrap_or(MemoExpr::Literal {
                value: StateValue::String(String::new()),
            }))
        }
        Expression::UnaryExpression(unary) => Ok(MemoExpr::Unary {
            operator: match unary.operator {
                U::LogicalNot => Unary::Not,
                U::UnaryNegation => Unary::Negate,
                _ => return Err(err(expr, "unsupported unary operator in useMemo")),
            },
            argument: Box::new(parse_memo_expr(&unary.argument, env, depth + 1)?),
        }),
        Expression::BinaryExpression(bin) => Ok(MemoExpr::Binary {
            operator: match bin.operator {
                B::Addition => Binary::Add,
                B::Subtraction => Binary::Subtract,
                B::Multiplication => Binary::Multiply,
                B::Division => Binary::Divide,
                B::Remainder => Binary::Remainder,
                B::StrictEquality => Binary::Equal,
                B::StrictInequality => Binary::NotEqual,
                B::LessThan => Binary::Less,
                B::LessEqualThan => Binary::LessEqual,
                B::GreaterThan => Binary::Greater,
                B::GreaterEqualThan => Binary::GreaterEqual,
                _ => return Err(err(expr, "unsupported binary operator in useMemo")),
            },
            left: Box::new(parse_memo_expr(&bin.left, env, depth + 1)?),
            right: Box::new(parse_memo_expr(&bin.right, env, depth + 1)?),
        }),
        Expression::LogicalExpression(log) => Ok(MemoExpr::Binary {
            operator: match log.operator {
                L::And => Binary::And,
                L::Or => Binary::Or,
                _ => return Err(err(expr, "unsupported logical operator in useMemo")),
            },
            left: Box::new(parse_memo_expr(&log.left, env, depth + 1)?),
            right: Box::new(parse_memo_expr(&log.right, env, depth + 1)?),
        }),
        Expression::ConditionalExpression(cond) => Ok(MemoExpr::Conditional {
            test: Box::new(parse_memo_expr(&cond.test, env, depth + 1)?),
            consequent: Box::new(parse_memo_expr(&cond.consequent, env, depth + 1)?),
            alternate: Box::new(parse_memo_expr(&cond.alternate, env, depth + 1)?),
        }),
        _ => Err(err(
            expr,
            "useMemo supports only deterministic scalar/string/boolean expressions",
        )),
    }
}

/// Resolves `{memoName}` text/attribute reads and `onClick={callbackName}` references in the tree.
pub(in super::super) fn resolve_in_tree(
    node: &mut Node,
    memo_initials: &BTreeMap<String, StateValue>,
    callbacks: &[CallbackRuntimeSpec],
    aliases: &BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    match &mut node.kind {
        NodeKind::Text(Value::Repeat(repeat)) => {
            resolve_in_tree(&mut repeat.template, memo_initials, callbacks, aliases)
        }
        NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => nodes
            .iter_mut()
            .try_for_each(|c| resolve_in_tree(c, memo_initials, callbacks, aliases)),
        NodeKind::Text(val) => {
            if let Value::Id(name) = val {
                let resolved = aliases.get(name).map_or(name.as_str(), String::as_str);
                if let Some(initial) = memo_initials.get(resolved) {
                    *val = render_memo_value(initial)
                        .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                }
            }
            Ok(())
        }
        NodeKind::Element {
            attributes,
            children,
            ..
        } => {
            let mut bindings = MemoElementBindings::default();
            for attr in attributes.iter_mut() {
                if let Value::Id(name) = &attr.value {
                    let resolved = aliases.get(name).map_or(name.as_str(), String::as_str);
                    if let Some(cb) = callbacks.iter().find(|c| c.name == resolved) {
                        if let Some(kind) =
                            crate::application::carriers::interactive_event_kind(&attr.name)
                            && let CallbackRuntimeKind::HostCallback(handler) = &cb.kind
                        {
                            let binding =
                                crate::domain::interaction_events::InteractiveEventBinding {
                                    kind,
                                    target: handler.prop.clone(),
                                    capture_pointer: false,
                                    prevent_default: false,
                                    stop_propagation: false,
                                };
                            attr.name =
                                crate::application::carriers::interactive_event_attribute(kind);
                            attr.value = Value::String(serde_json::to_string(&binding).unwrap());
                            continue;
                        }
                        attr.value = match &cb.kind {
                            CallbackRuntimeKind::StateEvent(ev) => Value::Event(ev.clone()),
                            CallbackRuntimeKind::InputEvent(inp) => Value::Input(inp.clone()),
                            CallbackRuntimeKind::HostCallback(h) => Value::Callback(h.clone()),
                            CallbackRuntimeKind::Interactive(inter) => {
                                attr.name =
                                    crate::application::carriers::interactive_event_attribute(
                                        inter.kind,
                                    );
                                Value::String(serde_json::to_string(inter).unwrap())
                            }
                        };
                        continue;
                    }
                    if let Some(initial) = memo_initials.get(resolved) {
                        bindings
                            .attr_memos
                            .insert(attr.name.clone(), resolved.to_owned());
                        attr.value = render_memo_value(initial)
                            .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                        continue;
                    }
                }
                if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attr.value {
                    for child in nodes {
                        resolve_in_tree(child, memo_initials, callbacks, aliases)?;
                    }
                }
            }
            for child in children.iter_mut() {
                if let NodeKind::Text(Value::Id(name)) = &child.kind {
                    let resolved = aliases.get(name).map_or(name.as_str(), String::as_str);
                    if memo_initials.contains_key(resolved) {
                        bindings.text_memo = Some(resolved.to_owned());
                    }
                }
                resolve_in_tree(child, memo_initials, callbacks, aliases)?;
            }
            if bindings.text_memo.is_some() || !bindings.attr_memos.is_empty() {
                attributes.push(Attribute {
                    name: MEMO_BIND_ATTRIBUTE.into(),
                    value: Value::String(serde_json::to_string(&bindings).unwrap()),
                });
            }
            Ok(())
        }
    }
}

pub(in super::super) fn extract_const_call<'a>(
    statement: &'a Statement<'a>,
    hook_name: &str,
) -> Result<(String, &'a CallExpression<'a>), Diagnostic> {
    let Statement::VariableDeclaration(decl) = statement else {
        return Err(err(
            statement,
            &format!("{hook_name} requires const declaration"),
        ));
    };
    if decl.kind != VariableDeclarationKind::Const || decl.declare || decl.declarations.len() != 1 {
        return Err(err(
            statement,
            &format!("plain const binding = {hook_name}(...) required"),
        ));
    }
    let binding = &decl.declarations[0];
    let BindingPattern::BindingIdentifier(ident) = &binding.id else {
        return Err(err(
            statement,
            &format!("{hook_name} requires an identifier binding"),
        ));
    };
    let Some(Expression::CallExpression(call)) = &binding.init else {
        return Err(err(statement, &format!("{hook_name} call required")));
    };
    if binding.definite
        || call.optional
        || call.type_arguments.is_some()
        || !matches!(&call.callee, Expression::Identifier(id) if id.name == hook_name)
    {
        return Err(err(
            statement,
            &format!("plain {hook_name}(...) invocation required"),
        ));
    }
    Ok((ident.name.to_string(), call.as_ref()))
}

pub(in super::super) fn unwrap_parens<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    while let Expression::ParenthesizedExpression(inner) = expr {
        expr = &inner.expression;
    }
    expr
}
