//! Declarative `forwardRef((props, ref) => ...)` and `useImperativeHandle(ref, () => ({ ... }), [deps])` lowering.
use super::super::{err, location};
use super::memo::{DepEnv, parse_deps_array, unwrap_parens};
use crate::application::state_program::hooks_runtime::{
    FORWARD_REF_ATTRIBUTE, ForwardRefAttachment,
};
use crate::domain::{Attribute, Diagnostic, Node, NodeKind, Value, effects::ForwardRefHandle};
use oxc_ast::ast::*;
use std::collections::BTreeSet;

pub(in super::super) struct ForwardRefDef<'a> {
    pub(in super::super) name: String,
    pub(in super::super) prop_param: String,
    pub(in super::super) ref_param: String,
    pub(in super::super) params_first_has_props_type: bool,
    pub(in super::super) body: &'a FunctionBody<'a>,
    pub(in super::super) span: crate::domain::Span,
}

pub(in super::super) fn parse_forward_ref_call<'a>(
    name: String,
    init: &'a Expression<'a>,
    span: crate::domain::Span,
) -> Result<Option<ForwardRefDef<'a>>, Diagnostic> {
    let Expression::CallExpression(call) = unwrap_parens(init) else {
        return Ok(None);
    };
    if !matches!(&call.callee, Expression::Identifier(id) if id.name == "forwardRef") {
        return Ok(None);
    }
    if call.optional || call.arguments.len() != 1 {
        return Err(err(
            call.as_ref(),
            "forwardRef requires exactly one render function (props, ref) => ...",
        ));
    }
    let render_expr = call.arguments[0]
        .as_expression()
        .map(unwrap_parens)
        .ok_or_else(|| err(call.as_ref(), "forwardRef render function required"))?;
    let (params, body, is_async, is_gen, type_params) = match render_expr {
        Expression::ArrowFunctionExpression(arrow) => {
            let ArrowFunctionBody::FunctionBody(body) = &arrow.body else {
                return Err(err(
                    arrow.as_ref(),
                    "forwardRef render function requires a block body",
                ));
            };
            (
                &arrow.params,
                body.as_ref(),
                arrow.r#async,
                false,
                arrow.type_parameters.is_some(),
            )
        }
        Expression::FunctionExpression(func) => {
            let Some(body) = &func.body else {
                return Err(err(func.as_ref(), "forwardRef function body required"));
            };
            (
                &func.params,
                body.as_ref(),
                func.r#async,
                func.generator,
                func.type_parameters.is_some(),
            )
        }
        _ => {
            return Err(err(
                render_expr,
                "forwardRef requires an arrow or function (props, ref) => ...",
            ));
        }
    };
    if is_async || is_gen || type_params || params.rest.is_some() || params.items.len() != 2 {
        return Err(err(
            render_expr,
            "forwardRef requires synchronous (props, ref) parameters",
        ));
    }
    let prop_param = extract_param_ident(&params.items[0], "props")?;
    let ref_param = extract_param_ident(&params.items[1], "ref")?;
    let params_first_has_props_type = params.items[0].type_annotation.as_ref().is_some_and(|a| {
        matches!(
            &a.type_annotation,
            TSType::TSTypeReference(r)
                if r.type_arguments.is_none()
                    && matches!(&r.type_name, TSTypeName::IdentifierReference(i) if i.name == "Props")
        )
    });
    Ok(Some(ForwardRefDef {
        name,
        prop_param,
        ref_param,
        params_first_has_props_type,
        body,
        span,
    }))
}

fn extract_param_ident(param: &FormalParameter<'_>, role: &str) -> Result<String, Diagnostic> {
    if !param.decorators.is_empty() || param.optional || param.initializer.is_some() {
        return Err(err(
            param,
            &format!("plain forwardRef {role} parameter required"),
        ));
    }
    let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
        return Err(err(
            param,
            &format!("forwardRef {role} must be an identifier"),
        ));
    };
    Ok(ident.name.to_string())
}

