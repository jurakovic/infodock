//! `time` — the clock: the hours and minutes large, the seconds and, on a 12-hour clock,
//! am/pm small beside them, and an optional chime.

use std::time::{Duration, Instant};

use serde::Deserialize;

use super::common::two_line;
use super::dates::format_date;
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::text::shadow_color;
use super::{
    Category, ClickResult, DefaultsCtx, DrawCtx, HintContent, LayoutCtx, Props, Sensor, SensorCtx,
    SensorType, State, typed,
};
use crate::config::model::DateLocale;
use crate::look::theme::{GRID, Theme};
use crate::platform::time::LocalTime;
use crate::platform::{Canvas, Font, Locale, PointF, TextLayout, TextStyle};

/// The chime, two bell-like notes in 1.7 s (`examples/chime.rs` writes it).
static CHIME: &[u8] = include_bytes!("../../assets/sounds/chime.wav");
/// No chime this soon after the start, a resume or a time change.
const QUIET: Duration = Duration::from_secs(2);
/// Between the hours and minutes and the small column, logical px.
const GAP: f32 = GRID;

const CHIMES: &[SelectOption] = &[
    SelectOption {
        value: Lit::Int(0),
        label: "sensor.time.chime.never",
    },
    SelectOption {
        value: Lit::Int(60),
        label: "sensor.time.chime.hour",
    },
    SelectOption {
        value: Lit::Int(30),
        label: "sensor.time.chime.halfHour",
    },
    SelectOption {
        value: Lit::Int(15),
        label: "sensor.time.chime.quarter",
    },
];

const SCHEMA: &[PropField] = &[
    PropField::new(
        "use24h",
        FieldKind::Bool,
        "sensor.time.field.use24h",
        Lit::Bool(true),
    )
    .machine(),
    PropField::new(
        "showSeconds",
        FieldKind::Bool,
        "sensor.time.field.showSeconds",
        Lit::Bool(false),
    ),
    PropField::new(
        "shadow",
        FieldKind::Bool,
        "sensor.field.shadow",
        Lit::Bool(false),
    )
    .describe("sensor.field.shadow.help"),
    PropField::new(
        "chime",
        FieldKind::Select { options: CHIMES },
        "sensor.time.field.chime",
        Lit::Int(0),
    ),
];

/// The Time's legacy XML keys; the chime's XML values are its minutes, as stored.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("24hours", "use24h"),
    LegacyKey::new("seconds", "showSeconds"),
    LegacyKey::new("shadow", "shadow"),
    LegacyKey::new("chime", "chime"),
];

pub struct TimeType;

