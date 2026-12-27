//! What filters go by, in a field of its own that only the first passage of an item has. Each line of it begins with a
//! letter that says what it is. People, places and categories go in word by word, each with its place, so that a part of
//! a name finds them too. Endings, and what an item was handed in with under `extra`, go in whole.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::Result;
use rayon::prelude::*;
use serde_json::Value;
use tantivy::columnar::Column;
use tantivy::fastfield::AliveBitSet;
use tantivy::postings::{Postings, TermInfo};
use tantivy::schema::IndexRecordOption;
use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use tantivy::{DocId, DocSet, InvertedIndexReader, TERMINATED};

use super::add::WINDOW;
use super::tops::STRETCH;
use crate::items::Items;
use crate::model::{Item, hash64};
use crate::query::Filter;
use crate::words::{Words, fold};

const PERSON: char = 'p';
const PLACE: char = 'l';
const CATEGORY: char = 'c';
const ENDING: char = 'e';
const GIVEN: char = 'g';
/// What is longer than this ends no name.
const LONGEST_ENDING: usize = 20;
/// And what is longer than this goes in as a number made of it.
const LONGEST_GIVEN: usize = 64;

/// The field's text for an item.
pub fn of(item: &Item) -> String {
    let mut all = String::new();
    let mut seen = HashSet::new();
    let mut line = |what: char, text: &str| {
        let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if !text.is_empty() && seen.insert((what, text.clone())) {
            all.push(what);
            all.push_str(&text);
            all.push('\n');
        }
    };
    line(PERSON, &item.author);
    item.people.iter().for_each(|p| line(PERSON, p));
    // where a page or a file is, in full; most often that says all that its place does
    let (place, whole) = match (item.ext.split_once("://"), item.ext.rfind(['/', '\\'])) {
        (Some((_, address)), _) => (item.place.as_str(), address.split(['?', '#']).next().unwrap_or("")),
        (None, Some(end)) if item.ext == item.open => (item.place.trim_start_matches('~'), &item.ext[..end]),
        _ => (item.place.as_str(), ""),
    };
    if !whole.starts_with(place) && !whole.ends_with(place) {
        line(PLACE, place);
    }
    line(PLACE, whole);
    line(CATEGORY, &item.category);
    let opened = if item.open.is_empty() { &item.ext } else { &item.open };
    for name in [if opened.contains("://") { opened.split(['?', '#']).next().unwrap_or("") } else { opened }, &item.title] {
        endings(name).for_each(|e| line(ENDING, &e));
    }
    for (name, v) in &item.extra {
        given(v).iter().for_each(|v| line(GIVEN, &pair(name, v)));
    }
    all
}

/// All that a name ends with after a point: "gz" and "tar.gz".
fn endings(name: &str) -> impl Iterator<Item = String> + '_ {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("");
    name.match_indices('.').map(|(i, _)| &name[i + 1..]).filter(|e| (1..=LONGEST_ENDING).contains(&e.len()) && !e.contains(char::is_whitespace)).map(fold)
}
/// What something under `extra` is found by: itself, or each of a list.
fn given(v: &Value) -> Vec<String> {
    let single = |v: &&Value| !v.is_array() && !v.is_object();
    match v {
        Value::Null => vec![],
        Value::String(s) => vec![s.clone()],
        Value::Bool(b) => vec![(*b as u8).to_string()],
        Value::Number(n) => vec![n.to_string()],
        Value::Array(a) => a.iter().filter(single).flat_map(given).collect(),
        Value::Object(o) => o.values().filter(single).flat_map(given).collect(),
    }
}
fn pair(name: &str, value: &str) -> String {
    let s = format!("{name}={value}");
    if s.len() > LONGEST_GIVEN || s.contains(char::is_control) { format!("#{:x}", hash64(&[name, value])) } else { s }
}

/// Marks that stand to each other as these do. The last one may be the beginning of one.
struct Way {
    marks: Vec<(u32, String)>,
    begins: bool,
}
/// What a filter asks of the marks: one way of each of these.
pub struct Wanted(Vec<Vec<Way>>);

