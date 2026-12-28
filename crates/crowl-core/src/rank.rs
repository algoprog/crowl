//! Puts what was found in order.
//!
//! How well something fits the question comes first: the same words (where they stand, how many of them, how close
//! together) and the same meaning. Then comes what is known of it: how often and how lately it was used, how new
//! it is, where it comes from, what was picked before for these words. That lifts or lowers by a limited amount,
//! so a favourite never hides a clearly better answer. Every weight is a setting.

use std::borrow::Cow;
use std::collections::HashMap;

use serde::Serialize;

use crate::config::Ranking;
use crate::lexical::Meant;
use crate::md;
use crate::model::{Item, Kind, Millis};
use crate::query::{HintKind, Query, is_of};
use crate::facts::{Brief, OPENED, OPENING, PINNED, STARRED, UNDATED, USED, Zone};
use crate::vectors::Spread;
use crate::words::Words;

const DAY: f32 = 86_400_000.0;

/// The ranking settings, ready to use for some time.
pub struct Lifts {
    r: Ranking,
    now: Millis,
    sources: Vec<f32>,
    kinds: Vec<f32>,
    half_life: Vec<f32>,
    /// The most of those sources that share a bit in what is told of many items together.
    shared: [f32; 32],
}

/// A weight of 0 to 2 as a lift: 1 changes nothing.
fn as_lift(w: f32) -> f32 {
    w.clamp(0.03, 4.0).ln() * 0.7
}

impl Lifts {
    /// `sources`: the ids of the sources, by their number.
    pub fn new(r: &Ranking, sources: &[(u16, String)], now: Millis) -> Lifts {
        let mut by = vec![0.0; sources.iter().map(|s| s.0 as usize + 1).max().unwrap_or(0)];
        for (n, id) in sources {
            // "browser:chrome" also goes by "browser"
            let w = r.sources.get(id).or_else(|| r.sources.get(id.split(':').next().unwrap_or(id)));
            by[*n as usize] = w.map_or(0.0, |w| as_lift(*w));
        }
        // a source that came since then counts as usual
        let mut shared = [0f32; 32];
        by.iter().enumerate().for_each(|(n, l)| shared[n & 31] = shared[n & 31].max(*l));
        let other = r.half_life_days.get("other").copied().unwrap_or(180.0);
        Lifts {
            now,
            shared,
            sources: by,
            kinds: Kind::ALL.iter().map(|k| r.kinds.get(k.id()).or_else(|| r.kinds.get(k.group().id())).map_or(0.0, |w| as_lift(*w))).collect(),
            half_life: Kind::ALL.iter().map(|k| r.half_life_days.get(k.id()).copied().unwrap_or(other).max(0.1)).collect(),
            r: r.clone(),
        }
    }

    /// What an item is lifted by whatever is asked, as a power of e.
    pub fn standing(&self, b: &Brief) -> f32 {
        let mut s = self.r.fresh * 0.24 * newness((self.now - b.date()).abs(), self.half_life.get(b.kind as usize).copied().unwrap_or(180.0));
        if b.uses > 0 || b.opens > 0 {
            s += self.r.used * 0.32 * much(use_of(b, self.now));
        }
        if b.flags & PINNED != 0 {
            s += self.r.pinned * 0.4;
        }
        if b.flags & STARRED != 0 {
            s += self.r.pinned * 0.12;
        }
        s + self.sources.get(b.src as usize).copied().unwrap_or(0.0) + self.kinds.get(b.kind as usize).copied().unwrap_or(0.0)
    }

    /// No item of this zone is lifted more.
    pub fn most(&self, z: &Zone) -> f32 {
        let of_kinds = |all: &[f32], other: f32| (0..32).filter(|k| z.kinds >> k & 1 == 1).map(|k| all.get(k).copied().unwrap_or(other)).fold(f32::MIN, f32::max);
        let age = if z.newest() <= self.now { self.now - z.newest() } else { (z.oldest() - self.now).max(0) };
        // a weight below 0 lifts none
        [
            self.r.fresh * 0.24 * newness(age, of_kinds(&self.half_life, 180.0)),
            self.r.used * 0.32 * much(z.uses(self.now)),
            if z.flags & PINNED != 0 { self.r.pinned * 0.4 } else { 0.0 },
            if z.flags & STARRED != 0 { self.r.pinned * 0.12 } else { 0.0 },
        ]
        .iter()
        .map(|l| l.max(0.0))
        .sum::<f32>()
            + (0..32).filter(|s| z.sources >> s & 1 == 1).map(|s| self.shared[s]).fold(f32::MIN, f32::max)
            + of_kinds(&self.kinds, 0.0)
    }
}