impl SensorType for TimeType {
    fn id(&self) -> &'static str {
        "time"
    }

    fn category(&self) -> Category {
        Category::Info
    }

    fn name(&self) -> &'static str {
        "sensor.time.name"
    }

    fn description(&self) -> &'static str {
        "sensor.time.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockTime"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    /// A 24-hour clock unless the regional format uses a 12-hour one.
    fn machine_defaults(&self, ctx: &DefaultsCtx) -> Props {
        let mut props = Props::new();
        let hour12 = ctx.platform.locale(DateLocale::System).hour12;
        props.insert("use24h".into(), (!hour12).into());
        props
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(Time {
            props: typed(props)?,
            now: None,
            next: None,
            quiet_until: None,
            layouts: None,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimeProps {
    use24h: bool,
    show_seconds: bool,
    shadow: bool,
    /// Every this many minutes; 0 for never.
    chime: u32,
}

struct Layouts {
    /// `H:MM`.
    big: TextLayout,
    /// The seconds, where the clock shows them.
    seconds: Option<TextLayout>,
    am_pm: Option<TextLayout>,
    /// The small column, as wide as the widest of what it may show (`00`, am and pm), so the bar
    /// does not shift; 0 without one.
    column: f32,
}

struct Time {
    props: TimeProps,
    /// The time shown; `None` until the first wake-up reads it (at once).
    now: Option<LocalTime>,
    /// When to read the time again: just after the next minute or second.
    next: Option<Instant>,
    quiet_until: Option<Instant>,
    layouts: Option<Layouts>,
}

impl Time {
    /// What the clock shows of `t`: hour, minute and (with seconds) second.
    fn shown(&self, t: LocalTime) -> (u8, u8, u8) {
        let second = if self.props.show_seconds { t.second } else { 0 };
        (t.hour, t.minute, second)
    }

    /// Reads the time at `at`; chimes when a chiming minute begins. Returns whether what the
    /// clock shows changed.
    fn read(&mut self, at: Instant, cx: &SensorCtx) -> bool {
        let t = cx.platform.local_time();
        let quiet_until = *self.quiet_until.get_or_insert(at + QUIET);
        let new_minute = self
            .now
            .is_some_and(|old| (old.hour, old.minute) != (t.hour, t.minute));
        let chime = self.props.chime;
        if new_minute && chime > 0 && u32::from(t.minute) % chime == 0 && at >= quiet_until {
            cx.platform.play_sound(CHIME);
        }
        let changed = self.now.is_none_or(|old| self.shown(old) != self.shown(t));
        self.now = Some(t);
        let wait = if self.props.show_seconds {
            t.until_next_second()
        } else {
            t.until_next_minute()
        };
        self.next = Some(at + wait);
        changed
    }

    /// The hours and minutes, the seconds and am or pm, as far as the clock shows them.
    fn texts(&self, t: LocalTime, locale: &Locale) -> (String, Option<String>, Option<String>) {
        let hour = if self.props.use24h {
            t.hour
        } else {
            (t.hour + 11) % 12 + 1
        };
        let big = format!("{hour}:{:02}", t.minute);
        let seconds = self.props.show_seconds.then(|| format!("{:02}", t.second));
        let am_pm = (!self.props.use24h).then(|| {
            let (am, pm) = am_pm(locale);
            if t.hour < 12 { am } else { pm }
        });
        (big, seconds, am_pm)
    }
}

fn big_style(theme: &Theme) -> TextStyle {
    let bold = Font {
        weight: 700,
        ..theme.sensor_font.clone()
    };
    TextStyle::new(&bold, theme.large_size).tabular()
}

/// The locale's am and pm, in lower case.
fn am_pm(locale: &Locale) -> (String, String) {
    (locale.am.to_lowercase(), locale.pm.to_lowercase())
}

impl Sensor for Time {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let Some(t) = self.now else {
            self.layouts = None;
            return 0.0;
        };
        let (big, seconds, half) = self.texts(t, cx.locale);
        let small_style = two_line::style(cx.theme);
        let small = |text: String| cx.text.layout(&text, &small_style);
        let mut widest = Vec::new();
        if self.props.show_seconds {
            widest.push("00".to_owned());
        }
        if !self.props.use24h {
            let (am, pm) = am_pm(cx.locale);
            widest.extend([am, pm]);
        }
        let layouts = Layouts {
            big: cx.text.layout(&big, &big_style(cx.theme)),
            seconds: seconds.map(small),
            am_pm: half.map(small),
            column: widest
                .into_iter()
                .map(|text| small(text).width())
                .fold(0.0, f32::max),
        };
        let beside = if layouts.column > 0.0 {
            GAP + layouts.column
        } else {
            0.0
        };
        let shadow = if self.props.shadow { 1.0 } else { 0.0 };
        let width = layouts.big.width() + beside + shadow;
        self.layouts = Some(layouts);
        width.ceil()
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let Some(l) = &self.layouts else {
            return;
        };
        let r = cx.rect;
        let color = cx.theme.sensor_text;
        let baseline = two_line::centered(&l.big, r.height());
        // Two small lines take the two-line block's rows; one stands on the big text's line.
        let [upper, lower] = match (&l.seconds, &l.am_pm) {
            (Some(line), Some(_)) => two_line::baselines(line, r.height()),
            _ => [baseline; 2],
        };
        let x = r.left + l.big.width() + GAP;
        let small = [(&l.seconds, upper), (&l.am_pm, lower)];
        let small = small
            .into_iter()
            .filter_map(|(layout, baseline)| Some((layout.as_ref()?, x, baseline)));
        for (layout, x, baseline) in std::iter::once((&l.big, r.left, baseline)).chain(small) {
            let y = r.top + baseline - layout.baseline();
            let at = PointF::new(canvas.snap(x), canvas.snap(y));
            if self.props.shadow {
                let below = PointF::new(at.x + 1.0, at.y + 1.0);
                canvas.draw_text(layout, below, shadow_color(color));
            }
            canvas.draw_text(layout, at, color);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        let date = self.now?.date;
        Some(HintContent::Text(format_date(
            &cx.locale.long_date,
            date,
            cx.locale,
        )))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        cx.platform.open("ms-settings:dateandtime");
        ClickResult::Handled
    }

    fn accessible_value(&self, cx: &SensorCtx) -> String {
        let Some(t) = self.now else {
            return String::new();
        };
        let (mut time, seconds, am_pm) = self.texts(t, cx.locale);
        for (between, text) in [(':', seconds), (' ', am_pm)] {
            if let Some(text) = text {
                time.push(between);
                time.push_str(&text);
            }
        }
        time
    }

    fn wake_at(&self, now: Instant) -> Option<Instant> {
        Some(self.next.unwrap_or(now))
    }

    fn on_wake(&mut self, now: Instant, cx: &SensorCtx) -> bool {
        self.read(now, cx)
    }

    fn on_clock_change(&mut self, now: Instant, cx: &SensorCtx) -> bool {
        self.quiet_until = Some(now + QUIET);
        self.read(now, cx)
    }
}

/// The chime's sound, for tests that check it is a playable WAV.
#[cfg(test)]
pub(crate) fn chime() -> &'static [u8] {
    CHIME
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::test_support::{Harness, created};

    fn time(stored: serde_json::Value) -> Box<dyn Sensor> {
        created(&TimeType, stored)
    }

    #[test]
    fn reads_the_time_at_once_then_at_each_minute() {
        let h = Harness::new();
        h.platform.set_time(9, 5, 30);
        let mut sensor = time(json!({}));
        let start = Instant::now();
        assert_eq!(sensor.wake_at(start), Some(start), "due at once");
        assert_eq!(
            h.drawn(sensor.as_mut()).0,
            0.0,
            "nothing before the first reading"
        );
        assert!(sensor.on_wake(start, &h.ctx()));
        // 30 s to the next minute, plus the margin.
        let next = sensor.wake_at(start).expect("a wake-up");
        assert_eq!(next - start, Duration::from_millis(30_020));
        // 24 h by default: four characters at 18 px bold (9 px each) and nothing beside them.
        let (width, dump) = h.drawn(sensor.as_mut());
        assert_eq!(width, 36.0);
        assert!(
            dump.starts_with("text \"9:05\"") && dump.contains(" 700 18px at 0,2 "),
            "{dump}"
        );
        assert_eq!(dump.lines().count(), 1, "{dump}");
        // Reading again within the minute changes nothing.
        h.platform.set_time(9, 5, 40);
        assert!(!sensor.on_wake(next, &h.ctx()));
        h.platform.set_time(9, 6, 0);
        assert!(sensor.on_wake(next, &h.ctx()));
    }

    #[test]
    fn twelve_hour_clock_with_seconds() {
        let h = Harness::new();
        h.platform.set_time(21, 5, 7);
        let mut sensor = time(json!({ "use24h": false, "showSeconds": true }));
        let start = Instant::now();
        sensor.on_wake(start, &h.ctx());
        assert_eq!(
            sensor.wake_at(start).map(|at| at - start),
            Some(Duration::from_millis(1020))
        );
        let (_, dump) = h.drawn(sensor.as_mut());
        let texts: Vec<&str> = dump.lines().filter_map(|l| l.split('"').nth(1)).collect();
        assert_eq!(texts, ["9:05", "07", "pm"]);
        // The seconds and pm on the two-line block's rows, 4 px after the big text.
        assert!(
            dump.contains(" 10px at 40,1 ") && dump.contains(" 10px at 40,14 "),
            "{dump}"
        );
        assert_eq!(sensor.accessible_value(&h.ctx()), "9:05:07 pm");
        h.platform.set_time(0, 0, 0);
        sensor.on_wake(start, &h.ctx());
        assert_eq!(sensor.accessible_value(&h.ctx()), "12:00:00 am");
    }

    #[test]
    fn a_lone_small_text_stands_on_the_big_texts_line() {
        let h = Harness::new();
        h.platform.set_time(21, 5, 7);
        for props in [json!({ "use24h": false }), json!({ "showSeconds": true })] {
            let mut sensor = time(props);
            sensor.on_wake(Instant::now(), &h.ctx());
            let (_, dump) = h.drawn(sensor.as_mut());
            // The baseline: 14 + half of 12.6 px; the fixed metrics' is the font size.
            assert!(dump.contains(" 18px at ") && dump.contains(",2 "), "{dump}");
            assert!(
                dump.contains(" 10px at ") && dump.contains(",10 "),
                "{dump}"
            );
        }
    }

    #[test]
    fn chimes_when_a_chiming_minute_begins_but_not_right_after_start() {
        let h = Harness::new();
        let mut sensor = time(json!({ "chime": 15 }));
        let start = Instant::now();
        h.platform.set_time(10, 14, 59);
        sensor.on_wake(start, &h.ctx());
        h.platform.set_time(10, 15, 0);
        // Within 2 s of the start: quiet.
        sensor.on_wake(start + Duration::from_secs(1), &h.ctx());
        assert!(h.platform.log().is_empty());
        h.platform.set_time(10, 16, 0);
        sensor.on_wake(start + Duration::from_secs(61), &h.ctx());
        assert!(h.platform.log().is_empty(), "16 is no quarter");
        h.platform.set_time(10, 30, 0);
        sensor.on_wake(start + Duration::from_secs(900), &h.ctx());
        assert_eq!(h.platform.log(), [format!("play {}", chime().len())]);
        // A clock change is quiet too.
        h.platform.set_time(10, 45, 0);
        sensor.on_clock_change(start + Duration::from_secs(1000), &h.ctx());
        assert_eq!(h.platform.log().len(), 1);
    }

    #[test]
    fn hint_click_and_machine_default() {
        let h = Harness::new();
        h.platform.set_time(9, 5, 0);
        let mut sensor = time(json!({}));
        assert!(sensor.hint(&h.ctx()).is_none(), "no time read yet");
        sensor.on_wake(Instant::now(), &h.ctx());
        let hint = sensor.hint(&h.ctx());
        assert!(
            matches!(&hint, Some(HintContent::Text(t)) if t == "Tuesday, October 13, 2026"),
            "{:?}",
            hint.is_some()
        );
        assert_eq!(sensor.click(&h.ctx()), ClickResult::Handled);
        assert_eq!(h.platform.log(), ["open ms-settings:dateandtime"]);
        // en-US uses a 12-hour clock.
        let defaults = TimeType.machine_defaults(&DefaultsCtx {
            platform: &h.platform,
        });
        assert_eq!(defaults["use24h"], json!(false));
    }

    #[test]
    fn the_chime_is_a_wave_file() {
        let wav = chime();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
    }
}
