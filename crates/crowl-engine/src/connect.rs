//! Connects AI assistants with Crowl. Each keeps a list of tools in a file of its own; Crowl is put into it, or taken
//! out again, and nothing else in the file is touched (see `jsonc`). A file that cannot be read is left as it is.
//!
//! What an assistant starts is `bin/crowl` in Crowl's folder: a place that stays the same when Crowl is updated or moved.

use std::collections::HashMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, anyhow, bail, ensure};
use crowl_core::config::{home, short};
use crowl_core::said;
use serde::Serialize;
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Table};

use crate::jsonc;

/// How the entry is called in all of them.
const NAME: &str = "crowl";

/// How a file lists its tools.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// Under this name in a JSON file.
    Json(&'static str),
    Toml,
}

/// An assistant that Crowl can connect by itself.
struct Kind {
    id: &'static str,
    name: &'static str,
    form: Form,
}
const fn one(id: &'static str, name: &'static str, form: Form) -> Kind {
    Kind { id, name, form }
}
const KINDS: &[Kind] = &[
    // https://code.claude.com/docs/en/mcp
    one("claude-code", "Claude Code", Form::Json("mcpServers")),
    // https://modelcontextprotocol.io/docs/develop/connect-local-servers
    one("claude", "Claude (the app)", Form::Json("mcpServers")),
    // the same file for the command line, the editors and the app: https://learn.chatgpt.com/docs/extend/mcp
    one("codex", "Codex and ChatGPT", Form::Toml),
    // https://cursor.com/docs/mcp
    one("cursor", "Grok Build (formerly Cursor)", Form::Json("mcpServers")),
    // also what VS Code reads: https://code.visualstudio.com/docs/agents/reference/mcp-configuration
    one("copilot", "GitHub Copilot", Form::Json("mcpServers")),
    // https://geminicli.com/docs/tools/mcp-server/
    one("gemini-cli", "Gemini CLI", Form::Json("mcpServers")),
    // https://antigravity.google/docs/mcp/
    one("antigravity", "Antigravity", Form::Json("mcpServers")),
    // https://docs.devin.ai/cli/extensibility/mcp/configuration
    one("devin", "Devin", Form::Json("mcpServers")),
    // https://lmstudio.ai/docs/app/mcp
    one("lm-studio", "LM Studio", Form::Json("mcpServers")),
    // https://zed.dev/docs/ai/mcp
    one("zed", "Zed", Form::Json("context_servers")),
];

