//! The sensor framework. A sensor *type* is a static description: its id, category,
//! names, required capabilities and property schema; it creates *sensors*, the placed instances
//! that live on the bar thread and are re-created when their props change. Adding a sensor
//! type means adding one module (or a type to a module of its family, as `cpu.rs` and
//! `memory.rs` hold several) and listing it in `registry.rs`.
//!
//! Every [`Sensor`] method but `measure` and `draw` has a default, so simple types stay small.
//! Sensors are OS-free: they reach the OS through [`Platform`], shell icons and image files
//! through [`IconSource`], and system data through the topics they subscribe to. They act on
//! the bar through what they return, which the bar applies: [`Dirty`], [`ClickResult`], and the
//! state and props it takes from them ([`Sensor::take_state`], [`Sensor::take_props`]).

pub mod battery;
pub mod color;
pub mod common;
pub mod cpu;
pub mod date;
pub mod dates;
pub mod disk;
pub mod disk_launcher;
pub mod drop;
pub mod eject_usb;
pub mod folder_menu;
pub mod format;
pub mod hint;
pub mod image;
pub mod import;
pub mod legacy;
pub mod memory;
pub mod network;
pub mod ops;
pub mod placeholder;
pub mod popup;
pub mod power;
pub mod recycle_bin;
pub mod registry;
pub mod schema;
pub mod shortcut;
pub mod spacer;
pub mod start_menu;
pub mod text;
pub mod time;
pub mod uptime;
pub mod wifi;

use std::time::Instant;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::config::legacy::LegacyProps;
use crate::config::model::Settings;
use crate::look::theme::Theme;
use crate::platform::{
    Bitmap, Canvas, Capability, Locale, Platform, PointF, RectF, SizeF, TextEngine,
};
use crate::sampler::{ChangeSink, Sample, Topic, TopicRequest};
use schema::PropField;

/// An `i18n` message key.
pub type MsgKey = &'static str;

/// A sensor's props: as stored, only the values that differ from the defaults;
/// resolved, every schema field.
pub type Props = Map<String, Value>;

/// Runtime state kept per sensor id in the config, e.g. the uptime record.
pub type State = Map<String, Value>;

/// Whether what a sensor shows changed; the bar then re-measures and redraws it.
pub type Dirty = bool;

/// Resolved props as a type's typed props struct (`camelCase` fields, as in the schema).
pub fn typed<T: DeserializeOwned>(props: &Props) -> serde_json::Result<T> {
    serde_json::from_value(Value::Object(props.clone()))
}

/// A `colorMode` prop.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct ColorChoice {
    pub mode: ColorModeKind,
    /// `#RRGGBB`, used in custom mode.
    pub color: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorModeKind {
    /// What the theme gives the part: the sensor text color, or one of a graph's colors.
    Standard,
    Custom,
    /// The dynamic ramp's color for the value, from good to critical ([`color::ramp`]).
    Dynamic,
}

/// Groups of the sensor picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    General,
    Info,
    System,
    Network,
    Launchers,
}

impl Category {
    pub fn name(self) -> MsgKey {
        match self {
            Category::General => "sensor.category.general",
            Category::Info => "sensor.category.info",
            Category::System => "sensor.category.system",
            Category::Network => "sensor.category.network",
            Category::Launchers => "sensor.category.launchers",
        }
    }
}

/// What a sensor type may consult for its machine-derived defaults.
pub struct DefaultsCtx<'a> {
    pub platform: &'a dyn Platform,
}

