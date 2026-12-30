//! The whole index: takes in what readers find, keeps words and vectors in step with it, and answers searches.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use jiff::Zoned;
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::ahead::Asked;
use crate::automatic::{self, At, Automatic, FILES, SORTS, WAY};
use crate::best;
use crate::chunk::{self, Form, OVERVIEW, Sizes};
use crate::collections::{EVERYTHING, PART, Tree, bare, folder, is_folder, shown as in_short};
use crate::config::{About, Collection, Config};
use crate::facts::{Brief, Facts, LOOKS, PINNED, STARRED, View, ZONE, Zone};
use crate::items::{Items, Sieve};
use crate::lexical::{Lexical, Lift, Meant, Place};
use crate::model::{Chunk, Found, Group, Item, Kind, Media, Millis, now};
use crate::query::{self, Filter, HintKind, Known, QWord, Query};
use crate::rank::{self, Lifts, Lookup, Why};
use crate::store::{Cut, Put, Store, Todo, Whole, damaged, older};
use crate::vectors::{Found as Near, Late, New, Only, Shape, Vectors};
use crate::worth::{self, Passage};

/// What is in some collections: by the number of a set of them, and by that of a source which one of them has as a whole.
#[derive(Default)]
struct In {
    sets: Vec<bool>,
    sources: Vec<bool>,
}
impl In {
    fn has(&self, src: u16, set: u16) -> bool {
        self.sets.get(set as usize) == Some(&true) || self.sources.get(src as usize) == Some(&true)
    }
    fn is_empty(&self) -> bool {
        !self.sets.contains(&true) && !self.sources.contains(&true)
    }
}
/// What is in an automatic collection, or in a part of one.
struct Sorted {
    kinds: u32,
    /// By the number of a source, and those as a zone has them. None: from all.
    sources: Option<Vec<bool>>,
    bits: u32,
    /// Among these alone: what has some endings, or lies in one place.
    items: Option<Arc<Items>>,
}
impl Sorted {
    fn has(&self, item: u32, b: &Brief) -> bool {
        self.has_all(b.src, b.kind) && self.items.as_ref().is_none_or(|i| i.has(item))
    }
    /// The same for all of a kind that comes from a source, as far as these say it.
    fn has_all(&self, src: u16, kind: u8) -> bool {
        self.kinds >> kind & 1 == 1 && self.sources.as_ref().is_none_or(|s| s.get(src as usize) == Some(&true))
    }
    fn zone(&self, n: usize, z: &Zone) -> bool {
        z.kinds & self.kinds != 0 && z.sources & self.bits != 0 && self.items.as_ref().is_none_or(|i| i.some_in(n))
    }
}
/// Which collections are looked in.
struct Scope {
    /// Those that were asked for, and a bit for each of their sets and sources as a zone has them.
    some: In,
    bits: [u32; 2],
    /// What is in the folders that were asked for beside them, and in the automatic collections.
    folders: Option<Arc<Items>>,
    sorted: Vec<Sorted>,
    /// Everything is.
    all: bool,
    /// What a collection keeps apart is only found in that one.
    apart: In,
    /// Nothing that is in these collections and folders.
    not: In,
    not_folders: Option<Arc<Items>>,
    not_sorted: Vec<Sorted>,
}
impl Scope {
    fn has(&self, item: u32, b: &Brief) -> bool {
        let among = |some: &Option<Arc<Items>>| some.as_ref().is_some_and(|f| f.has(item));
        let is = self.some.has(b.src, b.set) || (self.all || among(&self.folders) || self.sorted.iter().any(|s| s.has(item, b))) && !self.apart.has(b.src, b.set);
        is && !self.not.has(b.src, b.set) && !among(&self.not_folders) && !self.not_sorted.iter().any(|s| s.has(item, b))
    }
    /// The same for all of a kind that comes from a source and is in a set, where nothing is asked for that has to be
    /// looked up.
    fn has_all(&self, src: u16, kind: u8, set: u16) -> bool {
        let among = |some: &[Sorted]| some.iter().any(|s| s.has_all(src, kind));
        (self.some.has(src, set) || (self.all || among(&self.sorted)) && !self.apart.has(src, set)) && !self.not.has(src, set) && !among(&self.not_sorted)
    }
    fn zone(&self, n: usize, z: &Zone) -> bool {
        self.all || z.sets & self.bits[0] != 0 || z.sources & self.bits[1] != 0 || self.folders.as_ref().is_some_and(|f| f.some_in(n)) || self.sorted.iter().any(|s| s.zone(n, z))
    }
}
/// A bit for each of these that is wanted, which some share.
fn bits(wanted: &[bool]) -> u32 {
    wanted.iter().enumerate().filter(|(_, may)| **may).fold(0, |bits, (i, _)| bits | 1 << (i & 31))
}

/// The items a search may find, with what each is lifted by.
struct Allowed {
    facts: Arc<View>,
    kinds: u32,
    /// By the number of a source. None: all.
    sources: Option<Vec<bool>>,
    /// Those as a zone has them: a bit each, which some share.
    bits: u32,
    /// None: in all collections, and none keeps anything apart.
    scope: Option<Scope>,
    after: Millis,
    before: Millis,
    pinned: bool,
    looks: bool,
    /// Those that pass what the word index tells (people, places, categories, endings), that are in a small collection, or
    /// that were named one by one.
    only: Option<Arc<Items>>,
    /// Where their passages are in the word index.
    places: Option<Arc<Vec<Place>>>,
    /// Somebody named them one by one: the best of them is wanted, however little it fits.
    named: bool,
    asked: Asked,
}

impl Allowed {
    fn has(&self, src: u16) -> bool {
        self.sources.as_ref().is_none_or(|s| s.get(src as usize).copied().unwrap_or(false))
    }
    fn passes(&self, item: u32, b: &Brief) -> bool {
        self.kinds >> b.kind & 1 == 1 && self.has(b.src) && self.late(item, b)
    }
    /// What kind and source do not say.
    fn late(&self, item: u32, b: &Brief) -> bool {
        self.scope.as_ref().is_none_or(|s| s.has(item, b))
            && (self.after == Millis::MIN || b.date() >= self.after)
            && (self.before == Millis::MAX || b.date() < self.before)
            && (!self.pinned || b.flags & (PINNED | STARRED) != 0)
            && (!self.looks || b.flags & LOOKS != 0)
            && self.only.as_ref().is_none_or(|o| o.has(item))
    }
    /// Whether there is anything to ask of an item but its kind and source.
    fn asks(&self) -> bool {
        self.only.is_some() || self.asks_each()
    }
    /// Whether it is something that has to be looked up for each.
    fn asks_each(&self) -> bool {
        self.scope.is_some() || self.after != Millis::MIN || self.before != Millis::MAX || self.pinned || self.looks
    }
    /// Whether an item may pass, as far as can be told without looking it up.
    fn likely(&self, item: u32) -> bool {
        let zone = item as usize / ZONE;
        self.only.as_ref().is_none_or(|o| o.has(item)) && (!self.asks_each() || zone < self.facts.zones() && self.zone(zone, &self.facts.zone(zone)))
    }
    fn lift(&self, item: u32) -> Option<f32> {
        self.facts.lift(item)
    }
    /// Whether some of these neighbours may be found.
    fn zone(&self, n: usize, z: &Zone) -> bool {
        z.live > 0
            && z.kinds & self.kinds != 0
            && z.sources & self.bits != 0
            && self.scope.as_ref().is_none_or(|s| s.zone(n, z))
            && (self.after == Millis::MIN || z.newest() >= self.after)
            && (self.before == Millis::MAX || z.oldest() < self.before)
            && (!self.pinned || z.flags & (PINNED | STARRED) != 0)
            && (!self.looks || z.flags & LOOKS != 0)
            && self.only.as_ref().is_none_or(|o| o.some_in(n))
    }
    /// The zones that may hold some, each with what `tell` makes of it.
    fn zones<T: Send>(&self, tell: impl Fn(usize, Zone) -> T + Sync) -> Vec<T> {
        let all = self.only.as_ref().map_or(0..self.facts.zones(), |o| o.zones().start..o.zones().end.min(self.facts.zones()));
        all.into_par_iter().with_min_len(1024).filter_map(|n| { let z = self.facts.zone(n); self.zone(n, &z).then(|| tell(n, z)) }).collect()
    }
    /// Those of a zone that may be found.
    fn here(&self, n: usize) -> impl Iterator<Item = (u32, Brief)> + '_ {
        let named = self.only.as_ref().map(|o| o.each(n).filter_map(|i| Some((i, self.facts.brief(i)?))));
        let all = self.only.is_none().then(|| self.facts.each(n));
        named.into_iter().flatten().chain(all.into_iter().flatten()).filter(|(i, b)| self.passes(*i, b))
    }
}

impl Lift for Allowed {
    fn lift(&self, item: u32) -> Option<f32> {
        self.facts.brief(item).filter(|b| self.passes(item, b)).map(|b| self.facts.lifts.standing(&b).exp())
    }
    fn most(&self, zone: usize) -> Option<f32> {
        // this is asked for very many zones, mostly with nothing to ask of them
        let any = self.kinds == u32::MAX && self.sources.is_none() && !self.asks();
        (zone < self.facts.zones() && (any || self.zone(zone, &self.facts.zone(zone)))).then(|| self.facts.most(zone)).filter(|m| *m > 0.0)
    }
    fn highest(&self) -> f32 {
        self.facts.highest()
    }
    fn expect(&self, items: &mut dyn Iterator<Item = u32>) {
        self.facts.expect(items, &self.asked);
    }
    fn places(&self) -> Option<&[Place]> {
        self.places.as_ref().map(|p| &p[..])
    }
}

/// What the vectors do not know of an item: whether it passes the rest of a filter, and is not the one left out.
struct Rest<'a>(&'a Allowed, Option<u32>);
impl Late for Rest<'_> {
    fn may(&self, item: u32) -> bool {
        let Rest(allowed, but) = self;
        Some(item) != *but && allowed.likely(item) && (!allowed.asks_each() || allowed.facts.brief(item).is_some_and(|b| allowed.late(item, &b)))
    }
    fn sieve(&self) -> Option<Sieve> {
        Sieve::of(self.0.only.as_ref()?)
    }
    fn expect(&self, items: &mut dyn Iterator<Item = u32>) {
        if self.0.asks_each() {
            self.0.facts.expect(items.filter(|i| self.0.likely(*i)), &self.0.asked);
        }
    }
}

/// A file that says: something read from this index was damaged.
const DAMAGED: &str = "damaged";
/// The name under which the store keeps how far things were gone over, and by which rule.
const GONE_OVER: &str = "gone over";
/// The name under which it keeps what the files with what is known of all items are marked with.
const FACTS: &str = "facts";
/// After so many changes the files beside the store are written down for sure.
const CHANGES: usize = 50_000;
/// The vectors are sorted when so many came in since the last time.
const TO_SORT: usize = 1 << 15;
/// So many items that a filter lets through are looked up one by one.
const NAMED: usize = 2000;
/// So many of them say whether all are in one place.
const TASTED: usize = 512;
/// The places in so many sources are remembered.
const WAYS: usize = 8;

/// Where the things of a source lie in it, as it was at a time.
struct Ways {
    changes: u64,
    made: Instant,
    took: Duration,
    /// Every place that has something right in it, with what that is.
    all: std::collections::BTreeMap<String, Vec<u32>>,
}

/// What is worked out from the settings, for as long as they stay these.
struct Own {
    from: Arc<Config>,
    tree: Arc<Tree>,
    /// The settings with those of some collections, by the number of their set and that of a source.
    with: HashMap<(u16, u16), Arc<Config>>,
}
impl Own {
    fn new(from: Arc<Config>) -> Own {
        Own { tree: Arc::new(from.tree()), from, with: HashMap::new() }
    }
}

pub struct Index {
    dir: PathBuf,
    /// It holds the things of another app, which knows best what to say of them: nothing is added to that, and what
    /// is alike stays apart.
    of_app: bool,
    anew: bool,
    config: RwLock<Arc<Config>>,
    own: Mutex<Own>,
    pub store: Store,
    words: Lexical,
    vectors: RwLock<Option<Arc<Vectors>>>,
    turn: AtomicU64,
    facts: Facts,
    /// Held while something changes both in the store and in the files beside it, and alone by whoever says that these
    /// are written down.
    changing: RwLock<()>,
    /// How much changed since then.
    changed_since: AtomicUsize,
    /// Something changed in the store and could not be noted in the files, as on a full disk.
    behind: AtomicBool,
    /// What the kept pictures take, and when that is to be counted again: there may be very many.
    kept_size: Mutex<Option<(Instant, u64)>>,
    /// Source numbers with their ids, and names for people. Who looks at them does not hold them (`all_sources`): one that
    /// did, and looked again while another waits to add one, would wait for ever.
    sources: RwLock<Arc<Vec<(u16, String)>>>,
    names: RwLock<HashMap<String, String>>,
    /// Sources that are switched off: what is kept of them is not found.
    hidden: RwLock<HashSet<String>>,
    /// Sources that are found only where somebody looks in them, or in what they are a part of.
    aside: RwLock<HashSet<String>>,
    /// The places in the sources whose parts were looked at last, by the numbers of these.
    ways: Mutex<Vec<(u16, Arc<Ways>)>>,
    /// All that is kept was gone over by the rule there is now for what is learned.
    gone_over: AtomicBool,
    /// Goes up with every change, so that others know when to look again.
    changes: AtomicU64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Request {
    pub text: String,
    /// Set in the window (a tab, a source picked), beside what is typed.
    pub filter: Filter,
    pub limit: usize,
    /// The last word may still be growing.
    pub typing: bool,
    /// Only among these items. Empty: all.
    pub only: Vec<u32>,
    /// A picture handed in to search with, by the name the engine gave it. Its vector is the question then, also
    /// without a word.
    pub picture: String,
    /// The same as before, asked by a window because something new came in. Indexing does not wait for it.
    pub again: bool,
    /// The text is taken as it is: quotes, a minus or a "from:" in it mean nothing.
    pub as_is: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Answer {
    pub results: Vec<Hit>,
    /// How many of the good ones are in each tab, and from each source.
    pub groups: Vec<(Group, usize)>,
    pub sources: Vec<(String, usize)>,
    pub understood: Understood,
    /// Milliseconds for: words, meaning, ordering.
    pub took: [f32; 3],
}

/// A folder as a collection that nobody had to make.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Folder {
    /// By this it is looked in, as a collection by its id.
    pub path: String,
    /// So many things are in it and in those below.
    pub items: usize,
    /// Of those below some have enough in them to be told of as well.
    pub more: bool,
}

/// A collection that is there by itself, or a part of one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Offer {
    /// By this it is looked in, as another collection by its id.
    pub id: String,
    pub name: String,
    /// A folder's whole path, and that of a place that is a folder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The names on the way to it, where it was looked for by its own.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub under: String,
    /// "sort", "source", "place" or "folder".
    pub what: &'static str,
    /// What its things come from, when that is one source.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    pub items: usize,
    /// It has parts of its own.
    pub more: bool,
}

/// What was read out of the typed words, to be shown and taken back.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Understood {
    pub filter: Filter,
    pub remarks: Vec<Remark>,
    /// Typed word and the word taken instead.
    pub guessed: Vec<(String, String)>,
    pub asks: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Remark {
    pub said: String,
    pub kind: &'static str,
    pub from: Option<Millis>,
    pub to: Option<Millis>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Hit {
    pub item: Item,
    pub group: Group,
    pub source_name: String,
    /// The collections it is in, by id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<String>,
    /// Pieces of the title and of the text; every second one is a match.
    pub title: Vec<String>,
    pub text: Vec<String>,
    /// The passage shown.
    pub chunk: u64,
    pub ord: u32,
    pub place: String,
    pub picture: bool,
    pub date: Millis,
    pub score: f32,
    /// How well it fits the question by itself, before its place, use and age count.
    #[serde(skip)]
    pub fits: f32,
    pub why: Vec<Why>,
    /// The same thing found elsewhere too: item number and where.
    pub also: Vec<(u32, String)>,
}

/// An item that may answer a question, and what of it to read, in its order.
#[derive(Clone, Debug, Serialize)]
pub struct Evidence {
    pub hit: Hit,
    pub passages: Vec<Chunk>,
}

/// What an item is, in words: goes into the word index and before every passage given to the meaning model.
pub fn describe(item: &Item, source: &str, about: &About, tz: &jiff::tz::TimeZone) -> String {
    let mut s = String::new();
    let ending = item.open.rsplit_once('.').map(|x| x.1).filter(|e| item.kind.group() == Group::Files && (1..=5).contains(&e.len()) && e.chars().all(char::is_alphanumeric));
    if about.kind {
        s.push_str(item.kind.label());
        if let Some(e) = ending {
            s.push_str(&format!(" ({})", e.to_lowercase()));
        }
    }
    let mut add = |on: bool, before: &str, what: &str| {
        if on && !what.is_empty() {
            if !s.is_empty() {
                s.push(' ');
            }
            s.push_str(before);
            s.push(' ');
            s.push_str(what);
        }
    };
    add(about.place, "in", &item.place);
    add(about.source, "from", source);
    add(about.people, "by", &item.author);
    let others: Vec<&str> = item.people.iter().filter(|p| **p != item.author).map(String::as_str).take(8).collect();
    add(about.people, "with", &others.join(", "));
    if about.date {
        let day = |m: Millis| jiff::Timestamp::from_millisecond(m).map(|t| t.to_zoned(tz.clone()).strftime("%-d %B %Y").to_string()).unwrap_or_default();
        // the day it was made; the day it came here when that says more
        let made = item.created.or(item.modified);
        add(made.is_some(), "on", &made.map(day).unwrap_or_default());
        add(about.added && made.is_none_or(|m| item.added - m > 40 * 86_400_000), "added", &day(item.added));
    }
    if about.category && !item.category.is_empty() {
        s.push_str(". Category: ");
        s.push_str(&item.category);
    }
    s
}

/// So many of its first passages say what a thing is about, and so many words tell it apart from others. Below this many
/// words it has none that do. (docs/bench/like.txt)
pub const SAYS: usize = 12;
const TELLING: usize = 16;
const ENOUGH: usize = 20;

/// The rule by which things are learned, with the collections' own.
fn rule(c: &Config) -> String {
    let own: Vec<String> = c.collections.iter().filter_map(|x| Some(format!("{} {} {:?}", x.id, x.settings.get("indexing")?.get("learn")?, x.sources))).collect();
    let all = worth::rule(&c.indexing.learn);
    if own.is_empty() { all } else { format!("{all} {own:?}") }
}

/// What a file really takes on the disk: it may be laid out larger than it is filled.
fn takes(m: std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    return m.len().min(std::os::unix::fs::MetadataExt::blocks(&m) * 512);
    #[cfg(not(unix))]
    m.len()
}
/// What a folder takes on the disk, with all in it.
pub fn room(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |d| d.flatten().map(|e| e.metadata().map_or(0, |m| if m.is_dir() { room(&e.path()) } else { takes(m) })).sum())
}

