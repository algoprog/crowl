//! Sessions with AI assistants: what people asked and what they were answered, from the files each tool keeps.
//!
//! Kept are the requests, the written answers, and one short line for a command that was run or a file that was
//! changed. Never what a tool put out, never the assistant's thinking, never text that a program put into the talk.
//!
//! A long session becomes several items ("part 2"). Tools that write a line at a time are read from where the last
//! part starts, so a session that goes on for days is not read from the beginning each time.

use std::fs;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowl_core::config::AppSource;
use crowl_core::source::{Done, Sink};
use crowl_core::{Found, Kind, Media, Millis, Part, hash64};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::here::{Here, changed, stamp};
use crate::ledger::{Ledger, skipped};
use crate::{db, secrets, text, times};

mod claude;
mod codex;
mod cursor;
mod files;
mod hydor;
mod opencode;
mod zed;

pub use claude::ClaudeCode;
pub use codex::Codex;
pub use cursor::Cursor;
pub use files::{Files, Tool};
pub use hydor::Hydor;
pub use opencode::OpenCode;
pub use zed::Zed;

/// Raised when sessions are read better, so that all are read again.
const VERSION: u32 = 1;
/// Characters after which the next request starts a new item, and after which anything does.
const FULL: usize = 40_000;
const OVERFULL: usize = 60_000;
/// A passage holds a request with the answer to it when both are short, and one long answer when not.
const PASSAGE: usize = 1350;
const SHORT: usize = 280;
/// Pictures of one item.
const PICTURES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
    Me,
    Assistant,
    /// A command run or a file changed.
    Tool,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub who: Who,
    pub text: String,
    pub at: Option<Millis>,
    /// Where its line starts in the file.
    pub from: u64,
}

/// A picture in a session, with how many turns came before it.
#[derive(Clone, Debug)]
pub struct Shown {
    pub after: usize,
    pub media: Media,
    pub words: String,
    pub at: Option<Millis>,
}

/// A session while it is read.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Talk {
    /// The same each time, in its tool.
    pub id: String,
    /// The title, and how good it is: 0 the first request, 1 one the tool made, 2 the user's own.
    pub title: String,
    pub rank: u8,
    /// The project's folder.
    pub folder: String,
    pub created: Option<Millis>,
    pub modified: Option<Millis>,
    /// Not one of the user's (a helper another session started).
    #[serde(default)]
    pub inner: bool,
    #[serde(skip)]
    pub turns: Vec<Turn>,
    /// Pictures that were shown in it.
    #[serde(skip)]
    pub pictures: Vec<Shown>,
    /// Where the line being read starts.
    #[serde(skip)]
    pub from: u64,
}

impl Talk {
    pub fn say(&mut self, who: Who, words: &str, at: Option<Millis>) {
        let words = if who == Who::Tool { words.trim().to_string() } else { spoken(words) };
        if words.is_empty() {
            return;
        }
        let words = secrets::masked(&words);
        if who == Who::Me && self.title.is_empty() {
            self.titled(0, &words);
        }
        if who == Who::Tool && self.turns.last().is_some_and(|t| t.who == Who::Tool && t.text == words) {
            return;
        }
        if at.is_some() {
            self.created = [self.created, at].into_iter().flatten().min();
            self.modified = self.modified.max(at);
        }
        self.turns.push(Turn { who, text: words, at, from: self.from });
    }

    pub fn show(&mut self, media: Media, words: &str, at: Option<Millis>) {
        self.pictures.push(Shown { after: self.turns.len(), media, words: text::title(&secrets::masked(words), 300), at });
    }

    pub fn tool(&mut self, name: &str, input: &Value, at: Option<Millis>) {
        if let Some(line) = tool(name, input, &self.folder) {
            self.say(Who::Tool, &line, at);
        }
    }

    /// A title counts when it is at least as good as the one there is.
    pub fn titled(&mut self, rank: u8, title: &str) {
        let t = text::title(&secrets::masked(title), 90);
        if !t.is_empty() && (rank >= self.rank || self.title.is_empty()) {
            self.title = t;
            self.rank = rank;
        }
    }
}

