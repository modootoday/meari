//! Portable overlay bounding rectangles and viewport clamping math.
use meari::domain::overlays::ViewportClampPolicy;
use meari::domain::viewport::Viewport;

/// Screen/viewport-relative rectangle for a floating overlay layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlayBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl OverlayBounds {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_viewport(viewport: &Viewport) -> Self {
        Self {
            x: 0,
            y: 0,
            width: viewport.width,
            height: viewport.height,
        }
    }

    pub fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    pub fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    pub fn contains_point(self, x: i32, y: i32) -> bool {
        let px = i64::from(x);
        let py = i64::from(y);
        px >= i64::from(self.x)
            && px < self.right()
            && py >= i64::from(self.y)
            && py < self.bottom()
    }
}

/// Anchor trigger bounds used by `ViewportClampPolicy::FlipAndShift`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnchorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl AnchorRect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

fn clamp_axis(pos: i64, size: u32, min_edge: i64, max_edge: i64) -> i32 {
    let available = max_edge - min_edge;
    let size = i64::from(size);
    let clamped = if available <= size {
        min_edge
    } else {
        pos.clamp(min_edge, max_edge - size)
    };
    clamped.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Resolves `requested` overlay bounds inside `container` according to `policy`.
pub fn clamp_bounds(
    requested: OverlayBounds,
    anchor: Option<AnchorRect>,
    container: OverlayBounds,
    policy: ViewportClampPolicy,
) -> OverlayBounds {
    match policy {
        ViewportClampPolicy::None => requested,
        ViewportClampPolicy::ClampEdges { margin_px } => {
            let margin = i64::from(margin_px);
            let min_x = i64::from(container.x) + margin;
            let min_y = i64::from(container.y) + margin;
            let max_x = container.right() - margin;
            let max_y = container.bottom() - margin;
            OverlayBounds {
                x: clamp_axis(i64::from(requested.x), requested.width, min_x, max_x),
                y: clamp_axis(i64::from(requested.y), requested.height, min_y, max_y),
                width: requested.width,
                height: requested.height,
            }
        }
        ViewportClampPolicy::FlipAndShift => {
            let min_x = i64::from(container.x);
            let min_y = i64::from(container.y);
            let max_x = container.right();
            let max_y = container.bottom();

            let mut x = i64::from(requested.x);
            let mut y = i64::from(requested.y);
            let w = i64::from(requested.width);
            let h = i64::from(requested.height);

            if x + w > max_x {
                let flipped_x = match anchor {
                    Some(a) => i64::from(a.x) + i64::from(a.width) - w,
                    None => x - w,
                };
                if flipped_x >= min_x {
                    x = flipped_x;
                }
            } else if x < min_x
                && let Some(a) = anchor
            {
                let flipped_x = i64::from(a.x);
                if flipped_x + w <= max_x {
                    x = flipped_x;
                }
            }

            if y + h > max_y {
                let flipped_y = match anchor {
                    Some(a) => i64::from(a.y) - h,
                    None => y - h,
                };
                if flipped_y >= min_y {
                    y = flipped_y;
                }
            } else if y < min_y
                && let Some(a) = anchor
            {
                let flipped_y = i64::from(a.y) + i64::from(a.height);
                if flipped_y + h <= max_y {
                    y = flipped_y;
                }
            }

            OverlayBounds {
                x: clamp_axis(x, requested.width, min_x, max_x),
                y: clamp_axis(y, requested.height, min_y, max_y),
                width: requested.width,
                height: requested.height,
            }
        }
    }
}
