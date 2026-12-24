//! A hint's block laid out (INTERNALS.md, Hints and popups): the title over a picture and rows of
//! a label at the left edge and its values lined up at the right one, and what a click leads to
//! under a line, as a popup's footer is.

use crate::look::theme::{GRID, Theme};
use crate::platform::{Canvas, Font, PointF, SizeF, TextEngine, TextLayout, TextStyle};
use crate::sensors::common::popup_list::{self, SEPARATOR};
use crate::sensors::hint::{Figure, HintBlock};

/// The least space between a label and its value, and between two values: as wide as a line of
/// text is tall at the default size, so that it is plainly wider than a space inside a value.
const COLUMN_GAP: f32 = 4.0 * GRID;
/// The space between the title, with its note, and what follows.
const TITLE_GAP: f32 = GRID;
/// The space between a picture and the rows.
const FIGURE_GAP: f32 = 2.0 * GRID;
/// The title's weight, or the popup font's own where that is heavier.
const TITLE_WEIGHT: u16 = 600;

pub struct BlockLayout {
    /// The texts with their top-left corners, from the block's.
    texts: Vec<(TextLayout, PointF)>,
    /// The picture with its top-left corner.
    figure: Option<(Box<dyn Figure>, PointF)>,
    /// The top of the space with the line over what a click leads to.
    footer: Option<f32>,
    size: SizeF,
}

impl BlockLayout {
    pub fn new(mut block: HintBlock, engine: &dyn TextEngine, theme: &Theme) -> Self {
        // Digits as wide as each other: the values line up, and a changing one stays in place.
        let style = TextStyle::new(&theme.popup_font, theme.popup_font_size).tabular();
        let text = |text: &str| engine.layout(text, &style);
        let line = text("Ag").height();

        // A title alone is a hint like any one-line one.
        let alone = block.note.is_none()
            && block.figure.is_none()
            && block.rows.is_empty()
            && block.click.is_none();
        let title = if alone {
            text(&block.title)
        } else {
            let font = Font {
                weight: theme.popup_font.weight.max(TITLE_WEIGHT),
                ..theme.popup_font.clone()
            };
            engine.layout(&block.title, &TextStyle::new(&font, theme.popup_font_size))
        };
        let note = block.note.as_deref().map(text);
        let heads = block.heads.as_ref().map(|[value, detail]| {
            let detail = Some(text(detail));
            (text(""), text(value), detail)
        });
        let rows = block.rows.iter().map(|row| {
            let detail = row.detail.as_deref().map(text);
            (text(&row.label), text(&row.value), detail)
        });
        let rows: Vec<_> = heads.into_iter().chain(rows).collect();
        let click = block.click.as_ref();
        let click = click.map(|row| (text(&row.label), text(&row.value)));

        let figure = block.figure.take().map(|mut figure| {
            let size = figure.layout(engine, theme);
            (figure, size)
        });

        let widest = |widths: &mut dyn Iterator<Item = f32>| widths.fold(0.0, f32::max);
        let labels = widest(&mut rows.iter().map(|(label, ..)| label.width()));
        let values = widest(&mut rows.iter().map(|(_, value, _)| value.width()));
        let details = rows.iter().filter_map(|(.., detail)| detail.as_ref());
        // The second values with the space before them.
        let details = widest(&mut details.map(|detail| COLUMN_GAP + detail.width()));
        let columns = labels + COLUMN_GAP + values + details;
        let mut width = title
            .width()
            .max(if rows.is_empty() { 0.0 } else { columns });
        width = width.max(note.as_ref().map_or(0.0, TextLayout::width));
        if let Some((label, target)) = &click {
            width = width.max(label.width() + COLUMN_GAP + target.width());
        }
        width = width.max(figure.as_ref().map_or(0.0, |(_, size)| size.width));
        let width = width.ceil();

        let mut texts = vec![(title, PointF::new(0.0, 0.0))];
        let mut y = line;
        if let Some(note) = note {
            texts.push((note, PointF::new(0.0, y)));
            y += line;
        }
        if figure.is_some() || !rows.is_empty() {
            y += TITLE_GAP;
        }
        let figure = figure.map(|(figure, size)| {
            let at = PointF::new((width - size.width) / 2.0, y);
            y += size.height + if rows.is_empty() { 0.0 } else { FIGURE_GAP };
            (figure, at)
        });
        for (label, value, detail) in rows {
            let x = width - details - value.width();
            texts.push((label, PointF::new(0.0, y)));
            texts.push((value, PointF::new(x, y)));
            if let Some(detail) = detail {
                let x = width - detail.width();
                texts.push((detail, PointF::new(x, y)));
            }
            y += line;
        }
        let footer = click.map(|(label, target)| {
            let top = y;
            y += SEPARATOR;
            let x = width - target.width();
            texts.push((label, PointF::new(0.0, y)));
            texts.push((target, PointF::new(x, y)));
            y += line;
            top
        });
        Self {
            texts,
            figure,
            footer,
            size: SizeF::new(width, y),
        }
    }

