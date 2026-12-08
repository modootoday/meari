//! Deterministic and live monotonic animation timeline clock driver for `NativeRenderer`.
use super::NativeRenderer;
use crate::{application::Renderer, domain::Viewport};
use blitz_dom::{AnimationStepResult, AnimationTimeline};
use meari::domain::timeline::{TimelineClock, TimelineMode};
use std::time::Instant;

pub(super) struct RendererTimeline {
    clock: TimelineClock,
    live_origin: Option<Instant>,
}

impl Default for RendererTimeline {
    fn default() -> Self {
        Self {
            clock: TimelineClock::deterministic(16),
            live_origin: None,
        }
    }
}

impl RendererTimeline {
    pub(super) fn clock(&self) -> TimelineClock {
        self.clock
    }

    pub(super) fn set_clock(&mut self, clock: TimelineClock) -> Result<(), String> {
        clock.validate()?;
        self.live_origin = match clock.mode {
            TimelineMode::LiveMonotonic => Some(Instant::now()),
            TimelineMode::DeterministicStep => None,
        };
        self.clock = clock;
        Ok(())
    }

    pub(super) fn record_time_seconds(&mut self, time_seconds: f64) {
        if time_seconds.is_finite() && time_seconds >= 0.0 {
            self.clock.current_time_ms = (time_seconds * 1000.0).round() as u64;
        }
    }

    pub(super) fn next_target_ms(&mut self, explicit_ms: Option<u64>) -> u64 {
        if self.clock.paused {
            return self.clock.current_time_ms;
        }
        let target = match self.clock.mode {
            TimelineMode::DeterministicStep => explicit_ms.unwrap_or_else(|| {
                self.clock
                    .current_time_ms
                    .saturating_add(self.clock.step_ms)
            }),
            TimelineMode::LiveMonotonic => {
                let origin = self.live_origin.get_or_insert_with(Instant::now);
                let elapsed = origin.elapsed().as_millis().min(u64::MAX as u128) as u64;
                explicit_ms.unwrap_or(elapsed)
            }
        };
        target.max(self.clock.current_time_ms)
    }
}

impl NativeRenderer {
    /// Returns the active [`TimelineClock`] configuration and current timestamp.
    pub fn timeline_clock(&self) -> TimelineClock {
        self.timeline.clock()
    }

    /// Configures [`TimelineClock`] (`DeterministicStep` or `LiveMonotonic`) after validation.
    pub fn set_timeline_clock(&mut self, clock: TimelineClock) -> Result<(), String> {
        self.timeline.set_clock(clock)
    }

    /// Returns the document's synchronized [`AnimationTimeline`] state.
    pub fn animation_timeline(&self) -> &AnimationTimeline {
        self.document.animation_timeline()
    }

    /// Advances the renderer timeline deterministically (or by live monotonic elapsed time),
    /// re-resolving active CSS transitions and `@keyframes`.
    pub fn advance_timeline(
        &mut self,
        viewport: &Viewport,
        target_time_ms: Option<u64>,
    ) -> Result<AnimationStepResult, String> {
        viewport.validate()?;
        let clock = self.timeline.clock();
        clock.validate()?;
        if clock.paused {
            let timeline = self.document.animation_timeline();
            let active = timeline.running && timeline.active_animations > 0;
            return Ok(AnimationStepResult {
                advanced_to_ms: clock.current_time_ms,
                active_count: timeline.active_animations,
                needs_restyle: false,
                completed: !active,
            });
        }
        let prev_ms = clock.current_time_ms;
        let next_ms = self.timeline.next_target_ms(target_time_ms);
        let was_active = self.document.animation_timeline().running
            && self.document.animation_timeline().active_animations > 0;
        self.layout(viewport, next_ms as f64 / 1000.0)?;
        let timeline = self.document.animation_timeline();
        let active = timeline.running && timeline.active_animations > 0;
        Ok(AnimationStepResult {
            advanced_to_ms: timeline.current_time_ms,
            active_count: timeline.active_animations,
            needs_restyle: next_ms != prev_ms && (was_active || active),
            completed: !active,
        })
    }

    /// Advances one configured tick (`step_ms` in `DeterministicStep`, elapsed ms in `LiveMonotonic`).
    pub fn step_timeline(&mut self, viewport: &Viewport) -> Result<AnimationStepResult, String> {
        self.advance_timeline(viewport, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp() -> Viewport {
        Viewport {
            width: 200,
            height: 100,
            dark: false,
        }
    }

    #[test]
    fn deterministic_clock_steps_keyframes_at_exact_timestamps() {
        let html = r#"<!doctype html><style>
            body { margin: 0; background: rgb(255,255,255); }
            @keyframes fade { 0% { opacity: 1; } 50% { opacity: 0.25; } 100% { opacity: 1; } }
            #box { width: 40px; height: 40px; background: rgb(0,0,255); animation: fade 1000ms steps(4, end) infinite; }
        </style><div id="box"></div>"#;
        let mut renderer = NativeRenderer::from_html(html);
        renderer
            .set_timeline_clock(TimelineClock::deterministic(200))
            .unwrap();
        renderer.layout(&vp(), 0.0).unwrap();
        assert_eq!(renderer.animation_timeline().current_time_ms, 0);

        let step1 = renderer.step_timeline(&vp()).unwrap();
        assert_eq!(step1.advanced_to_ms, 200);
        assert!(step1.needs_restyle);

        let step2 = renderer.advance_timeline(&vp(), Some(600)).unwrap();
        assert_eq!(step2.advanced_to_ms, 600);
        let node = renderer.document.get_element_by_id("box").unwrap();
        let opacity = renderer
            .document
            .get_node(node)
            .unwrap()
            .primary_styles()
            .unwrap()
            .get_effects()
            .opacity;
        assert!((opacity - 0.25).abs() < 0.05, "opacity at 600ms={opacity}");
    }

    #[test]
    fn live_monotonic_clock_mode_configures_and_validates() {
        let mut renderer = NativeRenderer::from_html("<div></div>");
        renderer.set_timeline_clock(TimelineClock::live()).unwrap();
        assert_eq!(renderer.timeline_clock().mode, TimelineMode::LiveMonotonic);
        let step = renderer.advance_timeline(&vp(), Some(100)).unwrap();
        assert_eq!(step.advanced_to_ms, 100);
        assert!(
            renderer
                .set_timeline_clock(TimelineClock::deterministic(0))
                .is_err()
        );
    }
}