/// While Crowler was called Crowl, so was the store's file. What was not yet written into it lies beside it, and goes first:
/// cut off in between, the next time does the rest.
fn called_crowl(dir: &Path) -> Result<()> {
    if !dir.join("crowler.db").exists() && dir.join("crowl.db").exists() {
        for end in ["-wal", "-shm", ""] {
            match std::fs::rename(dir.join(format!("crowl.db{end}")), dir.join(format!("crowler.db{end}"))) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
    }
    Ok(())
}

/// What is said of an app's things beside their own words: only what the app says itself.
pub fn of_an_app() -> About {
    About { kind: false, source: false, added: false, ..About::default() }
}

impl Index {
    /// Whether an older Crowler kept the index in `dir`. Once it is opened here, that one cannot read it any more.
    pub fn older(dir: &Path) -> bool {
        older(&dir.join("crowler.db")) || older(&dir.join("crowl.db"))
    }
    /// Opens the index in `dir`, making what is missing. One that is damaged is made anew: everything in it can be
    /// read once more, but for what was pinned and how often things were opened.
    pub fn open(dir: &Path, config: Config) -> Result<Index> {
        Self::open_for(dir, config, false)
    }
    /// The same for the things of another app.
    pub fn open_of_app(dir: &Path, config: Config) -> Result<Index> {
        Self::open_for(dir, config, true)
    }
    fn open_for(dir: &Path, config: Config, of_app: bool) -> Result<Index> {
        let mark = dir.join(DAMAGED);
        match Self::open_in(dir, config.clone(), of_app) {
            // what was read from it the last time may have been damaged by chance, and the file be as it should
            Ok(i) if !mark.exists() || i.store.sound() => {
                _ = std::fs::remove_file(mark);
                return Ok(i);
            }
            Err(e) if !damaged(&e) => return Err(crate::why(dir, e)),
            _ => {}
        }
        std::fs::remove_dir_all(dir)?;
        Ok(Index { anew: true, ..Self::open_in(dir, config, of_app)? })
    }

    fn open_in(dir: &Path, config: Config, of_app: bool) -> Result<Index> {
        std::fs::create_dir_all(dir)?;
        called_crowl(dir)?;
        let store = Store::open(&dir.join("crowler.db"))?;
        let (words, new) = Lexical::open(&dir.join("words"))?;
        if new {
            store.words_again()?;
            words.made()?;
        }
        let sources: Vec<(u16, String)> = store.sources()?.into_iter().map(|s| (s.0, s.1)).collect();
        let stamp = store.get(FACTS)?.and_then(|s| s.parse().ok()).unwrap_or(0);
        let (facts, there) = Facts::open(dir, stamp, Lifts::new(&config.ranking, &sources, now()))?;
        let config = Arc::new(config);
        let i = Index {
            dir: dir.to_path_buf(),
            of_app,
            anew: false,
            facts,
            changing: RwLock::new(()),
            changed_since: AtomicUsize::new(0),
            behind: AtomicBool::new(false),
            kept_size: Mutex::new(None),
            own: Mutex::new(Own::new(config.clone())),
            config: RwLock::new(config),
            store,
            words,
            vectors: RwLock::new(None),
            turn: AtomicU64::new(0),
            sources: RwLock::new(Arc::new(sources)),
            names: RwLock::new(HashMap::new()),
            hidden: RwLock::default(),
            aside: RwLock::default(),
            ways: Mutex::default(),
            gone_over: AtomicBool::new(false),
            changes: AtomicU64::new(1),
        };
        if there {
            i.catch_up()?;
        } else {
            let stamp = now() as u32 | 1;
            i.facts.fill(stamp, i.store.last_item()? as usize / ZONE + 1, |tell| i.store.each_brief(tell))?;
            i.store.set(FACTS, &stamp.to_string())?;
        }
        Ok(i)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
    /// It was damaged when it was opened, and began anew.
    pub fn anew(&self) -> bool {
        self.anew
    }
    /// Whether something read from it was damaged. The next time it is opened, all of it is looked over.
    pub fn damaged(&self) -> bool {
        self.store.damaged() && std::fs::write(self.dir.join(DAMAGED), "").is_ok()
    }
    /// Where pictures that have no file of their own are kept.
    pub fn kept(&self) -> PathBuf {
        self.dir.join("kept")
    }
    pub fn config(&self) -> Arc<Config> {
        self.config.read().clone()
    }
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Relaxed)
    }
    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Takes in changed settings. What depends on them is worked out again; says what has to be made again.
    pub fn set_config(&self, new: Config) -> Result<()> {
        let old = std::mem::replace(&mut *self.config.write(), Arc::new(new.clone()));
        if old.ranking != new.ranking {
            self.refresh_lifts();
        }
        if old.labels != new.labels {
            self.store.label_again()?;
        }
        if old.meaning.about != new.meaning.about {
            self.store.words_again()?;
            self.next_turn(|_| {});
            self.store.embed_again()?;
        }
        // of very many items the rest follows with their words
        self.store.go_on(Duration::from_secs(1))?;
        if rule(&old) != rule(&new) {
            self.gone_over.store(false, Ordering::Relaxed);
        }
        self.changed();
        Ok(())
    }

    // ---- sources

    /// The number of a source, and its name for people.
    pub fn source(&self, id: &str, name: &str) -> Result<u16> {
        self.names.write().insert(id.into(), name.into());
        if let Some(s) = self.all_sources().iter().find(|s| s.1 == id) {
            return Ok(s.0);
        }
        let n = self.store.source(id)?;
        Arc::make_mut(&mut self.sources.write()).push((n, id.into()));
        self.refresh_lifts();
        Ok(n)
    }
    fn all_sources(&self) -> Arc<Vec<(u16, String)>> {
        self.sources.read().clone()
    }
    /// What a source is called, known before anything is read from it.
    pub fn call(&self, id: &str, name: &str) {
        self.names.write().insert(id.into(), name.into());
    }
    pub fn source_name(&self, id: &str) -> String {
        self.names.read().get(id).cloned().unwrap_or_else(|| {
            let mut c = id.rsplit(':').next().unwrap_or(id).chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
        })
    }
    /// Items of these sources are kept, but not found and not counted.
    pub fn hide(&self, ids: HashSet<String>) {
        if *self.hidden.read() != ids {
            *self.hidden.write() = ids;
            self.changed();
        }
    }
    /// Items of these sources are not found with everything else: only by who looks in the source, or in a collection.
    pub fn set_aside(&self, ids: HashSet<String>) {
        if *self.aside.read() != ids {
            *self.aside.write() = ids;
            self.changed();
        }
    }
    /// Which sources are searched, by their number, of those asked for (none: all). None when that is every one.
    fn searched(&self, asked: &[String]) -> Option<Vec<bool>> {
        self.but(asked, &self.hidden.read())
    }
    fn but(&self, asked: &[String], hidden: &HashSet<String>) -> Option<Vec<bool>> {
        if asked.is_empty() && hidden.is_empty() {
            return None;
        }
        let mut may = vec![];
        for (n, _) in self.all_sources().iter().filter(|(_, id)| !hidden.contains(id) && (asked.is_empty() || asked.iter().any(|s| query::is_of(id, s)))) {
            may.resize(may.len().max(*n as usize + 1), false);
            may[*n as usize] = true;
        }
        Some(may)
    }
    fn known(&self) -> Known {
        Known {
            sources: self.all_sources().iter().map(|(_, id)| (id.clone(), self.source_name(id))).collect(),
            collections: self.tree().1.paths().chain([(EVERYTHING, EVERYTHING)]).map(|(id, path)| (id.into(), path.into())).collect(),
            automatic: self.automatic_names(),
        }
    }
    /// What the automatic collections are called, each name with the id. Where a sort of things comes from several
    /// sources, these are parts of it.
    fn automatic_names(&self) -> Vec<(String, String)> {
        if self.of_app || !self.config().look.automatic {
            return vec![];
        }
        let mut all: Vec<(String, String)> = SORTS.iter().flat_map(|s| s.names().map(|name| (Automatic::all(s).to_string(), name))).collect();
        let tally = self.store.tally().unwrap_or_default();
        for (n, source) in self.all_sources().iter().filter(|s| s.1 != FILES) {
            for sort in SORTS.iter().filter(|s| s.part_of.is_empty() && tally.iter().any(|t| t.0 == *n && s.kinds() >> t.1 & 1 == 1)) {
                let part = Automatic::all(sort).of(At::Source(source.clone(), vec![]));
                all.push((part.to_string(), part.path(|s| self.source_name(s))));
            }
        }
        all
    }

    // ---- collections

    /// The settings, and how the collections in them lie in each other.
    fn tree(&self) -> (Arc<Config>, Arc<Tree>) {
        let own = self.own();
        (own.from.clone(), own.tree.clone())
    }
    fn own(&self) -> parking_lot::MutexGuard<'_, Own> {
        let c = self.config();
        let mut own = self.own.lock();
        if !Arc::ptr_eq(&own.from, &c) {
            *own = Own::new(c);
        }
        own
    }
    /// What is meant by these names of collections: ids, and folders as the index names them. Of the `closed` ones nothing
    /// is known, and nothing is in a folder of which nothing is kept: that is said, or nobody would find out why.
    pub fn called(&self, names: &[String], closed: &[String]) -> Result<Vec<String>> {
        let c = self.config();
        let one = |name: &String| {
            if let Some(a) = Automatic::read(name).filter(|_| !self.of_app) {
                return Ok(a.to_string());
            }
            let own = c.collections_called(std::slice::from_ref(name), closed).map(|mut one| one.remove(0));
            // what somebody made goes before what is there by itself
            own.or_else(|e| { let called = crate::words::fold(name.trim()); self.automatic_names().into_iter().find(|n| crate::words::fold(&n.1) == called).map(|n| n.0).ok_or(e) })
        };
        let all = names.iter().map(one).collect::<Result<Vec<_>>>()?;
        match self.folders_among(&all).iter().find(|f| !self.words.has_folder(f)) {
            Some(f) => bail!("Crowler has nothing from “{}”. It knows what is in the folders that are read for everything or for a collection, and pages of the websites it reads.", in_short(f)),
            None => Ok(all),
        }
    }
    /// Those of these names that are folders. An app calls its collections as it likes.
    fn folders_among(&self, names: &[String]) -> Vec<String> {
        names.iter().filter(|c| !self.of_app && is_folder(c)).cloned().collect()
    }
    /// Those that are automatic collections.
    fn automatic_among(&self, names: &[String]) -> Vec<Automatic> {
        names.iter().filter(|_| !self.of_app).filter_map(|c| Automatic::read(c)).collect()
    }
    /// The sources that are meant by an id: the one that has it, or else all that belong to it. By their numbers.
    fn numbers(&self, id: &str) -> Vec<bool> {
        let all = self.all_sources();
        let one = all.iter().any(|s| s.1 == id);
        let mut may = vec![];
        for (n, _) in all.iter().filter(|s| if one { s.1 == id } else { query::is_of(&s.1, id) }) {
            may.resize(may.len().max(*n as usize + 1), false);
            may[*n as usize] = true;
        }
        may
    }
    /// The sources that something in an automatic collection can come from. None: all.
    fn sources_of(&self, a: &Automatic) -> Option<Vec<bool>> {
        match &a.at {
            At::Source(id, _) => Some(self.numbers(id)),
            // what another source has in a folder is among the things of that source
            At::Folder(path) if !path.contains("://") => Some(self.numbers(FILES)),
            _ => None,
        }
    }
    /// What an automatic collection asks beside kinds and sources: these alone may be found.
    fn items_of(&self, a: &Automatic) -> Result<Option<Arc<Items>>> {
        let within = if let At::Folder(path) = &a.at { std::slice::from_ref(path) } else { &[] };
        let exts = a.sort.endings.iter().map(|e| e.to_string()).collect();
        let marked = self.words.passing(&Filter { exts, ..Default::default() }, within, None)?.map(|p| p.0);
        let At::Source(id, way) = &a.at else { return Ok(marked) };
        if way.is_empty() {
            return Ok(marked);
        }
        let there = self.placed(id, &way.join(WAY))?;
        Ok(Some(Arc::new(marked.map_or(there.clone(), |m| m.and(&there)))))
    }
    fn sorted(&self, all: &[Automatic]) -> Result<Vec<Sorted>> {
        let one = |a: &Automatic| {
            let sources = self.sources_of(a);
            Ok(Sorted { kinds: a.sort.kinds(), bits: sources.as_ref().map_or(u32::MAX, |s| bits(s)), sources, items: self.items_of(a)? })
        };
        all.iter().map(one).collect()
    }
    /// What lies in a place of these sources and below it.
    fn placed(&self, source: &str, way: &str) -> Result<Items> {
        let mut all = vec![];
        for n in self.numbers(source).iter().enumerate().filter(|(_, is)| **is).map(|(n, _)| n as u16) {
            all.extend(self.ways(n)?.all.iter().filter(|(at, _)| *at == way || automatic::below(way, at).is_some()).flat_map(|(_, items)| items).copied());
        }
        Ok(all.into_iter().collect())
    }
    /// The places in a source. To find them, all that comes from it is gone through: where that takes a while, they are
    /// not found anew with each change.
    fn ways(&self, src: u16) -> Result<Arc<Ways>> {
        const SOON: Duration = Duration::from_millis(20);
        let changes = self.changes();
        let known = self.ways.lock().iter().find(|w| w.0 == src).map(|w| w.1.clone());
        if let Some(w) = known.filter(|w| w.changes == changes || w.took > SOON && w.made.elapsed() < w.took * 20) {
            return Ok(w);
        }
        let (began, source) = (Instant::now(), self.all_sources().iter().find(|s| s.0 == src).map(|s| s.1.clone()).unwrap_or_default());
        let mut all: std::collections::BTreeMap<String, Vec<u32>> = Default::default();
        self.store.each_place(src, |item, kind, title, place| {
            for at in automatic::places(&source, kind, place, title) {
                match all.get_mut(&at) {
                    Some(items) => items.push(item),
                    None => _ = all.insert(at, vec![item]),
                }
            }
        })?;
        let new = Arc::new(Ways { changes, made: Instant::now(), took: began.elapsed(), all });
        let mut ways = self.ways.lock();
        ways.retain(|w| w.0 != src);
        ways.push((src, new.clone()));
        if ways.len() > WAYS {
            ways.remove(0);
        }
        Ok(new)
    }
    /// What is in these folders, also in those below them. None: there are no folders among these names.
    fn items_in(&self, folders: &[String]) -> Result<Option<Arc<Items>>> {
        Ok(if folders.is_empty() { None } else { self.words.passing(&Filter::default(), folders, None)?.map(|p| p.0) })
    }
    /// What is in the collections with these ids, and in all their parts. An app names its own as it hands things in, and no
    /// settings know of them: there "garden/fruit" is a part of "garden".
    fn in_those(&self, ids: &HashSet<&str>) -> In {
        if ids.is_empty() {
            return In::default();
        }
        let (c, tree) = self.tree();
        let within = |id: &str| if self.of_app { ids.contains(id) || id.match_indices(PART).any(|(i, _)| ids.contains(&id[..i])) } else { tree.is_within(id, |id| ids.contains(id)) };
        let those: Vec<&Collection> = c.collections.iter().filter(|c| !c.sources.is_empty() && within(&c.id)).collect();
        let mut sources = vec![];
        for (n, _) in self.all_sources().iter().filter(|(_, id)| those.iter().any(|c| c.has_source(id))) {
            sources.resize(sources.len().max(*n as usize + 1), false);
            sources[*n as usize] = true;
        }
        In { sets: self.store.sets().iter().map(|s| s.iter().any(|id| within(id))).collect(), sources }
    }
    /// None: all there is may be found. Where only folders are looked in, what is in them is told by the marks.
    fn scope(&self, f: &Filter) -> Result<Option<Scope>> {
        let c = self.config();
        let (folders, not_folders) = (self.folders_among(&f.collections), self.folders_among(&f.not_in));
        // what one automatic collection asks is told by the kinds, the sources and the marks, as with folders
        let (sorted, not_sorted) = (self.automatic_among(&f.collections), self.automatic_among(&f.not_in));
        let all = folders.len() == f.collections.len() || sorted.len() == 1 && f.collections.len() == 1 || f.collections.iter().any(|c| c == EVERYTHING);
        // what is kept apart is found in its own folders too
        let own = |c: &Collection| c.folders.iter().any(|own| { let own = folder(own); folders.iter().any(|f| f.starts_with(&own)) });
        let some = self.in_those(&f.collections.iter().map(String::as_str).collect());
        let apart = self.in_those(&c.collections.iter().filter(|c| c.apart && (folders.is_empty() || !own(c))).map(|c| c.id.as_str()).collect());
        let not = self.in_those(&f.not_in.iter().map(String::as_str).collect());
        if all && apart.is_empty() && not.is_empty() && not_folders.is_empty() && not_sorted.is_empty() {
            return Ok(None);
        }
        let (folders, sorted) = if all { (None, vec![]) } else { (self.items_in(&folders)?, self.sorted(&sorted)?) };
        Ok(Some(Scope { bits: [bits(&some.sets), bits(&some.sources)], some, folders, sorted, all, apart, not, not_folders: self.items_in(&not_folders)?, not_sorted: self.sorted(&not_sorted)? }))
    }
    /// The kinds and sources that a filter lets through, as a bit for each and by their numbers (none: all). Where only
    /// automatic collections are looked in, also by what all of these have in common.
    fn wanted(&self, f: &Filter) -> (u32, Option<Vec<bool>>) {
        let mut kinds = 0u32;
        for k in f.kinds.iter().copied().chain(f.groups.iter().flat_map(|g| Kind::ALL.iter().copied().filter(move |k| k.group() == *g))) {
            kinds |= 1 << k as u8;
        }
        if kinds == 0 {
            // "pdf" with "documents": both must hold, so an ending alone lets all kinds through
            kinds = u32::MAX;
        }
        for k in Kind::ALL.iter().filter(|k| f.without.contains(&k.group())) {
            kinds &= !(1 << *k as u8);
        }
        let aside = self.aside.read();
        let mut sources = if aside.is_empty() || !f.sources.is_empty() || !f.collections.is_empty() { self.searched(&f.sources) } else { self.but(&[], &self.hidden.read().union(&aside).cloned().collect()) };
        drop(aside);
        let sorted = self.automatic_among(&f.collections);
        if !sorted.is_empty() && sorted.len() == f.collections.len() {
            kinds &= sorted.iter().fold(0, |all, a| all | a.sort.kinds());
            if let Some(from) = sorted.iter().map(|a| self.sources_of(a)).collect::<Option<Vec<_>>>() {
                let any = |n: usize| from.iter().any(|f| f.get(n) == Some(&true)) && sources.as_ref().is_none_or(|s| s.get(n) == Some(&true));
                let most = from.iter().map(Vec::len).max().unwrap_or(0);
                let both = (0..most).map(any).collect();
                sources = Some(both);
            }
        }
        (kinds, sources)
    }
    /// The settings for what comes from a source and is in the collections of this set.
    pub fn config_for(&self, source: &str, set: u16) -> Arc<Config> {
        let c = self.config();
        if c.collections.iter().all(|c| c.settings.is_empty()) {
            return c;
        }
        let src = self.all_sources().iter().find(|s| s.1 == source).map_or(0, |s| s.0);
        let mut own = self.own();
        let c = own.from.clone();
        own.with.entry((src, set)).or_insert_with(|| {
            let sets = self.store.sets();
            let of = sets.get(set as usize).cloned().unwrap_or_default();
            c.with_own(|x| of.contains(&x.id) || x.has_source(source)).map_or(c, Arc::new)
        }).clone()
    }
    /// The settings by which what is found is put in order: those of a collection, when it alone is looked in.
    fn ranked_by(&self, f: &Filter) -> Arc<Config> {
        let c = self.config();
        let own = if let [one] = &f.collections[..] { c.with_own(|x| x.id == *one) } else { None };
        own.map_or(c, Arc::new)
    }
    /// The collections something is in, by id: a part before what it is a part of.
    pub fn collections_of(&self, item: &Item) -> Vec<String> {
        let (c, tree) = self.tree();
        if c.collections.is_empty() && !self.of_app {
            return vec![];
        }
        let sets = self.store.sets();
        let of = sets.get(item.set as usize).cloned().unwrap_or_default();
        if self.of_app {
            return of.to_vec();
        }
        let is = |x: &Collection| of.contains(&x.id) || x.has_source(&item.source);
        tree.with_above(|i| is(&c.collections[i])).into_iter().map(|i| c.collections[i].id.clone()).collect()
    }
    /// How many things of each kind are in the collections and folders, and of the sources, that a filter names.
    pub fn counts_in(&self, f: &Filter) -> Result<Vec<(Kind, usize)>> {
        let mut all: std::collections::BTreeMap<u8, usize> = Default::default();
        self.tallied(f)?.into_iter().for_each(|((_, kind), n)| *all.entry(kind).or_default() += n);
        Ok(all.into_iter().map(|(k, n)| (Kind::from_u8(k), n)).collect())
    }
    /// All that passes a filter, but for what is of the sources that this id names ("web" names each website). By their
    /// numbers, in that order.
    pub fn every(&self, f: &Filter, but: &str) -> Result<Vec<u32>> {
        let (allowed, not) = (self.allowed(f, false)?, self.numbers(but));
        let mut all = allowed.zones(|n, _| allowed.here(n).filter(|(_, b)| not.get(b.src as usize) != Some(&true)).map(|(i, _)| i).collect::<Vec<_>>()).concat();
        all.sort_unstable();
        Ok(all)
    }
    /// Those of these things that pass a filter.
    pub fn among(&self, f: &Filter, items: &[u32]) -> Result<Vec<u32>> {
        let allowed = self.allowed(f, false)?;
        Ok(items.iter().copied().filter(|i| allowed.facts.brief(*i).is_some_and(|b| allowed.passes(*i, &b))).collect())
    }
    /// The same from each source, by its number, and of each kind, by its.
    fn tallied(&self, f: &Filter) -> Result<std::collections::BTreeMap<(u16, u8), usize>> {
        let mut all: std::collections::BTreeMap<(u16, u8), usize> = Default::default();
        let named = || f.collections.iter().chain(&f.not_in).cloned().collect::<Vec<_>>();
        let looked_up = |a: &Automatic| !a.sort.endings.is_empty() || matches!(&a.at, At::Folder(_)) || matches!(&a.at, At::Source(_, way) if !way.is_empty());
        if !self.folders_among(&named()).is_empty() || self.automatic_among(&named()).iter().any(looked_up) {
            // what is in a folder is gone through
            let allowed = self.allowed(f, false)?;
            let kinds = |n: usize, _: Zone| allowed.here(n).fold(HashMap::new(), |mut kinds: HashMap<(u16, u8), usize>, (_, b)| { *kinds.entry((b.src, b.kind)).or_default() += 1; kinds });
            for here in allowed.zones(kinds) {
                here.into_iter().for_each(|(of, n)| *all.entry(of).or_default() += n);
            }
        } else {
            let (scope, (kinds, may)) = (self.scope(f)?, self.wanted(f));
            for (src, kind, set, n) in self.store.tally()? {
                if kinds >> kind & 1 == 1 && scope.as_ref().is_none_or(|s| s.has_all(src, kind, set)) && may.as_ref().is_none_or(|m| m.get(src as usize) == Some(&true)) {
                    *all.entry((src, kind)).or_default() += n;
                }
            }
        }
        Ok(all)
    }
    /// The folders right in this one that have at least so many things in them which pass a filter, those with most first
    /// and at most so many. In none: the outermost of all files. One that only leads to another is passed over.
    pub fn folders(&self, of: &str, f: &Filter, least: usize, most: usize) -> Result<Vec<Folder>> {
        let allowed = self.allowed(f, false)?;
        let passing = |path: &str| self.words.in_folder(path, &|i| allowed.facts.brief(i).is_some_and(|b| allowed.passes(i, &b)));
        // with about how much is in each: no less than there is. That says little of how much there is of some kinds
        let some_kinds = allowed.kinds != u32::MAX;
        let enough = |of: &str| -> Result<Vec<(String, u64)>> {
            let mut some: Vec<(String, u64)> = self.words.folders(of)?.into_iter().filter(|f| f.1 >= least.max(1) as u64).collect();
            if some_kinds {
                some = some.into_par_iter().map(|(path, _)| Ok((passing(&path)? as u64, path))).collect::<Result<Vec<_>>>()?.into_iter().map(|(n, path)| (path, n)).filter(|f| f.1 >= least.max(1) as u64).collect();
            }
            some.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            Ok(some)
        };
        // (a folder is a thing in the one above it too, where folders are among what is looked for. On the web nothing is one)
        let itself = |path: &str| u64::from(!path.contains("://") && allowed.kinds >> Kind::Folder as u8 & 1 == 1);
        let mut some = enough(&if of.is_empty() { String::new() } else { folder(of) })?;
        // the one folder that all files are in says no more than everything does
        let mut whole = 0;
        while of.is_empty() && let [(one, n)] = &some[..] && n + itself(one) >= whole {
            let below = enough(one)?;
            if below.is_empty() {
                break;
            }
            (whole, some) = (*n, below);
        }
        let mut all = vec![];
        for (mut path, mut about) in some {
            let mut below = enough(&path)?;
            while let Some((next, n)) = below.first().cloned().filter(|b| b.1 + itself(&path) >= about) {
                (path, about) = (next, n);
                below = enough(&path)?;
            }
            let items = passing(&path)?;
            if items >= least.max(1) {
                all.push(Folder { path: bare(&path).into(), items, more: !below.is_empty() });
            }
            if all.len() == most {
                break;
            }
        }
        all.sort_by(|a, b| b.items.cmp(&a.items).then_with(|| a.path.cmp(&b.path)));
        Ok(all)
    }
    /// The folders with most in them, wherever they are: at most so many, in the order of their paths.
    pub fn largest_folders(&self, f: &Filter, least: usize, most: usize) -> Result<Vec<Folder>> {
        let mut all = self.folders("", f, least, most)?;
        let mut looked_in = HashSet::new();
        while all.len() < most
            && let Some(next) = all.iter().filter(|f| f.more && !looked_in.contains(&f.path)).max_by_key(|f| f.items).map(|f| f.path.clone())
        {
            all.extend(self.folders(&next, f, least, most - all.len())?);
            looked_in.insert(next);
        }
        all.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(all)
    }
    /// The collections that are there by themselves, each with how much is in it of what passes a filter. Or the parts of
    /// one, those with most in them first and at most so many; where all is in one of them, its parts.
    pub fn offered(&self, of: Option<&Automatic>, f: &Filter, most: usize) -> Result<Vec<Offer>> {
        if self.of_app {
            return Ok(vec![]);
        }
        let mut all = match of {
            Some(a) => self.parts_of(a, f, most)?,
            None => SORTS.iter().filter(|s| s.part_of.is_empty()).map(|s| self.offer(&Automatic::all(s), f)).collect::<Result<Vec<_>>>()?.into_iter().filter(|o| o.items > 0).collect(),
        };
        // two folders of one name are told apart by the ones that they are in
        let named = all.iter().fold(HashMap::new(), |mut n: HashMap<String, usize>, o| { *n.entry(o.name.clone()).or_default() += 1; n });
        for o in all.iter_mut().filter(|o| !o.path.is_empty() && named[&o.name] > 1) {
            let up = o.path[..o.path.len() - o.name.len().min(o.path.len())].trim_end_matches(['/', '\\']);
            if let Some(up) = up.rsplit(['/', '\\']).next().filter(|up| !up.is_empty()) {
                o.name = format!("{up}{}{}", if o.path.contains('\\') { '\\' } else { '/' }, o.name);
            }
        }
        Ok(all)
    }
    /// The automatic collections and their parts that are called so, or have a word in their name that begins so: at most
    /// so many. Those further in come later, and are not looked for longer than somebody would wait.
    pub fn offered_as(&self, name: &str, f: &Filter, most: usize) -> Result<Vec<Offer>> {
        const PATIENCE: Duration = Duration::from_millis(400);
        const PARTS: usize = 1000;
        let (began, name) = (Instant::now(), crate::words::fold(name.trim()));
        let fits = |n: &str| { let n = crate::words::fold(n); n.starts_with(&name) || n.match_indices(|c: char| !c.is_alphanumeric()).any(|(i, sign)| n[i + sign.len()..].starts_with(&name)) };
        // (a sort of things also by what else people call it)
        let called = |o: &Offer| fits(&o.name) || o.what == "sort" && Automatic::read(&o.id).is_some_and(|a| a.sort.names().skip(1).any(|n| fits(&n)));
        let mut found = vec![];
        let mut left: std::collections::VecDeque<(Option<Automatic>, String)> = [(None, String::new())].into();
        while let Some((of, under)) = left.pop_front().filter(|_| !name.is_empty() && found.len() < most && began.elapsed() < PATIENCE) {
            for mut o in self.offered(of.as_ref(), f, PARTS)? {
                if o.more {
                    left.push_back((Automatic::read(&o.id), if under.is_empty() { o.name.clone() } else { format!("{under}{PART}{}", o.name) }));
                }
                if called(&o) {
                    o.under = under.clone();
                    found.push(o);
                }
            }
        }
        found.truncate(most);
        Ok(found)
    }
    /// An automatic collection, or a part of one, as it is offered.
    pub fn offer(&self, a: &Automatic, f: &Filter) -> Result<Offer> {
        let f = Filter { collections: vec![a.to_string()], ..f.clone() };
        let tally = self.tallied(&f)?;
        let items = tally.values().sum();
        let mut o = Offer { id: a.to_string(), name: a.name(|s| self.source_name(s)), path: String::new(), under: String::new(), what: "sort", source: String::new(), items, more: false };
        match &a.at {
            At::All => {}
            At::Source(id, way) => {
                (o.what, o.source) = (if way.is_empty() { "source" } else { "place" }, id.clone());
                o.path = way.last().filter(|p| is_folder(p)).cloned().unwrap_or_default();
            }
            At::Folder(path) => (o.what, o.path) = ("folder", in_short(path)),
        }
        // from several sources, or of several forms: these are its parts
        let (mut from, mut kinds): (HashSet<u16>, HashSet<u8>) = Default::default();
        tally.keys().for_each(|(src, kind)| { from.insert(*src); kinds.insert(*kind); });
        o.more = items > 1 && (from.len() > 1 || kinds.len() > 1 && a.sort.parts().next().is_some() || self.lies_apart(&f)?);
        Ok(o)
    }
    /// Whether what passes a filter lies in several places, as far as some of it from everywhere says.
    fn lies_apart(&self, f: &Filter) -> Result<bool> {
        const EACH: usize = 8;
        let allowed = self.allowed(f, false)?;
        let zones = allowed.zones(|n, _| n);
        let some: Vec<u32> = zones.iter().step_by(zones.len().div_ceil(TASTED / EACH).max(1)).flat_map(|z| {
            let here: Vec<u32> = allowed.here(*z).map(|i| i.0).collect();
            let step = if zones.len() == 1 { here.len().div_ceil(TASTED) } else { here.len().div_ceil(EACH) };
            here.into_iter().step_by(step.max(1)).collect::<Vec<_>>()
        }).collect();
        self.store.apart(&some)
    }
    fn parts_of(&self, a: &Automatic, f: &Filter, most: usize) -> Result<Vec<Offer>> {
        let mut all = match &a.at {
            At::Folder(path) => self.folders_of(a, path, f, most)?,
            At::Source(id, way) => self.places_of(a, id, way, f)?,
            At::All => {
                let whole = self.tallied(&Filter { collections: vec![a.to_string()], ..f.clone() })?;
                let mut all = self.folders_of(a, "", f, most)?;
                let sources: HashSet<u16> = whole.keys().map(|k| k.0).collect();
                let sources: Vec<String> = self.all_sources().iter().filter(|s| s.1 != FILES && sources.contains(&s.0)).map(|s| s.1.clone()).collect();
                for id in sources {
                    all.push(self.offer(&a.of(At::Source(id, vec![])), f)?);
                }
                // one form of things says no more than all of them do
                let mut forms = a.sort.parts().map(|s| self.offer(&Automatic::all(s), f)).collect::<Result<Vec<_>>>()?;
                forms.retain(|o| o.items > 0);
                if forms.len() > 1 {
                    all.sort_by(|a, b| b.items.cmp(&a.items).then_with(|| a.name.cmp(&b.name)));
                    all.truncate(most);
                    forms.extend(all);
                    return Ok(forms);
                }
                if let [one] = &all[..] && one.items == whole.values().sum::<usize>() {
                    let one = Automatic::read(&one.id).filter(|_| one.more);
                    return one.map_or(Ok(vec![]), |one| self.parts_of(&one, f, most));
                }
                all
            }
        };
        all.sort_by(|a, b| b.items.cmp(&a.items).then_with(|| a.name.cmp(&b.name)));
        all.truncate(most);
        Ok(all)
    }
    /// The folders right in this one with files of a sort in them. In none: the outermost.
    fn folders_of(&self, a: &Automatic, path: &str, f: &Filter, most: usize) -> Result<Vec<Offer>> {
        let sources = if path.contains("://") { f.sources.clone() } else { vec![FILES.into()] };
        let f = Filter { collections: vec![Automatic::all(a.sort).to_string()], sources, ..f.clone() };
        let one = |f: Folder| {
            let one = a.of(At::Folder(folder(&f.path)));
            Offer { id: one.to_string(), name: one.name(|s| s.into()), path: in_short(&f.path), under: String::new(), what: "folder", source: String::new(), items: f.items, more: f.more }
        };
        Ok(self.folders(path, &f, 1, most)?.into_iter().map(one).collect())
    }
    /// The places right in one of a source that have things of a sort in them. One that only leads to another is passed
    /// over.
    fn places_of(&self, a: &Automatic, source: &str, way: &[String], f: &Filter) -> Result<Vec<Offer>> {
        let allowed = self.allowed(&Filter { collections: vec![a.of(At::Source(source.into(), vec![])).to_string()], ..f.clone() }, false)?;
        let passes = |i: &&u32| allowed.facts.brief(**i).is_some_and(|b| allowed.passes(**i, &b));
        let mut way = way.join(WAY);
        // each place that has something right in it, with how much
        let mut there: std::collections::BTreeMap<String, usize> = Default::default();
        for n in self.numbers(source).iter().enumerate().filter(|(_, is)| **is).map(|(n, _)| n as u16) {
            for (at, items) in self.ways(n)?.all.iter().filter(|(at, _)| **at == way || automatic::below(&way, at).is_some()) {
                let n = items.iter().filter(passes).count();
                if n > 0 {
                    *there.entry(at.clone()).or_default() += n;
                }
            }
        }
        loop {
            let itself = there.contains_key(&way);
            // by the next name on the way: how much there is, and in how many places
            let mut next: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
            for (rest, n) in there.iter().filter_map(|(at, n)| Some((automatic::below(&way, at)?, n))).filter(|(rest, _)| !rest.is_empty()) {
                let here = next.entry(rest.split(WAY).next().unwrap_or(rest)).or_default();
                *here = (here.0 + n, here.1 + 1);
            }
            let to = |name: &str| if way.is_empty() { name.to_string() } else { format!("{way}{WAY}{name}") };
            if let (false, 1, Some((name, (_, places)))) = (itself, next.len(), next.first_key_value()) {
                let on = to(name);
                if *places == 1 && there.contains_key(&on) {
                    return Ok(vec![]);
                }
                way = on;
                continue;
            }
            let one = |(name, (items, places)): (&&str, &(usize, usize))| {
                let one = a.of(At::Source(source.into(), to(name).split(WAY).map(String::from).collect()));
                Offer { id: one.to_string(), name: one.name(|s| s.into()), path: Some(name.to_string()).filter(|n| is_folder(n)).unwrap_or_default(), under: String::new(), what: "place", source: source.into(), items: *items, more: *places > 1 }
            };
            return Ok(next.iter().map(one).collect());
        }
    }
    /// These items are in other collections now: those of the set with this number. What is learned otherwise there is
    /// gone over.
    pub fn moved(&self, items: &[(u32, u16)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let facts = self.facts.view();
        let before: HashMap<u32, u16> = items.iter().filter_map(|(i, _)| Some((*i, facts.brief(*i)?.set))).collect();
        let moved = {
            let _together = self.changing.read();
            let moved = self.store.moved(items)?;
            moved.iter().try_for_each(|i| self.note(*i))?;
            moved
        };
        if self.config().collections.iter().any(|c| c.settings.contains_key("indexing")) {
            for some in moved.chunks(500) {
                let mut all = self.store.with_learned(some)?;
                all.retain(|(i, _)| before.get(&i.id).is_some_and(|set| self.config_for(&i.source, *set).indexing.learn != self.config_for(&i.source, i.set).indexing.learn));
                self.judge(&all)?;
            }
        }
        self.changed();
        Ok(())
    }

    // ---- what is known of all items

    /// Takes in what changed in the store alone (use was forgotten).
    pub fn reload(&self) -> Result<()> {
        self.catch_up()?;
        self.changed();
        Ok(())
    }
    /// Works out again what is known of the items that the store has noted.
    fn catch_up(&self) -> Result<()> {
        let mut after = -1;
        loop {
            let some = self.store.to_facts(after, 10_000)?;
            let Some(last) = some.last() else { return Ok(()) };
            after = *last as i64;
            some.iter().try_for_each(|i| self.note(*i))?;
        }
    }
    /// The same for the vectors: those of passages that are gone go too, and those that were lost are made again.
    fn catch_up_with(&self, v: &Vectors) -> Result<()> {
        let mut after = 0;
        loop {
            let some = self.store.to_vectors(after, 10_000)?;
            let Some(last) = some.last() else { return Ok(()) };
            after = last.0;
            let (gone, there): (Vec<_>, Vec<_>) = some.into_iter().partition(|s| s.1);
            v.remove(&gone.iter().map(|s| s.0).collect::<Vec<_>>());
            let there: Vec<u64> = there.into_iter().map(|s| s.0).collect();
            let has = v.having(&there);
            self.store.learn_these(&there.into_iter().filter(|c| !has.contains(c)).collect::<Vec<_>>())?;
        }
    }
    /// Writes down for sure what lies in files beside the store, which then need not remember what changed there.
    pub fn written(&self) -> Result<()> {
        let _alone = self.changing.write();
        let v = self.vectors();
        if self.behind.swap(false, Ordering::Relaxed) {
            self.catch_up().inspect_err(|_| self.behind.store(true, Ordering::Relaxed))?;
        }
        self.facts.flush()?;
        if let Some(v) = &v {
            v.flush()?;
        }
        self.changed_since.store(0, Ordering::Relaxed);
        // while there is no model, what it learned before still has to hear of what is gone
        self.store.written(v.is_some() || !self.dir.join("vectors").exists())
    }
    /// Works out again what lifts each item: after a change of settings, and now and then because time passes.
    pub fn refresh_lifts(&self) {
        self.facts.lift(Lifts::new(&self.config().ranking, &self.all_sources(), now()));
    }
    /// Looks again at what is used most, so that it is found by the first letters of its name, however many words begin
    /// with these.
    pub fn refresh_often(&self) -> Result<()> {
        const MOST: usize = 1000;
        let ids: Vec<u32> = self.foremost(&self.allowed(&Filter::default(), false)?, false, true, MOST).into_iter().map(|x| x.1).collect();
        let items: HashMap<u32, Item> = self.store.items(&ids)?.into_iter().map(|i| (i.id, i)).collect();
        self.words.set_often(ids.iter().filter_map(|i| Some(items.get(i)?.title.as_str())));
        Ok(())
    }
    fn note(&self, id: u32) -> Result<()> {
        self.changed_since.fetch_add(1, Ordering::Relaxed);
        self.facts.note(id, || self.store.brief(id)).inspect_err(|_| self.behind.store(true, Ordering::Relaxed))
    }
    pub fn items(&self) -> usize {
        let of = self.searched(&[]);
        self.store.tally().unwrap_or_default().iter().filter(|t| of.as_ref().is_none_or(|may| may.get(t.0 as usize) == Some(&true))).map(|t| t.3).sum()
    }

    // ---- taking in

    /// Keeps an item. Its words and vectors follow (`write_words`, `to_embed`).
    pub fn put(&self, src: u16, scan: i64, found: Found) -> Result<Put> {
        Ok(self.put_all(src, scan, vec![found])?.pop().unwrap_or(Put::Same))
    }
    /// Cuts something into passages, by the settings of its source and its collections.
    fn cut(&self, source: &str, mut found: Found) -> Result<Cut> {
        let set = self.store.set_of(&found.collections)?;
        let c = self.config_for(source, set);
        let sizes = Sizes { most: c.indexing.passage, overlap: c.indexing.overlap, built: c.indexing.passages != "length", ..Sizes::default() };
        let kind = found.kind.unwrap_or(Kind::File);
        let pieces = chunk::pieces(std::mem::take(&mut found.parts), Form::of(kind, &found.mime), sizes);
        let all: Vec<Passage> = pieces.iter().map(|p| Passage { text: &p.text, place: &p.place, picture: p.media.is_some() }).collect();
        let learn = worth::learned(kind, &found.title, &found.mime, &all, &c.indexing.learn);
        Ok(Cut { found, kind, pieces, learn, set })
    }
    /// The first passages of something as they would be kept, and whether each would be learned, to compare it with what is
    /// kept. It is not kept itself.
    pub fn as_if_kept(&self, source: &str, found: Found) -> Result<Vec<(Todo, bool)>> {
        let Cut { found: f, kind, pieces, learn, set } = self.cut(source, found)?;
        let item = Item {
            id: 0, source: source.into(), ext: f.ext, kind, title: f.title, open: f.open, place: f.place, author: f.author, people: f.people, created: f.created, modified: f.modified, added: now(), mime: f.mime, size: f.size,
            uses: 0, used: None, opens: 0, opened: None, starred: false, pinned: false, category: String::new(), keywords: vec![], summary: String::new(), extra: f.extra, hash: 0, set,
        };
        let all = pieces.into_iter().zip(learn).take(SAYS).zip(0..);
        Ok(all.map(|((p, learn), ord)| (Todo { chunk: Chunk { id: 0, item: 0, ord, text: p.text, place: p.place, media: p.media, page: p.page }, item: item.clone() }, learn)).collect())
    }
    /// The same for several at once, all of them or none: for a hundred together the disk writes about as much as for
    /// ten one by one.
    pub fn put_all(&self, src: u16, scan: i64, found: Vec<Found>) -> Result<Vec<Put>> {
        let free = fs4::available_space(&self.dir).map_or(u64::MAX, |b| b >> 20);
        ensure!(free >= self.config().indexing.keep_free_mb, "The disk has only {free} MB left, and Crowler takes in nothing new until there is more room on it.");
        let source = self.all_sources().iter().find(|s| s.0 == src).map_or(String::new(), |s| s.1.clone());
        let all: Vec<Cut> = found.into_iter().map(|f| self.cut(&source, f)).collect::<Result<_>>()?;
        let _together = self.changing.read();
        let done = self.store.put(src, scan, &all)?;
        if let Some(v) = &*self.vectors.read() {
            v.remove(&done.iter().flat_map(|d| d.gone.iter().copied()).collect::<Vec<_>>());
        }
        done.iter().try_for_each(|d| self.note(d.id))?;
        if done.iter().any(|d| d.put != Put::Same) {
            self.changed();
        }
        Ok(done.into_iter().map(|d| d.put).collect())
    }

    pub fn remove(&self, items: &[u32]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let _together = self.changing.read();
        let gone = self.store.remove(items)?;
        if let Some(v) = &*self.vectors.read() {
            v.remove(&gone);
        }
        items.iter().try_for_each(|i| self.note(*i))?;
        self.changed();
        Ok(())
    }
    pub fn remove_source(&self, id: &str) -> Result<usize> {
        let (src, mut last, mut n) = (self.store.source(id)?, 0, 0);
        loop {
            let some = self.store.items_of(src, last, 500)?;
            let Some(l) = some.last() else { break };
            last = *l;
            self.remove(&some)?;
            n += some.len();
        }
        self.store.source_anew(src)?;
        Ok(n)
    }

    pub fn opened(&self, id: u32, words: &str) -> Result<()> {
        let _together = self.changing.read();
        self.store.opened(id, &typed_key(words))?;
        self.note(id)?;
        self.changed();
        Ok(())
    }
    pub fn pin(&self, id: u32, on: bool) -> Result<()> {
        let _together = self.changing.read();
        self.store.pin(id, on)?;
        self.note(id)?;
        self.changed();
        Ok(())
    }
    pub fn set_uses(&self, src: u16, uses: &[(String, u32, Option<Millis>)]) -> Result<()> {
        let _together = self.changing.read();
        self.store.set_uses(src, uses)?.iter().try_for_each(|i| self.note(*i))
    }

    // ---- words

    /// Puts waiting items into the word index, so many passages at a time. Returns how many; 0 when all are in.
    pub fn write_words(&self, most: u32) -> Result<usize> {
        /// Where very many wait, those that are read in this time are written down together.
        const TOGETHER: Duration = Duration::from_secs(3);
        // what has to be done to everything again is noted on the way, a little ahead
        let steps = self.store.go_on(TOGETHER / 6)?;
        let (all, tz) = (self.about(), jiff::tz::TimeZone::system());
        let (began, mut done) = (Instant::now(), vec![]);
        let mut next = || -> Result<Option<Vec<Whole>>> {
            let todo = if began.elapsed() < TOGETHER { self.store.to_words(done.last().map_or(0, |d: &(u32, u32)| d.0), most)? } else { vec![] };
            if todo.is_empty() {
                return Ok(None);
            }
            let some = self.store.whole(&todo.iter().map(|t| t.0).collect::<Vec<_>>())?;
            done.extend(todo);
            Ok(Some(some))
        };
        self.words.write(std::iter::from_fn(|| next().transpose()), |i| describe(i, &self.source_name(&i.source), &all, &tz))?;
        if done.is_empty() {
            return Ok(steps);
        }
        self.store.words_done(&done)?;
        self.changed();
        if self.changed_since.load(Ordering::Relaxed) > CHANGES {
            self.written()?;
        }
        Ok(done.len())
    }
    /// What is said of an item with its words.
    fn about(&self) -> About {
        if self.of_app { of_an_app() } else { About::default() }
    }
    /// Lets go of memory and tidies the journal, when nothing more comes in for now.
    pub fn rest(&self) -> Result<()> {
        self.words.rest();
        self.ways.lock().clear();
        self.written()?;
        self.store.settle()
    }

    // ---- meaning

    /// Opens the vectors of this model. When they are of another one, or do not match what is kept, the missing
    /// ones are marked to be made.
    pub fn set_model(&self, model: &str, dims: usize) -> Result<()> {
        let c = self.config();
        let keep = if c.meaning.dims == 0 { dims } else { c.meaning.dims.min(dims) };
        let facts = self.facts.view();
        let of = |i: u32| facts.brief(i).map_or((0, 0), |b| (b.src, b.kind));
        let (v, _) = Vectors::open(&self.dir.join("vectors"), model, Shape::new(keep, c.meaning.bits), &of)?;
        if v.unsure() {
            self.compare_with(&v)?;
        }
        // what changed until now was noted; from here on the vectors hear of it themselves
        let alone = self.changing.write();
        self.catch_up_with(&v)?;
        self.next_turn(|now| *now = Some(Arc::new(v)));
        drop(alone);
        self.changed();
        Ok(())
    }
    /// Goes through all passages and all vectors, so that each passage that is said to have one has it, and no other.
    fn compare_with(&self, v: &Vectors) -> Result<()> {
        const SOME: u32 = 20_000;
        let (mut after, mut has) = (0, 0);
        loop {
            let some = self.store.with_vector(after, SOME)?;
            let Some(last) = some.last() else { break };
            after = last.0;
            let said: Vec<u64> = some.iter().filter(|s| s.1).map(|s| s.0).collect();
            let real = v.having(&said);
            let (there, lost): (Vec<u64>, Vec<u64>) = said.into_iter().partition(|c| real.contains(c));
            has += there.len();
            self.store.learn_these(&lost)?;
        }
        if v.len() > has {
            v.each(SOME as usize, |some| {
                let known: HashSet<u64> = self.store.having_vector(some)?.into_iter().collect();
                v.remove(&some.iter().copied().filter(|c| !known.contains(c)).collect::<Vec<_>>());
                Ok(())
            })?;
        }
        v.flush()?;
        v.sure()
    }
    /// Another model is coming: what it makes of a question cannot be compared with the vectors of the one before.
    pub fn no_model(&self) {
        self.next_turn(|now| *now = None);
    }
    /// From here on vectors are made in another way. Waits for those that are just being put in.
    fn next_turn(&self, f: impl FnOnce(&mut Option<Arc<Vectors>>)) {
        let mut now = self.vectors.write();
        self.turn.fetch_add(1, Ordering::Relaxed);
        f(&mut now);
    }
    /// Changes when vectors are made in another way: by another model, or with other words about each item.
    pub fn turn(&self) -> u64 {
        self.turn.load(Ordering::Relaxed)
    }
    pub fn vectors(&self) -> Option<Arc<Vectors>> {
        self.vectors.read().clone()
    }
    pub fn to_embed(&self, most: u32, pictures: Option<bool>) -> Result<Vec<Todo>> {
        self.store.to_embed(most, pictures)
    }
    /// The words in these pictures, which come after what was known of each; none for one that was not to be read.
    pub fn pictures_read(&self, all: &[(u64, Option<String>)]) -> Result<()> {
        let _together = self.changing.read();
        let without = self.store.pictures_read(all)?;
        if let Some(v) = &*self.vectors.read() {
            v.remove(&without);
        }
        if all.iter().any(|(_, words)| words.as_ref().is_some_and(|w| !w.is_empty())) {
            self.changed();
        }
        Ok(())
    }
    /// Goes over some of what is kept, when the settings (or another Crowler) now say otherwise what is worth learning.
    /// Vectors that are no longer wanted go, and what is wanted now waits for one. False when all of it is done.
    pub fn go_over(&self, most: u32) -> Result<bool> {
        if self.gone_over.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let rule = rule(&self.config());
        let at = match self.store.get(GONE_OVER)? {
            Some(s) if s == rule => {
                self.gone_over.store(true, Ordering::Relaxed);
                return Ok(false);
            }
            s => s.and_then(|s| s.strip_prefix(&rule)?.trim().parse().ok()).unwrap_or(0),
        };
        let some = self.store.gone_over(at, most)?;
        self.judge(&some)?;
        // the settings may have changed meanwhile: it then begins again by itself, since the rule is another
        self.store.set(GONE_OVER, &some.last().map_or(rule.clone(), |(i, _)| format!("{rule} {}", i.id)))?;
        Ok(true)
    }
    /// Sees to it that of these items just what is worth learning is learned. Each comes with its passages, and with whether
    /// they are now.
    fn judge(&self, some: &[(Item, Vec<(Chunk, Option<bool>)>)]) -> Result<()> {
        let (mut learn, mut leave) = (vec![], vec![]);
        for (item, chunks) in some {
            let c = self.config_for(&item.source, item.set);
            let all: Vec<Passage> = chunks.iter().map(|(c, _)| Passage { text: &c.text, place: &c.place, picture: c.media.is_some() }).collect();
            for (want, (c, is)) in worth::learned(item.kind, &item.title, &item.mime, &all, &c.indexing.learn).into_iter().zip(chunks) {
                match is {
                    Some(true) if !want => leave.push(c.id),
                    Some(false) if want => learn.push(c.id),
                    _ => {}
                }
            }
        }
        self.store.leave_these(&leave)?;
        self.store.learn_these(&learn)?;
        if let Some(v) = self.vectors() {
            v.remove(&leave);
        }
        Ok(())
    }
    /// What the meaning model is given for a passage: what it is part of, then its text.
    pub fn passage(&self, t: &Todo) -> String {
        let c = self.config();
        let head = describe(&t.item, &self.source_name(&t.item.source), &c.meaning.about, &jiff::tz::TimeZone::system());
        let line = |s: &str| if s.is_empty() { String::new() } else { format!("{s}\n") };
        format!("{}{}\n{}{}{}", c.meaning.passage_prefix, t.item.title, line(&head), line(&t.chunk.place), t.chunk.text)
    }
    /// The words before and after a picture given to the meaning model. The words before say that it is something
    /// to be found; without them a picture lands far from its descriptions.
    pub fn around(&self, t: &Todo) -> (String, String) {
        let c = self.config();
        let head = describe(&t.item, &self.source_name(&t.item.source), &c.meaning.about, &jiff::tz::TimeZone::system());
        let words: String = t.chunk.text.chars().take(600).collect();
        let after = [&t.item.title, &head, &t.chunk.place, &words].into_iter().filter(|w| !w.is_empty()).map(|w| format!("\n{w}")).collect();
        (c.meaning.passage_prefix.clone(), after)
    }
    /// Keeps vectors made for passages; those without one (it could not be made) are not asked for again. They count
    /// only in the `turn` they were begun in.
    pub fn embedded(&self, turn: u64, made: &[(u64, u32, bool, Option<Vec<f32>>)]) -> Result<()> {
        let _together = self.changing.read();
        let now = self.vectors.read();
        let Some(v) = now.as_ref().filter(|_| self.turn() == turn) else { return Ok(()) };
        let facts = self.facts.view();
        let of = |i: u32| facts.brief(i).map_or((0, 0), |b| (b.src, b.kind));
        let new: Vec<New> = made.iter().filter_map(|(c, i, p, x)| x.as_ref().map(|x| New { chunk: *c, item: *i, picture: *p, src: of(*i).0, kind: of(*i).1, vector: x })).collect();
        v.put(&new)?;
        self.changed_since.fetch_add(new.len(), Ordering::Relaxed);
        // passages that changed while the model looked at them, or are left out now, and those it can make nothing of
        let mut without = self.store.embedded(&new.iter().map(|n| n.chunk).collect::<Vec<_>>(), true)?;
        let cannot: Vec<u64> = made.iter().filter(|m| m.3.is_none()).map(|m| m.0).collect();
        self.store.embedded(&cannot, false)?;
        without.extend(cannot);
        v.remove(&without);
        self.changed();
        Ok(())
    }

    /// Keeps the vectors quick to search when there are very many: one step of it, beside which all else goes on. False
    /// when nothing is left to do.
    pub fn sort(&self, idle: bool, go_on: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
        let Some(v) = self.vectors() else { return Ok(false) };
        let c = self.config();
        // few are compared one by one as quickly
        let from = if v.sorted().is_empty() { c.meaning.quick_from.max(TO_SORT) } else { TO_SORT };
        if c.meaning.search == "exact" { Ok(false) } else { v.sort(from, idle, go_on) }
    }

    /// Now and then: time passed, room can be won back, a better dictionary learned. What takes long stops when
    /// `go_on` says no, and is taken up again the next time.
    pub fn tidy(&self, go_on: &(dyn Fn() -> bool + Sync)) -> Result<()> {
        self.refresh_lifts();
        self.refresh_often()?;
        if let Some(v) = self.vectors() {
            if let Err(e) = (|| { while go_on() && self.sort(true, go_on)? {} Ok::<_, anyhow::Error>(()) })() {
                tracing::warn!("the vectors stay as they are: {e:#}");
            }
            v.tidy()?;
        }
        self.written()?;
        self.words.tidy(go_on)?;
        let packed = self.store.learn(400, 2).and_then(|_| self.store.repack(go_on));
        // also when that did not work: the journal it left is emptied
        self.store.compact().and(packed)
    }
    /// Learns from the first texts while the many are still coming in, so that those are packed small at once.
    pub fn learn_soon(&self) -> Result<()> {
        self.store.learn(3000, 10).map(drop)
    }

    /// Bytes on the disk: store, words, vectors, kept pictures.
    pub fn size(&self) -> [u64; 4] {
        let store = ["crowler.db", "crowler.db-wal", "facts", "zones"].iter().map(|f| std::fs::metadata(self.dir.join(f)).map_or(0, takes)).sum();
        let mut kept = self.kept_size.lock();
        if kept.is_none_or(|k| k.0 < Instant::now()) {
            // the longer it takes, the more seldom
            let (began, size) = (Instant::now(), room(&self.kept()));
            *kept = Some((Instant::now() + Duration::from_secs(20) + began.elapsed() * 50, size));
        }
        [store, room(&self.dir.join("words")), room(&self.dir.join("vectors")), kept.map_or(0, |k| k.1)]
    }

    // ---- searching

    /// `found`: only what the word index and the vectors find will be asked about, and not what is just coming in.
    fn allowed(&self, f: &Filter, found: bool) -> Result<Allowed> {
        let (kinds, sources) = self.wanted(f);
        let bits = sources.as_ref().map_or(u32::MAX, |s| bits(s));
        let known = found.then(|| crate::lexical::Known {
            kinds,
            sources: sources.as_ref().map(|may| self.all_sources().iter().filter(|(n, _)| may.get(*n as usize) == Some(&true)).map(|(_, id)| id.clone()).collect()),
        });
        let mut within = self.folders_among(&f.collections);
        if within.len() < f.collections.len() {
            within.clear();
        }
        // what a single automatic collection asks beside its kinds and sources is asked of the marks with the rest
        let mut asked = std::borrow::Cow::Borrowed(f);
        let mut there = None;
        if let ([_], [one]) = (&f.collections[..], &self.automatic_among(&f.collections)[..]) {
            match &one.at {
                At::Folder(path) => within.push(path.clone()),
                At::Source(id, way) if !way.is_empty() => there = Some(self.placed(id, &way.join(WAY))?),
                _ => {}
            }
            if !one.sort.endings.is_empty() && f.exts.is_empty() {
                asked.to_mut().exts = one.sort.endings.iter().map(|e| e.to_string()).collect();
            } else if !one.sort.endings.is_empty() {
                let these = self.items_of(&Automatic::all(one.sort))?;
                there = these.map(|t| there.map_or_else(|| (*t).clone(), |o: Items| o.and(&t)));
            }
        }
        let (mut only, places) = self.words.passing(&asked, &within, known.as_ref())?.unzip();
        if let Some(there) = there {
            only = Some(Arc::new(only.map_or(there.clone(), |o: Arc<Items>| o.and(&there))));
        }
        let scope = self.scope(f)?;
        // what is in a small collection is soon named one by one, and then nothing else has to be looked at
        if let Some(s) = scope.as_ref().filter(|s| !s.all && s.sorted.is_empty()) {
            let numbers = |of: &[bool]| of.iter().enumerate().filter(|(_, may)| **may).map(|(i, _)| i as u16).collect::<Vec<_>>();
            let n = s.folders.as_ref().map_or(0, |f| f.len()) + self.store.tally()?.iter().filter(|t| s.some.has(t.0, t.2)).map(|t| t.3).sum::<usize>();
            if n <= NAMED && only.as_ref().is_none_or(|o: &Arc<Items>| o.len() > n) {
                let mut these: Items = self.store.items_in(&numbers(&s.some.sets), &numbers(&s.some.sources))?.into_iter().collect();
                if let Some(f) = &s.folders {
                    these = these.or(f);
                }
                only = Some(Arc::new(only.map_or(these.clone(), |o| o.and(&these))));
            }
        }
        let lifts = self.ranked_by(f);
        let facts = if lifts.ranking == self.config().ranking { self.facts.view() } else { self.facts.view_by(Lifts::new(&lifts.ranking, &self.all_sources(), now())) };
        Ok(Allowed { asked: facts.asking(), facts, kinds, sources, bits, scope, after: f.after.unwrap_or(Millis::MIN), before: f.before.unwrap_or(Millis::MAX), pinned: f.pinned, looks: f.looks, only, places, named: false })
    }

    fn read(&self, r: &Request) -> Query {
        if r.as_is { query::as_is(&r.text, r.typing, &Zoned::now()) } else { query::read(&r.text, &self.known(), r.typing, &Zoned::now()) }
    }

    /// What the meaning model should be given for this search; none when there is nothing to compare.
    pub fn question(&self, r: &Request) -> Option<String> {
        let q = self.read(r);
        let c = self.config();
        (q.plain.trim().chars().count() > 2 && c.ranking.meaning > 0.0).then(|| format!("{}{}", c.meaning.query_prefix, q.plain))
    }

    pub fn search(&self, r: &Request, question: Option<&[f32]>) -> Result<Answer> {
        let t = Instant::now();
        let q = self.read(r);
        let filter = q.filter.clone().and(&r.filter);
        let blank = q.words.is_empty() && q.phrases.is_empty();
        let browsed = blank && (r.picture.is_empty() || question.is_none());
        let mut allowed = self.allowed(&filter, !browsed)?;
        if !r.only.is_empty() {
            allowed.named = true;
            let these: Items = r.only.iter().copied().collect();
            allowed.only = Some(Arc::new(match &allowed.only {
                Some(only) => only.and(&these),
                None => these,
            }));
        }
        let limit = if r.limit == 0 { 40 } else { r.limit.min(2000) };
        if browsed {
            return self.browse(&q, filter, &allowed, limit);
        }
        let c = self.ranked_by(&filter);
        let most = (limit * 4).max(300);

        let meant = self.words.meant(&q);
        let by_words = if c.ranking.words > 0.0 && !blank { self.words.find(&q, &meant, most, &allowed)? } else { vec![] };
        let words_took = t.elapsed();

        let mut near = match (question, self.vectors()) {
            (Some(v), Some(vs)) => self.near(&vs, v, most, &allowed, None)?,
            _ => Near::default(),
        };
        if allowed.looks {
            near.texts.clear();
        }
        let near_took = t.elapsed();

        let mut a = self.order(&q, &meant, by_words, near, question, &allowed, limit, &c)?;
        a.understood = understood(&q, &meant, filter);
        a.took = [words_took.as_secs_f32() * 1e3, (near_took - words_took).as_secs_f32() * 1e3, (t.elapsed() - near_took).as_secs_f32() * 1e3];
        Ok(a)
    }

    /// The nearest by meaning of what may be found, but for one item.
    fn near(&self, vs: &Vectors, v: &[f32], most: usize, allowed: &Allowed, but: Option<u32>) -> Result<Near> {
        if let Some(passages) = self.few(vs.len(), allowed, but)? {
            return Ok(vs.among(v, most, &passages));
        }
        let m = &self.config().meaning;
        let quick = match m.search.as_str() {
            "exact" => false,
            "quick" => true,
            _ => vs.len() >= m.quick_from,
        };
        let rest = Rest(allowed, but);
        Ok(vs.search(v, most, quick, &Only { kinds: allowed.kinds, sources: allowed.sources.as_deref(), item: (allowed.asks() || but.is_some()).then_some(&rest) }))
    }

    /// The passages of what may be found but for one item, when a filter leaves so few that it takes less to compare each
    /// than to look for them among `all` there are.
    fn few(&self, all: usize, allowed: &Allowed, but: Option<u32>) -> Result<Option<Vec<u64>>> {
        // the more of all may be found, the sooner the nearest of them are; the more there are of them, the longer it takes
        // to compare each. For about so many both take the same
        let most = ((all as f64).sqrt() as usize * 2).max(2000);
        let Some(only) = &allowed.only else { return Ok(None) };
        let passes = |i: u32| Some(i) != but && allowed.facts.brief(i).is_some_and(|b| allowed.passes(i, &b));
        if let Some(places) = allowed.places.as_ref().filter(|p| p.iter().map(|p| p.passages.len()).sum::<usize>() <= most)
            && let Some(all) = self.words.at(places)
        {
            allowed.facts.expect(all.iter().map(|p| p.0), &allowed.asked);
            return Ok(Some(all.into_iter().filter(|p| passes(p.0)).map(|p| p.1).collect()));
        }
        // in the store they are looked up one by one
        if only.len() > NAMED {
            return Ok(None);
        }
        allowed.facts.expect(only.iter(), &allowed.asked);
        self.store.passages_of(&only.iter().filter(|i| passes(*i)).collect::<Vec<_>>(), most)
    }

    #[allow(clippy::too_many_arguments)]
    fn order(&self, q: &Query, meant: &[Meant], by_words: Vec<best::Hit>, near: Near, question: Option<&[f32]>, allowed: &Allowed, limit: usize, c: &Config) -> Result<Answer> {
        /// Why an item is considered.
        #[derive(Default, Clone, Copy)]
        struct Cand {
            words: Option<best::Hit>,
            /// Passage and how sure its likeness is.
            text: Option<(u64, f32)>,
            picture: Option<(u64, f32)>,
        }
        let mut cands: HashMap<u32, Cand> = HashMap::new();
        for h in &by_words {
            cands.entry(h.item).or_default().words = Some(*h);
        }
        for (list, picture) in [(&near.texts, false), (&near.pictures, true)] {
            for h in list {
                let s = rank::sure(h.score, &near.spread(picture, h.item));
                if s < 0.02 {
                    continue;
                }
                let e = cands.entry(h.item).or_default();
                let e = if picture { &mut e.picture } else { &mut e.text };
                if e.is_none_or(|x| x.1 < s) {
                    *e = Some((h.chunk, s));
                }
            }
        }
        // a first rough order, so that only the likely ones are read from the store
        allowed.expect(&mut cands.keys().copied());
        let top = by_words.first().map_or(1.0, |h| h.score.max(1e-3));
        let mut rough: Vec<(u32, f32)> = cands
            .iter()
            .filter_map(|(i, x)| {
                let lift = allowed.lift(*i)?;
                let sure = x.text.map_or(0.0, |t| t.1).max(x.picture.map_or(0.0, |t| t.1));
                Some((*i, x.words.map_or(0.0, |h| h.score / top).max(sure) + 0.3 * sure * lift.exp()))
            })
            .collect();
        rough.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        rough.truncate((limit * 2).max(160));

        let ids: Vec<u32> = rough.iter().map(|r| r.0).collect();
        let items: Vec<Item> = self.store.items(&ids)?;
        let want: Vec<u64> = ids.iter().flat_map(|i| { let x = &cands[i]; [x.words.map(|w| w.chunk), x.text.map(|t| t.0), x.picture.map(|t| t.0)] }).flatten().filter(|c| *c > 0).collect::<HashSet<_>>().into_iter().collect();
        let mut chunks: HashMap<u64, Chunk> = self.store.chunks(&want)?.into_iter().map(|c| (c.id, c)).collect();
        let look = Lookup::new(q, meant);
        let typed = typed_key(&q.plain);
        let picked = rank::picked(&typed, &self.store.picks(&typed)?, now());
        let (all, tz, t) = (self.about(), jiff::tz::TimeZone::system(), now());
        // what the model was not shown is not unlike the question: nobody knows, so its meaning counts as much as its
        // words do. Less puts it too far down, more puts it before better answers (docs/bench/words-only.txt)
        let vectors = self.vectors().filter(|_| near.any());
        let seen = vectors.as_ref().map(|v| v.having(&want));
        let unseen = |chunk: u64| chunk > 0 && seen.as_ref().is_some_and(|s| !s.contains(&chunk));

        let mut hits: Vec<Hit> = items
            .into_par_iter()
            .with_min_len(8)
            .filter_map(|item| {
                let x = cands[&item.id];
                let lift = allowed.lift(item.id)?;
                let fits = rank::fits(q, &item);
                let from = if self.of_app { String::new() } else { self.source_name(&item.source) };
                let about = describe(&item, "", &all, &tz) + " " + &from;
                // the passage found by its words, and the one found by its meaning: the better one is shown
                let mut best: Option<(f32, rank::Fit, Option<&Chunk>, f32)> = None;
                let mut seen = vec![];
                for id in [x.text.map(|t| t.0), x.words.map(|w| w.chunk), x.picture.map(|p| p.0)].into_iter().flatten() {
                    if seen.contains(&id) {
                        continue;
                    }
                    seen.push(id);
                    let piece = chunks.get(&id);
                    // one passage or picture can be found in several ways, and each counts
                    let sure = [x.text, x.picture].into_iter().flatten().filter(|t| t.0 == id).map(|t| t.1).fold(0.0, f32::max);
                    let fit = look.fit(&item, &about, piece.map_or("", |p| &p.text), &fits);
                    let s = rank::together(&c.ranking, q, fit.score, if unseen(id) { fit.score } else { sure });
                    if best.as_ref().is_none_or(|b| s > b.0) {
                        best = Some((s, fit, piece, sure));
                    }
                }
                let (mut score, mut fit, mut piece, sure) = best?;
                if fit.lacks_phrase {
                    // it may stand in another passage
                    let other = self.store.chunks_of(item.id, 0, 400).ok()?.into_iter().find(|c| !look.fit(&item, &about, &c.text, &fits).lacks_phrase)?;
                    fit = look.fit(&item, &about, &other.text, &fits);
                    score = rank::together(&c.ranking, q, fit.score, sure);
                    let shown = look.show(&other.text, 220);
                    return Some(self.hit(item, Some(&other), shown, score, lift, fit, sure, &picked, &fits, q, &c.ranking, t));
                }
                // a picture has little text of its own to show: its words will do
                if piece.is_some_and(|p| p.text.is_empty()) && let Some(w) = x.words.and_then(|w| chunks.get(&w.chunk)).filter(|w| !w.text.is_empty()) {
                    piece = Some(w);
                }
                Some(self.hit(item, piece, vec![], score, lift, fit, sure, &picked, &fits, q, &c.ranking, t))
            })
            .collect();
        hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.date.cmp(&a.date)).then(a.item.id.cmp(&b.item.id)));
        // what is far behind the best says nothing; what the user puts last is still there
        let least = if allowed.named { 0.0 } else { 0.06 };
        let floor = |best: f32| (best * 0.2).max(least);
        let (score, fits) = (floor(hits.first().map_or(0.0, |h| h.score)), floor(hits.iter().map(|h| h.fits).fold(0.0, f32::max)));
        hits.retain(|h| h.score >= score || h.fits >= fits);

        let mut hits = if self.of_app { hits } else { once(hits) };
        varied(&mut hits, c.ranking.variety);
        let mut a = Answer::default();
        for h in &hits {
            match a.groups.iter_mut().find(|g| g.0 == h.group) {
                Some(g) => g.1 += 1,
                None => a.groups.push((h.group, 1)),
            }
            match a.sources.iter_mut().find(|g| g.0 == h.item.source) {
                Some(g) => g.1 += 1,
                None => a.sources.push((h.item.source.clone(), 1)),
            }
        }
        hits.truncate(limit);
        // the overview of a long document says which one it is, not where in it to look: that the passage does that
        // fits best, of those that come nearest. One that is asked for by its name alone is meant as a whole
        let named = |title: &str| {
            let by: HashSet<usize> = crate::words::Words::of(title).iter().flat_map(|w| look.hits(w.text)).map(|x| x.0).collect();
            !q.words.is_empty() && q.words.iter().enumerate().all(|(i, w)| w.common || by.contains(&i))
        };
        let mut vague: Vec<&mut Hit> = hits.iter_mut().filter(|h| h.place == OVERVIEW && !named(&h.item.title)).collect();
        let others: Vec<u64> = match (question, &vectors) {
            (Some(_), Some(_)) => self.store.passages_of(&vague.iter().map(|h| h.item.id).collect::<Vec<_>>(), usize::MAX)?.unwrap_or_default(),
            _ => vec![],
        };
        let mut alike: HashMap<u32, Vec<(f32, u64)>> = vague.iter().map(|h| (h.item.id, vec![])).collect();
        for (n, _) in question.zip(vectors.as_ref()).map_or(vec![], |(q, v)| v.compare(q, &others)) {
            alike.entry(n.item).or_default().push((n.score, n.chunk));
        }
        for h in &vague {
            let near = alike.entry(h.item.id).or_default();
            near.retain(|x| x.1 != h.chunk);
            near.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            near.truncate(8);
            let by_words = cands[&h.item.id].words.map(|w| w.chunk).filter(|c| *c > 0 && *c != h.chunk && !near.iter().any(|x| x.1 == *c));
            near.extend(by_words.map(|c| (f32::MIN, c)));
        }
        let mut better: HashMap<u32, Vec<Chunk>> = HashMap::new();
        for p in self.store.chunks(&alike.values().flatten().map(|x| x.1).collect::<Vec<_>>())? {
            better.entry(p.item).or_default().push(p);
        }
        for h in &mut vague {
            let (near, fits, spread) = (&alike[&h.item.id], rank::fits(q, &h.item), near.spread(false, h.item.id));
            let sure = |p: &Chunk| near.iter().find(|x| x.1 == p.id && x.0 > f32::MIN).map_or(0.0, |x| rank::sure(x.0, &spread));
            let fit = |p: &Chunk| rank::together(&c.ranking, q, look.fit(&h.item, "", &p.text, &fits).score, sure(p));
            let Some(p) = better.remove(&h.item.id).unwrap_or_default().into_iter().map(|p| (fit(&p), p)).max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.ord.cmp(&a.1.ord))).map(|x| x.1) else { continue };
            (h.chunk, h.ord, h.place, h.picture) = (p.id, p.ord, p.place.clone(), p.media.is_some());
            chunks.insert(p.id, p);
        }
        // what is shown is only made for those that are
        hits.par_iter_mut().with_min_len(8).for_each(|h| {
            if h.text.is_empty() {
                let own = chunks.get(&h.chunk).map_or("", |p| &p.text);
                let asked_for = h.why.iter().any(|w| matches!(w, Why::Text { .. }));
                h.text = look.show(&shown(&h.item, own, asked_for), 220);
            }
            h.title = if meant.is_empty() { vec![h.item.title.clone()] } else { look.show(&h.item.title, 400) };
        });
        a.results = hits;
        Ok(a)
    }

    /// A result, still without its title.
    #[allow(clippy::too_many_arguments)]
    fn hit(&self, item: Item, piece: Option<&Chunk>, text: Vec<String>, relevance: f32, lift: f32, fit: rank::Fit, sure: f32, picked: &HashMap<u32, (f32, u32)>, fits: &[bool], q: &Query, r: &crate::config::Ranking, t: Millis) -> Hit {
        let mut up = lift;
        let mut why = vec![];
        if fit.in_title {
            why.push(Why::Title);
        }
        if !fit.in_text.is_empty() {
            why.push(Why::Text { words: fit.in_text.clone() });
        } else if !fit.in_told.is_empty() {
            why.push(Why::Told { words: fit.in_told.clone() });
        }
        let picture = piece.is_some_and(|p| p.media.is_some());
        if sure > 0.35 {
            why.push(if picture { Why::Looks { how: sure } } else { Why::Meaning { how: sure } });
        }
        if let Some((s, n)) = picked.get(&item.id) {
            up += r.picked * 0.7 * s;
            why.push(Why::Picked { times: *n });
        }
        for (h, _) in q.hints.iter().zip(fits).filter(|(_, f)| **f) {
            up += 0.25;
            if !matches!(h.what, HintKind::Kinds(..)) {
                why.push(Why::Fits { what: h.said.clone() });
            }
        }
        let times = item.uses + item.opens;
        if times > 1 && r.used > 0.0 {
            why.push(Why::Used { times, last: item.used.max(item.opened).filter(|u| *u > 0) });
        }
        let date = item.date();
        if (t - date).abs() < 3 * 86_400_000 && r.fresh > 0.0 {
            why.push(Why::New { at: date });
        }
        if item.pinned {
            why.push(Why::Pinned);
        } else if item.starred {
            why.push(Why::Starred);
        }
        Hit {
            group: item.kind.group(),
            source_name: self.source_name(&item.source),
            collections: self.collections_of(&item),
            title: vec![],
            text,
            chunk: piece.map_or(0, |p| p.id),
            ord: piece.map_or(0, |p| p.ord),
            place: piece.map_or(String::new(), |p| p.place.clone()),
            picture,
            date,
            score: relevance * up.clamp(-4.0, 1.3).exp(),
            fits: relevance,
            why,
            also: vec![],
            item,
        }
    }

    /// The items worth most when nothing is looked for, the best first: the newest, or what is used most. `bare`: of all
    /// there are.
    fn foremost(&self, allowed: &Allowed, newest: bool, bare: bool, most: usize) -> Vec<(f64, u32)> {
        /// So many zones are gone through at most, those first that can hold what is worth most. Where that says little,
        /// as with the days of a year long ago in an index of very many millions, some others may be a little newer.
        const LOOKED_AT: usize = 1 << 14;
        /// What is worth no more than this above another is no better.
        const SAME: f64 = 1e-4;
        let (t, facts) = (now(), &allowed.facts);
        let pinned = |flags: u8| if flags & PINNED != 0 { 1e6 } else { 0.0 };
        let lately = |last: Millis| if last > 0 { 2.0 * 0.5f64.powf((t - last).max(0) as f64 / 86_400_000.0 / 7.0) } else { 0.0 };
        let worth = |b: &Brief| {
            let last = b.used().max(b.opened());
            // a folder is new each time something in it changes: it says nothing unless it was opened
            if bare && last == 0 && Kind::ALL.get(b.kind as usize) == Some(&Kind::Folder) {
                return None;
            }
            Some(if newest { b.date().min(t + 86_400_000) as f64 / 60_000.0 + pinned(b.flags) } else { facts.lifts.standing(b) as f64 + lately(last) })
        };
        let mut all: Vec<(f64, u32)> = vec![];
        // the neighbours of which one can be worth most come first, until no other can be among the best
        let mut zones: Vec<(f64, usize)> = allowed.zones(|n, z| (if newest { z.newest().min(t + 86_400_000) as f64 / 60_000.0 + pinned(z.flags) } else { facts.most(n).ln() as f64 + 1e-6 + lately(z.last()) }, n));
        let first = |a: &(f64, usize), b: &(f64, usize)| b.0.total_cmp(&a.0);
        if zones.len() > LOOKED_AT {
            zones.select_nth_unstable_by(LOOKED_AT, first);
            zones.truncate(LOOKED_AT);
        }
        zones.sort_unstable_by(first);
        let mut at = 0;
        while at < zones.len() {
            let round = &zones[at..(at + at.max(32)).min(zones.len())];
            all.par_extend(round.par_iter().flat_map_iter(|(_, n)| allowed.here(*n).filter_map(|(i, b)| Some((worth(&b)?, i)))));
            if all.len() > most {
                all.select_nth_unstable_by(most, |a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
                all.truncate(most);
            }
            at += round.len();
            let least = if all.len() < most { f64::MIN } else { all.iter().map(|a| a.0).fold(f64::MAX, f64::min) };
            // what was never used is mostly worth the same
            if zones.get(at).is_some_and(|z| z.0 < least + if newest { 0.0 } else { SAME }) {
                break;
            }
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        all
    }

    /// Nothing to look for, only filters (or nothing at all): the newest, or the most used.
    fn browse(&self, q: &Query, filter: Filter, allowed: &Allowed, limit: usize) -> Result<Answer> {
        let c = self.ranked_by(&filter);
        let newest = !filter.is_empty() || c.look.start_with == "recent";
        let bare = filter.is_empty();
        if filter.is_empty() && c.look.start_with == "nothing" {
            return Ok(Answer::default());
        }
        let all = self.foremost(allowed, newest, bare, limit * 3);
        let mut items: HashMap<u32, Item> = self.store.items(&all.iter().map(|x| x.1).collect::<Vec<_>>())?.into_iter().map(|i| (i.id, i)).collect();
        let hits: Vec<Hit> = all
            .into_iter()
            .filter_map(|(s, id)| Some(self.unasked(items.remove(&id)?, s as f32)))
            .collect();
        let mut hits = if self.of_app { hits } else { once(hits) };
        if !newest {
            varied(&mut hits, c.ranking.variety);
        }
        hits.truncate(limit);
        // the list is of use without them too
        let texts = self.store.first_of(&hits.iter().map(|h| h.item.id).collect::<Vec<_>>()).unwrap_or_default();
        let texts: HashMap<u32, Chunk> = texts.into_iter().map(|c| (c.item, c)).collect();
        for h in &mut hits {
            if let Some(c) = texts.get(&h.item.id) {
                (h.chunk, h.place) = (c.id, c.place.clone());
                h.text = vec![rank::in_one_line(&shown(&h.item, &c.text, false).chars().take(240).collect::<String>())];
            }
        }
        Ok(Answer { results: hits, understood: understood(q, &[], filter), ..Default::default() })
    }

    /// Something as it is shown when nothing was looked for.
    fn unasked(&self, item: Item, score: f32) -> Hit {
        let times = item.uses + item.opens;
        Hit { group: item.kind.group(), source_name: self.source_name(&item.source), collections: self.collections_of(&item), title: vec![item.title.clone()], text: vec![], chunk: 0, ord: 0, place: String::new(), picture: item.kind == Kind::Image, date: item.date(), score, fits: score, why: if times > 1 { vec![Why::Used { times, last: item.used.max(item.opened) }] } else { vec![] }, also: vec![], item }
    }

    /// Whether a search with this filter may find an item.
    pub fn finds(&self, item: u32, f: &Filter) -> Result<bool> {
        let a = self.allowed(f, false)?;
        Ok(a.facts.brief(item).is_some_and(|b| a.passes(item, &b)))
    }

    /// Items most like this one, of those that pass a filter.
    pub fn similar(&self, item: u32, f: &Filter, limit: usize) -> Result<Vec<Hit>> {
        let Some(i) = self.store.item(item)? else { return Ok(vec![]) };
        let chunks = self.store.chunks_of(item, 0, SAYS as u32)?;
        let known: Vec<Vec<f32>> = self.vectors().iter().flat_map(|v| chunks.iter().filter_map(|c| v.vector(c.id))).collect();
        self.like(&i.title, &chunks.into_iter().map(|c| c.text).collect::<Vec<_>>(), &known, Some(item), f, limit)
    }
    /// Items most like something that need not be here itself: by what its passages mean, as far as that is known, and by
    /// the words that tell it apart. `but`: this one is left out.
    pub fn like(&self, title: &str, texts: &[String], meanings: &[Vec<f32>], but: Option<u32>, f: &Filter, limit: usize) -> Result<Vec<Hit>> {
        let allowed = self.allowed(f, true)?;
        let c = Config { ranking: crate::config::Ranking { used: 0.0, fresh: 0.0, ..Default::default() }, ..(*self.config()).clone() };
        let most = limit * 6 + 20;
        let (mut near, mut sum): (Near, Vec<f32>) = Default::default();
        if let Some(v) = self.vectors().filter(|v| !v.is_empty() && !meanings.is_empty()) {
            for x in meanings {
                sum.resize(x.len(), 0.0);
                sum.iter_mut().zip(x).for_each(|(a, b)| *a += b);
            }
            near = self.near(&v, &sum, most, &allowed, but)?;
        }
        // "txt" and "pdf" say nothing of what a file is about
        let name = title.rsplit_once('.').filter(|(a, e)| !a.is_empty() && e.len() <= 5 && !e.contains(' ')).map_or(title, |t| t.0);
        let (mut times, mut own): (HashMap<String, u32>, HashMap<String, u32>) = Default::default();
        for t in std::iter::once(name).chain(texts.iter().map(String::as_str)) {
            let mut here = HashSet::new();
            for w in crate::words::Words::of(t).iter() {
                *times.entry(w.text.to_string()).or_default() += 1;
                // (what is not kept here does not count among those that have a word)
                if but.is_some() && here.insert(w.text.to_string()) {
                    *own.entry(w.text.to_string()).or_default() += 1;
                }
            }
        }
        // the name of a photo and a sign in it say less than how it looks
        let words = if (near.texts.is_empty() && near.pictures.is_empty()) || times.len() >= ENOUGH { self.words.telling(&times, Some(&own), TELLING) } else { vec![] };
        let q = Query { plain: words.join(" "), words: words.into_iter().map(|w| QWord { raw: w.clone(), stem: w, parts: vec![], open: false, common: false, hint: None }).collect(), ..Default::default() };
        let meant = self.words.meant(&q);
        let mut by_words = if q.words.is_empty() { vec![] } else { self.words.find(&q, &meant, most, &allowed)? };
        by_words.retain(|h| Some(h.item) != but);
        Ok(self.order(&q, &meant, by_words, near, (!sum.is_empty()).then_some(&sum), &allowed, limit, &c)?.results)
    }

    /// What answers a question best: the passages, with what stands around them, item by item. For a language
    /// model to answer from.
    pub fn evidence(&self, r: &Request, question: Option<&[f32]>, most: usize) -> Result<Vec<Evidence>> {
        let hits: Vec<Hit> = self.search(&Request { limit: (most * 2).max(20), typing: false, ..r.clone() }, question)?.results.into_iter().take(most).collect();
        // of each item the passage shown, then the others in these items that come nearest
        let mut ords: HashMap<u32, Vec<(u32, bool)>> = hits.iter().map(|h| (h.item.id, vec![(h.ord, h.place == OVERVIEW)])).collect();
        if let (Some(q), Some(v)) = (question, self.vectors()) {
            let of_these = self.store.passages_of(&ords.keys().copied().collect::<Vec<_>>(), usize::MAX)?.unwrap_or_default();
            let near = v.nearest(q, most * 3, &of_these, false);
            let chunks: HashMap<u64, (u32, bool)> = self.store.chunks(&near.iter().map(|h| h.chunk).collect::<Vec<_>>())?.into_iter().map(|c| (c.id, (c.ord, c.place == OVERVIEW))).collect();
            let mut room = most;
            for h in &near {
                let (Some(o), Some(all)) = (chunks.get(&h.chunk), ords.get_mut(&h.item)) else { continue };
                if room > 0 && all.len() < 5 && !all.contains(o) {
                    all.push(*o);
                    room -= 1;
                }
            }
        }
        hits.into_iter()
            .map(|h| {
                // each with its neighbours: what it means is often said just before or after. An overview has none, and
                // is none, though it stands behind the last passage
                let own = ords.remove(&h.item.id).unwrap_or_default();
                let overview = own.iter().any(|o| o.1);
                let mut want: Vec<u32> = own.into_iter().flat_map(|(o, alone)| if alone { o..=o } else { o.saturating_sub(1)..=o + 1 }).collect();
                want.sort_unstable();
                want.dedup();
                let mut passages: Vec<Chunk> = vec![];
                for run in want.chunk_by(|a, b| a + 1 == *b) {
                    passages.extend(self.store.chunks_of(h.item.id, run[0], run.len() as u32)?.into_iter().filter(|c| !c.text.is_empty() && (overview || c.place != OVERVIEW)));
                }
                Ok(Evidence { hit: h, passages })
            })
            .collect()
    }

    /// How the things that a question names begin, up to so many passages of each, and of a longer one what its overview
    /// says before that: for who asks about them in words that are not in them, as in "summarize this".
    pub fn beginnings(&self, r: &Request, most: u32) -> Result<Vec<Evidence>> {
        let mut all = vec![];
        for i in self.store.items(&r.only)? {
            if !self.finds(i.id, &r.filter)? {
                continue;
            }
            let mut passages = self.store.chunks_of(i.id, 0, most)?;
            passages.retain(|c| !c.text.is_empty() && c.place != OVERVIEW);
            let chunk = passages.first().map_or(0, |c| c.id);
            let n = self.store.passages_of(&[i.id], usize::MAX)?.map_or(0, |p| p.len() as u32);
            if n > most {
                passages.splice(0..0, self.store.chunks_of(i.id, n - 1, 1)?.into_iter().filter(|c| c.place == OVERVIEW));
            }
            all.push(Evidence { hit: Hit { chunk, ..self.unasked(i, 0.0) }, passages });
        }
        Ok(all)
    }

    /// Words to complete what is typed: earlier searches first, then words of titles and names.
    pub fn complete(&self, typed: &str, most: usize) -> Result<Vec<String>> {
        let key = typed_key(typed);
        let mut out = self.store.asked(&key, most as u32)?;
        if let Some(last) = key.rsplit(' ').next().filter(|l| l.len() > 1 && !typed.ends_with(' ')) {
            let before = &key[..key.len() - last.len()];
            for w in self.words.complete(last, most) {
                let s = format!("{before}{w}");
                if !out.contains(&s) && w != last {
                    out.push(s);
                }
            }
        }
        out.truncate(most);
        Ok(out)
    }

    /// Words that tell an item apart, from its own text: keywords without a language model. Written as they are
    /// in the text, not as the word index keeps them.
    pub fn telling(&self, texts: &[String], most: usize) -> Vec<String> {
        let mut n: HashMap<String, u32> = HashMap::new();
        let mut written: HashMap<String, HashMap<String, u32>> = HashMap::new();
        for t in texts {
            for w in crate::words::Words::of(t).iter() {
                *n.entry(w.text.to_string()).or_default() += 1;
                *written.entry(w.text.to_string()).or_default().entry(t[w.from..w.to].to_string()).or_default() += 1;
            }
        }
        let usual = |w: &String| {
            let ways = written.get(w)?;
            // a word that only begins a sentence with a capital is written small
            let small = ways.keys().find(|x| x.chars().next().is_some_and(char::is_lowercase));
            let most = ways.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))?.0;
            Some(small.filter(|s| s.to_lowercase() == most.to_lowercase()).unwrap_or(most).clone())
        };
        self.words.telling(&n, None, most).iter().filter_map(usual).collect()
    }

    pub fn media(&self, chunk: u64) -> Result<Option<Media>> {
        Ok(self.store.chunks(&[chunk])?.pop().and_then(|c| c.media))
    }
}

