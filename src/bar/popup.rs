//! The interactive popup host: which sensor's popup is open, where its frame is,
//! and whether a press is the click that took the focus from it. The bar logic
//! (`thread/popups.rs`) opens, feeds and closes it; the platform's popup window shows what
//! [`paint`] draws.

use std::time::{Duration, Instant};

use super::hint::{self, HintFrame};
use super::placement::Anchor;
use crate::look::theme::Theme;
use crate::platform::{AccessiblePopup, Canvas, PointF, PopupInput, SizeF};
use crate::sensors::popup::{Popup, PopupAlign};

/// A press on a sensor this soon after its popup lost the focus is the click that took it away.
/// The two come from Windows within a few ms of each other; a hand that closed the popup by a
/// click elsewhere needs longer than a tenth of a second to press again.
const SAME_CLICK: Duration = Duration::from_millis(100);

/// The most room a popup's content may take next to `anchor`: the monitor's width, and the
/// height on the popup's side of the bar, less the theme's space at the monitor's edges, in
/// which the shadow fits, the pointer and the padding.
pub fn room(anchor: &Anchor, theme: &Theme) -> SizeF {
    let m = anchor.monitor;
    let beside = match anchor.edge {
        crate::config::model::Edge::Bottom => anchor.bar.top - m.top,
        crate::config::model::Edge::Top => m.bottom - anchor.bar.bottom,
    };
    let frame = 2.0 * theme.popup_pad + hint::POINTER.height + theme.pad;
    SizeF::new(
        (m.width() - 2.0 * (theme.pad + theme.popup_pad)).max(0.0),
        (beside - frame).max(0.0),
    )
}

/// The widest content that fits on the monitor beside `anchor` with its left edge at the
/// sensor's (or, with `free_left`, its right edge at the sensor's), logical px: the room of a
/// popup whose grip is dragged, so it keeps its side.
pub fn room_beside(anchor: &Anchor, free_left: bool, theme: &Theme) -> f32 {
    let m = anchor.monitor;
    let reach = if free_left {
        anchor.rect.right - (m.left + theme.pad)
    } else {
        m.right - theme.pad - anchor.rect.left
    };
    (reach - 2.0 * theme.popup_pad).max(0.0)
}

/// An open popup.
pub struct Open {
    /// The sensor that opened it.
    pub owner: String,
    pub popup: Box<dyn Popup>,
    /// Where it is; `None` until it was laid out and placed.
    pub frame: Option<HintFrame>,
    /// The room it was laid out in.
    pub room: SizeF,
    /// Its left edge is the free one (its right edge is lined up with the sensor).
    pub free_left: bool,
    /// Whether the window captures the pointer for it.
    pub captured: bool,
}

impl Open {
    /// The content's top-left corner in the window, logical px.
    pub fn origin(&self) -> Option<PointF> {
        self.frame.map(|f| f.content)
    }

    /// The popup as screen readers see it, named `name`: its rows in window px.
    pub fn accessible(&self, name: &str) -> AccessiblePopup {
        let Some(o) = self.origin() else {
            return AccessiblePopup::default();
        };
        AccessiblePopup {
            name: name.to_owned(),
            ..self.popup.accessible().shifted(o.x, o.y)
        }
    }

    /// `input` in window px as the content sees it, from its top-left corner.
    pub fn to_content(&self, input: PopupInput) -> PopupInput {
        let Some(o) = self.origin() else {
            return input;
        };
        let shift = |at: PointF| PointF::new(at.x - o.x, at.y - o.y);
        match input {
            PopupInput::PointerMove(at) => PopupInput::PointerMove(shift(at)),
            PopupInput::PointerDown {
                button,
                at,
                modifiers,
            } => PopupInput::PointerDown {
                button,
                at: shift(at),
                modifiers,
            },
            PopupInput::PointerUp {
                button,
                at,
                modifiers,
            } => PopupInput::PointerUp {
                button,
                at: shift(at),
                modifiers,
            },
            PopupInput::Wheel { lines, at } => PopupInput::Wheel {
                lines,
                at: shift(at),
            },
            other => other,
        }
    }

