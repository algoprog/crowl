//! What greps learned, in a small file that can be made again at any time: the marks of all files in a folder together, by a
//! number made from the folder's path, and the lists of files. No text is in it. Several programs may use it at the same
//! time, and one that may only read it still gains by it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use parking_lot::{Mutex, RwLock};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::list::State;

/// What nobody needed for so many days goes.
const DAYS: i64 = 30;
const FORM: i32 = 1;

/// How much of a file its mark tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Told {
    All,
    /// Of nothing: there is a zero among the first bytes, so it is no text, and nobody goes through it who does not ask for
    /// such files too.
    Nothing,
    /// Of what comes before a zero, further on. Who goes line by line stops there; who looks across lines may not.
    ToZero,
}

/// The mark of one file, in the state in which it was read.
pub struct Mark {
    pub name: u32,
    pub state: State,
    pub told: Told,
    pub bits: Vec<u8>,
}
pub fn name_key(name: &[u8]) -> u32 {
    xxhash_rust::xxh3::xxh3_64(name) as u32
}

/// The marks of the files in a folder in one piece: how many there are, then of each its name, state and the end of its
/// bits, in the order of the names, then all bits.
#[derive(Default)]
pub struct Marks(Box<[u8]>);
const HEAD: usize = 16;

impl Marks {
    fn new(mut all: Vec<Mark>) -> Marks {
        all.sort_by_key(|m| m.name);
        all.dedup_by_key(|m| m.name);
        let mut out = (all.len() as u32).to_le_bytes().to_vec();
        let mut end = 0u32;
        for m in &all {
            end += m.bits.len() as u32;
            out.extend(m.name.to_le_bytes());
            out.extend((end << 2 | m.told as u32).to_le_bytes());
            out.extend(m.state.to_le_bytes());
        }
        all.iter().for_each(|m| out.extend(&m.bits));
        Marks(out.into())
    }
    fn read(b: Vec<u8>) -> Option<Marks> {
        let m = Marks(b.into());
        let n = m.len();
        // (whole, or nothing of it is believed)
        (m.0.len() >= 4 && m.0.len() == 4 + n * HEAD + n.checked_sub(1).map_or(0, |l| m.end(l))).then_some(m)
    }
    fn four(&self, at: usize) -> u32 {
        self.0.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes)
    }
    fn len(&self) -> usize {
        self.four(0) as usize
    }
    fn end(&self, n: usize) -> usize {
        (self.four(4 + n * HEAD + 4) >> 2) as usize
    }
    fn told(&self, n: usize) -> Told {
        match self.four(4 + n * HEAD + 4) & 3 {
            0 => Told::All,
            1 => Told::Nothing,
            _ => Told::ToZero,
        }
    }
    fn place(&self, name: u32) -> Option<usize> {
        let (mut from, mut to) = (0, self.len());
        while from < to {
            let mid = (from + to) / 2;
            match self.four(4 + mid * HEAD).cmp(&name) {
                std::cmp::Ordering::Less => from = mid + 1,
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Greater => to = mid,
            }
        }
        None
    }
    fn state(&self, n: usize) -> State {
        let at = 4 + n * HEAD + 8;
        self.0.get(at..at + 8).and_then(|b| b.try_into().ok()).map_or(0, u64::from_le_bytes)
    }
    fn bits(&self, n: usize) -> &[u8] {
        let all = 4 + self.len() * HEAD;
        let from = n.checked_sub(1).map_or(0, |b| self.end(b));
        self.0.get(all + from..all + self.end(n)).unwrap_or_default()
    }
    /// The mark of a file in this state, and how much it tells of.
    pub fn of(&self, name: u32, state: State) -> Option<(&[u8], Told)> {
        let n = self.place(name).filter(|n| self.state(*n) == state)?;
        Some((self.bits(n), self.told(n)))
    }
    fn all(&self) -> impl Iterator<Item = Mark> {
        (0..self.len()).map(|n| Mark { name: self.four(4 + n * HEAD), state: self.state(n), told: self.told(n), bits: self.bits(n).to_vec() })
    }
}

