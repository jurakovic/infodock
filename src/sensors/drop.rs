//! Drops: the dragged items as the bar classified them, the sensor a
//! drop onto the bar creates for each, what a sensor would do with them, and the wording of
//! the floating drop hint.

use serde_json::Value;

use super::disk_launcher::DiskType;
use super::folder_menu::FolderMenuType;
use super::shortcut::ShortcutType;
use super::{Props, SensorType};
use crate::i18n::t_count;
use crate::platform::{DropEffect, DropEffects, FileOp, Modifiers, PathKind};

/// A dragged item the bar can take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dropped {
    /// A drive root, `E:\`.
    Drive(String),
    /// A file or folder; which one is asked only when a drop makes a sensor for it, so a drag
    /// touches no drive.
    Path(String),
    /// An `http`, `https` or `ftp` address, with the link's text.
    Url { url: String, title: Option<String> },
}

impl Dropped {
    /// The path of a file or folder.
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Path(path) => Some(path),
            Self::Drive(_) | Self::Url { .. } => None,
        }
    }
}

/// The sensor a drop on the bar creates for `dropped`: its type and props; `kind`
/// says what a path names, and a missing one makes nothing. The props are the types' own keys,
/// which a test checks through `ops::add`.
pub fn new_sensor(
    dropped: &Dropped,
    kind: impl Fn(&str) -> PathKind,
) -> Option<(&'static str, Props)> {
    let props = |pairs: &[(&str, &str)]| -> Props {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
            .collect()
    };
    Some(match dropped {
        Dropped::Drive(root) => (DiskType.id(), props(&[("drive", root)])),
        Dropped::Path(path) => match kind(path) {
            PathKind::Folder => (FolderMenuType.id(), props(&[("folder", path)])),
            PathKind::File => (ShortcutType.id(), props(&[("target", path)])),
            PathKind::Missing => return None,
        },
        Dropped::Url { url, title: None } => (ShortcutType.id(), props(&[("url", url)])),
        Dropped::Url {
            url,
            title: Some(title),
        } => (ShortcutType.id(), props(&[("url", url), ("title", title)])),
    })
}

/// The keys held and the effects the source allows, as the drag goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DragInfo {
    pub modifiers: Modifiers,
    pub allowed: DropEffects,
}

/// What dropping onto a sensor would do: the pointer's effect and the floating hint above the
/// sensor (`None` when nothing would happen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropAction {
    pub effect: DropEffect,
    pub hint: Option<String>,
}

impl DropAction {
    /// The sensor takes the drop but nothing can happen (e.g. moving a folder into itself).
    pub const REFUSED: Self = Self {
        effect: DropEffect::None,
        hint: None,
    };
}

/// The floating hint while `count` items are over `folder`: what letting go of them does, e.g.
/// *Drop to move into “Downloads”*. `key` names the message (`drop.move` …). It does not name the
/// items, which the source's drag image shows at the pointer.
pub fn hint(key: &str, count: usize, folder: &str) -> String {
    t_count(key, count as u64, &[("folder", folder)])
}

/// The file operation for a drop into a folder (as Explorer does it): Alt makes
/// shortcuts, Ctrl copies, Shift moves; otherwise items on the folder's volume move and others
/// are copied. What the source does not allow is not done; `None` when nothing is allowed.
pub fn file_op(modifiers: Modifiers, same_volume: bool, allowed: DropEffects) -> Option<FileOp> {
    let allows = |op: FileOp| allowed.allows(op.effect());
    let preferred = if modifiers.alt || (modifiers.ctrl && modifiers.shift) {
        return allows(FileOp::Link).then_some(FileOp::Link);
    } else if modifiers.ctrl {
        return allows(FileOp::Copy).then_some(FileOp::Copy);
    } else if modifiers.shift {
        return allows(FileOp::Move).then_some(FileOp::Move);
    } else if same_volume {
        [FileOp::Move, FileOp::Copy]
    } else {
        [FileOp::Copy, FileOp::Move]
    };
    preferred.into_iter().find(|&op| allows(op))
}

/// The longest file name given to an Internet shortcut, without `.url`.
const STEM_MAX: usize = 100;

