//! Calendars and contacts kept as files, and dates as they are written in files.

use crowler_core::{Kind, Millis};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};

use crate::Res;
use crate::read::{Ctx, Read, Src};
use crate::text::decode;

/// A date in one of the forms files use: "2024-03-01", "2024-03-01T10:00:00Z", "2024:03:01 10:00:00" (photos),
/// "20240301T100000Z" (calendars), "D:20240301100000+01'00'" (PDF), "2024". Without a time zone it is local time.
pub(crate) fn when(s: &str) -> Option<Millis> {
    let s = s.trim().trim_start_matches("D:");
    if s.len() < 4 || !s.is_ascii() {
        return None;
    }
    if let Ok(t) = s.parse::<Timestamp>() {
        return sane(t.as_millisecond());
    }
    // the digits in order, then a zone
    let zone_at = s.char_indices().skip(10).find(|(i, c)| matches!(c, 'Z' | '+') || (*c == '-' && *i > 11 && (s.contains(':') || s.contains('T') || !s[..*i].contains('-')))).map(|(i, _)| i);
    let (body, zone) = zone_at.map_or((s, ""), |i| s.split_at(i));
    let body = body.split('.').next().unwrap_or(body);
    let d: Vec<i64> = {
        let digits: String = body.chars().filter(char::is_ascii_digit).collect();
        if digits.len() < 4 || digits.len() > 14 || !body.starts_with(|c: char| c.is_ascii_digit()) || body[..4].chars().any(|c| !c.is_ascii_digit()) {
            return None;
        }
        let part = |a: usize, b: usize, or: i64| digits.get(a..b).and_then(|x| x.parse().ok()).unwrap_or(or);
        vec![part(0, 4, 0), part(4, 6, 1), part(6, 8, 1), part(8, 10, 0), part(10, 12, 0), part(12, 14, 0)]
    };
    let civil = DateTime::new(d[0] as i16, d[1] as i8, d[2] as i8, d[3] as i8, d[4] as i8, (d[5] as i8).min(59), 0).ok()?;
    let zone: String = zone.chars().filter(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | 'Z')).collect();
    let tz = match zone.as_bytes() {
        [] => TimeZone::system(),
        [b'Z', ..] => TimeZone::UTC,
        [sign, rest @ ..] if rest.len() >= 2 => {
            let n = |r: std::ops::Range<usize>| zone.get(r).and_then(|x| x.parse::<i32>().ok()).unwrap_or(0);
            let sec = n(1..3) * 3600 + n(3..5) * 60;
            TimeZone::fixed(jiff::tz::Offset::from_seconds(if *sign == b'-' { -sec } else { sec }).ok()?)
        }
        _ => TimeZone::system(),
    };
    sane(civil.to_zoned(tz).ok()?.timestamp().as_millisecond())
}

/// Dates of 1904 or 0001 are a program's way of saying nothing.
fn sane(t: Millis) -> Option<Millis> {
    (-1_000_000_000_000..4_102_444_800_000).contains(&t).then_some(t).filter(|t| *t != 0)
}

/// One line of a calendar or contact file: name, its settings, value.
struct Line {
    name: String,
    with: Vec<(String, String)>,
    value: String,
}

impl Line {
    fn get(&self, k: &str) -> Option<&str> {
        self.with.iter().find(|w| w.0 == k).map(|w| w.1.as_str())
    }
}

