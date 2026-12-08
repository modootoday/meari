//! Deterministic runtime scheduler for `useEffect`, `useMemo`, `useCallback`, and boundaries.
use super::hooks_runtime::{
    EffectRuntimeSpec, ErrorBoundaryAttachment, HookRuntimeBundle, MemoRuntimeSpec,
    collect_error_boundaries, parse_boundary_state,
};
use crate::domain::{
    Component, Value,
    component_state::StateValue,
    effects::{AsyncBoundaryState, EffectCleanupKind, EffectDependency},
    state_program::StateEvent,
};
use std::collections::BTreeMap;

pub const DEFAULT_MAX_CYCLE_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencySnapshot {
    Prop(Option<Value>),
    State(Option<StateValue>),
    Context(Option<String>),
    Ref(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EffectLifecycleEvent {
    Mount(String),
    Run(String),
    Cleanup(String, EffectCleanupKind),
    Unmount(String, EffectCleanupKind),
}

#[derive(Clone, Debug)]
struct EffectSlotRuntime {
    mounted: bool,
    last_deps: Option<Vec<DependencySnapshot>>,
    cleanup: EffectCleanupKind,
    cleanup_actions: Vec<StateEvent>,
}

#[derive(Clone, Debug)]
struct MemoSlotRuntime {
    last_deps: Option<Vec<DependencySnapshot>>,
    value: StateValue,
    recomputes: u64,
}

#[derive(Clone, Debug)]
struct CallbackSlotRuntime {
    last_deps: Option<Vec<DependencySnapshot>>,
    generation: u64,
}

#[derive(Clone, Debug)]
struct BoundarySlotRuntime {
    state: AsyncBoundaryState,
    last_bound_state: AsyncBoundaryState,
    last_reset_keys: Option<Vec<DependencySnapshot>>,
    attachment: ErrorBoundaryAttachment,
}

/// Deterministic scheduler managing effects, cleanups, cycle depth, memo/callback caches, and boundaries.
#[derive(Clone, Debug)]
pub struct EffectScheduler {
    max_cycle_depth: usize,
    bundle: HookRuntimeBundle,
    effects: BTreeMap<String, EffectSlotRuntime>,
    memos: BTreeMap<String, MemoSlotRuntime>,
    callbacks: BTreeMap<String, CallbackSlotRuntime>,
    boundaries: BTreeMap<String, BoundarySlotRuntime>,
    history: Vec<EffectLifecycleEvent>,
}

impl Default for EffectScheduler {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_CYCLE_DEPTH)
    }
}

impl EffectScheduler {
    pub fn new(max_cycle_depth: usize) -> Self {
        Self {
            max_cycle_depth: max_cycle_depth.max(1),
            bundle: HookRuntimeBundle::default(),
            effects: BTreeMap::new(),
            memos: BTreeMap::new(),
            callbacks: BTreeMap::new(),
            boundaries: BTreeMap::new(),
            history: Vec::new(),
        }
    }

    pub fn max_cycle_depth(&self) -> usize {
        self.max_cycle_depth
    }

    pub fn set_max_cycle_depth(&mut self, max_cycle_depth: usize) -> Result<(), String> {
        if max_cycle_depth == 0 {
            return Err("max_cycle_depth must be positive".into());
        }
        self.max_cycle_depth = max_cycle_depth;
        Ok(())
    }

    pub fn history(&self) -> &[EffectLifecycleEvent] {
        &self.history
    }

    pub fn memo_values(&self) -> BTreeMap<String, StateValue> {
        self.memos
            .iter()
            .map(|(name, slot)| (name.clone(), slot.value.clone()))
            .collect()
    }

    pub fn memo_recomputes(&self, name: &str) -> Option<u64> {
        self.memos.get(name).map(|slot| slot.recomputes)
    }

    pub fn callback_generation(&self, name: &str) -> Option<u64> {
        self.callbacks.get(name).map(|slot| slot.generation)
    }