/// What a tool's reader knows beside the talk itself.
#[derive(Clone, Debug, Default)]
pub struct About {
    /// "Claude": who answers, in the lines of the talk.
    pub assistant: String,
    /// What opens it again. Empty: its folder.
    pub open: String,
    /// Where it is, for one that has no folder.
    pub place: String,
    /// The command that goes on with it.
    pub resume: String,
    pub starred: bool,
    pub extra: Map<String, Value>,
}

/// The items of a talk from its part number `first` on, and which turn the last part starts with.
fn items(here: &Here, t: &Talk, about: &About, first: usize) -> (Vec<Found>, usize) {
    // a new part starts with a request once the last is full, and never in the middle of a line
    let mut starts = vec![0];
    let mut chars = 0;
    for (i, turn) in t.turns.iter().enumerate() {
        let new_line = i > 0 && (turn.from != t.turns[i - 1].from || turn.from == 0);
        if new_line && (chars > FULL && turn.who == Who::Me || chars > OVERFULL) {
            starts.push(i);
            chars = 0;
        }
        chars += turn.text.chars().count();
    }
    let folder = shown(here, &t.folder);
    let mut all = vec![];
    for (n, from) in starts.iter().enumerate() {
        let to = starts.get(n + 1).copied().unwrap_or(t.turns.len());
        let turns = &t.turns[*from..to];
        let number = first + n;
        let (ext, title) = if number == 1 { (t.id.clone(), t.title.clone()) } else { (format!("{}#{number}", t.id), format!("{} (part {number})", t.title)) };
        let mut f = Found::new(Kind::Session, ext, title);
        f.place = if t.folder.is_empty() { about.place.clone() } else { folder.clone() };
        f.author = about.assistant.clone();
        f.open = if about.open.is_empty() { t.folder.clone() } else { about.open.clone() };
        f.created = turns.iter().find_map(|t| t.at).or(t.created);
        f.modified = turns.iter().rev().find_map(|t| t.at).or(t.modified);
        f.starred = about.starred;
        f.parts = passages(turns, &about.assistant);
        // a picture belongs to the turn before it; one before the first turn to that
        let here = |s: &&Shown| (s.after > *from || n == 0) && s.after <= to;
        f.parts.extend(t.pictures.iter().filter(here).take(PICTURES).map(|s| Part::Picture { media: s.media.clone(), place: s.at.map(times::say).unwrap_or_default(), words: if s.words.is_empty() { t.title.clone() } else { s.words.clone() }, page: false }));
        f.extra = about.extra.clone();
        if !about.resume.is_empty() {
            f.extra.insert("resume".into(), json!(about.resume));
        }
        if !t.folder.is_empty() {
            f.extra.insert("folder".into(), json!(t.folder));
        }
        if number > 1 || starts.len() > n + 1 {
            f.extra.insert("part".into(), json!(number));
        }
        f.version = format!("{:x}", hash64(&[&format!("{:?}{:?}{:?}{:?}{:?}{}{:?}{}", f.title, f.place, f.open, f.created, f.modified, f.starred, f.parts, json!(f.extra))]));
        all.push(f);
    }
    (all, starts.last().copied().unwrap_or(0))
}

/// The turns as passages: a short request stays with the answer to it.
fn passages(turns: &[Turn], assistant: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = vec![];
    let mut now = String::new();
    let mut at = None;
    let mut last: Option<Who> = None;
    let mut tools = 0;
    let mut done = |now: &mut String, at: &mut Option<Millis>| {
        if !now.trim().is_empty() {
            parts.push(Part::at(std::mem::take(now).trim().to_string(), at.map(times::say).unwrap_or_default()));
        }
        now.clear();
        *at = None;
    };
    for t in turns {
        let line = match t.who {
            Who::Tool => {
                tools += 1;
                // a long row of commands says little more than its beginning
                if tools > 12 {
                    continue;
                }
                t.text.clone()
            }
            who if last == Some(who) => t.text.clone(),
            Who::Me => format!("Me: {}", t.text),
            Who::Assistant => format!("{assistant}: {}", t.text),
        };
        if t.who != Who::Tool {
            tools = 0;
            last = Some(t.who);
        }
        let (have, more) = (now.chars().count(), line.chars().count());
        if have > 0 && (have + more > PASSAGE || t.who == Who::Me && have > SHORT) {
            done(&mut now, &mut at);
        }
        if !now.is_empty() {
            now.push('\n');
        }
        now.push_str(&line);
        at = at.or(t.at);
    }
    done(&mut now, &mut at);
    parts
}