/// The text to show of an item. A photo has none, or what stands on a sign in it: what was said of it tells more.
fn shown<'a>(item: &'a Item, own: &'a str, asked_for: bool) -> std::borrow::Cow<'a, str> {
    match item.kind {
        Kind::Image if !asked_for && !item.summary.is_empty() => item.summary.as_str().into(),
        Kind::Code => own.into(),
        // the names of the columns stand in each row again
        Kind::Sheet if !asked_for => own.split_once('\n').filter(|(head, _)| head.contains(" | ")).map_or(own, |(_, rows)| rows).into(),
        _ => {
            let text = rank::plain(own);
            // many a text begins with its own title, which stands above it already
            let name = item.title.rsplit_once('.').map_or(item.title.as_str(), |t| t.0);
            let after = [&item.title, name].iter().find_map(|t| text.strip_prefix(*t).filter(|r| r.starts_with('\n') && !r.trim().is_empty())).map(|r| r.trim_start().to_string());
            after.map_or(text, Into::into)
        }
    }
}

/// How a search is remembered: its words, folded.
fn typed_key(s: &str) -> String {
    crate::words::fold(s.trim()).split_whitespace().collect::<Vec<_>>().join(" ")
}

fn understood(q: &Query, meant: &[Meant], filter: Filter) -> Understood {
    Understood {
        filter,
        remarks: q
            .hints
            .iter()
            .map(|h| {
                let (kind, from, to) = match &h.what {
                    HintKind::Time(a, b) => ("time", Some(*a), Some(*b)),
                    HintKind::Kinds(..) => ("kind", None, None),
                    HintKind::Source(_) => ("source", None, None),
                };
                Remark { said: h.said.clone(), kind, from, to }
            })
            .collect(),
        guessed: q.words.iter().zip(meant).filter(|(_, m)| m.guessed).filter_map(|(w, m)| Some((w.raw.clone(), m.words.get(1)?.0.clone()))).collect(),
        asks: q.asks,
    }
}

