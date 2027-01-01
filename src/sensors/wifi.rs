//! `wifi` — Wi-Fi Signal: a signal icon in six levels with the network name above the signal in
//! percent or dBm, or under *Wi-Fi*. Offline it is inactive. When Windows withholds the name for
//! want of location access, the hint says so and a click opens those settings.

use std::time::Duration;

use serde::Deserialize;

use super::common::icon::{BarIcon, IconSize, Look};
use super::common::icon_label::IconLabel;
use super::common::icon_set::WIFI;
use super::common::two_line::TwoLine;
use super::format;
use super::hint::{HintBlock, HintValue};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::{
    Capability, Category, ClickResult, DrawCtx, HintContent, LayoutCtx, MsgKey, Props, Sensor,
    SensorCtx, SensorType, State, typed,
};
use crate::i18n::{t, t_args};
use crate::platform::{Canvas, WifiStatus};
use crate::sampler::{Sample, Topic, TopicRequest};

/// What a click opens.
const WIFI_SETTINGS: &str = "ms-settings:network-wifi";
const LOCATION_SETTINGS: &str = "ms-settings:privacy-location";

const SCHEMA: &[PropField] = &[
    PropField::new(
        "title",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.wifi.field.title",
        Lit::Str(""),
    )
    .describe("sensor.wifi.field.title.help"),
    PropField::new(
        "interval",
        FieldKind::Interval {
            min: 1.0,
            max: 30.0,
        },
        "sensor.field.interval",
        Lit::Int(2),
    ),
    PropField::new(
        "display",
        FieldKind::Select {
            options: &[
                SelectOption {
                    value: Lit::Str("name"),
                    label: "sensor.wifi.display.name",
                },
                SelectOption {
                    value: Lit::Str("percent"),
                    label: "sensor.wifi.display.percent",
                },
                SelectOption {
                    value: Lit::Str("dbm"),
                    label: "sensor.wifi.display.dbm",
                },
            ],
        },
        "sensor.wifi.field.display",
        Lit::Str("percent"),
    ),
];

/// The Wi-Fi's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("title", "title"),
    LegacyKey::new("interval", "interval"),
    LegacyKey::options(
        "display-mode",
        "display",
        &[
            ("0", Lit::Str("name")),
            ("1", Lit::Str("percent")),
            ("2", Lit::Str("dbm")),
        ],
    ),
];

pub struct WifiType;

