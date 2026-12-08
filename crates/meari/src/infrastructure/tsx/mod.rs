use crate::application::state_program::hooks_runtime::{ForwardRefAttachment, HookRuntimeBundle};
use crate::domain::{self, *};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

mod custom_return;
mod events;
mod expr;
mod hooks;
mod imports;
mod jsx;
mod prop_type;
mod source_modules;
mod state;
mod usage;

fn location(n: &impl GetSpan) -> domain::Span {
    let s = n.span();
    domain::Span {
        start: s.start as usize,
        end: s.end as usize,
    }
}

fn err(n: &impl GetSpan, message: &str) -> Diagnostic {
    Diagnostic::unsupported(location(n), message)
}

pub fn parse(source: &str) -> Result<Component, Diagnostic> {
    parse_source(source, false)
}

pub(crate) fn parse_module(
    source: &str,
) -> Result<crate::application::source_modules::ParsedSourceModule, Diagnostic> {
    let imports = source_modules::local_imports(source)?;
    let component = parse_source(source, true)?;
    crate::domain::validation::validate(&component)?;
    Ok(crate::application::source_modules::ParsedSourceModule { component, imports })
}

fn parse_props_alias(alias: &TSTypeAliasDeclaration<'_>) -> Result<Vec<Prop>, Diagnostic> {
    if alias.declare || alias.type_parameters.is_some() {
        return Err(err(alias, "plain Props alias required"));
    }
    let TSType::TSTypeLiteral(literal) = &alias.type_annotation else {
        return Err(err(alias, "Props must be an object literal type"));
    };
    let mut fields = Vec::new();
    for member in &literal.members {
        let TSSignature::TSPropertySignature(p) = member else {
            return Err(err(member, "only required primitive props supported"));
        };
        if p.optional || p.computed || p.readonly {
            return Err(err(
                p.as_ref(),
                "optional/computed/readonly props unsupported",
            ));
        }
        let PropertyKey::StaticIdentifier(key) = &p.key else {
            return Err(err(p.as_ref(), "simple prop identifier required"));
        };
        let annotation = p
            .type_annotation
            .as_ref()
            .ok_or_else(|| err(p.as_ref(), "prop type required"))?;
        let kind = prop_type::parse(&annotation.type_annotation, 0)?;
        fields.push(Prop {
            name: key.name.to_string(),
            kind,
        });
    }
    Ok(fields)
}

pub(super) fn parse_use_id(
    statement: &Statement<'_>,
    use_id: bool,
    ids: &mut std::collections::BTreeSet<String>,
) -> Result<String, Diagnostic> {
    let Statement::VariableDeclaration(declaration) = statement else {
        return Err(err(
            statement,
            "only unconditional const id = useId() before return supported",
        ));
    };
    if !use_id
        || declaration.kind != VariableDeclarationKind::Const
        || declaration.declare
        || declaration.declarations.len() != 1
    {
        return Err(err(
            statement,
            "useId requires one const binding and named React import",
        ));
    }
    let binding = &declaration.declarations[0];
    let BindingPattern::BindingIdentifier(name) = &binding.id else {
        return Err(err(statement, "useId requires identifier binding"));
    };
    let Some(Expression::CallExpression(call)) = &binding.init else {
        return Err(err(statement, "only useId() initialization supported"));
    };
    if binding.type_annotation.is_some()
        || binding.definite
        || call.optional
        || call.type_arguments.is_some()
        || !call.arguments.is_empty()
        || !matches!(&call.callee, Expression::Identifier(i) if i.name == "useId")
        || !ids.insert(name.name.to_string())
    {
        return Err(err(statement, "plain unique const id = useId() required"));
    }
    Ok(name.name.to_string())
}

enum ExportedComponent<'a> {
    Function(&'a Function<'a>),
    ForwardRef(hooks::forward_ref::ForwardRefDef<'a>),
}

fn validate_export_props(
    f: &Function<'_>,
    props: &mut Option<Vec<Prop>>,
) -> Result<(), Diagnostic> {
    if let Some(p) = f.params.items.first() {
        if !p.decorators.is_empty()
            || p.optional
            || p.initializer.is_some()
            || p.accessibility.is_some()
            || p.readonly
            || p.r#override
            || !matches!(&p.pattern, BindingPattern::BindingIdentifier(i) if i.name == "props")
        {
            return Err(err(p, "single props identifier required"));
        }
        let valid_type = p.type_annotation.as_ref().is_some_and(|a| {
            matches!(
                &a.type_annotation,
                TSType::TSTypeReference(r)
                    if r.type_arguments.is_none()
                        && matches!(&r.type_name, TSTypeName::IdentifierReference(i) if i.name == "Props")
            )
        });
        if !valid_type {
            return Err(err(p, "parameter must have Props type"));
        }
    } else {
        if props.as_ref().is_some_and(|fields| !fields.is_empty()) {
            return Err(err(f, "parameterless components require no Props fields"));
        }
        *props = Some(Vec::new());
    }
    Ok(())
}

