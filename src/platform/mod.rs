//! The OS layer (INTERNALS.md, Platform layer). Everything OS-specific sits behind these traits so
//! other platforms can be added without touching sensors. Windows lives in `windows/`; every other
//! OS gets the portable stub in `stub.rs` (enough to develop and test on Linux).
//!
//! [`Platform`] holds the services every thread shares; the bar thread's window, menus, hint,
//! popup, tray icon and AppBar are reached through [`BarWindow`] and [`AppBar`] from
//! [`start_bar_thread`]; drawing goes through [`Canvas`] and [`TextEngine`]; the locale is
//! plain data (`locale.rs`).

pub mod accessible;
pub mod bitmap;
pub mod canvas;
pub mod drag;
pub mod drives;
pub mod geometry;
pub mod guard;
pub mod keys;
pub mod locale;
pub mod notify;
pub mod recording;
#[cfg(not(windows))]
mod stub;
pub mod text;
pub mod time;
#[cfg(windows)]
mod windows;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use serde::Serialize;

use crate::config::model::{BarMode, DateLocale, Edge, FloatingRect, Material, ZOrder};
pub use accessible::{
    AccessibleAction, AccessibleBar, AccessibleItem, AccessiblePopup, AccessibleRow,
};
pub use bitmap::{Bitmap, ImageError, decode_image, load_image};
pub use canvas::{Brush, Canvas, Color, PointF, RectF, Shape, SizeF};
pub use drag::{DragEvent, DragItem, DropEffect, DropEffects};
pub use geometry::{MonitorInfo, Rect};
pub use locale::Locale;
pub use text::{Font, TextEngine, TextLayout, TextStyle};

/// Which sensors and features exist on this system. Flags turn on as their
/// implementations land.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub appbar: bool,
    pub recycle_bin: bool,
    pub start_menu: bool,
    pub wifi: bool,
    pub battery: bool,
    /// The [`PowerAction`] ids this system offers, in menu order.
    pub power_modes: Vec<String>,
    pub eject: bool,
    pub per_core_cpu: bool,
}

impl Capabilities {
    pub fn has(&self, capability: Capability) -> bool {
        match capability {
            Capability::RecycleBin => self.recycle_bin,
            Capability::StartMenu => self.start_menu,
            Capability::Wifi => self.wifi,
            Capability::Battery => self.battery,
            Capability::Eject => self.eject,
            Capability::PerCoreCpu => self.per_core_cpu,
        }
    }
}

/// A capability a sensor type can require.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    RecycleBin,
    StartMenu,
    Wifi,
    Battery,
    Eject,
    PerCoreCpu,
}

/// The OS appearance settings the bar follows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OsAppearance {
    /// Apps use dark mode.
    pub dark: bool,
    /// "Transparency effects" is on; materials are disabled while it is off.
    pub transparency: bool,
    /// The user's accent color.
    pub accent: Color,
    /// "Animation effects" is on.
    pub animations: bool,
}

impl OsAppearance {
    /// The accent color in channels from the OS; `None` when it has no alpha, as the DWM's
    /// `AccentColor` value can be 0 while Windows has an accent set.
    pub fn accent_from(r: u8, g: u8, b: u8, a: u8) -> Option<Color> {
        (a != 0).then(|| Color::rgba(r, g, b, 1.0))
    }

    /// The accent color in the DWM's `AccentColor` value, `0xAABBGGRR`.
    pub fn accent_from_dwm(value: u32) -> Option<Color> {
        let [r, g, b, a] = value.to_le_bytes();
        Self::accent_from(r, g, b, a)
    }
}

impl Default for OsAppearance {
    fn default() -> Self {
        Self {
            dark: true,
            transparency: true,
            // The Windows default accent.
            accent: Color::rgba(0x00, 0x78, 0xD4, 1.0),
            animations: true,
        }
    }
}

/// Processor times since the system started, in 100 ns units (`GetSystemTimes`); kernel time
/// includes idle time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

/// One reading of the processors (the `cpu` topic).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuReading {
    pub times: CpuTimes,
    /// The busy share of all processors as Task Manager shows it (`% Processor Utility`,
    /// 0–100); `None` on the first reading, which has nothing to compare with, or where the
    /// counter cannot be read.
    pub total: Option<f64>,
    /// The same per logical processor, in processor order; empty where unavailable.
    pub cores: Vec<f64>,
    /// The number of logical processors.
    pub logical: u32,
}

/// Reads the processors. Owned by the sampler thread, so counters are opened once and reused.
pub trait CpuReader: Send {
    /// Why not (the OS's message) if nothing could be read.
    fn read(&mut self) -> Result<CpuReading, String>;
}

/// A page file's size and how much of it is in use, bytes (the `swap` topic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PageFile {
    pub allocated: u64,
    pub used: u64,
}

/// What kind of drive a volume is on (the `volumes` topic).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Optical,
    Network,
    Ram,
    Other,
}

/// A volume with a drive letter (lists of volumes; the `volumes` topic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// `C:\`.
    pub root: String,
    pub kind: DriveKind,
    /// The volume label; empty if it has none or no medium is inserted.
    pub label: String,
    /// It can be ejected: removable and optical drives, and disks on USB, FireWire or SD
    /// buses.
    pub ejectable: bool,
    /// A medium is inserted; always for fixed, network and RAM drives.
    pub media: bool,
}

impl Volume {
    /// A volume of `kind` with a medium, not ejectable unless removable or optical.
    #[cfg(test)]
    pub fn new(root: impl Into<String>, kind: DriveKind, label: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            kind,
            label: label.into(),
            ejectable: matches!(kind, DriveKind::Removable | DriveKind::Optical),
            media: true,
        }
    }
}

/// Why a drive was not ejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EjectError {
    /// A program or service has it open; its name when Windows says.
    InUse(Option<String>),
    /// Not a drive that can be ejected (an internal disk), or not connected.
    NotEjectable,
    /// Something else went wrong.
    Failed(String),
}

/// Words an eject's result as a notification: its title and body.
pub type EjectReport = Box<dyn FnOnce(&Result<(), EjectError>) -> (String, String) + Send>;

/// A volume's size and free space, bytes (the `disk/<X:\>` topic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskSpace {
    pub total: u64,
    pub free: u64,
}

/// A network interface (the `net/<id|auto>` topic).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetInterface {
    /// A stable id: the interface GUID.
    pub id: String,
    /// The connection's name, e.g. `Wi-Fi`.
    pub alias: String,
    /// The adapter, e.g. `Intel(R) Wi-Fi 6E AX211`.
    pub description: String,
    /// Connected (operational).
    pub up: bool,
    /// Bytes received and sent since the interface started.
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    /// Link speeds, bits per second.
    pub link_rx: u64,
    pub link_tx: u64,
}

/// What a path names (a Shortcut is inactive while its target is missing).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    Missing,
    File,
    Folder,
}

/// What [`Platform::shell_icon`] reads.
#[derive(Debug, Clone, PartialEq)]
pub enum ShellIcon {
    Icon(Bitmap),
    /// The shell has none, or the platform has no shell.
    None,
    /// Not read: the OS is removing, locking or dismounting the path's drive. Asked again
    /// later, it may have one.
    Busy,
}

/// A program, document, folder or URI to start, as a sensor click starts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Launch<'a> {
    pub target: &'a str,
    /// Parameters for a program, passed as they are (never interpreted by a shell).
    pub args: &'a str,
    /// The working folder; `None` leaves it to the shell.
    pub dir: Option<&'a str>,
    /// Run as administrator (the `runas` verb), which asks for elevation.
    pub admin: bool,
}

impl<'a> Launch<'a> {
    /// `target` opened as Explorer would, without parameters.
    pub fn open(target: &'a str) -> Self {
        Self {
            target,
            args: "",
            dir: None,
            admin: false,
        }
    }
}

/// What a battery is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryState {
    Charging,
    Discharging,
    /// Full, on AC power.
    Full,
    /// On AC power but held below full, e.g. by a charge limit.
    NotCharging,
    Unknown,
}

