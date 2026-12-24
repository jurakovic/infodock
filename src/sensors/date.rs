//! `date` — today's date: the day large with month and year small beside it, or
//! one line from the locale's patterns; a month calendar in its hint.

use std::time::Instant;

use serde::Deserialize;

use super::common::two_line;
use super::dates::format_date;
use super::hint::{Figure, HintBlock, app_name};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::text::shadow_color;
use super::{
    Category, ClickResult, DrawCtx, HintContent, LayoutCtx, Props, Sensor, SensorCtx, SensorType,
    State, typed,
};
use crate::i18n::{t, t_args};
use crate::look::theme::{GRID, Theme};
use crate::platform::time::{Date, days_in_month, days_in_year};
use crate::platform::{
    Brush, Canvas, Font, Locale, PointF, RectF, Shape, SizeF, TextEngine, TextLayout, TextStyle,
};

/// Between the day and the month and year, logical px.
const GAP: f32 = GRID;

macro_rules! options {
    ($($value:literal => $label:literal),* $(,)?) => {
        &[$(SelectOption { value: Lit::Str($value), label: $label }),*]
    };
}

const SCHEMA: &[PropField] = &[
    PropField::new(
        "weekday",
        FieldKind::Select {
            options: options!(
                "none" => "sensor.date.weekday.none",
                "short" => "sensor.date.weekday.short",
                "long" => "sensor.date.weekday.long",
            ),
        },
        "sensor.date.field.weekday",
        Lit::Str("long"),
    ),
    PropField::new(
        "month",
        FieldKind::Select {
            options: options!(
                "none" => "sensor.date.month.none",
                "short" => "sensor.date.month.short",
                "long" => "sensor.date.month.long",
                "number" => "sensor.date.month.number",
            ),
        },
        "sensor.date.field.month",
        Lit::Str("long"),
    ),
    PropField::new(
        "year",
        FieldKind::Select {
            options: options!(
                "none" => "sensor.date.year.none",
                "top" => "sensor.date.year.top",
                "bottom" => "sensor.date.year.bottom",
            ),
        },
        "sensor.date.field.year",
        Lit::Str("top"),
    ),
    PropField::new(
        "shadow",
        FieldKind::Bool,
        "sensor.field.shadow",
        Lit::Bool(false),
    )
    .describe("sensor.field.shadow.help"),
    PropField::new(
        "calendar",
        FieldKind::Select {
            options: options!(
                "none" => "sensor.date.calendar.none",
                "monday" => "sensor.date.calendar.monday",
                "sunday" => "sensor.date.calendar.sunday",
            ),
        },
        "sensor.date.field.calendar",
        Lit::Str("monday"),
    )
    .describe("sensor.date.field.calendar.help"),
];

/// The Date's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::options(
        "dayname",
        "weekday",
        &[
            ("0", Lit::Str("none")),
            ("1", Lit::Str("short")),
            ("2", Lit::Str("long")),
        ],
    ),
    LegacyKey::options(
        "month-format",
        "month",
        &[
            ("0", Lit::Str("none")),
            ("1", Lit::Str("short")),
            ("2", Lit::Str("long")),
            ("3", Lit::Str("number")),
        ],
    ),
    LegacyKey::options(
        "year-format",
        "year",
        &[
            ("0", Lit::Str("none")),
            ("4", Lit::Str("top")),
            ("5", Lit::Str("bottom")),
        ],
    ),
    LegacyKey::new("shadow", "shadow"),
    LegacyKey::options(
        "show-calendar",
        "calendar",
        &[
            ("0", Lit::Str("none")),
            ("1", Lit::Str("monday")),
            ("2", Lit::Str("sunday")),
        ],
    ),
];

pub struct DateType;

