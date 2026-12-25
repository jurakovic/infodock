//! Skin packs: a folder in the skins folder whose `skin.json` names its tiles.
//! A pack is checked when listed and again when drawn: only PNG and JPEG files named in
//! `skin.json`, each at most 1 MiB and 512 px a side, as tall as the bar part and the shadow band
//! it declares (± 1 px).

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::IgnoredAny;

use super::{BuiltIn, CUSTOM};
use crate::config::model::Edge;
use crate::i18n;
use crate::platform::bitmap::ImageFormat;

/// The file every pack has.
pub const MANIFEST: &str = "skin.json";
pub(super) const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
pub(super) const MAX_IMAGE_BYTES: u64 = 1024 * 1024;
const MAX_SIDE: u32 = 512;
/// The bar height tiles are drawn for unless `skin.json` says otherwise.
const DEFAULT_HEIGHT: u32 = 25;

/// What `skin.json` holds.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    #[serde(default)]
    name: String,
    tile: Option<TileFiles>,
    bar_height: Option<u32>,
    shadow_height: Option<u32>,
    // Other names for the same, which some packs have; each counts where the one above is not
    // given. Here an edge's own file stands beside the one for both.
    image: Option<String>,
    image_top: Option<String>,
    image_bottom: Option<String>,
    height: Option<u32>,
    shadow_band: Option<u32>,
}

/// `tile`: a file for both edges, or one for each.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum TileFiles {
    Both(String),
    Each {
        top: Option<String>,
        bottom: Option<String>,
    },
    /// Neither, which is an error with a message of its own.
    Other(IgnoredAny),
}

impl Manifest {
    fn parse(json: &[u8]) -> Result<Self, PackError> {
        serde_json::from_slice(json).map_err(|e| PackError::Manifest(e.to_string()))
    }

    fn tiles(&self) -> Result<Tiles, PackError> {
        Ok(match &self.tile {
            Some(TileFiles::Both(file)) => Tiles {
                shared: Some(file.clone()),
                ..Tiles::default()
            },
            Some(TileFiles::Each { top, bottom }) => Tiles {
                shared: None,
                top: top.clone(),
                bottom: bottom.clone(),
            },
            Some(TileFiles::Other(_)) => return Err(PackError::Tile),
            None => Tiles {
                shared: self.image.clone(),
                top: self.image_top.clone(),
                bottom: self.image_bottom.clone(),
            },
        })
    }

    /// The bar height the tiles are drawn for and the height of their shadow, px.
    fn heights(&self) -> (u32, u32) {
        let bar = self.bar_height.or(self.height);
        let shadow = self.shadow_height.or(self.shadow_band);
        (bar.unwrap_or(DEFAULT_HEIGHT), shadow.unwrap_or_default())
    }
}

/// The files of a pack's tiles: the one for both edges, and those an edge has of its own.
#[derive(Debug, Clone, PartialEq, Default)]
struct Tiles {
    shared: Option<String>,
    top: Option<String>,
    bottom: Option<String>,
}

impl Tiles {
    fn files(&self) -> impl Iterator<Item = &str> {
        [&self.shared, &self.top, &self.bottom]
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// Every edge has a tile.
    fn complete(&self) -> bool {
        self.shared.is_some() || (self.top.is_some() && self.bottom.is_some())
    }
}

/// A pack that passed the checks.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    /// Its folder's name, which `classic.skin` stores.
    pub id: String,
    /// `skin.json`'s name, or the id.
    pub name: String,
    pub dir: PathBuf,
    tiles: Tiles,
    /// The bar height the tiles were drawn for, px.
    pub height: u32,
    /// The transparent shadow on the side facing the screen center, px; 0 for none.
    pub shadow_band: u32,
}

/// How a tile is cut: whether its shadow band comes first (on top), and whether the band is
/// mirrored to face the other way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileLayout {
    pub band_first: bool,
    pub mirror_band: bool,
}

