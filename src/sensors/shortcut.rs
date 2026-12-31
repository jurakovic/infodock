//! `shortcut` — opens a program, document, folder or web address. The bar shows
//! its icon: a custom image, the target's shell icon, or the built-in globe for web addresses.
//! The target is checked on the `path/<path>` topic, and the sensor is inactive while it is
//! missing.

use std::time::Duration;

use serde::Deserialize;

use super::common::icon::{self, BarIcon, IconSize, IconStyle, Own};
use super::common::icon_set::{APP, GLOBE};
use super::hint::{from_host, without_login};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField, SelectOption};
use super::{
    Category, ClickResult, DrawCtx, HintContent, LayoutCtx, Props, Sensor, SensorCtx, SensorType,
    State, typed,
};
use crate::i18n::t;
use crate::platform::{Canvas, Launch, PathKind, file_name, without_extension};
use crate::sampler::{Sample, Topic, TopicRequest};

/// How often the target is checked.
const CHECK_EVERY: Duration = Duration::from_secs(60);
/// The most characters of an address in an automatic title: about a line of text as print sets
/// it (45 to 75 characters), which the eye takes in at once.
const ADDRESS_MAX: usize = 60;

const SCHEMA: &[PropField] = &[
    PropField::new(
        "target",
        FieldKind::File {
            extensions: &["exe", "cmd", "bat", "lnk", "url", "ps1"],
        },
        "sensor.shortcut.field.target",
        Lit::Str(""),
    )
    .describe("sensor.shortcut.field.target.help")
    .required_unless("url", "sensor.shortcut.field.target.required"),
    PropField::new(
        "args",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.shortcut.field.args",
        Lit::Str(""),
    )
    .describe("sensor.shortcut.field.args.help"),
    PropField::new(
        "url",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.shortcut.field.url",
        Lit::Str(""),
    )
    .describe("sensor.shortcut.field.url.help"),
    PropField::new(
        "workDir",
        FieldKind::Folder,
        "sensor.shortcut.field.workDir",
        Lit::Str(""),
    )
    .describe("sensor.shortcut.field.workDir.help"),
    PropField::new(
        "runAs",
        FieldKind::Select {
            options: &[
                SelectOption {
                    value: Lit::Str("normal"),
                    label: "sensor.shortcut.runAs.normal",
                },
                SelectOption {
                    value: Lit::Str("administrator"),
                    label: "sensor.shortcut.runAs.administrator",
                },
            ],
        },
        "sensor.shortcut.field.runAs",
        Lit::Str("normal"),
    ),
    PropField::new(
        "title",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.shortcut.field.title",
        Lit::Str(""),
    )
    .describe("sensor.shortcut.field.title.help"),
    icon::image("sensor.shortcut.field.image.help"),
    icon::COLOR,
    icon::OPACITY,
];

/// The Shortcut's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("link", "target"),
    LegacyKey::new("param", "args"),
    LegacyKey::new("url", "url"),
    LegacyKey::new("title", "title"),
    icon::LEGACY_IMAGE,
    icon::LEGACY_COLOR,
    icon::LEGACY_OPACITY,
];

pub struct ShortcutType;

