//! The hover hint: its bubble with a pointer triangle toward the sensor, around a block of a
//! title and rows (`hint_block.rs`) or plain lines of text, placed by `placement.rs`; and when
//! it shows and hides ([`Hover`]), which `thread/hover.rs` carries out in the hint window.

use std::time::Duration;

use super::hint_block::BlockLayout;
use super::placement::{
    Anchor, Bubble, Placement, physical_rect, place, place_left_edge, place_right_edge,
};
use crate::config::model::Edge;
use crate::look::theme::{GRID, Theme};
use crate::platform::{
    Brush, Canvas, Color, PointF, Rect, RectF, Shape, SizeF, TextEngine, TextLayout, TextStyle,
};
use crate::sensors::HintContent;
use crate::sensors::popup::PopupAlign;

/// The narrowest bubble, for a hint of a letter or two: its pointer takes a third of the width
/// at most, so it still looks like a bubble.
const MIN_WIDTH: f32 = 10.0 * GRID;
/// The pointer triangle's width and height, which is drawn as whole physical px.
pub(super) const POINTER: SizeF = SizeF::new(13.0, 7.0);
/// The shadow's reach around the bubble; also the window's margin when there is a shadow, as
/// whole physical px.
const SHADOW: f32 = 6.0;

/// Plain text laid out in lines.
pub struct HintText {
    lines: Vec<TextLayout>,
    line_height: f32,
    size: SizeF,
}

impl HintText {
    pub fn new(text: &str, engine: &dyn TextEngine, theme: &Theme) -> Self {
        let style = TextStyle::new(&theme.popup_font, theme.popup_font_size);
        let lines: Vec<TextLayout> = text
            .split('\n')
            .map(|line| engine.layout(line, &style))
            .collect();
        let line_height = engine.layout("Ag", &style).height();
        let width = lines.iter().map(TextLayout::width).fold(0.0, f32::max);
        let size = SizeF::new(width.ceil(), lines.len() as f32 * line_height);
        Self {
            lines,
            line_height,
            size,
        }
    }

    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, color: Color) {
        for (i, line) in self.lines.iter().enumerate() {
            let y = canvas.snap(origin.y + i as f32 * self.line_height);
            canvas.draw_text(line, PointF::new(origin.x, y), color);
        }
    }
}

/// What a hint shows, laid out.
pub enum HintBody {
    Text(HintText),
    Block(BlockLayout),
}

impl HintBody {
    /// Lays out `content`; `None` for empty text, which shows no hint.
    pub fn new(content: HintContent, engine: &dyn TextEngine, theme: &Theme) -> Option<Self> {
        match content {
            HintContent::Text(text) if text.is_empty() => None,
            HintContent::Text(text) => Some(Self::Text(HintText::new(&text, engine, theme))),
            HintContent::Block(block) => Some(Self::Block(BlockLayout::new(block, engine, theme))),
        }
    }

    pub fn size(&self) -> SizeF {
        match self {
            Self::Text(text) => text.size,
            Self::Block(block) => block.size(),
        }
    }

    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme) {
        match self {
            Self::Text(text) => text.draw(canvas, origin, theme.popup_text),
            Self::Block(block) => block.draw(canvas, origin, theme),
        }
    }
}

/// The hint window's geometry for one hint, or the popup window's for a popup:
/// both are the same bubble with its pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HintFrame {
    /// The window, in logical screen px.
    pub window: RectF,
    /// The bubble, from the window's top-left corner.
    pub bubble: RectF,
    /// Where the content starts, from the window's top-left corner.
    pub content: PointF,
    /// The pointer triangle's left edge, from the bubble's left edge, and its height.
    pub pointer_x: f32,
    pub pointer_height: f32,
    /// The pointer points down (the bar is at the bottom).
    pub down: bool,
}

impl HintFrame {
    /// Places a hint whose content is `size` at `anchor`.
    pub fn new(size: SizeF, anchor: &Anchor, theme: &Theme) -> Self {
        Self::framed(size, anchor, theme, theme.hint_pad, PopupAlign::Center)
    }

