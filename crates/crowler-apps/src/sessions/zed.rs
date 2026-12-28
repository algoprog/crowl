//! Zed: its agent's threads, in a database, each packed into one value.

use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::{About, Talk, VERSION, Who, each, hand_in};
use crate::db::{self, Db, blob, text};
use crate::here::{Here, Os};
use crate::ledger::Ledger;
use crate::times;

pub struct Zed {
    pub here: Here,
}

impl Zed {
    fn file(&self) -> PathBuf {
        let name = if self.here.os == Os::Linux { "zed" } else { "Zed" };
        self.here.local().join(name).join("threads/threads.db")
    }
}

impl Reader for Zed {
    fn id(&self) -> &str {
        "zed"
    }
    fn name(&self) -> &str {
        "Zed"
    }
    fn about(&self) -> &str {
        "Threads with the agent in Zed"
    }
    fn access(&self) -> Access {
        if self.file().is_file() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.file().parent().map(|p| p.to_path_buf()).into_iter().collect()
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let mut ledger = Ledger::open(out, how, VERSION);
        if ledger.untouched(&db::mark(&self.file())) {
            return Ok(ledger.close(out, true));
        }
        let d = Db::open(&self.file())?;
        let sql = format!("SELECT id, summary, updated_at, coalesce({}, ''), coalesce({}, '') FROM threads t WHERE coalesce({}, '') = '' ORDER BY updated_at DESC", d.col("threads", "t", &["folder_paths"]), d.col("threads", "t", &["created_at"]), d.col("threads", "t", &["parent_id"]));
        let mut q = d.prepare(&sql)?;
        let rows: Vec<[String; 5]> = q.query_map([], |r| Ok([text(r, 0), text(r, 1), text(r, 2), text(r, 3), text(r, 4)]))?.flatten().collect();
        let read = |[id, title, updated, folders, created]: &[String; 5], ledger: &mut Ledger, out: &mut dyn Sink| {
            let mark = format!("{updated} {title}");
            if ledger.same(id, &mark) {
                return Ok(());
            }
            let (kind, data) = d.query_row("SELECT data_type, data FROM threads WHERE id = ?1", [id], |r| Ok((text(r, 0), blob(r, 1))))?;
            let data = if kind == "zstd" {
                let mut b = vec![];
                ruzstd::decoding::StreamingDecoder::new(data.as_slice())?.read_to_end(&mut b)?;
                b
            } else {
                data
            };
            let v: Value = serde_json::from_slice(&data)?;
            // several folders are in one text, a line each
            let folder = folders.lines().next().map(str::to_string).filter(|f| !f.is_empty()).or_else(|| Some(v["initial_project_snapshot"]["worktree_snapshots"][0]["worktree_path"].as_str()?.to_string())).unwrap_or_default();
            let at = times::written(updated);
            let mut t = Talk { id: id.clone(), folder, created: times::written(created).or(at), modified: at, ..Default::default() };
            t.titled(1, title);
            for m in v["messages"].as_array().into_iter().flatten() {
                message(&mut t, m);
            }
            let about = About { assistant: "Zed".into(), extra: json!({"app": "Zed"}).as_object().cloned().unwrap_or_default(), ..Default::default() };
            hand_in(&self.here, how, id, &mark, &t, &about, ledger, out)
        };
        Ok(each(self.name(), &rows, ledger, out, read, |r| r[0].clone()))
    }
}

fn message(t: &mut Talk, m: &Value) {
    // now: {"User": {"content": [{"Text": ..}]}}; before: {"role": "user", "segments": [{"type": "text", "text": ..}]}
    if let Some(role) = m["role"].as_str() {
        let who = if role == "user" { Who::Me } else { Who::Assistant };
        for s in m["segments"].as_array().into_iter().flatten().filter(|s| s["type"] == "text") {
            t.say(who, s["text"].as_str().unwrap_or(""), None);
        }
        for u in m["tool_uses"].as_array().into_iter().flatten() {
            t.tool(u["name"].as_str().unwrap_or(""), &u["input"], None);
        }
        return;
    }
    if let Some(list) = m["User"]["content"].as_array() {
        let words: Vec<&str> = list.iter().filter_map(|c| c["Text"].as_str()).collect();
        t.say(Who::Me, &words.join(""), None);
    }
    for c in m["Agent"]["content"].as_array().into_iter().flatten() {
        if let Some(s) = c["Text"].as_str() {
            t.say(Who::Assistant, s, None);
        } else if let Some(name) = c["ToolUse"]["name"].as_str() {
            t.tool(name, &c["ToolUse"]["input"], None);
        }
    }
}
