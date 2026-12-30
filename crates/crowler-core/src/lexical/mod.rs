//! The word index: finds passages by the words in them, scored with BM25, also while a word is still being typed
//! and when it is misspelt. It only gathers candidates; `rank` puts them in order.
//!
//! One entry per passage. What is said about the whole item (its title, people, folder, kind, date) goes in with
//! every passage in a field that counts little, so "lease october" finds page 12 of the lease. Where words stand
//! in a passage is not kept (that would double the size): `rank` looks at the passage itself.

mod add;
mod common;
mod folders;
mod gone;
mod grow;
mod marks;
mod tops;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;
use tantivy::directory::MmapDirectory;
use tantivy::indexer::{IndexWriterOptions, UserOperation};
use tantivy::query::FuzzyTermQuery;
use tantivy::schema::{FAST, Field, IndexRecordOption, NumericOptions, Schema, TextFieldIndexing, TextOptions};
use tantivy::tokenizer::TextAnalyzer;
use tantivy::store::{Compressor, ZstdCompressor};
use tantivy::{Index, IndexReader, IndexSettings, IndexWriter, ReloadPolicy, Searcher, SegmentReader, TantivyDocument, Term};

pub use add::{Passing, Place};
pub use marks::Known;
use add::{Asked, FIELDS, Ready, Way};
use common::Common;
use gone::OfItems;

use crate::best::Hit;
use crate::model::{Chunk, Item};
use crate::query::{Filter, Query};
use crate::store::Whole;
use crate::words::{CrowlerTokenizer, Words};

const TOKENS: &str = "crowler";
const MARKS: &str = "marks";
/// Changes when what goes into the index does: an index of another making is made again.
pub const MAKING: &str = "6";
/// The file that says of which making it is.
const MADE: &str = "making";
/// The file with the common words.
const COMMON: &str = "common";

#[derive(Clone, Copy)]
struct Fields {
    item: Field,
    chunk: Field,
    /// The item's name.
    title: Field,
    /// Its people, place, category and keywords.
    names: Field,
    /// All of the above and more, with every passage.
    about: Field,
    body: Field,
    /// What filters go by.
    marks: Field,
}
impl Fields {
    /// As `add` counts them.
    fn all(&self) -> [Field; FIELDS] {
        [self.title, self.names, self.about, self.body]
    }
}
/// The fields by their number there, and what a word in each is worth.
const TITLE: usize = 0;
const NAMES: usize = 1;
const ABOUT: usize = 2;
const BODY: usize = 3;
/// So many passages with the words that a few letters may stand for are enough to choose from.
const PLENTY: f32 = 2e6;
/// Of the names of what is used most, so many words are tried for a few letters, and so many are looked at in each name.
const OFTEN: usize = 10;
const OF_A_NAME: usize = 8;
const WORTH: [f32; FIELDS] = [3.0, 2.0, 0.7, 1.0];

pub struct Lexical {
    index: Index,
    /// Held until what was written is visible: of two at once, the one that began with less in it could end last.
    reader: Mutex<IndexReader>,
    ready: RwLock<Arc<Ready>>,
    /// Held while the tops of large parts are made: two at once would write to the same files.
    tops: Mutex<()>,
    /// The words that most passages have.
    common: RwLock<Option<Common>>,
    /// The words in the names of what is used most, in their order, each with how many are used more.
    often: RwLock<Vec<(String, u32)>>,
    dir: PathBuf,
    writer: Mutex<Option<Writer>>,
    f: Fields,
}
struct Writer {
    to: IndexWriter,
    /// No item in the index has a higher number, nor any that was written since: of those above nothing has to be taken
    /// out. When very many come in for the first time, that is all of them.
    highest: u32,
}

/// The words of the index that a typed word stands for, and how well each does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meant {
    pub words: Vec<(String, f32)>,
    /// How telling it is: rare words say more.
    pub weight: f32,
    /// Nothing was found with it as typed.
    pub guessed: bool,
}

/// Which items may be found, and how much each is lifted by what is known of it alone.
pub trait Lift: Sync {
    /// None: left out.
    fn lift(&self, item: u32) -> Option<f32>;
    /// No item of these `ZONE` neighbours is lifted more. None: all of them are left out.
    fn most(&self, zone: usize) -> Option<f32>;
    /// No item at all is.
    fn highest(&self) -> f32;
    /// These will be asked for soon.
    fn expect(&self, _items: &mut dyn Iterator<Item = u32>) {}
    /// Where the passages are of those that may be found, as far as a filter tells.
    fn places(&self) -> Option<&[Place]> {
        None
    }
}

