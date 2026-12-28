//! What the lists of the word index say, added up. There is a list for each word and field: the passages that have it. All
//! passages are gone through window by window. What the lists say of those in one is added up in place, which takes a few
//! steps of the processor for each entry, and only what can still be among the best is looked at closer.
//!
//! Of a large part it is known what its common words count at most in each stretch of passages (`tops`). There only the
//! stretches that can hold one of the best are added up, those that promise most first.

use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use parking_lot::Mutex;
use rayon::prelude::*;
use tantivy::columnar::{Column, ColumnIndex};
use tantivy::directory::{CompositeFile, Directory, OwnedBytes};
use tantivy::fastfield::AliveBitSet;
use tantivy::fieldnorm::FieldNormReader;
use tantivy::index::SegmentId;
use tantivy::postings::{BlockSegmentPostings, TermInfo};
use tantivy::schema::{Field, IndexRecordOption};
use tantivy::{DocId, InvertedIndexReader, Searcher, TERMINATED, Term};

use super::Lift;
use super::marks::{Known, Wanted};
use super::tops::{self, Bounds, Rest, STRETCH, Told, Tops};
use crate::ahead::Ahead;
use crate::best::{Hit, Top};
use crate::facts::ZONE;
use crate::items::{Bits, Items};
use crate::query::Filter;

/// The fields that count: name, people and places, all that is said about an item, text.
pub const FIELDS: usize = 4;
/// Passages added up together: so few that all of it stays in the quickest memory.
pub const WINDOW: usize = 4096;
/// With so many entries to add up, several threads share the work, each taking so many passages at a time.
const MUCH: u64 = 400_000;
/// When more words are looked up, each in all parts, several threads do.
const LOOKED_UP: usize = 256;
const SHARE: u32 = 1 << 20;
/// So many passages that may be among the best are gathered before the most likely ones are looked at closer.
const GATHERED: usize = 4096;
/// Looked at closer by one thread.
const LOOKED_AT: usize = 32;
/// Lengths the system is asked for at once.
const LENGTHS: usize = 1 << 16;
/// For each place looked at in a list it reads about so many bytes, whatever is wanted of them.
const READ: usize = 1 << 12;
/// What a word met in one more field counts, beside the field where it counts most.
const BESIDE: f32 = 0.1;
/// Of the stretches that promise most, so many for each item that is wanted are looked at first, and then so many times
/// as many: what was found by then shows that most of the others need not be.
const FIRST: usize = 2;
const THEN: usize = 8;
/// When more than one in so many stretches of a window have to be looked at, it is gone through whole.
const MOST_OF: usize = 2;
/// When a filter leaves fewer than one in so many stretches, to go through them takes less than to see what they promise.
const FEW: usize = if cfg!(test) { 4 } else { 64 };
/// As BM25 has them: how soon more of the same word stops to count, and how much a long text takes from it.
const SOON: f32 = 1.2;
const LONG: f32 = 0.75;
/// A word that is in a passage more than once counts as if it were there so often: the index does not say how often it is.
const MORE: f32 = 2.5;

/// The word index as it is now.
pub struct Ready {
    pub searcher: Searcher,
    parts: Vec<Part>,
    /// By field: the usual length, and by the code of a length what that takes from a word.
    usual: [f32; FIELDS],
    lengths: [[f32; 256]; FIELDS],
    /// What the last filters let through, the latest one last. None: the marks are of no use for it.
    passing: Mutex<Vec<(String, Option<Passing>)>>,
    fields: [Field; FIELDS],
    /// Where the lists of the last words are.
    lists: Mutex<HashMap<(usize, String), Lists>>,
}
/// Where the list of a word in a field is, in each part.
type Lists = Arc<[Option<TermInfo>]>;
/// What a filter lets through, and where that is in each part.
pub type Passing = (Arc<Items>, Arc<Vec<Place>>);
/// The passages of a part that a filter lets through.
#[derive(Debug, PartialEq)]
pub struct Place {
    part: SegmentId,
    pub passages: Items,
    /// So many stretches have some.
    stretches: usize,
}
/// So many filters are kept, while what they let through takes no more memory than this.
const KEPT: (usize, usize) = (8, 32 << 20);
/// The marks are asked for what is known of items without them too, when so many have it at most: one for so many
/// passages there are, and no more than this. To go through them takes a moment, but only for the first search of some.
const KNOWN: u64 = 4;
const NAMED: u64 = 1 << 22;
/// And so many words, each in all parts.
const WORDS: usize = 20_000;
impl Place {
    fn new(part: SegmentId, passages: Items) -> Place {
        Place { part, stretches: passages.zones().map(|z| passages.eighths(z).count_ones() as usize).sum(), passages }
    }
    /// The stretches of a window that have some: a bit for each.
    fn stretches(&self, window: usize) -> u32 {
        const { assert!(WINDOW == 4 * ZONE && ZONE == 8 * STRETCH) };
        u32::from_le_bytes(std::array::from_fn(|i| self.passages.eighths(window * 4 + i)))
    }
    /// Those of a window.
    fn marks(&self, window: usize) -> Marks {
        let zones: [Bits; 4] = std::array::from_fn(|i| self.passages.bits(window * 4 + i));
        std::array::from_fn(|i| (0..4).fold(0, |all, n| all | (zones[i / 16][i % 16 * 4 + n] as u64) << (16 * n)))
    }
}
pub struct Part {
    id: SegmentId,
    pub fields: [Arc<InvertedIndexReader>; FIELDS],
    marks: Arc<InvertedIndexReader>,
    /// The files with the lists and with the lengths, to ask for them beforehand.
    files: [Option<File>; 2],
    /// The code of each passage's length. A field without counts each word the same.
    lengths: [Option<OwnedBytes>; FIELDS],
    items: Column<u64>,
    chunks: Column<u64>,
    pub passages: u32,
    /// Those that are not taken out. None: all.
    alive: Option<AliveBitSet>,
    /// Which items the passages of each window are of. Worked out when somebody asks.
    zones: Arc<OnceLock<Zones>>,
    pub tops: Option<Arc<Tops>>,
}
/// Of each window, the numbers of the first and of the last `ZONE` items that a passage in it is of.
pub type Zones = Vec<(u32, u32)>;