/// One battery now (the `battery/<i>` topics).
#[derive(Debug, Clone, PartialEq)]
pub struct BatteryReading {
    /// Its vendor and model as the battery reports them; empty when it says nothing.
    pub name: String,
    /// Its charge, 0–100.
    pub percent: f32,
    pub state: BatteryState,
    /// What the battery estimates from its rate; `None` unless discharging or charging.
    pub time_to_empty: Option<std::time::Duration>,
    pub time_to_full: Option<std::time::Duration>,
}

/// The batteries and the power line (the `battery/<i>` topics).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PowerStatus {
    /// Running on AC power.
    pub ac_online: bool,
    /// In the order the battery driver lists them; one that cannot be read keeps its place,
    /// with the driver's message, so the batteries after it keep theirs.
    pub batteries: Vec<Result<BatteryReading, String>>,
}

/// The Wi-Fi connection now (the `wifi` topic).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WifiStatus {
    /// A wireless interface exists.
    pub available: bool,
    /// Its radio is on (not in airplane mode, not switched off).
    pub radio_on: bool,
    pub connected: bool,
    /// The network name; `None` when not connected, or when Windows withholds it.
    pub ssid: Option<String>,
    /// The signal quality, 0–100.
    pub quality: u32,
    pub rssi_dbm: Option<i32>,
    /// The channel's center frequency, MHz.
    pub frequency_mhz: Option<u32>,
    /// The link rate, Mbit/s.
    pub link_mbps: Option<u32>,
    /// The 802.11 standard, e.g. `802.11ax`.
    pub phy: Option<&'static str>,
    /// Windows needs location access to tell the network name (Windows 11 24H2 and later).
    pub location_denied: bool,
}

impl WifiStatus {
    /// The signal quality (0–100) Windows gives a signal of `rssi` dBm: −100 dBm and below is
    /// 0, −50 dBm and above is 100, linear between.
    pub fn quality_from_rssi(rssi: i32) -> u32 {
        (2 * (rssi + 100)).clamp(0, 100) as u32
    }
}

/// Reads the Wi-Fi connection. Owned by the sampler thread, so the WLAN client stays open
/// (and its notifications registered) while the `wifi` topic has subscribers.
pub trait WifiReader: Send {
    /// Why not (the OS's message) if nothing could be read.
    fn read(&mut self) -> Result<WifiStatus, String>;
}

/// What the Recycle Bin holds on the fixed drives (the `recycle-bin` topic).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecycleBin {
    pub items: u64,
    /// The size of the items, bytes.
    pub bytes: u64,
}

/// An entry of a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirItem {
    /// As the shell shows it: a folder under its translated name, if it has one, a file without
    /// its extension where the shell leaves that out. A file's translated name is not looked for.
    pub name: String,
    pub path: String,
    /// A folder (or a link to one), not a file.
    pub folder: bool,
    pub listed: Listed,
}

/// When the shell lists an entry of a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listed {
    Always,
    /// A hidden entry: when the user asks for hidden ones.
    WithHidden,
    /// The system's own, which the shell keeps from the user even then.
    Never,
}

impl Listed {
    /// By an entry's *hidden* and *system* attributes. The second alone hides nothing: a folder
    /// with an icon of its own has it.
    pub fn by_attributes(hidden: bool, system: bool) -> Self {
        match (hidden, system) {
            (false, _) => Self::Always,
            (true, false) => Self::WithHidden,
            (true, true) => Self::Never,
        }
    }
}

/// Which extensions the shell leaves out of the names it shows, asked once for each: by the
/// user's setting, and always for some, such as those of shortcuts.
#[derive(Debug, Default)]
pub struct LeftOut(HashMap<String, bool>);

impl LeftOut {
    /// The file `name`, without an extension the shell leaves out; `ask` has the shell name this
    /// file, and is called when its extension comes up for the first time. Where the shell gives
    /// no answer, names with it stay whole.
    pub fn shown<'a>(&mut self, name: &'a str, ask: impl FnOnce() -> Option<String>) -> &'a str {
        let stem = without_extension(name);
        let extension = name[stem.len()..].to_lowercase();
        if extension.len() < 2 {
            return name;
        }
        // The shell may show another name altogether (a localized one), so the extension it
        // ends in counts.
        let left_out = *self.0.entry(extension).or_insert_with_key(|extension| {
            ask().is_some_and(|shown| shown == stem || !shown.to_lowercase().ends_with(extension))
        });
        if left_out { stem } else { name }
    }
}

/// Compares names as Explorer sorts them: ignoring case, with runs of digits by their value
/// (`File 2` before `File 10`). The platform-neutral stand-in for `CompareStringEx`.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = chars.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        chars.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (x, y) = (run(&mut a), run(&mut b));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// A file operation into a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOp {
    Copy,
    Move,
    /// Shortcuts (`.lnk`) to the items.
    Link,
}

impl FileOp {
    /// The pointer's effect for this operation.
    pub fn effect(self) -> DropEffect {
        match self {
            Self::Copy => DropEffect::Copy,
            Self::Move => DropEffect::Move,
            Self::Link => DropEffect::Link,
        }
    }
}

/// The last component of a Windows or POSIX path (`C:\Tools\app.exe` → `app.exe`), or the
/// path itself when it has none (`C:\`).
pub fn file_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['\\', '/']);
    match trimmed.rsplit(['\\', '/']).next() {
        Some(name) if !name.is_empty() && !name.ends_with(':') => name,
        _ => path,
    }
}

/// `name` without its extension (`app.exe` → `app`); a leading dot is no extension.
pub fn without_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

/// The root of `path` by its form: `C:\` for `C:\Data`, `\\server\share\` for a UNC path.
pub fn path_root(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Some(format!("{}:\\", path[..1].to_ascii_uppercase()));
    }
    let unc = path.strip_prefix("\\\\")?;
    let mut parts = unc.split('\\').filter(|p| !p.is_empty());
    let (server, share) = (parts.next()?, parts.next()?);
    Some(format!("\\\\{server}\\{share}\\").to_lowercase())
}

/// Whether `path` is the root of a drive or share (`C:\`, `\\server\share`), by its form.
pub fn is_root(path: &str) -> bool {
    let bare = |path: &str| path.trim_end_matches(['\\', '/']).to_lowercase();
    path_root(path).is_some_and(|root| bare(&root) == bare(path))
}

/// `stem` + `ext` in `folder`, numbered (`stem (2).ext`) while that name is taken.
pub fn unique_path(folder: &std::path::Path, stem: &str, ext: &str) -> PathBuf {
    let mut path = folder.join(format!("{stem}{ext}"));
    let mut n = 2;
    while path.exists() && n < 1000 {
        path = folder.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

/// The text of an Internet shortcut (`.url`) to `url`.
fn url_file_text(url: &str) -> String {
    format!("[InternetShortcut]\r\nURL={url}\r\n")
}

/// A folder the shell knows by role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnownFolder {
    /// The user's Start Menu programs (`FOLDERID_Programs`).
    Programs,
    /// The Start Menu programs of all users (`FOLDERID_CommonPrograms`).
    CommonPrograms,
}

/// What the Power sensor does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    SignOut,
    /// The sign-in screen, keeping the session.
    SwitchUser,
    Sleep,
    Hibernate,
    ShutDown,
    Restart,
}

impl PowerAction {
    /// In menu order.
    pub const ALL: [Self; 7] = [
        Self::Lock,
        Self::SignOut,
        Self::SwitchUser,
        Self::Sleep,
        Self::Hibernate,
        Self::ShutDown,
        Self::Restart,
    ];

    /// The id in the config and in [`Capabilities::power_modes`].
    pub fn id(self) -> &'static str {
        match self {
            Self::Lock => "lock",
            Self::SignOut => "signOut",
            Self::SwitchUser => "switchUser",
            Self::Sleep => "sleep",
            Self::Hibernate => "hibernate",
            Self::ShutDown => "shutDown",
            Self::Restart => "restart",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }
}