/// Where programs keep their settings on this computer.
pub struct Homes {
    home: PathBuf,
    vars: HashMap<&'static str, PathBuf>,
}
impl Homes {
    pub fn here() -> Homes {
        let var = |n: &'static str| std::env::var_os(n).map(PathBuf::from).filter(|p| p.is_absolute()).map(|p| (n, p));
        Homes { home: home(), vars: ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "COPILOT_HOME", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].into_iter().filter_map(var).collect() }
    }
    fn or(&self, var: &str, usual: &str) -> PathBuf {
        self.vars.get(var).cloned().unwrap_or_else(|| self.home.join(usual))
    }
    /// The folder of programs that keep to the ways of Unix also on a Mac.
    fn dot_config(&self) -> PathBuf {
        if cfg!(windows) { self.or("APPDATA", "AppData/Roaming") } else { self.or("XDG_CONFIG_HOME", ".config") }
    }
    /// The folder where the system wants them.
    fn support(&self) -> PathBuf {
        if cfg!(target_os = "macos") { self.home.join("Library/Application Support") } else { self.dot_config() }
    }

    /// The file of an assistant, and whether the assistant is on this computer.
    fn file(&self, id: &str) -> (PathBuf, bool) {
        let within = |dir: PathBuf, file: &str| (dir.join(file), dir.is_dir());
        match id {
            "claude-code" => match self.vars.get("CLAUDE_CONFIG_DIR") {
                Some(d) => within(d.clone(), ".claude.json"),
                None => {
                    let f = self.home.join(".claude.json");
                    let here = f.exists() || self.home.join(".claude").is_dir();
                    (f, here)
                }
            },
            "claude" => within(self.packaged("Claude_").unwrap_or_else(|| self.support().join("Claude")), "claude_desktop_config.json"),
            "codex" => within(self.or("CODEX_HOME", ".codex"), "config.toml"),
            "cursor" => within(self.home.join(".cursor"), "mcp.json"),
            "copilot" => {
                let (f, here) = within(self.or("COPILOT_HOME", ".copilot"), "mcp-config.json");
                (f, here || self.support().join("Code/User").is_dir())
            }
            "gemini-cli" => {
                let f = self.home.join(".gemini/settings.json");
                let here = f.exists();
                (f, here)
            }
            "antigravity" => {
                let (f, here) = within(self.home.join(".gemini/config"), "mcp_config.json");
                (f, here || self.home.join(".gemini/antigravity").is_dir())
            }
            "devin" => within(self.dot_config().join("devin"), "mcp_config.json"),
            "lm-studio" => within(self.home.join(".lmstudio"), "mcp.json"),
            "zed" => within(self.dot_config().join(if cfg!(windows) { "Zed" } else { "zed" }), "settings.json"),
            _ => (PathBuf::new(), false),
        }
    }
    /// Apps from Microsoft's store have a folder of their own in place of the usual one.
    fn packaged(&self, begins: &str) -> Option<PathBuf> {
        let all = self.vars.get("LOCALAPPDATA").filter(|_| cfg!(windows))?.join("Packages");
        let own = std::fs::read_dir(all).ok()?.flatten().find(|d| d.file_name().to_string_lossy().starts_with(begins))?;
        Some(own.path().join("LocalCache").join("Roaming").join("Claude")).filter(|p| p.is_dir())
    }
}

/// What is started, and with what.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Command {
    pub command: String,
    pub args: Vec<String>,
}
impl Command {
    /// For the Crowl that keeps its things in `dir`.
    pub fn of(dir: &Path) -> Command {
        let mut args = vec!["mcp".to_string()];
        // where it would look without being told; some assistants pass few of the user's variables on
        let usual = if cfg!(target_os = "linux") { home().join(".config/Crowl") } else { crate::home() };
        if dir != usual {
            args.extend(["--data".into(), dir.to_string_lossy().into_owned()]);
        }
        Command { command: at(dir).to_string_lossy().into_owned(), args }
    }
    fn entry(&self, id: &str) -> Value {
        let mut v = json!({"command": self.command, "args": self.args});
        match id {
            "claude-code" => v["type"] = json!("stdio"),
            "copilot" => (v["type"], v["tools"]) = (json!("stdio"), json!(["*"])),
            _ => {}
        }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Connected,
    /// It can be connected.
    Ready,
    /// It has an entry for Crowl that starts something else.
    Other,
    /// Its file cannot be read.
    Unreadable,
}
/// An assistant on this computer.
#[derive(Clone, Debug, Serialize)]
pub struct Assistant {
    pub id: &'static str,
    pub name: &'static str,
    /// The file Crowl is put into.
    pub file: String,
    pub state: State,
    pub error: String,
}

/// The assistants on this computer.
pub fn list(homes: &Homes, c: &Command) -> Vec<Assistant> {
    let state = |k: &Kind, f: &Path| -> Result<State> {
        let there = match read(f)? {
            Some(text) => entry(&text, k.form)?,
            None => None,
        };
        Ok(match there {
            None => State::Ready,
            Some(there) if there == *c => State::Connected,
            Some(_) => State::Other,
        })
    };
    KINDS
        .iter()
        .filter_map(|k| {
            let (file, here) = homes.file(k.id);
            let (state, error) = here.then(|| state(k, &file).map_or_else(|e| (State::Unreadable, said(&e)), |s| (s, String::new())))?;
            Some(Assistant { id: k.id, name: k.name, file: short(&file.to_string_lossy()), state, error })
        })
        .collect()
}

/// Puts Crowl into the file of an assistant, or takes it out.
pub fn connect(homes: &Homes, id: &str, c: Option<&Command>) -> Result<()> {
    let k = kind(id)?;
    let (file, here) = homes.file(id);
    ensure!(here, "{} is not on this computer.", k.name);
    let how = |text: &str| -> Result<String> {
        match k.form {
            Form::Json(list) => jsonc::change(text, &[list], NAME, c.map(|c| c.entry(id)).as_ref()),
            Form::Toml => in_toml(text, c),
        }
    };
    let locked = id == "claude-code";
    rewrite(&file, locked, how).with_context(|| format!("{} could not be changed, and is as it was", short(&file.to_string_lossy())))
}
fn kind(id: &str) -> Result<&'static Kind> {
    KINDS.iter().find(|k| k.id == id).ok_or_else(|| anyhow!("Crowl does not know “{id}”. It can connect {}.", KINDS.iter().map(|k| k.id).collect::<Vec<_>>().join(", ")))
}