    /// Places content of `size` with `padding` around it in its bubble, lined up with the
    /// sensor as `align` says: hints and popups alike. In a bubble wider than that needs, the
    /// content is centered. The bubble starts on a whole physical px of the window, and so
    /// does the content of one that is not wider, the paddings being on the grid.
    pub fn framed(
        size: SizeF,
        anchor: &Anchor,
        theme: &Theme,
        padding: SizeF,
        align: PopupAlign,
    ) -> Self {
        let bubble = SizeF::new(
            (size.width + 2.0 * padding.width).max(MIN_WIDTH),
            size.height + 2.0 * padding.height,
        );
        // Neither the shadow nor the pointer is on the grid.
        let whole = |length: f32| (length * anchor.scale).round() / anchor.scale;
        let pointer_height = whole(POINTER.height);
        let placed = Bubble {
            size: SizeF::new(bubble.width, bubble.height + pointer_height),
            pointer_width: POINTER.width,
            radius: theme.popup_radius,
            margin: theme.pad,
        };
        let place = match align {
            PopupAlign::Center => place,
            PopupAlign::LeftEdge => place_left_edge,
            PopupAlign::RightEdge => place_right_edge,
        };
        let Placement { x, y, pointer_x } = place(anchor, placed);
        let margin = if theme.popup_shadow {
            whole(SHADOW)
        } else {
            0.0
        };
        let down = anchor.edge == Edge::Bottom;
        let top = margin + if down { 0.0 } else { pointer_height };
        Self {
            window: RectF::new(
                x - margin,
                y - margin,
                x + placed.size.width + margin,
                y + placed.size.height + margin,
            ),
            bubble: RectF::new(margin, top, margin + bubble.width, top + bubble.height),
            content: PointF::new(
                margin + (bubble.width - size.width) / 2.0,
                top + padding.height,
            ),
            pointer_x,
            pointer_height,
            down,
        }
    }
}

/// The bubble with its pointer as one polygon-free pair of shapes, in `color`.
fn fill_bubble(canvas: &mut dyn Canvas, frame: &HintFrame, radius: f32, grow: f32, color: Color) {
    let b = frame.bubble.inset(-grow);
    canvas.fill(
        &Shape::RoundedRect {
            rect: b,
            radius: radius + grow,
        },
        &Brush::Solid(color),
    );
    let left = frame.bubble.left + frame.pointer_x - grow;
    let right = left + POINTER.width + 2.0 * grow;
    let tip_x = (left + right) / 2.0;
    let points = if frame.down {
        let base = frame.bubble.bottom;
        vec![
            PointF::new(left, base - 1.0),
            PointF::new(right, base - 1.0),
            PointF::new(tip_x, base + frame.pointer_height + grow),
        ]
    } else {
        let base = frame.bubble.top;
        vec![
            PointF::new(left, base + 1.0),
            PointF::new(right, base + 1.0),
            PointF::new(tip_x, base - frame.pointer_height - grow),
        ]
    };
    canvas.fill(&Shape::Polygon(points), &Brush::Solid(color));
}

/// A hint's text as the hint window's title, which screen readers read: its lines joined by
/// commas.
pub fn spoken(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let lines: Vec<&str> = lines.into_iter().filter(|line| !line.is_empty()).collect();
    lines.join(", ")
}

/// A hint ready to show: its content laid out and framed beside its sensor.
/// The bar shows it in the hint window; the screenshots and the hint budget draw it the same
/// way.
pub struct Prepared {
    pub frame: HintFrame,
    pub body: HintBody,
    /// The monitor's scale, which it is framed for.
    scale: f32,
}

impl Prepared {
    /// `content` beside `anchor`; `None` when it is empty.
    pub fn new(
        content: HintContent,
        text: &dyn TextEngine,
        anchor: &Anchor,
        theme: &Theme,
    ) -> Option<Self> {
        let body = HintBody::new(content, text, theme)?;
        let frame = HintFrame::new(body.size(), anchor, theme);
        Some(Self {
            frame,
            body,
            scale: anchor.scale,
        })
    }

    /// The hint window, physical screen px.
    pub fn rect(&self) -> Rect {
        physical_rect(self.frame.window, self.scale)
    }

    /// Draws the hint into a cleared canvas the size of its window.
    pub fn paint(&self, canvas: &mut dyn Canvas, theme: &Theme) {
        let content = self.frame.content;
        paint_bubble(canvas, &self.frame, theme);
        let origin = PointF::new(canvas.snap(content.x), content.y);
        self.body.draw(canvas, origin, theme);
    }
}