    pub fn callback_generations(&self) -> BTreeMap<String, u64> {
        self.callbacks
            .iter()
            .map(|(name, slot)| (name.clone(), slot.generation))
            .collect()
    }

    pub fn boundary_states(&self) -> BTreeMap<String, AsyncBoundaryState> {
        self.boundaries
            .iter()
            .map(|(id, slot)| (id.clone(), slot.state))
            .collect()
    }

    pub fn set_boundary_state(
        &mut self,
        id: &str,
        state: AsyncBoundaryState,
    ) -> Result<(), String> {
        let entry = self
            .boundaries
            .get_mut(id)
            .ok_or_else(|| format!("unknown error boundary: {id}"))?;
        entry.state = state;
        Ok(())
    }

    pub fn mount<F>(
        &mut self,
        component: &Component,
        states: &mut BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
        mut apply_events: F,
    ) -> Result<(), String>
    where
        F: FnMut(&[StateEvent], &mut BTreeMap<String, StateValue>) -> Result<bool, String>,
    {
        self.bundle = HookRuntimeBundle::from_root(&component.root)?;
        self.effects.clear();
        self.memos.clear();
        self.callbacks.clear();
        self.boundaries.clear();

        let attachments = collect_error_boundaries(&component.root)?;
        for spec in &component.error_boundaries {
            let attachment = attachments
                .iter()
                .find(|att| att.id == spec.id)
                .cloned()
                .unwrap_or_else(|| ErrorBoundaryAttachment {
                    id: spec.id.clone(),
                    initial_state: AsyncBoundaryState::Idle,
                    state_slot: None,
                    prop_name: None,
                    fallback_node: spec.fallback_node.clone(),
                    reset_keys: spec.reset_keys.clone(),
                });
            let initial_state = resolve_boundary_state(&attachment, states, props)?;
            let reset_snap = snapshot_deps(
                &attachment.reset_keys,
                component,
                states,
                &BTreeMap::new(),
                props,
            );
            self.boundaries.insert(
                spec.id.clone(),
                BoundarySlotRuntime {
                    state: initial_state,
                    last_bound_state: initial_state,
                    last_reset_keys: Some(reset_snap),
                    attachment,
                },
            );
        }

        self.refresh_memos_and_callbacks(component, states, props)?;

        let mut mutated = false;
        for effect in &component.effects {
            let spec = self.effect_spec(&effect.id).cloned();
            let memo_map = self.memo_values();
            let snap = snapshot_deps(&effect.dependencies, component, states, &memo_map, props);
            self.history
                .push(EffectLifecycleEvent::Mount(effect.id.clone()));
            self.history
                .push(EffectLifecycleEvent::Run(effect.id.clone()));
            let cleanup_actions = spec
                .as_ref()
                .map(|s| s.cleanup_actions.clone())
                .unwrap_or_default();
            self.effects.insert(
                effect.id.clone(),
                EffectSlotRuntime {
                    mounted: true,
                    last_deps: Some(snap),
                    cleanup: effect.cleanup.clone(),
                    cleanup_actions,
                },
            );
            if let Some(spec) = spec
                && !spec.folded_at_parse
                && !spec.actions.is_empty()
                && apply_events(&spec.actions, states)?
            {
                mutated = true;
            }
        }

        if mutated {
            self.run_commit_loop(component, states, props, apply_events, 1)?;
        }
        Ok(())
    }

    pub fn commit<F>(
        &mut self,
        component: &Component,
        states: &mut BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
        apply_events: F,
    ) -> Result<(), String>
    where
        F: FnMut(&[StateEvent], &mut BTreeMap<String, StateValue>) -> Result<bool, String>,
    {
        self.update_boundaries(component, states, props)?;
        self.run_commit_loop(component, states, props, apply_events, 0)
    }