/// 1 for what is of now, whether it is past or to come, and half of it after so many days.
fn newness(age: Millis, half_life: f32) -> f32 {
    halved(age as f32 / DAY / half_life)
}
/// 1 halved so many times, right to about 6 places. It is asked for many thousands of items in each search, for which
/// `powf` takes too long.
#[inline]
fn halved(times: f32) -> f32 {
    let whole = times.ceil().min(120.0);
    let more = (whole - times).max(0.0);
    // 2 to the power of `more`, 0 to 1
    let part = 1.0 + more * (0.693_153_1 + more * (0.240_153_6 + more * (0.055_826_32 + more * (0.008_989_34 + more * 0.001_877_577))));
    part * f32::from_bits((127 - whole as u32) << 23)
}
/// How often something was used, where each time fades.
fn use_of(b: &Brief, now: Millis) -> f32 {
    let fade = |at: Millis, days: f32| if at == 0 { UNDATED } else { newness((now - at).max(0), days) };
    b.uses as f32 * fade(b.used(), USED) + OPENING * b.opens as f32 * fade(b.opened(), OPENED)
}
/// How much that is, 0 to about 1: often counts less and less.
fn much(uses: f32) -> f32 {
    ((1.0 + uses).ln() / 61f32.ln()).min(1.2)
}

/// Why something is where it is, for people.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "why", rename_all = "lowercase")]
pub enum Why {
    /// Words of the question in its name.
    Title,
    /// In its text, with the words found there.
    Text { words: Vec<String> },
    /// In what a language model said of it, with the words found there.
    Told { words: Vec<String> },
    /// The question's word was read as this one.
    Guess { word: String },
    Meaning { how: f32 },
    /// The picture itself looks like what was asked.
    Looks { how: f32 },
    Used { times: u32, last: Option<Millis> },
    New { at: Millis },
    Picked { times: u32 },
    Pinned,
    Starred,
    /// It fits a remark in the question: "last summer", "photos".
    Fits { what: String },
    Source,
}

/// How the words of a question stand in one item.
#[derive(Clone, Debug, Default)]
pub struct Fit {
    /// 0 to 1.
    pub score: f32,
    /// The part of the question's words that is there, by their weight.
    pub covered: f32,
    pub in_title: bool,
    pub in_text: Vec<String>,
    pub in_told: Vec<String>,
    /// An exact phrase that was asked for is missing.
    pub lacks_phrase: bool,
}

/// Up to so many telling words, a question's words can all be expected in one place.
const SHORT: f32 = 8.0;

/// The question's words, ready to be looked up while reading a text.
pub struct Lookup<'a> {
    q: &'a Query,
    meant: &'a [Meant],
    by: HashMap<&'a str, Vec<(usize, f32)>>,
    /// For each first byte, the lengths looked for: they rule out most words of a text at once.
    may: [u32; 256],
    total: f32,
    /// 1 for a short question. The longer it is, the less of it can be expected in one passage.
    long: f32,
}

