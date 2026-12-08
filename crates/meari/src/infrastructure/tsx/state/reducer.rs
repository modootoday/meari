//! `useReducer` lowered to validated state transitions, supporting scalar payload actions
//! (`dispatch({ type: "select", id: "node-1" })`, `dispatch({ type: "add", by: 5 })`, and
//! keyed `.map()` item payload clicks).
use super::super::{err, location};
use super::expression::ActionPayload;
use crate::application::carriers::{
    ITEM_CLICK_ATTRIBUTE, ItemClickSpec, ItemClickUpdate, STATE_EVENT_PREFIX,
};
use crate::domain::{
    Diagnostic, Node, NodeKind, Value,
    component_state::StateValue,
    hook_expression::{Entry, Kind},
    node_slots::NodeSlot,
    state_expression::StateExpression,
    state_program::{StateBinding, StateEvent, StateUpdate},
};
use oxc_ast::ast::*;
use oxc_syntax::operator::BinaryOperator;
use std::collections::BTreeMap;

/// A module-level reducer function, keyed by its name.
pub(in super::super) struct Reducer<'a> {
    function: &'a Function<'a>,
    state: String,
    action: String,
}

pub(in super::super) fn function<'a>(
    function: &'a Function<'a>,
    reducers: &mut BTreeMap<String, Reducer<'a>>,
) -> Result<(), Diagnostic> {
    let plain = |item: &FormalParameter<'_>| match &item.pattern {
        BindingPattern::BindingIdentifier(name)
            if item.initializer.is_none() && !item.optional && item.decorators.is_empty() =>
        {
            Some(name.name.to_string())
        }
        _ => None,
    };
    let [state, action] = function.params.items.as_slice() else {
        return Err(err(function, "reducer requires (state, action) parameters"));
    };
    let (Some(state), Some(action), Some(name)) = (plain(state), plain(action), &function.id)
    else {
        return Err(err(
            function,
            "reducer requires plain state/action identifiers",
        ));
    };
    if function.r#async
        || function.generator
        || function.declare
        || function.type_parameters.is_some()
        || function.params.rest.is_some()
        || function.body.is_none()
        || reducers.contains_key(name.name.as_str())
    {
        return Err(err(
            function,
            "plain unique synchronous reducer function required",
        ));
    }
    reducers.insert(
        name.name.to_string(),
        Reducer {
            function,
            state,
            action,
        },
    );
    Ok(())
}

pub(in super::super) fn is_declaration(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(declaration)
            if declaration.declarations.iter().any(|binding| matches!(
                &binding.init,
                Some(Expression::CallExpression(call))
                    if matches!(&call.callee, Expression::Identifier(name) if name.name == "useReducer")
            ))
    )
}

/// `const [value, dispatch] = useReducer(reducer, literal)`; records `dispatch -> reducer`.
pub(in super::super) fn declaration(
    statement: &Statement<'_>,
    reducers: &BTreeMap<String, Reducer<'_>>,
    dispatchers: &mut BTreeMap<String, String>,
) -> Result<StateBinding, Diagnostic> {
    let Statement::VariableDeclaration(declaration) = statement else {
        return Err(err(statement, "useReducer declaration required"));
    };
    let fail = || {
        err(
            statement,
            "plain const [value, dispatch] = useReducer(reducer, literal) required",
        )
    };
    if declaration.kind != VariableDeclarationKind::Const
        || declaration.declare
        || declaration.declarations.len() != 1
    {
        return Err(fail());
    }
    let binding = &declaration.declarations[0];
    let BindingPattern::ArrayPattern(pattern) = &binding.id else {
        return Err(fail());
    };
    let (
        [
            Some(BindingPattern::BindingIdentifier(name)),
            Some(BindingPattern::BindingIdentifier(dispatch)),
        ],
        Some(Expression::CallExpression(call)),
    ) = (pattern.elements.as_slice(), &binding.init)
    else {
        return Err(fail());
    };
    let [reducer, initial] = call.arguments.as_slice() else {
        return Err(fail());
    };
    let Some(Expression::Identifier(reducer)) = reducer.as_expression() else {
        return Err(err(statement, "useReducer requires a named module reducer"));
    };
    if pattern.rest.is_some()
        || binding.type_annotation.is_some()
        || call.optional
        || call.type_arguments.is_some()
        || !reducers.contains_key(reducer.name.as_str())
        || dispatchers.contains_key(dispatch.name.as_str())
    {
        return Err(err(
            statement,
            "useReducer requires a declared module reducer and unique dispatch",
        ));
    }
    let initial = super::literal(initial.as_expression().ok_or_else(fail)?)?;
    dispatchers.insert(dispatch.name.to_string(), reducer.name.to_string());
    Ok(StateBinding {
        name: name.name.to_string(),
        setter: dispatch.name.to_string(),
        initial,
        span: location(statement),
    })
}

