use super::component_state::{ComponentState, StateCommit};
use crate::domain::{
    Component, Node, NodeKind, Value,
    component_state::{InstanceHandle, InstanceKey, StateSchema, StateSlot, StateValue},
    input_event::InputStateBinding,
    interaction_events::{InteractiveEventBinding, InteractiveEventKind},
    state_program::{StateEvent, StateUpdate},
};
use std::collections::BTreeMap;
mod input;
mod media;
pub use input::InputHandler;
mod reload;
pub use reload::{PreparedReplacement, ReloadDisposition, ReloadPolicy};
mod runtime_extras;

#[derive(Clone)]
pub struct StateProgram {
    definition: Component,
    state: ComponentState,
    owner: InstanceHandle,
    definition_revision: u64,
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
        crate::domain::validation::validate(&definition).map_err(|error| error.message)?;
        let mut state = ComponentState::new(document, epoch)?;
        let schema = Self::schema(&definition);
        let owner = state.mount(
            None,
            InstanceKey::Position(0),
            definition.name.clone(),
            schema,
        )?;
        Ok(Self {
            definition,
            state,
            owner,
            definition_revision: 1,
        })
    }

    pub fn snapshot(&self) -> Result<StateCommit, String> {
        self.state.snapshot(&self.owner)
    }

    pub fn dispatch(&mut self, event: &StateEvent) -> Result<StateProjection, String> {
        let snapshot = self.snapshot()?;
        let action = if let StateUpdate::DispatchPayload(payload) = &event.update {
            runtime_extras::dispatch_reducer_payload(
                &event.setter,
                payload,
                &self.definition.reducers,
                &snapshot.values,
            )?
        } else {
            event.dispatch_action(&self.definition.states, &snapshot.values)?
        };
        let revision = snapshot.revision;
        let mut staged = self.clone();
        staged.state.dispatch(&staged.owner, revision, &[action])?;
        let projection = staged.project()?;
        *self = staged;
        Ok(projection)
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
        Self::project_bindings(&self.definition, &snapshot.values, false)
    }

    pub(crate) fn project_bindings(
        definition: &Component,
        values: &BTreeMap<String, StateValue>,
        defer_hook_events: bool,
    ) -> Result<StateProjection, String> {
        let mut component = definition.clone();
        state_lists(&mut component, values)?;
        let mut events = BTreeMap::new();
        let mut inputs = BTreeMap::new();
        let mut callbacks = BTreeMap::new();
        let mut refs = BTreeMap::new();
        let mut interactive_events = BTreeMap::new();
        let mut interactive_state_events = BTreeMap::new();
        let mut blur_events = BTreeMap::new();
        let mut blur_inputs = BTreeMap::new();

        #[allow(clippy::too_many_arguments)]
        fn visit(
            node: &mut Node,
            path: String,
            values: &BTreeMap<String, StateValue>,
            defer_hook_events: bool,
            events: &mut BTreeMap<String, StateEvent>,
            inputs: &mut BTreeMap<String, InputStateBinding>,
            callbacks: &mut BTreeMap<String, crate::domain::host_callbacks::BoundCallback>,
            refs: &mut BTreeMap<String, String>,
            interactive_events: &mut BTreeMap<String, Vec<InteractiveEventBinding>>,
            interactive_state_events: &mut BTreeMap<
                String,
                Vec<(InteractiveEventKind, StateEvent)>,
            >,
            blur_events: &mut BTreeMap<String, StateEvent>,
            blur_inputs: &mut BTreeMap<String, InputStateBinding>,
        ) -> Result<(), String> {
            let resolve = |value: &mut Value| -> Result<(), String> {
                if let Value::State(name) = value {
                    *value = crate::domain::state_program::render_value(values.get(name).ok_or(
                        "state slot is not a scalar projection; structured reads require a field expression",
                    )?)?;
                } else if let Value::Predicate(expression) = value {
                    *value = Value::Bool(
                        expression
                            .evaluate_with_states(&BTreeMap::new(), values)
                            .map_err(|error| error.message)?,
                    );
                }
                Ok(())
            };
            match &mut node.kind {
                NodeKind::Text(value) => {
                    resolve(value)?;
                    if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(nodes)) =
                        value
                    {
                        for (index, child) in nodes.iter_mut().enumerate() {
                            visit(
                                child,
                                format!("{path}/slot/{index}"),
                                values,
                                defer_hook_events,
                                events,
                                inputs,
                                callbacks,
                                refs,
                                interactive_events,
                                interactive_state_events,
                                blur_events,
                                blur_inputs,
                            )?;
                        }
                    }
                }
                NodeKind::Element {
                    attributes,
                    children,
                    ..
                } => {
                    for attribute in attributes.iter() {
                        if let Value::Event(event) = &attribute.value {
                            events.insert(
                                path.clone(),
                                if defer_hook_events {
                                    event.clone()
                                } else {
                                    event.capture(values)?
                                },
                            );
                        }
                        if let Value::Input(binding) = &attribute.value {
                            inputs.insert(path.clone(), binding.clone());
                        }
                        if let Value::BoundCallback(binding) = &attribute.value {
                            binding.validate()?;
                            let key = if attribute.name == "onValueCommit" {
                                super::host_callbacks::DocumentCallbacks::value_commit_key(&path)
                            } else {
                                path.clone()
                            };
                            callbacks.insert(key, binding.clone());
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
                        values,
                        defer_hook_events,
                        &mut runtime_extras::ProjectionCarriers {
                            events,
                            refs,
                            interactive_events,
                            interactive_state_events,
                            blur_events,
                            blur_inputs,
                        },
                    )?;
                    for attribute in attributes {
                        resolve(&mut attribute.value)?;
                        if let Value::NodeSlot(crate::domain::node_slots::NodeSlot::Content(
                            nodes,
                        )) = &mut attribute.value
                        {
                            for (index, child) in nodes.iter_mut().enumerate() {
                                visit(
                                    child,
                                    format!("{path}/slot:{}/{index}", attribute.name),
                                    values,
                                    defer_hook_events,
                                    events,
                                    inputs,
                                    callbacks,
                                    refs,
                                    interactive_events,
                                    interactive_state_events,
                                    blur_events,
                                    blur_inputs,
                                )?;
                            }
                        }
                    }
                    for (index, child) in children.iter_mut().enumerate() {
                        visit(
                            child,
                            format!("{path}/{index}"),
                            values,
                            defer_hook_events,
                            events,
                            inputs,
                            callbacks,
                            refs,
                            interactive_events,
                            interactive_state_events,
                            blur_events,
                            blur_inputs,
                        )?;
                    }
                }
            }
            Ok(())
        }
        visit(
            &mut component.root,
            "0".into(),
            values,
            defer_hook_events,
            &mut events,
            &mut inputs,
            &mut callbacks,
            &mut refs,
            &mut interactive_events,
            &mut interactive_state_events,
            &mut blur_events,
            &mut blur_inputs,
        )?;
        component.states.clear();
        component.hook_order.clear();
        component.reducers.clear();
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
        })
    }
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
