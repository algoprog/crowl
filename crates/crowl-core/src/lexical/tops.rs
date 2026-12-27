//! What a common word counts at most in each stretch of passages. Of very many passages nearly each has some word of a
//! question, and to go through them all takes long. A few bits for each stretch tell which of them can hold one of the
//! best, so that the lists are only read there.
//!
//! They lie in a file beside each large part of the word index, and can be made from the part at any time.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use memmap2::Mmap;
use rayon::prelude::*;
use tantivy::index::SegmentId;
use tantivy::postings::TermInfo;

use super::add::{FIELDS, List, Part, Zones};

/// So many passages are told of together.
pub const STRETCH: usize = 128;
/// A part with fewer passages is soon gone through.
pub const LEAST: u32 = if cfg!(test) { 500 } else { 1 << 20 };
/// A word has a row when at least one in so many passages has it. Of others the list is hardly longer than a row.
const RARE: u32 = 128;
/// It pays to look at these first when a list names one in so many passages, taking all lists of a search together.
pub const PAYS: u64 = 1500;
/// What a word counts in a passage is a share of what it is worth, told in so many steps.
const STEPS: f32 = 15.0;
/// Of what a word counts in its other fields a tenth is added. Here it is a little more: an eighth but for an eighth of it.
pub const BESIDE: f32 = 0.109_375;
/// The most a passage can count, with some room above it for what rounding adds.
pub const FULL: f32 = 60_000.0;
/// Stretches reckoned together.
const SOME: usize = 2048;
/// Rows made at the same time.
const AT_ONCE: usize = 32;
const MAGIC: u32 = 0x4354_4f31; // "CTO1"
const NAMED: &str = "tops";

pub struct Tops {
    map: Mmap,
    /// By field, where the list of each word with a row begins: that tells them apart.
    words: [Vec<u64>; FIELDS],
    /// The usual length of a field's texts when these were made.
    usual: [f32; FIELDS],
    /// Where the zones and the rows begin, and how wide a row is.
    zones: usize,
    rows: usize,
    wide: usize,
}

pub fn file(dir: &Path, part: &SegmentId) -> PathBuf {
    dir.join(format!("{}.{NAMED}", part.uuid_string()))
}
/// Removes what tells of parts that are no longer there.
pub fn clear(dir: &Path, parts: &[SegmentId]) {
    let there: Vec<PathBuf> = parts.iter().map(|p| file(dir, p)).collect();
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path());
    for f in files.filter(|f| f.extension().is_some_and(|e| e.to_string_lossy().starts_with(NAMED)) && !there.contains(f)) {
        // one that a search still looks at may have to stay until the next time
        let _ = std::fs::remove_file(f);
    }
}

impl Tops {
    /// None: there are none, or they are not whole.
    pub fn read(file: &Path, passages: u32) -> Option<Tops> {
        if passages < LEAST {
            return None;
        }
        // nobody writes to a file that has this name
        let map = unsafe { Mmap::map(&File::open(file).ok()?) }.ok()?;
        let four = |at: usize| map.get(at * 4..at * 4 + 4).and_then(|b| b.try_into().ok());
        let number = |at: usize| four(at).map(u32::from_le_bytes);
        if number(0)? != MAGIC || number(1)? != passages {
            return None;
        }
        let (mut usual, mut words): ([f32; FIELDS], [Vec<u64>; FIELDS]) = Default::default();
        let mut at = (2 + 2 * FIELDS) * 4;
        for f in 0..FIELDS {
            usual[f] = four(2 + f).map(f32::from_le_bytes)?;
            let n = number(2 + FIELDS + f)? as usize * 8;
            words[f] = map.get(at..at + n)?.as_chunks().0.iter().map(|b| u64::from_le_bytes(*b)).collect();
            at += n;
        }
        let rows = at + passages.div_ceil(super::add::WINDOW as u32) as usize * 8;
        let wide = (passages as usize).div_ceil(STRETCH).div_ceil(2);
        let whole = map.len() == rows + wide * words.iter().map(Vec::len).sum::<usize>();
        whole.then_some(Tops { map, words, usual, zones: at, rows, wide })
    }
    pub fn zones(&self) -> Zones {
        let both = |b: &[u8; 8]| (u64::from_le_bytes(*b) as u32, (u64::from_le_bytes(*b) >> 32) as u32);
        self.map[self.zones..self.rows].as_chunks().0.iter().map(both).collect()
    }
    /// What the word of this list counts at most in each stretch: two stretches in a byte, the lower half first.
    pub fn row(&self, field: usize, list: &TermInfo) -> Option<&[u8]> {
        let n = self.words[field].binary_search(&(list.postings_range.start as u64)).ok()?;
        let from = self.rows + (n + self.words[..field].iter().map(Vec::len).sum::<usize>()) * self.wide;
        self.map.get(from..from + self.wide)
    }
    /// So many times what the rows say a word may count now. When texts are longer than they used to be, a long one takes
    /// less from it.
    pub fn grown(&self, usual: &[f32; FIELDS]) -> [f32; FIELDS] {
        std::array::from_fn(|f| (usual[f] / self.usual[f]).max(1.0) * 1.0001)
    }
}

