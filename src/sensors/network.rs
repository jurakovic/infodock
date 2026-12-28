//! `network-graph` — a network connection's traffic on the `net/<id|auto>` topic:
//! receive above the middle and send below it, each scaled to its configured maximum or the
//! largest rate in view, with both rates beside the plot. A click opens Network Connections.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::common::dual_graph::{self, Series};
use super::common::graph::{self, GraphText, PlotStyle};
use super::common::history::History;
use super::format::{Numbers, longest_rates, rate};
use super::hint::{HintBlock, HintValue};
use super::legacy::{self, LegacyCtx, LegacyKey};
use super::schema::{FieldKind, Lit, PropField};
use super::{
    Category, ClickResult, ColorChoice, DrawCtx, HintContent, LayoutCtx, Props, Sensor, SensorCtx,
    SensorType, State, typed,
};
use crate::config::exchange::Warning;
use crate::config::legacy::LegacyProps;
use crate::i18n::{t, t_args};
use crate::platform::{Canvas, NetInterface};
use crate::sampler::{NetSample, Sample, Topic, TopicRequest};

/// Network Connections, opened by a click (`control.exe ncpa.cpl`).
const NETWORK_CONNECTIONS: &str = "ncpa.cpl";
/// The smallest scale, bytes per second (1 KiB/s).
const MIN_SCALE: f32 = 1024.0;

const SCHEMA: &[PropField] = &[
    PropField::new(
        "adapter",
        FieldKind::NetAdapter,
        "sensor.network.field.adapter",
        Lit::Null,
    )
    .describe("sensor.network.field.adapter.help"),
    PropField::new(
        "bandwidth",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.network.field.bandwidth",
        Lit::Str(""),
    )
    .describe("sensor.network.field.bandwidth.help"),
    graph::INTERVAL,
    graph::WIDTH,
    graph::BK_COLOR,
    graph::BK_OPACITY,
    graph::GRID_COLOR,
    graph::GRID_OPACITY,
    PropField::new(
        "topColor",
        FieldKind::ColorMode { dynamic: true },
        "sensor.network.field.topColor",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
    PropField::new(
        "topOpacity",
        FieldKind::Opacity { min: 20 },
        "sensor.network.field.topOpacity",
        Lit::Int(86),
    ),
    PropField::new(
        "bottomColor",
        FieldKind::ColorMode { dynamic: true },
        "sensor.network.field.bottomColor",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
    PropField::new(
        "bottomOpacity",
        FieldKind::Opacity { min: 20 },
        "sensor.network.field.bottomOpacity",
        Lit::Int(86),
    ),
    PropField::new(
        "flipBottom",
        FieldKind::Bool,
        "sensor.network.field.flipBottom",
        Lit::Bool(true),
    )
    .describe("sensor.network.field.flipBottom.help"),
];

/// The Network Graph's legacy XML keys; the adapter is matched against this computer's connections.
const LEGACY_KEYS: &[LegacyKey] = graph::legacy_keys![
    LegacyKey::new("bandwidth", "bandwidth"),
    LegacyKey::new("graph-top-color", "topColor"),
    LegacyKey::new("graph-top-opacity", "topOpacity"),
    LegacyKey::new("graph-bottom-color", "bottomColor"),
    LegacyKey::new("graph-bottom-opacity", "bottomOpacity"),
    LegacyKey::new("graph-bottom-flip", "flipBottom"),
];
/// The legacy adapter: its description.
const LEGACY_ADAPTER: &str = "net-adapter";

/// The connection a legacy layout names by `adapter`: the adapter's description,
/// or else the connection's name, ignoring case.
fn legacy_adapter<'a>(interfaces: &'a [NetInterface], adapter: &str) -> Option<&'a NetInterface> {
    let adapter = adapter.trim();
    let named = |name: &str| name.trim().eq_ignore_ascii_case(adapter);
    interfaces
        .iter()
        .find(|i| named(&i.description))
        .or_else(|| interfaces.iter().find(|i| named(&i.alias)))
}

