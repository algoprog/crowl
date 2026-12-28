//! Dates as pages, feeds and servers write them.

use crowler_core::Millis;
use jiff::{Timestamp, civil, tz::TimeZone};

pub fn read(s: &str) -> Option<Millis> {
    let s = s.trim();
    if s.len() < 4 || s.len() > 60 {
        return None;
    }
    let t = s
        .parse::<Timestamp>()
        .ok()
        .or_else(|| jiff::fmt::rfc2822::parse(s).ok().map(|z| z.timestamp()))
        .or_else(|| zone_without_colon(s))
        .or_else(|| s.parse::<civil::DateTime>().ok().or_else(|| s.parse::<civil::Date>().ok().map(|d| d.at(0, 0, 0, 0))).or_else(|| spelled(s)).and_then(|d| d.to_zoned(TimeZone::UTC).ok()).map(|z| z.timestamp()))?;
    // years no web page is from are somebody's empty field
    let ms = t.as_millisecond();
    (ms > 0 && ms < crowler_core::now() + 366 * 86_400_000).then_some(ms)
}

/// "2024-05-12T10:00:00+0200", which many sites write.
fn zone_without_colon(s: &str) -> Option<Timestamp> {
    let n = s.len();
    let b = s.as_bytes();
    if n < 19 || !s.is_ascii() || !matches!(b[n - 5], b'+' | b'-') || !b[n - 4..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    format!("{}:{}", &s[..n - 2], &s[n - 2..]).parse().ok()
}

fn spelled(s: &str) -> Option<civil::DateTime> {
    if s.len() == 4 || s.len() == 7 {
        // "2024" and "2024-05"
        let (y, m) = s.split_once('-').unwrap_or((s, "1"));
        return civil::Date::new(y.parse().ok()?, m.parse().ok()?, 1).ok().map(|d| d.at(0, 0, 0, 0));
    }
    ["%B %d, %Y", "%b %d, %Y", "%d %B %Y", "%d %b %Y", "%d.%m.%Y", "%Y/%m/%d", "%Y-%m-%d %H:%M"].iter().find_map(|f| {
        let t = jiff::fmt::strtime::parse(f, s).ok()?;
        t.to_datetime().ok().or_else(|| t.to_date().ok().map(|d| d.at(0, 0, 0, 0)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_they_come() {
        let day = 1_715_472_000_000; // 2024-05-12
        for s in ["2024-05-12", "2024-05-12T00:00:00Z", "2024-05-12T02:00:00+02:00", "2024-05-12T02:00:00+0200", "Sun, 12 May 2024 00:00:00 GMT", "May 12, 2024", "12 May 2024", "12.05.2024", "2024-05-12T02:00+02:00", "2024-05-12 00:00"] {
            assert_eq!(read(s), Some(day), "{s}");
        }
        for s in ["", "soon", "0001-01-01", "1970-01-01", "2999-01-01", "yesterday at noon"] {
            assert_eq!(read(s), None, "{s}");
        }
    }
}
