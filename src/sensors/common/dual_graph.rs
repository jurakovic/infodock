//! The dual graph of the CPU dual graph and the Network Graph: the plot split into
//! two halves with a 2 px gap; the top series grows up from the middle, the bottom one down
//! from the middle (`flip`) or up from the bottom edge.

use super::graph::{self, Columns, Growth};
use super::history::History;
use crate::platform::{Canvas, RectF};

/// One series: its values, what counts as full (the owning sensor's scale) and its color.
pub struct Series<'a> {
    pub history: &'a History,
    pub max: f32,
    pub columns: Columns,
}

/// Between the halves, logical px: wide enough to read as the line both series start from, also
/// where their colors are close.
const GAP: f32 = 2.0;

/// The two halves of `plot` at `scale`: equally tall in whole physical px, with [`GAP`] between
/// them, and what a whole px each leaves over.
pub fn halves(plot: RectF, scale: f32) -> (RectF, RectF) {
    let scale = scale.max(f32::EPSILON);
    let height = (plot.height() * scale).round();
    let gap = (GAP * scale).round();
    let half = ((height - gap) / 2.0).floor().max(0.0) / scale;
    (
        RectF::new(plot.left, plot.top, plot.right, plot.top + half),
        RectF::new(plot.left, plot.bottom - half, plot.right, plot.bottom),
    )
}

/// Draws both series in `plot` (over a backdrop the caller drew).
pub fn draw(canvas: &mut dyn Canvas, plot: RectF, top: &Series, bottom: &Series, flip: bool) {
    let (upper, lower) = halves(plot, canvas.scale());
    graph::draw_columns(canvas, upper, top.history, top.max, top.columns, Growth::Up);
    let growth = if flip { Growth::Down } else { Growth::Up };
    graph::draw_columns(
        canvas,
        lower,
        bottom.history,
        bottom.max,
        bottom.columns,
        growth,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Color;
    use crate::platform::recording::RecordingCanvas;

    fn history(value: f32) -> History {
        let mut h = History::new(10);
        h.push(value);
        h
    }

    #[test]
    fn halves_with_a_gap() {
        // A 28 px bar: the plot is 20 px, so two halves of 9 px around the 2 px gap.
        let plot = RectF::new(0.0, 4.0, 50.0, 24.0);
        let (upper, lower) = halves(plot, 1.0);
        assert_eq!(upper, RectF::new(0.0, 4.0, 50.0, 13.0));
        assert_eq!(lower, RectF::new(0.0, 15.0, 50.0, 24.0));
        // At 150 % the plot is 30 physical px: halves of 13 and a gap of 4, one more than 3.
        let (upper, lower) = halves(plot, 1.5);
        assert_eq!(upper.height() * 1.5, 13.0);
        assert_eq!(lower.top, 24.0 - 13.0 / 1.5);
        // A classic 25 px bar: 17 px, halves of 7 around 3 px.
        let classic = RectF::new(0.0, 4.0, 50.0, 21.0);
        let (upper, lower) = halves(classic, 1.0);
        assert_eq!((upper.bottom, lower.top), (11.0, 14.0));
    }

    #[test]
    fn top_grows_up_and_bottom_down_unless_unflipped() {
        let plot = RectF::new(0.0, 0.0, 10.0, 21.0);
        let (receive, send) = (history(1.0), history(0.5));
        let blue = Columns::Solid(Color::rgba(0x40, 0x80, 0xC0, 0.86));
        let white = Columns::Solid(Color::WHITE.with_alpha(0.86));
        let top = Series {
            history: &receive,
            max: 1.0,
            columns: blue,
        };
        let bottom = Series {
            history: &send,
            max: 1.0,
            columns: white,
        };
        let mut canvas = RecordingCanvas::new(1.0);
        draw(&mut canvas, plot, &top, &bottom, true);
        assert_eq!(
            canvas.dump(),
            "fill rect 9,0 1×9 #4080C0/86%\nfill rect 9,12 1×5 #FFFFFF/86%\n"
        );
        let mut canvas = RecordingCanvas::new(1.0);
        draw(&mut canvas, plot, &top, &bottom, false);
        assert!(
            canvas.dump().ends_with("fill rect 9,17 1×4 #FFFFFF/86%\n"),
            "{}",
            canvas.dump()
        );
    }
}