/// The words that together stand for all of a text, with their places: a name written in one is that name, not its parts.
fn whole(words: &Words) -> impl Iterator<Item = (u32, &str)> {
    words.iter().filter(|w| !words.iter().any(|o| o.from <= w.from && o.to >= w.to && o.to - o.from > w.to - w.from)).map(|w| (w.pos, w.text)).collect::<Vec<_>>().into_iter()
}

impl Wanted {
    /// None: the filter says nothing of what stands here.
    pub fn of(f: &Filter) -> Option<Wanted> {
        let by_words = |what: char, all: &[String]| all.iter().filter(|t| !t.trim().is_empty()).map(|text| Way { marks: whole(&Words::of(text)).map(|(at, w)| (at, format!("{what}{w}"))).collect(), begins: true }).collect::<Vec<_>>();
        let by_all = |what: char, all: Vec<String>| all.into_iter().map(|t| Way { marks: vec![(0, format!("{what}{t}"))], begins: false }).collect::<Vec<_>>();
        let mut must = vec![by_words(PERSON, &f.people), by_words(PLACE, &f.places), by_words(CATEGORY, &f.categories), by_all(ENDING, f.exts.iter().map(|e| fold(e)).collect())];
        must.retain(|ways| !ways.is_empty());
        // none of none will do
        must.extend(f.extra.iter().map(|(name, wanted)| by_all(GIVEN, given(wanted).iter().map(|v| pair(name, v)).collect())));
        (!must.is_empty()).then_some(Wanted(must))
    }

    /// The items of so many passages that have what is wanted, and of each window the stretches where their passages are:
    /// a bit for each.
    pub fn find(&self, marks: &InvertedIndexReader, items: &Column<u64>, alive: Option<&AliveBitSet>, passages: u32) -> Result<(Items, Vec<u32>)> {
        /// Passages looked up at a time, in numbers of 64 bits.
        const SOME: usize = 1 << 14;
        let mut all: Option<Vec<u64>> = None;
        for ways in &self.0 {
            let mut here = vec![0; passages.div_ceil(64) as usize];
            for w in ways {
                w.find(marks, &mut here)?;
            }
            all = Some(match all {
                Some(all) => all.iter().zip(here).map(|(a, b)| a & b).collect(),
                None => here,
            });
        }
        const { assert!(WINDOW == 32 * STRETCH) };
        let places: Vec<AtomicU32> = (0..passages.div_ceil(WINDOW as u32)).map(|_| AtomicU32::new(0)).collect();
        let of = |d: DocId| {
            let item = items.first(d)?;
            // its other passages stand behind this one
            let more = (d / STRETCH as u32 + 1..passages.div_ceil(STRETCH as u32)).take_while(|s| items.first(s * STRETCH as u32) == Some(item));
            for s in std::iter::once(d / STRETCH as u32).chain(more) {
                places[s as usize / 32].fetch_or(1 << (s % 32), Ordering::Relaxed);
            }
            Some(item as u32)
        };
        let one = |(n, bits): (usize, &[u64])| {
            let docs = bits.iter().enumerate().flat_map(|(i, b)| (0..64).filter(move |bit| b >> bit & 1 == 1).map(move |bit| ((n * SOME + i) * 64) as DocId + bit));
            docs.filter(|d| alive.is_none_or(|a| a.is_alive(*d))).filter_map(of).collect::<Items>()
        };
        let found = all.unwrap_or_default().par_chunks(SOME).enumerate().map(one).reduce(Items::default, |a, b| a.or(&b));
        Ok((found, places.into_iter().map(AtomicU32::into_inner).collect()))
    }
}

