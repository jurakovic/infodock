//! Infodock's built-in icons, the sensors' and the popups': monochrome white SVGs in
//! `assets/icons/<height>/`, a drawing per pixel grid (INTERNALS.md, Artwork).

use super::icon::{BuiltIn, Drawing};

/// The built-in icon `name`, drawn on the grids given: 16, 20 and 24 px unless named.
macro_rules! built_in {
    ($name:literal) => {
        built_in!($name; 16, 20, 24)
    };
    ($name:literal; $($grid:literal),+) => {
        BuiltIn {
            name: $name,
            drawings: &[$(Drawing {
                grid: $grid,
                svg: include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/assets/icons/",
                    stringify!($grid),
                    "/",
                    $name,
                    ".svg"
                )),
            }),+],
        }
    };
}

/// The Folder Menu popup's Back button.
pub const BACK: BuiltIn = built_in!("back");
/// A file row's icon in the Folder Menu popup when the shell has none, but for an internet
/// shortcut's.
pub const FILE: BuiltIn = built_in!("file");
/// The Folder Menu's icon, and a folder row's when the shell has none.
pub const FOLDER: BuiltIn = built_in!("folder");
/// The Shortcut's icon when the shell has none, e.g. for a missing target.
pub const APP: BuiltIn = built_in!("app");
/// The Shortcut's icon for web addresses, and an internet shortcut's (`.url`) row icon in the
/// Folder Menu popup when the shell has none.
pub const GLOBE: BuiltIn = built_in!("globe");
/// A drive's icon when the shell has none: the Disk launcher's and the Eject USB list's.
pub const DRIVE: BuiltIn = built_in!("drive");
pub const RECYCLE_EMPTY: BuiltIn = built_in!("recycle-empty");
pub const RECYCLE_FULL: BuiltIn = built_in!("recycle-full");
pub const START_MENU: BuiltIn = built_in!("start-menu");
/// Eject USB's icon, a USB stick on its side.
pub const USB: BuiltIn = built_in!("usb");
pub const POWER_LOCK: BuiltIn = built_in!("power-lock");
pub const POWER_SIGN_OUT: BuiltIn = built_in!("power-signOut");
pub const POWER_SWITCH_USER: BuiltIn = built_in!("power-switchUser");
pub const POWER_SLEEP: BuiltIn = built_in!("power-sleep");
pub const POWER_HIBERNATE: BuiltIn = built_in!("power-hibernate");
pub const POWER_SHUT_DOWN: BuiltIn = built_in!("power-shutDown");
pub const POWER_RESTART: BuiltIn = built_in!("power-restart");
/// Wi-Fi by signal level: offline, then the dot and none to four arcs lit.
pub const WIFI: [BuiltIn; 6] = [
    built_in!("wifi-0"),
    built_in!("wifi-1"),
    built_in!("wifi-2"),
    built_in!("wifi-3"),
    built_in!("wifi-4"),
    built_in!("wifi-5"),
];
/// The Battery's layers, back to front, drawn on the grids of 16, 20 and 23 px, the tallest
/// the Battery is drawn (`IconSize::Battery`); the level between the back and the front is
/// drawn by the sensor.
pub const BATTERY_BACK: BuiltIn = built_in!("battery-back"; 16, 20, 23);
pub const BATTERY_FRONT: BuiltIn = built_in!("battery-front"; 16, 20, 23);
pub const BATTERY_CHARGING: BuiltIn = built_in!("battery-charging"; 16, 20, 23);
pub const BATTERY_CHARGED: BuiltIn = built_in!("battery-charged"; 16, 20, 23);
pub const BATTERY_NONE: BuiltIn = built_in!("battery-none"; 16, 20, 23);

