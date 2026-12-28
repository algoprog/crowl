//! OpenCode: a database; before that, a folder of small files.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::{About, Talk, VERSION, Who, each, hand_in};
use crate::db::{Db, number, text};
use crate::here::Here;
use crate::ledger::Ledger;
use crate::times;

pub struct OpenCode {
    pub here: Here,
}

/// Which of the three forms a session is in.
enum From {
    Now,
    Tables,
    Files(PathBuf),
}

struct Row {
    id: String,
    folder: String,
    title: String,
    created: Option<i64>,
    updated: Option<i64>,
    mark: String,
    from: From,
}

impl OpenCode {
    /// The same on every system.
    fn root(&self) -> PathBuf {
        self.here.env("XDG_DATA_HOME").unwrap_or_else(|| self.here.home.join(".local/share")).join("opencode")
    }
}

impl Reader for OpenCode {
    fn id(&self) -> &str {
        "opencode"
    }
    fn name(&self) -> &str {
        "OpenCode"
    }
    fn about(&self) -> &str {
        "Sessions with OpenCode"
    }
    fn access(&self) -> Access {
        if self.root().join("opencode.db").is_file() || self.root().join("storage/session").is_dir() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.root()]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let file = self.root().join("opencode.db");
        let d = if file.is_file() { Some(Db::open(&file)?) } else { None };
        let mut rows = vec![];
        if let Some(d) = &d {
            for (table, messages, now) in [("session_v2", "session_message", true), ("session", "message", false)] {
                if d.has(table, "id") && d.has(messages, "session_id") {
                    let changed = d.col(messages, "m", &["time_updated", "time_created"]);
                    let mut q = d.prepare(&format!(
                        "SELECT s.id, {}, {}, s.time_created, s.time_updated, (SELECT count(*) || '.' || coalesce(max({changed}), 0) FROM {messages} m WHERE m.session_id = s.id) FROM {table} s WHERE coalesce({}, '') = ''",
                        d.col(table, "s", &["directory"]),
                        d.col(table, "s", &["title"]),
                        d.col(table, "s", &["parent_id"])
                    ))?;
                    let found = q.query_map([], |r| {
                        let updated = number(r, 4).and_then(times::unix);
                        Ok(Row { id: text(r, 0), folder: text(r, 1), title: text(r, 2), created: number(r, 3).and_then(times::unix), updated, mark: format!("{}.{}", updated.unwrap_or(0), text(r, 5)), from: if now { From::Now } else { From::Tables } })
                    })?;
                    rows.extend(found.flatten());
                }
            }
        }
        rows.extend(self.files());
        // moved from one form to the next, a session is in both: the newest form counts
        let mut seen = HashSet::new();
        rows.retain(|r| seen.insert(r.id.clone()));
        rows.sort_by_key(|r| std::cmp::Reverse(r.updated));
        let ledger = Ledger::open(out, how, VERSION);
        let read = |r: &Row, ledger: &mut Ledger, out: &mut dyn Sink| {
            if ledger.same(&r.id, &r.mark) {
                return Ok(());
            }
            let mut t = Talk { id: r.id.clone(), folder: r.folder.clone(), created: r.created, modified: r.updated, ..Default::default() };
            // the name every session has until it gets one
            if !r.title.starts_with("New session") {
                t.titled(1, &r.title);
            }
            match (&r.from, &d) {
                (From::Now, Some(d)) => now(d, &mut t)?,
                (From::Tables, Some(d)) => tables(d, &mut t)?,
                (From::Files(root), _) => files(root, &mut t),
                _ => {}
            }
            let about = About { assistant: "OpenCode".into(), resume: format!("opencode -s {}", r.id), extra: json!({"app": "OpenCode"}).as_object().cloned().unwrap_or_default(), ..Default::default() };
            hand_in(&self.here, how, &r.id, &r.mark, &t, &about, ledger, out)
        };
        Ok(each(self.name(), &rows, ledger, out, read, |r| r.id.clone()))
    }
}

