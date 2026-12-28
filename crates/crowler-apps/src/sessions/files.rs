//! Assistants that keep a file for each session: Gemini CLI, Copilot Chat in VS Code, Continue, LM Studio, and Aider,
//! which keeps one for each project.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::{Value, json};

use super::cursor::workspace;
use super::{About, Talk, VERSION, Who, each, give, hand_in, latest_first, wanted, words_of};
use crate::here::{Here, changed, stamp};
use crate::ledger::Ledger;
use crate::{db, times};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Gemini,
    Copilot,
    Continue,
    LmStudio,
    Aider,
}

impl Tool {
    pub const ALL: [Tool; 5] = [Tool::Gemini, Tool::Copilot, Tool::Continue, Tool::LmStudio, Tool::Aider];
}

pub struct Files {
    pub here: Here,
    pub of: Tool,
}

/// Folders where people keep their projects. "Documents" and "Desktop" are not among them: looking there would put a
/// question on the user's screen (with.folder in the settings adds any folder).
const PROJECTS: [&str; 12] = ["~", "~/code", "~/Code", "~/src", "~/dev", "~/Developer", "~/projects", "~/Projects", "~/repos", "~/git", "~/work", "~/workspace"];
const AIDER: &str = ".aider.chat.history.md";

impl Files {
    fn patterns(&self) -> Vec<String> {
        let all: &[&str] = match self.of {
            Tool::Gemini => &["~/.gemini/tmp/*/chats/session-*.json", "~/.gemini/tmp/*/chats/session-*.jsonl"],
            Tool::Copilot => {
                let mut all = vec![];
                for app in ["Code", "Code - Insiders", "VSCodium"] {
                    for place in ["workspaceStorage/*/chatSessions", "globalStorage/emptyWindowChatSessions"] {
                        all.extend(["json", "jsonl"].map(|e| format!("%APPDATA%/{app}/User/{place}/*.{e}")));
                    }
                }
                return all;
            }
            Tool::Continue => &["~/.continue/sessions/*.json"],
            Tool::LmStudio => &["~/.lmstudio/conversations/*.conversation.json", "~/.lmstudio/conversations/*/*.conversation.json", "~/.lmstudio/conversations/*/*/*.conversation.json", "~/.cache/lm-studio/conversations/*.conversation.json", "~/.cache/lm-studio/conversations/*/*.conversation.json"],
            Tool::Aider => return PROJECTS.iter().flat_map(|p| [format!("{p}/{AIDER}"), format!("{p}/*/{AIDER}")]).collect(),
        };
        all.iter().map(|s| s.to_string()).collect()
    }

    fn files(&self, how: &AppSource) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self.patterns().iter().flat_map(|p| self.here.find(p)).collect();
        if let (Tool::Aider, Some(f)) = (self.of, how.with.get("folder").and_then(Value::as_str)) {
            all.extend([AIDER.to_string(), format!("*/{AIDER}"), format!("*/*/{AIDER}")].iter().flat_map(|p| self.here.find(&format!("{f}/{p}"))));
        }
        all.retain(|f| f.file_name().is_some_and(|n| n != "sessions.json"));
        // the same folder can have two names where letters match in either case
        let mut seen = std::collections::HashSet::new();
        all.retain(|f| seen.insert(f.canonicalize().unwrap_or_else(|_| f.clone())));
        latest_first(all)
    }
}

