//! What the crawler remembers of a site, in one SQLite file for each: its addresses, how they were last found,
//! and when to look again. The pages themselves are in Crowler's index.
//!
//! It is kept small. An address is written once and found by a number made from it, so it needs no index; the part
//! all addresses of a site begin with, and the reasons for leaving pages out, are written once for all; hashes are
//! numbers and times are in seconds. Indexes exist only while a site is being read.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use crowler_core::Millis;
use jiff::Timestamp;
use parking_lot::Mutex;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use crate::text;

/// A file of another form is begun anew: the site is read once more, and the index says what of it is known.
const FORM: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pages (
  id INTEGER PRIMARY KEY,
  nr INTEGER, at INTEGER, path TEXT,
  state INTEGER, why INTEGER, same_as INTEGER, depth INTEGER, rank INTEGER, flags INTEGER,
  title TEXT, etag TEXT, last_modified,
  words INTEGER, shown INTEGER, bare INTEGER, version INTEGER, code INTEGER,
  read_at INTEGER, due INTEGER, every INTEGER, changed_at INTEGER, modified INTEGER,
  changes INTEGER, misses INTEGER, errors INTEGER,
  map INTEGER, listed INTEGER, way INTEGER, pictures BLOB
);
CREATE TABLE IF NOT EXISTS said (id INTEGER PRIMARY KEY, text TEXT);
CREATE TABLE IF NOT EXISTS pictures (id INTEGER PRIMARY KEY, name TEXT, pages INTEGER);
CREATE TABLE IF NOT EXISTS lists (address TEXT PRIMARY KEY, feed INTEGER, named INTEGER, etag TEXT, last_modified TEXT, read_at INTEGER) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT) WITHOUT ROWID;
";

/// Where a page stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Stand {
    /// Found, not read yet.
    #[default]
    Waiting = 0,
    Kept = 1,
    /// Read, and not kept for a reason: it is another page's double, or asks to be left out.
    LeftOut = 2,
    /// Could not be read, and never was.
    Failed = 3,
    Gone = 4,
}