fn lines(s: &str) -> Vec<Line> {
    // a line that begins with a space goes on from the one before
    let mut whole: Vec<String> = vec![];
    for l in s.lines() {
        let soft = whole.last().is_some_and(|w| w.ends_with('=') && w.to_uppercase().contains("QUOTED-PRINTABLE"));
        match whole.last_mut() {
            Some(w) if l.starts_with([' ', '\t']) => w.push_str(&l[1..]),
            Some(w) if soft => {
                w.pop();
                w.push_str(l);
            }
            _ => whole.push(l.into()),
        }
        if whole.len() > 2_000_000 {
            break;
        }
    }
    whole
        .into_iter()
        .filter_map(|l| {
            let (mut quoted, mut colon) = (false, None);
            for (i, c) in l.char_indices() {
                match c {
                    '"' => quoted = !quoted,
                    ':' if !quoted => {
                        colon = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let (head, value) = (&l[..colon?], &l[colon? + 1..]);
            let mut it = head.split(';');
            let name = it.next()?.rsplit('.').next()?.trim().to_uppercase();
            let with: Vec<(String, String)> = it.map(|w| w.split_once('=').map_or(("TYPE".into(), w.to_uppercase()), |(k, v)| (k.to_uppercase(), v.trim_matches('"').to_string()))).collect();
            let quoted = with.iter().any(|(_, v)| v.eq_ignore_ascii_case("quoted-printable"));
            let value = if quoted { crate::office::percent(&value.replace('%', "%25").replace('=', "%")) } else { value.to_string() };
            Some(Line { name, with, value })
        })
        .collect()
}

fn plain(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out.trim().into()
}

/// A time of a calendar, and how to write it.
fn time(l: &Line) -> Option<(Millis, String)> {
    let v = l.value.trim();
    let zone = l.get("TZID").and_then(|z| TimeZone::get(z.trim_start_matches('/')).ok());
    let day = v.len() == 8;
    let t = match zone {
        Some(z) if !v.ends_with('Z') && !day => {
            let d: DateTime = DateTime::strptime("%Y%m%dT%H%M%S", v).ok()?;
            d.to_zoned(z).ok()?.timestamp().as_millisecond()
        }
        _ => when(v)?,
    };
    let z = Zoned::new(Timestamp::from_millisecond(t).ok()?, TimeZone::system());
    Some((t, z.strftime(if day { "%A %-d %B %Y" } else { "%A %-d %B %Y, %H:%M" }).to_string()))
}

/// The name of a calendar, and the lines of each of its events.
fn blocks(s: &str) -> (String, Vec<Vec<Line>>) {
    let (mut name, mut all) = (String::new(), vec![]);
    let mut ev: Option<Vec<Line>> = None;
    let mut inner = 0u32;
    for l in lines(s) {
        match (l.name.as_str(), l.value.trim().to_uppercase().as_str()) {
            ("BEGIN", "VEVENT" | "VTODO" | "VJOURNAL") => ev = Some(vec![]),
            // alarms and the like inside an event
            ("BEGIN", _) if ev.is_some() => inner += 1,
            ("END", "VEVENT" | "VTODO" | "VJOURNAL") => all.extend(ev.take()),
            ("END", _) if ev.is_some() => inner = inner.saturating_sub(1),
            ("X-WR-CALNAME", _) if ev.is_none() => name = plain(&l.value),
            _ => {
                if inner == 0 && let Some(e) = &mut ev {
                    e.push(l);
                }
            }
        }
    }
    (name, all)
}

pub(crate) fn calendar(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let (name, all) = blocks(&decode(&src.all(64 << 20)?));
    let mut out = cx.text();
    r.title = name;
    for ev in &all {
        event(ev, all.len() == 1, &mut out, r);
        if out.full() {
            break;
        }
    }
    r.note("events", all.len());
    if all.len() != 1 {
        // a whole calendar has no date and no one name of its own
        r.kind = Some(Kind::Document);
        r.created = None;
    }
    r.parts = out.done();
    Ok(())
}

/// A calendar, with each event by itself.
pub struct Calendar {
    pub name: String,
    pub events: Vec<Event>,
}
pub struct Event {
    /// The same each time the calendar is read.
    pub id: String,
    pub read: Read,
    pub changed: Option<Millis>,
    pub repeats: bool,
}

/// Reads a calendar (.ics) that is kept as one item for each event.
pub fn events(bytes: &[u8]) -> Calendar {
    let (name, all) = blocks(&decode(&bytes[..bytes.len().min(64 << 20)]));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let events = all.iter().map(|ev| {
        let get = |k: &str| ev.iter().find(|l| l.name == k).map(|l| l.value.trim()).unwrap_or_default();
        let mut read = Read { kind: Some(Kind::Event), ..Default::default() };
        let mut out = crate::text::Sections::new(100_000, until);
        event(ev, true, &mut out, &mut read);
        read.parts = out.done();
        // one day of a repeating event that was changed has the name of the others, and its own date
        let id = [get("UID"), get("RECURRENCE-ID")].iter().filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join("/");
        let id = if id.is_empty() { format!("{}{:?}", read.title, read.created) } else { id };
        Event { id, read, changed: when(get("LAST-MODIFIED")).or(when(get("DTSTAMP"))), repeats: !get("RRULE").is_empty() }
    });
    Calendar { name, events: events.collect() }
}

/// How often an event comes back: "Repeats every 2 weeks on Monday, Friday until 1 March 2027".
fn repeats(rule: &str) -> Option<String> {
    let get = |k: &str| rule.split(';').find_map(|p| p.trim().strip_prefix(k)?.strip_prefix('='));
    let unit = match get("FREQ")? { "DAILY" => "day", "WEEKLY" => "week", "MONTHLY" => "month", "YEARLY" => "year", _ => return None };
    let mut s = match get("INTERVAL").and_then(|n| n.parse::<u32>().ok()) {
        Some(n) if n > 1 => format!("Repeats every {n} {unit}s"),
        _ => format!("Repeats every {unit}"),
    };
    const DAYS: [(&str, &str); 7] = [("MO", "Monday"), ("TU", "Tuesday"), ("WE", "Wednesday"), ("TH", "Thursday"), ("FR", "Friday"), ("SA", "Saturday"), ("SU", "Sunday")];
    let days: Vec<&str> = get("BYDAY").into_iter().flat_map(|d| d.split(',')).filter_map(|d| DAYS.iter().find(|x| d.trim().ends_with(x.0)).map(|x| x.1)).collect();
    if !days.is_empty() {
        s += &format!(" on {}", days.join(", "));
    }
    if let Some(u) = get("UNTIL").and_then(when).and_then(|t| Timestamp::from_millisecond(t).ok()) {
        s += &format!(" until {}", Zoned::new(u, TimeZone::system()).strftime("%-d %B %Y"));
    }
    Some(s)
}

/// `alone`: the file holds only this one, so it has its name.
fn event(ev: &[Line], alone: bool, out: &mut crate::text::Sections, r: &mut Read) {
    let get = |k: &str| ev.iter().find(|l| l.name == k);
    let words = |k: &str| get(k).map(|l| plain(&l.value)).unwrap_or_default();
    let start = get("DTSTART").or(get("DUE")).and_then(time);
    out.at(start.as_ref().map_or("", |s| s.1.as_str()));
    let title = words("SUMMARY");
    if !title.is_empty() {
        out.line(&title);
    }
    if let Some((t, at)) = &start {
        r.created = Some(*t);
        let end = get("DTEND").and_then(time).map(|e| format!(" to {}", e.1)).unwrap_or_default();
        out.line(&format!("{at}{end}"));
    }
    if alone {
        r.title = title;
        r.note("place", words("LOCATION"));
    }
    if let Some(often) = get("RRULE").and_then(|l| repeats(&l.value)) {
        out.line(&often);
    }
    for (k, label) in [("LOCATION", "Where: "), ("URL", "Link: "), ("STATUS", "Status: "), ("CATEGORIES", "Category: ")] {
        let v = words(k);
        if !v.is_empty() {
            out.line(&format!("{label}{v}"));
        }
    }
    let mut who = vec![];
    for l in ev.iter().filter(|l| matches!(l.name.as_str(), "ORGANIZER" | "ATTENDEE")).take(200) {
        let mail = l.value.trim().trim_start_matches("mailto:").trim_start_matches("MAILTO:");
        let name = l.get("CN").map(plain).filter(|n| !n.is_empty()).unwrap_or(mail.to_string());
        if l.name == "ORGANIZER" {
            r.author = name.clone();
        }
        r.person(&name);
        if !who.contains(&name) {
            who.push(name);
        }
    }
    if !who.is_empty() {
        out.line(&format!("With: {}", who.join(", ")));
    }
    let about = words("DESCRIPTION");
    if !about.is_empty() {
        out.line(&crowler_page::line(&about));
    }
}

pub(crate) fn contacts(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = decode(&src.all(128 << 20)?);
    let mut out = cx.text();
    let mut n = 0u32;
    let mut card: Vec<Line> = vec![];
    for l in lines(&s) {
        match (l.name.as_str(), l.value.trim().to_uppercase().as_str()) {
            ("BEGIN", "VCARD") => card.clear(),
            ("END", "VCARD") => {
                n += 1;
                contact(&card, &mut out, r);
                if out.full() {
                    break;
                }
            }
            // a face, a sound or a key, as thousands of letters
            ("PHOTO" | "LOGO" | "SOUND" | "KEY", _) => {}
            _ => card.push(l),
        }
    }
    r.note("contacts", n);
    if n == 1 {
        r.title = r.people.first().cloned().unwrap_or_default();
    } else {
        r.kind = Some(Kind::Document);
    }
    r.parts = out.done();
    Ok(())
}

fn contact(card: &[Line], out: &mut crate::text::Sections, r: &mut Read) {
    let list = |v: &str| plain(&v.replace("\\;", "\u{1}").split(';').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ").replace('\u{1}', ";"));
    let get = |k: &str| card.iter().find(|l| l.name == k);
    let name = get("FN").map(|l| plain(&l.value)).filter(|n| !n.is_empty()).unwrap_or_else(|| {
        // family; given; middle; before; after
        let v = get("N").map(|l| l.value.clone()).unwrap_or_default();
        let p: Vec<&str> = v.split(';').map(str::trim).collect();
        [3, 1, 2, 0, 4].iter().filter_map(|i| p.get(*i)).filter(|x| !x.is_empty()).copied().collect::<Vec<_>>().join(" ")
    });
    out.at(&name);
    out.line(&name);
    r.person(&name);
    for l in card {
        let label = match l.name.as_str() {
            "NICKNAME" => "Also called",
            "ORG" => "Works at",
            "TITLE" | "ROLE" => "Job",
            "TEL" => "Phone",
            "EMAIL" => "Email",
            "ADR" => "Address",
            "URL" => "Website",
            "BDAY" => "Birthday",
            "NOTE" => "Note",
            "CATEGORIES" => "Groups",
            _ => continue,
        };
        let v = if l.name == "NOTE" { plain(&l.value) } else { list(&l.value) };
        if !v.is_empty() {
            out.line(&format!("{label}: {v}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calendar_event_by_event() {
        let ics = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Team\r\nBEGIN:VEVENT\r\nUID:1@x\r\nDTSTART:20260302T090000Z\r\nDTEND:20260302T093000Z\r\nSUMMARY:Stand-up\r\nLOCATION:Room 2\\, first floor\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,FR;UNTIL=20270301T000000Z\r\nATTENDEE;CN=Ana Li:mailto:ana@x.org\r\nLAST-MODIFIED:20260101T000000Z\r\nBEGIN:VALARM\r\nDESCRIPTION:Beep\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:1@x\r\nRECURRENCE-ID:20260316T090000Z\r\nDTSTART:20260316T100000Z\r\nSUMMARY:Stand-up\\, later\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let c = events(ics.as_bytes());
        assert_eq!((c.name.as_str(), c.events.len()), ("Team", 2));
        let (a, b) = (&c.events[0], &c.events[1]);
        let text = format!("{:?}", a.read.parts);
        assert!(a.repeats && a.read.title == "Stand-up" && a.read.people == ["Ana Li"] && a.changed == when("20260101T000000Z") && a.read.created == when("20260302T090000Z"));
        assert!(text.contains("Repeats every 2 weeks on Monday, Friday until") && text.contains("Room 2, first floor") && !text.contains("Beep"), "{text}");
        assert!(!b.repeats && b.read.title == "Stand-up, later" && a.id != b.id);
        assert!(events(b"<html>no</html>").events.is_empty());
    }

    #[test]
    fn dates_in_files() {
        let t = 1_709_287_200_000; // 1 March 2024, 10:00 UTC
        for s in ["2024-03-01T10:00:00Z", "20240301T100000Z", "D:20240301110000+01'00'", "2024-03-01T05:00:00-05:00", "2024:03:01 10:00:00+00:00", "D:20240301100000Z00'00'"] {
            assert_eq!(when(s), Some(t), "{s}");
        }
        assert!(when("2024").is_some() && when("2024-03").is_some() && when("2024-03-01").is_some() && when("2024:03:01 10:00:00").is_some());
        assert!(when("0000:00:00 00:00:00").is_none() && when("soon").is_none() && when("").is_none() && when("1904-01-01T00:00:00Z").is_none() && when("99999999999999").is_none());
    }
}
