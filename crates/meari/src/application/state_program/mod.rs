use super::component_state::{ComponentState, StateCommit};
use crate::domain::{
    Component, Node, NodeKind, Value,
    component_state::{InstanceHandle, InstanceKey, StateSchema, StateSlot, StateValue},
    effects::AsyncBoundaryState,
    input_event::InputStateBinding,
    interaction_events::{InteractiveEventBinding, InteractiveEventKind},
    state_program::{StateEvent, StateUpdate},
};
use std::collections::BTreeMap;
pub mod hooks_runtime;
mod input;
mod media;
pub use input::InputHandler;
mod reload;
pub use reload::{PreparedReplacement, ReloadDisposition, ReloadPolicy};
mod runtime_extras;
pub mod scheduler;

pub use hooks_runtime::{
    ERROR_BOUNDARY_ATTRIBUTE, ErrorBoundaryAttachment, FORWARD_REF_ATTRIBUTE, ForwardRefAttachment,
    HOOK_RUNTIME_ATTRIBUTE, HookRuntimeBundle, MEMO_BIND_ATTRIBUTE, MemoElementBindings, MemoExpr,
};
pub use scheduler::{DEFAULT_MAX_CYCLE_DEPTH, EffectLifecycleEvent, EffectScheduler};

#[derive(Clone)]
pub struct StateProgram {
    definition: Component,
    props: BTreeMap<String, Value>,
    state: ComponentState,
    owner: InstanceHandle,
    definition_revision: u64,
    scheduler: EffectScheduler,
    unmounted: bool,
}

#[derive(Clone)]
pub struct StateProjection {
    pub component: Component,
    pub events: BTreeMap<String, StateEvent>,
    pub inputs: BTreeMap<String, InputStateBinding>,
    pub callbacks: BTreeMap<String, crate::domain::host_callbacks::BoundCallback>,
    pub refs: BTreeMap<String, String>,
    pub interactive_events: BTreeMap<String, Vec<InteractiveEventBinding>>,
    pub interactive_state_events: BTreeMap<String, Vec<(InteractiveEventKind, StateEvent)>>,
    pub blur_events: BTreeMap<String, StateEvent>,
    pub blur_inputs: BTreeMap<String, InputStateBinding>,
    pub memo_values: BTreeMap<String, StateValue>,
    pub callback_generations: BTreeMap<String, u64>,
    pub forward_refs: BTreeMap<String, ForwardRefAttachment>,
    pub boundary_states: BTreeMap<String, AsyncBoundaryState>,
    pub effect_history: Vec<EffectLifecycleEvent>,
}

impl StateProgram {
    fn schema(definition: &Component) -> StateSchema {
        let repeat_sources = runtime_extras::repeat_state_sources(&definition.root);
        let mut slots: BTreeMap<String, StateSlot> = definition
            .states
            .iter()
            .map(|binding| {
                let initial = runtime_extras::schema_initial(
                    &binding.initial,
                    repeat_sources.contains(&binding.name),
                );
                (
                    binding.name.clone(),
                    StateSlot {
                        kind: initial.kind(),
                        initial,
                    },
                )
            })
            .collect();
        for reducer in &definition.reducers {
            let initial = runtime_extras::schema_initial(&reducer.initial, false);
            slots.insert(
                reducer.name.clone(),
                StateSlot {
                    kind: initial.kind(),
                    initial,
                },
            );
        }
        StateSchema {
            revision: "source-state-v1".into(),
            slots,
        }
    }

    pub fn mount(definition: Component, document: String, epoch: u64) -> Result<Self, String> {
        Self::mount_with_props(definition, BTreeMap::new(), document, epoch)
    }

    pub fn mount_with_props(
        definition: Component,
        props: BTreeMap<String, Value>,
        document: String,
        epoch: u64,
    ) -> Result<Self, String> {
        crate::domain::validation::validate(&definition).map_err(|error| error.message)?;
        let mut state = ComponentState::new(document, epoch)?;
        let schema = Self::schema(&definition);
        let owner = state.mount(
            None,
            InstanceKey::Position(0),
            definition.name.clone(),
            schema,
        )?;
        let mut program = Self {
            definition,
            props,
            state,
            owner,
            definition_revision: 1,
            scheduler: EffectScheduler::default(),
            unmounted: false,
        };
        let mut values = program.state.snapshot(&program.owner)?.values;
        let definition_ref = &program.definition;
        let state_ref = &mut program.state;
        let owner_ref = &program.owner;
        let props_ref = &program.props;
        program.scheduler.mount(
            definition_ref,
            &mut values,
            props_ref,
            |events, states_map| {
                apply_effect_events(definition_ref, state_ref, owner_ref, events, states_map)
            },
        )?;
        Ok(program)
    }