impl Part {
    /// What a word of this worth counts at most in a field. Where lengths are not kept, each counts as one word.
    pub fn counts(&self, field: usize, worth: f32, takes: &[f32; 256]) -> f32 {
        if self.lengths[field].is_some() { worth } else { worth / (1.0 + takes[1]) }
    }
    pub fn list<'a>(&'a self, field: usize, at: &TermInfo, takes: &'a [f32; 256], worth: f32, from: DocId) -> Result<List<'a>> {
        let blocks = Box::new(self.fields[field].read_block_postings_from_terminfo(at, IndexRecordOption::WithFreqs)?);
        let mut l = List { blocks, at: 0, next: 0, lengths: self.lengths[field].as_ref().map(|l| (l.as_slice(), takes)), worth: self.counts(field, worth, takes) };
        l.next = l.blocks.docs().first().copied().unwrap_or(TERMINATED);
        l.go_to(from);
        Ok(l)
    }
    pub fn zones(&self) -> &Zones {
        self.zones.get_or_init(|| zones(&self.items, self.passages))
    }
    pub fn marks(&self) -> &InvertedIndexReader {
        &self.marks
    }
    /// The item that a passage is of. None: it was taken out.
    pub fn item(&self, passage: DocId) -> Option<u32> {
        self.alive.as_ref().is_none_or(|a| a.is_alive(passage)).then(|| self.items.first(passage)).flatten().map(|i| i as u32)
    }
    /// These lists will be read soon, but for those longer than `most`, and the lengths of the passages for which `some`
    /// holds: it is asked for so many at a time, by the number of the first.
    fn expect<'a>(&self, lists: impl Iterator<Item = (usize, &'a TermInfo)>, most: usize, some: impl Fn(usize) -> bool) {
        let [Some(of_lists), Some(of_lengths)] = &self.files else { return };
        let (mut fields, all) = ([false; FIELDS], self.passages as usize);
        let lists = lists.inspect(|l| fields[l.0] = true).filter(|l| l.1.postings_range.len() <= most);
        of_lists.expect(lists.map(|(f, l)| (f, l.postings_range.clone())));
        let some = (0..all).step_by(LENGTHS).filter(|from| some(*from));
        of_lengths.expect(some.flat_map(|from| (0..FIELDS).filter(move |f| fields[*f]).map(move |f| (f, from..(from + LENGTHS).min(all)))));
    }
}

/// A file of a part, which has a place for each field.
struct File {
    ahead: Ahead,
    /// Where that of a field begins.
    at: [Option<usize>; FIELDS],
    /// It stays mapped as long as something is asked of it.
    _all: OwnedBytes,
}
impl File {
    /// `before`: so many bytes come before what there is of each field. None: it was taken away, since the part has
    /// become one with others. Then nothing is asked for beforehand.
    fn open(searcher: &Searcher, dir: &Path, name: &str, fields: [Field; FIELDS], before: usize) -> Option<File> {
        let file = searcher.index().directory().open_read(Path::new(name)).ok()?;
        let (all, each) = (file.read_bytes().ok()?, CompositeFile::open(&file).ok()?);
        let at = fields.map(|f| Some(each.open_read(f)?.read_bytes().ok()?.as_ptr() as usize - all.as_ptr() as usize + before));
        Some(File { ahead: Ahead::new(std::fs::File::open(dir.join(name)).ok()?, all.as_ptr()), at, _all: all })
    }
    /// These bytes of what there is of a field will be read soon.
    fn expect(&self, places: impl Iterator<Item = (usize, Range<usize>)>) {
        self.ahead.expect(places.filter_map(|(f, r)| self.at[f].map(|at| at + r.start..at + r.end)));
    }
}
fn zones(items: &Column<u64>, passages: u32) -> Zones {
    let mut some = vec![0; WINDOW];
    let of = |from: u32| {
        let here = &mut some[..WINDOW.min((passages - from) as usize)];
        match items.index {
            ColumnIndex::Full => items.values.get_range(from as u64, here),
            _ => here.iter_mut().zip(from..).for_each(|(h, d)| *h = items.first(d).unwrap_or(0)),
        }
        let (least, most) = here.iter().fold((u64::MAX, 0), |(a, b), i| (a.min(*i), b.max(*i)));
        ((least / ZONE as u64) as u32, (most / ZONE as u64) as u32)
    };
    (0..passages).step_by(WINDOW).map(of).collect()
}

/// A form of a word in a field, and what it is worth there.
#[derive(Clone, Debug)]
pub struct Way {
    pub field: usize,
    pub word: String,
    pub worth: f32,
}
/// What is looked for.
#[derive(Default)]
pub struct Asked {
    /// The ways each word can be met. In a field the best of its forms counts, then the best field, and the others a little.
    pub words: Vec<Vec<Way>>,
    /// One way of each of these has to be there.
    pub must: Vec<Vec<Way>>,
    /// None of these may be.
    pub without: Vec<Way>,
}

impl Ready {
    /// `was`: the index as it was before, from which is taken over what holds for the parts that are still there. `dir`:
    /// where the index lies.
    pub fn new(searcher: Searcher, fields: [Field; FIELDS], marks: Field, was: Option<&Ready>, dir: &Path) -> Result<Ready> {
        let mut parts = vec![];
        let (mut words, mut passages) = ([0u64; FIELDS], 0u64);
        for s in searcher.segment_readers() {
            let of = |i: usize| s.inverted_index(fields[i]);
            let all = [of(0)?, of(1)?, of(2)?, of(3)?];
            words.iter_mut().zip(&all).for_each(|(n, f)| *n += f.total_num_tokens());
            passages += s.max_doc() as u64;
            let name = s.segment_id().uuid_string();
            // before the lists of a field stands how many words it has
            let files = [("idx", 8), ("fieldnorm", 0)].map(|(what, before)| File::open(&searcher, dir, &format!("{name}.{what}"), fields, before));
            let file = s.fieldnorms_readers().get_inner_file();
            let of = |i: usize| file.open_read(fields[i]).map(|f| f.read_bytes()).transpose();
            let was = was.and_then(|w| w.parts.iter().find(|p| p.id == s.segment_id()));
            // a column has a table in memory for every 512 passages, which takes a moment to read of a large part
            let column = |name: &str, of: fn(&Part) -> &Column<u64>| was.map_or_else(|| s.fast_fields().u64(name), |p| Ok(of(p).clone()));
            let tops = was.and_then(|p| p.tops.clone()).or_else(|| Tops::read(&tops::file(dir, &s.segment_id()), s.max_doc()).map(Arc::new));
            parts.push(Part {
                id: s.segment_id(),
                fields: all,
                marks: s.inverted_index(marks)?,
                files,
                lengths: [of(0)?, of(1)?, of(2)?, of(3)?],
                items: column("item", |p| &p.items)?,
                chunks: column("chunk", |p| &p.chunks)?,
                passages: s.max_doc(),
                alive: s.alive_bitset().cloned(),
                zones: was.map(|p| p.zones.clone()).or_else(|| tops.as_ref().map(|t| Arc::new(OnceLock::from(t.zones())))).unwrap_or_default(),
                tops,
            });
        }
        let usual = words.map(|n| (n as f32 / passages.max(1) as f32).max(1e-3));
        let lengths = usual.map(|usual| std::array::from_fn(|code| SOON * (1.0 - LONG + LONG * FieldNormReader::id_to_fieldnorm(code as u8) as f32 / usual)));
        Ok(Ready { searcher, parts, usual, lengths, passing: Mutex::default(), fields, lists: Mutex::default() })
    }

    /// Makes the tops of large parts that have none, and removes those of parts that are gone. Says whether it made some.
    pub fn make_tops(&self, dir: &Path) -> Result<bool> {
        tops::clear(dir, &self.parts.iter().map(|p| p.id).collect::<Vec<_>>());
        let without: Vec<&Part> = self.parts.iter().filter(|p| p.tops.is_none() && p.passages >= tops::LEAST).collect();
        for p in &without {
            tops::make(p, &self.lengths, &self.usual, &tops::file(dir, &p.id))?;
        }
        Ok(!without.is_empty())
    }