impl Reader for Files {
    fn id(&self) -> &str {
        match self.of {
            Tool::Gemini => "gemini-cli",
            Tool::Copilot => "copilot-chat",
            Tool::Continue => "continue",
            Tool::LmStudio => "lm-studio",
            Tool::Aider => "aider",
        }
    }
    fn name(&self) -> &str {
        match self.of {
            Tool::Gemini => "Gemini CLI",
            Tool::Copilot => "Copilot Chat",
            Tool::Continue => "Continue",
            Tool::LmStudio => "LM Studio",
            Tool::Aider => "Aider",
        }
    }
    fn about(&self) -> &str {
        match self.of {
            Tool::Gemini => "Sessions with Gemini in the terminal",
            Tool::Copilot => "Chats with Copilot in VS Code, for every project",
            Tool::Continue => "Sessions with Continue in VS Code and JetBrains",
            Tool::LmStudio => "Chats with models that run on this computer",
            Tool::Aider => "Aider's chat histories in your project folders",
        }
    }
    fn access(&self) -> Access {
        if self.patterns().iter().any(|p| !self.here.find(p).is_empty()) { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = self.files(&AppSource::default()).iter().filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
        dirs.sort();
        dirs.dedup();
        dirs
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = self.files(how);
        let ledger = Ledger::open(out, how, VERSION);
        let projects = if self.of == Tool::Gemini { gemini_projects(&self.here) } else { HashMap::new() };
        let key = |f: &PathBuf| f.strip_prefix(&self.here.home).unwrap_or(f).to_string_lossy().into_owned();
        let read = |f: &PathBuf, ledger: &mut Ledger, out: &mut dyn Sink| {
            let (key, mark) = (key(f), stamp(f));
            if ledger.same(&key, &mark) {
                return Ok(());
            }
            let last = fs::metadata(f).ok().map(|m| changed(&m));
            if self.of == Tool::Aider {
                return self.aider(f, &key, &mark, how, ledger, out);
            }
            let bytes = fs::read(f).map_err(|e| anyhow::anyhow!(db::plain(&e)))?;
            let lines = f.extension().is_some_and(|e| e == "jsonl");
            let mut t = match self.of {
                Tool::Gemini => gemini(&bytes, lines, f, &projects)?,
                Tool::Copilot => copilot(&bytes, lines, f)?,
                Tool::Continue => continued(&bytes)?,
                _ => lm_studio(&bytes, f)?,
            };
            t.modified = t.modified.or(last);
            let resume = if self.of == Tool::Gemini { format!("gemini --resume {}", t.id) } else { String::new() };
            hand_in(&self.here, how, &key, &mark, &t, &self.told(resume), ledger, out)
        };
        Ok(each(self.name(), &files, ledger, out, read, key))
    }
}

impl Files {
    fn told(&self, resume: String) -> About {
        let assistant = match self.of {
            Tool::Gemini => "Gemini",
            Tool::Copilot => "Copilot",
            Tool::Continue => "Continue",
            Tool::LmStudio => "Assistant",
            Tool::Aider => "Aider",
        };
        About { assistant: assistant.into(), resume, extra: json!({"app": self.name()}).as_object().cloned().unwrap_or_default(), ..Default::default() }
    }

