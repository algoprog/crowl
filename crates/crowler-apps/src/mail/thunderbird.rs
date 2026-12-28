//! Thunderbird: a long file for each folder, message after message ("mbox"), or a file for each ("maildir").
//!
//! A long file that only grew is read from where it ended the last time. Once a week, and when it shrank, all of it is
//! gone through, because a message that was deleted or starred is only marked in place.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, hash64};
use mail_parser::MessageParser;
use serde::{Deserialize, Serialize};

use super::{Beside, VERSION, found, in_address, too_old, unwanted};
use crate::db::{Db, plain, text};
use crate::here::{Here, Os, stamp};
use crate::ledger::{Ledger, skipped};

const WEEK: i64 = 7 * 86_400_000;
/// A message longer than this is not kept in memory as a whole: its end is attachments.
const LARGEST: usize = 60_000_000;

pub struct Thunderbird {
    pub here: Here,
}

struct Folder {
    path: PathBuf,
    /// Its name in the ledger and before each of its messages.
    key: String,
    place: String,
    account: String,
    maildir: bool,
}

/// How far a long file was read.
#[derive(Serialize, Deserialize)]
struct Place {
    size: u64,
    /// The last bytes before that, to see that it only grew.
    end: String,
    /// When all of it was gone through.
    whole: i64,
}

impl Thunderbird {
    fn profiles(&self) -> Vec<PathBuf> {
        let roots: &[&str] = match self.here.os {
            Os::Mac => &["~/Library/Thunderbird/Profiles"],
            Os::Windows => &["%APPDATA%/Thunderbird/Profiles"],
            Os::Linux => &["~/.thunderbird", "~/snap/thunderbird/common/.thunderbird", "~/.var/app/org.mozilla.Thunderbird/.thunderbird"],
        };
        roots.iter().flat_map(|r| self.here.find(&format!("{r}/*"))).filter(|p| p.join("Mail").is_dir() || p.join("ImapMail").is_dir()).collect()
    }

    fn folders(&self) -> Vec<Folder> {
        let mut all = vec![];
        for p in self.profiles() {
            let names = accounts(&p);
            for kind in ["Mail", "ImapMail"] {
                for account in fs::read_dir(p.join(kind)).into_iter().flatten().flatten().map(|d| d.path()).filter(|d| d.is_dir()) {
                    let below = format!("{kind}/{}", account.file_name().unwrap_or_default().to_string_lossy());
                    let name = names.get(&below).cloned().unwrap_or_else(|| account.file_name().unwrap_or_default().to_string_lossy().into_owned());
                    let profile = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    within(&account, &format!("{profile}/{below}"), &name, &[], &mut all);
                }
            }
        }
        all.sort_by(|a, b| a.key.cmp(&b.key));
        all
    }
}

/// The folders in a folder: "Work" (or "Work/cur") is one, and those below it are in "Work.sbd".
fn within(dir: &Path, key: &str, account: &str, above: &[String], all: &mut Vec<Folder>) {
    for f in fs::read_dir(dir).into_iter().flatten().flatten().map(|d| d.path()) {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(n) = name.strip_suffix(".sbd") {
            within(&f, &format!("{key}/{n}"), account, &[above, &[n.to_string()]].concat(), all);
            continue;
        }
        let maildir = f.is_dir() && f.join("cur").is_dir();
        // a long file has its list of messages beside it, or starts as one does
        if !maildir && !(f.is_file() && Path::new(&name).extension().is_none_or(|e| !["msf", "dat", "html", "json", "sqlite", "txt"].iter().any(|x| e == *x)) && (dir.join(format!("{name}.msf")).exists() || starts_with_from(&f))) {
            continue;
        }
        let path = [above, std::slice::from_ref(&name)].concat().join(" / ");
        let path = path.trim_start_matches("[Gmail] / ").replace("INBOX", "Inbox");
        all.push(Folder { path: f, key: format!("{key}/{name}"), place: format!("{account} / {path}"), account: account.into(), maildir });
    }
}

fn starts_with_from(f: &Path) -> bool {
    let mut b = [0u8; 5];
    fs::File::open(f).and_then(|mut f| f.read_exact(&mut b)).is_ok() && &b == b"From "
}

/// The names of the accounts, by their folders, from the profile's settings.
fn accounts(profile: &Path) -> HashMap<String, String> {
    let prefs = fs::read_to_string(profile.join("prefs.js")).unwrap_or_default();
    let all: HashMap<&str, &str> = prefs.lines().filter_map(|l| l.strip_prefix("user_pref(\"mail.server.")?.trim_end().strip_suffix("\");")?.split_once("\", \"")).collect();
    all.iter().filter_map(|(k, dir)| Some((dir.strip_prefix("[ProfD]")?.to_string(), all.get(format!("{}.name", k.strip_suffix(".directory-rel")?).as_str())?.to_string()))).collect()
}

