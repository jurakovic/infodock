//! Writes the Time sensor's chime, `assets/sounds/chime.wav`. Run it from the repository after
//! changing the sound, and commit what it writes:
//!
//! ```text
//! cargo run --example chime
//! ```
//!
//! Two bell-like notes, C6 and then G5, each a few harmonics that fade out, the higher ones
//! sooner, with a soft attack; 1.7 s in all, faded to silence at the end. The sound is scaled
//! to an integrated loudness of −16 LUFS (ITU-R BS.1770-4) and written as 16-bit PCM, mono,
//! 44.1 kHz. The tests check that the committed file is what this gives, and read its format,
//! length, loudness and peak.

use std::error::Error;
use std::f64::consts::PI;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const RATE: u32 = 44_100;
/// Seconds.
const LENGTH: f64 = 1.7;
/// The last part, faded out to silence, s.
const FADE: f64 = 0.25;
/// The notes: frequency (Hz), start (s), amplitude.
const NOTES: [(f64, f64, f64); 2] = [(1046.50, 0.0, 1.0), (783.99, 0.30, 0.9)];
/// Each note's partials: multiple of its frequency, amplitude, decay time constant (s).
const PARTIALS: [(f64, f64, f64); 4] = [
    (1.0, 1.0, 0.5),
    (2.0, 0.22, 0.28),
    (3.0, 0.07, 0.16),
    (4.16, 0.03, 0.09),
];
/// The attack's rise, s.
const ATTACK: f64 = 0.006;
/// LUFS.
const LOUDNESS: f64 = -16.0;

fn main() -> Result<()> {
    let path = chime_path();
    std::fs::write(&path, wav(&pcm(&normalised())))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("wrote {}", path.display());
    Ok(())
}

fn chime_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/sounds/chime.wav")
}

/// The sound, −1 to 1, before it is scaled.
fn synthesised() -> Vec<f64> {
    let count = (LENGTH * f64::from(RATE)).round() as usize;
    (0..count)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            let notes: f64 = NOTES
                .iter()
                .filter(|(_, start, _)| t >= *start)
                .map(|&(frequency, start, amplitude)| {
                    let x = t - start;
                    let rise = raised_cosine(x / ATTACK);
                    let partials: f64 = PARTIALS
                        .iter()
                        .map(|&(k, a, tau)| {
                            a * (2.0 * PI * frequency * k * x).sin() * (-x / tau).exp()
                        })
                        .sum();
                    amplitude * rise * partials
                })
                .sum();
            notes * raised_cosine((LENGTH - t) / FADE)
        })
        .collect()
}

/// 0 at 0 and below, 1 at 1 and above, a half cosine between.
fn raised_cosine(x: f64) -> f64 {
    0.5 - 0.5 * (PI * x.clamp(0.0, 1.0)).cos()
}

/// The sound scaled to [`LOUDNESS`].
fn normalised() -> Vec<f64> {
    let samples = synthesised();
    let gain = 10f64.powf((LOUDNESS - loudness(&samples, RATE)) / 20.0);
    samples.iter().map(|s| s * gain).collect()
}

fn pcm(samples: &[f64]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16)
        .collect()
}

/// The integrated loudness of a mono signal in LUFS, as ITU-R BS.1770-4 measures it: K-weighted,
/// in blocks of 400 ms every 100 ms, gated at −70 LUFS and then 10 LU below the blocks left.
fn loudness(samples: &[f64], rate: u32) -> f64 {
    let rate = f64::from(rate);
    let weighted = k_weighted(samples, rate);
    let (block, hop) = ((0.4 * rate) as usize, (0.1 * rate) as usize);
    let powers: Vec<f64> = (0..)
        .map(|i| i * hop)
        .take_while(|start| start + block <= weighted.len())
        .map(|start| {
            weighted[start..start + block]
                .iter()
                .map(|s| s * s)
                .sum::<f64>()
                / block as f64
        })
        .collect();
    let lufs = |power: f64| -0.691 + 10.0 * power.log10();
    let mean = |powers: &[f64]| powers.iter().sum::<f64>() / powers.len() as f64;
    let audible: Vec<f64> = powers.into_iter().filter(|&p| lufs(p) > -70.0).collect();
    let relative = lufs(mean(&audible)) - 10.0;
    let gated: Vec<f64> = audible
        .into_iter()
        .filter(|&p| lufs(p) > relative)
        .collect();
    lufs(mean(&gated))
}

/// BS.1770's K-weighting at `rate`: its high shelf and high pass, the filters' coefficients
/// worked out for the rate from their analogue form.
fn k_weighted(samples: &[f64], rate: f64) -> Vec<f64> {
    let (f0, gain, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (PI * f0 / rate).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
        ],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (PI * f0 / rate).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad {
        b: [1.0, -2.0, 1.0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
    };
    high_pass.filter(&shelf.filter(samples))
}

/// A biquad filter; `a` leaves out a0, which is 1.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    fn filter(&self, input: &[f64]) -> Vec<f64> {
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        input
            .iter()
            .map(|&x| {
                let y = self.b[0] * x + self.b[1] * x1 + self.b[2] * x2
                    - self.a[0] * y1
                    - self.a[1] * y2;
                (x2, x1, y2, y1) = (x1, x, y1, y);
                y
            })
            .collect()
    }
}