/// The same thing found in several places becomes one result that names the others.
fn once(hits: Vec<Hit>) -> Vec<Hit> {
    let mut out: Vec<Hit> = Vec::with_capacity(hits.len());
    let mut seen: HashMap<(i64, Group), usize> = HashMap::new();
    let mut opens: HashMap<String, usize> = HashMap::new();
    for h in hits {
        let same = if h.item.hash != 0 { seen.get(&(h.item.hash, h.group)).copied() } else { None };
        // a page in the history and its bookmark are one page
        let page = h.group == Group::Web && !h.item.open.is_empty();
        let same = same.or_else(|| page.then(|| opens.get(h.item.open.trim_end_matches('/')).copied()).flatten());
        match same {
            Some(i) => {
                let place = if h.item.place.is_empty() { h.source_name.clone() } else { h.item.place.clone() };
                out[i].also.push((h.item.id, place));
            }
            None => {
                if h.item.hash != 0 {
                    seen.insert((h.item.hash, h.group), out.len());
                }
                if page {
                    opens.insert(h.item.open.trim_end_matches('/').to_string(), out.len());
                }
                out.push(h);
            }
        }
    }
    out
}

/// Lowers what comes from the same place as better results, a little more each time, so that one chat or folder
/// does not fill the first screen.
fn varied(hits: &mut [Hit], how: f32) {
    if how <= 0.0 {
        return;
    }
    let mut n: HashMap<(String, String), i32> = HashMap::new();
    for h in hits.iter_mut() {
        let k = n.entry((h.item.source.clone(), h.item.place.clone())).or_default();
        // files of one folder belong together more often than windows of one chat
        let step = if matches!(h.group, Group::Messages | Group::Mail | Group::Web | Group::Sessions) { 0.07 } else { 0.02 };
        h.score *= (1.0 - step * how).max(0.5).powi((*k).min(12));
        *k += 1;
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::model::Part;

    /// Stands in for the model: texts that share subjects point the same way.
    fn meaning(text: &str) -> Vec<f32> {
        const SUBJECTS: [&[&str]; 5] = [&["lease", "rent", "apartment", "flat", "landlord"], &["ferry", "boat", "island", "sea"], &["cat", "kitten", "pet"], &["invoice", "receipt", "bill", "paid"], &["pasta", "recipe", "cook", "dinner"]];
        let words = crate::words::Words::of(text);
        let mut v = vec![0f32; 64];
        for (s, list) in SUBJECTS.iter().enumerate() {
            v[s] = words.iter().filter(|w| list.contains(&w.text)).count() as f32;
        }
        // a little of its own for each text
        let h = crate::model::hash64(&[text]);
        for (i, x) in v.iter_mut().enumerate() {
            *x += (((h >> (i % 60)) & 7) as f32 - 3.5) * 0.03;
        }
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter().map(|x| x / n).collect()
    }
    fn settle(ix: &Index) {
        while ix.write_words(100).unwrap() > 0 {}
        loop {
            let todo = ix.to_embed(100, None).unwrap();
            if todo.is_empty() {
                break;
            }
            ix.embedded(ix.turn(), &made(&todo)).unwrap();
        }
    }
    fn made(todo: &[Todo]) -> Vec<(u64, u32, bool, Option<Vec<f32>>)> {
        todo.iter().map(|t| (t.chunk.id, t.item.id, t.chunk.media.is_some(), Some(meaning(&t.chunk.text)))).collect()
    }
    fn item(kind: Kind, ext: &str, title: &str, text: &str) -> Found {
        Found { open: ext.into(), parts: vec![Part::text(text)], ..Found::new(kind, ext, title) }
    }
    fn titles(ix: &Index, text: &str) -> Vec<String> {
        let r = Request { text: text.into(), typing: true, ..Default::default() };
        let q = ix.question(&r).map(|q| meaning(&q));
        ix.search(&r, q.as_deref()).unwrap().results.into_iter().map(|h| h.item.title).collect()
    }
    /// Everything in the files beside the store is as the store says.
    fn agrees(ix: &Index) {
        let (facts, v) = (ix.facts.view(), ix.vectors().unwrap());
        for i in 0..ix.store.last_item().unwrap() + 9 {
            assert_eq!(facts.brief(i), Some(ix.store.brief(i).unwrap()).filter(Brief::live), "{i}");
        }
        let has: HashSet<u64> = ix.store.with_vector(0, u32::MAX).unwrap().into_iter().filter(|c| c.1).map(|c| c.0).collect();
        assert_eq!(v.chunks().into_iter().collect::<HashSet<_>>(), has);
    }

    #[test]
    fn what_was_lost_when_the_power_went_is_made_good() {
        let d = tempfile::tempdir().unwrap();
        let (dir, before) = (d.path().join("index"), d.path().join("before"));
        let open = || {
            let ix = Index::open(&dir, Config::default()).unwrap();
            ix.set_model("test", 64).unwrap();
            ix
        };
        // the files beside the store, as they were at some time
        let copy = |from: &Path, to: &Path| {
            let all: Vec<PathBuf> = std::fs::read_dir(from.join("vectors")).unwrap().flatten().map(|f| f.path()).collect();
            let one = PathBuf::from("vectors").join(all[0].file_name().unwrap());
            std::fs::create_dir_all(to.join(&one)).unwrap();
            for f in ["facts", "zones"].map(PathBuf::from).into_iter().chain(std::fs::read_dir(&all[0]).unwrap().flatten().map(|f| one.join(f.file_name()))) {
                std::fs::write(to.join(&f), std::fs::read(from.join(&f)).unwrap()).unwrap();
            }
        };
        let ix = open();
        let src = ix.source("files", "Files").unwrap();
        let put = |ix: &Index, i: u32, text: &str| ix.put(src, 1, item(Kind::Document, &format!("/n/{i}"), &format!("Note {i}"), text)).unwrap();
        for i in 1..=60 {
            put(&ix, i, &format!("The ferry to island {i} leaves at nine"));
        }
        settle(&ix);
        ix.rest().unwrap();
        assert!(ix.store.to_facts(-1, 9).unwrap().is_empty() && ix.store.to_vectors(0, 9).unwrap().is_empty());
        agrees(&ix);
        copy(&dir, &before);

        for i in 61..=80 {
            put(&ix, i, &format!("The rent of flat {i} is due"));
        }
        put(&ix, 5, "A kitten sleeps");
        ix.remove(&[3, 4]).unwrap();
        ix.pin(7, true).unwrap();
        ix.opened(8, "ferry").unwrap();
        ix.set_uses(src, &[("/n/9".into(), 12, Some(now()))]).unwrap();
        settle(&ix);
        agrees(&ix);
        drop(ix);
        // nothing of that had reached the disk but the store
        copy(&before, &dir);
        let ix = open();
        assert_eq!((ix.items(), ix.store.waiting().unwrap().1), (78, 21), "what was lost waits again");
        agrees(&ix);
        settle(&ix);
        agrees(&ix);
        assert!(ix.facts.view().brief(7).unwrap().flags & PINNED != 0 && titles(&ix, "rent of the flat").iter().all(|t| t.trim_start_matches("Note ").parse::<u32>().unwrap() > 60));

        // without a model nobody tells the vectors what goes: they hear of it when there is one again
        ix.no_model();
        put(&ix, 11, "Pasta for dinner");
        ix.remove(&[12]).unwrap();
        ix.rest().unwrap();
        ix.set_model("test", 64).unwrap();
        agrees(&ix);
        // and of another model all are made again
        ix.set_model("other", 64).unwrap();
        assert_eq!((ix.store.waiting().unwrap().1, ix.vectors().unwrap().len()), (77, 0));
        settle(&ix);
        agrees(&ix);
    }

    #[test]
    fn the_newest_and_most_used_are_found_among_many() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(&d.path().join("index"), Config::default()).unwrap();
        let sources = [ix.source("files", "Files").unwrap(), ix.source("mail", "Mail").unwrap()];
        let t = now();
        for i in 0..5000u64 {
            let h = crate::model::hash64(&[&i.to_string()]);
            let mut f = item([Kind::Document, Kind::Folder, Kind::Mail][(h % 3) as usize], &format!("/n/{i}"), &format!("Thing {i}"), "");
            // most came in as they were made
            f.created = Some(t - (5000 - i as i64) * 3_600_000 - (h >> 8 & 0xff) as i64 * if h >> 16 & 7 == 0 { 86_400_000 } else { 0 });
            f.modified = f.created;
            (f.uses, f.used) = if h >> 20 & 0xff < 12 { ((h >> 32 & 31) as u32, Some(t - (h >> 40 & 0xff) as i64 * 86_400_000)) } else { (0, None) };
            ix.put(sources[(h >> 60 & 1) as usize], 1, f).unwrap();
        }
        ix.pin(77, true).unwrap();
        assert!(ix.facts.view().zones() > 4);
        let all: Vec<(u32, Brief)> = (1..=5000).map(|i| (i, ix.store.brief(i).unwrap())).collect();
        let facts = ix.facts.view();
        let mail = Filter { groups: vec![Group::Mail], ..Default::default() };
        let then = Filter { after: Some(t - 90 * 86_400_000), before: Some(t - 30 * 86_400_000), sources: vec!["files".into()], ..Default::default() };
        for (f, fits) in [(mail, &(|b: &Brief| b.kind == Kind::Mail as u8) as &dyn Fn(&Brief) -> bool), (then.clone(), &|b| b.src == sources[0] && b.date() >= then.after.unwrap() && b.date() < then.before.unwrap()), (Filter { pinned: true, ..Default::default() }, &|b| b.flags & PINNED != 0)] {
            let mut want: Vec<(Millis, u32)> = all.iter().filter(|(_, b)| fits(b)).map(|(i, b)| (b.date() + if b.flags & PINNED != 0 { 1 << 50 } else { 0 }, *i)).collect();
            want.sort_by(|a, b| b.cmp(a));
            let a = ix.search(&Request { filter: f, limit: 50, ..Default::default() }, None).unwrap();
            assert_eq!(a.results.iter().map(|h| h.item.id).collect::<Vec<_>>(), want.iter().take(50).map(|w| w.1).collect::<Vec<_>>());
        }
        // with nothing asked at all: what is used
        let a = ix.search(&Request { limit: 20, ..Default::default() }, None).unwrap();
        let worth = |b: &Brief| facts.lifts.standing(b) + if b.used() > 0 { 2.0 * 0.5f32.powf((t - b.used()) as f32 / 86_400_000.0 / 7.0) } else { 0.0 };
        let mut want: Vec<(f32, u32)> = all.iter().filter(|(_, b)| b.kind != Kind::Folder as u8 || b.used() > 0).map(|(i, b)| (worth(b), *i)).collect();
        want.sort_by(|a, b| b.0.total_cmp(&a.0));
        let least = a.results.iter().map(|h| worth(&all[h.item.id as usize - 1].1)).fold(f32::MAX, f32::min);
        assert!(least >= want[59].0 - 1e-3 && a.results.iter().any(|h| h.item.id == want[0].1), "{least} {:?}", &want[..60]);
    }

    #[test]
    fn some_room_is_left_on_the_disk() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), Config::default()).unwrap();
        let src = ix.source("files", "Files").unwrap();
        let note = |i: u32| item(Kind::Document, &format!("/n/{i}"), &format!("Note {i}.md"), "The ferry leaves at nine.");
        ix.put(src, 1, note(1)).unwrap();
        // no disk has as much as this
        let mut c = Config::default();
        c.indexing.keep_free_mb = 1 << 40;
        ix.set_config(c).unwrap();
        assert!(ix.put(src, 1, note(2)).unwrap_err().to_string().contains("nothing new"));
        // what is there is found, and can go
        ix.write_words(100).unwrap();
        assert_eq!(titles(&ix, "ferry"), ["Note 1.md"]);
        assert!(ix.remove_source("files").unwrap() == 1 && ix.items() == 0);
    }

    #[test]
    fn an_index_that_crowl_kept_is_found_by_its_old_name() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (d.path().join("old"), d.path().join("new"));
        let ix = Index::open(&old, Config::default()).unwrap();
        let src = ix.source("files", "Files").unwrap();
        ix.put(src, 1, item(Kind::Document, "/n/1", "Note 1.md", "The ferry leaves at nine.")).unwrap();
        // cut off while the last of it is only in the journal
        std::fs::create_dir(&new).unwrap();
        for end in ["", "-wal"] {
            std::fs::copy(old.join(format!("crowler.db{end}")), new.join(format!("crowl.db{end}"))).unwrap();
        }
        assert!(new.join("crowl.db-wal").metadata().unwrap().len() > 0);
        let there = Index::open(&new, Config::default()).unwrap();
        while there.write_words(100).unwrap() > 0 {}
        assert!(!there.anew() && titles(&there, "ferry") == ["Note 1.md"] && !new.join("crowl.db").exists() && !new.join("crowl.db-wal").exists());
    }

    #[test]
    fn a_damaged_index_is_made_anew() {
        let d = tempfile::tempdir().unwrap();
        let (dir, file) = (d.path().join("index"), d.path().join("index/crowler.db"));
        let open = || Index::open(&dir, Config::default()).unwrap();
        let read = |ix: &Index| (1..=200).all(|id| ix.store.item(id).is_ok() && ix.store.chunks_of(id, 0, 9).is_ok());
        let ix = open();
        let src = ix.source("files", "Files").unwrap();
        for i in 0..200u64 {
            // words that nothing makes much smaller
            let odd: String = (0..60).map(|k| format!("{:x} ", crate::model::hash64(&[&(i * 100 + k).to_string()]))).collect();
            ix.put(src, 1, item(Kind::Document, &format!("/n/{i}"), &format!("Note {i}.md"), &format!("Ferry {i} leaves at nine. {odd}"))).unwrap();
        }
        while ix.write_words(100).unwrap() > 0 {}
        ix.rest().unwrap();
        assert!(!ix.anew() && read(&ix) && !ix.damaged() && titles(&ix, "note 77")[0] == "Note 77.md");
        drop(ix);
        let whole = std::fs::read(&file).unwrap();

        // said to be damaged, but it is not: nothing is lost
        std::fs::write(dir.join(DAMAGED), "").unwrap();
        let ix = open();
        assert!(!ix.anew() && ix.items() == 200 && !dir.join(DAMAGED).exists());
        drop(ix);

        // each part of the file once: noticed at once, or when it is read, and then the next time
        let (mut at_once, mut later) = (0, 0);
        for n in 0..whole.len() / 8192 {
            let mut bad = whole.clone();
            bad[n * 8192..][..8192].fill(0xa5);
            // the journal beside it would still have the good ones
            for f in ["crowler.db-wal", "crowler.db-shm"] {
                _ = std::fs::remove_file(dir.join(f));
            }
            std::fs::write(&file, bad).unwrap();
            let mut ix = open();
            if ix.anew() {
                at_once += 1;
            } else if !read(&ix) {
                assert!(ix.damaged());
                drop(ix);
                ix = open();
                assert!(ix.anew());
                later += 1;
            } else {
                continue;
            }
            assert!(ix.items() == 0 && titles(&ix, "ferry").is_empty() && !dir.join(DAMAGED).exists() && !ix.damaged());
        }
        assert!(at_once > 5 && later > 5, "{at_once} at once, {later} later");
        // and it can be filled again
        let ix = open();
        let src = ix.source("files", "Files").unwrap();
        ix.put(src, 1, item(Kind::Document, "/n/1", "Note 1.md", "Ferry 1 leaves at nine.")).unwrap();
        while ix.write_words(100).unwrap() > 0 {}
        assert_eq!(titles(&ix, "ferry"), ["Note 1.md"]);
    }
    /// Settings with these collections, named as their ids.
    fn with(mut collections: Value) -> Config {
        collections.as_array_mut().unwrap().iter_mut().for_each(|c| c["name"] = c["id"].clone());
        let c = Config::default().patched(&json!({"collections": collections})).unwrap();
        c.check_collections().unwrap();
        c
    }
    fn within(f: Found, collections: &[&str]) -> Found {
        Found { collections: collections.iter().map(|c| c.to_string()).collect(), ..f }
    }

    #[test]
    fn what_is_in_several_collections_is_kept_once_and_found_in_each() {
        let d = tempfile::tempdir().unwrap();
        let mut c = with(json!([{"id": "home"}, {"id": "travel", "sources": ["mail:trips"]}, {"id": "drafts", "apart": true}]));
        let ix = Index::open(d.path(), c.clone()).unwrap();
        ix.set_model("test", 64).unwrap();
        let (files, trips) = (ix.source("files", "Files").unwrap(), ix.source("mail:trips", "Trips").unwrap());
        let lease = item(Kind::Document, "/d/lease.pdf", "Lease", "The tenant pays rent for the apartment, and the boat house.");
        ix.put(files, 1, within(lease.clone(), &["home", "travel"])).unwrap();
        ix.put(files, 1, within(item(Kind::Document, "/d/ferry.md", "Ferry", "The boat to the island leaves at nine."), &["travel"])).unwrap();
        ix.put(files, 1, within(item(Kind::Document, "/d/draft.md", "Draft", "A boat, or no boat? I am not sure."), &["drafts", "travel"])).unwrap();
        ix.put(files, 1, item(Kind::Document, "/d/cat.md", "Cat", "The cat is afraid of the boat.")).unwrap();
        ix.put(trips, 1, item(Kind::Mail, "m1", "Your tickets", "The boat is booked for two.")).unwrap();
        settle(&ix);
        assert_eq!((ix.items(), ix.vectors().unwrap().len()), (5, 5));
        let find = |text: &str, by_meaning: bool| {
            let r = Request { text: text.into(), ..Default::default() };
            let mut all: Vec<String> = ix.search(&r, by_meaning.then(|| meaning("boat island")).as_deref()).unwrap().results.into_iter().map(|h| h.item.title).collect();
            all.sort();
            all
        };
        for by_meaning in [false, true] {
            assert_eq!(find("boat", by_meaning), ["Cat", "Ferry", "Lease", "Your tickets"]);
            assert_eq!(find("boat in:home", by_meaning), ["Lease"]);
            assert_eq!(find("boat collection:travel", by_meaning), ["Draft", "Ferry", "Lease", "Your tickets"]);
            assert_eq!((find("boat collection:drafts", by_meaning), find("boat collection:none", by_meaning).len()), (vec!["Draft".to_string()], 0));
            assert_eq!(find("boat collection:everything in:drafts", by_meaning).len(), 5);
        }
        // the same without a word, and what each is in
        assert_eq!((find("in:home", false), find("", false).len()), (vec!["Lease".to_string()], 4));
        let hit = ix.search(&Request { text: "lease".into(), ..Default::default() }, None).unwrap().results.remove(0);
        assert_eq!(hit.collections, ["home", "travel"]);
        assert_eq!(ix.counts_in(&Filter { collections: vec!["travel".into()], ..Default::default() }).unwrap(), [(Kind::Document, 3), (Kind::Mail, 1)]);
        assert_eq!(ix.counts_in(&Filter::default()).unwrap(), [(Kind::Document, 3), (Kind::Mail, 1)]);

        // in others now: nothing is read, written or learned for it
        let (id, set) = (hit.item.id, ix.store.set_of(&["home".into()]).unwrap());
        ix.moved(&[(id, set)]).unwrap();
        assert_eq!((find("boat in:travel", true), ix.store.waiting().unwrap()), (vec!["Draft".to_string(), "Ferry".into(), "Your tickets".into()], (5, 0, 0)));
        assert_eq!(ix.put(files, 1, within(lease, &["home", "travel"])).unwrap(), Put::Same);
        assert_eq!((find("boat in:travel", true).len(), ix.store.waiting().unwrap()), (4, (5, 0, 0)));
        // one is removed: what was in it is in the others, and in everything
        c.collections.retain(|x| x.id != "drafts");
        ix.set_config(c.clone()).unwrap();
        ix.store.empty_collection("drafts").unwrap();
        assert_eq!((find("boat", true).len(), find("boat in:travel", true).len(), ix.items()), (5, 4, 5));
        c.collections.clear();
        ix.set_config(c).unwrap();
        assert!(ix.scope(&Filter::default()).unwrap().is_none() && ix.search(&Request { text: "lease".into(), ..Default::default() }, None).unwrap().results[0].collections.is_empty());
        // and so it is when it is opened again, also by the files beside the store
        agrees(&ix);
        drop(ix);
        let ix = Index::open(d.path(), with(json!([{"id": "home"}]))).unwrap();
        ix.set_model("test", 64).unwrap();
        agrees(&ix);
        assert_eq!(titles(&ix, "boat in:home"), ["Lease"]);
    }

    #[test]
    fn who_looks_in_a_collection_looks_in_its_parts_too() {
        let d = tempfile::tempdir().unwrap();
        let mut c = with(json!([{"id": "work"}, {"id": "ferry", "part_of": "work"}, {"id": "crew", "part_of": "ferry", "apart": true, "sources": ["mail:crew"]}, {"id": "home"}]));
        let ix = Index::open(d.path(), c.clone()).unwrap();
        ix.set_model("test", 64).unwrap();
        let (files, crew) = (ix.source("files", "Files").unwrap(), ix.source("mail:crew", "Crew").unwrap());
        let doc = |name: &str, of: &[&str]| within(item(Kind::Document, &format!("/d/{name}.md"), name, "The boat to the island leaves at nine."), of);
        ix.put_all(files, 1, vec![doc("Plan", &["work"]), doc("Map", &["ferry", "home"]), doc("Rota", &["crew"]), doc("Cat", &[])]).unwrap();
        ix.put(crew, 1, item(Kind::Mail, "m1", "Shift", "Who takes the boat on Sunday?")).unwrap();
        settle(&ix);
        let find = |text: &str, not: &[&str]| {
            let r = Request { text: text.into(), filter: Filter { not_in: not.iter().map(|s| s.to_string()).collect(), ..Default::default() }, ..Default::default() };
            let mut all: Vec<String> = ix.search(&r, Some(&meaning("boat island"))).unwrap().results.into_iter().map(|h| h.item.title).collect();
            all.sort();
            all.join(" ")
        };
        // everything is without what is kept apart, and so is nothing else
        assert_eq!((find("boat", &[]).as_str(), find("boat in:work", &[]).as_str()), ("Cat Map Plan", "Map Plan Rota Shift"));
        assert_eq!((find("boat in:ferry", &[]).as_str(), find("boat in:work/ferry/crew", &[]).as_str(), find("in:crew", &[]).as_str()), ("Map Rota Shift", "Rota Shift", "Rota Shift"));
        assert_eq!((find("boat in:work", &["ferry"]).as_str(), find("boat", &["work"]).as_str(), find("boat in:home", &["crew"]).as_str()), ("Plan", "Cat", "Map"));
        let count = |id: &str| ix.counts_in(&Filter { collections: vec![id.into()], ..Default::default() }).unwrap().iter().map(|k| k.1).sum::<usize>();
        assert_eq!(["work", "ferry", "crew", "home", "everything"].map(count), [4, 3, 2, 1, 3]);
        let of = |title: &str| ix.search(&Request { text: format!("in:work {title}"), ..Default::default() }, None).unwrap().results.into_iter().find(|h| h.item.title == title).unwrap().collections;
        assert_eq!((of("Shift"), of("Map"), of("Plan")), (vec!["crew".to_string(), "ferry".into(), "work".into()], vec!["ferry".to_string(), "work".into(), "home".into()], vec!["work".to_string()]));
        // it is a part of another now: nothing has to be done to what is in it
        c.change_collection("ferry", &json!({"part_of": "home"})).unwrap();
        ix.set_config(c.clone()).unwrap();
        assert_eq!((find("boat in:work", &[]).as_str(), find("boat in:home", &[]).as_str(), ix.store.waiting().unwrap()), ("Plan", "Map Rota Shift", (5, 0, 0)));
        // and what holds for the whole holds for its parts
        c.change_collection("crew", &json!({"apart": false})).unwrap();
        c.change_collection("home", &json!({"apart": true})).unwrap();
        ix.set_config(c).unwrap();
        assert_eq!((find("boat", &[]).as_str(), find("boat in:ferry", &[]).as_str()), ("Cat Plan", "Map Rota Shift"));
    }

    #[test]
    fn each_folder_is_a_collection_that_nobody_has_to_make() {
        let d = tempfile::tempdir().unwrap();
        let c = with(json!([{"id": "diary", "folders": ["/harbour/anna/Diary"], "apart": true}, {"id": "trips"}]));
        let ix = Index::open(d.path(), c).unwrap();
        ix.set_model("test", 64).unwrap();
        let (files, web) = (ix.source("files", "Files").unwrap(), ix.source("web:docs", "Docs").unwrap());
        let doc = |path: &str, of: &[&str]| within(item(Kind::Document, path, path.rsplit('/').next().unwrap(), "The boat to the island leaves at nine."), of);
        let folder = |path: &str| item(Kind::Folder, path, path.rsplit('/').next().unwrap(), "");
        let mut all = vec![folder("/harbour/anna/Code"), folder("/harbour/anna/Code/ferry"), folder("/harbour/anna/Code/ferry/src"), folder("/harbour/anna/Code/ferry-old"), folder("/harbour/anna/Diary")];
        all.extend((0..6).map(|i| doc(&format!("/harbour/anna/Code/ferry/src/{i}.md"), &[])));
        all.extend((0..3).map(|i| doc(&format!("/harbour/anna/Code/ferry-old/{i}.md"), &[])));
        all.extend([doc("/harbour/anna/Code/read me.md", &[]), doc("/harbour/anna/Diary/may.md", &["diary"]), doc("/harbour/anna/Diary/june.md", &["diary"]), doc("/harbour/anna/map.md", &["trips"]), doc("/harbour/ben/Code/ferry/his.md", &[])]);
        ix.put_all(files, 1, all).unwrap();
        ix.put_all(web, 1, ["https://docs.example.com/guide/a", "https://docs.example.com/guide/deep/b", "https://docs.example.com/news"].map(|u| item(Kind::Page, u, u, "All about the boat.")).to_vec()).unwrap();
        settle(&ix);
        // by words and by meaning, by its path or as it is typed
        let look = |text: &str, some: &[&str], not: &[&str]| {
            let list = |some: &[&str]| some.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let r = Request { text: text.into(), filter: Filter { collections: ix.called(&list(some), &[]).unwrap(), not_in: ix.called(&list(not), &[]).unwrap(), kinds: vec![Kind::Document, Kind::Page], ..Default::default() }, limit: 50, ..Default::default() };
            let q = (!text.is_empty()).then(|| meaning("boat island"));
            let a = ix.search(&r, q.as_deref()).unwrap();
            if !text.contains(':') {
                assert_eq!(a.results.len(), ix.counts_in(&a.understood.filter).unwrap().iter().filter(|k| k.0 != Kind::Folder).map(|k| k.1).sum::<usize>(), "{some:?} {not:?}");
            }
            a.results.len()
        };
        for text in ["boat", ""] {
            assert_eq!(look(text, &["/harbour/anna/Code/ferry"], &[]), 6, "not what is beside it, nor in one of that name elsewhere");
            assert_eq!((look(text, &["/harbour/anna/Code/"], &[]), look(text, &["/harbour/anna/Code/ferry-old", "/harbour/ben"], &[])), (10, 4));
            // beside a collection, and without some
            assert_eq!((look(text, &["trips", "/harbour/ben"], &[]), look(text, &["/harbour/anna/Code"], &["/harbour/anna/Code/ferry"]), look(text, &[], &["/harbour/anna"])), (2, 4, 4));
            // what is kept apart is found where it lies, and not from above
            assert_eq!((look(text, &["/harbour/anna"], &[]), look(text, &["/harbour/anna/Diary"], &[]), look(text, &["trips", "/harbour/anna"], &[]), look(text, &["/harbour/anna/Diary", "trips"], &[])), (11, 2, 11, 3));
            assert_eq!((look(text, &["https://docs.example.com/guide"], &[]), look(text, &["https://docs.example.com/"], &[]), look(text, &["everything", "/harbour/ben"], &[])), (2, 3, 15));
        }
        assert_eq!((look("boat in:/harbour/anna/Code/ferry", &[], &[]), look("boat folder:/harbour/anna/Code/ferry in:docs", &[], &[]), look("boat in:/ferry", &[], &[])), (6, 0, 10), "one that is not there goes by its words");
        assert!(ix.called(&["/harbour/none".into()], &[]).unwrap_err().to_string().starts_with("Crowler has nothing from “/harbour/none”."));

        // those with enough in them, without the ones that only lead to another
        let told = |of: &str, least: usize| ix.folders(of, &Filter::default(), least, 9).unwrap().into_iter().map(|f| format!("{} {}{}", f.path, f.items, if f.more { " …" } else { "" })).collect::<Vec<_>>();
        assert_eq!(told("", 1), ["/harbour/anna 16 …", "/harbour/ben/Code/ferry 1"]);
        assert_eq!((told("", 2), told("/harbour/anna", 2)), (vec!["/harbour/anna/Code 13 …".to_string()], vec!["/harbour/anna/Code 13 …".to_string()]));
        assert_eq!(told("/harbour/anna/Code", 2), ["/harbour/anna/Code/ferry/src 6", "/harbour/anna/Code/ferry-old 3"]);
        assert_eq!((told("/harbour/anna/Code/ferry", 7).len(), told("/none", 1).len(), told("https://docs.example.com", 1)), (0, 0, vec!["https://docs.example.com/guide 2 …".to_string()]));
        let largest = |f: &Filter, most: usize| ix.largest_folders(f, 2, most).unwrap().into_iter().map(|f| f.path).collect::<Vec<_>>();
        assert_eq!(largest(&Filter::default(), 9), ["/harbour/anna/Code", "/harbour/anna/Code/ferry-old", "/harbour/anna/Code/ferry/src"]);
        assert_eq!((largest(&Filter::default(), 2).len(), largest(&Filter { kinds: vec![Kind::Page], ..Default::default() }, 9).len()), (2, 0));
        // as things are now
        let gone: Vec<u32> = ix.search(&Request { filter: Filter { collections: ix.called(&["/harbour/anna/Code/ferry/src".into()], &[]).unwrap(), ..Default::default() }, ..Default::default() }, None).unwrap().results.iter().map(|h| h.item.id).skip(5).collect();
        ix.remove(&gone).unwrap();
        settle(&ix);
        assert_eq!((look("", &["/harbour/anna/Code/ferry"], &[]), told("/harbour/anna/Code", 4)), (5, vec!["/harbour/anna/Code/ferry/src 5".to_string()]));
    }

    #[test]
    fn each_sort_of_things_is_a_collection_with_parts() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), with(json!([{"id": "diary", "apart": true}, {"id": "trips", "sources": ["slack:harbour"]}]))).unwrap();
        ix.set_model("test", 64).unwrap();
        let src = |id: &str, name: &str| ix.source(id, name).unwrap();
        let (files, work, home, slack, chats, photos, web) = (src("files", "Files"), src("outlook-work:anna", "Outlook, work"), src("imap:home", "Home mail"), src("slack:harbour", "Slack, Harbour"), src("downloads", "Downloads"), src("photos", "Photos"), src("web:docs", "Docs"));
        let boat = "The boat to the island leaves at nine.";
        let at = |kind: Kind, id: &str, title: &str, place: &str| { let mut f = item(kind, id, title, boat); f.place = place.into(); f };
        let file = |kind: Kind, path: &str| item(kind, path, path.rsplit('/').next().unwrap(), boat);
        let put = |src: u16, all: Vec<Found>| _ = ix.put_all(src, 1, all).unwrap();
        put(work, vec![at(Kind::Mail, "1", "Lease", "Inbox"), at(Kind::Mail, "2", "Tiles", "Inbox"), at(Kind::Mail, "3", "Crew", "Projects / Ferry"), at(Kind::Mail, "4", "Plan", "Projects / Pier"), at(Kind::Event, "5", "Meeting", "Calendar")]);
        put(home, vec![at(Kind::Mail, "1", "Aunt", "home@example.com / Inbox"), at(Kind::Mail, "2", "Offer", "home@example.com / Spam")]);
        put(slack, vec![at(Kind::Message, "1", "#ferry", "Harbour"), at(Kind::Message, "2", "#ferry", "Harbour"), at(Kind::Message, "3", "Tom", "Harbour")]);
        put(chats, vec![at(Kind::Message, "1", "Marta", "Telegram"), at(Kind::Message, "2", "Marta", "Telegram")]);
        put(photos, vec![at(Kind::Image, "1", "IMG_1", "Lisbon, Family"), at(Kind::Image, "2", "IMG_2", "Lisbon"), at(Kind::Image, "3", "IMG_3", "")]);
        let mut all: Vec<Found> = (0..4).map(|i| file(Kind::Image, &format!("/anna/Photos/2025/{i}.jpg"))).collect();
        all.extend((0..2).map(|i| file(Kind::Image, &format!("/anna/Photos/2024/Porto/{i}.jpg"))));
        all.extend([file(Kind::Image, "/anna/Code/site/public/logo.png"), file(Kind::Code, "/anna/Code/site/a.rs"), file(Kind::Code, "/anna/Code/site/b.rs")]);
        all.extend([file(Kind::Document, "/anna/Papers/lease.pdf"), file(Kind::Document, "/anna/Papers/tiles.docx"), file(Kind::Sheet, "/anna/Papers/Money/budget.xlsx"), within(file(Kind::Document, "/anna/Diary/may.md"), &["diary"])]);
        put(files, all);
        put(web, vec![item(Kind::Page, "https://docs.example.com/guide/a", "A", boat), item(Kind::Page, "https://docs.example.com/news", "News", boat)]);
        settle(&ix);

        // what is offered, and what is in each: as many as are found there, by words and by meaning
        let find = |id: &str| {
            let some = ix.called(&[id.to_string()], &[]).unwrap();
            let r = |text: &str| Request { text: text.into(), filter: Filter { collections: some.clone(), ..Default::default() }, limit: 90, ..Default::default() };
            let q = meaning("boat island");
            let n = [ix.search(&r("boat"), Some(&q)), ix.search(&r("boat"), None), ix.search(&r(""), None)].map(|a| { let mut all: Vec<u32> = a.unwrap().results.iter().flat_map(|h| std::iter::once(h.item.id).chain(h.also.iter().map(|a| a.0))).collect(); all.sort(); all });
            assert!(n[0] == n[1] && n[1] == n[2], "{id}: {n:?}");
            assert_eq!(n[0].len(), ix.counts_in(&r("").filter).unwrap().iter().map(|k| k.1).sum::<usize>(), "{id}");
            n[0].len()
        };
        let told = |of: &str| {
            let all = ix.offered(Automatic::read(of).as_ref(), &Filter::default(), 9).unwrap();
            all.iter().for_each(|o| assert_eq!(find(&o.id), o.items, "{}", o.id));
            all.into_iter().map(|o| format!("{} {}{}", o.name, o.items, if o.more { " …" } else { "" })).collect::<Vec<_>>()
        };
        // (what is kept apart is in none of them)
        assert_eq!(told(""), ["Emails 6 …", "Messages 5 …", "Documents 3 …", "Images 10 …", "Calendar 1", "Web pages 2", "Code 2"]);
        assert_eq!(told("@emails"), ["Outlook, work 4 …", "Home mail 2 …"]);
        assert_eq!(told("@emails:outlook-work:anna"), ["Inbox 2", "Projects 2 …"]);
        assert_eq!((told("@emails:outlook-work:anna/Projects"), told("@emails:imap:home")), (vec!["Ferry 1".to_string(), "Pier 1".into()], vec!["Inbox 1".to_string(), "Spam 1".into()]));
        assert_eq!((told("@messages"), told("@messages:slack:harbour"), told("@messages:downloads")), (vec!["Slack, Harbour 3 …".to_string(), "Downloads 2".into()], vec!["#ferry 2".to_string(), "Tom 1".into()], vec![]));
        // (a folder that is called as an app is told apart from it)
        assert_eq!(told("@images"), ["anna/Photos 6 …", "Photos 3 …", "public 1"]);
        assert_eq!((told("@images:photos"), told("@images:/anna/Photos")), (vec!["Lisbon 2".to_string(), "Family 1".into()], vec!["2025 4".to_string(), "Porto 2".into()]));
        // documents by their form as well as by folder. A folder that all of them lie in says no more than the sort does
        assert_eq!(told("@documents"), ["PDFs 1", "Word documents 1", "Spreadsheets 1", "Money 1"]);
        assert_eq!((told("@documents:/anna/Papers"), told("@pdfs"), told("@code"), told("@web")), (vec!["Money 1".to_string()], vec![], vec![], vec![]));
        ix.put(files, 1, file(Kind::Document, "/anna/notes.txt")).unwrap();
        settle(&ix);
        assert_eq!(told("@documents"), ["PDFs 1", "Word documents 1", "Spreadsheets 1", "Text files 1", "Papers 3 …"], "nor is one passed over beside which something lies");

        // looked for by their names, wherever they are
        let named = |name: &str| ix.offered_as(name, &Filter::default(), 9).unwrap().into_iter().map(|o| format!("{}|{}", o.under, o.name)).collect::<Vec<_>>();
        assert_eq!((named("inbox"), named("ferry"), named("20")), (vec!["Emails/Outlook, work|Inbox".to_string(), "Emails/Home mail|Inbox".into()], vec!["Messages/Slack, Harbour|#ferry".to_string(), "Emails/Outlook, work/Projects|Ferry".into()], vec!["Images/anna/Photos|2025".to_string()]));
        assert_eq!((named("Doc"), named(" "), named("nothing so")), (vec!["|Documents".to_string(), "Documents|Word documents".into()], vec![], vec![]));
        assert_eq!((named("pic"), named("exc")), (vec!["|Images".to_string()], vec!["Documents|Spreadsheets".to_string()]), "also by what else people call them");

        // several at once, beside collections that somebody made, and without some
        let r = |some: &[&str], not: &[&str]| { let named = |all: &[&str]| ix.called(&all.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap(); Request { text: "boat".into(), filter: Filter { collections: named(some), not_in: named(not), ..Default::default() }, limit: 90, ..Default::default() } };
        let n = |some: &[&str], not: &[&str]| ix.search(&r(some, not), Some(&meaning("boat island"))).unwrap().results.iter().map(|h| 1 + h.also.len()).sum::<usize>();
        assert_eq!((n(&["emails", "messages"], &[]), n(&["emails", "trips"], &[]), n(&["@images:/anna/Photos/2025", "@pdfs", "diary"], &[])), (11, 9, 6));
        assert_eq!((n(&["emails"], &["@emails:imap"]), n(&["images"], &["@images:/anna/Photos", "trips"]), n(&[], &["@documents", "images", "code"])), (4, 4, 14));
        // as it is typed: by the names there are, by a source in one, and by its beginning
        let typed = |text: &str| ix.search(&Request { text: text.into(), limit: 90, ..Default::default() }, None).unwrap().understood.filter;
        assert_eq!(["in:emails boat", "in:pdf boat", "in:\"emails/outlook, w\" boat", "in:imag boat", "in:@images:photos/Lisbon boat"].map(|t| typed(t).collections), [["@emails"], ["@pdfs"], ["@emails:outlook-work:anna"], ["@images"], ["@images:photos/Lisbon"]].map(|c| c.map(String::from).to_vec()));
        assert_eq!((typed("in:trips boat").collections, typed("in:slack boat").sources, typed("in:papers boat").places, typed("folder:images boat").places), (vec!["trips".to_string()], vec!["slack:harbour".to_string()], vec!["papers".to_string()], vec!["images".to_string()]));
        assert!(ix.called(&["@none".into()], &[]).unwrap_err().to_string().contains("no collection “@none”"));
        // as things are now
        let lisbon = ix.search(&r(&["@images:photos/Lisbon"], &[]), None).unwrap().results[0].item.id;
        ix.remove(&[lisbon]).unwrap();
        put(photos, vec![at(Kind::Image, "9", "IMG_9", "Evora")]);
        settle(&ix);
        assert_eq!(told("@images:photos").iter().find(|p| p.starts_with("Evora")), Some(&"Evora 1".to_string()));
    }

    #[test]
    fn an_app_names_collections_as_it_hands_things_in() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open_of_app(d.path(), Config::default()).unwrap();
        ix.set_model("test", 64).unwrap();
        let src = ix.source("entries", "Entries").unwrap();
        ix.put_all(src, 1, vec![within(item(Kind::Note, "1", "Quince", "By the wall."), &["garden", "fruit"]), within(item(Kind::Note, "2", "Fern", "In the hall."), &["house"]), item(Kind::Note, "3", "Moss", "Anywhere."), within(item(Kind::Note, "4", "Pear", "On the roof."), &["house/roof/south", "/odd/"])]).unwrap();
        settle(&ix);
        let find = |some: &[&str]| {
            let r = Request { filter: Filter { collections: some.iter().map(|s| s.to_string()).collect(), ..Default::default() }, ..Default::default() };
            let mut all: Vec<(String, Vec<String>)> = ix.search(&r, None).unwrap().results.into_iter().map(|h| (h.item.title, h.collections)).collect();
            all.sort();
            all
        };
        assert_eq!(find(&["garden"]), [("Quince".to_string(), vec!["fruit".to_string(), "garden".into()])]);
        assert_eq!((find(&["fruit"]).len(), find(&[]).len(), find(&["none"]).len()), (1, 4, 0));
        // one can be a part of another by its name; and nothing it is called is taken for a folder
        assert_eq!((find(&["house"]).len(), find(&["house/roof"]).len(), find(&["house/r"]).len(), find(&["roof"]).len(), find(&["/odd/"]).len()), (2, 1, 0, 0, 1));
    }

    #[test]
    fn a_collection_has_settings_of_its_own() {
        let d = tempfile::tempdir().unwrap();
        let mut c = with(json!([
            {"id": "engine", "settings": {"indexing": {"learn": {"code": true}, "passage": 300}}},
            {"id": "old", "settings": {"indexing": {"learn": {"code": false, "document": false}}, "ranking": {"kinds": {"code": 2}}}},
        ]));
        let ix = Index::open(d.path(), c.clone()).unwrap();
        ix.set_model("test", 64).unwrap();
        let src = ix.source("files", "Files").unwrap();
        let code = |i: u32, of: &[&str]| within(item(Kind::Code, &format!("/{i}.rs"), &format!("moor{i}.rs"), "/// Ties the boat to the quay and keeps it there.\nfn moor(boat: &Boat) { boat.stop(); }"), of);
        let long = item(Kind::Document, "/log.txt", "Log.txt", &(0..20).map(|i| format!("On day {i} the boat left the harbour and came back with fish.\n\n")).collect::<String>());
        ix.put_all(src, 1, vec![code(1, &["engine"]), code(2, &[]), code(3, &["old"]), code(4, &["old", "engine"]), within(long.clone(), &["engine"]), within(Found { ext: "/b.txt".into(), ..long }, &["old"])]).unwrap();
        settle(&ix);
        let learned = |ix: &Index| (1..=6).map(|i| ix.store.chunks_of(i, 0, 99).unwrap().iter().filter(|c| ix.vectors().unwrap().vector(c.id).is_some()).count()).collect::<Vec<_>>();
        // where both say something of code, the first one does
        let of = learned(&ix);
        assert!(of[..4] == [1, 0, 0, 1] && of[4] > 3 && of[5] == 0, "{of:?}");
        assert!(ix.store.chunks_of(5, 0, 99).unwrap().len() > ix.store.chunks_of(6, 0, 99).unwrap().len() * 2, "cut shorter there");
        // moved: only what is learned otherwise there is gone over
        let set = |ids: &[&str]| ix.store.set_of(&ids.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        ix.moved(&[(1, 0), (2, set(&["engine"])), (3, 0)]).unwrap();
        assert_eq!(ix.store.waiting().unwrap().1, 1);
        settle(&ix);
        assert_eq!(learned(&ix)[..4], [0, 1, 0, 1]);
        // searched alone, its own order counts; beside others the general one
        let first = |f: &[&str]| ix.search(&Request { text: "boat".into(), filter: Filter { collections: f.iter().map(|s| s.to_string()).collect(), ..Default::default() }, ..Default::default() }, None).unwrap().results[0].item.kind;
        assert_eq!((first(&["old"]), first(&["old", "engine"]) == first(&["everything"])), (Kind::Code, true));
        // the settings of one change: all that is in it follows, and nothing is gone over twice
        while ix.go_over(2).unwrap() {}
        c.change_collection("engine", &json!({"settings": {"indexing": {"learn": null}}})).unwrap();
        ix.set_config(c.clone()).unwrap();
        while ix.go_over(2).unwrap() {}
        settle(&ix);
        let of = learned(&ix);
        assert!(of[..4] == [0; 4] && of[4] > 3 && of[5] == 0, "{of:?}");
        ix.set_config(c).unwrap();
        assert!(!ix.go_over(2).unwrap());
        agrees(&ix);
    }

    fn filled() -> (tempfile::TempDir, Index) {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), Config::default()).unwrap();
        ix.set_model("test", 64).unwrap();
        let (files, chats) = (ix.source("files", "Files").unwrap(), ix.source("slack:acme", "Slack").unwrap());
        let put = |src, f| ix.put(src, 1, f).unwrap();
        put(files, Found { place: "~/Documents/Home".into(), ..item(Kind::Document, "/d/lease.pdf", "Lease 2024.pdf", "The tenant pays the landlord a monthly sum for the apartment. Notice is three months.") });
        put(files, Found { place: "~/Documents".into(), ..item(Kind::Document, "/d/ferry.md", "Ferry times.md", "The boat to the island leaves at nine from the old harbour.") });
        put(files, Found { place: "~/Documents".into(), ..item(Kind::Document, "/d/pasta.txt", "Pasta.txt", "Cook the pasta in salted water, then finish it in the sauce. Dinner for four.") });
        put(chats, Found { author: "Anna Rossi".into(), people: vec!["Anna Rossi".into(), "Ben".into()], place: "#general".into(), ..item(Kind::Message, "c1/1", "Anna Rossi in #general", "Did somebody pay the invoice for the new chairs? The receipt is missing.") });
        for i in 0..30 {
            put(files, Found { place: "~/Downloads".into(), ..item(Kind::Document, &format!("/x/{i}"), &format!("Report {i}.txt"), &format!("Numbers and tables of department {i}, with nothing of interest in them.")) });
        }
        settle(&ix);
        (d, ix)
    }

    #[test]
    fn finds_by_words_by_the_start_of_a_word_and_by_meaning() {
        let (_d, ix) = filled();
        assert_eq!(titles(&ix, "harbour")[0], "Ferry times.md");
        assert_eq!(titles(&ix, "ferr")[0], "Ferry times.md");
        // no word in common
        assert_eq!(titles(&ix, "rent for my flat")[0], "Lease 2024.pdf");
        let a = ix.search(&Request { text: "old harbour".into(), ..Default::default() }, None).unwrap();
        let h = &a.results[0];
        assert!(h.text.iter().skip(1).step_by(2).any(|t| t == "harbour"), "{:?}", h.text);
        assert!(h.why.iter().any(|w| matches!(w, Why::Text { .. })) && a.groups == [(Group::Files, 1)]);
    }

    #[test]
    fn searches_and_new_sources_do_not_wait_for_each_other_for_ever() {
        let (_d, ix) = filled();
        let ix = Arc::new(ix);
        let (to, done) = std::sync::mpsc::channel();
        let (a, b, told) = (ix.clone(), ix, to.clone());
        std::thread::spawn(move || {
            (0..200).for_each(|n| _ = a.source(&format!("mail:{n}"), "Mail").unwrap());
            told.send(()).unwrap();
        });
        std::thread::spawn(move || {
            (0..200).for_each(|_| assert_eq!(titles(&b, "harbour")[0], "Ferry times.md"));
            to.send(()).unwrap();
        });
        (0..2).for_each(|_| done.recv_timeout(Duration::from_secs(60)).unwrap());
    }

    #[test]
    fn a_long_document_is_shown_where_it_says_so() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), Config::default()).unwrap();
        ix.set_model("test", 64).unwrap();
        let src = ix.source("files", "Files").unwrap();
        let parts: String = ["Ferry", "Lamps", "Pasta", "Flags", "Invoice", "Kitten", "Engines", "Paint", "Lease", "Charts"].iter().map(|n| format!("## {n}\n\n{}\n\n", format!("What the keeper of the {} has to know before he begins his day. ", n.to_lowercase()).repeat(14))).collect();
        ix.put(src, 1, item(Kind::Document, "/d/handbook.md", "Handbook.md", &parts)).unwrap();
        let find = |text: &str| ix.search(&Request { text: text.into(), ..Default::default() }, Some(&meaning(text))).unwrap().results.remove(0);
        while ix.write_words(100).unwrap() > 0 {}
        // its overview alone has all three, and stands for it while nothing else is known
        assert_eq!(find("ferry pasta invoice").place, OVERVIEW);
        settle(&ix);
        let h = find("ferry pasta invoice");
        assert!(h.place != OVERVIEW && ["Ferry", "Pasta", "Invoice"].iter().any(|n| h.text.concat().starts_with(n)), "{} {:?}", h.place, h.text);
        let e = ix.evidence(&Request { text: "ferry pasta invoice".into(), ..Default::default() }, Some(&meaning("ferry pasta invoice")), 3).unwrap();
        assert!(e[0].passages.iter().any(|p| p.ord == h.ord) && e[0].passages.iter().all(|p| !p.text.starts_with("Charts") && !p.text.starts_with("## Charts")));
        assert_ne!(find("ferry pasta invoice handbook").place, OVERVIEW);
    }

    #[test]
    fn what_is_worth_it_is_learned_in_its_turn_and_the_rest_left_to_its_words() {
        let d = tempfile::tempdir().unwrap();
        let open = |c: &Config| { let ix = Index::open(d.path(), c.clone()).unwrap(); ix.set_model("test", 64).unwrap(); ix };
        let mut c = Config::default();
        let ix = open(&c);
        let src = ix.source("files", "Files").unwrap();
        let long = |what: &str| (0..80).map(|i| format!("The {what} number {i} leaves the old harbour at nine and is back before dark.")).collect::<Vec<_>>().join(" ");
        let of = |day: i64, f: Found| ix.put(src, 1, Found { modified: Some(day * 86_400_000), ..f }).unwrap();
        of(9, item(Kind::Document, "/new", "New.txt", &long("boat")));
        of(1, item(Kind::Document, "/old", "Old.txt", &long("ferry")));
        of(5, item(Kind::Code, "/code", "moor.rs", "fn moor(boat: &Boat) { boat.stop(); }"));
        of(6, Found { words_only: true, ..item(Kind::Note, "/said", "Shopping", "Bread, milk and a rope for the boat.") });
        let turns = |ix: &Index| {
            let mut all: Vec<(String, bool)> = ix.to_embed(100, None).unwrap().into_iter().map(|t| (t.item.title, t.chunk.ord == 0 || t.chunk.place == chunk::OVERVIEW)).collect();
            all.dedup();
            all
        };
        let s = |t: &str, first| (t.to_string(), first);
        // of each the beginning, from the newest on, and then the rest
        assert_eq!(turns(&ix), [s("New.txt", true), s("Old.txt", true), s("New.txt", false), s("Old.txt", false)]);
        settle(&ix);
        let n = ix.vectors().unwrap().len();
        assert!(titles(&ix, "moor")[0] == "moor.rs" && titles(&ix, "rope")[0] == "Shopping");

        // code too from now on; but not what its source left to its words
        c.indexing.learn.insert("code".into(), true);
        ix.set_config(c.clone()).unwrap();
        while ix.go_over(1).unwrap() {}
        assert_eq!(turns(&ix), [s("moor.rs", true)]);
        settle(&ix);
        assert_eq!(ix.vectors().unwrap().len(), n + 1);
        // and no longer
        c.indexing.learn.insert("code".into(), false);
        ix.set_config(c.clone()).unwrap();
        while ix.go_over(1).unwrap() {}
        assert!(ix.vectors().unwrap().len() == n && turns(&ix).is_empty() && titles(&ix, "moor")[0] == "moor.rs");

        // an index of a Crowler that learned everything
        let all: Vec<u64> = (1..=4).flat_map(|i| ix.store.chunks_of(i, 0, 99).unwrap()).map(|c| c.id).collect();
        ix.store.learn_these(&all).unwrap();
        ix.store.set(GONE_OVER, "").unwrap();
        drop(ix);
        let ix = open(&c);
        assert_eq!(turns(&ix).iter().filter(|t| t.0 == "moor.rs").count(), 1);
        assert!(ix.go_over(3).unwrap() && ix.go_over(3).unwrap());
        while ix.go_over(3).unwrap() {}
        assert_eq!(turns(&ix).iter().filter(|t| t.0 == "moor.rs").count(), 0);
        // what is done is not done again
        drop(ix);
        assert!(!open(&c).go_over(3).unwrap());
    }

    #[test]
    fn filters_typed_and_set() {
        let (_d, ix) = filled();
        assert_eq!(titles(&ix, "in:slack invoice"), ["Anna Rossi in #general"]);
        assert_eq!(titles(&ix, "from:anna"), ["Anna Rossi in #general"]);
        assert!(titles(&ix, "in:files invoice").iter().all(|t| !t.contains("Anna")));
        let only = |f: Filter| ix.search(&Request { filter: f, limit: 100, ..Default::default() }, None).unwrap().results;
        assert_eq!(only(Filter { groups: vec![Group::Messages], ..Default::default() }).len(), 1);
        assert_eq!(only(Filter { exts: vec!["pdf".into()], ..Default::default() }).len(), 1);
        assert_eq!(only(Filter { places: vec!["documents".into()], ..Default::default() }).len(), 3);
    }

    #[test]
    fn each_filter_finds_just_what_fits() {
        use std::collections::BTreeSet;
        const DAY: Millis = 86_400_000;
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(&d.path().join("index"), with(json!([{"id": "boats"}, {"id": "few"}, {"id": "work", "sources": ["mail:work"]}, {"id": "private", "apart": true, "sources": ["notes\tof mine"]}]))).unwrap();
        ix.set_model("test", 64).unwrap();
        let names = ["files", "mail:home", "mail:work", "notes\tof mine"];
        let sources = names.map(|s| ix.source(s, s).unwrap());
        let t = now();
        // the collections each is in, beside those that have its source
        let within = std::cell::RefCell::new(HashMap::<String, Vec<String>>::new());
        // `again`: what is known of it is another, its words are the same
        let put = |i: u64, again: u64| {
            let same = |n: u64, of: u64| crate::model::hash64(&[&format!("{i} {n}")]) % of;
            let h = |n: u64, of: u64| crate::model::hash64(&[&format!("{i} {n} {again}")]) % of;
            let kind = [Kind::Document, Kind::Document, Kind::Document, Kind::Sheet, Kind::Mail, Kind::Mail, Kind::Mail, Kind::Note, Kind::Event, Kind::Image][same(0, 10) as usize];
            let mut f = item(kind, &format!("/n/{i}"), &format!("Harbour {i}"), &format!("The keeper of the harbour has {i} boats."));
            let date = |n: u64| (h(n, 9) > 0).then(|| t - (h(n + 1, 400) * DAY as u64 + h(n + 2, DAY as u64)) as i64);
            (f.created, f.modified) = (date(1), date(4));
            f.people = vec![["Anna Rossi", "Ben Okafor", "Cleo Brandt"][same(7, 3) as usize].into()];
            f.place = ["Inbox", "Inbox / Old", "Drafts"][same(11, 3) as usize].into();
            f.starred = h(8, 30) == 0;
            f.extra = json!({"level": h(9, 5)}).as_object().unwrap().clone();
            if kind == Kind::Image {
                f.parts.push(Part::Picture { media: Media::File(format!("/n/{i}")), place: String::new(), words: String::new(), page: false });
            }
            f.collections = [("boats", 2), ("few", 60), ("work", 9), ("private", 12)].iter().enumerate().filter(|(n, (_, of))| h(20 + *n as u64, *of) == 0).map(|(_, (id, _))| id.to_string()).collect();
            within.borrow_mut().insert(f.ext.clone(), f.collections.clone());
            ix.put(sources[same(10, 4) as usize], 1, f).unwrap()
        };
        // whether something is in an automatic collection
        let by_itself = |c: &str, i: &Item| match c {
            "@emails" => i.kind == Kind::Mail,
            "@documents:files" => matches!(i.kind, Kind::Document | Kind::Sheet) && i.source == "files",
            "@sheets:mail" => i.kind == Kind::Sheet && i.source.starts_with("mail:"),
            "@emails:mail:work/Inbox" => i.kind == Kind::Mail && i.source == "mail:work" && i.place != "Drafts",
            "@images" => i.kind == Kind::Image,
            "@notes:files/Drafts" => i.kind == Kind::Note && i.source == "files" && i.place == "Drafts",
            _ => false,
        };
        let check = |seed: u64| {
            let all: Vec<Item> = ix.store.items(&(1..=700).collect::<Vec<_>>()).unwrap();
            assert_eq!(all.len(), 700);
            let mut asked = 0;
            for n in 0..80u64 {
                let h = |k: u64, of: u64| crate::model::hash64(&[&format!("{seed} {n} {k}")]) % of;
                let mut f = Filter::default();
                match h(0, 3) {
                    0 => f.kinds = vec![[Kind::Sheet, Kind::Event, Kind::Image, Kind::Document][h(1, 4) as usize]],
                    1 => f.groups = vec![[Group::Mail, Group::Notes][h(1, 2) as usize]],
                    _ => {}
                }
                if h(2, 3) == 0 {
                    f.sources = vec![["mail", "mail:work", names[3]][h(3, 3) as usize].into()];
                }
                if h(4, 2) == 0 {
                    f.after = Some(t - (h(5, 420) * DAY as u64 + h(6, DAY as u64)) as i64);
                }
                if h(7, 3) == 0 {
                    f.before = Some(f.after.unwrap_or(t - 400 * DAY) + (h(8, 60) * DAY as u64 + h(9, DAY as u64)) as i64);
                }
                (f.pinned, f.looks) = (h(10, 6) == 0, h(11, 6) == 0);
                if h(12, 5) == 0 {
                    f.people = vec!["ben".into()];
                }
                if h(13, 5) == 0 {
                    f.extra = json!({"level": [1, 3]}).as_object().unwrap().clone();
                }
                let some = |n: u64| ["boats", "few", "work", "private", "everything", "none", "@emails", "@documents:files", "@sheets:mail", "@emails:mail:work/Inbox", "@images", "@notes:files/Drafts"][n as usize].to_string();
                if h(14, 2) == 0 {
                    f.collections = (0..1 + h(15, 2)).map(|k| some(h(16 + k, 12))).collect();
                }
                if h(18, 4) == 0 {
                    f.not_in = vec![some([0, 1, 2, 3, 6, 7, 9][h(19, 7) as usize])];
                }
                let fits = |i: &&Item| {
                    let date = i.date() / 60_000 * 60_000;
                    let is_in = |c: &str| within.borrow()[&i.ext].iter().any(|x| x == c) || (c, i.source.as_str()) == ("work", "mail:work") || (c, i.source.as_str()) == ("private", names[3]) || by_itself(c, i);
                    let by_itself = |c: &String| by_itself(c, i);
                    let all = f.collections.is_empty() || f.collections.iter().any(|c| c == "everything" || by_itself(c));
                    (f.collections.iter().any(|c| !by_itself(c) && is_in(c)) || all && !is_in("private"))
                        && !f.not_in.iter().any(|c| is_in(c))
                        && (f.kinds.is_empty() || f.kinds.contains(&i.kind))
                        && (f.groups.is_empty() || f.groups.contains(&i.kind.group()))
                        && f.sources.iter().all(|s| i.source == *s || i.source.starts_with(&format!("{s}:")))
                        && f.after.is_none_or(|a| date >= a)
                        && f.before.is_none_or(|b| date < b)
                        && (!f.pinned || i.pinned || i.starred)
                        && (!f.looks || i.kind == Kind::Image)
                        && (f.people.is_empty() || i.people[0].starts_with("Ben"))
                        && (f.extra.is_empty() || [1, 3].contains(&i.extra["level"].as_u64().unwrap()))
                };
                let want: BTreeSet<u32> = all.iter().filter(fits).map(|i| i.id).collect();
                let found: BTreeSet<u32> = ix.search(&Request { text: "harbour".into(), filter: f.clone(), limit: 2000, ..Default::default() }, None).unwrap().results.iter().map(|h| h.item.id).collect();
                assert_eq!(found, want, "{f:?}");
                let allowed = ix.allowed(&f, true).unwrap();
                asked += (f.people.is_empty() && f.extra.is_empty() && allowed.places.is_some()) as usize;
                let counted: usize = ix.counts_in(&Filter { collections: f.collections.clone(), not_in: f.not_in.clone(), ..Default::default() }).unwrap().iter().map(|c| c.1).sum();
                assert!(counted >= want.len() && (allowed.asks() || f.kinds.len() + f.groups.len() + f.sources.len() > 0 || counted == want.len()));
                if !f.looks {
                    let near = ix.near(&ix.vectors().unwrap(), &meaning("harbour"), 2000, &allowed, None).unwrap();
                    assert_eq!(near.texts.iter().map(|h| h.item).collect::<BTreeSet<_>>(), want, "{f:?}");
                }
            }
            assert!((20..70).contains(&asked), "{asked} filters asked the marks what is known of all");
        };
        (0..700).for_each(|i| _ = put(i, 0));
        settle(&ix);
        check(1);
        // changed so that no word of it did, but a picture may be another: each is found by what it is now
        let image = |i: u64| ix.store.item(i as u32 + 1).unwrap().unwrap().kind == Kind::Image;
        assert!((0..700).step_by(3).all(|i| put(i, 1) == Put::Same || image(i)));
        (5..700).step_by(40).for_each(|i| ix.pin(i, true).unwrap());
        assert!(ix.store.waiting().unwrap().2 > 200);
        settle(&ix);
        check(2);
        // handed in as it is, or pinned as it was, there is nothing to write
        assert!((0..700).step_by(3).all(|i| put(i, 1) == Put::Same));
        ix.pin(5, true).unwrap();
        assert_eq!(ix.store.waiting().unwrap().2, 0);
        ix.pin(5, false).unwrap();
        assert_eq!(ix.store.waiting().unwrap().2, 1);
    }

    #[test]
    fn the_things_of_an_app_are_left_as_they_are() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open_of_app(d.path(), Config::default()).unwrap();
        ix.set_model("test", 64).unwrap();
        let (guide, settings) = (ix.source("guide", "Guide").unwrap(), ix.source("settings", "Settings").unwrap());
        let same = "How long a boat may stay in the harbour before the keeper is told.";
        let extra = |v: Value| v.as_object().unwrap().clone();
        ix.put(guide, 1, Found { extra: extra(json!({"for": ["ana", "ben"], "level": 2, "new": true})), ..item(Kind::Note, "a", "Stay", same) }).unwrap();
        ix.put(settings, 1, Found { extra: extra(json!({"for": "ana", "level": 10})), ..item(Kind::Note, "b", "Stay", same) }).unwrap();
        let todo = ix.to_embed(9, None).unwrap();
        let mut config = Config::default();
        config.meaning.about = of_an_app();
        ix.set_config(config).unwrap();
        // nothing is added to its words, neither for the model nor for the word index
        assert_eq!(ix.passage(&todo[0]), format!("Document: Stay\n{same}"));
        settle(&ix);
        assert!(["note", "guide", "from", "2026"].iter().all(|w| titles(&ix, w).is_empty()));
        // what is alike stays apart: it may be two things to the app
        let only = |v: Value| { let mut e = ix.search(&Request { text: "harbour keeper".into(), filter: Filter { extra: extra(v), ..Default::default() }, ..Default::default() }, None).unwrap().results.into_iter().map(|h| h.item.ext).collect::<Vec<_>>(); e.sort(); e };
        assert_eq!(only(json!({})), ["a", "b"]);
        // by the app's own marks: one value, one of several, one of a list, and all marks at once
        assert_eq!(only(json!({"for": "ana"})), ["a", "b"]);
        assert_eq!(only(json!({"for": "ben"})), ["a"]);
        assert_eq!(only(json!({"for": ["ben", "cleo"], "level": 2})), ["a"]);
        assert_eq!(only(json!({"level": [2, 10]})), ["a", "b"]);
        assert_eq!(only(json!({"new": true})), ["a"]);
        assert!(only(json!({"for": "an"})).is_empty() && only(json!({"for": []})).is_empty() && only(json!({"none\" OR 1": 1})).is_empty());
        // a text that nobody typed
        let ask = |as_is| ix.search(&Request { text: "from:keeper -boat \"told harbour\"".into(), as_is, ..Default::default() }, None).unwrap().results.len();
        assert_eq!((ask(false), ask(true)), (0, 2));
    }

    #[test]
    fn pictures_alone_and_a_picture_as_the_question() {
        let (_d, ix) = filled();
        let src = ix.source("files", "Files").unwrap();
        let photo = |name: &str, words: &str| Found { parts: vec![Part::Picture { media: Media::File(format!("/p/{name}")), place: String::new(), words: words.into(), page: false }], ..item(Kind::Image, &format!("/p/{name}"), name, "") };
        ix.put(src, 1, photo("a.jpg", "a ferry on the sea by an island")).unwrap();
        ix.put(src, 1, photo("b.jpg", "a cat, a kitten, a pet")).unwrap();
        settle(&ix);
        let names = |r: &Request, v: Option<&[f32]>| ix.search(r, v).unwrap().results.into_iter().map(|h| h.item.title).collect::<Vec<_>>();
        let looks = Filter { looks: true, ..Default::default() };
        // nothing asked: all there is a picture of, and nothing else
        let mut all = names(&Request { filter: looks.clone(), ..Default::default() }, None);
        all.sort();
        assert_eq!(all, ["a.jpg", "b.jpg"]);
        // by words, only those
        assert_eq!(names(&Request { text: "island".into(), filter: looks.clone(), ..Default::default() }, None), ["a.jpg"]);
        // a picture without a word: its vector is the question, and texts that mean the same come too
        let v = meaning("a boat on the sea");
        let found = names(&Request { picture: "x".into(), ..Default::default() }, Some(&v));
        assert!(found[..2].contains(&"a.jpg".to_string()) && found[..2].contains(&"Ferry times.md".to_string()), "{found:?}");
        assert_eq!(names(&Request { picture: "x".into(), filter: looks, ..Default::default() }, Some(&v))[0], "a.jpg");
        // after a new start the mark is still there
        ix.reload().unwrap();
        assert_eq!(names(&Request { filter: Filter { looks: true, ..Default::default() }, ..Default::default() }, None).len(), 2);
    }

    #[test]
    fn a_photo_found_by_its_look_and_by_its_description_counts_both() {
        let (_d, ix) = filled();
        let src = ix.source("files", "Files").unwrap();
        for name in ["IMG_1.jpg", "IMG_2.jpg", "IMG_3.jpg"] {
            let part = Part::Picture { media: Media::File(format!("/p/{name}")), place: String::new(), words: String::new(), page: false };
            ix.put(src, 1, Found { parts: vec![part], ..item(Kind::Image, &format!("/p/{name}"), name, "") }).unwrap();
        }
        let id = |name: &str| ix.store.by_ext(src, &[format!("/p/{name}")]).unwrap()[0];
        let one = ix.store.items(&[id("IMG_1.jpg")]).unwrap().remove(0);
        ix.store.label(one.id, one.hash, 2, "Travel", &[], "A small boat by an island in the evening").unwrap();
        while ix.write_words(100).unwrap() > 0 {}
        let shows = |i: u32| meaning(if i == id("IMG_3.jpg") { "a cat, a kitten" } else { "a boat, an island" });
        let made: Vec<_> = ix.to_embed(100, None).unwrap().iter().map(|t| (t.chunk.id, t.item.id, true, Some(shows(t.item.id)))).collect();
        ix.embedded(ix.turn(), &made).unwrap();

        let r = Request { text: "boat island".into(), filter: Filter { looks: true, ..Default::default() }, ..Default::default() };
        let found = ix.search(&r, Some(&meaning("boat island"))).unwrap().results;
        assert_eq!(found.iter().map(|h| h.item.title.as_str()).collect::<Vec<_>>(), ["IMG_1.jpg", "IMG_2.jpg"]);
        let looks = |h: &Hit| h.why.iter().find_map(|w| if let Why::Looks { how } = w { Some(*how) } else { None });
        assert!(looks(&found[0]).is_some() && looks(&found[0]) == looks(&found[1]), "{:?} {:?}", found[0].why, found[1].why);
        assert!(found[0].fits > found[1].fits + 0.02, "{} {}", found[0].fits, found[1].fits);
        // it has no text of its own: its description says why it is here
        assert_eq!(found[0].text, ["A small ", "boat", " by an ", "island", " in the evening"]);
        assert!(found[0].why.contains(&Why::Told { words: vec!["boat".into(), "island".into()] }), "{:?}", found[0].why);
    }

    #[test]
    fn what_a_result_shows_of_its_text() {
        let (_d, ix) = filled();
        let one = ix.store.items(&[1]).unwrap().remove(0);
        let of = |kind, title: &str, summary: &str| Item { kind, title: title.into(), summary: summary.into(), ..one.clone() };
        assert_eq!(shown(&of(Kind::Note, "Kitchen plan.md", ""), "# Kitchen plan\n- Order tiles", true), "Order tiles");
        assert_eq!(shown(&of(Kind::Note, "Tiles", ""), "Tiles", false), "Tiles");
        assert_eq!(shown(&of(Kind::Sheet, "Budget.xlsx", ""), "What | Euros\nWhat: Tiles; Euros: 312", false), "What: Tiles; Euros: 312");
        // what stands on a sign in a photo is shown when it was asked for
        let photo = of(Kind::Image, "IMG_1.jpg", "A tram in a street");
        assert_eq!((shown(&photo, "3'900", false), shown(&photo, "Rua da Prata", true)), ("A tram in a street".into(), "Rua da Prata".into()));
    }

    #[test]
    fn a_source_switched_off_is_kept_but_not_found() {
        let (_d, ix) = filled();
        let all = ix.items();
        assert!(titles(&ix, "invoice chairs").contains(&"Anna Rossi in #general".to_string()));
        ix.hide(["slack:acme".to_string()].into());
        assert!(!titles(&ix, "invoice chairs").contains(&"Anna Rossi in #general".to_string()));
        assert_eq!(ix.items(), all - 1);
        // asked for by name it stays away too, and so does what is only like it
        let r = Request { filter: Filter { sources: vec!["slack".into()], ..Default::default() }, ..Default::default() };
        assert!(ix.search(&r, None).unwrap().results.is_empty());
        ix.hide(HashSet::new());
        assert_eq!((ix.items(), ix.search(&r, None).unwrap().results.len()), (all, 1));
    }

    #[test]
    fn a_source_set_aside_is_found_only_by_who_looks_in_it() {
        let (_d, ix) = filled();
        let all = ix.items();
        ix.set_aside(["slack:acme".to_string()].into());
        assert_eq!(ix.items(), all);
        let said = "Anna Rossi in #general".to_string();
        assert!(!titles(&ix, "invoice chairs").contains(&said) && !titles(&ix, "").contains(&said));
        let of = |filter: Filter| ix.search(&Request { text: "invoice chairs".into(), filter, ..Default::default() }, None).unwrap().results.iter().map(|r| r.item.title.clone()).collect::<Vec<_>>();
        assert!(of(Filter { sources: vec!["slack".into()], ..Default::default() }).contains(&said));
        assert!(of(Filter { collections: vec!["@messages".into()], ..Default::default() }).contains(&said));
        assert!(!of(Filter { kinds: vec![Kind::Message], ..Default::default() }).contains(&said));
        ix.set_aside(HashSet::new());
        assert!(titles(&ix, "invoice chairs").contains(&said));
    }

    #[test]
    fn follows_changes_and_removals() {
        let (_d, ix) = filled();
        let src = ix.source("files", "Files").unwrap();
        let before = ix.changes();
        assert_eq!(ix.put(src, 2, item(Kind::Document, "/d/ferry.md", "Ferry times.md", "The boat now leaves at ten from the new terminal.")).unwrap(), Put::Changed);
        settle(&ix);
        assert!(ix.changes() > before);
        assert_eq!(ix.telling(&["Rabies booster for Miso. The rabies booster is due in March.".into()], 2), ["booster", "rabies"]);
        assert_eq!(titles(&ix, "terminal")[0], "Ferry times.md");
        assert!(!titles(&ix, "harbour").contains(&"Ferry times.md".to_string()));
        let id = ix.store.by_ext(src, &["/d/ferry.md".into()]).unwrap();
        ix.remove(&id).unwrap();
        settle(&ix);
        assert!(!titles(&ix, "ferry boat island").contains(&"Ferry times.md".to_string()));
        assert_eq!(ix.items(), 33);
        assert_eq!(ix.remove_source("slack:acme").unwrap(), 1);
        assert_eq!(ix.items(), 32);
    }

    #[test]
    fn several_handed_in_together_are_kept_as_one_by_one() {
        let d = tempfile::tempdir().unwrap();
        let (one, lot) = (Index::open(&d.path().join("one"), Config::default()).unwrap(), Index::open(&d.path().join("lot"), Config::default()).unwrap());
        let src = [&one, &lot].map(|ix| { ix.set_model("test", 64).unwrap(); ix.source("files", "Files").unwrap() });
        let note = |i: u32, text: &str| item(Kind::Document, &format!("/n/{i}"), &format!("Note {i}"), text);
        // new ones; then the same again, another text, one that is new, and that once more
        let lots = [(1..=40).map(|i| note(i, "The ferry leaves at nine")).collect::<Vec<_>>(), vec![], vec![note(3, "The ferry leaves at nine"), note(4, "A tram to the harbour"), note(60, "A bus over the bridge"), note(60, "A train through the hills")]];
        for (scan, all) in lots.iter().enumerate() {
            let how: Vec<Put> = all.iter().map(|f| one.put(src[0], scan as i64, f.clone()).unwrap()).collect();
            assert_eq!(lot.put_all(src[1], scan as i64, all.clone()).unwrap(), how);
            [&one, &lot].iter().for_each(|ix| settle(ix));
        }
        for ix in [&one, &lot] {
            agrees(ix);
            assert_eq!((ix.items(), ix.vectors().unwrap().len(), titles(ix, "tram"), titles(ix, "train")), (41, 41, vec!["Note 4".to_string()], vec!["Note 60".to_string()]));
            assert!(titles(ix, "bus bridge").iter().all(|t| t != "Note 60"));
        }
    }

    #[test]
    fn the_same_thing_twice_is_one_result() {
        let (_d, ix) = filled();
        let src = ix.source("files", "Files").unwrap();
        ix.put(src, 1, Found { place: "~/Desktop".into(), ..item(Kind::Document, "/desk/lease copy.pdf", "Lease 2024 copy.pdf", "The tenant pays the landlord a monthly sum for the apartment. Notice is three months.") }).unwrap();
        settle(&ix);
        let a = ix.search(&Request { text: "lease".into(), ..Default::default() }, None).unwrap();
        assert_eq!(a.results.len(), 1);
        assert_eq!(a.results[0].also.len(), 1);
    }

    #[test]
    fn what_was_picked_and_used_comes_first() {
        let (_d, ix) = filled();
        let nine = |ix: &Index| titles(ix, "report").iter().position(|t| t == "Report 9.txt").unwrap();
        let id = ix.store.by_ext(ix.source("files", "Files").unwrap(), &["/x/9".into()]).unwrap()[0];
        for _ in 0..3 {
            ix.opened(id, "report").unwrap();
        }
        assert_eq!(nine(&ix), 0);
        let start = ix.search(&Request::default(), None).unwrap().results;
        assert_eq!(start[0].item.title, "Report 9.txt");
        ix.store.note_asked("report 9").unwrap();
        assert_eq!(ix.complete("rep", 3).unwrap()[..2], ["report", "report 9"]);
    }

    #[test]
    fn what_is_used_most_is_found_by_its_first_letters() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), Config::default()).unwrap();
        let src = ix.source("files", "Files").unwrap();
        // many words begin so, and each stands in more names than the one that is used
        for i in 0..156u8 {
            let word = format!("Sla{}{}", (b'a' + i / 3 / 26) as char, (b'a' + i / 3 % 26) as char);
            ix.put(src, 1, item(Kind::Document, &format!("/n/{i}"), &word, "nothing of note")).unwrap();
        }
        ix.put(src, 1, Found { uses: 40, used: Some(now()), ..item(Kind::App, "/a/slack", "Slack", "") }).unwrap();
        while ix.write_words(100).unwrap() > 0 {}
        assert!(!titles(&ix, "sl").contains(&"Slack".to_string()));
        ix.refresh_often().unwrap();
        assert_eq!(titles(&ix, "sl")[0], "Slack");
        assert!(titles(&ix, "sl").len() > 30 && titles(&ix, "sla")[0] == "Slack");
    }

    #[test]
    fn what_changes_while_it_is_taken_in_is_not_lost() {
        let (_d, ix) = filled();
        let files = ix.source("files", "Files").unwrap();
        let write = |text: &str| ix.put(files, 1, item(Kind::Note, "/d/note", "Note", text)).unwrap();
        // changed between the reading of its text and the end of the writing
        write("The key is under the green pot.");
        let words = ix.store.to_words(0, 9).unwrap();
        let (todo, turn) = (ix.to_embed(9, None).unwrap(), ix.turn());
        write("The key is with the neighbour.");
        ix.store.words_done(&words).unwrap();
        ix.embedded(turn, &made(&todo)).unwrap();
        assert_eq!((ix.store.to_words(0, 9).unwrap().len(), ix.to_embed(9, None).unwrap().len()), (1, 1));
        assert!(!ix.vectors().unwrap().has(todo[0].chunk.id));
        settle(&ix);
        assert_eq!(titles(&ix, "neighbour")[0], "Note");
        // taken out and put back at once
        let id = ix.store.version(files, "/d/note").unwrap().unwrap().0;
        ix.remove(&[id]).unwrap();
        let words = ix.store.to_words(0, 9).unwrap();
        write("The key is with the neighbour.");
        ix.store.words_done(&words).unwrap();
        settle(&ix);
        assert_eq!(titles(&ix, "neighbour")[0], "Note");
        // made by the model of before, or with what was told of each item before
        write("The key is lost.");
        let todo = ix.to_embed(9, None).unwrap();
        ix.set_model("another", 64).unwrap();
        ix.embedded(turn, &made(&todo)).unwrap();
        assert!(ix.vectors().unwrap().is_empty());
        let turn = ix.turn();
        ix.set_config(Config::default().patched(&json!({"meaning": {"about": {"date": false}}})).unwrap()).unwrap();
        ix.embedded(turn, &made(&todo)).unwrap();
        assert!(ix.vectors().unwrap().is_empty());
    }

    #[test]
    fn what_the_user_puts_last_is_still_found() {
        let (_d, ix) = filled();
        ix.put(ix.source("files", "Files").unwrap(), 1, item(Kind::Note, "/d/harbour", "Harbour", "The old harbour, from the hill.")).unwrap();
        settle(&ix);
        assert_eq!(titles(&ix, "harbour"), ["Harbour", "Ferry times.md"]);
        ix.set_config(Config::default().patched(&json!({"ranking": {"kinds": {"note": 0}}})).unwrap()).unwrap();
        let now = titles(&ix, "harbour");
        assert_eq!((now[0].as_str(), now.last().unwrap().as_str()), ("Ferry times.md", "Harbour"));
    }

    #[test]
    fn what_is_closed_is_never_found() {
        let (_d, ix) = filled();
        let src = ix.source("mail", "Mail").unwrap();
        ix.put(src, 1, item(Kind::Mail, "/m/1", "The flat", "The landlord writes about the lease and the rent.")).unwrap();
        settle(&ix);
        let mail = ix.store.by_ext(src, &["/m/1".into()]).unwrap()[0];
        let lease = ix.store.by_ext(ix.source("files", "Files").unwrap(), &["/d/lease.pdf".into()]).unwrap()[0];
        let closed = Filter { without: vec![Group::Mail], ..Default::default() };
        let found = |text: &str, filter: &Filter| {
            let r = Request { text: text.into(), filter: filter.clone(), ..Default::default() };
            let q = ix.question(&r).map(|q| meaning(&q));
            ix.search(&r, q.as_deref()).unwrap().results.into_iter().map(|h| h.item.id).collect::<Vec<_>>()
        };
        assert!(found("lease", &Filter::default()).contains(&mail) && found("lease", &closed).contains(&lease));
        // not by asking for it by its tab or its kind either, in the words or beside them, nor with nothing to look for
        for (text, filter) in [("lease", &closed), ("lease type:mail", &closed), ("type:mail", &closed), ("", &closed), ("lease", &Filter { kinds: vec![Kind::Mail], groups: vec![Group::Mail], ..closed.clone() })] {
            assert!(!found(text, filter).contains(&mail), "{text}");
        }
        assert!(ix.similar(lease, &Filter::default(), 9).unwrap().iter().any(|h| h.item.id == mail));
        assert!(!ix.similar(lease, &closed, 9).unwrap().iter().any(|h| h.item.id == mail));
        assert!(ix.finds(mail, &Filter::default()).unwrap() && !ix.finds(mail, &closed).unwrap() && ix.finds(lease, &closed).unwrap());
        // nor is a source that was switched off
        ix.hide(["mail".to_string()].into());
        assert!(!ix.finds(mail, &Filter::default()).unwrap() && !ix.finds(9999, &Filter::default()).unwrap());
    }

    #[test]
    fn like_this_one_and_evidence() {
        let (_d, ix) = filled();
        let src = ix.source("files", "Files").unwrap();
        ix.put(src, 1, item(Kind::Document, "/d/flat.txt", "Viewing.txt", "The flat has two rooms, the landlord asks for a high rent.")).unwrap();
        settle(&ix);
        let lease = ix.store.by_ext(src, &["/d/lease.pdf".into()]).unwrap()[0];
        assert_eq!(ix.similar(lease, &Filter::default(), 5).unwrap()[0].item.title, "Viewing.txt");
        // one that was not compared by meaning yet: by the words it shares, not by the ending of its name
        ix.put(src, 1, item(Kind::Note, "/d/island.txt", "A day out.txt", "We take the boat from the harbour, and walk around the island until the evening.")).unwrap();
        while ix.write_words(100).unwrap() > 0 {}
        let day = ix.store.by_ext(src, &["/d/island.txt".into()]).unwrap()[0];
        let like: Vec<String> = ix.similar(day, &Filter::default(), 5).unwrap().into_iter().map(|h| h.item.title).collect();
        assert_eq!(like, ["Ferry times.md"]);
        let e = ix.evidence(&Request { text: "how long is the notice of the lease?".into(), ..Default::default() }, None, 3).unwrap();
        assert!(e[0].hit.item.title == "Lease 2024.pdf" && e[0].passages[0].text.contains("three months"));
        let only = ix.search(&Request { text: "report".into(), only: vec![e[0].hit.item.id], ..Default::default() }, None).unwrap();
        assert!(only.results.is_empty());
    }

    #[test]
    fn a_question_about_one_thing_reaches_it_whatever_its_words_are() {
        let d = tempfile::tempdir().unwrap();
        let ix = Index::open(d.path(), Config::default()).unwrap();
        let (src, mail) = (ix.source("files", "Files").unwrap(), ix.source("mail", "Mail").unwrap());
        for (src, n) in [(src, 1), (src, 2), (mail, 3)] {
            ix.put(src, 1, item(Kind::Document, &format!("/d/{n}.txt"), &format!("{n}.txt"), &format!("Flat {n}. The rent of it is due on the first."))).unwrap();
        }
        let parts: String = (0..40).map(|n| format!("## Part {n}\n\n{}\n\n", format!("What the keeper of number {n} wrote down that day. ").repeat(30))).collect();
        ix.put(src, 1, item(Kind::Document, "/d/log.md", "Log.md", &parts)).unwrap();
        while ix.write_words(100).unwrap() > 0 {}
        let id = |name: &str| ix.store.by_ext(if name == "3.txt" { mail } else { src }, &[format!("/d/{name}")]).unwrap()[0];
        let about = |text: &str, only: &[&str], filter: Filter| Request { text: text.into(), only: only.iter().map(|n| id(n)).collect(), filter, ..Default::default() };
        let titles = |all: Vec<Evidence>| all.into_iter().map(|e| e.hit.item.title).collect::<Vec<_>>();
        // each of them has the only word of it that is anywhere, so that this says next to nothing: too little for a
        // search in everything, but not for who asks about this one
        let asked = "Does anybody complain loudly regarding rent?";
        let found = |only: &[&str]| titles(ix.evidence(&about(asked, only, Filter::default()), None, 5).unwrap());
        assert_eq!((found(&[]).len(), found(&["2.txt"])), (0, vec!["2.txt".to_string()]));
        // not a word of it is there
        let r = about("Summarize this", &["2.txt", "log.md"], Filter::default());
        assert!(ix.evidence(&r, None, 5).unwrap().is_empty());
        let e = ix.beginnings(&r, 4).unwrap();
        assert!(e[0].passages.len() == 1 && e[0].passages[0].text.starts_with("Flat 2.") && e[0].hit.chunk == e[0].passages[0].id);
        assert_eq!(e[1].passages.iter().map(|p| (p.place == OVERVIEW, p.ord < 4)).collect::<Vec<_>>(), [(true, false), (false, true), (false, true), (false, true), (false, true)]);
        assert!(e[1].hit.chunk == e[1].passages[1].id && e[1].passages[0].text.contains("Part 39"));
        // of what a filter leaves out nothing is told, whoever names it
        let closed = Filter { sources: vec!["files".into()], ..Default::default() };
        assert_eq!(titles(ix.beginnings(&about("Summarize this", &["3.txt", "1.txt"], closed), 4).unwrap()), ["1.txt"]);
        ix.hide(["mail".to_string()].into());
        assert!(ix.beginnings(&about("Summarize this", &["3.txt"], Filter::default()), 4).unwrap().is_empty());
    }

    #[test]
    fn what_is_not_kept_is_compared_as_if_it_were() {
        let (_d, ix) = filled();
        // (`means`: another meaning than that of its words)
        let like = |f: Found, means: Option<&str>| {
            let all = ix.as_if_kept("files", f.clone()).unwrap();
            let known: Vec<_> = all.iter().filter(|t| t.1).filter_map(|t| Some(meaning(means.map(|m| if m.is_empty() { &t.0.chunk.text } else { m })?))).collect();
            let texts: Vec<_> = all.into_iter().map(|t| t.0.chunk.text).collect();
            ix.like(&f.title, &texts, &known, None, &Filter::default(), 3).unwrap().into_iter().map(|h| h.item.title).collect::<Vec<_>>()
        };
        let flat = item(Kind::Document, "/other/flat.txt", "flat.txt", "This flat has two rooms and a balcony, and whoever lets it asks for a high rent every season, with a contract for two whole years.");
        assert_eq!(like(flat.clone(), Some(""))[0], "Lease 2024.pdf");
        // not one of its words is in the other: without its meaning nothing is like it
        assert_eq!(like(flat, None), ["Lease 2024.pdf"; 0]);
        let trip = item(Kind::Document, "/other/trip.txt", "trip.txt", "From the harbour we went by boat, all the way around the lighthouse and back.");
        assert_eq!(like(trip.clone(), None), ["Ferry times.md"]);
        // both count, but the name of a photo says less than what it shows
        let both = like(Found { parts: vec![Part::text("We went from the harbour by boat, all the way around the lighthouse and the rocks behind it, and came back late in the evening, tired and hungry.")], ..trip }, Some("dinner"));
        assert!(both.contains(&"Pasta.txt".to_string()) && both.contains(&"Ferry times.md".to_string()), "{both:?}");
        let photo = Found { parts: vec![Part::Picture { media: Media::File("/other/harbour.jpg".into()), place: String::new(), words: String::new(), page: false }], ..item(Kind::Image, "/other/harbour.jpg", "harbour.jpg", "") };
        assert_eq!(like(photo, Some("dinner"))[0], "Pasta.txt");

        // it is cut and learned as the settings say, and only as much of it as is needed
        let long: String = (0..900).map(|i| format!("Sentence {i} says a little more of the harbour. ")).collect();
        let all = ix.as_if_kept("files", item(Kind::Document, "/other/long.txt", "long.txt", &long)).unwrap();
        assert!(all.len() == SAYS && all.iter().all(|t| t.1) && all[11].0.chunk.ord == 11);
        assert!(!ix.as_if_kept("files", item(Kind::Code, "/other/moor.rs", "moor.rs", "fn moor(boat: &Boat) { boat.stop() }")).unwrap()[0].1);
        // and nothing of it is here afterwards
        assert_eq!((ix.items(), ix.search(&Request { text: "balcony".into(), ..Default::default() }, None).unwrap().results.len()), (34, 0));
    }

    #[test]
    fn another_model_makes_all_vectors_again_and_nothing_is_lost_between_starts() {
        let (d, ix) = filled();
        let n = ix.vectors().unwrap().len();
        assert_eq!(n, 34);
        ix.vectors().unwrap().flush().unwrap();
        drop(ix);
        let ix = Index::open(d.path(), Config::default()).unwrap();
        ix.set_model("test", 64).unwrap();
        assert!(ix.to_embed(10, None).unwrap().is_empty() && ix.vectors().unwrap().len() == n);
        assert_eq!(titles(&ix, "rent for my flat")[0], "Lease 2024.pdf");
        ix.set_model("another", 64).unwrap();
        assert_eq!(ix.to_embed(100, None).unwrap().len(), n);
        // what is said about items is part of their vectors
        settle(&ix);
        ix.set_config(Config::default().patched(&json!({"meaning": {"about": {"date": false}}})).unwrap()).unwrap();
        assert_eq!(ix.to_embed(100, None).unwrap().len(), n);
    }

    #[test]
    fn an_item_in_words() {
        let tz = jiff::tz::TimeZone::UTC;
        let day = 86_400_000;
        let i = Item { place: "~/Documents/Home".into(), open: "/d/Lease.PDF".into(), people: vec!["Anna".into()], created: Some(20_000 * day), added: 20_100 * day, category: "Home".into(), ..crate::lexical::tests::item(1, Kind::Document, "Lease.PDF") };
        assert_eq!(describe(&i, "Files", &About::default(), &tz), "document (pdf) in ~/Documents/Home from Files with Anna on 4 October 2024 added 12 January 2025. Category: Home");
        let none: About = serde_json::from_value(json!({"kind": false, "source": false, "place": false, "people": false, "date": false, "category": false})).unwrap();
        assert_eq!(describe(&i, "Files", &none, &tz), "");
    }
}
