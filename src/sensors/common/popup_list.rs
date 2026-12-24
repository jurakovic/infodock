//! What the popups' lists share (`folder_browser.rs`, `eject_list.rs`): where a row's icon and
//! text go, and the line between the rows and what stays in place above or below them, which a
//! hint has too over what a click leads to. All of it is whole steps of the theme's grid.

use crate::look::theme::GRID;
use crate::platform::{Bitmap, Canvas, Color, PointF, RectF, TextLayout};

/// A row's icon, as tall as the sensors' own on the modern bar: a height the built-in ones have
/// a drawing for.
pub const ICON: f32 = 5.0 * GRID;
/// The space above and below the icon, and beside it at the row's end; a text that starts or
/// ends a row keeps it too.
pub const INSET: f32 = GRID;
/// A row: the icon with its space. Taller than the 24 px WCAG asks of a pointer's target, and
/// than a line of the largest popup text.
pub const ROW: f32 = ICON + 2.0 * INSET;
/// Where the text after the icon starts.
pub const TEXT_X: f32 = INSET + ICON + 2.0 * GRID;
/// The space between the rows and the header or footer, with a line in its middle.
pub const SEPARATOR: f32 = 2.0 * GRID;

/// The top of `text`, centered vertically in a band `height` tall from `top`, on whole px.
pub fn centered(canvas: &dyn Canvas, top: f32, height: f32, text: &TextLayout) -> f32 {
    canvas.snap(top + (height - text.height()) / 2.0)
}

/// Draws `icon` in the middle of the square cell as tall as a row at `corner`, on whole px.
pub fn draw_icon(canvas: &mut dyn Canvas, icon: &Bitmap, corner: PointF) {
    let scale = canvas.scale();
    let (w, h) = (icon.width() as f32 / scale, icon.height() as f32 / scale);
    let x = canvas.snap(corner.x + (ROW - w) / 2.0);
    let y = canvas.snap(corner.y + (ROW - h) / 2.0);
    canvas.draw_bitmap(icon, RectF::new(x, y, x + w, y + h), 1.0);
}

/// The color of the line over a footer in text of the color `text`: faint, since what is under it
/// reads on its own.
pub fn footer_line(text: Color) -> Color {
    text.with_alpha(text.a * 0.25)
}

/// Draws the line in the middle of the [`SEPARATOR`] from `corner`, `width` long: one logical px
/// in whole physical px.
pub fn draw_separator(canvas: &mut dyn Canvas, corner: PointF, width: f32, color: Color) {
    let thickness = canvas.snap(1.0);
    let top = canvas.snap(corner.y + (SEPARATOR - thickness) / 2.0);
    canvas.fill_rect(
        RectF::new(corner.x, top, corner.x + width, top + thickness),
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::Settings;
    use crate::look::theme::Theme;
    use crate::platform::recording::{DrawOp, RecordingCanvas};
    use crate::platform::{OsAppearance, Shape};
    use crate::sensors::common::icon;
    use crate::sensors::common::icon_set::{BACK, DRIVE, FILE, FOLDER, GLOBE};

    const SCALES: [f32; 8] = [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0];

    #[test]
    fn a_row_is_a_target_as_tall_as_its_text_needs_and_as_the_sensors_icons() {
        // WCAG's least target; Segoe UI's lines are 1.33 times the size, which goes up to 15 px.
        const { assert!(ROW >= 24.0 && ROW >= 15.0 * 1.33) };
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        let bar = RectF::new(0.0, 0.0, 28.0, theme.bar_height as f32);
        let (top, bottom) = theme.graphic(bar);
        assert_eq!(ICON, bottom - top);
    }

    #[test]
    fn rows_are_whole_px_at_every_scale() {
        for scale in SCALES {
            for length in [ROW, ICON, INSET, TEXT_X, SEPARATOR] {
                assert_eq!((length * scale).fract(), 0.0, "{length} at {scale}");
            }
        }
    }

    #[test]
    fn the_built_in_icons_have_a_drawing_as_tall() {
        let px = icon::physical(ICON, 1.0);
        for built_in in [BACK, DRIVE, FILE, FOLDER, GLOBE] {
            let grids: Vec<u32> = built_in.drawings.iter().map(|d| d.grid).collect();
            assert!(grids.contains(&px), "{}: {grids:?}", built_in.name);
        }
    }

    #[test]
    fn the_line_is_in_the_middle_and_sharp() {
        for scale in SCALES {
            let mut canvas = RecordingCanvas::new(scale);
            draw_separator(&mut canvas, PointF::new(0.0, 28.0), 240.0, Color::WHITE);
            let [DrawOp::Fill(Shape::Rect(line), _)] = &canvas.ops[..] else {
                panic!("one line: {:?}", canvas.ops);
            };
            for edge in [line.top * scale, line.bottom * scale] {
                assert!((edge - edge.round()).abs() < 1e-3, "{edge} at {scale}");
            }
            assert!(line.height() * scale > 0.9, "never nothing");
            let (above, below) = (line.top - 28.0, 28.0 + SEPARATOR - line.bottom);
            assert!((above - below).abs() * scale <= 1.001, "{above} {below}");
        }
    }
}
