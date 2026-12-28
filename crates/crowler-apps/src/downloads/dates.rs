//! Dates as services write them for people: in many languages and orders, with the time zone as letters.

use crowler_core::Millis;
use jiff::civil::{Date, DateTime};
use jiff::tz::{Offset, TimeZone};

use crate::times;

/// The first letters of the months, in the languages these downloads come in most.
const MONTHS: [&[&str]; 12] = [
    &["jan", "ene", "gen", "janv", "sty", "янв", "oca", "tammi", "led"],
    &["feb", "fév", "fev", "févr", "lut", "фев", "şub", "helmi", "úno"],
    &["mar", "mär", "maa", "mrt", "мар", "bře"],
    &["apr", "abr", "avr", "kwi", "апр", "nis", "huhti", "dub"],
    &["may", "mai", "mag", "mei", "maj", "maí", "мая", "май", "touko", "kvě"],
    &["jun", "giu", "juin", "cze", "июн", "haz", "kesä", "čer"],
    &["jul", "lug", "juil", "lip", "июл", "tem", "heinä"],
    &["aug", "ago", "aoû", "aou", "sie", "авг", "ağu", "elo", "srp"],
    &["sep", "set", "wrz", "сен", "eyl", "syys", "zář"],
    &["oct", "okt", "ott", "out", "paź", "окт", "eki", "loka", "říj"],
    &["nov", "lis", "ноя", "kas", "marras"],
    &["dec", "dez", "dic", "déc", "gru", "дек", "ara", "joulu", "pro"],
];

/// Hours from UTC.
const ZONES: [(&str, f64); 30] = [
    ("UTC", 0.0), ("GMT", 0.0), ("Z", 0.0), ("WET", 0.0), ("WEST", 1.0), ("BST", 1.0), ("CET", 1.0), ("MEZ", 1.0), ("CEST", 2.0), ("MESZ", 2.0), ("EET", 2.0), ("EEST", 3.0), ("MSK", 3.0), ("TRT", 3.0), ("IST", 5.5), ("HKT", 8.0), ("SGT", 8.0), ("JST", 9.0), ("KST", 9.0), ("AEST", 10.0), ("AEDT", 11.0), ("NZST", 12.0), ("NZDT", 13.0), ("EST", -5.0), ("EDT", -4.0), ("CST", -6.0), ("CDT", -5.0), ("MST", -7.0), ("MDT", -6.0), ("PST", -8.0),
];

/// A date and a time without a zone, in UTC.
pub fn utc(s: &str) -> Option<Millis> {
    let s = s.trim();
    let s = s.strip_suffix(" UTC").or(s.strip_suffix("[UTC]")).unwrap_or(s).trim_end_matches('Z');
    // with a zone it says itself what it is
    if let Ok(t) = s.replacen(' ', "T", 1).parse::<jiff::Timestamp>() {
        return Some(t.as_millisecond());
    }
    match s.replacen(' ', "T", 1).parse::<DateTime>() {
        Ok(d) => at(d, Some(0.0)),
        Err(_) => times::written(s).or_else(|| loose(s)),
    }
}

/// "Wed Oct 10 20:19:24 +0000 2018"
pub fn posted(s: &str) -> Option<Millis> {
    jiff::Zoned::strptime("%a %b %d %H:%M:%S %z %Y", s).ok().map(|z| z.timestamp().as_millisecond()).or_else(|| times::written(s))
}

/// The zone is in hours from UTC; without one it is this computer's.
fn at(d: DateTime, zone: Option<f64>) -> Option<Millis> {
    let tz = match zone {
        Some(h) => TimeZone::fixed(Offset::from_seconds((h * 3600.0) as i32).ok()?),
        None => TimeZone::system(),
    };
    Some(d.to_zoned(tz).ok()?.timestamp().as_millisecond())
}

/// A date written for people: "Jan 13, 2024, 6:57:09 PM PST", "13.01.2024, 18:57:09 MEZ", "2024年1月13日 18:57".
pub fn loose(s: &str) -> Option<Millis> {
    if s.len() > 120 {
        return None;
    }
    let s = s.replace(['\u{202f}', '\u{a0}', '\u{2009}', '\u{200e}'], " ");
    let s = s.trim();
    if let Some(t) = times::written(s).filter(|_| s.len() >= 10 && s.starts_with(|c: char| c.is_ascii_digit())) {
        return Some(t);
    }
    let (day, clock, rest) = split(s);
    let d = date(day)?;
    let Some((mut h, m, sec)) = clock else { return at(d.to_datetime(jiff::civil::Time::midnight()), None) };
    // "6:57:09 PM PST", "18:57:09 MEZ", "오후" and "下午" stand before the time
    let letters = rest.to_lowercase().replace(['.', ' '], "");
    let before = day.to_lowercase();
    let pm = letters.starts_with("pm") || ["오후", "下午", "午後"].iter().any(|p| before.contains(p));
    let am = letters.starts_with("am") || ["오전", "上午", "午前"].iter().any(|p| before.contains(p));
    if pm && h < 12 {
        h += 12;
    } else if am && h == 12 {
        h = 0;
    }
    let zone = rest.split(|c: char| c.is_whitespace() || c == '(' || c == ')').filter(|w| !w.is_empty()).find_map(zone);
    at(d.at(h, m, sec, 0), zone)
}

