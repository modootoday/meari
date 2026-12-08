//! Custom hook (`function useX(...)`) registration and shared hook-statement lowering.
use super::super::{
    custom_return::{
        bind_return_pattern, is_use_state_decl, parse_return_shape, parse_use_state_with_params,
    },
    err,
    imports::Imports,
    location, state,
};
use super::{
    context::{self, ContextRegistry, ContextValue},
    forward_ref,
    memo::{self, DepEnv, unwrap_parens},
    ref_handle,
};
use crate::application::state_program::hooks_runtime::{
    CallbackRuntimeSpec, EffectRuntimeSpec, MemoRuntimeSpec,
};
use crate::domain::{
    Diagnostic, Prop,
    component_state::StateValue,
    context::ContextConsumer,
    effects::{CallbackSlot, CustomHookDef, EffectNode, ForwardRefHandle, MemoSlot},
    hooks::HookSlot,
    ref_handle::RefBinding,
    state_program::StateBinding,
};
use oxc_ast::ast::*;
use std::collections::{BTreeMap, BTreeSet};

pub(in super::super) struct CustomHookFn<'a> {
    pub(in super::super) name: String,
    pub(in super::super) params: Vec<String>,
    pub(in super::super) function: &'a Function<'a>,
}

pub(in super::super) fn is_custom_hook_fn(func: &Function<'_>) -> bool {
    func.id.as_ref().is_some_and(|id| {
        id.name.starts_with("use")
            && id.name.len() > 3
            && id
                .name
                .chars()
                .nth(3)
                .is_some_and(|c| c.is_ascii_uppercase())
    })
}

pub(in super::super) fn register_custom_hook<'a>(
    func: &'a Function<'a>,
    registry: &mut BTreeMap<String, CustomHookFn<'a>>,
) -> Result<(), Diagnostic> {
    let Some(id) = &func.id else {
        return Err(err(func, "custom hook requires a name"));
    };
    if func.r#async
        || func.generator
        || func.declare
        || func.type_parameters.is_some()
        || func.params.rest.is_some()
        || func.body.is_none()
    {
        return Err(err(func, "plain synchronous custom hook function required"));
    }
    let mut params = Vec::with_capacity(func.params.items.len());
    let mut seen = BTreeSet::new();
    for param in &func.params.items {
        if !param.decorators.is_empty() || param.optional || param.initializer.is_some() {
            return Err(err(param, "plain custom hook parameter required"));
        }
        let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
            return Err(err(param, "custom hook parameter must be an identifier"));
        };
        let name = ident.name.to_string();
        if !seen.insert(name.clone()) {
            return Err(err(param, "duplicate custom hook parameter"));
        }
        params.push(name);
    }
    if registry.contains_key(id.name.as_str()) {
        return Err(err(func, "duplicate custom hook declaration"));
    }
    registry.insert(
        id.name.to_string(),
        CustomHookFn {
            name: id.name.to_string(),
            params,
            function: func,
        },
    );
    Ok(())
}

pub(in super::super) struct HookCollector<'a, 'ast> {
    pub(in super::super) props: &'a [Prop],
    pub(in super::super) imports: &'a Imports,
    pub(in super::super) reducers: &'a BTreeMap<String, state::reducer::Reducer<'ast>>,
    pub(in super::super) dispatchers: BTreeMap<String, String>,
    pub(in super::super) context_registry: &'a mut ContextRegistry<'ast>,
    pub(in super::super) custom_hook_defs: &'a BTreeMap<String, CustomHookFn<'ast>>,
    pub(in super::super) used_custom_hooks: BTreeSet<String>,
    pub(in super::super) ids: BTreeSet<String>,
    pub(in super::super) states: Vec<StateBinding>,
    pub(in super::super) refs: Vec<RefBinding>,
    pub(in super::super) contexts: Vec<ContextConsumer>,
    pub(in super::super) direct_context_values: Vec<(String, ContextValue)>,
    pub(in super::super) effects: Vec<EffectNode>,
    pub(in super::super) effect_specs: Vec<EffectRuntimeSpec>,
    pub(in super::super) memos: Vec<MemoSlot>,
    pub(in super::super) memo_specs: Vec<MemoRuntimeSpec>,
    pub(in super::super) memo_initials: BTreeMap<String, StateValue>,
    pub(in super::super) callbacks: Vec<CallbackSlot>,
    pub(in super::super) callback_specs: Vec<CallbackRuntimeSpec>,
    pub(in super::super) custom_hooks: Vec<CustomHookDef>,
    pub(in super::super) forward_refs: Vec<ForwardRefHandle>,
    pub(in super::super) hook_order: Vec<HookSlot>,
    pub(in super::super) member_aliases: BTreeMap<(String, String), String>,
    taken_names: BTreeSet<String>,
    custom_call_counts: BTreeMap<String, usize>,
    effect_counter: usize,
    depth: usize,
}