/// Extracts `(action_type, scalar_payload_fields)` from a static dispatch update.
fn extract_action(
    update: &StateUpdate,
    function: &Function<'_>,
) -> Result<(String, BTreeMap<String, StateValue>), Diagnostic> {
    match update {
        StateUpdate::Set(StateValue::String(text)) => Ok((text.clone(), BTreeMap::new())),
        StateUpdate::DispatchPayload(payload) => {
            Ok((payload.action_type.clone(), payload.fields.clone()))
        }
        StateUpdate::Set(StateValue::Structured(expression)) => {
            let Kind::Record(entries) = &expression.kind else {
                return Err(Diagnostic::unsupported(
                    expression.span,
                    "dispatch action object must be a plain record literal",
                ));
            };
            let mut action_type = None;
            let mut fields = BTreeMap::new();
            for entry in entries {
                let Entry::Field { key, value } = entry else {
                    return Err(Diagnostic::unsupported(
                        expression.span,
                        "spread in dispatch action payload is unsupported",
                    ));
                };
                if key == "type" {
                    let Kind::Text(text) = &value.kind else {
                        return Err(Diagnostic::unsupported(
                            value.span,
                            "dispatch action `type` must be a string literal",
                        ));
                    };
                    action_type = Some(text.clone());
                    continue;
                }
                let scalar = match &value.kind {
                    Kind::Text(text) => StateValue::String(text.clone()),
                    Kind::Boolean(flag) => StateValue::Bool(*flag),
                    Kind::Number(bits) => StateValue::Number(
                        serde_json::Number::from_f64(f64::from_bits(*bits)).ok_or_else(|| {
                            Diagnostic::unsupported(value.span, "finite numeric payload required")
                        })?,
                    ),
                    _ => {
                        return Err(Diagnostic::unsupported(
                            value.span,
                            "reducer payload field must be a string, number, or boolean literal",
                        ));
                    }
                };
                fields.insert(key.clone(), scalar);
            }
            let action_type = action_type.ok_or_else(|| {
                Diagnostic::unsupported(
                    expression.span,
                    "dispatch action object requires a string literal `type` field",
                )
            })?;
            Ok((action_type, fields))
        }
        _ => Err(err(
            function,
            "dispatch requires a string or { type, ... } scalar payload action",
        )),
    }
}

fn unwrap<'b>(mut expression: &'b Expression<'b>) -> &'b Expression<'b> {
    while let Expression::ParenthesizedExpression(inner) = expression {
        expression = &inner.expression;
    }
    expression
}

/// `Some(true/false)` when `test` compares the action (or `action.type`) to a literal.
fn matches(test: &Expression<'_>, reducer: &Reducer<'_>, action: &str) -> Option<bool> {
    let Expression::BinaryExpression(binary) = unwrap(test) else {
        return None;
    };
    let negate = match binary.operator {
        BinaryOperator::StrictEquality => false,
        BinaryOperator::StrictInequality => true,
        _ => return None,
    };
    let subject = |expression: &Expression<'_>| match unwrap(expression) {
        Expression::Identifier(name) => name.name == reducer.action.as_str(),
        Expression::StaticMemberExpression(member) => {
            !member.optional
                && member.property.name == "type"
                && matches!(&member.object, Expression::Identifier(name) if name.name == reducer.action.as_str())
        }
        _ => false,
    };
    let text = |expression: &Expression<'_>| match unwrap(expression) {
        Expression::StringLiteral(text) => Some(text.value.to_string()),
        _ => None,
    };
    let literal = if subject(&binary.left) {
        text(&binary.right)
    } else if subject(&binary.right) {
        text(&binary.left)
    } else {
        None
    }?;
    Some((literal == action) != negate)
}