/// The configured maxima, bytes per second: `"in,out"`, or one value for both.
/// Anything that is not a positive number scales automatically.
pub fn bandwidth(text: &str) -> (Option<f32>, Option<f32>) {
    let parse = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    match text.split_once(',') {
        Some((rx, tx)) => (parse(rx), parse(tx)),
        None => {
            let both = parse(text);
            (both, both)
        }
    }
}

/// A series' scale: the configured maximum, the largest rate in view or 1 KiB/s,
/// whichever is largest.
pub fn scale(configured: Option<f32>, history: &History) -> f32 {
    let seen = history
        .iter()
        .filter(|v| v.is_finite())
        .fold(0.0f32, f32::max);
    configured.unwrap_or(0.0).max(seen).max(MIN_SCALE)
}

pub struct NetworkGraphType;

impl SensorType for NetworkGraphType {
    fn id(&self) -> &'static str {
        "network-graph"
    }

    fn category(&self) -> Category {
        Category::Network
    }

    fn name(&self) -> &'static str {
        "sensor.networkGraph.name"
    }

    fn description(&self) -> &'static str {
        "sensor.networkGraph.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockNetwork"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    /// The legacy adapter becomes the connection it names on this computer; empty, or one it
    /// lacks (with a warning), is Automatic.
    fn convert_legacy(&self, raw: &LegacyProps, cx: &mut LegacyCtx) -> Props {
        let mut raw = raw.clone();
        let adapter = raw.remove(LEGACY_ADAPTER);
        let mut props = legacy::convert(SCHEMA, LEGACY_KEYS, &raw, cx);
        if let Some(adapter) = adapter.filter(|a| !a.trim().is_empty()) {
            let interfaces = cx.defaults.platform.net_interfaces();
            match legacy_adapter(&interfaces, &adapter) {
                Some(found) => {
                    props.insert(
                        "adapter".into(),
                        json!({ "id": found.id, "name": found.alias }),
                    );
                }
                None => cx.warnings.push(Warning::UnknownAdapter {
                    legacy: cx.legacy_type.to_owned(),
                    adapter,
                }),
            }
        }
        props
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        let props: NetworkProps = typed(props)?;
        let columns = props.plot.plot_width() as usize;
        let maxima = bandwidth(&props.bandwidth);
        Ok(Box::new(NetworkGraph {
            props,
            maxima,
            sample: None,
            rx: History::new(columns),
            tx: History::new(columns),
            text: None,
        }))
    }

    fn summary(&self, props: &Props) -> Option<String> {
        Some(adapter_name(props.get("adapter").and_then(adapter)))
    }
}

/// A chosen adapter, as stored: `{ id, name }`; `null` is Automatic.
#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Adapter {
    id: String,
    name: String,
}

fn adapter(value: &Value) -> Option<Adapter> {
    serde_json::from_value(value.clone()).ok()
}

