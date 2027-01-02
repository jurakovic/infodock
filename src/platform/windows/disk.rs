//! Volumes and their free space (the `disk/<X:\>` and `volumes` topics; INTERNALS.md, Windows
//! data sources): `GetLogicalDriveStringsW`, `GetDriveTypeW`, `GetVolumeInformationW` and
//! `GetDiskFreeSpaceExW`. A drive without a medium (an empty card reader or optical drive)
//! fails quietly: the calls run with critical-error dialogs turned off for the thread. Labels
//! are read only from local drives that answer at once: a network drive whose server is away
//! would block for the SMB timeout, and an optical drive may spin up. Folder listings, folder names
//! and path checks run the same way. Each of these readings passes the drive gate
//! (`drives.rs`), so none starts while Windows removes, locks or dismounts the drive.

use windows::Win32::Foundation::ERROR_NOT_READY;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_SYSTEM, FILE_FLAGS_AND_ATTRIBUTES, GetDiskFreeSpaceExW, GetDriveTypeW,
    GetFileAttributesW, GetLogicalDriveStringsW, GetVolumeInformationW, INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetThreadErrorMode, THREAD_ERROR_MODE,
};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::core::{HSTRING, PCWSTR};

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use super::{drives, from_wide};
use crate::platform::{
    DirItem, DiskSpace, DriveKind, LeftOut, Listed, PathKind, Volume, file_name,
};

/// `GetDriveTypeW` results.
const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

/// Turns off the "insert a disk" dialogs for this thread while it lives.
pub(super) struct QuietErrors(THREAD_ERROR_MODE);

impl QuietErrors {
    pub(super) fn new() -> Self {
        let mut old = THREAD_ERROR_MODE::default();
        // SAFETY: `old` receives the previous mode, restored on drop.
        let _ = unsafe {
            SetThreadErrorMode(
                SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX,
                Some(&mut old),
            )
        };
        Self(old)
    }
}

