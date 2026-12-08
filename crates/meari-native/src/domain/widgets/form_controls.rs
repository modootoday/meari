//! Renderer-neutral validation and payload normalization for controlled form inputs.
use meari::domain::{
    Node, NodeKind, Value,
    input_event::{InputKind, InputPayload},
};

/// Descriptor extracted from a controlled native form element (`<select>`, `<textarea>`,
/// or `<input type="number"|"range"|"color">`).
#[derive(Clone, Debug, PartialEq)]
pub struct FormControlSpec {
    pub kind: InputKind,
    pub value: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub options: Vec<String>,
}

impl FormControlSpec {
    pub fn from_node(node: &Node) -> Option<Self> {
        let NodeKind::Element {
            tag,
            attributes,
            children,
        } = &node.kind
        else {
            return None;
        };
        let get = |name: &str| {
            attributes
                .iter()
                .find(|attr| attr.name == name)
                .and_then(|attr| match &attr.value {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
        };
        let kind = match tag.as_str() {
            "select" => InputKind::Select,
            "textarea" => InputKind::Textarea,
            "input" | "Input" => match get("type").as_deref() {
                Some("number") => InputKind::Number,
                Some("range") => InputKind::Range,
                Some("color") => InputKind::Color,
                Some("checkbox") => InputKind::Checked,
                _ => InputKind::Text,
            },
            _ => return None,
        };
        let options = if kind == InputKind::Select {
            collect_select_options(children)
        } else {
            Vec::new()
        };
        Some(Self {
            kind,
            value: get("value")
                .or_else(|| get("defaultValue"))
                .unwrap_or_default(),
            min: get("min").and_then(|s| s.parse::<f64>().ok()),
            max: get("max").and_then(|s| s.parse::<f64>().ok()),
            step: get("step").and_then(|s| s.parse::<f64>().ok()),
            options,
        })
    }

    /// Validates and normalizes an incoming edit into a typed `InputPayload`.
    pub fn normalize_payload(
        &self,
        raw: &str,
        numeric_state: bool,
    ) -> Result<InputPayload, String> {
        match self.kind {
            InputKind::Select => {
                if !self.options.is_empty() && !self.options.iter().any(|opt| opt == raw) {
                    return Err(format!("select value `{raw}` is not a declared option"));
                }
                Ok(InputPayload::Text(raw.to_owned()))
            }
            InputKind::Textarea | InputKind::Text => Ok(InputPayload::Text(raw.to_owned())),
            InputKind::Color => {
                let normalized = normalize_hex_color(raw)?;
                Ok(InputPayload::Text(normalized))
            }
            InputKind::Number | InputKind::Range => {
                let mut parsed: f64 = raw
                    .trim()
                    .parse()
                    .map_err(|_| format!("invalid numeric input value: {raw}"))?;
                if !parsed.is_finite() {
                    return Err("numeric input requires a finite value".into());
                }
                if let Some(min) = self.min
                    && parsed < min
                {
                    parsed = min;
                }
                if let Some(max) = self.max
                    && parsed > max
                {
                    parsed = max;
                }
                if let Some(step) = self.step
                    && step.is_finite()
                    && step > 0.0
                {
                    let base = self.min.unwrap_or(0.0);
                    parsed = base + ((parsed - base) / step).round() * step;
                }
                let num = serde_json::Number::from_f64(parsed)
                    .ok_or("non-finite numeric input payload")?;
                if numeric_state {
                    Ok(InputPayload::Number(num))
                } else {
                    match meari::domain::state_program::render_value(
                        &meari::domain::component_state::StateValue::Number(num),
                    )? {
                        Value::String(formatted) => Ok(InputPayload::Text(formatted)),
                        _ => Err("numeric input formatting failed".into()),
                    }
                }
            }
            InputKind::Checked => match raw {
                "true" => Ok(InputPayload::Checked(true)),
                "false" => Ok(InputPayload::Checked(false)),
                _ => Err("checkbox payload requires boolean".into()),
            },
        }
    }
}

fn collect_select_options(children: &[Node]) -> Vec<String> {
    let mut out = Vec::new();
    for child in children {
        let NodeKind::Element {
            tag,
            attributes,
            children: opt_children,
        } = &child.kind
        else {
            continue;
        };
        if tag == "option" {
            let value = attributes
                .iter()
                .find(|a| a.name == "value")
                .and_then(|a| match &a.value {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| {
                    opt_children
                        .iter()
                        .filter_map(|c| match &c.kind {
                            NodeKind::Text(Value::String(s)) => Some(s.as_str()),
                            _ => None,
                        })
                        .collect()
                });
            out.push(value);
        } else if tag == "optgroup" {
            out.extend(collect_select_options(opt_children));
        }
    }
    out
}

fn normalize_hex_color(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        return Ok(trimmed.to_ascii_lowercase());
    }
    if bytes.len() == 4 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        let r = bytes[1] as char;
        let g = bytes[2] as char;
        let b = bytes[3] as char;
        return Ok(format!("#{r}{r}{g}{g}{b}{b}").to_ascii_lowercase());
    }
    Err(format!(
        "color input requires #rrggbb hex value, got `{raw}`"
    ))
}