    /// The items that pass what a filter asks of the marks, and that are in one of the folders `within`, when there are
    /// some. None: it asks nothing of them. With `known`, what else is known of every item is asked of them too where so
    /// few have it that this takes less than to look each up.
    pub fn passing(&self, f: &Filter, within: &[String], known: Option<&Known>) -> Result<Option<Passing>> {
        let (mut wanted, known) = (Wanted::of(f, within, |folder| self.has_folder(folder)), known.map(|k| Wanted::known(f, k)).filter(|k| !k.is_empty()));
        if wanted.is_empty() && known.is_none() {
            return Ok(None);
        }
        let named = format!("{wanted:?} {known:?}");
        if let Some((_, passing)) = self.passing.lock().iter().find(|k| k.0 == named) {
            return Ok(passing.clone());
        }
        if let Some(known) = known {
            let parts: Vec<&InvertedIndexReader> = self.parts.iter().map(|p| &*p.marks).collect();
            wanted.and_few(known, &parts, (self.passages() / KNOWN).min(NAMED))?;
        }
        if wanted.is_empty() {
            self.keep(named, None);
            return Ok(None);
        }
        let of = |p: &Part| wanted.find(&p.marks, &p.items, p.alive.as_ref(), p.passages).map(|(items, passages)| (items, Place::new(p.id, passages)));
        let (items, places): (Vec<Items>, Vec<Place>) = self.parts.par_iter().map(of).collect::<Result<Vec<_>>>()?.into_iter().unzip();
        let passing = (Arc::new(items.into_par_iter().reduce(Items::default, |a, b| a.or(&b))), Arc::new(places));
        self.keep(named, Some(passing.clone()));
        Ok(Some(passing))
    }
    fn keep(&self, named: String, passing: Option<Passing>) {
        let mut kept = self.passing.lock();
        kept.push((named, passing));
        let room = |p: &Passing| p.0.room() + p.1.iter().map(|p| p.passages.room()).sum::<usize>();
        while kept.len() > 1 && (kept.len() > KEPT.0 || kept.iter().flat_map(|k| &k.1).map(room).sum::<usize>() > KEPT.1) {
            kept.remove(0);
        }
    }

    /// The passages at these places, each with its item, by the numbers the store has for them. None: the parts are others
    /// by now.
    pub fn at(&self, places: &[Place]) -> Option<Vec<(u32, u64)>> {
        let of = |place: &Place| {
            let p = self.parts.iter().find(|p| p.id == place.part)?;
            let there = place.passages.iter().filter(|d| p.alive.as_ref().is_none_or(|a| a.is_alive(*d)));
            Some(there.filter_map(|d| Some((p.items.first(d)? as u32, p.chunks.first(d)?))).collect::<Vec<_>>())
        };
        (places.len() == self.parts.len()).then(|| places.par_iter().map(of).collect::<Option<Vec<_>>>())?.map(|all| all.concat())
    }
    /// Passages, those taken out too, which the lists still name.
    fn passages(&self) -> u64 {
        self.parts.iter().map(|p| p.passages as u64).sum()
    }
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }
    /// It is made of just these.
    pub fn is_of(&self, parts: &[SegmentId]) -> bool {
        self.parts.len() == parts.len() && self.parts.iter().all(|p| parts.contains(&p.id))
    }
    /// The highest number that an item in it has. 0: it is empty.
    pub fn highest(&self) -> u32 {
        self.parts.iter().map(|p| p.items.max_value() as u32).max().unwrap_or(0)
    }

    fn lists(&self, field: usize, word: &str) -> Result<Lists> {
        let of = (field, word.to_string());
        if let Some(l) = self.lists.lock().get(&of) {
            return Ok(l.clone());
        }
        let term = Term::from_field_text(self.fields[field], word);
        let lists: Lists = self.parts.iter().map(|p| p.fields[field].get_term_info(&term)).collect::<std::io::Result<_>>()?;
        let mut kept = self.lists.lock();
        if kept.len() * self.parts.len() > WORDS {
            kept.clear();
        }
        kept.insert(of, lists.clone());
        Ok(lists)
    }
    /// The lists of all of these words, each in its field.
    fn all_lists(&self, words: &[(usize, &str)]) -> Result<Vec<Lists>> {
        let of = |(field, word): &(usize, &str)| self.lists(*field, word);
        if words.len() * self.parts.len() > LOOKED_UP { words.par_iter().map(of).collect() } else { words.iter().map(of).collect() }
    }
    /// How many passages have each of these words, in the field where most do.
    pub fn having(&self, words: &[&str], fields: &[usize]) -> Vec<u64> {
        let all: Vec<(usize, &str)> = words.iter().flat_map(|w| fields.iter().map(move |f| (*f, *w))).collect();
        let lists = self.all_lists(&all).unwrap_or_default();
        (0..words.len()).map(|i| lists.iter().skip(i * fields.len()).take(fields.len()).map(entries).max().unwrap_or(0)).collect()
    }

    /// The best passage of each of the `most` best items.
    pub fn best(&self, asked: &Asked, most: usize, lift: &dyn Lift) -> Result<Vec<Hit>> {
        let s = self.search(asked, most, lift)?;
        let much = s.lists.iter().map(entries).sum::<u64>() > MUCH;
        let (large, others): (Vec<usize>, Vec<usize>) = (0..self.parts.len()).partition(|i| s.worth_it(*i));
        for part in &others {
            // where few passages have one of the words, few lengths are asked for; where a filter leaves few places, only
            // what stands there is
            let many = s.of(*part).map(|l| l.1.doc_freq as usize).sum::<usize>() * STRETCH > self.parts[*part].passages as usize;
            let (places, most) = (s.places[*part], s.left(*part).map_or(usize::MAX, |n| n * READ));
            self.parts[*part].expect(s.of(*part), most, |from| many && places.is_none_or(|p| (from / ZONE..(from + LENGTHS) / ZONE).any(|z| p.passages.some_in(z))));
        }
        let shares: Vec<(usize, u32, u32)> = others
            .into_iter()
            .flat_map(|i| {
                let (all, step) = (self.parts[i].passages, if much { SHARE } else { u32::MAX });
                (0..all).step_by(step as usize).map(move |from| (i, from, from.saturating_add(step).min(all)))
            })
            .collect();
        if much && shares.len() > 1 {
            shares.into_par_iter().try_for_each(|(part, from, to)| s.whole(part, from, to))?;
        } else {
            shares.into_iter().try_for_each(|(part, from, to)| s.whole(part, from, to))?;
        }
        if !large.is_empty() {
            s.where_it_matters(&large)?;
        }
        let best = s.best.into_inner().done();
        Ok(best.into_iter().map(|h| Hit { chunk: self.parts[(h.chunk >> 32) as usize].chunks.first(h.chunk as u32).unwrap_or(0), ..h }).collect())
    }
    fn search<'a>(&'a self, asked: &'a Asked, most: usize, lift: &'a dyn Lift) -> Result<Search<'a>> {
        let ways: Vec<&Way> = asked.words.iter().chain(&asked.must).flatten().chain(&asked.without).collect();
        let lists = self.all_lists(&ways.iter().map(|w| (w.field, w.word.as_str())).collect::<Vec<_>>())?;
        // a word that is nearly everywhere says nothing
        let all = self.passages();
        let worth = ways.iter().zip(&lists).map(|(w, l)| w.worth * (SOON + 1.0) * (rarity(all, entries(l)) / 0.1).min(1.0)).collect();
        let places = self.parts.iter().map(|p| lift.places()?.iter().find(|x| x.part == p.id)).collect();
        Ok(Search { ready: self, asked, lists, worth, lift, places, highest: lift.highest(), most: most.max(1), best: Mutex::new(Top::new(most.max(1))), floor: AtomicU32::new(0) })
    }
}
/// How many passages a word has, in all parts.
fn entries(lists: &Lists) -> u64 {
    lists.iter().flatten().map(|l| l.doc_freq as u64).sum()
}

