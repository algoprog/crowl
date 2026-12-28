//! Accounts the engine reads by itself: mail on a server, and calendars that have an address.

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use crowler_apps::MailServer;
use crowler_core::config::Account;
use crowler_core::source::{Done, Sink};
use crowler_core::{Found, Millis, hash64};
use serde_json::{Map, Value};

use crate::engine::Engine;

/// How an account is read when not by the app: said in its `with`.
pub enum Own<'a> {
    Mail { address: &'a str, server: &'a str },
    Calendar,
}

pub fn own(with: &Map<String, Value>) -> Option<Own<'_>> {
    match with.get("mail") {
        Some(m) => Some(Own::Mail { address: m["address"].as_str()?, server: m["server"].as_str()? }),
        None => with.get("calendar").filter(|c| c.as_bool() == Some(true)).map(|_| Own::Calendar),
    }
}

/// Tries what the user typed. Gives the name to show for it.
pub fn check(e: &Engine, own: &Own, secret: &str) -> Result<String> {
    match own {
        Own::Mail { address, server } => {
            ensure!(address.contains('@'), "This is not a mail address.");
            ensure!(!server.is_empty(), "The name of the mail server is missing.");
            // Google shows its app passwords in groups of four letters
            MailServer { address, server, password: &tight(secret) }.check()?;
            Ok(address.to_string())
        }
        Own::Calendar => {
            let c = crowler_files::events(&fetch(e, secret)?);
            ensure!(!c.name.is_empty() || !c.events.is_empty(), "There is no calendar at this address.");
            Ok(if c.name.is_empty() { "Calendar".into() } else { c.name })
        }
    }
}

/// Without the spaces an app password is shown with. Others keep theirs.
fn tight(secret: &str) -> String {
    let bare: String = secret.split_whitespace().collect();
    if bare.len() == 16 && bare.bytes().all(|c| c.is_ascii_alphanumeric()) { bare } else { secret.trim().into() }
}

pub fn read(e: &Engine, a: &Account, own: &Own, secret: &str, out: &mut dyn Sink) -> Result<Done> {
    ensure!(!secret.is_empty(), "The password is no longer in this computer's keychain. Sign in again in Settings, under Accounts.");
    match own {
        Own::Mail { address, server } => MailServer { address, server, password: &tight(secret) }.read(a, out),
        Own::Calendar => events(a, secret, &fetch(e, secret)?, out),
    }
}

/// The address itself is the secret: it is never in what goes wrong.
fn fetch(e: &Engine, address: &str) -> Result<Vec<u8>> {
    let address = address.trim();
    let address = address.strip_prefix("webcal://").map_or(address.to_string(), |rest| format!("https://{rest}"));
    let url = reqwest::Url::parse(&address).ok().filter(|u| u.scheme() == "https" || u.host_str().is_some_and(|h| h == "localhost" || h == "127.0.0.1")).context("The address of a calendar begins with https:// or webcal://.")?;
    let host = url.host_str().unwrap_or_default().to_string();
    e.on.block_on(async {
        let r = e.web.get(url).timeout(Duration::from_secs(60)).send().await.map_err(|_| anyhow::anyhow!("The calendar at {host} cannot be reached."))?;
        if !r.status().is_success() {
            bail!("The calendar at {host} is not there any more (error {}).", r.status().as_u16());
        }
        Ok(r.bytes().await.map_err(|_| anyhow::anyhow!("The calendar at {host} could not be read to its end."))?.to_vec())
    })
}

fn events(a: &Account, address: &str, bytes: &[u8], out: &mut dyn Sink) -> Result<Done> {
    let mark = format!("{:x}", hash64(&[&String::from_utf8_lossy(bytes), &a.days.to_string()]));
    if out.cursor() == mark {
        return Ok(Done::Part);
    }
    let c = crowler_files::events(bytes);
    ensure!(!c.name.is_empty() || !c.events.is_empty(), "There is no calendar at this address any more.");
    let since = if a.days == 0 { i64::MIN } else { crowler_core::now() - a.days as i64 * 86_400_000 };
    let host = reqwest::Url::parse(address.trim()).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let place = if a.name.is_empty() { c.name } else { a.name.clone() };
    let all = c.events.len() as u64;
    for (i, v) in c.events.into_iter().enumerate() {
        if out.stop() {
            return Ok(Done::Part);
        }
        // one that repeats goes on
        if v.read.created.is_some_and(|t| t < since) && !v.repeats {
            continue;
        }
        let mut f = Found::new(crowler_core::Kind::Event, v.id, v.read.title);
        f.place = place.clone();
        (f.author, f.people, f.created, f.modified, f.parts, f.extra) = (v.read.author, v.read.people, v.read.created, v.changed, v.read.parts, v.read.extra);
        f.open = f.created.map(|t| day(&host, t)).unwrap_or_default();
        f.version = format!("{:x}", hash64(&[&format!("{:?}{:?}{:?}{:?}", f.title, f.created, f.parts, f.people)]));
        out.put(f)?;
        out.progress(i as u64 + 1, all);
    }
    out.set_cursor(&mark);
    Ok(Done::Whole)
}

/// The page of a day, at the services whose pages have one.
fn day(host: &str, t: Millis) -> String {
    let d = jiff::Timestamp::from_millisecond(t).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    let day = d.strftime("%Y/%-m/%-d");
    match host {
        "calendar.google.com" => format!("https://calendar.google.com/calendar/r/day/{day}"),
        "outlook.office365.com" | "outlook.office.com" => format!("https://outlook.office.com/calendar/view/day/{day}"),
        "outlook.live.com" => format!("https://outlook.live.com/calendar/0/view/day/{day}"),
        _ => String::new(),
    }
}