impl SensorType for ShortcutType {
    fn id(&self) -> &'static str {
        "shortcut"
    }

    fn category(&self) -> Category {
        Category::Launchers
    }

    fn name(&self) -> &'static str {
        "sensor.shortcut.name"
    }

    fn description(&self) -> &'static str {
        "sensor.shortcut.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockShortcut"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(Shortcut {
            props: typed(props)?,
            kind: None,
            refresh_icon: false,
            icon: BarIcon::default(),
        }))
    }

    /// The title, or what it is made of: the address or the target's file name.
    fn summary(&self, props: &Props) -> Option<String> {
        let text = |key: &str| props.get(key).and_then(|v| v.as_str()).unwrap_or_default();
        let summary = match (text("title"), text("url")) {
            ("", "") => file_name(text("target")).to_owned(),
            ("", url) => address_title(url),
            (title, _) => title.to_owned(),
        };
        (!summary.is_empty()).then_some(summary)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
enum RunAs {
    Normal,
    Administrator,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShortcutProps {
    target: String,
    args: String,
    /// Takes precedence over the target.
    url: String,
    /// Empty: the target's folder.
    work_dir: String,
    run_as: RunAs,
    /// Empty: automatic.
    title: String,
    /// Its image empty: the target's icon.
    #[serde(flatten)]
    icon: IconStyle,
}

/// What an address is called: a web address by where it leads, its host and what follows, any
/// other (`ms-settings:display`) whole, both without a user name and password. An address goes
/// from the site to the page to its details, so a long one ends in `…`.
fn address_title(address: &str) -> String {
    let name = from_host(address).map_or_else(
        || without_login(address),
        |rest| rest.strip_suffix('/').unwrap_or(rest).to_owned(),
    );
    if name.chars().count() <= ADDRESS_MAX {
        return name;
    }
    let start: String = name.chars().take(ADDRESS_MAX - 1).collect();
    format!("{start}…")
}

/// The automatic title: what an address is called, a folder's name, or a file's name without
/// its extension.
fn auto_title(url: &str, target: &str, kind: Option<PathKind>) -> String {
    if !url.is_empty() {
        return address_title(url);
    }
    let name = file_name(target);
    match kind {
        Some(PathKind::Folder) => name.to_owned(),
        _ => without_extension(name).to_owned(),
    }
}

/// Whether `target` is a bare program name such as `notepad.exe`, which the shell finds on its
/// own (App Paths, `PATH`); such a target is not checked.
fn is_bare_name(target: &str) -> bool {
    !target.contains(['\\', '/', ':'])
}

/// The working folder for starting `target`: `work_dir`, or else the target's folder;
/// `None` for a bare program name.
fn work_dir(target: &str, work_dir: &str) -> Option<String> {
    if !work_dir.is_empty() {
        return Some(work_dir.to_owned());
    }
    let trimmed = target.trim_end_matches(['\\', '/']);
    let cut = trimmed.rfind(['\\', '/'])?;
    let parent = &trimmed[..cut];
    // `C:\app.exe` starts in `C:\`, not `C:`.
    Some(if parent.ends_with(':') || parent.is_empty() {
        trimmed[..=cut].to_owned()
    } else {
        parent.to_owned()
    })
}

struct Shortcut {
    props: ShortcutProps,
    /// What the target is, from the `path/<path>` topic; `None` before its first sample.
    kind: Option<PathKind>,
    /// The target changed what it is: its shell icon is read again at the next measure.
    refresh_icon: bool,
    icon: BarIcon,
}

impl Shortcut {
    fn has_url(&self) -> bool {
        !self.props.url.is_empty()
    }

    /// Nothing to open.
    fn unset(&self) -> bool {
        !self.has_url() && self.props.target.is_empty()
    }

    /// The target is checked: a path, not a web address or a bare program name.
    fn checks_target(&self) -> bool {
        !self.has_url() && !self.props.target.is_empty() && !is_bare_name(&self.props.target)
    }

    fn title(&self) -> String {
        if self.props.title.is_empty() {
            auto_title(&self.props.url, &self.props.target, self.kind)
        } else {
            self.props.title.clone()
        }
    }
}

impl Sensor for Shortcut {
    /// The custom image, the globe for a web address, or the target's shell icon (the generic
    /// app icon when it has none).
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let inactive = self.inactive();
        let own = if self.has_url() {
            Own::Svg(GLOBE)
        } else if self.props.target.is_empty() {
            Own::Svg(APP)
        } else {
            Own::Shell {
                path: &self.props.target,
                refresh: &mut self.refresh_icon,
                svg: APP,
            }
        };
        let look = self.props.icon.look(IconSize::Launcher, own);
        self.icon.measure(look.inactive(inactive), cx)
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        self.icon.draw(canvas, cx);
    }

    /// The title alone, which tells one icon from another, or what to do while there is none.
    fn hint(&self, _cx: &SensorCtx) -> Option<HintContent> {
        let text = if self.props.title.is_empty() && self.unset() {
            t("sensor.shortcut.hint.unset")
        } else {
            self.title()
        };
        Some(HintContent::Text(text))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        self.has_url() || !self.props.target.is_empty()
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        let props = &self.props;
        if self.has_url() {
            cx.platform.open(&props.url);
        } else if props.target.is_empty() {
            return ClickResult::None;
        } else if self.kind == Some(PathKind::Folder) {
            cx.platform.open(&props.target);
        } else {
            let dir = work_dir(&props.target, &props.work_dir);
            cx.platform.launch(&Launch {
                target: &props.target,
                args: &props.args,
                dir: dir.as_deref(),
                admin: props.run_as == RunAs::Administrator,
            });
        }
        ClickResult::Handled
    }

    /// While the target is missing; web addresses and bare program names are never checked.
    fn inactive(&self) -> bool {
        self.checks_target() && self.kind == Some(PathKind::Missing)
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        self.title()
    }

    fn topics(&self) -> Vec<TopicRequest> {
        if !self.checks_target() {
            return Vec::new();
        }
        vec![TopicRequest {
            topic: Topic::Path(self.props.target.clone()),
            interval: CHECK_EVERY,
        }]
    }

    fn on_sample(&mut self, topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let (Topic::Path(path), Sample::Path(sample)) = (topic, sample) else {
            return false;
        };
        if *path != self.props.target || self.kind == Some(sample.kind) {
            return false;
        }
        // A target that appeared, went or changed has another icon; the first sample only
        // says what the icon already shows.
        self.refresh_icon |= self.kind.is_some();
        self.kind = Some(sample.kind);
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::platform::Bitmap;
    use crate::platform::recording::RecordingCanvas;
    use crate::sampler::PathSample;
    use crate::sensors::schema::resolve;
    use crate::sensors::test_support::{Harness, first, resolved, theme};
    use crate::sensors::{Fetched, IconSource};

    fn create(stored: serde_json::Value) -> Shortcut {
        let props = resolved(SCHEMA, stored);
        Shortcut {
            props: typed(&props).expect("valid props"),
            kind: None,
            refresh_icon: false,
            icon: BarIcon::default(),
        }
    }

    /// Hands out a 24 px icon for `C:\Tools\app.exe` and nothing else; records what it is
    /// asked.
    #[derive(Default)]
    struct Icons {
        loading: bool,
        log: std::cell::RefCell<Vec<String>>,
    }

    impl IconSource for Icons {
        fn shell_icon(&self, path: &str, px: u32) -> Fetched {
            self.log.borrow_mut().push(format!("icon {path} {px}"));
            if self.loading {
                Fetched::Loading
            } else if path == "C:\\Tools\\app.exe" {
                let pixels = vec![255; (px * px * 4) as usize];
                Fetched::Ready(Bitmap::from_rgba(px, px, pixels).expect("a bitmap"))
            } else {
                Fetched::None
            }
        }

        fn forget(&self, path: &str) {
            self.log.borrow_mut().push(format!("forget {path}"));
        }
    }

    fn measure_with(sensor: &mut Shortcut, icons: &Icons, scale: f32) -> f32 {
        let h = Harness::new();
        sensor.measure(&LayoutCtx {
            scale,
            icons,
            ..h.layout()
        })
    }

    fn drawn(sensor: &Shortcut) -> String {
        let mut canvas = RecordingCanvas::new(1.0);
        sensor.draw(
            &mut canvas,
            &DrawCtx {
                theme: &theme(),
                rect: first(24.0),
            },
        );
        canvas.dump()
    }

    fn path(kind: PathKind) -> Sample {
        Sample::Path(PathSample { kind })
    }

    fn hint(h: &Harness, sensor: &Shortcut) -> String {
        match sensor.hint(&h.ctx()) {
            Some(HintContent::Text(text)) => text,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn titles_and_names() {
        assert_eq!(auto_title("", "C:\\Tools\\app.exe", None), "app");
        assert_eq!(auto_title("", "C:\\Tools\\.config", None), ".config");
        assert_eq!(
            auto_title("", "D:\\Photos\\2026.10", Some(PathKind::Folder)),
            "2026.10"
        );
        assert_eq!(
            auto_title("https://example.com/", "C:\\x.exe", None),
            "example.com",
            "the address before the target"
        );
    }

    #[test]
    fn an_address_is_called_by_where_it_leads() {
        for (address, title) in [
            ("https://example.com", "example.com"),
            ("HTTP://www.example.com/docs/", "www.example.com/docs"),
            (
                "https://me:secret@example.com/list?page=2#end",
                "example.com/list?page=2#end",
            ),
            ("https://example.com/@me", "example.com/@me"),
            ("https:///", "https:///"),
            ("https://me:secret@/", "https:///"),
            ("ftp://example.com/pub/", "ftp://example.com/pub/"),
            ("ftp://me:secret@example.com", "ftp://example.com"),
            (
                "sftp://me:p@ss@example.com:22/~me/a@b",
                "sftp://example.com:22/~me/a@b",
            ),
            ("ssh://me@example.com", "ssh://example.com"),
            (
                "microsoft-edge:https://me:secret@example.com/",
                "microsoft-edge:https://example.com/",
            ),
            ("mailto:me@example.com", "mailto:me@example.com"),
            ("ms-settings:display", "ms-settings:display"),
            ("obsidian://open?vault=x", "obsidian://open?vault=x"),
        ] {
            assert_eq!(address_title(address), title);
        }
        // Up to 60 characters stay; a longer one shows its start.
        let path = "č".repeat(48);
        let fits = format!("example.com/{path}");
        assert_eq!(address_title(&format!("https://{fits}")), fits);
        let long = address_title(&format!("https://{fits}c"));
        assert_eq!(long, format!("example.com/{}…", "č".repeat(47)));
        assert_eq!(address_title(&"m".repeat(61)), "m".repeat(59) + "…");
        // A user name and password take none of the room.
        let path = "p".repeat(42);
        assert_eq!(
            address_title(&format!("ftp://me:secret@example.com/{path}")),
            format!("ftp://example.com/{path}")
        );
    }

    #[test]
    fn working_folder() {
        assert_eq!(work_dir("C:\\Tools\\app.exe", ""), Some("C:\\Tools".into()));
        assert_eq!(work_dir("C:\\app.exe", ""), Some("C:\\".into()));
        assert_eq!(work_dir("C:\\app.exe", "D:\\Work"), Some("D:\\Work".into()));
        assert_eq!(work_dir("notepad.exe", ""), None);
        assert!(is_bare_name("notepad.exe"));
        assert!(!is_bare_name("C:\\Windows\\notepad.exe"));
    }

    #[test]
    fn shell_icon_at_bar_height_less_four() {
        let icons = Icons::default();
        let mut sensor = create(json!({ "target": "C:\\Tools\\app.exe" }));
        assert_eq!(measure_with(&mut sensor, &icons, 1.0), 24.0);
        assert_eq!(drawn(&sensor), "bitmap 24×24 into 12,2 24×24 opacity 1\n");
        // At 150 % the shell is asked for 36 physical px.
        assert_eq!(measure_with(&mut sensor, &icons, 1.5), 24.0);
        assert_eq!(
            *icons.log.borrow(),
            ["icon C:\\Tools\\app.exe 24", "icon C:\\Tools\\app.exe 36"]
        );
    }

    #[test]
    fn loading_keeps_the_place_free() {
        let icons = Icons {
            loading: true,
            ..Icons::default()
        };
        let mut sensor = create(json!({ "target": "C:\\Tools\\app.exe" }));
        assert_eq!(measure_with(&mut sensor, &icons, 1.0), 24.0);
        assert_eq!(drawn(&sensor), "");
    }

    #[test]
    fn web_addresses_show_the_globe_and_custom_colors_tint() {
        let icons = Icons::default();
        let mut sensor = create(json!({
            "url": "https://example.com/",
            "color": { "mode": "custom", "color": "#FF0000" },
            "opacity": 50,
        }));
        assert_eq!(measure_with(&mut sensor, &icons, 1.0), 24.0);
        assert!(icons.log.borrow().is_empty(), "no shell icon for a URL");
        assert!(drawn(&sensor).ends_with("opacity 0.5\n"));
        let bitmap = sensor.icon.icon().expect("an icon").bitmap();
        assert!(
            bitmap
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|px| px[1] == 0 && px[2] == 0)
        );
        assert!(!sensor.inactive());
        assert!(sensor.topics().is_empty());
    }

    #[test]
    fn missing_target_is_inactive_with_the_generic_icon() {
        let h = Harness::new();
        let icons = Icons::default();
        let mut sensor = create(json!({ "target": "Q:\\Gone\\tool.exe" }));
        assert_eq!(
            sensor.topics(),
            [TopicRequest {
                topic: Topic::Path("Q:\\Gone\\tool.exe".into()),
                interval: CHECK_EVERY,
            }]
        );
        assert!(!sensor.inactive(), "not known yet");
        let topic = Topic::Path("Q:\\Gone\\tool.exe".into());
        assert!(sensor.on_sample(&topic, &path(PathKind::Missing), &h.ctx()));
        assert!(!sensor.on_sample(&topic, &path(PathKind::Missing), &h.ctx()));
        assert!(sensor.inactive());
        measure_with(&mut sensor, &icons, 1.0);
        // The generic icon, faded to the inactive opacity (78 %).
        assert_eq!(
            drawn(&sensor),
            "bitmap 24×24 into 12,2 24×24 opacity 0.78\n"
        );
        // It comes back: its icon is read again, and it is active.
        assert!(sensor.on_sample(&topic, &path(PathKind::File), &h.ctx()));
        measure_with(&mut sensor, &icons, 1.0);
        assert_eq!(
            icons.log.borrow().last().map(String::as_str),
            Some("icon Q:\\Gone\\tool.exe 24")
        );
        assert!(
            icons
                .log
                .borrow()
                .contains(&"forget Q:\\Gone\\tool.exe".into())
        );
        assert!(!sensor.inactive());
        // A sample of another path is not for it.
        assert!(!sensor.on_sample(
            &Topic::Path("C:\\".into()),
            &path(PathKind::Missing),
            &h.ctx()
        ));
    }

    #[test]
    fn bare_program_names_are_not_checked() {
        let sensor = create(json!({ "target": "notepad.exe" }));
        assert!(sensor.topics().is_empty());
        assert!(!sensor.inactive());
        assert!(
            !create(json!({})).inactive(),
            "nothing set, nothing missing"
        );
    }

    #[test]
    fn hints() {
        let h = Harness::new();
        let mut sensor = create(json!({ "target": "C:\\Tools\\app.exe" }));
        assert_eq!(hint(&h, &sensor), "app");
        let topic = Topic::Path("C:\\Tools\\app.exe".into());
        sensor.on_sample(&topic, &path(PathKind::File), &h.ctx());
        assert_eq!(sensor.accessible_value(&h.ctx()), "app");
        assert_eq!(hint(&h, &create(json!({ "title": "My tool" }))), "My tool");
        let ftp = create(json!({ "url": "ftp://me:secret@example.com/pub" }));
        assert_eq!(hint(&h, &ftp), "ftp://example.com/pub");
        assert_eq!(ftp.accessible_value(&h.ctx()), "ftp://example.com/pub");
        assert_eq!(
            hint(&h, &create(json!({}))),
            "Choose a target in Properties"
        );
    }

    #[test]
    fn clicks_start_the_target_with_its_parameters() {
        let h = Harness::new();
        let mut file = create(json!({
            "target": "C:\\Tools\\app.exe", "args": "--fast \"a b\"", "runAs": "administrator"
        }));
        assert_eq!(file.click(&h.ctx()), ClickResult::Handled);
        let mut folder = create(json!({ "target": "D:\\Photos", "args": "ignored" }));
        let topic = Topic::Path("D:\\Photos".into());
        folder.on_sample(&topic, &path(PathKind::Folder), &h.ctx());
        assert_eq!(folder.click(&h.ctx()), ClickResult::Handled);
        let mut url = create(json!({ "url": "ms-settings:display", "target": "C:\\x.exe" }));
        assert_eq!(url.click(&h.ctx()), ClickResult::Handled);
        let mut dir = create(json!({ "target": "C:\\Tools\\app.exe", "workDir": "E:\\Work" }));
        dir.click(&h.ctx());
        assert_eq!(create(json!({})).click(&h.ctx()), ClickResult::None);
        assert_eq!(
            h.platform.log(),
            [
                "launch C:\\Tools\\app.exe args=--fast \"a b\" dir=C:\\Tools admin=true",
                "open D:\\Photos",
                "open ms-settings:display",
                "launch C:\\Tools\\app.exe args= dir=E:\\Work admin=false",
            ]
        );
    }

    #[test]
    fn summary() {
        let summary = |stored: serde_json::Value| {
            let stored = stored.as_object().cloned().unwrap_or_default();
            ShortcutType.summary(&resolve(SCHEMA, &stored, &Props::new()).0)
        };
        assert_eq!(summary(json!({})), None);
        assert_eq!(
            summary(json!({ "target": "C:\\Tools\\app.exe" })),
            Some("app.exe".into())
        );
        assert_eq!(
            summary(json!({ "target": "C:\\x.exe", "url": "https://example.com/" })),
            Some("example.com".into())
        );
        assert_eq!(
            summary(json!({ "url": "ftp://me:secret@example.com/pub" })),
            Some("ftp://example.com/pub".into())
        );
        assert_eq!(
            summary(json!({ "url": "https://example.com/", "title": "X" })),
            Some("X".into())
        );
    }
}
