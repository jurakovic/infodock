//! Topic ids and sample payloads (INTERNALS.md, Windows data sources).

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::platform::{BatteryState, PathKind, RecycleBin, Volume, WifiStatus};

/// System data a sensor can subscribe to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Topic {
    Uptime,
    Cpu,
    Memory,
    Swap,
    /// `disk/<X:\>`: one volume, by its root.
    Disk(String),
    /// `net/<id|auto>`: one network interface by id, or `None` for the one carrying the
    /// default route.
    Net(Option<String>),
    /// `path/<path>`: whether a file or folder exists, e.g. a Shortcut's target.
    Path(String),
    /// `folder-name/<path>`: what the shell calls a folder, e.g. a Folder Menu's.
    FolderName(String),
    /// `volumes`: the drives; also pushed when one arrives or goes.
    Volumes,
    /// `recycle-bin`: what the Recycle Bin holds on the fixed drives.
    RecycleBin,
    /// `battery/<i>`: one battery by its place in the driver's list.
    Battery(u32),
    /// `batteries`: the batteries' names, for Settings' battery lists.
    Batteries,
    /// `wifi`: the Wi-Fi connection.
    Wifi,
}

/// Something that changed before the topics it concerns are due again: an OS notification or
/// an action of a sensor. The sampler reads those topics at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// A drive arrived or went, or a medium was inserted or removed.
    Devices,
    /// Items went into the Recycle Bin, or it was emptied.
    RecycleBin,
    /// The power line or a battery's charge changed (`PBT_APMPOWERSTATUSCHANGE`).
    Power,
    /// Wi-Fi connected, disconnected, roamed, or its radio was switched.
    Wifi,
    /// A slow reading came after the sampler stopped waiting for it: the topics it
    /// belongs to are read again at once and take it.
    Answered(Slow),
}

/// The readings done on worker threads, because they can stall.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slow {
    Disks,
    Paths,
    FolderNames,
    Volumes,
    RecycleBin,
    Batteries,
}

impl Topic {
    /// Whether `change` may change this topic, so it is read again at once: a drive arriving
    /// or going changes the drive list, the disks and the paths and folders on them.
    pub fn follows(&self, change: Change) -> bool {
        match change {
            Change::Devices => matches!(
                self,
                Self::Volumes | Self::Disk(_) | Self::Path(_) | Self::FolderName(_)
            ),
            Change::RecycleBin => *self == Self::RecycleBin,
            Change::Power => matches!(self, Self::Battery(_) | Self::Batteries),
            Change::Wifi => *self == Self::Wifi,
            Change::Answered(slow) => match slow {
                Slow::Disks => matches!(self, Self::Disk(_)),
                Slow::Paths => matches!(self, Self::Path(_)),
                Slow::FolderNames => matches!(self, Self::FolderName(_)),
                Slow::Volumes => *self == Self::Volumes,
                Slow::RecycleBin => *self == Self::RecycleBin,
                Slow::Batteries => matches!(self, Self::Battery(_) | Self::Batteries),
            },
        }
    }
}

/// The drive list is read this often besides when drives arrive or go.
pub const VOLUMES_EVERY: Duration = Duration::from_secs(60);
/// Batteries are read this often besides when the power status changes.
pub const BATTERY_EVERY: Duration = Duration::from_secs(10);
/// A folder's name is read this often besides when drives arrive or go.
pub const FOLDER_NAME_EVERY: Duration = Duration::from_secs(60);

/// A sensor's wish to receive `topic` at least every `interval`.
#[derive(Debug, Clone, PartialEq)]
pub struct TopicRequest {
    pub topic: Topic,
    pub interval: Duration,
}

