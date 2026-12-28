//! Calendars as files (.ics): events, and tasks in calendars that have them.

use anyhow::Result;
use crowler_core::{Kind, Millis};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use super::cards::{Line, unfold};
use super::pack::Entry;
use super::{Desk, short, times, words};

/// `open` makes an address of the time an event starts.
pub fn read(files: &[&Entry], app: &str, open: fn(Option<Millis>) -> String, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("calendar", files)? else { return Ok(()) };
    for e in files {
        let mut calendar = e.stem().to_string();
        desk.file(e, |desk| {
            let mut now: Option<Vec<Line>> = None;
            // an event's alarm is not the event
            let mut inside = 0;
            let mut task = false;
            unfold(e.lines()?, &mut |l| {
                let kind = l.value.to_ascii_uppercase();
                match l.name.as_str() {
                    "X-WR-CALNAME" if now.is_none() && !l.value.trim().is_empty() => calendar = l.text(),
                    "BEGIN" if kind == "VEVENT" || kind == "VTODO" => {
                        task = kind == "VTODO";
                        inside = 0;
                        now = Some(vec![]);
                    }
                    "BEGIN" => inside += 1,
                    "END" if kind == "VEVENT" || kind == "VTODO" => {
                        if let Some(lines) = now.take() {
                            let place = format!("{app} / {calendar}");
                            if let Some(f) = one(&lines, task, &items, place, open) {
                                items.add(desk, f)?;
                            }
                        }
                    }
                    "END" => inside -= 1,
                    _ => {
                        if inside <= 0 && let Some(lines) = &mut now {
                            lines.push(l);
                        }
                    }
                }
                Ok(())
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

fn one(lines: &[Line], task: bool, items: &super::Items, place: String, open: fn(Option<Millis>) -> String) -> Option<crowler_core::Found> {
    let find = |n: &str| lines.iter().find(|l| l.name == n);
    let text = |n: &str| find(n).map(Line::text).unwrap_or_default();
    let status = text("STATUS").to_uppercase();
    if status == "CANCELLED" {
        return None;
    }
    let start = find("DTSTART").and_then(when);
    let title = text("SUMMARY");
    let id = match text("UID") {
        u if u.is_empty() => short(&[&title, &find("DTSTART").map(|l| l.value.clone()).unwrap_or_default()]),
        // one of a row that was moved
        u => find("RECURRENCE-ID").map_or(u.clone(), |r| format!("{u} {}", r.value)),
    };
    let mut f = items.make(if task { Kind::Task } else { Kind::Event }, &short(&[&id]), if title.is_empty() { "(no title)" } else { &title });
    f.place = place;
    f.modified = find("LAST-MODIFIED").and_then(when);
    f.open = open(start);
    let at = text("LOCATION");
    let mut said = text("DESCRIPTION");
    if said.contains("</") || said.contains("<br") {
        said = super::text::from_html(&said);
    }
    words(&mut f, &format!("{at}\n{said}"));
    for l in lines.iter().filter(|l| l.name == "ORGANIZER" || l.name == "ATTENDEE") {
        let who = l.param("CN").map(|c| c.trim_matches('"').to_string()).filter(|c| !c.is_empty()).unwrap_or_else(|| l.value.trim_start_matches("mailto:").trim_start_matches("MAILTO:").to_string());
        // a room or a calendar is not a person
        if !who.is_empty() && !who.ends_with("calendar.google.com") && !f.people.contains(&who) {
            f.people.push(who);
        }
    }
    if task {
        f.created = find("CREATED").and_then(when).or(start);
        f.extra.insert("status".into(), if status == "COMPLETED" || find("COMPLETED").is_some() { "done" } else { "open" }.into());
        if let Some(due) = find("DUE").and_then(when) {
            f.extra.insert("due".into(), due.into());
        }
    } else {
        f.created = start;
        if let Some(end) = find("DTEND").and_then(when) {
            f.extra.insert("end".into(), end.into());
        }
        if find("DTSTART").is_some_and(|l| l.value.len() == 8) {
            f.extra.insert("all_day".into(), 1.into());
        }
        if !at.is_empty() {
            f.extra.insert("where".into(), at.into());
        }
        if let Some(r) = find("RRULE").and_then(|l| l.value.split(';').find_map(|p| p.strip_prefix("FREQ=")).map(str::to_lowercase)) {
            f.extra.insert("repeats".into(), r.into());
        }
    }
    Some(f)
}

/// "20260301T120000Z", "20260301" (a day), and a time in a zone that is named beside it.
fn when(l: &Line) -> Option<Millis> {
    let v = l.value.trim();
    if let Some(utc) = v.strip_suffix('Z') {
        return at(utc, TimeZone::UTC);
    }
    if v.len() == 8 {
        return times::written(v);
    }
    at(v, l.param("TZID").and_then(|z| TimeZone::get(z.trim_matches('"')).ok()).unwrap_or_else(TimeZone::system))
}

fn at(v: &str, zone: TimeZone) -> Option<Millis> {
    DateTime::strptime("%Y%m%dT%H%M%S", v).ok()?.to_zoned(zone).ok().map(|z| z.timestamp().as_millisecond())
}
