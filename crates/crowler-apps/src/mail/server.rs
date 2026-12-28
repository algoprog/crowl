//! Mail on a server, read the way mail programs do (IMAP). Folders are opened for reading only: nothing there is
//! marked as read, moved or deleted.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use crowler_core::config::Account;
use crowler_core::source::{Done, Sink};
use crowler_core::{hash64, now};
use imap::types::Flag;
use imap_proto::NameAttribute;
use rustls_platform_verifier::BuilderVerifierExt;
use serde::{Deserialize, Serialize};

use super::{Beside, VERSION, found, in_address, unwanted};
use crate::ledger::named;
use crate::times;

/// Of a longer message only the beginning is fetched, which has its words.
const LONG: u32 = 12_000_000;
const BEGINNING: u32 = 300_000;
/// Fetched together.
const MESSAGES: usize = 50;
const BYTES: u64 = 10_000_000;
/// Gmail locks out programs that fetch more than 2.5 GB in a day.
const DAY_AT_GMAIL: u64 = 1_500_000_000;

/// An account on a mail server.
pub struct Server<'a> {
    pub address: &'a str,
    pub password: &'a str,
    /// "imap.example.com", with its port when that is not the usual one.
    pub server: &'a str,
}

trait Line: Read + Write + Send {}
impl<T: Read + Write + Send> Line for T {}
type Session = imap::Session<Box<dyn Line>>;

/// How far each folder was read.
#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    how: String,
    folders: BTreeMap<String, Folder>,
    /// Bytes fetched on this day.
    #[serde(default)]
    day: (i64, u64),
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Folder {
    /// Numbers of messages mean something only as long as this stays the same.
    valid: u32,
    /// What the server said last: while it says the same, nothing is new.
    said: (u32, u32, u64),
    have: Numbers,
    starred: Numbers,
}

/// Numbers of messages, written as ranges: "1:500,502".
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "String", from = "String")]
struct Numbers(BTreeSet<u32>);
impl From<Numbers> for String {
    fn from(n: Numbers) -> String {
        ranges(n.0.iter().copied())
    }
}
impl From<String> for Numbers {
    fn from(s: String) -> Numbers {
        let range = |r: &str| -> Option<std::ops::RangeInclusive<u32>> {
            let (a, b) = r.split_once(':').unwrap_or((r, r));
            Some(a.parse().ok()?..=b.parse().ok()?)
        };
        Numbers(s.split(',').filter_map(range).flatten().collect())
    }
}
fn ranges(rising: impl Iterator<Item = u32>) -> String {
    let mut all: Vec<(u32, u32)> = vec![];
    for n in rising {
        match all.last_mut() {
            Some(l) if l.1 + 1 == n => l.1 = n,
            _ => all.push((n, n)),
        }
    }
    all.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}:{b}") }).collect::<Vec<_>>().join(",")
}

/// A folder as the server lists it.
struct Listed {
    /// As the server spells it.
    raw: String,
    /// For people: "Work / Invoices".
    name: String,
}

