//! `folder-menu` — Folder Menu: a folder icon that opens a popup listing the
//! folder's contents (`common/folder_browser.rs`), lined up with the sensor's left edge.

use serde::Deserialize;
use serde_json::Value;

use super::common::folder_browser::{FolderBrowser, Options};
use super::common::icon::{self, BarIcon, IconSize, IconStyle, Own};
use super::common::icon_set::FOLDER;
use super::drop::{self, DragInfo, DropAction, Dropped};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField};
use super::{
    Category, ClickResult, DrawCtx, HintContent, LayoutCtx, MenuId, MenuItem, Props, Sensor,
    SensorCtx, SensorType, State, typed,
};
use crate::i18n::t;
use crate::platform::{Canvas, DropEffect, FileOp, file_name, is_root};
use crate::sampler::{FOLDER_NAME_EVERY, Sample, Topic, TopicRequest};

/// The *Open in Explorer* menu item.
const OPEN: MenuId = 0;

const SCHEMA: &[PropField] = &[
    PropField::new(
        "folder",
        FieldKind::Folder,
        "sensor.folderMenu.field.folder",
        Lit::Str(""),
    )
    .describe("sensor.folderMenu.field.folder.help")
    .required("sensor.folderMenu.field.folder.required"),
    PropField::new(
        "title",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.folderMenu.field.title",
        Lit::Str(""),
    )
    .describe("sensor.folderMenu.field.title.help"),
    icon::image("sensor.folderMenu.field.image.help"),
    icon::COLOR,
    icon::OPACITY,
    PropField::new(
        "showHidden",
        FieldKind::Bool,
        "sensor.folderMenu.field.showHidden",
        Lit::Bool(false),
    )
    .describe("sensor.folderMenu.field.showHidden.help"),
    PropField::new(
        "popupWidth",
        FieldKind::Hidden,
        "sensor.folderMenu.field.popupWidth",
        Lit::Int(240),
    ),
    PropField::new(
        "popupHeight",
        FieldKind::Hidden,
        "sensor.folderMenu.field.popupHeight",
        Lit::Int(320),
    ),
];

/// The Folder Menu's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("folder", "folder"),
    LegacyKey::new("text", "title"),
    icon::LEGACY_IMAGE,
    icon::LEGACY_COLOR,
    icon::LEGACY_OPACITY,
    LegacyKey::new("popup-width", "popupWidth"),
    LegacyKey::new("popup-height", "popupHeight"),
];

pub struct FolderMenuType;

impl SensorType for FolderMenuType {
    fn id(&self) -> &'static str {
        "folder-menu"
    }

    fn category(&self) -> Category {
        Category::Launchers
    }

    fn name(&self) -> &'static str {
        "sensor.folderMenu.name"
    }

    fn description(&self) -> &'static str {
        "sensor.folderMenu.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["TurboFolder"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(FolderMenu {
            props: typed(props)?,
            folder_name: None,
            icon: BarIcon::default(),
        }))
    }

    /// The title, or the folder's name.
    fn summary(&self, props: &Props) -> Option<String> {
        let summary = match text(props, "title") {
            "" => file_name(text(props, "folder")),
            title => title,
        };
        (!summary.is_empty()).then(|| summary.to_owned())
    }

    fn summary_folder(&self, props: &Props) -> Option<String> {
        titling_folder(text(props, "title"), text(props, "folder")).map(str::to_owned)
    }
}

/// The text of `key`.
fn text<'a>(props: &'a Props, key: &str) -> &'a str {
    props.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The folder whose name, as the shell shows it, is the sensor's title: `folder` while there is no
/// `title`, but for the root of a drive or share, which keeps the name its path gives: `C:\` for a
/// drive, `share` for `\\server\share`.
fn titling_folder<'a>(title: &str, folder: &'a str) -> Option<&'a str> {
    (title.is_empty() && !folder.is_empty() && !is_root(folder)).then_some(folder)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderProps {
    folder: String,
    /// Empty: the folder's name.
    title: String,
    /// Its image empty: the built-in folder icon.
    #[serde(flatten)]
    icon: IconStyle,
    show_hidden: bool,
    /// The popup's size, logical px.
    popup_width: Value,
    popup_height: Value,
}

struct FolderMenu {
    props: FolderProps,
    /// What the shell calls the folder, from the `folder-name/<path>` topic; `None` before its
    /// first sample.
    folder_name: Option<String>,
    icon: BarIcon,
}