    pub fn scheduler(&self) -> &EffectScheduler {
        &self.scheduler
    }

    pub fn set_max_cycle_depth(&mut self, max_cycle_depth: usize) -> Result<(), String> {
        self.scheduler.set_max_cycle_depth(max_cycle_depth)
    }

    pub fn set_boundary_state(
        &mut self,
        id: &str,
        state: AsyncBoundaryState,
    ) -> Result<(), String> {
        self.scheduler.set_boundary_state(id, state)
    }

    pub fn unmount(&mut self) -> Result<(), String> {
        if self.unmounted {
            return Ok(());
        }
        let mut staged = self.clone();
        let mut values = staged.state.snapshot(&staged.owner)?.values;
        let definition_ref = &staged.definition;
        let state_ref = &mut staged.state;
        let owner_ref = &staged.owner;
        staged
            .scheduler
            .unmount(definition_ref, &mut values, |events, states_map| {
                apply_effect_events(definition_ref, state_ref, owner_ref, events, states_map)
            })?;
        staged.unmounted = true;
        *self = staged;
        Ok(())
    }

    pub fn snapshot(&self) -> Result<StateCommit, String> {
        self.state.snapshot(&self.owner)
    }

    pub fn dispatch(&mut self, event: &StateEvent) -> Result<StateProjection, String> {
        if self.unmounted {
            return Err("cannot dispatch onto an unmounted component".into());
        }
        let snapshot = self.snapshot()?;
        let action = resolve_event_action(&self.definition, event, &snapshot.values)?;
        let revision = snapshot.revision;
        let mut staged = self.clone();
        staged.state.dispatch(&staged.owner, revision, &[action])?;
        staged.run_commit_effects()?;
        let projection = staged.project()?;
        *self = staged;
        Ok(projection)
    }

    pub(super) fn run_commit_effects(&mut self) -> Result<(), String> {
        let mut values = self.state.snapshot(&self.owner)?.values;
        let definition_ref = &self.definition;
        let state_ref = &mut self.state;
        let owner_ref = &self.owner;
        let props_ref = &self.props;
        self.scheduler.commit(
            definition_ref,
            &mut values,
            props_ref,
            |events, states_map| {
                apply_effect_events(definition_ref, state_ref, owner_ref, events, states_map)
            },
        )
    }

    pub fn project(&self) -> Result<StateProjection, String> {
        let snapshot = self.snapshot()?;
        for value in snapshot.values.values() {
            if crate::domain::state_program::string_items(value).is_none()
                && !runtime_extras::is_object_array(value)
            {
                crate::domain::state_program::render_value(value)?;
            }
        }
        Self::project_with_scheduler(
            &self.definition,
            &snapshot.values,
            &self.scheduler,
            &self.props,
            false,
        )
    }

    pub(crate) fn project_with_scheduler(
        definition: &Component,
        values: &BTreeMap<String, StateValue>,
        scheduler: &EffectScheduler,
        _props: &BTreeMap<String, Value>,
        defer_hook_events: bool,
    ) -> Result<StateProjection, String> {
        let mut component = definition.clone();
        state_lists(&mut component, values)?;
        let memo_values = scheduler.memo_values();
        let callback_generations = scheduler.callback_generations();
        let boundary_states = scheduler.boundary_states();
        let effect_history = scheduler.history().to_vec();

        let mut events = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        let mut callbacks = BTreeMap::new();
        let mut refs = BTreeMap::new();
        let mut interactive_events = BTreeMap::new();
        let mut interactive_state_events = BTreeMap::new();
        let mut blur_events = BTreeMap::new();
        let mut blur_inputs = BTreeMap::new();
        let mut forward_refs = BTreeMap::new();

        let ctx = ProjectionVisitContext {
            values,
            memo_values: &memo_values,
            boundary_states: &boundary_states,
            defer_hook_events,
        };
        let mut out = ProjectionVisitOutput {
            events: &mut events,
            inputs: &mut inputs,
            callbacks: &mut callbacks,
            refs: &mut refs,
            interactive_events: &mut interactive_events,
            interactive_state_events: &mut interactive_state_events,
            blur_events: &mut blur_events,
            blur_inputs: &mut blur_inputs,
            forward_refs: &mut forward_refs,
        };
        visit_node(&mut component.root, "0".into(), &ctx, &mut out)?;
        component.states.clear();
        component.hook_order.clear();
        component.reducers.clear();
        component.effects.clear();
        component.memos.clear();
        component.callbacks.clear();
        component.custom_hooks.clear();
        component.forward_refs.clear();
        component.error_boundaries.clear();
        Ok(StateProjection {
            component,
            events,
            inputs,
            callbacks,
            refs,
            interactive_events,
            interactive_state_events,
            blur_events,
            blur_inputs,
            memo_values,
            callback_generations,
            forward_refs,
            boundary_states,
            effect_history,
        })
    }
}