/// A search while it goes on.
struct Search<'a> {
    ready: &'a Ready,
    asked: &'a Asked,
    /// Where the lists of each way are, and what it is worth, in the order of `words`, `must` and `without`.
    lists: Vec<Lists>,
    worth: Vec<f32>,
    lift: &'a dyn Lift,
    /// Of each part, the passages that may be found, where a filter tells.
    places: Vec<Option<&'a Place>>,
    /// No item at all is lifted more.
    highest: f32,
    most: usize,
    best: Mutex<Top>,
    /// What is no better than this is not among the best.
    floor: AtomicU32,
}
/// The lists of a part that a search needs.
struct Through<T> {
    /// Of each word, by the field where it is.
    words: Vec<Vec<Vec<T>>>,
    must: Vec<Vec<T>>,
    without: Vec<T>,
}

impl<'a> Search<'a> {
    /// The lists of a part, each with its field.
    fn of(&self, part: usize) -> impl Iterator<Item = (usize, &TermInfo)> {
        let ways = self.asked.words.iter().chain(&self.asked.must).flatten().chain(&self.asked.without);
        ways.zip(&self.lists).filter_map(move |(w, l)| Some((w.field, l[part].as_ref()?)))
    }
    /// The lists of a part, each as `open` makes it of its field, its place and what its word is worth. None: a word that
    /// has to be there is not.
    fn through<T>(&self, part: usize, open: impl Fn(usize, &TermInfo, f32) -> Result<T>) -> Result<Option<Through<T>>> {
        let mut n = 0;
        let mut next = |w: &Way| {
            n += 1;
            self.lists[n - 1][part].as_ref().map(|l| open(w.field, l, self.worth[n - 1])).transpose()
        };
        let mut t = Through { words: vec![], must: vec![], without: vec![] };
        for w in &self.asked.words {
            let mut fields: [Vec<T>; FIELDS] = Default::default();
            for way in w {
                fields[way.field].extend(next(way)?);
            }
            t.words.push(fields.into_iter().filter(|f| !f.is_empty()).collect());
        }
        t.words.retain(|w| !w.is_empty());
        for w in &self.asked.must {
            t.must.push(w.iter().filter_map(|way| next(way).transpose()).collect::<Result<_>>()?);
        }
        t.without = self.asked.without.iter().filter_map(|way| next(way).transpose()).collect::<Result<_>>()?;
        Ok(t.must.iter().all(|m| !m.is_empty()).then_some(t))
    }
    fn lists(&self, part: usize, from: DocId) -> Result<Option<Through<List<'a>>>> {
        let ready = self.ready;
        self.through(part, |field, at, worth| ready.parts[part].list(field, at, &ready.lengths[field], worth, from))
    }
    /// What a passage counts at most before it is lifted, and what a word counts at most in all its fields together.
    fn counts(&self) -> (f32, f32) {
        let (mut n, mut all, mut most) = (0, 0.0, 0f32);
        for w in &self.asked.words {
            let mut fields = [0f32; FIELDS];
            for way in w {
                fields[way.field] = fields[way.field].max(self.worth[n]);
                n += 1;
            }
            let sum: f32 = fields.iter().sum();
            all += fields.iter().fold(0.0, |a: f32, b| a.max(*b)) + tops::BESIDE * sum;
            most = most.max(sum);
        }
        (all, most)
    }
    fn floor(&self) -> f32 {
        f32::from_bits(self.floor.load(Ordering::Relaxed))
    }
    /// What the best passage of a window is lifted by at most. None: none of them may be found.
    fn lifted(&self, zones: (u32, u32)) -> Option<f32> {
        // to ask for very many would take longer than it saves
        const MANY: u32 = 64;
        if zones.1 - zones.0 > MANY {
            return Some(self.highest);
        }
        (zones.0..=zones.1).filter_map(|z| self.lift.most(z as usize)).reduce(f32::max)
    }
    /// The stretches of a window that may have a passage that may be found: a bit for each.
    fn here(&self, part: usize, window: usize) -> u32 {
        self.places[part].map_or(u32::MAX, |p| p.stretches(window))
    }
    /// So many stretches of a part a filter leaves. None: that is not known.
    fn left(&self, part: usize) -> Option<usize> {
        Some(self.places[part]?.stretches)
    }
    /// Looks closer at these, the most likely first, until none of the others can be among the best. What is known of an
    /// item may lie anywhere on the disk, so only what has to be asked is, and for many items at the same time.
    fn closer(&self, mut likely: Vec<Likely>) {
        likely.sort_unstable_by(|a, b| b.most.total_cmp(&a.most));
        let (mut left, mut many) = (&likely[..], self.most.max(LOOKED_AT));
        loop {
            let floor = self.floor();
            let n = left.partition_point(|l| l.most > floor).min(many);
            if n == 0 {
                return;
            }
            let (some, others) = left.split_at(n);
            let hits: Vec<Hit> = some.par_chunks(LOOKED_AT).flat_map_iter(|some| self.hits(some, floor)).collect();
            if hits.len() * 4 < n {
                // where few of them may be found, more have to be seen until there are enough
                many *= 2;
            }
            let mut best = self.best.lock();
            hits.into_iter().for_each(|h| best.see(h));
            best.cut();
            if best.floor > 0.0 {
                // what is above 0 is ordered as its bits are
                self.floor.fetch_max(best.floor.to_bits(), Ordering::Relaxed);
            }
            left = others;
        }
    }
    fn hits(&self, some: &[Likely], floor: f32) -> Vec<Hit> {
        let mut of = Vec::with_capacity(some.len());
        for l in some {
            let p = &self.ready.parts[l.part as usize];
            if p.alive.as_ref().is_none_or(|a| a.is_alive(l.doc)) {
                let item = p.items.first(l.doc).unwrap_or(0) as u32;
                if self.lift.most(item as usize / ZONE).is_some_and(|most| l.sum * most > floor) {
                    of.push((l, item));
                }
            }
        }
        self.lift.expect(&mut of.iter().map(|x| x.1));
        of.into_iter().filter_map(|(l, item)| Some(Hit { chunk: (l.part as u64) << 32 | l.doc as u64, item, score: l.sum * self.lift.lift(item)? })).collect()
    }

    /// Goes through all passages of a part from `from` up to `to`.
    fn whole(&self, part: usize, from: DocId, to: DocId) -> Result<()> {
        let Some(mut lists) = self.lists(part, from)? else { return Ok(()) };
        let (mut sums, mut look) = (Sums::new(), Look::new(self, part));
        let (zones, all) = (self.ready.parts[part].zones(), self.counts().0);
        let mut at = from;
        loop {
            // windows without an entry are passed over; so are those without one of the words that have to be there
            let first = lists.words.iter().flatten().flatten().map(|l| l.next).min().unwrap_or(TERMINATED);
            let needed = lists.must.iter().map(|m| m.iter().map(|l| l.next).min().unwrap_or(TERMINATED)).max().unwrap_or(0);
            at = at.max(first).max(needed);
            if at >= to {
                break;
            }
            let window = at as usize / WINDOW;
            let end = ((window + 1) * WINDOW).min(to as usize) as u32;
            let here = self.here(part, window);
            look.lifted = if here == 0 { 0.0 } else { self.lifted(zones[window]).unwrap_or(0.0) };
            if look.lifted * all > self.floor().max(0.0) {
                look.go_to(window);
                if here.count_ones() as usize * MOST_OF > WINDOW / STRETCH {
                    sums.window(&mut lists, at, end, &mut look, None);
                } else {
                    for from in (0..WINDOW / STRETCH).filter(|i| here >> i & 1 == 1).map(|i| (window * WINDOW + i * STRETCH) as u32) {
                        let to = (from + STRETCH as u32).min(end);
                        if at < to {
                            sums.window(&mut lists, from.max(at), to, &mut look, None);
                        }
                    }
                }
            }
            if look.likely.len() >= GATHERED {
                self.closer(std::mem::take(&mut look.likely));
            }
            at = end;
        }
        self.closer(look.likely);
        Ok(())
    }

    /// Whether so many passages of a large part have one of the words that it pays to see first where the best can be.
    fn worth_it(&self, part: usize) -> bool {
        let p = &self.ready.parts[part];
        if self.left(part).is_some_and(|n| n * FEW < (p.passages as usize).div_ceil(STRETCH)) {
            return false;
        }
        let (n, all) = self.lists.iter().filter_map(|l| l[part].as_ref()).fold((0, 0), |(n, all), l| (n + 1, all + l.doc_freq as u64));
        p.tops.is_some() && all * tops::PAYS > n * p.passages as u64
    }
    /// Goes through those stretches of large parts that can hold one of the best.
    fn where_it_matters(&self, parts: &[usize]) -> Result<()> {
        let unit = self.unit(parts);
        // a single part needs no other threads
        let mut bounds: Vec<Bounds> = if let [one] = parts { vec![self.bounds(*one, unit)?] } else { parts.par_iter().map(|i| self.bounds(*i, unit)).collect::<Result<_>>()? };
        let promise = tops::Promise::of(&bounds);
        let (mut upto, mut n) = (u16::MAX, self.most * FIRST);
        loop {
            let floor = (self.floor() / self.highest * unit) as u16;
            let least = promise.least(n);
            let above = least.max(floor);
            // what all of them gathered is looked at together: most of it need not be
            self.closer(if let ([i], [b]) = (parts, &mut bounds[..]) {
                self.stretches(*i, b, above, upto, unit)?
            } else {
                parts.par_iter().zip(&mut bounds).map(|(i, b)| self.stretches(*i, b, above, upto, unit)).collect::<Result<Vec<_>>>()?.concat()
            });
            if least <= floor {
                return Ok(());
            }
            (upto, n) = (above, n * THEN);
        }
    }
    /// Bounds are whole numbers. So many of them stand for 1: as many as there is room for.
    fn unit(&self, parts: &[usize]) -> f32 {
        let grown = |i: &usize| self.ready.parts[*i].tops.iter().flat_map(|t| t.grown(&self.ready.usual)).fold(1.0, f32::max);
        let (all, most) = self.counts();
        tops::FULL / (all.max(most) * parts.iter().map(grown).fold(1.0, f32::max)).max(f32::MIN_POSITIVE)
    }
    /// What a passage of each stretch of a part counts at most, lifted, in parts of the most there can be.
    fn bounds(&self, part: usize, unit: f32) -> Result<Bounds> {
        let p = &self.ready.parts[part];
        let told = self.told(part, |row, counts, open| Ok(if let Some(row) = row { Told::Row(row, counts) } else { Told::Whole(open()?) }))?;
        let Some(t) = told else { return Ok(Bounds::default()) };
        let mut b = tops::bounds(t.words, t.must, p.passages, unit);
        for (n, (some, zones)) in b.most.chunks_mut(WINDOW / STRETCH).zip(p.zones()).enumerate() {
            let here = self.here(part, n);
            some.iter_mut().enumerate().filter(|(i, _)| here >> i & 1 == 0).for_each(|(_, b)| *b = 0);
            tops::lift(some, if here == 0 { 0.0 } else { self.lifted(*zones).map_or(0.0, |l| l / self.highest) });
        }
        Ok(b)
    }
    /// The lists of a large part, each as `make` makes it of its row, if it has one, of what its word counts at most, and
    /// of the list itself, when that is asked for.
    fn told<T>(&self, part: usize, make: impl Fn(Option<&'a [u8]>, f32, &dyn Fn() -> Result<List<'a>>) -> Result<T>) -> Result<Option<Through<T>>> {
        let (p, ready) = (&self.ready.parts[part], self.ready);
        let Some(tops) = &p.tops else { return Ok(None) };
        let grown = tops.grown(&ready.usual);
        self.through(part, |field, at, worth| {
            let takes = &ready.lengths[field];
            make(tops.row(field, at), p.counts(field, worth, takes) * grown[field], &|| p.list(field, at, takes, worth, 0))
        })
    }
    /// Goes through the stretches whose bound is above one and not above the other. Returns what may be among the best.
    fn stretches(&self, part: usize, bounds: &mut Bounds, above: u16, upto: u16, unit: f32) -> Result<Vec<Likely>> {
        // whether it is worth to read all of a list at once hangs on how many places of it are looked at
        let chosen = |b: &u16| *b > above && *b <= upto;
        let places = bounds.most.iter().filter(|b| chosen(b)).count();
        if places == 0 {
            return Ok(vec![]);
        }
        self.ready.parts[part].expect(self.of(part), places * READ, |from| bounds.most[from / STRETCH..].iter().take(LENGTHS / STRETCH).any(chosen));
        let mut open = None;
        for (n, window) in bounds.most.chunks_mut(WINDOW / STRETCH).enumerate() {
            // most windows have none
            let some = window.iter().fold(0, |n, b| n + u16::from((*b > above) & (*b <= upto)));
            if some == 0 {
                continue;
            }
            let from = (n * WINDOW) as u32;
            if open.is_none() {
                let (Some(lists), Some(told)) = (self.lists(part, from)?, self.told(part, |row, counts, _| Ok((row, counts)))?) else { return Ok(vec![]) };
                open = Some((lists, Rest::of(told.words), Sums::new(), Look::new(self, part)));
            }
            let Some((lists, rest, sums, look)) = &mut open else { return Ok(vec![]) };
            look.lifted = self.lifted(self.ready.parts[part].zones()[n]).unwrap_or(0.0);
            look.go_to(n);
            if look.likely.len() >= GATHERED {
                self.closer(std::mem::take(&mut look.likely));
            }
            if some as usize * MOST_OF > window.len() {
                // one after the other would take longer
                sums.window(lists, from, from + WINDOW as u32, look, None);
                window.fill(0);
                continue;
            }
            let floor = self.floor().max(0.0);
            for (i, b) in window.iter().enumerate() {
                if *b > above.max((floor / self.highest * unit) as u16) && *b <= upto {
                    let (stretch, from) = (n * WINDOW / STRETCH + i, from + (i * STRETCH) as u32);
                    sums.window(lists, from, from + STRETCH as u32, look, Some((rest.at(stretch, bounds.others[stretch]), floor / look.lifted)));
                }
            }
        }
        Ok(open.map_or(vec![], |(.., look)| look.likely))
    }
}

