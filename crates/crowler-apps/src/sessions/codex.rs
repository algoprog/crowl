//! Codex: a file for each session, by day, a line for each event; the titles are in a list of their own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::{About, Talk, Transcript, VERSION, Who, each, latest_first};
use crate::here::Here;
use crate::ledger::Ledger;
use crate::times;

pub struct Codex {
    pub here: Here,
}

impl Codex {
    fn root(&self) -> PathBuf {
        self.here.env("CODEX_HOME").unwrap_or_else(|| self.here.home.join(".codex"))
    }
}

impl Reader for Codex {
    fn id(&self) -> &str {
        "codex"
    }
    fn name(&self) -> &str {
        "Codex"
    }
    fn about(&self) -> &str {
        "Sessions with Codex, archived ones too: what you asked, what it answered, and the commands and files in short"
    }
    fn access(&self) -> Access {
        if self.root().join("sessions").is_dir() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.root().join("sessions"), self.root().join("archived_sessions")]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = latest_first(transcripts(&self.root()));
        let titles = titles(&self.root());
        let ledger = Ledger::open(out, how, VERSION);
        let read = |f: &PathBuf, ledger: &mut Ledger, out: &mut dyn Sink| {
            let id = key(f);
            let title = titles.get(thread(&id)).map(|t| (1, t.clone()));
            Transcript { file: f, key: id.clone(), title, id: Some(id), line, about: &about }.read(&self.here, how, ledger, out)
        };
        Ok(each(self.name(), &files, ledger, out, read, |f| key(f)))
    }
}

pub fn transcripts(root: &Path) -> Vec<PathBuf> {
    ["sessions", "archived_sessions"]
        .iter()
        .flat_map(|d| walkdir::WalkDir::new(root.join(d)).max_depth(4).into_iter().flatten())
        .filter(|e| e.file_type().is_file() && e.file_name().to_string_lossy().starts_with("rollout-") && e.path().extension().is_some_and(|x| x == "jsonl"))
        .map(|e| e.path().to_path_buf())
        .collect()
}

/// "rollout-2026-03-01T12-00-00-<id>": the id, and after a "_" the number of a session that was split.
fn key(f: &Path) -> String {
    let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let rest = stem.strip_prefix("rollout-").unwrap_or(&stem);
    rest.get(20..).filter(|r| r.len() >= 36 && rest.as_bytes()[10] == b'T').unwrap_or(rest).to_string()
}
fn thread(key: &str) -> &str {
    key.split('_').next().unwrap_or(key)
}

pub fn titles(root: &Path) -> HashMap<String, String> {
    let list = std::fs::read_to_string(root.join("session_index.jsonl")).unwrap_or_default();
    // the last one counts
    list.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| Some((v["id"].as_str()?.to_string(), v["thread_name"].as_str()?.to_string()))).collect()
}

pub fn about(t: &Talk) -> About {
    About { assistant: "Codex".into(), resume: format!("codex resume {}", thread(&t.id)), extra: json!({"app": "Codex"}).as_object().cloned().unwrap_or_default(), ..Default::default() }
}

pub fn line(t: &mut Talk, line: &[u8]) {
    // the first characters say what kind of event it is; most, and the longest, are of no use here
    let head = String::from_utf8_lossy(&line[..line.len().min(400)]).into_owned();
    if !["session_meta", "response_item", "turn_context", "session_name"].iter().any(|k| head.contains(k)) || head.contains("_call_output\"") || head.contains("\"type\":\"reasoning\"") {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
    let p = &v["payload"];
    let at = times::json(&v["timestamp"]);
    match (v["type"].as_str().unwrap_or(""), p["type"].as_str().unwrap_or("")) {
        ("session_meta", _) if t.folder.is_empty() => {
            t.folder = p["cwd"].as_str().unwrap_or("").into();
            t.inner = p["thread_source"].as_str() == Some("subagent") || !p["source"]["subagent"].is_null();
        }
        ("turn_context", _) if t.folder.is_empty() => t.folder = p["cwd"].as_str().unwrap_or("").into(),
        ("response_item", "message") => {
            let who = match p["role"].as_str() {
                Some("user") => Who::Me,
                Some("assistant") => Who::Assistant,
                _ => return,
            };
            // each piece on its own: beside the user's words there may be some a program put in
            for c in p["content"].as_array().into_iter().flatten() {
                t.say(who, c["text"].as_str().unwrap_or(""), at);
            }
        }
        ("response_item", "function_call") => t.tool(p["name"].as_str().unwrap_or(""), &p["arguments"], at),
        ("response_item", "custom_tool_call") => t.tool(p["name"].as_str().unwrap_or(""), &p["input"], at),
        ("response_item", "local_shell_call") => t.tool("local_shell", &p["action"], at),
        _ => {}
    }
}