/// What greps learned. Where it cannot be kept, it is known until the program ends.
pub struct Kept {
    db: Option<(PathBuf, Mutex<Connection>)>,
    /// The most bytes it may take.
    most: u64,
    here: RwLock<HashMap<u64, Arc<Marks>>>,
}
fn today() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86_400)
}
/// With a sum behind it, which tells when something of it was lost.
fn sealed(b: &[u8]) -> Vec<u8> {
    [b, &xxhash_rust::xxh3::xxh3_64(b).to_le_bytes()].concat()
}
fn unsealed(mut b: Vec<u8>) -> Option<Vec<u8>> {
    let sum = b.split_off(b.len().checked_sub(8)?);
    (xxhash_rust::xxh3::xxh3_64(&b).to_le_bytes() == sum[..]).then_some(b)
}

impl Kept {
    /// `file`: none to know it only while this is there.
    pub fn new(file: Option<&Path>, most: u64) -> Kept {
        let db = file.and_then(|f| Some((f.into(), Mutex::new(open(f).inspect_err(|e| tracing::info!("what greps learn is not kept: {e:#}")).ok()?))));
        Kept { db, most, here: RwLock::default() }
    }
    /// Does something with the file, if there is one. When it turns out to be damaged it is made again.
    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<Option<T>> {
        let Some((file, db)) = &self.db else { return Ok(None) };
        let mut db = db.lock();
        let r = f(&mut db);
        if r.as_ref().is_err_and(damaged) {
            // closed first: Windows takes no file away that is open. When another program has it open, too, it stays as it
            // is until somebody has it alone, and what this one learns is known until this one ends
            *db = Connection::open_in_memory()?;
            tables(&db)?;
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => tracing::info!("what greps keep is damaged, and cannot be made again now: {e}"),
                _ => *db = open(file)?,
            }
        }
        Ok(Some(r?))
    }

    /// The marks of these folders, as far as there are any. They stay in memory.
    pub fn marks(&self, folders: &[u64]) -> HashMap<u64, Arc<Marks>> {
        let mut all: HashMap<u64, Arc<Marks>> = {
            let here = self.here.read();
            folders.iter().filter_map(|f| Some((*f, here.get(f)?.clone()))).collect()
        };
        let missing: Vec<u64> = folders.iter().filter(|f| !all.contains_key(f)).copied().collect();
        if missing.is_empty() {
            return all;
        }
        let read = self.with(|db| read(db, "folders", &missing)).inspect_err(|e| tracing::info!("what greps learned cannot be read: {e:#}"));
        let mut read: HashMap<u64, Vec<u8>> = read.ok().flatten().unwrap_or_default().into_iter().collect();
        let new: Vec<(u64, Arc<Marks>)> = missing.into_iter().map(|f| (f, Arc::new(read.remove(&f).and_then(Marks::read).unwrap_or_default()))).collect();
        self.here.write().extend(new.iter().cloned());
        all.extend(new);
        all
    }

    /// New marks of files in some folders. Of what was known there, `stays` says what is kept, by its folder and name and how
    /// many there are.
    pub fn put(&self, new: HashMap<u64, Vec<Mark>>, stays: impl Fn(u64, u32, usize) -> bool) -> Result<()> {
        let mut here = self.here.write();
        let mut all = vec![];
        for (f, mut marks) in new {
            if let Some(old) = here.get(&f) {
                let fresh: HashSet<u32> = marks.iter().map(|m| m.name).collect();
                marks.extend(old.all().filter(|m| !fresh.contains(&m.name) && stays(f, m.name, old.len())));
            }
            let marks = Arc::new(Marks::new(marks));
            here.insert(f, marks.clone());
            all.push((f, marks));
        }
        drop(here);
        self.write("folders", all.iter().map(|(f, m)| (*f, &*m.0)))
    }

    /// A list of files, as it was handed in.
    pub fn list(&self, key: u64) -> Option<Vec<u8>> {
        self.with(|db| read(db, "lists", &[key])).ok()??.pop().map(|l| l.1)
    }
    pub fn put_list(&self, key: u64, list: &[u8]) -> Result<()> {
        self.write("lists", [(key, list)])
    }

    fn write<'a>(&self, table: &str, all: impl IntoIterator<Item = (u64, &'a [u8])>) -> Result<()> {
        let done = self.with(|db| {
            let t = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            {
                let mut put = t.prepare_cached(&format!("INSERT OR REPLACE INTO {table} (key, day, data) VALUES (?1, ?2, ?3)"))?;
                for (key, data) in all {
                    put.execute(params![key as i64, today(), sealed(data)])?;
                }
            }
            // once a day it is seen to that there is no more of it than there should be
            if t.query_row("SELECT day FROM tidied", [], |r| r.get::<_, i64>(0)).optional()? != Some(today()) {
                tidy(&t, self.most)?;
            }
            t.commit()
        });
        done.map(|_| ())
    }

    /// Bytes in memory.
    pub fn room(&self) -> usize {
        self.here.read().values().map(|m| m.0.len() + 64).sum()
    }
    /// Lets go of the memory.
    pub fn rest(&self) {
        *self.here.write() = HashMap::new();
    }
}