fn parse_source(source: &str, local_modules: bool) -> Result<Component, Diagnostic> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::tsx()).parse();
    if let Some(error) = parsed.diagnostics.first() {
        return Err(Diagnostic {
            code: "syntax".into(),
            message: error.to_string(),
            span: error
                .labels
                .first()
                .map_or_else(domain::Span::default, |label| domain::Span {
                    start: label.offset() as usize,
                    end: (label.offset() + label.len()) as usize,
                }),
        });
    }
    if parsed.program.hashbang.is_some()
        || parsed
            .program
            .directives
            .iter()
            .any(|d| d.directive != "use client")
        || parsed.program.directives.len() > 1
    {
        return Err(err(
            &parsed.program,
            "only one use client module directive supported; hashbang/server/other directives unsupported",
        ));
    }
    let mut props = None;
    let mut exported = None;
    let mut imports = imports::Imports::default();
    let mut reducers = std::collections::BTreeMap::new();
    let mut custom_hook_defs = std::collections::BTreeMap::new();
    let mut context_registry = hooks::context::ContextRegistry::default();

    for statement in &parsed.program.body {
        match statement {
            Statement::ImportDeclaration(import) => {
                imports.parse(import, local_modules)?;
                context_registry.use_context_imported = imports.use_context;
                context_registry.use_imperative_handle_imported = imports.use_imperative_handle;
            }
            Statement::TSTypeAliasDeclaration(alias)
                if props.is_none() && alias.id.name == "Props" =>
            {
                props = Some(parse_props_alias(alias)?);
            }
            Statement::VariableDeclaration(decl)
                if imports.create_context || imports.forward_ref =>
            {
                if imports.create_context && context_registry.register_declaration(decl)? {
                    continue;
                }
                if imports.forward_ref
                    && decl.kind == VariableDeclarationKind::Const
                    && !decl.declare
                    && decl.declarations.len() == 1
                    && let Some(init) = &decl.declarations[0].init
                    && let BindingPattern::BindingIdentifier(ident) = &decl.declarations[0].id
                    && let Some(fwd) = hooks::forward_ref::parse_forward_ref_call(
                        ident.name.to_string(),
                        init,
                        location(decl.as_ref()),
                    )?
                {
                    if context_registry
                        .forward_refs
                        .insert(fwd.name.clone(), fwd)
                        .is_some()
                    {
                        return Err(err(
                            decl.as_ref(),
                            "duplicate forwardRef component declaration",
                        ));
                    }
                    continue;
                }
                return Err(err(
                    decl.as_ref(),
                    "only createContext(...) or forwardRef(...) module variable declarations are supported",
                ));
            }
            Statement::ExportDeclaration(export) if exported.is_none() => match &export.declaration
            {
                Declaration::FunctionDeclaration(f) => {
                    exported = Some(ExportedComponent::Function(f.as_ref()));
                }
                Declaration::VariableDeclaration(decl)
                    if imports.forward_ref
                        && decl.kind == VariableDeclarationKind::Const
                        && !decl.declare
                        && decl.declarations.len() == 1 =>
                {
                    let binding = &decl.declarations[0];
                    let BindingPattern::BindingIdentifier(ident) = &binding.id else {
                        return Err(err(export.as_ref(), "export one named component"));
                    };
                    let Some(init) = &binding.init else {
                        return Err(err(export.as_ref(), "export one named component"));
                    };
                    let Some(fwd) = hooks::forward_ref::parse_forward_ref_call(
                        ident.name.to_string(),
                        init,
                        location(export.as_ref()),
                    )?
                    else {
                        return Err(err(
                            export.as_ref(),
                            "export one named function or forwardRef component",
                        ));
                    };
                    exported = Some(ExportedComponent::ForwardRef(fwd));
                }
                _ => return Err(err(export.as_ref(), "export one named function component")),
            },
            Statement::FunctionDeclaration(func) => {
                let is_pascal = func.id.as_ref().is_some_and(|id| {
                    id.name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase())
                });
                if hooks::custom::is_custom_hook_fn(func) {
                    hooks::custom::register_custom_hook(func, &mut custom_hook_defs)?;
                } else if is_pascal && func.params.items.len() <= 1 && imports.create_context {
                    context_registry.register_local_component(func)?;
                } else if imports.use_reducer {
                    state::reducer::function(func, &mut reducers)?;
                } else {
                    return Err(err(
                        statement,
                        "only type Props, custom hooks, and one export function supported; imports/module effects unsupported",
                    ));
                }
            }
            _ => {
                return Err(err(
                    statement,
                    "only type Props and one export function supported; imports/module effects unsupported",
                ));
            }
        }
    }

    let exported = exported.ok_or_else(|| {
        Diagnostic::unsupported(
            domain::Span::default(),
            "export function component required",
        )
    })?;

    let (component_name, component_span, body, forward_ref_info) = match &exported {
        ExportedComponent::Function(f) => {
            if f.r#async
                || f.generator
                || f.declare
                || f.type_parameters.is_some()
                || f.this_param.is_some()
                || f.return_type.is_some()
                || f.params.rest.is_some()
                || f.params.items.len() > 1
            {
                return Err(err(*f, "plain synchronous function(props: Props) required"));
            }
            validate_export_props(f, &mut props)?;
            let body = f
                .body
                .as_ref()
                .ok_or_else(|| err(*f, "function body required"))?;
            let name =
                f.id.as_ref()
                    .ok_or_else(|| err(*f, "named function required"))?
                    .name
                    .to_string();
            (name, location(*f), body.as_ref(), None)
        }
        ExportedComponent::ForwardRef(fwd) => {
            if fwd.prop_param != "props"
                || (props.as_ref().is_some_and(|fields| !fields.is_empty())
                    && !fwd.params_first_has_props_type)
            {
                return Err(Diagnostic::unsupported(
                    fwd.span,
                    "forwardRef component first parameter must be props: Props",
                ));
            }
            if props.is_none() {
                props = Some(Vec::new());
            }
            (
                fwd.name.clone(),
                fwd.span,
                fwd.body,
                Some((fwd.ref_param.clone(), fwd.name.clone())),
            )
        }
    };

    if !body.directives.is_empty() {
        return Err(err(body, "body directives unsupported"));
    }
    let Some((Statement::ReturnStatement(ret), declarations)) =
        body.statements.as_slice().split_last()
    else {
        return Err(err(
            body,
            "one return only; state/hooks/effects unsupported",
        ));
    };

    let props =
        props.ok_or_else(|| Diagnostic::unsupported(component_span, "Props alias required"))?;

    let mut collector = hooks::custom::HookCollector::new(
        &props,
        &imports,
        &reducers,
        &mut context_registry,
        &custom_hook_defs,
    );
    let mut local_aliases = std::collections::BTreeMap::new();
    let empty_params = std::collections::BTreeMap::new();
    let fwd_ctx = forward_ref_info
        .as_ref()
        .map(|(r, c)| (r.as_str(), c.as_str()));
    collector.lower_statements(declarations, fwd_ctx, &mut local_aliases, &empty_params)?;

    if let Some((ref_param, comp_name)) = &forward_ref_info
        && collector.forward_refs.is_empty()
    {
        let stored_ref = if ref_param == "ref" {
            "forwardedRef".to_owned()
        } else {
            ref_param.clone()
        };
        let handle = crate::domain::effects::ForwardRefHandle {
            component: comp_name.clone(),
            ref_name: stored_ref.clone(),
            methods: Vec::new(),
            span: component_span,
        };
        collector
            .hook_order
            .push(crate::domain::hooks::HookSlot::ForwardRef(stored_ref));
        collector.forward_refs.push(handle);
    }

    collector.context_registry.declared_refs =
        collector.refs.iter().map(|r| r.name.clone()).collect();
    collector.context_registry.callback_names = collector
        .callbacks
        .iter()
        .map(|c| c.name.clone())
        .chain(
            local_aliases
                .iter()
                .filter(|&(_, v)| collector.callbacks.iter().any(|c| &c.name == v))
                .map(|(k, _)| k.clone()),
        )
        .collect();
    collector.context_registry.custom_obj_names = collector
        .member_aliases
        .keys()
        .map(|(obj, _)| obj.clone())
        .collect();

    let mut ret_expr = ret
        .argument
        .as_ref()
        .ok_or_else(|| err(ret.as_ref(), "JSX return required"))?;
    while let Expression::ParenthesizedExpression(p) = ret_expr {
        ret_expr = &p.expression;
    }
    let Expression::JSXElement(root_jsx) = ret_expr else {
        return Err(err(ret_expr, "JSX element root required"));
    };
    let mut root = jsx::root_element_with_context(root_jsx, collector.context_registry)?;
    if let Some((_, comp_name)) = &forward_ref_info
        && let Some(fwd) = collector
            .forward_refs
            .iter()
            .find(|f| &f.component == comp_name)
    {
        hooks::forward_ref::attach_carrier(
            &mut root,
            &ForwardRefAttachment {
                component: fwd.component.clone(),
                ref_name: fwd.ref_name.clone(),
                methods: fwd.methods.clone(),
            },
        );
    }
    for fwd in collector.context_registry.expanded_forward_refs.drain(..) {
        collector
            .hook_order
            .push(crate::domain::hooks::HookSlot::ForwardRef(
                fwd.ref_name.clone(),
            ));
        collector.forward_refs.push(fwd);
    }
    for (binding, value) in &collector.direct_context_values {
        hooks::context::substitute_context_binding(&mut root, binding, value)?;
    }
    custom_return::resolve_member_aliases(&mut root, &collector.member_aliases, &local_aliases);
    hooks::memo::resolve_in_tree(
        &mut root,
        &collector.memo_initials,
        &collector.callback_specs,
        &local_aliases,
    )?;
    state::reducer::resolve(&mut root, &reducers, &collector.dispatchers)?;
    state::resolve(&mut root, &collector.states);
    state::lists::admit(&mut root, &mut collector.states);
    hooks::ref_handle::resolve(&mut root, &mut collector.refs)?;

    let mut error_boundaries = Vec::new();
    {
        let env = collector.dep_env(&local_aliases, &empty_params);
        hooks::boundary::finalize_boundaries(&mut root, &env, &mut error_boundaries)?;
    }

    jsx::finalize_events(&mut root, &props, &collector.states, &[])?;

    let bundle = HookRuntimeBundle {
        effects: collector.effect_specs,
        memos: collector.memo_specs,
        callbacks: collector.callback_specs,
    };
    bundle.attach_to_root(&mut root);

    let err_span = |msg: &str| Diagnostic::unsupported(component_span, msg);
    if imports.use_effect && collector.effects.is_empty() {
        return Err(err_span("unused useEffect import"));
    }
    if imports.use_memo && collector.memos.is_empty() {
        return Err(err_span("unused useMemo import"));
    }
    if imports.use_callback && collector.callbacks.is_empty() {
        return Err(err_span("unused useCallback import"));
    }
    if imports.use_imperative_handle && collector.forward_refs.is_empty() {
        return Err(err_span("unused useImperativeHandle import"));
    }
    if imports.forward_ref
        && forward_ref_info.is_none()
        && collector.context_registry.used_forward_refs.is_empty()
    {
        return Err(err_span("unused forwardRef import"));
    }
    if custom_hook_defs
        .keys()
        .any(|name| !collector.used_custom_hooks.contains(name))
    {
        return Err(err_span(
            "unused custom hook definition cannot be silently discarded",
        ));
    }
    if imports.use_reducer
        && (collector.dispatchers.is_empty() || collector.dispatchers.len() != reducers.len())
    {
        return Err(err_span("unused useReducer import or reducer function"));
    }
    if imports.use_state && collector.states.len() == collector.dispatchers.len() {
        return Err(err_span("unused useState import"));
    }
    if imports.use_ref && collector.refs.is_empty() {
        return Err(err_span("unused useRef import"));
    }
    if imports.create_context && collector.context_registry.declarations.is_empty() {
        return Err(err_span("unused createContext import"));
    }
    if imports.use_context && !collector.context_registry.used_use_context {
        return Err(err_span("unused useContext import"));
    }
    if crate::domain::hooks::ids(&root) != collector.ids
        || (imports.use_id && collector.ids.is_empty())
    {
        return Err(err_span(
            "unbound identifier or unused useId binding/import",
        ));
    }
    if imports
        .components
        .iter()
        .any(|name| !usage::uses(&root, name))
    {
        return Err(err_span(
            "unused component dependency cannot be silently discarded",
        ));
    }

    let has_extended_hooks = !collector.refs.is_empty()
        || !collector.contexts.is_empty()
        || !collector.effects.is_empty()
        || !collector.memos.is_empty()
        || !collector.callbacks.is_empty()
        || !collector.custom_hooks.is_empty()
        || !collector.forward_refs.is_empty();
    let keep_hook_order =
        has_extended_hooks || (!collector.states.is_empty() && !collector.ids.is_empty());

    Ok(Component {
        hook_order: if keep_hook_order {
            collector.hook_order
        } else {
            Vec::new()
        },
        states: collector.states,
        refs: collector.refs,
        contexts: collector.contexts,
        reducers: Vec::new(),
        effects: collector.effects,
        memos: collector.memos,
        callbacks: collector.callbacks,
        custom_hooks: collector.custom_hooks,
        forward_refs: collector.forward_refs,
        error_boundaries,
        client: !parsed.program.directives.is_empty(),
        name: component_name,
        props,
        root,
    })
}