impl Server<'_> {
    /// Signs in, to see that the address and the password are right.
    pub fn check(&self) -> Result<()> {
        self.open()?.logout().ok();
        Ok(())
    }

    fn open(&self) -> Result<Session> {
        let (host, port) = match self.server.trim().rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, p.parse().context("The port of the mail server is not a number.")?),
            _ => (self.server.trim(), 993),
        };
        let at = (host, port).to_socket_addrs().map_err(|_| anyhow!("There is no mail server with the name “{host}”, or this computer is not online."))?;
        let s = at.into_iter().find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(20)).ok()).with_context(|| format!("The mail server “{host}” does not answer."))?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        s.set_write_timeout(Some(Duration::from_secs(90)))?;
        // a bridge on this computer (as Proton's) needs no secret line; everything else does
        let here = s.peer_addr().is_ok_and(|a| matches!(a.ip(), IpAddr::V4(i) if i.is_loopback()) || a.ip().is_loopback());
        let line: Box<dyn Line> = if here && port != 993 {
            Box::new(s)
        } else {
            let c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider())).with_safe_default_protocol_versions()?.with_platform_verifier()?.with_no_client_auth();
            let name = host.to_string().try_into().context("The name of the mail server is not right.")?;
            Box::new(rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(c), name)?, s))
        };
        let mut c = imap::Client::new(line);
        c.read_greeting().with_context(|| format!("“{host}” does not answer as a mail server does."))?;
        match c.login(self.address, self.password) {
            Ok(s) => Ok(s),
            Err((imap::Error::No(_) | imap::Error::Bad(_), _)) => bail!("The mail server does not accept this address or password.{}", if host.contains("gmail") || host.contains("googlemail") { " Google needs an app password here, not the one you sign in with." } else { "" }),
            Err((e, _)) => Err(e).context("The mail server did not let Crowler in."),
        }
    }

    /// The folders the user wants. At Gmail that is one with all mail, unless only some labels are wanted.
    fn folders(&self, s: &mut Session, a: &Account) -> Result<Vec<Listed>> {
        let all = s.list(Some(""), Some("*"))?;
        let mut found = vec![];
        for n in all.iter() {
            let is = |x: &NameAttribute| n.attributes().contains(x);
            if is(&NameAttribute::NoSelect) {
                continue;
            }
            let name = decoded(n.name());
            let name = n.delimiter().map_or(name.clone(), |d| name.split(d).collect::<Vec<_>>().join(" / "));
            let short = name.trim_start_matches("[Gmail] / ").trim_start_matches("[Google Mail] / ");
            let short = if short.eq_ignore_ascii_case("inbox") { "Inbox" } else { short };
            let l = Listed { raw: n.name().into(), name: short.into() };
            if is(&NameAttribute::All) && a.keep.is_empty() {
                return Ok(vec![l]);
            }
            let thrown = is(&NameAttribute::Trash) || is(&NameAttribute::Junk) || unwanted(&l.name);
            let wanted = if a.keep.is_empty() { !thrown } else { named(&a.keep, &[&l.name]) };
            if wanted && !named(&a.skip, &[&l.name]) {
                found.push(l);
            }
        }
        Ok(found)
    }

    /// Reads what is new since the last time, the newest first.
    pub fn read(&self, a: &Account, out: &mut dyn Sink) -> Result<Done> {
        let how = format!("{VERSION}|{}|{}|{}", a.days, a.keep.join("\n"), a.skip.join("\n"));
        let old: Cursor = serde_json::from_str(&out.cursor()).unwrap_or_default();
        // other wishes: what is no longer wanted goes, the rest is known by its number and stays
        let mut c = Cursor { how, ..old };
        let today = now() / 86_400_000;
        if c.day.0 != today {
            c.day = (today, 0);
        }
        let mut s = self.open()?;
        // Google's own additions: labels, and one folder with all mail
        let gmail = s.capabilities()?.has_str("X-GM-EXT-1");
        let folders = self.folders(&mut s, a)?;
        let since = times::since(a.days).map_or("ALL".into(), |t| format!("SINCE {}", jiff::Timestamp::from_millisecond(t).unwrap_or_default().strftime("%-d-%b-%Y")));

        c.folders.retain(|raw, f| {
            let there = folders.iter().any(|l| l.raw == *raw);
            if !there {
                f.have.0.iter().for_each(|n| out.gone(&ext(raw, f.valid, *n)));
            }
            there
        });
        // first what there is to do, so that people see how long it takes
        let mut todo: Vec<(&Listed, Vec<u32>)> = vec![];
        for l in &folders {
            let m = s.examine(&l.raw)?;
            let f = c.folders.entry(l.raw.clone()).or_default();
            let valid = m.uid_validity.unwrap_or(0);
            if f.valid != valid {
                f.have.0.iter().for_each(|n| out.gone(&ext(&l.raw, f.valid, *n)));
                *f = Folder { valid, ..Default::default() };
            }
            let says = (m.uid_next.unwrap_or(0), m.exists, m.highest_mod_seq.unwrap_or(0) ^ hash64(&[&since, &c.how]));
            if says == f.said && f.have.0.len() as u32 <= m.exists {
                continue;
            }
            let there: BTreeSet<u32> = if m.exists == 0 { BTreeSet::new() } else { s.uid_search(&since)?.into_iter().collect() };
            let starred: BTreeSet<u32> = if there.is_empty() { BTreeSet::new() } else { s.uid_search("FLAGGED")?.into_iter().filter(|n| there.contains(n)).collect() };
            for n in f.have.0.difference(&there) {
                out.gone(&ext(&l.raw, valid, *n));
            }
            let want: Vec<u32> = there.iter().rev().filter(|n| !f.have.0.contains(n) || f.starred.0.contains(n) != starred.contains(n)).copied().collect();
            f.have.0.retain(|n| there.contains(n));
            f.starred.0 = starred;
            // said again only when all of it is read
            f.said = if want.is_empty() { says } else { (0, 0, 0) };
            if !want.is_empty() {
                todo.push((l, want));
            }
        }
        out.set_cursor(&serde_json::to_string(&c)?);

        let all: usize = todo.iter().map(|t| t.1.len()).sum();
        let mut done = 0;
        for (l, want) in todo {
            s.examine(&l.raw)?;
            for some in want.chunks(400) {
                let mut sizes: Vec<(u32, u32)> = s.uid_fetch(set(some), "(UID RFC822.SIZE)")?.iter().filter_map(|m| Some((m.uid?, m.size.unwrap_or(0)))).collect();
                sizes.sort_by(|a, b| b.cmp(a));
                while !sizes.is_empty() {
                    if out.stop() {
                        return Ok(Done::Part);
                    }
                    if gmail && c.day.1 > DAY_AT_GMAIL {
                        out.warn("Gmail lets programs fetch only so much in a day. The older mails follow tomorrow.".into());
                        return Ok(Done::Part);
                    }
                    let long = sizes[0].1 > LONG;
                    let (mut n, mut bytes) = (0, 0u64);
                    while n < sizes.len() && n < MESSAGES && (sizes[n].1 > LONG) == long && (n == 0 || bytes + sizes[n].1 as u64 <= BYTES) {
                        bytes += sizes[n].1.min(if long { BEGINNING } else { LONG }) as u64;
                        n += 1;
                    }
                    let now_these: Vec<u32> = sizes.drain(..n).map(|x| x.0).collect();
                    let body = if long { format!("BODY.PEEK[]<0.{BEGINNING}>") } else { "BODY.PEEK[]".into() };
                    let got = s.uid_fetch(set(&now_these), format!("(UID FLAGS {body}{})", if gmail { " X-GM-LABELS" } else { "" }))?;
                    for m in got.iter() {
                        let (Some(uid), Some(raw)) = (m.uid, m.body()) else { continue };
                        let labels: Vec<String> = m.gmail_labels().into_iter().flatten().map(decoded).collect();
                        if named(&a.skip, &labels.iter().map(String::as_str).collect::<Vec<_>>()) {
                            continue;
                        }
                        let own: Vec<String> = labels.iter().filter(|x| !x.starts_with('\\')).cloned().collect();
                        // Google's own have a backslash before them, or two when they are quoted
                        let is = |x: &str| labels.iter().any(|y| y.starts_with('\\') && y.trim_start_matches('\\') == x);
                        let place = if !gmail || !a.keep.is_empty() { &l.name } else if let Some(o) = own.first() { o } else if is("Inbox") { "Inbox" } else if is("Sent") { "Sent" } else { "Archive" };
                        let beside = Beside { ext: ext(&l.raw, c.folders[&l.raw].valid, uid), place: format!("{} / {place}", self.address), starred: m.flags().contains(&Flag::Flagged), labels: own, ..Default::default() };
                        match found(raw, &beside, |id| self.link(id, gmail), out) {
                            Ok(Some(f)) => out.put(super::marked(f))?,
                            Ok(None) => {}
                            Err(_) => out.warn("A mail could not be read".into()),
                        }
                    }
                    if let Some(f) = c.folders.get_mut(&l.raw) {
                        f.have.0.extend(&now_these);
                    }
                    c.day.1 += bytes;
                    done += now_these.len();
                    out.progress(done as u64, all as u64);
                    out.set_cursor(&serde_json::to_string(&c)?);
                }
            }
        }
        s.logout().ok();
        Ok(Done::Part)
    }

    /// What opens a mail: Gmail in the browser, else the mail program of this computer.
    fn link(&self, id: &str, gmail: bool) -> String {
        let id = in_address(id);
        if gmail {
            format!("https://mail.google.com/mail/?authuser={}#search/rfc822msgid%3A{id}", in_address(self.address))
        } else if cfg!(target_os = "macos") {
            format!("message://%3C{id}%3E")
        } else {
            format!("mid:{id}")
        }
    }
}