impl Stand {
    fn of(n: u8) -> Stand {
        [Stand::Waiting, Stand::Kept, Stand::LeftOut, Stand::Failed, Stand::Gone].get(n as usize).copied().unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Row1 {
    /// Its place in the order they were found in. 0: not remembered yet.
    pub nr: i64,
    pub address: String,
    pub stand: Stand,
    pub why: String,
    /// The number of the page it is a double of; 0 for none.
    pub same_as: i64,
    /// Links away from the start.
    pub depth: u32,
    /// Read first: 0 a start, 1 news from a feed or a sitemap, 2 what pages link to, 3 the rest of a sitemap and
    /// links that leave the part the user started at.
    pub rank: u8,
    /// Named by the user, or an entry of a feed they named: kept to even outside the patterns.
    pub named: bool,
    /// What it says about being another page's double was wrong.
    pub own: bool,
    /// Only of a page that changed, to show it among the changes; the index has all titles.
    pub title: String,
    pub etag: String,
    pub last_modified: String,
    /// Hashes: of the text that counts, of the pictures shown, of the text without numbers.
    pub words: i64,
    pub shown: i64,
    pub bare: i64,
    /// As the index has it: 16 hexadecimal digits.
    pub version: String,
    /// 1: empty until its own code runs. -1: its code adds nothing.
    pub code: i8,
    pub read_at: Option<Millis>,
    pub due: Millis,
    pub every: Millis,
    pub changed_at: Option<Millis>,
    pub modified: Option<Millis>,
    pub changes: u32,
    /// Times in a row it was not there, and could not be read.
    pub misses: u32,
    pub errors: u32,
    /// The sitemap that names it, and the date it gives.
    pub map: i64,
    pub listed: Option<Millis>,
    pub left_map: bool,
    /// Something of it did not come, such as a picture: the next time it is read whole.
    pub partly: bool,
    /// The settings it was read with, as a hash.
    pub way: i64,
    /// Numbers of the kept pictures it shows.
    pub pictures: Vec<i64>,
}

/// The number an address is found by. Two addresses of one site with the same number are not to be expected.
pub fn number_of(address: &str) -> i64 {
    text::hash(address)
}

/// Shorter hashes, for what only has to differ from a few others: 4 bytes, and 3 for the settings.
pub fn short(s: &str) -> i64 {
    text::hash(s) & 0x7fff_ffff
}
pub fn mark(s: &str) -> i64 {
    (text::hash(s) & 0x7f_ffff) | 1
}

const COLUMNS: &str = "p.nr, (SELECT text FROM said WHERE id = p.at) || p.path, p.state, (SELECT text FROM said WHERE id = p.why), p.same_as, p.depth, p.rank, p.flags, p.title, p.etag, p.last_modified,
  p.words, p.shown, p.bare, p.version, p.code, p.read_at, p.due, p.every, p.changed_at, p.modified, p.changes, p.misses, p.errors, p.map, p.listed, p.way, p.pictures";

fn seconds(t: Millis) -> i64 {
    t.div_euclid(1000)
}
fn maybe(t: Option<Millis>) -> Option<i64> {
    t.map(seconds)
}

fn row(r: &Row) -> rusqlite::Result<Row1> {
    let time = |i: usize| Ok::<_, rusqlite::Error>(r.get::<_, Option<i64>>(i)?.map(|t| t * 1000));
    let flags: u8 = r.get(7)?;
    Ok(Row1 {
        nr: r.get(0)?,
        address: r.get(1)?,
        stand: Stand::of(r.get(2)?),
        why: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        same_as: r.get(4)?,
        depth: r.get(5)?,
        rank: r.get(6)?,
        named: flags & 1 != 0,
        own: flags & 2 != 0,
        left_map: flags & 4 != 0,
        partly: flags & 8 != 0,
        title: r.get(8)?,
        etag: r.get(9)?,
        last_modified: match r.get(10)? {
            Value::Integer(t) => server_date(t).unwrap_or_default(),
            Value::Text(s) => s,
            _ => String::new(),
        },
        words: r.get(11)?,
        shown: r.get(12)?,
        bare: r.get(13)?,
        version: r.get::<_, Option<i64>>(14)?.map(|v| format!("{:016x}", v as u64)).unwrap_or_default(),
        code: r.get(15)?,
        read_at: time(16)?,
        due: time(17)?.unwrap_or(0),
        every: time(18)?.unwrap_or(0),
        changed_at: time(19)?,
        modified: time(20)?,
        changes: r.get(21)?,
        misses: r.get(22)?,
        errors: r.get(23)?,
        map: r.get(24)?,
        listed: time(25)?,
        way: r.get(26)?,
        pictures: numbers(r.get(27)?),
    })
}

fn numbers(b: Option<Vec<u8>>) -> Vec<i64> {
    b.unwrap_or_default().as_chunks::<8>().0.iter().map(|c| i64::from_le_bytes(*c)).collect()
}

/// "Tue, 12 May 2026 08:30:00 GMT".
fn server_date(seconds: i64) -> Option<String> {
    jiff::fmt::rfc2822::DateTimePrinter::new().timestamp_to_rfc9110_string(&Timestamp::from_second(seconds).ok()?).ok()
}
/// As a number where that gives back the very same words, which the server wants to hear again.
fn packed_date(s: &str) -> Value {
    if s.is_empty() {
        return Value::Null;
    }
    let t = crowler_page::read_date(s).map(seconds);
    t.filter(|t| server_date(*t).as_deref() == Some(s)).map_or_else(|| Value::Text(s.into()), Value::Integer)
}

/// The part all addresses of a host begin with, and the rest.
fn split(address: &str) -> (&str, &str) {
    let host = address.find("://").map_or(0, |i| i + 3);
    address.split_at(address[host..].find('/').map_or(address.len(), |i| host + i))
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub address: String,
    pub feed: bool,
    pub named: bool,
    pub etag: String,
    pub last_modified: String,
    pub read_at: Millis,
}

pub struct State {
    db: Mutex<Connection>,
    memory: Mutex<Memory>,
}
#[derive(Default)]
struct Memory {
    /// The numbers of what is written once for all.
    said: HashMap<String, i64>,
    /// The highest number given to a page.
    last: Option<i64>,
}

impl State {
    pub fn open(file: &Path) -> Result<State> {
        let open = || -> Result<Connection> {
            let db = Connection::open(file)?;
            db.busy_timeout(std::time::Duration::from_secs(10))?;
            Ok(db)
        };
        let ready = || -> Result<Connection> {
            let mut db = open()?;
            let form: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if form == FORM {
                return Ok(db);
            }
            if db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get::<_, i64>(0))? > 0 {
                drop(db);
                remove(file)?;
                db = open()?;
            }
            // small pages: the file of a site with ten pages is not to be larger than those
            db.execute_batch("PRAGMA page_size = 1024; PRAGMA journal_mode = WAL;")?;
            db.execute_batch(&format!("BEGIN IMMEDIATE; {SCHEMA} PRAGMA user_version = {FORM}; COMMIT;"))?;
            Ok(db)
        };
        let db = ready().context("the memory of this website could not be opened")?;
        db.execute_batch("PRAGMA synchronous = NORMAL")?;
        Ok(State { db: Mutex::new(db), memory: Default::default() })
    }

    /// Makes ready for reading the site: what is looked up for every page gets an index.
    pub fn begin(&self) -> Result<()> {
        self.db.lock().execute_batch("CREATE INDEX IF NOT EXISTS same ON pages (same_as) WHERE same_as <> 0; CREATE INDEX IF NOT EXISTS words ON pages (words) WHERE state = 1;")?;
        Ok(())
    }

    /// Makes it small again after a reading: no indexes, no pictures that no page shows, no gaps.
    pub fn rest(&self) -> Result<()> {
        let db = self.db.lock();
        db.execute_batch("DROP INDEX IF EXISTS same; DROP INDEX IF EXISTS words;")?;
        let used = in_use(&db)?;
        let all: Vec<i64> = db.prepare("SELECT id FROM pictures WHERE name <> ''")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        for id in all.iter().filter(|id| !used.contains(id)) {
            db.prepare_cached("DELETE FROM pictures WHERE id = ?1")?.execute([id])?;
        }
        // written anew only when it wins something
        let number = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0));
        let (rows, packed) = (number("SELECT (SELECT count(*) FROM pages) + (SELECT count(*) FROM pictures)")?, number("SELECT COALESCE((SELECT CAST(v AS INTEGER) FROM kv WHERE k = 'packed'), 0)")?);
        if (rows - packed).abs() * 20 > packed || number("PRAGMA freelist_count")? * 10 > number("PRAGMA page_count")? {
            db.execute("INSERT OR REPLACE INTO kv (k, v) VALUES ('packed', ?1)", [rows.to_string()])?;
            // someone may be looking at it just now: then the next time
            let _ = db.execute_batch("VACUUM");
        }
        Ok(())
    }

    pub fn get(&self, address: &str) -> Result<Option<Row1>> {
        Ok(self.numbered(number_of(address))?.filter(|r| r.address == address))
    }

    pub fn numbered(&self, id: i64) -> Result<Option<Row1>> {
        Ok(self.db.lock().prepare_cached(&format!("SELECT {COLUMNS} FROM pages p WHERE p.id = ?1"))?.query_row([id], row).optional()?)
    }

    /// All of them, in the order they were found in.
    pub fn all(&self) -> Result<Vec<Row1>> {
        self.some("1 = 1 ORDER BY nr")
    }

    pub fn left_out(&self) -> Result<Vec<Row1>> {
        self.some("state = 2")
    }

    pub fn failed(&self) -> Result<Vec<Row1>> {
        self.some("state = 3 OR (state = 1 AND why IS NOT NULL) ORDER BY read_at DESC LIMIT 200")
    }

    pub fn changed(&self) -> Result<Vec<Row1>> {
        self.some("state = 1 AND changes > 0 ORDER BY changed_at DESC LIMIT 50")
    }

    /// Those a sitemap named the last time it was read.
    pub fn of_map(&self, map: i64) -> Result<Vec<Row1>> {
        self.some(&format!("map = {map} AND flags & 4 = 0"))
    }

    fn some(&self, filter: &str) -> Result<Vec<Row1>> {
        let db = self.db.lock();
        let mut q = db.prepare(&format!("SELECT {COLUMNS} FROM pages p WHERE {filter}"))?;
        Ok(q.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Those that were left out as doubles of this page.
    pub fn doubles_of(&self, address: &str) -> Result<Vec<Row1>> {
        let db = self.db.lock();
        let mut q = db.prepare_cached(&format!("SELECT {COLUMNS} FROM pages p WHERE same_as = ?1 AND same_as <> 0"))?;
        Ok(q.query_map([number_of(address)], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// A kept page that says exactly the same.
    pub fn twin(&self, words: i64, shown: i64, but: &str) -> Result<Option<String>> {
        let sql = "SELECT (SELECT text FROM said WHERE id = p.at) || p.path FROM pages p WHERE state = 1 AND words = ?1 AND shown = ?2 AND id <> ?3 LIMIT 1";
        Ok(self.db.lock().prepare_cached(sql)?.query_row(params![words, shown, number_of(but)], |r| r.get(0)).optional()?)
    }

    pub fn count(&self, stand: Stand) -> Result<u64> {
        Ok(self.db.lock().prepare_cached("SELECT count(*) FROM pages WHERE state = ?1")?.query_row([stand as u8], |r| r.get::<_, i64>(0))? as u64)
    }

    pub fn put(&self, p: &Row1) -> Result<()> {
        self.put_all(std::slice::from_ref(p))
    }

    pub fn put_all(&self, all: &[Row1]) -> Result<()> {
        let mut db = self.db.lock();
        let mut memory = self.memory.lock();
        let done = write(&mut db, &mut memory, all);
        if done.is_err() {
            // nothing of it was written, so nothing of it is remembered
            *memory = Memory::default();
        }
        done
    }

    pub fn drop_page(&self, address: &str) -> Result<()> {
        self.db.lock().prepare_cached("DELETE FROM pages WHERE id = ?1")?.execute([number_of(address)])?;
        Ok(())
    }

    /// Of the pages there is no room for, keeps only the `most` that would come next. Says how many it dropped.
    pub fn trim(&self, most: u64) -> Result<usize> {
        let sql = "DELETE FROM pages WHERE state = 0 AND id NOT IN (SELECT id FROM pages WHERE state = 0 ORDER BY rank, depth, listed DESC, nr LIMIT ?1)";
        Ok(self.db.lock().execute(sql, [most as i64])?)
    }

    /// Makes every page one that was read with other settings.
    pub fn forget_ways(&self) -> Result<()> {
        self.db.lock().execute("UPDATE pages SET way = 0", [])?;
        Ok(())
    }

    /// The name a picture is kept under, and on how many pages it was found; no name when it is not worth keeping.
    pub fn picture(&self, id: i64) -> Result<Option<(String, u32)>> {
        Ok(self.db.lock().prepare_cached("SELECT name, pages FROM pictures WHERE id = ?1")?.query_row([id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }
    pub fn set_picture(&self, id: i64, name: &str) -> Result<()> {
        self.db.lock().prepare_cached("INSERT INTO pictures (id, name, pages) VALUES (?1, ?2, 1) ON CONFLICT (id) DO UPDATE SET name = ?2, pages = pages + 1")?.execute(params![id, name])?;
        Ok(())
    }
    pub fn forget_pictures(&self) -> Result<()> {
        self.db.lock().execute("DELETE FROM pictures", [])?;
        Ok(())
    }

    pub fn lists(&self) -> Result<Vec<List>> {
        let db = self.db.lock();
        let mut q = db.prepare_cached("SELECT address, feed, named, etag, last_modified, read_at FROM lists")?;
        Ok(q.query_map([], |r| Ok(List { address: r.get(0)?, feed: r.get(1)?, named: r.get(2)?, etag: r.get(3)?, last_modified: r.get(4)?, read_at: r.get(5)? }))?.collect::<rusqlite::Result<_>>()?)
    }
    pub fn set_list(&self, l: &List) -> Result<()> {
        self.db.lock().prepare_cached("INSERT OR REPLACE INTO lists (address, feed, named, etag, last_modified, read_at) VALUES (?1,?2,?3,?4,?5,?6)")?.execute(params![l.address, l.feed, l.named, l.etag, l.last_modified, l.read_at])?;
        Ok(())
    }
    pub fn forget_lists(&self) -> Result<()> {
        self.db.lock().execute("DELETE FROM lists", [])?;
        Ok(())
    }

    pub fn kv(&self, k: &str) -> Result<String> {
        Ok(self.db.lock().prepare_cached("SELECT v FROM kv WHERE k = ?1")?.query_row([k], |r| r.get(0)).optional()?.unwrap_or_default())
    }
    pub fn set_kv(&self, k: &str, v: &str) -> Result<()> {
        self.db.lock().prepare_cached("INSERT OR REPLACE INTO kv (k, v) VALUES (?1, ?2)")?.execute([k, v])?;
        Ok(())
    }
    pub fn number(&self, k: &str) -> Result<Millis> {
        Ok(self.kv(k)?.parse().unwrap_or(0))
    }

    /// Whether a page is kept that was read with other settings.
    pub fn any_other_way(&self, way: i64) -> Result<bool> {
        Ok(self.db.lock().prepare_cached("SELECT EXISTS (SELECT 1 FROM pages WHERE state = 1 AND way <> ?1)")?.query_row([way], |r| r.get(0))?)
    }

    /// The earliest any page is due.
    pub fn next_due(&self) -> Result<Option<Millis>> {
        Ok(self.db.lock().prepare_cached("SELECT min(due) * 1000 FROM pages WHERE state IN (1, 2, 3)")?.query_row([], |r| r.get(0)).optional()?.flatten())
    }

    #[cfg(test)]
    pub fn run(&self, sql: &str) {
        self.db.lock().execute_batch(sql).unwrap();
    }
}

/// Removes the memory of a site.
pub fn remove(file: &Path) -> Result<()> {
    for end in ["", "-wal", "-shm"] {
        let mut name = file.to_path_buf().into_os_string();
        name.push(end);
        match std::fs::remove_file(&name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e).context("the memory of this website could not be removed"),
            _ => {}
        }
    }
    Ok(())
}

fn in_use(db: &Connection) -> Result<HashSet<i64>> {
    let mut q = db.prepare("SELECT pictures FROM pages WHERE state = 1 AND pictures IS NOT NULL")?;
    let all = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(all.into_iter().flat_map(numbers).collect())
}

fn write(db: &mut Connection, memory: &mut Memory, all: &[Row1]) -> Result<()> {
    let t = db.transaction()?;
    let mut last = match memory.last {
        Some(n) => n,
        None => t.query_row("SELECT COALESCE(max(nr), 0) FROM pages", [], |r| r.get(0))?,
    };
    {
        let mut q = t.prepare_cached(
            "INSERT INTO pages (id, nr, at, path, state, why, same_as, depth, rank, flags, title, etag, last_modified, words, shown, bare, version, code, read_at, due, every, changed_at, modified, changes, misses, errors, map, listed, way, pictures)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30)
             ON CONFLICT (id) DO UPDATE SET state=?5, why=?6, same_as=?7, depth=?8, rank=?9, flags=?10, title=?11, etag=?12, last_modified=?13, words=?14, shown=?15, bare=?16, version=?17, code=?18, read_at=?19, due=?20,
             every=?21, changed_at=?22, modified=?23, changes=?24, misses=?25, errors=?26, map=?27, listed=?28, way=?29, pictures=?30",
        )?;
        for p in all {
            let (host, path) = split(&p.address);
            let at = said(&t, &mut memory.said, host)?;
            let why = if p.why.is_empty() { None } else { Some(said(&t, &mut memory.said, &p.why)?) };
            if p.nr == 0 {
                last += 1;
            }
            let title = if p.changes > 0 { p.title.as_str() } else { "" };
            let version = u64::from_str_radix(&p.version, 16).ok().map(|v| v as i64);
            let pictures = (!p.pictures.is_empty()).then(|| p.pictures.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>());
            q.execute(params![
                number_of(&p.address),
                if p.nr == 0 { last } else { p.nr },
                at,
                path,
                p.stand as u8,
                why,
                p.same_as,
                p.depth,
                p.rank,
                p.named as u8 | (p.own as u8) << 1 | (p.left_map as u8) << 2 | (p.partly as u8) << 3,
                title,
                p.etag,
                packed_date(&p.last_modified),
                p.words,
                p.shown,
                p.bare,
                version,
                p.code,
                maybe(p.read_at),
                seconds(p.due),
                seconds(p.every),
                maybe(p.changed_at),
                maybe(p.modified),
                p.changes,
                p.misses,
                p.errors,
                p.map,
                maybe(p.listed),
                p.way,
                pictures
            ])?;
        }
    }
    t.commit()?;
    memory.last = Some(last);
    Ok(())
}

/// The number of something written once for all.
fn said(t: &Transaction, known: &mut HashMap<String, i64>, text: &str) -> Result<i64> {
    if let Some(n) = known.get(text) {
        return Ok(*n);
    }
    let n = match t.prepare_cached("SELECT id FROM said WHERE text = ?1")?.query_row([text], |r| r.get(0)).optional()? {
        Some(n) => n,
        None => {
            t.prepare_cached("INSERT INTO said (text) VALUES (?1)")?.execute([text])?;
            t.last_insert_rowid()
        }
    };
    known.insert(text.to_string(), n);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_comes_back_as_it_went_in() {
        let s = State::open(Path::new(":memory:")).unwrap();
        let r = Row1 {
            address: "https://a.example:8080/tram?line=7".into(),
            stand: Stand::Kept,
            why: "It was slow.".into(),
            same_as: -5,
            depth: 3,
            rank: 2,
            named: true,
            left_map: true,
            partly: true,
            title: "Trams".into(),
            etag: "W/\"ab\"".into(),
            last_modified: "Tue, 12 May 2026 08:30:00 GMT".into(),
            words: i64::MIN,
            shown: 7,
            bare: -1,
            version: "f0000000000000a1".into(),
            code: -1,
            read_at: Some(1_778_574_600_000),
            due: 1_778_574_601_000,
            every: 3_600_000,
            changed_at: Some(5000),
            changes: 2,
            map: 9,
            way: 3,
            pictures: vec![1, -2],
            ..Default::default()
        };
        s.put(&r).unwrap();
        let back = s.get(&r.address).unwrap().unwrap();
        assert_eq!(format!("{:?}", Row1 { nr: 1, ..r.clone() }), format!("{back:?}"));
        // odd dates are kept as they are, and a page keeps its place
        s.put(&Row1 { address: "https://a.example/2".into(), ..Default::default() }).unwrap();
        s.put(&Row1 { last_modified: "12.05.2026 at noon".into(), version: String::new(), changes: 0, ..r.clone() }).unwrap();
        let all = s.all().unwrap();
        assert_eq!((all.len(), all[0].last_modified.as_str(), all[0].version.as_str(), all[0].title.as_str()), (2, "12.05.2026 at noon", "", ""));
        assert_eq!(s.doubles_of("https://a.example/2").unwrap().len(), 0);
        assert!(s.get("https://a.example/3").unwrap().is_none());
    }

    #[test]
    fn a_file_of_an_older_form_is_begun_anew() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.sqlite");
        Connection::open(&f).unwrap().execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE pages (id INTEGER PRIMARY KEY, address TEXT); INSERT INTO pages (address) VALUES ('https://a.example/')").unwrap();
        let s = State::open(&f).unwrap();
        assert!(s.all().unwrap().is_empty());
        s.set_kv("x", "1").unwrap();
        drop(s);
        assert_eq!(State::open(&f).unwrap().kv("x").unwrap(), "1");
    }
}