impl SensorType for WifiType {
    fn id(&self) -> &'static str {
        "wifi"
    }

    fn category(&self) -> Category {
        Category::Network
    }

    fn name(&self) -> &'static str {
        "sensor.wifi.name"
    }

    fn description(&self) -> &'static str {
        "sensor.wifi.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockWiFi"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn requires(&self) -> &'static [Capability] {
        &[Capability::Wifi]
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(Wifi {
            props: typed(props)?,
            status: None,
            view: None,
        }))
    }

    fn summary(&self, props: &Props) -> Option<String> {
        let title = props.get("title").and_then(|v| v.as_str())?;
        (!title.is_empty()).then(|| title.to_owned())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Display {
    Name,
    Percent,
    Dbm,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WifiProps {
    /// Empty: the network name, or *Wi-Fi* above it.
    title: String,
    /// Seconds.
    interval: u64,
    display: Display,
}

/// The icon level: 0 offline or with the radio off, otherwise 1–5 by quality.
pub fn level(status: &WifiStatus) -> usize {
    if !online(status) {
        return 0;
    }
    match status.quality {
        80.. => 5,
        60.. => 4,
        40.. => 3,
        20.. => 2,
        _ => 1,
    }
}

/// Connected through a radio that is on.
fn online(status: &WifiStatus) -> bool {
    status.available && status.radio_on && status.connected
}

/// The band and channel of a center frequency in MHz, e.g. 5180 → (`5 GHz`, 36).
fn band_channel(mhz: u32) -> Option<(&'static str, u32)> {
    Some(match mhz {
        2484 => ("sensor.wifi.band.2", 14),
        2412..=2472 => ("sensor.wifi.band.2", (mhz - 2407) / 5),
        5000..=5925 => ("sensor.wifi.band.5", (mhz - 5000) / 5),
        // 6 GHz: channel n at 5950 + 5n MHz, and channel 2 below them at 5935 MHz.
        5935 => ("sensor.wifi.band.6", 2),
        5955..=7125 => ("sensor.wifi.band.6", (mhz - 5950) / 5),
        _ => return None,
    })
}

/// The readings with the longest texts, which the hint keeps room for, as the bar does for the
/// received power. No received power has more digits than this one.
const LONGEST_DBM: i32 = -100;
/// The highest channel, of the 6 GHz band.
const LONGEST_CHANNEL: u32 = 233;
/// A link rate, Mbit/s; a faster one widens the hint.
const LONGEST_MBPS: u32 = 9999;
/// The standards with the longest names, as [`WifiStatus::phy`] gives them.
const LONGEST_PHYS: [&str; 4] = ["802.11ac", "802.11ad", "802.11ax", "802.11be"];
/// The bands [`band_channel`] gives.
const BANDS: [MsgKey; 3] = [
    "sensor.wifi.band.2",
    "sensor.wifi.band.5",
    "sensor.wifi.band.6",
];

/// The message `key` with `n` as its `{name}`.
fn with_number(key: MsgKey, name: &str, n: impl ToString) -> String {
    t_args(key, &[(name, &n.to_string())])
}

/// The received power, e.g. `-58 dBm`.
fn dbm(value: i32) -> String {
    with_number("sensor.wifi.dbm", "value", value)
}

struct Wifi {
    props: WifiProps,
    /// From the `wifi` topic; `None` before its first sample.
    status: Option<WifiStatus>,
    view: Option<IconLabel>,
}

impl Wifi {
    fn online(&self) -> bool {
        self.status.as_ref().is_some_and(online)
    }

    fn location_denied(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| online(s) && s.location_denied)
    }

    /// The network name, or *Wi-Fi* while Windows withholds it or there is none.
    fn network(&self) -> String {
        self.status
            .as_ref()
            .filter(|s| online(s))
            .and_then(|s| s.ssid.clone())
            .unwrap_or_else(|| t("sensor.wifi.generic"))
    }

    /// The first line: the title, or the network name; where the second line shows that, *Wi-Fi*,
    /// which says what it is the name of.
    fn label(&self) -> String {
        if !self.props.title.is_empty() {
            self.props.title.clone()
        } else if self.props.display == Display::Name {
            t("sensor.wifi.generic")
        } else {
            self.network()
        }
    }

    fn percent(status: &WifiStatus) -> String {
        format::percent(f64::from(status.quality))
    }

    /// The second line: `offline`, or the signal or name as `display` says; the percentage where
    /// what it says is not known.
    fn value(&self) -> String {
        let Some(status) = self.status.as_ref() else {
            return String::new();
        };
        if !online(status) {
            return t("sensor.wifi.offline");
        }
        match self.props.display {
            Display::Name => status.ssid.clone(),
            Display::Dbm => status.rssi_dbm.map(dbm),
            Display::Percent => None,
        }
        .unwrap_or_else(|| Self::percent(status))
    }

    /// The values the sensor has room for, so it keeps its width while the signal changes and
    /// while there is none. A network's name has the room it takes.
    fn longest_values(&self) -> Vec<String> {
        let mut values = vec![t("sensor.wifi.offline"), format::percent(100.0)];
        if self.props.display == Display::Dbm {
            values.push(dbm(LONGEST_DBM));
        }
        values
    }

    /// The network, then what a slow connection can come from: the signal, the band and the
    /// link; or what to do while there is none of it. A network whose name Windows withholds
    /// has the reason under *Wi-Fi*.
    fn hint_block(&self, cx: &SensorCtx) -> HintBlock {
        let block = HintBlock::new(self.network());
        let block = match self.status.as_ref() {
            None => block,
            Some(s) if !s.radio_on && s.available => block.note(t("sensor.wifi.hint.radioOff")),
            Some(s) if !online(s) => block.note(t("sensor.wifi.hint.offline")),
            Some(s) => {
                let block = if s.location_denied {
                    block.note(t("sensor.wifi.hint.unnamed"))
                } else {
                    block
                };
                let place = s.frequency_mhz.and_then(band_channel);
                let place = place.map(|(band, n)| {
                    let channel = |n| with_number("sensor.wifi.channel", "channel", n);
                    let channel = HintValue::with_room_for(LONGEST_CHANNEL, n, channel);
                    let band = HintValue {
                        text: t(band),
                        room: BANDS.map(t).into(),
                    };
                    (band, channel)
                });
                let (band, channel) = place.unzip();
                let mbps = |n| with_number("sensor.wifi.mbps", "value", n);
                let speed = s.link_mbps;
                let speed = speed.map(|n| HintValue::with_room_for(LONGEST_MBPS, n, mbps));
                let standard = s.phy.map(|phy| HintValue {
                    text: phy.to_owned(),
                    room: LONGEST_PHYS.map(str::to_owned).into(),
                });
                let power = s.rssi_dbm;
                let power = power.map(|n| HintValue::with_room_for(LONGEST_DBM, n, dbm));
                block
                    .facts(
                        t("sensor.wifi.hint.signal"),
                        [Some(HintValue::percent(f64::from(s.quality))), power],
                    )
                    .facts(t("sensor.wifi.hint.band"), [band, channel])
                    .facts(t("sensor.wifi.hint.link"), [speed, standard])
            }
        };
        block.click(cx, || {
            t(if self.location_denied() {
                "sensor.wifi.hint.location"
            } else {
                "sensor.hint.windowsSettings"
            })
        })
    }
}

impl Sensor for Wifi {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let level = self.status.as_ref().map_or(0, level);
        let look = Look::built_in(IconSize::Own, WIFI[level], 100);
        let mut icon = BarIcon::default();
        icon.measure(look.inactive(self.inactive()), cx);
        let (label, value) = (self.label(), self.value());
        let text = TwoLine::new(cx.text, cx.theme, &label, &value, &self.longest_values());
        let view = IconLabel::new(icon, text);
        let width = view.width();
        self.view = Some(view);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        if let Some(view) = &self.view {
            view.draw(canvas, cx, cx.theme.sensor_text);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        Some(HintContent::Block(self.hint_block(cx)))
    }

    /// Opens the Wi-Fi settings, or the location settings while they withhold the name.
    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        cx.platform.open(if self.location_denied() {
            LOCATION_SETTINGS
        } else {
            WIFI_SETTINGS
        });
        ClickResult::Handled
    }

    /// Offline.
    fn inactive(&self) -> bool {
        self.status.is_some() && !self.online()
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
            topic: Topic::Wifi,
            interval: Duration::from_secs(self.props.interval.max(1)),
        }]
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Sample::Wifi(status) = sample else {
            return false;
        };
        if self.status.as_ref() == Some(status) {
            return false;
        }
        self.status = Some(status.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::test_support::{Harness, draw, measure, resolved};

    fn create(stored: serde_json::Value) -> Wifi {
        let props = resolved(SCHEMA, stored);
        Wifi {
            props: typed(&props).expect("valid props"),
            status: None,
            view: None,
        }
    }

    fn connected() -> WifiStatus {
        WifiStatus {
            available: true,
            radio_on: true,
            connected: true,
            ssid: Some("HomeNet".into()),
            quality: 78,
            rssi_dbm: Some(-58),
            frequency_mhz: Some(5180),
            link_mbps: Some(1201),
            phy: Some("802.11ax"),
            location_denied: false,
        }
    }

    fn feed(h: &Harness, sensor: &mut Wifi, status: WifiStatus) -> bool {
        sensor.on_sample(&Topic::Wifi, &Sample::Wifi(status), &h.ctx())
    }

    #[test]
    fn levels_bands_and_rssi() {
        let at = |quality| {
            level(&WifiStatus {
                quality,
                ..connected()
            })
        };
        assert_eq!(
            [at(80), at(79), at(60), at(40), at(20), at(19)],
            [5, 4, 4, 3, 2, 1]
        );
        let off = WifiStatus {
            radio_on: false,
            ..connected()
        };
        assert_eq!(level(&off), 0);
        assert_eq!(band_channel(2412), Some(("sensor.wifi.band.2", 1)));
        assert_eq!(band_channel(2484), Some(("sensor.wifi.band.2", 14)));
        assert_eq!(band_channel(5180), Some(("sensor.wifi.band.5", 36)));
        assert_eq!(band_channel(5955), Some(("sensor.wifi.band.6", 1)));
        assert_eq!(band_channel(5935), Some(("sensor.wifi.band.6", 2)));
        assert_eq!(band_channel(5940), None, "between the bands' grids");
        assert_eq!(band_channel(900), None);
    }

    #[test]
    fn name_above_the_signal() {
        let h = Harness::new();
        let mut wifi = create(json!({}));
        assert!(feed(&h, &mut wifi, connected()));
        assert!(!feed(&h, &mut wifi, connected()));
        assert_eq!(
            (wifi.label().as_str(), wifi.value().as_str()),
            ("HomeNet", "78%")
        );
        let dbm = create(json!({ "display": "dbm" }));
        let mut dbm = dbm;
        feed(&h, &mut dbm, connected());
        assert_eq!(dbm.value(), "-58 dBm");
        // Fixed metrics: a 20 px icon 24 px wide, 3 px, "HomeNet" (35 px).
        assert_eq!(measure(&mut wifi), 62.0);
        let dump = draw(&wifi, 62.0);
        assert!(
            dump.starts_with("bitmap 24×20 into 12,4 24×20 opacity 1\n"),
            "{dump}"
        );
    }

    /// Under a title, where no network's name decides the width: from before the first sample,
    /// with any signal and with none.
    #[test]
    fn keeps_its_width_while_the_signal_changes() {
        let h = Harness::new();
        let at = |quality, rssi_dbm| WifiStatus {
            quality,
            rssi_dbm,
            ..connected()
        };
        let offline = WifiStatus {
            connected: false,
            ssid: None,
            ..connected()
        };
        // 24 + 3 + "offline" (7 × 5 px), or "-100 dBm" (8).
        for (display, width) in [("percent", 62.0), ("dbm", 67.0)] {
            let mut wifi = create(json!({ "display": display, "title": "Home" }));
            assert_eq!(measure(&mut wifi), width, "not read yet");
            for status in [
                at(9, Some(-96)),
                at(100, Some(-40)),
                at(1, Some(-100)),
                at(78, None),
                offline.clone(),
            ] {
                feed(&h, &mut wifi, status);
                assert_eq!(measure(&mut wifi), width, "{}", wifi.value());
            }
        }
    }

    /// Under the title, or under what it is the name of, which stays there offline; the
    /// percentage while the name is withheld.
    #[test]
    fn the_name_alone() {
        let h = Harness::new();
        let offline = WifiStatus {
            connected: false,
            ssid: None,
            ..connected()
        };
        let unnamed = WifiStatus {
            ssid: None,
            location_denied: true,
            ..connected()
        };
        for (title, label) in [("", "Wi-Fi"), ("Office", "Office")] {
            let mut wifi = create(json!({ "display": "name", "title": title }));
            for (status, value) in [
                (connected(), "HomeNet"),
                (offline.clone(), "offline"),
                (unnamed.clone(), "78%"),
            ] {
                feed(&h, &mut wifi, status);
                assert_eq!(
                    (wifi.label().as_str(), wifi.value().as_str()),
                    (label, value)
                );
            }
        }
    }

    #[test]
    fn offline_is_inactive() {
        let h = Harness::new();
        let mut wifi = create(json!({}));
        assert!(!wifi.inactive(), "unknown yet");
        let offline = WifiStatus {
            connected: false,
            ssid: None,
            ..connected()
        };
        feed(&h, &mut wifi, offline);
        assert!(wifi.inactive());
        assert_eq!(
            (wifi.label().as_str(), wifi.value().as_str()),
            ("Wi-Fi", "offline")
        );
        assert_eq!(
            h.hint(&wifi).as_deref(),
            Some("Wi-Fi, Choose a network to go online, Click: Windows Settings")
        );
        let radio_off = WifiStatus {
            radio_on: false,
            ..connected()
        };
        feed(&h, &mut wifi, radio_off);
        assert!(wifi.inactive());
        assert_eq!(
            h.hint(&wifi).as_deref(),
            Some("Wi-Fi, Check airplane mode and the Wi-Fi switch, Click: Windows Settings")
        );
        measure(&mut wifi);
        assert!(draw(&wifi, 60.0).starts_with("bitmap 24×20 into 12,4 24×20 opacity 0.78"));
    }

    #[test]
    fn hint_and_click() {
        let mut h = Harness::new();
        let mut wifi = create(json!({}));
        feed(&h, &mut wifi, connected());
        assert_eq!(
            h.hint(&wifi).as_deref(),
            Some(
                "HomeNet, Signal: 78%, -58 dBm, Band: 5 GHz, channel 36, \
                 Link: 1201 Mbps, 802.11ax, Click: Windows Settings"
            )
        );
        assert_eq!(wifi.click(&h.ctx()), ClickResult::Handled);
        h.lock_clicks();
        let locked = h.hint(&wifi).expect("a hint");
        assert!(locked.ends_with("802.11ax"), "{locked}");
        assert_eq!(h.platform.log(), ["open ms-settings:network-wifi"]);
    }

    #[test]
    fn without_location_access_the_name_is_withheld() {
        let h = Harness::new();
        let mut wifi = create(json!({}));
        let denied = WifiStatus {
            ssid: None,
            frequency_mhz: None,
            link_mbps: None,
            phy: None,
            quality: 84,
            location_denied: true,
            ..connected()
        };
        feed(&h, &mut wifi, denied);
        assert_eq!(
            (wifi.label().as_str(), wifi.value().as_str()),
            ("Wi-Fi", "84%")
        );
        assert!(!wifi.inactive());
        assert_eq!(
            h.hint(&wifi).as_deref(),
            Some(
                "Wi-Fi, Windows hides the name, which tells where you are, \
                 Signal: 84%, -58 dBm, Click: Windows Settings › Location"
            )
        );
        wifi.click(&h.ctx());
        assert_eq!(h.platform.log(), ["open ms-settings:privacy-location"]);
    }

    #[test]
    fn reads_at_its_interval() {
        let wifi = create(json!({ "interval": 5 }));
        assert_eq!(
            wifi.topics(),
            [TopicRequest {
                topic: Topic::Wifi,
                interval: Duration::from_secs(5),
            }]
        );
        assert_eq!(WifiType.requires(), [Capability::Wifi]);
    }
}
