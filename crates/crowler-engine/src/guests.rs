//! Other apps on this computer that search with Crowler. Each is a guest: it has a key of its own and an index of its
//! own, so it never sees the user's things, and its things are not among the user's results. What it hands in is a
//! copy. When that is lost, the app is told to begin again.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use anyhow::{Result, ensure};
use crowler_core::config::{Config, Indexing, Look, Meaning, Ranking};
use crowler_core::index::{Index, of_an_app, room};
use crowler_core::{Millis, now, said};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::background;
use crate::pictures::Thumbs;
use crate::{same, secret, write_private};

const MINUTE: Millis = 60_000;
/// An index nobody asks for so long is closed, and its memory given back.
const REST: Millis = 10 * MINUTE;
/// An app that has not come for so long may be gone from this computer. It is forgotten, with all it handed in.
const FORGET: Millis = 90 * 24 * 60 * MINUTE;
const MOST: usize = 200;
const BOOK: &str = "apps.json";

/// What an app asks for, when it connects or later.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    /// How its results are ordered, as in the settings, where that differs from what is usual for apps.
    pub ranking: Value,
    /// Its texts must not leave this computer. While the model is on a server, they are found by their words alone.
    pub local: bool,
}

/// An app, as it is kept in the list.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct App {
    id: String,
    name: String,
    on: bool,
    /// What it shows with each request. Empty: it has to connect first.
    key: String,
    /// The folder of its index.
    folder: String,
    added: Millis,
    used: Millis,
    items: usize,
    #[serde(flatten)]
    wishes: Wishes,
}

/// What vectors are made with now.
#[derive(Clone)]
pub struct Model {
    /// The name they are kept under.
    pub name: String,
    /// How many numbers they have.
    pub dims: usize,
    /// Whether the texts stay on this computer for it.
    pub here: bool,
}
impl Model {
    fn suits(&self, w: &Wishes) -> bool {
        self.here || !w.local
    }
}

/// An app's index while it is open.
pub struct Guest {
    pub id: String,
    pub ix: Index,
    pub thumbs: Thumbs,
    asked: AtomicI64,
    /// When words were last written. 0: that memory was given back.
    wrote: AtomicI64,
    /// When that did not work the last time.
    failed: AtomicI64,
    writing: Mutex<()>,
}

impl Guest {
    /// Puts what came in into the word index and takes out what is gone: a search that begins now knows of it.
    pub fn settle(&self) -> Result<()> {
        while self.write_words()? {}
        Ok(())
    }
    /// Some of that, for a few seconds at most. Says whether there was any.
    fn write_words(&self) -> Result<bool> {
        let _alone = self.writing.lock();
        let some = self.ix.write_words(2000)? > 0;
        if some {
            self.wrote.store(now(), Ordering::Relaxed);
        }
        Ok(some)
    }
    /// The same when nobody is there to be told why it does not work: it is tried again after a while.
    fn write_words_or_say(&self) -> bool {
        now() - self.failed.load(Ordering::Relaxed) > REST
            && self.write_words().unwrap_or_else(|err| {
                tracing::warn!("the words of {} cannot be written: {}", self.id, said(&err));
                self.failed.store(now(), Ordering::Relaxed);
                false
            })
    }
    /// Whether something is still to be learned, or its words are to be written again.
    fn learning(&self) -> bool {
        self.ix.store.waiting().is_ok_and(|w| w.2 > 0 || w.1 > 0 && self.ix.vectors().is_some())
    }
}

/// The app is not known here, or what it handed in is lost.
#[derive(Debug)]
pub struct Unknown;
impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Crowler does not know this app, or no longer has what it handed in. Connect again and hand it in anew.")
    }
}
impl std::error::Error for Unknown {}

#[derive(Default)]
struct Book {
    apps: Vec<App>,
    open: BTreeMap<String, Arc<Guest>>,
    changed: bool,
    /// The user's settings.
    config: Config,
    /// Once it is known.
    model: Option<Model>,
}
impl Book {
    /// An app's index learns with the model there is, or with none when that does not suit the app.
    fn set_model(&self, ix: &Index, w: &Wishes) -> Result<()> {
        match self.model.as_ref().filter(|m| m.suits(w)) {
            Some(m) => ix.set_model(&m.name, m.dims),
            None => {
                ix.no_model();
                Ok(())
            }
        }
    }
}