impl<'a, 'ast> HookCollector<'a, 'ast> {
    pub(in super::super) fn new(
        props: &'a [Prop],
        imports: &'a Imports,
        reducers: &'a BTreeMap<String, state::reducer::Reducer<'ast>>,
        context_registry: &'a mut ContextRegistry<'ast>,
        custom_hook_defs: &'a BTreeMap<String, CustomHookFn<'ast>>,
    ) -> Self {
        Self {
            props,
            imports,
            reducers,
            dispatchers: BTreeMap::new(),
            context_registry,
            custom_hook_defs,
            used_custom_hooks: BTreeSet::new(),
            ids: BTreeSet::new(),
            states: Vec::new(),
            refs: Vec::new(),
            contexts: Vec::new(),
            direct_context_values: Vec::new(),
            effects: Vec::new(),
            effect_specs: Vec::new(),
            memos: Vec::new(),
            memo_specs: Vec::new(),
            memo_initials: BTreeMap::new(),
            callbacks: Vec::new(),
            callback_specs: Vec::new(),
            custom_hooks: Vec::new(),
            forward_refs: Vec::new(),
            hook_order: Vec::new(),
            member_aliases: BTreeMap::new(),
            taken_names: BTreeSet::new(),
            custom_call_counts: BTreeMap::new(),
            effect_counter: 0,
            depth: 0,
        }
    }