/// How much a word says that so many of all passages have.
pub fn rarity(all: u64, having: u64) -> f32 {
    let (all, having) = (all as f32, having as f32);
    (1.0 + (all - having + 0.5).max(0.5) / (having + 0.5)).ln()
}

/// A list, read from where one stands.
pub struct List<'a> {
    blocks: Box<BlockSegmentPostings>,
    /// The next entry: where it is in its block, and its passage.
    at: usize,
    next: DocId,
    lengths: Option<(&'a [u8], &'a [f32; 256])>,
    worth: f32,
}

impl List<'_> {
    /// Goes on to the first entry that is not before this passage.
    fn go_to(&mut self, doc: DocId) {
        if self.next < doc {
            self.at = self.blocks.seek(doc);
            self.next = self.blocks.docs().get(self.at).copied().unwrap_or(TERMINATED);
        }
    }
    /// Tells of each entry from `from` up to `to`: how far from `from` its passage is, and what it counts.
    #[inline(always)]
    pub fn each(&mut self, from: DocId, to: DocId, mut tell: impl FnMut(usize, f32)) {
        self.go_to(from);
        while self.next < to {
            let docs = self.blocks.docs();
            let until = if docs[docs.len() - 1] < to { docs.len() } else { self.at + docs[self.at..].partition_point(|d| *d < to) };
            let here = &docs[self.at..until];
            match self.lengths {
                Some((codes, takes)) => {
                    for (d, times) in here.iter().zip(&self.blocks.freqs()[self.at..until]) {
                        let times = if *times > 1 { MORE } else { 1.0 };
                        tell((d - from) as usize, self.worth * times / (times + takes[codes[*d as usize] as usize]));
                    }
                }
                None => here.iter().for_each(|d| tell((d - from) as usize, self.worth)),
            }
            self.at = until;
            if until == docs.len() {
                self.blocks.advance();
                self.at = 0;
            }
            self.next = self.blocks.docs().get(self.at).copied().unwrap_or(TERMINATED);
        }
    }
}