/// One reading of a topic.
#[derive(Debug, Clone, PartialEq)]
pub enum Sample {
    Uptime(UptimeSample),
    Cpu(CpuSample),
    Memory(MemorySample),
    Swap(SwapSample),
    Disk(DiskSample),
    Net(NetSample),
    Path(PathSample),
    /// The folder's name as the shell shows it; no sample while it cannot be read.
    FolderName(String),
    /// The drives with letters, in letter order.
    Volumes(Vec<Volume>),
    RecycleBin(RecycleBin),
    Battery(BatterySample),
    /// The batteries' names in their places; empty for one without a name or that cannot be
    /// read.
    Batteries(Vec<String>),
    Wifi(WifiStatus),
    /// `{ error }`: the topic failed to read a few times in a row; the platform's message.
    /// Sensors draw inactive and show it in their hint until a reading succeeds.
    Error(String),
}

/// `battery/<i>`: one battery and the power line.
#[derive(Debug, Clone, PartialEq)]
pub struct BatterySample {
    /// The battery exists; otherwise only `ac_online` means something.
    pub present: bool,
    /// Its vendor and model; empty when unknown.
    pub name: String,
    /// Its charge, 0–100.
    pub percent: f32,
    /// The computer runs on AC power.
    pub ac_online: bool,
    pub state: BatteryState,
    /// The battery's own estimates, while discharging or charging.
    pub time_to_empty: Option<Duration>,
    pub time_to_full: Option<Duration>,
}

/// `path/<path>`: what the path names now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathSample {
    pub kind: PathKind,
}

/// `cpu`: the processors' load, each 0–100.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuSample {
    /// The busy share, as Task Manager shows it.
    pub total: f32,
    /// What programs and the system's own core take of it; the two add up to `total`.
    pub user: f32,
    pub kernel: f32,
    /// The busy share per logical processor, in processor order; NaN for one that could not
    /// be read; empty where unavailable.
    pub cores: Vec<f32>,
    pub logical: u32,
}

/// `memory`: physical memory, bytes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MemorySample {
    pub total: u64,
    pub available: u64,
    /// `total − available`.
    pub used: u64,
    /// The share in use as the OS reports it, 0–100.
    pub load: f32,
}

/// `swap`: all page files together, bytes; a `total` of 0 means there is
/// no page file.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SwapSample {
    pub total: u64,
    pub used: u64,
    /// `used` of `total`, 0–100.
    pub load: f32,
}

/// `disk/<X:\>`: a volume's size and free space, bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskSample {
    /// The drive exists and has a medium; otherwise the sizes are 0.
    pub present: bool,
    pub total: u64,
    pub free: u64,
}

/// `net/<id|auto>`: a network interface's traffic.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetSample {
    /// The interface exists (for Automatic: something carries the default route); otherwise
    /// the rest is empty.
    pub present: bool,
    pub id: String,
    pub alias: String,
    pub description: String,
    pub up: bool,
    /// Bytes per second since the previous reading.
    pub rx_rate: f64,
    pub tx_rate: f64,
    /// Bytes since the interface started.
    pub rx_total: u64,
    pub tx_total: u64,
    /// Link speeds, bits per second.
    pub link_rx: u64,
    pub link_tx: u64,
}

/// `uptime`: when the system started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UptimeSample {
    pub boot_unix_ms: i64,
    pub uptime_secs: u64,
    /// When it was read: a subscriber may get it later, as a catch-up.
    pub read_at: Instant,
}

/// Who subscribes to topics: a sensor on the bar, by its id, or the Settings window, for the
/// drive and battery lists of a form and for the Layout manager's folder names. Sensor ids and
/// Settings never share a name, whatever a config holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subscriber {
    Sensor(String),
    Settings,
    LayoutManager,
}

impl Subscriber {
    /// Whether this is the sensor `id`.
    pub fn is_sensor(&self, id: &str) -> bool {
        matches!(self, Self::Sensor(s) if s == id)
    }
}

/// A sample on its way to the bar thread.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub topic: Topic,
    pub sample: Arc<Sample>,
    /// Only this subscriber, which has just subscribed and gets the newest sample; `None` for
    /// every subscriber of the topic.
    pub to: Option<Subscriber>,
    /// Read at once because something changed (a [`Change`]), out of the topic's cadence:
    /// news for every subscriber, however recently it took a sample.
    pub pushed: bool,
}