impl<'a> Lookup<'a> {
    pub fn new(q: &'a Query, meant: &'a [Meant]) -> Lookup<'a> {
        let (mut by, mut may): (HashMap<&str, Vec<(usize, f32)>>, _) = (HashMap::new(), [0; 256]);
        for (i, m) in meant.iter().enumerate() {
            for (w, how) in &m.words {
                by.entry(w).or_default().push((i, *how));
                may[w.bytes().next().unwrap_or(0) as usize] |= 1 << w.len().min(31);
            }
        }
        let telling = q.words.iter().filter(|w| !w.common).count() as f32;
        Lookup { q, meant, by, may, total: meant.iter().map(|m| m.weight).sum::<f32>().max(1e-6), long: (telling / SHORT).max(1.0).sqrt() }
    }

    /// How good it is that this part of the question's words is there. A few of forty say as much as most of eight.
    fn worth(&self, part: f32) -> f32 {
        1.0 - (1.0 - part.min(1.0)).powf(self.long)
    }

    /// Which words of the question (by number) this word of a text answers, and how well.
    pub fn hits(&self, word: &str) -> &[(usize, f32)] {
        if self.may[word.bytes().next().unwrap_or(0) as usize] >> word.len().min(31) & 1 == 0 {
            return &[];
        }
        self.by.get(word).map_or(&[], Vec::as_slice)
    }

    /// `fits`: for each hint, whether the item fits it.
    pub fn fit(&self, item: &Item, about: &str, text: &str, fits: &[bool]) -> Fit {
        let n = self.meant.len();
        let mut best = vec![0f32; n];
        let mut fit = Fit::default();
        let mut raise = |i: usize, s: f32| best[i] = best[i].max(s);
        let note = |list: &mut Vec<String>, w: &str, i: usize| if list.len() < 4 && !self.q.words[i].common && !list.iter().any(|x| x == w) { list.push(w.to_string()) };

        // the name, without a file's ending when there is more to it
        let name = Words::of(&item.title);
        let ending = item.title.rsplit_once('.').filter(|(a, e)| !a.is_empty() && e.len() <= 5 && !e.contains(' ')).map(|(a, _)| a.len());
        // places in the name, and those where a word of the question stands: each counts once, and they come in order
        let (mut of_name, mut in_name) = ((0, u32::MAX), (0, u32::MAX));
        let count = |n: &mut (u32, u32), pos| if n.1 != pos { *n = (n.0 + 1, pos) };
        for w in name.iter() {
            let counts = ending.is_none_or(|e| w.from < e);
            if counts {
                count(&mut of_name, w.pos);
            }
            for (i, how) in self.hits(w.text) {
                raise(*i, *how);
                fit.in_title = true;
                if counts {
                    count(&mut in_name, w.pos);
                }
            }
        }
        // exact phrases still missing: they may stand in the name, in what is said of it, or in its text
        let mut lacks: Vec<&Vec<String>> = self.q.phrases.iter().filter(|p| !holds(&name, p)).collect();
        let mut body = Words::default();
        for (s, much) in [&item.place, &item.author, &item.category].into_iter().chain(&item.people).chain(&item.keywords).map(|s| (s.as_str(), 0.82)).chain([(about, 0.55)]) {
            body.read(s);
            for w in body.iter() {
                for (i, how) in self.hits(w.text) {
                    raise(*i, much * how);
                }
            }
            lacks.retain(|p| !holds(&body, p));
        }
        body.read(&item.summary);
        for w in body.iter() {
            for (i, how) in self.hits(w.text) {
                raise(*i, 0.62 * how);
                note(&mut fit.in_told, w.text, *i);
            }
        }
        lacks.retain(|p| !holds(&body, p));

        // the text: how often each word is there, and how close together they stand
        body.read(text);
        let mut times = vec![(0u32, 0f32); n];
        let mut at: Vec<(u32, usize)> = vec![];
        for w in body.iter() {
            for (i, how) in self.hits(w.text) {
                times[*i].0 += 1;
                times[*i].1 = times[*i].1.max(*how);
                if !self.q.words[*i].common {
                    at.push((w.pos, *i));
                }
                note(&mut fit.in_text, w.text, *i);
            }
        }
        for (i, (t, how)) in times.iter().enumerate() {
            if *t > 0 {
                raise(i, how * (0.5 + 0.3 * *t as f32 / (*t as f32 + 1.5)));
            }
        }
        // a remark that holds is as good as its words
        for (i, w) in self.q.words.iter().enumerate() {
            if w.hint.is_some_and(|h| fits.get(h).copied().unwrap_or(false)) {
                raise(i, 0.8);
            }
        }

        let sum: f32 = best.iter().zip(self.meant).map(|(b, m)| b * m.weight).sum();
        fit.covered = best.iter().zip(self.meant).filter(|(b, _)| **b > 0.0).map(|(_, m)| m.weight).sum::<f32>() / self.total;
        if sum > 0.0 {
            let there = self.worth(fit.covered);
            let mut s = 0.78 * self.worth(sum / self.total) * (0.4 + 0.6 * there * there);
            s += 0.1 * closeness(&at) * there;
            if of_name.0 > 0 {
                s += 0.22 * in_name.0 as f32 / of_name.0 as f32 * there;
            }
            fit.score = s.min(1.0);
        }
        fit.lacks_phrase = lacks.iter().any(|p| !holds(&body, p));
        fit
    }

    /// The part of a text to show, cut into pieces: every second one, from the second, is a match.
    pub fn show(&self, text: &str, most: usize) -> Vec<String> {
        let words = Words::of(text);
        let hits: Vec<(usize, usize, usize)> = {
            let mut v: Vec<(usize, usize, usize)> = vec![];
            for w in words.iter() {
                if let Some((i, _)) = self.hits(w.text).iter().find(|(i, _)| !self.q.words[*i].common) {
                    // the parts of a glued name lie inside it
                    match v.last_mut() {
                        Some(l) if w.from < l.1 => l.1 = l.1.max(w.to),
                        _ => v.push((w.from, w.to, *i)),
                    }
                }
            }
            v
        };
        // the stretch with the most of the question's words in it, near its start
        let (mut from, mut best) = (0, 0f32);
        for (k, h) in hits.iter().enumerate() {
            let mut seen = std::collections::HashSet::new();
            let mut s = 0.0;
            for g in hits[k..].iter().take_while(|g| g.1 <= h.0 + most * 4 / 5) {
                s += if seen.insert(g.2) { self.meant[g.2].weight } else { 0.05 };
            }
            if s > best + 0.001 {
                (from, best) = (h.0, s);
            }
        }
        // start a little before, at the start of a sentence or a word
        let mut start = 0;
        if from > most / 4 {
            start = floor(text, from - most / 4);
            let before = &text[start..from];
            start += match before.rfind(['\n', '.', '!', '?', ':']).filter(|i| before.len() - i > 8) {
                Some(i) => i + 1,
                None => before.find(char::is_whitespace).map_or(0, |i| i + 1),
            };
        }
        let end = floor(text, (start + most).min(text.len()));
        let end = if end < text.len() { text[start..end].rfind(char::is_whitespace).map_or(end, |i| start + i) } else { end };
        let mut out = vec![];
        let mut at = start;
        for (a, b, _) in hits.iter().filter(|h| h.0 >= start && h.1 <= end) {
            out.push(text[at..*a].to_string());
            out.push(text[*a..*b].to_string());
            at = *b;
        }
        out.push(text[at..end].to_string());
        let first = out[0].trim_start().to_string();
        out[0] = if start > 0 { format!("… {first}") } else { first };
        if end < text.trim_end().len()
            && let Some(l) = out.last_mut()
        {
            *l = format!("{} …", l.trim_end());
        }
        out.iter_mut().for_each(|s| *s = in_one_line(s));
        out
    }
}