/// Some of the passages in a window: a bit for each.
type Marks = [u64; WINDOW / 64];
fn has(marks: &Marks, i: usize) -> bool {
    marks[i / 64] >> (i % 64) & 1 == 1
}

/// The sums of the passages in a window. All is 0 between two windows.
struct Sums {
    all: Box<[f32; WINDOW]>,
    /// Of the word that is being added: the best field so far.
    word: Box<[f32; WINDOW]>,
    /// Of the field that is being added: the best form of the word so far.
    field: Box<[f32; WINDOW]>,
    /// Where something was added, more than once when it was more than once.
    met: Vec<u16>,
}

impl Sums {
    fn new() -> Sums {
        Sums { all: Box::new([0.0; WINDOW]), word: Box::new([0.0; WINDOW]), field: Box::new([0.0; WINDOW]), met: Vec::with_capacity(WINDOW * 2) }
    }
    /// Adds up what the lists say of the passages from `from` up to `to`, at most a window of them, and has it looked at.
    /// `rest`: what the words after each one count here at most, and what a passage has to count: when none can any more,
    /// the other words are not looked up.
    fn window(&mut self, lists: &mut Through<List>, from: DocId, to: DocId, look: &mut Look, rest: Option<(&[f32], f32)>) {
        let mut only: Option<Marks> = None;
        for m in &mut lists.must {
            let here = mark(m, from, to);
            only = Some(only.map_or(here, |o| std::array::from_fn(|i| o[i] & here[i])));
        }
        if only.is_some_and(|o| o.iter().all(|x| *x == 0)) {
            return;
        }
        if !lists.without.is_empty() {
            let not = mark(&mut lists.without, from, to);
            only = Some(only.map_or(not.map(|x| !x), |o| std::array::from_fn(|i| o[i] & !not[i])));
        }
        for (n, w) in lists.words.iter_mut().enumerate() {
            self.add(w, from, to);
            if let Some((rest, needed)) = rest && self.met.iter().fold(0.0, |m: f32, i| m.max(self.all[*i as usize])) + rest[n] <= needed {
                self.met.drain(..).for_each(|i| self.all[i as usize] = 0.0);
                return;
            }
        }
        look.at(from, self, only.as_ref());
    }
    /// A word, by the fields where it is.
    fn add(&mut self, w: &mut [Vec<List>], from: DocId, to: DocId) {
        let Sums { all, word, field, met } = self;
        // a list that stands before the window may have nothing in it
        w.iter_mut().flatten().for_each(|l| l.go_to(from));
        let mut here = w.iter_mut().flatten().filter(|l| l.next < to);
        let (Some(first), more) = (here.next(), here.next().is_some()) else { return };
        if !more {
            return first.each(from, to, |i, x| {
                all[i] += x;
                met.push(i as u16);
            });
        }
        let begun = met.len();
        for forms in w {
            // of what a word counts in its fields, the most counts whole and the rest a tenth: a tenth of all, and nine
            // tenths of the most
            if let [one] = forms.as_mut_slice() {
                one.each(from, to, |i, x| {
                    all[i] += BESIDE * x + (1.0 - BESIDE) * (x - word[i]).max(0.0);
                    word[i] = word[i].max(x);
                    met.push(i as u16);
                });
                continue;
            }
            let field_begun = met.len();
            for l in forms.iter_mut().filter(|l| l.next < to) {
                l.each(from, to, |i, x| {
                    if x > field[i] {
                        all[i] += BESIDE * (x - field[i]) + (1.0 - BESIDE) * (x - word[i]).max(0.0);
                        field[i] = x;
                        word[i] = word[i].max(x);
                        met.push(i as u16);
                    }
                });
            }
            met[field_begun..].iter().for_each(|i| field[*i as usize] = 0.0);
        }
        met[begun..].iter().for_each(|i| word[*i as usize] = 0.0);
    }
}

