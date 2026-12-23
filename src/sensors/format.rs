//! Formatting for sensor text: sizes, rates, durations and percentages. Words and
//! units come from the catalog (with plural forms); the decimal separator from the locale.

use crate::i18n::{t, t_args, t_count};
use crate::platform::Locale;

/// How numbers are written: the locale's decimal separator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbers {
    pub decimal: char,
}

impl From<&Locale> for Numbers {
    /// How `locale` writes numbers.
    fn from(locale: &Locale) -> Self {
        Self {
            decimal: locale.decimal,
        }
    }
}

impl Default for Numbers {
    fn default() -> Self {
        Self { decimal: '.' }
    }
}

impl Numbers {
    /// `value` with `digits` decimals.
    pub fn fixed(&self, value: f64, digits: usize) -> String {
        let text = format!("{value:.digits$}");
        if self.decimal == '.' {
            text
        } else {
            text.replace('.', &self.decimal.to_string())
        }
    }
}

/// The units of sizes, each 1024 of the one before. They have their IEC names, so the text says
/// which kilobyte it counts; the numbers are the ones Windows shows beside KB, MB and GB.
const SIZE_UNITS: [&str; 5] = [
    "format.b",
    "format.kib",
    "format.mib",
    "format.gib",
    "format.tib",
];
/// The units of rates. The smallest is KiB/s, so that the trickle of an idle connection does
/// not switch units from one second to the next.
const RATE_UNITS: [&str; 4] = [
    "format.rate.kib",
    "format.rate.mib",
    "format.rate.gib",
    "format.rate.tib",
];
/// A value from here up takes the next unit: with its one decimal it would read `1000.0`. So a
/// text has at most three digits before the point, and it stays short.
const NEXT_UNIT: f64 = 999.95;

/// `value`, counted in the first of `units` units, in the smallest one that keeps it short:
/// its count and that unit's index.
fn scaled(mut value: f64, units: usize) -> (f64, usize) {
    let mut unit = 0;
    while value >= NEXT_UNIT && unit + 1 < units {
        value /= 1024.0;
        unit += 1;
    }
    (value, unit)
}

/// A size: whole bytes, and one decimal in every larger unit, so the point and the unit stay
/// where they are while the digits change: `0 B`, `512 B`, `1.5 KiB`, `12.3 MiB`, `431.0 GiB`.
pub fn bytes(n: u64, numbers: Numbers) -> String {
    let (value, unit) = scaled(n as f64, SIZE_UNITS.len());
    let digits = if unit == 0 { 0 } else { 1 };
    t_args(
        SIZE_UNITS[unit],
        &[("value", &numbers.fixed(value, digits))],
    )
}

/// A rate of so many bytes per second, with one decimal: `0.0 KiB/s`, `86.0 KiB/s`,
/// `1.2 MiB/s`.
pub fn rate(bytes_per_second: f64, numbers: Numbers) -> String {
    let (value, unit) = scaled(bytes_per_second.max(0.0) / 1024.0, RATE_UNITS.len());
    t_args(RATE_UNITS[unit], &[("value", &numbers.fixed(value, 1))])
}

/// The longest text [`bytes`] gives in each unit, for a column that has room for every size:
/// which is the widest depends on the font.
pub fn longest_sizes(numbers: Numbers) -> Vec<String> {
    longest(&SIZE_UNITS, numbers)
}

/// The longest text [`rate`] gives in each unit.
pub fn longest_rates(numbers: Numbers) -> Vec<String> {
    longest(&RATE_UNITS, numbers)
}

fn longest(units: &[&str], numbers: Numbers) -> Vec<String> {
    let value = numbers.fixed(999.9, 1);
    let text = |unit: &&str| t_args(unit, &[("value", &value)]);
    units.iter().map(text).collect()
}

/// Days, hours and minutes of `seconds`.
fn parts(seconds: u64) -> (u64, u64, u64) {
    (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60)
}

/// A compact duration (Uptime, the Battery's times): `3d 04h 12m`, `4h 05m`, `12m`. The
/// leading unit is not padded, the ones after it are.
pub fn duration_compact(seconds: u64) -> String {
    let (days, hours, minutes) = parts(seconds);
    let mut out = Vec::new();
    if days > 0 {
        out.push(t_args("format.short.days", &[("value", &days.to_string())]));
    }
    if days > 0 || hours > 0 {
        let value = if out.is_empty() {
            hours.to_string()
        } else {
            format!("{hours:02}")
        };
        out.push(t_args("format.short.hours", &[("value", &value)]));
    }
    let value = if out.is_empty() {
        minutes.to_string()
    } else {
        format!("{minutes:02}")
    };
    out.push(t_args("format.short.minutes", &[("value", &value)]));
    out.join(" ")
}

/// A duration in words: `3 days, 4 hours, 12 minutes`; parts that are zero are left
/// out, and less than a minute is `0 minutes`.
pub fn duration_long(seconds: u64) -> String {
    let (days, hours, minutes) = parts(seconds);
    let words: Vec<String> = [
        (days, "format.days"),
        (hours, "format.hours"),
        (minutes, "format.minutes"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, key)| t_count(key, n, &[]))
    .collect();
    if words.is_empty() {
        return t_count("format.minutes", 0, &[]);
    }
    words.join(&t("format.listSeparator"))
}