    /// One file for a project, with a heading where each session starts. "#### " is the user, "> " what the program said.
    fn aider(&self, f: &Path, key: &str, mark: &str, how: &AppSource, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<()> {
        let all = String::from_utf8_lossy(&fs::read(f).map_err(|e| anyhow::anyhow!(db::plain(&e)))?).into_owned();
        let folder = f.parent().unwrap_or(f).to_string_lossy().into_owned();
        let mut talks: Vec<Talk> = vec![];
        let mut said: (Option<Who>, String) = (None, String::new());
        let end = |talks: &mut Vec<Talk>, said: &mut (Option<Who>, String)| {
            if let (Some(who), Some(t)) = (said.0.take(), talks.last_mut()) {
                let at = t.created;
                t.say(who, &said.1, at);
            }
            said.1.clear();
        };
        for l in all.lines() {
            if let Some(at) = l.strip_prefix("# aider chat started at ") {
                end(&mut talks, &mut said);
                let when = times::written(at.trim());
                talks.push(Talk { id: format!("aider {:x}:{}", crowler_core::hash64(&[&folder]), at.trim()), folder: folder.clone(), created: when, modified: when, ..Default::default() });
                continue;
            }
            let (who, words) = match l.strip_prefix("#### ") {
                Some(w) => (Who::Me, w),
                None if l.starts_with("> ") => continue,
                None => (Who::Assistant, l),
            };
            if said.0 != Some(who) && !(words.trim().is_empty()) {
                end(&mut talks, &mut said);
                said.0 = Some(who);
            }
            said.1.push_str(words);
            said.1.push('\n');
        }
        end(&mut talks, &mut said);
        // the talks of a project are one unit
        let about = self.told(String::new());
        let names = give(talks.iter().flat_map(|t| wanted(&self.here, how, t, &about)).collect(), out)?;
        ledger.keep(out, key, mark, names, Value::Null);
        Ok(())
    }
}

/// The folders behind Gemini's short names for projects.
fn gemini_projects(here: &Here) -> HashMap<String, String> {
    let v: Value = fs::read(here.home.join(".gemini/projects.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v["projects"].as_object().into_iter().flatten().filter_map(|(path, short)| Some((short.as_str()?.to_string(), path.clone()))).collect()
}

fn gemini(bytes: &[u8], lines: bool, f: &Path, projects: &HashMap<String, String>) -> Result<Talk> {
    let mut about = json!({});
    let mut messages: Vec<Value> = vec![];
    if lines {
        let set = |messages: &mut Vec<Value>, m: Value| match messages.iter_mut().find(|x| x["id"] == m["id"]) {
            Some(x) => *x = m,
            None => messages.push(m),
        };
        for l in bytes.split(|b| *b == b'\n') {
            let Ok(v) = serde_json::from_slice::<Value>(l) else { continue };
            if let Some(id) = v["$rewindTo"].as_str() {
                // taken back from there on
                if let Some(i) = messages.iter().position(|m| m["id"] == id) {
                    messages.truncate(i);
                }
            } else if let Some(p) = v["$patch"].as_object() {
                let gone: Vec<&str> = p.get("removeIds").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
                messages.retain(|m| !m["id"].as_str().is_some_and(|id| gone.contains(&id)));
                let one = Value::Object(p.clone());
                for u in p.get("updates").and_then(Value::as_array).into_iter().flatten().chain([&one]) {
                    if let (Some(m), false) = (messages.iter_mut().find(|m| m["id"] == u["id"] && !u["id"].is_null()), u["content"].is_null()) {
                        m["content"] = u["content"].clone();
                    }
                }
            } else if let Some(all) = v["$set"].as_object().or(v.as_object().filter(|o| o.contains_key("sessionId") && !o.contains_key("type"))) {
                for (k, x) in all {
                    if k == "messages" {
                        messages = x.as_array().cloned().unwrap_or_default();
                    } else {
                        about[k] = x.clone();
                    }
                }
            } else if v["type"].is_string() {
                set(&mut messages, v);
            }
        }
    } else {
        about = serde_json::from_slice(bytes)?;
        messages = about["messages"].as_array().cloned().unwrap_or_default();
    }
    let project = f.parent().and_then(Path::parent);
    let folder = project
        .and_then(|p| projects.get(&p.file_name()?.to_string_lossy().into_owned()).cloned().or_else(|| fs::read_to_string(p.join(".project_root")).ok().map(|s| s.trim().to_string())))
        .or_else(|| Some(about["directories"][0].as_str()?.to_string()))
        .unwrap_or_default();
    let mut t = Talk { id: about["sessionId"].as_str().context("no id")?.into(), folder, created: times::json(&about["startTime"]), modified: times::json(&about["lastUpdated"]), inner: about["kind"] == "subagent", ..Default::default() };
    if let Some(s) = about["summary"].as_str() {
        t.titled(1, s);
    }
    for m in &messages {
        let at = times::json(&m["timestamp"]);
        match m["type"].as_str() {
            // what the user typed, rather than what was made of it for the model
            Some("user") => t.say(Who::Me, &words_of(if m["displayContent"].is_null() { &m["content"] } else { &m["displayContent"] }), at),
            Some("gemini") => {
                t.say(Who::Assistant, &words_of(&m["content"]), at);
                for c in m["toolCalls"].as_array().into_iter().flatten() {
                    t.tool(c["name"].as_str().unwrap_or(""), &c["args"], at);
                }
            }
            _ => {}
        }
    }
    Ok(t)
}

/// The value at a path of names and numbers, made where it is missing.
fn at<'v>(v: &'v mut Value, path: &[Value]) -> Option<&'v mut Value> {
    let mut v = v;
    for k in path {
        v = match k {
            Value::String(s) => {
                if v.is_null() {
                    *v = json!({});
                }
                v.as_object_mut()?.entry(s.clone()).or_insert(Value::Null)
            }
            _ => {
                let i = k.as_u64()? as usize;
                if v.is_null() {
                    *v = json!([]);
                }
                let a = v.as_array_mut()?;
                // a number far beyond the end is a file that is not in order
                if i > a.len() + 1000 {
                    return None;
                }
                while a.len() <= i {
                    a.push(Value::Null);
                }
                &mut a[i]
            }
        };
    }
    Some(v)
}

fn copilot(bytes: &[u8], lines: bool, f: &Path) -> Result<Talk> {
    let mut v = json!({});
    if lines {
        for l in bytes.split(|b| *b == b'\n') {
            let Ok(mut e) = serde_json::from_slice::<Value>(l) else { continue };
            let (path, new) = (e["k"].as_array().cloned().unwrap_or_default(), e["v"].take());
            match e["kind"].as_u64() {
                Some(0) => v = new,
                // 3 takes a value away: there is no "v" then
                Some(1 | 3) => {
                    if let Some(x) = at(&mut v, &path) {
                        *x = new;
                    }
                }
                Some(2) => {
                    let Some(x) = at(&mut v, &path) else { continue };
                    if x.is_null() {
                        *x = json!([]);
                    }
                    if let Some(a) = x.as_array_mut() {
                        // "i": the list was cut there before the new ones came
                        if let Some(i) = e["i"].as_u64() {
                            a.truncate(i as usize);
                        }
                        a.extend(new.as_array().cloned().unwrap_or_default());
                    }
                }
                _ => {}
            }
        }
    } else {
        v = serde_json::from_slice(bytes)?;
    }
    let folder = f.parent().and_then(Path::parent).and_then(workspace).unwrap_or_default();
    let id = v["sessionId"].as_str().map(str::to_string).unwrap_or_else(|| f.file_stem().unwrap_or_default().to_string_lossy().into_owned());
    let mut t = Talk { id, folder, created: times::json(&v["creationDate"]), modified: times::json(&v["lastMessageDate"]), ..Default::default() };
    if let Some(s) = v["customTitle"].as_str() {
        t.titled(2, s);
    }
    for r in v["requests"].as_array().into_iter().flatten() {
        let when = times::json(&r["timestamp"]);
        t.say(Who::Me, r["message"]["text"].as_str().or(r["message"].as_str()).unwrap_or(""), when);
        // an answer comes in fragments, with tools and the names of files in between
        let mut words = String::new();
        for p in r["response"].as_array().into_iter().flatten() {
            match p["kind"].as_str() {
                None => {
                    let s = p["value"].as_str().unwrap_or("");
                    if s.trim() != "```" {
                        words.push_str(s);
                    }
                }
                Some("inlineReference") => {
                    let path = p["name"].as_str().or(p["inlineReference"]["path"].as_str()).or(p["inlineReference"]["uri"]["path"].as_str()).unwrap_or("");
                    words.push_str(path.rsplit('/').next().unwrap_or(""));
                }
                Some(kind @ ("toolInvocationSerialized" | "textEditGroup")) => {
                    t.say(Who::Assistant, &std::mem::take(&mut words), when);
                    if kind == "textEditGroup" {
                        t.tool("edit", &json!({"path": p["uri"]["fsPath"].as_str().or(p["uri"]["path"].as_str())}), when);
                    } else {
                        let command = &p["toolSpecificData"];
                        let command = command["commandLine"]["original"].as_str().or(command["command"].as_str());
                        t.tool("terminal", &json!({"command": command}), when);
                    }
                }
                _ => {}
            }
        }
        t.say(Who::Assistant, &words, when);
    }
    Ok(t)
}

fn continued(bytes: &[u8]) -> Result<Talk> {
    let v: Value = serde_json::from_slice(bytes)?;
    let folder = v["workspaceDirectory"].as_str().unwrap_or("");
    let mut t = Talk { id: v["sessionId"].as_str().context("no id")?.into(), folder: crate::here::from_file_url(folder).unwrap_or(folder.into()), ..Default::default() };
    if let Some(s) = v["title"].as_str().filter(|s| *s != "New Session") {
        t.titled(1, s);
    }
    for h in v["history"].as_array().into_iter().flatten() {
        let m = &h["message"];
        match m["role"].as_str() {
            Some("user") => t.say(Who::Me, &words_of(&m["content"]), None),
            Some("assistant") => {
                t.say(Who::Assistant, &words_of(&m["content"]), None);
                for c in m["toolCalls"].as_array().into_iter().flatten() {
                    t.tool(c["function"]["name"].as_str().unwrap_or(""), &c["function"]["arguments"], None);
                }
            }
            _ => {}
        }
    }
    Ok(t)
}

fn lm_studio(bytes: &[u8], f: &Path) -> Result<Talk> {
    let v: Value = serde_json::from_slice(bytes)?;
    let id = f.file_name().unwrap_or_default().to_string_lossy().trim_end_matches(".conversation.json").to_string();
    let mut t = Talk { id: format!("lm {id}"), created: times::json(&v["createdAt"]), ..Default::default() };
    if let Some(s) = v["name"].as_str() {
        t.titled(1, s);
    }
    for m in v["messages"].as_array().into_iter().flatten() {
        let shown = m["currentlySelected"].as_u64().unwrap_or(0) as usize;
        let Some(m) = m["versions"].get(shown) else { continue };
        let who = if m["role"] == "user" { Who::Me } else { Who::Assistant };
        t.say(who, &words_of(&m["content"]), None);
        for s in m["steps"].as_array().into_iter().flatten().filter(|s| s["type"] == "contentBlock" && s["style"]["type"] != "thinking") {
            t.say(who, &words_of(&s["content"]), None);
        }
    }
    Ok(t)
}
