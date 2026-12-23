//! The two-line block: a small label line above a value line, both in the sensor
//! font at its small size (modern 10 px, classic 9 px), with tabular digits so changing values
//! do not shift the bar.

use crate::look::theme::Theme;
use crate::platform::{Canvas, Color, PointF, TextEngine, TextLayout, TextStyle};

/// Where a line goes: starting at an x, or ending at one (right-aligned), logical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left(f32),
    Right(f32),
}

/// Two laid-out lines.
pub struct TwoLine {
    pub top: TextLayout,
    pub bottom: TextLayout,
}

/// The text style of both lines.
pub fn style(theme: &Theme) -> TextStyle {
    TextStyle::new(&theme.sensor_font, theme.small_size).tabular()
}

/// The baselines of two lines in a strip `height` tall, from the metrics of `line`, laid out in
/// their font. The lines are as far apart as the font sets them, and what they show, from the
/// top of the upper line's capitals to the lower line's baseline, is centered: nothing hangs
/// below the baseline of a number. In a strip too low for that the lines move together, down to
/// 1 px between them.
pub fn baselines(line: &TextLayout, height: f32) -> [f32; 2] {
    let caps = line.cap_height();
    let apart = line.height().min(height - caps).max(caps + 1.0);
    let upper = (height - apart + caps) / 2.0;
    [upper, upper + apart]
}

impl TwoLine {
    pub fn new(text: &dyn TextEngine, theme: &Theme, top: &str, bottom: &str) -> Self {
        let style = style(theme);
        Self {
            top: text.layout(top, &style),
            bottom: text.layout(bottom, &style),
        }
    }

    /// The wider line's width.
    pub fn width(&self) -> f32 {
        self.top.width().max(self.bottom.width())
    }

    /// Draws both lines in `color`; `strip` is the sensor rect's top and height.
    pub fn draw(
        &self,
        canvas: &mut dyn Canvas,
        strip: (f32, f32),
        (top, bottom): (Align, Align),
        color: Color,
    ) {
        let [first, second] = baselines(&self.top, strip.1);
        for (layout, align, baseline) in [(&self.top, top, first), (&self.bottom, bottom, second)] {
            let x = match align {
                Align::Left(x) => x,
                Align::Right(x) => x - layout.width(),
            };
            let y = canvas.snap(strip.0 + baseline - layout.baseline());
            canvas.draw_text(layout, PointF::new(canvas.snap(x), y), color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::Settings;
    use crate::platform::OsAppearance;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};

    /// As much room above the label's capitals as below the value's baseline, with the lines
    /// as far apart as the font sets them while they fit.
    #[test]
    fn what_the_lines_show_is_centered() {
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        // Fixed metrics at 10 px: a line is 12.5 px, a capital 7.
        let line = FixedMetrics.layout("CPU", &style(&theme));
        for (height, apart) in [
            (48.0, 12.5),
            (28.0, 12.5),
            (22.0, 12.5),
            (16.0, 9.0),
            (12.0, 8.0),
        ] {
            let [upper, lower] = baselines(&line, height);
            assert!(
                (lower - upper - apart).abs() < 1e-4,
                "{height}: {upper} {lower}"
            );
            let (above, below) = (upper - 7.0, height - lower);
            assert!((above - below).abs() < 1e-4, "{height}: {above} {below}");
        }
    }

    #[test]
    fn draws_a_label_and_a_right_aligned_value() {
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        let block = TwoLine::new(&FixedMetrics, &theme, "CPU", "37%");
        // Fixed metrics: 5 px per character at 10 px.
        assert_eq!(block.width(), 15.0);
        let mut canvas = RecordingCanvas::new(1.0);
        let white = Color::WHITE;
        block.draw(
            &mut canvas,
            (0.0, 28.0),
            (Align::Left(8.0), Align::Right(32.0)),
            white,
        );
        let dump = canvas.dump();
        let lines: Vec<&str> = dump.lines().collect();
        // Baselines (11.25 and 23.75) minus the fixed metrics' baseline (the font size), snapped.
        assert!(lines[0].starts_with("text \"CPU\""), "{dump}");
        assert!(lines[0].contains(" 10px at 8,1 "), "{dump}");
        assert!(lines[1].contains(" 10px at 17,14 "), "{dump}");
    }
}
