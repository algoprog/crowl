//! Apple Mail: a file for each message, and an index that knows the mailboxes and what was read and flagged.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::hash64;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::json;

use super::{Beside, VERSION, found, in_address, marked, too_old, unwanted};
use crate::db::{Db, number, plain, text, whole, yes};
use crate::here::Here;
use crate::ledger::{Ledger, skipped};
use crate::times;

pub struct AppleMail {
    pub here: Here,
}

/// What the index says about a message.
#[derive(Default)]
struct Known {
    unread: bool,
    flagged: bool,
    deleted: bool,
    date: Option<i64>,
    labels: Vec<String>,
}

impl AppleMail {
    /// The newest form of the store: "V10". Older ones stay behind when Mail moves on.
    fn root(&self) -> Option<PathBuf> {
        let number = |p: &PathBuf| p.file_name().and_then(|n| n.to_string_lossy().trim_start_matches('V').parse::<u32>().ok()).unwrap_or(0);
        self.here.find("~/Library/Mail/V*").into_iter().filter(|p| p.is_dir()).max_by_key(number)
    }

    /// The names of the accounts, by the id that their folder has.
    fn accounts(&self) -> HashMap<String, String> {
        let file = self.here.path("~/Library/Accounts/Accounts4.sqlite");
        let read = || -> Result<HashMap<String, String>> {
            let d = Db::open(&file)?;
            let name = d.any("ZACCOUNT", "a", &["ZACCOUNTDESCRIPTION"]);
            let user = d.any("ZACCOUNT", "a", &["ZUSERNAME"]);
            let above = if d.has("ZACCOUNT", "ZPARENTACCOUNT") { "LEFT JOIN ZACCOUNT p ON p.Z_PK = a.ZPARENTACCOUNT" } else { "" };
            let theirs = if above.is_empty() { "NULL".into() } else { d.any("ZACCOUNT", "p", &["ZACCOUNTDESCRIPTION"]) };
            let mut q = d.prepare(&format!("SELECT a.ZIDENTIFIER, coalesce({name}, {theirs}, {user}, '') FROM ZACCOUNT a {above}"))?;
            Ok(q.query_map([], |r| Ok((text(r, 0).to_uppercase(), text(r, 1))))?.flatten().collect())
        };
        if file.exists() { read().unwrap_or_default() } else { HashMap::new() }
    }
}

fn index(file: &Path) -> Result<HashMap<i64, Known>> {
    let d = Db::open(file)?;
    let col = |n: &str| d.col("messages", "m", &[n]);
    let mut all: HashMap<i64, Known> = HashMap::new();
    {
        let mut q = d.prepare(&format!("SELECT m.ROWID, {}, {}, {}, {} FROM messages m", col("read"), col("flagged"), col("deleted"), d.col("messages", "m", &["date_received", "date_sent"])))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            all.insert(whole(r, 0), Known { unread: number(r, 1) == Some(0.0), flagged: yes(r, 2), deleted: yes(r, 3), date: number(r, 4).and_then(times::unix), labels: vec![] });
        }
    }
    // Gmail keeps every message once, in "All Mail", and says elsewhere which mailboxes it is in
    if d.has("labels", "mailbox_id") && d.has("labels", "message_id") {
        let mut q = d.prepare("SELECT l.message_id, b.url FROM labels l JOIN mailboxes b ON b.ROWID = l.mailbox_id ORDER BY b.url")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(k) = all.get_mut(&whole(r, 0)) {
                let url = text(r, 1);
                let path = url.split("://").nth(1).and_then(|u| u.split_once('/')).map_or("", |u| u.1);
                k.labels.push(shown(&percent_encoding::percent_decode_str(path).decode_utf8_lossy().replace('/', " / ")));
            }
        }
    }
    Ok(all)
}

/// "INBOX" is how servers call it.
fn shown(folder: &str) -> String {
    let f = folder.trim_start_matches("[Gmail] / ").trim_start_matches("[Google Mail] / ");
    if f == "INBOX" { "Inbox".into() } else { f.replace("INBOX / ", "") }
}

/// The folders that hold messages, each with the name of its mailbox: ".../Work.mbox/2026.mbox/<id>/Data/3/Messages".
fn folders(root: &Path, accounts: &HashMap<String, String>) -> Vec<(PathBuf, String, String)> {
    let mut all = vec![];
    let mut walk = walkdir::WalkDir::new(root).into_iter();
    while let Some(e) = walk.next() {
        let Ok(e) = e else { continue };
        if !e.file_type().is_dir() {
            continue;
        }
        let name = e.file_name().to_string_lossy();
        if name == "Attachments" || name == "MailData" {
            walk.skip_current_dir();
        } else if name == "Messages" {
            walk.skip_current_dir();
            let below = e.path().strip_prefix(root).unwrap_or(e.path());
            let mut parts = below.iter().map(|p| p.to_string_lossy());
            let account = parts.next().map(|a| accounts.get(&a.to_uppercase()).cloned().unwrap_or_default()).unwrap_or_default();
            let boxes: Vec<String> = parts.filter_map(|p| p.strip_suffix(".mbox").or(p.strip_suffix(".imapmbox")).map(str::to_string)).collect();
            all.push((e.path().to_path_buf(), account, shown(&boxes.join(" / "))));
        }
    }
    all
}