fn adapter_name(adapter: Option<Adapter>) -> String {
    adapter.map_or_else(|| t("sensor.network.automatic"), |a| a.name)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetworkProps {
    adapter: Option<Adapter>,
    bandwidth: String,
    interval: u64,
    #[serde(flatten)]
    plot: PlotStyle,
    top_color: ColorChoice,
    top_opacity: u32,
    bottom_color: ColorChoice,
    bottom_opacity: u32,
    flip_bottom: bool,
}

struct NetworkGraph {
    props: NetworkProps,
    /// The configured maxima of receive and send.
    maxima: (Option<f32>, Option<f32>),
    sample: Option<NetSample>,
    /// Bytes per second received and sent, one per column.
    rx: History,
    tx: History,
    text: Option<GraphText>,
}

impl NetworkGraph {
    fn topic(&self) -> Topic {
        Topic::Net(self.props.adapter.as_ref().map(|a| a.id.clone()))
    }

    /// The receive and send rates; nothing before the first sample.
    fn rates(&self, numbers: Numbers) -> (String, String) {
        match &self.sample {
            Some(s) => (rate(s.rx_rate, numbers), rate(s.tx_rate, numbers)),
            None => Default::default(),
        }
    }

    fn scales(&self) -> (f32, f32) {
        (
            scale(self.maxima.0, &self.rx),
            scale(self.maxima.1, &self.tx),
        )
    }
}

impl Sensor for NetworkGraph {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let (rx, tx) = self.rates(cx.numbers);
        let reserve = longest_rates(cx.numbers);
        let text = GraphText::new(cx.text, cx.theme, &rx, &tx, &reserve);
        let width = text.sensor_width(self.props.plot.plot_width());
        self.text = Some(text);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let p = &self.props;
        let plot = graph::plot_rect(cx, p.plot.plot_width());
        graph::draw_backdrop(canvas, plot, p.plot.backdrop(cx.theme));
        let (rx_scale, tx_scale) = self.scales();
        let colors = cx.theme.graph;
        let top = Series {
            history: &self.rx,
            max: rx_scale,
            columns: graph::columns(&p.top_color, p.top_opacity, colors.first, cx.theme),
        };
        let bottom = Series {
            history: &self.tx,
            max: tx_scale,
            columns: graph::columns(&p.bottom_color, p.bottom_opacity, colors.second, cx.theme),
        };
        dual_graph::draw(canvas, plot, &top, &bottom, p.flip_bottom);
        if let Some(text) = &self.text {
            text.draw(canvas, cx);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        let s = self.sample.as_ref()?;
        let name = if s.present {
            s.alias.clone()
        } else {
            adapter_name(self.props.adapter.clone())
        };
        let block = HintBlock::new(name);
        let block = if s.present && s.up {
            // The bar's two lines have no names, and the graph's halves no scale.
            let (rx_scale, tx_scale) = self.scales();
            let traffic = |now: f64, top: f32| {
                [now, f64::from(top)].map(|value| Some(HintValue::rate(value, cx.numbers)))
            };
            let block = if s.description.is_empty() || s.description == s.alias {
                block
            } else {
                block.note(&s.description)
            };
            block
                .heads(
                    t("sensor.network.hint.now"),
                    t("sensor.network.hint.fullHeight"),
                )
                .facts(
                    t("sensor.network.hint.receive"),
                    traffic(s.rx_rate, rx_scale),
                )
                .facts(t("sensor.network.hint.send"), traffic(s.tx_rate, tx_scale))
        } else {
            block.note(t("sensor.network.hint.down"))
        };
        Some(HintContent::Block(
            block.click(cx, || t("sensor.network.hint.connections")),
        ))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        cx.platform.open(NETWORK_CONNECTIONS);
        ClickResult::Handled
    }

    fn accessible_value(&self, cx: &SensorCtx) -> String {
        if self.sample.is_none() {
            return String::new();
        }
        let (rx, tx) = self.rates(cx.numbers);
        t_args("sensor.network.accessible", &[("rx", &rx), ("tx", &tx)])
    }

    fn topics(&self) -> Vec<TopicRequest> {
        vec![TopicRequest {
            topic: self.topic(),
            interval: Duration::from_secs(self.props.interval.max(1)),
        }]
    }

    fn on_sample(&mut self, topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Sample::Net(net) = sample else {
            return false;
        };
        if *topic != self.topic() {
            return false;
        }
        self.rx.push(net.rx_rate as f32);
        self.tx.push(net.tx_rate as f32);
        self.sample = Some(net.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::schema::resolve;
    use crate::sensors::test_support::{Harness, created};
    use crate::test_util::FakePlatform;

    const KB: f64 = 1024.0;

    const MB: f64 = 1024.0 * KB;

    fn create(stored: serde_json::Value) -> Box<dyn Sensor> {
        created(&NetworkGraphType, stored)
    }

    fn net(rx: f64, tx: f64) -> Sample {
        Sample::Net(NetSample {
            present: true,
            id: "WIFI".into(),
            alias: "Wi-Fi".into(),
            description: "Intel(R) Wi-Fi 6E AX211".into(),
            up: true,
            rx_rate: rx,
            tx_rate: tx,
            ..NetSample::default()
        })
    }

    const AUTO: Topic = Topic::Net(None);

    #[test]
    fn plots_receive_up_and_send_down_scaled_to_the_view() {
        let h = Harness::new();
        let mut graph = create(json!({}));
        assert_eq!(graph.topics()[0].topic, AUTO);
        graph.on_sample(&AUTO, &net(2.0 * MB, 100.0 * KB), &h.ctx());
        graph.on_sample(&AUTO, &net(1.0 * MB, 200.0 * KB), &h.ctx());
        let (width, dump) = h.drawn(graph.as_mut());
        // A 50 px plot, the gap and a column for "999.9 MiB/s" (11 characters).
        assert_eq!(width, 50.0 + 4.0 + 55.0);
        let lines: Vec<&str> = dump.lines().collect();
        // Halves of 9 px. Receive is scaled to its 2 MiB/s peak, so the newest 1 MiB/s is half
        // of the upper half; send to 200 KiB/s, so the newest fills the lower half.
        assert_eq!(lines[0], "fill rect 49,9 1×4 #70A9E6/86%");
        assert_eq!(lines[1], "fill rect 48,4 1×9 #70A9E6/86%");
        assert_eq!(lines[2], "fill rect 49,15 1×9 #FFFFFF/86%");
        assert!(lines[4].starts_with("text \"1.0 MiB/s\""), "{dump}");
        assert!(lines[5].starts_with("text \"200.0 KiB/s\""), "{dump}");
        assert!(
            !graph.on_sample(&Topic::Net(Some("ETH".into())), &net(1.0, 1.0), &h.ctx()),
            "another adapter"
        );
    }

    #[test]
    fn configured_maxima_and_the_smallest_scale() {
        assert_eq!(bandwidth(""), (None, None));
        assert_eq!(bandwidth("1000"), (Some(1000.0), Some(1000.0)));
        assert_eq!(
            bandwidth(" 12500000 , 2500000"),
            (Some(12.5e6), Some(2.5e6))
        );
        assert_eq!(bandwidth("fast,-1"), (None, None));
        let mut history = History::new(5);
        assert_eq!(scale(None, &history), 1024.0, "1 KiB/s at least");
        history.push(5000.0);
        assert_eq!(scale(None, &history), 5000.0);
        assert_eq!(scale(Some(8000.0), &history), 8000.0);
        assert_eq!(scale(Some(10.0), &history), 5000.0, "the view wins");
    }

    #[test]
    fn hint_and_click() {
        let h = Harness::new();
        let mut graph = create(json!({ "bandwidth": "12373196,2422210" }));
        assert!(graph.hint(&h.ctx()).is_none());
        graph.on_sample(&AUTO, &net(1.24 * MB, 86.0 * KB), &h.ctx());
        assert_eq!(
            h.hint(graph.as_ref()).as_deref(),
            Some(
                "Wi-Fi, Intel(R) Wi-Fi 6E AX211, \
                 Receive: Now 1.2 MiB/s, Full height 11.8 MiB/s, \
                 Send: Now 86.0 KiB/s, Full height 2.3 MiB/s, Click: Network Connections"
            )
        );
        assert_eq!(
            graph.accessible_value(&h.ctx()),
            "Receive 1.2 MiB/s, send 86.0 KiB/s"
        );
        assert_eq!(graph.click(&h.ctx()), ClickResult::Handled);
        assert_eq!(h.platform.log(), ["open ncpa.cpl"]);
    }

    #[test]
    fn a_connection_without_a_link_has_no_rates_in_its_hint() {
        let h = Harness::new();
        let chosen = json!({ "adapter": { "id": "ETH", "name": "Ethernet 2" } });
        let mut graph = create(chosen);
        let topic = Topic::Net(Some("ETH".into()));
        assert_eq!(graph.topics()[0].topic, topic);
        // Gone, or there but down.
        let down = NetSample {
            present: true,
            alias: "Ethernet 2".into(),
            description: "Realtek PCIe GbE Family Controller".into(),
            ..NetSample::default()
        };
        for net in [NetSample::default(), down] {
            graph.on_sample(&topic, &Sample::Net(net), &h.ctx());
            assert_eq!(
                h.hint(graph.as_ref()).as_deref(),
                Some("Ethernet 2, No link, so no traffic, Click: Network Connections")
            );
        }
        let (props, _) = resolve(SCHEMA, &Props::new(), &Props::new());
        assert_eq!(
            NetworkGraphType.summary(&props).as_deref(),
            Some("Automatic")
        );
    }

    fn connection(id: &str, alias: &str, description: &str) -> NetInterface {
        NetInterface {
            id: id.into(),
            alias: alias.into(),
            description: description.into(),
            up: true,
            rx_bytes: 0,
            tx_bytes: 0,
            link_rx: 0,
            link_tx: 0,
        }
    }

    /// A computer's connections, for the legacy adapter.
    fn connections() -> Vec<NetInterface> {
        vec![
            connection("{E1}", "Ethernet", "Realtek PCIe GbE Family Controller"),
            connection("{W1}", "Wi-Fi", "Intel(R) Wi-Fi 6E AX211"),
            connection("{V1}", "Intel(R) Wi-Fi 6E AX211", "WireGuard Tunnel"),
        ]
    }

    #[test]
    fn the_legacy_adapter_is_matched_by_description_then_name() {
        let c = connections();
        let id = |adapter| legacy_adapter(&c, adapter).map(|i| i.id.as_str());
        assert_eq!(id("realtek pcie gbe family controller "), Some("{E1}"));
        // A description wins over a connection named the same.
        assert_eq!(id("Intel(R) Wi-Fi 6E AX211"), Some("{W1}"));
        assert_eq!(id("Wi-Fi"), Some("{W1}"));
        assert_eq!(id("3Com EtherLink"), None);
    }

    #[test]
    fn imports_the_legacy_adapter_and_graph() {
        let convert = |pairs: &[(&str, &str)]| {
            let (props, _, warnings) = crate::sensors::test_support::convert_legacy(
                &NetworkGraphType,
                &FakePlatform::default().with_connections(connections()),
                "DockNetwork",
                pairs,
            );
            (Value::Object(props), warnings)
        };
        let (props, warnings) = convert(&[
            ("net-adapter", "Intel(R) Wi-Fi 6E AX211"),
            ("bandwidth", "1000000,250000"),
            ("interval", "2"),
            ("width", "102"),
            ("grid-opacity", "18"),
            ("graph-top-color", "dyn:#000000"),
            ("graph-bottom-opacity", "137"),
            ("graph-bottom-flip", "no"),
        ]);
        assert_eq!(
            props,
            json!({
                "adapter": { "id": "{W1}", "name": "Wi-Fi" },
                "bandwidth": "1000000,250000",
                "interval": 2,
                "width": 100,
                "gridOpacity": 7,
                "topColor": { "mode": "dynamic", "color": "#000000" },
                "bottomOpacity": 54,
                "flipBottom": false,
            })
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        let (props, warnings) = convert(&[("net-adapter", "")]);
        assert_eq!(props, json!({}));
        assert!(warnings.is_empty(), "{warnings:?}");
        let (props, warnings) = convert(&[("net-adapter", "3Com EtherLink")]);
        assert_eq!(props, json!({}));
        assert_eq!(
            warnings,
            [
                "DockNetwork: this computer has no network adapter “3Com EtherLink”, so \
                 Automatic is used instead."
            ]
        );
    }
}