fn set(numbers: &[u32]) -> String {
    ranges(numbers.iter().copied().collect::<BTreeSet<_>>().into_iter())
}

fn ext(folder: &str, valid: u32, uid: u32) -> String {
    format!("{:08x}:{valid}:{uid}", hash64(&[folder]) as u32)
}

/// Names of folders as IMAP writes them: letters beyond ASCII stand between "&" and "-", two bytes each, in Base64.
fn decoded(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('-').map(|e| e + i) else { return s.into() };
        let code = &rest[i + 1..end];
        if code.is_empty() {
            out.push('&');
        } else {
            let (mut bits, mut n, mut units) = (0u32, 0, vec![]);
            for c in code.bytes() {
                let v = match c {
                    b'A'..=b'Z' => c - b'A',
                    b'a'..=b'z' => c - b'a' + 26,
                    b'0'..=b'9' => c - b'0' + 52,
                    b'+' => 62,
                    b',' => 63,
                    _ => return s.into(),
                };
                bits = bits << 6 | v as u32;
                n += 6;
                if n >= 16 {
                    n -= 16;
                    units.push((bits >> n) as u16);
                    bits &= (1 << n) - 1;
                }
            }
            out.push_str(&String::from_utf16_lossy(&units));
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_names() {
        let n = Numbers([1, 2, 3, 7, 9, 10].into());
        assert_eq!(String::from(n.clone()), "1:3,7,9:10");
        assert_eq!(Numbers::from("1:3,7,9:10".to_string()), n);
        assert_eq!(Numbers::from(String::new()), Numbers::default());
        assert_eq!(set(&[9, 3, 2]), "2:3,9");
        assert_eq!(decoded("Entw&APw-rfe"), "Entwürfe");
        assert_eq!(decoded("R&AOk-ception &- Co"), "Réception & Co");
        assert_eq!(decoded("&ZeVnLIqe-"), "日本語");
        assert_eq!(decoded("plain"), "plain");
        assert_eq!(decoded("broken &x"), "broken &x");
    }
}
