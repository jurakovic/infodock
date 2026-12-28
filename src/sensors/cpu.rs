//! `cpu-meter`, `cpu-graph` and `cpu-graph-dual` — the processors' load on the
//! `cpu` topic, as a meter or a graph of one or two series, with the hint all CPU sensors
//! share; a click opens Task Manager, or the app Settings ▸ Applications names instead.

use std::time::Duration;

use serde::Deserialize;

use super::common::dual_graph::{self, Series};
use super::common::graph::{self, GraphStyle, GraphText, Growth, PlotStyle};
use super::common::history::History;
use super::common::meter::Meter;
use super::format::percent;
use super::hint::{HintBlock, HintValue, app_name};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField};
use super::{
    Category, ClickResult, ColorChoice, DefaultsCtx, DrawCtx, HintContent, LayoutCtx, Props,
    Sensor, SensorCtx, SensorType, State, color, typed,
};
use crate::i18n::{t, t_args};
use crate::platform::{Canvas, Capability};
use crate::sampler::{CpuSample, Sample, Topic, TopicRequest};

/// Task Manager, opened by a click unless `apps.taskManager` names another app.
const TASK_MANAGER: &str = "taskmgr.exe";

/// The app a click on a CPU or Memory sensor opens: `apps.taskManager`, or Task Manager.
fn task_manager<'a>(cx: &'a SensorCtx) -> Option<&'a str> {
    Some(cx.settings.apps.task_manager.trim()).filter(|app| !app.is_empty())
}

/// The click of the CPU and Memory sensors.
pub(super) fn open_task_manager(cx: &SensorCtx) -> ClickResult {
    cx.platform.open(task_manager(cx).unwrap_or(TASK_MANAGER));
    ClickResult::Handled
}

/// What [`open_task_manager`] opens, by its name.
pub(super) fn task_manager_name(cx: &SensorCtx) -> String {
    task_manager(cx).map_or_else(|| t("sensor.cpu.hint.taskManager"), app_name)
}