pub struct Guests {
    dir: PathBuf,
    book: Mutex<Book>,
}

/// The settings an app's index works by: the user's for how things are read and learned. In what order results come is
/// the app's own matter, and as long as it says nothing, only how well they fit counts.
fn settings(of: &Config, ranking: &Value) -> Result<Config> {
    let c = Config {
        // an app chooses by itself what it hands in, and says of each thing whether its words are enough
        indexing: Indexing { learn: Default::default(), ..of.indexing.clone() },
        meaning: Meaning { about: of_an_app(), ..of.meaning.clone() },
        ranking: Ranking { fresh: 0.0, variety: 0.0, people: 0.0, ..Default::default() },
        look: Look { start_with: "recent".into(), ..Default::default() },
        ..Default::default()
    };
    if ranking.is_null() { Ok(c) } else { c.patched(&json!({"ranking": ranking})) }
}

impl Guests {
    pub fn new(dir: PathBuf, config: Config) -> Guests {
        // a list that cannot be read is begun anew, and the apps connect again
        let apps = std::fs::read(dir.join(BOOK)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Guests { dir, book: Mutex::new(Book { apps, config, ..Default::default() }) }
    }

    fn keep(&self, b: &mut Book) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let new = self.dir.join(format!("{BOOK}.new"));
        write_private(&new, &serde_json::to_string_pretty(&b.apps)?)?;
        std::fs::rename(new, self.dir.join(BOOK))?;
        b.changed = false;
        Ok(())
    }
    /// Takes away what an app handed in, and its key. Some systems keep a file that is in use: `tidy` gets the rest.
    fn empty(&self, b: &mut Book, i: usize) {
        let a = &mut b.apps[i];
        a.key.clear();
        a.items = 0;
        b.open.remove(&a.id);
        if !a.folder.is_empty() {
            _ = std::fs::remove_dir_all(self.dir.join(std::mem::take(&mut a.folder)));
        }
    }

    /// Whether an app may call itself this. The id is also part of a folder's name.
    pub fn good_id(id: &str) -> bool {
        (1..=60).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.".contains(&c)) && id.as_bytes()[0].is_ascii_alphanumeric()
    }
    /// Whether results can be ordered this way.
    pub fn good_ranking(ranking: &Value) -> bool {
        settings(&Config::default(), ranking).is_ok()
    }

    /// Lets an app in and gives it a key; none when the user has switched it off. It begins with nothing, also when an
    /// app with this id was here before: without that one's key it may be another, which must not see its things.
    pub fn connect(&self, id: &str, name: &str, wishes: Wishes) -> Result<Option<String>> {
        let (key, t) = (secret()?, now());
        let b = &mut *self.book.lock();
        let i = match b.apps.iter().position(|a| a.id == id) {
            Some(i) if !b.apps[i].on => return Ok(None),
            Some(i) => i,
            None => {
                ensure!(b.apps.len() < MOST, "Too many apps use Crowler already.");
                b.apps.push(App { id: id.into(), on: true, added: t, ..Default::default() });
                b.apps.len() - 1
            }
        };
        self.empty(b, i);
        let folder = format!("{id}-{}", &secret()?[..8]);
        std::fs::create_dir_all(self.dir.join(&folder))?;
        let a = &mut b.apps[i];
        (a.name, a.key, a.folder, a.used, a.wishes) = (name.into(), key.clone(), folder, t, wishes);
        self.keep(b)?;
        Ok(Some(key))
    }
    /// What an app that is let in already says of itself now.
    pub fn change(&self, id: &str, name: &str, wishes: Wishes) -> Result<()> {
        let b = &mut *self.book.lock();
        let a = b.apps.iter_mut().find(|a| a.id == id).ok_or(Unknown)?;
        a.name = name.into();
        let before = std::mem::replace(&mut a.wishes, wishes.clone());
        if let Some(g) = b.open.get(id) {
            g.ix.set_config(settings(&b.config, &wishes.ranking)?)?;
            if before.local != wishes.local {
                b.set_model(&g.ix, &wishes)?;
            }
        }
        self.keep(b)
    }

