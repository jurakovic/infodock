//! `cpu`: the processors' load. The busy share comes from the platform's utility counter where
//! it has one (as Task Manager), else from the change in processor times since the previous
//! reading; those times say how much of it is the programs' and how much the system's. The
//! first reading after a start or resume only sets the baseline.

use crate::platform::{CpuReader, CpuReading, CpuTimes};
use crate::sampler::CpuSample;

pub struct Cpu {
    reader: Box<dyn CpuReader>,
    previous: Option<CpuTimes>,
}

impl Cpu {
    pub fn new(reader: Box<dyn CpuReader>) -> Self {
        Self {
            reader,
            previous: None,
        }
    }

    /// Reads the processors; `None` for the first reading (it only sets the baseline), the
    /// platform's message when nothing could be read.
    pub fn sample(&mut self) -> Result<Option<CpuSample>, String> {
        let reading = self.reader.read()?;
        Ok(self
            .previous
            .replace(reading.times)
            .map(|previous| sample(previous, &reading)))
    }

    /// The next reading starts a new baseline (after resume).
    pub fn resume(&mut self) {
        self.previous = None;
    }
}

/// The sample from the processor times at the previous reading and `now`.
pub fn sample(previous: CpuTimes, now: &CpuReading) -> CpuSample {
    let delta = |before: u64, after: u64| after.saturating_sub(before);
    let user = delta(previous.user, now.times.user);
    let kernel_and_idle = delta(previous.kernel, now.times.kernel);
    let idle = delta(previous.idle, now.times.idle);
    let busy = user + kernel_and_idle.saturating_sub(idle);
    let share = |part: u64, whole: u64| {
        if whole > 0 {
            part as f64 / whole as f64
        } else {
            0.0
        }
    };
    // NaN (a processor that could not be read) stays NaN and keeps its place.
    let percent = |value: f64| value.clamp(0.0, 100.0) as f32;
    let total = now
        .total
        .unwrap_or_else(|| 100.0 * share(busy, user + kernel_and_idle));
    let total = percent(total);
    // The total divided as the busy time was: the utility counter also weighs how fast the
    // processors ran, so the plain shares of the times would not add up to it.
    let programs = total * share(user, busy) as f32;
    CpuSample {
        total,
        user: programs,
        kernel: total - programs,
        cores: now.cores.iter().copied().map(percent).collect(),
        logical: now.logical.max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(idle: u64, kernel: u64, user: u64) -> CpuTimes {
        CpuTimes { idle, kernel, user }
    }

    #[test]
    fn shares_from_time_deltas() {
        // 1000 ticks passed: 600 idle, 150 kernel (750 − 600), 250 user.
        let now = CpuReading {
            times: times(1600, 1750, 1250),
            total: None,
            cores: Vec::new(),
            logical: 8,
        };
        let s = sample(times(1000, 1000, 1000), &now);
        assert_eq!((s.total, s.user, s.kernel), (40.0, 25.0, 15.0));
        assert_eq!(s.logical, 8);
    }

    /// Whatever the utility counter says of the same 400 busy ticks, 250 of them in programs.
    #[test]
    fn programs_and_system_add_up_to_the_total() {
        for (utility, parts) in [
            (Some(80.0), (80.0, 50.0, 30.0)),
            (Some(16.0), (16.0, 10.0, 6.0)),
            (Some(140.0), (100.0, 62.5, 37.5)),
            (Some(0.0), (0.0, 0.0, 0.0)),
            (None, (40.0, 25.0, 15.0)),
        ] {
            let now = CpuReading {
                times: times(600, 750, 250),
                total: utility,
                ..CpuReading::default()
            };
            let s = sample(times(0, 0, 0), &now);
            assert_eq!((s.total, s.user, s.kernel), parts, "{utility:?}");
        }
        // More idle time than kernel time, as two counters read a moment apart may say: all of
        // the busy time was the programs'.
        let now = CpuReading {
            times: times(110, 100, 50),
            total: Some(30.0),
            ..CpuReading::default()
        };
        let s = sample(times(0, 0, 0), &now);
        assert_eq!((s.total, s.user, s.kernel), (30.0, 30.0, 0.0));
    }

    #[test]
    fn utility_counter_wins_and_is_clamped() {
        let now = CpuReading {
            times: times(10, 10, 10),
            total: Some(123.0),
            cores: vec![12.5, -1.0, 150.0],
            logical: 0,
        };
        let s = sample(times(0, 0, 0), &now);
        assert_eq!(s.total, 100.0);
        assert_eq!(s.cores, [12.5, 0.0, 100.0]);
        assert_eq!(s.logical, 1);
        // No time passed (or the counters went backward): idle.
        let s = sample(times(10, 10, 10), &CpuReading::default());
        assert_eq!((s.total, s.user, s.kernel), (0.0, 0.0, 0.0));
    }

    struct Fixed(Vec<CpuReading>);

    impl CpuReader for Fixed {
        fn read(&mut self) -> Result<CpuReading, String> {
            if self.0.is_empty() {
                return Err("gone".into());
            }
            Ok(self.0.remove(0))
        }
    }

    #[test]
    fn the_first_reading_sets_the_baseline() {
        let reading = |t: u64| CpuReading {
            times: times(t, 2 * t, t),
            ..CpuReading::default()
        };
        let mut cpu = Cpu::new(Box::new(Fixed(vec![
            reading(0),
            reading(100),
            reading(200),
            reading(300),
        ])));
        assert_eq!(cpu.sample(), Ok(None), "discarded");
        assert!(matches!(cpu.sample(), Ok(Some(_))));
        cpu.resume();
        assert_eq!(cpu.sample(), Ok(None), "a new baseline after resume");
        assert!(matches!(cpu.sample(), Ok(Some(_))));
        assert_eq!(cpu.sample(), Err("gone".into()), "nothing more to read");
    }
}