impl Lexical {
    /// Opens the index in `dir`, a new one when there is none or it cannot be read. Says whether it is new. It still is
    /// the next time, until `made` is called: once it is noted elsewhere that all has to be written to it.
    pub fn open(dir: &Path) -> Result<(Lexical, bool)> {
        let mut new = std::fs::read_to_string(dir.join(MADE)).ok().as_deref() != Some(MAKING);
        if new {
            let _ = std::fs::remove_dir_all(dir);
        }
        let l = match Self::open_in(dir) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("the word index is made again: {e:#}");
                std::fs::remove_dir_all(dir)?;
                new = true;
                Self::open_in(dir)?
            }
        };
        Ok((l, new))
    }
    pub fn made(&self) -> Result<()> {
        Ok(std::fs::write(self.dir.join(MADE), MAKING)?)
    }

    fn open_in(dir: &Path) -> Result<Lexical> {
        std::fs::create_dir_all(dir)?;
        let mut s = Schema::builder();
        let text = |how: IndexRecordOption, lengths: bool| TextOptions::default().set_indexing_options(TextFieldIndexing::default().set_tokenizer(TOKENS).set_index_option(how).set_fieldnorms(lengths));
        let f = Fields {
            item: s.add_u64_field("item", NumericOptions::default().set_indexed().set_fast()),
            chunk: s.add_u64_field("chunk", FAST),
            title: s.add_text_field("title", text(IndexRecordOption::WithFreqs, true)),
            names: s.add_text_field("names", text(IndexRecordOption::WithFreqs, true)),
            about: s.add_text_field("about", text(IndexRecordOption::Basic, false)),
            body: s.add_text_field("body", text(IndexRecordOption::WithFreqs, true)),
            marks: s.add_text_field("marks", TextOptions::default().set_indexing_options(TextFieldIndexing::default().set_tokenizer(MARKS).set_index_option(IndexRecordOption::WithFreqsAndPositions).set_fieldnorms(false))),
        };
        // nothing is kept as it was handed in, but even of nothing the index keeps a few bytes for each passage
        let settings = IndexSettings { docstore_compression: Compressor::Zstd(ZstdCompressor::default()), ..Default::default() };
        let mut index = Index::builder().schema(s.build()).settings(settings).open_or_create(MmapDirectory::open(dir)?)?;
        index.tokenizers().register(TOKENS, TextAnalyzer::from(CrowlerTokenizer::default()));
        index.tokenizers().register(MARKS, TextAnalyzer::from(marks::Cutter::default()));
        index.set_multithread_executor(std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8))?;
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?;
        let ready = Ready::new(reader.searcher(), f.all(), f.marks, None, dir)?;
        Ok(Lexical { index, reader: Mutex::new(reader), ready: RwLock::new(Arc::new(ready)), tops: Mutex::default(), common: RwLock::new(Common::read(&dir.join(COMMON))), often: RwLock::default(), dir: dir.to_path_buf(), writer: Mutex::new(None), f })
    }

    fn ready(&self) -> Arc<Ready> {
        self.ready.read().clone()
    }
    /// Makes what was written visible.
    fn reload(&self) -> Result<()> {
        let reader = self.reader.lock();
        reader.reload()?;
        let new = Ready::new(reader.searcher(), self.f.all(), self.f.marks, Some(&self.ready()), &self.dir)?;
        *self.ready.write() = Arc::new(new);
        Ok(())
    }
    /// Writes down what the common words of new large parts count, so that a search need not go through all of them.
    fn make_tops(&self) -> Result<()> {
        let _one = self.tops.lock();
        match self.ready().make_tops(&self.dir) {
            Ok(true) => self.reload(),
            Ok(false) => Ok(()),
            // only slower without
            Err(e) => {
                tracing::warn!("a large part of the word index is gone through whole: {e:#}");
                Ok(())
            }
        }
    }

    pub fn passages(&self) -> u64 {
        self.ready().searcher.num_docs()
    }

    fn writer<'a>(&self, w: &'a mut Option<Writer>) -> Result<&'a mut Writer> {
        if w.is_none() {
            // what is searched may be older than what is there, when something went wrong before it was made visible
            if !self.ready().is_of(&self.index.searchable_segment_ids()?) {
                self.reload()?;
            }
            let highest = self.ready().highest();
            let new: IndexWriter = self.index.writer_with_options(IndexWriterOptions::builder().num_worker_threads(2).memory_budget_per_thread(40_000_000).num_merge_threads(2).build()).context("cannot write the word index")?;
            new.set_merge_policy(Box::new(grow::Steps(self.dir.clone())));
            // what one before began and did not finish
            new.garbage_collect_files().wait()?;
            *w = Some(Writer { to: new, highest });
        }
        w.as_mut().context("no writer")
    }

    /// Writes items again (or takes them out, when there is nothing with them) and makes the change visible once all of
    /// them are in, which come some at a time, none twice among those. `about`: what is said of an item in words, beside
    /// its title and names.
    pub fn write<T: AsRef<[Whole]>>(&self, items: impl Iterator<Item = Result<T>>, about: impl Fn(&Item) -> String) -> Result<()> {
        let mut items = items.peekable();
        if items.peek().is_none() {
            return Ok(());
        }
        // held until the end: whoever lets go of the writer meanwhile would lose what is not written down yet
        let mut w = self.writer.lock();
        let mut write = || {
            let w = self.writer(&mut w)?;
            for some in items.by_ref() {
                self.take_in(w, some?.as_ref(), &about)?;
            }
            Ok(w.to.commit()?)
        };
        let written: Result<_> = write();
        if written.is_err() {
            // one that could not write, as on a full disk, never does again: the next time begins with another
            *w = None;
        }
        written.map_err(|e| crate::why(&self.dir, e))?;
        self.reload()?;
        self.make_tops()
    }
    fn take_in(&self, w: &mut Writer, items: &[Whole], about: &impl Fn(&Item) -> String) -> Result<()> {
        let before: Vec<u32> = items.iter().map(|i| i.0).filter(|i| *i <= w.highest).collect();
        if !before.is_empty() {
            w.to.delete_query(Box::new(OfItems::new(self.f.item, before)))?;
        }
        w.highest = items.iter().map(|i| i.0).fold(w.highest, u32::max);
        for (id, there) in items {
            let Some((item, chunks)) = there else { continue };
            let names = [&[item.place.as_str(), &item.author, &item.category][..], &item.people.iter().map(String::as_str).collect::<Vec<_>>(), &item.keywords.iter().map(String::as_str).collect::<Vec<_>>()].concat().join("\n");
            let about = about(item);
            let one = |chunk: Option<&Chunk>, head: bool| {
                let mut d = TantivyDocument::new();
                d.add_u64(self.f.item, *id as u64);
                d.add_u64(self.f.chunk, chunk.map_or(0, |c| c.id));
                if head {
                    d.add_text(self.f.title, &item.title);
                    d.add_text(self.f.names, &names);
                    d.add_text(self.f.about, &about);
                    d.add_text(self.f.marks, marks::of(item, chunks.iter().any(|c| c.media.is_some())));
                } else {
                    d.add_text(self.f.about, format!("{}\n{names}\n{about}", item.title));
                }
                if let Some(c) = chunk {
                    d.add_text(self.f.body, &c.text);
                    if !c.place.is_empty() {
                        d.add_text(self.f.about, &c.place);
                    }
                }
                if head && !item.summary.is_empty() {
                    d.add_text(self.f.body, &item.summary);
                }
                UserOperation::Add(d)
            };
            // all of an item at once, so that its passages stay side by side
            let mut all = vec![one(chunks.first(), true)];
            all.extend(chunks.iter().skip(1).map(|c| one(Some(c), false)));
            w.to.run(all)?;
        }
        Ok(())
    }

    /// Lets go of the writer's memory, when there is nothing more to write for now.
    pub fn rest(&self) {
        if let Some(w) = self.writer.lock().take() {
            let _ = w.to.wait_merging_threads();
        }
    }

    /// Makes few parts of the many that come of writing now and then: they are smaller, and quicker to search. Not worth
    /// it for the little of a quiet day. Between two of them it can be stopped.
    pub fn tidy(&self, go_on: &(dyn Fn() -> bool + Sync)) -> Result<()> {
        // what is becoming one already comes first
        self.rest();
        // apart from the loop: the files of a part stay as long as anything speaks of it
        let all = grow::worth_it(&self.index.searchable_segment_metas()?);
        for some in all {
            if !go_on() {
                break;
            }
            if !grow::fits(&self.dir, &some) {
                continue;
            }
            // new things can be written meanwhile
            let done = self.writer(&mut self.writer.lock())?.to.merge(&some);
            done.wait()?;
            // the old parts can only go once no search looks at them any more
            self.reload()?;
            let gone = self.writer(&mut self.writer.lock())?.to.garbage_collect_files();
            gone.wait()?;
        }
        self.rest();
        self.make_tops()?;
        let new = Common::make(self.common.read().as_ref(), &self.ready(), &self.dir.join(COMMON))?;
        if new.is_some() {
            *self.common.write() = new;
        }
        Ok(())
    }

    pub fn clear(&self) -> Result<()> {
        let mut w = self.writer.lock();
        *w = None;
        let mut new: IndexWriter = self.index.writer_with_num_threads(1, 20_000_000)?;
        new.delete_all_documents()?;
        new.commit()?;
        self.reload()
    }

    /// The items that pass what a filter says of people, places, categories, endings and `extra`; with `known`, also what
    /// it says of the rest where that leaves few. Among them may be some that a date leaves out. None: this tells nothing.
    /// Folders are named as `collections::folder` does it, and what is below them is in them too.
    pub fn passing(&self, f: &Filter, within: &[String], known: Option<&Known>) -> Result<Option<Passing>> {
        self.ready().passing(f, within, known)
    }
    pub fn has_folder(&self, folder: &str) -> bool {
        self.ready().has_folder(folder)
    }
    /// The folders right in this one (nothing: the outermost), with about how much is in each.
    pub fn folders(&self, of: &str) -> Result<BTreeMap<String, u64>> {
        self.ready().folders(of)
    }
    /// How many things in a folder and below it there are of which `may` says yes.
    pub fn in_folder(&self, folder: &str, may: &(dyn Fn(u32) -> bool + Sync)) -> Result<usize> {
        self.ready().in_folder(folder, may)
    }
    /// The passages at these places, each with its item. None: the index is another by now.
    pub fn at(&self, places: &[Place]) -> Option<Vec<(u32, u64)>> {
        self.ready().at(places)
    }

    /// Takes in what is used most, by name, the most used first. A few letters are tried as these words too, however
    /// many others begin so and are more common.
    pub fn set_often<'a>(&self, names: impl Iterator<Item = &'a str>) {
        let mut words = vec![];
        for (n, name) in names.enumerate() {
            words.extend(Words::of(name).iter().take(OF_A_NAME).map(|w| (w.text.to_string(), n as u32)));
        }
        words.sort_unstable();
        words.dedup_by(|a, b| a.0 == b.0);
        *self.often.write() = words;
    }
    fn often(&self, start: &str) -> Vec<String> {
        let all = self.often.read();
        let from = all.partition_point(|w| w.0.as_str() < start);
        let mut some: Vec<&(String, u32)> = all[from..].iter().take_while(|w| w.0.starts_with(start)).collect();
        some.sort_unstable_by_key(|w| w.1);
        some.into_iter().take(OFTEN).map(|w| w.0.clone()).collect()
    }

    /// What each typed word can stand for in this index.
    pub fn meant(&self, q: &Query) -> Vec<Meant> {
        let ready = self.ready();
        let all = ready.searcher.num_docs().max(1) as f32;
        let count = |words: &[&str]| ready.having(words, &[TITLE, NAMES, ABOUT, BODY]).into_iter().map(|n| n as f32).collect::<Vec<_>>();
        let telling = |n: f32| (1.0 + (all - n + 0.5).max(0.5) / (n + 0.5)).ln().max(0.1);
        q.words
            .iter()
            .zip(count(&q.words.iter().map(|w| w.stem.as_str()).collect::<Vec<_>>()))
            .map(|(w, itself)| {
                let mut m = Meant { words: vec![(w.stem.clone(), 1.0)], weight: telling(itself), guessed: false };
                let typed = w.raw.chars().count();
                if w.open && typed >= 1 {
                    // the more of a word is typed, the surer
                    let sure = |word: &str| 0.72 + 0.23 * typed as f32 / word.chars().count().max(1) as f32;
                    let more = self.starting(&ready, &w.raw, if typed == 1 { &[TITLE, NAMES] } else { &[TITLE, NAMES, ABOUT, BODY] });
                    let mut n = itself;
                    for (word, c) in more.into_iter().filter(|(x, _)| *x != w.stem).take(40) {
                        // where so many passages are found already, rarer words add nothing that would be seen
                        if n > PLENTY {
                            break;
                        }
                        let sure = sure(&word);
                        m.words.push((word, sure));
                        n += c as f32;
                    }
                    for word in self.often(&w.raw) {
                        if m.words.iter().all(|x| x.0 != word) {
                            let sure = sure(&word);
                            m.words.push((word, sure));
                        }
                    }
                    m.weight = telling(n.min(all));
                }
                if itself == 0.0 && m.words.len() == 1 {
                    if count(&w.parts.iter().map(String::as_str).collect::<Vec<_>>()).iter().any(|n| *n > 0.0) {
                        // a glued name that is written apart here
                        m.words.extend(w.parts.iter().map(|p| (p.clone(), 0.8 / w.parts.len() as f32)));
                        m.weight = telling(1.0);
                    } else if typed >= 4 && !w.common && !w.raw.contains(|c: char| c.is_ascii_digit()) {
                        let near = self.near(&ready.searcher, &w.stem, &[self.f.title, self.f.names, self.f.body]);
                        if !near.is_empty() {
                            m.weight = telling(count(&near.iter().map(|n| n.0.as_str()).collect::<Vec<_>>()).iter().sum());
                            m.words.extend(near);
                            m.guessed = true;
                        }
                    }
                }
                if w.common {
                    m.weight *= 0.15;
                } else if w.hint.is_some() {
                    m.weight *= 0.4;
                }
                m
            })
            .collect()
    }

    /// Words that start like this, the most common first.
    fn starting(&self, ready: &Ready, start: &str, fields: &[usize]) -> Vec<(String, u32)> {
        /// Enough to choose from.
        const ENOUGH: usize = 60;
        /// Of a rarer start, words gone through in a part.
        const LOOKED_AT: usize = if cfg!(test) { 40 } else { 6000 };
        /// Gone through by one thread.
        const PARTS: usize = 4;
        let add = |all: &mut HashMap<String, u32>, w: &str, n: u32| match all.get_mut(w) {
            Some(x) => *x += n,
            None => _ = all.insert(w.to_string(), n),
        };
        let of = |f: usize, parts: &[add::Part]| {
            let mut found = HashMap::new();
            for p in parts {
                let Ok(mut words) = p.fields[f].terms().range().ge(start).into_stream() else { continue };
                let mut left = LOOKED_AT;
                while left > 0 && words.advance() && words.key().starts_with(start.as_bytes()) {
                    left -= 1;
                    if let Ok(w) = std::str::from_utf8(words.key()) {
                        add(&mut found, w, words.value().doc_freq);
                    }
                }
            }
            found
        };
        let mut all: HashMap<String, u32> = HashMap::new();
        let common = self.common.read();
        for f in fields {
            let known: Vec<(&str, u32)> = common.iter().flat_map(|c| c.starting(*f, start)).collect();
            if known.len() >= ENOUGH {
                known.into_iter().for_each(|(w, n)| add(&mut all, w, n));
                continue;
            }
            let mut found = match ready.parts() {
                few if few.len() <= PARTS => of(*f, few),
                many => many.par_chunks(PARTS).map(|p| of(*f, p)).reduce(HashMap::new, |mut a, b| {
                    b.iter().for_each(|(w, n)| add(&mut a, w, *n));
                    a
                }),
            };
            // where so many begin so that not all were gone through, these are not left out
            for (w, n) in known {
                let here = found.remove(w).unwrap_or(0);
                add(&mut found, w, n.max(here));
            }
            found.iter().for_each(|(w, n)| add(&mut all, w, *n));
        }
        let mut v: Vec<(String, u32)> = all.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.truncate(ENOUGH);
        v
    }

    /// Words a slip or two away, for one that is nowhere as typed. The first letter is nearly always right.
    fn near(&self, s: &Searcher, word: &str, fields: &[Field]) -> Vec<(String, f32)> {
        let want: Vec<char> = word.chars().collect();
        let most = if want.len() >= 8 { 2 } else { 1 };
        let first = want[0].to_string();
        let one = |(seg, f): (&SegmentReader, Field)| -> Result<HashMap<String, u32>> {
            let mut found = HashMap::new();
            let words = seg.inverted_index(f)?;
            // it leads only to words that are near enough, however many there are
            let near = FuzzyTermQuery::new(Term::from_field_text(f, word), most as u8, true).automaton()?;
            let mut near = words.terms().search(near).ge(&first).into_stream()?;
            while near.advance() && near.key().starts_with(first.as_bytes()) {
                if let Ok(w) = std::str::from_utf8(near.key()) {
                    found.insert(w.to_string(), near.value().doc_freq);
                }
            }
            Ok(found)
        };
        let all: Vec<_> = s.segment_readers().iter().flat_map(|seg| fields.iter().map(move |f| (seg, *f))).collect();
        let found = all.into_par_iter().filter_map(|x| one(x).ok()).reduce(HashMap::new, |mut a, b| {
            b.into_iter().for_each(|(w, n)| *a.entry(w).or_default() += n);
            a
        });
        let mut v: Vec<(String, usize, u32)> = found.into_iter().filter_map(|(w, n)| slips(&want, &w.chars().collect::<Vec<_>>(), most).map(|d| (w, d, n))).collect();
        v.sort_by(|a, b| a.1.cmp(&b.1).then(b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
        v.into_iter().take(6).map(|(w, d, _)| (w, if d == 1 { 0.75 } else { 0.55 })).collect()
    }

    /// The items whose passages match best.
    pub fn find(&self, q: &Query, meant: &[Meant], most: usize, lift: &dyn Lift) -> Result<Vec<Hit>> {
        let way = |field: usize, word: &str, worth: f32| Way { field, word: word.to_string(), worth };
        // the most telling first: they show soonest where none of the best can be
        let mut said: Vec<&Meant> = q.words.iter().zip(meant).filter(|(w, _)| !w.common).map(|(_, m)| m).collect();
        said.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        // a rare word with this start is no better a match than a common one: all count as the typed one does
        let words: Vec<Vec<Way>> = said.into_iter().map(|m| m.words.iter().flat_map(|(word, how)| (0..FIELDS).map(move |f| way(f, word, WORTH[f] * how * m.weight))).collect()).collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let asked = Asked {
            words,
            // every word of an exact phrase has to be there; that they stand together is checked later
            must: q.phrases.iter().flatten().map(|w| [TITLE, NAMES, BODY].map(|f| way(f, w, 1.0)).into()).collect(),
            without: q.without.iter().flat_map(|w| [TITLE, NAMES, ABOUT, BODY].map(|f| way(f, w, 1.0))).collect(),
        };
        self.ready().best(&asked, most, lift)
    }

    /// Words that start like this, for completing what is typed.
    pub fn complete(&self, start: &str, most: usize) -> Vec<String> {
        self.starting(&self.ready(), start, &[TITLE, NAMES]).into_iter().take(most).map(|x| x.0).collect()
    }

    /// The words that set a text apart from the rest: many in it, few elsewhere. `own`: only those that also stand in
    /// other items, when each stands in so many titles and passages of its own.
    pub fn telling(&self, words: &HashMap<String, u32>, own: Option<&HashMap<String, u32>>, most: usize) -> Vec<String> {
        let ready = self.ready();
        let all = ready.searcher.num_docs().max(1) as f32;
        let words: Vec<(&String, &u32)> = words.iter().filter(|(w, _)| w.chars().count() > 2 && !w.contains(|c: char| c.is_ascii_digit()) && !crate::words::is_common(w)).collect();
        let having = |field: usize| ready.having(&words.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(), &[field]);
        let mut v: Vec<(f32, &String)> = words
            .iter()
            .zip(having(BODY).into_iter().zip(having(TITLE)))
            .filter_map(|((w, n), (c, in_titles))| {
                if own.is_some_and(|own| c + in_titles <= own.get(*w).copied().unwrap_or(0) as u64) {
                    return None;
                }
                let c = c as f32;
                Some((**n as f32 / (**n as f32 + 1.2) * (1.0 + (all - c + 0.5).max(0.5) / (c + 0.5)).ln(), *w))
            })
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        v.into_iter().take(most).map(|x| x.1.clone()).collect()
    }
}

/// Letters added, left out, changed or swapped to get from one word to the other, when that is at most `most`.
fn slips(a: &[char], b: &[char], most: usize) -> Option<usize> {
    let (mut two, mut one, mut now): (Vec<usize>, Vec<usize>, Vec<usize>) = (vec![], (0..=b.len()).collect(), vec![0; b.len() + 1]);
    for i in 1..=a.len() {
        now[0] = i;
        let mut least = i;
        for j in 1..=b.len() {
            let mut d = (one[j] + 1).min(now[j - 1] + 1).min(one[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(two[j - 2] + 1);
            }
            now[j] = d;
            least = least.min(d);
        }
        if least > most {
            return None;
        }
        two = std::mem::replace(&mut one, std::mem::replace(&mut now, vec![0; b.len() + 1]));
    }
    Some(one[b.len()]).filter(|d| *d <= most && *d > 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::Kind;
    use crate::query;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    struct All;
    impl Lift for All {
        fn lift(&self, _: u32) -> Option<f32> {
            Some(1.0)
        }
        fn most(&self, _: usize) -> Option<f32> {
            Some(1.0)
        }
        fn highest(&self) -> f32 {
            1.0
        }
    }

    pub fn item(id: u32, kind: Kind, title: &str) -> Item {
        Item { id, source: "files".into(), ext: format!("/{title}"), kind, title: title.into(), open: String::new(), place: String::new(), author: String::new(), people: vec![], created: None, modified: None, added: 0, mime: String::new(), size: 0, uses: 0, used: None, opens: 0, opened: None, starred: false, pinned: false, category: String::new(), keywords: vec![], summary: String::new(), extra: Default::default(), hash: 0, set: 0 }
    }
    fn chunks(item: u32, texts: &[&str]) -> Vec<Chunk> {
        texts.iter().enumerate().map(|(i, t)| Chunk { id: item as u64 * 100 + i as u64, item, ord: i as u32, text: t.to_string(), place: String::new(), media: None, page: false }).collect()
    }
    fn some() -> (tempfile::TempDir, Lexical) {
        let d = tempfile::tempdir().unwrap();
        let (l, new) = Lexical::open(d.path()).unwrap();
        l.made().unwrap();
        assert!(new);
        let mut a = item(1, Kind::Document, "Lease_Rua_da_Prata.pdf");
        a.people = vec!["Maria Santos".into()];
        let all = vec![
            (1, Some((a, chunks(1, &["Between the landlord and the tenant.", "The rent is due on the first of each month.", "Notice of two months ends the lease."])))),
            (2, Some((item(2, Kind::Note, "Kitchen tiles"), chunks(2, &["Azulejos Prata: 51 hand-painted tiles, 2337 euros."])))),
            (3, Some((item(3, Kind::App, "Slack"), vec![]))),
            (4, Some((item(4, Kind::Code, "get_user_name.rs"), chunks(4, &["fn get_user_name(id: u64) -> String"])))),
        ];
        l.write(std::iter::once(Ok(&all)), |i| i.kind.label().to_string()).unwrap();
        (d, l)
    }
    fn ids(l: &Lexical, s: &str) -> Vec<u32> {
        let q = query::read(s, &Default::default(), true, &jiff::Zoned::now());
        l.find(&q, &l.meant(&q), 10, &All).unwrap().iter().map(|h| h.item).collect()
    }

    #[test]
    fn finds_by_word_start_and_slip() {
        let (_d, l) = some();
        assert_eq!(l.passages(), 6);
        assert_eq!(ids(&l, "rent"), [1]);
        assert_eq!(ids(&l, "sl"), [3]);
        assert_eq!(ids(&l, "azulej"), [2]);
        assert_eq!(ids(&l, "azuleyos "), [2]);
        assert_eq!(ids(&l, "landlrod "), [1]);
        assert_eq!(ids(&l, "getUserName "), [4]);
        assert_eq!(ids(&l, "maria lease"), [1]);
        assert_eq!(ids(&l, "prata").len(), 2);
        assert_eq!(ids(&l, "prata -tiles"), [1]);
        assert_eq!(ids(&l, "zzzz "), Vec::<u32>::new());
        // "does" is nowhere here, but nobody means "due" by it
        let q = query::read("does the landlrod pay", &Default::default(), false, &jiff::Zoned::now());
        assert_eq!(l.meant(&q).iter().map(|m| m.guessed).collect::<Vec<_>>(), [false, false, true, false]);
        // a page is found by its own word together with one of the title
        let q = query::read("lease tenant ", &Default::default(), true, &jiff::Zoned::now());
        let h = l.find(&q, &l.meant(&q), 10, &All).unwrap();
        assert_eq!((h[0].item, h[0].chunk), (1, 100));
    }

    #[test]
    fn of_very_many_words_the_common_ones_are_tried() {
        let d = tempfile::tempdir().unwrap();
        let (l, _) = Lexical::open(d.path()).unwrap();
        l.made().unwrap();
        let own = |i: u32| format!("abc{i:04}").chars().map(|c| c.to_digit(10).map_or(c, |d| (b'k' + d as u8) as char)).collect::<String>();
        let put = |ids: std::ops::Range<u32>| l.write(std::iter::once(Ok(&ids.map(|i| (i, Some((item(i, Kind::Note, "Entry"), chunks(i, &[&format!("{} {}", own(i), if i % 5 == 0 { "abzug" } else { "other" })]))))).collect::<Vec<_>>())), |_| String::new()).unwrap();
        put(1..400);
        let first = || l.starting(&l.ready(), "ab", &[TITLE, BODY]).remove(0);
        // there are too many to go through all of them
        assert_ne!(first().0, "abzug");
        l.tidy(&|| true).unwrap();
        assert_eq!(first(), ("abzug".into(), 79));
        assert_eq!(ids(&l, "ab").iter().filter(|i| *i % 5 == 0).count(), 10);
        // made again when much came in, and still there after a new start
        put(400..420);
        l.tidy(&|| true).unwrap();
        assert_eq!(first().1, 79);
        put(420..600);
        l.tidy(&|| true).unwrap();
        assert_eq!(first().1, 119);
        drop(l);
        let (l, _) = Lexical::open(d.path()).unwrap();
        assert_eq!(l.starting(&l.ready(), "ab", &[TITLE, BODY]).remove(0), ("abzug".into(), 119));
        // what the list does not have is looked for in the index
        assert_eq!(ids(&l, &own(123)), [123]);
    }

    #[test]
    fn a_common_word_is_tried_however_many_rare_ones_stand_before_it() {
        let d = tempfile::tempdir().unwrap();
        let (l, _) = Lexical::open(d.path()).unwrap();
        l.made().unwrap();
        let own = |i: u32| i.to_string().chars().filter_map(|c| c.to_digit(10)).map(|d| (b'k' + d as u8) as char).collect::<String>();
        // the list of the common ones is full of others, so that of these beginnings it has only one
        let text = |i: u32| format!("abc{} zz{} {}", own(i), own(i % 150), if i.is_multiple_of(5) { "abzug" } else { "other" });
        l.write(std::iter::once(Ok(&(1..400).map(|i| (i, Some((item(i, Kind::Note, "Entry"), chunks(i, &[&text(i)]))))).collect::<Vec<_>>())), |_| String::new()).unwrap();
        l.tidy(&|| true).unwrap();
        let known: Vec<(String, u32)> = l.common.read().iter().flat_map(|c| c.starting(BODY, "ab").map(|(w, n)| (w.to_string(), n)).collect::<Vec<_>>()).collect();
        assert_eq!(known, [("abzug".to_string(), 79)]);
        let some = l.starting(&l.ready(), "ab", &[BODY]);
        assert!(some[0] == ("abzug".into(), 79) && some.len() > 30);
    }

    #[test]
    fn writes_again_and_takes_out() {
        let (d, l) = some();
        l.write(std::iter::once(Ok(&[(2, None), (3, Some((item(3, Kind::App, "Signal"), vec![])))])), |_| String::new()).unwrap();
        assert!(ids(&l, "azulejos ").is_empty() && ids(&l, "slack ").is_empty());
        assert_eq!(ids(&l, "sig"), [3]);
        // one part is made of all, with nothing of what is gone, and it can be written to again
        assert!(l.index.searchable_segment_metas().unwrap().len() > 1);
        l.tidy(&|| true).unwrap();
        let parts = l.index.searchable_segment_metas().unwrap();
        assert!(parts.len() == 1 && parts[0].num_deleted_docs() == 0 && l.passages() == 5);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "idx")).count(), 1);
        assert!(ids(&l, "sig") == [3] && ids(&l, "azulejos ").is_empty());
        l.write(std::iter::once(Ok(&[(5, Some((item(5, Kind::App, "Telegram"), vec![])))])), |_| String::new()).unwrap();
        assert_eq!(ids(&l, "tele"), [5]);
        l.write(std::iter::once(Ok(&[(5, None)])), |_| String::new()).unwrap();
        l.rest();
        drop(l);
        let (l, new) = Lexical::open(d.path()).unwrap();
        assert!(!new && l.passages() == 5);
        drop(l);
        // damaged: made again rather than failing
        std::fs::write(d.path().join("meta.json"), "{").unwrap();
        let (l, new) = Lexical::open(d.path()).unwrap();
        assert!(new && l.passages() == 0);
        drop(l);
        // and once more, as long as nobody said that all is to be written to it
        assert!(Lexical::open(d.path()).unwrap().1);
    }

    #[test]
    fn what_was_written_last_is_not_hidden_by_what_began_before() {
        let (d, l) = some();
        let wait = std::time::Duration::from_millis;
        let there = l.passages();
        let put = |ids: std::ops::Range<u32>| l.write(std::iter::once(Ok(&ids.map(|i| (i, Some((item(i, Kind::Note, "Entry"), vec![])))).collect::<Vec<_>>())), |_| String::new()).unwrap();
        for n in 1..=8 {
            let before = l.index.load_metas().unwrap().opstamp;
            let held = l.ready.write();
            std::thread::scope(|s| {
                // as tidying does it beside the writing. They have looked at what is there, and are held up with that
                (0..4).for_each(|_| _ = s.spawn(|| l.reload().unwrap()));
                std::thread::sleep(wait(5));
                s.spawn(|| put(9 + n..10 + n));
                let since = std::time::Instant::now();
                while l.index.load_metas().unwrap().opstamp == before && since.elapsed().as_secs() < 20 {
                    std::thread::sleep(wait(1));
                }
                // (it is written now, and about to be made visible)
                std::thread::sleep(wait(5));
                drop(held);
            });
            assert_eq!(l.passages(), there + n as u64);
        }
        // what tells of large parts is made by one at a time too
        let tops = || std::fs::read_dir(d.path()).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "tops")).count();
        let one = l.tops.lock();
        std::thread::scope(|s| {
            s.spawn(|| put(100..700));
            while l.passages() < 600 {
                std::thread::sleep(wait(1));
            }
            std::thread::sleep(wait(20));
            assert_eq!(tops(), 0);
            drop(one);
        });
        assert_eq!(tops(), 1);
    }

    #[test]
    fn nothing_is_in_it_twice() {
        let (_d, l) = some();
        let notes = |ids: std::ops::Range<u32>, says: &str| Ok(ids.map(|i| (i, Some((item(i, Kind::Note, "Entry"), chunks(i, &[says, "and more"]))))).collect::<Vec<Whole>>());
        let put = |all: Vec<Result<Vec<Whole>>>| l.write(all.into_iter(), |_| String::new());
        // what stopped half way comes once more
        assert!(put(vec![notes(5..20, "plum"), Err(anyhow::anyhow!("cannot be read"))]).is_err());
        put(vec![notes(5..12, "pear"), notes(12..30, "pear")]).unwrap();
        assert_eq!((l.passages(), ids(&l, "plum ").len(), ids(&l, "pear ").len()), (6 + 50, 0, 10));
        // what is searched is older than what is there
        let old = l.ready();
        put(vec![notes(30..40, "quince")]).unwrap();
        l.rest();
        *l.ready.write() = old;
        put(vec![notes(25..40, "fig")]).unwrap();
        assert_eq!((l.passages(), ids(&l, "quince ").len(), ids(&l, "fig ").len()), (6 + 70, 0, 10));
        // several at once, some of which are not there, with all their passages
        put(vec![Ok(vec![(7, None), (1, None), (50, None), (39, None)])]).unwrap();
        l.tidy(&|| true).unwrap();
        assert_eq!((l.passages(), ids(&l, "landlord ").len(), ids(&l, "azulejos ").len()), (6 + 70 - 7, 0, 1));
    }

    #[test]
    fn filters_go_by_marks() {
        let d = tempfile::tempdir().unwrap();
        let (l, _) = Lexical::open(d.path()).unwrap();
        let file = |id: u32, path: &str, author: &str| {
            let title = path.rsplit(['/', '\\']).next().unwrap();
            Item { ext: path.into(), open: path.into(), place: if id == 3 { "~/Elsewhere".into() } else { "~/Home".into() }, author: author.into(), people: vec![author.into(), "Ben Okafor".into()], ..item(id, Kind::Document, title) }
        };
        let page = |id: u32, address: &str, site: &str| Item { ext: address.into(), open: address.into(), place: site.into(), category: "Work / Boats".into(), ..item(id, Kind::Page, "Boats, v1.2 of 3.5 all") };
        let mut entry = Item { ext: "7/a".into(), open: "app://entry/7".into(), place: "Garden / South bed".into(), ..item(6, Kind::Note, "Quince") };
        entry.extra = serde_json::json!({"for": ["ana", "ben"], "size": 2.5, "new": true, "of": {"bed": "south"}, "long": "x".repeat(300), "none": null}).as_object().unwrap().clone();
        let all = [
            file(1, "/Users/anna/Documents/Home/lease.PDF", "Anna Rossi"),
            file(2, "/Users/anna/Documents/HomeOffice/old.tar.gz", "Rossi, Anna"),
            file(3, "C:\\Users\\anna\\My Documents\\Müller\\home.txt", "Jo Annable <jo.annable@example.com>"),
            page(4, "https://www.example.com/docs/boats.html?in=home#top", "example.com"),
            page(5, "https://example.org/a/report.pdf", "example.org"),
            entry,
        ];
        let put = |all: &[Item]| l.write(std::iter::once(Ok(&all.iter().map(|i| (i.id, Some((i.clone(), chunks(i.id, &["one", "two"]))))).collect::<Vec<_>>())), |_| String::new()).unwrap();
        // in two parts
        put(&all[..3]);
        put(&all[3..]);
        let having = |f: Filter| l.passing(&f, &[], None).unwrap().map(|p| p.0.iter().collect::<Vec<_>>());
        let v = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let places = |s: &[&str]| having(Filter { places: v(s), ..Default::default() }).unwrap();
        let people = |s: &[&str]| having(Filter { people: v(s), ..Default::default() }).unwrap();
        let exts = |s: &[&str]| having(Filter { exts: v(s), ..Default::default() }).unwrap();
        let extra = |v: serde_json::Value| having(Filter { extra: v.as_object().unwrap().clone(), ..Default::default() }).unwrap();
        // folders, by parts of their names that stand side by side; a file is not in a folder of its own name
        assert_eq!(places(&["documents"]), [1, 2, 3]);
        assert_eq!(places(&["Documents/Home"]), [1, 2]);
        assert_eq!(places(&["Documents/Home/"]), [1, 2]);
        assert_eq!(places(&["home office"]), [2]);
        assert_eq!(places(&["Users/Documents"]), [0; 0]);
        assert_eq!((places(&["muller"]), places(&["my doc"]), places(&["lease"])), (vec![3], vec![3], vec![]));
        // websites
        assert_eq!((places(&["example"]), places(&["example.com"]), places(&["www.example.com/docs"])), (vec![4, 5], vec![4], vec![4]));
        assert_eq!((places(&["south", "home"]), places(&["elsewhere"])), (vec![1, 2, 6], vec![3]));
        // people: the words of a name in their order, the last may be begun
        assert_eq!((people(&["anna"]), people(&["anna r"]), people(&["Anna Rossi", "annable"])), (vec![1, 2, 3], vec![1], vec![1, 3]));
        assert_eq!((people(&["jo.annable@example.com"]), people(&["rossi ben"]), people(&["anna okafor"]), people(&["ben"])), (vec![3], vec![], vec![], vec![1, 2, 3]));
        assert_eq!((exts(&["pdf"]), exts(&["GZ"]), exts(&["tar.gz", "txt"]), exts(&["html"]), exts(&["df"])), (vec![1, 5], vec![2], vec![2, 3], vec![4], vec![]));
        assert_eq!(having(Filter { categories: v(&["boats"]), ..Default::default() }).unwrap(), [4, 5]);
        for (what, found) in [
            (serde_json::json!({"for": "ben", "size": 2.5}), true),
            (serde_json::json!({"for": ["cleo", "ana"], "new": true, "of": "south"}), true),
            (serde_json::json!({"long": "x".repeat(300)}), true),
            (serde_json::json!({"long": "x".repeat(299)}), false),
            (serde_json::json!({"for": "ben", "size": 2}), false),
            (serde_json::json!({"for": []}), false),
            (serde_json::json!({"for": "be"}), false),
            (serde_json::json!({"none": null}), false),
        ] {
            assert_eq!(extra(what.clone()), if found { vec![6] } else { vec![] }, "{what}");
        }
        // all that is said has to hold; nothing said is no filter, and neither is nothing written
        assert_eq!(having(Filter { places: v(&["documents"]), people: v(&["anna"]), exts: v(&["pdf"]), ..Default::default() }).unwrap(), [1]);
        assert_eq!((having(Filter::default()), having(Filter { places: v(&[" "]), kinds: vec![Kind::Note], ..Default::default() }), places(&["…"])), (None, None, vec![]));
        // as things are now
        l.write(std::iter::once(Ok(&[(1, None)])), |_| String::new()).unwrap();
        put(&[file(2, "/Users/anna/Elsewhere/old.txt", "Ben Okafor")]);
        assert_eq!((places(&["documents"]), exts(&["txt"]), people(&["rossi"])), (vec![3], vec![2, 3], vec![]));
    }

    #[test]
    fn names_of_several_words_are_found_where_they_stand_side_by_side() {
        let mut rng = StdRng::seed_from_u64(11);
        let words = ["an", "anna", "annabel", "ro", "rossi", "ross", "de", "la", "cruz", "ben"];
        let mut name = |most: usize| (0..rng.random_range(1..=most)).map(|_| words[(rng.random_range(0f32..1.0).powi(2) * words.len() as f32) as usize]).collect::<Vec<_>>();
        let all: Vec<Item> = (1..3000).map(|id| Item { people: vec![name(5).join(" "), name(2).join(" ")], ..item(id, Kind::Note, "Entry") }).collect();
        let d = tempfile::tempdir().unwrap();
        let (l, _) = Lexical::open(d.path()).unwrap();
        for some in [&all[..2500], &all[2500..]] {
            l.write(std::iter::once(Ok(&some.iter().map(|i| (i.id, Some((i.clone(), vec![])))).collect::<Vec<_>>())), |_| String::new()).unwrap();
        }
        for _ in 0..300 {
            let wanted = name(4);
            let (last, first) = wanted.split_last().unwrap();
            let has = |n: &String| n.split(' ').collect::<Vec<_>>().windows(wanted.len()).any(|w| w[..first.len()] == *first && w[first.len()].starts_with(last));
            let right: Vec<u32> = all.iter().filter(|i| i.people.iter().any(has)).map(|i| i.id).collect();
            let found = l.passing(&Filter { people: vec![wanted.join(" ")], ..Default::default() }, &[], None).unwrap().unwrap();
            assert_eq!(found.0.iter().collect::<Vec<_>>(), right, "{wanted:?}");
        }
    }

    #[test]
    fn counts_slips() {
        let s = |a: &str, b: &str| slips(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2);
        assert_eq!((s("lease", "laese"), s("lease", "leas"), s("lease", "release"), s("lease", "house"), s("lease", "lease")), (Some(1), Some(1), Some(2), None, None));
    }
}
