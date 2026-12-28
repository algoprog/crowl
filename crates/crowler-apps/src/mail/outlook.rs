//! Outlook for Mac, in its older form ("legacy Outlook"): the messages as they came from the server, a file each.
//! The new Outlook keeps its mail in a closed form: there, the user signs in to the account inside Crowler.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::hash64;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::Value;

use super::{Beside, VERSION, found, in_address, marked, too_old, unwanted};
use crate::db::{Db, number, plain, text, yes};
use crate::here::{Here, Os, needs_full_disk, stamp};
use crate::ledger::{Ledger, skipped};

pub struct Outlook {
    pub here: Here,
}

const PROFILES: &str = "~/Library/Group Containers/UBF8T346G9.Office/Outlook/Outlook 15 Profiles/*/Data";

impl Outlook {
    fn stores(&self) -> Vec<PathBuf> {
        self.here.find(PROFILES).into_iter().filter(|d| d.join("Message Sources").is_dir()).collect()
    }
}

/// What the store's own list says of a message, by its id.
struct Known {
    folder: String,
    unread: bool,
    flagged: bool,
}

fn index(file: &Path) -> Result<HashMap<String, Known>> {
    let d = Db::open(file)?;
    if !d.has("Mail", "Message_MessageID") {
        return Ok(HashMap::new());
    }
    let (join, folder) = if d.has("Folders", "Folder_Name") && d.has("Mail", "Record_FolderID") { ("LEFT JOIN Folders f ON f.Record_RecordID = m.Record_FolderID", "f.Folder_Name") } else { ("", "NULL") };
    let mut q = d.prepare(&format!("SELECT m.Message_MessageID, {folder}, {}, {} FROM Mail m {join}", d.col("Mail", "m", &["Message_ReadFlag"]), d.col("Mail", "m", &["Record_FlagStatus"])))?;
    let rows = q.query_map([], |r| Ok((text(r, 0).trim_matches(['<', '>']).to_string(), Known { folder: text(r, 1), unread: number(r, 2) == Some(0.0), flagged: yes(r, 3) })))?;
    Ok(rows.flatten().collect())
}

impl Reader for Outlook {
    fn id(&self) -> &str {
        "outlook"
    }
    fn name(&self) -> &str {
        "Outlook"
    }
    fn about(&self) -> &str {
        "Mail in the older Outlook for Mac (\"legacy Outlook\"). For the new one, sign in to your account inside Crowler"
    }
    fn access(&self) -> Access {
        if self.here.os != Os::Mac || self.here.app("Microsoft Outlook.app").is_none() {
            return Access::Absent;
        }
        if !self.here.full_disk() {
            return needs_full_disk();
        }
        if !self.stores().is_empty() {
            return Access::Ready;
        }
        Access::Needs {
            what: "Sign in to Outlook inside Crowler".into(),
            how: "The new Outlook keeps its mail in a form that no other app can read. Open Settings, Accounts in Crowler and sign in to your Outlook account there: your mail is then read from the account itself.".into(),
            settings: None,
        }
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.stores()
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let mut ledger = Ledger::open(out, how, VERSION);
        let mut wrong = 0;
        for store in self.stores() {
            let index = index(&store.join("Outlook.sqlite")).unwrap_or_default();
            let files: Vec<PathBuf> = walkdir::WalkDir::new(store.join("Message Sources")).into_iter().flatten().map(|e| e.path().to_path_buf()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("olk15MsgSource"))).collect();
            let all = files.len() as u64;
            for (i, f) in files.iter().enumerate() {
                if out.stop() {
                    return Ok(ledger.close(out, false));
                }
                let key = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                // what the list says of it was kept with the message's id the last time
                let id = ledger.before(&key).and_then(|u| u.state.as_str().map(str::to_string)).unwrap_or_default();
                let of = |id: &str| index.get(id).map(|k| format!("{}{}{}", k.folder, k.unread, k.flagged)).unwrap_or_default();
                let mark = |id: &str| format!("{} {:x}", stamp(f), hash64(&[&of(id)]) as u32);
                if ledger.same(&key, &mark(&id)) {
                    continue;
                }
                match one(f, &key, &index, how, out) {
                    Ok((id, item)) => {
                        let names = item.iter().map(|i| i.ext.clone()).collect();
                        if let Some(item) = item {
                            out.put(item)?;
                        }
                        let mark = mark(&id);
                        ledger.keep(out, &key, mark, names, Value::String(id));
                    }
                    Err(_) => {
                        wrong += 1;
                        ledger.failed(&key);
                    }
                }
                if i % 200 == 0 {
                    out.progress(i as u64, all);
                }
            }
        }
        if wrong > 0 {
            out.warn(format!("Outlook: {wrong} messages could not be read"));
        }
        Ok(ledger.close(out, true))
    }
}

/// The message starts after some bytes of Outlook's own: at the first line that is a header.
fn start(all: &[u8]) -> Option<usize> {
    const FIRST: [&str; 12] = ["received:", "return-path:", "from:", "date:", "subject:", "to:", "message-id:", "mime-version:", "delivered-to:", "authentication-results:", "content-type:", "arc-seal:"];
    let head = &all[..all.len().min(4096)];
    (0..head.len()).find(|i| {
        let rest = &head[*i..];
        FIRST.iter().any(|f| rest.len() > f.len() && rest[..f.len()].eq_ignore_ascii_case(f.as_bytes())) && (*i == 0 || !head[i - 1].is_ascii_alphanumeric() && head[i - 1] != b'-')
    })
}

fn one(f: &Path, key: &str, index: &HashMap<String, Known>, how: &AppSource, out: &mut dyn Sink) -> Result<(String, Option<crowler_core::Found>)> {
    let all = fs::read(f).map_err(|e| anyhow::anyhow!(plain(&e)))?;
    let from = start(&all).ok_or_else(|| anyhow::anyhow!("no message in it"))?;
    let raw = &all[from..];
    let id = mail_parser::MessageParser::default().parse_headers(raw).and_then(|m| m.message_id().map(str::to_string)).unwrap_or_default();
    let known = index.get(&id);
    let folder = known.map_or("", |k| k.folder.as_str());
    if unwanted(folder) || skipped(how, &[folder]) {
        return Ok((id, None));
    }
    let beside = Beside { ext: key.into(), place: if folder.is_empty() { "Outlook".into() } else { folder.into() }, starred: known.is_some_and(|k| k.flagged), unread: known.is_some_and(|k| k.unread), ..Default::default() };
    let item = found(raw, &beside, |id| format!("message://%3C{}%3E", in_address(id)), out)?;
    Ok((id, item.filter(|i| !too_old(how.days, i.created)).map(marked)))
}
