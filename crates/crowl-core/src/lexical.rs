//! The word index: finds passages by the words in them, scored with BM25, also while a word is still being typed
//! and when it is misspelt. It only gathers candidates; `rank` puts them in order.
//!
//! One entry per passage. What is said about the whole item (its title, people, folder, kind, date) goes in with
//! every passage in a field that counts little, so "lease october" finds page 12 of the lease. Where words stand
//! in a passage is not kept (that would double the size): `rank` looks at the passage itself.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use parking_lot::Mutex;
use tantivy::collector::{Collector, SegmentCollector};
use tantivy::columnar::Column;
use tantivy::directory::MmapDirectory;
use tantivy::query::{BooleanQuery, BoostQuery, DisjunctionMaxQuery, Occur, Query as Asks, TermQuery};
use tantivy::schema::{FAST, Field, INDEXED, IndexRecordOption, Schema, TextFieldIndexing, TextOptions};
use tantivy::tokenizer::TextAnalyzer;
use tantivy::{DocId, Index, IndexReader, IndexWriter, ReloadPolicy, Score, Searcher, SegmentOrdinal, SegmentReader, TantivyDocument, Term};

use crate::model::{Chunk, Item};
use crate::query::Query;
use crate::words::CrowlTokenizer;

const TOKENS: &str = "crowl";
/// Changes when what goes into the index does: an index of another making is made again.
pub const MAKING: &str = "3";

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
}

pub struct Lexical {
    index: Index,
    reader: IndexReader,
    writer: Mutex<Option<IndexWriter>>,
    f: Fields,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LexHit {
    pub item: u32,
    pub chunk: u64,
    pub score: f32,
    /// Passages of the item that match.
    pub passages: u32,
}

/// Which items may be found, and how much each is lifted by what is known of it alone.
pub trait Lift: Send + Sync + 'static {
    /// None: left out.
    fn lift(&self, item: u32) -> Option<f32>;
}

impl Lexical {
    /// Opens the index in `dir`, a new one when there is none or it cannot be read. Says whether it is new.
    pub fn open(dir: &Path) -> Result<(Lexical, bool)> {
        let mark = dir.join("making");
        let mut new = std::fs::read_to_string(&mark).ok().as_deref() != Some(MAKING);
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
        std::fs::write(&mark, MAKING)?;
        Ok((l, new))
    }

