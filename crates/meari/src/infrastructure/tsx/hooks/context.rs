//! Static `createContext`, `<Ctx.Provider value={...}>`, and `useContext(Ctx)` propagation.
use super::super::{err, expr, jsx, location, state};
pub(in super::super) use super::context_subst::substitute_context_binding;
use super::context_subst::substitute_local_props;
use crate::domain::{
    Diagnostic, Node, Value,
    component_state::StateValue,
    context::{ContextConsumer, ContextDeclaration},
    hook_expression::{Entry, Expression as HookExpr, Kind as HookKind},
};
use oxc_ast::ast::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub(in super::super) enum ContextValue {
    Scalar(Value),
    Record(BTreeMap<String, Value>),
}

#[derive(Clone)]
pub(in super::super) struct DeclaredContext {
    pub(in super::super) default_value: Option<ContextValue>,
}

pub(in super::super) struct LocalComponent<'a> {
    pub(in super::super) function: &'a Function<'a>,
    pub(in super::super) prop_param: Option<String>,
}

#[derive(Default)]
pub(in super::super) struct ContextRegistry<'a> {
    pub(in super::super) declarations: BTreeMap<String, DeclaredContext>,
    pub(in super::super) locals: BTreeMap<String, LocalComponent<'a>>,
    pub(in super::super) forward_refs: BTreeMap<String, super::forward_ref::ForwardRefDef<'a>>,
    pub(in super::super) expanded_forward_refs: Vec<crate::domain::effects::ForwardRefHandle>,
    pub(in super::super) used_forward_refs: std::collections::BTreeSet<String>,
    pub(in super::super) declared_refs: std::collections::BTreeSet<String>,
    pub(in super::super) callback_names: std::collections::BTreeSet<String>,
    pub(in super::super) custom_obj_names: std::collections::BTreeSet<String>,
    pub(in super::super) stack: Vec<(String, ContextValue)>,
    pub(in super::super) consumers_seen: Vec<ContextConsumer>,
    pub(in super::super) used_use_context: bool,
    pub(in super::super) use_context_imported: bool,
    pub(in super::super) use_imperative_handle_imported: bool,
    pub(in super::super) expansion_depth: usize,
}

impl<'a> ContextRegistry<'a> {
    pub(in super::super) fn active_value(&self, context: &str) -> Option<ContextValue> {
        for (name, value) in self.stack.iter().rev() {
            if name == context {
                return Some(value.clone());
            }
        }
        self.declarations
            .get(context)
            .and_then(|decl| decl.default_value.clone())
    }

    pub(in super::super) fn register_declaration(
        &mut self,
        decl: &VariableDeclaration<'_>,
    ) -> Result<bool, Diagnostic> {
        let is_ctx = decl.declarations.iter().any(|binding| {
            matches!(
                &binding.init,
                Some(Expression::CallExpression(call))
                    if matches!(&call.callee, Expression::Identifier(id) if id.name == "createContext")
            )
        });
        if !is_ctx {
            return Ok(false);
        }
        if decl.kind != VariableDeclarationKind::Const
            || decl.declare
            || decl.declarations.len() != 1
        {
            return Err(err(
                decl,
                "createContext requires a single const module declaration",
            ));
        }
        let binding = &decl.declarations[0];
        let BindingPattern::BindingIdentifier(name) = &binding.id else {
            return Err(err(decl, "createContext requires an identifier binding"));
        };
        let Some(Expression::CallExpression(call)) = &binding.init else {
            unreachable!()
        };
        if binding.definite || call.optional || call.arguments.len() != 1 {
            return Err(err(
                call.as_ref(),
                "createContext requires exactly one static default value argument",
            ));
        }
        let arg = call.arguments[0].as_expression().ok_or_else(|| {
            err(
                call.as_ref(),
                "spread createContext default value unsupported",
            )
        })?;
        let (state_default, ctx_val) = match unwrap(arg) {
            Expression::NullLiteral(_) => (None, None),
            other => {
                let literal = state::literal(other)?;
                let value = state_value_to_context(&literal).map_err(|msg| err(other, &msg))?;
                (Some(literal), Some(value))
            }
        };
        let declaration = ContextDeclaration {
            name: name.name.to_string(),
            default_value: state_default,
            span: location(decl),
        };
        declaration.validate().map_err(|msg| err(decl, &msg))?;
        if self
            .declarations
            .insert(
                name.name.to_string(),
                DeclaredContext {
                    default_value: ctx_val,
                },
            )
            .is_some()
        {
            return Err(err(decl, "duplicate createContext declaration"));
        }
        Ok(true)
    }

