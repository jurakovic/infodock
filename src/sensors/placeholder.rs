//! Placeholders for layout entries that cannot run here: a type this version does
//! not know (kept in the config unchanged, e.g. from a newer version), or a type whose
//! capabilities this system lacks. They draw a dimmed, outlined label and explain themselves in
//! their hint.

use super::{DrawCtx, HintContent, LayoutCtx, Sensor, SensorCtx};
use crate::i18n::{t, t_args};
use crate::platform::{Canvas, PointF, RectF, TextLayout, TextStyle};

/// Space between the outline and the label.
const PAD: f32 = 4.0;
/// Space between the outline and the top and bottom of the sensors' strip.
const SPACE: f32 = 3.0;
/// The radius of the outline's outer corners.
const RADIUS: f32 = 3.5;

#[derive(Debug, Clone, PartialEq)]
enum Missing {
    /// The type id is not registered.
    Unknown,
    /// The type needs a capability this system lacks.
    Unsupported,
}

pub struct Placeholder {
    /// The type's name, or its id when unknown.
    label: String,
    missing: Missing,
    layout: Option<TextLayout>,
}

impl Placeholder {
    /// For a type id that is not registered.
    pub fn unknown(kind: &str) -> Self {
        Self {
            label: kind.to_owned(),
            missing: Missing::Unknown,
            layout: None,
        }
    }

    /// For a registered type that cannot run on this system; `name` is its localized name.
    pub fn unsupported(name: String) -> Self {
        Self {
            label: name,
            missing: Missing::Unsupported,
            layout: None,
        }
    }

    fn message(&self) -> String {
        match self.missing {
            Missing::Unknown => t_args("sensor.placeholder.unknown", &[("type", &self.label)]),
            Missing::Unsupported => t("app.notAvailable"),
        }
    }
}

impl Sensor for Placeholder {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let style = TextStyle::new(&cx.theme.sensor_font, cx.theme.small_size);
        let layout = cx.text.layout(&self.label, &style);
        let width = (layout.width() + 2.0 * PAD).ceil();
        self.layout = Some(layout);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let r = cx.rect;
        let color = cx.theme.sensor_text;
        // On whole physical px, and so is the line's width, one logical px. The strip has as much
        // of the bar below it as above, so its top and bottom add up to the bar's height, which
        // is whole physical px: the outline's bottom mirrors its top, where rounding both would
        // move it down when they fall on half a px.
        let top = canvas.snap(r.top) + canvas.snap(SPACE);
        let frame = RectF::new(
            canvas.snap(r.left),
            top,
            canvas.snap(r.right),
            r.top + r.bottom - top,
        );
        canvas.outline(frame, RADIUS, canvas.snap(1.0), color.faded(0.3));
        if let Some(layout) = &self.layout {
            let y = canvas.snap(r.top + (r.height() - layout.height()) / 2.0);
            canvas.draw_text(layout, PointF::new(r.left + PAD, y), color.faded(0.55));
        }
    }

    fn hint(&self, _cx: &SensorCtx) -> Option<HintContent> {
        Some(HintContent::Text(self.message()))
    }

    fn inactive(&self) -> bool {
        true
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        self.message()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::recording::RecordingCanvas;
    use crate::sensors::test_support::{Harness, first};

    #[test]
    fn draws_a_dimmed_outlined_label() {
        let h = Harness::new();
        let theme = &h.theme;
        let mut sensor = Placeholder::unknown("cpu-graph");
        let width = sensor.measure(&h.layout());
        // 9 characters × 5 px + 2 × 4 px.
        assert_eq!(width, 53.0);
        let mut canvas = RecordingCanvas::new(1.0);
        sensor.draw(
            &mut canvas,
            &DrawCtx {
                theme,
                rect: first(53.0),
            },
        );
        assert_eq!(
            canvas.dump(),
            "stroke rounded 12.5,3.5 52×21 r3 #FFFFFF/30% w1\n\
             text \"cpu-graph\" Segoe UI Variable Text 600 10px at 16,8 #FFFFFF/55%\n"
        );
        assert!(sensor.inactive());
    }

    #[test]
    fn its_outline_is_sharp_at_every_scale() {
        let h = Harness::new();
        let theme = &h.theme;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0] {
            // The first sensor's place and, off the whole physical px, the next one's; with each
            // space the bar can leave above and below its sensors.
            let spaces = (0u8..=6).map(f32::from);
            for (left, space) in spaces.flat_map(|space| [(12.0, space), (66.0, space)]) {
                let mut sensor = Placeholder::unknown("cpu-graph");
                let width = sensor.measure(&h.layout());
                let rect = RectF::new(left, space, left + width, 28.0 - space);
                let mut canvas = RecordingCanvas::new(scale);
                sensor.draw(&mut canvas, &DrawCtx { theme, rect });
                let outlines = canvas.sharp_outlines();
                let [(edges, _, line)] = outlines[..] else {
                    panic!("{scale}: one outline: {outlines:?}");
                };
                assert!(near(line * scale, scale.round()), "{scale}: {line}");
                // As wide as the sensor, and in the middle of the bar.
                for (edge, side) in [(edges.left, rect.left), (edges.right, rect.right)] {
                    assert!((edge - side).abs() * scale < 0.501, "{scale}: {edges:?}");
                }
                let top = (space * scale).round() + (3.0 * scale).round();
                assert!(near(edges.top * scale, top), "{scale}, {space}: {edges:?}");
                let below = 28.0 - edges.bottom;
                assert!(near(edges.top, below), "{scale}, {space}: {edges:?}");
            }
        }
    }

    #[test]
    fn explains_itself() {
        let unknown = Placeholder::unknown("rss");
        assert_eq!(
            unknown.message(),
            "This sensor (rss) is not available in this version of Infodock."
        );
        let unsupported = Placeholder::unsupported("Wi-Fi Signal".into());
        assert_eq!(unsupported.message(), "Not available on this system");
    }
}