impl Pack {
    /// The file name of the tile for a bar on `edge`, and how to cut it. A tile has its band on
    /// the side facing the screen center for the edge it is drawn for: the bottom edge's and the
    /// one for both on top, the top edge's at the bottom; on a top bar the one for both has its
    /// band mirrored below it.
    pub fn tile(&self, edge: Edge) -> (String, TileLayout) {
        let shared = || self.tiles.shared.clone().unwrap_or_default();
        let (name, layout) = match (edge, &self.tiles.top) {
            (Edge::Top, Some(top)) => (
                top.clone(),
                TileLayout {
                    band_first: false,
                    mirror_band: false,
                },
            ),
            (Edge::Top, None) => (
                shared(),
                TileLayout {
                    band_first: true,
                    mirror_band: true,
                },
            ),
            (Edge::Bottom, _) => (
                self.tiles.bottom.clone().unwrap_or_else(shared),
                TileLayout {
                    band_first: true,
                    mirror_band: false,
                },
            ),
        };
        (name, layout)
    }

    /// A tile's height in px: the bar part and the band.
    pub fn tile_height(&self) -> u32 {
        self.height + self.shadow_band
    }

    /// The files `skin.json` names.
    pub fn files(&self) -> Vec<&str> {
        self.tiles.files().collect()
    }
}

/// Why a pack, or the custom image, cannot be used. Settings shows [`PackError::message`].
#[derive(Debug, Clone, PartialEq)]
pub enum PackError {
    /// `skin.json` is too large or not valid.
    Manifest(String),
    /// The folder has a built-in skin's name.
    Reserved,
    /// `tile` in `skin.json` is neither a file name nor one for each edge.
    Tile,
    /// `skin.json` names no tile for one of the edges.
    NoTile,
    /// The bar part and the shadow band together are not 1–512 px.
    Height,
    /// A name in `skin.json` that is not a file name in the pack's folder.
    FileName(String),
    Missing(String),
    TooLarge(String),
    /// Not a PNG or JPEG image.
    Format(String),
    /// Wider or taller than 512 px.
    Dimensions(String),
    /// A tile's height does not match the bar part and band (± 1 px).
    TileHeight {
        file: String,
        actual: u32,
        expected: u32,
    },
}

impl PackError {
    pub fn message(&self) -> String {
        let file = |key: &str, file: &str| i18n::t_args(key, &[("file", file)]);
        match self {
            Self::Manifest(error) => i18n::t_args("skins.error.manifest", &[("error", error)]),
            Self::Reserved => i18n::t("skins.error.reserved"),
            Self::Tile => i18n::t("skins.error.tile"),
            Self::NoTile => i18n::t("skins.error.noTile"),
            Self::Height => i18n::t("skins.error.height"),
            Self::FileName(f) => file("skins.error.fileName", f),
            Self::Missing(f) => file("skins.error.missing", f),
            Self::TooLarge(f) => file("skins.error.tooLarge", f),
            Self::Format(f) => file("skins.error.format", f),
            Self::Dimensions(f) => file("skins.error.dimensions", f),
            Self::TileHeight {
                file,
                actual,
                expected,
            } => i18n::t_args(
                "skins.error.tileHeight",
                &[
                    ("file", file),
                    ("actual", &actual.to_string()),
                    ("expected", &expected.to_string()),
                ],
            ),
        }
    }
}

/// A folder in the skins folder, with its pack or why it cannot be used.
#[derive(Debug, Clone, PartialEq)]
pub struct PackEntry {
    pub id: String,
    pub pack: Result<Pack, PackError>,
}

/// Every folder in `dir` as a pack, sorted by name; none when `dir` does not exist. Folders
/// being installed or removed are left out.
pub fn list(dir: &Path) -> Vec<PackEntry> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut packs: Vec<PackEntry> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|id| !id.starts_with(super::install::STAGING_PREFIX))
        .map(|id| PackEntry {
            pack: read(&id, &dir.join(&id)),
            id,
        })
        .collect();
    packs.sort_by_key(|p| p.id.to_lowercase());
    packs
}