/// One per sensor module; registered in `registry.rs`. Static and thread-safe.
pub trait SensorType: Send + Sync {
    /// Stable id, e.g. `cpu-graph`.
    fn id(&self) -> &'static str;
    fn category(&self) -> Category;
    /// Localized display name.
    fn name(&self) -> MsgKey;
    fn description(&self) -> MsgKey;
    /// Legacy XML type ids this type imports.
    fn legacy_types(&self) -> &'static [&'static str] {
        &[]
    }
    /// The XML keys of its legacy types and the props they set.
    fn legacy_keys(&self) -> &'static [legacy::LegacyKey] {
        &[]
    }
    /// The props of a legacy sensor of one of [`Self::legacy_types`] (`cx.legacy_type`): by
    /// default each of [`Self::legacy_keys`] read by its field's encoding, with warnings for
    /// values that cannot be read and properties it does not name.
    fn convert_legacy(&self, raw: &LegacyProps, cx: &mut legacy::LegacyCtx) -> Props {
        legacy::convert(self.schema(), self.legacy_keys(), raw, cx)
    }
    fn requires(&self) -> &'static [Capability] {
        &[]
    }
    /// Ordered fields: the Settings form, validation and static defaults.
    fn schema(&self) -> &'static [PropField] {
        &[]
    }
    /// Values for the machine-derived fields on this machine.
    fn machine_defaults(&self, _ctx: &DefaultsCtx) -> Props {
        Props::new()
    }
    /// A sensor for resolved `props` (every schema field present and valid). Fails only if the
    /// type's typed props do not match its schema, which its tests rule out.
    fn create(&self, props: &Props, state: &State) -> serde_json::Result<Box<dyn Sensor>>;
    /// What tells this instance apart in lists such as the Layout manager, e.g. a Text
    /// sensor's text; `props` are resolved. `None` when the type's name says it all.
    fn summary(&self, _props: &Props) -> Option<String> {
        None
    }
    /// A note the picker adds to the description on this machine, e.g. the CPU
    /// dual graph's on a single-processor computer.
    fn picker_note(&self, _ctx: &DefaultsCtx) -> Option<MsgKey> {
        None
    }
}

/// What measuring may use (bar thread).
pub struct LayoutCtx<'a> {
    pub theme: &'a Theme,
    pub text: &'a dyn TextEngine,
    /// Physical px per logical px, e.g. for decoding images at their drawn size.
    pub scale: f32,
    /// The locale of `settings.dateLocale`, kept by the bar.
    pub locale: &'a Locale,
    /// How that locale writes numbers.
    pub numbers: format::Numbers,
    /// Shell icons of files, folders and drives and image files.
    pub icons: &'a dyn IconSource,
}

/// A shell icon or an image file as an [`IconSource`] has it.
#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    /// Being read; the sensors measure again once it is there.
    Loading,
    /// There is none: the shell has no icon (e.g. for a path that does not exist), or the image
    /// file cannot be read (logged).
    None,
    Ready(Bitmap),
}

/// Shell icons and image files for measuring sensors (bar thread). The bar reads them on a
/// worker thread, since the shell may wait for a network server and a file may lie on a share
/// that does not answer.
pub trait IconSource {
    /// The icon of `path`, `px` physical px square.
    fn shell_icon(&self, path: &str, px: u32) -> Fetched;
    /// The image file at `path` (a sensor's `image` prop), decoded `px` physical px tall
    /// keeping its aspect ratio. By default read at once, on the calling thread.
    fn image(&self, path: &str, px: u32) -> Fetched {
        read_image(path, px).map_or(Fetched::None, Fetched::Ready)
    }
    /// Forgets the icons of `path`, so they are read again, e.g. once a missing target is back.
    fn forget(&self, path: &str);
}

/// Reads and decodes the image file at `path`, `px` physical px tall; `None` (logged) if it
/// cannot be read.
pub fn read_image(path: &str, px: u32) -> Option<Bitmap> {
    crate::platform::load_image(std::path::Path::new(path), Some(px))
        .map_err(|e| tracing::warn!("image {path:?} cannot be shown: {e}"))
        .ok()
}

/// No shell icons, image files read at once: for tests.
#[cfg(test)]
pub struct NoIcons;

#[cfg(test)]
impl IconSource for NoIcons {
    fn shell_icon(&self, _path: &str, _px: u32) -> Fetched {
        Fetched::None
    }

    fn forget(&self, _path: &str) {}
}

/// Shell icons and image files read from the platform at once, on the calling thread: for
/// screenshots.
#[cfg(test)]
pub struct DirectIcons<'a>(pub &'a dyn Platform);