    pub(in super::super) fn dep_env<'b>(
        &'b self,
        aliases: &'b BTreeMap<String, String>,
        params: &'b BTreeMap<String, StateValue>,
    ) -> DepEnv<'b> {
        DepEnv {
            states: &self.states,
            refs: &self.refs,
            contexts: &self.contexts,
            memos: &self.memos,
            callbacks: &self.callbacks,
            aliases,
            params,
        }
    }

    fn alloc_unique(&mut self, base: &str) -> String {
        if self.taken_names.insert(base.to_owned()) {
            return base.to_owned();
        }
        let mut idx = 2usize;
        loop {
            let candidate = format!("{base}_{idx}");
            if self.taken_names.insert(candidate.clone()) {
                return candidate;
            }
            idx += 1;
        }
    }

    pub(in super::super) fn lower_statements(
        &mut self,
        statements: &[Statement<'ast>],
        forward_ref_ctx: Option<(&str, &str)>,
        local_aliases: &mut BTreeMap<String, String>,
        params: &BTreeMap<String, StateValue>,
    ) -> Result<Vec<HookSlot>, Diagnostic> {
        let mut emitted_slots = Vec::new();
        for statement in statements {
            if let Statement::TryStatement(_) = statement {
                return Err(err(
                    statement,
                    "try/catch is unsupported; use declarative <ErrorBoundary>",
                ));
            }
            if let Some((ref_param, comp_name)) = forward_ref_ctx
                && forward_ref::is_use_imperative_handle(statement)
            {
                if !self.imports.use_imperative_handle {
                    return Err(err(
                        statement,
                        "useImperativeHandle requires named import from \"react\"",
                    ));
                }
                let stored_ref = if ref_param == "ref" {
                    "forwardedRef"
                } else {
                    ref_param
                };
                let env = self.dep_env(local_aliases, params);
                let handle = forward_ref::parse_use_imperative_handle(
                    statement, ref_param, stored_ref, comp_name, &env,
                )?;
                let slot = HookSlot::ForwardRef(handle.ref_name.clone());
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.forward_refs.push(handle);
                continue;
            }
            if self.imports.use_effect && state::effect::is_effect(statement) {
                let (node, spec, fold_events) = {
                    let env = self.dep_env(local_aliases, params);
                    state::effect::parse_effect(
                        statement,
                        self.effect_counter,
                        &self.states,
                        self.props,
                        &env,
                    )?
                };
                if !fold_events.is_empty() {
                    state::effect::fold_mount_updates(&mut self.states, &fold_events, statement)?;
                }
                self.effect_counter += 1;
                let slot = HookSlot::Effect(node.id.clone());
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.effects.push(node);
                self.effect_specs.push(spec);
                continue;
            }
            if !self.imports.use_effect && state::effect::is_effect(statement) {
                return Err(err(
                    statement,
                    "useEffect requires a named import from \"react\"",
                ));
            }
            if self.imports.use_memo && memo::is_use_memo(statement) {
                let (orig_name, _) = memo::extract_const_call(statement, "useMemo")?;
                let actual_name = self.alloc_unique(&orig_name);
                let env = self.dep_env(local_aliases, params);
                let (slot_ir, spec, initial) =
                    memo::parse_use_memo(statement, &env, Some(actual_name.clone()))?;
                local_aliases.insert(orig_name, actual_name.clone());
                self.memo_initials.insert(actual_name.clone(), initial);
                let slot = HookSlot::Memo(actual_name);
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.memos.push(slot_ir);
                self.memo_specs.push(spec);
                continue;
            }
            if self.imports.use_callback && memo::is_use_callback(statement) {
                let (orig_name, _) = memo::extract_const_call(statement, "useCallback")?;
                let actual_name = self.alloc_unique(&orig_name);
                let env = self.dep_env(local_aliases, params);
                let (slot_ir, spec) =
                    memo::parse_use_callback(statement, &env, Some(actual_name.clone()))?;
                local_aliases.insert(orig_name, actual_name.clone());
                let slot = HookSlot::Callback(actual_name);
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.callbacks.push(slot_ir);
                self.callback_specs.push(spec);
                continue;
            }
            if self.imports.use_reducer && state::reducer::is_declaration(statement) {
                let mut binding =
                    state::reducer::declaration(statement, self.reducers, &mut self.dispatchers)?;
                let orig_name = binding.name.clone();
                let actual_name = self.alloc_unique(&orig_name);
                binding.name = actual_name.clone();
                local_aliases.insert(orig_name, actual_name.clone());
                let slot = HookSlot::State(actual_name);
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.states.push(binding);
                continue;
            }
            if self.imports.use_ref && ref_handle::is_declaration(statement) {
                let mut binding = ref_handle::declaration(statement)?;
                let orig_name = binding.name.clone();
                let actual_name = self.alloc_unique(&orig_name);
                binding.name = actual_name.clone();
                local_aliases.insert(orig_name, actual_name.clone());
                let slot = HookSlot::Ref(actual_name);
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.refs.push(binding);
                continue;
            }
            if context::is_use_context(statement) {
                let mut consumer = context::parse_use_context(statement, self.context_registry)?;
                let value = self
                    .context_registry
                    .active_value(&consumer.context)
                    .ok_or_else(|| {
                        err(
                            statement,
                            "useContext requires a non-null context default value",
                        )
                    })?;
                let orig_name = consumer.binding.clone();
                let actual_name = self.alloc_unique(&orig_name);
                consumer.binding = actual_name.clone();
                local_aliases.insert(orig_name, actual_name.clone());
                let slot = HookSlot::Context(actual_name.clone());
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.direct_context_values.push((actual_name, value));
                self.contexts.push(consumer);
                continue;
            }
            if let Some(slots) = self.try_custom_hook_call(statement, local_aliases, params)? {
                emitted_slots.extend(slots);
                continue;
            }
            if self.imports.use_state && is_use_state_decl(statement) {
                let mut binding = parse_use_state_with_params(statement, params)?;
                let orig_name = binding.name.clone();
                let orig_setter = binding.setter.clone();
                let actual_name = self.alloc_unique(&orig_name);
                let actual_setter = self.alloc_unique(&orig_setter);
                binding.name = actual_name.clone();
                binding.setter = actual_setter.clone();
                local_aliases.insert(orig_name, actual_name.clone());
                local_aliases.insert(orig_setter, actual_setter);
                let slot = HookSlot::State(actual_name);
                self.hook_order.push(slot.clone());
                emitted_slots.push(slot);
                self.states.push(binding);
                continue;
            }
            let id_name =
                super::super::parse_use_id(statement, self.imports.use_id, &mut self.ids)?;
            let slot = HookSlot::Id(id_name);
            self.hook_order.push(slot.clone());
            emitted_slots.push(slot);
        }
        Ok(emitted_slots)
    }

    fn try_custom_hook_call(
        &mut self,
        statement: &Statement<'ast>,
        caller_aliases: &mut BTreeMap<String, String>,
        caller_params: &BTreeMap<String, StateValue>,
    ) -> Result<Option<Vec<HookSlot>>, Diagnostic> {
        let Statement::VariableDeclaration(decl) = statement else {
            return Ok(None);
        };
        if decl.declarations.len() != 1 {
            return Ok(None);
        }
        let binding = &decl.declarations[0];
        let Some(Expression::CallExpression(call)) = binding.init.as_ref().map(unwrap_parens)
        else {
            return Ok(None);
        };
        let Expression::Identifier(callee) = &call.callee else {
            return Ok(None);
        };
        let Some(hook_def) = self.custom_hook_defs.get(callee.name.as_str()) else {
            return Ok(None);
        };
        if decl.kind != VariableDeclarationKind::Const
            || decl.declare
            || call.optional
            || call.type_arguments.is_some()
        {
            return Err(err(statement, "plain const call required for custom hook"));
        }
        if self.depth >= 16 {
            return Err(err(statement, "custom hook recursion depth exceeds 16"));
        }
        if call.arguments.len() != hook_def.params.len() {
            return Err(err(
                call.as_ref(),
                "custom hook argument count does not match its parameter list",
            ));
        }

        let mut arg_params = BTreeMap::new();
        for (param_name, arg) in hook_def.params.iter().zip(&call.arguments) {
            let expr = arg
                .as_expression()
                .map(unwrap_parens)
                .ok_or_else(|| err(arg, "spread argument to custom hook unsupported"))?;
            let val = match expr {
                Expression::Identifier(id) => caller_params
                    .get(id.name.as_str())
                    .cloned()
                    .ok_or_else(|| {
                        err(
                            expr,
                            "custom hook argument requires static literal or outer param",
                        )
                    })?,
                other => state::literal(other)?,
            };
            arg_params.insert(param_name.clone(), val);
        }

        let count = self
            .custom_call_counts
            .entry(hook_def.name.clone())
            .or_insert(0);
        *count += 1;
        let instance_name = if *count == 1 {
            hook_def.name.clone()
        } else {
            format!("{}_{}", hook_def.name, *count)
        };
        self.used_custom_hooks.insert(hook_def.name.clone());

        let hook_order_slot = HookSlot::CustomHook(instance_name.clone());
        self.hook_order.push(hook_order_slot.clone());

        let body = hook_def
            .function
            .body
            .as_ref()
            .ok_or_else(|| err(statement, "custom hook body required"))?;
        let Some((Statement::ReturnStatement(ret), inner_stmts)) =
            body.statements.as_slice().split_last()
        else {
            return Err(err(
                statement,
                "custom hook must end with a return statement",
            ));
        };

        let mut inner_aliases = BTreeMap::new();
        self.depth += 1;
        let inner_slots = self.lower_statements(inner_stmts, None, &mut inner_aliases, &arg_params);
        self.depth -= 1;
        let inner_slots = inner_slots?;

        let ret_expr = ret
            .argument
            .as_ref()
            .ok_or_else(|| err(ret.as_ref(), "custom hook must return bound values"))?;
        let shape = parse_return_shape(ret_expr)?;
        bind_return_pattern(
            &binding.id,
            &shape,
            &inner_aliases,
            caller_aliases,
            &mut self.member_aliases,
            statement,
        )?;

        let def_ir = CustomHookDef {
            name: instance_name,
            params: hook_def.params.clone(),
            hook_slots: inner_slots,
            span: location(statement),
        };
        def_ir.validate().map_err(|msg| err(statement, &msg))?;
        self.custom_hooks.push(def_ir);
        Ok(Some(vec![hook_order_slot]))
    }
}