/// A WAV file: 16-bit PCM, mono, at [`RATE`].
fn wav(pcm: &[i16]) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVE");
    // The format: PCM, one channel, the rate, bytes per second, block alignment, bits.
    out.extend(b"fmt ");
    out.extend(16u32.to_le_bytes());
    for value in [1u16, 1] {
        out.extend(value.to_le_bytes());
    }
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    for value in [2u16, 16] {
        out.extend(value.to_le_bytes());
    }
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for sample in pcm {
        out.extend(sample.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV file's format and samples.
    struct Wave {
        format: u16,
        channels: u16,
        rate: u32,
        bits: u16,
        samples: Vec<i16>,
    }

    /// Reads a WAV file chunk by chunk; the samples as 16-bit PCM.
    fn read(bytes: &[u8]) -> Wave {
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let (mut format, mut data) = (None, None);
        let mut at = 12;
        while at + 8 <= bytes.len() {
            let size = u32_at(at + 4) as usize;
            match &bytes[at..at + 4] {
                b"fmt " => format = Some(at + 8),
                b"data" => data = Some(&bytes[at + 8..at + 8 + size]),
                _ => {}
            }
            at += 8 + size + size % 2;
        }
        let format = format.expect("a fmt chunk");
        let data = data.expect("a data chunk");
        Wave {
            format: u16_at(format),
            channels: u16_at(format + 2),
            rate: u32_at(format + 4),
            bits: u16_at(format + 14),
            samples: data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|s| i16::from_le_bytes(*s))
                .collect(),
        }
    }

    fn committed() -> Wave {
        let path = chime_path();
        read(&std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
    }

    /// A sine of `frequency` Hz at `amplitude` for `seconds`.
    fn sine(frequency: f64, amplitude: f64, seconds: f64) -> Vec<f64> {
        let count = (seconds * f64::from(RATE)) as usize;
        (0..count)
            .map(|i| amplitude * (2.0 * PI * frequency * i as f64 / f64::from(RATE)).sin())
            .collect()
    }

    /// BS.1770's reference: a 1 kHz sine at full scale reads −3.01 LUFS, and 20 dB less reads
    /// 20 LU less. Followed by as long a silence it reads −23.2 LUFS, as ffmpeg's `ebur128`
    /// does: the silent blocks are gated out, the three across the edge count (without the
    /// gates it would read 3 LU less).
    #[test]
    fn the_meter_reads_the_reference_tones() {
        let close = |a: f64, b: f64| (a - b).abs() < 0.02;
        let full = loudness(&sine(1000.0, 1.0, 3.0), RATE);
        assert!(close(full, -3.01), "{full}");
        let quiet = loudness(&sine(1000.0, 0.1, 3.0), RATE);
        assert!(close(quiet, -23.01), "{quiet}");
        let mut gap = sine(1000.0, 0.1, 3.0);
        gap.extend(std::iter::repeat_n(0.0, 3 * RATE as usize));
        let gapped = loudness(&gap, RATE);
        assert!((gapped - -23.2).abs() < 0.05, "{gapped}");
    }

    /// The chime is 16-bit PCM, mono, 44.1 kHz, at most 2 s long, −16 LUFS and below −1 dBFS,
    /// and it starts and ends in silence, so it does not click.
    #[test]
    fn the_chime_is_short_and_at_its_loudness() {
        let wave = committed();
        assert_eq!(
            (wave.format, wave.channels, wave.rate, wave.bits),
            (1, 1, 44_100, 16)
        );
        let seconds = wave.samples.len() as f64 / f64::from(wave.rate);
        assert!(seconds > 0.5 && seconds <= 2.0, "{seconds} s");
        let samples: Vec<f64> = wave
            .samples
            .iter()
            .map(|&s| f64::from(s) / f64::from(i16::MAX))
            .collect();
        let lufs = loudness(&samples, wave.rate);
        assert!((lufs - LOUDNESS).abs() < 0.1, "{lufs} LUFS");
        let peak = samples.iter().fold(0f64, |peak, s| peak.max(s.abs()));
        assert!(20.0 * peak.log10() < -1.0, "peak {peak}");
        assert_eq!(wave.samples.first(), Some(&0));
        assert_eq!(wave.samples.last(), Some(&0));
    }

    /// The committed file is what the script writes, to one level per sample (the platforms'
    /// maths can round a sample the other way): a sound changed without running it fails here.
    #[test]
    fn the_committed_chime_is_the_scripts() {
        let expected = read(&wav(&pcm(&normalised()))).samples;
        let samples = committed().samples;
        assert_eq!(samples.len(), expected.len());
        assert!(
            samples
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.abs_diff(*b) <= 1)
        );
    }
}