/// Names of people whose mails carry only their address.
fn names(profile: &Path) -> HashMap<String, String> {
    let read = |f: &Path| -> Result<HashMap<String, String>> {
        let d = Db::open(f)?;
        let mut q = d.prepare("SELECT lower(e.value), n.value FROM properties e JOIN properties n ON n.card = e.card AND n.name = 'DisplayName' WHERE e.name IN ('PrimaryEmail', 'SecondEmail') AND n.value <> ''")?;
        Ok(q.query_map([], |r| Ok((text(r, 0), text(r, 1))))?.flatten().collect())
    };
    ["history.sqlite", "abook.sqlite"].iter().map(|n| profile.join(n)).filter(|f| f.exists()).filter_map(|f| read(&f).ok()).flatten().collect()
}

impl Reader for Thunderbird {
    fn id(&self) -> &str {
        "thunderbird"
    }
    fn name(&self) -> &str {
        "Thunderbird"
    }
    fn about(&self) -> &str {
        "Mail of every account in Thunderbird that is kept on this computer, with attachments by name and their pictures"
    }
    fn access(&self) -> Access {
        if self.profiles().is_empty() { Access::Absent } else { Access::Ready }
    }
    fn watch(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self.folders().iter().filter_map(|f| f.path.parent().map(Path::to_path_buf)).collect();
        dirs.dedup();
        dirs
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let mut ledger = Ledger::open(out, how, VERSION);
        let names: HashMap<String, String> = self.profiles().iter().flat_map(|p| names(p)).collect();
        let folders = self.folders();
        let mut wrong = 0;
        for (i, f) in folders.iter().enumerate() {
            if out.stop() {
                return Ok(ledger.close(out, false));
            }
            let short = f.place.strip_prefix(&f.account).unwrap_or(&f.place).trim_start_matches(" / ");
            if unwanted(short) || skipped(how, &[&f.place, short, &f.account]) {
                continue;
            }
            let read = if f.maildir { maildir(f, how, &names, &mut ledger, out) } else { mbox(f, how, &names, &mut ledger, out) };
            match read {
                Ok(true) => {}
                Ok(false) => return Ok(ledger.close(out, false)),
                Err(_) => {
                    wrong += 1;
                    ledger.failed(&f.key);
                }
            }
            out.progress(i as u64 + 1, folders.len() as u64);
        }
        if wrong > 0 {
            out.warn(format!("Thunderbird: {wrong} of {} folders could not be read", folders.len()));
        }
        Ok(ledger.close(out, true))
    }
}

/// What Thunderbird notes above each message: 1 read, 4 starred, 8 deleted.
fn status(raw: &[u8]) -> u32 {
    let head = &raw[..raw.len().min(1000)];
    let name = b"X-Mozilla-Status: ";
    head.windows(name.len()).position(|w| w == name).and_then(|i| u32::from_str_radix(String::from_utf8_lossy(head.get(i + name.len()..i + name.len() + 4)?).trim(), 16).ok()).unwrap_or(1)
}

/// What was done with a message.
#[derive(Clone, Copy)]
struct Flags {
    starred: bool,
    unread: bool,
}

/// Hands in one message. What it is called, and nothing when it is not wanted.
fn one(f: &Folder, raw: &[u8], Flags { starred, unread }: Flags, how: &AppSource, names: &HashMap<String, String>, seen: &mut HashSet<String>, out: &mut dyn Sink) -> Result<Option<String>> {
    let Some(head) = MessageParser::default().parse_headers(raw) else { return Ok(None) };
    // a message without an id is known by its first lines
    let id = head.message_id().map(str::to_string).unwrap_or_else(|| format!("{:?}{:?}{:?}", head.date(), head.subject(), head.from()));
    let ext = format!("{}:{:016x}", f.key, hash64(&[&id]));
    if !seen.insert(ext.clone()) {
        return Ok(None);
    }
    // a look at its marks and its length is enough to know that it did not change
    let version = format!("{:x}", hash64(&[&format!("{VERSION}{}{starred}{unread}{}", raw.len(), f.place)]));
    if out.version(&ext).is_some_and(|v| v == version) {
        out.same(&ext);
        return Ok(Some(ext));
    }
    let beside = Beside { ext: ext.clone(), place: f.place.clone(), starred, unread, ..Default::default() };
    let Some(mut item) = found(raw, &beside, |id| format!("mid:{}", in_address(id)), out)?.filter(|i| !too_old(how.days, i.created)) else { return Ok(None) };
    named(&mut item, names);
    item.version = version;
    out.put(item)?;
    Ok(Some(ext))
}

fn named(f: &mut Found, names: &HashMap<String, String>) {
    for p in f.people.iter_mut().chain(std::iter::once(&mut f.author)) {
        if let Some(n) = names.get(&p.to_lowercase()) {
            *p = n.clone();
        }
    }
}

