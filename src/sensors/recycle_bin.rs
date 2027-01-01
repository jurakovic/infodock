//! `recycle-bin` — what the Recycle Bin holds: an empty or full icon with the
//! title above the item count. A click opens the Recycle Bin; the menu opens or empties it, and
//! emptying makes the sampler read the `recycle-bin` topic again at once.

use std::time::Duration;

use serde::Deserialize;

use super::common::icon::{self, BarIcon, IconSize, Look, Own};
use super::common::icon_label::IconLabel;
use super::common::icon_set::{RECYCLE_EMPTY, RECYCLE_FULL};
use super::common::two_line::TwoLine;
use super::drop::{DragInfo, DropAction, Dropped};
use super::hint::{HintBlock, HintValue};
use super::legacy::LegacyKey;
use super::schema::{FieldKind, Lit, PropField};
use super::{
    Capability, Category, ClickResult, ColorChoice, DrawCtx, HintContent, LayoutCtx, MenuId,
    MenuItem, Props, Sensor, SensorCtx, SensorType, State, typed,
};
use crate::i18n::{t, t_count};
use crate::platform::{Canvas, DropEffect, RecycleBin};
use crate::sampler::{Change, Sample, Topic, TopicRequest};

/// What a click and *Show deleted items* open.
const FOLDER: &str = "shell:RecycleBinFolder";
/// The highest number of items the sensor has room for: about as wide as its own title. A higher
/// one can widen it.
const MOST_ITEMS: u64 = 9999;
/// The menu items.
const OPEN: MenuId = 0;
const EMPTY_BIN: MenuId = 1;

const SCHEMA: &[PropField] = &[
    PropField::new(
        "title",
        FieldKind::Text {
            empty_is_default: false,
        },
        "sensor.recycleBin.field.title",
        Lit::Str(""),
    )
    .describe("sensor.recycleBin.field.title.help"),
    PropField::new(
        "imageEmpty",
        FieldKind::File {
            extensions: icon::IMAGES,
        },
        "sensor.recycleBin.field.imageEmpty",
        Lit::Str(""),
    )
    .describe("sensor.recycleBin.field.image.help"),
    PropField::new(
        "imageFull",
        FieldKind::File {
            extensions: icon::IMAGES,
        },
        "sensor.recycleBin.field.imageFull",
        Lit::Str(""),
    )
    .describe("sensor.recycleBin.field.image.help"),
    icon::COLOR,
    icon::OPACITY,
    PropField::new(
        "interval",
        FieldKind::Interval {
            min: 5.0,
            max: 120.0,
        },
        "sensor.field.interval",
        Lit::Int(10),
    ),
];

/// The Recycle Bin's legacy XML keys.
const LEGACY_KEYS: &[LegacyKey] = &[
    LegacyKey::new("title", "title"),
    LegacyKey::new("image-empty", "imageEmpty"),
    LegacyKey::new("image-full", "imageFull"),
    icon::LEGACY_COLOR,
    icon::LEGACY_OPACITY,
];

pub struct RecycleBinType;