    pub(in super::super) fn register_local_component(
        &mut self,
        function: &'a Function<'a>,
    ) -> Result<(), Diagnostic> {
        let Some(id) = &function.id else {
            return Err(err(function, "local helper component requires a name"));
        };
        if function.r#async
            || function.generator
            || function.declare
            || function.type_parameters.is_some()
            || function.params.rest.is_some()
            || function.params.items.len() > 1
            || function.body.is_none()
        {
            return Err(err(
                function,
                "plain synchronous local component function required",
            ));
        }
        let prop_param = if let Some(param) = function.params.items.first() {
            let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
                return Err(err(
                    param,
                    "local component parameter must be a plain identifier",
                ));
            };
            if param.initializer.is_some() || param.optional || !param.decorators.is_empty() {
                return Err(err(param, "plain local component parameter required"));
            }
            Some(ident.name.to_string())
        } else {
            None
        };
        if self
            .locals
            .insert(
                id.name.to_string(),
                LocalComponent {
                    function,
                    prop_param,
                },
            )
            .is_some()
        {
            return Err(err(function, "duplicate local component declaration"));
        }
        Ok(())
    }

    pub(in super::super) fn evaluate_provider_value(
        &self,
        expression: &Expression<'_>,
    ) -> Result<ContextValue, Diagnostic> {
        match unwrap(expression) {
            Expression::ObjectExpression(obj) => {
                let mut fields = BTreeMap::new();
                for prop in &obj.properties {
                    let ObjectPropertyKind::ObjectProperty(prop) = prop else {
                        return Err(err(prop, "spread in context Provider value unsupported"));
                    };
                    if prop.kind != PropertyKind::Init || prop.method || prop.computed {
                        return Err(err(
                            prop.as_ref(),
                            "plain property required in context Provider value",
                        ));
                    }
                    let key = match &prop.key {
                        PropertyKey::StaticIdentifier(id) => id.name.to_string(),
                        PropertyKey::StringLiteral(s) => s.value.to_string(),
                        _ => {
                            return Err(err(
                                prop.as_ref(),
                                "literal key required in context Provider",
                            ));
                        }
                    };
                    let val = provider_scalar_value(&prop.value)?;
                    fields.insert(key, val);
                }
                Ok(ContextValue::Record(fields))
            }
            other => Ok(ContextValue::Scalar(provider_scalar_value(other)?)),
        }
    }

    pub(in super::super) fn expand_local_component(
        &mut self,
        tag: &str,
        jsx_elem: &JSXElement<'_>,
    ) -> Result<Option<Node>, Diagnostic> {
        let Some(local) = self.locals.get(tag) else {
            return Ok(None);
        };
        if self.expansion_depth >= 16 {
            return Err(err(jsx_elem, "local component recursion budget exceeded"));
        }
        if !jsx_elem.children.is_empty() {
            return Err(err(
                jsx_elem,
                "local context consumer component does not support children",
            ));
        }
        let function = local.function;
        let prop_param = local.prop_param.clone();
        let mut prop_values = BTreeMap::new();
        for attr in &jsx_elem.opening_element.attributes {
            let JSXAttributeItem::Attribute(a) = attr else {
                return Err(err(attr, "spread props on local component unsupported"));
            };
            let JSXAttributeName::Identifier(name) = &a.name else {
                return Err(err(a.as_ref(), "namespaced attribute unsupported"));
            };
            let value = match &a.value {
                None => Value::Bool(true),
                Some(JSXAttributeValue::StringLiteral(s)) => {
                    Value::String(jsx::jsx_text(s.value.as_str()))
                }
                Some(JSXAttributeValue::ExpressionContainer(c)) => expr::jsx_value(&c.expression)?,
                _ => return Err(err(a.as_ref(), "primitive local component prop required")),
            };
            prop_values.insert(name.name.to_string(), value);
        }
        let body = function
            .body
            .as_ref()
            .ok_or_else(|| err(function, "local component body required"))?;
        let Some((Statement::ReturnStatement(ret), decls)) =
            body.statements.as_slice().split_last()
        else {
            return Err(err(
                body.as_ref(),
                "local component requires a return statement",
            ));
        };
        let mut local_bindings: BTreeMap<String, ContextValue> = BTreeMap::new();
        for stmt in decls {
            let consumer = parse_use_context(stmt, self)?;
            let value = self.active_value(&consumer.context).ok_or_else(|| {
                err(
                    stmt,
                    "context has no active Provider value and null default",
                )
            })?;
            local_bindings.insert(consumer.binding.clone(), value);
            self.consumers_seen.push(consumer);
        }
        let mut ret_expr = ret
            .argument
            .as_ref()
            .ok_or_else(|| err(ret.as_ref(), "local component JSX return required"))?;
        while let Expression::ParenthesizedExpression(inner) = ret_expr {
            ret_expr = &inner.expression;
        }
        let Expression::JSXElement(root_jsx) = ret_expr else {
            return Err(err(ret_expr, "local component must return a JSX element"));
        };
        self.expansion_depth += 1;
        let result = jsx::element_with_context(root_jsx, self);
        self.expansion_depth -= 1;
        let mut node = result?;
        for (binding, value) in &local_bindings {
            substitute_context_binding(&mut node, binding, value)?;
        }
        if let Some(param) = prop_param {
            substitute_local_props(&mut node, &param, &prop_values, jsx_elem)?;
        }
        Ok(Some(node))
    }
}

pub(in super::super) fn is_use_context(statement: &Statement<'_>) -> bool {
    matches!(
        statement,
        Statement::VariableDeclaration(decl)
            if decl.declarations.iter().any(|binding| matches!(
                &binding.init,
                Some(Expression::CallExpression(call))
                    if matches!(&call.callee, Expression::Identifier(id) if id.name == "useContext")
            ))
    )
}