pub fn make(p: &Part, takes: &[[f32; 256]; FIELDS], usual: &[f32; FIELDS], file: &Path) -> Result<()> {
    let mut lists: [Vec<TermInfo>; FIELDS] = Default::default();
    for (f, lists) in lists.iter_mut().enumerate() {
        let mut words = p.fields[f].terms().stream()?;
        while words.advance() {
            if words.value().doc_freq > p.passages / RARE {
                lists.push(words.value().clone());
            }
        }
    }
    let row = |f: usize, list: &TermInfo| -> Result<Vec<u8>> {
        let mut row = vec![0u8; (p.passages as usize).div_ceil(STRETCH).div_ceil(2)];
        let whole = p.counts(f, 1.0, &takes[f]);
        p.list(f, list, &takes[f], 1.0, 0)?.each(0, p.passages, |i, x| {
            let (at, up) = (i / STRETCH / 2, i / STRETCH % 2 * 4);
            let step = (x / whole * STEPS + 1e-3).ceil().clamp(1.0, STEPS) as u8;
            if row[at] >> up & 15 < step {
                row[at] = row[at] & !(15 << up) | step << up;
            }
        });
        Ok(row)
    };
    let new = file.with_extension(format!("{NAMED}-new"));
    let mut to = BufWriter::new(File::create(&new).context("what the common words count cannot be written down")?);
    to.write_all(&[MAGIC, p.passages].map(u32::to_le_bytes).concat())?;
    to.write_all(&usual.map(f32::to_le_bytes).concat())?;
    to.write_all(&lists.each_ref().map(|l| (l.len() as u32).to_le_bytes()).concat())?;
    for l in lists.iter().flatten() {
        to.write_all(&(l.postings_range.start as u64).to_le_bytes())?;
    }
    for (first, last) in p.zones() {
        to.write_all(&[first, last].map(|n| n.to_le_bytes()).concat())?;
    }
    for (f, lists) in lists.iter().enumerate() {
        for some in lists.chunks(AT_ONCE) {
            let rows: Vec<Vec<u8>> = some.par_iter().map(|l| row(f, l)).collect::<Result<_>>()?;
            rows.iter().try_for_each(|r| to.write_all(r))?;
        }
    }
    // it only gets its name once all of it is on the disk
    to.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    std::fs::rename(new, file).context("what the common words count cannot be kept")
}

/// What is known of a list before it is read.
pub enum Told<'a> {
    /// Its row, and what the word counts at most.
    Row(&'a [u8], f32),
    /// It has none, and is read whole.
    Whole(List<'a>),
}
/// What a passage of each stretch counts at most.
#[derive(Default)]
pub struct Bounds {
    /// In whole numbers. 0: none has any of the words, or one that has to be there is not.
    pub most: Vec<u16>,
    /// The words of which a list without a row names one of its passages: a bit for each, which some share.
    pub others: Vec<u8>,
}

impl Told<'_> {
    /// Raises what is known of the stretches from `first` on to what the word counts there, in units of which so many are 1.
    /// `unit` 0: to anything above 0 where the word is.
    fn raise(&mut self, first: usize, to: &mut [u16; SOME], unit: f32, mut other: impl FnMut(usize)) {
        match self {
            Told::Row(row, most) => {
                let step = if unit > 0.0 { (*most * unit / STEPS).ceil() as u16 } else { 1 };
                for (to, steps) in to.as_chunks_mut::<2>().0.iter_mut().zip(&row[(first / 2).min(row.len())..]) {
                    to[0] = to[0].max((steps & 15) as u16 * step);
                    to[1] = to[1].max((steps >> 4) as u16 * step);
                }
            }
            Told::Whole(list) => {
                let from = (first * STRETCH) as u32;
                list.each(from, from + (SOME * STRETCH) as u32, |i, x| {
                    let to = &mut to[i / STRETCH];
                    *to = (*to).max((x * unit) as u16 + 1);
                    other(i / STRETCH);
                });
            }
        }
    }
}