/// What a drop into the folder does.
#[derive(Debug, Clone, PartialEq)]
enum DropPlan {
    /// Internet shortcuts (`.url`) to the links.
    Links,
    /// Copy, move or make shortcuts to the files and folders.
    Files(FileOp, Vec<String>),
    /// Nothing can be done: an effect the source does not allow, or a folder into itself.
    Refused,
}

impl FolderMenu {
    /// What dropping `items` would do; `None` when they are not all files and folders or all
    /// links, so the bar inserts new sensors instead.
    fn drop_plan(&self, items: &[Dropped], drag: DragInfo, cx: &SensorCtx) -> Option<DropPlan> {
        if self.unset() || items.is_empty() {
            return None;
        }
        let folder = &self.props.folder;
        if items.iter().all(|i| matches!(i, Dropped::Url { .. })) {
            let allowed = drag.allowed.link || drag.allowed.copy;
            return Some(if allowed {
                DropPlan::Links
            } else {
                DropPlan::Refused
            });
        }
        let paths: Vec<String> = items
            .iter()
            .map(|i| i.path().map(str::to_owned))
            .collect::<Option<_>>()?;
        let volume = cx.platform.volume_of(folder);
        let same_volume =
            volume.is_some() && paths.iter().all(|p| cx.platform.volume_of(p) == volume);
        let Some(op) = drop::file_op(drag.modifiers, same_volume, drag.allowed) else {
            return Some(DropPlan::Refused);
        };
        // A folder into itself, or items moved to where they are: nothing to do.
        let pointless = op != FileOp::Link
            && paths.iter().any(|p| {
                drop::is_within(folder, p)
                    || (op == FileOp::Move && drop::same_folder(drop::parent(p), folder))
            });
        Some(if pointless {
            DropPlan::Refused
        } else {
            DropPlan::Files(op, paths)
        })
    }

    /// The title, or the folder's name as the shell shows it; until that is known, and for the root
    /// of a drive or share, the one its path gives (`Downloads`, `C:\`).
    fn title(&self) -> String {
        if !self.props.title.is_empty() {
            return self.props.title.clone();
        }
        self.folder_name
            .clone()
            .unwrap_or_else(|| file_name(&self.props.folder).to_owned())
    }

    fn unset(&self) -> bool {
        self.props.folder.is_empty()
    }

    /// A stored size, or `default` if it is not a number.
    fn size(value: &Value, default: f32) -> f32 {
        value.as_f64().map_or(default, |v| v as f32)
    }
}