/// "/Users/me/code/x" as "~/code/x".
fn shown(here: &Here, folder: &str) -> String {
    match Path::new(folder).strip_prefix(&here.home) {
        Ok(p) if p.as_os_str().is_empty() => "~".into(),
        Ok(p) => format!("~/{}", p.to_string_lossy().replace('\\', "/")),
        Err(_) => folder.into(),
    }
}

fn left_out(here: &Here, how: &AppSource, t: &Talk) -> bool {
    let name = t.folder.rsplit(['/', '\\']).next().unwrap_or("");
    t.inner || skipped(how, &[&t.title, &t.folder, &shown(here, &t.folder), name])
}

/// Hands in the items of a talk that was read as a whole. Those that stayed the same are only named.
#[allow(clippy::too_many_arguments)]
pub fn hand_in(here: &Here, how: &AppSource, key: &str, mark: &str, t: &Talk, about: &About, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<()> {
    let names = give(wanted(here, how, t, about), out)?;
    ledger.keep(out, key, mark, names, Value::Null);
    Ok(())
}

/// The items of a whole talk, for a reader that hands them in itself.
pub fn of(here: &Here, how: &AppSource, t: &Talk, about: &About) -> Vec<Found> {
    wanted(here, how, t, about)
}

/// The items of a whole talk; none when it is too old, left out, or nobody asked anything in it.
fn wanted(here: &Here, how: &AppSource, t: &Talk, about: &About) -> Vec<Found> {
    let old = times::since(how.days).is_some_and(|s| t.modified.is_some_and(|m| m < s));
    let asked = t.turns.iter().any(|t| t.who == Who::Me);
    if old || !asked || left_out(here, how, t) { vec![] } else { items(here, t, about, 1).0 }
}

fn give(found: Vec<Found>, out: &mut dyn Sink) -> Result<Vec<String>> {
    let mut names = vec![];
    for f in found {
        names.push(f.ext.clone());
        if out.version(&f.ext).is_some_and(|v| v == f.version) {
            out.same(&f.ext);
        } else {
            out.put(f)?;
        }
    }
    Ok(names)
}

/// How far a file was read: where its last part starts, and what was known by then.
#[derive(Serialize, Deserialize)]
struct Place {
    from: u64,
    part: usize,
    /// The end of what comes before, to see that the file only grew.
    before: String,
    talk: Talk,
}

/// A transcript that grows by lines.
pub struct Transcript<'a> {
    pub file: &'a Path,
    /// Its name in the ledger.
    pub key: String,
    /// A title from elsewhere (a list the tool keeps): it is part of the mark.
    pub title: Option<(u8, String)>,
    /// The name of the item, when it is not the talk's own.
    pub id: Option<String>,
    pub line: fn(&mut Talk, &[u8]),
    pub about: &'a dyn Fn(&Talk) -> About,
}