/// Draws the bubble with its pointer and shadow, the frame of hints and popups, into a
/// cleared canvas the size of the frame's window.
pub fn paint_bubble(canvas: &mut dyn Canvas, frame: &HintFrame, theme: &Theme) {
    let radius = theme.popup_radius;
    if theme.popup_shadow {
        // A soft shadow: rings fading outward.
        let steps = SHADOW as usize;
        for step in (1..=steps).rev() {
            let alpha = 0.035 * (steps + 1 - step) as f32 / steps as f32;
            fill_bubble(
                canvas,
                frame,
                radius,
                step as f32,
                Color::BLACK.with_alpha(alpha),
            );
        }
    }
    fill_bubble(canvas, frame, radius, 0.0, theme.popup_background);
}

/// What came to a sensor, or left them all, and so moves the hint (see [`Hover`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mover {
    Pointer,
    /// The keyboard's focus ring, moved by a key.
    Ring,
}

/// What the bar does about the hint after an event (see [`Hover`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Idle,
    /// Show this sensor's hint now, or swap the shown hint for it.
    Show(String),
    /// Hide the hint now and stop the hint timer.
    Hide,
    /// Run the hint timer for this long; [`Hover::timer`] follows.
    Wait(Duration),
    StopWaiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Show,
    Hide,
}

/// When the hint shows and hides: after the show delay over a sensor, until the
/// hide delay after the pointer left it; moving to another sensor while a hint is shown swaps
/// it at once, and one without a hint, such as a Spacer, is then passed like the gap between
/// two sensors. The keyboard's focus ring, as a key moves it, moves the hint like the pointer. A
/// click, a press, a menu or a drag dismisses it: the pointer, which also moves within a sensor,
/// brings it back only after leaving the sensor, a key whenever it moves the ring to one.
#[derive(Debug, Default)]
pub struct Hover {
    /// The sensor under the pointer, with or without a hint.
    pointer: Option<String>,
    /// The sensor under the pointer or with the focus ring, whichever moved last, with or
    /// without a hint.
    under: Option<String>,
    /// The sensor whose hint is to show: the one in `under` if it may show one, or none after
    /// the hint was closed; still the ring's while the pointer moves on a dismissed sensor.
    hovered: Option<String>,
    /// The sensor whose hint is shown.
    shown: Option<String>,
    pending: Option<Pending>,
    /// The pointer brings no hint until it leaves the sensor in `pointer`, wherever the ring
    /// is meanwhile.
    dismissed: bool,
}

impl Hover {
    /// The sensor whose hint is shown.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// The pointer moved on sensor `id`, or the focus ring came to it; `None`: over no sensor
    /// (or hints are off). `has_hint` is asked only while another sensor's hint is shown.
    pub fn over(
        &mut self,
        mover: Mover,
        id: Option<&str>,
        has_hint: impl FnOnce(&str) -> bool,
        show_delay: Duration,
        hide_delay: Duration,
    ) -> Step {
        if self.under.as_deref() != id {
            self.under = id.map(str::to_owned);
        }
        if mover == Mover::Pointer {
            if self.pointer.as_deref() != id {
                self.pointer = id.map(str::to_owned);
                self.dismissed = false;
            }
            // A hint shown or on its way now is the ring's.
            if self.dismissed {
                return Step::Idle;
            }
        }
        // With no hint shown, one without a hint counts too: it may have one, such as after
        // its first reading, by the time the show delay is over.
        let id = id.filter(|id| self.shown.as_deref().is_none_or(|s| s == *id) || has_hint(id));
        if self.hovered.as_deref() == id {
            return Step::Idle;
        }
        self.hovered = id.map(str::to_owned);
        match (&self.shown, &self.hovered) {
            (Some(shown), Some(hovered)) if shown == hovered => {
                // Back over the shown sensor within the hide delay.
                self.pending = None;
                Step::StopWaiting
            }
            (Some(_), Some(hovered)) => {
                self.pending = None;
                self.shown = Some(hovered.clone());
                Step::Show(hovered.clone())
            }
            (Some(_), None) => {
                self.pending = Some(Pending::Hide);
                Step::Wait(hide_delay)
            }
            (None, Some(_)) => {
                self.pending = Some(Pending::Show);
                Step::Wait(show_delay)
            }
            (None, None) => {
                self.pending = None;
                Step::StopWaiting
            }
        }
    }

    /// The pointer left the bar.
    pub fn leave(&mut self, hide_delay: Duration) -> Step {
        self.over(Mover::Pointer, None, |_| false, Duration::ZERO, hide_delay)
    }

