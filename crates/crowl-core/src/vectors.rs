//! The vectors of passages and pictures, small and quick to compare, in files the system maps into memory.
//!
//! Each number of a vector is kept in a few bits: 4 as set, down to 1. Before that the vector is turned, all in
//! the same way, so that no few numbers carry most of it, and a scale of its own is kept with it, which makes the
//! comparison come out right on average (the idea of RaBitQ). The bits lie in layers: the first bit of every
//! number, then the second... A search goes through the first layer only, an eighth of a byte per number, and
//! reads the other layers for the likely ones. There is nothing to build, changes and removals count at once, and
//! any filter works. A million passages of 768 numbers take 396 MB with 4 bits, 204 MB with 2.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use half::f16;
use memmap2::MmapMut;
use parking_lot::RwLock;
use rayon::prelude::*;

const MAGIC: u64 = 0x4352_4f57_4c56_3032; // "CROWLV02"
const HEAD: usize = 4096;
const GROW: usize = 1024;
/// Rows compared together by one thread.
const BLOCK: usize = 2048;
/// Rows read whole after the first look: so many per result wanted, and no fewer than this.
const SHORTLIST: usize = 10;
const SHORTEST: usize = 1000;
/// Bits kept of the question's own numbers, for the first look and for the whole comparison.
const ASK_FIRST: usize = 4;
const ASK_WHOLE: usize = 8;

/// How vectors are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// Numbers kept of each.
    pub dims: usize,
    /// Bits kept of each number, 1 to 8.
    pub bits: usize,
    /// Turned first (off only to compare).
    pub turned: bool,
}

impl Shape {
    pub fn new(dims: usize, bits: usize) -> Shape {
        Shape { dims, bits: bits.clamp(1, 8), turned: true }
    }
    /// Bytes of one layer of one row.
    fn layer(&self) -> usize {
        self.dims.div_ceil(64) * 8
    }
    /// Bytes on the disk for one vector, all told.
    pub fn bytes(&self) -> usize {
        self.layer() * self.bits + ROW
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Row {
    /// 0: not in use.
    chunk: u32,
    /// The highest bit says that it is a picture.
    item: u32,
    /// The scales of the first layer and of all, as half floats.
    first: u16,
    whole: u16,
}
const ROW: usize = std::mem::size_of::<Row>();
const PICTURE: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    pub chunk: u64,
    pub item: u32,
    pub score: f32,
}

/// How alike the question and everything else are: what "alike" means differs by model, and between text and pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    /// All texts, or all pictures.
    pub count: usize,
    /// Those that `mean` and `deviation` are of.
    pub others: usize,
    pub mean: f32,
    pub deviation: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sums {
    count: usize,
    sum: f64,
    squares: f64,
}
impl Sums {
    #[inline]
    fn see(&mut self, score: f32) {
        self.count += 1;
        self.sum += score as f64;
        self.squares += (score * score) as f64;
    }
    fn add(&mut self, o: &Sums) {
        self.count += o.count;
        self.sum += o.sum;
        self.squares += o.squares;
    }
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    /// The nearest first.
    pub texts: Vec<Hit>,
    pub pictures: Vec<Hit>,
    /// Of all texts, and of all pictures.
    all: [Sums; 2],
    /// Of items with many of them, by number, with PICTURE for their pictures.
    own: HashMap<u32, Sums>,
    /// How far a first look is off on average, and the square of how much that varies.
    off: (f64, f64),
}

impl Found {
    /// How alike the question and everything but one item are. The moments of a film and the passages of a book are much
    /// alike: measured by each other, none of them would stand out.
    pub fn spread(&self, picture: bool, item: u32) -> Spread {
        let all = &self.all[picture as usize];
        let own = self.own.get(&(item | if picture { PICTURE } else { 0 })).copied().unwrap_or_default();
        let others = all.count.saturating_sub(own.count);
        let n = others.max(1) as f64;
        let mean = (all.sum - own.sum) / n;
        let varies = (all.squares - own.squares) / n - mean * mean;
        Spread { count: all.count, others, mean: (mean + self.off.0) as f32, deviation: (varies - self.off.1).max(0.0).sqrt() as f32 }
    }

    /// Whether anything was compared.
    pub fn any(&self) -> bool {
        self.all.iter().any(|s| s.count > 0)
    }
}

struct Files {
    shape: Shape,
    /// Bytes of one layer.
    wide: usize,
    rows: usize,
    room: usize,
    head: MmapMut,
    /// The first layer of every row, then the other layers of every row, then what each row is.
    first: Option<MmapMut>,
    rest: Option<MmapMut>,
    meta: Option<MmapMut>,
    files: [File; 3],
    of_chunk: HashMap<u32, u32>,
    free: Vec<u32>,
}

pub struct Vectors {
    dir: PathBuf,
    turn: Turn,
    inner: RwLock<Files>,
}

pub struct New<'a> {
    pub chunk: u64,
    pub item: u32,
    pub picture: bool,
    pub vector: &'a [f32],
}

fn open(path: &Path) -> Result<File> {
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).with_context(|| format!("cannot open {}", path.display()))
}