/// What a file has for Crowl.
fn entry(text: &str, form: Form) -> Result<Option<Command>> {
    let words = |v: &mut dyn Iterator<Item = Option<String>>| v.flatten().collect::<Vec<_>>();
    Ok(match form {
        Form::Json(list) if text.trim().is_empty() => None.filter(|_| list.is_empty()),
        Form::Json(list) => {
            let v = jsonc::read(text)?;
            v[list].get(NAME).map(|e| Command { command: e["command"].as_str().unwrap_or_default().into(), args: words(&mut e["args"].as_array().into_iter().flatten().map(|a| a.as_str().map(String::from))) })
        }
        Form::Toml => {
            let d: DocumentMut = text.parse()?;
            let e = d.get("mcp_servers").and_then(|s| s.get(NAME));
            e.map(|e| Command { command: e.get("command").and_then(Item::as_str).unwrap_or_default().into(), args: words(&mut e.get("args").and_then(Item::as_array).into_iter().flatten().map(|a| a.as_str().map(String::from))) })
        }
    })
}

fn in_toml(text: &str, c: Option<&Command>) -> Result<String> {
    let mut d: DocumentMut = text.parse()?;
    match c {
        Some(c) => {
            if entry(text, Form::Toml)?.as_ref() == Some(c) {
                return Ok(text.into());
            }
            let all = d.entry("mcp_servers").or_insert_with(|| {
                let mut t = Table::new();
                // only `[mcp_servers.crowl]` is written, not an empty `[mcp_servers]`
                t.set_implicit(true);
                Item::Table(t)
            });
            let mut own = Table::new();
            own.insert("command", c.command.as_str().into());
            own.insert("args", Array::from_iter(&c.args).into());
            let all = all.as_table_like_mut().context("“mcp_servers” is not a list of tools")?;
            // one that was there keeps what the user set beside it
            match all.get_mut(NAME).and_then(Item::as_table_like_mut) {
                Some(old) => own.into_iter().for_each(|(k, v)| _ = old.insert(&k, v)),
                None => _ = all.insert(NAME, Item::Table(own)),
            }
        }
        None => {
            if let Some(all) = d.get_mut("mcp_servers").and_then(Item::as_table_like_mut) {
                all.remove(NAME);
            }
        }
    }
    let new = d.to_string();
    ensure!(entry(&new, Form::Toml)?.as_ref() == c, "it could not be written");
    Ok(new)
}

fn read(f: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(f) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == ErrorKind::InvalidData => bail!("it is not text"),
        Err(e) => Err(e.into()),
    }
}