    /// Frames content of `size` at `anchor`. While the popup captures the pointer (a grip is
    /// dragged), it stays on the side it was lined up on.
    pub fn place(&mut self, size: SizeF, anchor: &Anchor, theme: &Theme) {
        let mut align = self.popup.align();
        if self.captured && self.free_left && align == PopupAlign::LeftEdge {
            align = PopupAlign::RightEdge;
        }
        let padding = SizeF::new(theme.popup_pad, theme.popup_pad);
        let frame = HintFrame::framed(size, anchor, theme, padding, align);
        let left = frame.window.left + frame.bubble.left;
        // Lined up on the left unless its right edge had to be.
        self.free_left = matches!(align, PopupAlign::LeftEdge | PopupAlign::RightEdge)
            && (left - anchor.rect.left).abs() > 0.5;
        self.frame = Some(frame);
    }
}

/// The popup state of the bar.
#[derive(Default)]
pub struct PopupHost {
    pub open: Option<Open>,
    /// The sensor whose popup lost the focus last, and when.
    lost_focus: Option<(String, Instant)>,
}

impl PopupHost {
    /// The sensor whose popup is open.
    pub fn owner(&self) -> Option<&str> {
        self.open.as_ref().map(|o| o.owner.as_str())
    }

    /// The open popup lost the focus at `now`, which closes it.
    pub fn focus_lost(&mut self, now: Instant) {
        if let Some(open) = &self.open {
            self.lost_focus = Some((open.owner.clone(), now));
        }
    }

    /// Whether a press on sensor `id` at `now` is the click that took the focus from its popup,
    /// so that it closed the popup and must not open it again.
    pub fn took_focus(&self, id: &str, now: Instant) -> bool {
        self.lost_focus.as_ref().is_some_and(|(owner, at)| {
            owner == id && now.saturating_duration_since(*at) < SAME_CLICK
        })
    }
}

