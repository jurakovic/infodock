//! `disk-meter` — how full a drive is on the `disk/<X:\>` topic: a meter of the
//! used fraction with the used or free share or size as its value. A click opens the drive in
//! Explorer; a drive that is missing (or has no medium) shows `n/a` and is inactive.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::common::meter::Meter;
use super::format::{self, Numbers, percent};
use super::hint::HintBlock;
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::{
    Category, ClickResult, ColorChoice, DefaultsCtx, DrawCtx, HintContent, LayoutCtx, Props,
    Sensor, SensorCtx, SensorType, State, color, typed,
};
use crate::i18n::{t, t_args};
use crate::platform::{Canvas, DriveKind, Volume};
use crate::sampler::{DiskSample, Sample, Topic, TopicRequest};

/// The drive when the machine has no fixed one (and the static default).
const FALLBACK_DRIVE: &str = "C:\\";

macro_rules! options {
    ($($value:literal => $label:literal),* $(,)?) => {
        &[$(SelectOption { value: Lit::Str($value), label: $label }),*]
    };
}

const SCHEMA: &[PropField] = &[
    PropField::new(
        "title",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.disk.field.title",
        Lit::Str(""),
    )
    .describe("sensor.disk.field.title.help"),
    PropField::new(
        "drive",
        FieldKind::Drive { hide_optical: true },
        "sensor.disk.field.drive",
        Lit::Str(FALLBACK_DRIVE),
    )
    .machine(),
    PropField::new(
        "mode",
        FieldKind::Select {
            options: options!(
                "usedPercent" => "sensor.disk.mode.usedPercent",
                "freePercent" => "sensor.disk.mode.freePercent",
                "usedBytes" => "sensor.disk.mode.usedBytes",
                "freeBytes" => "sensor.disk.mode.freeBytes",
            ),
        },
        "sensor.disk.field.mode",
        Lit::Str("usedPercent"),
    ),
    PropField::new(
        "interval",
        FieldKind::Interval {
            min: 10.0,
            max: 300.0,
        },
        "sensor.field.interval",
        Lit::Int(30),
    ),
    PropField::new(
        "color",
        FieldKind::ColorMode { dynamic: true },
        "sensor.field.color",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
];

/// The Disk Meter's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("title", "title"),
    LegacyKey::new("disk", "drive"),
    LegacyKey::options(
        "mode",
        "mode",
        &[
            ("0", Lit::Str("usedPercent")),
            ("1", Lit::Str("freePercent")),
            ("2", Lit::Str("usedBytes")),
            ("3", Lit::Str("freeBytes")),
        ],
    ),
    LegacyKey::new("interval", "interval"),
    LegacyKey::new("colorize", "color"),
];

/// How a volume is named in lists and on the Disk launcher: its label, or
/// else its kind, with the letter: `Local Disk (C:)`, `Data (D:)`. Labels are read only from
/// local drives, so naming never waits for a server or a disc.
pub fn volume_name(volume: &Volume) -> String {
    let name = if volume.label.is_empty() {
        t(match volume.kind {
            DriveKind::Fixed => "volume.fixed",
            DriveKind::Removable => "volume.removable",
            DriveKind::Optical => "volume.optical",
            DriveKind::Network => "volume.network",
            DriveKind::Ram => "volume.ram",
            DriveKind::Other => "volume.other",
        })
    } else {
        volume.label.clone()
    };
    let letter = volume.root.trim_end_matches('\\');
    t_args("volume.entry", &[("name", &name), ("drive", letter)])
}

/// The first fixed drive, the machine-derived default.
fn first_fixed(volumes: &[Volume]) -> Option<&str> {
    volumes
        .iter()
        .find(|v| v.kind == DriveKind::Fixed)
        .map(|v| v.root.as_str())
}

pub struct DiskMeterType;