const METER_SCHEMA: &[PropField] = &[
    PropField::new(
        "interval",
        FieldKind::Interval {
            min: 1.0,
            max: 10.0,
        },
        "sensor.field.interval",
        Lit::Int(1),
    ),
    PropField::new(
        "color",
        FieldKind::ColorMode { dynamic: true },
        "sensor.field.color",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
];

const GRAPH_SCHEMA: &[PropField] = &[
    graph::INTERVAL,
    graph::WIDTH,
    graph::BK_COLOR,
    graph::BK_OPACITY,
    graph::GRID_COLOR,
    graph::GRID_OPACITY,
    graph::GRAPH_COLOR,
    graph::GRAPH_OPACITY,
];

const DUAL_SCHEMA: &[PropField] = &[
    graph::INTERVAL,
    graph::WIDTH,
    graph::BK_COLOR,
    graph::BK_OPACITY,
    graph::GRID_COLOR,
    graph::GRID_OPACITY,
    PropField::new(
        "topSeries",
        FieldKind::CpuSeries,
        "sensor.cpuDual.field.topSeries",
        Lit::Str("core0"),
    ),
    PropField::new(
        "bottomSeries",
        FieldKind::CpuSeries,
        "sensor.cpuDual.field.bottomSeries",
        Lit::Str("core1"),
    ),
    PropField::new(
        "topColor",
        FieldKind::ColorMode { dynamic: true },
        "sensor.dual.field.topColor",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
    PropField::new(
        "topOpacity",
        FieldKind::Opacity { min: 20 },
        "sensor.dual.field.topOpacity",
        Lit::Int(86),
    ),
    PropField::new(
        "bottomColor",
        FieldKind::ColorMode { dynamic: true },
        "sensor.dual.field.bottomColor",
        Lit::ColorMode("standard", "#FFFFFF"),
    ),
    PropField::new(
        "bottomOpacity",
        FieldKind::Opacity { min: 20 },
        "sensor.dual.field.bottomOpacity",
        Lit::Int(86),
    ),
    PropField::new(
        "flipBottom",
        FieldKind::Bool,
        "sensor.dual.field.flipBottom",
        Lit::Bool(true),
    )
    .describe("sensor.dual.field.flipBottom.help"),
];

/// The CPU Meter's legacy XML keys.
const METER_LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("interval", "interval"),
    LegacyKey::new("colorize", "color"),
];

/// The CPU Graph's legacy XML keys.
const GRAPH_LEGACY_KEYS: &[LegacyKey] = graph::legacy_keys![
    LegacyKey::new("graph-color", "graphColor"),
    LegacyKey::new("graph-opacity", "graphOpacity"),
];

/// The dual CPU Graph's legacy XML keys; the series keep their defaults.
const DUAL_LEGACY_KEYS: &[LegacyKey] = graph::legacy_keys![
    LegacyKey::new("graph-top-color", "topColor"),
    LegacyKey::new("graph-top-opacity", "topOpacity"),
    LegacyKey::new("graph-bottom-color", "bottomColor"),
    LegacyKey::new("graph-bottom-opacity", "bottomOpacity"),
    LegacyKey::new("graph-bottom-flip", "flipBottom"),
];

/// A series' value in `sample`: `total`, `user`, `system` or `core<i>`; a
/// processor this computer lacks, or one that could not be read (NaN), shows the total.
fn series_value(series: &str, sample: &CpuSample) -> f32 {
    match series {
        "user" => sample.user,
        "system" => sample.kernel,
        core => core
            .strip_prefix("core")
            .and_then(|i| i.parse::<usize>().ok())
            .and_then(|i| sample.cores.get(i).copied())
            .filter(|v| v.is_finite())
            .unwrap_or(sample.total),
    }
}

/// The hint of every CPU sensor: how much of the total on the bar programs and Windows itself
/// take, and how busy the busiest processor is, since a program that keeps only one busy hardly
/// shows in the total. The two are whole percents that add up to the one the bar shows.
fn hint(sample: &CpuSample, cx: &SensorCtx) -> HintBlock {
    let whole = |value: f32| f64::from(value).round();
    let programs = whole(sample.user);
    let system = whole(sample.total) - programs;
    let block = HintBlock::new(t("sensor.cpu.hint.title"))
        .row(t("sensor.cpu.series.user"), HintValue::percent(programs))
        .row(t("sensor.cpu.series.system"), HintValue::percent(system));
    let cores = sample.cores.len();
    let busiest = sample.cores.iter().copied().fold(f32::NAN, f32::max);
    let block = if cores > 1 && busiest.is_finite() {
        let label = t_args("sensor.cpu.hint.busiest", &[("n", &cores.to_string())]);
        block.row(label, HintValue::percent(f64::from(busiest)))
    } else {
        block
    };
    block.click(cx, || task_manager_name(cx))
}

fn topics(interval: u64) -> Vec<TopicRequest> {
    vec![TopicRequest {
        topic: Topic::Cpu,
        interval: Duration::from_secs(interval.max(1)),
    }]
}

fn cpu(sample: &Sample) -> Option<&CpuSample> {
    match sample {
        Sample::Cpu(cpu) => Some(cpu),
        _ => None,
    }
}

fn shared_hint(sample: Option<&CpuSample>, cx: &SensorCtx) -> Option<HintContent> {
    Some(HintContent::Block(hint(sample?, cx)))
}

fn value(sample: Option<&CpuSample>) -> String {
    sample
        .map(|s| percent(f64::from(s.total)))
        .unwrap_or_default()
}

pub struct CpuMeterType;

impl SensorType for CpuMeterType {
    fn id(&self) -> &'static str {
        "cpu-meter"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.cpuMeter.name"
    }

    fn description(&self) -> &'static str {
        "sensor.cpuMeter.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockCPUMeter"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        METER_LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        METER_SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(CpuMeter {
            props: typed(props)?,
            sample: None,
            meter: None,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeterProps {
    interval: u64,
    color: ColorChoice,
}

struct CpuMeter {
    props: MeterProps,
    sample: Option<CpuSample>,
    meter: Option<Meter>,
}

impl Sensor for CpuMeter {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let label = t("sensor.cpu.label");
        let meter = Meter::new(
            cx.text,
            cx.theme,
            &label,
            &value(self.sample.as_ref()),
            true,
        );
        let width = meter.width();
        self.meter = Some(meter);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let Some(meter) = &self.meter else {
            return;
        };
        let fraction = self.sample.as_ref().map_or(0.0, |s| s.total / 100.0);
        let standard = cx.theme.sensor_text;
        let fill = color::resolve(&self.props.color, standard, fraction, cx.theme.status);
        meter.draw(canvas, cx, fraction, fill, None);
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        shared_hint(self.sample.as_ref(), cx)
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        open_task_manager(cx)
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        value(self.sample.as_ref())
    }

    fn topics(&self) -> Vec<TopicRequest> {
        topics(self.props.interval)
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Some(cpu) = cpu(sample) else {
            return false;
        };
        self.sample = Some(cpu.clone());
        true
    }
}

pub struct CpuGraphType;

impl SensorType for CpuGraphType {
    fn id(&self) -> &'static str {
        "cpu-graph"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.cpuGraph.name"
    }

    fn description(&self) -> &'static str {
        "sensor.cpuGraph.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockCPUGraph"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        GRAPH_LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        GRAPH_SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        let props: GraphProps = typed(props)?;
        let columns = props.style.plot_width() as usize;
        Ok(Box::new(CpuGraph {
            props,
            sample: None,
            history: History::new(columns),
            text: None,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphProps {
    interval: u64,
    #[serde(flatten)]
    style: GraphStyle,
}

struct CpuGraph {
    props: GraphProps,
    sample: Option<CpuSample>,
    history: History,
    text: Option<GraphText>,
}

impl Sensor for CpuGraph {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let label = t("sensor.cpu.label");
        let text = GraphText::new(
            cx.text,
            cx.theme,
            &label,
            &value(self.sample.as_ref()),
            &[percent(100.0)],
        );
        let width = text.sensor_width(self.props.style.plot_width());
        self.text = Some(text);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let style = &self.props.style;
        let plot = graph::plot_rect(cx, style.plot_width());
        graph::draw_backdrop(canvas, plot, style.backdrop(cx.theme));
        let columns = style.columns(cx.theme);
        graph::draw_columns(canvas, plot, &self.history, 100.0, columns, Growth::Up);
        if let Some(text) = &self.text {
            text.draw(canvas, cx);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        shared_hint(self.sample.as_ref(), cx)
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        open_task_manager(cx)
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        value(self.sample.as_ref())
    }

    fn topics(&self) -> Vec<TopicRequest> {
        topics(self.props.interval)
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Some(cpu) = cpu(sample) else {
            return false;
        };
        self.history.push(cpu.total);
        self.sample = Some(cpu.clone());
        true
    }
}

pub struct CpuDualType;

impl SensorType for CpuDualType {
    fn id(&self) -> &'static str {
        "cpu-graph-dual"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.cpuDual.name"
    }

    fn description(&self) -> &'static str {
        "sensor.cpuDual.description"
    }

    fn requires(&self) -> &'static [Capability] {
        &[Capability::PerCoreCpu]
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockCPUGraphDual"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        DUAL_LEGACY_KEYS
    }

    /// On a single processor, both halves show the one processor.
    fn picker_note(&self, ctx: &DefaultsCtx) -> Option<&'static str> {
        (ctx.platform.logical_processors() == 1).then_some("sensor.cpuDual.singleProcessor")
    }

    fn schema(&self) -> &'static [PropField] {
        DUAL_SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        let props: DualProps = typed(props)?;
        let columns = props.plot.plot_width() as usize;
        Ok(Box::new(CpuDual {
            props,
            sample: None,
            top: History::new(columns),
            bottom: History::new(columns),
            text: None,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DualProps {
    interval: u64,
    #[serde(flatten)]
    plot: PlotStyle,
    top_series: String,
    bottom_series: String,
    top_color: ColorChoice,
    top_opacity: u32,
    bottom_color: ColorChoice,
    bottom_opacity: u32,
    flip_bottom: bool,
}

struct CpuDual {
    props: DualProps,
    sample: Option<CpuSample>,
    top: History,
    bottom: History,
    text: Option<GraphText>,
}

impl Sensor for CpuDual {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let label = t("sensor.cpu.labelDual");
        let text = GraphText::new(
            cx.text,
            cx.theme,
            &label,
            &value(self.sample.as_ref()),
            &[percent(100.0)],
        );
        let width = text.sensor_width(self.props.plot.plot_width());
        self.text = Some(text);
        width
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        let p = &self.props;
        let plot = graph::plot_rect(cx, p.plot.plot_width());
        graph::draw_backdrop(canvas, plot, p.plot.backdrop(cx.theme));
        let colors = cx.theme.graph;
        let top = Series {
            history: &self.top,
            max: 100.0,
            columns: graph::columns(&p.top_color, p.top_opacity, colors.first, cx.theme),
        };
        let bottom = Series {
            history: &self.bottom,
            max: 100.0,
            columns: graph::columns(&p.bottom_color, p.bottom_opacity, colors.second, cx.theme),
        };
        dual_graph::draw(canvas, plot, &top, &bottom, p.flip_bottom);
        if let Some(text) = &self.text {
            text.draw(canvas, cx);
        }
    }

    fn hint(&self, cx: &SensorCtx) -> Option<HintContent> {
        shared_hint(self.sample.as_ref(), cx)
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        open_task_manager(cx)
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        value(self.sample.as_ref())
    }

    fn topics(&self) -> Vec<TopicRequest> {
        topics(self.props.interval)
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Some(cpu) = cpu(sample) else {
            return false;
        };
        self.top.push(series_value(&self.props.top_series, cpu));
        self.bottom
            .push(series_value(&self.props.bottom_series, cpu));
        self.sample = Some(cpu.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::model::Settings;
    use crate::look::theme::Theme;
    use crate::platform::OsAppearance;
    use crate::sensors::test_support::{Harness, created};

    fn cpu(total: f32) -> Sample {
        Sample::Cpu(CpuSample {
            total,
            user: total * 0.75,
            kernel: total * 0.25,
            cores: Vec::new(),
            logical: 8,
        })
    }

    #[test]
    fn meter_shows_the_total() {
        let h = Harness::new();
        let mut meter = created(&CpuMeterType, json!({ "interval": 2 }));
        assert_eq!(meter.topics()[0].interval, Duration::from_secs(2));
        assert!(meter.on_sample(&Topic::Cpu, &cpu(37.4), &h.ctx()));
        let (width, dump) = h.drawn(meter.as_mut());
        assert_eq!(width, 32.0);
        let lines: Vec<&str> = dump.lines().collect();
        // The bar 4..24; 37.4 % of 20 px is 7.5 px, so the fill starts at 16.5 → 17.
        assert_eq!(lines[1], "fill rect 0,17 8×7 #FFFFFF");
        assert!(lines[3].starts_with("text \"37%\""), "{dump}");
    }

    #[test]
    fn graph_plots_the_history() {
        let h = Harness::new();
        let mut graph = created(&CpuGraphType, json!({ "width": 57 }));
        for total in [100.0, 50.0] {
            graph.on_sample(&Topic::Cpu, &cpu(total), &h.ctx());
        }
        let (width, dump) = h.drawn(graph.as_mut());
        // A 55 px plot (57 rounds down), the gap, and a column for "100%".
        assert_eq!(width, 55.0 + 4.0 + 20.0);
        let lines: Vec<&str> = dump.lines().collect();
        // Transparent background and grid; the columns in the accent color, made lighter for a
        // dark bar, at 55 %.
        assert_eq!(lines[0], "fill rect 54,14 1×10 #70A9E6/55%");
        assert_eq!(lines[1], "fill rect 53,4 1×20 #70A9E6/55%");
        assert!(lines[2].starts_with("text \"CPU\""), "{dump}");
        assert!(lines[3].starts_with("text \"50%\""), "{dump}");
    }

    #[test]
    fn dynamic_graph_color_and_backdrop() {
        let h = Harness::new();
        let mut graph = created(
            &CpuGraphType,
            json!({
                "graphColor": { "mode": "dynamic", "color": "#FFFFFF" },
                "bkOpacity": 50,
                "gridOpacity": 100,
            }),
        );
        graph.on_sample(&Topic::Cpu, &cpu(100.0), &h.ctx());
        let (_, dump) = h.drawn(graph.as_mut());
        assert!(
            dump.starts_with("fill rect 0,4 50×20 #000000/50%\n"),
            "{dump}"
        );
        assert!(dump.contains("fill rect 5,4 1×20 #FFFFFF\n"), "{dump}");
        assert!(dump.contains("fill rect 49,4 1×20 #FF99A4/55%"), "{dump}");
    }

    #[test]
    fn a_light_bars_graph_has_a_white_background_under_dark_columns() {
        let mut h = Harness::new();
        let os = OsAppearance {
            dark: false,
            ..OsAppearance::default()
        };
        h.theme = Theme::resolve(&Settings::modern(), os);
        let shown = json!({ "bkOpacity": 100, "gridOpacity": 20 });
        let mut graph = created(&CpuGraphType, shown);
        graph.on_sample(&Topic::Cpu, &cpu(100.0), &h.ctx());
        let (_, dump) = h.drawn(graph.as_mut());
        assert!(dump.starts_with("fill rect 0,4 50×20 #FFFFFF\n"), "{dump}");
        assert!(dump.contains("fill rect 5,4 1×20 #1A1A1A/20%\n"), "{dump}");
        assert!(dump.contains("fill rect 49,4 1×20 #004076/55%"), "{dump}");
    }

    #[test]
    fn dual_graph_shows_two_series() {
        let h = Harness::new();
        let mut dual = created(&CpuDualType, json!({ "bottomSeries": "core7" }));
        let sample = Sample::Cpu(CpuSample {
            total: 30.0,
            cores: vec![100.0, 50.0],
            logical: 2,
            ..CpuSample::default()
        });
        dual.on_sample(&Topic::Cpu, &sample, &h.ctx());
        let (width, dump) = h.drawn(dual.as_mut());
        assert_eq!(width, 74.0);
        let lines: Vec<&str> = dump.lines().collect();
        // Halves of 9 px (4..13 and 15..24): core0 at 100 % fills the top one up from the
        // middle; core7 does not exist here, so the bottom shows the total (30 %, 2.7 px) down
        // from the middle.
        assert_eq!(lines[0], "fill rect 49,4 1×9 #70A9E6/86%");
        assert_eq!(lines[1], "fill rect 49,15 1×3 #FFFFFF/86%");
        assert!(lines[2].starts_with("text \"CPUs\""), "{dump}");
        let user = CpuSample {
            user: 7.0,
            ..CpuSample::default()
        };
        assert_eq!(series_value("user", &user), 7.0);
        let unread = CpuSample {
            total: 30.0,
            cores: vec![f32::NAN, 50.0],
            ..CpuSample::default()
        };
        assert_eq!(series_value("core0", &unread), 30.0, "could not be read");
        assert_eq!(series_value("core1", &unread), 50.0, "keeps its place");
    }

    #[test]
    fn hint_and_click() {
        let mut h = Harness::new();
        let mut meter = created(&CpuMeterType, json!({}));
        assert_eq!(h.hint(meter.as_ref()), None, "nothing read yet");
        let read = |cores: &[f32], user: f32, kernel: f32| {
            Sample::Cpu(CpuSample {
                total: user + kernel,
                user,
                kernel,
                cores: cores.to_vec(),
                ..CpuSample::default()
            })
        };
        let cores = [12.0, 83.6, f32::NAN, 40.0];
        meter.on_sample(&Topic::Cpu, &read(&cores, 25.1, 11.9), &h.ctx());
        assert_eq!(
            h.hint(meter.as_ref()).as_deref(),
            Some(
                "Processor (CPU), Programs: 25%, System: 12%, Busiest of 4: 84%, \
                 Click: Task Manager"
            )
        );
        assert_eq!(meter.click(&h.ctx()), ClickResult::Handled);
        assert_eq!(h.platform.log(), ["open taskmgr.exe"]);
        // A single processor is not the busiest of any, and none is while they cannot be read.
        // Without clicks, nothing about one.
        h.lock_clicks();
        for cores in [&[90.0][..], &[f32::NAN, f32::NAN], &[]] {
            meter.on_sample(&Topic::Cpu, &read(cores, 60.0, 30.0), &h.ctx());
            assert_eq!(
                h.hint(meter.as_ref()).as_deref(),
                Some("Processor (CPU), Programs: 60%, System: 30%")
            );
        }
    }

    /// The whole percents add up to the one on the bar, also where each rounded by itself would
    /// not.
    #[test]
    fn the_hints_parts_add_up_to_the_bars_total() {
        let mut h = Harness::new();
        h.lock_clicks();
        let mut meter = created(&CpuMeterType, json!({}));
        for (user, kernel, total, parts) in [
            (25.6, 11.8, "37%", "Programs: 26%, System: 11%"),
            (25.4, 11.4, "37%", "Programs: 25%, System: 12%"),
            (99.5, 0.5, "100%", "Programs: 100%, System: 0%"),
            (0.4, 0.4, "1%", "Programs: 0%, System: 1%"),
        ] {
            let sample = CpuSample {
                total: user + kernel,
                user,
                kernel,
                ..CpuSample::default()
            };
            meter.on_sample(&Topic::Cpu, &Sample::Cpu(sample), &h.ctx());
            assert_eq!(meter.accessible_value(&h.ctx()), total);
            let hint = h.hint(meter.as_ref()).expect("a hint");
            assert_eq!(hint, format!("Processor (CPU), {parts}"));
        }
    }

    #[test]
    fn another_task_manager_is_opened_and_named() {
        let mut h = Harness::new();
        h.settings.apps.task_manager = r"  C:\Tools\procexp64.exe ".into();
        for kind in [
            &CpuMeterType as &dyn SensorType,
            &CpuGraphType,
            &CpuDualType,
        ] {
            let mut sensor = created(kind, json!({}));
            sensor.on_sample(&Topic::Cpu, &cpu(37.0), &h.ctx());
            let text = h.hint(sensor.as_ref()).expect("a hint");
            assert!(text.ends_with(", Click: procexp64"), "{text}");
            assert_eq!(sensor.click(&h.ctx()), ClickResult::Handled);
        }
        assert_eq!(h.platform.log(), [r"open C:\Tools\procexp64.exe"; 3]);
    }
}