/// Physical memory (the `memory` topic; `GlobalMemoryStatusEx`), bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemoryStatus {
    pub total: u64,
    pub available: u64,
    /// The share in use as the OS reports it (`dwMemoryLoad`), 0–100.
    pub load: u32,
}

/// This process's own memory, bytes, as Task Manager shows it: the app logs it so a log from
/// real hardware shows what CI's runner cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProcessMemory {
    /// The private working set: Task Manager's *Memory* column, the measure of the budget;
    /// `None` where the OS does not report it (older builds of Windows 10).
    pub private_working_set: Option<u64>,
    /// The whole working set, pages shared with other processes included.
    pub working_set: u64,
    /// The private memory committed (Task Manager's *Commit size*).
    pub commit: u64,
    /// `None` when they could not be counted.
    pub threads: Option<u32>,
}

impl std::fmt::Display for ProcessMemory {
    /// `private working set 12.9 MB, working set 31.0 MB, commit 20.4 MB, 14 threads`, in MB of
    /// 2^20 bytes as Task Manager counts them; what is unknown is left out.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mb = |bytes: u64| bytes as f64 / f64::from(1 << 20);
        if let Some(private) = self.private_working_set {
            write!(f, "private working set {:.1} MB, ", mb(private))?;
        }
        write!(
            f,
            "working set {:.1} MB, commit {:.1} MB",
            mb(self.working_set),
            mb(self.commit)
        )?;
        if let Some(threads) = self.threads {
            write!(f, ", {threads} threads")?;
        }
        Ok(())
    }
}