pub(in super::super) fn is_use_imperative_handle(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::ExpressionStatement(expr)
            if matches!(&expr.expression, Expression::CallExpression(call)
                if matches!(&call.callee, Expression::Identifier(id) if id.name == "useImperativeHandle"))
    )
}

pub(in super::super) fn parse_use_imperative_handle(
    statement: &Statement<'_>,
    expected_ref_param: &str,
    stored_ref_name: &str,
    component_name: &str,
    env: &DepEnv<'_>,
) -> Result<ForwardRefHandle, Diagnostic> {
    let Statement::ExpressionStatement(expr) = statement else {
        return Err(err(statement, "useImperativeHandle statement required"));
    };
    let Expression::CallExpression(call) = &expr.expression else {
        return Err(err(statement, "useImperativeHandle call required"));
    };
    if call.optional || call.type_arguments.is_some() || !(2..=3).contains(&call.arguments.len()) {
        return Err(err(
            call.as_ref(),
            "useImperativeHandle requires (ref, () => ({ ... }), [deps]?)",
        ));
    }
    let Some(Expression::Identifier(ref_ident)) = call.arguments[0].as_expression() else {
        return Err(err(
            call.as_ref(),
            "useImperativeHandle first argument must be the forwarded ref identifier",
        ));
    };
    if ref_ident.name != expected_ref_param {
        return Err(err(
            ref_ident.as_ref(),
            "useImperativeHandle must target the component's forwarded ref parameter",
        ));
    }
    if let Some(deps_arg) = call.arguments.get(2) {
        let deps_expr = deps_arg
            .as_expression()
            .ok_or_else(|| err(call.as_ref(), "useImperativeHandle deps array required"))?;
        parse_deps_array(deps_expr, env)?;
    }
    let Some(Expression::ArrowFunctionExpression(arrow)) =
        call.arguments[1].as_expression().map(unwrap_parens)
    else {
        return Err(err(
            call.as_ref(),
            "useImperativeHandle handle factory must be () => ({ ... })",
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
            "useImperativeHandle factory must be a synchronous zero-argument arrow",
        ));
    }
    let factory_expr = if let Some(expr) = arrow.body.as_expression() {
        unwrap_parens(expr)
    } else if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
        if !body.directives.is_empty() || body.statements.len() != 1 {
            return Err(err(
                arrow.as_ref(),
                "useImperativeHandle factory block supports only one return ({ ... })",
            ));
        }
        let Statement::ReturnStatement(ret) = &body.statements[0] else {
            return Err(err(
                &body.statements[0],
                "useImperativeHandle factory requires a return statement",
            ));
        };
        unwrap_parens(
            ret.argument
                .as_ref()
                .ok_or_else(|| err(ret.as_ref(), "useImperativeHandle object required"))?,
        )
    } else {
        return Err(err(arrow.as_ref(), "useImperativeHandle body required"));
    };
    let Expression::ObjectExpression(obj) = factory_expr else {
        return Err(err(
            factory_expr,
            "useImperativeHandle factory must return a plain object literal { method: ... }",
        ));
    };
    let mut methods = Vec::with_capacity(obj.properties.len());
    let mut seen = BTreeSet::new();
    for prop in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(prop) = prop else {
            return Err(err(
                prop,
                "spread properties inside useImperativeHandle are unsupported",
            ));
        };
        if prop.kind != PropertyKind::Init || prop.computed {
            return Err(err(
                prop.as_ref(),
                "useImperativeHandle requires static named imperative methods",
            ));
        }
        let PropertyKey::StaticIdentifier(key) = &prop.key else {
            return Err(err(
                prop.as_ref(),
                "useImperativeHandle method keys must be identifiers",
            ));
        };
        validate_imperative_method(&prop.value, env)?;
        let method_name = key.name.to_string();
        if !seen.insert(method_name.clone()) {
            return Err(err(
                prop.as_ref(),
                "duplicate imperative handle method name",
            ));
        }
        methods.push(method_name);
    }
    let handle = ForwardRefHandle {
        component: component_name.to_owned(),
        ref_name: stored_ref_name.to_owned(),
        methods,
        span: location(statement),
    };
    handle.validate().map_err(|msg| err(statement, &msg))?;
    Ok(handle)
}

