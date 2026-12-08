//! Runtime `useEffect` dependency-tracking and cleanup scheduler for `WebDocument`.
use crate::domain::{
    Value,
    component_state::StateValue,
    state::effects::{EffectCleanupKind, EffectDependency, EffectNode},
};
use std::collections::BTreeMap;

const MAX_CYCLE_DEPTH: usize = 32;
const MAX_EFFECTS: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
enum DepSnapshot {
    Prop(String, Option<String>),
    State(String, Option<String>),
    Context(String, Option<String>),
    Ref(String, Option<String>),
}

#[derive(Clone, Debug)]
struct EffectRecord {
    mount_only: bool,
    last_deps: Option<Vec<DepSnapshot>>,
    active_cleanup: Option<EffectCleanupKind>,
    run_count: u64,
    cleanup_count: u64,
}

#[derive(Default)]
pub(super) struct EffectScheduler {
    order: Vec<String>,
    records: BTreeMap<String, EffectRecord>,
    cleanup_log: Vec<(String, EffectCleanupKind)>,
    cycle_depth: usize,
}

impl EffectScheduler {
    pub fn mount(
        &mut self,
        effects: &[EffectNode],
        props: &BTreeMap<String, Value>,
        state: &BTreeMap<String, StateValue>,
        contexts: &BTreeMap<String, Value>,
        refs: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String> {
        if effects.len() > MAX_EFFECTS {
            return Err("Web effect count exceeds budget".into());
        }
        self.order.clear();
        self.records.clear();
        let mut ran = Vec::with_capacity(effects.len());
        for effect in effects {
            let deps = snapshot_deps(&effect.dependencies, props, state, contexts, refs);
            let active_cleanup = (!matches!(effect.cleanup, EffectCleanupKind::None))
                .then(|| effect.cleanup.clone());
            self.order.push(effect.id.clone());
            self.records.insert(
                effect.id.clone(),
                EffectRecord {
                    mount_only: effect.mount_only,
                    last_deps: Some(deps),
                    active_cleanup,
                    run_count: 1,
                    cleanup_count: 0,
                },
            );
            ran.push(effect.id.clone());
        }
        Ok(ran)
    }

    pub fn commit(
        &mut self,
        effects: &[EffectNode],
        props: &BTreeMap<String, Value>,
        state: &BTreeMap<String, StateValue>,
        contexts: &BTreeMap<String, Value>,
        refs: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String> {
        self.cycle_depth = self.cycle_depth.saturating_add(1);
        if self.cycle_depth > MAX_CYCLE_DEPTH {
            self.cycle_depth = 0;
            return Err("Web useEffect cycle depth exceeded limit".into());
        }
        let result = self.commit_inner(effects, props, state, contexts, refs);
        self.cycle_depth = self.cycle_depth.saturating_sub(1);
        result
    }

    fn commit_inner(
        &mut self,
        effects: &[EffectNode],
        props: &BTreeMap<String, Value>,
        state: &BTreeMap<String, StateValue>,
        contexts: &BTreeMap<String, Value>,
        refs: &BTreeMap<String, String>,
    ) -> Result<Vec<String>, String> {
        if effects.len() > MAX_EFFECTS {
            return Err("Web effect count exceeds budget".into());
        }
        let mut ran = Vec::new();
        for effect in effects {
            let next_deps = snapshot_deps(&effect.dependencies, props, state, contexts, refs);
            let record = self
                .records
                .entry(effect.id.clone())
                .or_insert_with(|| EffectRecord {
                    mount_only: effect.mount_only,
                    last_deps: None,
                    active_cleanup: None,
                    run_count: 0,
                    cleanup_count: 0,
                });
            if !self.order.contains(&effect.id) {
                self.order.push(effect.id.clone());
            }
            if record.mount_only && record.run_count > 0 {
                continue;
            }
            let changed = record
                .last_deps
                .as_ref()
                .is_none_or(|prev| *prev != next_deps);
            if !changed {
                continue;
            }
            // Execute prior cleanup before re-running the effect.
            if let Some(cleanup) = record.active_cleanup.take() {
                record.cleanup_count = record.cleanup_count.saturating_add(1);
                self.cleanup_log.push((effect.id.clone(), cleanup));
            }
            record.last_deps = Some(next_deps);
            record.active_cleanup = (!matches!(effect.cleanup, EffectCleanupKind::None))
                .then(|| effect.cleanup.clone());
            record.run_count = record.run_count.saturating_add(1);
            ran.push(effect.id.clone());
        }
        Ok(ran)
    }

    pub fn unmount(&mut self) {
        let ids: Vec<String> = self.order.iter().rev().cloned().collect();
        for id in ids {
            if let Some(record) = self.records.get_mut(&id)
                && let Some(cleanup) = record.active_cleanup.take()
            {
                record.cleanup_count = record.cleanup_count.saturating_add(1);
                self.cleanup_log.push((id, cleanup));
            }
        }
    }

    pub fn run_count(&self, id: &str) -> Option<u64> {
        self.records.get(id).map(|record| record.run_count)
    }

    pub fn cleanup_count(&self, id: &str) -> Option<u64> {
        self.records.get(id).map(|record| record.cleanup_count)
    }

    pub fn cleanup_log(&self) -> &[(String, EffectCleanupKind)] {
        &self.cleanup_log
    }
}

fn snapshot_deps(
    dependencies: &[EffectDependency],
    props: &BTreeMap<String, Value>,
    state: &BTreeMap<String, StateValue>,
    contexts: &BTreeMap<String, Value>,
    refs: &BTreeMap<String, String>,
) -> Vec<DepSnapshot> {
    dependencies
        .iter()
        .map(|dep| match dep {
            EffectDependency::Prop(name) => DepSnapshot::Prop(
                name.clone(),
                props.get(name).and_then(|v| serde_json::to_string(v).ok()),
            ),
            EffectDependency::State(name) => DepSnapshot::State(
                name.clone(),
                state.get(name).and_then(|v| serde_json::to_string(v).ok()),
            ),
            EffectDependency::Context(name) => DepSnapshot::Context(
                name.clone(),
                contexts
                    .get(name)
                    .and_then(|v| serde_json::to_string(v).ok()),
            ),
            EffectDependency::Ref(name) => DepSnapshot::Ref(name.clone(), refs.get(name).cloned()),
        })
        .collect()
}
