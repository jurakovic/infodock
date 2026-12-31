//! The keyboard on the bar, the pure part: which sensor Tab moves the focus ring
//! to, where the focus goes when its sensor is removed, and where and how the ring is drawn.

use crate::platform::{Canvas, Color, RectF, SizeF};

/// How far the ring stays from the bar's edges, logical px.
const RING_INSET: f32 = 0.5;
/// The width of the ring's line and the radius of its outer corners, logical px.
pub(super) const RING_WIDTH: f32 = 2.0;
pub(super) const RING_RADIUS: f32 = 4.0;
/// The contrast the ring needs against the bar on its own: WCAG's 3:1 for focus indicators.
const RING_CONTRAST: f32 = 3.0;
/// The width of the line inside a ring that lacks it, logical px.
pub(super) const INNER_WIDTH: f32 = 1.0;

/// A move of the focus ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Move {
    /// Tab, or Right.
    Next,
    /// Shift+Tab, or Left.
    Previous,
    /// Home.
    First,
    /// End.
    Last,
}

/// The sensor the focus moves to from `current` among `order` (the focusable sensors in visual
/// order); Tab past the last sensor wraps to the first and Shift+Tab before the first to the
/// last. From no sensor (the bar itself), Tab goes to the first and Shift+Tab to the last.
/// `None` on an empty bar.
pub(super) fn step(order: &[String], current: Option<&str>, to: Move) -> Option<String> {
    let last = order.len().checked_sub(1)?;
    let at = current.and_then(|id| order.iter().position(|o| o == id));
    let index = match (to, at) {
        (Move::First, _) | (Move::Next, None) => 0,
        (Move::Last, _) | (Move::Previous, None) => last,
        (Move::Next, Some(i)) => {
            if i == last {
                0
            } else {
                i + 1
            }
        }
        (Move::Previous, Some(i)) => i.checked_sub(1).unwrap_or(last),
    };
    order.get(index).cloned()
}

/// Where the focus is after the layout changed from `old` to `new` (both in focus order) while
/// `current` had it: still on it if it remains; else on the sensor that followed it and
/// remains, which took its place; else on the nearest one before it; else on the bar itself.
pub(super) fn after_change(old: &[String], new: &[String], current: &str) -> Option<String> {
    if new.iter().any(|id| id == current) {
        return Some(current.to_owned());
    }
    let at = old.iter().position(|id| id == current)?;
    let remains = |id: &&String| new.contains(id);
    old[at + 1..]
        .iter()
        .find(remains)
        .or_else(|| old[..at].iter().rev().find(remains))
        .cloned()
}

/// The focus ring's outer edges on a bar of `size` logical px, a whole number of `canvas`'
/// physical px: around the sensor at `place` (its x and width), or around the whole bar when no
/// sensor has the focus. The line inside them is centered a little beyond the sensor, in the
/// gap, so it does not cover the sensor's edges where the gap has room for it. The edges are on
/// whole physical px: the distances from the sensor and from the bar's edges are rounded, not
/// each edge, so they are the same on either side.
pub(super) fn ring(canvas: &dyn Canvas, place: Option<(f32, f32)>, size: SizeF, gap: f32) -> RectF {
    let inset = canvas.snap(RING_INSET);
    let bar = RectF::from_size(size).inset(inset);
    match place {
        Some((x, width)) => {
            let reach = canvas.snap((gap / 2.0).min(3.0) + RING_WIDTH / 2.0);
            RectF::new(
                (canvas.snap(x) - reach).max(bar.left),
                bar.top,
                (canvas.snap(x + width) + reach).min(bar.right),
                bar.bottom,
            )
        }
        None => bar,
    }
}