fn now(d: &Db, t: &mut Talk) -> Result<()> {
    let mut q = d.prepare("SELECT type, data, time_created FROM session_message WHERE session_id = ?1 ORDER BY seq")?;
    let rows: Vec<(String, String, Option<f64>)> = q.query_map([&t.id], |r| Ok((text(r, 0), text(r, 1), number(r, 2))))?.flatten().collect();
    for (kind, data, at) in rows {
        let v: Value = serde_json::from_str(&data).unwrap_or_default();
        let at = at.and_then(times::unix);
        match kind.as_str() {
            "user" => t.say(Who::Me, v["text"].as_str().unwrap_or(""), at),
            "shell" => t.tool("shell", &v, at),
            "assistant" => {
                for c in v["content"].as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text") => t.say(Who::Assistant, c["text"].as_str().unwrap_or(""), at),
                        Some("tool") => t.tool(c["name"].as_str().unwrap_or(""), &c["state"]["input"], at),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// A piece of a message, as versions before 2 keep it.
fn piece(t: &mut Talk, role: &str, p: &Value, at: Option<i64>) {
    let who = if role == "user" { Who::Me } else { Who::Assistant };
    match p["type"].as_str() {
        Some("text") if p["synthetic"].as_bool() != Some(true) && p["ignored"].as_bool() != Some(true) => t.say(who, p["text"].as_str().unwrap_or(""), at),
        Some("tool") => t.tool(p["tool"].as_str().unwrap_or(""), &p["state"]["input"], at),
        _ => {}
    }
}

fn tables(d: &Db, t: &mut Talk) -> Result<()> {
    let mut q = d.prepare("SELECT m.data, p.data, m.time_created FROM message m JOIN part p ON p.message_id = m.id WHERE m.session_id = ?1 ORDER BY m.time_created, m.id, p.id")?;
    let rows: Vec<(String, String, Option<f64>)> = q.query_map([&t.id], |r| Ok((text(r, 0), text(r, 1), number(r, 2))))?.flatten().collect();
    for (message, part, at) in rows {
        let (m, p): (Value, Value) = (serde_json::from_str(&message).unwrap_or_default(), serde_json::from_str(&part).unwrap_or_default());
        piece(t, m["role"].as_str().unwrap_or(""), &p, at.and_then(times::unix));
    }
    Ok(())
}

fn json_files(dir: &Path) -> Vec<(PathBuf, Value)> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    all.sort();
    all.into_iter().filter_map(|p| Some((p.clone(), serde_json::from_slice(&fs::read(p).ok()?).ok()?))).collect()
}

impl OpenCode {
    fn files(&self) -> Vec<Row> {
        let root = self.root().join("storage");
        let projects = fs::read_dir(root.join("session")).into_iter().flatten().flatten().map(|d| d.path());
        projects
            .flat_map(|p| json_files(&p))
            .filter(|(_, v)| v["parentID"].as_str().is_none_or(str::is_empty))
            .filter_map(|(f, v)| {
                let id = v["id"].as_str()?.to_string();
                let messages = fs::read_dir(root.join("message").join(&id)).map(|d| d.count()).unwrap_or(0);
                Some(Row {
                    folder: v["directory"].as_str().unwrap_or("").into(),
                    title: v["title"].as_str().unwrap_or("").into(),
                    created: times::json(&v["time"]["created"]),
                    updated: times::json(&v["time"]["updated"]),
                    mark: format!("{}.{messages}", crate::here::stamp(&f)),
                    from: From::Files(root.clone()),
                    id,
                })
            })
            .collect()
    }
}

fn files(root: &Path, t: &mut Talk) {
    let mut messages: Vec<Value> = json_files(&root.join("message").join(&t.id)).into_iter().map(|m| m.1).collect();
    messages.sort_by_key(|m| times::json(&m["time"]["created"]));
    for m in messages {
        for (_, p) in json_files(&root.join("part").join(m["id"].as_str().unwrap_or("-"))) {
            piece(t, m["role"].as_str().unwrap_or(""), &p, times::json(&m["time"]["created"]));
        }
    }
}