impl Drop for QuietErrors {
    fn drop(&mut self) {
        // SAFETY: restores the mode `new` replaced.
        let _ = unsafe { SetThreadErrorMode(self.0, None) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The roots of the drives with a letter (`C:\`), from the letters Windows has assigned: no
/// drive is touched.
pub(super) fn roots() -> Vec<String> {
    let mut buffer = [0u16; 512];
    // SAFETY: the buffer is writable; the result is the length used, or more if it is short.
    let length = unsafe { GetLogicalDriveStringsW(Some(&mut buffer)) } as usize;
    if length == 0 || length > buffer.len() {
        return Vec::new();
    }
    buffer[..length]
        .split(|&c| c == 0)
        .filter(|root| !root.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// The kind of drive `root` (`E:\`).
pub(super) fn kind(root: &str) -> DriveKind {
    let path = wide(root);
    // SAFETY: a NUL-terminated root path.
    match unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) } {
        DRIVE_FIXED => DriveKind::Fixed,
        DRIVE_REMOVABLE => DriveKind::Removable,
        DRIVE_CDROM => DriveKind::Optical,
        DRIVE_REMOTE => DriveKind::Network,
        DRIVE_RAMDISK => DriveKind::Ram,
        _ => DriveKind::Other,
    }
}

/// The last list of volumes: a drive Windows is taking is listed from it meanwhile.
static LISTED: Mutex<Vec<Volume>> = Mutex::new(Vec::new());

pub fn volumes() -> Vec<Volume> {
    let _quiet = QuietErrors::new();
    let last = LISTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let volumes: Vec<Volume> = roots()
        .into_iter()
        .filter_map(|root| {
            let Some(_reading) = drives::enter(&root) else {
                // As it was last listed, so the lists do not change while Windows removes it.
                return last.iter().find(|v| v.root == root).cloned();
            };
            Some(volume(root))
        })
        .collect();
    LISTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone_from(&volumes);
    volumes
}

/// What drive `root` is, read from it.
fn volume(root: String) -> Volume {
    let path = wide(&root);
    let kind = kind(&root);
    let local = matches!(
        kind,
        DriveKind::Fixed | DriveKind::Removable | DriveKind::Ram
    );
    let label = if local { label(&path) } else { String::new() };
    let (ejectable, media) = match kind {
        DriveKind::Removable | DriveKind::Optical => {
            (!is_system(&root), super::device::has_media(&root))
        }
        DriveKind::Fixed => (
            !is_system(&root) && super::device::on_removable_bus(&root),
            true,
        ),
        DriveKind::Network | DriveKind::Ram | DriveKind::Other => (false, true),
    };
    Volume {
        root,
        kind,
        label,
        ejectable,
        media,
    }
}

/// The label of the volume at the NUL-terminated `path`; empty if it has none or no medium.
fn label(path: &[u16]) -> String {
    let mut name = [0u16; 261];
    // SAFETY: a NUL-terminated root path and a writable name buffer; the rest is not asked
    // for.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(path.as_ptr()),
            Some(&mut name),
            None,
            None,
            None,
            None,
        )
    }
    .map_or_else(|_| String::new(), |()| from_wide(&name))
}

/// What `path` names, without a dialog for a drive that has no medium; `Missing` while Windows
/// takes its drive.
pub fn path_kind(path: &str) -> PathKind {
    let Some(_reading) = drives::enter(path) else {
        return PathKind::Missing;
    };
    let _quiet = QuietErrors::new();
    match attributes(path) {
        None => PathKind::Missing,
        Some(attributes) if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 => PathKind::Folder,
        Some(_) => PathKind::File,
    }
}

/// The attributes of the file or folder `path`; `None` when they cannot be read.
fn attributes(path: &str) -> Option<u32> {
    let path = wide(path);
    // SAFETY: a NUL-terminated path.
    let attributes = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
    (attributes != INVALID_FILE_ATTRIBUTES).then_some(attributes)
}

/// Whether a folder with `attributes` may have a translated name: Explorer reads a folder's
/// `desktop.ini`, where that is, only if the folder has one of these.
fn may_be_translated(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0
}

/// The entries of folder `path` with their attributes (no "insert a disk" dialogs), named as
/// [`DirItem::name`] says: links to folders (junctions) count as folders. While Windows takes its
/// drive, the drive is not ready.
pub fn list_dir(path: &str) -> Result<Vec<DirItem>, String> {
    use std::os::windows::fs::MetadataExt;
    let Some(_reading) = drives::enter(path) else {
        return Err(std::io::Error::from_raw_os_error(ERROR_NOT_READY.0 as i32).to_string());
    };
    let _quiet = QuietErrors::new();
    let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
    super::com::enter();
    let mut left_out = LeftOut::default();
    Ok(entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // From the directory listing itself: no further call per entry, but one for each
            // extension and each folder that may have a translated name.
            let attributes = entry.metadata().ok()?.file_attributes();
            let has = |attribute: FILE_FLAGS_AND_ATTRIBUTES| attributes & attribute.0 != 0;
            let folder = has(FILE_ATTRIBUTE_DIRECTORY);
            let listed =
                Listed::by_attributes(has(FILE_ATTRIBUTE_HIDDEN), has(FILE_ATTRIBUTE_SYSTEM));
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            Some(DirItem {
                name: if !folder {
                    left_out.shown(&name, || shell_name(&path)).to_owned()
                } else if may_be_translated(attributes) && listed != Listed::Never {
                    // One that is never listed needs no name.
                    shell_name(&path).unwrap_or(name)
                } else {
                    name
                },
                path: path.to_string_lossy().into_owned(),
                folder,
                listed,
            })
        })
        .collect())
}

/// What Explorer calls the folder `path`, as [`list_dir`] names the folders it lists; `None` when
/// there is no such folder, or while Windows takes its drive.
pub fn folder_name(path: &str) -> Option<String> {
    let _reading = drives::enter(path)?;
    let _quiet = QuietErrors::new();
    let attributes = attributes(path).filter(|a| a & FILE_ATTRIBUTE_DIRECTORY.0 != 0)?;
    let shown = if may_be_translated(attributes) {
        super::com::enter();
        // The shell takes only `\` in a path, where the rest of Windows takes `/` too.
        let path: PathBuf = Path::new(path).components().collect();
        shell_name(&path)
    } else {
        None
    };
    Some(shown.unwrap_or_else(|| file_name(path).to_owned()))
}

/// The name Explorer shows for the file or folder `path`.
fn shell_name(path: &Path) -> Option<String> {
    // SAFETY: a valid path string and no bind context; the name the item hands over is freed
    // below.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let shown = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = shown.to_string().ok();
        CoTaskMemFree(Some(shown.as_ptr().cast()));
        name
    }
}

/// The size and free space of drive `root`; `None` when it is absent, or while Windows takes it.
pub fn space(root: &str) -> Option<DiskSpace> {
    let _reading = drives::enter(root)?;
    let _quiet = QuietErrors::new();
    let path = wide(root);
    // SAFETY: a NUL-terminated root path.
    if unsafe { GetDriveTypeW(PCWSTR(path.as_ptr())) } == DRIVE_NO_ROOT_DIR {
        return None;
    }
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: a NUL-terminated root path and two writable counters.
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(path.as_ptr()),
            None,
            Some(&mut total),
            Some(&mut free),
        )
    }
    .ok()?;
    Some(DiskSpace { total, free })
}

/// Whether `root` is the drive Windows runs from (`SystemDrive`), which is never ejected.
pub(super) fn is_system(root: &str) -> bool {
    std::env::var("SystemDrive").is_ok_and(|drive| {
        let drive = drive.trim_end_matches('\\');
        !drive.is_empty() && root.trim_end_matches('\\').eq_ignore_ascii_case(drive)
    })
}

#[cfg(test)]
mod tests {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, SetFileAttributesW};

    use super::*;

    /// Runs on the Windows CI runner (`cargo test -- --ignored`).
    #[test]
    #[ignore = "reads this machine's drives"]
    fn the_system_drive_has_space() {
        let volumes = volumes();
        let system = volumes
            .iter()
            .find(|v| v.kind == DriveKind::Fixed)
            .expect("a fixed drive");
        assert!(system.root.ends_with(":\\"), "{volumes:?}");
        let free = space(&system.root).expect("readable");
        assert!(free.total > 0 && free.free <= free.total, "{free:?}");
        assert!(space("Q:\\").is_none() || volumes.iter().any(|v| v.root == "Q:\\"));
        assert_eq!(path_kind(&system.root), PathKind::Folder);
        assert!(system.media && !system.ejectable, "{system:?}");
    }

    /// Runs on the Windows CI runner (`cargo test -- --ignored`).
    #[test]
    #[ignore = "uses the Windows shell"]
    fn a_folder_is_listed_as_explorer_shows_it() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().expect("a temporary folder");
        let (hidden, system) = (FILE_ATTRIBUTE_HIDDEN.0, FILE_ATTRIBUTE_SYSTEM.0);
        for (name, attributes) in [
            ("Editor.lnk", 0),
            ("Site.URL", 0),
            (".lnk", 0),
            ("data.infodock-test", 0),
            ("notes.txt", 0),
            ("cache", hidden),
            ("marked", system),
            ("desktop.ini", hidden | system),
        ] {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .attributes(attributes)
                .open(dir.path().join(name))
                .expect("a file");
        }
        std::fs::create_dir(dir.path().join("Folder.txt")).expect("a folder");
        let mut listed: Vec<(String, Listed)> = list_dir(&dir.path().to_string_lossy())
            .expect("listed")
            .into_iter()
            .map(|item| (item.name, item.listed))
            .collect();
        listed.sort_by(|a, b| a.0.cmp(&b.0));
        // *File name extensions* in Explorer's View menu; off unless it was turned on.
        let hides = super::super::read_dword(
            windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            windows::core::w!("HideFileExt"),
        ) != Some(0);
        let by_setting = |stem: &str, name: &str| if hides { stem } else { name }.to_owned();
        assert_eq!(
            listed,
            [
                (".lnk".into(), Listed::Always),
                ("Editor".into(), Listed::Always),
                ("Folder.txt".into(), Listed::Always),
                ("Site".into(), Listed::Always),
                ("cache".into(), Listed::WithHidden),
                ("data.infodock-test".into(), Listed::Always),
                (by_setting("desktop", "desktop.ini"), Listed::Never),
                ("marked".into(), Listed::Always),
                (by_setting("notes", "notes.txt"), Listed::Always),
            ]
        );
    }

    /// Runs on the Windows CI runner (`cargo test -- --ignored`).
    #[test]
    #[ignore = "uses the Windows shell"]
    fn a_folder_has_the_name_its_desktop_ini_gives_it() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let (read_only, system) = (FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_SYSTEM);
        for (name, translated, attribute) in [
            ("Accessories", Some("Zubehoer"), read_only),
            ("Games", Some("Spiele"), system),
            ("Music", None, read_only),
            // Neither attribute: Explorer does not look for a `desktop.ini`.
            ("Tools", Some("Werkzeuge"), FILE_ATTRIBUTE_NORMAL),
        ] {
            let folder = dir.path().join(name);
            std::fs::create_dir(&folder).expect("a folder");
            if let Some(translated) = translated {
                let ini = format!("[.ShellClassInfo]\r\nLocalizedResourceName={translated}\r\n");
                std::fs::write(folder.join("desktop.ini"), ini).expect("a file");
            }
            // SAFETY: a valid path string.
            unsafe { SetFileAttributesW(&HSTRING::from(folder.as_path()), attribute) }
                .expect("marked");
        }
        let mut listed = list_dir(&dir.path().to_string_lossy()).expect("listed");
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        let names: Vec<&str> = listed.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["Zubehoer", "Spiele", "Music", "Tools"]);
        for item in &listed {
            // Also where the shell was not asked, it has no other name.
            assert_eq!(shell_name(Path::new(&item.path)).as_ref(), Some(&item.name));
            // Asked about by itself, the folder has the same name, however its path is written.
            for path in [
                item.path.clone(),
                format!("{}\\", item.path),
                item.path.replace('\\', "/"),
            ] {
                assert_eq!(folder_name(&path).as_ref(), Some(&item.name), "{path}");
            }
        }
        let ini = dir.path().join("Accessories").join("desktop.ini");
        assert_eq!(folder_name(&ini.to_string_lossy()), None, "a file");
        let missing = dir.path().join("Missing");
        assert_eq!(folder_name(&missing.to_string_lossy()), None);
    }

    #[test]
    fn path_kinds() {
        let dir = std::env::temp_dir();
        let file = dir.join("infodock-path-kind.txt");
        std::fs::write(&file, b"x").expect("written");
        assert_eq!(path_kind(&file.to_string_lossy()), PathKind::File);
        assert_eq!(path_kind(&dir.to_string_lossy()), PathKind::Folder);
        let _ = std::fs::remove_file(&file);
        assert_eq!(path_kind(&file.to_string_lossy()), PathKind::Missing);
    }
}