/// Selects the returned expression for a literal action; `None` means "not handled here".
fn select<'b>(
    statements: &'b [Statement<'b>],
    reducer: &Reducer<'_>,
    action: &str,
) -> Result<Option<&'b Expression<'b>>, Diagnostic> {
    for statement in statements {
        match statement {
            Statement::ReturnStatement(ret) => {
                let mut expression = unwrap(
                    ret.argument
                        .as_ref()
                        .ok_or_else(|| err(ret.as_ref(), "reducer return value required"))?,
                );
                while let Expression::ConditionalExpression(conditional) = expression {
                    match matches(&conditional.test, reducer, action) {
                        Some(true) => expression = unwrap(&conditional.consequent),
                        Some(false) => expression = unwrap(&conditional.alternate),
                        None => break,
                    }
                }
                return Ok(Some(expression));
            }
            Statement::IfStatement(branch) => {
                let chosen = match matches(&branch.test, reducer, action) {
                    Some(true) => Some(&branch.consequent),
                    Some(false) => branch.alternate.as_ref(),
                    None => {
                        return Err(err(
                            branch.as_ref(),
                            "reducer if requires a literal action test",
                        ));
                    }
                };
                if let Some(chosen) = chosen
                    && let Some(found) = select(std::slice::from_ref(chosen), reducer, action)?
                {
                    return Ok(Some(found));
                }
            }
            Statement::BlockStatement(block) => {
                if let Some(found) = select(&block.body, reducer, action)? {
                    return Ok(Some(found));
                }
            }
            Statement::SwitchStatement(switch) => {
                let subject = match unwrap(&switch.discriminant) {
                    Expression::Identifier(name) => name.name == reducer.action.as_str(),
                    Expression::StaticMemberExpression(member) => {
                        member.property.name == "type"
                            && matches!(&member.object, Expression::Identifier(name) if name.name == reducer.action.as_str())
                    }
                    _ => false,
                };
                if !subject {
                    return Err(err(
                        switch.as_ref(),
                        "reducer switch requires the action or action.type",
                    ));
                }
                let start = switch
                    .cases
                    .iter()
                    .position(|case| {
                        matches!(&case.test, Some(Expression::StringLiteral(text)) if text.value == action)
                    })
                    .or_else(|| switch.cases.iter().position(|case| case.test.is_none()));
                if let Some(test) = switch.cases.iter().find_map(|case| {
                    case.test
                        .as_ref()
                        .filter(|test| !matches!(test, Expression::StringLiteral(_)))
                }) {
                    return Err(err(test, "reducer case requires a string literal"));
                }
                if let Some(start) = start {
                    for case in &switch.cases[start..] {
                        let mut broke = false;
                        for statement in &case.consequent {
                            if matches!(statement, Statement::BreakStatement(_)) {
                                broke = true;
                                break;
                            }
                            if let Some(found) =
                                select(std::slice::from_ref(statement), reducer, action)?
                            {
                                return Ok(Some(found));
                            }
                        }
                        if broke {
                            break;
                        }
                    }
                }
            }
            Statement::ThrowStatement(throw) => {
                return Err(err(
                    throw.as_ref(),
                    "dispatched action reaches a reducer throw",
                ));
            }
            Statement::BreakStatement(_) => return Ok(None),
            Statement::EmptyStatement(_) => {}
            _ => {
                return Err(err(
                    statement,
                    "reducer body supports only return/if/switch on the action",
                ));
            }
        }
    }
    Ok(None)
}

fn lower(update: &mut StateUpdate, reducer: &Reducer<'_>) -> Result<(), Diagnostic> {
    let function = reducer.function;
    let (action, fields) = extract_action(update, function)?;
    let body = function
        .body
        .as_ref()
        .ok_or_else(|| err(function, "reducer body required"))?;
    let selected = select(&body.statements, reducer, &action)?
        .ok_or_else(|| err(function, "dispatched action has no reducer return"))?;
    let empty_placeholders = BTreeMap::new();
    let payload = ActionPayload {
        action_param: &reducer.action,
        action_type: &action,
        static_fields: &fields,
        dynamic_placeholders: &empty_placeholders,
    };
    *update = if fields.is_empty() {
        match super::expression::parse_with_payload(selected, Some(&reducer.state), &payload) {
            Ok(expr) => StateUpdate::Reduce(expr),
            Err(expr_err) => {
                // Fall back to structured updater only when action payload is unused.
                super::captured(selected, Some(reducer.state.as_str())).map_err(|_| expr_err)?
            }
        }
    } else {
        let expr = super::expression::parse_with_payload(selected, Some(&reducer.state), &payload)?;
        match expr {
            StateExpression::Literal { value } => StateUpdate::Set(value),
            other => StateUpdate::Reduce(other),
        }
    };
    Ok(())
}