    /// The app with this key.
    pub fn whose(&self, key: &str) -> Option<Arc<str>> {
        let b = &mut *self.book.lock();
        let a = b.apps.iter_mut().find(|a| a.on && same(&a.key, key))?;
        let before = std::mem::replace(&mut a.used, now());
        b.changed |= a.used - before > 60 * MINUTE;
        Some(a.id.as_str().into())
    }

    /// An app's index, opened when it is not.
    pub fn get(&self, id: &str) -> Result<Arc<Guest>> {
        let (g, new) = self.opened(id)?;
        if new {
            // after an update its words may have to be written again: mostly that is done before anybody asks
            g.write_words_or_say();
        }
        Ok(g)
    }
    fn opened(&self, id: &str) -> Result<(Arc<Guest>, bool)> {
        let b = &mut *self.book.lock();
        if let Some(g) = b.open.get(id) {
            g.asked.store(now(), Ordering::Relaxed);
            return Ok((g.clone(), false));
        }
        let i = b.apps.iter().position(|a| a.id == id && a.on && !a.key.is_empty()).ok_or(Unknown)?;
        let dir = self.dir.join(&b.apps[i].folder);
        let there = dir.is_dir();
        let ix = Index::open_of_app(&dir.join("index"), settings(&b.config, &b.apps[i].wishes.ranking)?)?;
        if ix.anew() || !there || b.apps[i].items > 0 && ix.items() == 0 {
            drop(ix);
            self.empty(b, i);
            self.keep(b)?;
            return Err(Unknown.into());
        }
        b.set_model(&ix, &b.apps[i].wishes)?;
        let g = Arc::new(Guest { id: id.into(), ix, thumbs: Thumbs::new(dir.join("small pictures")), asked: AtomicI64::new(now()), wrote: AtomicI64::new(0), failed: AtomicI64::new(0), writing: Mutex::new(()) });
        b.open.insert(id.into(), g.clone());
        Ok((g, true))
    }
    /// Those that are open now.
    pub fn open(&self) -> Vec<Arc<Guest>> {
        self.book.lock().open.values().cloned().collect()
    }
    /// Those that are let in.
    fn ids(&self) -> Vec<String> {
        self.book.lock().apps.iter().filter(|a| a.on && !a.key.is_empty()).map(|a| a.id.clone()).collect()
    }

    /// Lets an app in, or no longer. What it handed in goes then.
    pub fn switch(&self, id: &str, on: bool) -> Result<bool> {
        let b = &mut *self.book.lock();
        let Some(i) = b.apps.iter().position(|a| a.id == id) else { return Ok(false) };
        b.apps[i].on = on;
        if !on {
            self.empty(b, i);
        }
        self.keep(b).map(|()| true)
    }
    pub fn forget(&self, id: &str) -> Result<bool> {
        let b = &mut *self.book.lock();
        let Some(i) = b.apps.iter().position(|a| a.id == id) else { return Ok(false) };
        self.empty(b, i);
        b.apps.remove(i);
        self.keep(b).map(|()| true)
    }

    /// For the settings window.
    pub fn list(&self) -> Vec<Value> {
        let b = self.book.lock();
        let one = |a: &App| {
            let (g, size) = (b.open.get(&a.id), if a.folder.is_empty() { 0 } else { room(&self.dir.join(&a.folder)) });
            json!({"id": a.id, "name": a.name, "on": a.on, "added": a.added, "used": a.used, "items": g.map_or(a.items, |g| g.ix.items()), "learning": g.is_some_and(|g| g.learning()), "size": size})
        };
        b.apps.iter().map(one).collect()
    }