/// A change to the per-user `Run` entry that starts Infodock at sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutostartChange<'a> {
    /// The user turned autostart on: write the command, and clear the mark with which Task
    /// Manager's Startup apps keeps an entry from starting.
    Enable(&'a str),
    /// The exe moved: write its command, keeping that mark.
    Update(&'a str),
    /// Remove the entry, and its mark.
    Remove,
}

/// Why a reading failed where the platform has no reader for it; the bar runs
/// only on Windows, so no user sees it.
pub const UNSUPPORTED: &str = "not supported on this platform";

/// The OS services every thread shares: readings for the providers and Settings,
/// the shell, power, notifications, sound, autostart and the locale. A method's default is what
/// other OSes get: the stub (`stub.rs`) implements only the four required methods, and Windows
/// overrides every other one except three that are portable (`open`, `volume_of`,
/// `create_url_file`).
///
/// **Calls that may block.** Readings may wait for slow hardware or for a network drive whose
/// server is away (the SMB timeout), so none runs on the bar thread: `cpu_reader`'s reads,
/// `memory`, `page_files`, `net_interface` and the Wi-Fi reader run on the sampler thread;
/// `volumes`, `disk_space`, `path_kind`, `folder_name`, `power_status` and `recycle_bin` on its
/// workers (`providers/worker.rs`), one per key; `list_dir` and `shell_icon` on the bar's workers
/// (the folder browser, `bar/icons.rs`). Settings reads `volumes` (machine defaults when a
/// sensor is added), `net_interfaces` and `font_families` on the main thread. The one accepted
/// exception: a drop onto the bar reads `path_kind` of each dropped item on the bar thread,
/// once per drop (never per drag-over), because the sensors the drop creates depend on it.
/// Actions (`open`, `launch`, `reveal`, `file_operation`, `recycle`,
/// `create_url_file`, `empty_recycle_bin`, `power`, `eject`, `notify`, `play_sound`) return at
/// once and do their work in the background.
///
/// **Absence and failure.** A reading that can fail returns `Result<_, String>` with the OS's
/// message (`memory`, `page_files`, `list_dir`, `power_status`, `recycle_bin`, the CPU and
/// Wi-Fi readers), which the sampler turns into an error sample after three failures in a row.
/// `disk_space`, `volumes`, `net_interface`, `net_interfaces` and `path_kind` fold a failure into
/// absence (`None`, an empty list, [`PathKind::Missing`]), which sensors
/// show as missing or "n/a"; so do `folder_name`, where they keep the name they have, and
/// `process_memory`, which only the log reads. Typed errors ([`EjectError`], [`ImageError`]) are
/// for callers that act on the reason.
pub trait Platform: Send + Sync {
    fn capabilities(&self) -> Capabilities;
    /// The capabilities if they are known already, without waiting for a probe still running:
    /// the bar's first frame does not wait for it.
    fn probed_capabilities(&self) -> Option<Capabilities> {
        Some(self.capabilities())
    }
    /// All active monitors, physical pixels.
    fn monitors(&self) -> Vec<MonitorInfo>;
    fn appearance(&self) -> OsAppearance;
    /// The time since the system started (the `uptime` topic).
    fn uptime(&self) -> std::time::Duration;
    /// The installed font families, sorted by name (lists of fonts); none where
    /// the platform cannot list them.
    fn font_families(&self) -> Vec<String> {
        Vec::new()
    }
    /// The number of logical processors, e.g. for the CPU dual graph's series.
    fn logical_processors(&self) -> u32 {
        std::thread::available_parallelism().map_or(1, |n| n.get() as u32)
    }
    /// A reader of the processors' load, for the `cpu` topic; `None` where there is none.
    fn cpu_reader(&self) -> Option<Box<dyn CpuReader>> {
        None
    }
    /// Physical memory now, for the `memory` topic; why not (the OS's message) when it cannot
    /// be read.
    fn memory(&self) -> Result<MemoryStatus, String> {
        Err(UNSUPPORTED.into())
    }
    /// The page files now, for the `swap` topic: empty when there is none; why not when they
    /// cannot be read.
    fn page_files(&self) -> Result<Vec<PageFile>, String> {
        Err(UNSUPPORTED.into())
    }
    /// The volumes with drive letters, in letter order. A drive the OS is removing, locking or
    /// dismounting is listed as it was last listed.
    fn volumes(&self) -> Vec<Volume> {
        Vec::new()
    }
    /// The size and free space of the volume at `root` (`C:\`), for the `disk/<X:\>` topic;
    /// `None` when there is none (no such drive, no medium inserted), and while the OS removes,
    /// locks or dismounts the drive.
    fn disk_space(&self, root: &str) -> Option<DiskSpace> {
        let _ = root;
        None
    }
    /// The network connections users know (no loopback or filter drivers), by name (Settings'
    /// lists of network adapters).
    fn net_interfaces(&self) -> Vec<NetInterface> {
        Vec::new()
    }
    /// The interface `id` now, or with `None` the one carrying the default route
    /// (Automatic), for the `net/<id|auto>` topic; `None` when there is none.
    fn net_interface(&self, id: Option<&str>) -> Option<NetInterface> {
        let _ = id;
        None
    }
    /// The local wall-clock time; UTC where the platform does not know the time zone.
    fn local_time(&self) -> time::LocalTime {
        utc_ago(std::time::Duration::ZERO)
    }
    /// The local wall-clock time it was `ago` ago, in the present time zone with its clock changes:
    /// the current time less `ago` is off by the hour the clock skipped or repeated since for
    /// daylight saving time. UTC where the platform does not know the time zone.
    fn local_time_ago(&self, ago: std::time::Duration) -> time::LocalTime {
        utc_ago(ago)
    }
    /// Opens `target` as Explorer would, for sensor clicks: a program such as
    /// `taskmgr.exe`, a file or folder, or a URI such as `ms-settings:dateandtime`. It runs in
    /// the background; failures are logged (and the shell may explain them).
    fn open(&self, target: &str) {
        self.launch(&Launch::open(target));
    }
    /// Starts a program, document, folder or URI with parameters, a working folder and
    /// optionally elevated, in the background like [`Platform::open`].
    fn launch(&self, launch: &Launch) {
        tracing::info!("starting {launch:?} is not supported on this platform");
    }
    /// What `path` names now; [`PathKind::Missing`] also when it cannot be read, and while the
    /// OS removes, locks or dismounts its drive. It may wait for a network server, so it runs
    /// off the bar thread (the `path/<path>` topic), except once per drop onto the bar (see the
    /// trait's doc).
    fn path_kind(&self, path: &str) -> PathKind {
        match std::fs::metadata(path) {
            Ok(m) if m.is_dir() => PathKind::Folder,
            Ok(_) => PathKind::File,
            Err(_) => PathKind::Missing,
        }
    }
    /// The entries of folder `path`, unsorted, named as [`DirItem::name`] says; why not when it
    /// cannot be read, as while the OS removes, locks or dismounts its drive. It may wait for a
    /// network server, so it runs off the bar thread.
    fn list_dir(&self, path: &str) -> Result<Vec<DirItem>, String> {
        let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
        Ok(entries
            .filter_map(Result::ok)
            .map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                DirItem {
                    folder: path.is_dir(),
                    listed: Listed::by_attributes(name.starts_with('.'), false),
                    path: path.to_string_lossy().into_owned(),
                    name,
                }
            })
            .collect())
    }
    /// What the shell calls the folder `path`, as [`DirItem::name`] says; `None` when it cannot be
    /// read, as while the OS removes, locks or dismounts its drive. Not for the root of a drive or
    /// share, which the shell describes (`Local Disk (C:)`) rather than names. It may wait for a
    /// network server, so it runs off the bar thread (the `folder-name/<path>` topic).
    fn folder_name(&self, path: &str) -> Option<String> {
        (self.path_kind(path) == PathKind::Folder).then(|| file_name(path).to_owned())
    }
    /// Compares two names as the shell sorts them.
    fn compare_names(&self, a: &str, b: &str) -> std::cmp::Ordering {
        natural_cmp(a, b)
    }
    /// Where the shell keeps `folder`; `None` where there is no such folder.
    fn known_folder(&self, folder: KnownFolder) -> Option<String> {
        let _ = folder;
        None
    }
    /// The volume `path` lies on (`C:\`, `\\server\share\`), to choose between moving and
    /// copying a drop; `None` where it cannot tell. By the path's form, so a drag
    /// touches no drive: a volume mounted in a folder counts as the one holding the folder.
    fn volume_of(&self, path: &str) -> Option<String> {
        path_root(path)
    }
    /// Copies or moves `paths` into `folder`, or makes shortcuts (`.lnk`) to them there, in the
    /// background with the shell's progress and conflict dialogs; then calls
    /// `done`, whatever happened.
    fn file_operation(
        &self,
        op: FileOp,
        paths: Vec<String>,
        folder: String,
        done: Box<dyn FnOnce() + Send>,
    ) {
        tracing::info!("{op:?} {paths:?} into {folder} is not supported on this platform");
        done();
    }
    /// Moves `paths` to the Recycle Bin in the background, asking as the OS settings say;
    /// then calls `done`, whatever happened.
    fn recycle(&self, paths: Vec<String>, done: Box<dyn FnOnce() + Send>) {
        tracing::info!("recycling {paths:?} is not supported on this platform");
        done();
    }
    /// Writes an Internet shortcut to `url` into `folder` as `stem.url` (numbered if that name
    /// is taken), in the background; failures are logged.
    fn create_url_file(&self, folder: &str, stem: &str, url: &str) {
        let (folder, stem, url) = (PathBuf::from(folder), stem.to_owned(), url.to_owned());
        let spawned = std::thread::Builder::new()
            .name("url-file".into())
            .spawn(move || {
                let path = unique_path(&folder, &stem, ".url");
                if let Err(e) = std::fs::write(&path, url_file_text(&url)) {
                    tracing::warn!("could not write {}: {e}", path.display());
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("could not start writing a link file: {e}");
        }
    }
    /// Shows `path` selected in its folder in Explorer, in the background.
    fn reveal(&self, path: &str) {
        tracing::info!("revealing {path:?} is not supported on this platform");
    }
    /// The shell's icon for a file, folder or drive, `px` physical px square (a `.lnk` shows
    /// its target's icon); [`ShellIcon::None`] where it has none or the platform has no shell,
    /// [`ShellIcon::Busy`] while the OS removes, locks or dismounts its drive. It may be slow,
    /// so the bar asks for it on a worker thread.
    fn shell_icon(&self, path: &str, px: u32) -> ShellIcon {
        let _ = (path, px);
        ShellIcon::None
    }
    /// The batteries and whether the computer runs on AC power, for the `battery/<i>` topics
    /// and Settings' battery lists; why not (the OS's message) when it cannot be read.
    /// Batteries can be slow to answer, so it is read off the sampler thread.
    fn power_status(&self) -> Result<PowerStatus, String> {
        Err(UNSUPPORTED.into())
    }
    /// A reader of the Wi-Fi connection for the `wifi` topic; `changed` is called from another
    /// thread when Windows reports a connection, a disconnection or a radio change.
    /// `None` where there is no WLAN.
    fn wifi_reader(&self, changed: Box<dyn Fn() + Send + Sync>) -> Option<Box<dyn WifiReader>> {
        let _ = changed;
        None
    }
    /// What the Recycle Bin holds on the fixed drives, for the `recycle-bin` topic: a drive
    /// whose bin cannot be read, or that the OS is removing, is left out; why not (the shell's
    /// message) when no bin can be read. It may take a while with many items, so it is read off
    /// the sampler thread.
    fn recycle_bin(&self) -> Result<RecycleBin, String> {
        Err(UNSUPPORTED.into())
    }
    /// Empties the Recycle Bin in the background, with the OS confirmation, progress and
    /// sound, then calls `done`, whether it was emptied or not.
    fn empty_recycle_bin(&self, done: Box<dyn FnOnce() + Send>) {
        tracing::info!("emptying the Recycle Bin is not supported on this platform");
        done();
    }
    /// Locks, signs out, switches user, sleeps, hibernates, shuts down or restarts,
    /// in the background; `force` closes apps without asking (sign out, shut down,
    /// restart). Failures are logged.
    fn power(&self, action: PowerAction, force: bool) {
        tracing::info!("{action:?} (force: {force}) is not supported on this platform");
    }
    /// Ejects drive `root` (`E:\`) in the background and shows the notification
    /// `report` makes of the result.
    fn eject(&self, root: &str, report: EjectReport) {
        tracing::info!("ejecting {root} is not supported on this platform");
        let (title, body) = report(&Err(EjectError::NotEjectable));
        self.notify(&title, &body);
    }
    /// Shows a notification from Infodock: a toast with `title` (e.g. the
    /// sensor's) and `body`, in the background; failures are logged.
    fn notify(&self, title: &str, body: &str) {
        tracing::info!("notification: {title}: {body}");
    }
    /// Plays a WAV sound in the background, e.g. the Time sensor's chime.
    fn play_sound(&self, wav: &'static [u8]) {
        let _ = wav;
    }
    /// The command of the per-user `Run` entry `name`, as written; `None` without
    /// one, or where nothing starts at sign-in.
    fn autostart(&self, name: &str) -> Option<String> {
        let _ = name;
        None
    }
    /// Changes the `Run` entry `name`; the error is the OS's message. Does nothing where
    /// nothing starts at sign-in.
    fn set_autostart(&self, name: &str, change: &AutostartChange) -> Result<(), String> {
        let _ = (name, change);
        Ok(())
    }
    /// `bytes` in the Windows code page `code_page`, or the system's ANSI code page with `None`
    /// (the legacy import); `None` where the platform cannot convert them.
    fn decode_code_page(&self, bytes: &[u8], code_page: Option<u32>) -> Option<String> {
        let _ = (bytes, code_page);
        None
    }
    /// This process's memory now, for the log; `None` where it cannot be read.
    /// It counts the system's processes once, a few milliseconds.
    fn process_memory(&self) -> Option<ProcessMemory> {
        None
    }
    /// The locale for dates and numbers: the OS regional format for `System`, the
    /// UI language's for `Ui`. English (United States) where the platform cannot tell.
    fn locale(&self, which: DateLocale) -> Locale {
        let _ = which;
        Locale::en_us()
    }
}

/// Where and how the bar should sit, derived from the settings.
#[derive(Debug, Clone, PartialEq)]
pub struct DockRequest {
    pub visible: bool,
    pub edge: Edge,
    pub mode: BarMode,
    /// `"primary"` or a [`MonitorInfo::key`].
    pub monitor: String,
    /// Logical px.
    pub height: u32,
    pub reserve_space: bool,
    pub z_order: ZOrder,
    pub hide_on_fullscreen: bool,
    /// Stays visible over the desktop that Show desktop or Peek shows.
    pub over_desktop: bool,
    /// Where a floating bar is; `None` until it was moved or sized.
    pub floating: Option<FloatingRect>,
}

/// The bar's geometry after placement.
#[derive(Debug, Clone, PartialEq)]
pub struct BarGeometry {
    /// Physical pixels.
    pub rect: Rect,
    pub edge: Edge,
    pub monitor: MonitorInfo,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppBarEvent {
    Placed(BarGeometry),
    /// A full-screen app opened (`true`) or closed on the bar's monitor.
    Fullscreen(bool),
}

/// Receives AppBar events on the bar thread. Platform-internal: the bar window forwards them to
/// the handler as [`UiEvent`]s.
pub(crate) type AppBarSink = Box<dyn Fn(AppBarEvent) + Send + Sync>;

/// Docks the bar window and reserves screen space. Implementations are thread-safe;
/// changes are applied asynchronously on the window's UI thread.
pub trait AppBar: Send + Sync {
    /// Applies a new placement. Repeating the current request is cheap.
    fn configure(&self, request: DockRequest);
    /// Brings the bar to the front and focuses it. With z-order `bottom` it stays in front until
    /// it loses focus.
    fn raise(&self);
    /// Releases the reserved screen space. Safe to call repeatedly and from the panic hook.
    fn release(&self);
}

#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    #[error("{0}")]
    Os(String),
}

/// The UTC time it was `ago` ago; 1970-01-01 for any time before that.
fn utc_ago(ago: std::time::Duration) -> time::LocalTime {
    let then = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .saturating_sub(ago);
    time::LocalTime::from_unix(
        i64::try_from(then.as_secs()).unwrap_or(0),
        then.subsec_millis() as u16,
    )
}

/// The platform for this OS.
pub fn current() -> Arc<dyn Platform> {
    #[cfg(windows)]
    return Arc::new(windows::WindowsPlatform);
    #[cfg(not(windows))]
    return Arc::new(stub::StubPlatform);
}

// ---------------------------------------------------------------------------------------------
// Drawing: text and images
// ---------------------------------------------------------------------------------------------

/// While it lives, Settings hears of the hotkey combinations other apps hold: such
/// a combination goes to its app and never reaches the window, so recording would wait for keys
/// that never come. Dropping it ends the watch.
pub struct HotkeyWatch {
    #[cfg(windows)]
    _watch: windows::hotkeys::Watch,
}

/// Watches the keyboard while a hotkey is recorded: `taken` hears of each combination someone
/// holds, which is kept from them meanwhile. It is called on the watch's own thread. `None`
/// where nothing needs watching or the keyboard cannot be watched.
pub fn watch_taken_hotkeys(taken: Box<dyn Fn(keys::KeyCombo) + Send>) -> Option<HotkeyWatch> {
    #[cfg(windows)]
    return windows::hotkeys::watch(taken).map(|watch| HotkeyWatch { _watch: watch });
    #[cfg(not(windows))]
    {
        let _ = taken;
        None
    }
}

/// The text engine for this thread's windows: DirectWrite on Windows, fixed metrics elsewhere.
pub fn text_engine() -> Rc<dyn TextEngine> {
    #[cfg(windows)]
    match windows::text::DirectWrite::new() {
        Ok(engine) => return Rc::new(engine),
        Err(e) => tracing::error!("text rendering is unavailable: {e}"),
    }
    Rc::new(recording::FixedMetrics)
}

/// Decodes a raster image (everything but SVG); see [`decode_image`].
fn decode_raster(
    bytes: &[u8],
    format: bitmap::ImageFormat,
    height: Option<u32>,
) -> Result<Bitmap, ImageError> {
    #[cfg(windows)]
    return windows::image::decode(bytes, format, height);
    #[cfg(not(windows))]
    {
        let _ = (bytes, format, height);
        Err(ImageError::Unsupported)
    }
}

/// A native window that dialogs are modal to: the Settings window's `HWND` on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerWindow(isize);

impl OwnerWindow {
    /// The native window behind `window`; `None` where dialogs have no owner (other OSes).
    pub fn of(window: &dyn raw_window_handle::HasWindowHandle) -> Option<Self> {
        #[cfg(windows)]
        return match window.window_handle().ok()?.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(handle) => Some(Self(handle.hwnd.get())),
            _ => None,
        };
        #[cfg(not(windows))]
        {
            let _ = window;
            None
        }
    }

    #[cfg(windows)]
    fn hwnd(self) -> ::windows::Win32::Foundation::HWND {
        ::windows::Win32::Foundation::HWND(self.0 as *mut std::ffi::c_void)
    }
}

