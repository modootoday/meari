use super::Reader;
use crate::domain::{
    Diagnostic,
    context::ContextConsumer,
    effects::{
        CallbackSlot, CustomHookDef, EffectNode, ErrorBoundarySpec, ForwardRefHandle, MemoSlot,
    },
    hooks::HookSlot,
    ref_handle::RefBinding,
    state_program::{ReducerSpec, StateBinding},
};
use syn::{Expr, Pat, Stmt};

pub(super) struct ParsedBody<'a> {
    pub(super) states: Vec<StateBinding>,
    pub(super) refs: Vec<RefBinding>,
    pub(super) contexts: Vec<ContextConsumer>,
    pub(super) reducers: Vec<ReducerSpec>,
    pub(super) effects: Vec<EffectNode>,
    pub(super) memos: Vec<MemoSlot>,
    pub(super) callbacks: Vec<CallbackSlot>,
    pub(super) custom_hooks: Vec<CustomHookDef>,
    pub(super) forward_refs: Vec<ForwardRefHandle>,
    pub(super) error_boundaries: Vec<ErrorBoundarySpec>,
    pub(super) hook_order: Vec<HookSlot>,
    pub(super) expr: &'a Expr,
}

fn parse_metadata_tuple(
    reader: &Reader<'_>,
    statement: &Stmt,
) -> Result<Option<(String, String)>, Diagnostic> {
    let Stmt::Local(local) = statement else {
        return Ok(None);
    };
    if !local.attrs.is_empty() || !matches!(local.pat, Pat::Wild(_)) {
        return Ok(None);
    }
    let Some(init) = &local.init else {
        return Ok(None);
    };
    if init.diverge.is_some() {
        return Ok(None);
    }
    let Expr::Tuple(tuple) = &*init.expr else {
        return Ok(None);
    };
    if !tuple.attrs.is_empty() || tuple.elems.len() != 2 {
        return Ok(None);
    }
    let tag = reader.string(&tuple.elems[0])?;
    let payload = reader.string(&tuple.elems[1])?;
    Ok(Some((tag, payload)))
}