/// A whole percentage: `37%`.
pub fn percent(value: f64) -> String {
    // `+ 0.0` turns -0 into 0, which would print as `-0`.
    let value = if value.is_finite() {
        value.round() + 0.0
    } else {
        0.0
    };
    t_args("format.percent", &[("value", &format!("{value:.0}"))])
}

/// A percentage with `digits` decimals: `37.0%`.
pub fn percent_digits(value: f64, digits: usize, numbers: Numbers) -> String {
    let value = if value.is_finite() { value } else { 0.0 };
    t_args(
        "format.percent",
        &[("value", &numbers.fixed(value, digits))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    const TIB: u64 = 1024 * GIB;

    #[test]
    fn sizes_have_one_decimal_and_at_most_three_digits_before_it() {
        let b = |n: u64| bytes(n, Numbers::default());
        assert_eq!(b(0), "0 B");
        assert_eq!(b(1), "1 B");
        assert_eq!(b(999), "999 B");
        assert_eq!(b(3 * KIB / 2), "1.5 KiB");
        assert_eq!(b(12 * MIB + 3 * MIB / 10), "12.3 MiB");
        assert_eq!(b(431 * GIB), "431.0 GiB");
        assert_eq!(b(5 * TIB), "5.0 TiB");
        // From 1000 of a unit, as shown, the next one.
        assert_eq!(b(1000), "1.0 KiB");
        assert_eq!(b(999 * MIB + 9 * MIB / 10), "999.9 MiB");
        assert_eq!(b(1000 * MIB - 1), "1.0 GiB");
        // The largest unit has no next one.
        assert_eq!(b(5000 * TIB), "5000.0 TiB");
        assert_eq!(bytes(3 * KIB / 2, Numbers { decimal: ',' }), "1,5 KiB");
    }

    #[test]
    fn rates_start_at_a_kibibyte_per_second() {
        let r = |n: f64| rate(n, Numbers::default());
        assert_eq!(r(0.0), "0.0 KiB/s");
        assert_eq!(r(40.0), "0.0 KiB/s");
        assert_eq!(r(300.0), "0.3 KiB/s");
        assert_eq!(r(86.0 * KIB as f64), "86.0 KiB/s");
        assert_eq!(r(1.24 * MIB as f64), "1.2 MiB/s");
        assert_eq!(r(1000.0 * MIB as f64), "1.0 GiB/s");
        assert_eq!(r(-5.0), "0.0 KiB/s");
    }

    #[test]
    fn no_size_or_rate_is_longer_than_the_longest() {
        let numbers = Numbers::default();
        let (sizes, rates) = (longest_sizes(numbers), longest_rates(numbers));
        assert_eq!(sizes[1..3], ["999.9 KiB", "999.9 MiB"]);
        assert_eq!(rates[..2], ["999.9 KiB/s", "999.9 MiB/s"]);
        let fits = |longest: &[String], text: String| {
            let unit = |s: &str| s.split(' ').next_back().map(str::to_owned);
            let of_its_unit = longest.iter().find(|l| unit(l) == unit(&text));
            of_its_unit.is_some_and(|l| text.len() <= l.len())
        };
        // Every size up to 999.9 TiB, in steps of 1 %.
        let mut n = 1.0;
        while n < 999.9 * TIB as f64 {
            assert!(fits(&sizes, bytes(n as u64, numbers)), "{n}");
            assert!(fits(&rates, rate(n, numbers)), "{n}");
            n *= 1.01;
        }
    }

    #[test]
    fn durations() {
        let secs = |d: u64, h: u64, m: u64| d * 86_400 + h * 3600 + m * 60;
        assert_eq!(duration_compact(secs(3, 4, 12)), "3d 04h 12m");
        assert_eq!(duration_compact(secs(0, 4, 5)), "4h 05m");
        assert_eq!(duration_compact(secs(0, 0, 12) + 59), "12m");
        assert_eq!(duration_compact(secs(2, 0, 0)), "2d 00h 00m");

        assert_eq!(duration_long(secs(3, 4, 12)), "3 days, 4 hours, 12 minutes");
        assert_eq!(duration_long(secs(12, 1, 3)), "12 days, 1 hour, 3 minutes");
        assert_eq!(duration_long(secs(1, 0, 0)), "1 day");
        assert_eq!(duration_long(secs(0, 0, 1)), "1 minute");
        assert_eq!(duration_long(30), "0 minutes");
    }

    #[test]
    fn percentages() {
        assert_eq!(percent(37.4), "37%");
        assert_eq!(percent(99.5), "100%");
        assert_eq!(percent(f64::NAN), "0%");
        assert_eq!(percent(-0.3), "0%", "not -0%");
        assert_eq!(percent_digits(37.04, 1, Numbers::default()), "37.0%");
        assert_eq!(percent_digits(37.04, 1, Numbers { decimal: ',' }), "37,0%");
    }
}
