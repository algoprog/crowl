//! The many ways apps write down a date, all turned into milliseconds since 1970.

use crowler_core::Millis;
use jiff::{Timestamp, civil, tz::TimeZone};

/// Seconds between 1970 and 2001, where Apple starts to count.
pub const APPLE: i64 = 978_307_200;
/// Seconds between 1601, where Windows and Chrome start to count, and 1970.
pub const WINDOWS: i64 = 11_644_473_600;

/// What a number in a date column counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dates {
    Unix,
    UnixMs,
    UnixUs,
    Apple,
    AppleNs,
    Webkit,
    /// Hundreds of nanoseconds since the year 1.
    Ticks,
    /// As written: "2026-03-01 10:00:00", "2026-03-01T10:00:00Z", "20260301".
    Text,
}

impl Dates {
    pub const NAMES: [(&str, Dates); 8] = [
        ("unix", Dates::Unix),
        ("unix-ms", Dates::UnixMs),
        ("unix-us", Dates::UnixUs),
        ("apple", Dates::Apple),
        ("apple-ns", Dates::AppleNs),
        ("webkit", Dates::Webkit),
        ("ticks", Dates::Ticks),
        ("text", Dates::Text),
    ];

    pub fn parse(s: &str) -> Option<Dates> {
        Dates::NAMES.iter().find(|(n, _)| *n == s).map(|(_, d)| *d)
    }

    pub fn number(self, n: f64) -> Option<Millis> {
        if n == 0.0 || !n.is_finite() {
            return None;
        }
        sane(match self {
            Dates::Unix => n * 1e3,
            Dates::UnixMs => n,
            Dates::UnixUs => n / 1e3,
            // older versions of an app wrote seconds where newer ones write nanoseconds
            Dates::Apple | Dates::AppleNs if n.abs() > 1e14 => n / 1e6 + APPLE as f64 * 1e3,
            Dates::Apple | Dates::AppleNs => (n + APPLE as f64) * 1e3,
            Dates::Webkit => n / 1e3 - WINDOWS as f64 * 1e3,
            Dates::Ticks => n / 1e4 - 62_135_596_800_000.0,
            Dates::Text => return written(&format!("{n}")),
        })
    }

    pub fn text(self, s: &str) -> Option<Millis> {
        match (self, s.trim().parse::<f64>()) {
            (Dates::Text, _) | (_, Err(_)) => written(s),
            (d, Ok(n)) => d.number(n),
        }
    }
}

/// None for "no date", which some apps write as the year 1 or 4001.
fn sane(ms: f64) -> Option<Millis> {
    (ms > -2.2e12 && ms < 7.3e12).then_some(ms.round() as Millis)
}

/// A date as people and programs write it. Without a time zone it is this computer's time.
pub fn written(s: &str) -> Option<Millis> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(t) = s.parse::<Timestamp>() {
        return sane(t.as_millisecond() as f64);
    }
    let here = |d: civil::DateTime| d.to_zoned(TimeZone::system()).ok().and_then(|z| sane(z.timestamp().as_millisecond() as f64));
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return civil::DateTime::strptime("%Y%m%d %H", format!("{s} 0")).ok().and_then(here);
    }
    if let Ok(d) = s.parse::<civil::DateTime>() {
        return here(d);
    }
    // "2026-03-01 10:00:00.123456+00:00"
    s.replacen(' ', "T", 1).parse::<Timestamp>().ok().and_then(|t| sane(t.as_millisecond() as f64))
}

/// A number that is a date in seconds, milliseconds, microseconds or nanoseconds since 1970, told by its size.
pub fn unix(n: f64) -> Option<Millis> {
    let a = n.abs();
    Dates::UnixMs.number(if a < 1e11 {
        n * 1e3
    } else if a < 1e14 {
        n
    } else if a < 1e17 {
        n / 1e3
    } else {
        n / 1e6
    })
}

/// A date in JSON: a number since 1970, or as written.
pub fn json(v: &serde_json::Value) -> Option<Millis> {
    match v {
        serde_json::Value::Number(n) => unix(n.as_f64()?),
        serde_json::Value::String(s) => s.parse::<f64>().ok().filter(|_| s.len() > 8).map_or_else(|| written(s), unix),
        _ => None,
    }
}

/// "14 Mar 2026, 09:05", on this computer's clock.
pub fn say(ms: Millis) -> String {
    zoned(ms).map(|z| z.strftime("%-d %b %Y, %H:%M").to_string()).unwrap_or_default()
}

fn zoned(ms: Millis) -> Option<jiff::Zoned> {
    Timestamp::from_millisecond(ms).ok().map(|t| t.to_zoned(TimeZone::system()))
}

/// The oldest date wanted when a reader looks back only so many days (0: all). It moves once a day, not all the time.
pub fn since(days: u32) -> Option<Millis> {
    const DAY: i64 = 86_400_000;
    (days > 0).then(|| (crowler_core::now() / DAY - days as i64) * DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_way_of_counting_gives_the_same_moment() {
        // 1 March 2026, 12:00:00 UTC
        let ms = 1_772_366_400_000;
        for (d, n) in [
            (Dates::Unix, 1_772_366_400.0),
            (Dates::UnixMs, 1_772_366_400_000.0),
            (Dates::UnixUs, 1_772_366_400_000_000.0),
            (Dates::Apple, 794_059_200.0),
            (Dates::AppleNs, 794_059_200_000_000_000.0),
            (Dates::AppleNs, 794_059_200.0),
            (Dates::Webkit, 13_416_840_000_000_000.0),
            (Dates::Ticks, 639_079_632_000_000_000.0),
        ] {
            assert_eq!(d.number(n), Some(ms), "{d:?}");
        }
        for s in ["2026-03-01T12:00:00Z", "2026-03-01T13:00:00+01:00", "2026-03-01 12:00:00.000+00:00"] {
            assert_eq!(written(s), Some(ms), "{s}");
        }
        for n in [1_772_366_400.0, 1_772_366_400_000.0, 1_772_366_400_000_000.0, 1_772_366_400_000_000_000.0] {
            assert_eq!(unix(n), Some(ms));
        }
    }

    #[test]
    fn no_date_is_none() {
        assert_eq!(Dates::Apple.number(0.0), None);
        assert_eq!(Dates::Apple.number(-63_114_076_800.0), None, "the year 1");
        assert_eq!(Dates::Apple.number(64_092_211_200.0), None, "the year 4001 and later");
        assert_eq!(written("soon"), None);
        assert!(written("20260301").is_some() && written("2026-03-01").is_some());
    }
}