fn validate_imperative_method(expr: &Expression<'_>, env: &DepEnv<'_>) -> Result<(), Diagnostic> {
    match unwrap_parens(expr) {
        Expression::Identifier(_) => Ok(()),
        Expression::ArrowFunctionExpression(arrow) => {
            if arrow.r#async
                || arrow.type_parameters.is_some()
                || arrow.return_type.is_some()
                || arrow.params.rest.is_some()
            {
                return Err(err(
                    arrow.as_ref(),
                    "useImperativeHandle method must be synchronous",
                ));
            }
            if let Some(body_expr) = arrow.body.as_expression() {
                validate_imperative_stmt_expr(body_expr, env)
            } else if let ArrowFunctionBody::FunctionBody(body) = &arrow.body {
                for stmt in &body.statements {
                    let Statement::ExpressionStatement(es) = stmt else {
                        return Err(err(
                            stmt,
                            "useImperativeHandle method supports only setter or ref calls",
                        ));
                    };
                    validate_imperative_stmt_expr(&es.expression, env)?;
                }
                Ok(())
            } else {
                Ok(())
            }
        }
        _ => Err(err(
            expr,
            "useImperativeHandle entries must be synchronous arrows or method identifiers",
        )),
    }
}

fn validate_imperative_stmt_expr(
    expr: &Expression<'_>,
    env: &DepEnv<'_>,
) -> Result<(), Diagnostic> {
    let Expression::CallExpression(call) = unwrap_parens(expr) else {
        return Err(err(
            expr,
            "useImperativeHandle method body supports only setter or ref calls",
        ));
    };
    if let Expression::Identifier(id) = &call.callee
        && env.states.iter().any(|s| s.setter == id.name.as_str())
    {
        return super::super::state::setter_call(call).map(|_| ());
    }
    // `innerRef.current?.focus()` or `innerRef.current.focus()`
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
        && env.refs.iter().any(|r| r.name == ref_id.name.as_str())
    {
        return Ok(());
    }
    Err(err(
        expr,
        "unsupported arbitrary call inside useImperativeHandle",
    ))
}

pub(in super::super) fn attach_carrier(node: &mut Node, attachment: &ForwardRefAttachment) {
    if let NodeKind::Element { attributes, .. } = &mut node.kind {
        attributes.retain(|attr| attr.name != FORWARD_REF_ATTRIBUTE);
        attributes.push(Attribute {
            name: FORWARD_REF_ATTRIBUTE.into(),
            value: Value::String(serde_json::to_string(attachment).unwrap()),
        });
    }
}