/// The files a `skin.json` names, each once, for copying a pack before it is checked.
pub(super) fn named_files(manifest: &[u8]) -> Result<Vec<String>, PackError> {
    let tiles = Manifest::parse(manifest)?.tiles()?;
    let mut names: Vec<String> = Vec::new();
    for name in tiles.files() {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

/// The pack `id` in `dir`; `None` when there is no such folder.
pub fn load(dir: &Path, id: &str) -> Option<Result<Pack, PackError>> {
    let folder = dir.join(id);
    (is_file_name(id) && folder.is_dir()).then(|| read(id, &folder))
}

pub(super) fn read(id: &str, folder: &Path) -> Result<Pack, PackError> {
    if BuiltIn::from_id(id).is_some() || id == CUSTOM {
        return Err(PackError::Reserved);
    }
    let path = folder.join(MANIFEST);
    let size = fs::metadata(&path)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| PackError::Missing(MANIFEST.into()))?
        .len();
    if size > MAX_MANIFEST_BYTES {
        return Err(PackError::TooLarge(MANIFEST.into()));
    }
    let text = fs::read(&path).map_err(|_| PackError::Missing(MANIFEST.into()))?;
    let manifest = Manifest::parse(&text)?;
    let (height, shadow_band) = manifest.heights();
    let tile_height = height
        .checked_add(shadow_band)
        .filter(|h| height > 0 && *h <= MAX_SIDE)
        .ok_or(PackError::Height)?;
    let tiles = manifest.tiles()?;
    if !tiles.complete() {
        return Err(PackError::NoTile);
    }
    for name in tiles.files() {
        check_file(folder, name, tile_height, shadow_band)?;
    }
    Ok(Pack {
        id: id.into(),
        name: if manifest.name.trim().is_empty() {
            id.into()
        } else {
            manifest.name.trim().into()
        },
        dir: folder.to_path_buf(),
        tiles,
        height,
        shadow_band,
    })
}

/// A plain name of something in a folder: no path, no drive, not `.` or `..`.
pub(super) fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && Path::new(name).file_name() == Some(std::ffi::OsStr::new(name))
}

/// Reads the tile `name` in `folder` after checking it (see [`check_image`]).
pub fn check_file(
    folder: &Path,
    name: &str,
    tile_height: u32,
    band: u32,
) -> Result<Vec<u8>, PackError> {
    if !is_file_name(name) {
        return Err(PackError::FileName(name.into()));
    }
    let bytes = read_image(&folder.join(name), name)?;
    check_image(name, &bytes, Some((tile_height, band)))?;
    Ok(bytes)
}

/// Reads an image file of at most 1 MiB; `name` is what errors call it.
pub fn read_image(path: &Path, name: &str) -> Result<Vec<u8>, PackError> {
    let size = fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .ok_or_else(|| PackError::Missing(name.into()))?
        .len();
    if size > MAX_IMAGE_BYTES {
        return Err(PackError::TooLarge(name.into()));
    }
    fs::read(path).map_err(|_| PackError::Missing(name.into()))
}