fn damaged(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt))
}

/// What is there of these. It is noted that somebody needed it, where that can be noted.
fn read(db: &Connection, table: &str, keys: &[u64]) -> rusqlite::Result<Vec<(u64, Vec<u8>)>> {
    let mut all = vec![];
    // (as one step, or it would be locked anew for each)
    db.execute_batch("BEGIN")?;
    let mut old = false;
    let r = db.prepare_cached(&format!("SELECT data, day FROM {table} WHERE key = ?1")).and_then(|mut get| {
        for key in keys {
            if let Some((data, day)) = get.query_row([*key as i64], |r| Ok((r.get(0)?, r.get::<_, i64>(1)?))).optional()? {
                old |= day != today();
                all.extend(unsealed(data).map(|d| (*key, d)));
            }
        }
        Ok(())
    });
    db.execute_batch("COMMIT")?;
    r?;
    if old {
        let note = || {
            db.execute_batch("BEGIN IMMEDIATE")?;
            let mut needed = db.prepare_cached(&format!("UPDATE {table} SET day = ?2 WHERE key = ?1 AND day <> ?2"))?;
            all.iter().try_for_each(|(key, _)| needed.execute(params![*key as i64, today()]).map(|_| ()))?;
            db.execute_batch("COMMIT")
        };
        if note().is_err() && !db.is_autocommit() {
            db.execute_batch("ROLLBACK")?;
        }
    }
    Ok(all)
}

/// What nobody needed for long goes, and the oldest of what is more than so many bytes.
fn tidy(db: &Connection, most: u64) -> rusqlite::Result<()> {
    let mut before = today() - DAYS;
    loop {
        for table in ["folders", "lists"] {
            db.execute(&format!("DELETE FROM {table} WHERE day < ?1"), [before])?;
        }
        let size: i64 = db.query_row("SELECT (SELECT ifnull(sum(length(data)), 0) FROM folders) + (SELECT ifnull(sum(length(data)), 0) FROM lists)", [], |r| r.get(0))?;
        if size as u64 <= most || before > today() {
            break;
        }
        before += 1;
    }
    db.execute("INSERT OR REPLACE INTO tidied (key, day) VALUES (1, ?1)", [today()])?;
    Ok(())
}

