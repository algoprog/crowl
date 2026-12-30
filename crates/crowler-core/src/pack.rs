//! Texts made small. A passage is too short to compress well alone, so Crowler learns a dictionary from the user's
//! own texts (their words, names, signatures) and packs each passage with it: about a third of the size, still
//! read in a few microseconds, one at a time. The dictionary stays in the store, on this computer.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use anyhow::{Context, Result};
use parking_lot::RwLock;
use zstd::bulk::{Compressor, Decompressor};
use zstd::dict::{DecoderDictionary, EncoderDictionary};

/// Shorter texts are kept as they are.
const SHORT: usize = 48;
/// How hard a text is packed as it comes in, and how hard all of them are later, when there is time.
const LEVEL: i32 = 12;
const HARD: i32 = 19;
/// A dictionary has to win back its own size: the more there is, the larger it may be.
const DICTIONARY: std::ops::RangeInclusive<usize> = 112 * 1024..=512 * 1024;
/// The first byte of a packed text: as it is, packed alone, or the number of its dictionary.
const PLAIN: u8 = 0;
const ALONE: u8 = 1;

/// The dictionary new texts are packed with. Made ready when the first text comes: that takes some memory.
struct Latest {
    id: u8,
    data: Vec<u8>,
    ready: OnceLock<EncoderDictionary<'static>>,
}

#[derive(Default)]
pub struct Pack {
    /// There are a few in the life of an index, and each is wanted until Crowler ends.
    known: RwLock<HashMap<u8, &'static DecoderDictionary<'static>>>,
    latest: RwLock<Option<Arc<Latest>>>,
}

impl Pack {
    /// Takes in a kept dictionary; the last one added is used from then on.
    pub fn add(&self, id: u8, data: Vec<u8>) {
        self.known.write().insert(id, Box::leak(Box::new(DecoderDictionary::copy(&data))));
        *self.latest.write() = Some(Arc::new(Latest { id, data, ready: OnceLock::new() }));
    }
    /// The number of the last dictionary. 0: none yet.
    pub fn now(&self) -> u8 {
        self.latest.read().as_ref().map_or(0, |l| l.id)
    }

    pub fn pack(&self, text: &str) -> Vec<u8> {
        let latest = self.latest.read().clone();
        packed(text, latest.as_ref().map(|l| (l.id, l.ready.get_or_init(|| EncoderDictionary::copy(&l.data, LEVEL)))))
    }
    /// Packs with the last dictionary as small as it can, slowly.
    pub fn hard(&self) -> Option<Hard<'_>> {
        let latest = self.latest.read().clone()?;
        Some(Hard { pack: self, id: latest.id, by: EncoderDictionary::copy(&latest.data, HARD) })
    }

    /// Reads packed texts one after the other.
    pub fn reader(&self) -> Reader<'_> {
        Reader { pack: self, ways: HashMap::new(), buf: vec![] }
    }

    /// Learns a dictionary from some of the texts, which take `all` bytes packed. None when it would not make them
    /// clearly smaller than now.
    pub fn learn(&self, samples: &[String], all: usize) -> Option<Vec<u8>> {
        // some are kept aside to try it on
        let (try_on, from): (Vec<_>, Vec<_>) = samples.iter().filter(|s| s.len() >= SHORT).enumerate().partition(|(i, _)| i % 8 == 0);
        if from.len() < 400 {
            return None;
        }
        let from: Vec<&[u8]> = from.into_iter().map(|(_, s)| s.as_bytes()).collect();
        let size = (all / 64).clamp(*DICTIONARY.start(), *DICTIONARY.end()).min(from.iter().map(|s| s.len()).sum::<usize>() / 12);
        let data = zstd::dict::from_samples(&from, size).ok()?;
        let new = EncoderDictionary::copy(&data, LEVEL);
        let (before, after) = try_on.iter().fold((0, 0), |(a, b), (_, s)| (a + self.pack(s).len(), b + packed(s, Some((2, &new))).len()));
        (after * 100 < before * 94).then_some(data)
    }
}

pub struct Hard<'a> {
    pack: &'a Pack,
    id: u8,
    by: EncoderDictionary<'static>,
}

impl Hard<'_> {
    pub fn pack(&self, text: &str) -> Vec<u8> {
        // most texts get smaller by trying harder, short ones not always
        let (a, b) = (packed(text, Some((self.id, &self.by))), self.pack.pack(text));
        if b.len() < a.len() { b } else { a }
    }
}