    pub fn unmount<F>(
        &mut self,
        component: &Component,
        states: &mut BTreeMap<String, StateValue>,
        mut apply_events: F,
    ) -> Result<(), String>
    where
        F: FnMut(&[StateEvent], &mut BTreeMap<String, StateValue>) -> Result<bool, String>,
    {
        for effect in component.effects.iter().rev() {
            if let Some(slot) = self.effects.get_mut(&effect.id)
                && slot.mounted
            {
                slot.mounted = false;
                if slot.cleanup != EffectCleanupKind::None || !slot.cleanup_actions.is_empty() {
                    self.history.push(EffectLifecycleEvent::Unmount(
                        effect.id.clone(),
                        slot.cleanup.clone(),
                    ));
                    if !slot.cleanup_actions.is_empty() {
                        let actions = slot.cleanup_actions.clone();
                        apply_events(&actions, states)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn run_commit_loop<F>(
        &mut self,
        component: &Component,
        states: &mut BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
        mut apply_events: F,
        initial_depth: usize,
    ) -> Result<(), String>
    where
        F: FnMut(&[StateEvent], &mut BTreeMap<String, StateValue>) -> Result<bool, String>,
    {
        let mut depth = initial_depth;
        loop {
            self.refresh_memos_and_callbacks(component, states, props)?;
            self.update_boundaries(component, states, props)?;
            let mut mutated = false;
            for effect in &component.effects {
                if effect.mount_only {
                    continue;
                }
                let memo_map = self.memo_values();
                let next_deps =
                    snapshot_deps(&effect.dependencies, component, states, &memo_map, props);
                let changed = self
                    .effects
                    .get(&effect.id)
                    .is_none_or(|slot| slot.last_deps.as_ref() != Some(&next_deps));
                if !changed {
                    continue;
                }
                if let Some(slot) = self.effects.get(&effect.id)
                    && slot.mounted
                    && (slot.cleanup != EffectCleanupKind::None || !slot.cleanup_actions.is_empty())
                {
                    let cleanup_kind = slot.cleanup.clone();
                    let cleanup_actions = slot.cleanup_actions.clone();
                    self.history.push(EffectLifecycleEvent::Cleanup(
                        effect.id.clone(),
                        cleanup_kind,
                    ));
                    if !cleanup_actions.is_empty() && apply_events(&cleanup_actions, states)? {
                        mutated = true;
                    }
                }
                self.history
                    .push(EffectLifecycleEvent::Run(effect.id.clone()));
                if let Some(slot) = self.effects.get_mut(&effect.id) {
                    slot.last_deps = Some(next_deps);
                }
                if let Some(spec) = self.effect_spec(&effect.id).cloned()
                    && !spec.actions.is_empty()
                    && apply_events(&spec.actions, states)?
                {
                    mutated = true;
                }
            }
            if !mutated {
                break;
            }
            depth += 1;
            if depth >= self.max_cycle_depth {
                return Err(format!(
                    "effect scheduler exceeded max_cycle_depth ({})",
                    self.max_cycle_depth
                ));
            }
        }
        self.refresh_memos_and_callbacks(component, states, props)?;
        self.update_boundaries(component, states, props)?;
        Ok(())
    }

    fn refresh_memos_and_callbacks(
        &mut self,
        component: &Component,
        states: &BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
    ) -> Result<(), String> {
        for memo in &component.memos {
            let current_memos = self.memo_values();
            let next_deps =
                snapshot_deps(&memo.dependencies, component, states, &current_memos, props);
            let needs_eval = self
                .memos
                .get(&memo.name)
                .is_none_or(|entry| entry.last_deps.as_ref() != Some(&next_deps));
            if needs_eval {
                let value = if let Some(spec) = self.memo_spec(&memo.name) {
                    spec.expression.evaluate(states, &current_memos, props)?
                } else {
                    StateValue::String(String::new())
                };
                let entry = self
                    .memos
                    .entry(memo.name.clone())
                    .or_insert(MemoSlotRuntime {
                        last_deps: None,
                        value: value.clone(),
                        recomputes: 0,
                    });
                entry.last_deps = Some(next_deps);
                entry.value = value;
                entry.recomputes += 1;
            }
        }
        let current_memos = self.memo_values();
        for cb in &component.callbacks {
            let next_deps =
                snapshot_deps(&cb.dependencies, component, states, &current_memos, props);
            let needs_bump = self
                .callbacks
                .get(&cb.name)
                .is_none_or(|entry| entry.last_deps.as_ref() != Some(&next_deps));
            if needs_bump {
                let entry = self
                    .callbacks
                    .entry(cb.name.clone())
                    .or_insert(CallbackSlotRuntime {
                        last_deps: None,
                        generation: 0,
                    });
                entry.last_deps = Some(next_deps);
                entry.generation += 1;
            }
        }
        Ok(())
    }

    fn update_boundaries(
        &mut self,
        component: &Component,
        states: &BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
    ) -> Result<(), String> {
        let memo_map = self.memo_values();
        for slot in self.boundaries.values_mut() {
            let next_reset = snapshot_deps(
                &slot.attachment.reset_keys,
                component,
                states,
                &memo_map,
                props,
            );
            let reset_changed = slot.last_reset_keys.as_ref() != Some(&next_reset);
            if reset_changed {
                slot.last_reset_keys = Some(next_reset);
                if slot.state == AsyncBoundaryState::Failed {
                    slot.state = AsyncBoundaryState::Idle;
                }
            }
            if slot.attachment.state_slot.is_some() || slot.attachment.prop_name.is_some() {
                let bound = resolve_boundary_state(&slot.attachment, states, props)?;
                if bound != slot.last_bound_state {
                    slot.last_bound_state = bound;
                    slot.state = bound;
                }
            }
        }
        Ok(())
    }

    fn effect_spec(&self, id: &str) -> Option<&EffectRuntimeSpec> {
        self.bundle.effects.iter().find(|spec| spec.id == id)
    }

    fn memo_spec(&self, name: &str) -> Option<&MemoRuntimeSpec> {
        self.bundle.memos.iter().find(|spec| spec.name == name)
    }
}

fn resolve_boundary_state(
    attachment: &ErrorBoundaryAttachment,
    states: &BTreeMap<String, StateValue>,
    props: &BTreeMap<String, Value>,
) -> Result<AsyncBoundaryState, String> {
    if let Some(slot) = &attachment.state_slot
        && let Some(StateValue::String(raw)) = states.get(slot)
    {
        return parse_boundary_state(raw);
    }
    if let Some(prop) = &attachment.prop_name
        && let Some(Value::String(raw)) = props.get(prop)
    {
        return parse_boundary_state(raw);
    }
    Ok(attachment.initial_state)
}

fn snapshot_deps(
    deps: &[EffectDependency],
    component: &Component,
    states: &BTreeMap<String, StateValue>,
    memos: &BTreeMap<String, StateValue>,
    props: &BTreeMap<String, Value>,
) -> Vec<DependencySnapshot> {
    deps.iter()
        .map(|dep| match dep {
            EffectDependency::Prop(name) => DependencySnapshot::Prop(props.get(name).cloned()),
            EffectDependency::State(name) => DependencySnapshot::State(
                states
                    .get(name)
                    .cloned()
                    .or_else(|| memos.get(name).cloned()),
            ),
            EffectDependency::Context(name) => DependencySnapshot::Context(
                component
                    .contexts
                    .iter()
                    .find(|c| c.binding == *name)
                    .map(|c| c.context.clone()),
            ),
            EffectDependency::Ref(name) => DependencySnapshot::Ref(
                component
                    .refs
                    .iter()
                    .find(|r| r.name == *name)
                    .map(|r| r.name.clone()),
            ),
        })
        .collect()
}
