//! What the lists of the word index say, added up. There is a list for each word and field: the passages that have it. All
//! passages are gone through window by window. What the lists say of those in one is added up in place, which takes a few
//! steps of the processor for each entry, and only what can still be among the best is looked at closer.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::Result;
use parking_lot::Mutex;
use rayon::prelude::*;
use tantivy::columnar::Column;
use tantivy::directory::OwnedBytes;
use tantivy::fastfield::AliveBitSet;
use tantivy::fieldnorm::FieldNormReader;
use tantivy::postings::{BlockSegmentPostings, TermInfo};
use tantivy::schema::{Field, IndexRecordOption};
use tantivy::{DocId, InvertedIndexReader, Searcher, TERMINATED, Term};

use super::Lift;
use super::marks::Wanted;
use crate::best::{Hit, Top};
use crate::facts::ZONE;
use crate::items::Items;
use crate::query::Filter;

/// The fields that count: name, people and places, all that is said about an item, text.
pub const FIELDS: usize = 4;
/// Passages added up together: so few that all of it stays in the quickest memory.
const WINDOW: usize = 4096;
/// With so many entries to add up, several threads share the work, each taking so many passages at a time.
const MUCH: u64 = 400_000;
/// So many words are looked up in a part or in several before another thread helps.
const LOOKED_UP: usize = 256;
const SHARE: u32 = 1 << 20;
/// What a word met in one more field counts, beside the field where it counts most.
const BESIDE: f32 = 0.1;
/// As BM25 has them: how soon more of the same word stops to count, and how much a long text takes from it.
const SOON: f32 = 1.2;
const LONG: f32 = 0.75;

/// The word index as it is now.
pub struct Ready {
    pub searcher: Searcher,
    parts: Vec<Part>,
    /// By field and by the code of a length: what the length takes from a word.
    lengths: [[f32; 256]; FIELDS],
    /// What the last filters let through, the latest one last.
    passing: Mutex<Vec<(String, Arc<Items>)>>,
    fields: [Field; FIELDS],
    /// Where the lists of the last words are.
    lists: Mutex<HashMap<(usize, String), Lists>>,
}
/// Where the list of a word in a field is, in each part.
type Lists = Arc<[Option<TermInfo>]>;
/// So many filters are kept, while what they let through takes no more memory than this.
const KEPT: (usize, usize) = (8, 32 << 20);
/// And so many words, each in all parts.
const WORDS: usize = 20_000;
struct Part {
    fields: [Arc<InvertedIndexReader>; FIELDS],
    marks: Arc<InvertedIndexReader>,
    /// The code of each passage's length. A field without counts each word the same.
    lengths: [Option<OwnedBytes>; FIELDS],
    items: Column<u64>,
    chunks: Column<u64>,
    passages: u32,
    /// Those that are not taken out. None: all.
    alive: Option<AliveBitSet>,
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
    pub fn new(searcher: Searcher, fields: [Field; FIELDS], marks: Field) -> Result<Ready> {
        let mut parts = vec![];
        let (mut words, mut passages) = ([0u64; FIELDS], 0u64);
        for s in searcher.segment_readers() {
            let of = |i: usize| s.inverted_index(fields[i]);
            let all = [of(0)?, of(1)?, of(2)?, of(3)?];
            words.iter_mut().zip(&all).for_each(|(n, f)| *n += f.total_num_tokens());
            passages += s.max_doc() as u64;
            let file = s.fieldnorms_readers().get_inner_file();
            let of = |i: usize| file.open_read(fields[i]).map(|f| f.read_bytes()).transpose();
            parts.push(Part { fields: all, marks: s.inverted_index(marks)?, lengths: [of(0)?, of(1)?, of(2)?, of(3)?], items: s.fast_fields().u64("item")?, chunks: s.fast_fields().u64("chunk")?, passages: s.max_doc(), alive: s.alive_bitset().cloned() });
        }
        let lengths = words.map(|n| {
            let usual = n as f32 / passages.max(1) as f32;
            std::array::from_fn(|code| SOON * (1.0 - LONG + LONG * FieldNormReader::id_to_fieldnorm(code as u8) as f32 / usual.max(1e-3)))
        });
        Ok(Ready { searcher, parts, lengths, passing: Mutex::default(), fields, lists: Mutex::default() })
    }