    fn open_in(dir: &Path) -> Result<Lexical> {
        std::fs::create_dir_all(dir)?;
        let mut s = Schema::builder();
        let text = |how: IndexRecordOption, lengths: bool| TextOptions::default().set_indexing_options(TextFieldIndexing::default().set_tokenizer(TOKENS).set_index_option(how).set_fieldnorms(lengths));
        let f = Fields {
            item: s.add_u64_field("item", INDEXED | FAST),
            chunk: s.add_u64_field("chunk", FAST),
            title: s.add_text_field("title", text(IndexRecordOption::WithFreqs, true)),
            names: s.add_text_field("names", text(IndexRecordOption::WithFreqs, true)),
            about: s.add_text_field("about", text(IndexRecordOption::Basic, false)),
            body: s.add_text_field("body", text(IndexRecordOption::WithFreqs, true)),
        };
        let mut index = Index::open_or_create(MmapDirectory::open(dir)?, s.build())?;
        index.tokenizers().register(TOKENS, TextAnalyzer::from(CrowlTokenizer::default()));
        index.set_multithread_executor(std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8))?;
        let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()?;
        Ok(Lexical { index, reader, writer: Mutex::new(None), f })
    }

    pub fn passages(&self) -> u64 {
        self.reader.searcher().num_docs()
    }

    /// Writes items again (or takes them out, when there is nothing with them) and makes the change visible.
    /// `about`: what is said of an item in words, beside its title and names.
    pub fn write(&self, items: &[(u32, Option<(Item, Vec<Chunk>)>)], about: impl Fn(&Item) -> String) -> Result<()> {
        let mut w = self.writer.lock();
        if w.is_none() {
            *w = Some(self.index.writer_with_num_threads(2, 80_000_000).context("cannot write the word index")?);
        }
        let w = w.as_mut().context("no writer")?;
        for (id, there) in items {
            w.delete_term(Term::from_field_u64(self.f.item, *id as u64));
            let Some((item, chunks)) = there else { continue };
            let names = [&[item.place.as_str(), &item.author, &item.category][..], &item.people.iter().map(String::as_str).collect::<Vec<_>>(), &item.keywords.iter().map(String::as_str).collect::<Vec<_>>()].concat().join("\n");
            let about = about(item);
            let one = |chunk: Option<&Chunk>, head: bool| -> Result<()> {
                let mut d = TantivyDocument::new();
                d.add_u64(self.f.item, *id as u64);
                d.add_u64(self.f.chunk, chunk.map_or(0, |c| c.id));
                if head {
                    d.add_text(self.f.title, &item.title);
                    d.add_text(self.f.names, &names);
                    d.add_text(self.f.about, &about);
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
                w.add_document(d)?;
                Ok(())
            };
            one(chunks.first(), true)?;
            for c in chunks.iter().skip(1) {
                one(Some(c), false)?;
            }
        }
        w.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    /// Lets go of the writer's memory, when there is nothing more to write for now.
    pub fn rest(&self) {
        if let Some(w) = self.writer.lock().take() {
            let _ = w.wait_merging_threads();
        }
    }

    /// Makes one part of the many that come of writing now and then: it is smaller, and quicker to search. Not worth it
    /// for the little of a quiet day.
    pub fn tidy(&self) -> Result<()> {
        let of = |p: &tantivy::SegmentMeta| (p.id(), p.max_doc(), p.num_deleted_docs());
        let parts: Vec<_> = self.index.searchable_segment_metas()?.iter().map(of).collect();
        let (all, largest, gone) = parts.iter().fold((0, 0, 0), |(a, l, g), p| (a + p.1, l.max(p.1), g + p.2));
        if (all - largest + gone) * 10 < all || all == 0 {
            return Ok(());
        }
        let mut w = self.writer.lock();
        let mut one = match w.take() {
            Some(w) => w,
            None => self.index.writer_with_num_threads(1, 20_000_000)?,
        };
        one.merge(&parts.iter().map(|p| p.0).collect::<Vec<_>>()).wait()?;
        // the old parts can only go once no search looks at them any more
        self.reader.reload()?;
        one.garbage_collect_files().wait()?;
        Ok(one.wait_merging_threads()?)
    }

    pub fn clear(&self) -> Result<()> {
        let mut w = self.writer.lock();
        *w = None;
        let mut new: IndexWriter = self.index.writer_with_num_threads(1, 20_000_000)?;
        new.delete_all_documents()?;
        new.commit()?;
        self.reader.reload()?;
        Ok(())
    }

    /// What each typed word can stand for in this index.
    pub fn meant(&self, q: &Query) -> Vec<Meant> {
        let s = self.reader.searcher();
        let all = s.num_docs().max(1) as f32;
        let fields = [self.f.title, self.f.names, self.f.about, self.f.body];
        // how many entries have it, in the field where most do
        let count = |w: &str| fields.iter().map(|f| s.doc_freq(&Term::from_field_text(*f, w)).unwrap_or(0)).max().unwrap_or(0) as f32;
        let telling = |n: f32| (1.0 + (all - n + 0.5).max(0.5) / (n + 0.5)).ln().max(0.1);
        q.words
            .iter()
            .map(|w| {
                let itself = count(&w.stem);
                let mut m = Meant { words: vec![(w.stem.clone(), 1.0)], weight: telling(itself), guessed: false };
                let typed = w.raw.chars().count();
                if w.open && typed >= 1 {
                    let more = self.starting(&s, &w.raw, if typed == 1 { &fields[..2] } else { &fields });
                    let mut n = itself;
                    for (word, c) in more.into_iter().filter(|(x, _)| *x != w.stem).take(40) {
                        // the more of the word is typed, the surer
                        let typed_part = typed as f32 / word.chars().count().max(1) as f32;
                        m.words.push((word, 0.72 + 0.23 * typed_part));
                        n += c as f32;
                    }
                    m.weight = telling(n.min(all));
                }
                if itself == 0.0 && m.words.len() == 1 {
                    if w.parts.iter().any(|p| count(p) > 0.0) {
                        // a glued name that is written apart here
                        m.words.extend(w.parts.iter().map(|p| (p.clone(), 0.8 / w.parts.len() as f32)));
                        m.weight = telling(1.0);
                    } else if typed >= 4 && !w.raw.contains(|c: char| c.is_ascii_digit()) {
                        let near = self.near(&s, &w.stem, &[self.f.title, self.f.names, self.f.body]);
                        if !near.is_empty() {
                            m.weight = telling(near.iter().map(|n| count(&n.0)).sum());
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
    fn starting(&self, s: &Searcher, start: &str, fields: &[Field]) -> Vec<(String, u32)> {
        let mut found: HashMap<String, u32> = HashMap::new();
        let end = {
            let mut e = start.as_bytes().to_vec();
            if let Some(l) = e.last_mut() {
                *l = l.saturating_add(1);
            }
            e
        };
        for seg in s.segment_readers() {
            for f in fields {
                let Ok(inv) = seg.inverted_index(*f) else { continue };
                let Ok(mut words) = inv.terms().range().ge(start.as_bytes()).lt(&end).into_stream() else { continue };
                // enough to choose from; two letters can start very many words
                let mut left = 6000;
                while left > 0 && words.advance() {
                    left -= 1;
                    if let Ok(w) = std::str::from_utf8(words.key()) {
                        let n = words.value().doc_freq;
                        match found.get_mut(w) {
                            Some(x) => *x += n,
                            None => {
                                found.insert(w.to_string(), n);
                            }
                        }
                    }
                }
            }
        }
        let mut v: Vec<(String, u32)> = found.into_iter().collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        v.truncate(60);
        v
    }

    /// Words a slip or two away, for one that is nowhere as typed.
    fn near(&self, s: &Searcher, word: &str, fields: &[Field]) -> Vec<(String, f32)> {
        let want: Vec<char> = word.chars().collect();
        let most = if want.len() >= 8 { 2 } else { 1 };
        let mut found: HashMap<String, (usize, u32)> = HashMap::new();
        // the first letter is nearly always right
        let first = want[0].to_string();
        let mut buf: Vec<char> = vec![];
        for seg in s.segment_readers() {
            for f in fields {
                let Ok(inv) = seg.inverted_index(*f) else { continue };
                let mut end = first.as_bytes().to_vec();
                if let Some(l) = end.last_mut() {
                    *l = l.saturating_add(1);
                }
                let Ok(mut words) = inv.terms().range().ge(first.as_bytes()).lt(&end).into_stream() else { continue };
                while words.advance() {
                    let Ok(w) = std::str::from_utf8(words.key()) else { continue };
                    if w.len().abs_diff(word.len()) > most * 3 {
                        continue;
                    }
                    buf.clear();
                    buf.extend(w.chars());
                    if buf.len().abs_diff(want.len()) <= most
                        && let Some(d) = slips(&want, &buf, most)
                    {
                        found.entry(w.to_string()).or_insert((d, 0)).1 += words.value().doc_freq;
                    }
                }
            }
        }
        let mut v: Vec<(String, (usize, u32))> = found.into_iter().collect();
        v.sort_by(|a, b| a.1.0.cmp(&b.1.0).then(b.1.1.cmp(&a.1.1)));
        v.into_iter().take(6).map(|(w, (d, _))| (w, if d == 1 { 0.75 } else { 0.55 })).collect()
    }

    /// The items whose passages match best.
    pub fn find(&self, q: &Query, meant: &[Meant], most: usize, lift: Arc<dyn Lift>) -> Result<Vec<LexHit>> {
        let s = self.reader.searcher();
        let mut words: Vec<(Occur, Box<dyn Asks>)> = vec![];
        for (w, m) in q.words.iter().zip(meant) {
            if w.common {
                continue;
            }
            let mut ways: Vec<Box<dyn Asks>> = vec![];
            for (word, how) in &m.words {
                for (f, worth) in [(self.f.title, 3.0), (self.f.names, 2.0), (self.f.about, 0.7), (self.f.body, 1.0)] {
                    let t = Term::from_field_text(f, word);
                    let n = s.doc_freq(&t).unwrap_or(0);
                    if n == 0 {
                        continue;
                    }
                    // a rare word with this start is no better a match than a common one: all count as the typed one does
                    let its = (1.0 + (s.num_docs() as f32 - n as f32 + 0.5).max(0.5) / (n as f32 + 0.5)).ln().max(0.1);
                    ways.push(Box::new(BoostQuery::new(Box::new(TermQuery::new(t, IndexRecordOption::WithFreqs)), worth * how * m.weight / its)));
                }
            }
            if !ways.is_empty() {
                words.push((Occur::Should, Box::new(DisjunctionMaxQuery::with_tie_breaker(ways, 0.1))));
            }
        }
        if words.is_empty() {
            return Ok(vec![]);
        }
        let mut all: Vec<(Occur, Box<dyn Asks>)> = vec![(Occur::Must, Box::new(BooleanQuery::new(words)))];
        // every word of an exact phrase has to be there; that they stand together is checked later
        for w in q.phrases.iter().flatten() {
            let any: Vec<(Occur, Box<dyn Asks>)> = [self.f.title, self.f.names, self.f.body].iter().map(|f| (Occur::Should, Box::new(TermQuery::new(Term::from_field_text(*f, w), IndexRecordOption::Basic)) as Box<dyn Asks>)).collect();
            all.push((Occur::Must, Box::new(BooleanQuery::new(any))));
        }
        for w in &q.without {
            for f in [self.f.title, self.f.names, self.f.about, self.f.body] {
                all.push((Occur::MustNot, Box::new(TermQuery::new(Term::from_field_text(f, w), IndexRecordOption::Basic))));
            }
        }
        Ok(s.search(&BooleanQuery::new(all), &Gather { most, lift })?)
    }

    /// Items one of whose words is this exactly, for filters.
    pub fn having(&self, word: &str, most: usize, lift: Arc<dyn Lift>) -> Result<Vec<LexHit>> {
        let any: Vec<(Occur, Box<dyn Asks>)> = [self.f.title, self.f.names, self.f.about, self.f.body].iter().map(|f| (Occur::Should, Box::new(TermQuery::new(Term::from_field_text(*f, word), IndexRecordOption::Basic)) as Box<dyn Asks>)).collect();
        Ok(self.reader.searcher().search(&BooleanQuery::new(any), &Gather { most, lift })?)
    }

    /// Words that start like this, for completing what is typed.
    pub fn complete(&self, start: &str, most: usize) -> Vec<String> {
        self.starting(&self.reader.searcher(), start, &[self.f.title, self.f.names]).into_iter().take(most).map(|x| x.0).collect()
    }

    /// The words that set a text apart from the rest: many in it, few elsewhere. `own`: only those that also stand in
    /// other items, when each stands in so many titles and passages of its own.
    pub fn telling(&self, words: &HashMap<String, u32>, own: Option<&HashMap<String, u32>>, most: usize) -> Vec<String> {
        let s = self.reader.searcher();
        let all = s.num_docs().max(1) as f32;
        let having = |f: Field, w: &str| s.doc_freq(&Term::from_field_text(f, w)).unwrap_or(0) as u32;
        let mut v: Vec<(f32, &String)> = words
            .iter()
            .filter(|(w, _)| w.chars().count() > 2 && !w.contains(|c: char| c.is_ascii_digit()) && !crate::words::is_common(w))
            .filter_map(|(w, n)| {
                let c = having(self.f.body, w);
                if own.is_some_and(|own| c + having(self.f.title, w) <= own.get(w).copied().unwrap_or(0)) {
                    return None;
                }
                let c = c as f32;
                Some((*n as f32 / (*n as f32 + 1.2) * (1.0 + (all - c + 0.5).max(0.5) / (c + 0.5)).ln(), w))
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

/// Keeps the best passage of each of the best items.
struct Gather {
    most: usize,
    lift: Arc<dyn Lift>,
}
struct GatherOne {
    most: usize,
    lift: Arc<dyn Lift>,
    item: Column<u64>,
    chunk: Column<u64>,
    /// The passages of an item are mostly neighbours: the last one is at hand.
    last: Option<(u32, Option<f32>)>,
    best: HashMap<u32, LexHit>,
    floor: f32,
}

impl GatherOne {
    fn cut(&mut self, most: usize) {
        if self.best.len() > most {
            let mut s: Vec<f32> = self.best.values().map(|h| h.score).collect();
            s.select_nth_unstable_by(most - 1, |a, b| b.total_cmp(a));
            self.floor = s[most - 1];
            let floor = self.floor;
            self.best.retain(|_, h| h.score >= floor);
        }
    }
}

impl SegmentCollector for GatherOne {
    type Fruit = Vec<LexHit>;
    #[inline]
    fn collect(&mut self, doc: DocId, score: Score) {
        let item = self.item.first(doc).unwrap_or(0) as u32;
        let lift = match self.last {
            Some((i, l)) if i == item => l,
            _ => {
                let l = self.lift.lift(item);
                self.last = Some((item, l));
                l
            }
        };
        let Some(lift) = lift else { return };
        let score = score * lift;
        if let Some(h) = self.best.get_mut(&item) {
            h.passages += 1;
            if score > h.score {
                h.score = score;
                h.chunk = self.chunk.first(doc).unwrap_or(0);
            }
        } else if score > self.floor {
            self.best.insert(item, LexHit { item, chunk: self.chunk.first(doc).unwrap_or(0), score, passages: 1 });
            if self.best.len() >= self.most * 4 + 64 {
                self.cut(self.most);
            }
        }
    }
    fn harvest(mut self) -> Vec<LexHit> {
        self.cut(self.most.max(1));
        self.best.into_values().collect()
    }
}

impl Collector for Gather {
    type Fruit = Vec<LexHit>;
    type Child = GatherOne;
    fn for_segment(&self, _: SegmentOrdinal, seg: &SegmentReader) -> tantivy::Result<GatherOne> {
        Ok(GatherOne { most: self.most.max(1), lift: self.lift.clone(), item: seg.fast_fields().u64("item")?, chunk: seg.fast_fields().u64("chunk")?, last: None, best: HashMap::new(), floor: f32::MIN })
    }
    fn requires_scoring(&self) -> bool {
        true
    }
    fn merge_fruits(&self, all: Vec<Vec<LexHit>>) -> tantivy::Result<Vec<LexHit>> {
        let mut best: HashMap<u32, LexHit> = HashMap::new();
        for h in all.into_iter().flatten() {
            best.entry(h.item)
                .and_modify(|b| {
                    let passages = b.passages + h.passages;
                    if h.score > b.score {
                        *b = h;
                    }
                    b.passages = passages;
                })
                .or_insert(h);
        }
        let mut v: Vec<LexHit> = best.into_values().collect();
        v.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.item.cmp(&a.item)));
        v.truncate(self.most);
        Ok(v)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::Kind;
    use crate::query;

    struct All;
    impl Lift for All {
        fn lift(&self, _: u32) -> Option<f32> {
            Some(1.0)
        }
    }

    pub fn item(id: u32, kind: Kind, title: &str) -> Item {
        Item { id, source: "files".into(), ext: format!("/{title}"), kind, title: title.into(), open: String::new(), place: String::new(), author: String::new(), people: vec![], created: None, modified: None, added: 0, mime: String::new(), size: 0, uses: 0, used: None, opens: 0, opened: None, starred: false, pinned: false, category: String::new(), keywords: vec![], summary: String::new(), extra: Default::default(), hash: 0 }
    }
    fn chunks(item: u32, texts: &[&str]) -> Vec<Chunk> {
        texts.iter().enumerate().map(|(i, t)| Chunk { id: item as u64 * 100 + i as u64, item, ord: i as u32, text: t.to_string(), place: String::new(), media: None, page: false }).collect()
    }
    fn some() -> (tempfile::TempDir, Lexical) {
        let d = tempfile::tempdir().unwrap();
        let (l, new) = Lexical::open(d.path()).unwrap();
        assert!(new);
        let mut a = item(1, Kind::Document, "Lease_Rua_da_Prata.pdf");
        a.people = vec!["Maria Santos".into()];
        let all = vec![
            (1, Some((a, chunks(1, &["Between the landlord and the tenant.", "The rent is due on the first of each month.", "Notice of two months ends the lease."])))),
            (2, Some((item(2, Kind::Note, "Kitchen tiles"), chunks(2, &["Azulejos Prata: 51 hand-painted tiles, 2337 euros."])))),
            (3, Some((item(3, Kind::App, "Slack"), vec![]))),
            (4, Some((item(4, Kind::Code, "get_user_name.rs"), chunks(4, &["fn get_user_name(id: u64) -> String"])))),
        ];
        l.write(&all, |i| i.kind.label().to_string()).unwrap();
        (d, l)
    }
    fn ids(l: &Lexical, s: &str) -> Vec<u32> {
        let q = query::read(s, &[], true, &jiff::Zoned::now());
        l.find(&q, &l.meant(&q), 10, Arc::new(All)).unwrap().iter().map(|h| h.item).collect()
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
        // a page is found by its own word together with one of the title
        let q = query::read("lease tenant ", &[], true, &jiff::Zoned::now());
        let h = l.find(&q, &l.meant(&q), 10, Arc::new(All)).unwrap();
        assert_eq!((h[0].item, h[0].passages), (1, 3));
    }

    #[test]
    fn writes_again_and_takes_out() {
        let (d, l) = some();
        l.write(&[(2, None), (3, Some((item(3, Kind::App, "Signal"), vec![])))], |_| String::new()).unwrap();
        assert!(ids(&l, "azulejos ").is_empty() && ids(&l, "slack ").is_empty());
        assert_eq!(ids(&l, "sig"), [3]);
        // one part is made of all, with nothing of what is gone, and it can be written to again
        assert!(l.index.searchable_segment_metas().unwrap().len() > 1);
        l.tidy().unwrap();
        let parts = l.index.searchable_segment_metas().unwrap();
        assert!(parts.len() == 1 && parts[0].num_deleted_docs() == 0 && l.passages() == 5);
        assert!(ids(&l, "sig") == [3] && ids(&l, "azulejos ").is_empty());
        l.write(&[(5, Some((item(5, Kind::App, "Telegram"), vec![])))], |_| String::new()).unwrap();
        assert_eq!(ids(&l, "tele"), [5]);
        l.write(&[(5, None)], |_| String::new()).unwrap();
        l.rest();
        drop(l);
        let (l, new) = Lexical::open(d.path()).unwrap();
        assert!(!new && l.passages() == 5);
        drop(l);
        // damaged: made again rather than failing
        std::fs::write(d.path().join("meta.json"), "{").unwrap();
        let (l, new) = Lexical::open(d.path()).unwrap();
        assert!(new && l.passages() == 0);
    }

    #[test]
    fn counts_slips() {
        let s = |a: &str, b: &str| slips(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), 2);
        assert_eq!((s("lease", "laese"), s("lease", "leas"), s("lease", "release"), s("lease", "house"), s("lease", "lease")), (Some(1), Some(1), Some(2), None, None));
    }
}