/// What a file or folder picker asks for (`IFileOpenDialog` on Windows).
pub struct PathRequest<'a> {
    pub title: &'a str,
    /// Pick a folder instead of a file.
    pub folder: bool,
    /// The file types offered first, e.g. `["png", "jpg"]`, under `types_name`; "All files"
    /// (`all_files`) is always offered too.
    pub extensions: &'a [&'a str],
    pub types_name: &'a str,
    pub all_files: &'a str,
}

/// Shows the OS file or folder picker, modal to the native window `owner`, on the calling
/// thread. `None` if the user canceled, or where there is no picker.
pub fn pick_path(owner: Option<OwnerWindow>, request: &PathRequest) -> Option<String> {
    #[cfg(windows)]
    return windows::shell::pick_path(owner, request);
    #[cfg(not(windows))]
    {
        let _ = (owner, request);
        None
    }
}

/// What the save picker asks for (`IFileSaveDialog` on Windows).
pub struct SaveRequest<'a> {
    pub title: &'a str,
    /// The file name suggested, without its extension.
    pub file_name: &'a str,
    /// The file types offered, each its name and extension (e.g. `infodock.json`); the first is
    /// chosen at first, and its extension is added to a name typed without one.
    pub types: &'a [(&'a str, &'a str)],
}

/// Shows the OS save picker, modal to the native window `owner`, on the calling thread: the
/// chosen path and the index of the chosen file type. `None` if the user canceled, or where
/// there is no picker.
pub fn save_path(owner: Option<OwnerWindow>, request: &SaveRequest) -> Option<(String, usize)> {
    #[cfg(windows)]
    return windows::shell::save_path(owner, request);
    #[cfg(not(windows))]
    {
        let _ = (owner, request);
        None
    }
}

/// A question answered with one of `choices` or Cancel.
pub struct Choice<'a> {
    pub question: &'a str,
    /// Shown under the question; may be empty.
    pub detail: &'a str,
    /// The first is the default.
    pub choices: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Warning,
    Error,
}

/// A message with OK.
pub struct Message<'a> {
    pub kind: MessageKind,
    pub text: &'a str,
    /// Shown under the text; may be empty.
    pub detail: &'a str,
}

/// The native dialogs, for flows that ask in steps (an import: the file, then Replace or
/// Merge, then the report). Tests answer with a script.
pub trait Dialogs {
    /// The file or folder picker; see [`pick_path`].
    fn open_path(&self, request: &PathRequest) -> Option<String>;
    /// The save picker; see [`save_path`].
    fn save_path(&self, request: &SaveRequest) -> Option<(String, usize)>;
    /// The index of the chosen answer; `None` for Cancel, or where there are no dialogs.
    fn choose(&self, choice: &Choice) -> Option<usize>;
    fn show_message(&self, message: &Message);
    /// The OS color picker, opened on `initial`: the color chosen, `None` for Cancel or where
    /// there is no picker.
    fn pick_color(&self, initial: Color) -> Option<Color> {
        let _ = initial;
        None
    }
}

