//! `battery` — Battery Life: a layered battery icon whose level shows the charge,
//! with the state above the percentage or the time left. A click switches between the two for
//! the current state and saves it; while charging it can calculate the time to full itself and
//! tell, once per charge, that the charger can come off.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;

use super::common::icon::{BuiltIn, IconSize};
use super::common::icon_label::GAP;
use super::common::icon_set::{
    BATTERY_BACK, BATTERY_CHARGED, BATTERY_CHARGING, BATTERY_FRONT, BATTERY_NONE,
};
use super::common::two_line::TwoLine;
use super::format;
use super::hint::{HintBlock, HintValue};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::{
    Capability, Category, ClickResult, DrawCtx, HintContent, LayoutCtx, Props, Sensor, SensorCtx,
    SensorType, State, typed,
};
use crate::i18n::{t, t_args};
use crate::look::theme::{Inactive, StatusColors};
use crate::platform::{BatteryState, Bitmap, Canvas, Color, RectF};
use crate::sampler::{BATTERY_EVERY, BatterySample, Sample, Topic, TopicRequest};

/// The level's area in the icon's drawing on each grid, px: one px inside the body's outline.
const LEVELS: [(u32, RectF); 3] = [
    (16, RectF::new(4.0, 5.0, 9.0, 13.0)),
    (20, RectF::new(5.0, 6.0, 12.0, 16.0)),
    (23, RectF::new(5.0, 6.0, 14.0, 19.0)),
];
/// The icon's width to its height, should its drawing not decode.
const ASPECT: f32 = 19.0 / 23.0;
/// Down to this percentage the battery is low: where Windows warns of a low battery unless its
/// power plan says otherwise.
const LOW: f32 = 10.0;
/// Down to this one it soon will be: a notice as long as the low stretch itself.
const SOON: f32 = 2.0 * LOW;
/// The times worked out here follow this last while: long enough for a charging battery that
/// reports whole percentages to pass several of them, and for the bursts of a draining one
/// to even out.
const WINDOW: Duration = Duration::from_secs(10 * 60);
/// A charge's window holds at least this much growth, in percentage points, reaching further
/// back while a battery charges slowly, as it does near full.
const GROWTH: f32 = 2.0;
/// How far back it reaches at most; a battery that grows less in that time has no estimate.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// The readings an estimate needs span at least this much time.
const SHORTEST: Duration = Duration::from_secs(5 * 60);
/// The longest time there is room for, on the bar and in the hint, `23h 59m`: one of a day or
/// more can widen them.
const LONGEST_SHOWN: Duration = Duration::from_secs((24 * 60 - 1) * 60);

/// Select options: `$head`s, then percentages labeled `80%` and so on. The levels go up in
/// fives, as laptops' charge limits do, from 60 %, the lowest of the usual ones.
macro_rules! levels {
    ($($head:expr,)* ; $($value:literal),*) => {
        &[$($head,)* $(SelectOption {
            value: Lit::Int($value),
            label: concat!("sensor.battery.level.", $value),
        }),*]
    };
}

const SCHEMA: &[PropField] = &[
    PropField::new(
        "battery",
        FieldKind::Battery,
        "sensor.battery.field.battery",
        Lit::Int(0),
    ),
    PropField::new(
        "onBatteryShow",
        FieldKind::Select {
            options: &[
                SelectOption {
                    value: Lit::Str("time"),
                    label: "sensor.battery.show.timeToEmpty",
                },
                SelectOption {
                    value: Lit::Str("percent"),
                    label: "sensor.battery.show.percent",
                },
            ],
        },
        "sensor.battery.field.onBatteryShow",
        Lit::Str("percent"),
    )
    .describe("sensor.battery.field.show.help"),
    PropField::new(
        "smoothTimeToEmpty",
        FieldKind::Bool,
        "sensor.battery.field.smoothTimeToEmpty",
        Lit::Bool(false),
    )
    .describe("sensor.battery.field.smoothTimeToEmpty.help"),
    PropField::new(
        "chargingShow",
        FieldKind::Select {
            options: &[
                SelectOption {
                    value: Lit::Str("time"),
                    label: "sensor.battery.show.timeToFull",
                },
                SelectOption {
                    value: Lit::Str("percent"),
                    label: "sensor.battery.show.percent",
                },
            ],
        },
        "sensor.battery.field.chargingShow",
        Lit::Str("percent"),
    ),
    PropField::new(
        "timeToFullSource",
        FieldKind::Select {
            options: &[
                SelectOption {
                    value: Lit::Str("os"),
                    label: "sensor.battery.timeToFull.os",
                },
                SelectOption {
                    value: Lit::Str("calculated"),
                    label: "sensor.battery.timeToFull.calculated",
                },
            ],
        },
        "sensor.battery.field.timeToFullSource",
        Lit::Str("os"),
    )
    .describe("sensor.battery.field.timeToFullSource.help"),
    PropField::new(
        "assumeChargedAt",
        FieldKind::Select {
            options: levels!(
                SelectOption {
                    value: Lit::Str("os"),
                    label: "sensor.battery.assume.os",
                },
                ;
                60, 65, 70, 75, 80, 85, 90, 95, 100
            ),
        },
        "sensor.battery.field.assumeChargedAt",
        Lit::Str("os"),
    )
    .describe("sensor.battery.field.assumeChargedAt.help"),
    PropField::new(
        "alertAbove",
        FieldKind::Select {
            options: levels!(
                SelectOption {
                    value: Lit::Str("never"),
                    label: "sensor.battery.alert.never",
                },
                ;
                60, 65, 70, 75, 80, 85, 90, 95
            ),
        },
        "sensor.battery.field.alertAbove",
        Lit::Str("never"),
    )
    .describe("sensor.battery.field.alertAbove.help"),
];

/// The Battery's legacy XML keys; `-1` is the OS's own value or never. A percentage between
/// two levels takes the lower one: a battery that rests there still counts as charged, and the
/// alert does not come too late.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("battery", "battery"),
    LegacyKey::options(
        "when-in-use-display-percent",
        "onBatteryShow",
        &[("no", Lit::Str("time")), ("yes", Lit::Str("percent"))],
    ),
    LegacyKey::new("smooth-time-to-empty", "smoothTimeToEmpty"),
    LegacyKey::options(
        "when-charging-display-percent",
        "chargingShow",
        &[("no", Lit::Str("time")), ("yes", Lit::Str("percent"))],
    ),
    LegacyKey::options(
        "calculate-time-to-full",
        "timeToFullSource",
        &[("no", Lit::Str("os")), ("yes", Lit::Str("calculated"))],
    ),
    LegacyKey::options(
        "assume-charged",
        "assumeChargedAt",
        &[
            ("-1", Lit::Str("os")),
            ("96", Lit::Int(95)),
            ("97", Lit::Int(95)),
            ("98", Lit::Int(95)),
            ("99", Lit::Int(95)),
        ],
    ),
    LegacyKey::options(
        "alert-level",
        "alertAbove",
        &[
            ("-1", Lit::Str("never")),
            ("91", Lit::Int(90)),
            ("92", Lit::Int(90)),
            ("93", Lit::Int(90)),
            ("94", Lit::Int(90)),
        ],
    ),
];