fn zone(word: &str) -> Option<f64> {
    let w = word.trim_matches([',', '.']);
    if let Some((_, h)) = ZONES.iter().find(|(n, _)| *n == w) {
        return Some(*h);
    }
    if w == "PDT" {
        return Some(-7.0);
    }
    // "GMT+01:00", "UTC-3", "+0200"
    let n = w.trim_start_matches("GMT").trim_start_matches("UTC").replace('\u{2212}', "-");
    let sign = if n.starts_with('-') { -1.0 } else if n.starts_with('+') { 1.0 } else { return None };
    let n = &n[1..];
    let (h, m) = match n.split_once(':') {
        Some((h, m)) => (h, m),
        None if n.len() == 4 => n.split_at(2),
        None => (n, "0"),
    };
    let (h, m): (f64, f64) = (h.parse().ok()?, m.parse().ok()?);
    (h < 15.0).then_some(sign * (h + m / 60.0))
}

type Clock = (i8, i8, i8);

/// What stands before the time, the time, and what comes after.
fn split(s: &str) -> (&str, Option<Clock>, &str) {
    let b = s.as_bytes();
    for (i, _) in s.match_indices(':') {
        let from = b[..i].iter().rposition(|c| !c.is_ascii_digit()).map_or(0, |n| n + 1);
        let Ok(h) = s[from..i].parse::<i8>() else { continue };
        let two = |at: usize| s.get(at..at + 2).and_then(|n| n.parse::<i8>().ok());
        let Some(m) = two(i + 1) else { continue };
        if h > 23 || m > 59 || from == 0 {
            continue;
        }
        let mut end = i + 3;
        let mut sec = 0;
        if b.get(end) == Some(&b':') && let Some(n) = two(end + 1) {
            sec = n.min(59);
            end += 3;
        }
        return (&s[..from], Some((h, m, sec)), &s[end..]);
    }
    (s, None, "")
}

fn date(s: &str) -> Option<Date> {
    let numbers: Vec<i16> = s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty() && n.len() < 5).filter_map(|n| n.parse().ok()).collect();
    let month = s.split(|c: char| !c.is_alphabetic()).filter(|w| w.chars().count() > 2).find_map(|w| {
        let w = w.to_lowercase();
        // the longest beginning that fits: "juil" before "jui", "mars" and not "marras"
        MONTHS.iter().enumerate().flat_map(|(i, all)| all.iter().map(move |m| (i, *m))).filter(|(_, m)| w.starts_with(m)).max_by_key(|(_, m)| m.len()).map(|(i, _)| i as i8 + 1)
    });
    let (y, m, d) = match (month, numbers.as_slice()) {
        (Some(m), [y, d, ..]) if *y > 99 => (*y, m, *d),
        (Some(m), [d, y, ..]) => (*y, m, *d),
        (None, [y, m, d, ..]) if *y > 99 => (*y, *m as i8, *d),
        (None, [a, b, y, ..]) if *b > 12 => (*y, *a as i8, *b),
        (None, [d, m, y, ..]) => (*y, *m as i8, *d),
        _ => return None,
    };
    Date::new(if y < 100 { y + 2000 } else { y }, m, d as i8).ok()
}

/// The day in a table that has nothing but days, all in one order: "3/14/26" and "14/03/2026". `month_first` comes from `months_first`.
pub fn day(s: &str, month_first: bool) -> Option<Millis> {
    let n: Vec<i16> = s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).filter_map(|n| n.parse().ok()).collect();
    let s = s.trim();
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return day(&format!("{}-{}-{}", &s[..4], &s[4..6], &s[6..]), month_first);
    }
    let [a, b, c] = n.as_slice() else { return loose(s) };
    let (y, m, d) = if *a > 99 { (*a, *b, *c) } else if month_first { (*c, *a, *b) } else { (*c, *b, *a) };
    let y = if y < 100 { y + 2000 } else { y };
    at(Date::new(y, m as i8, d as i8).ok()?.at(12, 0, 0, 0), None)
}