fn mbox(f: &Folder, how: &AppSource, names: &HashMap<String, String>, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<bool> {
    let mark = stamp(&f.path);
    let now = crowler_core::now();
    let mut file = fs::File::open(&f.path).map_err(|e| anyhow::anyhow!(plain(&e)))?;
    let size = file.metadata()?.len();
    let mut have = vec![];
    let mut from = 0;
    let mut whole = now;
    if let Some(u) = ledger.before(&f.key)
        && let Ok(p) = serde_json::from_value::<Place>(u.state.clone())
        && now - p.whole < WEEK
        && !u.mark.is_empty()
    {
        if u.mark == mark {
            ledger.same(&f.key, &mark);
            return Ok(true);
        }
        if p.size < size && ends(&mut file, p.size).is_some_and(|e| e == p.end) {
            have = u.items(&f.key);
            from = p.size;
            whole = p.whole;
        }
    }
    let mut seen: HashSet<String> = have.iter().cloned().collect();
    file.seek(SeekFrom::Start(from))?;
    let mut r = BufReader::with_capacity(1 << 18, file);
    let mut done = from;
    let mut raw: Vec<u8> = vec![];
    let mut line: Vec<u8> = vec![];
    // where the message in `raw` starts, once one did
    let mut started = None;
    let mut empty_before = true;
    loop {
        line.clear();
        let n = r.read_until(b'\n', &mut line)?;
        let next = line.starts_with(b"From ") && (empty_before || line.starts_with(b"From - "));
        if (n == 0 || next) && started.is_some() {
            let s = status(&raw);
            if s & 8 == 0
                && let Some(ext) = one(f, &raw, Flags { starred: s & 4 != 0, unread: s & 1 == 0 }, how, names, &mut seen, out)?
            {
                have.push(ext);
            }
            raw.clear();
            if out.stop() && n > 0 {
                if from == 0 && ledger.before(&f.key).is_some_and(|u| !u.items(&f.key).is_empty()) {
                    // a folder that was known: what comes after is still there, and it is gone through anew
                    ledger.failed(&f.key);
                    return Ok(false);
                }
                // on from here the next time
                let file = r.into_inner();
                let place = Place { size: done, end: ends(&mut { file }, done).unwrap_or_default(), whole };
                ledger.keep(out, &f.key, format!("until {done}"), have, serde_json::to_value(place)?);
                return Ok(false);
            }
        }
        if n == 0 {
            break;
        }
        if next {
            started = Some(done);
        } else if started.is_some() && raw.len() < LARGEST {
            // ">From " stands for a line of the message that starts with "From "
            raw.extend_from_slice(if line.starts_with(b">From ") { &line[1..] } else { &line });
        }
        done += n as u64;
        empty_before = line.trim_ascii().is_empty();
    }
    let place = Place { size: done, end: ends(&mut r.into_inner(), done).unwrap_or_default(), whole };
    ledger.keep(out, &f.key, if done == size { mark } else { String::from("grown") }, have, serde_json::to_value(place)?);
    Ok(true)
}

fn ends(file: &mut fs::File, at: u64) -> Option<String> {
    let from = at.saturating_sub(128);
    let mut b = vec![0; (at - from) as usize];
    file.seek(SeekFrom::Start(from)).ok()?;
    file.read_exact(&mut b).ok()?;
    Some(format!("{:x}", hash64(&[&String::from_utf8_lossy(&b)])))
}

/// A file for each message, named after what was done with it: "1772366400.x:2,FS" (F starred, S read, T thrown away).
fn maildir(f: &Folder, how: &AppSource, names: &HashMap<String, String>, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<bool> {
    let mut files: Vec<PathBuf> = ["cur", "new"].iter().flat_map(|d| fs::read_dir(f.path.join(d)).into_iter().flatten().flatten().map(|f| f.path())).filter(|p| p.is_file()).collect();
    files.sort();
    let mark = format!("{:x}", hash64(&[&files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n")]));
    if ledger.same(&f.key, &mark) {
        return Ok(true);
    }
    let (mut have, mut seen) = (vec![], HashSet::new());
    for p in files.iter().rev() {
        if out.stop() {
            ledger.failed(&f.key);
            return Ok(false);
        }
        let raw = fs::read(p).map_err(|e| anyhow::anyhow!(plain(&e)))?;
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let flags = name.rsplit_once("2,").map(|x| x.1.to_string());
        let s = status(&raw);
        let (starred, read, gone) = flags.map_or((s & 4 != 0, s & 1 != 0, s & 8 != 0), |f| (f.contains('F'), f.contains('S'), f.contains('T')));
        if !gone && let Some(ext) = one(f, &raw, Flags { starred, unread: !read }, how, names, &mut seen, out)? {
            have.push(ext);
        }
    }
    ledger.keep(out, &f.key, mark, have, serde_json::Value::Null);
    Ok(true)
}