/// The OS dialogs (`TaskDialogIndirect`, the pickers), modal to the native window `owner`, on
/// the calling thread, each running its own modal loop. Without them (other OSes), nothing is
/// asked and every question is canceled.
pub struct NativeDialogs {
    pub owner: Option<OwnerWindow>,
}

impl Dialogs for NativeDialogs {
    fn open_path(&self, request: &PathRequest) -> Option<String> {
        pick_path(self.owner, request)
    }

    fn save_path(&self, request: &SaveRequest) -> Option<(String, usize)> {
        save_path(self.owner, request)
    }

    fn pick_color(&self, initial: Color) -> Option<Color> {
        #[cfg(windows)]
        return windows::dialog::pick_color(self.owner.map(OwnerWindow::hwnd), initial);
        #[cfg(not(windows))]
        {
            let _ = initial;
            None
        }
    }

    fn choose(&self, choice: &Choice) -> Option<usize> {
        #[cfg(windows)]
        return windows::dialog::choose(
            self.owner.map(OwnerWindow::hwnd),
            &crate::i18n::t("app.name"),
            choice,
        );
        #[cfg(not(windows))]
        {
            let _ = choice;
            None
        }
    }

    fn show_message(&self, message: &Message) {
        #[cfg(windows)]
        windows::dialog::message(
            self.owner.map(OwnerWindow::hwnd),
            &crate::i18n::t("app.name"),
            message,
        );
        #[cfg(not(windows))]
        tracing::info!("message: {} {}", message.text, message.detail);
    }
}

/// Renders `width`×`height` physical px at `scale` with the bar's renderer, e.g. for previews
/// and the screenshots CI publishes. Windows only for now.
pub fn render_offscreen(
    width: u32,
    height: u32,
    scale: f32,
    paint: &mut dyn FnMut(&mut dyn Canvas),
) -> Result<Bitmap, PlatformError> {
    #[cfg(windows)]
    return windows::render::render_offscreen(width, height, scale, paint);
    #[cfg(not(windows))]
    {
        let _ = (width, height, scale, paint);
        Err(PlatformError::Os("no renderer on this OS".into()))
    }
}

/// A renderer kept across frames, for the budget tests.
#[cfg(all(windows, test))]
pub use windows::render::FrameRenderer;

// ---------------------------------------------------------------------------------------------
// The bar thread
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// App start-up: data folders and the single-instance lock
// ---------------------------------------------------------------------------------------------

/// Where the app keeps its files.
#[derive(Debug, Clone, PartialEq)]
pub struct AppDirs {
    /// Config and skin packs: `%APPDATA%\<identifier>` on Windows.
    pub config: PathBuf,
    /// Log files: `%LOCALAPPDATA%\<identifier>\logs` on Windows.
    pub logs: PathBuf,
}

impl AppDirs {
    /// Skin packs, one folder each.
    pub fn skins(&self) -> PathBuf {
        self.config.join("skins")
    }
}

/// The per-user folders for the app with this identifier.
pub fn app_dirs(identifier: &str) -> AppDirs {
    #[cfg(windows)]
    return windows::instance::app_dirs(identifier);
    #[cfg(not(windows))]
    return stub::app_dirs(identifier);
}

/// Held for the app's lifetime; dropping it lets another instance start.
pub struct InstanceGuard(#[allow(dead_code)] Box<dyn Send>);

impl InstanceGuard {
    fn new(inner: impl Send + 'static) -> Self {
        Self(Box::new(inner))
    }
}

/// The result of claiming the single-instance lock.
pub enum Instance {
    /// This is the only instance.
    Primary(InstanceGuard),
    /// Another instance runs already; ask it to show itself with [`activate_running_instance`].
    Secondary,
}

/// Claims the per-user single-instance lock. If the lock cannot be created, this instance runs
/// as the primary one.
pub fn single_instance(identifier: &str) -> Instance {
    #[cfg(windows)]
    return windows::instance::single_instance(identifier);
    #[cfg(not(windows))]
    return stub::single_instance(identifier);
}

/// Makes this process the app `identifier` for the OS (taskbar grouping,
/// notifications), named `display_name` in notifications.
pub fn register_app_id(identifier: &str, display_name: &str) {
    #[cfg(windows)]
    windows::toast::register(identifier, display_name);
    #[cfg(not(windows))]
    let _ = (identifier, display_name);
}

/// Makes a `WM_CLOSE` posted to any of this thread's windows, as `taskkill` posts one, a request
/// to quit, handed to the bar window once it exists. Call on the main thread; the bar and drives
/// threads do it for theirs.
pub fn watch_close_requests() {
    #[cfg(windows)]
    windows::close::watch_for_bar();
}

/// Asks the running instance to show the bar and open Settings. Waits up to a few
/// seconds for its bar window to exist.
pub fn activate_running_instance() {
    #[cfg(windows)]
    windows::instance::activate_running_instance();
}

/// Events for the bar logic, delivered on the bar thread.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEvent {
    /// The bar window exists; sent once before any other event.
    Started,
    /// Work was queued for the bar thread ([`UiWaker::wake`]).
    Wake,
    /// The bar was placed or moved.
    Placed(BarGeometry),
    /// A full-screen app opened (`true`) or closed on the bar's monitor.
    Fullscreen(bool),
    /// Light/dark mode, accent color or transparency effects may have changed.
    AppearanceChanged,
    /// The system time or time zone changed (`WM_TIMECHANGE`).
    TimeChanged,
    /// The OS regional format changed (`WM_SETTINGCHANGE` "intl").
    LocaleChanged,
    /// The system resumed from sleep or hibernation.
    Resumed,
    /// A drive arrived or went: a disk plugged in or removed, a disc inserted or ejected, a
    /// network drive mapped or disconnected.
    DevicesChanged,
    /// The power line or a battery's charge changed.
    PowerChanged,
    /// A second launch asked this instance to show itself.
    Activate,
    /// The tray icon was clicked or selected with the keyboard.
    TrayClick,
    /// The tray icon's menu was requested (right click, menu key).
    TrayMenu,
    /// A timer set with [`BarWindow::set_timer`] is due.
    Timer(TimerId),
    /// The pointer moved over the window (or anywhere while captured); logical px from the
    /// window's top-left corner.
    PointerMove(PointF),
    /// The pointer left the window.
    PointerLeave,
    PointerDown {
        button: PointerButton,
        at: PointF,
        modifiers: Modifiers,
    },
    PointerUp {
        button: PointerButton,
        at: PointF,
        modifiers: Modifiers,
    },
    /// Another window took the pointer capture.
    CaptureLost,
    /// Input in the popup window.
    Popup(PopupInput),
    /// The popup window lost the activation: another window was clicked or activated, or it
    /// was asked to close (Alt+F4). It is hidden already.
    PopupDeactivated,
    /// A key pressed while the bar window has the keyboard focus.
    Key { key: Key, modifiers: Modifiers },
    /// A screen reader asks something of a sensor or the popup through UI Automation.
    Accessible(AccessibleAction),
    /// The bar window got the keyboard focus.
    FocusGained,
    /// The bar window lost the keyboard focus; `within_app`: to another window of this app on
    /// the bar thread (its popup, a confirmation), so it may come back.
    FocusLost { within_app: bool },
}

/// A key the popup window or the focused bar passes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Tab,
    Space,
    /// The context-menu key.
    Menu,
    F10,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Escape,
    Backspace,
    Home,
    End,
    PageUp,
    PageDown,
}

