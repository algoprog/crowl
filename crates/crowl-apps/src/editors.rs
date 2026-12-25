//! The projects that were opened lately in VS Code and its family, and in the editors of JetBrains.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowl_core::config::AppSource;
use crowl_core::source::{Access, Done, Reader, Sink};
use crowl_core::{Found, Kind, Millis, hash64};
use serde_json::{Value, json};

use crate::db::{self, Db, plain, text};
use crate::here::{Here, changed, from_file_url, stamp};
use crate::ledger::{Ledger, skipped};
use crate::times;

const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    VsCode,
    JetBrains,
}

pub struct Editors {
    pub here: Here,
    pub of: Family,
}

/// Name, folder of its data, and the name its addresses start with.
const CODES: [(&str, &str, &str); 7] = [
    ("VS Code", "Code", "vscode"),
    ("VS Code Insiders", "Code - Insiders", "vscode-insiders"),
    ("VSCodium", "VSCodium", "vscodium"),
    ("Cursor", "Cursor", "cursor"),
    ("Windsurf", "Windsurf", "windsurf"),
    ("Kiro", "Kiro", "kiro"),
    ("Trae", "Trae", "trae"),
];

struct Project {
    path: String,
    /// The other computer it is on: "ssh-remote+box".
    remote: String,
    editor: String,
    used: Option<Millis>,
    open: String,
}

impl Editors {
    fn files(&self) -> Vec<(String, String, PathBuf)> {
        match self.of {
            Family::VsCode => CODES.iter().map(|(name, dir, scheme)| (name.to_string(), scheme.to_string(), self.here.data().join(dir).join("User/globalStorage/state.vscdb"))).filter(|f| f.2.is_file()).collect(),
            Family::JetBrains => ["%APPDATA%/JetBrains/*/options/recentProjects.xml", "%APPDATA%/JetBrains/*/options/recentSolutions.xml", "%APPDATA%/Google/AndroidStudio*/options/recentProjects.xml"]
                .iter()
                .flat_map(|p| self.here.find(p))
                .map(|f| {
                    // "PyCharm2026.1" and "IntelliJIdea2026.1" are the folders' names
                    let dir = f.iter().rev().nth(2).unwrap_or_default().to_string_lossy().into_owned();
                    let name = dir.split(|c: char| c.is_ascii_digit()).next().unwrap_or("");
                    let name = match name {
                        "IntelliJIdea" | "IdeaIC" => "IntelliJ IDEA",
                        "PyCharmCE" => "PyCharm",
                        "AndroidStudio" => "Android Studio",
                        n => n,
                    };
                    (name.to_string(), String::new(), f)
                })
                .collect(),
        }
    }
}