/// The color of the line drawn just inside the ring when the accent is too close to the bar's
/// `background` for the ring to show on its own (an accent like the bar's color, or black on a
/// dark bar): white or black, whichever stands out more from the background. `None` when the
/// accent has the contrast.
pub(super) fn inner_line(accent: Color, background: Color) -> Option<Color> {
    (accent.contrast(background) < RING_CONTRAST).then(|| background.black_or_white())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::recording::RecordingCanvas;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn tab_goes_through_the_sensors_and_wraps() {
        let order = ids(&["a", "b", "c"]);
        let next = |from| step(&order, from, Move::Next);
        let previous = |from| step(&order, from, Move::Previous);
        assert_eq!(next(None).as_deref(), Some("a"), "from the bar: the first");
        assert_eq!(next(Some("a")).as_deref(), Some("b"));
        assert_eq!(
            next(Some("c")).as_deref(),
            Some("a"),
            "past the last: wraps"
        );
        assert_eq!(
            previous(None).as_deref(),
            Some("c"),
            "from the bar: the last"
        );
        assert_eq!(previous(Some("b")).as_deref(), Some("a"));
        assert_eq!(
            previous(Some("a")).as_deref(),
            Some("c"),
            "before the first: wraps"
        );
        assert_eq!(step(&order, Some("b"), Move::First).as_deref(), Some("a"));
        assert_eq!(step(&order, Some("b"), Move::Last).as_deref(), Some("c"));
        // A sensor that is no longer there counts as none.
        assert_eq!(next(Some("gone")).as_deref(), Some("a"));
        assert_eq!(step(&[], None, Move::Next), None, "an empty bar");
        assert_eq!(step(&[], Some("a"), Move::Previous), None);
    }

    #[test]
    fn a_removed_sensors_focus_goes_to_the_one_that_took_its_place() {
        let old = ids(&["a", "b", "c"]);
        assert_eq!(after_change(&old, &old, "b").as_deref(), Some("b"));
        assert_eq!(
            after_change(&old, &ids(&["c", "a", "b"]), "b").as_deref(),
            Some("b"),
            "moved: it keeps the focus"
        );
        assert_eq!(
            after_change(&old, &ids(&["a", "c"]), "b").as_deref(),
            Some("c")
        );
        assert_eq!(
            after_change(&old, &ids(&["a"]), "b").as_deref(),
            Some("a"),
            "nothing after it: the one before"
        );
        assert_eq!(
            after_change(&old, &ids(&["a", "b"]), "c").as_deref(),
            Some("b")
        );
        assert_eq!(after_change(&old, &[], "b"), None, "the bar emptied");
        assert_eq!(
            after_change(&old, &ids(&["x"]), "b"),
            None,
            "nothing it knew remains"
        );
    }

    #[test]
    fn the_ring_surrounds_the_sensor_or_the_bar() {
        let canvas = RecordingCanvas::new(1.0);
        let size = SizeF::new(1000.0, 28.0);
        let ring = |place, gap| ring(&canvas, place, size, gap);
        assert_eq!(
            ring(Some((100.0, 50.0)), 8.0),
            RectF::new(96.0, 1.0, 154.0, 27.0),
            "its line centered in the gap, at most 3 px from the sensor"
        );
        assert_eq!(
            ring(Some((100.0, 50.0)), 2.0),
            RectF::new(98.0, 1.0, 152.0, 27.0),
            "in the middle of a narrow gap"
        );
        assert_eq!(
            ring(Some((100.0, 50.0)), 1.0),
            RectF::new(98.0, 1.0, 152.0, 27.0),
            "not over the sensor, and as far from it on either side"
        );
        assert_eq!(
            ring(Some((0.0, 40.0)), 8.0),
            RectF::new(1.0, 1.0, 44.0, 27.0),
            "kept inside the bar"
        );
        assert_eq!(ring(None, 8.0), RectF::new(1.0, 1.0, 999.0, 27.0));
    }

    #[test]
    fn the_ring_gets_a_line_where_the_accent_is_close_to_the_bar() {
        let blue = Color::rgba(0x00, 0x78, 0xD4, 1.0);
        let dark = Color::rgba(0x20, 0x20, 0x20, 1.0);
        let light = Color::rgba(0xF3, 0xF3, 0xF3, 1.0);
        assert_eq!(
            inner_line(blue, dark),
            None,
            "the default blue on a dark bar"
        );
        assert_eq!(inner_line(blue, light), None, "and on a light bar");
        assert_eq!(
            inner_line(Color::BLACK, dark),
            Some(Color::WHITE),
            "black on a dark bar: a white line"
        );
        assert_eq!(
            inner_line(Color::rgba(0xE0, 0xE0, 0xE0, 1.0), light),
            Some(Color::BLACK),
            "a pale accent on a light bar: a black line"
        );
        let navy = Color::rgba(0x1F, 0x3A, 0x5F, 1.0);
        assert!(
            inner_line(navy, Color::BLACK).is_some(),
            "a dark accent on a black bar"
        );
    }
}