/// Input in the popup window, logical px from its top-left corner.
#[derive(Debug, Clone, PartialEq)]
pub enum PopupInput {
    PointerMove(PointF),
    PointerLeave,
    PointerDown {
        button: PointerButton,
        at: PointF,
        modifiers: Modifiers,
    },
    PointerUp {
        button: PointerButton,
        at: PointF,
        modifiers: Modifiers,
    },
    /// The wheel turned by `lines` text lines (the system's lines per notch; positive scrolls
    /// toward the top), with the pointer at `at`.
    Wheel {
        lines: f32,
        at: PointF,
    },
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    /// A character typed, e.g. for jumping to a name (never a control character).
    Char(char),
    /// Another window took the pointer capture the popup asked for.
    CaptureLost,
}

/// The pointer's shape over the popup window, or the bar's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupCursor {
    #[default]
    Arrow,
    /// Over a grip that changes the width.
    ResizeWidth,
    /// Over a grip that changes the height.
    ResizeHeight,
    /// Over a bar sensor a click reaches.
    Hand,
}

/// The bar logic's timers; each runs independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerId {
    /// The sensors' earliest wake-up.
    Wake,
    /// The hint's show or hide delay.
    Hint,
    /// Polls Esc while a reorder drag runs.
    Drag,
    /// The next frame of a bar animation.
    Frame,
    /// The open popup's next wake-up: an animation frame, or work it waits for.
    Popup,
    /// Checks whether the capability probe has answered, so the sensors that need one join.
    Probe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerButton {
    Left,
    Right,
    Middle,
}

/// Modifier keys held during an input event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
}

/// An entry of a native menu: the tray menu, and the bar's and the sensors' context menus.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry {
    Item {
        id: u32,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        entries: Vec<MenuEntry>,
    },
}

impl MenuEntry {
    pub fn item(id: u32, label: impl Into<String>) -> Self {
        Self::Item {
            id,
            label: label.into(),
            checked: false,
            enabled: true,
        }
    }

    pub fn check(id: u32, label: impl Into<String>, checked: bool) -> Self {
        Self::Item {
            id,
            label: label.into(),
            checked,
            enabled: true,
        }
    }

    /// The same item, grayed out unless `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        if let Self::Item { enabled: e, .. } = &mut self {
            *e = enabled;
        }
        self
    }

    pub fn submenu(label: impl Into<String>, entries: Vec<MenuEntry>) -> Self {
        Self::Submenu {
            label: label.into(),
            entries,
        }
    }
}

/// The bar logic. Called by the native bar window, always on the bar thread.
pub trait BarHandler {
    fn on_event(&mut self, window: &dyn BarWindow, event: UiEvent);
    /// A drag from another app over the bar; returns what dropping would do, or on
    /// [`DragEvent::Drop`] what it did.
    fn on_drag(&mut self, window: &dyn BarWindow, event: DragEvent) -> DropEffect {
        let _ = (window, event);
        DropEffect::None
    }
    /// Draws the bar into a cleared canvas of `size` logical px.
    fn paint(&mut self, canvas: &mut dyn Canvas, size: SizeF);
    /// The skin's shadow band or the bar's shadow to show beside the bar,
    /// asked after each frame.
    fn band(&self) -> Option<Band> {
        None
    }
    /// The bar as screen readers see it, asked after each frame once a UI
    /// Automation client asked for the bar.
    fn accessible(&self) -> AccessibleBar {
        AccessibleBar::default()
    }
}

/// A skin's shadow band or the bar's shadow: a transparent shadow as
/// wide as the bar, beside it on the side facing the screen center. The platform shows it in a
/// click-through window of its own that follows the bar's window, outside the reserved work
/// area.
#[derive(Debug, Clone, PartialEq)]
pub struct Band {
    /// Physical px; its rows nearest the bar are the darkest.
    pub bitmap: Bitmap,
    /// Above the bar (one at the bottom of the screen), or below it.
    pub above: bool,
}

impl Band {
    /// The same band: the same pixels on the same side. Cheap, for checking every frame.
    pub fn same(&self, other: &Self) -> bool {
        self.above == other.above
            && Arc::ptr_eq(self.bitmap.shared_pixels(), other.bitmap.shared_pixels())
    }
}

/// The native bar window as the bar logic sees it (bar thread only).
pub trait BarWindow {
    /// Schedules a repaint.
    fn invalidate(&self);
    /// Applies a window material; [`Material::None`] removes it. `dark`: the bar's background
    /// is dark, so a material that has a light and a dark look (Mica) takes the dark one.
    fn set_material(&self, material: Material, dark: bool);
    /// Shows the notification-area icon with this tooltip, or removes it with `None`.
    fn set_tray_icon(&self, tooltip: Option<&str>);
    /// Shows a menu and returns the chosen item's id: at the pointer, or beside `near`
    /// (physical screen px, e.g. the focused sensor) without covering it. Runs the menu's modal
    /// loop; events that arrive meanwhile are delivered after the current handler call.
    fn show_menu(&self, entries: &[MenuEntry], near: Option<Rect>) -> Option<u32>;
    /// Delivers [`UiEvent::Timer`] once after `delay` (it may come a few ms early), replacing the
    /// previous timer with this id; `None` cancels it.
    fn set_timer(&self, id: TimerId, delay: Option<std::time::Duration>);
    /// Shows the hint window at `rect` (physical screen px) with what `paint` draws
    /// at `scale`: fading in over `fade` when it was hidden (zero: there at once), updated in
    /// place when it was shown. `name` is its title, which screen readers read.
    fn show_hint(
        &self,
        rect: Rect,
        scale: f32,
        name: &str,
        fade: std::time::Duration,
        paint: &mut dyn FnMut(&mut dyn Canvas),
    );
    fn hide_hint(&self);
    /// Shows the popup window at `rect` (physical screen px) with what `paint`
    /// draws at `scale` and gives it the keyboard focus: fading in over `fade` when it was
    /// hidden (zero: there at once), updated in place (and moved) when it was shown. Its input
    /// arrives as [`UiEvent::Popup`]. `name` is its title, which screen readers read;
    /// `describe` says what they list in it, asked once a UI Automation client asked for the
    /// popup window.
    fn show_popup(
        &self,
        rect: Rect,
        scale: f32,
        name: &str,
        fade: std::time::Duration,
        paint: &mut dyn FnMut(&mut dyn Canvas),
        describe: &dyn Fn() -> AccessiblePopup,
    );
    /// Hides the popup window; no [`UiEvent::PopupDeactivated`] follows.
    fn hide_popup(&self);
    /// The pointer's shape over the popup window, e.g. over a resize grip.
    fn set_popup_cursor(&self, cursor: PopupCursor);
    /// While captured, the popup's pointer events keep coming when the pointer leaves it
    /// (dragging a grip); [`PopupInput::CaptureLost`] says when another window takes it.
    fn capture_popup_pointer(&self, capture: bool);
    /// While captured, pointer events keep coming when the pointer leaves the window.
    fn capture_pointer(&self, capture: bool);
    /// Whether Esc is held now, read without focus (clicks never give the bar
    /// the focus).
    fn escape_down(&self) -> bool;
    /// Gives the bar window the keyboard focus (the hotkey), remembering which
    /// window of another app had it; returns whether the bar has it now.
    fn take_focus(&self) -> bool;
    /// Gives the keyboard focus back to the window that had it before [`Self::take_focus`].
    fn restore_focus(&self);
    /// Asks a yes/no question in a native dialog: `message` as the main text and
    /// `action` on the confirming button. Returns whether the user confirmed.
    fn confirm(&self, message: &str, action: &str) -> bool;
    /// Moves a floating bar by physical px and returns where it is now; `None` when
    /// the bar is docked or not shown.
    fn move_by(&self, dx: i32, dy: i32) -> Option<Rect>;
    /// Puts a floating bar at `rect` (physical screen px) while one of its ends is dragged;
    /// `width` is its width in logical px. Returns where it is now; `None` when
    /// the bar is docked or not shown.
    fn resize_to(&self, rect: Rect, width: u32) -> Option<Rect>;
    /// The pointer's shape over the bar window: the resize cursor over a floating bar's ends.
    fn set_cursor(&self, cursor: PopupCursor);
    /// Shows the bar `dy` physical px below (positive) or above its place, for the rise
    /// animation; 0 puts it back.
    fn slide(&self, dy: i32);
}

