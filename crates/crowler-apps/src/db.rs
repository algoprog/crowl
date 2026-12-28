//! Reading the SQLite databases of other apps without disturbing them.
//!
//! An app that is open holds its database locked, and its latest changes are in a second file beside it. So both are
//! copied to a folder of Crowler's own (on a Mac that takes no time and no space) and read there; the copy goes at the end.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Row, types::ValueRef};
use tempfile::TempDir;

use crate::here::{beside, stamp};

const PREFIX: &str = "crowler-reading-";
/// The time of a file moves by steps, of up to 16 ms.
const STEP: Duration = Duration::from_millis(20);

pub struct Db {
    con: Connection,
    columns: HashMap<String, HashSet<String>>,
    _copy: TempDir,
}

impl Deref for Db {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.con
    }
}

impl Db {
    pub fn open(file: &Path) -> Result<Db> {
        clear_leftovers();
        let copy = tempfile::Builder::new().prefix(PREFIX).tempdir().context("there is no room for a copy to read from")?;
        let to = copy_to(file, copy.path(), "db.sqlite")?;
        // not read-only: changes still beside the database are folded into the copy
        let con = Connection::open_with_flags(&to, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        con.busy_timeout(Duration::from_secs(2))?;
        // Anki orders names in a way of its own; without a stand-in its tables cannot be read
        con.create_collation("unicase", |a, b| a.to_lowercase().cmp(&b.to_lowercase()))?;
        let mut db = Db { con, columns: HashMap::new(), _copy: copy };
        db.look()?;
        db.con.pragma_update(None, "query_only", true)?;
        Ok(db)
    }

    /// Adds another database, to be asked together with this one as `name.table`.
    pub fn attach(&mut self, file: &Path, name: &str) -> Result<()> {
        let to = copy_to(file, self._copy.path(), &format!("{name}.sqlite"))?;
        self.con.execute(&format!("ATTACH DATABASE ?1 AS {}", quoted(name)), [to.to_string_lossy().as_ref()])?;
        Ok(())
    }

    fn look(&mut self) -> Result<()> {
        let tables: Vec<String> = {
            let mut q = self.con.prepare("SELECT name FROM sqlite_master WHERE type IN ('table', 'view')")?;
            q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        for t in tables {
            // a table of an extension Crowler does not have (a search index) has no columns to tell
            let columns = self.con.prepare(&format!("PRAGMA table_info({})", quoted(&t))).and_then(|mut q| q.query_map([], |r| r.get::<_, String>(1))?.collect::<rusqlite::Result<Vec<_>>>());
            self.columns.insert(t.to_lowercase(), columns.unwrap_or_default().into_iter().map(|c| c.to_lowercase()).collect());
        }
        Ok(())
    }

    pub fn has_table(&self, table: &str) -> bool {
        self.columns.contains_key(&table.to_lowercase())
    }

    pub fn has(&self, table: &str, column: &str) -> bool {
        self.columns.get(&table.to_lowercase()).is_some_and(|c| c.contains(&column.to_lowercase()))
    }

    /// The first of these columns the table has, as `alias.column`, else `NULL`: older versions of an app lack some, newer ones rename them.
    pub fn col(&self, table: &str, alias: &str, names: &[&str]) -> String {
        names.iter().find(|n| self.has(table, n)).map_or("NULL".into(), |n| if alias.is_empty() { n.to_string() } else { format!("{alias}.{n}") })
    }

    /// The first of those columns that is not empty in a row, as an expression.
    pub fn any(&self, table: &str, alias: &str, names: &[&str]) -> String {
        let there: Vec<String> = names.iter().filter(|n| self.has(table, n)).map(|n| format!("NULLIF({alias}.{n}, '')")).collect();
        if there.is_empty() { "NULL".into() } else { format!("COALESCE({}, NULL)", there.join(", ")) }
    }

    /// Tables whose name fits, for the databases of Apple's apps where numbers in the names change with each version.
    pub fn tables(&self, fits: impl Fn(&str) -> bool) -> Vec<String> {
        let mut t: Vec<String> = self.columns.keys().filter(|t| fits(t)).cloned().collect();
        t.sort();
        t
    }

    pub fn columns(&self, table: &str) -> Vec<String> {
        let mut c: Vec<String> = self.columns.get(&table.to_lowercase()).into_iter().flatten().cloned().collect();
        c.sort();
        c
    }
}

pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The change mark of a database, with what is still beside it.
pub fn mark(file: &Path) -> String {
    format!("{}+{}", stamp(file), stamp(&beside(file, "-wal")))
}

/// Whether another change could still bear the same time as the last one.
fn just_changed(file: &Path) -> bool {
    fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t < STEP)
}

fn copy_to(file: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    let to = dir.join(name);
    // the app may write in the middle of the copy: then it is made again
    for _ in 0..4 {
        // or what the app wrote right after the copy could have the same mark, and be found only once it writes again
        if just_changed(file) || just_changed(&beside(file, "-wal")) {
            std::thread::sleep(STEP);
        }
        let before = mark(file);
        fs::copy(file, &to).map_err(|e| anyhow::anyhow!(plain(&e)))?;
        let (wal, wal_to) = (beside(file, "-wal"), beside(&to, "-wal"));
        fs::remove_file(&wal_to).ok();
        if wal.exists() {
            fs::copy(&wal, &wal_to).ok();
        }
        if mark(file) == before {
            let mut head = [0u8; 16];
            let n = fs::File::open(&to).and_then(|mut f| std::io::Read::read(&mut f, &mut head))?;
            if n > 0 && &head[..n.min(15)] != b"SQLite format 3" {
                bail!("it is locked with a password, or is not a database");
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for f in [&to, &wal_to] {
                    fs::set_permissions(f, fs::Permissions::from_mode(0o600)).ok();
                }
            }
            return Ok(to);
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    bail!("its app is writing to it all the time; it will be tried again")
}

/// Why a file cannot be read, in words.
pub fn plain(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "the system does not let Crowler read it".into(),
        std::io::ErrorKind::NotFound => "it is no longer there".into(),
        _ if e.raw_os_error() == Some(28) => "the disk is full".into(),
        _ => "it cannot be read".into(),
    }
}

/// Copies left behind when Crowler was ended in the middle of a reading.
fn clear_leftovers() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Ok(all) = fs::read_dir(std::env::temp_dir()) else { return };
        for d in all.flatten().filter(|d| d.file_name().to_string_lossy().starts_with(PREFIX)) {
            let old = d.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(24 * 3600));
            if old {
                fs::remove_dir_all(d.path()).ok();
            }
        }
    });
}