/// The file name of an Internet shortcut for `url`: the page's title, or else the
/// address with `:/\&+?*=.` replaced by `-`; characters Windows does not allow in names are
/// replaced too. Without `.url`.
pub fn url_file_stem(url: &str, title: Option<&str>) -> String {
    let (text, replaced): (&str, &[char]) = match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(title) => (title, &['\\', '/', ':', '*', '?', '"', '<', '>', '|']),
        None => (
            url,
            &[
                ':', '/', '\\', '&', '+', '?', '*', '=', '.', '"', '<', '>', '|',
            ],
        ),
    };
    let name: String = text
        .chars()
        .map(|c| {
            if replaced.contains(&c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .take(STEM_MAX)
        .collect();
    // Windows drops trailing dots and spaces from names.
    let name = name.trim_end_matches(['.', ' ']).trim_start();
    if name.is_empty() {
        "Link".to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether `path` is `folder` or lies inside it (ignoring case and a trailing separator).
pub fn is_within(path: &str, folder: &str) -> bool {
    let norm = |p: &str| {
        p.trim_end_matches(['\\', '/'])
            .to_lowercase()
            .replace('/', "\\")
    };
    let (path, folder) = (norm(path), norm(folder));
    path == folder || path.starts_with(&format!("{folder}\\"))
}

/// Whether `a` and `b` name the same folder (ignoring case and a trailing separator).
pub fn same_folder(a: &str, b: &str) -> bool {
    let norm = |p: &str| {
        p.trim_end_matches(['\\', '/'])
            .to_lowercase()
            .replace('/', "\\")
    };
    norm(a) == norm(b)
}

/// The folder holding `path`.
pub fn parent(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    match trimmed.rfind(['\\', '/']) {
        // Keep the separator of a drive root: `C:\a` → `C:\`.
        Some(i) if trimmed[..i].ends_with(':') => &trimmed[..=i],
        Some(i) => &trimmed[..i],
        None => "",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::model::{Config, Zone};
    use crate::sensors::ops;
    use crate::sensors::registry::registry;

    fn kind(path: &str) -> PathKind {
        if path.ends_with(".txt") {
            PathKind::File
        } else if path.contains("Gone") {
            PathKind::Missing
        } else {
            PathKind::Folder
        }
    }

    #[test]
    fn the_sensor_each_creates() {
        let new =
            |d: Dropped| new_sensor(&d, kind).map(|(kind, props)| (kind, Value::Object(props)));
        assert_eq!(
            new(Dropped::Drive("E:\\".into())),
            Some(("disk", json!({ "drive": "E:\\" })))
        );
        assert_eq!(
            new(Dropped::Path("C:\\Data".into())),
            Some(("folder-menu", json!({ "folder": "C:\\Data" })))
        );
        assert_eq!(
            new(Dropped::Path("C:\\a.txt".into())),
            Some(("shortcut", json!({ "target": "C:\\a.txt" })))
        );
        assert_eq!(new(Dropped::Path("C:\\Gone".into())), None);
        assert_eq!(
            new(Dropped::Url {
                url: "https://example.com/".into(),
                title: Some("Example".into())
            }),
            Some((
                "shortcut",
                json!({ "url": "https://example.com/", "title": "Example" })
            ))
        );
    }

    /// What the bar asks the app to add for a drop, the app adds: the types exist and take
    /// the props as given.
    #[test]
    fn every_dropped_sensor_is_added_as_it_is() {
        let dropped = [
            Dropped::Drive("E:\\".into()),
            Dropped::Path("C:\\Data".into()),
            Dropped::Path("C:\\a.txt".into()),
            Dropped::Url {
                url: "https://example.com/".into(),
                title: None,
            },
            Dropped::Url {
                url: "https://example.com/".into(),
                title: Some("Example".into()),
            },
        ];
        for item in &dropped {
            let (kind, props) = new_sensor(item, kind).expect("a sensor");
            let mut config = Config::default();
            let added = ops::add(
                &mut config,
                registry(),
                &Props::new(),
                kind,
                Zone::Left,
                0,
                &props,
            );
            assert!(added.is_ok(), "{item:?}: {added:?}");
            assert_eq!(config.layout.left[0].kind, kind);
            assert_eq!(config.layout.left[0].props, props, "{item:?}");
        }
    }

    #[test]
    fn hints_say_what_letting_go_does() {
        let to = |key, count| hint(key, count, "Downloads");
        assert_eq!(to("drop.move", 1), "Drop to move into “Downloads”");
        assert_eq!(to("drop.copy", 3), "Drop to copy into “Downloads”");
        assert_eq!(to("drop.link", 1), "Drop to put a shortcut in “Downloads”");
        assert_eq!(to("drop.link", 2), "Drop to put shortcuts in “Downloads”");
        assert_eq!(
            to("drop.saveLink", 1),
            "Drop to save the link in “Downloads”"
        );
        assert_eq!(
            to("drop.saveLink", 2),
            "Drop to save the links in “Downloads”"
        );
    }

    #[test]
    fn explorers_rules_for_move_copy_and_link() {
        let all = DropEffects::ALL;
        let keys = |ctrl, shift, alt| Modifiers { alt, ctrl, shift };
        let none = keys(false, false, false);
        assert_eq!(file_op(none, true, all), Some(FileOp::Move));
        assert_eq!(file_op(none, false, all), Some(FileOp::Copy));
        assert_eq!(
            file_op(keys(true, false, false), true, all),
            Some(FileOp::Copy)
        );
        assert_eq!(
            file_op(keys(false, true, false), false, all),
            Some(FileOp::Move)
        );
        assert_eq!(
            file_op(keys(false, false, true), true, all),
            Some(FileOp::Link)
        );
        assert_eq!(
            file_op(keys(true, true, false), true, all),
            Some(FileOp::Link)
        );
        let copy_only = DropEffects {
            copy: true,
            ..DropEffects::default()
        };
        assert_eq!(file_op(none, true, copy_only), Some(FileOp::Copy));
        assert_eq!(file_op(keys(false, true, false), true, copy_only), None);
        assert_eq!(file_op(none, true, DropEffects::default()), None);
    }

    #[test]
    fn internet_shortcut_names() {
        assert_eq!(
            url_file_stem("https://example.com/", Some("Example: Domain?")),
            "Example- Domain-"
        );
        assert_eq!(
            url_file_stem("https://example.com/a?b=1&c", None),
            "https---example-com-a-b-1-c"
        );
        assert_eq!(url_file_stem("https://x.y/", Some("  ")), "https---x-y-");
        assert_eq!(url_file_stem("https://x/", Some("...")), "Link");
    }

    #[test]
    fn folders_and_parents() {
        assert!(is_within("C:\\Data\\a.txt", "c:\\data\\"));
        assert!(is_within("C:\\Data", "C:\\Data"));
        assert!(!is_within("C:\\Database", "C:\\Data"));
        assert_eq!(parent("C:\\Data\\a.txt"), "C:\\Data");
        assert_eq!(parent("C:\\a.txt"), "C:\\");
        assert_eq!(parent("\\\\server\\share\\a"), "\\\\server\\share");
        assert!(same_folder(parent("C:\\a.txt"), "c:"));
        assert!(!same_folder("C:\\Data", "C:\\"));
    }
}
