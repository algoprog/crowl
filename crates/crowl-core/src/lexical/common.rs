//! The words that most passages have, for what is still being typed: a few letters are the beginning of very many words,
//! and those worth a try are the common ones. They are kept in a file beside the index, which is made again when much was
//! added since.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result};
use tantivy::termdict::TermMerger;

use super::add::{FIELDS, Ready};

/// A field with fewer words needs no list: all that begin with something are soon gone through.
const FEW: usize = if cfg!(test) { 300 } else { 20_000 };
/// Words kept of each field.
const MOST: usize = if cfg!(test) { 100 } else { 20_000 };
/// The largest parts tell for the others.
const PARTS: usize = 8;

/// The common words of a field in their order, each with how many passages have it.
#[derive(Default)]
struct Words {
    all: String,
    ends: Vec<u32>,
    having: Vec<u32>,
}
impl Words {
    fn get(&self, i: usize) -> &str {
        &self.all[if i == 0 { 0 } else { self.ends[i - 1] as usize }..self.ends[i] as usize]
    }
    fn push(&mut self, word: &str, having: u32) {
        self.all.push_str(word);
        self.ends.push(self.all.len() as u32);
        self.having.push(having);
    }
    /// The first that is not before this one.
    fn first(&self, word: &str) -> usize {
        let (mut from, mut to) = (0, self.ends.len());
        while from < to {
            let mid = (from + to) / 2;
            if self.get(mid) < word { from = mid + 1 } else { to = mid }
        }
        from
    }
}

#[derive(Default)]
pub struct Common {
    /// How many there were when it was made.
    passages: u64,
    fields: [Words; FIELDS],
}

impl Common {
    /// None: there is none, or it cannot be read.
    pub fn read(file: &Path) -> Option<Common> {
        let all = std::fs::read_to_string(file).ok()?;
        let mut lines = all.lines();
        let mut c = Common { passages: lines.next()?.parse().ok()?, ..Default::default() };
        for f in &mut c.fields {
            for _ in 0..lines.next()?.parse::<usize>().ok()? {
                let (having, word) = lines.next()?.split_once(' ')?;
                f.push(word, having.parse().ok()?);
            }
        }
        Some(c)
    }
    fn write(&self, file: &Path) -> Result<()> {
        let mut all = format!("{}\n", self.passages);
        for f in &self.fields {
            writeln!(all, "{}", f.ends.len())?;
            for i in 0..f.ends.len() {
                writeln!(all, "{} {}", f.having[i], f.get(i))?;
            }
        }
        let new = file.with_extension("new");
        std::fs::write(&new, all)?;
        std::fs::rename(new, file).context("the list of common words cannot be kept")
    }

    /// Makes the list when there is none and one is needed, or when a fifth came in since.
    pub fn make(was: Option<&Common>, ready: &Ready, file: &Path) -> Result<Option<Common>> {
        let mut parts: Vec<_> = ready.parts().iter().collect();
        let passages = parts.iter().map(|p| p.passages as u64).sum();
        if was.is_some_and(|c| c.passages.abs_diff(passages) * 5 < c.passages) || (0..FIELDS).all(|f| parts.iter().map(|p| p.fields[f].terms().num_terms()).sum::<usize>() <= FEW) {
            return Ok(None);
        }
        parts.sort_by_key(|p| Reverse(p.passages));
        parts.truncate(PARTS);
        let seen: u64 = parts.iter().map(|p| p.passages as u64).sum();
        let mut c = Common { passages, ..Default::default() };
        for (n, to) in c.fields.iter_mut().enumerate() {
            let mut most: BinaryHeap<Reverse<(u32, String)>> = BinaryHeap::new();
            let mut words = TermMerger::new(parts.iter().map(|p| p.fields[n].terms().stream()).collect::<std::io::Result<_>>()?);
            while words.advance() {
                let having: u64 = words.current_segment_ords_and_term_infos().map(|t| t.1.doc_freq as u64).sum();
                let having = (having as u128 * passages as u128 / seen.max(1) as u128).min(u32::MAX as u128) as u32;
                if (most.len() < MOST || most.peek().is_some_and(|least| having > least.0.0))
                    && let Ok(w) = std::str::from_utf8(words.key())
                {
                    most.push(Reverse((having, w.to_string())));
                    if most.len() > MOST {
                        most.pop();
                    }
                }
            }
            let mut most: Vec<(String, u32)> = most.into_iter().map(|m| (m.0.1, m.0.0)).collect();
            most.sort_unstable();
            most.iter().for_each(|(w, having)| to.push(w, *having));
        }
        c.write(file)?;
        Ok(Some(c))
    }

    /// The common words of a field that begin like this, with how many passages have each.
    pub fn starting<'a>(&'a self, field: usize, start: &'a str) -> impl Iterator<Item = (&'a str, u32)> {
        let f = &self.fields[field];
        (f.first(start)..f.ends.len()).map(|i| (f.get(i), f.having[i])).take_while(move |w| w.0.starts_with(start))
    }
}