/// A value of a row as text, whatever its type; empty when there is none.
pub fn text(r: &Row, i: usize) -> String {
    match r.get_ref(i) {
        Ok(ValueRef::Text(t)) => String::from_utf8_lossy(t).into_owned(),
        Ok(ValueRef::Integer(n)) => n.to_string(),
        Ok(ValueRef::Real(x)) => x.to_string(),
        Ok(ValueRef::Blob(b)) => std::str::from_utf8(b).map(str::to_string).unwrap_or_default(),
        _ => String::new(),
    }
}

pub fn number(r: &Row, i: usize) -> Option<f64> {
    match r.get_ref(i) {
        Ok(ValueRef::Integer(n)) => Some(n as f64),
        Ok(ValueRef::Real(x)) if x.is_finite() => Some(x),
        Ok(ValueRef::Text(t)) => std::str::from_utf8(t).ok()?.trim().parse().ok(),
        _ => None,
    }
}

pub fn whole(r: &Row, i: usize) -> i64 {
    match r.get_ref(i) {
        Ok(ValueRef::Integer(n)) => n,
        _ => number(r, i).unwrap_or(0.0) as i64,
    }
}

pub fn yes(r: &Row, i: usize) -> bool {
    number(r, i).is_some_and(|n| n != 0.0)
}

pub fn blob(r: &Row, i: usize) -> Vec<u8> {
    match r.get_ref(i) {
        Ok(ValueRef::Blob(b)) | Ok(ValueRef::Text(b)) => b.to_vec(),
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_database_in_use_with_what_is_beside_it_and_leaves_it_alone() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("live.db");
        let live = Connection::open(&f).unwrap();
        live.pragma_update(None, "journal_mode", "wal").unwrap();
        live.execute_batch("PRAGMA locking_mode = exclusive; CREATE TABLE t(a, B); INSERT INTO t VALUES (1, 'x');").unwrap();
        assert!(beside(&f, "-wal").exists());
        let before = mark(&f);
        let db = Db::open(&f).unwrap();
        assert_eq!(db.query_row("SELECT b FROM t", [], |r| r.get::<_, String>(0)).unwrap(), "x");
        assert!(db.has("T", "b") && !db.has("t", "c") && !db.has_table("u"));
        assert_eq!((db.col("t", "q", &["c", "b"]), db.col("t", "q", &["c"])), ("q.b".into(), "NULL".into()));
        assert!(db.execute("INSERT INTO t VALUES (2, 'y')", []).is_err(), "never written to");
        assert_eq!(mark(&f), before);
        let copy = db._copy.path().to_path_buf();
        drop(db);
        assert!(!copy.exists());
    }

    #[test]
    fn what_changes_right_after_it_was_read_has_another_mark() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("live.db");
        let live = Connection::open(&f).unwrap();
        live.execute_batch("PRAGMA synchronous = OFF; CREATE TABLE t(a); INSERT INTO t VALUES (0);").unwrap();
        for i in 1..=30 {
            live.execute("UPDATE t SET a = ?1", [i]).unwrap();
            let before = mark(&f);
            assert_eq!(Db::open(&f).unwrap().query_row("SELECT a FROM t", [], |r| r.get::<_, i64>(0)).unwrap(), i);
            assert!(!just_changed(&f), "round {i}");
            live.execute("UPDATE t SET a = -1", []).unwrap();
            assert_ne!(mark(&f), before, "round {i}");
        }
    }

    #[test]
    fn says_why_a_locked_database_cannot_be_read() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x.db");
        fs::write(&f, [7u8; 4096]).unwrap();
        assert!(Db::open(&f).err().unwrap().to_string().contains("password"));
        assert!(Db::open(&d.path().join("none.db")).err().unwrap().to_string().contains("no longer"));
    }
}
