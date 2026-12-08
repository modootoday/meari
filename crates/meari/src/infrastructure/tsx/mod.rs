use crate::domain::{self, *};
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType};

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

fn parse_use_id(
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
    let mut function = None;
    let mut imports = imports::Imports::default();
    let mut reducers = std::collections::BTreeMap::new();
    let mut dispatchers = std::collections::BTreeMap::new();
    let mut context_registry = hooks::context::ContextRegistry::default();

    for statement in &parsed.program.body {
        match statement {
            Statement::ImportDeclaration(import) => {
                imports.parse(import, local_modules)?;
                context_registry.use_context_imported = imports.use_context;
            }
            Statement::TSTypeAliasDeclaration(alias)
                if props.is_none() && alias.id.name == "Props" =>
            {
                props = Some(parse_props_alias(alias)?);
            }
            Statement::VariableDeclaration(decl) if imports.create_context => {
                if !context_registry.register_declaration(decl)? {
                    return Err(err(
                        decl.as_ref(),
                        "only createContext(...) module variable declarations are supported",
                    ));
                }
            }
            Statement::ExportDeclaration(export) if function.is_none() => {
                let Declaration::FunctionDeclaration(f) = &export.declaration else {
                    return Err(err(export.as_ref(), "export one named function component"));
                };
                function = Some(f.as_ref());
            }
            Statement::FunctionDeclaration(func) => {
                let is_pascal = func.id.as_ref().is_some_and(|id| {
                    id.name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase())
                });
                if is_pascal && func.params.items.len() <= 1 && imports.create_context {
                    context_registry.register_local_component(func)?;
                } else if imports.use_reducer {
                    state::reducer::function(func, &mut reducers)?;
                } else {
                    return Err(err(
                        statement,
                        "only type Props and one export function supported; imports/module effects unsupported",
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

    let f = function.ok_or_else(|| {
        Diagnostic::unsupported(
            domain::Span::default(),
            "export function component required",
        )
    })?;
    if f.r#async
        || f.generator
        || f.declare
        || f.type_parameters.is_some()
        || f.this_param.is_some()
        || f.return_type.is_some()
        || f.params.rest.is_some()
        || f.params.items.len() > 1
    {
        return Err(err(f, "plain synchronous function(props: Props) required"));
    }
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
        props = Some(Vec::new());
    }
    let body = f
        .body
        .as_ref()
        .ok_or_else(|| err(f, "function body required"))?;
    if !body.directives.is_empty() {
        return Err(err(body.as_ref(), "body directives unsupported"));
    }
    let Some((Statement::ReturnStatement(ret), declarations)) =
        body.statements.as_slice().split_last()
    else {
        return Err(err(
            body.as_ref(),
            "one return only; state/hooks/effects unsupported",
        ));
    };

    let mut ids = std::collections::BTreeSet::new();
    let mut states = Vec::new();
    let mut refs = Vec::new();
    let mut contexts = Vec::new();
    let mut direct_context_values = Vec::new();
    let mut hook_order = Vec::new();
    let mut effects = 0;

    for statement in declarations {
        if imports.use_effect && state::effect::is_effect(statement) {
            state::effect::apply(statement, &mut states)?;
            effects += 1;
            continue;
        }
        if imports.use_reducer && state::reducer::is_declaration(statement) {
            let binding = state::reducer::declaration(statement, &reducers, &mut dispatchers)?;
            hook_order.push(crate::domain::hooks::HookSlot::State(binding.name.clone()));
            states.push(binding);
            continue;
        }
        if imports.use_ref && hooks::ref_handle::is_declaration(statement) {
            let binding = hooks::ref_handle::declaration(statement)?;
            hook_order.push(crate::domain::hooks::HookSlot::Ref(binding.name.clone()));
            refs.push(binding);
            continue;
        }
        if hooks::context::is_use_context(statement) {
            let consumer = hooks::context::parse_use_context(statement, &mut context_registry)?;
            let value = context_registry
                .active_value(&consumer.context)
                .ok_or_else(|| {
                    err(
                        statement,
                        "useContext requires a non-null context default value",
                    )
                })?;
            hook_order.push(crate::domain::hooks::HookSlot::Context(
                consumer.binding.clone(),
            ));
            direct_context_values.push((consumer.binding.clone(), value));
            contexts.push(consumer);
            continue;
        }
        if imports.use_state
            && matches!(statement, Statement::VariableDeclaration(declaration) if declaration.declarations.iter().any(|binding| matches!(binding.id, BindingPattern::ArrayPattern(_))))
        {
            let binding = state::declaration(statement)?;
            hook_order.push(crate::domain::hooks::HookSlot::State(binding.name.clone()));
            states.push(binding);
            continue;
        }
        let id_name = parse_use_id(statement, imports.use_id, &mut ids)?;
        hook_order.push(crate::domain::hooks::HookSlot::Id(id_name));
    }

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
    let mut root = jsx::root_element_with_context(root_jsx, &mut context_registry)?;
    for (binding, value) in &direct_context_values {
        hooks::context::substitute_context_binding(&mut root, binding, value)?;
    }
    state::reducer::resolve(&mut root, &reducers, &dispatchers)?;
    state::resolve(&mut root, &states);
    state::lists::admit(&mut root, &mut states);
    hooks::ref_handle::resolve(&mut root, &mut refs)?;
    let props = props.ok_or_else(|| err(f, "Props alias required"))?;
    jsx::finalize_events(&mut root, &props, &states, &[])?;

    if imports.use_effect && effects == 0 {
        return Err(err(f, "unused useEffect import"));
    }
    if imports.use_reducer && (dispatchers.is_empty() || dispatchers.len() != reducers.len()) {
        return Err(err(f, "unused useReducer import or reducer function"));
    }
    if imports.use_state && states.len() == dispatchers.len() {
        return Err(err(f, "unused useState import"));
    }
    if imports.use_ref && refs.is_empty() {
        return Err(err(f, "unused useRef import"));
    }
    if imports.create_context && context_registry.declarations.is_empty() {
        return Err(err(f, "unused createContext import"));
    }
    if imports.use_context && !context_registry.used_use_context {
        return Err(err(f, "unused useContext import"));
    }
    if crate::domain::hooks::ids(&root) != ids || (imports.use_id && ids.is_empty()) {
        return Err(err(f, "unbound identifier or unused useId binding/import"));
    }
    if imports
        .components
        .iter()
        .any(|name| !usage::uses(&root, name))
    {
        return Err(err(
            f,
            "unused component dependency cannot be silently discarded",
        ));
    }

    let keep_hook_order =
        !refs.is_empty() || !contexts.is_empty() || (!states.is_empty() && !ids.is_empty());

    Ok(Component {
        hook_order: if keep_hook_order {
            hook_order
        } else {
            Vec::new()
        },
        states,
        refs,
        contexts,
        reducers: Vec::new(),
        effects: Vec::new(),
        memos: Vec::new(),
        callbacks: Vec::new(),
        custom_hooks: Vec::new(),
        forward_refs: Vec::new(),
        error_boundaries: Vec::new(),
        client: !parsed.program.directives.is_empty(),
        name: f
            .id
            .as_ref()
            .ok_or_else(|| err(f, "named function required"))?
            .name
            .to_string(),
        props,
        root,
    })
}