impl Vectors {
    /// Opens the vectors of one model. Those of another (another `model`, or another shape) are thrown away: they
    /// cannot be compared, and are made again from the kept text. Says whether that happened.
    pub fn open(dir: &Path, model: &str, shape: Shape) -> Result<(Vectors, bool)> {
        ensure!(shape.dims > 0 && shape.dims <= 8192, "a vector of {} numbers", shape.dims);
        let stamp = crate::model::hash64(&[model, &format!("{shape:?}")]);
        // a folder for each: a search may still read from the files of the one before, which must not shrink under it
        let all = dir;
        let dir = &all.join(format!("{stamp:016x}"));
        std::fs::create_dir_all(dir)?;
        let mut others = false;
        for f in std::fs::read_dir(all)?.flatten().map(|f| f.path()).filter(|f| f != dir) {
            others = true;
            // Windows keeps what is still read from; it goes the next time
            _ = if f.is_dir() { std::fs::remove_dir_all(f) } else { std::fs::remove_file(f) };
        }
        let head_file = open(&dir.join("head"))?;
        head_file.set_len(HEAD as u64)?;
        let mut head = unsafe { MmapMut::map_mut(&head_file)? };
        let n = |h: &MmapMut, i: usize| u64::from_le_bytes(h[i * 8..i * 8 + 8].try_into().unwrap_or_default());
        let fresh = n(&head, 0) != MAGIC || n(&head, 1) != stamp;
        let files = [open(&dir.join("first"))?, open(&dir.join("rest"))?, open(&dir.join("rows"))?];
        if fresh {
            for f in &files {
                f.set_len(0)?;
            }
            head[..8].copy_from_slice(&MAGIC.to_le_bytes());
            head[8..16].copy_from_slice(&stamp.to_le_bytes());
            head[16..24].copy_from_slice(&0u64.to_le_bytes());
            head.flush()?;
        }
        let wide = shape.layer();
        let len = |i: usize| -> Result<usize> { Ok(files[i].metadata()?.len() as usize) };
        let mut room = (len(0)? / wide).min(len(2)? / ROW);
        if shape.bits > 1 {
            room = room.min(len(1)? / (wide * (shape.bits - 1)));
        }
        let rows = (n(&head, 2) as usize).min(room);
        let mut inner = Files { shape, wide, rows, room, head, first: None, rest: None, meta: None, files, of_chunk: HashMap::new(), free: vec![] };
        inner.map()?;
        let (mut of_chunk, mut free) = (HashMap::with_capacity(rows), vec![]);
        for (i, r) in inner.metas().iter().enumerate() {
            if r.chunk != 0 {
                of_chunk.insert(r.chunk, i as u32);
            } else {
                free.push(i as u32);
            }
        }
        (inner.of_chunk, inner.free) = (of_chunk, free);
        Ok((Vectors { dir: dir.to_path_buf(), turn: Turn::new(wide * 8, shape.turned), inner: RwLock::new(inner) }, others))
    }

