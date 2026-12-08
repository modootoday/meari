//! Reusable pointer-captured split-pane resize state machine.
use meari::domain::interaction_events::{
    CursorKind, PointerButton, PointerEventData, PointerEventKind,
};
use meari::domain::virtual_list::{SplitPaneOrientation, SplitPaneSpec};
use serde::{Deserialize, Serialize};

const BASIS_POINTS_MAX: u16 = 10_000;

/// Pointer-capture action requested by `SplitPane` during pointer dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureCommand {
    None,
    Acquire { pointer_id: i64 },
    Release { pointer_id: i64 },
}

/// Result of feeding a `PointerEventData` event into `SplitPane`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitPaneOutcome {
    pub changed: bool,
    pub dragging: bool,
    pub committed: bool,
    pub cancelled: bool,
    pub capture: CaptureCommand,
    pub cursor: CursorKind,
    pub primary_px: u32,
    pub secondary_px: u32,
    pub ratio_bp: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SplitDragState {
    pointer_id: i64,
    start_axis_px: f64,
    start_primary_px: u32,
    start_ratio_bp: u16,
}

/// Pointer-captured divider resize controller enforcing `min_primary_px` and `min_secondary_px`.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitPane {
    spec: SplitPaneSpec,
    container_extent_px: u32,
    divider_thickness_px: u32,
    primary_px: u32,
    ratio_bp: u16,
    drag: Option<SplitDragState>,
}

impl SplitPane {
    /// Creates a `SplitPane` with zero divider thickness from `spec` and `container_extent_px`.
    pub fn new(spec: SplitPaneSpec, container_extent_px: u32) -> Result<Self, String> {
        Self::with_divider_thickness(spec, container_extent_px, 0)
    }

    /// Creates a `SplitPane` with an explicit divider handle thickness in CSS pixels.
    pub fn with_divider_thickness(
        spec: SplitPaneSpec,
        container_extent_px: u32,
        divider_thickness_px: u32,
    ) -> Result<Self, String> {
        spec.validate()?;
        let mut pane = Self {
            spec,
            container_extent_px,
            divider_thickness_px,
            primary_px: 0,
            ratio_bp: spec.initial_ratio_bp,
            drag: None,
        };
        pane.apply_ratio_clamped(spec.initial_ratio_bp);
        Ok(pane)
    }

    pub fn spec(&self) -> SplitPaneSpec {
        self.spec
    }

    pub fn orientation(&self) -> SplitPaneOrientation {
        self.spec.orientation
    }

    pub fn container_extent_px(&self) -> u32 {
        self.container_extent_px
    }

    pub fn divider_thickness_px(&self) -> u32 {
        self.divider_thickness_px
    }

    pub fn available_extent_px(&self) -> u32 {
        self.container_extent_px
            .saturating_sub(self.divider_thickness_px)
    }

    pub fn primary_px(&self) -> u32 {
        self.primary_px
    }

    pub fn secondary_px(&self) -> u32 {
        self.available_extent_px().saturating_sub(self.primary_px)
    }