/// Marks the passages that one of these lists names.
fn mark(lists: &mut [List], from: DocId, to: DocId) -> Marks {
    let mut all = [0; WINDOW / 64];
    for l in lists {
        l.each(from, to, |i, _| all[i / 64] |= 1 << (i % 64));
    }
    all
}

/// A passage that may be among the best.
#[derive(Clone, Copy)]
struct Likely {
    /// What it counts if its item is lifted as much as any around it.
    most: f32,
    sum: f32,
    part: u32,
    doc: DocId,
}
/// Gathers the passages that may be among the best.
struct Look<'a> {
    search: &'a Search<'a>,
    part: u32,
    /// What the items here are lifted by at most, and the passages of this window that a filter lets through.
    lifted: f32,
    pass: Marks,
    likely: Vec<Likely>,
}

impl<'a> Look<'a> {
    fn new(search: &'a Search, part: usize) -> Look<'a> {
        Look { search, part: part as u32, lifted: 0.0, pass: [u64::MAX; WINDOW / 64], likely: vec![] }
    }
    fn go_to(&mut self, window: usize) {
        if let Some(p) = self.search.places[self.part as usize] {
            self.pass = p.marks(window);
        }
    }
    fn at(&mut self, from: DocId, sums: &mut Sums, only: Option<&Marks>) {
        let floor = self.search.floor().max(0.0);
        for i in sums.met.drain(..) {
            let i = i as usize;
            let sum = std::mem::take(&mut sums.all[i]);
            let (most, doc) = (sum * self.lifted, from + i as u32);
            if most > floor && has(&self.pass, doc as usize % WINDOW) && only.is_none_or(|o| has(o, i)) {
                self.likely.push(Likely { most, sum, part: self.part, doc });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use tantivy::postings::Postings;
    use tantivy::DocSet;

    use super::*;
    use crate::lexical::tests::item;
    use crate::lexical::{ABOUT, BODY, Lexical, NAMES, TITLE};
    use crate::model::{Chunk, Item, Kind};
    use crate::store::Whole;

    /// Each item is lifted by a number of its own; some may not be found, and a filter may tell where the others are.
    struct Lifts(BTreeMap<u32, f32>, Option<Arc<Vec<Place>>>);
    impl Lift for Lifts {
        fn lift(&self, item: u32) -> Option<f32> {
            self.0.get(&item).copied()
        }
        fn most(&self, zone: usize) -> Option<f32> {
            self.0.range((zone * ZONE) as u32..((zone + 1) * ZONE) as u32).map(|x| *x.1).reduce(f32::max)
        }
        fn highest(&self) -> f32 {
            self.0.values().copied().fold(0.0, f32::max)
        }
        fn places(&self) -> Option<&[Place]> {
            self.1.as_ref().map(|p| &p[..])
        }
    }

    /// Of each part, what each word counts in each passage that fits, with the item it is of.
    type Plain = Vec<Vec<(DocId, u32, Vec<f32>)>>;
    /// Reckoned passage by passage, with nothing left out or put together.
    fn plainly(r: &Ready, asked: &Asked) -> Plain {
        let readers = r.searcher.segment_readers();
        let all: u64 = readers.iter().map(|s| s.max_doc() as u64).sum();
        let usual = r.fields.map(|f| readers.iter().map(|s| s.inverted_index(f).unwrap().total_num_tokens()).sum::<u64>() as f32 / all as f32);
        let term = |w: &Way| Term::from_field_text(r.fields[w.field], &w.word);
        let mut plain = vec![];
        for s in readers {
            // what each way counts in each passage where it is
            let of = |w: &Way| -> BTreeMap<DocId, f32> {
                let having: u64 = readers.iter().map(|s| s.inverted_index(r.fields[w.field]).unwrap().doc_freq(&term(w)).unwrap() as u64).sum();
                let worth = w.worth * 2.2 * (rarity(all, having) / 0.1).min(1.0);
                let Some(mut l) = s.inverted_index(r.fields[w.field]).unwrap().read_postings(&term(w), IndexRecordOption::WithFreqs).unwrap() else { return BTreeMap::new() };
                let lengths = (w.field != ABOUT).then(|| s.get_fieldnorms_reader(r.fields[w.field]).unwrap());
                let mut there = BTreeMap::new();
                while l.doc() != TERMINATED {
                    let (times, length) = lengths.as_ref().map_or((1.0, 1.0), |n| (if l.term_freq() > 1 { MORE } else { 1.0 }, n.fieldnorm(l.doc()) as f32));
                    there.insert(l.doc(), worth * times / (times + 1.2 * (0.25 + 0.75 * length / usual[w.field])));
                    l.advance();
                }
                there
            };
            let ways = |all: &[Vec<Way>]| all.iter().map(|w| w.iter().map(|w| (w.field, of(w))).collect::<Vec<_>>()).collect::<Vec<_>>();
            let (words, must, without) = (ways(&asked.words), ways(&asked.must), asked.without.iter().map(of).collect::<Vec<_>>());
            let items = s.fast_fields().u64("item").unwrap();
            let fits = |d: &DocId| !s.is_deleted(*d) && must.iter().all(|m| m.iter().any(|x| x.1.contains_key(d))) && !without.iter().any(|x| x.contains_key(d));
            plain.push((0..s.max_doc()).filter(fits).map(|d| {
                let counts = words.iter().map(|w| {
                    let by: Vec<f32> = (0..FIELDS).map(|f| w.iter().filter(|x| x.0 == f).filter_map(|x| x.1.get(&d)).copied().fold(0.0, f32::max)).collect();
                    let most = by.iter().copied().fold(0.0, f32::max);
                    most + 0.1 * (by.iter().sum::<f32>() - most)
                });
                (d, items.first(d).unwrap() as u32, counts.collect())
            }).collect());
        }
        plain
    }
    fn best(plain: &Plain, most: usize, lift: &dyn Lift) -> Vec<f32> {
        let mut best: BTreeMap<u32, f32> = BTreeMap::new();
        for (_, item, counts) in plain.iter().flatten() {
            let sum: f32 = counts.iter().sum();
            if let Some(l) = lift.lift(*item).filter(|_| sum > 0.0) {
                let b = best.entry(*item).or_default();
                *b = b.max(sum * l);
            }
        }
        let mut best: Vec<f32> = best.into_values().collect();
        best.sort_by(|a, b| b.total_cmp(a));
        best.truncate(most);
        best
    }
    /// No stretch of a part says less than one of its passages counts, neither of all words nor of those after each one.
    /// Tells how much more they say, taking all together: the sum of what they say, and of what they could.
    fn stretches_hold(s: &Search, part: usize, plain: &Plain, round: usize) -> (f32, f32) {
        let mut n = 0;
        let there = |w: &Vec<Way>| {
            n += w.len();
            s.lists[n - w.len()..n].iter().any(|l| l[part].is_some())
        };
        let there: Vec<bool> = s.asked.words.iter().map(there).collect();
        let unit = s.unit(&[part]);
        let says = s.bounds(part, unit).unwrap();
        let Some(told) = s.told(part, |row, counts, _| Ok((row, counts))).unwrap() else { return (0.0, 0.0) };
        let mut rest = Rest::of(told.words);
        let mut could: BTreeMap<usize, f32> = BTreeMap::new();
        for (d, item, counts) in &plain[part] {
            let (stretch, Some(l)) = (*d as usize / STRETCH, s.lift.lift(*item)) else { continue };
            let counts: Vec<f32> = counts.iter().zip(&there).filter(|x| *x.1).map(|x| *x.0).collect();
            let all = counts.iter().sum::<f32>() * l / s.highest * unit;
            assert!(says.most[stretch] as f32 >= all, "round {round}, passage {d}: {} is less than {all}", says.most[stretch]);
            for (i, after) in rest.at(stretch, says.others[stretch]).iter().enumerate() {
                let all: f32 = counts[i + 1..].iter().sum();
                assert!(after * 1.00001 >= all, "round {round}, passage {d}, after word {i}: {after} is less than {all}");
            }
            let c = could.entry(stretch).or_default();
            *c = c.max(all);
        }
        (could.keys().map(|s| says.most[*s] as f32).sum(), could.values().sum())
    }

    /// Where the passages of these items are, passage by passage.
    fn places_of(r: &Ready, these: &Items) -> Vec<Place> {
        let of = |p: &Part| (0..p.passages).filter(|d| p.alive.as_ref().is_none_or(|a| a.is_alive(*d)) && these.has(p.items.first(*d).unwrap() as u32)).collect();
        r.parts.iter().map(|p| Place::new(p.id, of(p))).collect()
    }

    #[test]
    fn finds_the_same_as_plain_reckoning() {
        let d = tempfile::tempdir().unwrap();
        let (l, _) = Lexical::open(d.path()).unwrap();
        let mut rng = StdRng::seed_from_u64(7);
        // a few words are nearly everywhere, most are rare
        let name = |i: usize| format!("w{}{}", (b'a' + (i / 26) as u8) as char, (b'a' + (i % 26) as u8) as char);
        let word = |rng: &mut StdRng| name((200.0f32.powf(rng.random::<f32>()) - 1.0) as usize);
        let text = |rng: &mut StdRng, n: usize| (0..rng.random_range(1..=n)).map(|_| word(rng)).collect::<Vec<_>>().join(" ");
        // the numbers of the items are far apart, so that there are many zones
        let mut made = |ids: std::ops::Range<u32>| -> Vec<Whole> {
            ids.map(|i| {
                let id = i * 37 + 1;
                let it = Item { people: vec![text(&mut rng, 2)], ..item(id, Kind::Note, &text(&mut rng, 4)) };
                let texts: Vec<Chunk> = (0..if i % 50 == 0 { 40 } else { rng.random_range(1..4) }).map(|n| Chunk { id: id as u64 * 100 + n, item: id, ord: n as u32, text: text(&mut rng, 30), place: String::new(), media: None, page: false }).collect();
                (id, Some((it, texts)))
            })
            .collect()
        };
        let put = |all: &[Whole]| l.write(std::iter::once(Ok(all)), |_| String::new()).unwrap();
        put(&made(0..2000));
        // texts grow longer after what is known of the large part was written down
        l.tidy(&|| true).unwrap();
        assert!(l.ready().parts.iter().any(|p| p.tops.is_some()));
        put(&made(1950..2100));
        put(&made(300..340));
        put(&(400..440).map(|i| (i * 37 + 1, None)).collect::<Vec<_>>());
        let r = l.ready();
        assert!(r.parts.iter().any(|p| p.tops.is_none()));
        // what was written down is what is worked out
        let large = r.parts.iter().max_by_key(|p| p.passages).unwrap();
        assert_eq!(zones(&large.items, large.passages), large.tops.as_ref().unwrap().zones());

        let mut rng = StdRng::seed_from_u64(11);
        let (mut by_tops, mut said, mut few) = (0, (0.0, 0.0), 0);
        for round in 0..400 {
            let common = |rng: &mut StdRng| {
                let of = if rng.random_bool(0.7) { 12 } else { 150 };
                name(rng.random_range(0..of))
            };
            let ways = |rng: &mut StdRng, forms: usize| -> Vec<Way> { (0..forms).flat_map(|_| { let (w, how) = (common(rng), rng.random_range(0.2..3.0)); [TITLE, NAMES, ABOUT, BODY].map(|field| Way { field, word: w.clone(), worth: how * [3.0, 2.0, 0.7, 1.0][field] }) }).collect() };
            let words = (0..rng.random_range(1..5)).map(|_| { let forms = if rng.random_bool(0.2) { 9 } else { 1 }; ways(&mut rng, forms) }).collect();
            let must = (0..if round % 5 == 1 { 2 } else { 0 }).map(|_| ways(&mut rng, 1)).collect();
            let without = if round % 5 == 2 { ways(&mut rng, 1) } else { vec![] };
            let asked = Asked { words, must, without };
            // now and then one stands out, whole neighbourhoods are left out, or nearly all
            let mut lifts: BTreeMap<u32, f32> = (0..2100).map(|i| (i * 37 + 1, rng.random_range(0.9..1.3))).collect();
            let mut places = None;
            match round % 5 {
                1 => { lifts.insert(501 * 37 + 1, 4.0); }
                2 => lifts.retain(|i, _| (*i as usize / ZONE).is_multiple_of(3)),
                3 => lifts.retain(|i, _| i.is_multiple_of(11)),
                4 => {
                    // only those of one or two people, some of whom are nearly everywhere
                    let people = (0..rng.random_range(1..3)).map(|_| common(&mut rng)).collect();
                    let (items, there) = l.passing(&Filter { people, ..Default::default() }, &[], None).unwrap().unwrap();
                    assert_eq!(*there, places_of(&r, &items), "round {round}");
                    lifts.retain(|i, _| items.has(*i));
                    places = Some(there);
                }
                _ => {}
            }
            let (most, lifts) = ([1, 5, 40, 3000][rng.random_range(0..4)], Lifts(lifts, places));
            let found: Vec<f32> = r.best(&asked, most, &lifts).unwrap().iter().map(|h| h.score).collect();
            let plain = plainly(&r, &asked);
            let best = best(&plain, most, &lifts);
            assert_eq!(found.len(), best.len(), "round {round}");
            assert!(found.iter().zip(&best).all(|(a, b)| (a - b).abs() < 1e-4 * b), "round {round}: {found:?} {best:?}");
            let s = r.search(&asked, most, &lifts).unwrap();
            few += (0..r.parts.len()).filter(|i| r.parts[*i].tops.is_some() && s.left(*i).is_some_and(|n| n > 0) && !s.worth_it(*i)).count();
            for part in (0..r.parts.len()).filter(|i| s.worth_it(*i)) {
                let (says, could) = stretches_hold(&s, part, &plain, round);
                by_tops += 1;
                if round % 20 == 0 {
                    // nothing is left out, and none stands out
                    said = (said.0 + says, said.1 + could);
                }
            }
        }
        // both ways are gone. How often each is depends a little on how the parts came to be, which is never quite the same
        assert!(by_tops > 200 && few > 3, "{by_tops} {few}");
        // and they do not say much more, or they would be of no use
        assert!(said.0 < 2.2 * said.1, "{said:?}");
    }
}