    pub fn shape(&self) -> Shape {
        self.inner.read().shape
    }
    pub fn len(&self) -> usize {
        self.inner.read().of_chunk.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    pub fn has(&self, chunk: u64) -> bool {
        self.inner.read().of_chunk.contains_key(&(chunk as u32))
    }
    pub fn chunks(&self) -> Vec<u64> {
        self.inner.read().of_chunk.keys().map(|c| *c as u64).collect()
    }

    /// Adds vectors, or replaces those of the same passage. Longer ones are cut to the kept size.
    pub fn put(&self, new: &[New]) -> Result<()> {
        let shape = self.shape();
        let coded = new
            .par_iter()
            .map(|n| {
                ensure!(n.vector.len() >= shape.dims, "a vector of {} numbers where {} are kept", n.vector.len(), shape.dims);
                ensure!(n.chunk > 0 && n.chunk <= u32::MAX as u64 && n.item < PICTURE, "too many passages");
                Ok(code(&self.turn.unit(&n.vector[..shape.dims]), shape.bits))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut f = self.inner.write();
        let need = new.iter().filter(|n| !f.of_chunk.contains_key(&(n.chunk as u32))).count().saturating_sub(f.free.len());
        if f.rows + need > f.room {
            f.grow(need)?;
        }
        for (n, c) in new.iter().zip(&coded) {
            let at = match f.of_chunk.get(&(n.chunk as u32)) {
                Some(r) => *r as usize,
                None => match f.free.pop() {
                    Some(r) => r as usize,
                    None => {
                        f.rows += 1;
                        f.rows - 1
                    }
                },
            };
            f.write(at, n, c);
            f.of_chunk.insert(n.chunk as u32, at as u32);
        }
        f.note_rows();
        Ok(())
    }

    pub fn remove(&self, chunks: &[u64]) {
        let mut f = self.inner.write();
        for c in chunks {
            if let Some(r) = f.of_chunk.remove(&(*c as u32)) {
                f.metas_mut()[r as usize] = Row::default();
                f.free.push(r);
            }
        }
    }

    /// A kept vector as good as its bits allow, for "more like this" and for sorting into categories.
    pub fn vector(&self, chunk: u64) -> Option<Vec<f32>> {
        let f = self.inner.read();
        let r = *f.of_chunk.get(&(chunk as u32))? as usize;
        let (n, middle) = (f.wide * 8, ((1u32 << f.shape.bits) - 1) as f32 / 2.0);
        let mut v = vec![0f32; n];
        for k in 0..f.shape.bits {
            let layer = f.layer(r, k);
            let worth = (1u32 << (f.shape.bits - 1 - k)) as f32;
            for (i, x) in v.iter_mut().enumerate() {
                *x += worth * ((layer[i / 8] >> (i % 8)) & 1) as f32;
            }
        }
        v.iter_mut().for_each(|x| *x -= middle);
        self.turn.back(&mut v);
        v.truncate(f.shape.dims);
        Some(unit(&v))
    }

    pub fn flush(&self) -> Result<()> {
        let f = self.inner.read();
        for m in [&f.first, &f.rest, &f.meta].into_iter().flatten() {
            m.flush_async()?;
        }
        f.head.flush_async()?;
        Ok(())
    }

    /// The `k` items most alike by a text of theirs, and by a picture, among those `allow` lets through, each with its
    /// best one. `quick`: with a first look at the first layer; else all layers of every row are read.
    pub fn search(&self, question: &[f32], k: usize, quick: bool, allow: &(dyn Fn(u32) -> bool + Sync)) -> Found {
        let f = self.inner.read();
        let Some(a) = self.asked(&f, question, k) else { return Found::default() };
        if !quick || f.shape.bits == 1 && f.rows < 4096 {
            let mut found = f.scan::<1>(k, allow, &|row, r| a.whole(&f, row, r));
            [&mut found.texts, &mut found.pictures].into_iter().for_each(|l| one_each(l, k));
            return found;
        }

        // first look: the first layer of every row
        let first = |row: usize, r: &Row| Hit { chunk: row as u64, item: r.item & !PICTURE, score: a.first(&f, row, r) };
        let mut found = f.scan::<8>((k * SHORTLIST).max(SHORTEST), allow, &first);
        for l in [&mut found.texts, &mut found.pictures] {
            l.par_iter_mut().with_min_len(64).for_each(|h| *h = a.whole(&f, h.chunk as usize, &f.metas()[h.chunk as usize]));
            one_each(l, k);
        }
        // how far off that look is comes from rows taken here and there
        let mut off = Sums::default();
        for i in 0..f.rows.min(1000) {
            let row = if f.rows <= 1000 { i } else { (i as u64 * 0x9e37_79b9 % f.rows as u64) as usize };
            let r = &f.metas()[row];
            if r.chunk != 0 {
                off.see(a.whole(&f, row, r).score - a.first(&f, row, r));
            }
        }
        let n = off.count.max(1) as f64;
        found.off = (off.sum / n, off.squares / n - (off.sum / n).powi(2));
        found
    }

    /// The `k` most alike texts and pictures of a few items, also several of one.
    pub fn within(&self, question: &[f32], k: usize, allow: &(dyn Fn(u32) -> bool + Sync)) -> Found {
        let f = self.inner.read();
        let Some(a) = self.asked(&f, question, k) else { return Found::default() };
        f.scan::<8>(k, allow, &|row, r| a.whole(&f, row, r))
    }

    /// The `k` most alike of these passages.
    pub fn nearest(&self, question: &[f32], k: usize, chunks: &[u64]) -> Vec<Hit> {
        let f = self.inner.read();
        let Some(a) = self.asked(&f, question, k) else { return vec![] };
        let rows = chunks.iter().filter_map(|c| f.of_chunk.get(&(*c as u32)));
        let mut all: Vec<Hit> = rows.map(|r| a.whole(&f, *r as usize, &f.metas()[*r as usize])).collect();
        all.sort_by(|x, y| y.score.total_cmp(&x.score));
        all.truncate(k);
        all
    }

    fn asked(&self, f: &Files, question: &[f32], k: usize) -> Option<Question> {
        if f.rows == 0 || k == 0 || question.len() < f.shape.dims {
            return None;
        }
        let q = self.turn.unit(&question[..f.shape.dims]);
        let bits = f.shape.bits;
        let (whole, first) = (Asked::new(&q, ASK_WHOLE), Asked::new(&q, ASK_FIRST));
        Some(Question { middle: ((1u32 << bits) - 1) as f32 / 2.0 * whole.sum, worth: (0..bits).map(|l| (1u32 << (bits - 1 - l)) as f32).collect(), whole, first, count: counter() })
    }

        /// Gives the room made ahead back to the disk, and first closes the gaps removals left, when they are worth it.
    /// Says whether it did.
    pub fn tidy(&self) -> Result<bool> {
        let mut f = self.inner.write();
        if f.free.len() < GROW || f.free.len() * 8 < f.rows {
            if f.room > f.rows + GROW {
                let room = f.rows.max(1);
                f.size(room)?;
            }
            return Ok(false);
        }
        let mut free = std::mem::take(&mut f.free);
        free.sort_unstable_by(|a, b| b.cmp(a));
        // the last rows move into the gaps
        while let Some(gap) = free.pop() {
            while f.rows > 0 && f.metas()[f.rows - 1].chunk == 0 {
                f.rows -= 1;
            }
            let last = f.rows.saturating_sub(1);
            if gap as usize >= last {
                break;
            }
            f.move_row(last, gap as usize);
            let chunk = f.metas()[gap as usize].chunk;
            f.of_chunk.insert(chunk, gap);
            f.rows -= 1;
        }
        f.note_rows();
        let room = f.rows.max(1);
        f.size(room)?;
        Ok(true)
    }
}

/// A question, ready to be compared with rows.
struct Question {
    whole: Asked,
    first: Asked,
    /// What a bit in each layer is worth.
    worth: Vec<f32>,
    middle: f32,
    count: Count,
}
impl Question {
    #[inline]
    fn whole(&self, f: &Files, row: usize, r: &Row) -> Hit {
        let s: f32 = self.worth.iter().enumerate().map(|(l, w)| w * self.whole.over(f.layer(row, l), self.count)).sum();
        Hit { chunk: r.chunk as u64, item: r.item & !PICTURE, score: (s - self.middle) * f16::from_bits(r.whole).to_f32() }
    }
    #[inline]
    fn first(&self, f: &Files, row: usize, r: &Row) -> f32 {
        (self.first.over(f.firsts(row, row + 1), self.count) - self.first.sum / 2.0) * f16::from_bits(r.first).to_f32()
    }
}

impl Files {
    /// All rows that `allow` lets through, compared by `like`. Of rows of one item that lie side by side the best `N`.
    fn scan<const N: usize>(&self, k: usize, allow: &(dyn Fn(u32) -> bool + Sync), like: &(dyn Fn(usize, &Row) -> Hit + Sync)) -> Found {
        let blocks = self.rows.div_ceil(BLOCK);
        let [texts, pictures] = (0..blocks)
            .into_par_iter()
            .fold(
                || [Top::new(k), Top::new(k)],
                |mut best, b| {
                    let from = b * BLOCK;
                    let (mut item, mut may) = (u32::MAX, false);
                    let mut runs = [Run::<N>::new(), Run::<N>::new()];
                    for (i, r) in self.metas()[from..(from + BLOCK).min(self.rows)].iter().enumerate() {
                        if r.chunk == 0 {
                            continue;
                        }
                        if r.item & !PICTURE != item {
                            item = r.item & !PICTURE;
                            may = allow(item);
                        }
                        if may {
                            let kind = (r.item & PICTURE != 0) as usize;
                            if runs[kind].item != r.item {
                                best[kind].take(&runs[kind]);
                                runs[kind].begin(r.item);
                            }
                            runs[kind].see(like(from + i, r));
                        }
                    }
                    best.iter_mut().zip(&runs).for_each(|(b, r)| b.take(r));
                    best
                },
            )
            .reduce(|| [Top::new(k), Top::new(k)], |[a, b], [c, d]| [a.join(c), b.join(d)]);
        let mut found = Found { all: [texts.all, pictures.all], ..Default::default() };
        for (item, s) in texts.own.iter().chain(&pictures.own) {
            found.own.entry(*item).or_default().add(s);
        }
        (found.texts, found.pictures) = (texts.done(), pictures.done());
        found
    }

    fn map(&mut self) -> Result<()> {
        (self.first, self.rest, self.meta) = (None, None, None);
        if self.room > 0 {
            unsafe {
                self.first = Some(MmapMut::map_mut(&self.files[0])?);
                if self.shape.bits > 1 {
                    self.rest = Some(MmapMut::map_mut(&self.files[1])?);
                }
                self.meta = Some(MmapMut::map_mut(&self.files[2])?);
            }
        }
        Ok(())
    }
    fn grow(&mut self, need: usize) -> Result<()> {
        // in larger steps as it grows, so that filling it stays quick
        self.size((self.rows + need).max(self.room + (self.room / 8).max(GROW)).next_multiple_of(GROW))
    }
    fn size(&mut self, room: usize) -> Result<()> {
        (self.first, self.rest, self.meta) = (None, None, None);
        for (f, one) in self.files.iter().zip([self.wide, self.wide * (self.shape.bits - 1), ROW]) {
            f.set_len((room * one) as u64).context("no room on the disk for the vectors")?;
        }
        self.room = room;
        self.map()
    }
    fn note_rows(&mut self) {
        let rows = self.rows as u64;
        self.head[16..24].copy_from_slice(&rows.to_le_bytes());
    }
    fn metas(&self) -> &[Row] {
        match &self.meta {
            Some(m) => unsafe { std::slice::from_raw_parts(m.as_ptr().cast(), self.rows) },
            None => &[],
        }
    }
    fn metas_mut(&mut self) -> &mut [Row] {
        let rows = self.rows;
        match &mut self.meta {
            Some(m) => unsafe { std::slice::from_raw_parts_mut(m.as_mut_ptr().cast(), rows) },
            None => &mut [],
        }
    }
    fn firsts(&self, from: usize, to: usize) -> &[u8] {
        self.first.as_ref().map_or(&[], |b| &b[from * self.wide..to * self.wide])
    }
    /// One layer of one row.
    #[inline]
    fn layer(&self, row: usize, l: usize) -> &[u8] {
        if l == 0 {
            return self.firsts(row, row + 1);
        }
        let at = (row * (self.shape.bits - 1) + l - 1) * self.wide;
        self.rest.as_ref().map_or(&[], |b| &b[at..at + self.wide])
    }
    fn write(&mut self, at: usize, n: &New, c: &Code) {
        let (wide, more) = (self.wide, self.wide * (self.shape.bits - 1));
        if let Some(m) = &mut self.first {
            m[at * wide..(at + 1) * wide].copy_from_slice(&c.layers[..wide]);
        }
        if let Some(m) = &mut self.rest {
            m[at * more..(at + 1) * more].copy_from_slice(&c.layers[wide..]);
        }
        self.metas_mut()[at] = Row { chunk: n.chunk as u32, item: n.item | if n.picture { PICTURE } else { 0 }, first: f16::from_f32(c.first).to_bits(), whole: f16::from_f32(c.whole).to_bits() };
    }
    fn move_row(&mut self, from: usize, to: usize) {
        for (m, one) in [(&mut self.first, self.wide), (&mut self.rest, self.wide * (self.shape.bits - 1)), (&mut self.meta, ROW)] {
            if let Some(m) = m {
                m.copy_within(from * one..(from + 1) * one, to * one);
            }
        }
    }
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter().map(|x| x / n).collect()
}

/// A vector in bits.
struct Code {
    /// Layer after layer, the one that says most first.
    layers: Vec<u8>,
    first: f32,
    whole: f32,
}

/// Rounds a (turned, unit) vector to `bits` a number, with the step that keeps its direction best.
fn code(v: &[f32], bits: usize) -> Code {
    let n = v.len();
    let most = ((1u32 << bits) - 1) as f32;
    let middle = most / 2.0;
    let spread = 1.0 / (n as f32).sqrt();
    let round = |x: f32, step: f32| (x / step + middle).round().clamp(0.0, most);
    let mut best = (f32::MIN, spread);
    if bits > 1 {
        // the best step depends on how the numbers are spread: try those that can be
        let widest = v.iter().fold(0f32, |m, x| m.max(x.abs()));
        for i in 1..=14 {
            let step = widest / middle * i as f32 / 14.0;
            let (mut dot, mut norm) = (0f32, 0f32);
            for x in v {
                let c = round(*x, step) - middle;
                dot += c * x;
                norm += c * c;
            }
            let like = dot / norm.sqrt();
            if like > best.0 {
                best = (like, step);
            }
        }
    }
    let wide = n / 8;
    let mut layers = vec![0u8; wide * bits];
    let (mut dot, mut signs) = (0f32, 0f32);
    for (i, x) in v.iter().enumerate() {
        let u = if bits == 1 { (*x > 0.0) as u32 } else { round(*x, best.1) as u32 };
        for l in 0..bits {
            layers[l * wide + i / 8] |= (((u >> (bits - 1 - l)) & 1) as u8) << (i % 8);
        }
        dot += (u as f32 - middle) * x;
        signs += if u >> (bits - 1) & 1 == 1 { 0.5 * x } else { -0.5 * x };
    }
    // so that a vector compared with itself gives 1
    Code { layers, first: 1.0 / signs.max(1e-9), whole: 1.0 / dot.max(1e-9) }
}

/// A question's numbers in layers of bits too, so that comparing is counting bits.
struct Asked {
    layers: Vec<u8>,
    bits: usize,
    low: f32,
    step: f32,
    sum: f32,
}

impl Asked {
    fn new(q: &[f32], bits: usize) -> Asked {
        let (low, high) = q.iter().fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        let most = ((1u32 << bits) - 1) as f32;
        let step = ((high - low) / most).max(1e-12);
        let wide = q.len() / 8;
        let mut layers = vec![0u8; wide * bits];
        for (i, x) in q.iter().enumerate() {
            let u = ((x - low) / step).round().clamp(0.0, most) as u32;
            for l in 0..bits {
                layers[l * wide + i / 8] |= (((u >> l) & 1) as u8) << (i % 8);
            }
        }
        Asked { layers, bits, low, step, sum: q.iter().sum() }
    }
    /// The sum of the question's numbers where `row` has a bit.
    #[inline]
    fn over(&self, row: &[u8], count: Count) -> f32 {
        let (weighted, set) = unsafe { count(row, &self.layers, self.bits) };
        self.low * set as f32 + self.step * weighted as f32
    }
}

/// For one layer of a row and the layers of a question: the bits they share, each layer worth twice the one
/// before, and the bits of the row.
type Count = unsafe fn(&[u8], &[u8], usize) -> (u32, u32);

unsafe fn count_any(row: &[u8], ask: &[u8], bits: usize) -> (u32, u32) {
    count_plain(row, ask, bits)
}
#[inline(always)]
fn count_plain(row: &[u8], ask: &[u8], bits: usize) -> (u32, u32) {
    let one = |x: &[u8]| u64::from_ne_bytes(x.try_into().unwrap_or_default());
    let set = row.chunks_exact(8).map(|x| one(x).count_ones()).sum();
    let mut sum = 0;
    for l in 0..bits {
        let a = &ask[l * row.len()..(l + 1) * row.len()];
        sum += row.chunks_exact(8).zip(a.chunks_exact(8)).map(|(x, y)| (one(x) & one(y)).count_ones()).sum::<u32>() << l;
    }
    (sum, set)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn count_neon(row: &[u8], ask: &[u8], bits: usize) -> (u32, u32) {
    use std::arch::aarch64::*;
    let n = row.len();
    debug_assert!(n.is_multiple_of(8) && ask.len() == n * bits);
    // counts of up to 31 blocks fit in a byte
    if !n.is_multiple_of(16) || n > 31 * 16 {
        return count_plain(row, ask, bits);
    }
    unsafe {
        let (r, a) = (row.as_ptr(), ask.as_ptr());
        let mut set = vdupq_n_u8(0);
        for i in (0..n).step_by(16) {
            set = vaddq_u8(set, vcntq_u8(vld1q_u8(r.add(i))));
        }
        let mut sum = 0;
        for l in 0..bits {
            let a = a.add(l * n);
            let mut c = vdupq_n_u8(0);
            for i in (0..n).step_by(16) {
                c = vaddq_u8(c, vcntq_u8(vandq_u8(vld1q_u8(r.add(i)), vld1q_u8(a.add(i)))));
            }
            sum += (vaddlvq_u8(c) as u32) << l;
        }
        (sum, vaddlvq_u8(set) as u32)
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,popcnt")]
unsafe fn count_avx2(row: &[u8], ask: &[u8], bits: usize) -> (u32, u32) {
    use std::arch::x86_64::*;
    let n = row.len();
    debug_assert!(n.is_multiple_of(8) && ask.len() == n * bits);
    if !n.is_multiple_of(32) || n > 31 * 32 {
        return count_plain(row, ask, bits);
    }
    unsafe {
        let table = _mm256_setr_epi8(0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4);
        let low = _mm256_set1_epi8(15);
        let count = |x: __m256i| _mm256_add_epi8(_mm256_shuffle_epi8(table, _mm256_and_si256(x, low)), _mm256_shuffle_epi8(table, _mm256_and_si256(_mm256_srli_epi16::<4>(x), low)));
        let total = |x: __m256i| {
            let s = _mm256_sad_epu8(x, _mm256_setzero_si256());
            (_mm256_extract_epi64::<0>(s) + _mm256_extract_epi64::<1>(s) + _mm256_extract_epi64::<2>(s) + _mm256_extract_epi64::<3>(s)) as u32
        };
        let (r, a) = (row.as_ptr(), ask.as_ptr());
        let mut set = _mm256_setzero_si256();
        for i in (0..n).step_by(32) {
            set = _mm256_add_epi8(set, count(_mm256_loadu_si256(r.add(i).cast())));
        }
        let mut sum = 0;
        for l in 0..bits {
            let a = a.add(l * n);
            let mut c = _mm256_setzero_si256();
            for i in (0..n).step_by(32) {
                c = _mm256_add_epi8(c, count(_mm256_and_si256(_mm256_loadu_si256(r.add(i).cast()), _mm256_loadu_si256(a.add(i).cast()))));
            }
            sum += total(c) << l;
        }
        (sum, total(set))
    }
}

fn counter() -> Count {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return count_neon;
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("popcnt") {
        return count_avx2;
    }
    count_any
}

/// Turns vectors, all in the same way, so that what they say is spread evenly over their numbers. Lengths and
/// likeness stay as they are. Made of sign changes and Hadamard steps: quick, and nothing has to be stored.
struct Turn {
    n: usize,
    /// The largest power of two that fits.
    step: usize,
    signs: Vec<f32>,
    on: bool,
}
const ROUNDS: usize = 3;

impl Turn {
    fn new(n: usize, on: bool) -> Turn {
        // the same for everyone and every start: what is kept depends on it
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut signs = Vec::with_capacity(n * ROUNDS);
        for _ in 0..n * ROUNDS {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            signs.push(if x >> 40 & 1 == 1 { 1.0 } else { -1.0 });
        }
        Turn { n, step: if n.is_power_of_two() { n } else { n.next_power_of_two() / 2 }, signs, on }
    }
    /// Made unit length, filled up with zeros and turned.
    fn unit(&self, v: &[f32]) -> Vec<f32> {
        let mut x = unit(v);
        x.resize(self.n, 0.0);
        if self.on {
            for r in 0..ROUNDS {
                x.iter_mut().zip(&self.signs[r * self.n..]).for_each(|(x, s)| *x *= s);
                hadamard(&mut x[..self.step]);
                if self.step < self.n {
                    hadamard(&mut x[self.n - self.step..]);
                }
            }
        }
        x
    }
    fn back(&self, x: &mut [f32]) {
        if self.on {
            for r in (0..ROUNDS).rev() {
                if self.step < self.n {
                    hadamard(&mut x[self.n - self.step..]);
                }
                hadamard(&mut x[..self.step]);
                x.iter_mut().zip(&self.signs[r * self.n..]).for_each(|(x, s)| *x *= s);
            }
        }
    }
}

/// The Hadamard transform, in place. It undoes itself.
fn hadamard(x: &mut [f32]) {
    let n = x.len();
    let mut h = 1;
    while h < n {
        for part in x.chunks_exact_mut(h * 2) {
            let (a, b) = part.split_at_mut(h);
            for (a, b) in a.iter_mut().zip(b) {
                (*a, *b) = (*a + *b, *a - *b);
            }
        }
        h *= 2;
    }
    let s = 1.0 / (n as f32).sqrt();
    x.iter_mut().for_each(|x| *x *= s);
}

/// Rows of one item that lie side by side, as those of a book or a film do: how alike they all are, and the best `N`.
struct Run<const N: usize> {
    item: u32,
    all: Sums,
    best: [Hit; N],
    kept: usize,
    /// The least of those kept, once there are `N`.
    least: usize,
}
impl<const N: usize> Run<N> {
    fn new() -> Run<N> {
        Run { item: u32::MAX, all: Sums::default(), best: [Hit::default(); N], kept: 0, least: 0 }
    }
    #[inline]
    fn begin(&mut self, item: u32) {
        (self.item, self.all, self.kept) = (item, Sums::default(), 0);
    }
    #[inline]
    fn see(&mut self, h: Hit) {
        self.all.see(h.score);
        if self.kept < N {
            self.best[self.kept] = h;
            self.kept += 1;
        } else if h.score > self.best[self.least].score {
            self.best[self.least] = h;
        } else {
            return;
        }
        if self.kept == N {
            self.least = (0..N).min_by(|a, b| self.best[*a].score.total_cmp(&self.best[*b].score)).unwrap_or(0);
        }
    }
}

/// From so many texts or pictures on, an item's own ones are left out where it is held against the others.
const MANY: usize = 8;

/// The best few so far, and how alike all were.
struct Top {
    k: usize,
    hits: Vec<Hit>,
    floor: f32,
    all: Sums,
    own: Vec<(u32, Sums)>,
}
impl Top {
    fn new(k: usize) -> Top {
        Top { k, hits: vec![], floor: f32::MIN, all: Sums::default(), own: vec![] }
    }
    #[inline]
    fn take<const N: usize>(&mut self, r: &Run<N>) {
        self.all.add(&r.all);
        let from = self.hits.len();
        self.hits.extend(r.best[..r.kept].iter().filter(|h| h.score > self.floor));
        if self.hits.len() > from {
            if r.all.count >= MANY {
                self.own.push((r.item, r.all));
            }
            if self.hits.len() >= self.k * 2 + 64 {
                self.cut();
            }
        }
    }
    fn cut(&mut self) {
        if self.hits.len() > self.k {
            self.hits.select_nth_unstable_by(self.k - 1, |a, b| b.score.total_cmp(&a.score));
            self.hits.truncate(self.k);
            self.floor = self.hits.last().map_or(f32::MIN, |h| h.score);
        }
    }
    fn join(mut self, other: Top) -> Top {
        self.hits.extend(other.hits);
        self.own.extend(other.own);
        self.all.add(&other.all);
        self.cut();
        self
    }
    fn done(mut self) -> Vec<Hit> {
        self.hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score));
        self.hits.truncate(self.k);
        self.hits
    }
}

/// The best of each item, at most `k`, the nearest first.
fn one_each(hits: &mut Vec<Hit>, k: usize) {
    hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
    let mut seen = HashSet::with_capacity(hits.len());
    hits.retain(|h| seen.insert(h.item));
    hits.truncate(k);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    fn random(rng: &mut StdRng, dims: usize) -> Vec<f32> {
        unit(&(0..dims).map(|_| rng.random::<f32>() + rng.random::<f32>() - 1.0).collect::<Vec<_>>())
    }
    /// Near a point, as passages on one subject are.
    fn near(rng: &mut StdRng, to: &[f32], how: f32) -> Vec<f32> {
        let r = random(rng, to.len());
        unit(&to.iter().zip(r).map(|(a, b)| a * how + b * (1.0 - how)).collect::<Vec<_>>())
    }
    fn dot(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(a, b)| a * b).sum()
    }
    fn fill(v: &Vectors, all: &[Vec<f32>], picture: impl Fn(usize) -> bool) {
        v.put(&all.iter().enumerate().map(|(i, x)| New { chunk: i as u64 + 1, item: i as u32, picture: picture(i), vector: x }).collect::<Vec<_>>()).unwrap();
    }

    #[test]
    fn turning_keeps_likeness_and_can_be_undone() {
        let mut rng = StdRng::seed_from_u64(1);
        for n in [64, 192, 768] {
            let t = Turn::new(n, true);
            let (a, b) = (random(&mut rng, n), random(&mut rng, n));
            let (x, y) = (t.unit(&a), t.unit(&b));
            assert!((dot(&a, &b) - dot(&x, &y)).abs() < 1e-4);
            let mut z = x.clone();
            t.back(&mut z);
            assert!(z.iter().zip(&a).all(|(p, q)| (p - q).abs() < 1e-4));
            // one number that says it all is spread out
            let mut one = vec![0.0; n];
            one[3] = 1.0;
            assert!(t.unit(&one).iter().all(|x| x.abs() < 0.6));
        }
    }

    #[test]
    fn counts_bits_alike_on_every_path() {
        let mut rng = StdRng::seed_from_u64(2);
        for n in [8usize, 24, 32, 64, 96, 128, 520, 1024] {
            let row: Vec<u8> = (0..n).map(|_| rng.random()).collect();
            let ask: Vec<u8> = (0..n * 8).map(|_| rng.random()).collect();
            assert_eq!(unsafe { counter()(&row, &ask, 8) }, count_plain(&row, &ask, 8));
        }
        let full = vec![255u8; 480];
        assert_eq!(unsafe { counter()(&full, &full, 1) }, (3840, 3840));
    }

    #[test]
    fn scores_come_close_to_the_true_ones() {
        let mut rng = StdRng::seed_from_u64(3);
        // numbers of very different size, as models give them
        let skew = |rng: &mut StdRng| -> Vec<f32> { unit(&random(rng, 768).iter().enumerate().map(|(i, x)| x * if i % 50 == 0 { 8.0 } else { 1.0 }).collect::<Vec<_>>()) };
        let all: Vec<Vec<f32>> = (0..400).map(|_| skew(&mut rng)).collect();
        for (bits, off) in [(1, 0.05), (2, 0.022), (4, 0.006), (8, 0.002)] {
            let d = tempfile::tempdir().unwrap();
            let (v, _) = Vectors::open(d.path(), "m", Shape::new(768, bits)).unwrap();
            fill(&v, &all, |_| false);
            let (mut sum, mut n) = (0.0, 0);
            for _ in 0..20 {
                let q = skew(&mut rng);
                for h in v.search(&q, 400, false, &|_| true).texts {
                    sum += (h.score - dot(&q, &all[h.item as usize])).powi(2);
                    n += 1;
                }
            }
            let error = (sum / n as f32).sqrt();
            assert!(n == 8000 && error < off, "{bits} bits: off by {error}");
            let itself = v.search(&all[7], 1, false, &|_| true).texts[0];
            assert!(itself.item == 7 && (itself.score - 1.0).abs() < 0.02, "{itself:?}");
            let back = v.vector(8).unwrap();
            assert!(dot(&back, &all[7]) > [0.0, 0.78, 0.92, 0.0, 0.99, 0.0, 0.0, 0.0, 0.999][bits], "{bits} bits: {}", dot(&back, &all[7]));
        }
    }

    #[test]
    fn the_first_look_finds_the_near_ones() {
        let d = tempfile::tempdir().unwrap();
        let (v, _) = Vectors::open(d.path(), "m", Shape::new(256, 4)).unwrap();
        let mut rng = StdRng::seed_from_u64(8);
        let subjects: Vec<Vec<f32>> = (0..200).map(|_| random(&mut rng, 256)).collect();
        let all: Vec<Vec<f32>> = (0..20_000).map(|i| near(&mut rng, &subjects[i % 200], 0.6)).collect();
        fill(&v, &all, |i| i % 5 == 0);
        let mut same = 0;
        for about in &subjects[..50] {
            let q = near(&mut rng, about, 0.6);
            let (a, b) = (v.search(&q, 10, false, &|_| true), v.search(&q, 10, true, &|_| true));
            same += a.texts.iter().filter(|h| b.texts.contains(h)).count();
            assert!(b.pictures.iter().all(|h| h.item % 5 == 0) && b.texts.iter().all(|h| h.item % 5 != 0) && a.pictures.len() == 10);
            for (picture, n) in [(false, 16_000), (true, 4000)] {
                let (a, b) = (a.spread(picture, 1), b.spread(picture, 1));
                assert!((a.mean - b.mean).abs() < 0.01 && (a.deviation - b.deviation).abs() < 0.01, "{a:?} {b:?}");
                assert_eq!((a.count, a.others, b.count, b.others), (n, n, n, n));
            }
        }
        assert!(same >= 480, "{same} of 500");
    }

    #[test]
    fn a_film_is_held_against_everything_but_itself_and_counts_once() {
        let d = tempfile::tempdir().unwrap();
        let (v, _) = Vectors::open(d.path(), "m", Shape::new(256, 2)).unwrap();
        let mut rng = StdRng::seed_from_u64(10);
        let (rabbits, lecture) = (random(&mut rng, 256), random(&mut rng, 256));
        // two films of 100 moments, all of each much alike, and 5000 passages between them
        let film = |rng: &mut StdRng, of: &[f32]| (0..100).map(|_| near(rng, of, 0.7)).collect::<Vec<_>>();
        let all = [film(&mut rng, &rabbits), (0..5000).map(|_| random(&mut rng, 256)).collect(), film(&mut rng, &lecture)].concat();
        let of = |i: usize| if i < 100 { 1 } else if i < 5100 { 10 + i as u32 / 5 } else { 2 };
        v.put(&all.iter().enumerate().map(|(i, x)| New { chunk: i as u64 + 1, item: of(i), picture: of(i) < 10, vector: x }).collect::<Vec<_>>()).unwrap();
        let q = near(&mut rng, &rabbits, 0.7);
        for quick in [false, true] {
            let f = v.search(&q, 300, quick, &|_| true);
            assert_eq!(f.pictures.iter().map(|h| h.item).collect::<Vec<_>>(), [1, 2], "each once");
            assert_eq!(f.texts.len(), 300);
            let best = (0..100).max_by(|a, b| dot(&q, &all[*a]).total_cmp(&dot(&q, &all[*b]))).unwrap();
            assert!(f.pictures[0].score > dot(&q, &all[best]) - 0.06, "its best moment: {} of {}", f.pictures[0].score, dot(&q, &all[best]));
            let (own, other) = (f.spread(true, 1), f.spread(true, 2));
            assert_eq!((own.count, own.others, other.others), (200, 100, 100));
            assert!(own.mean < 0.1 && own.deviation < 0.09 && other.mean > 0.4, "{own:?} {other:?}");
            assert_eq!(f.spread(false, 12).others, 5000, "a few passages do not matter");
        }
        // several of one, when they are asked for
        let f = v.within(&q, 5, &|i| i == 1);
        assert!(f.pictures.len() == 5 && f.pictures.iter().all(|h| h.item == 1) && f.texts.is_empty());
    }

    #[test]
    fn keeps_replaces_removes_and_filters() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(9);
        let x: Vec<Vec<f32>> = (0..40_001).map(|_| random(&mut rng, 64)).collect();
        let shape = Shape::new(64, 4);
        let first = |v: &Vectors, c: usize| v.search(&x[c], 1, false, &|_| true).texts[0].chunk;
        {
            let (v, dropped) = Vectors::open(d.path(), "m", shape).unwrap();
            assert!(!dropped);
            v.put(&(1..=40_000).map(|i| New { chunk: i as u64, item: i as u32 / 10, picture: false, vector: &x[i] }).collect::<Vec<_>>()).unwrap();
            assert_eq!(first(&v, 77), 77);
            v.put(&[New { chunk: 77, item: 7, picture: false, vector: &x[5] }]).unwrap();
            assert_eq!(v.len(), 40_000);
            v.remove(&(1000..31_000).collect::<Vec<_>>());
            v.remove(&[5]);
            assert_eq!(first(&v, 5), 77);
            assert_ne!(v.search(&x[5], 1, false, &|i| i != 7).texts[0].chunk, 77);
            assert!(v.tidy().unwrap());
            assert_eq!(v.inner.read().rows, 9999);
            // a new one makes room for many, which is given back when they do not come
            v.put(&[New { chunk: 40_001, item: 4000, picture: false, vector: &x[1] }]).unwrap();
            v.remove(&[40_001]);
            assert!(v.inner.read().room > 11_000 && !v.tidy().unwrap() && v.inner.read().room == 10_000);
            for c in [1usize, 999, 31_000, 40_000] {
                assert_eq!(first(&v, c), c as u64);
            }
            v.flush().unwrap();
        }
        let (v, dropped) = Vectors::open(d.path(), "m", shape).unwrap();
        assert!(!dropped && v.len() == 9999 && !v.has(5));
        assert_eq!(first(&v, 40_000), 40_000);
        assert_eq!(std::fs::metadata(v.dir().join("rest")).unwrap().len(), 10_000 * 8 * 3);
        // another model, or other bits: nothing of the old one may be compared with it, and a search that still goes on
        // in the old one ends as it should
        assert!(Vectors::open(d.path(), "other", shape).unwrap().1);
        let (new, dropped) = Vectors::open(d.path(), "other", Shape::new(64, 2)).unwrap();
        assert!(dropped && new.is_empty());
        assert_eq!(first(&v, 40_000), 40_000);
    }
}