/// Whether days are written with the month first: a number over 12 in one place or the other tells. When none does, they are.
pub fn months_first<'s>(days: impl Iterator<Item = &'s str>) -> bool {
    for d in days {
        let mut n = d.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<u16>().ok());
        match (n.next(), n.next()) {
            (Some(a), Some(_)) if a > 12 && a < 32 => return false,
            (Some(a), Some(b)) if a < 13 && b > 12 => return true,
            _ => {}
        }
    }
    true
}

/// When an archive was made, by the date in its name: "takeout-20260301T120000Z-001.zip", "instagram-ana-2026-03-01-x.zip".
pub fn in_name(name: &str) -> Option<Millis> {
    let digits = |s: &str, n: usize| s.get(..n).is_some_and(|d| d.bytes().all(|b| b.is_ascii_digit()));
    for (i, _) in name.match_indices("20") {
        let s = &name[i..];
        if i > 0 && name.as_bytes()[i - 1].is_ascii_digit() {
            continue;
        }
        let parts = if digits(s, 8) && !s.as_bytes().get(8).is_some_and(u8::is_ascii_digit) {
            let clock = s.get(8..15).filter(|c| c.starts_with('T') && digits(&c[1..], 6));
            Some((s[..4].to_string(), s[4..6].to_string(), s[6..8].to_string(), clock.map(|c| c[1..].to_string())))
        } else if digits(s, 4) && s.as_bytes().get(4) == Some(&b'-') && s.get(5..7).is_some_and(|m| digits(m, 2)) && s.as_bytes().get(7) == Some(&b'-') && s.get(8..10).is_some_and(|d| digits(d, 2)) {
            Some((s[..4].to_string(), s[5..7].to_string(), s[8..10].to_string(), None))
        } else {
            None
        };
        let Some((y, m, d, clock)) = parts else { continue };
        let n = |s: &str| s.parse::<i8>().unwrap_or(0);
        let (h, min, sec) = clock.map_or((12, 0, 0), |c| (n(&c[..2]).min(23), n(&c[2..4]).min(59), n(&c[4..6]).min(59)));
        if let Ok(d) = Date::new(y.parse().unwrap_or(0), n(&m), n(&d)) {
            return at(d.at(h, min, sec, 0), Some(0.0));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Millis = 1_772_366_400_000;

    #[test]
    fn the_same_moment_in_many_languages() {
        for s in [
            "Mar 1, 2026, 12:00:00 PM UTC",
            "Mar 1, 2026, 12:00:00\u{202f}PM GMT",
            "Mar 1, 2026, 4:00:00 AM PST",
            "01.03.2026, 13:00:00 MEZ",
            "01/03/2026, 13:00:00 CET",
            "1 mars 2026, 13:00:00 UTC+1",
            "1 mrt 2026 13:00:00 CET",
            "1 mar 2026, 13:00:00 CET",
            "1. März 2026, 13:00:00 MEZ",
            "2026年3月1日 21:00:00 JST",
            "2026. 3. 1. 오후 9:00:00 KST",
            "Sunday, March 1, 2026 at 12:00:00\u{202f}PM UTC",
            "Sunday, 1 March 2026 at 12:00:00 UTC",
            "1 мар. 2026 г., 15:00:00 MSK",
            "Sunday March 1,2026 12:00 PM GMT",
            "2026-03-01T12:00:00Z",
        ] {
            assert_eq!(loose(s), Some(T), "{s}");
        }
        for s in ["", "no date", "x".repeat(200).as_str(), "12:00", "Season 1: Pilot"] {
            assert_eq!(loose(s), None, "{s}");
        }
        assert_eq!(utc("2026-03-01 12:00:00"), Some(T));
        assert_eq!(utc("2026-03-01 12:00:00 UTC"), Some(T));
        assert_eq!(utc("2026-03-01T12:00:00Z[UTC]"), Some(T));
        assert_eq!(utc("2026-03-01T14:00:00+02:00"), Some(T));
        assert_eq!(posted("Sun Mar 01 12:00:00 +0000 2026"), Some(T));
    }

    #[test]
    fn days_in_one_order() {
        assert!(months_first(["3/4/26", "3/14/26"].into_iter()) && !months_first(["3/4/26", "14/3/26"].into_iter()));
        assert_eq!(day("3/14/26", true), day("14/03/2026", false));
        assert_eq!(day("2026-03-14", true), day("14/03/2026", false));
        assert_eq!(day("20260314", true), day("14/03/2026", false));
    }

    #[test]
    fn archives_carry_their_date() {
        assert_eq!(in_name("takeout-20260301T120000Z-3-001.zip"), Some(T));
        assert_eq!(in_name("instagram-ana.li-2026-03-01-Xy12.zip"), Some(T));
        assert_eq!(in_name("package.zip"), None);
        assert_eq!(in_name("photo-12020260301.zip"), None);
    }
}