#[cfg(test)]
impl IconSource for DirectIcons<'_> {
    fn shell_icon(&self, path: &str, px: u32) -> Fetched {
        use crate::platform::ShellIcon;
        match self.0.shell_icon(path, px) {
            ShellIcon::Icon(icon) => Fetched::Ready(icon),
            ShellIcon::None => Fetched::None,
            ShellIcon::Busy => Fetched::Loading,
        }
    }

    fn forget(&self, _path: &str) {}
}

/// What drawing may use (bar thread).
pub struct DrawCtx<'a> {
    pub theme: &'a Theme,
    /// The sensor's place on the bar, in logical px: its height is the bar's, less the space
    /// above and below the sensors (`Theme::sensor_top`).
    pub rect: RectF,
}

/// What a sensor may use when it handles a sample, a wake-up, a click, a menu item or a drop,
/// or is asked for its hint, menu or accessible value; built by the bar for each
/// call. It acts through the platform (opening, notifying) and [`SensorCtx::changes`]; state
/// and props to save are taken from it afterward ([`Sensor::take_state`],
/// [`Sensor::take_props`]).
pub struct SensorCtx<'a> {
    pub settings: &'a Settings,
    pub locked: bool,
    /// Alt is held.
    pub alt: bool,
    /// Transitions animate; otherwise they jump.
    pub animate: bool,
    /// The locale of `settings.dateLocale` and how it writes numbers, kept by the
    /// bar and read again when the setting or the OS regional format changes.
    pub locale: &'a Locale,
    pub numbers: format::Numbers,
    pub platform: &'a dyn Platform,
    /// Tells the sampler what a sensor's action changed, e.g. that the Recycle Bin was emptied,
    /// so its topics are read again at once; clone it for actions that finish on
    /// another thread.
    pub changes: &'a ChangeSink,
}

impl SensorCtx<'_> {
    /// Whether a click would reach the sensor now: a hint says what a click leads to only
    /// then. Hints are built without Alt held, so with Lock and *Alt only* they do not.
    pub fn clicks(&self) -> bool {
        self.settings
            .clicks_when_locked
            .allows(self.locked, self.alt)
    }

    /// `text` with the "Click to …" line `key` when a click would reach the sensor.
    pub fn with_click_line(&self, text: String, key: MsgKey) -> String {
        self.with_click(text, || crate::i18n::t(key))
    }

    /// `text` with the "Click to …" line `line` gives when a click would reach the sensor.
    pub fn with_click(&self, mut text: String, line: impl FnOnce() -> String) -> String {
        if self.clicks() {
            text.push('\n');
            text.push_str(&line());
        }
        text
    }
}

/// The content of a hover hint.
pub enum HintContent {
    /// Plain text; `\n` breaks lines, tabs align "label: value" columns.
    Text(String),
    Block(hint::HintBlock),
    /// Content that lays itself out and draws itself, e.g. Date's calendar.
    Rich(Box<dyn RichHint>),
}

impl PartialEq for HintContent {
    /// Rich content is never equal.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::Block(a), Self::Block(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Debug for HintContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(text) => f.debug_tuple("Text").field(text).finish(),
            Self::Block(block) => block.fmt(f),
            Self::Rich(_) => f.write_str("Rich(..)"),
        }
    }
}

/// A hint that lays itself out and draws itself, in the popup font and colors.
pub trait RichHint {
    /// Lays the content out; returns its size, logical px.
    fn layout(&mut self, text: &dyn TextEngine, theme: &Theme) -> SizeF;
    /// Draws it with its top-left corner at `origin`, after [`RichHint::layout`].
    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme);
}

/// A sensor's own menu item id; unique within its type.
pub type MenuId = u16;

/// One of a sensor's own items in the sensor menu, e.g. *Open in Explorer*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub id: MenuId,
    pub label: String,
    /// Grayed out unless set.
    pub enabled: bool,
}

impl MenuItem {
    pub fn new(id: MenuId, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
        }
    }

    /// The same item, grayed out unless `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// A question the bar asks in a native dialog before a sensor acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// The main text, e.g. "Shut down now?".
    pub message: String,
    /// The confirming button, e.g. "Shut down".
    pub action: String,
}