    /// The hint timer is due.
    pub fn timer(&mut self) -> Step {
        match self.pending.take() {
            Some(Pending::Show) => match &self.hovered {
                Some(hovered) => {
                    self.shown = Some(hovered.clone());
                    Step::Show(hovered.clone())
                }
                None => Step::Idle,
            },
            Some(Pending::Hide) => {
                self.shown = None;
                Step::Hide
            }
            None => Step::Idle,
        }
    }

    /// A click, a press, a menu or a drag, on the sensor the pointer or the ring came to last.
    pub fn dismiss(&mut self) -> Step {
        if self.under == self.pointer {
            self.dismissed = true;
        }
        self.close()
    }

    /// The keyboard left the bar: the hint closes, but that dismisses no sensor, and only the
    /// pointer is left.
    pub fn keyboard_left(&mut self) -> Step {
        self.under.clone_from(&self.pointer);
        self.close()
    }

    fn close(&mut self) -> Step {
        self.hovered = None;
        self.pending = None;
        match self.shown.take() {
            Some(_) => Step::Hide,
            None => Step::StopWaiting,
        }
    }

    /// The hint that was to be shown has no content: nothing is shown.
    pub fn nothing_shown(&mut self) {
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::Settings;
    use crate::platform::OsAppearance;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};

    fn theme(shadow: bool) -> Theme {
        let mut s = Settings::modern();
        s.popups.shadow = shadow;
        Theme::resolve(&s, OsAppearance::default())
    }

    fn anchor(edge: Edge) -> Anchor {
        let bar = match edge {
            Edge::Bottom => RectF::new(0.0, 1052.0, 1920.0, 1080.0),
            Edge::Top => RectF::new(0.0, 0.0, 1920.0, 28.0),
        };
        Anchor {
            rect: RectF::new(900.0, bar.top, 960.0, bar.bottom),
            bar,
            monitor: RectF::new(0.0, 0.0, 1920.0, 1080.0),
            scale: 1.0,
            edge,
        }
    }

    #[test]
    fn a_hint_is_read_as_one_line() {
        assert_eq!(spoken("My logo\n\nSecond line"), "My logo, Second line");
        assert_eq!(spoken("Infodock 1.0"), "Infodock 1.0");
    }

    #[test]
    fn lines_stand_under_each_other() {
        // 12 px popup text: 6 px per character, 15 px lines.
        let text = HintText::new("A line\nA longer line", &FixedMetrics, &theme(true));
        assert_eq!(text.size, SizeF::new(78.0, 30.0));
    }

    #[test]
    fn frame_above_a_bottom_bar_with_a_shadow_margin() {
        let theme = theme(true);
        let text = HintText::new("Infodock 1.0", &FixedMetrics, &theme);
        let frame = HintFrame::new(text.size, &anchor(Edge::Bottom), &theme);
        // Bubble 72 + 24 wide, 15 + 16 tall, pointer 7 below it; 6 px of shadow around.
        assert_eq!(frame.bubble, RectF::new(6.0, 6.0, 102.0, 37.0));
        assert_eq!(frame.content, PointF::new(18.0, 14.0));
        assert_eq!((frame.window.width(), frame.window.height()), (108.0, 50.0));
        // The pointer ends at the bar: 1052 − 38 = 1014, minus the margin.
        assert_eq!(frame.window.top, 1008.0);
        assert!(frame.down);
    }

    #[test]
    fn frame_below_a_top_bar_without_shadow() {
        let theme = theme(false);
        let text = HintText::new("x", &FixedMetrics, &theme);
        let frame = HintFrame::new(text.size, &anchor(Edge::Top), &theme);
        // The narrowest bubble, the letter centered in it, with the pointer above it.
        assert_eq!(frame.bubble, RectF::new(0.0, 7.0, 40.0, 38.0));
        assert_eq!(frame.content, PointF::new(17.0, 15.0));
        assert_eq!(frame.window.top, 28.0);
        assert!(!frame.down);
    }

