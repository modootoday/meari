//! Interactive pointer, wheel, keyboard, cursor, and file-drop domain contracts.
use serde::{Deserialize, Serialize};

/// Keyboard modifier state carried by pointer, wheel, and key events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventModifiers {
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub meta: bool,
}

/// Primary or auxiliary pointer button that triggered a pointer event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerButton {
    Primary,
    Secondary,
    Auxiliary,
    Back,
    Forward,
    #[default]
    None,
}

/// Bitmask of currently pressed pointer buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointerButtons {
    pub bits: u16,
}

impl PointerButtons {
    pub const PRIMARY: u16 = 1 << 0;
    pub const SECONDARY: u16 = 1 << 1;
    pub const AUXILIARY: u16 = 1 << 2;
    pub const BACK: u16 = 1 << 3;
    pub const FORWARD: u16 = 1 << 4;

    pub const fn empty() -> Self {
        Self { bits: 0 }
    }

    pub const fn from_bits(bits: u16) -> Self {
        Self { bits }
    }

    pub const fn is_empty(self) -> bool {
        self.bits == 0
    }

    pub const fn contains_button(self, button: PointerButton) -> bool {
        let mask = match button {
            PointerButton::Primary => Self::PRIMARY,
            PointerButton::Secondary => Self::SECONDARY,
            PointerButton::Auxiliary => Self::AUXILIARY,
            PointerButton::Back => Self::BACK,
            PointerButton::Forward => Self::FORWARD,
            PointerButton::None => 0,
        };
        mask != 0 && (self.bits & mask) != 0
    }
}

/// Lifecycle phase of a pointer interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointerEventKind {
    Down,
    Up,
    Move,
    Enter,
    Leave,
    Cancel,
}

/// Normalized pointer event payload delivered to interactive hosts and canvases.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointerEventData {
    pub kind: PointerEventKind,
    pub x: f64,
    pub y: f64,
    pub local_x: f64,
    pub local_y: f64,
    pub button: PointerButton,
    pub buttons: PointerButtons,
    pub modifiers: EventModifiers,
    pub pointer_id: i64,
}

/// Unit mode for scroll/wheel deltas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WheelDeltaMode {
    #[default]
    Pixel,
    Line,
    Page,
}

/// Normalized wheel/scroll delta event payload.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelEventData {
    pub delta_x: f64,
    pub delta_y: f64,
    pub delta_mode: WheelDeltaMode,
    pub modifiers: EventModifiers,
}

/// Normalized keyboard event payload.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyEventData {
    pub key: String,
    pub code: String,
    pub modifiers: EventModifiers,
    #[serde(default)]
    pub repeat: bool,
}

/// Portable cursor icon intent independent of OS/windowing toolkit types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorKind {
    #[default]
    Auto,
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    Crosshair,
    Move,
    NotAllowed,
    Wait,
    Progress,
    Help,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    ColResize,
    RowResize,
    ZoomIn,
    ZoomOut,
    None,
}

/// Host file-drop notification carried across the domain boundary.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileDropEvent {
    Hovered { paths: Vec<String> },
    Dropped { paths: Vec<String> },
    Cancelled,
}

/// Interactive event attribute kinds supported in component IR bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InteractiveEventKind {
    PointerDown,
    PointerUp,
    PointerMove,
    PointerEnter,
    PointerLeave,
    PointerCancel,
    Wheel,
    KeyDown,
    KeyUp,
    FileDrop,
}

/// Pure AST/IR binding for an interactive event handler without floating-point payload state.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InteractiveEventBinding {
    pub kind: InteractiveEventKind,
    pub target: String,
    #[serde(default)]
    pub capture_pointer: bool,
    #[serde(default)]
    pub prevent_default: bool,
    #[serde(default)]
    pub stop_propagation: bool,
}

impl InteractiveEventBinding {
    pub fn validate(&self) -> Result<(), String> {
        if self.target.trim().is_empty()
            || self.target.len() > 256
            || self.target.chars().any(char::is_control)
        {
            return Err("interactive event binding requires a valid target name".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_event_contracts_roundtrip_and_validate() {
        let buttons =
            PointerButtons::from_bits(PointerButtons::PRIMARY | PointerButtons::SECONDARY);
        assert!(buttons.contains_button(PointerButton::Primary));
        assert!(buttons.contains_button(PointerButton::Secondary));
        assert!(!buttons.contains_button(PointerButton::Auxiliary));

        let pointer = PointerEventData {
            kind: PointerEventKind::Down,
            x: 120.5,
            y: 42.25,
            local_x: 20.5,
            local_y: 12.25,
            button: PointerButton::Primary,
            buttons,
            modifiers: EventModifiers {
                shift: true,
                ..Default::default()
            },
            pointer_id: 1,
        };
        let restored: PointerEventData =
            serde_json::from_str(&serde_json::to_string(&pointer).unwrap()).unwrap();
        assert_eq!(pointer, restored);

        let binding = InteractiveEventBinding {
            kind: InteractiveEventKind::PointerDown,
            target: "handlePointerDown".into(),
            capture_pointer: true,
            prevent_default: true,
            stop_propagation: false,
        };
        binding.validate().unwrap();
        assert_eq!(
            serde_json::from_str::<InteractiveEventBinding>(
                &serde_json::to_string(&binding).unwrap()
            )
            .unwrap(),
            binding
        );
    }
}