pub(in super::super) fn expand_local_forward_ref<'a>(
    tag: &str,
    jsx_elem: &JSXElement<'_>,
    contexts: &mut super::context::ContextRegistry<'a>,
) -> Result<Option<Node>, Diagnostic> {
    let Some(def) = contexts.forward_refs.get(tag) else {
        return Ok(None);
    };
    if contexts.expansion_depth >= 16 {
        return Err(err(
            jsx_elem,
            "forwardRef component recursion budget exceeded",
        ));
    }
    if !jsx_elem.children.is_empty() {
        return Err(err(
            jsx_elem,
            "local forwardRef component does not support children",
        ));
    }
    let body = def.body;
    let prop_param = def.prop_param.clone();
    let ref_param = def.ref_param.clone();
    let def_name = def.name.clone();

    let mut attached_ref_name: Option<String> = None;
    let mut prop_values = std::collections::BTreeMap::new();
    for attr in &jsx_elem.opening_element.attributes {
        let JSXAttributeItem::Attribute(a) = attr else {
            return Err(err(
                attr,
                "spread props on forwardRef component unsupported",
            ));
        };
        let JSXAttributeName::Identifier(name) = &a.name else {
            return Err(err(a.as_ref(), "namespaced attribute unsupported"));
        };
        if name.name == "ref" {
            let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value else {
                return Err(err(a.as_ref(), "forwardRef ref prop requires {handle}"));
            };
            let Some(Expression::Identifier(ident)) = container.expression.as_expression() else {
                return Err(err(
                    a.as_ref(),
                    "forwardRef ref prop requires a declared useRef identifier",
                ));
            };
            attached_ref_name = Some(ident.name.to_string());
            continue;
        }
        let value = match &a.value {
            None => Value::Bool(true),
            Some(JSXAttributeValue::StringLiteral(s)) => {
                Value::String(super::super::jsx::jsx_text(s.value.as_str()))
            }
            Some(JSXAttributeValue::ExpressionContainer(c)) => {
                super::super::expr::jsx_value(&c.expression)?
            }
            _ => return Err(err(a.as_ref(), "primitive forwardRef prop required")),
        };
        prop_values.insert(name.name.to_string(), value);
    }

    let ref_name = attached_ref_name.ok_or_else(|| {
        err(
            jsx_elem,
            "local forwardRef component requires a ref={handle} attribute",
        )
    })?;
    if !contexts.declared_refs.contains(&ref_name) {
        return Err(err(
            jsx_elem,
            &format!("forwardRef target `{ref_name}` is not a declared useRef binding"),
        ));
    }

    let Some((Statement::ReturnStatement(ret), decls)) = body.statements.as_slice().split_last()
    else {
        return Err(err(
            jsx_elem,
            "local forwardRef component requires a return statement",
        ));
    };

    let empty_states = Vec::new();
    let empty_refs = Vec::new();
    let empty_contexts = Vec::new();
    let empty_memos = Vec::new();
    let empty_callbacks = Vec::new();
    let empty_aliases = std::collections::BTreeMap::new();
    let empty_params = std::collections::BTreeMap::new();
    let env = DepEnv {
        states: &empty_states,
        refs: &empty_refs,
        contexts: &empty_contexts,
        memos: &empty_memos,
        callbacks: &empty_callbacks,
        aliases: &empty_aliases,
        params: &empty_params,
    };

    let mut methods = Vec::new();
    for stmt in decls {
        if is_use_imperative_handle(stmt) {
            if !contexts.use_imperative_handle_imported {
                return Err(err(
                    stmt,
                    "useImperativeHandle requires named import from \"react\"",
                ));
            }
            let handle = parse_use_imperative_handle(stmt, &ref_param, &ref_name, &def_name, &env)?;
            methods = handle.methods;
        } else {
            return Err(err(
                stmt,
                "local forwardRef component supports only useImperativeHandle before return",
            ));
        }
    }

    let mut ret_expr = ret
        .argument
        .as_ref()
        .ok_or_else(|| err(ret.as_ref(), "forwardRef JSX return required"))?;
    while let Expression::ParenthesizedExpression(inner) = ret_expr {
        ret_expr = &inner.expression;
    }
    let Expression::JSXElement(root_jsx) = ret_expr else {
        return Err(err(ret_expr, "forwardRef must return a JSX element"));
    };
    contexts.expansion_depth += 1;
    let result = super::super::jsx::element_with_context(root_jsx, contexts);
    contexts.expansion_depth -= 1;
    let mut node = result?;
    super::context_subst::substitute_local_props(&mut node, &prop_param, &prop_values, jsx_elem)?;
    let attachment = ForwardRefAttachment {
        component: def_name.clone(),
        ref_name: ref_name.clone(),
        methods: methods.clone(),
    };
    attach_carrier(&mut node, &attachment);
    contexts.used_forward_refs.insert(def_name.clone());
    contexts.expanded_forward_refs.push(ForwardRefHandle {
        component: def_name,
        ref_name,
        methods,
        span: location(jsx_elem),
    });
    Ok(Some(node))
}
