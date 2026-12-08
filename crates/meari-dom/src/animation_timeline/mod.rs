//! Deterministic animation timeline state for CSS transitions and `@keyframes`.
use serde::{Deserialize, Serialize};
use style::animation::{AnimationState, DocumentAnimationSet};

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

    // Meari: return current timeline position in seconds for Stylo animation evaluation.
    pub fn time_seconds(&self) -> f64 {
        self.current_time_ms as f64 / 1000.0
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

    // Meari: advance timeline monotonically by a fixed millisecond step.
    pub fn step_by(&mut self, delta_ms: u64) -> AnimationStepResult {
        self.advance_to(self.current_time_ms.saturating_add(delta_ms))
    }

    // Meari: reset timeline state back to `0 ms`.
    pub fn reset(&mut self) {
        self.current_time_ms = 0;
        self.active_animations = 0;
        self.running = false;
    }

    // Meari: synchronize active animation/transition counts from Stylo's `DocumentAnimationSet`.
    pub(crate) fn sync_from_stylo(
        &mut self,
        animations: &DocumentAnimationSet,
        time_ms: u64,
        running: bool,
    ) {
        let sets = animations.sets.read();
        let active = sets
            .values()
            .map(|state| {
                state
                    .animations
                    .iter()
                    .filter(|anim| !matches!(anim.state, AnimationState::Finished))
                    .count()
                    + state
                        .transitions
                        .iter()
                        .filter(|tr| !matches!(tr.state, AnimationState::Finished))
                        .count()
            })
            .sum();
        self.current_time_ms = time_ms;
        self.active_animations = active;
        self.running = running;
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