pub(super) fn body<'a>(
    reader: &Reader<'_>,
    function: &'a syn::ItemFn,
) -> Result<ParsedBody<'a>, Diagnostic> {
    let Some((Stmt::Expr(tail, None), declarations)) = function.block.stmts.split_last() else {
        return Err(reader.err(&function.block, "component requires tail expression"));
    };
    let mut states = Vec::new();
    let mut refs = Vec::new();
    let mut contexts = Vec::new();
    let mut reducers = Vec::new();
    let mut effects = Vec::new();
    let mut memos = Vec::new();
    let mut callbacks = Vec::new();
    let mut custom_hooks = Vec::new();
    let mut forward_refs = Vec::new();
    let mut error_boundaries = Vec::new();
    let mut hooks = Vec::new();
    for statement in declarations {
        if let Some((tag, payload)) = parse_metadata_tuple(reader, statement)? {
            match tag.as_str() {
                "meari_ref" => {
                    let binding: RefBinding = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid ref binding JSON"))?;
                    hooks.push(HookSlot::Ref(binding.name.clone()));
                    refs.push(binding);
                    continue;
                }
                "meari_context" => {
                    let consumer: ContextConsumer = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid context consumer JSON"))?;
                    hooks.push(HookSlot::Context(consumer.binding.clone()));
                    contexts.push(consumer);
                    continue;
                }
                "meari_reducer" => {
                    let reducer: ReducerSpec = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid reducer spec JSON"))?;
                    reducers.push(reducer);
                    continue;
                }
                "meari_effect" => {
                    let effect: EffectNode = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid effect node JSON"))?;
                    hooks.push(HookSlot::Effect(effect.id.clone()));
                    effects.push(effect);
                    continue;
                }
                "meari_memo" => {
                    let memo: MemoSlot = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid memo slot JSON"))?;
                    hooks.push(HookSlot::Memo(memo.name.clone()));
                    memos.push(memo);
                    continue;
                }
                "meari_callback" => {
                    let cb: CallbackSlot = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid callback slot JSON"))?;
                    hooks.push(HookSlot::Callback(cb.name.clone()));
                    callbacks.push(cb);
                    continue;
                }
                "meari_custom_hook" => {
                    let hook: CustomHookDef = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid custom hook JSON"))?;
                    hooks.push(HookSlot::CustomHook(hook.name.clone()));
                    custom_hooks.push(hook);
                    continue;
                }
                "meari_forward_ref" => {
                    let fwd: ForwardRefHandle = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid forwardRef handle JSON"))?;
                    hooks.push(HookSlot::ForwardRef(fwd.ref_name.clone()));
                    forward_refs.push(fwd);
                    continue;
                }
                "meari_error_boundary" => {
                    let boundary: ErrorBoundarySpec = serde_json::from_str(&payload)
                        .map_err(|_| reader.err(statement, "invalid error boundary JSON"))?;
                    error_boundaries.push(boundary);
                    continue;
                }
                _ => {
                    return Err(reader.err(statement, "unknown meari hook metadata tag"));
                }
            }
        }
        if let Stmt::Expr(Expr::Call(call), Some(_)) = statement
            && call.attrs.is_empty()
            && call.args.len() == 1
            && matches!(&*call.func, Expr::Path(path) if path.attrs.is_empty() && path.qself.is_none() && path.path.is_ident("use_id"))
        {
            hooks.push(HookSlot::Id(reader.string(&call.args[0])?));
            continue;
        }
        let Stmt::Expr(Expr::Try(value), Some(_)) = statement else {
            return Err(reader.err(statement, "state_declaration(...)? statement required"));
        };
        let Expr::Call(call) = &*value.expr else {
            return Err(reader.err(statement, "state declaration call required"));
        };
        if !call.attrs.is_empty()
            || !value.attrs.is_empty()
            || call.args.len() != 4
            || !matches!(&*call.func, Expr::Path(path) if path.attrs.is_empty() && path.qself.is_none() && path.path.is_ident("state_declaration"))
            || !matches!(&call.args[0], Expr::Path(path) if path.attrs.is_empty() && path.qself.is_none() && path.path.is_ident("state"))
        {
            return Err(reader.err(
                statement,
                "canonical state_declaration(state, name, setter, initial_json)? required",
            ));
        }
        let initial = serde_json::from_str(&reader.string(&call.args[3])?)
            .map_err(|_| reader.err(statement, "invalid state initializer JSON"))?;
        let name = reader.string(&call.args[1])?;
        hooks.push(HookSlot::State(name.clone()));
        states.push(StateBinding {
            name,
            setter: reader.string(&call.args[2])?,
            initial,
            span: super::span(reader.source, syn::spanned::Spanned::span(statement)),
        });
    }
    let stateful = !states.is_empty() || !reducers.is_empty();
    let has_extended_hooks = !refs.is_empty()
        || !contexts.is_empty()
        || !effects.is_empty()
        || !memos.is_empty()
        || !callbacks.is_empty()
        || !custom_hooks.is_empty()
        || !forward_refs.is_empty();
    let keep_hook_order = has_extended_hooks
        || (!states.is_empty() && hooks.iter().any(|hook| matches!(hook, HookSlot::Id(_))));
    if !stateful {
        if !hooks.is_empty() && !has_extended_hooks {
            return Err(reader.err(
                tail,
                "explicit ID hook declarations require mixed state layout",
            ));
        }
        return Ok(ParsedBody {
            states,
            refs,
            contexts,
            reducers,
            effects,
            memos,
            callbacks,
            custom_hooks,
            forward_refs,
            error_boundaries,
            hook_order: if keep_hook_order { hooks } else { Vec::new() },
            expr: tail,
        });
    }
    let Expr::Call(call) = tail else {
        return Err(reader.err(tail, "stateful component must return Ok(node)"));
    };
    if !call.attrs.is_empty()
        || call.args.len() != 1
        || !matches!(&*call.func, Expr::Path(path) if path.attrs.is_empty() && path.qself.is_none() && path.path.is_ident("Ok"))
    {
        return Err(reader.err(tail, "stateful component must return Ok(node)"));
    }
    Ok(ParsedBody {
        states,
        refs,
        contexts,
        reducers,
        effects,
        memos,
        callbacks,
        custom_hooks,
        forward_refs,
        error_boundaries,
        hook_order: if keep_hook_order { hooks } else { Vec::new() },
        expr: &call.args[0],
    })
}
