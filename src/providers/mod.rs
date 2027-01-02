//! Providers read the system data behind the topics (INTERNALS.md, Windows data sources). They run
//! on the sampler thread and reach the OS only through [`Platform`].

mod battery;
mod cpu;
mod disk;
mod memory;
mod net;
mod swap;
mod uptime;
mod worker;

use std::sync::Arc;
use std::time::{Instant, SystemTime};

use crate::platform::{Platform, PowerStatus, RecycleBin, Volume, WifiReader};
use crate::sampler::{Change, ChangeSink, DiskSample, PathSample, Sample, Topic};
use worker::SlowReader;

#[cfg(test)]
pub use battery::names as battery_names;

/// The providers of all topics, with whatever state they keep between readings.
pub struct Providers {
    platform: Arc<dyn Platform>,
    /// Created on first use; `None` inside when the platform has no reader.
    cpu: Option<Option<cpu::Cpu>>,
    /// The disks, read on workers (one per drive), created on first use.
    disks: Option<SlowReader<DiskSample>>,
    /// The same for paths (`path/<path>`).
    paths: Option<SlowReader<PathSample>>,
    /// The same for folders' names (`folder-name/<path>`).
    folder_names: Option<SlowReader<Option<String>>>,
    /// The same for the drive list (one key, `""`).
    volumes: Option<SlowReader<Vec<Volume>>>,
    /// The same for the Recycle Bin (one key, `""`), which can take a while to count.
    recycle_bin: Option<SlowReader<Result<RecycleBin, String>>>,
    /// The same for the batteries (one key, `""`), whose firmware can be slow to answer.
    power: Option<SlowReader<Result<PowerStatus, String>>>,
    /// Created on first use and dropped when nobody reads Wi-Fi; `None` inside where there is
    /// no WLAN.
    wifi: Option<Option<Box<dyn WifiReader>>>,
    /// Where OS notifications that change topics go (Wi-Fi's), so they are read at once.
    changes: ChangeSink,
    net: net::Net,
}

/// Whether topics `a` and `b` are read through one reader, whose late answer both take and which
/// [`Providers::forget`] drops for either: every battery topic shares the power reader. Other
/// topics have readers of their own, or one keyed by the topic (a drive, a path, an interface).
pub fn share_reader(a: &Topic, b: &Topic) -> bool {
    let power = |t: &Topic| matches!(t, Topic::Battery(_) | Topic::Batteries);
    a == b || power(a) && power(b)
}

/// What `reader` has for `key`: the late answer if it has `answered`, else a new reading.
fn read<V: Clone + Send + 'static>(
    reader: &mut SlowReader<V>,
    key: &str,
    answered: bool,
) -> Option<V> {
    if answered {
        reader.answered(key)
    } else {
        reader.sample(key)
    }
}

impl Providers {
    pub fn new(platform: Arc<dyn Platform>) -> Self {
        Self {
            platform,
            cpu: None,
            disks: None,
            paths: None,
            folder_names: None,
            volumes: None,
            recycle_bin: None,
            power: None,
            wifi: None,
            changes: ChangeSink::NONE,
            net: net::Net::default(),
        }
    }

    /// Reports changes the OS notifies (Wi-Fi connecting, disconnecting) to `changes`.
    pub fn with_changes(mut self, changes: ChangeSink) -> Self {
        self.changes = changes;
        self
    }

    /// The system resumed from sleep: providers that read deltas start from a new baseline
    /// (the first CPU reading after resume is discarded, network rates start
    /// at 0).
    pub fn resume(&mut self) {
        if let Some(Some(cpu)) = &mut self.cpu {
            cpu.resume();
        }
        self.net.resume();
    }

    /// Nobody subscribes to `topic` any more: what is kept for it goes, so a later subscriber
    /// starts from a fresh baseline (the first CPU reading is discarded again). Topics that
    /// [`share_reader`] lose it with any of them, so only forget one when none of the others is
    /// still subscribed.
    pub fn forget(&mut self, topic: &Topic) {
        match topic {
            Topic::Cpu => {
                if let Some(Some(cpu)) = &mut self.cpu {
                    cpu.resume();
                }
            }
            Topic::Disk(root) => {
                if let Some(disks) = &mut self.disks {
                    disks.forget(root);
                }
            }
            Topic::Path(path) => {
                if let Some(paths) = &mut self.paths {
                    paths.forget(path);
                }
            }
            Topic::FolderName(path) => {
                if let Some(names) = &mut self.folder_names {
                    names.forget(path);
                }
            }
            Topic::Volumes => {
                if let Some(volumes) = &mut self.volumes {
                    volumes.forget("");
                }
            }
            Topic::RecycleBin => {
                if let Some(bin) = &mut self.recycle_bin {
                    bin.forget("");
                }
            }
            Topic::Battery(_) | Topic::Batteries => {
                if let Some(power) = &mut self.power {
                    power.forget("");
                }
            }
            // Closes the WLAN client and its notifications.
            Topic::Wifi => self.wifi = None,
            Topic::Net(id) => self.net.forget(id),
            Topic::Uptime | Topic::Memory | Topic::Swap => {}
        }
    }