/// `unit`: so many whole numbers stand for 1.
pub fn bounds(mut words: Vec<Vec<Vec<Told>>>, mut must: Vec<Vec<Told>>, passages: u32, unit: f32) -> Bounds {
    let stretches = (passages as usize).div_ceil(STRETCH);
    let mut b = Bounds { most: vec![0; stretches], others: vec![0; stretches] };
    let (mut here, mut most, mut sum) = (Box::new([0u16; SOME]), Box::new([0u16; SOME]), Box::new([0u16; SOME]));
    for (n, (all, others)) in b.most.chunks_mut(SOME).zip(b.others.chunks_mut(SOME)).enumerate() {
        for (w, fields) in words.iter_mut().enumerate() {
            most.fill(0);
            sum.fill(0);
            for forms in fields {
                here.fill(0);
                forms.iter_mut().for_each(|l| l.raise(n * SOME, &mut here, unit, |i| others[i] |= 1 << (w % 8)));
                for ((m, s), h) in most.iter_mut().zip(sum.iter_mut()).zip(here.iter()) {
                    *m = (*m).max(*h);
                    *s = s.saturating_add(*h);
                }
            }
            for (a, (m, s)) in all.iter_mut().zip(most.iter().zip(sum.iter())) {
                let rest = s - m;
                *a = a.saturating_add(m + (rest >> 3) - (rest >> 6) + u16::from(rest > 0));
            }
        }
        for ways in &mut must {
            here.fill(0);
            ways.iter_mut().for_each(|l| l.raise(n * SOME, &mut here, 0.0, |_| ()));
            all.iter_mut().zip(here.iter()).for_each(|(a, h)| *a = if *h == 0 { 0 } else { *a });
        }
    }
    b
}
/// `by`: what the best of them is lifted by, as a share of the most that anything is.
pub fn lift(some: &mut [u16], by: f32) {
    let by = (by * 65536.0).ceil().min(65535.0) as u32;
    // rounded up, but nothing stays nothing
    some.iter_mut().for_each(|b| *b = if *b == 0 || by == 0 { 0 } else { (((*b as u32 * by) >> 16) as u16).saturating_add(2) });
}

/// What the words that were not looked up yet count at most in a stretch.
pub struct Rest<'a> {
    /// Of each word: by field the rows of its forms with what each counts at most, and what its lists without a row do.
    words: Vec<(Vec<Vec<(&'a [u8], f32)>>, f32)>,
    after: Vec<f32>,
}
impl<'a> Rest<'a> {
    /// Of each word, by field: the row of each of its lists, if it has one, and what it counts at most.
    pub fn of(words: Vec<Vec<Vec<(Option<&'a [u8]>, f32)>>>) -> Rest<'a> {
        let of = |fields: Vec<Vec<(Option<&'a [u8]>, f32)>>| {
            let others = fields.iter().map(|f| f.iter().filter(|l| l.0.is_none()).map(|l| l.1).fold(0.0, f32::max)).sum();
            let rows = fields.into_iter().map(|f| f.into_iter().filter_map(|(row, counts)| Some((row?, counts))).collect::<Vec<_>>());
            (rows.filter(|r| !r.is_empty()).collect(), others)
        };
        Rest { after: vec![0.0; words.len()], words: words.into_iter().map(of).collect() }
    }
    /// For each word, what those after it count. `others`: as in `Bounds`.
    pub fn at(&mut self, stretch: usize, others: u8) -> &[f32] {
        let (at, up) = (stretch / 2, stretch % 2 * 4);
        let mut sum = 0.0;
        for (n, (fields, whole)) in self.words.iter().enumerate().rev() {
            self.after[n] = sum;
            let (mut most, mut all) = (0f32, 0f32);
            for forms in fields {
                let here = forms.iter().map(|(row, counts)| (row[at] >> up & 15) as f32 * counts).fold(0.0, f32::max) / STEPS;
                most = most.max(here);
                all += here;
            }
            sum += most + BESIDE * (all - most) + if others >> (n % 8) & 1 == 1 { *whole } else { 0.0 };
        }
        &self.after
    }
}

/// How many stretches there are of about each bound.
pub struct Promise {
    having: Vec<u32>,
    /// One was counted for so many.
    step: usize,
}
impl Promise {
    /// Bounds counted as one, as a power of 2.
    const ALIKE: u32 = 6;
    pub fn of(all: &[Bounds]) -> Promise {
        // of very many, some tell for the others
        let step = all.iter().map(|b| b.most.len()).sum::<usize>().div_ceil(1 << 15).max(1);
        let mut having = vec![0; 1 << (16 - Self::ALIKE)];
        for b in all {
            b.most.iter().step_by(step).for_each(|b| having[(b >> Self::ALIKE) as usize] += 1);
        }
        Promise { having, step }
    }
    /// A bound that about `n` stretches are above. 0 when there are not so many.
    pub fn least(&self, n: usize) -> u16 {
        let mut left = n;
        for (i, having) in self.having.iter().enumerate().skip(1).rev() {
            left = left.saturating_sub(*having as usize * self.step);
            if left == 0 {
                return ((i << Self::ALIKE) as u16) - 1;
            }
        }
        0
    }
}
