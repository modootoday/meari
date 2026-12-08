//! Declarative runtime carrier contracts for effects, memos, callbacks, forwardRef, and boundaries.
use crate::domain::{
    Attribute, Node, NodeKind, Value,
    component_state::StateValue,
    effects::{AsyncBoundaryState, EffectDependency},
    host_callbacks::CallbackHandler,
    input_event::InputStateBinding,
    interaction_events::InteractiveEventBinding,
    node_slots::NodeSlot,
    state_expression::{Binary, Unary},
    state_program::StateEvent,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const HOOK_RUNTIME_ATTRIBUTE: &str = "data-meari-hook-runtime";
pub const MEMO_BIND_ATTRIBUTE: &str = "data-meari-memo-bind";
pub const FORWARD_REF_ATTRIBUTE: &str = "data-meari-forward-ref";
pub const ERROR_BOUNDARY_ATTRIBUTE: &str = "data-meari-error-boundary";

/// Declarative expression evaluated for a `MemoSlot` over state, props, and prior memos.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MemoExpr {
    Literal {
        value: StateValue,
    },
    State {
        name: String,
    },
    Prop {
        name: String,
    },
    Memo {
        name: String,
    },
    Unary {
        operator: Unary,
        argument: Box<Self>,
    },
    Binary {
        operator: Binary,
        left: Box<Self>,
        right: Box<Self>,
    },
    Conditional {
        test: Box<Self>,
        consequent: Box<Self>,
        alternate: Box<Self>,
    },
}

impl MemoExpr {
    pub fn evaluate(
        &self,
        states: &BTreeMap<String, StateValue>,
        memos: &BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
    ) -> Result<StateValue, String> {
        self.evaluate_at(states, memos, props, 0)
    }

    fn evaluate_at(
        &self,
        states: &BTreeMap<String, StateValue>,
        memos: &BTreeMap<String, StateValue>,
        props: &BTreeMap<String, Value>,
        depth: u32,
    ) -> Result<StateValue, String> {
        if depth > 64 {
            return Err("memo expression depth exceeds 64".into());
        }
        let eval = |expr: &Self| expr.evaluate_at(states, memos, props, depth + 1);
        match self {
            Self::Literal { value } => Ok(value.clone()),
            Self::State { name } => states
                .get(name)
                .cloned()
                .ok_or_else(|| format!("missing memo state dependency: {name}")),
            Self::Memo { name } => memos
                .get(name)
                .cloned()
                .ok_or_else(|| format!("missing memo dependency: {name}")),
            Self::Prop { name } => prop_to_state(
                props
                    .get(name)
                    .ok_or_else(|| format!("missing memo prop dependency: {name}"))?,
            ),
            Self::Unary { operator, argument } => {
                let value = eval(argument)?;
                match operator {
                    Unary::Not => Ok(StateValue::Bool(!truthy(&value)?)),
                    Unary::Negate => numeric(-number(&value)?),
                }
            }
            Self::Conditional {
                test,
                consequent,
                alternate,
            } => {
                if truthy(&eval(test)?)? {
                    eval(consequent)
                } else {
                    eval(alternate)
                }
            }
            Self::Binary {
                operator,
                left,
                right,
            } => {
                let left = eval(left)?;
                if (*operator == Binary::And && !truthy(&left)?)
                    || (*operator == Binary::Or && truthy(&left)?)
                {
                    return Ok(left);
                }
                let right = eval(right)?;
                eval_binary(*operator, left, right)
            }
        }
    }
}

fn eval_binary(op: Binary, left: StateValue, right: StateValue) -> Result<StateValue, String> {
    use Binary::*;
    match op {
        And | Or => Ok(right),
        Add if matches!(left, StateValue::String(_)) || matches!(right, StateValue::String(_)) => {
            Ok(StateValue::String(format!(
                "{}{}",
                text(&left)?,
                text(&right)?
            )))
        }
        Add => numeric(number(&left)? + number(&right)?),
        Subtract => numeric(number(&left)? - number(&right)?),
        Multiply => numeric(number(&left)? * number(&right)?),
        Divide => numeric(number(&left)? / number(&right)?),
        Remainder => numeric(number(&left)? % number(&right)?),
        Equal | NotEqual => {
            let equal = match (&left, &right) {
                (StateValue::Number(_), StateValue::Number(_)) => number(&left)? == number(&right)?,
                _ => left == right,
            };
            Ok(StateValue::Bool(if op == Equal { equal } else { !equal }))
        }
        Less | LessEqual | Greater | GreaterEqual => {
            let order = match (&left, &right) {
                (StateValue::String(l), StateValue::String(r)) => {
                    l.encode_utf16().cmp(r.encode_utf16())
                }
                _ => number(&left)?
                    .partial_cmp(&number(&right)?)
                    .ok_or("unordered memo numeric comparison")?,
            };
            Ok(StateValue::Bool(match op {
                Less => order.is_lt(),
                LessEqual => !order.is_gt(),
                Greater => order.is_gt(),
                _ => !order.is_lt(),
            }))
        }
    }
}

fn prop_to_state(value: &Value) -> Result<StateValue, String> {
    match value {
        Value::String(s) => Ok(StateValue::String(s.clone())),
        Value::Bool(b) => Ok(StateValue::Bool(*b)),
        _ => Err("memo prop expression requires string or boolean prop".into()),
    }
}

fn number(value: &StateValue) -> Result<f64, String> {
    let StateValue::Number(value) = value else {
        return Err("numeric memo operand required".into());
    };
    let n = value.as_f64().ok_or("numeric memo operand unavailable")?;
    if !n.is_finite() {
        return Err("non-finite memo number".into());
    }
    Ok(n)
}