impl Transcript<'_> {
    pub fn read(&self, here: &Here, how: &AppSource, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<()> {
        let meta = fs::metadata(self.file).map_err(|e| anyhow::anyhow!(db::plain(&e)))?;
        let mark = format!("{} {}", stamp(self.file), self.title.as_ref().map(|t| t.1.as_str()).unwrap_or(""));
        if times::since(how.days).is_some_and(|s| changed(&meta) < s) {
            ledger.keep(out, &self.key, &mark, vec![], Value::Null);
            return Ok(());
        }
        if ledger.same(&self.key, &mark) {
            return Ok(());
        }
        let (mut kept, mut place) = (vec![], None);
        if let Some(u) = ledger.before(&self.key) {
            kept = u.items(&self.key);
            place = serde_json::from_value::<Place>(u.state.clone()).ok();
        }
        let mut file = fs::File::open(self.file).map_err(|e| anyhow::anyhow!(db::plain(&e)))?;
        // on from the last part, when what comes before is as it was
        if let Some(p) = place.filter(|p| p.from > 0 && p.from <= meta.len() && ends(&mut file, p.from).is_some_and(|e| e == p.before) && kept.len() >= p.part) {
            let (title, rank) = (p.talk.title.clone(), p.talk.rank);
            let mut t = p.talk;
            self.lines(&mut file, p.from, &mut t)?;
            self.name(&mut t);
            // another title is on every part
            if t.title == title && t.rank == rank && !left_out(here, how, &t) {
                kept.truncate(p.part - 1);
                return self.finish(here, &mark, t, &mut file, p.part, kept, ledger, out);
            }
        }
        let mut t = Talk::default();
        self.lines(&mut file, 0, &mut t)?;
        self.name(&mut t);
        if !t.turns.iter().any(|t| t.who == Who::Me) || left_out(here, how, &t) {
            ledger.keep(out, &self.key, &mark, vec![], Value::Null);
            return Ok(());
        }
        self.finish(here, &mark, t, &mut file, 1, vec![], ledger, out)
    }

    fn name(&self, t: &mut Talk) {
        if let Some((rank, title)) = &self.title {
            t.titled(*rank, title);
        }
        if let Some(id) = &self.id {
            t.id = id.clone();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(&self, here: &Here, mark: &str, t: Talk, file: &mut fs::File, first: usize, mut names: Vec<String>, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<()> {
        let (found, last) = items(here, &t, &(self.about)(&t), first);
        let part = first + found.len() - 1;
        let from = t.turns.get(last).map_or(0, |t| t.from);
        names.extend(give(found, out)?);
        let place = Place { from, part, before: ends(file, from).unwrap_or_default(), talk: Talk { turns: vec![], ..t } };
        ledger.keep(out, &self.key, mark, names, serde_json::to_value(place)?);
        Ok(())
    }

    fn lines(&self, file: &mut fs::File, from: u64, t: &mut Talk) -> Result<()> {
        file.seek(SeekFrom::Start(from))?;
        let mut r = BufReader::with_capacity(1 << 17, file);
        let mut line = vec![];
        t.from = from;
        loop {
            line.clear();
            let n = r.read_until(b'\n', &mut line)?;
            // the last line may still be being written: it is read the next time
            if n == 0 || !line.ends_with(b"\n") && serde_json::from_slice::<serde::de::IgnoredAny>(&line).is_err() {
                return Ok(());
            }
            (self.line)(t, line.trim_ascii());
            t.from += n as u64;
        }
    }
}

/// The last bytes before a place in a file, as a mark.
fn ends(file: &mut fs::File, at: u64) -> Option<String> {
    let from = at.saturating_sub(256);
    let mut b = vec![0; (at - from) as usize];
    file.seek(SeekFrom::Start(from)).ok()?;
    file.read_exact(&mut b).ok()?;
    Some(format!("{:x}", hash64(&[&String::from_utf8_lossy(&b)])))
}

/// Files, the latest changed first: what is new is found soon, also while the rest is still being read.
fn latest_first(mut files: Vec<PathBuf>) -> Vec<PathBuf> {
    files.sort_by_cached_key(|f| std::cmp::Reverse(fs::metadata(f).map(|m| changed(&m)).unwrap_or(0)));
    files
}

/// Goes through units one by one; what fails is counted, told at the end, and tried again the next time.
fn each<T>(name: &str, all: &[T], ledger: Ledger, out: &mut dyn Sink, mut read: impl FnMut(&T, &mut Ledger, &mut dyn Sink) -> Result<()>, key: impl Fn(&T) -> String) -> Done {
    let mut ledger = ledger;
    let mut wrong = 0;
    for (i, x) in all.iter().enumerate() {
        if out.stop() {
            return ledger.close(out, false);
        }
        if read(x, &mut ledger, out).is_err() {
            wrong += 1;
            ledger.failed(&key(x));
        }
        out.progress(i as u64 + 1, all.len() as u64);
    }
    if wrong > 0 {
        out.warn(format!("{name}: {wrong} of {} sessions could not be read", all.len()));
    }
    ledger.close(out, true)
}

/// Blocks that programs put into a talk, with all that is in them.
const INJECTED: [&str; 24] = [
    "system-reminder", "local-command-stdout", "local-command-stderr", "local-command-caveat", "command-message", "task-notification", "user-prompt-submit-hook", "ide_opened_file", "ide_selection", "ide_diagnostics", "environment_context", "user_instructions", "tools-used-before-summary", "turn_aborted", "permissions instructions", "skill", "skills_instructions",
    "collaboration_mode", "app-context", "additional_data", "attached_files", "cursor_rules_context", "open_and_recently_viewed_files", "bash-stdout",
];

/// What was really said: without the blocks a program put in, and without the marks around the rest.
pub fn spoken(s: &str) -> String {
    let start = s.trim_start();
    // said by a program in the user's name
    if ["Caveat: The messages below were generated", "This session is being continued from a previous conversation", "[Request interrupted by user", "# AGENTS.md instructions", "<user_info>"].iter().any(|p| start.starts_with(p)) {
        return String::new();
    }
    if !s.contains('<') {
        return s.trim().to_string();
    }
    // "/review main" is kept by its tool as marks for the name and for the rest
    if let Some(name) = between(s, "command-name") {
        let rest = between(s, "command-args").unwrap_or_default();
        return if rest.trim().is_empty() { String::new() } else { format!("/{} {}", name.trim().trim_start_matches('/'), rest.trim()) };
    }
    let mut s = s.to_string();
    for tag in INJECTED {
        while let Some(from) = open_tag(&s, tag) {
            let close = format!("</{}>", tag.split(' ').next().unwrap_or(tag));
            let to = s[from..].find(&close).map_or(s.len(), |i| from + i + close.len());
            s.replace_range(from..to, "");
        }
    }
    for tag in ["user_query", "pasted_content", "bash-input", "user_message", "timestamp"] {
        if let Some(from) = open_tag(&s, tag) {
            let to = s[from..].find('>').map_or(s.len(), |i| from + i + 1);
            s.replace_range(from..to, "");
            s = s.replacen(&format!("</{tag}>"), "", 1);
        }
    }
    s.trim().to_string()
}

fn open_tag(s: &str, tag: &str) -> Option<usize> {
    let open = format!("<{tag}");
    s.match_indices(&open).map(|(i, _)| i).find(|i| s[i + open.len()..].starts_with(['>', ' ', '\n']))
}

fn between(s: &str, tag: &str) -> Option<String> {
    let from = s.find(&format!("<{tag}>"))? + tag.len() + 2;
    let to = s[from..].find(&format!("</{tag}>"))?;
    Some(s[from..from + to].to_string())
}

/// One short line for a command run, a file changed, or something looked up on the web. None for all else.
pub fn tool(name: &str, input: &Value, folder: &str) -> Option<String> {
    let parsed;
    // some keep what a tool was given as text
    let input = match input.as_str().filter(|s| s.trim_start().starts_with('{')).and_then(|s| serde_json::from_str::<Value>(s).ok()) {
        Some(v) => {
            parsed = v;
            &parsed
        }
        None => input,
    };
    let first = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str()).map(str::to_string);
    let below = |p: String| match Path::new(&p).strip_prefix(folder) {
        Ok(r) if !folder.is_empty() && !r.as_os_str().is_empty() => r.to_string_lossy().into_owned(),
        _ => p,
    };
    let n = name.to_lowercase();
    let n = n.rsplit("__").next().unwrap_or(&n).replace(['-', '_', '.'], "");
    match n.trim_end_matches("v2") {
        "bash" | "shell" | "localshell" | "execcommand" | "runshellcommand" | "runterminalcmd" | "runterminalcommand" | "runinterminal" | "terminal" | "powershell" | "shellcommand" => {
            let command = first(&["command", "cmd", "script"]).or_else(|| {
                let words: Vec<&str> = input["command"].as_array().or(input["cmd"].as_array())?.iter().filter_map(Value::as_str).collect();
                Some(if words.len() == 3 && words[1].starts_with('-') { words[2].into() } else { words.join(" ") })
            })?;
            let line = command.lines().find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))?;
            (!secrets::in_command(line)).then(|| format!("$ {}", text::clip(line, 160)))
        }
        "edit" | "multiedit" | "write" | "notebookedit" | "writefile" | "replace" | "searchreplace" | "editfile" | "createfile" | "strreplaceeditor" | "strreplacebasededittool" | "deletefile" | "replacestringinfile" | "insertedit" | "inserteditintofile" | "multireplacestringinfile" => {
            let path = first(&["file_path", "path", "filePath", "target_file", "relativeWorkspacePath", "notebook_path", "relative_workspace_path"])?;
            Some(format!("changed {}", below(path)))
        }
        "applypatch" => {
            let patch = input.as_str().map(str::to_string).or_else(|| first(&["input", "patch", "patchText"]))?;
            let files: Vec<String> = patch.lines().filter_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|p| l.strip_prefix(p))).map(|p| below(p.trim().to_string())).collect();
            (!files.is_empty()).then(|| format!("changed {}", text::clip(&files.join(", "), 200)))
        }
        "websearch" | "googlewebsearch" => first(&["query", "search_term"]).map(|q| format!("searched the web: {}", text::clip(&q, 160))),
        "webfetch" | "fetch" => first(&["url"]).map(|u| format!("read {}", text::clip(&u, 160))),
        _ => None,
    }
}

