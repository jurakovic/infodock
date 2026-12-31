//! Drawing types shared by the bar logic and the platform renderers. Everything is
//! in logical px; renderers map it to physical px with the window's scale.

use super::bitmap::Bitmap;
use super::text::TextLayout;

/// A color with straight (not premultiplied) alpha, each channel 0–1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self::rgba(0, 0, 0, 0.0);
    pub const BLACK: Self = Self::rgba(0, 0, 0, 1.0);
    pub const WHITE: Self = Self::rgba(255, 255, 255, 1.0);

    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    /// Parses `#RRGGBB` (any case).
    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self::rgba(channel(0)?, channel(2)?, channel(4)?, 1.0))
    }

    /// `#RRGGBB`, or `#RRGGBB/AA%` when not opaque; for logs and draw-call snapshots.
    pub fn to_hex(self) -> String {
        let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        let rgb = format!(
            "#{:02X}{:02X}{:02X}",
            channel(self.r),
            channel(self.g),
            channel(self.b)
        );
        if self.a >= 1.0 {
            rgb
        } else {
            format!("{rgb}/{}%", (self.a.clamp(0.0, 1.0) * 100.0).round())
        }
    }

    /// The same color with alpha `a` (0–1).
    pub fn with_alpha(self, a: f32) -> Self {
        Self {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    /// The same color with its alpha multiplied by `opacity` (0–1).
    pub fn faded(self, opacity: f32) -> Self {
        self.with_alpha(self.a * opacity)
    }

    /// The relative luminance of the color (WCAG 2): 0 for black to 1 for white; alpha is
    /// ignored.
    pub fn luminance(self) -> f32 {
        0.2126 * to_linear(self.r) + 0.7152 * to_linear(self.g) + 0.0722 * to_linear(self.b)
    }

    /// The contrast ratio between two colors (WCAG 2): 1 for the same luminance to 21 for
    /// black on white; alpha is ignored.
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Black or white, whichever has the higher contrast with the color.
    pub fn black_or_white(self) -> Self {
        if self.contrast(Self::BLACK) >= self.contrast(Self::WHITE) {
            Self::BLACK
        } else {
            Self::WHITE
        }
    }

    /// The opaque color it makes, drawn with its alpha over an opaque `under`.
    pub fn over(self, under: Self) -> Self {
        let blend = |over: f32, under: f32| over * self.a + under * (1.0 - self.a);
        Self {
            r: blend(self.r, under.r),
            g: blend(self.g, under.g),
            b: blend(self.b, under.b),
            a: 1.0,
        }
    }

    /// The color as one that stands out from an opaque `background` by a contrast of `ratio`
    /// when drawn over it at `opacity`: itself if it does, otherwise lighter or darker by the
    /// least whole percent of the way to white or black that is enough. White or black where
    /// even that is not.
    pub fn standing_out(self, background: Self, opacity: f32, ratio: f32) -> Self {
        let far = background.black_or_white();
        let drawn = |color: Self| color.with_alpha(opacity).over(background);
        (0..=100)
            .map(|percent| self.mix(far, percent as f32 / 100.0))
            .find(|color| drawn(*color).contrast(background) >= ratio)
            .unwrap_or(far)
    }

    /// The color `share` (0–1) of the way to `other`, as they are at the ends. It is mixed in
    /// OKLab, where equal steps look equally far apart, so what lies between two colors is
    /// neither muddy nor darker than both. (OKLab is a linear map of the cube roots below, so
    /// mixing those is the same.)
    pub fn mix(self, other: Self, share: f32) -> Self {
        let share = share.clamp(0.0, 1.0);
        if share == 0.0 {
            return self;
        }
        if share == 1.0 {
            return other;
        }
        let cones = |c: Self| {
            let [r, g, b] = [c.r, c.g, c.b].map(to_linear);
            [
                0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b,
                0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b,
                0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b,
            ]
            .map(f32::cbrt)
        };
        let between = |from: f32, to: f32| from + (to - from) * share;
        let (from, to) = (cones(self), cones(other));
        let [l, m, s] = [0, 1, 2].map(|i| between(from[i], to[i]).powi(3));
        let [r, g, b] = [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
        .map(from_linear);
        Self {
            r,
            g,
            b,
            a: between(self.a, other.a),
        }
    }
}

/// An sRGB channel (0–1) as linear light.
fn to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light as an sRGB channel, clamped to 0–1.
fn from_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SizeF {
    pub width: f32,
    pub height: f32,
}

impl SizeF {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn from_size(size: SizeF) -> Self {
        Self::new(0.0, 0.0, size.width, size.height)
    }

    /// The rectangle at `origin` with `size`.
    pub fn at(origin: PointF, size: SizeF) -> Self {
        Self::new(
            origin.x,
            origin.y,
            origin.x + size.width,
            origin.y + size.height,
        )
    }

    pub fn width(&self) -> f32 {
        self.right - self.left
    }

    pub fn height(&self) -> f32 {
        self.bottom - self.top
    }

    /// Shrunk by `d` on every side (grown for negative `d`).
    pub fn inset(&self, d: f32) -> Self {
        Self::new(self.left + d, self.top + d, self.right - d, self.bottom - d)
    }
}

/// A color stop of a gradient; `offset` runs from 0 (start) to 1 (end).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Color,
}

/// What shapes and lines are painted with.
#[derive(Debug, Clone, PartialEq)]
pub enum Brush {
    Solid(Color),
    /// Colors change along the line from `start` to `end`; beyond its ends the end colors
    /// continue. Only CI's screenshots draw with it.
    #[cfg_attr(not(test), allow(dead_code))]
    Linear {
        start: PointF,
        end: PointF,
        stops: Vec<GradientStop>,
    },
}

impl From<Color> for Brush {
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Rect(RectF),
    RoundedRect {
        rect: RectF,
        radius: f32,
    },
    /// A closed polygon.
    Polygon(Vec<PointF>),
}

/// Drawing operations, in logical px. Implemented by Direct2D on Windows and by the
/// recording canvas in tests and on other OSes.
pub trait Canvas {
    /// Physical px per logical px.
    fn scale(&self) -> f32;
    fn fill(&mut self, shape: &Shape, brush: &Brush);
    /// Outlines `shape` with a line `width` px wide, centered on its edge.
    fn stroke(&mut self, shape: &Shape, brush: &Brush, width: f32);
    /// Only the canvas specimen (CI's screenshots of the renderer) draws lines.
    #[cfg_attr(not(test), allow(dead_code))]
    fn draw_line(&mut self, from: PointF, to: PointF, brush: &Brush, width: f32);
    /// Draws `layout` with the top-left corner of its box at `origin`.
    fn draw_text(&mut self, layout: &TextLayout, origin: PointF, color: Color);
    /// Draws `bitmap` scaled into `dest` with `opacity` (0–1).
    fn draw_bitmap(&mut self, bitmap: &Bitmap, dest: RectF, opacity: f32);
    /// Restricts drawing to `rect` until the matching [`Canvas::pop`].
    fn push_clip(&mut self, rect: RectF);
    /// Composes everything drawn until the matching [`Canvas::pop`] as one layer with `opacity`
    /// (0–1), e.g. for fades.
    fn push_opacity(&mut self, opacity: f32);
    /// Ends the latest clip or opacity layer. Layers still open when a frame ends are closed.
    fn pop(&mut self);

    fn fill_rect(&mut self, rect: RectF, color: Color) {
        self.fill(&Shape::Rect(rect), &Brush::Solid(color));
    }

    /// Outlines a rounded rectangle with a line `width` px wide that lies wholly inside
    /// `edges`, whose corners have `radius`: sharp where the edges and the width are whole
    /// physical px, which a line centered on such edges is only when it is an even number of
    /// them wide.
    fn outline(&mut self, edges: RectF, radius: f32, width: f32, color: Color) {
        let shape = Shape::RoundedRect {
            rect: edges.inset(width / 2.0),
            radius: radius - width / 2.0,
        };
        self.stroke(&shape, &Brush::Solid(color), width);
    }

    /// `value` rounded to whole physical px, for crisp edges and text baselines.
    fn snap(&self, value: f32) -> f32 {
        let scale = self.scale();
        (value * scale).round() / scale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_ratios_as_wcag_gives_them() {
        assert!((Color::BLACK.contrast(Color::WHITE) - 21.0).abs() < 1e-4);
        assert!((Color::WHITE.contrast(Color::BLACK) - 21.0).abs() < 1e-4);
        let gray = Color::rgba(0x77, 0x77, 0x77, 1.0);
        assert!((gray.contrast(gray) - 1.0).abs() < 1e-6);
        // #777777 on white is just under 4.5:1 (4.48).
        assert!((gray.contrast(Color::WHITE) - 4.48).abs() < 0.01);
        assert_eq!(gray.luminance(), gray.with_alpha(0.2).luminance());
    }

    #[test]
    fn black_or_white_is_the_one_that_contrasts_more() {
        let of = |r, g, b| Color::rgba(r, g, b, 1.0).black_or_white();
        assert_eq!(of(255, 255, 255), Color::BLACK);
        assert_eq!(of(0, 0, 0), Color::WHITE);
        // Where both give 4.58:1, between #757575 and #767676.
        assert_eq!(of(0x75, 0x75, 0x75), Color::WHITE);
        assert_eq!(of(0x76, 0x76, 0x76), Color::BLACK);
        // Saturated colors by how light they look: red and green take black, blue white.
        assert_eq!(of(255, 0, 0), Color::BLACK);
        assert_eq!(of(0, 255, 0), Color::BLACK);
        assert_eq!(of(0, 0, 255), Color::WHITE);
    }

    #[test]
    fn mixing_keeps_the_ends_and_looks_even_between_them() {
        let (green, yellow) = (
            Color::rgba(0x6C, 0xCB, 0x5F, 1.0),
            Color::rgba(0xFC, 0xE1, 0x00, 0.5),
        );
        assert_eq!(green.mix(yellow, 0.0), green);
        assert_eq!(green.mix(yellow, 1.0), yellow);
        assert_eq!(green.mix(yellow, 0.5).a, 0.75);
        // OKLab's middle gray: a lightness of 0.5 is a luminance of 0.5³.
        let gray = Color::BLACK.mix(Color::WHITE, 0.5);
        assert!((gray.luminance() - 0.125).abs() < 1e-3);
        assert_eq!(gray.to_hex(), "#636363");
        // Blue lightens to a lighter blue, not to violet: green stays well above red.
        assert_eq!(
            Color::rgba(0, 0, 255, 1.0).mix(Color::WHITE, 0.5).to_hex(),
            "#74A3FF"
        );
    }

    #[test]
    fn a_color_stands_out_after_the_least_change_that_is_enough() {
        let blue = Color::rgba(0x00, 0x78, 0xD4, 1.0);
        assert_eq!(blue.standing_out(Color::BLACK, 1.0, 4.5), blue, "4.64:1");
        let dark = Color::rgba(0x20, 0x20, 0x24, 1.0);
        let lighter = blue.standing_out(dark, 1.0, 4.5);
        assert_eq!(lighter.to_hex(), "#3A8ADB", "3.7:1 as it was");
        assert!((4.5..4.6).contains(&lighter.contrast(dark)));
        // Fainter columns need a lighter color to show as well.
        let faint = blue.standing_out(dark, 0.5, 4.5);
        assert!(faint.luminance() > lighter.luminance());
        let drawn = faint.with_alpha(0.5).over(dark);
        assert_eq!(drawn.a, 1.0);
        assert!((4.5..4.7).contains(&drawn.contrast(dark)));
        // Darker on a light background; no color reaches 7:1 on a middle gray.
        let light = Color::rgba(0xF3, 0xF3, 0xF3, 1.0);
        let darker = blue.standing_out(light, 1.0, 4.5);
        assert!(darker.luminance() < blue.luminance());
        let gray = Color::rgba(0x80, 0x80, 0x80, 1.0);
        assert_eq!(blue.standing_out(gray, 1.0, 7.0), Color::BLACK);
    }

    #[test]
    fn parses_hex_colors() {
        let c = Color::from_hex("#1c1C1F").expect("valid color");
        assert_eq!(c, Color::rgba(0x1C, 0x1C, 0x1F, 1.0));
        assert_eq!(Color::from_hex("1C1C1F"), None);
        assert_eq!(Color::from_hex("#1C1C1"), None);
        assert_eq!(Color::from_hex("#GG0000"), None);
    }

    #[test]
    fn formats_hex_colors() {
        assert_eq!(Color::rgba(0x1C, 0x1C, 0x1F, 1.0).to_hex(), "#1C1C1F");
        assert_eq!(Color::WHITE.with_alpha(0.08).to_hex(), "#FFFFFF/8%");
    }

    #[test]
    fn alpha_is_clamped() {
        assert_eq!(Color::rgba(1, 2, 3, 1.0).with_alpha(1.5).a, 1.0);
        assert_eq!(Color::rgba(1, 2, 3, 1.0).with_alpha(-1.0).a, 0.0);
        assert_eq!(Color::WHITE.with_alpha(0.5).faded(0.5).a, 0.25);
    }

    #[test]
    fn rect_helpers() {
        let r = RectF::at(PointF::new(2.0, 3.0), SizeF::new(10.0, 4.0));
        assert_eq!(r, RectF::new(2.0, 3.0, 12.0, 7.0));
        assert_eq!((r.width(), r.height()), (10.0, 4.0));
        assert_eq!(r.inset(1.0), RectF::new(3.0, 4.0, 11.0, 6.0));
    }
}