impl Sensor for FolderMenu {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        let look = self.props.icon.look(IconSize::Own, Own::Svg(FOLDER));
        self.icon.measure(look, cx)
    }

    fn draw(&self, canvas: &mut dyn Canvas, cx: &DrawCtx) {
        self.icon.draw(canvas, cx);
    }

    /// The title, or what to do while there is no folder (the bar shows no hints while the popup
    /// is open).
    fn hint(&self, _cx: &SensorCtx) -> Option<HintContent> {
        Some(HintContent::Text(if self.unset() {
            t("sensor.folderMenu.hint.unset")
        } else {
            self.title()
        }))
    }

    /// Opens the `folder-browser` popup.
    fn clickable(&self, _cx: &SensorCtx) -> bool {
        !self.unset()
    }

    fn click(&mut self, _cx: &SensorCtx) -> ClickResult {
        if self.unset() {
            return ClickResult::None;
        }
        ClickResult::Popup(Box::new(FolderBrowser::new(Options {
            folders: vec![self.props.folder.clone()],
            title: self.title(),
            show_hidden: self.props.show_hidden,
            width: Self::size(&self.props.popup_width, 240.0),
            height: Self::size(&self.props.popup_height, 320.0),
        })))
    }

    fn menu(&self, _cx: &SensorCtx) -> Vec<MenuItem> {
        vec![MenuItem::new(OPEN, t("sensor.folderMenu.menu.open")).enabled(!self.unset())]
    }

    fn on_menu(&mut self, item: MenuId, cx: &SensorCtx) -> bool {
        if item == OPEN && !self.unset() {
            cx.platform.open(&self.props.folder);
        }
        false
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        self.title()
    }

    /// Once its folder is chosen.
    fn has_popup(&self) -> bool {
        !self.unset()
    }

    /// The folder's name, while it is the title.
    fn topics(&self) -> Vec<TopicRequest> {
        titling_folder(&self.props.title, &self.props.folder)
            .map(|folder| TopicRequest {
                topic: Topic::FolderName(folder.to_owned()),
                interval: FOLDER_NAME_EVERY,
            })
            .into_iter()
            .collect()
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Sample::FolderName(name) = sample else {
            return false;
        };
        if self.title() == *name {
            return false;
        }
        self.folder_name = Some(name.clone());
        true
    }

    /// Files and folders are copied, moved or linked into the folder, links become Internet
    /// shortcuts.
    fn drop_action(&self, items: &[Dropped], drag: DragInfo, cx: &SensorCtx) -> Option<DropAction> {
        let title = self.title();
        Some(match self.drop_plan(items, drag, cx)? {
            DropPlan::Links => DropAction {
                effect: if drag.allowed.link {
                    DropEffect::Link
                } else {
                    DropEffect::Copy
                },
                hint: Some(drop::hint("drop.saveLink", items.len(), &title)),
            },
            DropPlan::Files(op, _) => {
                let key = match op {
                    FileOp::Copy => "drop.copy",
                    FileOp::Move => "drop.move",
                    FileOp::Link => "drop.link",
                };
                DropAction {
                    effect: op.effect(),
                    hint: Some(drop::hint(key, items.len(), &title)),
                }
            }
            DropPlan::Refused => DropAction::REFUSED,
        })
    }

    fn drop_items(&mut self, items: &[Dropped], drag: DragInfo, cx: &SensorCtx) {
        let folder = &self.props.folder;
        match self.drop_plan(items, drag, cx) {
            Some(DropPlan::Links) => {
                for item in items {
                    if let Dropped::Url { url, title } = item {
                        let stem = drop::url_file_stem(url, title.as_deref());
                        cx.platform.create_url_file(folder, &stem, url);
                    }
                }
            }
            Some(DropPlan::Files(op, paths)) => {
                cx.platform
                    .file_operation(op, paths, folder.clone(), Box::new(|| {}));
            }
            Some(DropPlan::Refused) | None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::test_support::{Harness, draw, measure, resolved};
    use crate::test_util::FakePlatform;

    fn create(stored: serde_json::Value) -> FolderMenu {
        let props = resolved(SCHEMA, stored);
        FolderMenu {
            props: typed(&props).expect("valid props"),
            folder_name: None,
            icon: BarIcon::default(),
        }
    }

    fn with_ctx<R>(f: impl FnOnce(&SensorCtx, &FakePlatform) -> R) -> R {
        let h = Harness::new();
        f(&h.ctx(), &h.platform)
    }

    #[test]
    fn a_folder_icon_that_opens_the_browser() {
        let mut menu = create(json!({ "folder": "C:\\Users\\me\\Downloads" }));
        assert_eq!(measure(&mut menu), 20.0);
        assert_eq!(
            draw(&menu, 20.0),
            "bitmap 20×20 into 12,4 20×20 opacity 1\n"
        );
        with_ctx(|cx, platform| {
            assert_eq!(menu.hint(cx), Some(HintContent::Text("Downloads".into())));
            match menu.click(cx) {
                ClickResult::Popup(popup) => assert_eq!(popup.kind(), "folder-browser"),
                other => panic!("{other:?}"),
            }
            assert_eq!(menu.menu(cx), [MenuItem::new(OPEN, "Open in Explorer")]);
            menu.on_menu(OPEN, cx);
            assert_eq!(platform.log(), ["open C:\\Users\\me\\Downloads"]);
        });
        assert_eq!(
            create(json!({ "folder": "D:\\", "title": "Data" })).title(),
            "Data"
        );
        assert_eq!(create(json!({ "folder": "D:\\" })).title(), "D:\\");
    }

    #[test]
    fn without_a_title_it_has_the_name_the_shell_shows() {
        use crate::platform::{DropEffects, Modifiers};
        let folder = "C:\\Users\\me\\Downloads";
        let mut menu = create(json!({ "folder": folder }));
        let topic = Topic::FolderName(folder.into());
        assert_eq!(
            menu.topics(),
            [TopicRequest {
                topic: topic.clone(),
                interval: FOLDER_NAME_EVERY
            }]
        );
        with_ctx(|cx, _| {
            let named = |name: &str| Sample::FolderName(name.into());
            assert!(!menu.on_sample(&topic, &named("Downloads"), cx), "as shown");
            assert!(menu.on_sample(&topic, &named("Preuzimanja"), cx));
            assert!(!menu.on_sample(&topic, &named("Preuzimanja"), cx));
            assert_eq!(menu.hint(cx), Some(HintContent::Text("Preuzimanja".into())));
            assert_eq!(menu.accessible_value(cx), "Preuzimanja");
            match menu.click(cx) {
                ClickResult::Popup(popup) => assert_eq!(popup.name(), "Preuzimanja"),
                other => panic!("{other:?}"),
            }
            let drag = DragInfo {
                modifiers: Modifiers::default(),
                allowed: DropEffects::ALL,
            };
            let file = [Dropped::Path("E:\\a.txt".into())];
            assert_eq!(
                menu.drop_action(&file, drag, cx).and_then(|a| a.hint),
                Some("Drop to copy into “Preuzimanja”".into())
            );
        });
        // Nothing to ask for: a title of its own, the root of a drive or share, no folder.
        for (props, title) in [
            (json!({ "folder": folder, "title": "Kit" }), "Kit"),
            (json!({ "folder": "D:\\" }), "D:\\"),
            (json!({ "folder": "\\\\server\\share" }), "share"),
            (json!({}), ""),
        ] {
            let menu = create(props);
            assert_eq!(menu.topics(), []);
            assert_eq!(menu.title(), title);
        }
    }

    #[test]
    fn without_a_folder_nothing_opens() {
        let mut menu = create(json!({}));
        with_ctx(|cx, _| {
            assert_eq!(menu.click(cx), ClickResult::None);
            assert_eq!(
                menu.hint(cx),
                Some(HintContent::Text("Choose a folder in Properties".into()))
            );
            assert!(!menu.menu(cx)[0].enabled);
        });
        assert_eq!(FolderMenuType.summary(&Props::new()), None);
    }

    #[test]
    fn drops_copy_move_link_or_make_url_files() {
        use crate::platform::{DropEffects, Modifiers};
        let mut menu = create(json!({ "folder": "C:\\Users\\me\\Downloads" }));
        let all = DragInfo {
            modifiers: Modifiers::default(),
            allowed: DropEffects::ALL,
        };
        let file = |p: &str| Dropped::Path(p.into());
        with_ctx(|cx, platform| {
            // Same volume: moved.
            let local = [file("C:\\Data\\report.pdf")];
            assert_eq!(
                menu.drop_action(&local, all, cx),
                Some(DropAction {
                    effect: DropEffect::Move,
                    hint: Some("Drop to move into “Downloads”".into())
                })
            );
            // Another volume: copied; with Alt: shortcuts.
            let usb = [file("E:\\a.txt"), Dropped::Path("E:\\Photos".into())];
            assert_eq!(
                menu.drop_action(&usb, all, cx).and_then(|a| a.hint),
                Some("Drop to copy into “Downloads”".into())
            );
            let alt = DragInfo {
                modifiers: Modifiers {
                    alt: true,
                    ..Modifiers::default()
                },
                ..all
            };
            assert_eq!(
                menu.drop_action(&usb, alt, cx),
                Some(DropAction {
                    effect: DropEffect::Link,
                    hint: Some("Drop to put shortcuts in “Downloads”".into())
                })
            );
            // Already there, or the folder itself: refused.
            let here = [file("C:\\Users\\me\\Downloads\\x.zip")];
            assert_eq!(menu.drop_action(&here, all, cx), Some(DropAction::REFUSED));
            let parent = [Dropped::Path("C:\\Users\\me".into())];
            assert_eq!(
                menu.drop_action(&parent, all, cx),
                Some(DropAction::REFUSED)
            );
            // A drive among them: the bar inserts sensors instead.
            let drive = [file("C:\\a"), Dropped::Drive("E:\\".into())];
            assert_eq!(menu.drop_action(&drive, all, cx), None);
            let link = [Dropped::Url {
                url: "https://example.com/".into(),
                title: Some("Example Domain".into()),
            }];
            assert_eq!(
                menu.drop_action(&link, all, cx).and_then(|a| a.hint),
                Some("Drop to save the link in “Downloads”".into())
            );
            menu.drop_items(&local, all, cx);
            menu.drop_items(&usb, alt, cx);
            menu.drop_items(&link, all, cx);
            menu.drop_items(&here, all, cx);
            assert_eq!(
                platform.log(),
                [
                    "Move C:\\Data\\report.pdf into C:\\Users\\me\\Downloads",
                    "Link E:\\a.txt, E:\\Photos into C:\\Users\\me\\Downloads",
                    "url file C:\\Users\\me\\Downloads\\Example Domain.url https://example.com/",
                ]
            );
        });
    }

    #[test]
    fn summary_is_the_title_or_the_folder() {
        let props = |v: serde_json::Value| v.as_object().cloned().unwrap_or_default();
        assert_eq!(
            FolderMenuType.summary(&props(json!({ "folder": "C:\\Tools", "title": "" }))),
            Some("Tools".into())
        );
        assert_eq!(
            FolderMenuType.summary(&props(json!({ "folder": "C:\\Tools", "title": "Kit" }))),
            Some("Kit".into())
        );
    }
}