    /// The user changed the settings.
    pub fn set_config(&self, new: &Config) -> Result<()> {
        let b = &mut *self.book.lock();
        b.config = new.clone();
        for a in &b.apps {
            if let Some(g) = b.open.get(&a.id) {
                g.ix.set_config(settings(new, &a.wishes.ranking)?)?;
            }
        }
        Ok(())
    }
    /// From here on vectors are made by this model; by none while it is not known.
    pub fn set_model(&self, model: Option<Model>) -> Result<()> {
        let b = &mut *self.book.lock();
        b.model = model;
        for a in &b.apps {
            if let Some(g) = b.open.get(&a.id) {
                b.set_model(&g.ix, &a.wishes)?;
            }
        }
        Ok(())
    }
    /// The model there is now, and whether an app's texts may be given to it (the user's may).
    pub fn model(&self, app: Option<&str>) -> Option<(Model, bool)> {
        let b = self.book.lock();
        let m = b.model.clone()?;
        let suits = b.apps.iter().filter(|a| Some(a.id.as_str()) == app).all(|a| m.suits(&a.wishes));
        Some((m, suits))
    }

    /// Opens all of them, to go on with what was still to be learned when Crowler ended.
    pub fn go_on(&self) {
        for id in self.ids() {
            _ = self.get(&id);
        }
    }
    /// Goes on with words that have to be written again: what an app hands in is written at once. Says whether there
    /// were any.
    pub fn write_words(&self) -> bool {
        self.open().iter().fold(false, |any, g| g.write_words_or_say() | any)
    }

    /// Every few seconds: gives back memory, and lets go of what is damaged.
    pub fn look_after(&self, t: Millis) -> Result<()> {
        for g in self.open() {
            if g.ix.damaged() {
                tracing::error!("What {} handed in is damaged.", g.id);
                let b = &mut *self.book.lock();
                if let Some(i) = b.apps.iter().position(|a| a.id == g.id) {
                    self.empty(b, i);
                    b.changed = true;
                }
                continue;
            }
            g.ix.learn_soon()?;
            let wrote = g.wrote.load(Ordering::Relaxed);
            if wrote > 0 && t - wrote > MINUTE / 2 {
                g.wrote.store(0, Ordering::Relaxed);
                g.ix.rest()?;
            }
        }
        let b = &mut *self.book.lock();
        for a in &mut b.apps {
            let n = b.open.get(&a.id).map_or(a.items, |g| g.ix.items());
            b.changed |= n != std::mem::replace(&mut a.items, n);
        }
        // whoever holds on to one is still at work with it
        b.open.retain(|_, g| t - g.asked.load(Ordering::Relaxed) < REST || Arc::strong_count(g) > 1 || g.learning());
        if b.changed { self.keep(b) } else { Ok(()) }
    }