/// The words of a message whose content is a text, or a list of pieces of which some are texts.
pub fn words_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(words_of).filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n"),
        Value::Object(o) if o.get("thought").and_then(Value::as_bool) != Some(true) => match o.get("type").and_then(Value::as_str) {
            None | Some("text" | "input_text" | "output_text" | "inputText" | "outputText" | "Text") => o.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_said() {
        assert_eq!(spoken("<system-reminder>\nrules\n</system-reminder>\nfix the <b>bug</b>"), "fix the <b>bug</b>");
        assert_eq!(spoken("<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>main</command-args>"), "/review main");
        assert_eq!(spoken("<command-name>/clear</command-name><command-args></command-args>"), "");
        assert_eq!(spoken("<environment_context>\n<cwd>/x</cwd>\n</environment_context>"), "");
        assert_eq!(spoken("look:\n<pasted_content id=\"1\">\nerror 7\n</pasted_content>"), "look:\n\nerror 7");
        assert_eq!(spoken("<system-reminder>cut off"), "");
        assert_eq!(spoken("<instructions>be brief</instructions> what is rust?"), "<instructions>be brief</instructions> what is rust?");
        assert_eq!(spoken("if a < b then <skills are fine>"), "if a < b then <skills are fine>");
    }

    #[test]
    fn a_line_for_what_a_tool_did() {
        let f = "/w";
        assert_eq!(tool("Bash", &json!({"command": "# all\ncargo test"}), f).unwrap(), "$ cargo test");
        assert_eq!(tool("shell", &json!("{\"command\":[\"bash\",\"-lc\",\"ls -la\"]}"), f).unwrap(), "$ ls -la");
        assert_eq!(tool("Edit", &json!({"file_path": "/w/src/a.rs", "old_string": "x"}), f).unwrap(), "changed src/a.rs");
        assert_eq!(tool("apply_patch", &json!("*** Begin Patch\n*** Update File: a.rs\n+x\n*** Add File: b.rs\n"), f).unwrap(), "changed a.rs, b.rs");
        assert_eq!(tool("mcp__hydor__web_search", &json!({"query": "tides"}), f).unwrap(), "searched the web: tides");
        assert!(tool("Bash", &json!({"command": "login --password hunter2"}), f).is_none());
        assert!(tool("Read", &json!({"file_path": "/w/a"}), f).is_none());
    }
}