/// Removes the tray icon from any thread, e.g. on exit.
pub trait TrayIcon: Send + Sync {
    fn remove(&self);
}

/// Wakes the bar thread from any thread; its handler then receives [`UiEvent::Wake`]. Wakes
/// that arrive before the handler ran are coalesced.
#[derive(Clone)]
pub struct UiWaker(Arc<dyn Fn() + Send + Sync>);

impl UiWaker {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(wake))
    }

    pub fn wake(&self) {
        (self.0)()
    }
}

/// Builds the bar logic on the bar thread, with a waker its own workers can use (e.g. the icon
/// loader).
pub type HandlerFactory = Box<dyn FnOnce(UiWaker) -> Box<dyn BarHandler> + Send>;

/// What the bar window has the app do when it is asked to end, on the bar thread and at once,
/// even while the handler is busy (a menu or a confirmation is open).
pub struct ExitRequests {
    /// A close request (`WM_CLOSE` to the bar window, or posted to another of the app's windows,
    /// as `taskkill` without `/f` posts one): the app quits.
    pub quit: Box<dyn Fn() + Send>,
    /// The session ends (sign-out, shutdown) or Restart Manager closes the app. Windows may end
    /// the process as soon as it returns.
    pub session_end: Box<dyn Fn() + Send>,
}

/// Handles to a running bar thread, usable from any thread.
pub struct BarThread {
    pub appbar: Arc<dyn AppBar>,
    pub tray: Arc<dyn TrayIcon>,
    pub waker: UiWaker,
}

/// Starts the bar thread: creates the bar window and its AppBar, builds the handler with
/// `make_handler` on that thread and runs the message loop; the bar window passes the requests
/// to end the app to `exit`. Returns once the window exists; the window becomes visible with the
/// first [`AppBar::configure`].
pub fn start_bar_thread(
    make_handler: HandlerFactory,
    exit: ExitRequests,
) -> Result<BarThread, PlatformError> {
    #[cfg(windows)]
    return windows::window::start_bar_thread(make_handler, exit);
    #[cfg(not(windows))]
    return stub::start_bar_thread(make_handler, exit);
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::{
        Color, LeftOut, Listed, OsAppearance, ProcessMemory, WifiStatus, file_name, natural_cmp,
        path_root, unique_path, url_file_text,
    };

    #[test]
    fn accent_colors_from_the_os() {
        let blue = Some(Color::rgba(0x00, 0x78, 0xD4, 1.0));
        assert_eq!(OsAppearance::accent_from_dwm(0xFFD4_7800), blue);
        assert_eq!(
            OsAppearance::accent_from_dwm(0),
            None,
            "0 is no accent, not black"
        );
        assert_eq!(OsAppearance::accent_from(0x00, 0x78, 0xD4, 0xFF), blue);
        assert_eq!(OsAppearance::accent_from(0, 0, 0, 0), None);
    }

    #[test]
    fn process_memory_for_the_log() {
        let memory = ProcessMemory {
            private_working_set: Some(13_526_000),
            working_set: 32_505_856,
            commit: 21_390_000,
            threads: Some(14),
        };
        assert_eq!(
            memory.to_string(),
            "private working set 12.9 MB, working set 31.0 MB, commit 20.4 MB, 14 threads"
        );
        let unknown = ProcessMemory {
            private_working_set: None,
            threads: None,
            ..memory
        };
        assert_eq!(unknown.to_string(), "working set 31.0 MB, commit 20.4 MB");
    }

    #[test]
    fn wifi_quality_from_rssi() {
        assert_eq!(WifiStatus::quality_from_rssi(-58), 84);
        assert_eq!(
            (
                WifiStatus::quality_from_rssi(-110),
                WifiStatus::quality_from_rssi(-40)
            ),
            (0, 100)
        );
    }

    #[test]
    fn the_shell_lists_by_attributes() {
        assert_eq!(Listed::by_attributes(false, false), Listed::Always);
        assert_eq!(Listed::by_attributes(false, true), Listed::Always);
        assert_eq!(Listed::by_attributes(true, false), Listed::WithHidden);
        assert_eq!(Listed::by_attributes(true, true), Listed::Never);
    }

    #[test]
    fn an_extension_the_shell_leaves_out_is_asked_for_once() {
        let mut names = LeftOut::default();
        let mut asked = Vec::new();
        let mut shown = |name: &str, shell: Option<&str>| {
            let ask = || {
                asked.push(name.to_owned());
                shell.map(str::to_owned)
            };
            names.shown(name, ask).to_owned()
        };
        assert_eq!(shown("Editor.lnk", Some("Editor")), "Editor");
        assert_eq!(shown("notes.txt.LNK", Some("?")), "notes.txt");
        assert_eq!(shown("plan.txt", Some("plan.txt")), "plan.txt");
        assert_eq!(shown("todo.TXT", Some("?")), "todo.TXT");
        // The shell's own name for the file, and one that ends as the whole name does.
        assert_eq!(shown("Calc.url", Some("Rechner")), "Calc");
        assert_eq!(shown("a.pif.pif", Some("a.pif")), "a.pif");
        assert_eq!(shown("lost.doc", None), "lost.doc", "no answer");
        // No extension to leave out.
        for name in [".lnk", "README", "ends."] {
            assert_eq!(shown(name, Some("?")), name);
        }
        assert_eq!(
            asked,
            [
                "Editor.lnk",
                "plan.txt",
                "Calc.url",
                "a.pif.pif",
                "lost.doc"
            ]
        );
    }

    #[test]
    fn file_names_of_paths() {
        assert_eq!(file_name("C:\\Tools\\app.exe"), "app.exe");
        assert_eq!(file_name("C:\\Users\\me\\Downloads\\"), "Downloads");
        assert_eq!(file_name("C:\\"), "C:\\");
        assert_eq!(file_name("notepad.exe"), "notepad.exe");
    }

    #[test]
    fn roots_of_paths() {
        assert_eq!(path_root("c:\\Data\\a.txt").as_deref(), Some("C:\\"));
        assert_eq!(path_root("E:").as_deref(), Some("E:\\"));
        assert_eq!(
            path_root("\\\\Server\\Share\\Docs\\a").as_deref(),
            Some("\\\\server\\share\\")
        );
        assert_eq!(path_root("\\\\server"), None);
        assert_eq!(path_root("relative\\a"), None);
        for root in [
            "C:\\",
            "c:",
            "E:/",
            "\\\\Server\\Share",
            "\\\\server\\share\\",
        ] {
            assert!(super::is_root(root), "{root}");
        }
        for path in ["C:\\Data", "\\\\server\\share\\docs", "\\\\server", "a", ""] {
            assert!(!super::is_root(path), "{path}");
        }
        let dir = tempfile::tempdir().expect("a temporary folder");
        assert_eq!(
            unique_path(dir.path(), "a", ".url"),
            dir.path().join("a.url")
        );
        std::fs::write(dir.path().join("a.url"), b"x").expect("a file");
        assert_eq!(
            unique_path(dir.path(), "a", ".url"),
            dir.path().join("a (2).url")
        );
        assert_eq!(
            url_file_text("https://example.com/"),
            "[InternetShortcut]\r\nURL=https://example.com/\r\n"
        );
    }

    #[test]
    fn names_sort_as_explorer_sorts_them() {
        let mut names = vec![
            "file10", "File2", "file1", "alpha", "Beta", "file02b", "file2a",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "alpha", "Beta", "file1", "File2", "file2a", "file02b", "file10"
            ]
        );
        assert_eq!(natural_cmp("Report", "report"), Ordering::Equal);
        assert_eq!(natural_cmp("a", "ab"), Ordering::Less);
        assert_eq!(natural_cmp("v1.10", "v1.9"), Ordering::Greater);
    }
}