pub(in super::super) fn parse_use_context(
    statement: &Statement<'_>,
    registry: &mut ContextRegistry<'_>,
) -> Result<ContextConsumer, Diagnostic> {
    if !registry.use_context_imported {
        return Err(err(
            statement,
            "useContext requires a named import from \"react\"",
        ));
    }
    let Statement::VariableDeclaration(decl) = statement else {
        return Err(err(statement, "useContext requires const declaration"));
    };
    if decl.kind != VariableDeclarationKind::Const || decl.declare || decl.declarations.len() != 1 {
        return Err(err(
            statement,
            "plain const value = useContext(MyContext) required",
        ));
    }
    let binding = &decl.declarations[0];
    let BindingPattern::BindingIdentifier(name) = &binding.id else {
        return Err(err(statement, "useContext requires an identifier binding"));
    };
    let Some(Expression::CallExpression(call)) = &binding.init else {
        return Err(err(statement, "useContext call expression required"));
    };
    if binding.definite
        || call.optional
        || call.type_arguments.is_some()
        || call.arguments.len() != 1
        || !matches!(&call.callee, Expression::Identifier(id) if id.name == "useContext")
    {
        return Err(err(
            statement,
            "useContext requires one declared context identifier argument",
        ));
    }
    let Some(Expression::Identifier(ctx)) = call.arguments[0].as_expression() else {
        return Err(err(
            call.as_ref(),
            "useContext argument must be a declared context identifier",
        ));
    };
    if !registry.declarations.contains_key(ctx.name.as_str()) {
        return Err(err(
            ctx.as_ref(),
            "useContext references an undeclared context",
        ));
    }
    registry.used_use_context = true;
    Ok(ContextConsumer {
        binding: name.name.to_string(),
        context: ctx.name.to_string(),
        span: location(statement),
    })
}

fn provider_scalar_value(expression: &Expression<'_>) -> Result<Value, Diagnostic> {
    match unwrap(expression) {
        Expression::StringLiteral(s) => Ok(Value::String(s.value.to_string())),
        Expression::BooleanLiteral(b) => Ok(Value::Bool(b.value)),
        Expression::NumericLiteral(n) if n.value.is_finite() => Ok(Value::String(
            ryu_js::Buffer::new().format(n.value).to_owned(),
        )),
        Expression::UnaryExpression(u)
            if u.operator == oxc_syntax::operator::UnaryOperator::UnaryNegation =>
        {
            let Expression::NumericLiteral(n) = unwrap(&u.argument) else {
                return Err(err(
                    u.as_ref(),
                    "numeric literal required after unary minus",
                ));
            };
            if !n.value.is_finite() {
                return Err(err(u.as_ref(), "finite numeric literal required"));
            }
            Ok(Value::String(
                ryu_js::Buffer::new().format(-n.value).to_owned(),
            ))
        }
        Expression::Identifier(id) => Ok(Value::Id(id.name.to_string())),
        Expression::StaticMemberExpression(member)
            if !member.optional
                && matches!(&member.object, Expression::Identifier(id) if id.name == "props") =>
        {
            Ok(Value::Prop(member.property.name.to_string()))
        }
        other => Err(err(
            other,
            "context Provider value requires a static scalar/object literal, state, or prop",
        )),
    }
}

fn state_value_to_context(value: &StateValue) -> Result<ContextValue, String> {
    match value {
        StateValue::String(s) => Ok(ContextValue::Scalar(Value::String(s.clone()))),
        StateValue::Bool(b) => Ok(ContextValue::Scalar(Value::Bool(*b))),
        StateValue::Number(_) => Ok(ContextValue::Scalar(
            crate::domain::state_program::render_value(value)?,
        )),
        StateValue::Structured(expr) => hook_expr_to_context(expr),
        StateValue::Json(_) => Err("JSON context defaults are unsupported".into()),
    }
}

fn hook_expr_to_context(expr: &HookExpr) -> Result<ContextValue, String> {
    let HookKind::Record(entries) = &expr.kind else {
        return Err("createContext structured default must be a flat scalar object".into());
    };
    let mut fields = BTreeMap::new();
    for entry in entries {
        let Entry::Field { key, value } = entry else {
            return Err("spread in createContext default is unsupported".into());
        };
        let scalar = match &value.kind {
            HookKind::Text(s) => Value::String(s.clone()),
            HookKind::Boolean(b) => Value::Bool(*b),
            HookKind::Number(bits) => Value::String(
                ryu_js::Buffer::new()
                    .format(f64::from_bits(*bits))
                    .to_owned(),
            ),
            _ => {
                return Err(
                    "createContext object fields must be string, number, or boolean".into(),
                );
            }
        };
        fields.insert(key.clone(), scalar);
    }
    Ok(ContextValue::Record(fields))
}

fn unwrap<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
    while let Expression::ParenthesizedExpression(inner) = expr {
        expr = &inner.expression;
    }
    expr
}