fn numeric(value: f64) -> Result<StateValue, String> {
    serde_json::Number::from_f64(value)
        .map(StateValue::Number)
        .ok_or_else(|| "non-finite memo result".into())
}

fn truthy(value: &StateValue) -> Result<bool, String> {
    match value {
        StateValue::Bool(b) => Ok(*b),
        StateValue::String(s) => Ok(!s.is_empty()),
        StateValue::Number(_) => Ok(number(value)? != 0.0),
        _ => Err("unsupported memo truthiness".into()),
    }
}

fn text(value: &StateValue) -> Result<String, String> {
    match value {
        StateValue::String(s) => Ok(s.clone()),
        StateValue::Bool(b) => Ok(b.to_string()),
        StateValue::Number(_) => Ok(ryu_js::Buffer::new().format(number(value)?).to_owned()),
        _ => Err("unsupported memo text conversion".into()),
    }
}

pub fn render_memo_value(value: &StateValue) -> Result<Value, String> {
    crate::domain::state_program::render_value(value)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectRuntimeSpec {
    pub id: String,
    #[serde(default)]
    pub folded_at_parse: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<StateEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleanup_actions: Vec<StateEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoRuntimeSpec {
    pub name: String,
    pub expression: MemoExpr,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "spec",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum CallbackRuntimeKind {
    StateEvent(StateEvent),
    InputEvent(InputStateBinding),
    HostCallback(CallbackHandler),
    Interactive(InteractiveEventBinding),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackRuntimeSpec {
    pub name: String,
    pub kind: CallbackRuntimeKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookRuntimeBundle {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectRuntimeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memos: Vec<MemoRuntimeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callbacks: Vec<CallbackRuntimeSpec>,
}

impl HookRuntimeBundle {
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.memos.is_empty() && self.callbacks.is_empty()
    }

    pub fn from_root(root: &Node) -> Result<Self, String> {
        let NodeKind::Element { attributes, .. } = &root.kind else {
            return Ok(Self::default());
        };
        let Some(raw) = attributes
            .iter()
            .find(|attr| attr.name == HOOK_RUNTIME_ATTRIBUTE)
            .and_then(|attr| match &attr.value {
                Value::String(s) => Some(s.as_str()),
                _ => None,
            })
        else {
            return Ok(Self::default());
        };
        serde_json::from_str(raw).map_err(|e| format!("invalid hook runtime metadata: {e}"))
    }

    pub fn attach_to_root(&self, root: &mut Node) {
        if self.is_empty() {
            return;
        }
        if let NodeKind::Element { attributes, .. } = &mut root.kind {
            attributes.retain(|attr| attr.name != HOOK_RUNTIME_ATTRIBUTE);
            attributes.push(Attribute {
                name: HOOK_RUNTIME_ATTRIBUTE.into(),
                value: Value::String(serde_json::to_string(self).unwrap()),
            });
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoElementBindings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_memo: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attr_memos: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForwardRefAttachment {
    pub component: String,
    pub ref_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorBoundaryAttachment {
    pub id: String,
    #[serde(default)]
    pub initial_state: AsyncBoundaryState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_slot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prop_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_node: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reset_keys: Vec<EffectDependency>,
}

pub fn collect_error_boundaries(root: &Node) -> Result<Vec<ErrorBoundaryAttachment>, String> {
    fn visit(node: &Node, out: &mut Vec<ErrorBoundaryAttachment>) -> Result<(), String> {
        match &node.kind {
            NodeKind::Text(Value::Repeat(repeat)) => visit(&repeat.template, out),
            NodeKind::Text(Value::NodeSlot(NodeSlot::Content(nodes))) => {
                nodes.iter().try_for_each(|n| visit(n, out))
            }
            NodeKind::Text(_) => Ok(()),
            NodeKind::Element {
                attributes,
                children,
                ..
            } => {
                for attr in attributes {
                    if attr.name == ERROR_BOUNDARY_ATTRIBUTE
                        && let Value::String(raw) = &attr.value
                    {
                        let spec: ErrorBoundaryAttachment = serde_json::from_str(raw)
                            .map_err(|e| format!("invalid error boundary metadata: {e}"))?;
                        out.push(spec);
                    }
                    if let Value::NodeSlot(NodeSlot::Content(nodes)) = &attr.value {
                        nodes.iter().try_for_each(|n| visit(n, out))?;
                    }
                }
                children.iter().try_for_each(|n| visit(n, out))
            }
        }
    }
    let mut out = Vec::new();
    visit(root, &mut out)?;
    Ok(out)
}

pub fn parse_boundary_state(raw: &str) -> Result<AsyncBoundaryState, String> {
    match raw {
        "idle" => Ok(AsyncBoundaryState::Idle),
        "pending" => Ok(AsyncBoundaryState::Pending),
        "ready" => Ok(AsyncBoundaryState::Ready),
        "failed" => Ok(AsyncBoundaryState::Failed),
        _ => Err(format!(
            "unsupported async boundary state `{raw}`; expected idle, pending, ready, or failed"
        )),
    }
}

pub fn boundary_state_str(state: AsyncBoundaryState) -> &'static str {
    match state {
        AsyncBoundaryState::Idle => "idle",
        AsyncBoundaryState::Pending => "pending",
        AsyncBoundaryState::Ready => "ready",
        AsyncBoundaryState::Failed => "failed",
    }
}

pub fn is_internal_hook_carrier(name: &str) -> bool {
    matches!(
        name,
        HOOK_RUNTIME_ATTRIBUTE
            | MEMO_BIND_ATTRIBUTE
            | FORWARD_REF_ATTRIBUTE
            | ERROR_BOUNDARY_ATTRIBUTE
    )
}
