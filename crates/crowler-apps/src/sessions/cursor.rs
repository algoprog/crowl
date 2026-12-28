//! Cursor: all talks of all projects in one database of names and values (JSON).

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::{About, Talk, VERSION, Who, each, hand_in};
use crate::db::{self, Db, text};
use crate::here::{Here, from_file_url};
use crate::ledger::Ledger;
use crate::times;

pub struct Cursor {
    pub here: Here,
}

impl Cursor {
    fn user(&self) -> PathBuf {
        self.here.data().join("Cursor/User")
    }
    fn file(&self) -> PathBuf {
        self.user().join("globalStorage/state.vscdb")
    }

    /// Older versions do not say which project a talk belongs to; each project's own database lists its talks.
    fn folders(&self) -> HashMap<String, String> {
        let mut all = HashMap::new();
        for dir in std::fs::read_dir(self.user().join("workspaceStorage")).into_iter().flatten().flatten().map(|d| d.path()) {
            let Some(folder) = workspace(&dir) else { continue };
            let Ok(d) = Db::open(&dir.join("state.vscdb")) else { continue };
            let list = d.query_row("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = 'composer.composerData'", [], |r| Ok(text(r, 0))).unwrap_or_default();
            let list: Value = serde_json::from_str(&list).unwrap_or_default();
            for c in list["allComposers"].as_array().into_iter().flatten().filter_map(|c| c["composerId"].as_str()) {
                all.insert(c.to_string(), folder.clone());
            }
        }
        all
    }
}

/// The folder a window of VS Code or Cursor was opened with, as its storage says.
pub fn workspace(dir: &std::path::Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("workspace.json")).ok()?).ok()?;
    let address = v["folder"].as_str().or(v["workspace"].as_str())?;
    let path = from_file_url(address)?;
    // a list of several folders is a file in one of them
    Some(path.strip_suffix(".code-workspace").and_then(|p| Some(p.rsplit_once(['/', '\\'])?.0.to_string())).unwrap_or(path))
}

impl Reader for Cursor {
    fn id(&self) -> &str {
        "cursor"
    }
    fn name(&self) -> &str {
        "Cursor"
    }
    fn about(&self) -> &str {
        "Chats with the agent in Cursor, for every project"
    }
    fn access(&self) -> Access {
        if self.file().is_file() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.user().join("globalStorage")]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let mut ledger = Ledger::open(out, how, VERSION);
        // its settings are in the same file: it changes far more often than the talks
        if ledger.untouched(&db::mark(&self.file())) {
            return Ok(ledger.close(out, true));
        }
        let d = Db::open(&self.file())?;
        if !d.has_table("cursorDiskKV") {
            return Ok(ledger.close(out, true));
        }
        let mut q = d.prepare("SELECT substr(key, 14), json_extract(v, '$.lastUpdatedAt') || '.' || length(v), json_extract(v, '$.workspaceIdentifier.uri.fsPath') FROM (SELECT key, CAST(value AS TEXT) AS v FROM cursorDiskKV WHERE key >= 'composerData:' AND key < 'composerData;') WHERE json_valid(v) ORDER BY json_extract(v, '$.lastUpdatedAt') DESC")?;
        let talks: Vec<(String, String, String)> = q.query_map([], |r| Ok((text(r, 0), text(r, 1), text(r, 2))))?.flatten().collect();
        let folders = if talks.iter().any(|t| t.2.is_empty()) { self.folders() } else { HashMap::new() };
        let read = |(id, mark, folder): &(String, String, String), ledger: &mut Ledger, out: &mut dyn Sink| {
            if ledger.same(id, mark) {
                return Ok(());
            }
            let folder = if folder.is_empty() { folders.get(id).cloned().unwrap_or_default() } else { folder.clone() };
            let t = talk(&d, id, folder)?;
            let about = About { assistant: "Cursor".into(), extra: json!({"app": "Cursor"}).as_object().cloned().unwrap_or_default(), ..Default::default() };
            hand_in(&self.here, how, id, mark, &t, &about, ledger, out)
        };
        Ok(each(self.name(), &talks, ledger, out, read, |t| t.0.clone()))
    }
}

fn talk(d: &Db, id: &str, folder: String) -> Result<Talk> {
    let value = |key: &str| d.query_row("SELECT CAST(value AS TEXT) FROM cursorDiskKV WHERE key = ?1", [key], |r| Ok(text(r, 0)));
    let c: Value = serde_json::from_str(&value(&format!("composerData:{id}"))?)?;
    let mut t = Talk { id: id.into(), folder, created: times::json(&c["createdAt"]), modified: times::json(&c["lastUpdatedAt"]), ..Default::default() };
    if let Some(name) = c["name"].as_str() {
        t.titled(1, name);
    }
    // the messages are in rows of their own; the talk says in which order (older ones hold them)
    let mut q = d.prepare("SELECT key, CAST(value AS TEXT) FROM cursorDiskKV WHERE key >= ?1 AND key < ?2")?;
    let mut bubbles: Vec<Value> = q.query_map([format!("bubbleId:{id}:"), format!("bubbleId:{id};")], |r| Ok((text(r, 0), text(r, 1))))?.flatten().filter_map(|(k, v)| {
        let mut v: Value = serde_json::from_str(&v).ok()?;
        v["bubbleId"] = json!(k.rsplit(':').next()?);
        Some(v)
    }).collect();
    if bubbles.is_empty() {
        bubbles = c["conversation"].as_array().cloned().unwrap_or_default();
    } else {
        let mut order: Vec<Value> = c["fullConversationHeadersOnly"].as_array().cloned().unwrap_or_default();
        if order.is_empty() {
            let mut q = d.prepare("SELECT CAST(value AS TEXT) FROM cursorDiskKV WHERE key >= ?1 AND key < ?2 ORDER BY length(key), key")?;
            for chunk in q.query_map([format!("composerConvHeaders:{id}:"), format!("composerConvHeaders:{id};")], |r| Ok(text(r, 0)))?.flatten() {
                let v: Value = serde_json::from_str(&chunk).unwrap_or_default();
                order.extend(v.as_array().or(v["headers"].as_array()).into_iter().flatten().cloned());
            }
        }
        let place: HashMap<&str, usize> = order.iter().enumerate().filter_map(|(i, h)| Some((h["bubbleId"].as_str()?, i))).collect();
        bubbles.sort_by_key(|b| (place.get(b["bubbleId"].as_str().unwrap_or("")).copied().unwrap_or(if place.is_empty() { 0 } else { usize::MAX }), times::json(&b["createdAt"])));
        if !place.is_empty() {
            // the rest was taken back
            bubbles.retain(|b| place.contains_key(b["bubbleId"].as_str().unwrap_or("")));
        }
    }
    for b in &bubbles {
        let at = times::json(&b["createdAt"]).or_else(|| times::json(&b["timingInfo"]["clientStartTime"]));
        let words = b["text"].as_str().unwrap_or("");
        match b["type"].as_i64() {
            Some(1) => t.say(Who::Me, words, at),
            Some(2) => {
                let tool = &b["toolFormerData"];
                t.say(Who::Assistant, words, at);
                if let Some(name) = tool["name"].as_str() {
                    let given = if tool["params"].as_str().is_some_and(|p| p.len() > 2) { &tool["params"] } else { &tool["rawArgs"] };
                    t.tool(name, given, at);
                }
            }
            _ => {}
        }
    }
    Ok(t)
}