    /// The items that pass what a filter asks of the marks. None: it asks nothing of them.
    pub fn passing(&self, f: &Filter) -> Result<Option<Arc<Items>>> {
        let Some(wanted) = Wanted::of(f) else { return Ok(None) };
        let named = format!("{:?}", (&f.people, &f.places, &f.categories, &f.exts, &f.extra));
        if let Some((_, items)) = self.passing.lock().iter().find(|k| k.0 == named) {
            return Ok(Some(items.clone()));
        }
        let items = Arc::new(self.parts.par_iter().map(|p| wanted.find(&p.marks, &p.items, p.alive.as_ref(), p.passages)).try_reduce(Items::default, |a, b| Ok(a.or(&b)))?);
        let mut kept = self.passing.lock();
        kept.push((named, items.clone()));
        while kept.len() > 1 && (kept.len() > KEPT.0 || kept.iter().map(|k| k.1.room()).sum::<usize>() > KEPT.1) {
            kept.remove(0);
        }
        Ok(Some(items))
    }

    /// Passages, those taken out too, which the lists still name.
    fn passages(&self) -> u64 {
        self.parts.iter().map(|p| p.passages as u64).sum()
    }
    /// The passages of each part, and its words by field.
    pub fn parts(&self) -> impl Iterator<Item = (u32, &[Arc<InvertedIndexReader>; FIELDS])> {
        self.parts.iter().map(|p| (p.passages, &p.fields))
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
    /// How many passages have a word in a field.
    pub fn having(&self, field: usize, word: &str) -> u64 {
        self.lists(field, word).map_or(0, |l| l.iter().flatten().map(|l| l.doc_freq as u64).sum())
    }

    /// The best passage of each of the `most` best items.
    pub fn best(&self, asked: &Asked, most: usize, lift: &dyn Lift) -> Result<Vec<Hit>> {
        // where the lists are, in the order of `ways`
        let ways: Vec<&Way> = asked.words.iter().chain(&asked.must).flatten().chain(&asked.without).collect();
        let lists: Vec<Lists> = ways.par_iter().with_min_len((LOOKED_UP / self.parts.len().max(1)).max(1)).map(|w| self.lists(w.field, &w.word)).collect::<Result<_>>()?;
        let entries = |i: usize| lists[i].iter().flatten().map(|l| l.doc_freq as u64).sum::<u64>();
        // a word that is nearly everywhere says nothing
        let all = self.passages();
        let worth: Vec<f32> = ways.iter().enumerate().map(|(i, w)| w.worth * (SOON + 1.0) * (rarity(all, entries(i)) / 0.1).min(1.0)).collect();

        let much = (0..ways.len()).map(entries).sum::<u64>() > MUCH;
        let shares: Vec<(usize, u32)> = self.parts.iter().enumerate().flat_map(|(i, p)| (0..p.passages).step_by(if much { SHARE as usize } else { usize::MAX }).map(move |from| (i, from))).collect();
        let floor = AtomicU32::new(0);
        let highest = lift.highest();
        let one = |(part, from): (usize, u32)| -> Result<Top> {
            let p = &self.parts[part];
            let to = if much { from.saturating_add(SHARE).min(p.passages) } else { p.passages };
            let mut n = 0;
            let mut open = |w: &Way| -> Result<Option<List>> {
                n += 1;
                let Some(l) = &lists[n - 1][part] else { return Ok(None) };
                let blocks = p.fields[w.field].read_block_postings_from_terminfo(l, IndexRecordOption::WithFreqs)?;
                Ok(Some(List::new(blocks, p.lengths[w.field].as_ref(), &self.lengths[w.field], worth[n - 1], from)))
            };
            let mut words: Vec<Word> = vec![];
            for w in &asked.words {
                let mut fields: [Vec<List>; FIELDS] = Default::default();
                for way in w {
                    fields[way.field].extend(open(way)?);
                }
                words.push(Word { fields: fields.into_iter().filter(|f| !f.is_empty()).collect() });
            }
            let must = asked.must.iter().map(|w| w.iter().filter_map(|way| open(way).transpose()).collect()).collect::<Result<Vec<Vec<List>>>>()?;
            let without = asked.without.iter().filter_map(|way| open(way).transpose()).collect::<Result<Vec<List>>>()?;
            let mut look = Look { part, p, lift, highest, best: Top::new(most.max(1)), floor: &floor, last: (u32::MAX, None), zone: (usize::MAX, None) };
            words.retain(|w| !w.fields.is_empty());
            if must.iter().all(|m| !m.is_empty()) {
                add_up(words, must, without, from, to, &mut look);
            }
            Ok(look.best)
        };
        let best = if much && shares.len() > 1 { shares.into_par_iter().map(one).try_reduce(|| Top::new(most.max(1)), |a, b| Ok(a.join(b)))? } else { shares.into_iter().map(one).try_fold(Top::new(most.max(1)), |a, b| b.map(|b| a.join(b)))? };
        Ok(best.done().into_iter().map(|h| Hit { chunk: self.parts[(h.chunk >> 32) as usize].chunks.first(h.chunk as u32).unwrap_or(0), ..h }).collect())
    }
}

/// How much a word says that so many of all passages have.
pub fn rarity(all: u64, having: u64) -> f32 {
    let (all, having) = (all as f32, having as f32);
    (1.0 + (all - having + 0.5).max(0.5) / (having + 0.5)).ln()
}

/// A list, read from where one stands.
struct List<'a> {
    blocks: BlockSegmentPostings,
    /// The next entry: where it is in its block, and its passage.
    at: usize,
    next: DocId,
    lengths: Option<(&'a [u8], &'a [f32; 256])>,
    worth: f32,
}