impl SensorType for DiskMeterType {
    fn id(&self) -> &'static str {
        "disk-meter"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.diskMeter.name"
    }

    fn description(&self) -> &'static str {
        "sensor.diskMeter.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockDiskMeter"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn machine_defaults(&self, ctx: &DefaultsCtx) -> Props {
        let volumes = ctx.platform.volumes();
        let drive = first_fixed(&volumes).unwrap_or(FALLBACK_DRIVE);
        let mut props = Props::new();
        props.insert("drive".into(), Value::from(drive));
        props
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(DiskMeter {
            props: typed(props)?,
            sample: None,
            meter: None,
        }))
    }

    fn summary(&self, props: &Props) -> Option<String> {
        props
            .get("drive")
            .and_then(Value::as_str)
            .map(str::to_owned)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Mode {
    UsedPercent,
    FreePercent,
    UsedBytes,
    FreeBytes,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskProps {
    /// Empty: the drive's letter, `C:`.
    title: String,
    drive: String,
    mode: Mode,
    interval: u64,
    color: ColorChoice,
}

struct DiskMeter {
    props: DiskProps,
    sample: Option<DiskSample>,
    meter: Option<Meter>,
}

fn used_fraction(s: &DiskSample) -> f32 {
    if s.total > 0 {
        (s.total - s.free.min(s.total)) as f32 / s.total as f32
    } else {
        0.0
    }
}

impl DiskMeter {
    /// The title, or the drive's letter, which tells one drive from another in the room the value
    /// has anyway.
    fn label(&self) -> String {
        if self.props.title.is_empty() {
            self.props.drive.trim_end_matches('\\').to_owned()
        } else {
            self.props.title.clone()
        }
    }

    fn absent(&self) -> bool {
        self.sample.is_some_and(|s| !s.present)
    }

    /// The value line: the used or free share or size; `n/a` for an absent
    /// drive, nothing before the first sample.
    fn value(&self, numbers: Numbers) -> String {
        let Some(s) = self.sample else {
            return String::new();
        };
        if !s.present {
            return t("format.notAvailable");
        }
        let used = s.total - s.free.min(s.total);
        let share = |part: u64| {
            if s.total > 0 {
                100.0 * part as f64 / s.total as f64
            } else {
                0.0
            }
        };
        match self.props.mode {
            Mode::UsedPercent => percent(share(used)),
            Mode::FreePercent => percent(share(s.free)),
            Mode::UsedBytes => format::bytes(used, numbers),
            Mode::FreeBytes => format::bytes(s.free, numbers),
        }
    }

    fn bytes_mode(&self) -> bool {
        matches!(self.props.mode, Mode::UsedBytes | Mode::FreeBytes)
    }
}

impl Sensor for DiskMeter {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let value = self.value(cx.numbers);
        let meter = Meter::new(cx.text, cx.theme, &self.label(), &value, !self.bytes_mode());
        let width = meter.width();
        self.meter = Some(meter);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let Some(meter) = &self.meter else {
            return;
        };
        let fraction = self
            .sample
            .as_ref()
            .filter(|s| s.present)
            .map_or(0.0, used_fraction);
        let standard = cx.theme.sensor_text;
        let fill = color::resolve(&self.props.color, standard, fraction, cx.theme.status);
        let inactive = self.absent().then_some(cx.theme.inactive);
        meter.draw(canvas, cx, fraction, fill, inactive);
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        let s = self.sample?;
        // The drive's own letter, which a title of the user's hides.
        let letter = self.props.drive.trim_end_matches('\\');
        let block = HintBlock::new(t_args("sensor.disk.hint.title", &[("drive", letter)]));
        Some(HintContent::Block(if s.present {
            let used = s.total - s.free.min(s.total);
            let share = 100.0 * f64::from(used_fraction(&s));
            block
                .usage(used, s.total, share, cx.numbers)
                .click(cx, || t("sensor.disk.hint.explorer"))
        } else {
            block.note(t("sensor.disk.hint.absent"))
        }))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        !self.absent()
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        if self.absent() {
            return ClickResult::None;
        }
        cx.platform.open(&self.props.drive);
        ClickResult::Handled
    }

    fn inactive(&self) -> bool {
        self.absent()
    }

    fn accessible_value(&self, cx: &SensorCtx) -> String {
        self.value(cx.numbers)
    }

    fn topics(&self) -> Vec<TopicRequest> {
        vec![TopicRequest {
            topic: Topic::Disk(self.props.drive.clone()),
            interval: Duration::from_secs(self.props.interval.max(1)),
        }]
    }

    fn on_sample(&mut self, topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let (Topic::Disk(drive), Sample::Disk(disk)) = (topic, sample) else {
            return false;
        };
        if *drive != self.props.drive || self.sample == Some(*disk) {
            return false;
        }
        self.sample = Some(*disk);
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::schema::resolve;
    use crate::sensors::test_support::{Harness, created};
    use crate::test_util::NO_PLATFORM;

    const GB: u64 = 1 << 30;

    fn create(stored: serde_json::Value) -> Box<dyn Sensor> {
        created(&DiskMeterType, stored)
    }

    fn disk(total: u64, free: u64) -> Sample {
        Sample::Disk(DiskSample {
            present: true,
            total,
            free,
        })
    }

    fn c() -> Topic {
        Topic::Disk("C:\\".into())
    }

    #[test]
    fn meter_shows_the_used_share() {
        let h = Harness::new();
        let mut meter = create(json!({}));
        assert_eq!(
            meter.topics()[0],
            TopicRequest {
                topic: c(),
                interval: Duration::from_secs(30)
            }
        );
        assert!(meter.on_sample(&c(), &disk(1000 * GB, 250 * GB), &h.ctx()));
        assert!(!meter.on_sample(&c(), &disk(1000 * GB, 250 * GB), &h.ctx()));
        assert!(
            !meter.on_sample(&Topic::Disk("D:\\".into()), &disk(1, 1), &h.ctx()),
            "another drive"
        );
        let (width, dump) = h.drawn(meter.as_mut());
        // As wide as a CPU Meter: "C:" needs less than the "100%" there is room for, 12 + 20 px.
        assert_eq!(width, 32.0);
        let lines: Vec<&str> = dump.lines().collect();
        // 75 % of the 20 px bar.
        assert_eq!(lines[1], "fill rect 0,9 8×15 #FFFFFF");
        assert!(lines[2].starts_with("text \"C:\""), "{dump}");
        assert!(lines[3].starts_with("text \"75%\""), "{dump}");
    }

    #[test]
    fn the_value_follows_the_mode() {
        let h = Harness::new();
        let value = |mode: &str| {
            let mut meter = create(json!({ "mode": mode, "title": "System" }));
            meter.on_sample(&c(), &disk(953 * GB, 241 * GB), &h.ctx());
            let (width, dump) = h.drawn(meter.as_mut());
            (meter.accessible_value(&h.ctx()), width, dump)
        };
        assert_eq!(value("usedPercent").0, "75%");
        assert_eq!(value("freePercent").0, "25%");
        assert_eq!(value("usedBytes").0, "712.0 GiB");
        let (free, width, dump) = value("freeBytes");
        assert_eq!(free, "241.0 GiB");
        // Under the label, 9 characters of 5 px.
        assert_eq!(width, 12.0 + 45.0);
        assert!(
            dump.contains("text \"241.0 GiB\"") && dump.contains(" at 12,14 "),
            "{dump}"
        );
    }

    #[test]
    fn absent_drives_are_inactive() {
        let h = Harness::new();
        let mut meter = create(json!({ "drive": "E:\\" }));
        assert!(!meter.inactive(), "nothing read yet");
        let absent = Sample::Disk(DiskSample::default());
        meter.on_sample(&Topic::Disk("E:\\".into()), &absent, &h.ctx());
        assert!(meter.inactive());
        let (_, dump) = h.drawn(meter.as_mut());
        assert!(
            dump.starts_with("fill rect 0,4 8×20 #FFFFFF/16%\n"),
            "{dump}"
        );
        assert!(dump.contains("text \"n/a\""), "{dump}");
        assert_eq!(
            h.hint(meter.as_ref()).as_deref(),
            Some("Drive E:, Not connected, or no disc or card in it")
        );
        assert_eq!(meter.click(&h.ctx()), ClickResult::None);
    }

    #[test]
    fn hint_and_click() {
        let mut h = Harness::new();
        // The hint has the letter, which the title hides on the bar.
        let mut meter = create(json!({ "title": "System", "mode": "freeBytes" }));
        assert!(meter.hint(&h.ctx()).is_none());
        meter.on_sample(&c(), &disk(953 * GB, 241 * GB), &h.ctx());
        assert_eq!(
            h.hint(meter.as_ref()).as_deref(),
            Some(
                "Drive C:, Used: 712.0 GiB, 75%, Left: 241.0 GiB, 25%, Total: 953.0 GiB, \
                 Click: Explorer"
            )
        );
        assert_eq!(meter.click(&h.ctx()), ClickResult::Handled);
        assert_eq!(h.platform.log(), ["open C:\\"]);
        h.lock_clicks();
        let locked = h.hint(meter.as_ref()).expect("a hint");
        assert!(locked.ends_with("Total: 953.0 GiB"), "{locked}");
    }

    #[test]
    fn the_first_fixed_drive_is_the_default() {
        let volume = |root: &str, kind| Volume::new(root, kind, "");
        let volumes = [
            volume("A:\\", DriveKind::Removable),
            volume("D:\\", DriveKind::Fixed),
            volume("E:\\", DriveKind::Fixed),
        ];
        assert_eq!(first_fixed(&volumes), Some("D:\\"));
        assert_eq!(first_fixed(&volumes[..1]), None);
        let ctx = DefaultsCtx {
            platform: &NO_PLATFORM,
        };
        assert_eq!(DiskMeterType.machine_defaults(&ctx)["drive"], "C:\\");
        let (props, _) = resolve(SCHEMA, &Props::new(), &Props::new());
        assert_eq!(DiskMeterType.summary(&props).as_deref(), Some("C:\\"));
    }
}