    pub fn ratio_bp(&self) -> u16 {
        self.ratio_bp
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn captured_pointer_id(&self) -> Option<i64> {
        self.drag.map(|d| d.pointer_id)
    }

    pub fn resize_cursor(&self) -> CursorKind {
        match self.spec.orientation {
            SplitPaneOrientation::Horizontal => CursorKind::ColResize,
            SplitPaneOrientation::Vertical => CursorKind::RowResize,
        }
    }

    /// Updates the container extent along the split axis, preserving and clamping the split ratio.
    pub fn resize_container(&mut self, container_extent_px: u32) {
        self.container_extent_px = container_extent_px;
        let ratio = self.ratio_bp;
        self.apply_ratio_clamped(ratio);
    }

    /// Sets the primary pane size in CSS pixels, clamped to `[min_primary_px, available - min_secondary_px]`.
    pub fn set_primary_px(&mut self, primary_px: u32) -> u32 {
        self.primary_px = self.clamp_primary_px(primary_px);
        self.ratio_bp = self.compute_ratio_bp(self.primary_px);
        self.primary_px
    }

    /// Sets the split ratio in basis points (`0..=10_000`), clamping pixel sizes to minimums.
    pub fn set_ratio_bp(&mut self, ratio_bp: u16) -> Result<u32, String> {
        if ratio_bp > BASIS_POINTS_MAX {
            return Err("split pane ratio_bp must be in 0..=10_000".into());
        }
        self.apply_ratio_clamped(ratio_bp);
        Ok(self.primary_px)
    }

    /// Processes a normalized `PointerEventData` on the resize handle.
    pub fn handle_pointer_event(&mut self, event: &PointerEventData) -> SplitPaneOutcome {
        match event.kind {
            PointerEventKind::Down => self.on_pointer_down(event),
            PointerEventKind::Move => self.on_pointer_move(event),
            PointerEventKind::Up => self.on_pointer_up(event),
            PointerEventKind::Cancel => self.on_pointer_cancel(event),
            PointerEventKind::Enter | PointerEventKind::Leave => self.outcome(
                false,
                false,
                false,
                CaptureCommand::None,
                if self.is_dragging() {
                    self.resize_cursor()
                } else {
                    CursorKind::Auto
                },
            ),
        }
    }

    fn on_pointer_down(&mut self, event: &PointerEventData) -> SplitPaneOutcome {
        if event.button != PointerButton::Primary {
            return self.outcome(false, false, false, CaptureCommand::None, CursorKind::Auto);
        }
        let axis = self.axis_coord(event);
        if !axis.is_finite() {
            return self.outcome(false, false, false, CaptureCommand::None, CursorKind::Auto);
        }
        self.drag = Some(SplitDragState {
            pointer_id: event.pointer_id,
            start_axis_px: axis,
            start_primary_px: self.primary_px,
            start_ratio_bp: self.ratio_bp,
        });
        self.outcome(
            false,
            false,
            false,
            CaptureCommand::Acquire {
                pointer_id: event.pointer_id,
            },
            self.resize_cursor(),
        )
    }

    fn on_pointer_move(&mut self, event: &PointerEventData) -> SplitPaneOutcome {
        let Some(drag) = self.drag else {
            return self.outcome(false, false, false, CaptureCommand::None, CursorKind::Auto);
        };
        if drag.pointer_id != event.pointer_id {
            return self.outcome(
                false,
                false,
                false,
                CaptureCommand::None,
                self.resize_cursor(),
            );
        }
        let changed = self.apply_drag_position(drag, self.axis_coord(event));
        self.outcome(
            changed,
            false,
            false,
            CaptureCommand::None,
            self.resize_cursor(),
        )
    }

    fn on_pointer_up(&mut self, event: &PointerEventData) -> SplitPaneOutcome {
        let Some(drag) = self.drag else {
            return self.outcome(false, false, false, CaptureCommand::None, CursorKind::Auto);
        };
        if drag.pointer_id != event.pointer_id {
            return self.outcome(
                false,
                false,
                false,
                CaptureCommand::None,
                self.resize_cursor(),
            );
        }
        let changed = self.apply_drag_position(drag, self.axis_coord(event));
        self.drag = None;
        self.outcome(
            changed,
            true,
            false,
            CaptureCommand::Release {
                pointer_id: event.pointer_id,
            },
            CursorKind::Default,
        )
    }

    fn on_pointer_cancel(&mut self, event: &PointerEventData) -> SplitPaneOutcome {
        let Some(drag) = self.drag else {
            return self.outcome(false, false, false, CaptureCommand::None, CursorKind::Auto);
        };
        if drag.pointer_id != event.pointer_id {
            return self.outcome(
                false,
                false,
                false,
                CaptureCommand::None,
                self.resize_cursor(),
            );
        }
        let changed =
            self.primary_px != drag.start_primary_px || self.ratio_bp != drag.start_ratio_bp;
        self.primary_px = drag.start_primary_px;
        self.ratio_bp = drag.start_ratio_bp;
        self.drag = None;
        self.outcome(
            changed,
            false,
            true,
            CaptureCommand::Release {
                pointer_id: event.pointer_id,
            },
            CursorKind::Default,
        )
    }

    fn apply_drag_position(&mut self, drag: SplitDragState, axis_px: f64) -> bool {
        if !axis_px.is_finite() {
            return false;
        }
        let delta = axis_px - drag.start_axis_px;
        let raw = (f64::from(drag.start_primary_px) + delta).round();
        let target = if raw <= 0.0 {
            0
        } else if raw >= f64::from(u32::MAX) {
            u32::MAX
        } else {
            raw as u32
        };
        let clamped = self.clamp_primary_px(target);
        let changed = clamped != self.primary_px;
        self.primary_px = clamped;
        self.ratio_bp = self.compute_ratio_bp(clamped);
        changed
    }

    fn axis_coord(&self, event: &PointerEventData) -> f64 {
        match self.spec.orientation {
            SplitPaneOrientation::Horizontal => event.x,
            SplitPaneOrientation::Vertical => event.y,
        }
    }

    fn apply_ratio_clamped(&mut self, ratio_bp: u16) {
        let avail = u64::from(self.available_extent_px());
        let raw = ((avail * u64::from(ratio_bp)) + u64::from(BASIS_POINTS_MAX / 2))
            / u64::from(BASIS_POINTS_MAX);
        let clamped = self.clamp_primary_px(raw as u32);
        self.primary_px = clamped;
        self.ratio_bp = if avail == 0 {
            ratio_bp
        } else {
            self.compute_ratio_bp(clamped)
        };
    }

    fn clamp_primary_px(&self, primary_px: u32) -> u32 {
        let avail = self.available_extent_px();
        let min_primary = self.spec.min_primary_px.min(avail);
        let max_primary = avail
            .saturating_sub(self.spec.min_secondary_px)
            .max(min_primary);
        primary_px.clamp(min_primary, max_primary)
    }

    fn compute_ratio_bp(&self, primary_px: u32) -> u16 {
        let avail = u64::from(self.available_extent_px());
        if avail == 0 {
            return self.spec.initial_ratio_bp;
        }
        let bp = ((u64::from(primary_px) * u64::from(BASIS_POINTS_MAX)) + (avail / 2)) / avail;
        bp.min(u64::from(BASIS_POINTS_MAX)) as u16
    }

    fn outcome(
        &self,
        changed: bool,
        committed: bool,
        cancelled: bool,
        capture: CaptureCommand,
        cursor: CursorKind,
    ) -> SplitPaneOutcome {
        SplitPaneOutcome {
            changed,
            dragging: self.is_dragging(),
            committed,
            cancelled,
            capture,
            cursor,
            primary_px: self.primary_px,
            secondary_px: self.secondary_px(),
            ratio_bp: self.ratio_bp,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meari::domain::interaction_events::{EventModifiers, PointerButtons};

    fn ptr(kind: PointerEventKind, x: f64, y: f64, button: PointerButton) -> PointerEventData {
        PointerEventData {
            kind,
            x,
            y,
            local_x: 2.0,
            local_y: 2.0,
            button,
            buttons: if kind == PointerEventKind::Up || kind == PointerEventKind::Cancel {
                PointerButtons::empty()
            } else {
                PointerButtons::from_bits(PointerButtons::PRIMARY)
            },
            modifiers: EventModifiers::default(),
            pointer_id: 7,
        }
    }

    #[test]
    fn horizontal_drag_captures_clamps_and_commits() {
        let spec = SplitPaneSpec {
            orientation: SplitPaneOrientation::Horizontal,
            min_primary_px: 150,
            min_secondary_px: 200,
            initial_ratio_bp: 5_000,
        };
        let mut pane = SplitPane::with_divider_thickness(spec, 1_008, 8).unwrap();
        assert_eq!(pane.available_extent_px(), 1_000);
        assert_eq!(pane.primary_px(), 500);
        assert_eq!(pane.secondary_px(), 500);

        let down = pane.handle_pointer_event(&ptr(
            PointerEventKind::Down,
            504.0,
            100.0,
            PointerButton::Primary,
        ));
        assert!(down.dragging);
        assert_eq!(down.capture, CaptureCommand::Acquire { pointer_id: 7 });
        assert_eq!(down.cursor, CursorKind::ColResize);

        // Drag far right -> clamps at 1000 - 200 = 800
        let right = pane.handle_pointer_event(&ptr(
            PointerEventKind::Move,
            950.0,
            100.0,
            PointerButton::None,
        ));
        assert!(right.changed);
        assert_eq!(right.primary_px, 800);
        assert_eq!(right.secondary_px, 200);
        assert_eq!(right.ratio_bp, 8_000);

        // Drag far left -> clamps at 150
        let left = pane.handle_pointer_event(&ptr(
            PointerEventKind::Move,
            10.0,
            100.0,
            PointerButton::None,
        ));
        assert!(left.changed);
        assert_eq!(left.primary_px, 150);
        assert_eq!(left.secondary_px, 850);
        assert_eq!(left.ratio_bp, 1_500);

        let up = pane.handle_pointer_event(&ptr(
            PointerEventKind::Up,
            254.0,
            100.0,
            PointerButton::Primary,
        ));
        assert!(!up.dragging);
        assert!(up.committed);
        assert_eq!(up.capture, CaptureCommand::Release { pointer_id: 7 });
        assert_eq!(up.cursor, CursorKind::Default);
        assert_eq!(pane.primary_px(), 250);
        assert_eq!(pane.ratio_bp(), 2_500);
    }

    #[test]
    fn vertical_drag_cancel_restores_initial_split_and_releases_capture() {
        let spec = SplitPaneSpec {
            orientation: SplitPaneOrientation::Vertical,
            min_primary_px: 100,
            min_secondary_px: 120,
            initial_ratio_bp: 4_000,
        };
        let mut pane = SplitPane::new(spec, 500).unwrap();
        assert_eq!(pane.primary_px(), 200);

        pane.handle_pointer_event(&ptr(
            PointerEventKind::Down,
            20.0,
            200.0,
            PointerButton::Primary,
        ));
        let moved = pane.handle_pointer_event(&ptr(
            PointerEventKind::Move,
            20.0,
            320.0,
            PointerButton::None,
        ));
        assert_eq!(moved.primary_px, 320);
        assert_eq!(moved.cursor, CursorKind::RowResize);

        let cancelled = pane.handle_pointer_event(&ptr(
            PointerEventKind::Cancel,
            20.0,
            320.0,
            PointerButton::Primary,
        ));
        assert!(cancelled.cancelled);
        assert!(cancelled.changed);
        assert!(!cancelled.dragging);
        assert_eq!(cancelled.capture, CaptureCommand::Release { pointer_id: 7 });
        assert_eq!(pane.primary_px(), 200);
        assert_eq!(pane.ratio_bp(), 4_000);
    }
}