/// Changes a file that others may write too: what they write meanwhile is not lost, and the file is whole at any time.
fn rewrite(file: &Path, locked: bool, how: impl Fn(&str) -> Result<String>) -> Result<()> {
    // where it only leads to another file, that one is meant
    let file = if file.is_symlink() { file.canonicalize().context("it leads to a file that is not there")? } else { file.to_path_buf() };
    let dir = file.parent().context("it has no folder")?;
    std::fs::create_dir_all(dir)?;
    let _lock = locked.then(|| Lock::on(&file)).transpose()?;
    for _ in 0..5 {
        let old = read(&file)?;
        let new = how(old.as_deref().unwrap_or_default())?;
        if new == old.as_deref().unwrap_or_default() {
            return Ok(());
        }
        let beside = tempfile(dir, &file)?;
        let done = (|| {
            let mut f = std::fs::OpenOptions::new().write(true).open(&beside)?;
            f.write_all(new.as_bytes())?;
            f.sync_all()?;
            if let Ok(m) = std::fs::metadata(&file) {
                std::fs::set_permissions(&beside, m.permissions())?;
            }
            // changed since it was read: begin again
            if read(&file)? != old {
                return Ok(false);
            }
            std::fs::rename(&beside, &file)?;
            anyhow::Ok(true)
        })();
        if !matches!(done, Ok(true)) {
            _ = std::fs::remove_file(&beside);
        }
        if done? {
            return Ok(());
        }
    }
    bail!("another program keeps writing it: try again in a moment")
}
/// An empty file that only the user can read, for these files may hold keys.
fn tempfile(dir: &Path, file: &Path) -> Result<PathBuf> {
    let p = dir.join(format!("{}.crowl-{}", file.file_name().unwrap_or_default().to_string_lossy(), &crate::secret()?[..8]));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&p)?;
    Ok(p)
}

/// Claude Code writes its file all the time, and says so with a folder beside it.
struct Lock(PathBuf);
impl Lock {
    /// One this old was left behind.
    const OLD: Duration = Duration::from_secs(10);

