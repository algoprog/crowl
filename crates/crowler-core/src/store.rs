//! What Crowler knows, in one SQLite file. The word index and the vectors are made from it and can always be made
//! again: whatever still has to go into them is marked here, so nothing is lost when Crowler stops half way.
//!
//! It is kept small: texts are packed with a learned dictionary, an item is found by a number made from its name
//! instead of a second copy of the name, a folder is named once for all that lie in it, and what the name of a file says
//! already (its address, title and place) is not said again.
//!
//! It may hold very much. So whatever is asked often is found by an index or counted as it changes, and what has to go
//! through everything does so in steps, each of which counts.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, Transaction, params};
use serde_json::{Map, Value};

use crate::chunk::Piece;
use crate::collections::{folder_of, shown};
use crate::facts::{Brief, LOOKS, PINNED, STARRED, day};
use crate::model::{Chunk, Found, Item, Kind, Media, Millis, hash64, now};
use crate::pack::{Pack, Reader};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS items (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  key INTEGER NOT NULL UNIQUE,
  src INTEGER NOT NULL,
  ext TEXT NOT NULL,
  kind INTEGER NOT NULL,
  title TEXT NOT NULL,
  open TEXT NOT NULL,
  place TEXT NOT NULL,
  author TEXT NOT NULL,
  people TEXT NOT NULL,
  created INTEGER, modified INTEGER,
  added INTEGER NOT NULL,
  version TEXT NOT NULL,
  hash INTEGER NOT NULL,
  mime TEXT NOT NULL,
  size INTEGER NOT NULL,
  uses INTEGER NOT NULL, used INTEGER,
  opens INTEGER NOT NULL DEFAULT 0, opened INTEGER,
  starred INTEGER NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 0,
  category TEXT NOT NULL DEFAULT '',
  keywords TEXT NOT NULL DEFAULT '',
  summary TEXT NOT NULL DEFAULT '',
  labelled INTEGER NOT NULL DEFAULT 0,
  extra TEXT NOT NULL,
  scan INTEGER NOT NULL DEFAULT 0,
  within INTEGER NOT NULL DEFAULT 0,
  folder INTEGER
);
CREATE TABLE IF NOT EXISTS folders (id INTEGER PRIMARY KEY, key INTEGER NOT NULL UNIQUE, path TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS items_src ON items (src);
CREATE INDEX IF NOT EXISTS items_within ON items (within) WHERE within > 0;
CREATE INDEX IF NOT EXISTS items_to_label ON items (max(ifnull(used, 0), ifnull(opened, 0), added)) WHERE labelled = 0;
CREATE TABLE IF NOT EXISTS chunks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  item INTEGER NOT NULL,
  ord INTEGER NOT NULL,
  text BLOB NOT NULL,
  place TEXT NOT NULL,
  media TEXT,
  page INTEGER NOT NULL,
  hash INTEGER NOT NULL,
  state INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS chunks_item ON chunks (item, ord);
CREATE INDEX IF NOT EXISTS chunks_due ON chunks (media IS NOT NULL, state) WHERE state < 1;
CREATE INDEX IF NOT EXISTS chunks_media ON chunks (item) WHERE media IS NOT NULL;
CREATE INDEX IF NOT EXISTS chunks_kept ON chunks (media) WHERE media >= 'kept:' AND media < 'kept;';
CREATE TABLE IF NOT EXISTS to_words (item INTEGER PRIMARY KEY, n INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS to_read (chunk INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS read_later (chunk INTEGER PRIMARY KEY, tries INTEGER NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS sources (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  cursor TEXT NOT NULL DEFAULT '',
  read_at INTEGER,
  error TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS sets (id INTEGER PRIMARY KEY, names TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS picks (
  words TEXT NOT NULL,
  item INTEGER NOT NULL,
  n INTEGER NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (words, item)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS asked (words TEXT PRIMARY KEY, n INTEGER NOT NULL, at INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS kv (k TEXT PRIMARY KEY, v TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS dictionaries (id INTEGER PRIMARY KEY, data BLOB NOT NULL);

CREATE TABLE IF NOT EXISTS tally (src INTEGER NOT NULL, kind INTEGER NOT NULL, within INTEGER NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (src, kind, within)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS totals (id INTEGER PRIMARY KEY, passages INTEGER NOT NULL, waiting INTEGER NOT NULL, words INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS to_facts (item INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS to_vectors (chunk INTEGER PRIMARY KEY, gone INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS details (item INTEGER PRIMARY KEY, data BLOB NOT NULL);

CREATE TRIGGER IF NOT EXISTS item_came AFTER INSERT ON items BEGIN
  INSERT INTO tally VALUES (new.src, new.kind, new.within, 1) ON CONFLICT DO UPDATE SET n = n + 1;
  INSERT OR IGNORE INTO to_facts VALUES (new.id);
END;
CREATE TRIGGER IF NOT EXISTS item_went AFTER DELETE ON items BEGIN
  UPDATE tally SET n = n - 1 WHERE src = old.src AND kind = old.kind AND within = old.within;
  INSERT OR IGNORE INTO to_facts VALUES (old.id);
END;
CREATE TRIGGER IF NOT EXISTS details_went AFTER DELETE ON items BEGIN DELETE FROM details WHERE item = old.id; END;
CREATE TRIGGER IF NOT EXISTS item_changed AFTER UPDATE OF kind, created, modified, uses, used, opens, opened, starred, pinned, within ON items BEGIN
  INSERT OR IGNORE INTO to_facts VALUES (new.id);
END;
CREATE TRIGGER IF NOT EXISTS item_other AFTER UPDATE OF kind, within ON items WHEN new.kind <> old.kind OR new.within <> old.within BEGIN
  UPDATE tally SET n = n - 1 WHERE src = old.src AND kind = old.kind AND within = old.within;
  INSERT INTO tally VALUES (new.src, new.kind, new.within, 1) ON CONFLICT DO UPDATE SET n = n + 1;
END;
CREATE TRIGGER IF NOT EXISTS passage_came AFTER INSERT ON chunks BEGIN
  UPDATE totals SET passages = passages + 1, waiting = waiting + (new.state < 1);
END;
CREATE TRIGGER IF NOT EXISTS passage_went AFTER DELETE ON chunks BEGIN
  UPDATE totals SET passages = passages - 1, waiting = waiting - (old.state < 1);
  INSERT OR REPLACE INTO to_vectors SELECT old.id, 1 WHERE old.state < 2;
  DELETE FROM to_read WHERE chunk = old.id AND old.media IS NOT NULL;
END;
CREATE TRIGGER IF NOT EXISTS passage_learned AFTER UPDATE OF state ON chunks WHEN old.state = 1 OR (old.state < 1) <> (new.state < 1) BEGIN
  UPDATE totals SET waiting = waiting + (new.state < 1) - (old.state < 1);
  INSERT OR REPLACE INTO to_vectors SELECT new.id, new.state <> 1 WHERE new.state > 0;
END;
CREATE TRIGGER IF NOT EXISTS words_wait AFTER INSERT ON to_words BEGIN UPDATE totals SET words = words + 1; END;
CREATE TRIGGER IF NOT EXISTS words_done AFTER DELETE ON to_words BEGIN UPDATE totals SET words = words - 1; END;
";
/// What the database counts and notes by itself from this form on is counted once for one that did not.
const COUNT: &str = "
DROP INDEX IF EXISTS items_labelled;
DROP INDEX IF EXISTS chunks_todo;
DELETE FROM tally;
INSERT INTO tally SELECT src, kind, within, count(*) FROM items GROUP BY 1, 2, 3;
INSERT OR REPLACE INTO totals SELECT 1, (SELECT count(*) FROM chunks), (SELECT count(*) FROM chunks WHERE state < 1), (SELECT count(*) FROM to_words);
";
/// Items did not say which collections they are in before form 3, and each named its whole path: what has to go or to be
/// added for that before the tables are looked over, and what was counted until then.
const NO_SETS: &str = "
ALTER TABLE items ADD COLUMN within INTEGER NOT NULL DEFAULT 0;
ALTER TABLE items ADD COLUMN folder INTEGER;
DROP TRIGGER IF EXISTS item_came; DROP TRIGGER IF EXISTS item_went; DROP TRIGGER IF EXISTS item_changed; DROP TRIGGER IF EXISTS item_other;
DROP TRIGGER IF EXISTS passage_went;
";
const TALLY_AWAY: &str = "ALTER TABLE tally RENAME TO tally_before;";
const TALLY_BACK: &str = "INSERT INTO tally SELECT src, kind, 0, n FROM tally_before; DROP TABLE tally_before;";
/// The names of files are put into folders bit by bit (`AGAIN`), and then the gaps are closed.
const NAMES_AGAIN: &str = "INSERT OR REPLACE INTO kv VALUES ('folders again', '0'), ('names again', '0'); DELETE FROM kv WHERE k = 'packed';";

/// Notes that the words of an item are to be written again. Each change counts, so that one which comes in while they
/// are being written is not taken for written.
const TO_WORDS: &str = "INSERT INTO to_words (item) VALUES (?1) ON CONFLICT DO UPDATE SET n = n + 1";
/// In `chunks.page`, beside that a picture is a page of its document (1): nobody has to read the words in it any more.
const READ: u8 = 2;
/// Whose pictures are read for the words in them, as it was the last time (`kv`).
const READS: &str = "reads pictures";
/// A picture that could not be read is tried again after so long each time: what it is on may be there by then, or the
/// computer have more room. After the last time it is left.
const LATER: [Millis; 3] = [10 * 60_000, 86_400_000, 7 * 86_400_000];
/// The form of the tables, kept with them.
const FORM: i32 = 3;

// What became of a passage's vector (`chunks.state`). Below 1 it waits.
const WAITS: u8 = 0;
const HAS: u8 = 1;
const CANNOT: u8 = 2;
/// Not worth learning, by the settings.
const LEFT: u8 = 3;
/// The same, said by whoever handed it in: it stays so whatever the settings say.
const WORDS_ONLY: u8 = 4;
macro_rules! turn {
    () => {
        "(SELECT min(ifnull(nullif(max(ifnull(i.modified, 0), ifnull(i.created, 0), ifnull(i.used, 0)), 0), i.added) / 60000, 134217727) FROM items i WHERE i.id = chunks.item) - 134217728 * CASE WHEN chunks.ord = 0 OR chunks.place = 'overview' THEN 1 ELSE 2 END"
    };
}
/// When it is a passage's turn, highest first: the beginning and the overview of each item, so that all can soon be
/// found by what they are about, and then the rest; each time what was changed or used last comes first. In minutes
/// before the year 2225.
const TURN: &str = turn!();
const EMBED_AGAIN: &str = concat!("UPDATE chunks SET state = ", turn!(), " WHERE state IN (1, 2) AND id > ?1 AND id <= ?2");

/// A file of so many bytes is not written anew as a whole.
const LARGE: u64 = 4 << 30;

/// What sometimes has to be done to everything: the last there is, and what is done from one number to another.
const AGAIN: [(&str, &str, &str); 5] = [
    ("folders again", LAST_ITEM, "INSERT OR IGNORE INTO folders (key, path) SELECT lean('key', ext, '', '') AS k, lean('folder', ext, '', '') FROM items WHERE id > ?1 AND id <= ?2 AND folder IS NULL AND k IS NOT NULL"),
    ("names again", LAST_ITEM, "UPDATE items SET folder = f.id, ext = lean('name', ext, '', ''), title = lean('title', ext, title, ''), place = lean('place', ext, '', place) FROM folders f WHERE items.id > ?1 AND items.id <= ?2 AND items.folder IS NULL AND f.key = lean('key', items.ext, '', '')"),
    ("words again", LAST_ITEM, "INSERT INTO to_words (item) SELECT id FROM items WHERE id > ?1 AND id <= ?2 ON CONFLICT DO UPDATE SET n = n + 1"),
    ("label again", LAST_ITEM, "UPDATE items SET labelled = 0 WHERE labelled <> 3 AND id > ?1 AND id <= ?2"),
    ("embed again", "SELECT ifnull(max(id), 0) FROM chunks", EMBED_AGAIN),
];
const LAST_ITEM: &str = "SELECT ifnull(max(id), 0) FROM items";
/// Of what is looked up one by one, so many by the same thread, and all that one thread has within this time.
const EACH: usize = 16;
const ALONE: Duration = Duration::from_micros(500);

pub struct Store {
    write: Mutex<Connection>,
    read: Vec<Mutex<Connection>>,
    turn: AtomicUsize,
    pack: Pack,
    damaged: AtomicBool,
    /// Whose pictures are read for the words in them. Empty when nobody's are.
    reads: RwLock<String>,
    /// By the number of a set of collections, those that are in it. The first is that of what is in none.
    sets: RwLock<Vec<Arc<[String]>>>,
}

/// Items that are still there and did not change, by number: a bit for each, so that a look through a source of millions
/// has nothing to write for them.
#[derive(Default)]
pub struct Seen(std::collections::HashMap<u32, [u64; 8]>);
impl Seen {
    fn place(id: u32) -> (u32, usize, u32) {
        (id / 512, id as usize % 512 / 64, id % 64)
    }
    pub fn add(&mut self, id: u32) {
        let (some, at, bit) = Seen::place(id);
        self.0.entry(some).or_default()[at] |= 1 << bit;
    }
    pub fn has(&self, id: u32) -> bool {
        let (some, at, bit) = Seen::place(id);
        self.0.get(&some).is_some_and(|b| b[at] >> bit & 1 == 1)
    }
}

/// What became of an item handed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put {
    New,
    Changed,
    /// Only small things (its dates, how often it was used) changed.
    Same,
}

/// An item to be kept, cut into passages, and which of them are worth learning (each, where it is not said).
pub struct Cut {
    pub found: Found,
    pub kind: Kind,
    pub pieces: Vec<Piece>,
    pub learn: Vec<bool>,
    /// The number of the set of collections it is in.
    pub set: u16,
}
/// What can be worked out of it before anybody has to wait for the store.
struct Made {
    people: String,
    extra: String,
    /// Of each passage, and of all text together.
    hashes: Vec<i64>,
    hash: i64,
}
impl Cut {
    fn made(&self) -> Result<Made> {
        let (f, people) = (&self.found, join(&self.found.people));
        // what is said about the item is part of what is embedded, its dates and counts are not
        let head = [self.kind.id(), &f.title, &f.place, &f.author, &people].join("\n");
        // the same page or moment looks different when the file does
        let file = format!("{:?} {}", f.modified, f.size);
        let of = |p: &Piece| if matches!(p.media, Some(Media::File(_) | Media::PdfPage(..) | Media::Moment(..))) { file.as_str() } else { "" };
        let hashes = self.pieces.iter().map(|p| hash64(&[&head, &p.place, &p.text, &p.media.as_ref().map(Media::code).unwrap_or_default(), of(p)]) as i64).collect();
        let whole: String = self.pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n");
        Ok(Made { hashes, hash: if whole.len() < 40 { 0 } else { hash64(&[&whole]) as i64 }, extra: serde_json::to_string(&f.extra)?, people })
    }
}

pub struct PutDone {
    pub id: u32,
    pub put: Put,
    /// Passages that are gone: their vectors go too.
    pub gone: Vec<u64>,
}

/// A passage or picture waiting for its vector.
#[derive(Clone, Debug)]
pub struct Todo {
    pub chunk: Chunk,
    pub item: Item,
}

/// An item with its passages. One that is gone has none.
pub type Whole = (u32, Option<(Item, Vec<Chunk>)>);

fn join(v: &[String]) -> String {
    v.iter().map(|s| s.replace('\n', " ")).collect::<Vec<_>>().join("\n")
}
fn split(s: &str) -> Vec<String> {
    s.lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

/// What a row says of the name, title and place of an item. A file is named by the number of its folder and its name there;
/// then a title or place that these say already is left out, and a space says that there is none.
struct Lean<'a> {
    folder: Option<&'a str>,
    name: &'a str,
    title: &'a str,
    place: &'a str,
}
impl<'a> Lean<'a> {
    fn new(ext: &'a str, title: &'a str, place: &'a str) -> Lean<'a> {
        let Some((folder, name)) = folder_of(ext) else { return Lean { folder: None, name: ext, title, place } };
        let left_out = |said: &'a str, known: bool| if known { "" } else if said.is_empty() { " " } else { said };
        Lean { folder: Some(folder), name, title: left_out(title, title == name), place: left_out(place, place == shown(folder)) }
    }
}
/// The number a folder is found by.
fn folder_key(path: &str) -> i64 {
    hash64(&[path]) as i64
}

const ITEM: &str = "i.id, s.name, i.ext, i.kind, i.title, i.open, i.place, i.author, i.people, i.created, i.modified, i.added, i.mime, i.size, i.uses, i.used, i.opens, i.opened, i.starred, i.pinned, i.category, i.keywords, i.summary, i.extra, i.hash, i.within, f.path";
/// What goes with an item. CROSS: the items are found first. Of the few sources SQLite would rather go through all that is
/// in each.
macro_rules! with_item {
    () => {
        "CROSS JOIN sources s ON s.id = i.src LEFT JOIN folders f ON f.id = i.folder"
    };
}
const ITEMS: &str = concat!("items i ", with_item!());
/// The whole name of an item `i` whose folder is `f`.
const NAME: &str = "ifnull(f.path, '') || i.ext";
fn item(r: &Row) -> rusqlite::Result<Item> {
    item_at(r, 0)
}
const CHUNK: &str = "c.id, c.item, c.ord, c.text, c.place, c.media, c.page";
const CHUNK_COLUMNS: usize = 7;
fn chunk(r: &Row, texts: &mut Reader) -> rusqlite::Result<Chunk> {
    Ok(Chunk { text: texts.read(r.get_ref(3)?.as_blob()?).unwrap_or_default(), ..bare(r)? })
}
/// A passage without its text.
fn bare(r: &Row) -> rusqlite::Result<Chunk> {
    Ok(Chunk {
        id: r.get::<_, i64>(0)? as u64,
        item: r.get(1)?,
        ord: r.get(2)?,
        text: String::new(),
        place: r.get(4)?,
        media: r.get::<_, Option<String>>(5)?.as_deref().and_then(Media::parse),
        page: r.get::<_, u8>(6)? & !READ > 0,
    })
}
/// Whether a name begins with one of these, however its letters are written: most disks do not mind that either.
fn begins(name: &str, with: &[String]) -> bool {
    with.iter().any(|w| {
        let mut n = name.chars().flat_map(char::to_lowercase);
        w.chars().flat_map(char::to_lowercase).all(|c| n.next() == Some(c))
    })
}
/// The number an item is found by.
fn key(src: u16, ext: &str) -> i64 {
    hash64(&[&src.to_string(), ext]) as i64
}
fn ids(list: &[u64]) -> String {
    let mut s = String::with_capacity(list.len() * 8);
    for (i, n) in list.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&n.to_string());
    }
    s
}

/// Whether this says that a file itself is damaged, which no second try mends.
pub fn damaged(e: &anyhow::Error) -> bool {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    e.chain().filter_map(|e| e.downcast_ref::<rusqlite::Error>()).any(|e| matches!(e.sqlite_error_code(), Some(DatabaseCorrupt | NotADatabase)))
}

/// Whether an older Crowler made this file. Once it is opened here, that one cannot read it any more.
pub fn older(file: &Path) -> bool {
    Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).and_then(|c| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))).is_ok_and(|form| (1..FORM).contains(&form))
}

impl Store {
    pub fn open(file: &Path) -> Result<Store> {
        // the system keeps in memory what is read often; a memory of its own each one needs only for the part of a very
        // large file that SQLite does not map
        let set = |c: &Connection, kb: u32| -> Result<()> {
            c.execute_batch(&format!("PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY; PRAGMA mmap_size = 2147418112; PRAGMA cache_size = -{kb}; PRAGMA busy_timeout = 8000; PRAGMA wal_autocheckpoint = 256; PRAGMA journal_size_limit = 8388608;"))?;
            c.set_prepared_statement_cache_capacity(64);
            Ok(())
        };
        let write = Connection::open(file).with_context(|| format!("cannot open {}", file.display()))?;
        // these count only for a new file
        write.execute_batch("PRAGMA page_size = 8192; PRAGMA auto_vacuum = INCREMENTAL; PRAGMA journal_mode = WAL;")?;
        set(&write, 8192)?;
        let form: i32 = write.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(form <= FORM, "This index was made by a newer Crowler. Update Crowler to go on with it.");
        let (before, after) = match form {
            0 => ([""; 2], [COUNT, ""]),
            1 => ([NO_SETS, ""], [COUNT, NAMES_AGAIN]),
            2 => ([NO_SETS, TALLY_AWAY], [TALLY_BACK, NAMES_AGAIN]),
            _ => ([""; 2], [""; 2]),
        };
        write.create_scalar_function("lean", 4, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |x| {
            let [what, ext, title, place] = [0, 1, 2, 3].map(|i| x.get_raw(i).as_str());
            let l = Lean::new(ext?, title?, place?);
            Ok(match what? {
                "key" => l.folder.map(|f| folder_key(f).into()),
                "folder" => l.folder.map(|f| f.to_string().into()),
                "name" => Some(rusqlite::types::Value::from(l.name.to_string())),
                "title" => Some(l.title.to_string().into()),
                _ => Some(l.place.to_string().into()),
            })
        })?;
        write.execute_batch(&format!("BEGIN; {} {SCHEMA} {} PRAGMA user_version = {FORM}; COMMIT;", before.concat(), after.concat())).inspect_err(|_| _ = write.execute_batch("ROLLBACK;"))?;
        // as many as can look something up at once
        let read = (0..std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 16))
            .map(|_| {
                let c = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
                set(&c, 2048)?;
                Ok(Mutex::new(c))
            })
            .collect::<Result<Vec<_>>>()?;
        let pack = Pack::default();
        for d in write.prepare("SELECT id, data FROM dictionaries ORDER BY id")?.query_map([], |r| Ok((r.get::<_, u8>(0)?, r.get::<_, Vec<u8>>(1)?)))? {
            let (id, data) = d?;
            pack.add(id, zstd::decode_all(&data[..])?);
        }
        let mut sets: Vec<Arc<[String]>> = vec![Arc::default()];
        for s in write.prepare("SELECT id, names FROM sets")?.query_map([], |r| Ok((r.get::<_, u16>(0)?, r.get::<_, String>(1)?)))? {
            let (n, names) = s?;
            sets.resize(sets.len().max(n as usize + 1), Arc::default());
            sets[n as usize] = split(&names).into();
        }
        let reads: String = write.query_row("SELECT v FROM kv WHERE k = ?1", [READS], |r| r.get(0)).optional()?.unwrap_or_default();
        Ok(Store { write: Mutex::new(write), read, turn: AtomicUsize::new(0), pack, damaged: AtomicBool::new(false), reads: reads.into(), sets: RwLock::new(sets) })
    }

    /// Whether every page of the file is as it should be. Reads all of it.
    pub fn sound(&self) -> bool {
        self.write.lock().query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)).is_ok_and(|s| s == "ok")
    }
    /// Whether something read from the file was damaged.
    pub fn damaged(&self) -> bool {
        self.damaged.load(Ordering::Relaxed)
    }
    fn heed<T>(&self, r: Result<T>) -> Result<T> {
        if r.as_ref().is_err_and(damaged) {
            self.damaged.store(true, Ordering::Relaxed);
        }
        r
    }

    /// Whichever reader is free.
    fn reading<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        for c in &self.read {
            if let Some(c) = c.try_lock() {
                return self.heed(f(&c));
            }
        }
        self.heed(f(&self.read[self.turn.fetch_add(1, Ordering::Relaxed) % self.read.len()].lock()))
    }
    /// The same for many small questions. The file is locked once for all of them, which for each would take longer than
    /// to answer it, and they see one state of things.
    fn reading_many<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.reading(|c| {
            let t = c.unchecked_transaction()?;
            let out = f(&t)?;
            t.finish()?;
            Ok(out)
        })
    }
    fn writing<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut c = self.write.lock();
        self.heed((|| {
            let t = c.transaction()?;
            let out = f(&t)?;
            t.commit()?;
            Ok(out)
        })())
    }

    // ---- sources

    /// The number of a source, made when it is new.
    pub fn source(&self, name: &str) -> Result<u16> {
        self.writing(|t| {
            t.execute("INSERT OR IGNORE INTO sources (name) VALUES (?1)", [name])?;
            Ok(t.query_row("SELECT id FROM sources WHERE name = ?1", [name], |r| r.get(0))?)
        })
    }
    /// The number of a source that has been read before.
    pub fn source_of(&self, name: &str) -> Result<Option<u16>> {
        self.reading(|c| Ok(c.query_row("SELECT id FROM sources WHERE name = ?1", [name], |r| r.get(0)).optional()?))
    }
    pub fn sources(&self) -> Result<Vec<(u16, String, Option<Millis>, String)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT id, name, read_at, error FROM sources ORDER BY id")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?))
    }
    pub fn cursor(&self, src: u16) -> Result<String> {
        self.reading(|c| Ok(c.query_row("SELECT cursor FROM sources WHERE id = ?1", [src], |r| r.get(0)).optional()?.unwrap_or_default()))
    }
    pub fn set_cursor(&self, src: u16, cursor: &str) -> Result<()> {
        self.writing(|t| Ok(t.execute("UPDATE sources SET cursor = ?2 WHERE id = ?1", params![src, cursor])?)).map(drop)
    }
    /// As if it had never been read.
    pub fn source_anew(&self, src: u16) -> Result<()> {
        self.writing(|t| Ok(t.execute("UPDATE sources SET cursor = '', read_at = NULL, error = '' WHERE id = ?1", [src])?)).map(drop)
    }
    pub fn source_read(&self, src: u16, error: &str) -> Result<()> {
        self.writing(|t| Ok(t.execute("UPDATE sources SET read_at = CASE ?3 WHEN '' THEN ?2 ELSE read_at END, error = ?3 WHERE id = ?1", params![src, now(), error])?)).map(drop)
    }

    // ---- sets of collections

    /// The number of the set of these collections, made when it is new. 0: of none.
    pub fn set_of(&self, collections: &[String]) -> Result<u16> {
        if collections.is_empty() {
            return Ok(0);
        }
        let mut names = collections.to_vec();
        names.sort();
        names.dedup();
        let there = |all: &[Arc<[String]>]| all.iter().position(|s| **s == *names).map(|n| n as u16);
        if let Some(n) = there(&self.sets.read()) {
            return Ok(n);
        }
        let mut all = self.sets.write();
        if let Some(n) = there(&all) {
            return Ok(n);
        }
        let Ok(n) = u16::try_from(all.len()) else { bail!("There are too many collections with things in common.") };
        self.writing(|t| Ok(t.execute("INSERT INTO sets (id, names) VALUES (?1, ?2)", params![n, join(&names)])?))?;
        all.push(names.into());
        Ok(n)
    }
    /// By their number, the collections in each set.
    pub fn sets(&self) -> Vec<Arc<[String]>> {
        self.sets.read().clone()
    }
    /// Nothing is in this collection any more. Only what the sets say changes, not the items.
    pub fn empty_collection(&self, id: &str) -> Result<()> {
        let mut all = self.sets.write();
        let less: Vec<(u16, Arc<[String]>)> = all.iter().enumerate().filter(|(_, s)| s.iter().any(|c| c == id)).map(|(n, s)| (n as u16, s.iter().filter(|c| *c != id).cloned().collect())).collect();
        self.writing(|t| less.iter().try_for_each(|(n, s)| Ok(t.execute("UPDATE sets SET names = ?2 WHERE id = ?1", params![n, join(s)]).map(drop)?)))?;
        less.into_iter().for_each(|(n, s)| all[n as usize] = s);
        Ok(())
    }
    /// These items are in another set now. Returns those that were not in it.
    pub fn moved(&self, items: &[(u32, u16)]) -> Result<Vec<u32>> {
        self.writing(|t| {
            let mut q = t.prepare_cached("UPDATE items SET within = ?2 WHERE id = ?1 AND within <> ?2")?;
            let mut all = vec![];
            for (id, set) in items {
                if q.execute(params![id, set])? > 0 {
                    all.push(*id);
                }
            }
            Ok(all)
        })
    }
    /// The items in one of these sets, or from one of these sources, in no order and some maybe twice.
    pub fn items_in(&self, sets: &[u16], sources: &[u16]) -> Result<Vec<u32>> {
        self.reading(|c| {
            let mut all = vec![];
            for (sql, which) in [("SELECT id FROM items WHERE within = ?1 AND within > 0", sets), ("SELECT id FROM items WHERE src = ?1", sources)] {
                let mut q = c.prepare_cached(sql)?;
                for n in which {
                    all.extend(q.query_map([n], |r| r.get::<_, u32>(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
                }
            }
            Ok(all)
        })
    }

    /// Tells the place of each item of a source, with its number, kind and title.
    pub fn each_place(&self, src: u16, mut tell: impl FnMut(u32, Kind, &str, &str)) -> Result<()> {
        self.reading(|c| {
            let mut q = c.prepare_cached("SELECT i.id, i.kind, i.title, i.place, f.path, i.ext FROM items i LEFT JOIN folders f ON f.id = i.folder WHERE i.src = ?1")?;
            let mut all = q.query([src])?;
            // the things in one folder come one after another
            let mut last = (String::new(), String::new());
            while let Some(r) = all.next()? {
                let [title, place, folder, name] = [2, 3, 4, 5].map(|i| r.get_ref(i).ok().and_then(|v| v.as_str().ok()).unwrap_or_default());
                if last.0 != folder {
                    last = (folder.to_string(), shown(folder));
                }
                // (what `Lean` left out)
                let (title, place) = if folder.is_empty() { (title, place) } else { (if title.is_empty() { name } else { title.trim() }, if place.is_empty() { &last.1 } else { place.trim() }) };
                tell(r.get(0)?, Kind::from_u8(r.get(1)?), title, place);
            }
            Ok(())
        })
    }
    /// Whether these items lie in more than one place.
    pub fn apart(&self, items: &[u32]) -> Result<bool> {
        let all = ids(&items.iter().map(|i| *i as u64).collect::<Vec<_>>());
        let sql = format!("SELECT count(DISTINCT ifnull('/' || folder, place || char(10) || iif(kind = {}, title, ''))) > 1 FROM items WHERE id IN ({all})", Kind::Message as u8);
        self.reading(|c| Ok(c.query_row(&sql, [], |r| r.get(0))?))
    }

    // ---- items

    /// The change mark kept for an item, its number, and that of the set of collections it is in.
    pub fn version(&self, src: u16, ext: &str) -> Result<Option<(u32, String, u16)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT id, version, within FROM items WHERE key = ?1")?.query_row([key(src, ext)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?))
    }

    /// Items that were neither handed in nor seen in this look through the source: they are gone from it. Not those
    /// whose names begin with one of `stays`.
    pub fn unseen(&self, src: u16, scan: i64, seen: &Seen, stays: &[String]) -> Result<Vec<u32>> {
        self.reading(|c| {
            // (the names are only looked at when some of them stay)
            let sql = if stays.is_empty() { "SELECT scan = ?2, '' FROM items WHERE id = ?1".into() } else { format!("SELECT i.scan = ?2, {NAME} FROM {ITEMS} WHERE i.id = ?1") };
            let mut handed_in = c.prepare_cached(&sql)?;
            let (mut q, mut gone) = (c.prepare_cached("SELECT id FROM items WHERE src = ?1")?, vec![]);
            let mut all = q.query([src])?;
            while let Some(r) = all.next()? {
                let id = r.get(0)?;
                let is_gone = |r: &Row| Ok(!r.get::<_, bool>(0)? && (stays.is_empty() || !begins(r.get_ref(1)?.as_str()?, stays)));
                if !seen.has(id) && handed_in.query_row(params![id, scan], is_gone)? {
                    gone.push(id);
                }
            }
            Ok(gone)
        })
    }

    /// Keeps these items and their passages, all of them or none. Passages that say the same as before keep their number,
    /// and so their vector. Items that are kept together share most of what has to be written for them.
    pub fn put(&self, src: u16, scan: i64, all: &[Cut]) -> Result<Vec<PutDone>> {
        let made: Vec<Made> = all.iter().map(Cut::made).collect::<Result<_>>()?;
        self.writing(|t| all.iter().zip(&made).map(|(n, m)| self.put_one(t, src, scan, n, m)).collect())
    }
    fn put_one(&self, t: &Transaction, src: u16, scan: i64, n: &Cut, m: &Made) -> Result<PutDone> {
        let (f, kind) = (&n.found, n.kind);
        let left = if f.words_only { WORDS_ONLY } else { LEFT };
        // an address that is also the name is kept once; a space says there is nothing to open
        let open = if f.open == f.ext { "" } else if f.open.is_empty() { " " } else { f.open.as_str() };
        // what the word index has of an item beside its words
        let marks = |kind: Kind, created, modified, added| (kind as u8, day(kind.dated(created, modified).unwrap_or(added)));
        let old: Option<(u32, bool)> = t.prepare_cached("SELECT id, kind, created, modified, added, open, starred, extra FROM items WHERE key = ?1")?.query_row([key(src, &f.ext)], |r| {
            let added = r.get(4)?;
            let same = marks(Kind::from_u8(r.get(1)?), r.get(2)?, r.get(3)?, added) == marks(kind, f.created, f.modified, added);
            Ok((r.get(0)?, same && r.get_ref(5)?.as_str()? == open && r.get::<_, bool>(6)? == f.starred && r.get_ref(7)?.as_str()? == m.extra))
        }).optional()?;
        let l = Lean::new(&f.ext, &f.title, &f.place);
        let folder = l.folder.map(|path| {
            let there = t.prepare_cached("SELECT id FROM folders WHERE key = ?1")?.query_row([folder_key(path)], |r| r.get::<_, i64>(0)).optional()?;
            there.map_or_else(|| t.prepare_cached("INSERT INTO folders (key, path) VALUES (?1, ?2)")?.insert(params![folder_key(path), path]), Ok)
        }).transpose()?;
        let id = match old {
            Some((id, _)) => {
                t.prepare_cached("UPDATE items SET kind = ?2, title = ?3, open = ?4, place = ?5, author = ?6, people = ?7, created = ?8, modified = ?9, version = ?10, hash = ?11, mime = ?12, size = ?13, uses = max(uses, ?14), used = max(ifnull(used, 0), ifnull(?15, 0)), starred = ?16, extra = ?17, scan = ?18, within = ?19, folder = ?20, ext = ?21 WHERE id = ?1")?.execute(params![id, kind as u8, l.title, open, l.place, f.author, m.people, f.created, f.modified, f.version, m.hash, f.mime, f.size as i64, f.uses, f.used, f.starred, m.extra, scan, n.set, folder, l.name])?;
                id
            }
            None => {
                t.prepare_cached("INSERT INTO items (key, src, ext, kind, title, open, place, author, people, created, modified, added, version, hash, mime, size, uses, used, starred, extra, scan, within, folder) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)")?.execute(params![key(src, &f.ext), src, l.name, kind as u8, l.title, open, l.place, f.author, m.people, f.created, f.modified, now(), f.version, m.hash, f.mime, f.size as i64, f.uses, f.used, f.starred, m.extra, scan, n.set, folder])?;
                t.last_insert_rowid() as u32
            }
        };

        if !f.details.is_empty() {
            t.prepare_cached("INSERT OR REPLACE INTO details VALUES (?1, ?2)")?.execute(params![id, crate::pack::alone(&serde_json::to_string(&f.details)?)])?;
        } else if old.is_some() {
            t.prepare_cached("DELETE FROM details WHERE item = ?1")?.execute([id])?;
        }

        let before: Vec<(i64, i64, u32)> = t.prepare_cached("SELECT id, hash, ord FROM chunks WHERE item = ?1 ORDER BY ord")?.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut old_ones: std::collections::HashMap<i64, Vec<(i64, u32)>> = Default::default();
        for (c, h, ord) in before.iter().rev() {
            old_ones.entry(*h).or_default().push((*c, *ord));
        }
        let (mut changed, mut waits) = (false, false);
        for (ord, (p, h)) in n.pieces.iter().zip(&m.hashes).enumerate() {
            match old_ones.get_mut(h).and_then(Vec::pop) {
                Some((_, o)) if o == ord as u32 => {}
                Some((c, _)) => {
                    t.prepare_cached("UPDATE chunks SET ord = ?2 WHERE id = ?1")?.execute(params![c, ord as u32])?;
                }
                None => {
                    changed = true;
                    let state = if n.learn.get(ord).is_none_or(|l| *l) && !f.words_only { WAITS } else { left };
                    waits |= state == WAITS;
                    let media = p.media.as_ref().map(Media::code);
                    let to_read = media.as_ref().is_some_and(|m| f.to_read.contains(m));
                    let page = p.page as u8 | if media.is_some() && !to_read { READ } else { 0 };
                    t.prepare_cached("INSERT INTO chunks (item, ord, text, place, media, page, hash, state) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)")?.execute(params![id, ord as u32, self.pack.pack(&p.text), p.place, media, page, h, state])?;
                    if to_read && !self.reads.read().is_empty() {
                        let c = t.last_insert_rowid();
                        t.prepare_cached("INSERT OR IGNORE INTO to_read VALUES (?1)")?.execute([c])?;
                    }
                }
            }
        }
        if waits {
            t.prepare_cached(&format!("UPDATE chunks SET state = {TURN} WHERE item = ?1 AND state = {WAITS}"))?.execute([id])?;
        }
        let gone: Vec<u64> = old_ones.into_values().flatten().map(|(c, _)| c as u64).collect();
        for g in &gone {
            t.prepare_cached("DELETE FROM chunks WHERE id = ?1")?.execute([*g as i64])?;
        }
        changed |= !gone.is_empty();
        if changed || old.is_none_or(|(_, same)| !same) {
            t.prepare_cached(TO_WORDS)?.execute([id])?;
        }
        if changed || old.is_none() {
            t.prepare_cached("UPDATE items SET labelled = 0 WHERE id = ?1")?.execute([id])?;
        }
        Ok(PutDone { id, put: if old.is_none() { Put::New } else if changed { Put::Changed } else { Put::Same }, gone })
    }

    /// Takes items away. Returns their passages, whose vectors go too.
    pub fn remove(&self, items: &[u32]) -> Result<Vec<u64>> {
        self.writing(|t| {
            let mut gone = vec![];
            for i in items {
                let mut q = t.prepare_cached("SELECT id FROM chunks WHERE item = ?1")?;
                gone.extend(q.query_map([i], |r| r.get::<_, i64>(0))?.filter_map(|r| r.ok()).map(|c| c as u64));
                t.prepare_cached("DELETE FROM chunks WHERE item = ?1")?.execute([i])?;
                t.prepare_cached("DELETE FROM items WHERE id = ?1")?.execute([i])?;
                t.prepare_cached("DELETE FROM picks WHERE item = ?1")?.execute([i])?;
                t.prepare_cached(TO_WORDS)?.execute([i])?;
            }
            Ok(gone)
        })
    }
    /// Which of these items is what in which source, each with a mark that changes when anything does that is kept of it: a new
    /// version, other passages, or words that were read in its pictures.
    pub fn marks(&self, items: &[u32]) -> Result<Vec<(u32, String, String, String)>> {
        let passages = "(SELECT ifnull(max(c.id), 0) || ' ' || count(*) || ' ' || count(r.chunk) FROM chunks c LEFT JOIN to_read r ON r.chunk = c.id WHERE c.item = i.id)";
        self.each(&format!("SELECT i.id, s.name, {NAME}, i.version, {passages} FROM {ITEMS} WHERE i.id = ?1"), &items.iter().map(|i| *i as i64).collect::<Vec<_>>(), |r, _| {
            let (version, passages): (String, String) = (r.get(3)?, r.get(4)?);
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, format!("{:x}", hash64(&[&version, &passages]))))
        })
    }
    /// The items of a source by name, and when each was last handed in.
    pub fn read_times(&self, src: u16) -> Result<std::collections::HashMap<String, Millis>> {
        self.reading(|c| Ok(c.prepare(&format!("SELECT {NAME}, i.scan FROM {ITEMS} WHERE i.src = ?1"))?.query_map([src], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?))
    }
    /// So many items of a source, by number, from behind this one on.
    pub fn items_of(&self, src: u16, after: u32, most: u32) -> Result<Vec<u32>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT id FROM items WHERE src = ?1 AND id > ?2 ORDER BY id LIMIT ?3")?.query_map(params![src, after, most], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))
    }
    pub fn by_ext(&self, src: u16, exts: &[String]) -> Result<Vec<u32>> {
        self.reading_many(|c| {
            let mut q = c.prepare_cached("SELECT id FROM items WHERE key = ?1")?;
            Ok(exts.iter().filter_map(|e| q.query_row([key(src, e)], |r| r.get(0)).optional().transpose()).collect::<rusqlite::Result<_>>()?)
        })
    }

    /// What `read` makes of each row that `sql` finds by one of these numbers, in their order. One thread soon has what
    /// lies in memory. When it takes longer, as each may lie somewhere else on the disk, several are looked up at the
    /// same time.
    fn each<T: Send>(&self, sql: &str, want: &[i64], read: impl Fn(&Row, &mut Reader) -> rusqlite::Result<T> + Sync) -> Result<Vec<T>> {
        if want.is_empty() {
            return Ok(vec![]);
        }
        // with how many of them it came to
        let some = |some: &[i64], within: Duration| -> Result<(Vec<T>, usize)> {
            let (mut texts, t) = (self.pack.reader(), Instant::now());
            self.reading_many(|c| {
                let mut q = c.prepare_cached(sql)?;
                let mut out = Vec::with_capacity(some.len());
                for (n, id) in some.iter().enumerate() {
                    if t.elapsed() > within {
                        return Ok((out, n));
                    }
                    out.extend(q.query_row([id], |r| read(r, &mut texts)).optional()?);
                }
                Ok((out, some.len()))
            })
        };
        let (mut all, n) = some(want, if want.len() > EACH { ALONE } else { Duration::MAX })?;
        for more in want[n..].par_chunks(EACH).map(|w| some(w, Duration::MAX)).collect::<Result<Vec<_>>>()? {
            all.extend(more.0);
        }
        Ok(all)
    }
    pub fn items(&self, want: &[u32]) -> Result<Vec<Item>> {
        self.each(&format!("SELECT {ITEM} FROM {ITEMS} WHERE i.id = ?1"), &want.iter().map(|i| *i as i64).collect::<Vec<_>>(), |r, _| item(r))
    }
    pub fn item(&self, id: u32) -> Result<Option<Item>> {
        Ok(self.items(&[id])?.pop())
    }
    /// All that an item says for programs to read (`Found::details`).
    pub fn details(&self, item: u32) -> Result<Vec<Value>> {
        let data = self.reading(|c| Ok(c.prepare_cached("SELECT data FROM details WHERE item = ?1")?.query_row([item], |r| r.get::<_, Vec<u8>>(0)).optional()?))?;
        Ok(match data {
            Some(d) => serde_json::from_str(&self.pack.reader().read(&d)?)?,
            None => vec![],
        })
    }
    pub fn chunks(&self, want: &[u64]) -> Result<Vec<Chunk>> {
        self.each(&format!("SELECT {CHUNK} FROM chunks c WHERE c.id = ?1"), &want.iter().map(|i| *i as i64).collect::<Vec<_>>(), chunk)
    }
    /// The first passage of each of these items that has any.
    pub fn first_of(&self, items: &[u32]) -> Result<Vec<Chunk>> {
        self.each(&format!("SELECT {CHUNK} FROM chunks c WHERE c.item = ?1 ORDER BY c.ord LIMIT 1"), &items.iter().map(|i| *i as i64).collect::<Vec<_>>(), chunk)
    }
    pub fn chunks_of(&self, item: u32, from: u32, most: u32) -> Result<Vec<Chunk>> {
        let mut texts = self.pack.reader();
        self.reading(|c| Ok(c.prepare_cached(&format!("SELECT {CHUNK} FROM chunks c WHERE c.item = ?1 AND c.ord >= ?2 ORDER BY c.ord LIMIT ?3"))?.query_map([item, from, most], |r| chunk(r, &mut texts))?.collect::<rusqlite::Result<_>>()?))
    }

    /// The numbers of these items' passages, without reading them. None when there are more than `most`.
    pub fn passages_of(&self, items: &[u32], most: usize) -> Result<Option<Vec<u64>>> {
        let so_far = AtomicUsize::new(0);
        let some = |some: &[u32]| {
            self.reading_many(|c| {
                let mut q = c.prepare_cached("SELECT id FROM chunks WHERE item = ?1")?;
                let mut all = vec![];
                for i in some {
                    let before = all.len();
                    let mut rows = q.query([i])?;
                    while let Some(r) = rows.next()? {
                        all.push(r.get::<_, i64>(0)? as u64);
                    }
                    if so_far.fetch_add(all.len() - before, Ordering::Relaxed) > most {
                        break;
                    }
                }
                Ok(all)
            })
        };
        let all = items.par_chunks(EACH).map(some).collect::<Result<Vec<_>>>()?.concat();
        Ok((all.len() <= most).then_some(all))
    }

    /// Tells of all items in brief, some twice: the second time says it all.
    pub fn each_brief(&self, tell: &mut dyn FnMut(u32, Brief)) -> Result<()> {
        self.reading(|c| {
            const ALL: &str = "SELECT id, kind, src, starred, pinned, created, modified, added, uses, ifnull(used, 0), opens, ifnull(opened, 0), within FROM items i";
            for (which, looks) in [("", 0), (" WHERE EXISTS (SELECT 1 FROM chunks c WHERE c.item = i.id AND c.media IS NOT NULL)", LOOKS)] {
                let mut q = c.prepare(&format!("{ALL}{which}"))?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    tell(r.get(0)?, brief(r, 1)?.with(looks));
                }
            }
            Ok(())
        })
    }
    /// The highest number of an item.
    pub fn last_item(&self) -> Result<u32> {
        self.reading(|c| Ok(c.query_row("SELECT max(id) FROM items", [], |r| r.get::<_, Option<u32>>(0))?.unwrap_or(0)))
    }
    pub fn brief(&self, id: u32) -> Result<Brief> {
        // through the writer, which has just changed it
        let c = self.write.lock();
        let b = c.prepare_cached("SELECT kind, src, starred, pinned, created, modified, added, uses, ifnull(used, 0), opens, ifnull(opened, 0), within, EXISTS (SELECT 1 FROM chunks WHERE item = ?1 AND media IS NOT NULL) FROM items WHERE id = ?1")?.query_row([id], |r| Ok(brief(r, 0)?.with(if r.get(12)? { LOOKS } else { 0 }))).optional()?;
        Ok(b.unwrap_or_default())
    }

    /// Items by a order of the store's own: for the first screen, the wall's timeline and exports.
    pub fn listed(&self, sql: &str, args: &[String]) -> Result<Vec<Item>> {
        self.reading(|c| Ok(c.prepare(&format!("SELECT {ITEM} FROM {ITEMS} WHERE {sql}"))?.query_map(rusqlite::params_from_iter(args), item)?.collect::<rusqlite::Result<_>>()?))
    }
    /// How many there are of each source, kind and set of collections, by their numbers.
    pub fn tally(&self) -> Result<Vec<(u16, u8, u16, usize)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT src, kind, within, n FROM tally WHERE n > 0")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? as usize)))?.collect::<rusqlite::Result<_>>()?))
    }
    /// How many of each source and kind.
    pub fn counts(&self) -> Result<Vec<(String, Kind, u32)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT s.name, t.kind, sum(t.n) FROM tally t JOIN sources s ON s.id = t.src WHERE t.n > 0 GROUP BY 1, 2 ORDER BY 1, 2")?.query_map([], |r| Ok((r.get(0)?, Kind::from_u8(r.get(1)?), r.get(2)?)))?.collect::<rusqlite::Result<_>>()?))
    }
    /// The first picture of an item, for its small picture.
    pub fn media_of(&self, item: u32) -> Result<Option<Media>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT media FROM chunks WHERE item = ?1 AND media IS NOT NULL ORDER BY ord LIMIT 1")?.query_row([item], |r| r.get::<_, String>(0)).optional()?.as_deref().and_then(Media::parse)))
    }
    /// The picture a passage goes with: a slide of a film, for the words on it.
    pub fn media_beside(&self, c: &Chunk) -> Result<Option<Media>> {
        self.reading(|db| Ok(db.prepare_cached("SELECT media FROM chunks WHERE item = ?1 AND ord < ?2 AND place = ?3 AND media IS NOT NULL ORDER BY ord DESC LIMIT 1")?.query_row(params![c.item, c.ord, c.place], |r| r.get::<_, String>(0)).optional()?.as_deref().and_then(Media::parse)))
    }
    /// Whether some item still uses this picture that Crowler keeps.
    pub fn uses_kept(&self, name: &str) -> Result<bool> {
        // both ends as in the index `chunks_kept`
        self.reading(|c| Ok(c.prepare_cached("SELECT EXISTS (SELECT 1 FROM chunks WHERE media = ?1 AND media >= 'kept:' AND media < 'kept;')")?.query_row([Media::Kept(name.into()).code()], |r| r.get(0))?))
    }

    // ---- use

    pub fn opened(&self, id: u32, words: &str) -> Result<()> {
        self.writing(|t| {
            t.execute("UPDATE items SET opens = opens + 1, opened = ?2 WHERE id = ?1", params![id, now()])?;
            if !words.is_empty() {
                t.execute("INSERT INTO picks (words, item, n, at) VALUES (?1, ?2, 1, ?3) ON CONFLICT DO UPDATE SET n = n + 1, at = ?3", params![words, id, now()])?;
                t.execute("INSERT INTO asked (words, n, at) VALUES (?1, 1, ?2) ON CONFLICT DO UPDATE SET n = n + 1, at = ?2", params![words, now()])?;
            }
            Ok(())
        })
    }
    /// What was picked for words that start with these, or that these start with.
    pub fn picks(&self, words: &str) -> Result<Vec<(String, u32, u32, Millis)>> {
        let end = format!("{words}\u{10ffff}");
        self.reading_many(|c| {
            let mut out: Vec<(String, u32, u32, Millis)> = c.prepare_cached("SELECT words, item, n, at FROM picks WHERE words >= ?1 AND words < ?2 ORDER BY at DESC LIMIT 200")?.query_map([words, &end], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
            // "tile quote" was picked, "tile quote pdf" is asked
            let mut q = c.prepare_cached("SELECT words, item, n, at FROM picks WHERE words = ?1 LIMIT 40")?;
            for (i, _) in words.match_indices(' ') {
                out.extend(q.query_map([&words[..i]], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.filter_map(|r| r.ok()));
            }
            Ok(out)
        })
    }
    /// Earlier searches that start with these words, the latest and most asked first.
    pub fn asked(&self, words: &str, most: u32) -> Result<Vec<String>> {
        let end = format!("{words}\u{10ffff}");
        self.reading(|c| Ok(c.prepare_cached("SELECT words FROM asked WHERE words >= ?1 AND words < ?2 ORDER BY n * 86400000.0 / (?3 - at + 86400000) DESC LIMIT ?4")?.query_map(params![words, end, now(), most], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))
    }
    pub fn note_asked(&self, words: &str) -> Result<()> {
        self.writing(|t| Ok(t.execute("INSERT INTO asked (words, n, at) VALUES (?1, 1, ?2) ON CONFLICT DO UPDATE SET n = n + 1, at = ?2", params![words, now()])?)).map(drop)
    }
    pub fn forget_use(&self) -> Result<()> {
        self.writing(|t| Ok(t.execute_batch("DELETE FROM picks; DELETE FROM asked; UPDATE items SET opens = 0, opened = NULL WHERE opens > 0 OR opened IS NOT NULL;")?))
    }
    pub fn pin(&self, id: u32, on: bool) -> Result<()> {
        self.writing(|t| {
            if t.execute("UPDATE items SET pinned = ?2 WHERE id = ?1 AND pinned <> ?2", params![id, on])? > 0 {
                t.execute(TO_WORDS, [id])?;
            }
            Ok(())
        })
    }
    /// How often things were used outside Crowler, when that alone changed.
    pub fn set_uses(&self, src: u16, uses: &[(String, u32, Option<Millis>)]) -> Result<Vec<u32>> {
        self.writing(|t| {
            let mut q = t.prepare_cached("UPDATE items SET uses = ?2, used = ?3 WHERE key = ?1 AND (uses <> ?2 OR ifnull(used, 0) <> ifnull(?3, 0)) RETURNING id")?;
            Ok(uses.iter().filter_map(|(e, n, at)| q.query_row(params![key(src, e), n, at], |r| r.get(0)).ok()).collect())
        })
    }

    // ---- labels

    pub fn to_label(&self, most: u32) -> Result<Vec<Item>> {
        // what was used or found last comes first
        self.listed("i.labelled = 0 ORDER BY max(ifnull(i.used, 0), ifnull(i.opened, 0), i.added) DESC LIMIT CAST(?1 AS INTEGER)", &[most.to_string()])
    }
    /// `how`: 1 by the meaning model, 2 by a language model, 3 by the user (never written over), 9 left out.
    /// `of`: the item's `hash` when it was read; labels for a text that is no longer there are not kept.
    pub fn label(&self, id: u32, of: i64, how: u8, category: &str, keywords: &[String], summary: &str) -> Result<()> {
        self.writing(|t| {
            let n = t.execute("UPDATE items SET labelled = ?2, category = ?3, keywords = ?4, summary = ?5 WHERE id = ?1 AND (?2 = 3 OR (labelled <> 3 AND hash = ?6)) AND (labelled <> ?2 OR category <> ?3 OR keywords <> ?4 OR summary <> ?5)", params![id, how, category, join(keywords), summary, of])?;
            if n > 0 && how != 9 {
                t.execute(TO_WORDS, [id])?;
            }
            Ok(())
        })
    }
    pub fn label_again(&self) -> Result<()> {
        self.set("label again", "0")
    }

    // ---- what the indexes still have to take in

    /// Items after this one whose words are to be written again, with how often they changed so far. At least one, and
    /// no more than have so many passages together.
    pub fn to_words(&self, after: u32, most: u32) -> Result<Vec<(u32, u32)>> {
        self.reading(|c| {
            let mut q = c.prepare_cached("SELECT item, n, (SELECT count(*) FROM chunks c WHERE c.item = w.item) FROM to_words w WHERE item > ?1 ORDER BY item")?;
            let mut rows = q.query([after])?;
            let (mut all, mut passages) = (vec![], 0);
            while let Some(r) = rows.next()? {
                passages += r.get::<_, u32>(2)?.max(1);
                if passages > most && !all.is_empty() {
                    break;
                }
                all.push((r.get(0)?, r.get(1)?));
            }
            Ok(all)
        })
    }
    /// These items with their passages, in their order.
    pub fn whole(&self, ids: &[u32]) -> Result<Vec<Whole>> {
        /// Read by one thread.
        const SOME: usize = 500;
        let read = |some: &[u32]| -> Result<Vec<Whole>> {
            let mut all: std::collections::HashMap<u32, (Item, Vec<Chunk>)> = self.items(some)?.into_iter().map(|i| (i.id, (i, vec![]))).collect();
            let mut texts = self.pack.reader();
            self.reading(|c| {
                let mut q = c.prepare(&format!("SELECT {CHUNK} FROM chunks c WHERE c.item IN ({})", self::ids(&some.iter().map(|i| *i as u64).collect::<Vec<_>>())))?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let c = chunk(r, &mut texts)?;
                    if let Some(i) = all.get_mut(&c.item) {
                        i.1.push(c);
                    }
                }
                Ok(())
            })?;
            all.values_mut().for_each(|i| i.1.sort_by_key(|c| c.ord));
            Ok(some.iter().map(|id| (*id, all.remove(id))).collect())
        };
        Ok(ids.par_chunks(SOME).map(read).collect::<Result<Vec<_>>>()?.into_iter().flatten().collect())
    }
    /// Their words are written. What changed since `to_words` waits for the next time.
    pub fn words_done(&self, done: &[(u32, u32)]) -> Result<()> {
        self.writing(|t| {
            for (i, n) in done {
                t.prepare_cached("DELETE FROM to_words WHERE item = ?1 AND n = ?2")?.execute([i, n])?;
            }
            Ok(())
        })
    }
    pub fn words_again(&self) -> Result<()> {
        self.set("words again", "0")
    }
    /// Goes on, for about so long, with what has to be done to everything again: `words_again`, `label_again` and
    /// `embed_again` only note that it has to be, since of very many items it takes minutes. How far it is counts with
    /// each step, so it is finished also when Crowler was stopped half way. Returns the steps it took; 0: nothing is left.
    pub fn go_on(&self, so_long: Duration) -> Result<usize> {
        const STEP: i64 = 20_000;
        let (began, mut steps) = (Instant::now(), 0);
        for (what, last, sql) in AGAIN {
            while began.elapsed() < so_long && self.get(what)?.is_some() {
                self.writing(|t| {
                    // asked here, where nobody else writes: it may have to begin again since
                    let at: Option<i64> = t.prepare_cached("SELECT CAST(v AS INTEGER) FROM kv WHERE k = ?1")?.query_row([what], |r| r.get(0)).optional()?;
                    let Some(at) = at else { return Ok(()) };
                    let to = at + STEP;
                    t.prepare_cached(sql)?.execute([at, to])?;
                    if to < t.query_row(last, [], |r| r.get(0))? {
                        t.execute("UPDATE kv SET v = ?2 WHERE k = ?1", params![what, to.to_string()])?;
                    } else {
                        t.execute("DELETE FROM kv WHERE k = ?1", [what])?;
                    }
                    Ok(())
                })?;
                steps += 1;
            }
        }
        Ok(steps)
    }

    /// What waits for a vector, in its turn: only pictures, only texts, or both.
    pub fn to_embed(&self, most: u32, pictures: Option<bool>) -> Result<Vec<Todo>> {
        // one after the other, each as in the index `chunks_due`: for both at once SQLite would look through everything
        let Some(pictures) = pictures else {
            let (mut texts, pictures) = (self.to_embed(most, Some(false))?, self.to_embed(most, Some(true))?);
            texts.extend(pictures);
            return Ok(texts);
        };
        // which they are stands in the index; what is read of each lies anywhere in the file, and a server for the
        // vectors may be done with the ones before by the time these are read one after the other
        // (a picture is learned with the words in it, once these are read)
        let read = if pictures { "AND NOT EXISTS (SELECT 1 FROM to_read r WHERE r.chunk = c.id)" } else { "" };
        let next = format!("SELECT id FROM chunks c WHERE c.state < 1 AND (c.media IS NOT NULL) = {} {read} ORDER BY c.state DESC, c.id DESC LIMIT ?1", pictures as u8);
        let next: Vec<i64> = self.reading(|c| Ok(c.prepare_cached(&next)?.query_map([most], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))?;
        let one = format!(concat!("SELECT {}, {} FROM chunks c CROSS JOIN items i ON i.id = c.item ", with_item!(), " WHERE c.id = ?1"), CHUNK, ITEM);
        self.each(&one, &next, |r, texts| Ok(Todo { chunk: chunk(r, texts)?, item: item_at(r, CHUNK_COLUMNS)? }))
    }
    /// These have their vector now, or cannot have one. Returns those that no longer wait: they are gone, or left out.
    pub fn embedded(&self, chunks: &[u64], can: bool) -> Result<Vec<u64>> {
        self.writing(|t| {
            let mut q = t.prepare_cached("UPDATE chunks SET state = ?2 WHERE id = ?1 AND state < 1")?;
            let mut gone = vec![];
            for c in chunks {
                if q.execute(params![*c as i64, if can { HAS } else { CANNOT }])? == 0 {
                    gone.push(*c);
                }
            }
            Ok(gone)
        })
    }
    /// Whose pictures are read for the words in them from now on, in any words; nobody's when these are empty. When that is
    /// something else than before, all that nobody has read so far wait for it, but for those of a source that sees to its
    /// own.
    pub fn read_pictures(&self, whose: &str, own: Option<u16>) -> Result<()> {
        if *self.reads.read() == whose {
            return Ok(());
        }
        self.writing(|t| {
            t.execute_batch("DELETE FROM to_read; DELETE FROM read_later;")?;
            if !whose.is_empty() {
                t.execute("INSERT INTO to_read SELECT c.id FROM chunks c CROSS JOIN items i ON i.id = c.item WHERE c.media IS NOT NULL AND c.page < 2 AND i.src IS NOT ?1", [own])?;
            }
            t.execute("INSERT INTO kv VALUES (?1, ?2) ON CONFLICT DO UPDATE SET v = ?2", params![READS, whose])?;
            // what comes in meanwhile waits for this, and is queued or not by the new word
            *self.reads.write() = whose.into();
            Ok(())
        })
    }
    /// Pictures with words that nobody has read yet, the last that came in first: the passage, the numbers of its source
    /// and its set of collections, and where it is.
    pub fn to_read(&self, most: u32) -> Result<Vec<(u64, u16, u16, Media)>> {
        let all: Vec<(i64, u16, u16, String)> = self.reading(|c| Ok(c.prepare_cached("SELECT c.id, i.src, i.within, c.media FROM to_read r CROSS JOIN chunks c ON c.id = r.chunk CROSS JOIN items i ON i.id = c.item ORDER BY r.chunk DESC LIMIT ?1")?.query_map([most], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?))?;
        Ok(all.into_iter().filter_map(|(c, src, set, m)| Some((c as u64, src, set, Media::parse(&m)?))).collect())
    }
    /// How many of them there are.
    pub fn unread(&self) -> Result<u64> {
        self.reading(|c| Ok(c.prepare_cached("SELECT count(*) FROM to_read")?.query_row([], |r| r.get::<_, i64>(0))? as u64))
    }
    /// The words in these pictures; none for one that was not to be read. They are found from now on with what was known of
    /// each, and learned with it: those that have a vector without them, which are returned, wait for another.
    pub fn pictures_read(&self, all: &[(u64, Option<String>)]) -> Result<Vec<u64>> {
        let mut texts = self.pack.reader();
        self.writing(|t| {
            let mut without = vec![];
            for (c, words) in all {
                let c = *c as i64;
                t.prepare_cached("DELETE FROM to_read WHERE chunk = ?1")?.execute([c])?;
                t.prepare_cached("DELETE FROM read_later WHERE chunk = ?1")?.execute([c])?;
                let Some(words) = words else { continue };
                let old = t.prepare_cached("SELECT item, text, state FROM chunks WHERE id = ?1 AND page < 2")?.query_row([c], |r| Ok((r.get::<_, u32>(0)?, texts.read(r.get_ref(1)?.as_blob()?).unwrap_or_default(), r.get::<_, i64>(2)?))).optional()?;
                let Some((item, text, state)) = old else { continue };
                if words.is_empty() {
                    t.prepare_cached("UPDATE chunks SET page = page | ?2 WHERE id = ?1")?.execute(params![c, READ])?;
                    continue;
                }
                let text = if text.is_empty() { words.clone() } else { format!("{text}\n{words}") };
                t.prepare_cached(&format!("UPDATE chunks SET page = page | ?2, text = ?3, state = CASE WHEN state IN ({HAS}, {CANNOT}) THEN {TURN} ELSE state END WHERE id = ?1"))?.execute(params![c, READ, self.pack.pack(&text)])?;
                t.prepare_cached(TO_WORDS)?.execute([item])?;
                t.prepare_cached("UPDATE items SET labelled = 0 WHERE id = ?1 AND labelled <> 3")?.execute([item])?;
                if state == HAS as i64 {
                    without.push(c as u64);
                }
            }
            Ok(without)
        })
    }
    /// These could not be read now. Until their time comes again (`LATER`) they are like pictures that nobody reads: learned
    /// by what they show, and found by what was known of them.
    pub fn read_later(&self, chunks: &[u64], now: Millis) -> Result<()> {
        self.writing(|t| {
            for c in chunks.iter().map(|c| *c as i64) {
                t.prepare_cached("DELETE FROM to_read WHERE chunk = ?1")?.execute([c])?;
                let tries: u32 = t.prepare_cached("SELECT tries FROM read_later WHERE chunk = ?1")?.query_row([c], |r| r.get(0)).optional()?.unwrap_or(0);
                match LATER.get(tries as usize) {
                    Some(wait) => t.prepare_cached("INSERT OR REPLACE INTO read_later VALUES (?1, ?2, ?3)")?.execute(params![c, tries + 1, now + wait])?,
                    None => t.prepare_cached("DELETE FROM read_later WHERE chunk = ?1")?.execute([c])?,
                };
            }
            Ok(())
        })
    }
    /// Those whose time has come wait to be read again.
    pub fn read_again(&self, now: Millis) -> Result<()> {
        if !self.reading(|c| Ok(c.prepare_cached("SELECT EXISTS (SELECT 1 FROM read_later WHERE at <= ?1)")?.query_row([now], |r| r.get(0))?))? {
            return Ok(());
        }
        self.writing(|t| {
            t.execute("DELETE FROM read_later WHERE NOT EXISTS (SELECT 1 FROM chunks c WHERE c.id = chunk)", [])?;
            t.execute("INSERT OR IGNORE INTO to_read SELECT chunk FROM read_later WHERE at <= ?1", [now])?;
            t.execute("UPDATE read_later SET at = ?2 WHERE at <= ?1", [now, Millis::MAX])?;
            Ok(())
        })
    }
    /// These wait for a vector (again).
    pub fn learn_these(&self, chunks: &[u64]) -> Result<()> {
        self.writing(|t| {
            let mut q = t.prepare_cached(&format!("UPDATE chunks SET state = {TURN} WHERE id = ?1"))?;
            chunks.iter().try_for_each(|c| q.execute([*c as i64]).map(drop)).map_err(Into::into)
        })
    }
    /// These are found by their words alone from now on.
    pub fn leave_these(&self, chunks: &[u64]) -> Result<()> {
        self.writing(|t| {
            let mut q = t.prepare_cached("UPDATE chunks SET state = ?2 WHERE id = ?1")?;
            chunks.iter().try_for_each(|c| q.execute(params![*c as i64, LEFT]).map(drop)).map_err(Into::into)
        })
    }
    pub fn embed_again(&self) -> Result<()> {
        self.set("embed again", "0")
    }
    /// The next passages after this one, and which of them are said to have a vector.
    pub fn with_vector(&self, after: u64, most: u32) -> Result<Vec<(u64, bool)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT id, state = 1 FROM chunks WHERE id > ?1 ORDER BY id LIMIT ?2")?.query_map(params![after as i64, most], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?))
    }
    /// Those of these passages that are said to have a vector.
    pub fn having_vector(&self, chunks: &[u64]) -> Result<Vec<u64>> {
        self.reading(|c| {
            let mut q = c.prepare_cached("SELECT 1 FROM chunks WHERE id = ?1 AND state = 1")?;
            Ok(chunks.iter().copied().filter(|c| q.exists([*c as i64]).unwrap_or(false)).collect())
        })
    }

    // ---- what lies in files beside the store

    /// Items that changed since what is known of them was last written down for sure.
    pub fn to_facts(&self, after: i64, most: u32) -> Result<Vec<u32>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT item FROM to_facts WHERE item > ?1 ORDER BY item LIMIT ?2")?.query_map(params![after, most], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))
    }
    /// Passages that got a vector (false) or were to lose it (true) since the vectors were last written down for sure.
    pub fn to_vectors(&self, after: u64, most: u32) -> Result<Vec<(u64, bool)>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT chunk, gone FROM to_vectors WHERE chunk > ?1 ORDER BY chunk LIMIT ?2")?.query_map(params![after as i64, most], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?))
    }
    /// They are written down now.
    pub fn written(&self, vectors: bool) -> Result<()> {
        self.writing(|t| Ok(t.execute_batch(if vectors { "DELETE FROM to_facts; DELETE FROM to_vectors;" } else { "DELETE FROM to_facts;" })?))
    }
    /// Whether something of an item still waits for a vector.
    pub fn waits(&self, item: u32) -> Result<bool> {
        self.reading(|c| Ok(c.prepare_cached("SELECT EXISTS (SELECT 1 FROM chunks WHERE item = ?1 AND state < 1)")?.query_row([item], |r| r.get(0))?))
    }
    /// The next items after this one, with their passages and which of these are learned: Some(true) those that are or
    /// will be, None those that never are because whoever handed them in said so.
    pub fn gone_over(&self, after: u32, most: u32) -> Result<Vec<(Item, Vec<(Chunk, Option<bool>)>)>> {
        let ids: Vec<u32> = self.reading(|c| Ok(c.prepare_cached("SELECT id FROM items WHERE id > ?1 ORDER BY id LIMIT ?2")?.query_map([after, most], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))?;
        self.with_learned(&ids)
    }
    /// The same for these items.
    pub fn with_learned(&self, ids: &[u32]) -> Result<Vec<(Item, Vec<(Chunk, Option<bool>)>)>> {
        let mut all: Vec<(Item, Vec<(Chunk, Option<bool>)>)> = vec![];
        for (id, whole) in self.whole(ids)? {
            let Some((item, chunks)) = whole else { continue };
            let states: std::collections::HashMap<u64, i64> = self.reading(|c| Ok(c.prepare_cached("SELECT id, state FROM chunks WHERE item = ?1")?.query_map([id], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?))?;
            let is = |c: &Chunk| states.get(&c.id).filter(|s| **s != WORDS_ONLY as i64).map(|s| *s != LEFT as i64);
            all.push((item, chunks.into_iter().map(|c| { let s = is(&c); (c, s) }).collect()));
        }
        Ok(all)
    }
    /// (all passages, those waiting for a vector, items waiting for their words)
    pub fn waiting(&self) -> Result<(u64, u64, u64)> {
        let n = |r: &Row, at: usize| Ok::<_, rusqlite::Error>(r.get::<_, i64>(at)?.max(0) as u64);
        // those that are still to be noted (`go_on`) wait too
        const ALL: &str = "SELECT passages, waiting, words + max(0, ifnull((SELECT max(id) FROM items) - (SELECT CAST(v AS INTEGER) FROM kv WHERE k = 'words again'), 0)) FROM totals";
        self.reading(|c| Ok(c.prepare_cached(ALL)?.query_row([], |r| Ok((n(r, 0)?, n(r, 1)?, n(r, 2)?)))?))
    }

    // ---- small things

    pub fn get(&self, k: &str) -> Result<Option<String>> {
        self.reading(|c| Ok(c.prepare_cached("SELECT v FROM kv WHERE k = ?1")?.query_row([k], |r| r.get(0)).optional()?))
    }
    pub fn set(&self, k: &str, v: &str) -> Result<()> {
        self.writing(|t| Ok(t.execute("INSERT INTO kv (k, v) VALUES (?1, ?2) ON CONFLICT DO UPDATE SET v = ?2", [k, v])?)).map(drop)
    }
    /// Writes the journal into the file and empties it.
    pub fn settle(&self) -> Result<()> {
        Ok(self.write.lock().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?)
    }
    pub fn compact(&self) -> Result<()> {
        self.empty_folders()?;
        // so many pages at once at most: moving them takes a while
        self.write.lock().execute_batch("PRAGMA incremental_vacuum(50000); PRAGMA wal_checkpoint(TRUNCATE); PRAGMA optimize;")?;
        Ok(())
    }

    /// Folders that nothing lies in any more go, once there may be more of them than of the others.
    fn empty_folders(&self) -> Result<()> {
        const KEPT: &str = "folders kept";
        let count = |c: &Connection| c.query_row("SELECT count(*) FROM folders", [], |r| r.get::<_, i64>(0));
        let kept = self.get(KEPT)?.and_then(|n| n.parse().ok()).unwrap_or(0);
        if self.reading(|c| Ok(count(c)?))? < 1000 + 2 * kept {
            return Ok(());
        }
        let kept = self.writing(|t| {
            t.execute("DELETE FROM folders WHERE id NOT IN (SELECT folder FROM items WHERE folder IS NOT NULL)", [])?;
            Ok(count(t)?)
        })?;
        self.set(KEPT, &kept.to_string())
    }

    /// Learns a dictionary from the kept texts when that makes them clearly smaller. New ones are packed with it from
    /// then on, the others by `repack`. Only once at least so many passages have come in, and so many times as many
    /// as when it last learned: otherwise there is little new to learn from.
    pub fn learn(&self, least: i64, times: i64) -> Result<bool> {
        let came = self.reading(|c| Ok(c.query_row("SELECT max(id) FROM chunks", [], |r| r.get::<_, Option<i64>>(0))?))?.unwrap_or(0);
        if came < least || came < self.get("learned")?.and_then(|l| l.parse().ok()).unwrap_or(0) * times || self.pack.now() == u8::MAX {
            return Ok(false);
        }
        self.set("learned", &came.to_string())?;
        // spread over everything there is, some megabytes of it
        let (some, all): (Vec<Chunk>, i64) = {
            let mut texts = self.pack.reader();
            self.reading(|c| {
                // the next one after so many numbers each time
                let mut q = c.prepare(&format!("SELECT {CHUNK} FROM chunks c WHERE c.id >= ?1 ORDER BY c.id LIMIT 1"))?;
                let step = (came / 7000).max(1);
                let mut some: Vec<Chunk> = vec![];
                let mut at = 1;
                while let Some(c) = q.query_row([at], |r| chunk(r, &mut texts)).optional()? {
                    at = (at + step).max(c.id as i64 + 1);
                    some.push(c);
                }
                Ok((some, c.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |r| r.get(0))?))
            })?
        };
        let Some(data) = self.pack.learn(&some.into_iter().map(|c| c.text).collect::<Vec<_>>(), all as usize) else { return Ok(false) };
        let id = self.pack.now().max(1) + 1;
        let small = zstd::encode_all(&data[..], 19)?;
        self.writing(|t| Ok(t.execute("INSERT INTO dictionaries (id, data) VALUES (?1, ?2)", params![id, small])?))?;
        self.pack.add(id, data);
        Ok(true)
    }
    /// Packs all texts with the latest dictionary, as small as it can, and closes the gaps this leaves in the file.
    /// It takes a while with many: when `go_on` says no it stops, and goes on from there the next time.
    pub fn repack(&self, go_on: &(dyn Fn() -> bool + Sync)) -> Result<()> {
        const DONE: i64 = -1;
        let now = self.pack.now();
        let (with, at) = self.get("packed")?.and_then(|s| { let (a, b) = s.split_once(' ')?; Some((a.parse::<u8>().ok()?, b.parse::<i64>().ok()?)) }).unwrap_or((0, 0));
        if now == 0 || (with, at) == (now, DONE) {
            return Ok(());
        }
        let mut at = if with == now { at } else { 0 };
        let Some(hard) = self.pack.hard() else { return Ok(()) };
        loop {
            let old: Vec<(i64, Vec<u8>)> = self.reading(|c| Ok(c.prepare_cached("SELECT id, text FROM chunks WHERE id > ?1 ORDER BY id LIMIT 1200")?.query_map([at], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?))?;
            let Some(last) = old.last().map(|o| o.0) else { break };
            if !go_on() {
                return Ok(());
            }
            let again = |old: &[(i64, Vec<u8>)]| {
                let mut texts = self.pack.reader();
                old.iter().filter_map(|(id, b)| Some((*id, hard.pack(&texts.read(b).ok()?))).filter(|n| n.1.len() < b.len())).collect::<Vec<_>>()
            };
            let new: Vec<(i64, Vec<u8>)> = std::thread::scope(|s| old.chunks(400).map(|o| s.spawn(|| again(o))).collect::<Vec<_>>().into_iter().flat_map(|h| h.join().unwrap_or_default()).collect());
            // a passage keeps its number for as long as it says the same, so nothing newer is written over
            self.writing(|t| {
                let mut q = t.prepare_cached("UPDATE chunks SET text = ?2 WHERE id = ?1")?;
                for (id, b) in &new {
                    q.execute(params![id, b])?;
                }
                Ok(())
            })?;
            at = last;
            self.set("packed", &format!("{now} {at}"))?;
        }
        // made in a file of its own first, as there may be more of it than there is memory, and then in the journal. Nothing
        // can be written meanwhile, so in a very large one the gaps stay until something new fills them
        let c = self.write.lock();
        let size: u64 = c.query_row("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()", [], |r| r.get::<_, i64>(0))? as u64;
        let room = c.path().and_then(|p| Path::new(p).parent()).is_none_or(|dir| crate::fits(dir, size * 2));
        if size < LARGE && room {
            if let Err(e) = c.execute_batch("PRAGMA temp_store = FILE; VACUUM;") {
                tracing::warn!("the gaps in the store stay: {e}");
            }
            c.execute_batch("PRAGMA temp_store = MEMORY;")?;
        }
        drop(c);
        self.set("packed", &format!("{now} {DONE}"))
    }
}

fn brief(r: &Row, at: usize) -> rusqlite::Result<Brief> {
    let kind = Kind::from_u8(r.get(at)?);
    let (created, modified, added): (Option<Millis>, Option<Millis>, Millis) = (r.get(at + 4)?, r.get(at + 5)?, r.get(at + 6)?);
    let flags = if r.get(at + 2)? { STARRED } else { 0 } | if r.get(at + 3)? { PINNED } else { 0 };
    let date = kind.dated(created, modified).unwrap_or(added);
    Ok(Brief::new(kind, r.get(at + 1)?, flags, date, r.get(at + 7)?, r.get(at + 8)?, r.get(at + 9)?, r.get(at + 10)?).within(r.get(at + 11)?))
}

/// An item read from a row where its columns start later.
fn item_at(r: &Row, at: usize) -> rusqlite::Result<Item> {
    let mut i = Item {
        id: r.get(at)?,
        source: r.get(at + 1)?,
        ext: r.get(at + 2)?,
        kind: Kind::from_u8(r.get(at + 3)?),
        title: r.get(at + 4)?,
        open: r.get::<_, String>(at + 5)?,
        place: r.get(at + 6)?,
        author: r.get(at + 7)?,
        people: split(r.get_ref(at + 8)?.as_str()?),
        created: r.get(at + 9)?,
        modified: r.get(at + 10)?,
        added: r.get(at + 11)?,
        mime: r.get(at + 12)?,
        size: r.get::<_, i64>(at + 13)? as u64,
        uses: r.get(at + 14)?,
        used: r.get(at + 15)?,
        opens: r.get(at + 16)?,
        opened: r.get(at + 17)?,
        starred: r.get(at + 18)?,
        pinned: r.get(at + 19)?,
        category: r.get(at + 20)?,
        keywords: split(r.get_ref(at + 21)?.as_str()?),
        summary: r.get(at + 22)?,
        extra: serde_json::from_str::<Map<String, Value>>(r.get_ref(at + 23)?.as_str()?).unwrap_or_default(),
        hash: r.get::<_, i64>(at + 24)?,
        set: r.get(at + 25)?,
    };
    if let Some(folder) = r.get_ref(at + 26)?.as_str_or_null()? {
        let said = |s: &mut String, known: &dyn Fn() -> String| match s.as_str() {
            "" => *s = known(),
            " " => s.clear(),
            _ => {}
        };
        said(&mut i.title, &|| i.ext.clone());
        said(&mut i.place, &|| shown(folder));
        i.ext.insert_str(0, folder);
    }
    match i.open.as_str() {
        "" => i.open = i.ext.clone(),
        " " => i.open.clear(),
        _ => {}
    }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Form, Sizes, pieces};
    use crate::model::Part;

    fn put(s: &Store, src: u16, f: Found) -> PutDone {
        let kind = f.kind.unwrap_or(Kind::File);
        let pieces = pieces(f.parts.clone(), Form::of(kind, &f.mime), Sizes::default());
        let set = s.set_of(&f.collections).unwrap();
        s.put(src, 1, &[Cut { found: f, kind, pieces, learn: vec![], set }]).unwrap().remove(0)
    }
    fn doc(ext: &str, title: &str, texts: &[&str]) -> Found {
        Found { parts: texts.iter().enumerate().map(|(i, t)| Part::at(*t, format!("page {}", i + 1))).collect(), ..Found::new(Kind::Document, ext, title) }
    }

    #[test]
    fn keeps_what_did_not_change() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let src = s.source("files").unwrap();
        assert_eq!(src, s.source("files").unwrap());
        let a = put(&s, src, doc("/a.pdf", "Lease", &["One two three.", "Rent is due.", "The end."]));
        assert_eq!((a.put, a.gone.len()), (Put::New, 0));
        let before = s.chunks_of(a.id, 0, 99).unwrap();
        s.embedded(&before.iter().map(|c| c.id).collect::<Vec<_>>(), true).unwrap();
        s.words_done(&s.to_words(0, 9).unwrap()).unwrap();

        // the same again: nothing to do
        let b = put(&s, src, doc("/a.pdf", "Lease", &["One two three.", "Rent is due.", "The end."]));
        assert_eq!((b.id, b.put, b.gone.len()), (a.id, Put::Same, 0));
        assert_eq!(s.waiting().unwrap(), (3, 0, 0));

        // one page changed, one added in front: only those wait
        let c = put(&s, src, doc("/a.pdf", "Lease", &["One two three.", "Rent is due on the first.", "The end."]));
        assert_eq!((c.put, c.gone.clone()), (Put::Changed, vec![before[1].id]));
        assert_eq!(s.waiting().unwrap(), (3, 1, 1));
        let after = s.chunks_of(a.id, 0, 99).unwrap();
        assert_eq!((after[0].id, after[2].id), (before[0].id, before[2].id));
        assert_eq!(s.to_embed(10, None).unwrap()[0].chunk.text, "Rent is due on the first.");

        // gone from the disk
        let mut seen = Seen::default();
        assert_eq!((s.unseen(src, 1, &seen, &[]).unwrap(), s.unseen(src, 2, &seen, &[]).unwrap()), (vec![], vec![a.id]));
        // it may only be out of reach
        let name = s.item(a.id).unwrap().unwrap().ext;
        assert_eq!([&name[..1], &name.to_uppercase(), "other", &format!("{name}/")].map(|b| s.unseen(src, 2, &seen, &["z".into(), b.into()]).unwrap().len()), [0, 0, 1, 1]);
        [0, a.id, 63, 64, 511, 512, u32::MAX].iter().for_each(|i| seen.add(*i));
        assert!(s.unseen(src, 2, &seen, &[]).unwrap().is_empty() && seen.has(u32::MAX) && [65, 510, 513, u32::MAX - 1].iter().all(|i| !seen.has(*i)));
        assert_eq!(s.remove(&[a.id]).unwrap().len(), 3);
        assert!(s.item(a.id).unwrap().is_none() && s.version(src, "/a.pdf").unwrap().is_none());
        assert!(s.whole(&[s.to_words(0, 9).unwrap()[0].0]).unwrap()[0].1.is_none());
        // its numbers are not given to another
        let d = put(&s, src, doc("/b.pdf", "Lease", &["Another one."]));
        assert!(d.id > a.id && s.chunks_of(d.id, 0, 9).unwrap()[0].id > after[1].id);
    }

    #[test]
    fn a_picture_waits_for_the_words_in_it_and_keeps_them() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let (mail, files) = (s.source("mail").unwrap(), s.source("files").unwrap());
        // a message with a picture, whose words somebody has yet to read, or are known
        let with = |ext: &str, text: &str, known: bool| {
            let media = Media::Kept(format!("{ext}.webp"));
            let to_read = if known { vec![] } else { vec![media.code()] };
            Found { parts: vec![Part::text(text), Part::Picture { media, place: String::new(), words: format!("the picture of {ext}"), page: true }], to_read, ..Found::new(Kind::Mail, ext, "Hello") }
        };
        let picture = |id: u32| s.chunks_of(id, 1, 1).unwrap().remove(0);
        let queue = || s.to_read(9).unwrap().iter().map(|t| t.0).collect::<Vec<_>>();
        let to_look_at = || s.to_embed(9, Some(true)).unwrap().iter().map(|t| t.chunk.id).collect::<Vec<_>>();
        let [a, b, known, file] = [(mail, "a", false), (mail, "b", false), (mail, "c", true), (files, "d", false)].map(|(src, ext, known)| put(&s, src, with(ext, "Look at this.", known)).id);
        let [pa, pb, pk, pf] = [a, b, known, file].map(|i| picture(i).id);
        // nobody reads them: they wait for nothing
        assert_eq!((queue(), to_look_at(), picture(a).page), (vec![], vec![pf, pk, pb, pa], true));
        s.read_pictures("everybody's", Some(files)).unwrap();
        assert_eq!((queue(), s.unread().unwrap(), to_look_at()), (vec![pb, pa], 2, vec![pf, pk]));
        assert_eq!(s.to_read(1).unwrap()[0], (pb, mail, 0, Media::Kept("b.webp".into())));
        let e = put(&s, mail, with("e", "Look at this.", false)).id;
        let pe = picture(e).id;
        assert_eq!(queue(), [pe, pb, pa]);

        // it is found by what it says, with what was known of it, and is learned with that
        s.embedded(&[pa], true).unwrap();
        s.words_done(&s.to_words(0, 99).unwrap()).unwrap();
        assert_eq!(s.pictures_read(&[(pa, Some("Rent is due.".into())), (pb, Some(String::new())), (pe, None)]).unwrap(), [pa]);
        assert_eq!((picture(a).text, picture(b).text), ("the picture of a\nRent is due.".into(), "the picture of b".into()));
        assert_eq!((queue(), s.to_words(0, 99).unwrap().iter().map(|w| w.0).collect::<Vec<_>>()), (vec![], vec![a]));
        assert_eq!((to_look_at().len(), picture(a).page, picture(b).page), (5, true, true));
        // the message comes in again, as it was and with another text: what the picture says stays
        assert_eq!(put(&s, mail, with("a", "Look at this.", false)).put, Put::Same);
        assert_eq!(put(&s, mail, with("a", "Look at that.", false)).put, Put::Changed);
        assert_eq!((picture(a).id, picture(a).text, s.unread().unwrap()), (pa, "the picture of a\nRent is due.".into(), 0));

        // other settings: those nobody has read so far wait again, but no others
        s.read_pictures("not mail's", Some(files)).unwrap();
        assert_eq!(queue(), [pe]);
        drop(s);
        let s = Store::open(&d.path().join("a.db")).unwrap();
        s.read_pictures("not mail's", Some(files)).unwrap();
        assert_eq!(s.unread().unwrap(), 1);
        s.remove(&[e]).unwrap();
        assert_eq!(s.unread().unwrap(), 0);
        put(&s, mail, with("f", "", false));
        assert_eq!(s.unread().unwrap(), 1);
        s.read_pictures("", Some(files)).unwrap();
        put(&s, mail, with("g", "", false));
        assert_eq!((s.unread().unwrap(), s.to_embed(9, Some(true)).unwrap().len()), (0, 6));
    }

    #[test]
    fn a_picture_that_could_not_be_read_is_tried_again() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let mail = s.source("mail").unwrap();
        s.read_pictures("everybody's", None).unwrap();
        let with = |ext: &str| {
            let media = Media::Kept(format!("{ext}.webp"));
            Found { to_read: vec![media.code()], parts: vec![Part::Picture { media, place: String::new(), words: String::new(), page: false }], ..Found::new(Kind::Mail, ext, "Hello") }
        };
        let [a, b, c] = ["a", "b", "c"].map(|ext| put(&s, mail, with(ext)).id);
        let [pa, pb, pc] = [a, b, c].map(|i| s.chunks_of(i, 0, 1).unwrap()[0].id);
        let queue = |now| {
            s.read_again(now).unwrap();
            s.to_read(9).unwrap().iter().map(|t| t.0).collect::<Vec<_>>()
        };
        assert_eq!(queue(0), [pc, pb, pa]);
        // it holds up nothing: neither those behind it, nor being learned by what it shows
        s.read_later(&[pa, pc], 0).unwrap();
        assert_eq!((queue(LATER[0] - 1), s.unread().unwrap()), (vec![pb], 1));
        assert_eq!(s.to_embed(9, Some(true)).unwrap().iter().map(|t| t.chunk.id).collect::<Vec<_>>(), [pc, pa]);
        s.embedded(&[pa], true).unwrap();
        s.pictures_read(&[(pb, Some(String::new()))]).unwrap();
        assert_eq!(queue(LATER[0]), [pc, pa]);
        // read at last, it is found by its words, and learned again with them
        assert_eq!(s.pictures_read(&[(pa, Some("Rent is due.".into()))]).unwrap(), [pa]);
        assert_eq!((s.chunks_of(a, 0, 1).unwrap()[0].text.as_str(), queue(LATER[0])), ("Rent is due.", vec![pc]));
        // the other never can be: each time it waits longer, over a new start too, and then it is left
        let mut at = LATER[0];
        for wait in &LATER[1..] {
            s.read_later(&[pc], at).unwrap();
            let again = Store::open(&d.path().join("a.db")).unwrap();
            again.read_again(at + wait - 1).unwrap();
            assert!(again.to_read(9).unwrap().is_empty());
            at += wait;
            assert_eq!(queue(at), [pc]);
        }
        s.read_later(&[pc], at).unwrap();
        assert_eq!(queue(Millis::MAX - 1), [0; 0]);
        // it does not count as read: with other settings it has its turn like all that nobody has read
        s.read_pictures("not mail's", None).unwrap();
        assert_eq!(queue(at), [pc]);
        s.read_later(&[pc], at).unwrap();
        assert_eq!(queue(at + LATER[0]), [pc]);
        // one that is gone meanwhile is not looked for
        s.read_later(&[pc], at).unwrap();
        s.remove(&[c]).unwrap();
        assert_eq!((queue(at + LATER[2]), s.unread().unwrap()), (vec![], 0));
    }

    #[test]
    fn moments_of_a_film_are_learned_again_only_when_the_film_changed() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let src = s.source("files").unwrap();
        let film = |version: &str, modified: i64, moments: &[u32]| Found {
            version: version.into(),
            modified: Some(modified),
            parts: moments.iter().map(|at| Part::Picture { media: Media::Moment("/a: b.mov".into(), *at), place: format!("at 0:{:02}", at / 1000), words: String::new(), page: false }).collect(),
            ..Found::new(Kind::Video, "/a: b.mov", "Harbour")
        };
        let a = put(&s, src, film("1", 5, &[0, 7000, 21_040]));
        let all = s.chunks_of(a.id, 0, 9).unwrap();
        assert_eq!(all[2].media, Some(Media::Moment("/a: b.mov".into(), 21_040)));
        assert_eq!(s.media_of(a.id).unwrap(), Some(Media::Moment("/a: b.mov".into(), 0)));
        s.embedded(&all.iter().map(|c| c.id).collect::<Vec<_>>(), true).unwrap();

        // read again with another setting: one moment more, and only that one waits
        let b = put(&s, src, film("2", 5, &[0, 7000, 14_000, 21_040]));
        assert_eq!((b.put, b.gone.len()), (Put::Changed, 0));
        assert_eq!(s.to_embed(9, None).unwrap().iter().map(|t| t.chunk.media.clone()).collect::<Vec<_>>(), [Some(Media::Moment("/a: b.mov".into(), 14_000))]);
        // cut anew: the same times show something else
        assert_eq!(put(&s, src, film("3", 6, &[0, 7000])).gone.len(), 4);
        assert_eq!(s.to_embed(9, None).unwrap().len(), 2);
    }

    #[test]
    fn learned_dictionaries_shrink_the_file_and_all_is_still_read() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.db");
        let s = Store::open(&file).unwrap();
        let src = s.source("mail").unwrap();
        let text = |i: usize| format!("Dear Mr. Moreau, order {i} of {} tiles left our workshop in Porto today and will reach you within {} days. Your invoice is attached. Best wishes, the Azulejos Prata team", i % 77, i % 9 + 1);
        for i in 0..1500 {
            put(&s, src, doc(&format!("m{i}"), "Order", &[&text(i)]));
        }
        let size = |s: &Store| s.reading(|c| Ok(c.query_row("SELECT sum(length(text)) FROM chunks", [], |r| r.get::<_, i64>(0))?)).unwrap();
        let before = size(&s);
        let whole = || { s.compact().unwrap(); std::fs::metadata(&file).unwrap().len() };
        let whole_before = whole();
        assert!(!s.learn(3000, 10).unwrap() && s.learn(1500, 10).unwrap() && !s.learn(1500, 2).unwrap());
        // half way it is told to stop, and goes on later
        let left = std::sync::atomic::AtomicI32::new(1);
        s.repack(&|| left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) > 0).unwrap();
        let half = size(&s);
        assert_eq!(s.get("packed").unwrap().unwrap(), "2 1200");
        s.repack(&|| true).unwrap();
        assert!(size(&s) < half && size(&s) * 2 < before, "{before} to {half} to {}", size(&s));
        assert!(whole() * 5 < whole_before * 4, "{whole_before} to {}", whole());
        assert!(!s.learn(0, 1).unwrap(), "the same texts teach nothing new");
        drop(s);
        let s = Store::open(&file).unwrap();
        for i in [0usize, 700, 1499] {
            let id = s.version(src, &format!("m{i}")).unwrap().unwrap().0;
            assert_eq!(s.chunks_of(id, 0, 9).unwrap()[0].text, text(i));
            assert_eq!(s.item(id).unwrap().unwrap().ext, format!("m{i}"));
        }
        s.compact().unwrap();
    }

    #[test]
    fn what_a_page_says_for_programs_is_kept_beside_it_and_goes_with_it() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let src = s.source("web:shop").unwrap();
        let of = |price: Option<u32>, version: &str| Found { details: price.map(|p| serde_json::json!({"@type": "Product", "offers": {"price": p}})).into_iter().collect(), version: version.into(), ..doc("https://shop.example/kettle", "Kettle", &["It boils a litre in two minutes."]) };
        let id = put(&s, src, of(Some(49), "1")).id;
        assert_eq!(s.details(id).unwrap()[0]["offers"]["price"], 49);
        // another price, while its text is as it was
        assert_eq!((put(&s, src, of(Some(39), "2")).id, s.details(id).unwrap()[0]["offers"]["price"].clone()), (id, 39.into()));
        put(&s, src, of(None, "3"));
        assert!(s.details(id).unwrap().is_empty());
        put(&s, src, of(Some(39), "4"));
        s.remove(&[id]).unwrap();
        assert!(s.details(id).unwrap().is_empty());
    }

    #[test]
    fn says_what_opens_an_item() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let src = s.source("plants").unwrap();
        for open in ["/a.md", "https://plants.example/7", ""] {
            let id = put(&s, src, Found { open: open.into(), ..doc("/a.md", "Fern", &["Water it twice a week."]) }).id;
            assert_eq!(s.item(id).unwrap().unwrap().open, open);
        }
    }

    /// The names of files as the forms before 3 kept them. Where a place was left out, it is lost.
    const WHOLE_NAMES: &str = "UPDATE items SET ext = f.path || ext, title = CASE title WHEN '' THEN ext WHEN ' ' THEN '' ELSE title END, place = trim(place) FROM folders f WHERE f.id = folder; ALTER TABLE items DROP COLUMN folder; DROP TABLE folders;";

    #[test]
    fn a_folder_is_named_once_for_all_that_lie_in_it() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.db");
        let s = Store::open(&file).unwrap();
        let (files, web) = (s.source("files").unwrap(), s.source("web:docs").unwrap());
        let ferry = crate::config::home().join("Code").join("ferry").to_string_lossy().into_owned();
        let place = shown(&ferry);
        let of = |ext: &str, title: &str, place: &str| Found { place: place.into(), open: ext.into(), ..doc(ext, title, &["Water it."]) };
        let sign = std::path::MAIN_SEPARATOR;
        let at = |name: &str| format!("{ferry}{sign}{name}");
        let page = "https://docs.example.com/guide/a.md";
        let all = [of(&at("a.md"), "a.md", &place), of(&at("b.pdf"), "The lease", &place), of(&at("c.md"), "", ""), of("m1", "Hello", ""), of(page, "a.md", "docs.example.com")];
        let kept: Vec<u32> = all.iter().map(|f| put(&s, if f.ext == page { web } else { files }, f.clone()).id).collect();
        let row = |s: &Store, id: u32| s.write.lock().query_row("SELECT ext, title, place, folder FROM items WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<u32>>(3)?))).unwrap();
        let rows = |s: &Store| kept.iter().map(|i| row(s, *i)).collect::<Vec<_>>();
        let lean = [("a.md", "", "", Some(1)), ("b.pdf", "The lease", "", Some(1)), ("c.md", " ", " ", Some(1)), ("m1", "Hello", "", None), (page, "a.md", "docs.example.com", None)].map(|(a, b, c, f)| (a.to_string(), b.to_string(), c.to_string(), f));
        assert_eq!(rows(&s), lean);
        // read again, all is as it was handed in
        let same = |s: &Store| s.items(&kept).unwrap().iter().zip(&all).for_each(|(i, f)| assert_eq!((&i.ext, &i.title, &i.place, &i.open), (&f.ext, &f.title, &f.place, &f.open)));
        same(&s);
        assert!(s.to_embed(9, None).unwrap().iter().any(|t| t.item.ext == at("b.pdf")));
        assert_eq!(s.read_times(files).unwrap().into_keys().collect::<std::collections::BTreeSet<_>>(), all[..4].iter().map(|f| f.ext.clone()).collect());
        assert_eq!(s.unseen(files, 2, &Seen::default(), &[at("")]).unwrap(), [kept[3]]);
        // it is called something else, and then again as before
        put(&s, files, of(&at("a.md"), "Ferns", "elsewhere"));
        assert_eq!((row(&s, kept[0]).1.as_str(), row(&s, kept[0]).2.as_str()), ("Ferns", "elsewhere"));
        put(&s, files, all[0].clone());
        assert_eq!(rows(&s), lean);

        // an index of before is made so bit by bit, and can be read all the time
        s.write.lock().execute_batch(&format!("UPDATE items SET place = '{place}' WHERE place = '' AND folder = 1; {WHOLE_NAMES} DROP TRIGGER item_came; DROP TRIGGER item_went; DROP TRIGGER item_changed; DROP TRIGGER item_other; DROP INDEX items_within; ALTER TABLE items DROP COLUMN within; PRAGMA user_version = 1;")).unwrap();
        drop(s);
        let s = Store::open(&file).unwrap();
        assert_eq!((row(&s, kept[0]).0, row(&s, kept[0]).3), (at("a.md"), None));
        same(&s);
        assert!(s.go_on(Duration::from_secs(60)).unwrap() > 0);
        assert_eq!(rows(&s), lean);
        same(&s);

        // folders that are gone are cleared away when they are many
        let named = |s: &Store| s.write.lock().query_row("SELECT count(*) FROM folders", [], |r| r.get::<_, u32>(0)).unwrap();
        let many: Vec<u32> = (0..1200).map(|i| put(&s, files, of(&at(&format!("{i}{sign}x.md")), "x.md", "")).id).collect();
        s.remove(&many[..1100]).unwrap();
        s.compact().unwrap();
        assert_eq!(named(&s), 101);
        s.remove(&many).unwrap();
        s.compact().unwrap();
        assert_eq!(named(&s), 101, "too few to go through everything for");
        same(&s);
    }

    #[test]
    fn counts_and_notes_what_changes_by_itself() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.db");
        let s = Store::open(&file).unwrap();
        let (src, other) = (s.source("files").unwrap(), s.source("mail").unwrap());
        let a = put(&s, src, doc("/a.md", "Fern", &["Water it twice a week.", "It likes the shade."]));
        let b = put(&s, other, doc("/b.md", "Ivy", &["It climbs."]));
        assert_eq!((s.waiting().unwrap(), s.to_facts(-1, 9).unwrap()), ((3, 3, 2), vec![a.id, b.id]));
        let ids = |todo: Vec<Todo>| todo.into_iter().map(|t| t.chunk.id).collect::<Vec<_>>();
        let all = ids(s.to_embed(9, None).unwrap());
        assert_eq!(s.embedded(&all[..2], true).unwrap(), Vec::<u64>::new());
        s.embedded(&all[2..], false).unwrap();
        s.words_done(&s.to_words(0, 9).unwrap()).unwrap();
        assert_eq!(s.waiting().unwrap(), (3, 0, 0));
        let noted = |s: &Store| s.to_vectors(0, 9).unwrap().into_iter().collect::<std::collections::BTreeMap<u64, bool>>();
        assert_eq!(noted(&s), [(all[0], false), (all[1], false), (all[2], true)].into());
        s.written(true).unwrap();
        assert!(noted(&s).is_empty() && s.to_facts(-1, 9).unwrap().is_empty());
        // said to be of another kind: it is counted there
        let c = put(&s, src, Found { kind: Some(Kind::Note), ..doc("/a.md", "Fern", &["Water it once a week.", "It likes the shade."]) });
        assert_eq!((c.id, s.counts().unwrap()), (a.id, vec![("files".into(), Kind::Note, 1), ("mail".into(), Kind::Document, 1)]));
        assert_eq!((s.waiting().unwrap(), s.to_facts(-1, 9).unwrap()), ((3, 2, 1), vec![a.id]));
        assert!(noted(&s).values().all(|gone| *gone));
        // all of it once more, also when it was stopped half way
        let long = Duration::from_secs(60);
        s.embed_again().unwrap();
        assert_eq!((s.go_on(long).unwrap(), s.waiting().unwrap()), (1, (3, 3, 1)));
        s.words_again().unwrap();
        assert_eq!((s.go_on(Duration::ZERO).unwrap(), s.waiting().unwrap()), (0, (3, 3, 3)));
        s.remove(&[b.id]).unwrap();
        assert_eq!((s.tally().unwrap(), s.waiting().unwrap().0), (vec![(src, Kind::Note as u8, 0, 1)], 2));
        drop(s);
        let s = Store::open(&file).unwrap();
        assert_eq!((s.go_on(long).unwrap(), s.go_on(long).unwrap(), s.to_words(0, 9).unwrap()), (1, 0, vec![(a.id, 2), (b.id, 1)]));

        // a file of before, which knew nothing of collections
        const NO_SETS_YET: &str = "DROP TRIGGER item_came; DROP TRIGGER item_went; DROP TRIGGER item_changed; DROP TRIGGER item_other; DROP INDEX items_within; ALTER TABLE items DROP COLUMN within; DROP TABLE sets; DROP TABLE tally;";
        s.write.lock().execute_batch(&format!("{NO_SETS_YET} {WHOLE_NAMES} CREATE TABLE tally (src INTEGER NOT NULL, kind INTEGER NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (src, kind)) WITHOUT ROWID; INSERT INTO tally SELECT src, kind, count(*) FROM items GROUP BY 1, 2; PRAGMA user_version = 2;")).unwrap();
        drop(s);
        assert!(older(&file));
        let s = Store::open(&file).unwrap();
        assert_eq!((s.tally().unwrap(), s.waiting().unwrap().0, s.brief(a.id).unwrap().set), (vec![(src, Kind::Note as u8, 0, 1)], 2, 0));
        // and one of before that, which did not count
        s.write.lock().execute_batch(&format!("{NO_SETS_YET} {WHOLE_NAMES} DROP TRIGGER passage_came; DROP TRIGGER passage_learned; DROP TABLE totals; PRAGMA user_version = 1;")).unwrap();
        s.write.lock().execute("INSERT INTO items (key, src, ext, kind, title, open, place, author, people, added, version, hash, mime, size, uses, starred, extra) SELECT 1, src, 'x', 3, title, open, place, author, people, added, version, hash, mime, size, uses, starred, extra FROM items", []).unwrap();
        s.write.lock().execute("UPDATE chunks SET state = 1 WHERE ord = 0", []).unwrap();
        drop(s);
        assert!(older(&file) && !older(&file.with_extension("none")));
        let s = Store::open(&file).unwrap();
        assert!(!older(&file));
        assert_eq!((s.tally().unwrap(), s.waiting().unwrap()), (vec![(src, 3, 0, 1), (src, Kind::Note as u8, 0, 1)], (2, 1, 2)));
        put(&s, src, doc("/c.md", "Moss", &["It is green."]));
        assert_eq!(s.waiting().unwrap(), (3, 2, 3));
    }

    #[test]
    fn knows_the_collections_of_each_item() {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.db");
        let s = Store::open(&file).unwrap();
        let (src, mail) = (s.source("files").unwrap(), s.source("mail").unwrap());
        let of = |ext: &str, collections: &[&str]| Found { collections: collections.iter().map(|c| c.to_string()).collect(), ..doc(ext, "Fern", &["Water it twice a week."]) };
        let a = put(&s, src, of("/a.md", &["plants", "garden"])).id;
        let b = put(&s, src, of("/b.md", &["garden"])).id;
        let c = put(&s, mail, of("/c.md", &[])).id;
        let both = s.set_of(&["garden".into(), "plants".into(), "garden".into()]).unwrap();
        assert_eq!((s.brief(a).unwrap().set, s.item(a).unwrap().unwrap().set, s.brief(c).unwrap().set), (both, both, 0));
        assert_eq!(s.version(src, "/a.md").unwrap().unwrap().2, both);
        let garden = s.set_of(&["garden".into()]).unwrap();
        assert_eq!(s.tally().unwrap(), [(src, 1, both, 1), (src, 1, garden, 1), (mail, 1, 0, 1)]);
        let mut all = s.items_in(&[both, garden], &[mail]).unwrap();
        all.sort_unstable();
        assert_eq!((all, s.items_in(&[0], &[]).unwrap()), (vec![a, b, c], vec![]));
        // in others than before: noted, counted, and nothing else to do for it
        s.written(false).unwrap();
        s.words_done(&s.to_words(0, 9).unwrap()).unwrap();
        assert_eq!((s.moved(&[(a, garden), (b, garden)]).unwrap(), s.to_facts(-1, 9).unwrap(), s.waiting().unwrap().2), (vec![a], vec![a], 0));
        assert_eq!(s.tally().unwrap(), [(src, 1, garden, 2), (mail, 1, 0, 1)]);
        s.moved(&[(a, both)]).unwrap();
        // one is no more: the others of a set stay, and so it is when it is opened again
        s.empty_collection("garden").unwrap();
        let after = |s: &Store| [a, b, c].map(|i| s.sets()[s.brief(i).unwrap().set as usize].to_vec());
        assert_eq!(after(&s), [vec!["plants".to_string()], vec![], vec![]]);
        drop(s);
        let s = Store::open(&file).unwrap();
        assert_eq!((after(&s), s.set_of(&["plants".into()]).unwrap()), ([vec!["plants".to_string()], vec![], vec![]], both));
    }

    #[test]
    fn remembers_use_and_picks() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::open(&d.path().join("a.db")).unwrap();
        let src = s.source("files").unwrap();
        let a = put(&s, src, doc("/a.pdf", "Tile quote", &["tiles"]));
        s.opened(a.id, "tile quote").unwrap();
        s.opened(a.id, "tile quote").unwrap();
        assert_eq!(s.picks("tile").unwrap()[0], ("tile quote".to_string(), a.id, 2, s.picks("tile").unwrap()[0].3));
        assert_eq!(s.picks("tile quote pdf").unwrap().len(), 1);
        assert!(s.picks("quote").unwrap().is_empty());
        assert_eq!(s.asked("ti", 5).unwrap(), ["tile quote"]);
        s.pin(a.id, true).unwrap();
        let b = s.brief(a.id).unwrap();
        assert_eq!((b.live(), b.opens, b.flags & PINNED), (true, 2, PINNED));
        s.each_brief(&mut |i, is| assert_eq!((i, is), (a.id, b))).unwrap();
        assert_eq!(s.set_uses(src, &[("/a.pdf".into(), 9, Some(5))]).unwrap(), [a.id]);
        assert!(s.set_uses(src, &[("/a.pdf".into(), 9, Some(5))]).unwrap().is_empty());
        // a label by the user stays
        let was = s.item(a.id).unwrap().unwrap().hash;
        s.label(a.id, 0, 3, "Home", &["tiles".into()], "").unwrap();
        s.label(a.id, was, 1, "Money", &[], "").unwrap();
        assert_eq!(s.item(a.id).unwrap().unwrap().category, "Home");
        // nor are labels kept that were thought out for another text
        let b = put(&s, src, doc("/b.pdf", "Letter", &["A text that is long enough to be told from another one."]));
        s.label(b.id, 1, 2, "Money", &[], "").unwrap();
        assert_eq!(s.item(b.id).unwrap().unwrap().category, "");
        s.label(b.id, s.item(b.id).unwrap().unwrap().hash, 2, "Money", &[], "").unwrap();
        assert_eq!(s.item(b.id).unwrap().unwrap().category, "Money");
    }
}
