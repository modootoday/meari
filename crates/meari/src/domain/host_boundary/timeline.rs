//! Deterministic frame-stepped and live monotonic animation timeline clock contracts.
use serde::{Deserialize, Serialize};

/// Stepping discipline for CSS transitions and `@keyframes` timelines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineMode {
    #[default]
    DeterministicStep,
    LiveMonotonic,
}

/// Portable animation timeline clock shared between headless tests and host runners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineClock {
    pub mode: TimelineMode,
    pub current_time_ms: u64,
    pub step_ms: u64,
    pub paused: bool,
}

impl Default for TimelineClock {
    fn default() -> Self {
        Self::deterministic(16)
    }
}

impl TimelineClock {
    pub const fn deterministic(step_ms: u64) -> Self {
        Self {
            mode: TimelineMode::DeterministicStep,
            current_time_ms: 0,
            step_ms,
            paused: false,
        }
    }

    pub const fn live() -> Self {
        Self {
            mode: TimelineMode::LiveMonotonic,
            current_time_ms: 0,
            step_ms: 0,
            paused: false,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if matches!(self.mode, TimelineMode::DeterministicStep) && self.step_ms == 0 {
            return Err("deterministic timeline clock requires step_ms > 0".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_clock_modes_validate() {
        let step = TimelineClock::deterministic(16);
        step.validate().unwrap();
        let live = TimelineClock::live();
        live.validate().unwrap();

        let bad = TimelineClock::deterministic(0);
        assert!(bad.validate().is_err());
    }
}