/// Line breaks say nothing in one line of a list.
pub fn in_one_line(s: &str) -> String {
    s.replace("\n\n", " · ").replace('\n', " ")
}

/// A text without the signs Markdown puts before its lines (hashes, the dots and boxes of a list), each such line a
/// part of its own.
pub fn plain(text: &str) -> Cow<'_, str> {
    fn bare(line: &str) -> Option<Cow<'_, str>> {
        let l = line.trim_start();
        let head = l.trim_start_matches('#');
        if head.len() < l.len() {
            return head.strip_prefix(' ').map(|h| h.trim().into());
        }
        if md::is_rule(l) || md::fence(l).is_some() {
            return Some("".into());
        }
        if md::is_row(l) {
            return Some(md::cells(l).into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>().join(", ").into());
        }
        let l = ["- ", "* ", "+ ", "> "].iter().find_map(|s| l.strip_prefix(s))?.trim_start();
        Some(["[ ] ", "[x] ", "[X] "].iter().find_map(|s| l.strip_prefix(s)).unwrap_or(l).trim().into())
    }
    if text.lines().all(|l| bare(l).is_none()) {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 32);
    let part = |out: &mut String| {
        while !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
    };
    for l in text.lines() {
        match bare(l) {
            Some(b) => {
                part(&mut out);
                out.push_str(&b);
                part(&mut out);
            }
            None if l.trim().is_empty() => part(&mut out),
            None => {
                out.push_str(l);
                out.push('\n');
            }
        }
    }
    out.truncate(out.trim_end().len());
    out.into()
}