/// Draws the popup's frame and content into a cleared canvas the size of its window.
pub fn paint(canvas: &mut dyn Canvas, open: &Open, theme: &Theme) {
    let (Some(frame), Some(origin)) = (open.frame, open.origin()) else {
        return;
    };
    hint::paint_bubble(canvas, &frame, theme);
    open.popup.draw(canvas, origin, theme);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::{Edge, Settings};
    use crate::platform::{Modifiers, OsAppearance, PointerButton, RectF};
    use crate::sensors::popup::{PopupAlign, PopupCtx, PopupReply};

    struct Square;

    impl Popup for Square {
        fn kind(&self) -> &'static str {
            "square"
        }
        fn align(&self) -> PopupAlign {
            PopupAlign::LeftEdge
        }
        fn layout(&mut self, _cx: &PopupCtx) -> SizeF {
            SizeF::new(100.0, 50.0)
        }
        fn draw(&self, _canvas: &mut dyn Canvas, _origin: PointF, _theme: &Theme) {}
        fn input(&mut self, _input: &PopupInput, _cx: &PopupCtx) -> PopupReply {
            PopupReply::Nothing
        }
    }

    #[test]
    fn a_press_right_after_the_focus_went_is_the_click_that_took_it() {
        let mut host = PopupHost {
            open: Some(Open {
                owner: "f".into(),
                popup: Box::new(Square),
                frame: None,
                room: SizeF::new(0.0, 0.0),
                free_left: false,
                captured: false,
            }),
            ..PopupHost::default()
        };
        assert_eq!(host.owner(), Some("f"));
        let t0 = Instant::now();
        assert!(!host.took_focus("f", t0), "still open");
        host.focus_lost(t0);
        host.open = None;
        assert!(host.took_focus("f", t0 + Duration::from_millis(5)));
        assert!(!host.took_focus("other", t0 + Duration::from_millis(5)));
        assert!(!host.took_focus("f", t0 + SAME_CLICK), "a click of its own");
        host.focus_lost(t0 + SAME_CLICK);
        assert!(!host.took_focus("f", t0 + SAME_CLICK), "nothing was open");
    }

    #[test]
    fn input_reaches_the_content_from_its_corner() {
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        let mut open = Open {
            owner: "f".into(),
            popup: Box::new(Square),
            frame: None,
            room: SizeF::new(0.0, 0.0),
            free_left: false,
            captured: false,
        };
        let bar = RectF::new(0.0, 1052.0, 1920.0, 1080.0);
        let anchor = Anchor {
            rect: RectF::new(900.0, bar.top, 960.0, bar.bottom),
            bar,
            monitor: RectF::new(0.0, 0.0, 1920.0, 1080.0),
            scale: 1.0,
            edge: Edge::Bottom,
        };
        // 1920 px less 12 and the padding at both sides; above the bar, 1052 px less 12 at the
        // top, the pointer and the padding.
        assert_eq!(room(&anchor, &theme), SizeF::new(1880.0, 1017.0));
        open.place(SizeF::new(100.0, 50.0), &anchor, &theme);
        let frame = open.frame.expect("placed");
        // Left edges lined up: the window starts a shadow's width further left.
        assert_eq!(frame.window.left + 6.0, 900.0);
        assert!(!open.free_left);
        // The bubble is above the pointer, with the shadow around it.
        let origin = open.origin().expect("placed");
        assert_eq!(origin, PointF::new(14.0, 14.0));
        let down = PopupInput::PointerDown {
            button: PointerButton::Left,
            at: PointF::new(19.0, 34.0),
            modifiers: Modifiers::default(),
        };
        assert_eq!(
            open.to_content(down),
            PopupInput::PointerDown {
                button: PointerButton::Left,
                at: PointF::new(5.0, 20.0),
                modifiers: Modifiers::default(),
            }
        );
    }

    /// The bubble, the rows' bands, the lines, the clips and the buttons' outlines of both lists,
    /// at the scales Windows offers, above and below the bar, in a size and scrolled to a place
    /// off the grid.
    #[test]
    fn a_popup_is_drawn_on_whole_px_at_every_scale() {
        use std::sync::{Arc, Mutex};

        use crate::platform::recording::{DrawOp, RecordingCanvas};
        use crate::platform::{DriveKind, Key, Shape, Volume};
        use crate::sampler::ChangeSink;
        use crate::sensors::common::eject_list::{Drives, EjectList};
        use crate::sensors::common::folder_browser::tests::Harness;
        use crate::sensors::common::folder_browser::{FolderBrowser, Options};

        let dir = tempfile::tempdir().expect("a temporary folder");
        for i in 0..30 {
            std::fs::write(dir.path().join(format!("f{i:02}")), b"x").expect("a file");
        }
        let folder = |h: &Harness| -> Box<dyn Popup> {
            let mut browser = FolderBrowser::new(Options {
                folders: vec![dir.path().to_string_lossy().into_owned()],
                title: "Data".into(),
                show_hidden: false,
                width: 241.0,
                height: 333.0,
            });
            browser.layout_listed(&h.ctx());
            Box::new(browser)
        };
        let drives = |_: &Harness| -> Box<dyn Popup> {
            let drives = Drives {
                volumes: vec![Volume::new("E:\\", DriveKind::Removable, "STICK")],
                generation: 1,
            };
            Box::new(EjectList::new(
                Arc::new(Mutex::new(drives)),
                ChangeSink::NONE,
            ))
        };
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        type MakeList<'a> = &'a dyn Fn(&Harness) -> Box<dyn Popup>;
        let lists: [MakeList; 2] = [&folder, &drives];
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 3.0] {
            for (edge, list) in [Edge::Bottom, Edge::Top]
                .into_iter()
                .flat_map(|edge| lists.map(|list| (edge, list)))
            {
                let mut h = Harness::new();
                (h.scale, h.edge) = (scale, edge);
                let mut open = Open {
                    owner: "f".into(),
                    popup: list(&h),
                    frame: None,
                    room: h.room,
                    free_left: false,
                    captured: false,
                };
                open.popup.layout(&h.ctx());
                // The last row, or the footer, marked; the wheel a little back up from it.
                let end = PopupInput::Key {
                    key: Key::End,
                    modifiers: Modifiers::default(),
                };
                open.popup.input(&end, &h.ctx());
                let wheel = PopupInput::Wheel {
                    lines: 0.3,
                    at: PointF::new(50.0, 100.0),
                };
                open.popup.input(&wheel, &h.ctx());
                let size = open.popup.layout(&h.ctx());
                let bar = RectF::new(0.0, 100.0, 1000.0, 128.0);
                let anchor = Anchor {
                    rect: RectF::new(301.0, bar.top, 321.0, bar.bottom),
                    bar,
                    monitor: RectF::new(0.0, 0.0, 1000.0, 1000.0),
                    scale,
                    edge,
                };
                open.place(size, &anchor, &theme);
                let mut canvas = RecordingCanvas::new(scale);
                paint(&mut canvas, &open, &theme);
                let (mut bands, mut outlines) = (0, 0);
                for op in &canvas.ops {
                    let rect = match op {
                        DrawOp::Fill(Shape::Rect(rect), _) | DrawOp::PushClip(rect) => *rect,
                        // The bubble, not its shadow's rings.
                        DrawOp::Fill(Shape::RoundedRect { rect, radius }, _)
                            if *radius == theme.popup_radius =>
                        {
                            *rect
                        }
                        // The outer edge of its line, which is centered on the shape's.
                        DrawOp::Stroke(Shape::RoundedRect { rect, .. }, _, line) => {
                            outlines += 1;
                            rect.inset(-line / 2.0)
                        }
                        _ => continue,
                    };
                    bands += 1;
                    for v in [rect.left, rect.top, rect.right, rect.bottom] {
                        let px = v * scale;
                        let off = (px - px.round()).abs();
                        assert!(off < 1e-2, "{scale} {edge:?}: {op}");
                    }
                }
                let buttons = usize::from(open.popup.kind() == "eject-list");
                assert_eq!(outlines, buttons, "one for the drive");
                assert_eq!(
                    bands - outlines,
                    4,
                    "the bubble, the clip, the line and the marked row"
                );
            }
        }
    }

    #[test]
    fn a_popup_being_resized_keeps_its_side() {
        let theme = Theme::resolve(&Settings::modern(), OsAppearance::default());
        let mut open = Open {
            owner: "f".into(),
            popup: Box::new(Square),
            frame: None,
            room: SizeF::new(0.0, 0.0),
            free_left: false,
            captured: false,
        };
        let bar = RectF::new(0.0, 1052.0, 1920.0, 1080.0);
        let anchor = Anchor {
            rect: RectF::new(1700.0, bar.top, 1721.0, bar.bottom),
            bar,
            monitor: RectF::new(0.0, 0.0, 1920.0, 1080.0),
            scale: 1.0,
            edge: Edge::Bottom,
        };
        let left = |open: &Open| {
            let frame = open.frame.expect("placed");
            frame.window.left + frame.bubble.left
        };
        // Left-aligned while it fits; while its grip is dragged, no wider than that side.
        open.place(SizeF::new(100.0, 50.0), &anchor, &theme);
        assert_eq!(left(&open), 1700.0);
        assert_eq!(
            room_beside(&anchor, false, &theme),
            1920.0 - 12.0 - 1700.0 - 16.0
        );
        // Too wide to fit: right-aligned; dragged narrower, it stays so.
        open.place(SizeF::new(400.0, 50.0), &anchor, &theme);
        assert!(open.free_left);
        open.captured = true;
        open.place(SizeF::new(150.0, 50.0), &anchor, &theme);
        assert!(open.free_left);
        assert_eq!(left(&open) + 150.0 + 16.0, 1721.0, "right edges lined up");
        // Released: lined up on the left again.
        open.captured = false;
        open.place(SizeF::new(150.0, 50.0), &anchor, &theme);
        assert!(!open.free_left);
        assert_eq!(room_beside(&anchor, true, &theme), 1721.0 - 12.0 - 16.0);
    }
}