impl SensorType for DateType {
    fn id(&self) -> &'static str {
        "date"
    }

    fn category(&self) -> Category {
        Category::Info
    }

    fn name(&self) -> &'static str {
        "sensor.date.name"
    }

    fn description(&self) -> &'static str {
        "sensor.date.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockDate"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(DateSensor {
            props: typed(props)?,
            today: None,
            next: None,
            layouts: None,
        }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Weekday {
    None,
    Short,
    Long,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Month {
    None,
    Short,
    Long,
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Year {
    None,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Calendar {
    None,
    Monday,
    Sunday,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DateProps {
    weekday: Weekday,
    month: Month,
    year: Year,
    shadow: bool,
    calendar: Calendar,
}

/// What the sensor shows, laid out: one large line, and up to two small ones beside it.
struct Layouts {
    big: TextLayout,
    /// The upper and lower small line (month and year in the order of `year`).
    small: [Option<TextLayout>; 2],
}

struct DateSensor {
    props: DateProps,
    /// `None` until the first wake-up reads the clock (at once).
    today: Option<Date>,
    next: Option<Instant>,
    layouts: Option<Layouts>,
}

/// `pattern` without its year and the separator next to it: `M/d/yyyy` → `M/d`,
/// `dd.MM.yyyy` → `dd.MM`, `yyyy-MM-dd` → `MM-dd`.
fn without_year(pattern: &str) -> String {
    let Some(start) = pattern.find('y') else {
        return pattern.to_owned();
    };
    let end = pattern[start..]
        .find(|c| c != 'y')
        .map_or(pattern.len(), |n| start + n);
    let is_separator = |c: char| !c.is_alphanumeric() && c != '\'';
    let before = pattern[..start].trim_end_matches(is_separator);
    let after = &pattern[end..];
    if before.is_empty() {
        after.trim_start_matches(is_separator).to_owned()
    } else {
        format!("{before}{}", after.trim_start_matches(is_separator))
    }
}

impl DateSensor {
    /// The single line shown without a year, built from the locale's patterns so
    /// the order follows the locale: `Saturday, October 11`, `Sat, Oct 11`, `Saturday, 10/11`.
    fn one_line(&self, date: Date, locale: &Locale) -> String {
        let month_day = match self.props.month {
            Month::Long => locale.month_day.clone(),
            Month::Short => locale.month_day.replace("MMMM", "MMM"),
            Month::Number => without_year(&locale.short_date),
            Month::None => "d".into(),
        };
        let pattern = match self.props.weekday {
            Weekday::Long => format!("dddd, {month_day}"),
            Weekday::Short => format!("ddd, {month_day}"),
            Weekday::None => month_day,
        };
        format_date(&pattern, date, locale)
    }

    /// The large day line with the year shown: `Saturday, 11`, `Sat, 11` or `11`.
    fn day_line(&self, date: Date, locale: &Locale) -> String {
        let weekday = usize::from(date.weekday());
        match self.props.weekday {
            Weekday::Long => format!("{}, {}", locale.weekdays[weekday], date.day),
            Weekday::Short => format!("{}, {}", locale.weekdays_short[weekday], date.day),
            Weekday::None => date.day.to_string(),
        }
    }

    /// The month line (`october`, `oct`, `10`), if shown: in lower case in English, the look
    /// of the original; in the locale's own case otherwise (German `Oktober`).
    fn month_line(&self, date: Date, locale: &Locale) -> Option<String> {
        let month = usize::from(date.month - 1);
        match self.props.month {
            Month::Long => Some(month_case(&locale.months[month], locale)),
            Month::Short => Some(month_case(&locale.months_short[month], locale)),
            Month::Number => Some(date.month.to_string()),
            Month::None => None,
        }
    }

    fn read(&mut self, at: Instant, cx: &SensorCtx) -> bool {
        let now = cx.platform.local_time();
        // Every minute: midnight is noticed within a moment, and a missed timer at most a
        // minute late (midnight timer plus a 60 s safety tick).
        self.next = Some(at + now.until_next_minute());
        let changed = self.today != Some(now.date);
        self.today = Some(now.date);
        changed
    }
}

/// The hint for `today`: the day in full, whichever parts of it the bar shows, the month's
/// calendar where `first_day` says which day its weeks start with, and where in the year it is.
pub fn hint_block(today: Date, first_day: Option<u8>, locale: &Locale) -> HintBlock {
    let block = HintBlock::new(format_date(&locale.long_date, today, locale));
    let block = match first_day {
        Some(first_day) => {
            let names = locale.weekdays_short.clone();
            block.figure(Box::new(MonthCalendar::new(today, first_day, names)))
        }
        None => block,
    };
    let (_, week) = today.iso_week();
    let day = t_args(
        "sensor.date.hint.dayOf",
        &[
            ("day", &today.day_of_year().to_string()),
            ("days", &days_in_year(today.year).to_string()),
        ],
    );
    block
        .row(t("sensor.date.hint.week"), week.to_string())
        .row(t("sensor.date.hint.day"), day)
}

fn big_style(theme: &Theme) -> TextStyle {
    let bold = Font {
        weight: 700,
        ..theme.sensor_font.clone()
    };
    TextStyle::new(&bold, theme.large_size)
}

impl Sensor for DateSensor {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let Some(today) = self.today else {
            self.layouts = None;
            return 0.0;
        };
        let locale = cx.locale;
        let small_style = two_line::style(cx.theme);
        let layouts = if self.props.year == Year::None {
            Layouts {
                big: cx
                    .text
                    .layout(&self.one_line(today, locale), &big_style(cx.theme)),
                small: [None, None],
            }
        } else {
            let month = self.month_line(today, locale);
            let year = Some(today.year.to_string());
            let [upper, lower] = if self.props.year == Year::Top {
                [year, month]
            } else {
                [month, year]
            };
            let layout = |text: Option<String>| text.map(|t| cx.text.layout(&t, &small_style));
            Layouts {
                big: cx
                    .text
                    .layout(&self.day_line(today, locale), &big_style(cx.theme)),
                small: [layout(upper), layout(lower)],
            }
        };
        let column = layouts
            .small
            .iter()
            .flatten()
            .map(TextLayout::width)
            .fold(0.0, f32::max);
        let beside = if column > 0.0 { GAP + column } else { 0.0 };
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
        let baselines = l.small.iter().flatten().next();
        let baselines = baselines.map_or([0.0; 2], |line| two_line::baselines(line, r.height()));
        let x = r.left + l.big.width() + GAP;
        let baseline = two_line::centered(&l.big, r.height());
        let big = (&l.big, r.left, r.top + baseline - l.big.baseline());
        let small = l
            .small
            .iter()
            .zip(baselines)
            .filter_map(|(layout, baseline)| {
                layout
                    .as_ref()
                    .map(|layout| (layout, x, r.top + baseline - layout.baseline()))
            });
        for (layout, x, y) in std::iter::once(big).chain(small) {
            let at = PointF::new(canvas.snap(x), canvas.snap(y));
            if self.props.shadow {
                let below = PointF::new(at.x + 1.0, at.y + 1.0);
                canvas.draw_text(layout, below, shadow_color(color));
            }
            canvas.draw_text(layout, at, color);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        let first_day = match self.props.calendar {
            Calendar::None => None,
            Calendar::Monday => Some(0),
            Calendar::Sunday => Some(6),
        };
        let block = hint_block(self.today?, first_day, cx.locale);
        let app = cx.settings.apps.calendar.trim();
        Some(HintContent::Block(block.click(cx, || {
            if app.is_empty() {
                t("sensor.hint.windowsSettings")
            } else {
                app_name(app)
            }
        })))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        let app = cx.settings.apps.calendar.trim();
        let target = if app.is_empty() {
            "ms-settings:dateandtime"
        } else {
            app
        };
        cx.platform.open(target);
        ClickResult::Handled
    }

    fn accessible_value(&self, cx: &SensorCtx) -> String {
        self.today.map_or_else(String::new, |today| {
            format_date(&cx.locale.long_date, today, cx.locale)
        })
    }

    fn wake_at(&self, now: Instant) -> Option<Instant> {
        Some(self.next.unwrap_or(now))
    }

    fn on_wake(&mut self, now: Instant, cx: &SensorCtx) -> bool {
        self.read(now, cx)
    }

    fn on_clock_change(&mut self, now: Instant, cx: &SensorCtx) -> bool {
        self.read(now, cx)
    }
}

/// The month calendar: short weekday names from the chosen first day, the weeks
/// with the day numbers under them, weekends in the strong color and today on a disc.
struct MonthCalendar {
    today: Date,
    /// 0 = Monday … 6 = Sunday.
    first_day: u8,
    /// Short weekday names, Monday first.
    names: [String; 7],
    laid: Option<Laid>,
}

struct Laid {
    /// The header, in display order.
    header: Vec<TextLayout>,
    /// (row from 0, column, number).
    days: Vec<(usize, usize, TextLayout)>,
    column: f32,
    row: f32,
}

/// What a row has beyond its line of text, and a column on each side of its widest text.
const CELL_PAD: f32 = GRID;

impl MonthCalendar {
    fn new(today: Date, first_day: u8, names: [String; 7]) -> Self {
        Self {
            today,
            first_day: first_day % 7,
            names,
            laid: None,
        }
    }

    /// Whether display column `column` is Saturday or Sunday.
    fn weekend(&self, column: usize) -> bool {
        (usize::from(self.first_day) + column) % 7 >= 5
    }
}

impl Figure for MonthCalendar {
    fn layout(&mut self, text: &dyn TextEngine, theme: &Theme) -> SizeF {
        let style = TextStyle::new(&theme.popup_font, theme.popup_font_size).tabular();
        let header: Vec<TextLayout> = (0..7)
            .map(|c| {
                let weekday = (usize::from(self.first_day) + c) % 7;
                text.layout(&self.names[weekday], &style)
            })
            .collect();
        let widest = header
            .iter()
            .map(TextLayout::width)
            .fold(text.layout("00", &style).width(), f32::max);
        let row = (text.layout("Ag", &style).height() + CELL_PAD).ceil();
        // Never narrower than today's disc, which is as tall as a row.
        let column = (widest + 2.0 * CELL_PAD).max(row).ceil();
        let first = Date {
            day: 1,
            ..self.today
        };
        let offset = usize::from((first.weekday() + 7 - self.first_day) % 7);
        let count = usize::from(days_in_month(self.today.year, self.today.month));
        let days = (1..=count)
            .map(|day| {
                let cell = offset + day - 1;
                (cell / 7, cell % 7, text.layout(&day.to_string(), &style))
            })
            .collect();
        let weeks = (offset + count).div_ceil(7);
        let size = SizeF::new(7.0 * column, row * (1 + weeks) as f32);
        self.laid = Some(Laid {
            header,
            days,
            column,
            row,
        });
        size
    }

    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme) {
        let Some(l) = &self.laid else {
            return;
        };
        // Whole physical px, so the digits stay crisp.
        let scale = canvas.scale();
        let snap = |v: f32| (v * scale).round() / scale;
        let color = |column: usize| {
            if self.weekend(column) {
                theme.popup_strong_text
            } else {
                theme.popup_text
            }
        };
        let at = |row: usize, column: usize, layout: &TextLayout| {
            let left = origin.x + column as f32 * l.column;
            let y = origin.y + row as f32 * l.row + (l.row - layout.height()) / 2.0;
            PointF::new(snap(left + (l.column - layout.width()) / 2.0), snap(y))
        };
        for (column, layout) in l.header.iter().enumerate() {
            canvas.draw_text(layout, at(0, column, layout), color(column));
        }
        for (i, (week, column, layout)) in l.days.iter().enumerate() {
            let point = at(week + 1, *column, layout);
            let mut ink = color(*column);
            if i + 1 == usize::from(self.today.day) {
                let left = origin.x + *column as f32 * l.column + (l.column - l.row) / 2.0;
                let top = origin.y + (week + 1) as f32 * l.row;
                let disc = RectF::new(left, top, left + l.row, top + l.row);
                canvas.fill(
                    &Shape::RoundedRect {
                        rect: disc,
                        radius: l.row / 2.0,
                    },
                    &Brush::Solid(theme.popup_strong_text),
                );
                ink = theme.popup_background.with_alpha(1.0);
            }
            canvas.draw_text(layout, point, ink);
        }
    }
}

/// A month's name on the month line: lower case in English, the locale's own case otherwise.
fn month_case(name: &str, locale: &Locale) -> String {
    if locale.is_english() {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};
    use crate::sensors::test_support::{Harness, created};

    fn sensor(stored: serde_json::Value) -> Box<dyn Sensor> {
        created(&DateType, stored)
    }

    /// The clock at 9:05 on Tuesday, 13 October 2026.
    fn harness() -> Harness {
        let h = Harness::new();
        h.platform.set_time(9, 5, 0);
        h
    }

    /// The texts the sensor draws after reading the (fake) clock.
    fn texts(h: &Harness, stored: serde_json::Value) -> Vec<String> {
        let mut sensor = sensor(stored);
        sensor.on_wake(Instant::now(), &h.ctx());
        let width = sensor.measure(&h.layout());
        let mut canvas = RecordingCanvas::new(1.0);
        let rect = RectF::new(0.0, 0.0, width, 28.0);
        sensor.draw(
            &mut canvas,
            &DrawCtx {
                theme: &h.theme,
                rect,
            },
        );
        canvas
            .dump()
            .lines()
            .filter_map(|l| l.split('"').nth(1).map(str::to_owned))
            .collect()
    }

    #[test]
    fn day_with_month_and_year_beside_it() {
        let h = harness();
        // 2026-10-13 is a Tuesday.
        assert_eq!(texts(&h, json!({})), ["Tuesday, 13", "2026", "october"]);
        assert_eq!(
            texts(
                &h,
                json!({ "weekday": "short", "month": "short", "year": "bottom" })
            ),
            ["Tue, 13", "oct", "2026"]
        );
        assert_eq!(
            texts(&h, json!({ "weekday": "none", "month": "none" })),
            ["13", "2026"]
        );
        assert_eq!(
            texts(&h, json!({ "month": "number" })),
            ["Tuesday, 13", "2026", "10"]
        );
    }

    #[test]
    fn the_day_is_large_with_the_year_over_the_month_beside_it() {
        let h = harness();
        let mut date = sensor(json!({}));
        date.on_wake(Instant::now(), &h.ctx());
        let (width, dump) = h.drawn(date.as_mut());
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines.len(), 3, "{dump}");
        // Eleven characters at 18 px bold (9 px each), centered: the baseline is 14 px and half
        // of the capitals' 12.6 down.
        assert!(lines[0].starts_with("text \"Tuesday, 13\""), "{dump}");
        assert!(lines[0].contains(" 700 18px at 0,2 "), "{dump}");
        // The labels' size on the two-line block's rows, 4 px after it.
        for (line, text, at) in [
            (1, "2026", " 10px at 103,1 "),
            (2, "october", " 10px at 103,14 "),
        ] {
            assert!(lines[line].contains(&format!("{text:?}")), "{dump}");
            assert!(lines[line].contains(at), "{dump}");
        }
        // Seven characters of 5 px in the wider line.
        assert_eq!(width, 103.0 + 35.0);
    }

    #[test]
    fn month_names_keep_the_case_of_languages_other_than_english() {
        let mut locale = Locale::en_us();
        assert_eq!(month_case("October", &locale), "october");
        locale.name = "de-DE".into();
        assert_eq!(month_case("Oktober", &locale), "Oktober");
        locale.name = "hr-HR".into();
        assert_eq!(month_case("listopad", &locale), "listopad");
    }

    #[test]
    fn one_line_without_a_year_follows_the_locale() {
        let h = harness();
        let line = |weekday: &str, month: &str| {
            texts(
                &h,
                json!({ "weekday": weekday, "month": month, "year": "none" }),
            )
        };
        assert_eq!(line("long", "long"), ["Tuesday, October 13"]);
        assert_eq!(line("short", "short"), ["Tue, Oct 13"]);
        assert_eq!(line("long", "number"), ["Tuesday, 10/13"]);
        assert_eq!(line("none", "none"), ["13"]);
        assert_eq!(without_year("dd.MM.yyyy"), "dd.MM");
        assert_eq!(without_year("yyyy-MM-dd"), "MM-dd");
        assert_eq!(without_year("M/d/yyyy"), "M/d");
    }

    #[test]
    fn reads_the_date_at_once_and_every_minute() {
        let h = harness();
        let mut date = sensor(json!({}));
        let start = Instant::now();
        assert_eq!(date.wake_at(start), Some(start));
        assert!(date.on_wake(start, &h.ctx()));
        assert_eq!(
            date.wake_at(start).map(|at| at - start),
            Some(Duration::from_millis(60_020))
        );
        assert!(!date.on_wake(start, &h.ctx()), "the same day");
    }

    /// The block of `date`'s hint.
    fn hint(h: &Harness, stored: serde_json::Value) -> HintBlock {
        let mut date = sensor(stored);
        date.on_wake(Instant::now(), &h.ctx());
        match date.hint(&h.ctx()) {
            Some(HintContent::Block(block)) => block,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hint_names_the_day_and_its_place_in_the_year() {
        let mut h = harness();
        let day = "Tuesday, October 13, 2026, Week: 42, Day of the year: 286 of 365";
        let block = hint(&h, json!({ "year": "none", "calendar": "none" }));
        assert!(block.figure.is_none());
        assert_eq!(block.spoken(), format!("{day}, Click: Windows Settings"));
        h.settings.apps.calendar = "https://calendar.example.com/me".into();
        let block = hint(&h, json!({}));
        assert!(block.figure.is_some());
        assert_eq!(
            block.spoken(),
            format!("{day}, Click: calendar.example.com")
        );
        h.lock_clicks();
        assert_eq!(hint(&h, json!({})).spoken(), day);
    }

    #[test]
    fn calendar() {
        let h = harness();
        let mut calendar = hint(&h, json!({})).figure.expect("a calendar");
        let size = calendar.layout(&FixedMetrics, &h.theme);
        // October 2026 starts on a Thursday: 5 weeks from Monday under the names, rows of 19 px;
        // columns of 26 px, 8 px wider than "Mon".
        assert_eq!(size, SizeF::new(7.0 * 26.0, 6.0 * 19.0));
        let mut canvas = RecordingCanvas::new(1.0);
        calendar.draw(&mut canvas, PointF::new(0.0, 0.0), &h.theme);
        let dump = canvas.dump();
        let texts: Vec<&str> = dump.lines().filter_map(|l| l.split('"').nth(1)).collect();
        assert_eq!(
            &texts[..7],
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        );
        assert_eq!(texts[7], "1");
        assert_eq!(texts.last(), Some(&"31"));
        // Today (the 13th, a Tuesday, in the third week) on a round disc in the strong color, as
        // tall as its row (19 px) and in the middle of its column (26 px), the number in the
        // middle of it in the background color.
        let lines: Vec<&str> = dump.lines().collect();
        let today = lines.iter().position(|l| l.contains("\"13\"")).expect("13");
        assert_eq!(lines[today - 1], "fill rounded 29.5,57 19×19 r9.5 #3A8ADB");
        assert!(
            lines[today].ends_with(" at 33,59 #202024"),
            "{}",
            lines[today]
        );
        // The number under it, a week later, has no disc and the popups' text color.
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("text \"20\"") && l.ends_with(" at 33,78 #FFFFFF")),
            "{dump}"
        );
        assert_eq!(dump.matches("fill ").count(), 1, "{dump}");
        // Weekends in the strong color (the accent color, as text): Saturday's header, not Monday's.
        assert!(
            lines[5].ends_with("#3A8ADB") && lines[0].ends_with("#FFFFFF"),
            "{dump}"
        );

        // From Sunday.
        let calendar = hint(&h, json!({ "calendar": "sunday" })).figure;
        let mut calendar = calendar.expect("a calendar");
        calendar.layout(&FixedMetrics, &h.theme);
        let mut canvas = RecordingCanvas::new(1.0);
        calendar.draw(&mut canvas, PointF::new(0.0, 0.0), &h.theme);
        assert!(canvas.dump().starts_with("text \"Sun\""));
    }

    #[test]
    fn click_opens_the_calendar_app_or_the_date_settings() {
        let mut h = harness();
        let mut date = sensor(json!({}));
        date.click(&h.ctx());
        h.settings.apps.calendar = "outlookcal:".into();
        date.click(&h.ctx());
        assert_eq!(
            h.platform.log(),
            ["open ms-settings:dateandtime", "open outlookcal:"]
        );
    }
}