/// A PNG or JPEG image at most 512 px a side; with `tile`, `(height, band)`, it must also be
/// `height` px tall (± 1 px) and taller than `band`.
pub fn check_image(name: &str, bytes: &[u8], tile: Option<(u32, u32)>) -> Result<(), PackError> {
    if !matches!(
        ImageFormat::sniff(bytes),
        Some(ImageFormat::Png | ImageFormat::Jpeg)
    ) {
        return Err(PackError::Format(name.into()));
    }
    let size = imagesize::blob_size(bytes).map_err(|_| PackError::Format(name.into()))?;
    let (width, height) = (
        u32::try_from(size.width).unwrap_or(u32::MAX),
        u32::try_from(size.height).unwrap_or(u32::MAX),
    );
    if width == 0 || height == 0 {
        return Err(PackError::Format(name.into()));
    }
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(PackError::Dimensions(name.into()));
    }
    if let Some((expected, band)) = tile
        && (height.abs_diff(expected) > 1 || height <= band)
    {
        return Err(PackError::TileHeight {
            file: name.into(),
            actual: height,
            expected,
        });
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::test_util::write_png;

    /// Writes an opaque `width` × `height` PNG of one color.
    pub fn png(path: &Path, width: u32, height: u32, rgb: [u8; 3]) {
        let rgba = [rgb[0], rgb[1], rgb[2], 255].repeat((width * height) as usize);
        write_png(path, width, height, &rgba);
    }

    /// A pack folder `id` in `dir` with this `skin.json`; returns the folder.
    pub fn pack(dir: &Path, id: &str, manifest: &str) -> PathBuf {
        let folder = dir.join(id);
        fs::create_dir_all(&folder).expect("folder");
        fs::write(folder.join(MANIFEST), manifest).expect("manifest");
        folder
    }

    /// The start of a JPEG, as far as its size: SOI, then SOF0 with the height and width.
    fn jpeg_header(width: u16, height: u16) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
        bytes
    }

    #[test]
    fn reads_a_pack() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = pack(
            dir.path(),
            "blue",
            r#"{ "name": "Blue Steel", "tile": { "top": "top.png", "bottom": "low.png" },
                 "barHeight": 25, "shadowHeight": 9 }"#,
        );
        png(&folder.join("low.png"), 16, 34, [0, 0, 255]);
        png(&folder.join("top.png"), 16, 33, [0, 0, 200]);
        let pack = load(dir.path(), "blue")
            .expect("folder exists")
            .expect("valid");
        assert_eq!(pack.name, "Blue Steel");
        assert_eq!(
            (pack.height, pack.shadow_band, pack.tile_height()),
            (25, 9, 34)
        );
        // The bottom edge's tile has its band on top, the top edge's at the bottom.
        let (bottom, layout) = pack.tile(Edge::Bottom);
        assert_eq!(bottom, "low.png");
        assert!(layout.band_first && !layout.mirror_band);
        let (top, layout) = pack.tile(Edge::Top);
        assert_eq!(top, "top.png");
        assert!(!layout.band_first && !layout.mirror_band);
    }

    #[test]
    fn one_tile_for_both_edges_is_mirrored_on_a_top_bar() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = pack(dir.path(), "plain", r#"{ "tile": "tile.png" }"#);
        png(&folder.join("tile.png"), 8, 25, [40, 40, 40]);
        let pack = load(dir.path(), "plain").expect("exists").expect("valid");
        // Defaults: the id as name, 25 px, no band.
        assert_eq!(pack.name, "plain");
        assert_eq!((pack.height, pack.shadow_band), (25, 0));
        let (name, layout) = pack.tile(Edge::Top);
        assert_eq!(name, "tile.png");
        assert!(layout.band_first && layout.mirror_band);
    }

    #[test]
    fn the_other_names_some_packs_have() {
        let dir = tempfile::tempdir().expect("temp dir");
        let read = |manifest: &str| {
            let folder = pack(dir.path(), "older", manifest);
            for name in ["both.png", "top.png", "low.png"] {
                png(&folder.join(name), 4, 24, [9, 9, 9]);
            }
            let pack = load(dir.path(), "older").expect("exists").expect("valid");
            let (top, layout) = pack.tile(Edge::Top);
            let bottom = pack.tile(Edge::Bottom).0;
            let heights = (pack.height, pack.shadow_band);
            (top, layout.mirror_band, bottom, heights)
        };
        let is = |top: &str, mirrored: bool, bottom: &str, heights: (u32, u32)| {
            (top.to_owned(), mirrored, bottom.to_owned(), heights)
        };
        assert_eq!(
            read(r#"{ "image": "both.png", "height": 20, "shadowBand": 4 }"#),
            is("both.png", true, "both.png", (20, 4))
        );
        // An edge's own tile takes the place of the one for both, there alone.
        assert_eq!(
            read(r#"{ "image": "both.png", "imageTop": "top.png" }"#),
            is("top.png", false, "both.png", (25, 0))
        );
        assert_eq!(
            read(r#"{ "image": "both.png", "imageBottom": "low.png" }"#),
            is("both.png", true, "low.png", (25, 0))
        );
        assert_eq!(
            read(r#"{ "imageTop": "top.png", "imageBottom": "low.png" }"#),
            is("top.png", false, "low.png", (25, 0))
        );
        // Beside `tile`, `barHeight` and `shadowHeight` they count for nothing.
        assert_eq!(
            read(
                r#"{ "tile": "low.png", "barHeight": 22, "shadowHeight": 2,
                     "imageTop": "top.png", "height": 90, "shadowBand": 7 }"#
            ),
            is("low.png", true, "low.png", (22, 2))
        );
    }

    #[test]
    fn a_tile_that_is_no_file_name_is_an_error_of_its_own() {
        let dir = tempfile::tempdir().expect("temp dir");
        for json in [
            r#"{ "tile": 5 }"#,
            r#"{ "tile": ["t.png"] }"#,
            r#"{ "tile": { "top": 5, "bottom": "t.png" } }"#,
        ] {
            assert_eq!(named_files(json.as_bytes()), Err(PackError::Tile), "{json}");
            pack(dir.path(), "odd", json);
            let read = load(dir.path(), "odd").expect("exists");
            assert_eq!(read, Err(PackError::Tile), "{json}");
        }
    }

    #[test]
    fn checks_every_named_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let d = dir.path();
        let check = |id: &str, manifest: &str, files: &[(&str, u32)]| {
            let folder = pack(d, id, manifest);
            for (name, height) in files {
                png(&folder.join(name), 4, *height, [9, 9, 9]);
            }
            load(d, id).expect("exists").err()
        };
        assert_eq!(
            check("ok", r#"{ "tile": "t.png" }"#, &[("t.png", 26)]),
            None
        );
        assert_eq!(
            check("none", r#"{ "name": "x" }"#, &[]),
            Some(PackError::NoTile)
        );
        // A top tile alone leaves the bottom without one.
        assert_eq!(
            check(
                "half",
                r#"{ "tile": { "top": "t.png" } }"#,
                &[("t.png", 25)]
            ),
            Some(PackError::NoTile)
        );
        assert_eq!(
            check(
                "both",
                r#"{ "tile": { "top": "t.png", "bottom": "b.png" } }"#,
                &[("t.png", 25), ("b.png", 24)]
            ),
            None
        );
        assert_eq!(
            check("gone", r#"{ "tile": "t.png" }"#, &[]),
            Some(PackError::Missing("t.png".into()))
        );
        assert_eq!(
            check("up", r#"{ "tile": "../ok/t.png" }"#, &[]),
            Some(PackError::FileName("../ok/t.png".into()))
        );
        assert_eq!(
            check("abs", r#"{ "tile": "C:\\Windows\\a.png" }"#, &[]),
            Some(PackError::FileName("C:\\Windows\\a.png".into()))
        );
        assert_eq!(
            check(
                "short",
                r#"{ "tile": "t.png", "shadowHeight": 9 }"#,
                &[("t.png", 25)]
            ),
            Some(PackError::TileHeight {
                file: "t.png".into(),
                actual: 25,
                expected: 34
            })
        );
        assert_eq!(
            check("tall", r#"{ "tile": "t.png", "barHeight": 600 }"#, &[]),
            Some(PackError::Height)
        );
        assert_eq!(
            check("zero", r#"{ "tile": "t.png", "barHeight": 0 }"#, &[]),
            Some(PackError::Height)
        );
        assert!(matches!(
            check("json", r#"{ "tile": "#, &[]),
            Some(PackError::Manifest(_))
        ));
        assert_eq!(
            check("gloss", r#"{ "tile": "t.png" }"#, &[("t.png", 25)]),
            Some(PackError::Reserved)
        );
        let folder = d.join("bare");
        fs::create_dir_all(&folder).expect("folder");
        assert_eq!(
            load(d, "bare").expect("exists").err(),
            Some(PackError::Missing(MANIFEST.into()))
        );
        assert_eq!(load(d, "nowhere"), None);
        assert_eq!(load(d, ".."), None);
    }

    #[test]
    fn checks_images() {
        let png_bytes = |w: u32, h: u32| {
            let dir = tempfile::tempdir().expect("temp dir");
            let path = dir.path().join("x.png");
            png(&path, w, h, [1, 2, 3]);
            fs::read(path).expect("written")
        };
        assert_eq!(check_image("x", &png_bytes(512, 512), None), Ok(()));
        assert_eq!(
            check_image("x", &png_bytes(513, 20), None),
            Err(PackError::Dimensions("x".into()))
        );
        // A JPEG is checked by its header.
        assert_eq!(
            check_image("j", &jpeg_header(64, 25), Some((25, 0))),
            Ok(())
        );
        assert_eq!(
            check_image("j", &jpeg_header(64, 600), None),
            Err(PackError::Dimensions("j".into()))
        );
        // Other formats, also by their contents rather than their names.
        assert_eq!(
            check_image("g.png", b"GIF89a\x01\x00\x01\x00", None),
            Err(PackError::Format("g.png".into()))
        );
        assert_eq!(
            check_image("t.png", b"\x89PNG\r\n\x1a\n", None),
            Err(PackError::Format("t.png".into()))
        );
        // A tile no taller than its band has no bar part.
        assert_eq!(
            check_image("t", &png_bytes(4, 9), Some((10, 9))),
            Err(PackError::TileHeight {
                file: "t".into(),
                actual: 9,
                expected: 10
            })
        );
    }

    #[test]
    fn files_over_1_mib_are_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = pack(dir.path(), "big", r#"{ "tile": "t.png" }"#);
        fs::write(folder.join("t.png"), vec![0u8; 1024 * 1024 + 1]).expect("written");
        assert_eq!(
            load(dir.path(), "big").expect("exists").err(),
            Some(PackError::TooLarge("t.png".into()))
        );
    }

    #[test]
    fn lists_packs_by_name_with_their_problems() {
        let dir = tempfile::tempdir().expect("temp dir");
        let d = dir.path();
        png(
            &pack(d, "Zebra", r#"{ "tile": "t.png" }"#).join("t.png"),
            4,
            25,
            [1, 1, 1],
        );
        pack(d, "apple", r#"{ "tile": "t.png" }"#);
        fs::write(d.join("loose.png"), b"not a folder").expect("written");
        let listed = list(d);
        let ids: Vec<&str> = listed.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["apple", "Zebra"]);
        assert_eq!(listed[0].pack, Err(PackError::Missing("t.png".into())));
        assert!(listed[1].pack.is_ok());
        assert!(list(&d.join("missing")).is_empty());
    }

    #[test]
    fn every_problem_has_a_message() {
        let file = || "t.png".to_owned();
        for e in [
            PackError::Manifest("bad".into()),
            PackError::Reserved,
            PackError::Tile,
            PackError::NoTile,
            PackError::Height,
            PackError::FileName(file()),
            PackError::Missing(file()),
            PackError::TooLarge(file()),
            PackError::Format(file()),
            PackError::Dimensions(file()),
            PackError::TileHeight {
                file: file(),
                actual: 20,
                expected: 34,
            },
        ] {
            let message = e.message();
            assert!(!message.starts_with("skins."), "{e:?}: {message}");
            assert!(!message.contains('{'), "{e:?}: {message}");
        }
    }
}