fn lower_item_click(spec: &mut ItemClickSpec, reducer: &Reducer<'_>) -> Result<(), Diagnostic> {
    let ItemClickUpdate::DispatchPayload {
        action_type,
        static_fields,
        item_fields,
    } = &spec.update
    else {
        return Ok(());
    };
    let function = reducer.function;
    let body = function
        .body
        .as_ref()
        .ok_or_else(|| err(function, "reducer body required"))?;
    let selected = select(&body.statements, reducer, action_type)?
        .ok_or_else(|| err(function, "dispatched item action has no reducer return"))?;
    let mut dynamic_placeholders = BTreeMap::new();
    let mut placeholders = BTreeMap::new();
    for (index, (field, path)) in item_fields.iter().enumerate() {
        let synthetic = format!("__meari_item_field_{index}");
        dynamic_placeholders.insert(field.clone(), synthetic.clone());
        placeholders.insert(synthetic, path.clone());
    }
    let payload = ActionPayload {
        action_param: &reducer.action,
        action_type,
        static_fields,
        dynamic_placeholders: &dynamic_placeholders,
    };
    let expression =
        super::expression::parse_with_payload(selected, Some(&reducer.state), &payload)?;
    spec.update = match &expression {
        StateExpression::State { name } if placeholders.contains_key(name) => {
            ItemClickUpdate::SetField {
                path: placeholders[name].clone(),
            }
        }
        _ => ItemClickUpdate::StateTemplate {
            uses_previous: expression_uses_previous(&expression),
            expression,
            placeholders,
        },
    };
    Ok(())
}

fn expression_uses_previous(expr: &StateExpression) -> bool {
    match expr {
        StateExpression::Previous => true,
        StateExpression::Unary { argument, .. } => expression_uses_previous(argument),
        StateExpression::Binary { left, right, .. } => {
            expression_uses_previous(left) || expression_uses_previous(right)
        }
        StateExpression::Conditional {
            test,
            consequent,
            alternate,
        } => {
            expression_uses_previous(test)
                || expression_uses_previous(consequent)
                || expression_uses_previous(alternate)
        }
        StateExpression::Literal { .. } | StateExpression::State { .. } => false,
    }
}

/// Rewrites every dispatch event (including item clicks and state-event carriers)
/// to the reducer branch it selects.
pub(in super::super) fn resolve(
    node: &mut Node,
    reducers: &BTreeMap<String, Reducer<'_>>,
    dispatchers: &BTreeMap<String, String>,
) -> Result<(), Diagnostic> {
    fn walk(
        node: &mut Node,
        reducers: &BTreeMap<String, Reducer<'_>>,
        dispatchers: &BTreeMap<String, String>,
    ) -> Result<(), Diagnostic> {
        let find_reducer =
            |setter: &str| dispatchers.get(setter).and_then(|name| reducers.get(name));
        match &mut node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => {
                walk(&mut repeat.template, reducers, dispatchers)
            }
            NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => nodes
                .iter_mut()
                .try_for_each(|c| walk(c, reducers, dispatchers)),
            NodeKind::Text(Value::Event(event)) => {
                if let Some(reducer) = find_reducer(&event.setter) {
                    lower(&mut event.update, reducer)?;
                }
                Ok(())
            }
            NodeKind::Text(_) => Ok(()),
            NodeKind::Element {
                attributes,
                children,
                ..
            } => {
                for attribute in attributes {
                    if let Value::Event(event) = &mut attribute.value
                        && let Some(reducer) = find_reducer(&event.setter)
                    {
                        lower(&mut event.update, reducer)?;
                    } else if attribute.name == ITEM_CLICK_ATTRIBUTE
                        && let Value::String(raw) = &mut attribute.value
                    {
                        let mut spec = ItemClickSpec::decode(raw)
                            .map_err(|msg| Diagnostic::unsupported(node.span, msg))?;
                        if let Some(reducer) = find_reducer(&spec.setter) {
                            lower_item_click(&mut spec, reducer)?;
                            *raw = spec.encode();
                        }
                    } else if attribute.name.starts_with(STATE_EVENT_PREFIX)
                        && let Value::String(raw) = &mut attribute.value
                    {
                        let mut event: StateEvent = serde_json::from_str(raw)
                            .map_err(|e| Diagnostic::unsupported(node.span, e.to_string()))?;
                        if let Some(reducer) = find_reducer(&event.setter) {
                            lower(&mut event.update, reducer)?;
                            *raw = serde_json::to_string(&event).unwrap();
                        }
                    } else if let Value::NodeSlot(NodeSlot::Content(nodes)) = &mut attribute.value {
                        nodes
                            .iter_mut()
                            .try_for_each(|c| walk(c, reducers, dispatchers))?;
                    }
                }
                children
                    .iter_mut()
                    .try_for_each(|c| walk(c, reducers, dispatchers))
            }
        }
    }
    walk(node, reducers, dispatchers)
}
