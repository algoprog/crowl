//! Claude Code: a file for each session, a line for each message, in a folder for each project.

use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::{About, Talk, Transcript, VERSION, Who, each, latest_first, words_of};
use crate::here::Here;
use crate::ledger::Ledger;
use crate::times;

pub struct ClaudeCode {
    pub here: Here,
}

impl ClaudeCode {
    fn root(&self) -> PathBuf {
        self.here.env("CLAUDE_CONFIG_DIR").unwrap_or_else(|| self.here.home.join(".claude")).join("projects")
    }
}

impl Reader for ClaudeCode {
    fn id(&self) -> &str {
        "claude-code"
    }
    fn name(&self) -> &str {
        "Claude Code"
    }
    fn about(&self) -> &str {
        "Sessions with Claude Code: what you asked, what it answered, and the commands and files in short"
    }
    fn access(&self) -> Access {
        if self.root().is_dir() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.root()]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = latest_first(transcripts(&self.root()));
        let ledger = Ledger::open(out, how, VERSION);
        Ok(each(self.name(), &files, ledger, out, |f, ledger, out| transcript(f).read(&self.here, how, ledger, out), |f| key(f)))
    }
}

/// The files of the user's own sessions: those of helpers are in folders below, or named after them.
pub fn transcripts(root: &Path) -> Vec<PathBuf> {
    let is_one = |p: &PathBuf| p.extension().is_some_and(|e| e == "jsonl") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-"));
    let folders = std::fs::read_dir(root).into_iter().flatten().flatten().map(|d| d.path());
    folders.flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path())).filter(is_one).collect()
}

/// A session is known by its own id, wherever its file is.
fn key(f: &Path) -> String {
    f.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn transcript(f: &Path) -> Transcript<'_> {
    Transcript { file: f, key: key(f), title: None, id: Some(key(f)), line, about: &about }
}

pub fn about(t: &Talk) -> About {
    About { assistant: "Claude".into(), resume: format!("claude --resume {}", t.id), extra: json!({"app": "Claude Code"}).as_object().cloned().unwrap_or_default(), ..Default::default() }
}

pub fn line(t: &mut Talk, line: &[u8]) {
    let has = |what: &[u8]| line.windows(what.len()).any(|w| w == what);
    // what a tool gave back can be very long, and is never kept: such lines are not even taken apart
    if line.len() > 200_000 && has(b"\"type\":\"tool_result\"") {
        return;
    }
    let Ok(v) = serde_json::from_slice::<Value>(line) else { return };
    if t.folder.is_empty() {
        t.folder = v["cwd"].as_str().unwrap_or("").into();
    }
    let of = |key: &str| v[key].as_bool() == Some(true);
    match v["type"].as_str().unwrap_or("") {
        "custom-title" => t.titled(2, v["customTitle"].as_str().unwrap_or("")),
        "ai-title" => t.titled(1, v["aiTitle"].as_str().unwrap_or("")),
        "summary" => t.titled(1, v["summary"].as_str().unwrap_or("")),
        kind @ ("user" | "assistant") => {
            if of("isSidechain") || of("isMeta") || of("isCompactSummary") || of("isApiErrorMessage") || v["origin"]["kind"].as_str().is_some_and(|k| k != "human") {
                return;
            }
            let at = times::json(&v["timestamp"]);
            let content = &v["message"]["content"];
            if kind == "user" {
                t.say(Who::Me, &words_of(content), at);
                return;
            }
            if let Some(s) = content.as_str() {
                t.say(Who::Assistant, s, at);
            }
            for b in content.as_array().into_iter().flatten() {
                match b["type"].as_str() {
                    Some("text") => t.say(Who::Assistant, b["text"].as_str().unwrap_or(""), at),
                    Some("tool_use") => t.tool(b["name"].as_str().unwrap_or(""), &b["input"], at),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}