impl Way {
    /// Marks the passages that have it: a bit for each.
    fn find(&self, marks: &InvertedIndexReader, found: &mut [u64]) -> Result<()> {
        let mut lists: Vec<(u32, Vec<TermInfo>)> = vec![];
        for (i, (at, mark)) in self.marks.iter().enumerate() {
            let mut here = vec![];
            if self.begins && i + 1 == self.marks.len() {
                let mut all = marks.terms().range().ge(mark).into_stream()?;
                while all.advance() && all.key().starts_with(mark.as_bytes()) {
                    here.push(all.value().clone());
                }
            } else {
                here.extend(marks.terms().get(mark)?);
            }
            if here.is_empty() {
                return Ok(());
            }
            lists.push((*at, here));
        }
        let mut note = |d: DocId| found[d as usize / 64] |= 1 << (d % 64);
        if let [(_, lists)] = &lists[..] {
            for l in lists {
                let mut blocks = marks.read_block_postings_from_terminfo(l, IndexRecordOption::Basic)?;
                while !blocks.docs().is_empty() {
                    blocks.docs().iter().for_each(|d| note(*d));
                    blocks.advance();
                }
            }
            return Ok(());
        }
        // from the rarest on: the passages, and where in them the first mark would stand
        lists.sort_by_key(|(_, l)| l.iter().map(|l| l.doc_freq as u64).sum::<u64>());
        let mut fits: Vec<(DocId, u32)> = vec![];
        let mut places = vec![];
        for (n, (at, lists)) in lists.iter().enumerate() {
            let mut stay = vec![false; fits.len()];
            for l in lists {
                let mut p = marks.read_postings_from_terminfo(l, IndexRecordOption::WithFreqsAndPositions)?;
                if n == 0 {
                    while p.doc() != TERMINATED {
                        p.positions(&mut places);
                        fits.extend(places.iter().filter_map(|x| Some((p.doc(), x.checked_sub(*at)?))));
                        p.advance();
                    }
                    continue;
                }
                let mut i = 0;
                while i < fits.len() {
                    let doc = fits[i].0;
                    let there = if p.doc() < doc { p.seek(doc) } else { p.doc() };
                    if there != doc {
                        i += fits[i..].partition_point(|f| f.0 < there);
                        continue;
                    }
                    p.positions(&mut places);
                    while i < fits.len() && fits[i].0 == doc {
                        stay[i] |= places.binary_search(&(fits[i].1 + at)).is_ok();
                        i += 1;
                    }
                }
            }
            if n == 0 {
                fits.sort_unstable();
                fits.dedup();
            } else {
                let mut stay = stay.into_iter();
                fits.retain(|_| stay.next() == Some(true));
            }
        }
        fits.iter().for_each(|f| note(f.0));
        Ok(())
    }
}

/// Cuts the field's text into its marks.
#[derive(Clone, Default)]
pub struct Cutter {
    words: Words,
    token: Token,
}
pub struct Cut<'a> {
    left: &'a str,
    /// The line that is read word by word: what it is, its next word, and where its first one stands among all.
    what: char,
    next: usize,
    from: usize,
    words: &'a mut Words,
    token: &'a mut Token,
}
/// So far apart that no two lines are taken for one.
const APART: usize = 100;

impl Tokenizer for Cutter {
    type TokenStream<'a> = Cut<'a>;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> Cut<'a> {
        self.token.reset();
        self.token.position = 0;
        self.words.read("");
        Cut { left: text, what: ' ', next: 0, from: 0, words: &mut self.words, token: &mut self.token }
    }
}
impl TokenStream for Cut<'_> {
    fn advance(&mut self) -> bool {
        self.token.text.clear();
        while self.next == self.words.len() {
            let Some((line, left)) = self.left.split_once('\n') else { return false };
            self.left = left;
            self.from = self.token.position + APART;
            let in_words = line.starts_with([PERSON, PLACE, CATEGORY]);
            self.words.read(if in_words { &line[1..] } else { "" });
            (self.what, self.next) = (line.chars().next().unwrap_or(' '), 0);
            if !in_words {
                self.token.position = self.from;
                self.token.text.push_str(line);
                return true;
            }
        }
        let w = self.words.get(self.next);
        self.next += 1;
        self.token.position = self.from + w.pos as usize;
        self.token.text.push(self.what);
        self.token.text.push_str(w.text);
        true
    }
    fn token(&self) -> &Token {
        self.token
    }
    fn token_mut(&mut self) -> &mut Token {
        self.token
    }
}
