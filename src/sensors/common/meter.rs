//! The meter of the CPU, Memory, Swap and Disk meters: a vertical bar filled
//! from the bottom, with a two-line block beside it.
//!
//! ```text
//! [▮] LABEL
//! [▮] value
//! ```

use super::two_line::{self, Align, TwoLine};
use crate::look::theme::{GRID, Inactive, Theme};
use crate::platform::{Canvas, Color, RectF, TextEngine};
use crate::sensors::DrawCtx;
use crate::sensors::color;
use crate::sensors::format;

/// The meter's width, logical px: wide enough to tell its color.
const BAR_WIDTH: f32 = 2.0 * GRID;
/// Where the text starts.
const TEXT_X: f32 = BAR_WIDTH + GRID;
/// The empty part: the sensor text color, faint enough for each of the theme's status colors to
/// have a contrast of 3:1 with it over the themes' own bar colors, opaque.
const EMPTY_OPACITY: f32 = 0.2;

pub struct Meter {
    text: TwoLine,
    /// The text's width, logical px.
    column: f32,
}

/// The top and bottom of the meter in the sensor's `rect`: a step of the grid from the bar's
/// edges, where the text beside it begins and ends too. The space the user keeps above and below
/// the sensors counts toward it.
fn extent(theme: &Theme, rect: RectF) -> (f32, f32) {
    let space = (GRID - theme.sensor_top).max(0.0);
    (rect.top + space, rect.bottom - space)
}

impl Meter {
    /// A meter showing `label` and `value`. With `percent` the text has room for `100%`, so the
    /// sensors beside it do not move as the value changes.
    pub fn new(
        engine: &dyn TextEngine,
        theme: &Theme,
        label: &str,
        value: &str,
        percent: bool,
    ) -> Self {
        let text = TwoLine::new(engine, theme, label, value);
        let mut column = text.width();
        if percent {
            let full = engine.layout(&format::percent(100.0), &two_line::style(theme));
            column = column.max(full.width());
        }
        Self { text, column }
    }

    /// Logical px, whole.
    pub fn width(&self) -> f32 {
        (TEXT_X + self.column).ceil()
    }