struct ProjectionVisitContext<'a> {
    values: &'a BTreeMap<String, StateValue>,
    memo_values: &'a BTreeMap<String, StateValue>,
    boundary_states: &'a BTreeMap<String, AsyncBoundaryState>,
    defer_hook_events: bool,
}

struct ProjectionVisitOutput<'a> {
    events: &'a mut BTreeMap<String, StateEvent>,
    inputs: &'a mut BTreeMap<String, InputStateBinding>,
    callbacks: &'a mut BTreeMap<String, crate::domain::host_callbacks::BoundCallback>,
    refs: &'a mut BTreeMap<String, String>,
    interactive_events: &'a mut BTreeMap<String, Vec<InteractiveEventBinding>>,
    interactive_state_events: &'a mut BTreeMap<String, Vec<(InteractiveEventKind, StateEvent)>>,
    blur_events: &'a mut BTreeMap<String, StateEvent>,
    blur_inputs: &'a mut BTreeMap<String, InputStateBinding>,
    forward_refs: &'a mut BTreeMap<String, ForwardRefAttachment>,
}

fn visit_node(
    node: &mut Node,
    path: String,
    ctx: &ProjectionVisitContext<'_>,
    out: &mut ProjectionVisitOutput<'_>,
) -> Result<(), String> {
    let resolve = |value: &mut Value| -> Result<(), String> {
        if let Value::State(name) = value {
            *value = crate::domain::state_program::render_value(
                ctx.values.get(name).ok_or(
                    "state slot is not a scalar projection; structured reads require a field expression",
                )?,
            )?;
        } else if let Value::Predicate(expression) = value {
            *value = Value::Bool(
                expression
                    .evaluate_with_states(&BTreeMap::new(), ctx.values)
                    .map_err(|error| error.message)?,
            );
        }
        Ok(())
    };
    match &mut node.kind {
        NodeKind::Text(value) => {
            resolve(value)?;
            if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) = value {
                for (index, child) in nodes.iter_mut().enumerate() {
                    visit_node(child, format!("{path}/slot/{index}"), ctx, out)?;
                }
            }
        }
        NodeKind::Element {
            tag,
            attributes,
            children,
        } => {
            if tag == "ErrorBoundary" {
                runtime_extras::project_error_boundary(
                    tag,
                    attributes,
                    children,
                    ctx.boundary_states,
                )?;
            }
            for attribute in attributes.iter() {
                if let Value::Event(event) = &attribute.value {
                    out.events.insert(
                        path.clone(),
                        if ctx.defer_hook_events {
                            event.clone()
                        } else {
                            event.capture(ctx.values)?
                        },
                    );
                }
                if let Value::Input(binding) = &attribute.value {
                    out.inputs.insert(path.clone(), binding.clone());
                }
                if let Value::BoundCallback(binding) = &attribute.value {
                    binding.validate()?;
                    let key = if attribute.name == "onValueCommit" {
                        super::host_callbacks::DocumentCallbacks::value_commit_key(&path)
                    } else {
                        path.clone()
                    };
                    out.callbacks.insert(key, binding.clone());
                }
            }
            attributes.retain(|attribute| {
                !matches!(
                    attribute.value,
                    Value::Event(_) | Value::Input(_) | Value::BoundCallback(_)
                )
            });
            runtime_extras::project_element_carriers(
                &path,
                attributes,
                ctx.values,
                ctx.defer_hook_events,
                &mut runtime_extras::ProjectionCarriers {
                    events: out.events,
                    refs: out.refs,
                    interactive_events: out.interactive_events,
                    interactive_state_events: out.interactive_state_events,
                    blur_events: out.blur_events,
                    blur_inputs: out.blur_inputs,
                },
            )?;
            runtime_extras::project_hook_carriers(
                &path,
                attributes,
                children,
                ctx.memo_values,
                out.refs,
                out.forward_refs,
            )?;
            for attribute in attributes {
                resolve(&mut attribute.value)?;
                if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) =
                    &mut attribute.value
                {
                    for (index, child) in nodes.iter_mut().enumerate() {
                        visit_node(
                            child,
                            format!("{path}/slot:{}/{index}", attribute.name),
                            ctx,
                            out,
                        )?;
                    }
                }
            }
            for (index, child) in children.iter_mut().enumerate() {
                visit_node(child, format!("{path}/{index}"), ctx, out)?;
            }
        }
    }
    Ok(())
}