impl<'a> List<'a> {
    fn new(blocks: BlockSegmentPostings, lengths: Option<&'a OwnedBytes>, takes: &'a [f32; 256], worth: f32, from: DocId) -> List<'a> {
        // where lengths are not kept, each counts as one word
        let (lengths, worth) = match lengths {
            Some(l) => (Some((l.as_slice(), takes)), worth),
            None => (None, worth / (1.0 + takes[1])),
        };
        let mut l = List { blocks, at: 0, next: 0, lengths, worth };
        l.next = l.blocks.docs().first().copied().unwrap_or(TERMINATED);
        l.go_to(from);
        l
    }
    /// Goes on to the first entry that is not before this passage.
    fn go_to(&mut self, doc: DocId) {
        if self.next < doc {
            self.at = self.blocks.seek(doc);
            self.next = self.blocks.docs().get(self.at).copied().unwrap_or(TERMINATED);
        }
    }
    /// Tells of each entry from `from` up to `to`: how far from `from` its passage is, and what it counts.
    #[inline(always)]
    fn each(&mut self, from: DocId, to: DocId, mut tell: impl FnMut(usize, f32)) {
        self.go_to(from);
        while self.next < to {
            let docs = self.blocks.docs();
            let until = if docs[docs.len() - 1] < to { docs.len() } else { self.at + docs[self.at..].partition_point(|d| *d < to) };
            let here = &docs[self.at..until];
            match self.lengths {
                Some((codes, takes)) => {
                    for (d, times) in here.iter().zip(&self.blocks.freqs()[self.at..until]) {
                        let times = *times as f32;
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

/// The lists of a word, by field.
struct Word<'a> {
    fields: Vec<Vec<List<'a>>>,
}
impl Word<'_> {
    fn next(&self) -> DocId {
        self.fields.iter().flatten().map(|l| l.next).min().unwrap_or(TERMINATED)
    }
}

/// Some of the passages in a window: a bit for each.
type Marks = [u64; WINDOW / 64];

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
    fn add(&mut self, w: &mut Word, from: DocId, to: DocId) {
        let Sums { all, word, field, met } = self;
        let mut here = w.fields.iter_mut().flatten().filter(|l| l.next < to);
        let (Some(first), more) = (here.next(), here.next().is_some()) else { return };
        if !more {
            return first.each(from, to, |i, x| {
                all[i] += x;
                met.push(i as u16);
            });
        }
        let begun = met.len();
        for forms in &mut w.fields {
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

/// Goes through the passages from `from` up to `to`.
fn add_up(mut words: Vec<Word>, mut must: Vec<Vec<List>>, mut without: Vec<List>, from: DocId, to: DocId, look: &mut Look) {
    let mut sums = Sums { all: Box::new([0.0; WINDOW]), word: Box::new([0.0; WINDOW]), field: Box::new([0.0; WINDOW]), met: Vec::with_capacity(WINDOW * 2) };
    let mut at = from;
    loop {
        // windows without an entry are passed over; so are those without one of the words that have to be there
        let first = words.iter().map(Word::next).min().unwrap_or(TERMINATED);
        let needed = must.iter().map(|m| m.iter().map(|l| l.next).min().unwrap_or(TERMINATED)).max().unwrap_or(0);
        at = at.max(first).max(needed);
        if at >= to {
            return;
        }
        let end = at.saturating_add(WINDOW as u32).min(to);
        let mut only: Option<Marks> = None;
        for m in &mut must {
            let here = mark(m, at, end);
            only = Some(only.map_or(here, |o| std::array::from_fn(|i| o[i] & here[i])));
        }
        if only.is_some_and(|o| o.iter().all(|x| *x == 0)) {
            at = end;
            continue;
        }
        if !without.is_empty() {
            let not = mark(&mut without, at, end);
            only = Some(only.map_or(not.map(|x| !x), |o| std::array::from_fn(|i| o[i] & !not[i])));
        }
        words.iter_mut().for_each(|w| sums.add(w, at, end));
        look.at(at, &mut sums, only.as_ref());
        at = end;
    }
}

/// Looks closer at the passages with the highest sums.
struct Look<'a> {
    part: usize,
    p: &'a Part,
    lift: &'a dyn Lift,
    /// No item at all is lifted more.
    highest: f32,
    best: Top,
    /// What others who go through other passages found to be the least that counts.
    floor: &'a AtomicU32,
    /// The passages of an item are neighbours, and so are items: what was asked last is at hand.
    last: (u32, Option<f32>),
    zone: (usize, Option<f32>),
}

impl Look<'_> {
    fn at(&mut self, from: DocId, sums: &mut Sums, only: Option<&Marks>) {
        self.best.floor = self.best.floor.max(f32::from_bits(self.floor.load(Ordering::Relaxed)));
        for i in sums.met.drain(..) {
            let i = i as usize;
            let sum = std::mem::take(&mut sums.all[i]);
            if sum * self.highest > self.best.floor && sum > 0.0 && only.is_none_or(|o| o[i / 64] >> (i % 64) & 1 == 1) {
                self.closer(from + i as u32, sum);
            }
        }
        if self.best.floor > 0.0 {
            // what is above 0 is ordered as its bits are
            self.floor.fetch_max(self.best.floor.to_bits(), Ordering::Relaxed);
        }
    }
    fn closer(&mut self, doc: DocId, sum: f32) {
        if self.p.alive.as_ref().is_some_and(|a| !a.is_alive(doc)) {
            return;
        }
        let item = self.p.items.first(doc).unwrap_or(0) as u32;
        if self.last.0 != item {
            let zone = item as usize / ZONE;
            if self.zone.0 != zone {
                self.zone = (zone, self.lift.most(zone));
            }
            if self.zone.1.is_none_or(|most| sum * most <= self.best.floor) {
                return;
            }
            self.last = (item, self.lift.lift(item));
        }
        if let Some(lift) = self.last.1 {
            self.best.see(Hit { chunk: (self.part as u64) << 32 | doc as u64, item, score: sum * lift });
        }
    }
}