/// Packs a text without a dictionary, so that it can be read whatever becomes of those.
pub fn alone(text: &str) -> Vec<u8> {
    packed(text, None)
}
fn packed(text: &str, dictionary: Option<(u8, &EncoderDictionary<'static>)>) -> Vec<u8> {
    let plain = || [&[PLAIN], text.as_bytes()].concat();
    if text.len() < SHORT {
        return plain();
    }
    let made = || -> Result<Vec<u8>> {
        let mut c = match dictionary {
            Some((_, d)) => Compressor::with_prepared_dictionary(d)?,
            None => Compressor::new(LEVEL)?,
        };
        // what a frame says about itself is known here or not needed
        c.include_magicbytes(false)?;
        c.include_checksum(false)?;
        c.include_dictid(false)?;
        c.include_contentsize(false)?;
        let mut out = Vec::with_capacity(text.len() / 2 + 64);
        out.push(dictionary.map_or(ALONE, |d| d.0));
        out.extend(c.compress(text.as_bytes())?);
        Ok(out)
    };
    made().ok().filter(|m| m.len() < text.len()).unwrap_or_else(plain)
}

pub struct Reader<'a> {
    pack: &'a Pack,
    ways: HashMap<u8, Decompressor<'static>>,
    buf: Vec<u8>,
}

impl Reader<'_> {
    pub fn read(&mut self, packed: &[u8]) -> Result<String> {
        let Some((id, body)) = packed.split_first() else { return Ok(String::new()) };
        if *id == PLAIN {
            return Ok(text_of(body));
        }
        if !self.ways.contains_key(id) {
            let mut d = if *id == ALONE {
                Decompressor::new()?
            } else {
                let d = self.pack.known.read().get(id).copied().context("the dictionary of a text is missing")?;
                Decompressor::with_prepared_dictionary(d)?
            };
            d.include_magicbytes(false)?;
            self.ways.insert(*id, d);
        }
        let way = self.ways.get_mut(id).context("no way to read a text")?;
        // passages are a few kilobytes at most; a longer text gets more room
        let mut room = 32 * 1024;
        loop {
            self.buf.clear();
            self.buf.reserve(room);
            match way.decompress_to_buffer(body, &mut self.buf) {
                Ok(_) => return Ok(text_of(&self.buf)),
                Err(_) if room < 64 << 20 => room *= 8,
                Err(e) => return Err(e).context("a kept text is damaged"),
            }
        }
    }
}

/// Texts are whole as a rule, which is quickly seen; a damaged one is read as far as it goes.
fn text_of(bytes: &[u8]) -> String {
    std::str::from_utf8(bytes).map_or_else(|_| String::from_utf8_lossy(bytes).into_owned(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(n: usize) -> Vec<String> {
        let who = ["Priya", "Dana", "Marek", "Oluwaseun", "Ines"];
        (0..n).map(|i| format!("From: {} <{}@studio-azul.example>\nHello, thank you for the quote number {} of {} November. The delivery to Rua da Prata {} is confirmed; please let me know whether the tiles for the kitchen can come {} days earlier.\nKind regards,\n{}", who[i % 5], who[i % 5].to_lowercase(), i * 37 % 1000, i % 28 + 1, i % 90, i % 11, who[i % 5])).collect()
    }

    #[test]
    fn what_goes_in_comes_out() {
        let p = Pack::default();
        let long = "γειά σου 東京 ".repeat(9000);
        for t in ["", "short", "a somewhat longer text, that is packed alone, that is packed alone", &long] {
            assert_eq!(p.reader().read(&p.pack(t)).unwrap(), t);
        }
        assert!(p.pack(&long).len() < 200);
    }

    #[test]
    fn a_learned_dictionary_makes_short_texts_much_smaller() {
        let p = Pack::default();
        let all = texts(3000);
        let before: Vec<Vec<u8>> = all.iter().map(|t| p.pack(t)).collect();
        let d = p.learn(&all, 0).unwrap();
        p.add(2, d);
        let after: Vec<Vec<u8>> = all.iter().map(|t| p.pack(t)).collect();
        let size = |v: &[Vec<u8>]| v.iter().map(Vec::len).sum::<usize>();
        assert!(size(&after) * 3 < size(&before), "{} to {}", size(&before), size(&after));
        let hard: Vec<Vec<u8>> = { let h = p.hard().unwrap(); all.iter().map(|t| h.pack(t)).collect() };
        assert!(size(&hard) < size(&after), "{} to {}", size(&after), size(&hard));
        // old and new are both read
        let mut r = p.reader();
        for (((t, a), b), c) in all.iter().zip(&before).zip(&after).zip(&hard) {
            assert!(r.read(a).unwrap() == *t && r.read(b).unwrap() == *t && r.read(c).unwrap() == *t);
        }
        // the same texts teach nothing new
        assert!(p.learn(&all, 0).is_none());
        assert!(Pack::default().reader().read(&after[0]).is_err());
    }
}