    /// Draws the meter filled to `fraction` (0..1) with `fill`, and the text. An `inactive`
    /// one dims its bar, not its text.
    pub fn draw(
        &self,
        canvas: &mut dyn Canvas,
        cx: &DrawCtx,
        fraction: f32,
        fill: Color,
        inactive: Option<Inactive>,
    ) {
        let r = cx.rect;
        let text = cx.theme.sensor_text;
        let dim = |c: Color| inactive.map_or(c, |how| color::inactive(c, how));
        let (top, bottom) = extent(cx.theme, r);
        let (top, bottom) = (canvas.snap(top), canvas.snap(bottom));
        let (left, right) = (canvas.snap(r.left), canvas.snap(r.left + BAR_WIDTH));
        let empty = text.faded(EMPTY_OPACITY);
        canvas.fill_rect(RectF::new(left, top, right, bottom), dim(empty));
        let fraction = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        let fill_top = canvas.snap(bottom - fraction * (bottom - top));
        if fill_top < bottom {
            canvas.fill_rect(RectF::new(left, fill_top, right, bottom), dim(fill));
        }
        let x = Align::Left(r.left + TEXT_X);
        self.text.draw(canvas, (r.top, r.height()), (x, x), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::theme::StatusColors;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};
    use crate::sensors::test_support::theme;

    fn drawn(meter: &Meter, scale: f32, fraction: f32, inactive: Option<Inactive>) -> String {
        let theme = theme();
        let mut canvas = RecordingCanvas::new(scale);
        let rect = RectF::new(13.0, 0.0, 13.0 + meter.width(), 28.0);
        let fill = theme.sensor_text;
        meter.draw(
            &mut canvas,
            &DrawCtx {
                theme: &theme,
                rect,
            },
            fraction,
            fill,
            inactive,
        );
        canvas.dump()
    }

    #[test]
    fn bar_fill_and_text() {
        let theme = theme();
        let meter = Meter::new(&FixedMetrics, &theme, "CPU", "37%", true);
        // "100%" is 20 px at 10 px (fixed metrics), after the bar's 8 and 4 px.
        assert_eq!(meter.width(), 32.0);
        let dump = drawn(&meter, 1.0, 0.5, None);
        let lines: Vec<&str> = dump.lines().collect();
        // 4 px from the bar's edges: 4..24; half full: 14..24.
        assert_eq!(lines[0], "fill rect 13,4 8×20 #FFFFFF/20%");
        assert_eq!(lines[1], "fill rect 13,14 8×10 #FFFFFF");
        // Both lines start 4 px after it.
        for (line, text, at) in [(2, "\"CPU\"", " at 25,1 "), (3, "\"37%\"", " at 25,14 ")] {
            assert!(
                lines[line].contains(text) && lines[line].contains(at),
                "{dump}"
            );
        }
    }

    #[test]
    fn empty_full_and_inactive() {
        let theme = theme();
        let meter = Meter::new(&FixedMetrics, &theme, "HD", "241.0 GiB", false);
        // 8 + 4 + 9 × 5 px.
        assert_eq!(meter.width(), 57.0);
        let empty = drawn(&meter, 1.0, 0.0, None);
        assert_eq!(empty.lines().filter(|l| l.starts_with("fill")).count(), 1);
        let gray = Color::rgba(0x55, 0x55, 0x55, 1.0);
        let full = drawn(&meter, 1.0, 7.0, Some(Inactive::Colorize(gray)));
        let lines: Vec<&str> = full.lines().collect();
        assert_eq!(lines[0], "fill rect 13,4 8×20 #555555/20%");
        assert_eq!(lines[1], "fill rect 13,4 8×20 #555555", "clamped, inactive");
        assert!(
            lines[2].ends_with("#FFFFFF"),
            "the text keeps its color: {full}"
        );
    }

    #[test]
    fn whole_physical_px_at_150_percent() {
        let theme = theme();
        let meter = Meter::new(&FixedMetrics, &theme, "CPU", "37%", true);
        let dump = drawn(&meter, 1.5, 0.37, None);
        // 13 → 19.5 → 20 physical px, 16.6 → 24.9 → 25: every edge on a whole physical px.
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines[0], "fill rect 13.33,4 8×20 #FFFFFF/20%");
        assert_eq!(lines[1], "fill rect 13.33,16.67 8×7.33 #FFFFFF");
    }

    /// The space above and below the sensors is part of the step from the bar's edges, and a
    /// larger one is all there is.
    #[test]
    fn a_step_from_the_bars_edges() {
        let mut theme = theme();
        for (sensor_top, expected) in [(0.0, (4.0, 24.0)), (3.0, (4.0, 24.0)), (6.0, (6.0, 22.0))] {
            theme.sensor_top = sensor_top;
            let rect = RectF::new(0.0, sensor_top, 40.0, 28.0 - sensor_top);
            assert_eq!(extent(&theme, rect), expected);
        }
    }

    /// WCAG's 3:1 for graphics between every fill the theme gives and the empty part.
    #[test]
    fn the_fill_stands_out_against_the_empty_part() {
        let hex = |s| Color::from_hex(s).expect("a color");
        for (bar, text) in [
            ("#1C1C1F", "#FFFFFF"),
            ("#2A2A2E", "#FFFFFF"),
            ("#F3F3F3", "#1A1A1A"),
        ] {
            let text = hex(text);
            let empty = text.faded(EMPTY_OPACITY).over(hex(bar));
            let status = StatusColors::beside(text);
            for fill in [text, status.good, status.caution, status.critical] {
                let contrast = fill.contrast(empty);
                assert!(contrast >= 3.0, "{bar}: {fill:?} {contrast}");
            }
        }
    }
}
