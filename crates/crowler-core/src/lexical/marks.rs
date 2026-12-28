//! What filters go by, in a field of its own that only the first passage of an item has. Each line of it begins with a
//! letter that says what it is. People, places and categories go in word by word, each with its place, so that a part of
//! a name finds them too. All else goes in whole: endings, the folders an item is in, what it was handed in with under
//! `extra`, and what is known of every item (`facts`), which is asked of the marks where only few have it.

use std::collections::HashSet;

use anyhow::Result;
use rayon::prelude::*;
use serde_json::Value;
use tantivy::columnar::Column;
use tantivy::fastfield::AliveBitSet;
use tantivy::postings::{BlockSegmentPostings, Postings, TermInfo};
use tantivy::schema::IndexRecordOption;
use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use tantivy::{DocId, DocSet, InvertedIndexReader};

use super::folders::mark;
use crate::collections::{folder, folders, is_folder};
use crate::facts::day;
use crate::items::Items;
use crate::model::{Item, Kind, hash64};
use crate::query::Filter;
use crate::words::{Words, fold};

const PERSON: char = 'p';
const PLACE: char = 'l';
const CATEGORY: char = 'c';
const ENDING: char = 'e';
const GIVEN: char = 'g';
/// Each folder that a file is in, from the outermost on, by its whole path; and the beginnings of a page's address.
pub const FOLDER: char = 'o';
const KIND: char = 'k';
const SOURCE: char = 's';
/// So many days, or a single one.
const SPAN: char = 'm';
const DAY: char = 'd';
const DAYS: i32 = 32;
/// Starred or pinned; and there is a picture of it.
const KEPT: char = 'f';
const LOOKS: char = 'i';
/// What is longer than this ends no name.
const LONGEST_ENDING: usize = 20;
/// And what is longer than this goes in as a number made of it.
const LONGEST_GIVEN: usize = 64;