/// The largest place at or before `i` where a text can be cut.
fn floor(s: &str, mut i: usize) -> usize {
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Whether these words follow each other in a text.
fn holds(text: &Words, phrase: &[String]) -> bool {
    let first: Vec<u32> = text.iter().filter(|w| w.text == phrase[0]).map(|w| w.pos).collect();
    if first.is_empty() {
        return false;
    }
    let all: std::collections::HashSet<(u32, &str)> = text.iter().map(|w| (w.pos, w.text)).collect();
    first.iter().any(|p| phrase.iter().enumerate().all(|(i, w)| all.contains(&(p + i as u32, w.as_str()))))
}

/// 1 when all the matched words stand side by side, less the wider they are spread.
fn closeness(at: &[(u32, usize)]) -> f32 {
    let mut count = vec![0u32; at.iter().map(|a| a.1 + 1).max().unwrap_or(0)];
    at.iter().for_each(|a| count[a.1] = 1);
    let kinds: u32 = count.iter().sum();
    if kinds < 2 {
        return 0.0;
    }
    count.fill(0);
    let (mut left, mut best, mut there) = (0, u32::MAX, 0);
    for right in at {
        there += (count[right.1] == 0) as u32;
        count[right.1] += 1;
        while there == kinds {
            best = best.min(right.0 - at[left].0);
            count[at[left].1] -= 1;
            there -= (count[at[left].1] == 0) as u32;
            left += 1;
        }
    }
    (kinds - 1) as f32 / best.max(kinds - 1) as f32
}

/// How sure a likeness is, 0 to 1. Models differ in what "alike" is, and so do text and pictures: what counts is
/// how far something stands out from everything else, and that among many something always stands out a little.
pub fn sure(score: f32, s: &Spread) -> f32 {
    // with few things kept there is little to stand out from: lean on what is usual
    let n = s.others as f32;
    let (mean, deviation) = ((s.mean * n + 0.15 * 40.0) / (n + 40.0), ((s.deviation * n + 0.08 * 40.0) / (n + 40.0)).max(1e-3));
    let z = (score - mean) / deviation;
    let by_chance = (2.0 * (s.count as f32).max(8.0).ln()).sqrt();
    1.0 / (1.0 + (-1.3 * (z - by_chance - 0.9)).exp())
}

/// Whether an item fits each remark of the question.
pub fn fits(q: &Query, item: &Item) -> Vec<bool> {
    q.hints
        .iter()
        .map(|h| match &h.what {
            HintKind::Time(from, to) => [Some(item.date()), item.created, item.modified, Some(item.added)].into_iter().flatten().any(|d| d >= *from && d < *to),
            HintKind::Kinds(k, ending) => match ending {
                Some(e) => item.open.to_lowercase().ends_with(&format!(".{e}")),
                None => k.contains(&item.kind),
            },
            HintKind::Source(s) => is_of(&item.source, s),
        })
        .collect()
}

/// How words and meaning count together. Either can carry a result; both together are better than one.
pub fn together(r: &Ranking, q: &Query, words: f32, meaning: f32) -> f32 {
    let typed = q.words.iter().map(|w| w.raw.chars().count()).sum::<usize>();
    let (a, b) = if q.asks { (0.8, 0.92) } else if typed < 4 { (0.95, 0.3) } else { (0.92, 0.8) };
    1.0 - (1.0 - (a * r.words).min(0.99) * words) * (1.0 - (b * r.meaning).min(0.99) * meaning)
}

/// What was picked before for these words (or for the start of them), by item: 0 to 1, and how often.
pub fn picked(words: &str, picks: &[(String, u32, u32, Millis)], now: Millis) -> HashMap<u32, (f32, u32)> {
    let mut by: HashMap<u32, (f32, u32)> = HashMap::new();
    for (w, item, n, at) in picks {
        let same = words.len().min(w.len()) as f32 / words.len().max(w.len()).max(1) as f32;
        let fade = 0.5f32.powf((now - at).max(0) as f32 / DAY / 90.0);
        let e = by.entry(*item).or_default();
        e.0 = (e.0 + (*n as f32 / 2.0).min(1.0) * fade * (0.5 + 0.5 * same)).min(1.0);
        e.1 += n;
    }
    by
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query;

    fn meant(q: &Query) -> Vec<Meant> {
        q.words.iter().map(|w| Meant { words: vec![(w.stem.clone(), 1.0)], weight: if w.common { 0.2 } else { 1.0 }, guessed: false }).collect()
    }
    fn ask(s: &str) -> Query {
        query::read(s, &Default::default(), false, &jiff::Zoned::now())
    }
    fn item(title: &str) -> Item {
        Item { id: 1, source: "files".into(), ext: String::new(), kind: Kind::Document, title: title.into(), open: String::new(), place: "~/Documents/Home".into(), author: "Maria Santos".into(), people: vec![], created: None, modified: None, added: 0, mime: String::new(), size: 0, uses: 0, used: None, opens: 0, opened: None, starred: false, pinned: false, category: String::new(), keywords: vec![], summary: String::new(), extra: Default::default(), hash: 0, set: 0 }
    }

    #[test]
    fn better_fits_score_higher() {
        let q = ask("tile quote");
        let m = meant(&q);
        let l = Lookup::new(&q, &m);
        let s = |title: &str, text: &str| l.fit(&item(title), "document", text, &[]).score;
        let order = [
            s("Tile quote.pdf", ""),
            s("Azulejos tile quote November.pdf", ""),
            s("Azulejos.pdf", "Here is the tile quote you asked for."),
            s("Azulejos.pdf", "A quote for cutting. We also sell every kind of floor and wall tile."),
            s("Azulejos.pdf", "Every kind of tile."),
            s("Azulejos.pdf", "Nothing of it."),
        ];
        assert!(order.windows(2).all(|w| w[0] > w[1]), "{order:?}");
        assert!(order[0] > 0.95 && order[5] == 0.0);
        let f = l.fit(&item("x"), "", "the quote", &[]);
        assert!((f.covered - 0.5).abs() < 0.01 && f.in_text == ["quote"] && !f.in_title);
        assert!(Lookup::new(&ask("santos"), &meant(&ask("santos"))).fit(&item("x"), "", "", &[]).score > 0.6);
        // what a language model said of it counts as much as its own text
        let told = Item { summary: "The tile quote that Maria sent".into(), ..item("x") };
        assert!((l.fit(&told, "", "", &[]).score - l.fit(&item("x"), "", "one tile, one quote", &[]).score).abs() < 0.11);
    }

    #[test]
    fn a_long_question_is_not_expected_whole() {
        let many = |n: usize| (0..n).map(|i| format!("{}ord", (b'a' + (i % 26) as u8) as char).repeat(1 + i / 26)).collect::<Vec<_>>();
        let score = |asked: usize, there: usize| {
            let (words, q) = (many(asked), ask(&many(asked).join(" ")));
            Lookup::new(&q, &meant(&q)).fit(&item("x"), "", &words[..there].join(" and then a lot of other things "), &[]).score
        };
        // a quarter of a long one is a find, a quarter of a short one is not much of one
        assert!(score(40, 10) > 2.0 * score(8, 2), "{} {}", score(40, 10), score(8, 2));
        // the more of it is there, the better, up to all of it
        let more: Vec<f32> = [4, 10, 20, 39, 40].iter().map(|n| score(40, *n)).collect();
        assert!(more.windows(2).all(|w| w[0] < w[1]) && more[4] <= 1.0, "{more:?}");
        // up to eight words nothing is made easier
        assert!(score(8, 4) < score(4, 4) && (score(8, 4) - score(4, 2)).abs() < 0.02);
    }

    #[test]
    fn phrases_have_to_stand_together() {
        let q = ask("\"tile quote\"");
        let m = meant(&q);
        let l = Lookup::new(&q, &m);
        assert!(!l.fit(&item("x"), "", "the Tile Quote, again", &[]).lacks_phrase);
        assert!(l.fit(&item("x"), "", "quote for a tile", &[]).lacks_phrase);
        assert!(!l.fit(&item("tile_quote.pdf"), "", "", &[]).lacks_phrase);
        assert!(!l.fit(&Item { summary: "Maria's tile quote".into(), ..item("x") }, "", "", &[]).lacks_phrase);
        assert!(l.fit(&Item { summary: "A tile".into(), keywords: vec!["quote".into()], ..item("x") }, "", "", &[]).lacks_phrase);
    }

    #[test]
    fn shows_the_part_that_matters() {
        let q = ask("two months notice");
        let m = meant(&q);
        let l = Lookup::new(&q, &m);
        let text = format!("{} The tenant may end the lease with two months' notice in writing. {}", "The landlord keeps the building in good order. ".repeat(20), "Other rules follow here. ".repeat(20));
        let s = l.show(&text, 160);
        let marked: Vec<&String> = s.iter().skip(1).step_by(2).collect();
        assert_eq!(marked, ["two", "months", "notice"].iter().collect::<Vec<_>>().iter().map(|x| **x).collect::<Vec<&str>>());
        let whole = s.concat();
        assert!(whole.starts_with("… The tenant may end") && whole.ends_with('…') && whole.len() < 200, "{whole}");
        // nothing marked: the start
        assert_eq!(l.show("Short text.", 160), ["Short text."]);
        // cut between characters, never inside one
        let _ = l.show(&"ααα βββ γγγ two ".repeat(50), 41);
    }

    #[test]
    fn signs_of_markdown_are_not_shown() {
        assert_eq!(in_one_line(&plain("# Kitchen plan\n\n- [x] Ask Marta\n- [ ] Order *80* tiles\n\nIt costs 1,220 euros.\nIn all.")), "Kitchen plan · Ask Marta · Order *80* tiles · It costs 1,220 euros. In all.");
        assert!(matches!(plain("#ferry-app is a channel\n-5 degrees"), Cow::Borrowed(_)));
        assert_eq!(in_one_line(&plain("Our ships:\n| Ship | Metres |\n| --- | --- |\n| Alcyone | 31 |\n| Belle Poule | |\n\n```sh\nmake fast\n```")), "Our ships: · Ship, Metres · Alcyone, 31 · Belle Poule · make fast");
    }

    #[test]
    fn standing_out_counts_more_than_the_score() {
        let s = Spread { count: 10_000, others: 10_000, mean: 0.17, deviation: 0.08 };
        assert!(sure(0.17, &s) < 0.01 && sure(0.45, &s) < 0.3 && sure(0.70, &s) > 0.8);
        let pictures = Spread { count: 10_000, others: 10_000, mean: 0.05, deviation: 0.03 };
        assert!(sure(0.25, &pictures) > 0.7 && sure(0.25, &s) < 0.05);
    }

    #[test]
    fn halving_is_quick_and_right() {
        for i in 0..4000 {
            let t = i as f32 * 0.03;
            assert!((halved(t) / 0.5f32.powf(t) - 1.0).abs() < 2e-6, "{t}");
        }
        assert!(halved(0.0) == 1.0 && halved(1e9) < 1e-30);
    }

    #[test]
    fn use_and_newness_lift_within_limits() {
        let now = crate::model::now();
        let l = Lifts::new(&Ranking::default(), &[(1, "files".into()), (2, "slack".into())], now);
        let day = 86_400_000;
        let b = |uses, used, date| Brief::new(Kind::Document, 1, 0, date, uses, used, 0, 0);
        let (old, new, used) = (l.standing(&b(0, 0, now - 900 * day)), l.standing(&b(0, 0, now)), l.standing(&b(40, now - day, now - 900 * day)));
        assert!(old < new && old < used && used < 0.5 && new < 0.3);
        let mut r = Ranking::default();
        r.sources.insert("slack".into(), 0.0);
        r.kinds.insert("document".into(), 2.0);
        let l = Lifts::new(&r, &[(1, "files".into()), (2, "slack".into())], now);
        assert!(l.standing(&b(0, 0, 0)) > 0.4);
        assert!(l.standing(&Brief::new(Kind::Message, 2, 0, now, 0, 0, 0, 0)) < -1.0);
    }

    #[test]
    fn picks_are_remembered_for_the_start_of_the_words() {
        let now = 100 * 86_400_000;
        let p = picked("tile q", &[("tile quote".into(), 7, 3, now), ("tile".into(), 8, 1, now - 86_400_000 * 90)], now);
        assert!(p[&7].0 > 0.7 && p[&8].0 < 0.3 && p[&7].1 == 3);
    }
}