fn resolve_event_action(
    definition: &Component,
    event: &StateEvent,
    values: &BTreeMap<String, StateValue>,
) -> Result<crate::domain::component_state::StateAction, String> {
    if let StateUpdate::DispatchPayload(payload) = &event.update {
        runtime_extras::dispatch_reducer_payload(
            &event.setter,
            payload,
            &definition.reducers,
            values,
        )
    } else {
        event.dispatch_action(&definition.states, values)
    }
}

fn apply_effect_events(
    definition: &Component,
    state: &mut ComponentState,
    owner: &InstanceHandle,
    events: &[StateEvent],
    states_map: &mut BTreeMap<String, StateValue>,
) -> Result<bool, String> {
    let mut actions = Vec::with_capacity(events.len());
    let mut working = states_map.clone();
    for event in events {
        let action = resolve_event_action(definition, event, &working)?;
        let snapshot_commit = state.snapshot(owner)?;
        let mut staged_state = state.clone();
        let next_commit = staged_state.dispatch(
            owner,
            snapshot_commit.revision,
            std::slice::from_ref(&action),
        )?;
        working = next_commit.values;
        actions.push(action);
    }
    if actions.is_empty() {
        return Ok(false);
    }
    let revision = state.snapshot(owner)?.revision;
    let commit = state.dispatch(owner, revision, &actions)?;
    *states_map = commit.values;
    Ok(commit.changed)
}

/// Bind state-driven `.map` sources to the current string or object items, then expand them with
/// the same keyed identities as prop-driven lists, before events and reads inside are projected.
fn state_lists(
    component: &mut Component,
    values: &BTreeMap<String, StateValue>,
) -> Result<(), String> {
    fn visit(
        node: &mut Node,
        path: String,
        values: &BTreeMap<String, StateValue>,
        found: &mut bool,
        raw_items: &mut BTreeMap<String, Vec<BTreeMap<String, StateValue>>>,
    ) -> Result<(), String> {
        match &mut node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => {
                if let Value::State(name) = &repeat.source {
                    let state_val = values.get(name).ok_or("repeat state source is missing")?;
                    if let Some(items) = crate::domain::state_program::string_items(state_val) {
                        repeat.source =
                            Value::Array(crate::domain::array_value::ArrayValue::strings(items));
                        *found = true;
                    } else if let Some((array, raw)) = runtime_extras::object_array_items(state_val)
                    {
                        repeat.source = Value::Array(array);
                        raw_items.insert(path.clone(), raw);
                        *found = true;
                    } else {
                        return Err(
                            "repeat state source requires a string or object array projection"
                                .into(),
                        );
                    }
                }
                visit(&mut repeat.template, path, values, found, raw_items)
            }
            NodeKind::Text(Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(
                nodes,
            ))) => {
                for (index, child) in nodes.iter_mut().enumerate() {
                    visit(
                        child,
                        format!("{path}/slot/{index}"),
                        values,
                        found,
                        raw_items,
                    )?;
                }
                Ok(())
            }
            NodeKind::Text(_) => Ok(()),
            NodeKind::Element { children, .. } => {
                for (index, child) in children.iter_mut().enumerate() {
                    visit(child, format!("{path}/{index}"), values, found, raw_items)?;
                }
                Ok(())
            }
        }
    }
    let mut found = false;
    let mut raw_items = BTreeMap::new();
    visit(
        &mut component.root,
        "0".into(),
        values,
        &mut found,
        &mut raw_items,
    )?;
    if found {
        super::repeat::expand_with_raw_items(component, None, &raw_items)?;
    }
    Ok(())
}