/// Every built-in icon, for the tests and the icon sheets.
#[cfg(test)]
pub const ALL: [BuiltIn; 28] = [
    BACK,
    FILE,
    FOLDER,
    APP,
    GLOBE,
    DRIVE,
    RECYCLE_EMPTY,
    RECYCLE_FULL,
    START_MENU,
    USB,
    POWER_LOCK,
    POWER_SIGN_OUT,
    POWER_SWITCH_USER,
    POWER_SLEEP,
    POWER_HIBERNATE,
    POWER_SHUT_DOWN,
    POWER_RESTART,
    WIFI[0],
    WIFI[1],
    WIFI[2],
    WIFI[3],
    WIFI[4],
    WIFI[5],
    BATTERY_BACK,
    BATTERY_FRONT,
    BATTERY_CHARGING,
    BATTERY_CHARGED,
    BATTERY_NONE,
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::*;
    use crate::platform::{Bitmap, decode_image};

    /// The drawing at its own size.
    fn own_size(drawing: &Drawing) -> Bitmap {
        decode_image(drawing.svg, None).expect("a built-in drawing decodes")
    }

    #[test]
    fn every_icon_is_drawn_on_the_grids_of_its_sizes() {
        for icon in ALL {
            let grids: Vec<u32> = icon.drawings.iter().map(|d| d.grid).collect();
            let expected = if icon.name.starts_with("battery-") {
                [16, 20, 23]
            } else {
                [16, 20, 24]
            };
            assert_eq!(grids, expected, "{}", icon.name);
            for drawing in icon.drawings {
                let bitmap = own_size(drawing);
                assert_eq!(
                    bitmap.height(),
                    drawing.grid,
                    "{} {}",
                    icon.name,
                    drawing.grid
                );
                // As wide as the tallest drawing, to the nearest px or so.
                let tallest = own_size(&icon.drawings[icon.drawings.len() - 1]);
                let scaled = tallest.width() as f32 * drawing.grid as f32 / tallest.height() as f32;
                assert!(
                    (bitmap.width() as f32 - scaled).abs() <= 1.0,
                    "{} {}: {} px wide",
                    icon.name,
                    drawing.grid,
                    bitmap.width()
                );
            }
        }
    }

    /// Every pixel is white at some opacity, so the tint gives the text color; only the
    /// battery's charging and charged overlays keep a black edge, which reads on the level.
    #[test]
    fn the_drawings_are_white_so_the_text_color_tints_them() {
        for icon in ALL {
            let edged = icon.name == "battery-charging" || icon.name == "battery-charged";
            for drawing in icon.drawings {
                let bitmap = own_size(drawing);
                for px in bitmap.pixels().as_chunks::<4>().0 {
                    let [r, g, b, a] = *px;
                    let gray = r == g && g == b;
                    let white = r.abs_diff(a) <= 1;
                    assert!(
                        gray && (white || edged),
                        "{} {}: {px:?}",
                        icon.name,
                        drawing.grid
                    );
                }
            }
        }
    }

    /// The drawings in `assets/icons/` are the set's, so none is left out or left over.
    #[test]
    fn the_set_is_every_drawing_in_the_assets() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons");
        let mut files = BTreeSet::new();
        for folder in std::fs::read_dir(&root).expect("assets/icons") {
            let folder = folder.expect("an entry").path();
            assert!(folder.is_dir(), "{}: only grid folders", folder.display());
            let grid: u32 = folder
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.parse().ok())
                .expect("a folder named by its grid");
            for file in std::fs::read_dir(&folder).expect("a grid folder") {
                let path = file.expect("an entry").path();
                let name = path.file_stem().and_then(|n| n.to_str()).expect("a name");
                files.insert((grid, name.to_owned()));
            }
        }
        let set: BTreeSet<(u32, String)> = ALL
            .iter()
            .flat_map(|icon| icon.drawings.iter().map(|d| (d.grid, icon.name.to_owned())))
            .collect();
        assert_eq!(files, set);
    }

    /// CI's screenshots (`target/screenshots/icons-<look>[@1.5x].png`): every built-in icon,
    /// as the bar draws it in the modern theme's dark and light looks, tinted with their text
    /// color, at 100 % and 150 %. A row per size: 16, 20 and 24 logical px, and 17 and 23, the
    /// sizes of the sensors' own icons on the classic bar and of the Battery; the Battery's
    /// layers put together, without its level.
    #[test]
    #[ignore = "writes PNGs to target/screenshots; run with --ignored"]
    fn render_icon_sheets() {
        use resvg::tiny_skia::{Color as Fill, IntSize, Pixmap, PixmapPaint, Transform};

        use crate::config::model::Settings;
        use crate::look::theme::Theme;
        use crate::platform::OsAppearance;
        use crate::sensors::common::icon::physical;

        const SIZES: [f32; 5] = [16.0, 17.0, 20.0, 23.0, 24.0];
        let battery = |overlay: Option<BuiltIn>| {
            [Some(BATTERY_BACK), Some(BATTERY_FRONT), overlay]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        };
        let mut columns: Vec<Vec<BuiltIn>> = ALL
            .iter()
            .filter(|icon| !icon.name.starts_with("battery-"))
            .map(|icon| vec![*icon])
            .collect();
        columns.push(battery(None));
        columns.push(battery(Some(BATTERY_CHARGING)));
        columns.push(battery(Some(BATTERY_CHARGED)));
        columns.push(battery(Some(BATTERY_NONE)));

        let dark = OsAppearance::default();
        let light = OsAppearance {
            dark: false,
            ..dark
        };
        for (look, os) in [("dark", dark), ("light", light)] {
            let theme = Theme::resolve(&Settings::modern(), os);
            for (suffix, scale) in [("", 1.0), ("@1.5x", 1.5)] {
                // Each icon at each size, tinted; its layers in order.
                let drawn: Vec<Vec<Vec<Bitmap>>> = columns
                    .iter()
                    .map(|layers| {
                        SIZES
                            .iter()
                            .map(|&size| {
                                let px = physical(size, scale);
                                layers
                                    .iter()
                                    .map(|icon| {
                                        let bitmap = icon.render(px).expect("decoded");
                                        bitmap.tinted(theme.sensor_text)
                                    })
                                    .collect()
                            })
                            .collect()
                    })
                    .collect();
                let gap = physical(8.0, scale);
                let row = physical(24.0, scale) + gap;
                let widths: Vec<u32> = drawn
                    .iter()
                    .map(|sizes| sizes.iter().flatten().map(Bitmap::width).max().unwrap_or(0))
                    .collect();
                let width = gap + widths.iter().map(|w| w + gap).sum::<u32>();
                let height = gap + SIZES.len() as u32 * row;
                let mut sheet = Pixmap::new(width, height).expect("a sheet");
                let bg = theme.bar_background;
                let channel = |c: f32| (c * 255.0).round() as u8;
                sheet.fill(Fill::from_rgba8(
                    channel(bg.r),
                    channel(bg.g),
                    channel(bg.b),
                    255,
                ));
                let mut x = gap;
                for (sizes, column_width) in drawn.iter().zip(&widths) {
                    for (i, layers) in sizes.iter().enumerate() {
                        for bitmap in layers {
                            let size = IntSize::from_wh(bitmap.width(), bitmap.height());
                            let pixmap = size
                                .and_then(|size| Pixmap::from_vec(bitmap.pixels().to_vec(), size))
                                .expect("a pixmap");
                            // Each row's icons centered on one line, on whole px.
                            let top = gap + i as u32 * row + (row - gap - bitmap.height()) / 2;
                            sheet.draw_pixmap(
                                x as i32,
                                top as i32,
                                pixmap.as_ref(),
                                &PixmapPaint::default(),
                                Transform::identity(),
                                None,
                            );
                        }
                    }
                    x += column_width + gap;
                }
                let path = crate::test_util::screenshot_path(&format!("icons-{look}{suffix}"));
                sheet.save_png(&path).expect("the sheet saved");
            }
        }
    }
}