impl Reader for Editors {
    fn id(&self) -> &str {
        match self.of {
            Family::VsCode => "vscode-projects",
            Family::JetBrains => "jetbrains-projects",
        }
    }
    fn name(&self) -> &str {
        match self.of {
            Family::VsCode => "VS Code projects",
            Family::JetBrains => "JetBrains projects",
        }
    }
    fn about(&self) -> &str {
        match self.of {
            Family::VsCode => "Folders opened lately in VS Code, VSCodium, Cursor, Windsurf, Kiro and Trae",
            Family::JetBrains => "Projects opened lately in IntelliJ IDEA, PyCharm, WebStorm and the others, and in Android Studio",
        }
    }
    fn access(&self) -> Access {
        if self.files().is_empty() { Access::Absent } else { Access::Ready }
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.files().into_iter().filter_map(|f| f.2.parent().map(Path::to_path_buf)).collect()
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = self.files();
        let mut ledger = Ledger::open(out, how, VERSION);
        let mark = files.iter().map(|f| db::mark(&f.2)).collect::<Vec<_>>().join(" ");
        if ledger.untouched(&mark) {
            return Ok(ledger.close(out, true));
        }
        // one item for a folder, whichever editors opened it: the one that did so last opens it again
        let mut all: BTreeMap<String, (Project, Vec<String>)> = BTreeMap::new();
        for (editor, scheme, f) in &files {
            let read = match self.of {
                Family::VsCode => vscode(editor, scheme, f),
                Family::JetBrains => jetbrains(&self.here, editor, f),
            };
            let Ok(projects) = read else {
                out.warn(format!("{}: the list of projects of {editor} could not be read", self.name()));
                return Ok(ledger.close(out, false));
            };
            for p in projects {
                let key = format!("{}{}", p.remote, p.path);
                match all.get_mut(&key) {
                    None => drop(all.insert(key, (p, vec![editor.clone()]))),
                    Some((have, editors)) => {
                        if !editors.contains(editor) {
                            editors.push(editor.clone());
                        }
                        if p.used > have.used {
                            *have = p;
                        }
                    }
                }
            }
        }
        let since = times::since(how.days);
        for (key, (p, editors)) in all {
            let path = Path::new(&p.path);
            let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.path.clone());
            let gone = p.remote.is_empty() && !path.exists();
            if gone || since.is_some_and(|s| p.used.is_some_and(|u| u < s)) || skipped(how, &[&p.path, &title]) {
                continue;
            }
            let mut f = Found::new(Kind::Folder, key.clone(), title);
            f.open = p.open;
            f.place = path.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            if let Ok(d) = path.parent().unwrap_or(path).strip_prefix(&self.here.home) {
                f.place = if d.as_os_str().is_empty() { "~".into() } else { format!("~/{}", d.to_string_lossy()) };
            }
            f.extra.insert("editor".into(), json!(p.editor));
            if editors.len() > 1 {
                f.extra.insert("editors".into(), json!(editors));
            }
            if !p.remote.is_empty() {
                f.extra.insert("computer".into(), json!(p.remote.split_once('+').map_or(p.remote.as_str(), |r| r.1)));
            }
            f.used = p.used;
            f.modified = p.used;
            f.version = format!("{:x}", hash64(&[&format!("{}{}{:?}{}", f.open, f.place, f.used, json!(f.extra))]));
            let mark = f.version.clone();
            if !ledger.same(&key, &mark) {
                ledger.keep(out, &key, mark, vec![key.clone()], Value::Null);
                out.put(f)?;
            }
        }
        Ok(ledger.close(out, true))
    }
}