    /// Now and then: wins back room, also that of apps that are gone.
    pub fn tidy(&self, t: Millis, go_on: &(dyn Fn() -> bool + Sync)) -> Result<()> {
        let old: Vec<String> = self.book.lock().apps.iter().filter(|a| t - a.used > FORGET).map(|a| a.id.clone()).collect();
        for id in old {
            self.forget(&id)?;
        }
        let folders: HashSet<String> = self.book.lock().apps.iter().map(|a| a.folder.clone()).collect();
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if f.path().is_dir() && !f.file_name().to_str().is_some_and(|n| folders.contains(n)) {
                _ = std::fs::remove_dir_all(f.path());
            }
        }
        for id in self.ids() {
            if !go_on() {
                break;
            }
            let done = self.get(&id).and_then(|g| background::tidy_one(&g.ix, &g.thumbs, go_on));
            if let Err(err) = done {
                tracing::warn!("tidying the things of {id} did not work: {}", said(&err));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::index::Request;
    use crowler_core::{Found, Kind, Part};

    fn put(g: &Guest, ext: &str, text: &str) {
        let src = g.ix.source("all", "All").unwrap();
        g.ix.put(src, 1, Found { parts: vec![Part::text(text)], ..Found::new(Kind::Note, ext, ext) }).unwrap();
        g.settle().unwrap();
    }
    fn folders(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().is_dir()).count()
    }

    #[test]
    fn closes_what_rests_and_forgets_who_is_gone() {
        let d = tempfile::tempdir().unwrap();
        let all = Guests::new(d.path().into(), Config::default());
        let key = all.connect("plants", "Plants", Wishes::default()).unwrap().unwrap();
        all.connect("stamps", "Stamps", Wishes::default()).unwrap();
        assert_eq!(all.whose(&key).as_deref(), Some("plants"));
        put(&all.get("plants").unwrap(), "fern", "Water it twice a week.");
        all.look_after(now()).unwrap();
        assert_eq!(all.open().len(), 1);

        // nobody asks for a while, but somebody still holds on to it
        let g = all.get("plants").unwrap();
        all.look_after(now() + REST + 1).unwrap();
        assert_eq!(all.open().len(), 1);
        drop(g);
        all.look_after(now() + REST + 1).unwrap();
        assert!(all.open().is_empty() && all.list()[0]["items"] == 1);
        // while something is to be learned, it stays open
        all.set_model(Some(Model { name: "test".into(), dims: 64, here: true })).unwrap();
        all.go_on();
        all.look_after(now() + REST + 1).unwrap();
        assert_eq!(all.open().iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["plants"]);
        all.set_model(None).unwrap();

        // a folder nobody knows goes, and after some months an app that did not come again
        std::fs::create_dir(d.path().join("plants-0")).unwrap();
        all.tidy(now(), &|| true).unwrap();
        assert_eq!((folders(d.path()), all.list().len()), (2, 2));
        all.tidy(now() + FORGET + 1, &|| true).unwrap();
        assert!(folders(d.path()) == 0 && all.list().is_empty() && all.whose(&key).is_none());
    }

    #[test]
    fn words_are_written_again_after_an_update() {
        let d = tempfile::tempdir().unwrap();
        let begin = || Guests::new(d.path().into(), Config::default());
        let found = |g: &Guest| g.ix.search(&Request { text: "water".into(), ..Default::default() }, None).unwrap().results.len();
        let all = begin();
        all.connect("plants", "Plants", Wishes::default()).unwrap();
        let g = all.get("plants").unwrap();
        put(&g, "fern", "Water it twice a week.");
        assert!(found(&g) == 1 && !g.learning() && !all.write_words());
        let making = g.ix.dir().join("words/making");
        drop((g, all));
        // another Crowler wrote them
        std::fs::write(making, "0").unwrap();
        let all = begin();
        let g = all.get("plants").unwrap();
        assert_eq!(found(&g), 1);
        // of very many some are left
        g.ix.store.words_again().unwrap();
        assert!(g.learning() && all.write_words());
        while all.write_words() {}
        assert!(!g.learning() && found(&g) == 1);
    }

    #[test]
    fn an_app_begins_again_when_its_things_are_lost() {
        let d = tempfile::tempdir().unwrap();
        let begin = || Guests::new(d.path().into(), Config::default());
        let index = || std::fs::read_dir(d.path()).unwrap().flatten().map(|f| f.path()).find(|p| p.is_dir()).unwrap();
        fn write(p: PathBuf, all: &[u8]) {
            std::fs::write(p.join("index/crowler.db"), all).unwrap();
            // the journal beside it would still have the good ones
            for f in ["index/crowler.db-wal", "index/crowler.db-shm"] {
                _ = std::fs::remove_file(p.join(f));
            }
        }
        let ways: [fn(PathBuf); 3] = [|p| write(p, &[0xa5; 40_000]), |p| write(p, b""), |p| std::fs::remove_dir_all(p).unwrap()];
        for (n, lose) in ways.into_iter().enumerate() {
            let all = begin();
            let key = all.connect("plants", "Plants", Wishes::default()).unwrap().unwrap();
            put(&all.get("plants").unwrap(), "fern", "Water it twice a week.");
            all.look_after(now()).unwrap();
            drop(all);
            let all = begin();
            assert!(all.whose(&key).is_some() && all.get("plants").unwrap().ix.items() == 1);
            drop(all);
            lose(index());
            let all = begin();
            assert!(all.whose(&key).is_some() && all.get("plants").err().unwrap_or_else(|| panic!("{n}")).is::<Unknown>());
            // its key is worth nothing now, and neither is an empty one
            assert!(all.whose(&key).is_none() && all.whose("").is_none() && folders(d.path()) == 0);
        }
        // the list itself cannot be read
        std::fs::write(d.path().join(BOOK), "{").unwrap();
        assert!(begin().list().is_empty());
    }
}
