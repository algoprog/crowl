//! Hydor: its list of sessions, whose transcripts are files of Claude Code and Codex.
//!
//! A session that runs with the user's own Claude Code or Codex account is written to that tool's folder, and comes in
//! through its reader. So that nothing comes in twice, only transcripts in Hydor's own folders are read here, unless
//! the user asks for all of them (`with.all = true`, for those who switch the other two off).

use std::path::PathBuf;

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use serde_json::json;

use super::{About, Transcript, VERSION, claude, codex, each};
use crate::db::{Db, number, text, whole, yes};
use crate::here::Here;
use crate::ledger::Ledger;
use crate::times;

pub struct Hydor {
    pub here: Here,
}

struct Row {
    key: String,
    agent: String,
    path: PathBuf,
    title: String,
    named: bool,
    archived: bool,
    starred: bool,
    parent: String,
    updated: Option<i64>,
}

impl Hydor {
    fn root(&self) -> PathBuf {
        self.here.home.join(".naget-agent")
    }

    /// Where the running app answers: said in the settings, else in its own settings file, else its usual place.
    fn port(&self, how: &AppSource) -> u64 {
        let said = how.with.get("port").and_then(|p| p.as_u64().or_else(|| p.as_str()?.parse().ok()));
        let file = std::fs::read_to_string(self.here.home.join(".config/hydor.env")).unwrap_or_default();
        said.or_else(|| file.lines().find_map(|l| l.trim().trim_start_matches("export ").strip_prefix("PORT=")?.trim_matches(['"', '\'', ' ']).parse().ok())).unwrap_or(8790)
    }

    fn rows(&self) -> Result<Vec<Row>> {
        let d = Db::open(&self.root().join("naget-agent.db"))?;
        let app = d.has("app_sessions", "key");
        let of = |names: &[&str]| if app { d.col("app_sessions", "a", names) } else { "NULL".into() };
        let sql = format!(
            "SELECT s.key, {}, s.path, coalesce({}, ''), coalesce({}, ''), {}, {}, coalesce({}, ''), {} FROM sessions s {} WHERE coalesce({}, 0) = 0",
            d.col("sessions", "s", &["agent"]),
            of(&["title"]),
            d.any("sessions", "s", &["title", "first_prompt"]),
            of(&["archived"]),
            of(&["starred", "pinned"]),
            d.col("sessions", "s", &["parent_key"]),
            d.col("sessions", "s", &["updated_at"]),
            if app { "LEFT JOIN app_sessions a ON a.key = s.key" } else { "" },
            d.col("sessions", "s", &["hidden"]),
        );
        let mut q = d.prepare(&sql)?;
        let rows = q.query_map([], |r| {
            let own = text(r, 3);
            Ok(Row { key: text(r, 0), agent: text(r, 1), path: PathBuf::from(text(r, 2)), named: !own.is_empty(), title: if own.is_empty() { text(r, 4) } else { own }, archived: yes(r, 5), starred: whole(r, 6) != 0, parent: text(r, 7), updated: number(r, 8).and_then(times::unix) })
        })?;
        let mut rows: Vec<Row> = rows.flatten().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.updated));
        Ok(rows)
    }
}

impl Reader for Hydor {
    fn id(&self) -> &str {
        "hydor"
    }
    fn name(&self) -> &str {
        "Hydor"
    }
    fn about(&self) -> &str {
        "Sessions with the agents in Hydor. Those that use your own Claude Code or Codex account come in through these two"
    }
    fn access(&self) -> Access {
        if self.root().join("naget-agent.db").is_file() { Access::Ready } else { Access::Absent }
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.root(), self.root().join("accounts")]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let all = how.with.get("all").and_then(|v| v.as_bool()) == Some(true);
        let root = self.root().canonicalize().unwrap_or_else(|_| self.root());
        let rows: Vec<Row> = self.rows()?.into_iter().filter(|r| r.path.canonicalize().is_ok_and(|p| p.is_file() && (all || p.starts_with(&root)))).collect();
        let port = self.port(how);
        let ledger = Ledger::open(out, how, VERSION);
        let read = |r: &Row, ledger: &mut Ledger, out: &mut dyn Sink| {
            let codex = r.agent.contains("codex") || r.path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("rollout-"));
            let mut about = About { assistant: if codex { "Codex" } else { "Claude" }.into(), open: format!("http://127.0.0.1:{port}/s/{}", r.key), starred: r.starred, ..Default::default() };
            about.extra.insert("app".into(), json!("Hydor"));
            if r.archived {
                about.extra.insert("archived".into(), json!(true));
            }
            if !r.parent.is_empty() {
                about.extra.insert("helper".into(), json!(true));
            }
            // a change of these alone counts as a change of the session
            let title = (!r.title.is_empty()).then(|| (if r.named { 2 } else { 1 }, r.title.clone()));
            Transcript { file: &r.path, key: r.key.clone(), title, id: Some(r.key.clone()), line: if codex { codex::line } else { claude::line }, about: &|_| about.clone() }.read(&self.here, how, ledger, out)
        };
        Ok(each(self.name(), &rows, ledger, out, read, |r| r.key.clone()))
    }
}