    /// Reads `topic` now: `None` while there is nothing to show yet (a first CPU reading, which
    /// only sets the baseline; a slow reading not answered yet) or nothing new (a folder's name
    /// that cannot be read), the platform's message when it cannot be read.
    pub fn sample(&mut self, topic: &Topic) -> Result<Option<Sample>, String> {
        self.read(topic, false)
    }

    /// What the slow reading of `topic` that came late ([`Change::Answered`]) says, without reading
    /// it again; otherwise as [`Self::sample`].
    pub fn answered(&mut self, topic: &Topic) -> Result<Option<Sample>, String> {
        self.read(topic, true)
    }

    fn read(&mut self, topic: &Topic, answered: bool) -> Result<Option<Sample>, String> {
        Ok(Some(match topic {
            Topic::Uptime => Sample::Uptime(uptime::sample(
                self.platform.uptime(),
                SystemTime::now(),
                Instant::now(),
            )),
            Topic::Cpu => {
                let platform = &self.platform;
                let cpu = self
                    .cpu
                    .get_or_insert_with(|| platform.cpu_reader().map(cpu::Cpu::new));
                let Some(cpu) = cpu.as_mut() else {
                    return Ok(None);
                };
                return Ok(cpu.sample()?.map(Sample::Cpu));
            }
            Topic::Memory => Sample::Memory(memory::sample(self.platform.memory()?)),
            Topic::Swap => Sample::Swap(swap::sample(&self.platform.page_files()?)),
            Topic::Disk(root) => {
                let disks = self.disks.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "disks",
                        move |root| disk::sample(platform.disk_space(root)),
                        move |root| changes.report(Change::Answered(Topic::Disk(root.to_owned()))),
                    )
                });
                return Ok(read(disks, root, answered).map(Sample::Disk));
            }
            Topic::Path(path) => {
                let paths = self.paths.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "paths",
                        move |path| PathSample {
                            kind: platform.path_kind(path),
                        },
                        move |path| changes.report(Change::Answered(Topic::Path(path.to_owned()))),
                    )
                });
                return Ok(read(paths, path, answered).map(Sample::Path));
            }
            // While a folder's name cannot be read, subscribers keep the one they have.
            Topic::FolderName(path) => {
                let names = self.folder_names.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "folder-names",
                        move |path| platform.folder_name(path),
                        move |path| {
                            changes.report(Change::Answered(Topic::FolderName(path.to_owned())))
                        },
                    )
                });
                return Ok(read(names, path, answered)
                    .flatten()
                    .map(Sample::FolderName));
            }
            // Listing may stall on a drive that does not answer.
            Topic::Volumes => {
                let volumes = self.volumes.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "volumes",
                        move |_| platform.volumes(),
                        move |_| changes.report(Change::Answered(Topic::Volumes)),
                    )
                });
                return Ok(read(volumes, "", answered).map(Sample::Volumes));
            }
            Topic::RecycleBin => {
                let bin = self.recycle_bin.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "recycle-bin",
                        move |_| platform.recycle_bin(),
                        move |_| changes.report(Change::Answered(Topic::RecycleBin)),
                    )
                });
                return Ok(read(bin, "", answered).transpose()?.map(Sample::RecycleBin));
            }
            Topic::Battery(_) | Topic::Batteries => {
                let power = self.power.get_or_insert_with(|| {
                    let platform = Arc::clone(&self.platform);
                    let changes = self.changes.clone();
                    SlowReader::new(
                        "batteries",
                        move |_| platform.power_status(),
                        move |_| changes.report(Change::Answered(Topic::Batteries)),
                    )
                });
                let Some(status) = read(power, "", answered).transpose()? else {
                    return Ok(None);
                };
                match topic {
                    Topic::Battery(index) => Sample::Battery(battery::sample(&status, *index)?),
                    _ => Sample::Batteries(battery::names(&status)),
                }
            }
            Topic::Wifi => {
                let (platform, changes) = (&self.platform, &self.changes);
                let wifi = self.wifi.get_or_insert_with(|| {
                    let changes = changes.clone();
                    platform.wifi_reader(Box::new(move || changes.report(Change::Wifi)))
                });
                let Some(wifi) = wifi.as_mut() else {
                    return Ok(None);
                };
                Sample::Wifi(wifi.read()?)
            }
            Topic::Net(id) => {
                let interface = self.platform.net_interface(id.as_deref());
                Sample::Net(self.net.sample(id, interface, Instant::now()))
            }
        }))
    }
}
