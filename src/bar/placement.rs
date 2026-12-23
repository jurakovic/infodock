//! Where a hint or popup appears. Pure; all values in logical screen px (physical
//! px divided by the monitor's scale).
//!
//! ```text
//! margin = the theme's space at the bar's ends
//! x = anchor.centerX − w/2, clamped to [M.left + margin, M.right − margin − w]
//! y = barRect.top − h (bar at the bottom: above it) or barRect.bottom (at the top: below it)
//! pointerX = clamp(anchor.centerX − x − pointerW/2, radius + 1, w − radius − 1 − pointerW)
//! ```

use crate::config::model::Edge;
use crate::platform::{Rect, RectF, SizeF};

/// `rect` in logical screen px as physical px at `scale`, for the windows of hints and popups.
pub fn physical_rect(rect: RectF, scale: f32) -> Rect {
    let physical = |v: f32| (v * scale).round() as i32;
    Rect::new(
        physical(rect.left),
        physical(rect.top),
        physical(rect.right),
        physical(rect.bottom),
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The top-left corner of the content (bubble and pointer).
    pub x: f32,
    pub y: f32,
    /// The pointer triangle's left edge, from the content's left edge.
    pub pointer_x: f32,
}

pub struct Anchor {
    /// The sensor.
    pub rect: RectF,
    pub bar: RectF,
    pub monitor: RectF,
    /// The monitor's, physical px per logical px.
    pub scale: f32,
    pub edge: Edge,
}

/// The bubble of a hint or popup, to be placed.
#[derive(Debug, Clone, Copy)]
pub struct Bubble {
    /// With its pointer.
    pub size: SizeF,
    pub pointer_width: f32,
    /// The corners', which the pointer keeps clear of.
    pub radius: f32,
    /// The least space to the monitor's sides.
    pub margin: f32,
}

/// Places a bubble centered over the sensor, as near as the monitor's sides allow.
pub fn place(anchor: &Anchor, bubble: Bubble) -> Placement {
    at(
        anchor,
        bubble,
        anchor_center(anchor) - bubble.size.width / 2.0,
    )
}

/// Places a popup like [`place`], but with its left edge at the sensor's left edge, or its
/// right edge at the sensor's right edge when that would overflow the monitor.
pub fn place_left_edge(anchor: &Anchor, bubble: Bubble) -> Placement {
    let max_x = anchor.monitor.right - bubble.margin - bubble.size.width;
    if anchor.rect.left <= max_x {
        at(anchor, bubble, anchor.rect.left)
    } else {
        place_right_edge(anchor, bubble)
    }
}

/// Placement with the right edge at the sensor's right edge (a [`place_left_edge`] popup
/// being resized while it sits so), kept on the monitor.
pub fn place_right_edge(anchor: &Anchor, bubble: Bubble) -> Placement {
    at(anchor, bubble, anchor.rect.right - bubble.size.width)
}

fn anchor_center(anchor: &Anchor) -> f32 {
    (anchor.rect.left + anchor.rect.right) / 2.0
}

/// A bubble with its left edge at `x`, kept on the monitor, beside the bar and pointing at the
/// sensor's center.
fn at(anchor: &Anchor, bubble: Bubble, x: f32) -> Placement {
    let Bubble {
        size,
        pointer_width,
        radius,
        margin,
    } = bubble;
    let min_x = anchor.monitor.left + margin;
    let max_x = anchor.monitor.right - margin - size.width;
    // `max` last: on a monitor narrower than the content, keep its left edge visible.
    let x = x.min(max_x).max(min_x);
    let y = match anchor.edge {
        Edge::Bottom => anchor.bar.top - size.height,
        Edge::Top => anchor.bar.bottom,
    };
    let low = radius + 1.0;
    let high = size.width - radius - 1.0 - pointer_width;
    let pointer_x = (anchor_center(anchor) - x - pointer_width / 2.0)
        .min(high)
        .max(low);
    Placement { x, y, pointer_x }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(left: f32, right: f32, edge: Edge) -> Anchor {
        let bar = match edge {
            Edge::Bottom => RectF::new(0.0, 1052.0, 1920.0, 1080.0),
            Edge::Top => RectF::new(0.0, 0.0, 1920.0, 28.0),
        };
        Anchor {
            rect: RectF::new(left, bar.top, right, bar.bottom),
            bar,
            monitor: RectF::new(0.0, 0.0, 1920.0, 1080.0),
            scale: 1.0,
            edge,
        }
    }

    const BUBBLE: Bubble = Bubble {
        size: SizeF::new(100.0, 47.0),
        pointer_width: 13.0,
        radius: 8.0,
        margin: 12.0,
    };

    #[test]
    fn centered_above_a_bottom_bar() {
        let p = place(&anchor(900.0, 960.0, Edge::Bottom), BUBBLE);
        // Center 930 → x = 880; the pointer's center is over the sensor's.
        assert_eq!(
            p,
            Placement {
                x: 880.0,
                y: 1005.0,
                pointer_x: 43.5
            }
        );
    }

    #[test]
    fn below_a_top_bar() {
        let p = place(&anchor(900.0, 960.0, Edge::Top), BUBBLE);
        assert_eq!(p.y, 28.0);
    }

    #[test]
    fn popups_can_line_up_with_the_sensors_left_edge() {
        let p = place_left_edge(&anchor(900.0, 960.0, Edge::Bottom), BUBBLE);
        assert_eq!((p.x, p.y), (900.0, 1005.0));
        assert_eq!(p.pointer_x, 23.5, "pointing at the sensor's center");
        // Near the right edge: its right edge at the sensor's.
        let p = place_left_edge(&anchor(1850.0, 1880.0, Edge::Bottom), BUBBLE);
        assert_eq!(p.x, 1780.0);
        // Past the margin either way: kept on the monitor.
        let p = place_left_edge(&anchor(1900.0, 1913.0, Edge::Top), BUBBLE);
        assert_eq!((p.x, p.y), (1808.0, 28.0));
    }

    #[test]
    fn kept_on_screen_with_the_pointer_out_of_the_corner() {
        // The first sensor of a bar: the content lines up with it, as far from the edge.
        let p = place(&anchor(12.0, 33.0, Edge::Bottom), BUBBLE);
        assert_eq!(p.x, 12.0);
        // center 22.5 − 12 − 6.5 = 4 → at least radius + 1: the tip, at 27.5, is still over it.
        assert_eq!(p.pointer_x, 9.0);

        // The last one.
        let p = place(&anchor(1887.0, 1908.0, Edge::Bottom), BUBBLE);
        assert_eq!(p.x + BUBBLE.size.width, 1908.0);
        // At most w − radius − 1 − pointerW = 78.
        assert_eq!(p.pointer_x, 78.0);
    }
}