    #[test]
    fn the_bubble_and_its_text_start_on_whole_px() {
        let theme = theme(true);
        let anchor = Anchor {
            scale: 1.25,
            ..anchor(Edge::Bottom)
        };
        let content = HintContent::Text("Infodock 1.0".into());
        let hint = Prepared::new(content, &FixedMetrics, &anchor, &theme).expect("not empty");
        let physical = |v: f32| v * 1.25;
        let HintFrame {
            bubble, content, ..
        } = hint.frame;
        // 7.5 px of shadow drawn as 8, then 15 and 10 px of padding.
        assert_eq!((physical(bubble.left), physical(bubble.top)), (8.0, 8.0));
        assert_eq!((physical(content.x), physical(content.y)), (23.0, 18.0));
        // The window reaches those 8 px over the bar, whose top is at 1315.
        assert_eq!(hint.rect().bottom, 1323);
    }

    #[test]
    fn paints_bubble_pointer_and_text() {
        let theme = theme(false);
        let content = HintContent::Text("Hi".into());
        let hint = Prepared::new(content, &FixedMetrics, &anchor(Edge::Bottom), &theme)
            .expect("not empty");
        assert_eq!(hint.rect(), Rect::new(910, 1014, 950, 1052));
        let mut canvas = RecordingCanvas::new(1.0);
        hint.paint(&mut canvas, &theme);
        let dump = canvas.dump();
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("fill rounded 0,0 40×31 r8 #202024/92%"));
        assert!(lines[1].starts_with("fill polygon"));
        assert!(lines[2].starts_with("text \"Hi\" Segoe UI Variable Text 400 12px at 14,8"));
    }

    const SHOW: Duration = Duration::from_millis(400);
    const HIDE: Duration = Duration::from_millis(300);

    /// The pointer over a sensor; each has a hint but the spacers.
    fn over(h: &mut Hover, id: Option<&str>) -> Step {
        h.over(
            Mover::Pointer,
            id,
            |id| !id.starts_with("spacer"),
            SHOW,
            HIDE,
        )
    }

    fn ring_on(h: &mut Hover, id: &str) -> Step {
        h.over(Mover::Ring, Some(id), |_| true, SHOW, HIDE)
    }

    #[test]
    fn shows_after_the_delay_and_hides_after_leaving() {
        let mut h = Hover::default();
        assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW));
        assert_eq!(over(&mut h, Some("a")), Step::Idle);
        assert_eq!(h.timer(), Step::Show("a".into()));
        assert_eq!(h.shown(), Some("a"));
        assert_eq!(over(&mut h, None), Step::Wait(HIDE));
        assert_eq!(h.timer(), Step::Hide);
        assert_eq!(h.shown(), None);
    }

    #[test]
    fn leaving_before_the_delay_shows_nothing() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        assert_eq!(h.leave(HIDE), Step::StopWaiting);
        assert_eq!(h.timer(), Step::Idle);
    }

    #[test]
    fn swaps_at_once_between_sensors() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        h.timer();
        // Through a gap between sensors, within the hide delay.
        assert_eq!(over(&mut h, None), Step::Wait(HIDE));
        assert_eq!(over(&mut h, Some("b")), Step::Show("b".into()));
        assert_eq!(h.timer(), Step::Idle, "the hide was canceled");
        // Back to b's hint after a short excursion: it stays.
        over(&mut h, None);
        assert_eq!(over(&mut h, Some("b")), Step::StopWaiting);
        assert_eq!(h.shown(), Some("b"));
    }

    #[test]
    fn a_sensor_without_hint_is_like_a_gap_on_the_way() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        h.timer();
        // One hide delay from a on, however many of them and gaps follow.
        assert_eq!(over(&mut h, Some("spacer1")), Step::Wait(HIDE));
        assert_eq!(over(&mut h, Some("spacer1")), Step::Idle);
        assert_eq!(over(&mut h, None), Step::Idle);
        assert_eq!(over(&mut h, Some("spacer2")), Step::Idle);
        assert_eq!(h.shown(), Some("a"));
        assert_eq!(over(&mut h, Some("b")), Step::Show("b".into()));
        // Back to b within the hide delay: its hint stays.
        assert_eq!(over(&mut h, Some("spacer1")), Step::Wait(HIDE));
        assert_eq!(over(&mut h, Some("b")), Step::StopWaiting);
        // Longer on the way than that: the next hint takes the show delay again.
        assert_eq!(over(&mut h, Some("spacer1")), Step::Wait(HIDE));
        assert_eq!(h.timer(), Step::Hide);
        assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW));
    }

    #[test]
    fn a_click_dismisses_until_another_sensor() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        h.timer();
        assert_eq!(h.dismiss(), Step::Hide);
        assert_eq!(
            over(&mut h, Some("a")),
            Step::Idle,
            "still over a: no new hint"
        );
        assert_eq!(over(&mut h, Some("b")), Step::Wait(SHOW));
        assert_eq!(
            over(&mut h, Some("a")),
            Step::Wait(SHOW),
            "a may show again"
        );
    }

    #[test]
    fn a_click_beside_the_shown_sensor_does_not_dismiss_that_one() {
        // Within the hide delay, on a sensor without a hint or in a gap.
        for clicked in [Some("spacer1"), None] {
            let mut h = Hover::default();
            over(&mut h, Some("a"));
            h.timer();
            over(&mut h, clicked);
            assert_eq!(h.dismiss(), Step::Hide);
            assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW), "{clicked:?}");
        }
    }

    #[test]
    fn a_click_dismisses_a_sensor_without_hint_too() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        h.timer();
        over(&mut h, Some("spacer1"));
        h.dismiss();
        // Again, as by a click that opens a popup.
        assert_eq!(h.dismiss(), Step::StopWaiting);
        assert_eq!(
            over(&mut h, Some("spacer1")),
            Step::Idle,
            "still over it: a hint it has by now stays closed"
        );
    }

    #[test]
    fn the_keyboard_leaving_closes_a_hint_without_dismissing_its_sensor() {
        // The pointer elsewhere, or resting on the ring's sensor.
        for pointer in [None, Some("b"), Some("a")] {
            let mut h = Hover::default();
            over(&mut h, pointer);
            ring_on(&mut h, "a");
            h.timer();
            assert_eq!(h.keyboard_left(), Step::Hide);
            assert_eq!(h.shown(), None);
            assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW), "{pointer:?}");
            // Before the show delay is over.
            assert_eq!(h.keyboard_left(), Step::StopWaiting);
            assert_eq!(h.timer(), Step::Idle);
            assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW), "{pointer:?}");
        }
    }

    #[test]
    fn a_click_under_the_pointer_outlasts_the_ring_and_the_keyboard() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        h.timer();
        assert_eq!(h.dismiss(), Step::Hide);
        ring_on(&mut h, "b");
        assert_eq!(h.timer(), Step::Show("b".into()));
        assert_eq!(over(&mut h, Some("a")), Step::Idle, "the ring's hint stays");
        // A click on the ring's sensor.
        assert_eq!(h.dismiss(), Step::Hide);
        assert_eq!(over(&mut h, Some("a")), Step::Idle, "still over a");
        h.keyboard_left();
        assert_eq!(over(&mut h, Some("a")), Step::Idle, "still over a");
        over(&mut h, None);
        assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW));
    }

    #[test]
    fn a_click_from_the_keyboard_dismisses_only_a_sensor_under_the_pointer() {
        for (pointer, then) in [
            (Some("a"), Step::Idle),
            (Some("b"), Step::Wait(SHOW)),
            (None, Step::Idle),
        ] {
            let mut h = Hover::default();
            over(&mut h, pointer);
            ring_on(&mut h, "a");
            h.dismiss();
            h.keyboard_left();
            assert_eq!(over(&mut h, pointer), then, "{pointer:?}");
            // Coming to the clicked sensor from elsewhere.
            over(&mut h, None);
            assert_eq!(over(&mut h, Some("a")), Step::Wait(SHOW), "{pointer:?}");
        }
    }

    #[test]
    fn a_click_right_after_the_keyboard_left_dismisses_the_pointers_sensor() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        ring_on(&mut h, "b");
        h.keyboard_left();
        // The pointer hasn't moved meanwhile.
        h.dismiss();
        assert_eq!(over(&mut h, Some("a")), Step::Idle);
    }

    #[test]
    fn the_ring_coming_back_to_a_clicked_sensor_brings_its_hint() {
        let mut h = Hover::default();
        ring_on(&mut h, "a");
        h.timer();
        assert_eq!(h.dismiss(), Step::Hide);
        assert_eq!(ring_on(&mut h, "a"), Step::Wait(SHOW));
        assert_eq!(h.timer(), Step::Show("a".into()));
    }

    #[test]
    fn a_sensor_without_hint_shows_nothing() {
        let mut h = Hover::default();
        over(&mut h, Some("a"));
        assert_eq!(h.timer(), Step::Show("a".into()));
        h.nothing_shown();
        assert_eq!(h.shown(), None);
        assert_eq!(over(&mut h, Some("b")), Step::Wait(SHOW));
    }
}