/// What it is made of.
fn tables(db: &Connection) -> rusqlite::Result<()> {
    // no journal beside it that outlives a change: whoever may not write here could not read it with one. What a crash
    // costs is learned again
    db.execute_batch(&format!(
        "PRAGMA auto_vacuum = FULL; PRAGMA journal_mode = DELETE; PRAGMA synchronous = OFF; BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS folders (key INTEGER PRIMARY KEY, day INTEGER NOT NULL, data BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS lists (key INTEGER PRIMARY KEY, day INTEGER NOT NULL, data BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS tidied (key INTEGER PRIMARY KEY, day INTEGER NOT NULL);
         PRAGMA user_version = {FORM}; COMMIT;"
    ))
}

/// Opens it, or makes it. One that is damaged or of another version is made again. One that may only be read is.
fn open(file: &Path) -> Result<Connection> {
    let ready = || -> Result<Connection> {
        let db = Connection::open(file)?;
        db.busy_timeout(Duration::from_secs(2))?;
        let form: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        anyhow::ensure!(form == 0 || form == FORM, "it is of another version");
        if form == 0 {
            tables(&db)?;
            #[cfg(unix)]
            std::fs::set_permissions(file, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        }
        db.execute_batch("PRAGMA synchronous = OFF;")?;
        Ok(db)
    };
    ready().or_else(|e| {
        // (it may only be busy)
        anyhow::ensure!(e.downcast_ref().is_none_or(damaged), e);
        tracing::info!("what greps keep is made again: {e:#}");
        std::fs::remove_file(file)?;
        ready()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANY: u64 = 1 << 20;

    fn mark(name: &str, state: State, bits: &[u8]) -> Mark {
        Mark { name: name_key(name.as_bytes()), state, told: if name.ends_with(".png") { Told::Nothing } else { Told::All }, bits: bits.to_vec() }
    }
    fn of(k: &Kept, folder: u64, name: &str, state: State) -> Option<(Vec<u8>, Told)> {
        k.marks(&[folder])[&folder].of(name_key(name.as_bytes()), state).map(|m| (m.0.to_vec(), m.1))
    }

    #[test]
    fn marks_are_kept_by_folder_and_state() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("grep.db");
        let k = Kept::new(Some(&file), MANY);
        assert_eq!(of(&k, 7, "a.rs", 10), None);
        k.put(HashMap::from([(7, vec![mark("a.rs", 10, &[1, 2]), mark("b.png", 11, &[3]), mark("c.rs", 12, &[4, 5, 6])])]), |_, _, _| true).unwrap();
        k.put_list(9, b"a list").unwrap();
        let there = |k: &Kept| {
            assert_eq!((of(k, 7, "a.rs", 10), of(k, 7, "b.png", 11), of(k, 7, "c.rs", 12)), (Some((vec![1, 2], Told::All)), Some((vec![3], Told::Nothing)), Some((vec![4, 5, 6], Told::All))));
            assert_eq!((of(k, 7, "a.rs", 99), of(k, 7, "d.rs", 10), of(k, 8, "a.rs", 10)), (None, None, None));
            assert_eq!((k.list(9), k.list(7)), (Some(b"a list".to_vec()), None));
        };
        there(&k);
        k.rest();
        assert_eq!(k.room(), 0);
        there(&k);
        // two at the same time
        let other = Kept::new(Some(&file), MANY);
        there(&other);
        other.put(HashMap::from([(8, vec![mark("x", 1, &[1])])]), |_, _, _| true).unwrap();
        assert!(of(&k, 7, "a.rs", 10).is_some());

        // one has changed, and one is gone
        k.put(HashMap::from([(7, vec![mark("a.rs", 20, &[9])])]), |_, name, _| name != name_key(b"c.rs")).unwrap();
        k.rest();
        assert_eq!((of(&k, 7, "a.rs", 10), of(&k, 7, "a.rs", 20), of(&k, 7, "b.png", 11), of(&k, 7, "c.rs", 12)), (None, Some((vec![9], Told::All)), Some((vec![3], Told::Nothing)), None));
    }

    #[test]
    fn what_is_old_or_too_much_goes() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("grep.db");
        let k = Kept::new(Some(&file), 60);
        let days = |sql: &str| k.with(|db| db.execute(sql, [])).unwrap();
        k.put_list(1, &[1; 20]).unwrap();
        k.put_list(2, &[2; 20]).unwrap();
        days("UPDATE lists SET day = day - 31 WHERE key = 1");
        days("DELETE FROM tidied");
        k.put_list(3, &[3; 20]).unwrap();
        assert_eq!((k.list(1), k.list(2).is_some(), k.list(3).is_some()), (None, true, true));
        days("UPDATE lists SET day = day - 2 WHERE key = 3");
        days("DELETE FROM tidied");
        k.put_list(4, &[4; 20]).unwrap();
        assert_eq!((k.list(2).is_some(), k.list(3), k.list(4).is_some()), (true, None, true));
        // what is needed stays
        days("UPDATE lists SET day = day - 29");
        assert!(k.list(2).is_some());
        days("DELETE FROM tidied");
        k.put_list(4, &[4; 20]).unwrap();
        assert!(k.list(2).is_some());
    }

    #[test]
    fn a_damaged_file_does_no_harm() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("grep.db");
        std::fs::write(&file, "this is no database, and never was one. ".repeat(200)).unwrap();
        let k = Kept::new(Some(&file), MANY);
        k.put(HashMap::from([(1, vec![mark("a", 5, &[1])])]), |_, _, _| true).unwrap();
        k.put_list(1, b"a list").unwrap();
        assert!(of(&Kept::new(Some(&file), MANY), 1, "a", 5).is_some());
        // a letter that turned into another
        k.with(|db| db.execute("UPDATE folders SET data = CAST(replace(hex(data), '01', '02') AS BLOB)", [])).unwrap();
        k.with(|db| db.execute("UPDATE lists SET data = CAST('A list' AS BLOB) || substr(data, 7)", [])).unwrap();
        let again = Kept::new(Some(&file), MANY);
        assert_eq!((of(&again, 1, "a", 5), again.list(1)), (None, None));
        assert!(Marks::read(vec![1, 0, 0, 0, 9]).is_none() && Marks::read(vec![]).is_none() && Marks::read(vec![0; 4]).is_some());
        // it happened while somebody had it open
        drop(k);
        again.put_list(1, b"a list").unwrap();
        std::fs::write(&file, "a disk that lost it. ".repeat(900)).unwrap();
        assert!(again.list(1).is_none());
        again.put_list(1, b"a list").unwrap();
        let other = Kept::new(Some(&file), MANY);
        assert!(other.list(1).is_some());
        // and while two had: Windows does not let one of them take it away, but what it learns helps it all the same
        std::fs::write(&file, "a disk that lost it again. ".repeat(900)).unwrap();
        assert!(again.list(1).is_none());
        again.put_list(1, b"a list").unwrap();
        assert!(again.list(1).is_some());
        drop((again, other));
        let k = Kept::new(Some(&file), MANY);
        k.put_list(1, b"a list").unwrap();
        assert!(Kept::new(Some(&file), MANY).list(1).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn who_may_only_read_it_gains_by_it_too() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("grep.db");
        Kept::new(Some(&file), MANY).put_list(1, b"a list").unwrap();
        let may = |file_to: u32, folder_to: u32| {
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(file_to)).unwrap();
            std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(folder_to)).unwrap();
        };
        may(0o400, 0o500);
        let k = Kept::new(Some(&file), MANY);
        assert_eq!(k.list(1), Some(b"a list".to_vec()));
        _ = k.put_list(2, b"another");
        assert_eq!(k.list(1), Some(b"a list".to_vec()));
        may(0o600, 0o700);
        assert!(Kept::new(Some(&file), MANY).list(1).is_some());
    }
}