    pub fn size(&self) -> SizeF {
        self.size
    }

    pub fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme) {
        let color = theme.popup_text;
        for (text, at) in &self.texts {
            let x = canvas.snap(origin.x + at.x);
            let y = canvas.snap(origin.y + at.y);
            canvas.draw_text(text, PointF::new(x, y), color);
        }
        if let Some((figure, at)) = &self.figure {
            let x = canvas.snap(origin.x + at.x);
            let y = canvas.snap(origin.y + at.y);
            figure.draw(canvas, PointF::new(x, y), theme);
        }
        if let Some(top) = self.footer {
            let right = canvas.snap(origin.x + self.size.width);
            popup_list::draw_separator(
                canvas,
                PointF::new(origin.x, origin.y + top),
                right - origin.x,
                popup_list::footer_line(color),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::RectF;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};
    use crate::sensors::test_support::{Harness, theme};

    fn drawn(block: HintBlock, scale: f32, theme: &Theme) -> (SizeF, String) {
        let layout = BlockLayout::new(block, &FixedMetrics, theme);
        let mut canvas = RecordingCanvas::new(scale);
        layout.draw(&mut canvas, PointF::new(0.0, 0.0), theme);
        (layout.size(), canvas.dump())
    }

    /// Where the text `text` is drawn, as the canvas writes it.
    fn place<'a>(dump: &'a str, text: &str) -> &'a str {
        let start = format!("text {text:?} ");
        let line = dump.lines().find(|line| line.starts_with(&start));
        let line = line.unwrap_or_else(|| panic!("no {text:?} in {dump}"));
        let (_, at) = line.split_once(" at ").expect("a place");
        at.split_once(' ').expect("a color").0
    }

    fn row(label: &str, value: &str) -> [String; 2] {
        [label.to_owned(), value.to_owned()]
    }

    fn usage(h: &Harness) -> HintBlock {
        HintBlock::new("Memory")
            .usage(5 << 30, 32 << 30, 15.6, Default::default())
            .click(&h.ctx(), || "Task Manager".into())
    }

    #[test]
    fn labels_start_at_the_left_and_values_end_at_the_right() {
        // 12 px popup text: 6 px per character, 15 px lines.
        let (size, dump) = drawn(usage(&Harness::new()), 1.0, &theme());
        // "Total" 30 px, "27.0 GiB" 48 and "16%" 18, with 16 px between them.
        assert_eq!(size.width, 30.0 + 16.0 + 48.0 + 16.0 + 18.0);
        // The title, 4 px, three rows, 8 px with the line, what a click leads to.
        assert_eq!(size.height, 15.0 + 4.0 + 3.0 * 15.0 + 8.0 + 15.0);
        assert_eq!(place(&dump, "Memory"), "0,0");
        assert_eq!(place(&dump, "Used"), "0,19");
        // A shorter value ends where the longer ones do, and one without a second value stays
        // in its column.
        assert_eq!(place(&dump, "5.0 GiB"), "52,19");
        assert_eq!(place(&dump, "27.0 GiB"), "46,34");
        assert_eq!(place(&dump, "32.0 GiB"), "46,49");
        assert_eq!(place(&dump, "16%"), "110,19");
        assert_eq!(place(&dump, "84%"), "110,34");
        assert_eq!(place(&dump, "Click"), "0,72");
        assert_eq!(place(&dump, "Task Manager"), "56,72");
        // The line over it, from edge to edge.
        assert!(dump.contains("fill rect 0,68 128×1 #FFFFFF/25%"), "{dump}");
    }

    #[test]
    fn the_title_is_strong_over_something_else() {
        let theme = theme();
        let weight = |block: HintBlock| {
            let (_, dump) = drawn(block, 1.0, &theme);
            let title = dump.lines().next().unwrap_or_default().to_owned();
            assert_eq!(
                dump.matches(" 600 ").count(),
                title.matches(" 600 ").count()
            );
            title.contains(" 600 12px ")
        };
        assert!(weight(HintBlock::new("Drive E:").note("Not connected")));
        assert!(!weight(HintBlock::new("Drive E:")), "alone, as any line");
        // A bold popup font keeps its weight.
        let mut bold = theme.clone();
        bold.popup_font.weight = 700;
        let (_, dump) = drawn(HintBlock::new("Drive E:").note("Not connected"), 1.0, &bold);
        assert_eq!(dump.matches(" 700 ").count(), 2, "{dump}");
    }

    #[test]
    fn a_wide_title_or_note_leaves_its_room_beside_the_labels() {
        let [label, value] = row("Band", "5 GHz");
        let note = "A note that is longer than the row";
        let block = HintBlock::new("Wi-Fi").note(note).row(label, value);
        let (size, dump) = drawn(block, 1.0, &theme());
        assert_eq!(size.width, 34.0 * 6.0);
        assert_eq!(place(&dump, note), "0,15");
        assert_eq!(place(&dump, "Band"), "0,34");
        assert_eq!(place(&dump, "5 GHz"), "174,34");
    }

    #[test]
    fn heads_stand_over_the_values_they_name() {
        let [label, now] = row("Receive", "1.2 MiB/s");
        let top = Some("11.8 MiB/s".to_owned());
        let block = HintBlock::new("Wi-Fi")
            .heads("Now".into(), "Full height".into())
            .facts(label, [Some(now), top]);
        assert_eq!(
            block.spoken(),
            "Wi-Fi, Receive: Now 1.2 MiB/s, Full height 11.8 MiB/s"
        );
        let (size, dump) = drawn(block, 1.0, &theme());
        // "Receive" 42 px, "1.2 MiB/s" 54, "Full height" 66.
        assert_eq!(size.width, 42.0 + 16.0 + 54.0 + 16.0 + 66.0);
        assert_eq!(place(&dump, "Now"), "94,19");
        assert_eq!(place(&dump, "1.2 MiB/s"), "58,34");
        assert_eq!(place(&dump, "Full height"), "128,19");
        assert_eq!(place(&dump, "11.8 MiB/s"), "134,34");
    }

    /// A square with a side of so many px.
    struct Square(f32);

    impl Figure for Square {
        fn layout(&mut self, _text: &dyn TextEngine, _theme: &Theme) -> SizeF {
            SizeF::new(self.0, self.0)
        }

        fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme) {
            let corner = (origin.x + self.0, origin.y + self.0);
            let rect = RectF::new(origin.x, origin.y, corner.0, corner.1);
            canvas.fill_rect(rect, theme.popup_text);
        }
    }

    #[test]
    fn a_picture_stands_in_the_middle_between_the_title_and_the_rows() {
        let [label, value] = row("Week", "42");
        let block = |side| HintBlock::new("Today").figure(Box::new(Square(side)));
        // Wider than "Week" and "42" need, 24 + 16 + 12 px: the rows reach its edges.
        let (size, dump) = drawn(block(60.0).row(label.clone(), value.clone()), 1.0, &theme());
        assert_eq!(size, SizeF::new(60.0, 15.0 + 4.0 + 60.0 + 8.0 + 15.0));
        assert!(dump.contains("fill rect 0,19 60×60 "), "{dump}");
        assert_eq!(place(&dump, "Week"), "0,87");
        assert_eq!(place(&dump, "42"), "48,87");
        let (size, dump) = drawn(block(20.0).row(label, value), 1.0, &theme());
        assert_eq!(size.width, 52.0);
        assert!(dump.contains("fill rect 16,19 20×20 "), "{dump}");
        // Alone under the title.
        assert_eq!(drawn(block(20.0), 1.0, &theme()).0.height, 39.0);
    }

    #[test]
    fn everything_starts_on_whole_px() {
        let (_, dump) = drawn(usage(&Harness::new()), 1.25, &theme());
        for line in dump.lines().filter(|line| line.starts_with("text ")) {
            let (_, at) = line.split_once(" at ").expect("a place");
            let at = at.split_once(' ').expect("a color").0;
            for length in at.split(',') {
                let physical = 1.25 * length.parse::<f32>().expect("a number");
                assert!((physical - physical.round()).abs() < 0.02, "{line}");
            }
        }
    }
}