fn vscode(editor: &str, scheme: &str, file: &Path) -> Result<Vec<Project>> {
    let d = Db::open(file)?;
    let list = d.query_row("SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = 'history.recentlyOpenedPathsList'", [], |r| Ok(text(r, 0))).unwrap_or_default();
    let list: Value = serde_json::from_str(&list).unwrap_or_default();
    // the list has no dates; the storage of each folder changes while it is open
    let mut used: HashMap<String, Millis> = HashMap::new();
    let storage = file.parent().and_then(Path::parent).map(|u| u.join("workspaceStorage"));
    for dir in storage.and_then(|s| fs::read_dir(s).ok()).into_iter().flatten().flatten().map(|d| d.path()) {
        let Some(v) = fs::read(dir.join("workspace.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        let Some(address) = v["folder"].as_str().or(v["workspace"].as_str()) else { continue };
        if let Ok(m) = fs::metadata(dir.join("state.vscdb")) {
            let at = used.entry(address.into()).or_default();
            *at = (*at).max(changed(&m));
        }
    }
    let mut all = vec![];
    for e in list["entries"].as_array().into_iter().flatten() {
        let Some(address) = e["folderUri"].as_str().or(e["workspace"]["configPath"].as_str()) else { continue };
        let used = used.get(address).copied();
        let mut p = Project { path: String::new(), remote: String::new(), editor: editor.into(), used, open: String::new() };
        if let Some(path) = from_file_url(address) {
            p.open = format!("{scheme}://file{}{}", if path.starts_with('/') { "" } else { "/" }, address_of(&path));
            p.path = path;
        } else if let Some((computer, path)) = address.strip_prefix("vscode-remote://").and_then(|r| r.split_once('/')) {
            p.remote = percent_encoding::percent_decode_str(computer).decode_utf8_lossy().into_owned();
            p.path = format!("/{}", percent_encoding::percent_decode_str(path).decode_utf8_lossy());
            p.open = format!("{scheme}://vscode-remote/{computer}/{path}");
        } else {
            continue;
        }
        all.push(p);
    }
    Ok(all)
}

/// A path as it stands in an address.
fn address_of(path: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    const KEPT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b':');
    utf8_percent_encode(&path.replace('\\', "/"), KEPT).to_string()
}

/// `<entry key="$USER_HOME$/x">`, and up to its end the times it was opened and used.
fn jetbrains(here: &Here, editor: &str, file: &Path) -> Result<Vec<Project>> {
    let all = fs::read_to_string(file).map_err(|e| anyhow::anyhow!(plain(&e)))?;
    let list = all.split("<entry key=\"").skip(1).filter_map(|e| {
        let (key, rest) = e.split_once('"')?;
        let path = crate::text::entities(key).replace("$USER_HOME$", &here.home.to_string_lossy());
        // other names stand for the editor's own folders
        if path.contains('$') {
            return None;
        }
        let rest = rest.split("</entry>").next().unwrap_or("");
        let time = |name: &str| rest.split(&format!("name=\"{name}\" value=\"")).nth(1)?.split('"').next()?.parse::<i64>().ok().filter(|t| *t > 0);
        // a solution is a file: its folder is what is looked for
        let path = if path.ends_with(".sln") || path.ends_with(".slnx") { Path::new(&path).parent()?.to_string_lossy().into_owned() } else { path };
        Some(Project { open: path.clone(), path, remote: String::new(), editor: editor.into(), used: time("activationTimestamp").max(time("projectOpenTimestamp")) })
    });
    Ok(list.collect())
}

/// Commands typed in a shell: each once, with how often and when last.
pub struct Shells {
    pub here: Here,
}

/// Commands that say nothing about what was done.
const PLAIN: [&str; 26] = ["cd", "ls", "ll", "la", "l", "pwd", "clear", "exit", "history", "top", "htop", "cat", "less", "more", "man", "which", "echo", "vi", "vim", "nvim", "nano", "code", "open", "fg", "bg", "z"];
const LONGEST: usize = 4000;

impl Shells {
    fn files(&self) -> Vec<(&'static str, PathBuf)> {
        let all: [(&str, &str); 11] = [
            ("zsh", "~/.zsh_history"), ("zsh", "~/.zhistory"), ("zsh", "~/.histfile"), ("zsh", "~/.config/zsh/.zsh_history"), ("zsh", "~/.local/share/zsh/history"), ("zsh", "~/.local/state/zsh/history"), ("bash", "~/.bash_history"), ("fish", "~/.local/share/fish/fish_history"), ("PowerShell", "%APPDATA%/Microsoft/Windows/PowerShell/PSReadLine/ConsoleHost_history.txt"),
            ("PowerShell", "~/.local/share/powershell/PSReadLine/ConsoleHost_history.txt"), ("Nushell", "%APPDATA%/nushell/history.txt"),
        ];
        let mut found: Vec<(&str, PathBuf)> = all.iter().map(|(s, p)| (*s, self.here.path(p))).filter(|(_, p)| p.is_file()).collect();
        // a file that another shell's setting points to counts once
        let mut seen = std::collections::HashSet::new();
        found.retain(|(_, p)| seen.insert(p.canonicalize().unwrap_or_else(|_| p.clone())));
        found
    }
}

#[derive(Default)]
struct Typed {
    times: u32,
    first: Option<Millis>,
    last: Option<Millis>,
    shell: &'static str,
}

impl Reader for Shells {
    fn id(&self) -> &str {
        "shell-history"
    }
    fn name(&self) -> &str {
        "Terminal commands"
    }
    fn about(&self) -> &str {
        "Commands you typed in zsh, bash, fish, PowerShell or Nushell. Those with a password, a token or a key are left out"
    }
    fn access(&self) -> Access {
        if self.files().is_empty() { Access::Absent } else { Access::Ready }
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.files().into_iter().map(|f| f.1).collect()
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = self.files();
        let mut ledger = Ledger::open(out, how, VERSION);
        if ledger.untouched(&files.iter().map(|f| stamp(&f.1)).collect::<Vec<_>>().join(" ")) {
            return Ok(ledger.close(out, true));
        }
        let mut all: BTreeMap<String, Typed> = BTreeMap::new();
        for (shell, f) in &files {
            let Ok(bytes) = fs::read(f) else {
                out.warn(format!("Terminal commands: the history of {shell} could not be read"));
                return Ok(ledger.close(out, false));
            };
            for (command, at) in commands(shell, &bytes) {
                let c = command.trim().to_string();
                if !worth(&c) || skipped(how, &[&c, c.split_whitespace().next().unwrap_or("")]) {
                    continue;
                }
                let t = all.entry(c).or_default();
                t.times += 1;
                t.first = [t.first, at].into_iter().flatten().min();
                t.last = t.last.max(at);
                t.shell = shell;
            }
        }
        let since = times::since(how.days);
        all.retain(|_, t| since.is_none_or(|s| t.last.is_none_or(|l| l >= s)));
        let before: HashMap<String, u64> = ledger.before("all").map(|u| u.items("all").into_iter().zip(u.state.as_array().into_iter().flatten().filter_map(Value::as_u64)).collect()).unwrap_or_default();
        let (mut names, mut counts) = (vec![], vec![]);
        for (command, t) in all {
            let ext = format!("{:016x}", hash64(&[&command]));
            match before.get(&ext) {
                Some(n) if *n == t.times as u64 => {}
                Some(_) => out.uses(&ext, t.times, t.last),
                None => {
                    let mut f = Found::new(Kind::Code, ext.clone(), crate::text::clip(command.lines().next().unwrap_or(""), 120));
                    f.place = t.shell.into();
                    f.created = t.first;
                    f.uses = t.times;
                    f.used = t.last;
                    f.version = VERSION.to_string();
                    f.parts.push(crowl_core::Part::text(command));
                    out.put(f)?;
                }
            }
            names.push(ext);
            counts.push(t.times);
        }
        ledger.keep(out, "all", "", names, json!(counts));
        Ok(ledger.close(out, true))
    }
}

fn worth(c: &str) -> bool {
    let first = c.split_whitespace().next().unwrap_or("");
    c.len() <= LONGEST && c.split_whitespace().nth(1).is_some() && !PLAIN.contains(&first) && !crate::secrets::in_command(c)
}

fn commands(shell: &str, bytes: &[u8]) -> Vec<(String, Option<Millis>)> {
    let unix = |s: &str| s.trim().parse::<f64>().ok().and_then(times::unix);
    match shell {
        "zsh" => {
            // zsh writes some bytes as a mark and the byte with one bit turned
            let mut b = Vec::with_capacity(bytes.len());
            let mut it = bytes.iter();
            while let Some(c) = it.next() {
                b.push(if *c == 0x83 { it.next().map_or(0x83, |n| n ^ 32) } else { *c });
            }
            let all = String::from_utf8_lossy(&b);
            let mut list = vec![];
            for l in joined(&all, '\\') {
                // ": 1772366400:0;git push"
                match l.strip_prefix(": ").and_then(|r| r.split_once(';')).and_then(|(t, c)| Some((unix(t.split(':').next()?)?, c))) {
                    Some((at, c)) => list.push((c.to_string(), Some(at))),
                    None => list.push((l, None)),
                }
            }
            list
        }
        "bash" => {
            let all = String::from_utf8_lossy(bytes).into_owned();
            let (mut list, mut at) = (vec![], None);
            for l in all.lines() {
                match l.strip_prefix('#').filter(|r| r.len() >= 9 && r.chars().all(|c| c.is_ascii_digit())) {
                    Some(t) => at = unix(t),
                    None => list.push((l.to_string(), at.take())),
                }
            }
            list
        }
        "fish" => {
            let all = String::from_utf8_lossy(bytes).into_owned();
            let mut list: Vec<(String, Option<Millis>)> = vec![];
            for l in all.lines() {
                if let Some(c) = l.strip_prefix("- cmd: ") {
                    list.push((c.replace("\\\\", "\u{1}").replace("\\n", "\n").replace('\u{1}', "\\"), None));
                } else if let (Some(t), Some(last)) = (l.strip_prefix("  when: "), list.last_mut()) {
                    last.1 = unix(t);
                }
            }
            list
        }
        "PowerShell" => joined(&String::from_utf8_lossy(bytes), '`').into_iter().map(|c| (c, None)).collect(),
        _ => String::from_utf8_lossy(bytes).lines().map(|l| (l.to_string(), None)).collect(),
    }
}

/// Lines, where one that ends with `mark` goes on in the next.
fn joined(all: &str, mark: char) -> Vec<String> {
    let mut list: Vec<String> = vec![];
    let mut on = false;
    for l in all.lines() {
        let more = l.ends_with(mark);
        let l = if more { &l[..l.len() - mark.len_utf8()] } else { l };
        match list.last_mut().filter(|_| on) {
            Some(last) => {
                last.push('\n');
                last.push_str(l);
            }
            None => list.push(l.into()),
        }
        on = more;
    }
    list
}