pub struct BatteryType;

impl SensorType for BatteryType {
    fn id(&self) -> &'static str {
        "battery"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.battery.name"
    }

    fn description(&self) -> &'static str {
        "sensor.battery.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockBatteryLife"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn requires(&self) -> &'static [Capability] {
        &[Capability::Battery]
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(BatterySensor::new(typed(props)?)))
    }
}

/// What a line shows: the percentage or a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Show {
    Time,
    Percent,
}

impl Show {
    fn id(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Percent => "percent",
        }
    }

    fn toggled(self) -> Self {
        match self {
            Self::Time => Self::Percent,
            Self::Percent => Self::Time,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    Os,
    Calculated,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatteryProps {
    /// The battery's place in the system's list.
    battery: u32,
    on_battery_show: Show,
    smooth_time_to_empty: bool,
    charging_show: Show,
    time_to_full_source: Source,
    /// `"os"` or a percentage at which the battery counts as charged.
    assume_charged_at: Value,
    /// `"never"` or the percentage above which the charge alert shows.
    alert_above: Value,
}

impl BatteryProps {
    /// The percentage at which the battery counts as charged; `None`: as the OS says.
    fn assume_charged_at(&self) -> Option<f32> {
        self.assume_charged_at.as_u64().map(|p| p as f32)
    }

    fn alert_above(&self) -> Option<f32> {
        self.alert_above.as_u64().map(|p| p as f32)
    }
}

/// What the battery is doing, as the sensor shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    NoBattery,
    /// On AC power and charging: the OS says so, or the charge is below *assume charged at*.
    Charging,
    /// On AC power and not charging.
    Full,
    /// On battery.
    Draining {
        low: bool,
    },
}

impl Status {
    const ALL: [Self; 5] = [
        Self::NoBattery,
        Self::Charging,
        Self::Full,
        Self::Draining { low: false },
        Self::Draining { low: true },
    ];

    /// What the first line says.
    fn label(self) -> String {
        t(match self {
            Self::NoBattery => "sensor.battery.state.none",
            Self::Charging => "sensor.battery.state.charging",
            Self::Full => "sensor.battery.state.full",
            Self::Draining { low: false } => "sensor.battery.state.inUse",
            Self::Draining { low: true } => "sensor.battery.state.low",
        })
    }
}

/// The status of `sample` with *assume charged at* `assume` (`None`: as the OS says).
pub fn status(sample: &BatterySample, assume: Option<f32>) -> Status {
    if !sample.present {
        return Status::NoBattery;
    }
    if !sample.ac_online {
        return Status::Draining {
            // Whole percentages, as shown.
            low: sample.percent.round() <= LOW,
        };
    }
    let charging = match assume {
        None => sample.state == BatteryState::Charging,
        Some(at) => sample.percent.round() < at,
    };
    if charging {
        Status::Charging
    } else {
        Status::Full
    }
}

/// How tall the level is for the whole `percent` shown, in an area `rows` px of the icon's
/// drawing tall: its share of them, but at least 2 px, since the color of a thinner line is
/// hard to see, and at most a px short of the top, so that only a full battery looks full.
fn level_rows(percent: f32, rows: f32) -> f32 {
    let p = percent.round().clamp(0.0, 100.0);
    if p == 0.0 || p == 100.0 {
        p / 100.0 * rows
    } else {
        (p / 100.0 * rows).clamp(2.0, rows - 1.0)
    }
}

/// The level's color for `percent`: enough charge, soon low or low.
fn level_color(percent: f32, colors: StatusColors) -> Color {
    match percent.round() {
        p if p <= LOW => colors.critical,
        p if p <= SOON => colors.caution,
        _ => colors.good,
    }
}

/// Minutes in a duration.
fn minutes(d: Duration) -> f32 {
    d.as_secs_f32() / 60.0
}

/// A time of so many minutes as the sensor and its hint write it, `2h 41m`: the units tell it
/// from a time of day. An unknown one is said in a word, which also reads well aloud.
fn duration(minutes: Option<f32>) -> String {
    minutes.map_or_else(
        || t("sensor.battery.unknown"),
        |m| format::duration_compact(m.round() as u64 * 60),
    )
}

/// The longest texts [`duration`] gives: a time and the word.
fn longest_times() -> [String; 2] {
    [Some(minutes(LONGEST_SHOWN)), None].map(duration)
}

/// The [`duration`] of so many minutes in the hint, with room for a time and for the word.
fn hint_time(time: Option<f32>) -> HintValue {
    HintValue {
        text: duration(time),
        room: longest_times().into(),
    }
}

/// The texts the sensor has room for: what it says in every state, as a percentage and as a
/// time. So it is as wide when the charger comes or goes, or after a click, as it was before.
fn longest_texts() -> Vec<String> {
    let mut texts = Status::ALL.map(Status::label).to_vec();
    texts.push(format::percent(100.0));
    texts.extend(longest_times());
    texts
}

/// The latest readings of a charge in progress, oldest first: when, and the percentage as the
/// battery gave it.
#[derive(Debug, Default)]
struct Charge {
    readings: VecDeque<(Instant, f32)>,
}

impl Charge {
    /// Adds a reading and drops the oldest ones no estimate needs: those the window reaches
    /// without, and those older than it may reach.
    fn add(&mut self, now: Instant, percent: f32) {
        self.readings.push_back((now, percent));
        let age = |at: Instant| now.saturating_duration_since(at);
        while let (Some(oldest), Some(next)) = (self.readings.front(), self.readings.get(1)) {
            let enough_without = age(next.0) >= WINDOW && percent - next.1 >= GROWTH;
            if !enough_without && age(oldest.0) <= LONGEST {
                break;
            }
            self.readings.pop_front();
        }
    }

    /// Minutes from the last reading until the charge reaches `target` percent, along the
    /// line that fits the readings best (least squares), so that the steps of a battery that
    /// reports whole percentages even out. `None` while the readings say too little.
    fn time_to(&self, target: f32) -> Option<f32> {
        let (first, last) = (self.readings.front()?, self.readings.back()?);
        if last.0.saturating_duration_since(first.0) < SHORTEST || last.1 - first.1 < GROWTH {
            return None;
        }
        let points = || {
            self.readings
                .iter()
                .map(|(at, p)| (minutes(at.saturating_duration_since(first.0)), *p))
        };
        let n = self.readings.len() as f32;
        let (sum_t, sum_p) = points().fold((0.0, 0.0), |(t, p), (dt, dp)| (t + dt, p + dp));
        let (mean_t, mean_p) = (sum_t / n, sum_p / n);
        let (spread, common) = points().fold((0.0, 0.0), |(s, c), (t, p)| {
            let from_mean = t - mean_t;
            (s + from_mean * from_mean, c + from_mean * (p - mean_p))
        });
        let slope = common / spread;
        if slope <= 0.0 {
            return None;
        }
        let reached = mean_t + (target - mean_p) / slope;
        Some((reached - minutes(last.0.saturating_duration_since(first.0))).max(0.0))
    }
}

/// How fast the battery drained in the last while, oldest first: when, and the percentage
/// points a minute its estimate of the time left stood for.
#[derive(Debug, Default)]
struct Drain {
    readings: VecDeque<(Instant, f32)>,
}

impl Drain {
    /// Adds the battery's estimate, if it has one, and drops the readings the window left.
    fn add(&mut self, now: Instant, percent: f32, left: Option<Duration>) {
        if let Some(left) = left.filter(|left| !left.is_zero()) {
            self.readings.push_back((now, percent / minutes(left)));
        }
        while let Some((at, _)) = self.readings.front()
            && now.saturating_duration_since(*at) > WINDOW
        {
            self.readings.pop_front();
        }
    }

    /// Minutes until `percent` is used up at the mean speed of the window. Every stretch
    /// between two readings counts for as long as it lasted, however often the battery was
    /// read. The speeds are averaged, not the times left they stand for: in those the idle
    /// moments, each hours long, would outweigh the busy ones.
    fn time_left(&self, percent: f32) -> Option<f32> {
        let (first, last) = (self.readings.front()?, self.readings.back()?);
        let span = minutes(last.0.saturating_duration_since(first.0));
        let mean = if span > 0.0 {
            let used: f32 = self
                .readings
                .iter()
                .zip(self.readings.iter().skip(1))
                .map(|((from, a), (to, b))| {
                    minutes(to.saturating_duration_since(*from)) * (a + b) / 2.0
                })
                .sum();
            used / span
        } else {
            last.1
        };
        (mean > 0.0).then_some(percent / mean)
    }
}

/// What the sensor gathers from sample to sample: the charge or drain in progress, when the
/// computer went on battery, and whether this charge was announced.
#[derive(Debug, Default)]
struct Tracker {
    charge: Charge,
    drain: Drain,
    /// Whether the last sample was on AC power.
    on_ac: Option<bool>,
    /// When it went on battery; only known when it was seen.
    unplugged: Option<Instant>,
    /// The time on battery at the last sample; `None` on AC power.
    unplugged_for: Option<Duration>,
    alerted: bool,
}

impl Tracker {
    /// Takes a sample at `now` with the status it has.
    fn update(&mut self, s: &BatterySample, status: Status, now: Instant) {
        if self.on_ac == Some(true) && !s.ac_online {
            self.unplugged = Some(now);
        }
        if s.ac_online {
            self.unplugged = None;
        }
        self.on_ac = Some(s.ac_online);
        self.unplugged_for = self.unplugged.map(|at| now.saturating_duration_since(at));

        // A charge that pauses (full, or Windows holding near full) starts its readings anew.
        // The alert is not repeated until the charger was unplugged.
        if status == Status::Charging {
            self.charge.add(now, s.percent);
        } else {
            self.charge = Charge::default();
        }
        if !s.ac_online {
            self.alerted = false;
        }

        if matches!(status, Status::Draining { .. }) {
            self.drain.add(now, s.percent, s.time_to_empty);
        } else {
            self.drain = Drain::default();
        }
    }
}

/// The icon's layers, decoded and tinted at a physical size.
struct BatteryIcon {
    back: Option<Bitmap>,
    front: Option<Bitmap>,
    overlay: Option<Bitmap>,
    /// The level's place in the layers, physical px from their top left, and its color; `None`
    /// at 0 % and without a battery.
    level: Option<(RectF, Color)>,
    opacity: f32,
}

impl BatteryIcon {
    /// The layers for the current status with a level of a percentage and color, `px` physical
    /// px tall: the drawings of one grid, at the height that grid is drawn at (`BuiltIn::fit`).
    /// Without a drawing, the level takes the tallest grid's area, scaled to `px`.
    fn new(px: u32, overlay: Option<BuiltIn>, tint: Color, level: Option<(f32, Color)>) -> Self {
        let layer = |icon: BuiltIn| icon.render(px).map(|b| b.tinted(tint));
        let (tallest, tallest_area) = LEVELS[LEVELS.len() - 1];
        let (grid, height) = BATTERY_BACK
            .fit(px)
            .map_or((tallest, px), |(drawing, height)| (drawing.grid, height));
        let unit = height as f32 / grid as f32;
        let area = LEVELS
            .iter()
            .find(|(g, _)| *g == grid)
            .map_or(tallest_area, |(_, area)| *area);
        Self {
            back: layer(BATTERY_BACK),
            front: layer(BATTERY_FRONT),
            overlay: overlay.and_then(layer),
            level: level.map(|(percent, color)| {
                let top = area.bottom - level_rows(percent, area.height());
                let level = RectF::new(
                    area.left * unit,
                    top * unit,
                    area.right * unit,
                    area.bottom * unit,
                );
                (level, color)
            }),
            opacity: 1.0,
        }
    }

    /// Draws the layers at the left of `rect`, centered vertically, at their own size: back,
    /// level, front, overlay. `height` is the icon's, logical px.
    fn draw(&self, canvas: &mut dyn Canvas, rect: RectF, height: f32) {
        let scale = canvas.scale();
        let left = canvas.snap(rect.left);
        let top = canvas.snap(rect.top + (rect.height() - height) / 2.0);
        let at = |layer: &Bitmap| {
            let (w, h) = (layer.width() as f32 / scale, layer.height() as f32 / scale);
            RectF::new(left, top, left + w, top + h)
        };
        if let Some(back) = &self.back {
            canvas.draw_bitmap(back, at(back), self.opacity);
        }
        if let Some((level, color)) = self.level {
            let level = RectF::new(
                canvas.snap(left + level.left / scale),
                canvas.snap(top + level.top / scale),
                canvas.snap(left + level.right / scale),
                canvas.snap(top + level.bottom / scale),
            );
            canvas.fill_rect(level, color.with_alpha(color.a * self.opacity));
        }
        for layer in [&self.front, &self.overlay].into_iter().flatten() {
            canvas.draw_bitmap(layer, at(layer), self.opacity);
        }
    }
}

/// What is drawn, after measuring.
struct View {
    icon: BatteryIcon,
    /// The icon's size, logical px.
    icon_size: (f32, f32),
    text: TwoLine,
}

struct BatterySensor {
    props: BatteryProps,
    /// The last sample; `None` before the first.
    sample: Option<BatterySample>,
    track: Tracker,
    /// Props changed by a click, until the bar takes them.
    changed: Option<Props>,
    view: Option<View>,
}

impl BatterySensor {
    fn new(props: BatteryProps) -> Self {
        Self {
            props,
            sample: None,
            track: Tracker::default(),
            changed: None,
            view: None,
        }
    }

    fn status(&self) -> Option<Status> {
        self.sample
            .as_ref()
            .map(|s| status(s, self.props.assume_charged_at()))
    }

    /// The time to empty shown, minutes: the battery's estimate, or at the mean speed of the
    /// last while if it is to be smoothed.
    fn time_to_empty(&self) -> Option<f32> {
        let sample = self.sample.as_ref()?;
        if self.props.smooth_time_to_empty {
            self.track.drain.time_left(sample.percent)
        } else {
            sample.time_to_empty.map(minutes)
        }
    }

    /// The time to full shown, minutes: the battery's estimate or the calculated one, up to
    /// the percentage at which the battery counts as charged.
    fn time_to_full(&self) -> Option<f32> {
        match self.props.time_to_full_source {
            Source::Os => self.sample.as_ref()?.time_to_full.map(minutes),
            Source::Calculated => {
                let target = self.props.assume_charged_at().unwrap_or(100.0);
                self.track.charge.time_to(target)
            }
        }
    }

    fn percent(&self) -> String {
        self.sample
            .as_ref()
            .map_or_else(String::new, |s| format::percent(f64::from(s.percent)))
    }

    /// The first line: the state; nothing before the first sample.
    fn label(&self) -> String {
        self.status().map_or_else(String::new, Status::label)
    }

    /// The second line: the percentage, or the time left or to full.
    fn value(&self) -> String {
        match self.status() {
            None | Some(Status::NoBattery) => String::new(),
            Some(Status::Draining { .. }) => match self.props.on_battery_show {
                Show::Percent => self.percent(),
                Show::Time => duration(self.time_to_empty()),
            },
            Some(Status::Charging) => match self.props.charging_show {
                Show::Percent => self.percent(),
                Show::Time => duration(self.time_to_full()),
            },
            // Assumed charged: the percentage would contradict *Full*.
            Some(Status::Full) => match self.props.assume_charged_at() {
                None => self.percent(),
                Some(_) => String::new(),
            },
        }
    }

    /// The battery's name, or *Battery {n}*.
    fn name(&self) -> String {
        match self.sample.as_ref().map(|s| s.name.as_str()) {
            Some(name) if !name.is_empty() => name.to_owned(),
            _ => t_args(
                "sensor.battery.numbered",
                &[("n", &(u64::from(self.props.battery) + 1).to_string())],
            ),
        }
    }

    /// Which battery it is, how long until it is empty or full, its charge, and how long the
    /// computer has run on it, if the sensor saw the charger go. The time comes first: it is
    /// what a battery is looked at for, and the bar shows the charge unless told otherwise.
    fn hint_block(&self) -> Option<HintBlock> {
        let status = self.status()?;
        let percent = f64::from(self.sample.as_ref()?.percent);
        let block = HintBlock::new(self.name());
        let time = match status {
            Status::NoBattery => return Some(block.note(t("sensor.battery.hint.absent"))),
            Status::Draining { .. } => Some(hint_time(self.time_to_empty())),
            Status::Charging => Some(hint_time(self.time_to_full())),
            Status::Full => None,
        };
        let unplugged = self.track.unplugged_for;
        let compact = |time: Duration| format::duration_compact(time.as_secs());
        let unplugged =
            unplugged.map(|time| HintValue::with_room_for(LONGEST_SHOWN, time, compact));
        Some(
            block
                .facts(self.showing(Show::Time), [time, None])
                .row(t("sensor.battery.hint.charge"), HintValue::percent(percent))
                .facts(t("sensor.battery.hint.unplugged"), [unplugged, None]),
        )
    }

    /// What the sensor shows as `show` in the current state, as its settings name it.
    fn showing(&self, show: Show) -> String {
        t(match (show, self.status()) {
            (Show::Percent, _) => "sensor.battery.show.percent",
            (Show::Time, Some(Status::Draining { .. })) => "sensor.battery.show.timeToEmpty",
            (Show::Time, _) => "sensor.battery.show.timeToFull",
        })
    }

    /// The icon's layers for the current status, `px` physical px tall, tinted with `tint`,
    /// the level in one of `colors`.
    fn icon(&self, px: u32, colors: StatusColors, tint: Color, opacity: f32) -> BatteryIcon {
        let overlay = match self.status() {
            Some(Status::Charging) => Some(BATTERY_CHARGING),
            Some(Status::Full) => Some(BATTERY_CHARGED),
            Some(Status::NoBattery) => Some(BATTERY_NONE),
            Some(Status::Draining { .. }) | None => None,
        };
        let level = self
            .sample
            .as_ref()
            .filter(|s| s.present && s.percent.round() > 0.0)
            .map(|s| (s.percent, level_color(s.percent, colors)));
        BatteryIcon {
            opacity,
            ..BatteryIcon::new(px, overlay, tint, level)
        }
    }
}

impl Sensor for BatterySensor {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        // 19×23, smaller only in a bar too low for it.
        let px = IconSize::Battery.physical(cx.theme, cx.scale);
        let logical_h = px as f32 / cx.scale;
        let (tint, opacity) = match self.inactive().then_some(cx.theme.inactive) {
            Some(Inactive::Opacity(fade)) => (cx.theme.sensor_text, fade),
            Some(Inactive::Colorize(color)) => (color, 1.0),
            None => (cx.theme.sensor_text, 1.0),
        };
        let icon = self.icon(px, cx.theme.status, tint, opacity);
        // Whole px, as the text after it is placed.
        let logical_w = icon
            .back
            .as_ref()
            .map_or(ASPECT * logical_h, |back| back.width() as f32 / cx.scale)
            .ceil();
        let view = View {
            icon,
            icon_size: (logical_w, logical_h),
            text: TwoLine::new(
                cx.text,
                cx.theme,
                &self.label(),
                &self.value(),
                &longest_texts(),
            ),
        };
        let width = (logical_w + GAP + view.text.width()).ceil();
        self.view = Some(view);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let Some(view) = &self.view else {
            return;
        };
        view.icon.draw(canvas, cx.rect, view.icon_size.1);
        let x = cx.rect.left + view.icon_size.0 + GAP;
        view.text.draw(
            canvas,
            (cx.rect.top, cx.rect.height()),
            x,
            cx.theme.sensor_text,
        );
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        let block = self.hint_block()?;
        // What a click shows instead; a full battery shows the same either way.
        let shown = match self.status()? {
            Status::Draining { .. } => self.props.on_battery_show,
            Status::Charging => self.props.charging_show,
            Status::Full | Status::NoBattery => return Some(HintContent::Block(block)),
        };
        Some(HintContent::Block(
            block.click(cx, || self.showing(shown.toggled())),
        ))
    }

    /// Switches between the percentage and the time for the current state and saves it.
    /// While a battery is there; a click toggles what it shows.
    fn clickable(&self, _cx: &SensorCtx) -> bool {
        !matches!(self.status(), None | Some(Status::NoBattery))
    }

    fn click(&mut self, _cx: &SensorCtx) -> ClickResult {
        let (key, show) = match self.status() {
            None | Some(Status::NoBattery) => return ClickResult::None,
            Some(Status::Draining { .. }) => ("onBatteryShow", &mut self.props.on_battery_show),
            Some(Status::Charging | Status::Full) => {
                ("chargingShow", &mut self.props.charging_show)
            }
        };
        *show = show.toggled();
        let mut changes = Props::new();
        changes.insert(key.into(), Value::from(show.id()));
        self.changed = Some(changes);
        ClickResult::Handled
    }

    fn take_props(&mut self) -> Option<Props> {
        self.changed.take()
    }

    /// Keeps the charge history unless another battery is chosen.
    fn reconfigure(&mut self, props: &Props) -> bool {
        match typed::<BatteryProps>(props) {
            Ok(props) if props.battery == self.props.battery => {
                self.props = props;
                true
            }
            _ => false,
        }
    }

    fn inactive(&self) -> bool {
        self.status() == Some(Status::NoBattery)
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        [self.label(), self.value()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn topics(&self) -> Vec<TopicRequest> {
        vec![TopicRequest {
            topic: Topic::Battery(self.props.battery),
            interval: BATTERY_EVERY,
        }]
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, cx: &SensorCtx) -> bool {
        let Sample::Battery(sample) = sample else {
            return false;
        };
        let before = (self.label(), self.value(), self.hint_block());
        let status = status(sample, self.props.assume_charged_at());
        self.track.update(sample, status, Instant::now());
        self.sample = Some(sample.clone());
        // Once per charge: the charger can come off.
        if status == Status::Charging
            && !self.track.alerted
            && let Some(above) = self.props.alert_above()
            && sample.percent.round() > above
        {
            self.track.alerted = true;
            let percent = format::percent(f64::from(sample.percent));
            cx.platform.notify(
                &t("sensor.battery.name"),
                &t_args("sensor.battery.alert", &[("percent", &percent)]),
            );
        }
        before != (self.label(), self.value(), self.hint_block())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::test_support::{Harness, draw, measure, resolved};

    fn props(stored: serde_json::Value) -> Props {
        resolved(SCHEMA, stored)
    }

    fn create(stored: serde_json::Value) -> BatterySensor {
        BatterySensor::new(typed(&props(stored)).expect("valid props"))
    }

    fn sample(percent: f32, ac: bool, state: BatteryState) -> BatterySample {
        BatterySample {
            present: true,
            name: "SMP 5B10".into(),
            percent,
            ac_online: ac,
            state,
            time_to_empty: None,
            time_to_full: None,
        }
    }

    fn feed(h: &Harness, sensor: &mut BatterySensor, s: BatterySample) -> bool {
        sensor.on_sample(&Topic::Battery(0), &Sample::Battery(s), &h.ctx())
    }

    #[test]
    fn states_follow_the_power_line_and_assumed_charge() {
        let on_battery = sample(73.0, false, BatteryState::Discharging);
        assert_eq!(status(&on_battery, None), Status::Draining { low: false });
        let above = sample(10.6, false, BatteryState::Discharging);
        assert_eq!(status(&above, None), Status::Draining { low: false });
        let low = sample(10.4, false, BatteryState::Discharging);
        assert_eq!(status(&low, None), Status::Draining { low: true });
        let charging = sample(73.0, true, BatteryState::Charging);
        assert_eq!(status(&charging, None), Status::Charging);
        // Held at 80 % by a charge limit: the OS says it is not charging.
        let held = sample(80.0, true, BatteryState::NotCharging);
        assert_eq!(status(&held, None), Status::Full);
        // Assumed charged at 95 %: below it counts as charging, from it as full.
        assert_eq!(status(&held, Some(95.0)), Status::Charging);
        let nearly = sample(96.0, true, BatteryState::Charging);
        assert_eq!(status(&nearly, Some(95.0)), Status::Full);
        let gone = BatterySample {
            present: false,
            ..held
        };
        assert_eq!(status(&gone, None), Status::NoBattery);
    }

    /// In proportion on every grid; only 0 % is empty and only 100 % full.
    #[test]
    fn the_level_is_the_share_of_the_charge() {
        for (_, area) in LEVELS {
            let rows = area.height();
            assert_eq!(level_rows(50.0, rows), rows / 2.0);
            assert_eq!(level_rows(25.0, rows), rows / 4.0);
            assert_eq!(level_rows(0.4, rows), 0.0, "shown as 0%");
            assert_eq!(level_rows(1.0, rows), 2.0);
            assert_eq!(level_rows(99.4, rows), rows - 1.0);
            assert_eq!(level_rows(99.6, rows), rows, "shown as 100%");
            for p in 1..=100 {
                let p = p as f32;
                assert!(level_rows(p, rows) >= level_rows(p - 1.0, rows), "{p}");
            }
        }
    }

    #[test]
    fn the_level_is_colored_when_the_charge_runs_out() {
        let colors = StatusColors::ON_DARK;
        let color = |p| level_color(p, colors);
        assert_eq!([100.0, 21.0].map(color), [colors.good; 2]);
        assert_eq!([20.4, 11.0].map(color), [colors.caution; 2]);
        assert_eq!([10.4, 1.0].map(color), [colors.critical; 2]);
    }

    /// WCAG's 3:1 for graphics, over the themes' own bar colors, opaque: each level against the
    /// empty part above it (the back layer over the bar), and the charging and charged marks
    /// (white or dark, with a black edge) on it.
    #[test]
    fn the_level_stands_out_on_dark_and_light_bars() {
        use crate::platform::decode_image;
        let back = decode_image(BATTERY_BACK.drawings[0].svg, None).expect("decoded");
        let (_, area) = LEVELS[0];
        let at = (area.top as u32 * back.width() + area.left as u32) * 4 + 3;
        let share = f32::from(back.pixels()[at as usize]) / 255.0;
        let hex = |s| Color::from_hex(s).expect("a color");
        for (bar, text) in [
            ("#1C1C1F", "#FFFFFF"),
            ("#2A2A2E", "#FFFFFF"),
            ("#F3F3F3", "#1A1A1A"),
        ] {
            let text = hex(text);
            let colors = StatusColors::beside(text);
            let under = hex(bar);
            let mix = |over: f32, under: f32| over * share + under * (1.0 - share);
            let empty = Color {
                r: mix(text.r, under.r),
                g: mix(text.g, under.g),
                b: mix(text.b, under.b),
                a: 1.0,
            };
            for color in [colors.good, colors.caution, colors.critical] {
                let level = color.contrast(empty);
                assert!(level >= 3.0, "{bar}: {color:?} {level}");
                let mark = color.contrast(text).max(color.contrast(Color::BLACK));
                assert!(mark >= 3.0, "{bar}: a mark on {color:?} {mark}");
            }
        }
    }

    /// At 150 % the 23 px drawing is scaled to 35 px, 29 wide; every layer is drawn at that
    /// size, the sensor taking 20 logical px for it.
    #[test]
    fn the_layers_keep_their_size_at_150_percent() {
        use crate::platform::recording::RecordingCanvas;
        let h = Harness::new();
        let mut battery = create(json!({}));
        feed(&h, &mut battery, sample(73.0, true, BatteryState::Charging));
        let cx = LayoutCtx {
            scale: 1.5,
            ..h.layout()
        };
        let width = battery.measure(&cx);
        // 20 + 3 + "Low Battery" (11 × 5 px).
        assert_eq!(width, 78.0);
        let mut canvas = RecordingCanvas::new(1.5);
        battery.draw(
            &mut canvas,
            &DrawCtx {
                theme: &h.theme,
                rect: RectF::new(0.0, 0.0, width, 28.0),
            },
        );
        let dump = canvas.dump();
        let bitmaps: Vec<&str> = dump.lines().filter(|l| l.starts_with("bitmap")).collect();
        assert_eq!(bitmaps.len(), 3, "back, front, charging: {dump}");
        for line in bitmaps {
            assert!(
                line.starts_with("bitmap 29×35 into 0,2 19.33×23.33 "),
                "{dump}"
            );
        }
    }

    /// At any scale the width holds the icon, rounded up to whole px as the text after it is
    /// placed, then the text: none of it falls outside the sensor.
    #[test]
    fn the_text_ends_inside_the_width_at_any_scale() {
        use crate::look::theme::Theme;
        let h = Harness::new();
        // The room for "Low Battery" is 55.55 px, so a fraction of a px left out shows.
        let theme = Theme {
            small_size: 10.1,
            ..h.theme.clone()
        };
        let mut battery = create(json!({}));
        feed(&h, &mut battery, sample(73.0, true, BatteryState::Charging));
        for scale in [1.0, 1.25, 1.5, 1.75] {
            let cx = LayoutCtx {
                theme: &theme,
                scale,
                ..h.layout()
            };
            let width = battery.measure(&cx);
            let view = battery.view.as_ref().expect("measured");
            let (icon, text) = (view.icon_size.0, view.text.width());
            assert_eq!(icon, icon.ceil(), "{scale}: the icon on whole px");
            assert!(
                width >= icon + GAP + text,
                "{scale}: {width} for {icon} + {text}"
            );
            assert_eq!(width, (icon + GAP + text).ceil(), "{scale}");
        }
    }

    /// On every grid the level's area is inside the outline: the front layer leaves it clear
    /// and the back fills it.
    #[test]
    fn the_level_fills_the_inside_on_every_grid() {
        use crate::platform::decode_image;
        for drawing in BATTERY_BACK.drawings {
            let grid = drawing.grid;
            let (_, area) = LEVELS
                .iter()
                .find(|(g, _)| *g == grid)
                .expect("a level area for every grid");
            let front = BATTERY_FRONT.drawings.iter().find(|d| d.grid == grid);
            let front = decode_image(front.expect("the same grids").svg, None).expect("decoded");
            let back = decode_image(drawing.svg, None).expect("decoded");
            let alpha =
                |b: &Bitmap, x: u32, y: u32| b.pixels()[((y * b.width() + x) * 4 + 3) as usize];
            for y in area.top as u32..area.bottom as u32 {
                for x in area.left as u32..area.right as u32 {
                    assert_eq!(alpha(&front, x, y), 0, "{grid} px: the front at {x},{y}");
                    assert!(alpha(&back, x, y) > 0, "{grid} px: the back at {x},{y}");
                }
            }
            // A px of the inside is left around it.
            for (x, y) in [
                (area.left as u32 - 1, area.top as u32),
                (area.right as u32, area.top as u32),
                (area.left as u32, area.top as u32 - 1),
                (area.left as u32, area.bottom as u32),
            ] {
                assert_eq!(alpha(&front, x, y), 0, "{grid} px: the front at {x},{y}");
            }
        }
    }

    #[test]
    fn labels_values_and_the_icon() {
        let h = Harness::new();
        let mut battery = create(json!({}));
        assert_eq!(
            (battery.label(), battery.value()),
            (String::new(), String::new())
        );
        assert!(feed(
            &h,
            &mut battery,
            sample(73.0, false, BatteryState::Discharging)
        ));
        assert_eq!(
            (battery.label().as_str(), battery.value().as_str()),
            ("In Use", "73%")
        );
        assert!(!battery.inactive());
        // 19 + 3 + "Low Battery" (11 × 5 px).
        assert_eq!(measure(&mut battery), 77.0);
        let dump = draw(&battery, 77.0);
        let lines: Vec<&str> = dump.lines().collect();
        // Centered: 2.5 px from the top, on whole px.
        assert_eq!(lines[0], "bitmap 19×23 into 12,3 19×23 opacity 1", "{dump}");
        // The level: 73 % of the 13 px area, on whole px, in its color.
        assert_eq!(lines[1], "fill rect 17,13 9×9 #6CCB5F", "{dump}");
        assert_eq!(
            lines[2], "bitmap 19×23 into 12,3 19×23 opacity 1",
            "front: {dump}"
        );
        assert!(
            lines[3].contains("\"In Use\"") && lines[3].contains(" at 34,"),
            "{dump}"
        );

        feed(
            &h,
            &mut battery,
            sample(10.0, false, BatteryState::Discharging),
        );
        assert_eq!(battery.label(), "Low Battery");
        feed(&h, &mut battery, sample(60.0, true, BatteryState::Charging));
        assert_eq!(
            (battery.label().as_str(), battery.value().as_str()),
            ("Charging", "60%")
        );
        feed(&h, &mut battery, sample(100.0, true, BatteryState::Full));
        assert_eq!(
            (battery.label().as_str(), battery.value().as_str()),
            ("Full", "100%")
        );
        // Assumed charged: no percentage next to Full.
        let mut assumed = create(json!({ "assumeChargedAt": 95 }));
        feed(&h, &mut assumed, sample(97.0, true, BatteryState::Charging));
        assert_eq!(
            (assumed.label().as_str(), assumed.value().as_str()),
            ("Full", "")
        );
        // No battery: inactive, crossed out, no level.
        let mut none = create(json!({ "battery": 1 }));
        feed(
            &h,
            &mut none,
            BatterySample {
                present: false,
                ..sample(0.0, true, BatteryState::Unknown)
            },
        );
        assert_eq!(none.label(), "No Battery");
        assert!(none.inactive());
        measure(&mut none);
        let dump = draw(&none, 77.0);
        assert!(!dump.contains("fill rect"), "{dump}");
        assert!(
            dump.starts_with("bitmap 19×23 into 12,3 19×23 opacity 0.78"),
            "{dump}"
        );
    }

    /// From before the first sample, in every state, with the percentage or a time.
    #[test]
    fn keeps_its_width_whatever_it_shows() {
        let h = Harness::new();
        for show in ["percent", "time"] {
            let mut battery = create(json!({ "onBatteryShow": show, "chargingShow": show }));
            let width = measure(&mut battery);
            for (percent, ac, state) in [
                (9.0, false, BatteryState::Discharging),
                (100.0, false, BatteryState::Discharging),
                (9.0, true, BatteryState::Charging),
                (100.0, true, BatteryState::Full),
            ] {
                for minutes in [None, Some(9), Some(23 * 60 + 59)] {
                    let time = minutes.map(|m| Duration::from_secs(m * 60));
                    let sample = BatterySample {
                        time_to_empty: time,
                        time_to_full: time,
                        ..sample(percent, ac, state)
                    };
                    feed(&h, &mut battery, sample);
                    let shown = (battery.label(), battery.value());
                    assert_eq!(measure(&mut battery), width, "{shown:?}");
                }
            }
            let gone = BatterySample {
                present: false,
                ..sample(0.0, true, BatteryState::Unknown)
            };
            feed(&h, &mut battery, gone);
            assert_eq!(measure(&mut battery), width, "No Battery");
        }
        // Which is the widest depends on the font, so there is room for each.
        assert_eq!(
            longest_texts(),
            [
                "No Battery",
                "Charging",
                "Full",
                "In Use",
                "Low Battery",
                "100%",
                "23h 59m",
                "unknown"
            ]
        );
    }

    #[test]
    fn times_left_and_to_full() {
        let h = Harness::new();
        let mut battery = create(json!({ "onBatteryShow": "time", "chargingShow": "time" }));
        feed(
            &h,
            &mut battery,
            sample(73.0, false, BatteryState::Discharging),
        );
        assert_eq!(battery.value(), "unknown");
        assert_eq!(battery.accessible_value(&h.ctx()), "In Use, unknown");
        let left = BatterySample {
            time_to_empty: Some(Duration::from_secs(2 * 3600 + 41 * 60)),
            ..sample(73.0, false, BatteryState::Discharging)
        };
        feed(&h, &mut battery, left);
        assert_eq!(battery.value(), "2h 41m");
        let to_full = BatterySample {
            time_to_full: Some(Duration::from_secs(52 * 60)),
            ..sample(73.0, true, BatteryState::Charging)
        };
        feed(&h, &mut battery, to_full);
        assert_eq!(battery.value(), "52m");
        assert_eq!(
            h.hint(&battery).as_deref(),
            Some("SMP 5B10, Time until full: 52m, Charge: 73%, Click: Percent full")
        );
    }

    /// A charge read every 10 s for `length` minutes, `percent` its charge at a minute.
    fn charged(length: u32, percent: impl Fn(f32) -> f32) -> Charge {
        let start = Instant::now();
        let mut charge = Charge::default();
        for tick in 0..=length * 6 {
            let at = Duration::from_secs(u64::from(tick) * 10);
            charge.add(start + at, percent(minutes(at)));
        }
        charge
    }

    fn close(estimate: Option<f32>, expected: f32, within: f32) -> bool {
        estimate.is_some_and(|m| (m - expected).abs() <= within)
    }

    #[test]
    fn the_time_to_full_follows_the_charging() {
        // Half a percent a minute from 40 %: 45 % after ten minutes, 110 minutes to go, 90 up
        // to 90 %.
        let steady = charged(10, |m| 40.0 + m * 0.5);
        assert!(close(steady.time_to(100.0), 110.0, 0.1));
        assert!(close(steady.time_to(90.0), 90.0, 0.1));
        assert!(close(steady.time_to(45.0), 0.0, 0.1), "never less than 0");
        // As whole percentages the same charge is a staircase, which the line evens out.
        let whole = charged(10, |m| (40.0 + m * 0.5).round());
        assert!(close(whole.time_to(100.0), 110.0, 8.0), "{whole:?}");
        // The charge slows: once the window has passed, only the new speed counts.
        let slower = charged(40, |m| {
            40.0 + if m < 20.0 { m } else { 20.0 + (m - 20.0) / 4.0 }
        });
        assert!(close(slower.time_to(100.0), 140.0, 0.1), "{slower:?}");
    }

    #[test]
    fn the_time_to_full_needs_time_and_growth() {
        let fast = |m: f32| 40.0 + m * 2.0;
        assert_eq!(charged(0, fast).time_to(100.0), None, "a single reading");
        assert_eq!(charged(4, fast).time_to(100.0), None, "8 % but 4 minutes");
        assert!(charged(5, fast).time_to(100.0).is_some());
        // 0.1 % a minute: 2 % after 20 minutes, further back than the window usually reaches.
        let slow = |m: f32| 95.0 + m * 0.1;
        assert_eq!(charged(19, slow).time_to(100.0), None);
        assert!(close(charged(21, slow).time_to(100.0), 29.0, 0.5));
        // A battery that stands still has none, and its readings do not pile up.
        let still = charged(3 * 60, |_| 80.0);
        assert_eq!(still.time_to(100.0), None);
        assert_eq!(still.readings.len(), 361, "an hour of them");
    }

    #[test]
    fn a_charge_ends_when_it_pauses_or_the_charger_goes() {
        let mut track = Tracker::default();
        let t0 = Instant::now();
        let min = |m: u64| t0 + Duration::from_secs(m * 60);
        let charging = sample(50.0, true, BatteryState::Charging);
        track.update(&charging, Status::Charging, t0);
        track.alerted = true;
        track.update(
            &sample(80.0, true, BatteryState::Full),
            Status::Full,
            min(1),
        );
        assert!(track.charge.readings.is_empty(), "paused");
        assert!(track.alerted, "still the same charge for the alert");
        track.update(&charging, Status::Charging, min(2));
        assert_eq!(track.charge.readings.len(), 1);
        let draining = Status::Draining { low: false };
        let on_battery = sample(53.0, false, BatteryState::Discharging);
        track.update(&on_battery, draining, min(10));
        assert!(track.charge.readings.is_empty() && !track.alerted);
        assert_eq!(
            track.unplugged_for,
            Some(Duration::ZERO),
            "seen going on battery"
        );
        track.update(&on_battery, draining, min(82));
        assert_eq!(track.unplugged_for, Some(Duration::from_secs(72 * 60)));
    }

    /// *Infodock's estimate* shows that one, up to *Charged at*, and no other until it has one.
    #[test]
    fn the_calculated_time_to_full_is_shown() {
        let h = Harness::new();
        let mut battery = create(json!({
            "chargingShow": "time", "timeToFullSource": "calculated", "assumeChargedAt": 95
        }));
        let charging = BatterySample {
            time_to_full: Some(Duration::from_secs(20 * 60)),
            ..sample(45.0, true, BatteryState::Charging)
        };
        feed(&h, &mut battery, charging);
        assert_eq!(battery.value(), "unknown", "not the battery's own");
        // 45 % after ten minutes at half a percent each: 100 minutes to 95 %.
        battery.track.charge = charged(10, |m| 40.0 + m * 0.5);
        assert_eq!(battery.value(), "1h 40m");
    }

    /// A drain of readings `(second, percent, minutes left)`.
    fn drained(readings: impl IntoIterator<Item = (u64, f32, Option<f32>)>) -> Drain {
        let start = Instant::now();
        let mut drain = Drain::default();
        for (second, percent, left) in readings {
            let left = left.map(|m| Duration::from_secs_f32(m * 60.0));
            drain.add(start + Duration::from_secs(second), percent, left);
        }
        drain
    }

    #[test]
    fn the_time_left_at_the_mean_speed_of_the_window() {
        // The first reading alone is the battery's own estimate.
        assert!(close(
            drained([(0, 60.0, Some(120.0))]).time_left(60.0),
            120.0,
            0.1
        ));
        // Half a percent a minute for five minutes, then two: 1.25 on average, 48 minutes.
        // The mean of the times, 120 and 30 minutes, would be 75.
        let half = |t: u64| Some(if t < 300 { 120.0 } else { 30.0 });
        for every in [10, 60] {
            let steps = (0..=600 / every).map(|i| i * every);
            let drain = drained(steps.map(|t| (t, 60.0, half(t))));
            // The change falls between two readings, so within one of them.
            assert!(close(drain.time_left(60.0), 48.0, 3.0), "every {every} s");
        }
        // A burst of extra readings at one moment does not weigh more.
        let burst = (0..=600).step_by(10).map(|t| (t, 60.0, Some(120.0)));
        let burst = burst.chain((0..50).map(|_| (600, 60.0, Some(12.0))));
        assert!(close(drained(burst).time_left(60.0), 120.0, 1.0));
    }

    #[test]
    fn the_smoothed_time_left_forgets_what_the_window_left() {
        // After a gap longer than the window, e.g. asleep, only the new reading counts.
        let woken = drained([(0, 60.0, Some(120.0)), (3600, 50.0, Some(50.0))]);
        assert!(close(woken.time_left(50.0), 50.0, 0.1));
        // Without estimates, the last ones hold until the window has passed them.
        let silent = |second| drained([(0, 60.0, Some(120.0)), (second, 60.0, None)]);
        assert!(silent(590).time_left(60.0).is_some());
        assert_eq!(silent(610).time_left(60.0), None);
        assert_eq!(drained([(0, 0.0, Some(0.0))]).time_left(0.0), None);
    }

    /// *Smooth the time left* shows the mean of the window, the rest the battery's estimate;
    /// plugging in ends the drain.
    #[test]
    fn the_time_left_can_be_smoothed() {
        let h = Harness::new();
        let smooth = json!({ "onBatteryShow": "time", "smoothTimeToEmpty": true });
        let mut battery = create(smooth);
        let left = |m: u64| BatterySample {
            time_to_empty: Some(Duration::from_secs(m * 60)),
            ..sample(60.0, false, BatteryState::Discharging)
        };
        feed(&h, &mut battery, left(30));
        assert_eq!(battery.value(), "30m");
        battery.track.drain = drained((0..=60).map(|i| (i * 10, 60.0, Some(100.0))));
        assert_eq!(battery.value(), "1h 40m");
        battery.props.smooth_time_to_empty = false;
        assert_eq!(battery.value(), "30m");
        feed(&h, &mut battery, sample(60.0, true, BatteryState::Charging));
        assert!(battery.track.drain.readings.is_empty());
    }

    #[test]
    fn hint_rows() {
        let mut h = Harness::new();
        let mut battery = create(json!({}));
        assert_eq!(h.hint(&battery), None);
        feed(
            &h,
            &mut battery,
            sample(73.0, false, BatteryState::Discharging),
        );
        assert_eq!(
            h.hint(&battery).as_deref(),
            Some(
                "SMP 5B10, Time until empty: unknown, Charge: 73%, \
                 Click: Time until empty"
            )
        );
        feed(&h, &mut battery, sample(100.0, true, BatteryState::Full));
        assert_eq!(h.hint(&battery).as_deref(), Some("SMP 5B10, Charge: 100%"));
        // Unplugged while watched: the time on battery joins. No click reaches the sensor.
        h.lock_clicks();
        let unplugged = BatterySample {
            time_to_empty: Some(Duration::from_secs(161 * 60)),
            ..sample(99.0, false, BatteryState::Discharging)
        };
        feed(&h, &mut battery, unplugged);
        assert_eq!(
            h.hint(&battery).as_deref(),
            Some("SMP 5B10, Time until empty: 2h 41m, Charge: 99%, On battery: 0m")
        );
        let unnamed = BatterySample {
            name: String::new(),
            ..sample(50.0, false, BatteryState::Discharging)
        };
        feed(&h, &mut battery, unnamed);
        let text = h.hint(&battery).expect("a hint");
        assert!(text.starts_with("Battery 1, "), "{text}");
        let missing = BatterySample {
            present: false,
            name: String::new(),
            ..sample(0.0, true, BatteryState::Unknown)
        };
        feed(&h, &mut battery, missing);
        assert_eq!(
            h.hint(&battery).as_deref(),
            Some("Battery 1, Not in this computer")
        );
    }

    #[test]
    fn a_click_toggles_and_saves_what_the_state_shows() {
        let h = Harness::new();
        let mut battery = create(json!({}));
        assert_eq!(
            battery.click(&h.ctx()),
            ClickResult::None,
            "nothing known yet"
        );
        feed(
            &h,
            &mut battery,
            sample(73.0, false, BatteryState::Discharging),
        );
        assert_eq!(battery.click(&h.ctx()), ClickResult::Handled);
        assert_eq!(battery.value(), "unknown");
        assert_eq!(
            battery.take_props(),
            Some(props(json!({ "onBatteryShow": "time" }))).map(|p| p
                .into_iter()
                .filter(|(k, _)| k == "onBatteryShow")
                .collect())
        );
        assert_eq!(battery.take_props(), None, "taken once");
        // Charging toggles its own line.
        feed(&h, &mut battery, sample(74.0, true, BatteryState::Charging));
        battery.click(&h.ctx());
        assert_eq!(
            battery.take_props(),
            Some(
                json!({ "chargingShow": "time" })
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
            )
        );
        // The saved props come back: taken in place, keeping the history.
        let saved = props(json!({ "onBatteryShow": "time", "chargingShow": "time" }));
        assert!(battery.reconfigure(&saved));
        assert_eq!(battery.track.charge.readings.len(), 1);
        assert!(
            !battery.reconfigure(&props(json!({ "battery": 1 }))),
            "another battery"
        );
    }

    #[test]
    fn the_alert_shows_once_per_charge() {
        let h = Harness::new();
        let mut battery = create(json!({ "alertAbove": 90 }));
        feed(&h, &mut battery, sample(90.0, true, BatteryState::Charging));
        assert!(h.platform.log().is_empty());
        feed(&h, &mut battery, sample(91.0, true, BatteryState::Charging));
        feed(&h, &mut battery, sample(92.0, true, BatteryState::Charging));
        assert_eq!(
            h.platform.log(),
            ["notify Battery: Battery at 91% — you can unplug the charger"]
        );
        // Full and charging again on AC (99 % ↔ 100 %): the same charge, no new alert.
        feed(&h, &mut battery, sample(100.0, true, BatteryState::Full));
        feed(&h, &mut battery, sample(99.0, true, BatteryState::Charging));
        assert_eq!(h.platform.log().len(), 1);
        // Unplugged and charging again: a new charge, a new alert.
        feed(
            &h,
            &mut battery,
            sample(91.0, false, BatteryState::Discharging),
        );
        feed(&h, &mut battery, sample(92.0, true, BatteryState::Charging));
        assert_eq!(h.platform.log().len(), 2);
    }

    #[test]
    fn imports_every_legacy_percentage() {
        let imported = |assume: &str, alert: &str| {
            let (props, _, warnings) = crate::sensors::test_support::convert_legacy(
                &BatteryType,
                &Harness::new().platform,
                "DockBatteryLife",
                &[("assume-charged", assume), ("alert-level", alert)],
            );
            assert!(warnings.is_empty(), "{assume}, {alert}: {warnings:?}");
            (
                props["assumeChargedAt"].clone(),
                props["alertAbove"].clone(),
            )
        };
        assert_eq!(imported("-1", "-1"), (json!("os"), json!("never")));
        assert_eq!(imported("95", "80"), (json!(95), json!(80)));
        assert_eq!(imported("96", "91"), (json!(95), json!(90)));
        assert_eq!(imported("99", "94"), (json!(95), json!(90)));
        assert_eq!(imported("100", "95"), (json!(100), json!(95)));
    }

    #[test]
    fn reads_its_battery() {
        let battery = create(json!({ "battery": 1 }));
        assert_eq!(
            battery.topics(),
            [TopicRequest {
                topic: Topic::Battery(1),
                interval: BATTERY_EVERY,
            }]
        );
        assert_eq!(BatteryType.requires(), [Capability::Battery]);
    }
}