/// The field's text for an item. `looks`: there is a picture of it.
pub fn of(item: &Item, looks: bool) -> String {
    let mut all = String::new();
    let mut seen = HashSet::new();
    let mut line = |what: char, text: &str| {
        let text = in_one_line(text);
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
    // (nobody looks for a program by its folder)
    if item.kind != Kind::App {
        folders(opened).for_each(|f| line(FOLDER, f));
    }
    for (name, v) in &item.extra {
        given(v).iter().for_each(|v| line(GIVEN, &pair(name, v)));
    }
    line(KIND, item.kind.id());
    line(SOURCE, &item.source);
    let day = counted(day(item.date()));
    line(DAY, &of_day(day));
    line(SPAN, &of_day(day / DAYS));
    for (what, is) in [(KEPT, item.starred || item.pinned), (LOOKS, looks)] {
        line(what, if is { "1" } else { "" });
    }
    all
}

pub fn in_one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}
/// Days counted from so long ago that there are none before, and written so that they are in order.
fn counted(day: i32) -> i32 {
    day + (1 << 22)
}
fn of_day(n: i32) -> String {
    format!("{n:06x}")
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

/// Marks that stand to each other as these do.
#[derive(Debug)]
struct Way {
    marks: Vec<(u32, String)>,
    last: Last,
}
/// What the last mark of a way stands for: itself, all that begin so, or all from there up to another.
#[derive(Debug)]
enum Last {
    Itself,
    Begun,
    Upto(String),
}
impl Way {
    fn whole(mark: String) -> Way {
        Way { marks: vec![(0, mark)], last: Last::Itself }
    }
}
/// What a filter asks of the marks: one way of each of these.
#[derive(Debug)]
pub struct Wanted(Vec<Vec<Way>>);
/// The kinds that may be found, a bit for each, and the names of the sources. None: all.
pub struct Known {
    pub kinds: u32,
    pub sources: Option<Vec<String>>,
}

/// The words that together stand for all of a text, with their places: a name written in one is that name, not its parts.
fn whole(words: &Words) -> impl Iterator<Item = (u32, &str)> {
    words.iter().filter(|w| !words.iter().any(|o| o.from <= w.from && o.to >= w.to && o.to - o.from > w.to - w.from)).map(|w| (w.pos, w.text)).collect::<Vec<_>>().into_iter()
}

impl Wanted {
    /// What only the marks tell, of a filter and of the folders that are looked in. `is_there`: something is in this folder.
    pub fn of(f: &Filter, within: &[String], is_there: impl Fn(&str) -> bool) -> Wanted {
        let by_words = |what: char, all: &[&String]| all.iter().filter(|t| !t.trim().is_empty()).map(|text| Way { marks: whole(&Words::of(text)).map(|(at, w)| (at, format!("{what}{w}"))).collect(), last: Last::Begun }).collect::<Vec<_>>();
        let by_all = |what: char, all: Vec<String>| all.into_iter().map(|t| Way::whole(format!("{what}{t}"))).collect::<Vec<_>>();
        let mut must = vec![by_words(PERSON, &f.people.iter().collect::<Vec<_>>()), by_words(CATEGORY, &f.categories.iter().collect::<Vec<_>>()), by_all(ENDING, f.exts.iter().map(|e| fold(e)).collect())];
        // a folder that is named by its whole path is just that one, and not also others that have the same words in theirs
        let (whole, begun): (Vec<_>, Vec<_>) = f.places.iter().partition(|p| is_folder(p) && is_there(&folder(p)));
        let mut places = by_words(PLACE, &begun);
        places.extend(whole.iter().map(|p| Way::whole(mark(&folder(p)))));
        must.push(places);
        must.push(within.iter().map(|f| Way::whole(mark(f))).collect());
        must.retain(|ways| !ways.is_empty());
        // none of none will do
        must.extend(f.extra.iter().map(|(name, wanted)| by_all(GIVEN, given(wanted).iter().map(|v| pair(name, v)).collect())));
        Wanted(must)
    }
    /// What a filter asks of what is known of every item. Of a date the marks tell only the day.
    pub fn known(f: &Filter, k: &Known) -> Wanted {
        let mut must = vec![];
        if k.kinds != u32::MAX {
            must.push(Kind::ALL.iter().filter(|x| k.kinds >> **x as u8 & 1 == 1).map(|x| Way::whole(format!("{KIND}{}", x.id()))).collect());
        }
        must.extend(k.sources.iter().map(|s| s.iter().map(|s| Way::whole(format!("{SOURCE}{}", in_one_line(s)))).collect()));
        if f.after.is_some() || f.before.is_some() {
            must.push(days(f.after.map_or(0, |a| counted(day(a))), f.before.map_or(1 << 23, |b| counted(day(b)) + 1)));
        }
        must.extend([(KEPT, f.pinned), (LOOKS, f.looks)].iter().filter(|x| x.1).map(|(what, _)| vec![Way::whole(format!("{what}1"))]));
        Wanted(must)
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Takes on of the other what no more than so many passages have, in all these parts together.
    pub fn and_few(&mut self, other: Wanted, parts: &[&InvertedIndexReader], most: u64) -> Result<()> {
        for ways in other.0 {
            let mut having = 0;
            for w in &ways {
                for p in parts {
                    having += w.lists(p)?.iter().flatten().flat_map(|x| &x.1).map(|l| l.doc_freq as u64).sum::<u64>();
                }
            }
            if having <= most {
                self.0.push(ways);
            }
        }
        Ok(())
    }

    /// The items of so many passages that have what is wanted, and which of the passages are theirs.
    pub fn find(&self, marks: &InvertedIndexReader, items: &Column<u64>, alive: Option<&AliveBitSet>, passages: u32) -> Result<(Items, Items)> {
        let mut first: Option<Items> = None;
        for ways in &self.0 {
            let mut here = Named { few: vec![], bits: vec![], passages };
            for w in ways {
                w.find(marks, &mut here)?;
            }
            let here = here.all();
            first = Some(match first {
                Some(f) => f.and(&here),
                None => here,
            });
        }
        let first = first.unwrap_or_default();
        let one = |zones: &[usize]| {
            let (mut of, mut there) = (vec![], vec![]);
            for d in zones.iter().flat_map(|z| first.each(*z)).filter(|d| alive.is_none_or(|a| a.is_alive(*d))) {
                if let Some(item) = items.first(d) {
                    of.push(item as u32);
                    there.extend(d..behind(items, d, item, passages));
                }
            }
            (of.into_iter().collect::<Items>(), there.into_iter().collect::<Items>())
        };
        let zones: Vec<usize> = first.zones().filter(|z| first.some_in(*z)).collect();
        Ok(zones.par_chunks(1024).map(one).reduce(Default::default, |a, b| (a.0.or(&b.0), a.1.or(&b.1))))
    }
}
/// The marks of the days from one up to another: of all their spans, and of each day of those that are not in it whole.
fn days(from: i32, to: i32) -> Vec<Way> {
    let (first, last) = ((from + DAYS - 1) / DAYS, to / DAYS);
    let some = if first < last { vec![(DAY, from, first * DAYS), (SPAN, first, last), (DAY, last * DAYS, to)] } else { vec![(DAY, from, to)] };
    some.into_iter().filter(|(_, from, to)| from < to).map(|(what, from, to)| Way { marks: vec![(0, format!("{what}{}", of_day(from)))], last: Last::Upto(format!("{what}{}", of_day(to))) }).collect()
}
/// The first passage behind those of an item, which stand side by side from `first` on.
fn behind(items: &Column<u64>, first: DocId, item: u64, passages: u32) -> DocId {
    let is = |d: DocId| d < passages && items.first(d) == Some(item);
    // most have one or a few, and some very many
    let (mut last, mut step) = (first, 1);
    while is(last + step) {
        last += step;
        step *= 2;
    }
    while step > 1 {
        step /= 2;
        if is(last + step) {
            last += step;
        }
    }
    last + 1
}

/// Passages that lists name: one by one while they are few, then a bit for each that there is.
struct Named {
    few: Vec<DocId>,
    bits: Vec<u64>,
    passages: u32,
}
impl Named {
    fn add(&mut self, these: &[DocId]) {
        self.few.extend_from_slice(these);
        if self.bits.is_empty() && self.few.len() > self.passages as usize / 32 {
            self.bits = vec![0; self.passages.div_ceil(64) as usize];
        }
        if !self.bits.is_empty() {
            self.few.drain(..).for_each(|d| self.bits[d as usize / 64] |= 1 << (d % 64));
        }
    }
    fn all(self) -> Items {
        if self.bits.is_empty() { self.few.into_iter().collect() } else { Items::of_bits(&self.bits) }
    }
}

/// How many of these come before the first for which `is` no longer holds. Soon seen where they are few.
fn passed<T>(all: &[T], is: impl Fn(&T) -> bool) -> usize {
    let (mut from, mut step) = (0, 1);
    while all.get(from + step - 1).is_some_and(&is) {
        from += step;
        step *= 2;
    }
    from + all[from..all.len().min(from + step - 1)].partition_point(is)
}
/// Adds those of these passages that a list names too.
fn both(docs: &[DocId], mut list: BlockSegmentPostings, to: &mut Vec<DocId>) {
    let mut i = 0;
    while i < docs.len() {
        let at = list.seek(docs[i]);
        let here = &list.docs()[at.min(list.block_len())..];
        let Some(last) = here.last() else { return };
        // a few are looked for one by one. For many both are gone through, without a guess which of them goes on
        let many = passed(&docs[i..], |d| d <= last);
        let (until, mut j) = (i + if many < 8 { 1 } else { many }, 0);
        while i < until {
            let (a, b) = (docs[i], here[j]);
            if a == b {
                to.push(a);
            }
            i += (a <= b) as usize;
            j += (b <= a) as usize;
        }
    }
}

impl Way {
    /// Where the lists of its marks are, with the place of each. None: one of them is nowhere.
    fn lists(&self, marks: &InvertedIndexReader) -> Result<Option<Vec<(u32, Vec<TermInfo>)>>> {
        let mut lists = vec![];
        for (i, (at, mark)) in self.marks.iter().enumerate() {
            let mut here = vec![];
            let from = || marks.terms().range().ge(mark);
            match &self.last {
                Last::Begun if i + 1 == self.marks.len() => {
                    let mut all = from().into_stream()?;
                    while all.advance() && all.key().starts_with(mark.as_bytes()) {
                        here.push(all.value().clone());
                    }
                }
                Last::Upto(to) => {
                    let mut all = from().lt(to).into_stream()?;
                    while all.advance() {
                        here.push(all.value().clone());
                    }
                }
                _ => here.extend(marks.terms().get(mark)?),
            }
            if here.is_empty() {
                return Ok(None);
            }
            lists.push((*at, here));
        }
        Ok(Some(lists))
    }
    /// Names the passages that have it.
    fn find(&self, marks: &InvertedIndexReader, named: &mut Named) -> Result<()> {
        let Some(mut lists) = self.lists(marks)? else { return Ok(()) };
        if let [(_, lists)] = &lists[..] {
            for l in lists {
                let mut blocks = marks.read_block_postings_from_terminfo(l, IndexRecordOption::Basic)?;
                while !blocks.docs().is_empty() {
                    named.add(blocks.docs());
                    blocks.advance();
                }
            }
            return Ok(());
        }
        // the passages that have all of the marks, from the rarest on: that is quickly seen. Where the marks stand takes
        // longer to read, and is only asked of these
        lists.sort_by_key(|(_, l)| l.iter().map(|l| l.doc_freq as u64).sum::<u64>());
        let mut docs: Option<Vec<DocId>> = None;
        for (_, lists) in &lists {
            let mut here = vec![];
            for l in lists {
                let mut blocks = marks.read_block_postings_from_terminfo(l, IndexRecordOption::Basic)?;
                match &docs {
                    Some(docs) => both(docs, blocks, &mut here),
                    None => {
                        while !blocks.docs().is_empty() {
                            here.extend_from_slice(blocks.docs());
                            blocks.advance();
                        }
                    }
                }
            }
            if lists.len() > 1 {
                here.sort_unstable();
                here.dedup();
            }
            docs = Some(here);
        }
        let docs = docs.unwrap_or_default();
        // where in them the first mark would stand
        let mut fits: Vec<(DocId, u32)> = vec![];
        let mut places = vec![];
        for (n, (at, lists)) in lists.iter().enumerate() {
            let mut stay = vec![false; fits.len()];
            for l in lists {
                let mut p = marks.read_postings_from_terminfo(l, IndexRecordOption::WithFreqsAndPositions)?;
                let (mut i, mut f) = (0, 0);
                while let Some(doc) = docs.get(i).copied() {
                    let there = if p.doc() < doc { p.seek(doc) } else { p.doc() };
                    if there != doc {
                        i += passed(&docs[i..], |d| *d < there);
                        continue;
                    }
                    i += 1;
                    p.positions(&mut places);
                    if n == 0 {
                        fits.extend(places.iter().filter_map(|x| Some((doc, x.checked_sub(*at)?))));
                        continue;
                    }
                    f += passed(&fits[f..], |x| x.0 < doc);
                    while fits.get(f).is_some_and(|x| x.0 == doc) {
                        stay[f] |= places.binary_search(&(fits[f].1 + at)).is_ok();
                        f += 1;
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
        named.add(&fits.iter().map(|f| f.0).collect::<Vec<_>>());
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
    /// Where the last word stands.
    last: usize,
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
        Cut { left: text, what: ' ', next: 0, from: 0, last: 0, words: &mut self.words, token: &mut self.token }
    }
}
impl TokenStream for Cut<'_> {
    fn advance(&mut self) -> bool {
        self.token.text.clear();
        while self.next == self.words.len() {
            let Some((line, left)) = self.left.split_once('\n') else { return false };
            self.left = left;
            self.from = self.last + APART;
            let in_words = line.starts_with([PERSON, PLACE, CATEGORY]);
            self.words.read(if in_words { &line[1..] } else { "" });
            (self.what, self.next) = (line.chars().next().unwrap_or(' '), 0);
            if !in_words {
                // where it stands is never asked: with the same place for all, that takes no room
                self.token.position = 0;
                self.token.text.push_str(line);
                return true;
            }
        }
        let w = self.words.get(self.next);
        self.next += 1;
        self.last = self.from + w.pos as usize;
        self.token.position = self.last;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Millis;

    #[test]
    fn days_are_told_by_their_spans() {
        // whether one of these ways has what an item of this day is marked with
        let has = |ways: &[Way], day: i32| {
            let marks = [format!("{DAY}{}", of_day(day)), format!("{SPAN}{}", of_day(day / DAYS))];
            ways.iter().map(|w| { let Last::Upto(to) = &w.last else { panic!() }; marks.iter().filter(|m| **m >= w.marks[0].1 && *m < to).count() }).sum::<usize>()
        };
        let first = counted(-40);
        for from in first..first + 70 {
            for to in from - 2..from + 110 {
                let ways = days(from, to);
                assert!(ways.len() <= 3 && (from - 40..to + 40).all(|d| has(&ways, d) == (d >= from && d < to) as usize), "{from} {to}");
            }
        }
        // from the first there may be, and up to the last
        assert!(has(&days(0, first), first - 1) == 1 && has(&days(0, 1 << 23), counted(day(Millis::MIN))) == 1 && has(&days(first, 1 << 23), counted(day(Millis::MAX))) == 1);
    }
}
