//! Deterministic animation timeline state for CSS transitions and `@keyframes`.
use serde::{Deserialize, Serialize};

/// Result of advancing an [`AnimationTimeline`] to a target timestamp.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationStepResult {
    pub advanced_to_ms: u64,
    pub active_count: usize,
    pub needs_restyle: bool,
    pub completed: bool,
}

/// Tracks active CSS transitions and `@keyframes` progress at deterministic timestamps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnimationTimeline {
    pub current_time_ms: u64,
    pub active_animations: usize,
    pub running: bool,
}

impl AnimationTimeline {
    pub const fn new() -> Self {
        Self {
            current_time_ms: 0,
            active_animations: 0,
            running: false,
        }
    }

    /// Advances timeline state to `time_ms` (clamped monotonically) and reports step flags.
    pub fn advance_to(&mut self, time_ms: u64) -> AnimationStepResult {
        let next = self.current_time_ms.max(time_ms);
        let moved = next != self.current_time_ms;
        self.current_time_ms = next;
        let has_active = self.running && self.active_animations > 0;
        AnimationStepResult {
            advanced_to_ms: self.current_time_ms,
            active_count: self.active_animations,
            needs_restyle: moved && has_active,
            completed: !has_active,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_timeline_steps_monotonically() {
        let mut timeline = AnimationTimeline {
            current_time_ms: 0,
            active_animations: 2,
            running: true,
        };
        let step = timeline.advance_to(16);
        assert_eq!(step.advanced_to_ms, 16);
        assert_eq!(step.active_count, 2);
        assert!(step.needs_restyle);
        assert!(!step.completed);
    }
}
