//! Runtime React hook scheduler, memoization, forwardRef, and boundary contracts.
use super::super::Span;
use super::hooks::HookSlot;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Declarative dependency tracked by runtime `useEffect`, `useMemo`, `useCallback`, or boundary reset keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum EffectDependency {
    Prop(String),
    State(String),
    Context(String),
    Ref(String),
}

impl EffectDependency {
    pub fn name(&self) -> &str {
        match self {
            Self::Prop(name) | Self::State(name) | Self::Context(name) | Self::Ref(name) => name,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(self.name()) {
            return Err("effect dependency requires a valid identifier".into());
        }
        Ok(())
    }
}

/// Declarative cleanup action executed before effect re-run or component unmount.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "target", rename_all = "snake_case")]
pub enum EffectCleanupKind {
    #[default]
    None,
    Callback(String),
    Subscription(String),
    Timer(String),
}

impl EffectCleanupKind {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::None => Ok(()),
            Self::Callback(target) | Self::Subscription(target) | Self::Timer(target) => {
                if !super::super::validation::identifier(target) {
                    return Err("effect cleanup target requires a valid identifier".into());
                }
                Ok(())
            }
        }
    }
}

/// Scheduled `useEffect` contract supporting dependency tracking and cleanup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectNode {
    pub id: String,
    #[serde(default)]
    pub mount_only: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<EffectDependency>,
    #[serde(default)]
    pub cleanup: EffectCleanupKind,
    pub span: Span,
}

impl EffectNode {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.id) {
            return Err("effect node id requires a valid identifier".into());
        }
        if self.mount_only && !self.dependencies.is_empty() {
            return Err("mount-only effect cannot declare dependencies".into());
        }
        for dep in &self.dependencies {
            dep.validate()?;
        }
        self.cleanup.validate()
    }
}

/// Reusable custom hook contract capturing ordered internal hook slots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomHookDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hook_slots: Vec<HookSlot>,
    pub span: Span,
}

impl CustomHookDef {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.name) || !self.name.starts_with("use") {
            return Err("custom hook name must be a valid `use*` identifier".into());
        }
        let mut seen = BTreeSet::new();
        for param in &self.params {
            if !super::super::validation::identifier(param) || !seen.insert(param) {
                return Err("custom hook parameters must be unique valid identifiers".into());
            }
        }
        Ok(())
    }
}

/// Dependency-keyed `useMemo` slot contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoSlot {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<EffectDependency>,
    pub span: Span,
}

impl MemoSlot {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.name) {
            return Err("memo slot requires a valid identifier".into());
        }
        for dep in &self.dependencies {
            dep.validate()?;
        }
        Ok(())
    }
}

/// Dependency-keyed `useCallback` slot contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackSlot {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependencies: Vec<EffectDependency>,
    pub span: Span,
}

impl CallbackSlot {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.name) {
            return Err("callback slot requires a valid identifier".into());
        }
        for dep in &self.dependencies {
            dep.validate()?;
        }
        Ok(())
    }
}

/// Declarative `forwardRef` / `useImperativeHandle` contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForwardRefHandle {
    pub component: String,
    pub ref_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
    pub span: Span,
}

impl ForwardRefHandle {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.component)
            || !super::super::validation::identifier(&self.ref_name)
        {
            return Err("forwardRef handle requires valid component and ref identifiers".into());
        }
        let mut seen = BTreeSet::new();
        for method in &self.methods {
            if !super::super::validation::identifier(method) || !seen.insert(method) {
                return Err(
                    "forwardRef imperative methods must be unique valid identifiers".into(),
                );
            }
        }
        Ok(())
    }
}

/// Bounded lifecycle state for async resource boundaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsyncBoundaryState {
    #[default]
    Idle,
    Pending,
    Ready,
    Failed,
}

/// Declarative error boundary fallback and reset-key contract.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBoundarySpec {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_node: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reset_keys: Vec<EffectDependency>,
    pub span: Span,
}

impl ErrorBoundarySpec {
    pub fn validate(&self) -> Result<(), String> {
        if !super::super::validation::identifier(&self.id) {
            return Err("error boundary requires a valid identifier".into());
        }
        if let Some(fallback) = &self.fallback_node
            && !super::super::validation::identifier(fallback)
        {
            return Err("error boundary fallback node requires a valid identifier".into());
        }
        for key in &self.reset_keys {
            key.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_and_boundary_contracts_validate() {
        let effect = EffectNode {
            id: "syncTitle".into(),
            mount_only: false,
            dependencies: vec![EffectDependency::State("count".into())],
            cleanup: EffectCleanupKind::Timer("clearSync".into()),
            span: Span::default(),
        };
        effect.validate().unwrap();

        let hook = CustomHookDef {
            name: "useSelection".into(),
            params: vec!["initialId".into()],
            hook_slots: vec![HookSlot::State("selected".into())],
            span: Span::default(),
        };
        hook.validate().unwrap();

        let memo = MemoSlot {
            name: "filteredRows".into(),
            dependencies: vec![EffectDependency::Prop("query".into())],
            span: Span::default(),
        };
        memo.validate().unwrap();

        let callback = CallbackSlot {
            name: "onSelect".into(),
            dependencies: vec![EffectDependency::State("selected".into())],
            span: Span::default(),
        };
        callback.validate().unwrap();

        let fwd = ForwardRefHandle {
            component: "EditorCanvas".into(),
            ref_name: "canvasHandle".into(),
            methods: vec!["focus".into(), "resetZoom".into()],
            span: Span::default(),
        };
        fwd.validate().unwrap();

        let boundary = ErrorBoundarySpec {
            id: "panelBoundary".into(),
            fallback_node: Some("PanelFallback".into()),
            reset_keys: vec![EffectDependency::Prop("docId".into())],
            span: Span::default(),
        };
        boundary.validate().unwrap();
        assert_eq!(AsyncBoundaryState::default(), AsyncBoundaryState::Idle);

        let component = crate::domain::Component {
            hook_order: vec![
                HookSlot::Effect("syncTitle".into()),
                HookSlot::Memo("filteredRows".into()),
                HookSlot::Callback("onSelect".into()),
                HookSlot::CustomHook("useSelection".into()),
                HookSlot::ForwardRef("canvasHandle".into()),
            ],
            states: Vec::new(),
            refs: Vec::new(),
            contexts: Vec::new(),
            reducers: Vec::new(),
            effects: vec![effect],
            memos: vec![memo],
            callbacks: vec![callback],
            custom_hooks: vec![hook],
            forward_refs: vec![fwd],
            error_boundaries: vec![boundary],
            client: false,
            name: "HookStudio".into(),
            props: Vec::new(),
            root: crate::domain::Node {
                kind: crate::domain::NodeKind::Element {
                    tag: "div".into(),
                    attributes: Vec::new(),
                    children: Vec::new(),
                },
                span: Span::default(),
            },
        };
        crate::domain::validation::validate(&component).unwrap();
        let json = serde_json::to_string(&component).unwrap();
        let decoded: crate::domain::Component = serde_json::from_str(&json).unwrap();
        assert!(component.semantic_eq(&decoded));
    }
}