    fn on(file: &Path) -> Result<Lock> {
        let dir = PathBuf::from(format!("{}.lock", file.to_string_lossy()));
        for _ in 0..60 {
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Lock(dir)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let since = std::fs::metadata(&dir).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
                    if since.is_some_and(|s| s > Lock::OLD) {
                        _ = std::fs::remove_dir(&dir);
                    } else {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        bail!("another program is writing it: try again in a moment")
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        _ = std::fs::remove_dir(&self.0);
    }
}

// ---- the command

fn at(dir: &Path) -> PathBuf {
    dir.join("bin").join(if cfg!(windows) { "crowl.exe" } else { "crowl" })
}

/// Puts the command in place, or up to date: it leads to this program. Where that would not hold, it is a copy: an
/// AppImage is somewhere else at each start, and on Windows a program that runs cannot be replaced by a new version.
pub fn put(dir: &Path) -> Result<()> {
    let own = std::env::current_exe()?.canonicalize()?;
    let to = at(dir);
    std::fs::create_dir_all(to.parent().context("no folder")?)?;
    #[cfg(unix)]
    if std::env::var_os("APPIMAGE").is_none() {
        if std::fs::read_link(&to).is_ok_and(|l| l == own) {
            return Ok(());
        }
        let new = to.with_extension("new");
        _ = std::fs::remove_file(&new);
        std::os::unix::fs::symlink(&own, &new)?;
        return Ok(std::fs::rename(&new, &to)?);
    }
    // what it is a copy of
    let (of, about) = (to.with_extension("of"), std::fs::metadata(&own)?);
    let mark = format!("{} {} {:?}", env!("CARGO_PKG_VERSION"), about.len(), about.modified().ok());
    if to.is_file() && std::fs::read_to_string(&of).is_ok_and(|m| m == mark) {
        return Ok(());
    }
    let (new, old) = (to.with_extension("new"), to.with_extension("old"));
    std::fs::copy(&own, &new)?;
    // the one before may still run for an assistant: it can be moved, and is taken away the next time
    _ = std::fs::remove_file(&old);
    _ = std::fs::rename(&to, &old);
    std::fs::rename(&new, &to)?;
    _ = std::fs::remove_file(&old);
    Ok(std::fs::write(&of, mark)?)
}
/// Has the command in place while it is `wanted`, and up to date after Crowl was updated or moved.
pub fn keep(dir: &Path, wanted: bool) {
    let to = at(dir);
    if (wanted || to.is_file() || to.is_symlink()) && let Err(e) = put(dir) {
        tracing::warn!("the command for assistants could not be put in place: {e:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer with these files, by their place under the home folder.
    fn with(files: &[(&str, &str)]) -> (tempfile::TempDir, Homes) {
        let d = tempfile::tempdir().unwrap();
        for (p, text) in files {
            let p = d.path().join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let home = d.path().canonicalize().unwrap();
        let vars = if cfg!(windows) { [("APPDATA", home.join("AppData/Roaming"))].into() } else { HashMap::new() };
        (d, Homes { home, vars })
    }
    fn crowl() -> Command {
        Command { command: "/c/bin/crowl".into(), args: vec!["mcp".into()] }
    }
    fn states(h: &Homes) -> Vec<(&'static str, State)> {
        list(h, &crowl()).into_iter().map(|a| (a.id, a.state)).collect()
    }
    fn text(h: &Homes, p: &str) -> String {
        std::fs::read_to_string(h.home.join(p)).unwrap()
    }

    #[test]
    fn finds_who_is_here_and_connects_them() {
        let claude = "{\n  \"numStartups\": 12,\n  \"mcpServers\": {\n    \"notes\": {\n      \"command\": \"notes\"\n    }\n  },\n  \"secret\": \"keep me\"\n}";
        let codex = "# mine\nmodel = \"gpt\"   # the usual\n\n[mcp_servers.notes]\ncommand = \"notes\"\n\n[tui]\ntheme = \"dark\"\n";
        let (_d, h) = with(&[(".claude.json", claude), (".codex/config.toml", codex), (".lmstudio/x", ""), (".gemini/config/x", ""), ("else/x", "")]);
        use State::*;
        assert_eq!(states(&h), [("claude-code", Ready), ("codex", Ready), ("antigravity", Ready), ("lm-studio", Ready)]);
        for id in ["claude-code", "codex", "antigravity", "lm-studio"] {
            connect(&h, id, Some(&crowl())).unwrap();
            connect(&h, id, Some(&crowl())).unwrap();
        }
        assert_eq!(states(&h), [("claude-code", Connected), ("codex", Connected), ("antigravity", Connected), ("lm-studio", Connected)]);
        let v: Value = serde_json::from_str(&text(&h, ".claude.json")).unwrap();
        assert_eq!((&v["mcpServers"]["crowl"], &v["mcpServers"]["notes"]["command"], &v["secret"]), (&json!({"type": "stdio", "command": "/c/bin/crowl", "args": ["mcp"]}), &json!("notes"), &json!("keep me")));
        let t = text(&h, ".codex/config.toml");
        assert!(t.contains("model = \"gpt\"   # the usual") && t.contains("[mcp_servers.crowl]\ncommand = \"/c/bin/crowl\"\nargs = [\"mcp\"]\n") && !t.contains("[mcp_servers]"), "{t}");
        // and all is as it was again
        for id in ["claude-code", "codex", "antigravity", "lm-studio"] {
            connect(&h, id, None).unwrap();
            connect(&h, id, None).unwrap();
        }
        assert_eq!((text(&h, ".claude.json"), text(&h, ".codex/config.toml")), (claude.into(), codex.into()));
        assert_eq!(std::fs::read_dir(&h.home).unwrap().count(), 5, "nothing is left behind");
        assert!(connect(&h, "zed", Some(&crowl())).unwrap_err().to_string().contains("not on this computer"));
        assert!(connect(&h, "hal", Some(&crowl())).unwrap_err().to_string().contains("claude-code, claude"));
    }

    #[test]
    fn a_new_file_and_an_older_entry() {
        let (_d, h) = with(&[(".codex/x", ""), (".cursor/mcp.json", "{\"mcpServers\": {\"crowl\": {\"command\": \"/old/crowl\", \"args\": [\"mcp\"]}}}")]);
        assert_eq!(states(&h), [("codex", State::Ready), ("cursor", State::Other)]);
        connect(&h, "codex", Some(&crowl())).unwrap();
        connect(&h, "cursor", Some(&crowl())).unwrap();
        assert_eq!(text(&h, ".codex/config.toml"), "[mcp_servers.crowl]\ncommand = \"/c/bin/crowl\"\nargs = [\"mcp\"]\n");
        assert_eq!(states(&h), [("codex", State::Connected), ("cursor", State::Connected)]);
        // what the user set for it stays
        let own = "[mcp_servers.crowl]\ncommand = \"/old/crowl\"\nargs = []\ntool_timeout_sec = 90\n";
        std::fs::write(h.home.join(".codex/config.toml"), own).unwrap();
        connect(&h, "codex", Some(&crowl())).unwrap();
        assert!(text(&h, ".codex/config.toml").contains("tool_timeout_sec = 90"));
    }

    #[test]
    fn what_cannot_be_read_is_left_alone() {
        let (_d, h) = with(&[(".claude.json", "{ not mine"), (".codex/config.toml", "= x")]);
        assert_eq!(states(&h), [("claude-code", State::Unreadable), ("codex", State::Unreadable)]);
        for id in ["claude-code", "codex"] {
            let e = said(&connect(&h, id, Some(&crowl())).unwrap_err());
            assert!(e.contains("could not be changed, and is as it was"), "{e}");
        }
        assert_eq!((text(&h, ".claude.json"), text(&h, ".codex/config.toml")), ("{ not mine".into(), "= x".into()));
        assert!(!h.home.join(".claude.json.lock").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_and_rights_stay() {
        use std::os::unix::fs::PermissionsExt;
        let (_d, h) = with(&[("dots/claude.json", "{}")]);
        let (real, link) = (h.home.join("dots/claude.json"), h.home.join(".claude.json"));
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        connect(&h, "claude-code", Some(&crowl())).unwrap();
        assert!(link.is_symlink() && std::fs::read_to_string(&real).unwrap().contains("crowl"));
        assert_eq!(std::fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn waits_for_who_writes_and_loses_nothing_of_theirs() {
        let (_d, h) = with(&[(".claude.json", "{\"n\": 0}")]);
        let (file, lock) = (h.home.join(".claude.json"), h.home.join(".claude.json.lock"));
        std::fs::create_dir(&lock).unwrap();
        let other = std::thread::spawn({
            let (file, lock) = (file.clone(), lock.clone());
            move || {
                std::thread::sleep(Duration::from_millis(300));
                std::fs::write(&file, "{\"n\": 1}").unwrap();
                std::fs::remove_dir(&lock).unwrap();
            }
        });
        connect(&h, "claude-code", Some(&crowl())).unwrap();
        other.join().unwrap();
        let v = jsonc::read(&text(&h, ".claude.json")).unwrap();
        assert!(v["n"] == 1 && v["mcpServers"]["crowl"].is_object() && !lock.exists());
    }

    #[test]
    fn the_command_leads_to_this_program() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("Crowl things");
        keep(&dir, false);
        assert!(!dir.exists(), "it is made only when assistants are let in");
        put(&dir).unwrap();
        put(&dir).unwrap();
        let c = Command::of(&dir);
        assert_eq!(c.args, ["mcp", "--data", dir.to_str().unwrap()]);
        assert_eq!(std::fs::metadata(&c.command).unwrap().len(), std::fs::metadata(std::env::current_exe().unwrap()).unwrap().len());
        assert_eq!(Command::of(&crate::home()).args.first().unwrap(), "mcp");
    }
}