impl Reader for AppleMail {
    fn id(&self) -> &str {
        "apple-mail"
    }
    fn name(&self) -> &str {
        "Apple Mail"
    }
    fn about(&self) -> &str {
        "Mail of every account in Mail, with attachments by name and their pictures"
    }
    fn access(&self) -> Access {
        self.here.access(&["~/Library/Mail/V*".into()], &[])
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.root().map(|r| r.join("MailData")).into_iter().collect()
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let mut ledger = Ledger::open(out, how, VERSION);
        let Some(root) = self.root() else { return Ok(ledger.close(out, true)) };
        let file = root.join("MailData/Envelope Index");
        // without the index there are still the messages: only what was read and flagged is not known
        let index = if file.exists() { index(&file).unwrap_or_default() } else { HashMap::new() };
        let folders = folders(&root, &self.accounts());
        let (mut done, mut wrong) = (0, 0);
        // the newest messages have the highest numbers
        let mut lists: Vec<(String, String, BTreeMap<i64, PathBuf>)> = vec![];
        for (dir, account, mailbox) in folders {
            let place = [account.as_str(), &mailbox].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" / ");
            if unwanted(&mailbox) || skipped(how, &[&place, &mailbox, &account]) {
                continue;
            }
            let mut files = BTreeMap::new();
            for f in fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()) {
                let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let Some(id) = name.strip_suffix(".emlx").and_then(|n| n.trim_end_matches(".partial").parse::<i64>().ok()) else { continue };
                // a message that was fetched in part, and then as a whole, can be there twice
                if !name.contains(".partial") || !files.contains_key(&id) {
                    files.insert(id, f);
                }
            }
            if !files.is_empty() {
                lists.push((dir.strip_prefix(&root).unwrap_or(&dir).to_string_lossy().into_owned(), place, files));
            }
        }
        lists.sort_by_key(|l| std::cmp::Reverse(l.2.keys().next_back().copied()));
        let all: u64 = lists.iter().map(|l| l.2.len() as u64).sum();
        for (key, place, files) in lists {
            let mut names = vec![];
            let mut marks = vec![];
            let before: HashMap<String, String> = ledger.before(&key).map(|u| u.items(&key).into_iter().zip(u.state.as_array().into_iter().flatten().filter_map(|m| m.as_str().map(str::to_string))).collect()).unwrap_or_default();
            for (id, f) in files.iter().rev() {
                if out.stop() {
                    // the rest of this folder is looked at the next time, all of it
                    ledger.failed(&key);
                    return Ok(ledger.close(out, false));
                }
                done += 1;
                if done % 200 == 0 {
                    out.progress(done, all);
                }
                let none = Known::default();
                let k = index.get(id).unwrap_or(&none);
                if k.deleted || too_old(how.days, k.date) || k.labels.iter().any(|l| skipped(how, &[l])) {
                    continue;
                }
                let ext = id.to_string();
                let partial = f.to_string_lossy().ends_with(".partial.emlx");
                let mark = format!("{:x}", hash64(&[&place, &k.labels.join("|"), &format!("{}{}{partial}", k.unread, k.flagged)]) as u32);
                if before.get(&ext) == Some(&mark) {
                    names.push(ext);
                    marks.push(mark);
                    continue;
                }
                let beside = Beside { ext: ext.clone(), place: if k.labels.is_empty() { place.clone() } else { place.rsplit_once(" / ").map_or(String::new(), |p| format!("{} / ", p.0)) + &k.labels[0] }, starred: k.flagged, unread: k.unread, labels: k.labels.clone(), files: if partial { attachments(f, *id) } else { vec![] } };
                match one(f, &beside, how, out) {
                    Ok(Some(item)) => {
                        if out.version(&ext).is_some_and(|v| v == item.version) {
                            out.same(&ext);
                        } else {
                            out.put(item)?;
                        }
                        names.push(ext);
                        marks.push(mark);
                    }
                    Ok(None) => {}
                    Err(_) => wrong += 1,
                }
            }
            let mark = format!("{:x}", hash64(&[&names.join(" "), &marks.join(" ")]));
            ledger.keep(out, &key, mark, names, json!(marks));
        }
        if wrong > 0 {
            out.warn(format!("Apple Mail: {wrong} of {all} messages could not be read"));
        }
        Ok(ledger.close(out, true))
    }
}

/// What was fetched of a message's attachments lies in a folder of its own.
fn attachments(f: &Path, id: i64) -> Vec<PathBuf> {
    let Some(dir) = f.parent().and_then(Path::parent) else { return vec![] };
    walkdir::WalkDir::new(dir.join("Attachments").join(id.to_string())).max_depth(4).sort_by_file_name().into_iter().flatten().filter(|e| e.file_type().is_file()).map(|e| e.path().to_path_buf()).collect()
}

fn one(f: &Path, beside: &Beside, how: &AppSource, out: &mut dyn Sink) -> Result<Option<crowler_core::Found>> {
    let all = fs::read(f).map_err(|e| anyhow::anyhow!(plain(&e)))?;
    // a line with the length of the message, the message, and a list of Mail's own notes
    let (head, rest) = all.split_at(all.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1));
    let length: usize = String::from_utf8_lossy(head).trim().parse()?;
    let raw = &rest[..length.min(rest.len())];
    let item = found(raw, beside, |id| format!("message://%3C{}%3E", in_address(id)), out)?;
    Ok(item.filter(|i| !too_old(how.days, i.created)).map(marked))
}