/// What a click did.
pub enum ClickResult {
    /// The sensor has no click action.
    None,
    Handled,
    /// The bar asks this first and calls [`Sensor::confirmed`] if the user agrees.
    Confirm(Question),
    /// The bar shows this popup next to the sensor.
    Popup(Box<dyn popup::Popup>),
}

impl PartialEq for ClickResult {
    /// Popups are never equal.
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::None, Self::None) | (Self::Handled, Self::Handled) => true,
            (Self::Confirm(a), Self::Confirm(b)) => a == b,
            _ => false,
        }
    }
}

impl std::fmt::Debug for ClickResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Handled => f.write_str("Handled"),
            Self::Confirm(q) => f.debug_tuple("Confirm").field(q).finish(),
            Self::Popup(p) => write!(f, "Popup({})", p.kind()),
        }
    }
}

/// A placed sensor. Lives on the bar thread; re-created when its props change.
pub trait Sensor {
    /// Width in logical px; the height is the strip the sensors draw in (`Theme::sensor_height`).
    /// Called after creation and whenever the sensor or the theme changed, so text
    /// layouts and bitmaps are built (and kept) here.
    fn measure(&mut self, cx: &LayoutCtx) -> f32;
    /// How narrow it can be drawn when the zones do not fit the bar, logical px,
    /// for sensors whose text can end in an ellipsis; `None` (the default) keeps the measured
    /// width. Asked after each [`Sensor::measure`].
    fn min_width(&self) -> Option<f32> {
        None
    }
    /// The width the bar gives it, from [`Sensor::min_width`] up to its measured width, which
    /// it has after measuring; called when the width changes. Narrower than measured, its text
    /// ends in an ellipsis and its hint shows the whole text.
    fn fit(&mut self, _width: f32, _cx: &LayoutCtx) {}
    /// Draws into `cx.rect`.
    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx);
    fn hint(&self, _cx: &SensorCtx) -> Option<HintContent> {
        None
    }
    /// The click action; called only when the Lock rules allow clicks.
    fn click(&mut self, _cx: &SensorCtx) -> ClickResult {
        ClickResult::None
    }
    /// The user agreed to the [`ClickResult::Confirm`] question of its last click; returns
    /// whether what it shows changed.
    fn confirmed(&mut self, _cx: &SensorCtx) -> Dirty {
        false
    }
    /// Its own items for the sensor menu, shown between *Remove sensor* and
    /// *Tools*; the menu is built each time it opens.
    fn menu(&self, _cx: &SensorCtx) -> Vec<MenuItem> {
        Vec::new()
    }
    /// One of its menu items was chosen; returns whether what it shows changed.
    fn on_menu(&mut self, _item: MenuId, _cx: &SensorCtx) -> Dirty {
        false
    }
    /// What dropping `items` here would do: the effect and the floating hint;
    /// `None` (the default) has the bar insert new sensors next to this one instead. Asked
    /// when the drag reaches the sensor and when its keys change.
    fn drop_action(
        &self,
        _items: &[drop::Dropped],
        _drag: drop::DragInfo,
        _cx: &SensorCtx,
    ) -> Option<drop::DropAction> {
        None
    }
    /// `items` were dropped here, as [`Sensor::drop_action`] said.
    fn drop_items(&mut self, _items: &[drop::Dropped], _drag: drop::DragInfo, _cx: &SensorCtx) {}
    /// Whether its icon or graphic is drawn inactive: the drive is absent, the
    /// target missing, …. The sensor applies the style itself when it measures and draws, with
    /// `cx.theme.inactive` (through [`color::inactive`] or `common::icon::Icon`); the bar does
    /// not ask. A sensor whose topic failed (an error sample) is dimmed as a whole by
    /// the bar instead.
    fn inactive(&self) -> bool {
        false
    }
    /// The value read by screen readers.
    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        String::new()
    }
    /// Whether the keyboard focus stops at it and screen readers list it; only
    /// the Spacer, a divider, says no.
    fn focusable(&self) -> bool {
        true
    }
    /// Whether its click opens a popup, which screen readers offer to expand.
    /// It must agree with [`Sensor::click`]: `true` exactly for sensors whose click
    /// can return [`ClickResult::Popup`].
    fn has_popup(&self) -> bool {
        false
    }
    /// Whether a click does something now, for the hand cursor. It must agree with
    /// [`Sensor::click`]: `true` exactly when that would not return [`ClickResult::None`].
    /// Asked when the pointer comes onto the sensor, not on every move.
    fn clickable(&self, _cx: &SensorCtx) -> bool {
        false
    }
    /// The pointer entered (`true`) or left the sensor, e.g. to fade something in. A sensor
    /// that animates asks for frames through [`Sensor::wake_at`].
    fn on_hover(&mut self, _hovered: bool, _now: Instant, _cx: &SensorCtx) -> Dirty {
        false
    }
    /// The system data this sensor needs; asked once per instance.
    fn topics(&self) -> Vec<TopicRequest> {
        Vec::new()
    }
    /// A new sample of one of its topics; returns whether what it shows changed.
    fn on_sample(&mut self, _topic: &Topic, _sample: &Sample, _cx: &SensorCtx) -> Dirty {
        false
    }
    /// State to store for this sensor in the config (its `state` entry), e.g. a new uptime
    /// record; the bar asks after samples and wake-ups, and each change is taken once.
    fn take_state(&mut self) -> Option<State> {
        None
    }
    /// Props it changed itself, to be saved (a click toggles what the Battery
    /// shows), as the changed keys; the bar asks after clicks, and each change is taken once.
    fn take_props(&mut self) -> Option<Props> {
        None
    }
    /// Takes changed props in place, keeping what it has gathered (e.g. the Battery's charging
    /// history), and returns `true`; with `false` (the default) the bar creates it anew.
    /// `props` are resolved.
    fn reconfigure(&mut self, _props: &Props) -> bool {
        false
    }
    /// The wall clock jumped: the time or time zone changed, or the system resumed. Clocks
    /// read the time again and move their wake-ups. A new locale is not a
    /// clock change: the bar measures every sensor again with it.
    fn on_clock_change(&mut self, _now: Instant, _cx: &SensorCtx) -> Dirty {
        false
    }
    /// When the sensor next needs [`Sensor::on_wake`], for timer-driven sensors (clock,
    /// uptime). The bar keeps one timer for the earliest wake-up of all sensors.
    fn wake_at(&self, _now: Instant) -> Option<Instant> {
        None
    }
    /// Called at or after [`Sensor::wake_at`].
    fn on_wake(&mut self, _now: Instant, _cx: &SensorCtx) -> Dirty {
        false
    }
}

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::registry::registry;
    use super::test_support::{Harness, resolved};
    use super::*;

    /// The hand cursor follows `clickable`, so it must say what a click does.
    #[test]
    fn clickable_agrees_with_click() {
        let h = Harness::new();
        let more = [
            ("shortcut", json!({ "target": "C:\\Tools\\app.exe" })),
            ("shortcut", json!({ "url": "https://example.com" })),
            ("folder-menu", json!({ "folder": "C:\\Data" })),
        ];
        let defaults = registry().types().iter().map(|ty| (ty.id(), json!({})));
        let mut clickable_types = 0;
        for (id, stored) in defaults.chain(more) {
            let ty = registry().get(id).expect("a type");
            let mut sensor = ty
                .create(&resolved(ty.schema(), stored.clone()), &State::new())
                .expect("created");
            let clickable = sensor.clickable(&h.ctx());
            let clicked = sensor.click(&h.ctx()) != ClickResult::None;
            assert_eq!(clickable, clicked, "{id} {stored}");
            clickable_types += usize::from(clickable);
        }
        assert!(clickable_types > 10, "most types are clickable");
        // Text, Image, Uptime and the Spacer do nothing on a click.
        for id in ["text", "image", "uptime", "spacer"] {
            let ty = registry().get(id).expect("a type");
            let sensor = ty
                .create(&resolved(ty.schema(), json!({})), &State::new())
                .expect("created");
            assert!(!sensor.clickable(&h.ctx()), "{id}");
        }
    }
}