impl SensorType for RecycleBinType {
    fn id(&self) -> &'static str {
        "recycle-bin"
    }

    fn category(&self) -> Category {
        Category::System
    }

    fn name(&self) -> &'static str {
        "sensor.recycleBin.name"
    }

    fn description(&self) -> &'static str {
        "sensor.recycleBin.description"
    }

    fn legacy_types(&self) -> &'static [&'static str] {
        &["DockTrashMeter"]
    }

    fn legacy_keys(&self) -> &'static [LegacyKey] {
        LEGACY_KEYS
    }

    fn requires(&self) -> &'static [Capability] {
        &[Capability::RecycleBin]
    }

    fn schema(&self) -> &'static [PropField] {
        SCHEMA
    }

    fn create(&self, props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
        Ok(Box::new(Bin {
            props: typed(props)?,
            bin: None,
            view: None,
        }))
    }

    fn summary(&self, props: &Props) -> Option<String> {
        let title = props.get("title").and_then(|v| v.as_str())?;
        (!title.is_empty()).then(|| title.to_owned())
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BinProps {
    /// Empty: *Recycle Bin*.
    title: String,
    /// Empty: the built-in icons.
    image_empty: String,
    image_full: String,
    /// Custom tints the icon.
    color: ColorChoice,
    /// The icon's, percent.
    opacity: u32,
    /// Seconds.
    interval: u64,
}

/// `empty`, `1 item`, `12 items`.
fn count(items: u64) -> String {
    match items {
        0 => t("sensor.recycleBin.empty"),
        _ => t_count("common.items", items, &[]),
    }
}

struct Bin {
    props: BinProps,
    /// From the `recycle-bin` topic; `None` before its first sample.
    bin: Option<RecycleBin>,
    view: Option<IconLabel>,
}

impl Bin {
    fn title(&self) -> String {
        if self.props.title.is_empty() {
            t("sensor.recycleBin.title")
        } else {
            self.props.title.clone()
        }
    }

    /// How many items there are; nothing before the first sample.
    fn value(&self) -> String {
        self.bin.map_or_else(String::new, |bin| count(bin.items))
    }

    fn full(&self) -> bool {
        self.bin.is_some_and(|b| b.items > 0)
    }
}

impl Sensor for Bin {
    fn measure(&mut self, cx: &LayoutCtx) -> f32 {
        // As the launchers' icons.
        let (image, svg) = if self.full() {
            (&self.props.image_full, RECYCLE_FULL)
        } else {
            (&self.props.image_empty, RECYCLE_EMPTY)
        };
        let mut icon = BarIcon::default();
        icon.measure(
            Look {
                size: IconSize::Launcher,
                image,
                own: Own::Svg(svg),
                color: Some(&self.props.color),
                opacity: self.props.opacity,
                inactive: false,
            },
            cx,
        );
        // So the text takes the same room while items come and go, whatever the title; the
        // user's own images can still change the sensor's width.
        let longest = [0, MOST_ITEMS].map(count);
        let text = TwoLine::new(cx.text, cx.theme, &self.title(), &self.value(), &longest);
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
        // The bar has the count, and the user's title for it.
        let block = HintBlock::new(t("sensor.recycleBin.title"));
        let block = match self.bin {
            Some(bin) if bin.items > 0 => block.row(
                t("sensor.recycleBin.hint.size"),
                HintValue::bytes(bin.bytes, cx.numbers),
            ),
            _ => block,
        };
        Some(HintContent::Block(
            block.click(cx, || t("sensor.recycleBin.hint.items")),
        ))
    }

    fn clickable(&self, _cx: &SensorCtx) -> bool {
        true
    }

    fn click(&mut self, cx: &SensorCtx) -> ClickResult {
        cx.platform.open(FOLDER);
        ClickResult::Handled
    }

    /// *Show deleted items* and *Delete all items permanently*, the latter grayed out while
    /// there are none.
    fn menu(&self, _cx: &SensorCtx) -> Vec<MenuItem> {
        let empty = self.bin.is_some_and(|b| b.items == 0);
        vec![
            MenuItem::new(OPEN, t("sensor.recycleBin.menu.open")),
            MenuItem::new(EMPTY_BIN, t("sensor.recycleBin.menu.empty")).enabled(!empty),
        ]
    }

    fn on_menu(&mut self, item: MenuId, cx: &SensorCtx) -> bool {
        match item {
            OPEN => cx.platform.open(FOLDER),
            EMPTY_BIN => {
                // Read again once the shell is done, rather than at the next interval.
                let changes = cx.changes.clone();
                cx.platform
                    .empty_recycle_bin(Box::new(move || changes.report(Change::RecycleBin)));
            }
            _ => {}
        }
        false
    }

    fn accessible_value(&self, _cx: &SensorCtx) -> String {
        self.value()
    }

    /// Files and folders go to the Recycle Bin; anything else is left to the bar.
    fn drop_action(
        &self,
        items: &[Dropped],
        drag: DragInfo,
        _cx: &SensorCtx,
    ) -> Option<DropAction> {
        if items.is_empty() || items.iter().any(|i| i.path().is_none()) {
            return None;
        }
        Some(if drag.allowed.moves {
            DropAction {
                effect: DropEffect::Move,
                hint: Some(t("drop.recycle")),
            }
        } else {
            DropAction::REFUSED
        })
    }

    fn drop_items(&mut self, items: &[Dropped], drag: DragInfo, cx: &SensorCtx) {
        let paths: Option<Vec<String>> =
            items.iter().map(|i| i.path().map(str::to_owned)).collect();
        let Some(paths) = paths.filter(|p| !p.is_empty() && drag.allowed.moves) else {
            return;
        };
        // Read again once the shell is done, rather than at the next interval.
        let changes = cx.changes.clone();
        cx.platform
            .recycle(paths, Box::new(move || changes.report(Change::RecycleBin)));
    }

    fn topics(&self) -> Vec<TopicRequest> {
        vec![TopicRequest {
            topic: Topic::RecycleBin,
            interval: Duration::from_secs(self.props.interval.max(1)),
        }]
    }

    fn on_sample(&mut self, _topic: &Topic, sample: &Sample, _cx: &SensorCtx) -> bool {
        let Sample::RecycleBin(bin) = sample else {
            return false;
        };
        if self.bin == Some(*bin) {
            return false;
        }
        self.bin = Some(*bin);
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sensors::test_support::{Harness, draw, measure, resolved};

    fn create(stored: serde_json::Value) -> Bin {
        let props = resolved(SCHEMA, stored);
        Bin {
            props: typed(&props).expect("valid props"),
            bin: None,
            view: None,
        }
    }

    fn sample(items: u64, bytes: u64) -> Sample {
        Sample::RecycleBin(RecycleBin { items, bytes })
    }

    #[test]
    fn counts_items_under_the_title() {
        let h = Harness::new();
        let mut bin = create(json!({}));
        // Before the first sample: the title over an empty line.
        assert_eq!(measure(&mut bin), (24.0 + 3.0 + 55.0_f32).ceil());
        assert_eq!(bin.accessible_value(&h.ctx()), "");
        assert!(bin.on_sample(&Topic::RecycleBin, &sample(0, 0), &h.ctx()));
        assert!(!bin.on_sample(&Topic::RecycleBin, &sample(0, 0), &h.ctx()));
        assert_eq!(bin.value(), "empty");
        assert!(bin.on_sample(&Topic::RecycleBin, &sample(1, 10), &h.ctx()));
        assert_eq!(bin.value(), "1 item");
        bin.on_sample(&Topic::RecycleBin, &sample(12, 10), &h.ctx());
        assert_eq!(bin.value(), "12 items");
        measure(&mut bin);
        let dump = draw(&bin, 82.0);
        let lines: Vec<&str> = dump.lines().collect();
        assert_eq!(lines[0], "bitmap 24×24 into 12,2 24×24 opacity 1", "{dump}");
        assert!(lines[1].contains("\"Recycle Bin\""), "{dump}");
        assert!(lines[2].contains("\"12 items\""), "{dump}");
        assert_eq!(
            create(json!({ "title": "Trash" })).title(),
            "Trash",
            "a title of its own"
        );
    }

    /// With the built-in icons, which are equally wide, under a title shorter than the counts:
    /// from before the first sample.
    #[test]
    fn keeps_its_width_while_items_come_and_go() {
        let h = Harness::new();
        let mut bin = create(json!({ "title": "Bin" }));
        // 24 + 3 + "9999 items" (10 × 5 px).
        assert_eq!(measure(&mut bin), 77.0, "not read yet");
        for items in [0, 1, 9, 10, 9999] {
            bin.on_sample(&Topic::RecycleBin, &sample(items, 10), &h.ctx());
            assert_eq!(measure(&mut bin), 77.0, "{items}");
        }
        bin.on_sample(&Topic::RecycleBin, &sample(10_000, 10), &h.ctx());
        assert_eq!(measure(&mut bin), 82.0, "more than there is room for");
    }

    #[test]
    fn the_icon_shows_whether_it_is_full() {
        let h = Harness::new();
        let pixels = |bin: &Bin| {
            let icon = bin
                .view
                .as_ref()
                .and_then(IconLabel::icon)
                .expect("an icon");
            icon.bitmap().pixels().to_vec()
        };
        let mut bin = create(json!({ "opacity": 50 }));
        measure(&mut bin);
        let empty = pixels(&bin);
        assert!(draw(&bin, 82.0).starts_with("bitmap 24×24 into 12,2 24×24 opacity 0.5"));
        bin.on_sample(&Topic::RecycleBin, &sample(3, 10), &h.ctx());
        measure(&mut bin);
        assert_ne!(pixels(&bin), empty);
        bin.on_sample(&Topic::RecycleBin, &sample(0, 0), &h.ctx());
        measure(&mut bin);
        assert_eq!(pixels(&bin), empty);
    }

    #[test]
    fn hint_says_how_much_room_the_items_take() {
        let mut h = Harness::new();
        let mut bin = create(json!({ "title": "Trash" }));
        let nothing = Some("Recycle Bin, Click: Deleted items");
        assert_eq!(h.hint(&bin).as_deref(), nothing, "not read yet");
        bin.on_sample(&Topic::RecycleBin, &sample(0, 0), &h.ctx());
        assert_eq!(h.hint(&bin).as_deref(), nothing);
        bin.on_sample(&Topic::RecycleBin, &sample(12, 431 << 20), &h.ctx());
        assert_eq!(
            h.hint(&bin).as_deref(),
            Some("Recycle Bin, Takes up: 431.0 MiB, Click: Deleted items")
        );
        h.lock_clicks();
        assert_eq!(
            h.hint(&bin).as_deref(),
            Some("Recycle Bin, Takes up: 431.0 MiB")
        );
    }

    #[test]
    fn opens_and_empties_and_asks_for_a_new_reading() {
        let h = Harness::new();
        let mut bin = create(json!({}));
        assert_eq!(bin.click(&h.ctx()), ClickResult::Handled);
        let menu = bin.menu(&h.ctx());
        assert_eq!(
            menu,
            [
                MenuItem::new(OPEN, "Show deleted items"),
                MenuItem::new(EMPTY_BIN, "Delete all items permanently"),
            ]
        );
        assert!(!bin.on_menu(OPEN, &h.ctx()));
        assert_eq!(
            h.platform.log(),
            ["open shell:RecycleBinFolder", "open shell:RecycleBinFolder"]
        );
        assert!(!bin.on_menu(EMPTY_BIN, &h.ctx()));
        assert_eq!(h.platform.log()[2], "empty recycle bin");
        assert_eq!(h.reported(), [Change::RecycleBin]);
        // Known to be empty: nothing to empty.
        bin.on_sample(&Topic::RecycleBin, &sample(0, 0), &h.ctx());
        assert!(!bin.menu(&h.ctx())[1].enabled);
    }

    #[test]
    fn dropped_files_go_to_the_bin() {
        use crate::platform::{DropEffects, Modifiers};
        let h = Harness::new();
        let mut bin = create(json!({}));
        let all = DragInfo {
            modifiers: Modifiers::default(),
            allowed: DropEffects::ALL,
        };
        let files = [
            Dropped::Path("C:\\a.txt".into()),
            Dropped::Path("C:\\Old".into()),
        ];
        assert_eq!(
            bin.drop_action(&files, all, &h.ctx()),
            Some(DropAction {
                effect: DropEffect::Move,
                hint: Some("Drop to move to the Recycle Bin".into())
            })
        );
        let copy_only = DragInfo {
            allowed: DropEffects {
                copy: true,
                ..DropEffects::default()
            },
            ..all
        };
        assert_eq!(
            bin.drop_action(&files, copy_only, &h.ctx()),
            Some(DropAction::REFUSED)
        );
        let link = [Dropped::Url {
            url: "https://example.com/".into(),
            title: None,
        }];
        assert_eq!(bin.drop_action(&link, all, &h.ctx()), None, "a new sensor");
        bin.drop_items(&files, all, &h.ctx());
        assert_eq!(h.platform.log(), ["recycle C:\\a.txt, C:\\Old"]);
        assert_eq!(h.reported(), [Change::RecycleBin]);
    }

    #[test]
    fn reads_at_its_interval() {
        let bin = create(json!({ "interval": 30 }));
        assert_eq!(
            bin.topics(),
            [TopicRequest {
                topic: Topic::RecycleBin,
                interval: Duration::from_secs(30),
            }]
        );
        assert_eq!(
            RecycleBinType.requires(),
            [Capability::RecycleBin],
            "hidden where there is no Recycle Bin"
        );
    }
}
