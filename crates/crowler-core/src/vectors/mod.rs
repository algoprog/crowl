//! The vectors of passages and pictures, small and quick to compare, however many there are.
//!
//! Each number of a vector is kept in a few bits, 2 as set (`bits`). The newest vectors lie in files that can be changed
//! (`fresh`), and a search compares with every one of them. When they are many, they are sorted into a part of their own
//! (`sort`), a file that never changes, where near ones lie together: of that a search reads only the nearest lists
//! (`part`). Small parts are put together into larger ones, so that there are never many. Nothing of all this has to
//! fit in memory, and there is nothing to read when it is opened: the files are mapped, and the system keeps in memory
//! what is used. A million passages of 768 numbers take 217 MB.

mod bits;
mod fresh;
mod part;
mod sort;

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use parking_lot::{Mutex, RwLock, RwLockWriteGuard};
use rayon::prelude::*;

pub use crate::best::Hit;
use crate::best::{Sums, Top};
use crate::items::Sieve;
use bits::{Asked, MARKED, Turn, add_layer, code, unit};
use fresh::Fresh;
use part::{Middle, Part};
use sort::{Copied, Source};

/// Bits kept of the question's own numbers for the first look, and for comparing whole with rows of so many bits:
/// enough that it is the rows that say how exact it is.
const ASK_FIRST: usize = 2;
const fn ask_whole(bits: usize) -> usize {
    [4, 4, 6, 8][if bits < 3 { bits } else { 3 }]
}
/// Rows looked at together by one thread, at most.
const BLOCK: usize = 1024;
/// Rows here and there that tell how alike a question and everything are: so many texts, and so many pictures.
const SOME: usize = 1024;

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
    /// Bytes on the disk for one vector.
    pub fn bytes(&self) -> usize {
        self.layer() * self.bits + ROW
    }
}

/// What a row is of.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Row {
    /// The passage's number, but for its highest part. 0: not in use.
    chunk: u32,
    /// The highest bit says that it is a picture.
    item: u32,
    /// The scales of the first layer and of all, as half floats.
    first: u16,
    whole: u16,
    /// Where the item is from and its kind, so that a filter by these need not look elsewhere.
    src: u16,
    kind: u8,
    high: u8,
}
const ROW: usize = std::mem::size_of::<Row>();
const PICTURE: u32 = 1 << 31;

impl Row {
    /// As it stands in a file.
    fn read(b: &[u8; ROW]) -> Row {
        // nothing but numbers, side by side
        unsafe { std::ptr::read_unaligned(b.as_ptr().cast()) }
    }
    #[inline]
    fn chunk(&self) -> u64 {
        (self.high as u64) << 32 | self.chunk as u64
    }
    #[inline]
    fn used(&self) -> bool {
        self.chunk != 0 || self.high != 0
    }
    #[inline]
    fn item(&self) -> u32 {
        self.item & !PICTURE
    }
    #[inline]
    fn picture(&self) -> bool {
        self.item & PICTURE != 0
    }
    /// Its kind and its source as bits; some sources share one.
    fn kinds(&self) -> u32 {
        1 << (self.kind & 31)
    }
    fn sources(&self) -> u32 {
        1 << (self.src & 31)
    }
}
/// A scale made a number again. They are never so small that this would not do.
#[inline]
fn scale(half: u16) -> f32 {
    f32::from_bits(((half as u32) << 13) + 0x3800_0000)
}
/// What a bit in a layer is worth beside the others.
#[inline]
fn worth(bits: usize, layer: usize) -> f32 {
    (1u32 << (bits - 1 - layer)) as f32
}
/// Every how manyth of so many rows tells for the others, and how many that makes.
fn step(rows: usize) -> usize {
    rows.div_ceil(SOME).max(1)
}
fn sampled(rows: usize) -> usize {
    rows.div_ceil(step(rows))
}

/// Which row of each such step it is. Not always the same place in it: of what comes in turns only one kind would be seen.
fn told(nth: usize, rows: usize) -> usize {
    let (step, from) = (step(rows), nth * step(rows));
    from + (nth as u32).wrapping_mul(0x9e37_79b9) as usize % step.min(rows - from).max(1)
}

/// Rows that lie side by side: what they are, their first layers, and the other layers of each.
#[derive(Clone, Copy)]
struct Block<'a> {
    rows: &'a [Row],
    first: &'a [u8],
    rest: &'a [u8],
    /// The part they lie in, which knows what is gone, and which row of it is the first.
    of: Option<(&'a Part, usize)>,
}
impl<'a> Block<'a> {
    #[inline]
    fn here(&self, i: usize) -> bool {
        self.rows[i].used() && self.of.is_none_or(|(p, from)| !p.is_gone(from + i))
    }
    /// The first layer of a row, and the others.
    #[inline]
    fn layers(&self, i: usize) -> (&'a [u8], &'a [u8]) {
        let (wide, more) = (self.first.len() / self.rows.len(), self.rest.len() / self.rows.len());
        (&self.first[i * wide..(i + 1) * wide], &self.rest[i * more..(i + 1) * more])
    }
}

/// How alike the question and everything else are: what "alike" means differs by model, and between text and pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spread {
    /// All texts that could have been found, or all pictures.
    pub count: usize,
    /// Those that `mean` and `deviation` are of.
    pub others: usize,
    pub mean: f32,
    pub deviation: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    /// The nearest first, each item once.
    pub texts: Vec<Hit>,
    pub pictures: Vec<Hit>,
    /// Of texts, and of pictures: how many could have been found, and how alike they are.
    count: [f64; 2],
    all: [Sums; 2],
    /// Of items with many of them, by number.
    own: [HashMap<u32, Sums>; 2],
}

/// From so many texts or pictures on, an item's own ones are left out where it is held against the others.
const MANY: f64 = 8.0;

impl Found {
    /// How alike the question and everything but one item are. The moments of a film and the passages of a book are much
    /// alike: measured by each other, none of them would stand out.
    pub fn spread(&self, picture: bool, item: u32) -> Spread {
        let all = &self.all[picture as usize];
        let others = self.own[picture as usize].get(&item).map_or(*all, |own| all.without(own));
        Spread { count: self.count[picture as usize].round() as usize, others: others.count.round() as usize, mean: others.mean() as f32, deviation: others.deviation() as f32 }
    }

    /// Whether anything was compared.
    pub fn any(&self) -> bool {
        self.count.iter().any(|n| *n > 0.0)
    }

    fn new([texts, pictures]: [Top; 2], some: [Vec<Sample>; 2]) -> Found {
        let mut f = Found { texts: texts.done(), pictures: pictures.done(), ..Default::default() };
        for (kind, some) in some.iter().enumerate() {
            let hits = if kind == 0 { &f.texts } else { &f.pictures };
            let may: f64 = some.iter().filter(|s| s.may).map(|s| s.times).sum();
            // when a filter lets only few of them through, all the others tell better what is usual
            let few = some.iter().filter(|s| s.may).count() < 128 && some.iter().any(|s| s.times > 1.0);
            let of: HashSet<u32> = hits.iter().map(|h| h.item).collect();
            for s in some.iter().filter(|s| s.may || few) {
                f.all[kind].see(s.score as f64, s.times);
                if of.contains(&s.item) {
                    f.own[kind].entry(s.item).or_default().see(s.score as f64, s.times);
                }
            }
            f.own[kind].retain(|_, o| o.count >= MANY);
            f.count[kind] = may.max(hits.len() as f64);
        }
        f
    }
}

/// What a search may find.
#[derive(Clone, Copy)]
pub struct Only<'a> {
    /// A bit for each kind.
    pub kinds: u32,
    /// For each source by its number, whether it may. None: all.
    pub sources: Option<&'a [bool]>,
    /// What cannot be told by kind and source. It is asked as late as can be.
    pub item: Option<&'a dyn Late>,
}
/// Knows of an item whether it may be found.
pub trait Late: Sync {
    fn may(&self, item: u32) -> bool;
    /// These will be asked about soon.
    fn expect(&self, _items: &mut dyn Iterator<Item = u32>) {}
    /// What says it of most items at once, when very many will be asked about.
    fn sieve(&self) -> Option<Sieve> {
        None
    }
}
impl<F: Fn(u32) -> bool + Sync> Late for F {
    fn may(&self, item: u32) -> bool {
        self(item)
    }
}
impl Only<'_> {
    pub const ALL: Only<'static> = Only { kinds: u32::MAX, sources: None, item: None };
    #[inline]
    fn row(&self, r: &Row) -> bool {
        self.kinds & r.kinds() != 0 && self.sources.is_none_or(|s| s.get(r.src as usize).copied().unwrap_or(false))
    }
    #[inline]
    fn item(&self, r: &Row) -> bool {
        self.item.is_none_or(|l| l.may(r.item()))
    }
    /// The sources that may, as bits of which some share one.
    fn source_bits(&self) -> u32 {
        self.sources.map_or(u32::MAX, |s| s.iter().enumerate().filter(|(_, may)| **may).fold(0, |bits, (i, _)| bits | 1 << (i & 31)))
    }
}

pub struct New<'a> {
    pub chunk: u64,
    pub item: u32,
    pub picture: bool,
    pub src: u16,
    pub kind: u8,
    pub vector: &'a [f32],
}

/// A question, ready to be compared with rows.
struct Question {
    whole: Asked<'static>,
    first: Asked<'static>,
    /// What a bit in each layer is worth.
    worth: Vec<f32>,
}
impl Question {
    fn new(q: &[f32], bits: usize) -> Question {
        Question { whole: Asked::new(q, ask_whole(bits)), first: Asked::new(q, ASK_FIRST), worth: (0..bits).map(|l| worth(bits, l)).collect() }
    }
    /// A row by all of its layers.
    #[inline]
    fn whole(&self, r: &Row, (first, rest): (&[u8], &[u8])) -> f32 {
        let mut s = self.worth[0] * self.whole.pull(first);
        for (w, l) in self.worth[1..].iter().zip(rest.chunks_exact(first.len())) {
            s += w * self.whole.pull(l);
        }
        s * scale(r.whole)
    }
}

struct Inner {
    fresh: Fresh,
    parts: Arc<Vec<Arc<Part>>>,
}

pub struct Vectors {
    dir: PathBuf,
    stamp: u64,
    shape: Shape,
    turn: Turn,
    inner: RwLock<Inner>,
    /// One sorts at a time, and only it changes which parts there are.
    sorting: Mutex<()>,
    /// The number the next part gets.
    next: AtomicU32,
    unsure: AtomicBool,
}

/// The parts there are, by number.
const PARTS: &str = "parts";
/// Says that rows are on their way from the newest to a part, and may be in both.
const MOVING: &str = "moving";
/// Says that nobody has compared them yet with what is known elsewhere, since `unsure`.
const UNSURE: &str = "unsure";
/// Rows of a part at most: sorting more would take too much memory, and too much room beside the old ones.
const LARGEST: usize = 1 << 27;

fn write_parts(dir: &Path, parts: &[Arc<Part>]) -> Result<()> {
    let beside = dir.join("parts.new");
    // Windows only writes down to the disk what was opened to be written
    let mut f = std::fs::File::create(&beside)?;
    f.write_all(parts.iter().map(|p| p.number.to_string()).collect::<Vec<_>>().join("\n").as_bytes())?;
    f.sync_all()?;
    drop(f);
    Ok(std::fs::rename(beside, dir.join(PARTS))?)
}

impl Vectors {
    /// Opens the vectors of one model. Those of another (another `model`, or another shape) are thrown away: they
    /// cannot be compared, and are made again from the kept text. Says whether that happened. `of`: the source and kind
    /// of an item, asked for vectors that an older Crowler kept.
    pub fn open(dir: &Path, model: &str, shape: Shape, of: &dyn Fn(u32) -> (u16, u8)) -> Result<(Vectors, bool)> {
        ensure!(shape.dims > 0 && shape.dims <= 8192, "a vector of {} numbers", shape.dims);
        let stamp = crate::model::hash64(&[model, &format!("{shape:?}")]);
        // a folder for each: a search may still read from the files of the one before, which must not shrink under it
        let all = dir;
        let dir = &all.join(format!("{stamp:016x}"));
        let new = !dir.join("head").exists();
        std::fs::create_dir_all(dir)?;
        let mut others = false;
        for f in std::fs::read_dir(all)?.flatten().map(|f| f.path()).filter(|f| f != dir) {
            others = true;
            // Windows keeps what is still read from; it goes the next time
            _ = if f.is_dir() { std::fs::remove_dir_all(f) } else { std::fs::remove_file(f) };
        }
        let (fresh, before) = Fresh::open(dir, stamp, shape, of)?;
        let said = match std::fs::read_to_string(dir.join(PARTS)) {
            Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
            said => said.context("which vectors there are cannot be read")?,
        };
        let said: Vec<u32> = said.lines().filter_map(|l| l.parse().ok()).collect();
        let mut parts = vec![];
        for n in &said {
            match Part::open(dir, *n, stamp, shape) {
                Ok(p) => parts.push(Arc::new(p)),
                // it is there, and may be read the next time
                Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() != ErrorKind::NotFound) => return Err(e),
                Err(e) => tracing::warn!("a part of the vectors is lost, and is learned again: {e:#}"),
            }
        }
        let mut next = said.iter().max().map_or(1, |n| n + 1);
        for f in std::fs::read_dir(dir)?.flatten() {
            // left over from sorting that was cut off, or still read from when it was to go
            let name = f.file_name().to_string_lossy().into_owned();
            if let Some(n) = name.strip_prefix("part-").or(name.strip_prefix("gone-"))
                && !parts.iter().any(|p| n == p.number.to_string())
                && std::fs::remove_file(f.path()).is_err()
            {
                next = next.max(n.parse().map_or(0, |n: u32| n + 1));
            }
        }
        if dir.join(MOVING).exists() {
            // those among the newest are the later ones, if they are not the same
            let these: Vec<u64> = fresh.of_chunk.keys().copied().collect();
            parts.iter().for_each(|p| p.take_out(&p.find(&these)));
            std::fs::remove_file(dir.join(MOVING))?;
        }
        let unsure = new || before || parts.len() < said.len() || dir.join(UNSURE).exists();
        if unsure {
            std::fs::write(dir.join(UNSURE), "")?;
        }
        if parts.len() < said.len() {
            write_parts(dir, &parts)?;
        }
        Ok((Vectors { dir: dir.to_path_buf(), stamp, shape, turn: Turn::new(shape.layer() * 8, shape.turned), inner: RwLock::new(Inner { fresh, parts: Arc::new(parts) }), sorting: Mutex::new(()), next: AtomicU32::new(next), unsure: AtomicBool::new(unsure) }, others))
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }
    pub fn len(&self) -> usize {
        let i = self.inner.read();
        i.fresh.of_chunk.len() + i.parts.iter().map(|p| p.len()).sum::<usize>()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn dir(&self) -> &Path {
        &self.dir
    }
    fn parts(&self) -> Arc<Vec<Arc<Part>>> {
        self.inner.read().parts.clone()
    }
    /// They are new, were kept by an older Crowler, or a part is lost: which passages they are of has to be compared with
    /// what is known elsewhere.
    pub fn unsure(&self) -> bool {
        self.unsure.load(Ordering::Relaxed)
    }
    /// That is done.
    pub fn sure(&self) -> Result<()> {
        if self.unsure.swap(false, Ordering::Relaxed) {
            std::fs::remove_file(self.dir.join(UNSURE))?;
        }
        Ok(())
    }
    /// Those of these passages that have a vector.
    pub fn having(&self, chunks: &[u64]) -> HashSet<u64> {
        let (mut all, parts) = { let i = self.inner.read(); (chunks.iter().copied().filter(|c| i.fresh.of_chunk.contains_key(c)).collect::<HashSet<_>>(), i.parts.clone()) };
        parts.iter().for_each(|p| all.extend(p.find(chunks).into_iter().map(|x| x.0)));
        all
    }
    #[cfg(test)]
    pub fn has(&self, chunk: u64) -> bool {
        self.having(&[chunk]).len() == 1
    }

    /// Adds vectors, or replaces those of the same passage. Longer ones are cut to the kept size.
    pub fn put(&self, new: &[New]) -> Result<()> {
        let shape = self.shape;
        let coded = new
            .par_iter()
            .map(|n| {
                ensure!(n.vector.len() >= shape.dims, "a vector of {} numbers where {} are kept", n.vector.len(), shape.dims);
                ensure!(n.chunk > 0 && n.chunk < sort::CHUNKS && n.item < PICTURE, "too many passages");
                Ok(code(&self.turn.unit(&n.vector[..shape.dims]), shape.bits))
            })
            .collect::<Result<Vec<_>>>()?;
        self.unsorted(&new.iter().map(|n| n.chunk).collect::<Vec<_>>()).fresh.put(new, &coded)
    }

    pub fn remove(&self, chunks: &[u64]) {
        if chunks.is_empty() {
            return;
        }
        let mut i = self.unsorted(chunks);
        chunks.iter().for_each(|c| _ = i.fresh.remove(*c));
    }
    /// Takes these passages out of what is sorted. Until the lock is given back they are at most among the newest.
    fn unsorted(&self, chunks: &[u64]) -> RwLockWriteGuard<'_, Inner> {
        loop {
            // looked up while nobody has to wait for it: that may need much of the disk
            let parts = self.parts();
            let there: Vec<Vec<(u64, usize)>> = parts.iter().map(|p| p.find(chunks)).collect();
            let i = self.inner.write();
            if Arc::ptr_eq(&i.parts, &parts) {
                parts.iter().zip(there).for_each(|(p, rows)| p.take_out(&rows));
                return i;
            }
        }
    }

    /// Reads what a passage's vector is kept as.
    fn row<T>(&self, chunk: u64, f: impl FnOnce(&Row, (&[u8], &[u8])) -> T) -> Option<T> {
        let i = self.inner.read();
        let (b, at) = match i.fresh.of_chunk.get(&chunk) {
            Some(r) => (i.fresh.block(*r as usize..*r as usize + 1), 0),
            None => i.parts.iter().find_map(|p| p.having(&[p.find(&[chunk]).first()?.1]).pop())?,
        };
        Some(f(&b.rows[at], b.layers(at)))
    }
    /// A row's layers as the vector they were made of, as good as its bits allow.
    fn numbers(&self, layers: impl Iterator<Item = impl AsRef<[u8]>>) -> Vec<f32> {
        let mut v = vec![0f32; self.shape.layer() * 8];
        layers.enumerate().for_each(|(k, l)| add_layer(l.as_ref(), worth(self.shape.bits, k), &mut v));
        self.turn.back(&mut v);
        v.truncate(self.shape.dims);
        unit(&v)
    }
    /// A kept vector as good as its bits allow, for "more like this" and for sorting into categories.
    pub fn vector(&self, chunk: u64) -> Option<Vec<f32>> {
        self.row(chunk, |_, (first, rest)| self.numbers(std::iter::once(first).chain(rest.chunks_exact(first.len()))))
    }
    /// About `most` vectors from here and there, and no more.
    pub fn some(&self, most: usize) -> Vec<Vec<f32>> {
        let (i, wide) = (self.inner.read(), self.shape.layer());
        let mut all: Vec<Vec<u8>> = vec![];
        let rows = i.fresh.each();
        for r in (0..rows.len()).step_by(step(rows.len())).filter(|r| rows[*r].used()) {
            let (first, rest) = i.fresh.block(r..r + 1).layers(0);
            all.push([first, rest].concat());
        }
        for p in i.parts.iter() {
            [false, true].iter().for_each(|kind| all.extend(p.some(*kind).1.chunks_exact(wide * self.shape.bits).map(<[u8]>::to_vec)));
        }
        all.iter().step_by(all.len().div_ceil(most.max(1)).max(1)).map(|b| self.numbers(b.chunks_exact(wide))).collect()
    }
    #[cfg(test)]
    pub fn chunks(&self) -> Vec<u64> {
        let mut all = vec![];
        self.each(700, |some| { all.extend(some); Ok(()) }).unwrap();
        all
    }
    /// Tells of the passages of all vectors, so many at a time, in no order.
    pub fn each(&self, most: usize, mut tell: impl FnMut(&[u64]) -> Result<()>) -> Result<()> {
        let (newest, parts): (Vec<u64>, _) = { let i = self.inner.read(); (i.fresh.of_chunk.keys().copied().collect(), i.parts.clone()) };
        newest.chunks(most).try_for_each(&mut tell)?;
        for p in parts.iter() {
            let mut all = p.chunks().peekable();
            while all.peek().is_some() {
                tell(&all.by_ref().take(most).collect::<Vec<_>>())?;
            }
        }
        Ok(())
    }

    /// Writes everything down to the disk.
    pub fn flush(&self) -> Result<()> {
        let i = self.inner.read();
        i.fresh.flush()?;
        i.parts.iter().try_for_each(|p| p.flush())
    }

    // ---- searching

    /// The `k` items most alike by a text of theirs, and by a picture, among those that may be found, each with its best
    /// one. `quick`: what is sorted is read only near the question, else all of it.
    pub fn search(&self, question: &[f32], k: usize, quick: bool, only: &Only) -> Found {
        if k == 0 || question.len() < self.shape.dims {
            return Found::default();
        }
        let numbers = self.shape.layer() as f32 * 8.0;
        let off = match (self.shape.bits, self.shape.turned, quick) {
            (1, ..) => 1.5,
            (_, false, _) => f32::INFINITY,
            (.., true) => 1.0,
            _ => 3.2,
        };
        let s = Search { q: Question::new(&self.turn.unit(&question[..self.shape.dims]), self.shape.bits), k, quick, only, sources: only.source_bits(), off: off / numbers.sqrt() };
        let i = self.inner.read();
        let parts = i.parts.clone();
        // rows here and there: they tell how alike everything is, and are a good start for the best
        let mut some = [vec![], vec![]];
        let mut best = [Top::new(k), Top::new(k)];
        s.some_of_newest(&i.fresh, &mut some, &mut best);
        for p in parts.iter() {
            for picture in [false, true] {
                s.some_of(p, picture, SOME * p.of(picture)[0].len() / parts.iter().map(|p| p.of(picture)[0].len()).sum::<usize>().max(1), &mut some[picture as usize], &mut best[picture as usize]);
            }
        }
        // the newest: every one
        let blocks: Vec<Block> = (0..i.fresh.rows).step_by(BLOCK).map(|b| i.fresh.block(b..(b + BLOCK).min(i.fresh.rows))).collect();
        let [texts, pictures] = s.all(&blocks, &[], best).0;
        drop(i);
        // of what is sorted, the nearest lists
        let few = [0, 1].map(|kind| few(&some[kind]));
        Found::new([s.nearest(&parts, false, texts, few[0]), s.nearest(&parts, true, pictures, few[1])], some)
    }
    /// How alike the question and each of these passages are, compared whole, and whether it is a picture. Those that have
    /// no vector are left out.
    pub fn compare(&self, question: &[f32], chunks: &[u64]) -> Vec<(Hit, bool)> {
        if question.len() < self.shape.dims {
            return vec![];
        }
        let q = Question::new(&self.turn.unit(&question[..self.shape.dims]), self.shape.bits);
        let like = |b: &Block, i: usize| { let r = &b.rows[i]; (Hit { chunk: r.chunk(), item: r.item(), score: q.whole(r, b.layers(i)) }, r.picture()) };
        let i = self.inner.read();
        let mut all: Vec<(Hit, bool)> = chunks.par_iter().with_min_len(256).filter_map(|c| i.fresh.of_chunk.get(c)).map(|r| like(&i.fresh.block(*r as usize..*r as usize + 1), 0)).collect();
        let parts = i.parts.clone();
        drop(i);
        // neighbours together, and so many by one thread
        let mut chunks = chunks.to_vec();
        chunks.sort_unstable();
        all.par_extend(parts.par_iter().flat_map(|p| chunks.par_chunks(1024).flat_map_iter(|some| {
            let mut rows: Vec<usize> = p.find(some).into_iter().map(|x| x.1).collect();
            rows.sort_unstable();
            p.having(&rows).into_iter().map(|(b, i)| like(&b, i)).collect::<Vec<_>>()
        })));
        all
    }
    /// The `k` most alike of these passages, several of an item too. `pictures`: these as well, not only texts.
    pub fn nearest(&self, question: &[f32], k: usize, chunks: &[u64], pictures: bool) -> Vec<Hit> {
        let mut all: Vec<Hit> = self.compare(question, chunks).into_iter().filter(|x| pictures || !x.1).map(|x| x.0).collect();
        all.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
        all.truncate(k);
        all
    }
    /// The same as a search that may find only these passages.
    pub fn among(&self, question: &[f32], k: usize, chunks: &[u64]) -> Found {
        let mut best = [Top::new(k), Top::new(k)];
        let mut all = [vec![], vec![]];
        for (h, picture) in self.compare(question, chunks) {
            best[picture as usize].see(h);
            all[picture as usize].push(Sample { item: h.item, score: h.score, times: 1.0, may: true });
        }
        if k == 0 { Found::default() } else { Found::new(best, all) }
    }
}

/// How often rows that are near may be found, too.
#[derive(Clone, Copy, Default)]
struct Rare {
    asked: usize,
    passed: usize,
}
impl Rare {
    #[inline]
    fn ask(&mut self, only: &Only, r: &Row) -> bool {
        let may = only.item(r);
        (self.asked, self.passed) = (self.asked + 1, self.passed + may as usize);
        may
    }
}

/// A row that tells for others how alike the question and they are.
#[derive(Clone, Copy)]
struct Sample {
    item: u32,
    score: f32,
    /// It stands for so many.
    times: f64,
    /// It may be found itself.
    may: bool,
}

/// Whether a filter lets so few through that it takes less to ask for each row of a list whether it may be found than
/// to compare them all.
fn few(some: &[Sample]) -> bool {
    some.iter().filter(|s| s.may).count() * 16 < some.len()
}

/// Lists read in the first round of a search, and in all of it; and those of which hardly any row may be found, where
/// little more is read than what the rows are.
const ROUND: usize = 48;
const MOST: usize = 4096;
const MOST_OF_FEW: usize = MOST * 4;
/// Of a part with more lists than this only those of the nearest groups are looked at.
const MANY_LISTS: usize = 1 << 15;
const NEAR_GROUPS: usize = 256;
/// Lists are read until the best row of the next would have to be that many deviations better than usual to be among
/// so many of the best. With 2.5 it reads half as much, and finds 1 in 80 fewer of the right ones (docs/bench/scale.txt).
const FAR: f64 = 3.5;
/// The same where hardly any row may be found: there it is told by each of these, not by the best of a list.
const FAR_OF_FEW: f64 = 4.0;
const SURE_OF: usize = 50;
/// So long one thread works alone.
const ALONE: Duration = Duration::from_micros(250);

/// One search on its way.
struct Search<'a> {
    q: Question,
    k: usize,
    quick: bool,
    only: &'a Only<'a>,
    sources: u32,
    /// How far off the first look at a row may be.
    off: f32,
}

impl Search<'_> {
    /// Compares one of the rows that tell for the others.
    fn tell(&self, b: (&Row, (&[u8], &[u8])), here: impl Fn() -> bool, times: f64, some: &mut Vec<Sample>, best: &mut Top) {
        let score = self.q.whole(b.0, b.1);
        let may = self.only.row(b.0) && here() && self.only.item(b.0);
        some.push(Sample { item: b.0.item(), score, times, may });
        if may {
            best.see(Hit { chunk: b.0.chunk(), item: b.0.item(), score });
        }
    }
    fn some_of_newest(&self, f: &Fresh, some: &mut [Vec<Sample>; 2], best: &mut [Top; 2]) {
        let (mut at, mut nth, mut next) = ([0; 2], [0; 2], f.count.map(|n| told(0, n)));
        for (i, r) in f.each().iter().enumerate().filter(|(_, r)| r.used()) {
            let kind = r.picture() as usize;
            if at[kind] == next[kind] {
                let n = f.count[kind];
                self.tell((r, f.block(i..i + 1).layers(0)), || true, n as f64 / sampled(n) as f64, &mut some[kind], &mut best[kind]);
                nth[kind] += 1;
                next[kind] = if nth[kind] < sampled(n) { told(nth[kind], n) } else { n };
            }
            at[kind] += 1;
        }
    }
    /// About `most` of the texts or pictures of a part, and no fewer than a few.
    fn some_of(&self, p: &Part, picture: bool, most: usize, some: &mut Vec<Sample>, best: &mut Top) {
        let (rows, layers) = p.some(picture);
        if rows.is_empty() {
            return;
        }
        let (one, wide) = (layers.len() / rows.len(), layers.len() / rows.len() / self.q.worth.len());
        let every = rows.len().div_ceil(most.clamp(32, SOME));
        if let Some(late) = self.only.item {
            late.expect(&mut rows.iter().step_by(every).filter(|r| self.only.row(r)).map(Row::item));
        }
        let [of, ..] = p.of(picture);
        for i in (0..rows.len()).step_by(every) {
            let l = &layers[i * one..(i + 1) * one];
            self.tell((&rows[i], l.split_at(wide)), || !p.is_gone(of.start + told(i, of.len())), of.len() as f64 / rows.len().div_ceil(every) as f64, some, best);
        }
    }

    /// Looks at all rows of these blocks. With the best there were before; and with how much more alike than its middle
    /// the best row of each was, for those whose `middles` are given.
    fn all(&self, blocks: &[Block], middles: &[f32], before: [Top; 2]) -> ([Top; 2], Sums) {
        let one = |(mut best, mut reach, mut rare): ([Top; 2], Sums, Rare), i: usize, floors: [f32; 2]| {
            let top = self.look(&blocks[i], floors, &mut best, &mut rare);
            if let Some(m) = middles.get(i) {
                reach.see((top - m) as f64, 1.0);
            }
            (best, reach, rare)
        };
        // what lies in memory one thread has done before others are awake; when it takes longer, they help
        let (t, mut at) = (Instant::now(), 0);
        let mut now = (before, Sums::default(), Rare::default());
        while at < blocks.len() && t.elapsed() < ALONE {
            now = one(now, at, [f32::MIN; 2]);
            at += 1;
        }
        let (before, reach, rare) = now;
        if at == blocks.len() {
            return (before, reach);
        }
        let floors = [before[0].floor, before[1].floor];
        let none = || [Top::new(self.k), Top::new(self.k)];
        let (found, more) = (at..blocks.len())
            .into_par_iter()
            .with_min_len(4)
            .fold(|| (none(), Sums::default(), rare), |now, i| one(now, i, floors))
            .map(|(best, reach, _)| (best, reach))
            .reduce(|| (none(), Sums::default()), |([a, b], x), ([c, d], y)| ([a.join(c), b.join(d)], x.add(&y)));
        let ([a, b], [c, d]) = (before, found);
        ([a.join(c), b.join(d)], reach.add(&more))
    }
    /// A first look at each row, and those that may be among the best are compared whole at once. How alike the best
    /// seemed at first.
    fn look(&self, b: &Block, floors: [f32; 2], best: &mut [Top; 2], rare: &mut Rare) -> f32 {
        let mut scores = [0f32; BLOCK];
        let scores = &mut scores[..b.rows.len()];
        self.q.first.pulls(b.first, b.first.len() / b.rows.len().max(1), scores);
        let floor = |best: &[Top; 2], kind: usize| best[kind].floor.max(floors[kind]);
        let least = floor(best, 0).min(floor(best, 1));
        if let Some(late) = self.only.item && (least == f32::MIN || rare.passed * 4 < rare.asked) {
            // nearly all of these have to be asked about, and what is known of them may lie anywhere on the disk
            late.expect(&mut b.rows.iter().zip(&*scores).filter(|(r, s)| **s * scale(r.first) + self.off > least && self.only.row(r)).map(|x| x.0.item()));
        }
        let mut top = f32::MIN;
        for (n, (scores, rows)) in scores.chunks_mut(MARKED).zip(b.rows.chunks(MARKED)).enumerate() {
            let (mut likely, most) = bits::mark(scores, rows, floor(best, 0).min(floor(best, 1)) - self.off);
            top = top.max(most);
            while likely != 0 {
                let i = likely.trailing_zeros() as usize;
                likely &= likely - 1;
                let (r, at) = (&rows[i], n * MARKED + i);
                let kind = r.picture() as usize;
                let least = floor(best, kind);
                if scores[i] + self.off <= least || !self.only.row(r) || !b.here(at) {
                    continue;
                }
                // whichever says no more often is asked first
                let first = least == f32::MIN || rare.passed * 4 < rare.asked;
                if first && !rare.ask(self.only, r) {
                    continue;
                }
                let score = self.q.whole(r, b.layers(at));
                if score > least && (first || rare.ask(self.only, r)) {
                    best[kind].see(Hit { chunk: r.chunk(), item: r.item(), score });
                }
            }
        }
        top
    }

    /// The same for lists of which hardly any row may be found, each with its middle, part and number: only those that
    /// may are compared, and tell how much more alike than its middle a row is.
    fn rare(&self, parts: &[Arc<Part>], lists: &[(f32, u32, u32)], sieve: Option<&Sieve>, before: [Top; 2]) -> ([Top; 2], Sums) {
        // of many at once, so that what is needed of them comes from the disk at the same time
        let may = |some: &[(f32, u32, u32)]| {
            let of = |p: u32, l: u32| parts[p as usize].list(l as usize);
            let mut may = vec![];
            for (middle, p, l) in some {
                may.extend(of(*p, *l).rows.iter().zip(0u32..).filter(|(r, _)| sieve.is_none_or(|s| s.may(r.item())) && self.only.row(r)).map(|(r, i)| (*p, *l, i, *middle, r.item())));
            }
            if let Some(late) = self.only.item {
                late.expect(&mut may.iter().map(|x| x.4));
                may.retain(|x| late.may(x.4));
            }
            may.retain(|x| of(x.0, x.1).here(x.2 as usize));
            may
        };
        let mut those: Vec<(u32, u32, u32, f32, u32)> = lists.par_chunks(64).flat_map_iter(may).collect();
        those.sort_by_key(|x| x.0);
        let floors = [before[0].floor, before[1].floor];
        let none = || ([Top::new(self.k), Top::new(self.k)], Sums::default());
        let join = |([a, b], x): ([Top; 2], Sums), ([c, d], y): ([Top; 2], Sums)| ([a.join(c), b.join(d)], x.add(&y));
        let found = those.par_chunk_by(|a, b| a.0 == b.0).flat_map(|of| of.par_chunks(512)).fold(none, |(mut best, mut reach), some| {
            let rows = parts[some[0].0 as usize].those(&some.iter().map(|x| (x.1 as usize, x.2 as usize)).collect::<Vec<_>>());
            for ((b, i), (_, _, _, middle, _)) in rows.into_iter().zip(some) {
                let r = &b.rows[i];
                let (kind, score) = (r.picture() as usize, self.q.whole(r, b.layers(i)));
                reach.see((score - middle) as f64, 1.0);
                if score > best[kind].floor.max(floors[kind]) {
                    best[kind].see(Hit { chunk: r.chunk(), item: r.item(), score });
                }
            }
            (best, reach)
        }).reduce(none, join);
        join((before, Sums::default()), found)
    }

    /// Goes on with the lists of texts or of pictures, the nearest first, until it is unlikely that more would help.
    /// `few`: hardly any row may be found.
    fn nearest(&self, parts: &[Arc<Part>], picture: bool, best: Top, few: bool) -> Top {
        let may = |m: &Middle| m.kinds & self.only.kinds != 0 && m.sources & self.sources != 0;
        let most = if !self.quick { usize::MAX } else if few { MOST_OF_FEW } else { MOST };
        let mut near: Vec<(f32, u32, u32)> = vec![];
        for (n, p) in parts.iter().enumerate() {
            let [_, lists, groups] = p.of(picture);
            let mut of = vec![];
            if self.quick && lists.len() > MANY_LISTS {
                let mut over = vec![];
                p.groups().expect(std::iter::once(groups.clone()));
                p.groups().nearest(&self.q, groups, NEAR_GROUPS, may, &mut over);
                p.lists().expect(over.iter().map(|(_, g)| p.groups().of(*g as usize)));
                over.iter().for_each(|(_, g)| p.lists().nearest(&self.q, p.groups().of(*g as usize), most, may, &mut of));
                part::best_of(&mut of, most);
            } else {
                p.lists().expect(std::iter::once(lists.clone()));
                p.lists().nearest(&self.q, lists, most, may, &mut of);
            }
            near.extend(of.into_iter().map(|(s, l)| (s, n as u32, l)));
        }
        near.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        near.truncate(most);
        // none of the other kind is in these lists, and none is looked for
        let mut none = Top::new(self.k);
        none.floor = f32::INFINITY;
        let mut both = if picture { [none, best] } else { [best, none] };
        let (mut at, mut reach) = (0, Sums::default());
        let sieve = if few { self.only.item.and_then(|l| l.sieve()) } else { None };
        let far = if few { FAR_OF_FEW } else { FAR };
        while at < near.len() {
            let round = &near[at..(at + (at / 4).max(ROUND)).min(near.len())];
            parts.iter().enumerate().for_each(|(n, p)| p.expect(round.iter().filter(|x| x.1 as usize == n).map(|x| x.2 as usize), !few));
            let (now, more) = if few {
                self.rare(parts, round, sieve.as_ref(), both)
            } else {
                let blocks: Vec<Block> = round.iter().map(|(_, p, l)| parts[*p as usize].list(*l as usize)).collect();
                self.all(&blocks, &round.iter().map(|x| x.0).collect::<Vec<_>>(), both)
            };
            (both, reach) = (now, reach.add(&more));
            at += round.len();
            if self.quick
                && let Some(next) = near.get(at)
                && let Some(floor) = both[picture as usize].nth(SURE_OF.min(self.k))
                && next.0 as f64 + reach.mean() + far * reach.deviation() < floor as f64
            {
                break;
            }
        }
        let [texts, pictures] = both;
        if picture { pictures } else { texts }
    }
}

impl Vectors {
    // ---- sorting

    /// One step of keeping things sorted: moves the newest into a part of their own when there are more than `from` of
    /// them, or puts small parts together, more of them when it is `idle`. Takes seconds to minutes, beside which all
    /// else goes on. False: there was nothing to do, or it was told to stop.
    pub fn sort(&self, from: usize, idle: bool, go_on: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
        let _one = self.sorting.lock();
        let newest = self.inner.read().fresh.of_chunk.len() > from;
        let old = if newest { vec![] } else { self.to_join(idle) };
        if !newest && old.is_empty() {
            return Ok(false);
        }
        // threads of its own, so that a search need not wait for them
        let few = rayon::ThreadPoolBuilder::new().num_threads(std::thread::available_parallelism().map_or(2, |n| n.get() / 3).max(1)).thread_name(|_| "sorting".into()).start_handler(|_| crate::in_background()).build()?;
        few.install(|| if newest { self.move_out(from, go_on) } else { self.join(&old, go_on) })
    }

    /// Whether the disk has room for so many rows more, and some to spare.
    fn room_for(&self, rows: usize) -> Result<()> {
        let need = (rows * (self.shape.bytes() + 8)) as u64 * 11 / 10 + (1 << 30);
        ensure!(fs4::available_space(&self.dir).unwrap_or(u64::MAX) > need, "there is too little room on the disk to sort {rows} vectors");
        Ok(())
    }

    fn move_out(&self, from: usize, go_on: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
        // when there are very many at first, larger parts at once
        let (copied, at) = {
            let i = self.inner.read();
            let most = (i.fresh.of_chunk.len() / 4).clamp((from * 2).max(1), (from * 2).max(1 << 20));
            let mut at: Vec<usize> = i.fresh.each().iter().enumerate().filter(|(_, r)| r.used()).map(|x| x.0).take(most).collect();
            at.sort_by_key(|r| i.fresh.each()[*r].picture());
            let mut c = Copied::default();
            for r in &at {
                let b = i.fresh.block(*r..*r + 1);
                c.rows.push(b.rows[0]);
                c.first.extend_from_slice(b.first);
                c.rest.extend_from_slice(b.rest);
            }
            (c, at)
        };
        self.room_for(at.len())?;
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let Some(part) = sort::sort(&self.dir, number, self.stamp, self.shape, &[Source::Copied(&copied)], go_on)? else { return Ok(false) };
        let part = Arc::new(part);
        let parts: Vec<Arc<Part>> = self.parts().iter().cloned().chain([part.clone()]).collect();
        std::fs::write(self.dir.join(MOVING), "")?;
        write_parts(&self.dir, &parts)?;
        {
            let mut i = self.inner.write();
            let mut others = vec![];
            for (m, r) in copied.rows.iter().zip(at) {
                // one that was changed or taken out meanwhile is not the one that was sorted
                if i.fresh.of_chunk.get(&m.chunk()) == Some(&(r as u32)) && i.fresh.each()[r] == *m {
                    i.fresh.remove(m.chunk());
                } else {
                    others.push(m.chunk());
                }
            }
            part.take_out(&part.find(&others));
            // from here on they are found there, whatever comes of the room they had before
            i.parts = Arc::new(parts);
            if i.fresh.of_chunk.is_empty() {
                i.fresh.clear()?;
            } else {
                i.fresh.tidy()?;
            }
        }
        self.flush()?;
        std::fs::remove_file(self.dir.join(MOVING))?;
        Ok(true)
    }

    /// Parts are put together when the smaller ones are together about as large as the next: so there are never many, and
    /// no row is moved often. When idle, already from a tenth on.
    fn to_join(&self, idle: bool) -> Vec<Arc<Part>> {
        let mut parts = self.parts().to_vec();
        parts.sort_by_key(|p| p.len());
        let (mut sum, mut take) = (0, 0);
        for (i, p) in parts.iter().enumerate() {
            if i > 0 && sum + p.len() <= LARGEST && sum * if idle { 10 } else { 1 } >= p.len() {
                take = i + 1;
            }
            sum += p.len();
        }
        if take == 0 {
            // one of which much is gone is written anew alone
            return parts.into_iter().find(|p| p.len() * 4 < p.rows() * 3).into_iter().collect();
        }
        parts.truncate(take);
        parts
    }
    fn join(&self, old: &[Arc<Part>], go_on: &(dyn Fn() -> bool + Sync)) -> Result<bool> {
        let mut gone: Vec<Vec<u64>> = old.iter().map(|p| p.gone_now()).collect();
        self.room_for(old.iter().map(|p| p.len()).sum())?;
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let new = sort::sort(&self.dir, number, self.stamp, self.shape, &old.iter().map(|p| Source::Part(p)).collect::<Vec<_>>(), go_on)?.map(Arc::new);
        if new.is_none() && old.iter().any(|p| p.len() > 0) {
            // it was told to stop: there is something to put together
            return Ok(false);
        }
        let mut take_out = || {
            let since: Vec<u64> = old.iter().zip(&mut gone).flat_map(|(p, then)| p.gone_since(then)).collect();
            new.as_ref().map_or(Ok(()), |new| { new.take_out(&new.find(&since)); new.flush() })
        };
        // what went meanwhile, and then the little that went since, for which others have to wait
        take_out()?;
        {
            let mut i = self.inner.write();
            take_out()?;
            let parts: Vec<Arc<Part>> = i.parts.iter().filter(|p| !old.iter().any(|o| o.number == p.number)).cloned().chain(new.clone()).collect();
            write_parts(&self.dir, &parts)?;
            i.parts = Arc::new(parts);
        }
        old.iter().for_each(|p| p.delete());
        Ok(true)
    }

    /// Gives room back that is not needed.
    pub fn tidy(&self) -> Result<bool> {
        self.inner.write().fresh.tidy()
    }
    /// The parts there are: how many rows each has, and how many lists.
    pub fn sorted(&self) -> Vec<(usize, usize)> {
        self.parts().iter().map(|p| (p.len(), p.lists().len())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};
    use crate::items::Items;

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
    fn new(chunk: u64, item: u32, picture: bool, vector: &[f32]) -> New<'_> {
        New { chunk, item, picture, src: (item % 7) as u16, kind: (item % 5) as u8, vector }
    }
    fn open(d: &Path, model: &str, shape: Shape) -> (Vectors, bool) {
        Vectors::open(d, model, shape, &|_| (0, 0)).unwrap()
    }
    fn fill(v: &Vectors, all: &[Vec<f32>], picture: impl Fn(usize) -> bool) {
        v.put(&all.iter().enumerate().map(|(i, x)| new(i as u64 + 1, i as u32, picture(i), x)).collect::<Vec<_>>()).unwrap();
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
        for wide in (8..=168).step_by(8).chain([320, 352, 496, 512, 520, 1024]) {
            for (bits, apart) in [(1, wide), (4, wide), (8, wide), (4, wide * 3), (8, wide + 16)] {
                // all alike or all unlike is where counts could run over
                for fill in [None, Some(0u8), Some(255)] {
                    let rows: Vec<u8> = (0..apart * 5).map(|_| fill.unwrap_or_else(|| rng.random())).collect();
                    let ask: Vec<u8> = (0..wide * bits).map(|_| if fill.is_some() { 0 } else { rng.random() }).collect();
                    let (mut a, mut b) = ([0u32; 5], [0u32; 5]);
                    unsafe { bits::differ(wide, bits)(&ask, bits, &rows, apart, &mut a) };
                    bits::differ_plain(&ask, bits, &rows, apart, &mut b);
                    assert_eq!(a, b, "{wide} bytes, {bits} layers, {apart} apart");
                }
            }
        }
    }

    #[test]
    fn scores_come_close_to_the_true_ones() {
        let mut rng = StdRng::seed_from_u64(3);
        // numbers of very different size, as models give them
        let skew = |rng: &mut StdRng| -> Vec<f32> { unit(&random(rng, 768).iter().enumerate().map(|(i, x)| x * if i % 50 == 0 { 8.0 } else { 1.0 }).collect::<Vec<_>>()) };
        let all: Vec<Vec<f32>> = (0..400).map(|_| skew(&mut rng)).collect();
        for (bits, off) in [(1, 0.05), (2, 0.022), (4, 0.006), (8, 0.002)] {
            let d = tempfile::tempdir().unwrap();
            let (v, _) = open(d.path(), "m", Shape::new(768, bits));
            fill(&v, &all, |_| false);
            let (mut sum, mut n) = (0.0, 0);
            for _ in 0..20 {
                let q = skew(&mut rng);
                for h in v.search(&q, 400, false, &Only::ALL).texts {
                    sum += (h.score - dot(&q, &all[h.item as usize])).powi(2);
                    n += 1;
                }
            }
            let error = (sum / n as f32).sqrt();
            assert!(n == 8000 && error < off, "{bits} bits: off by {error}");
            let itself = v.search(&all[7], 1, false, &Only::ALL).texts[0];
            assert!(itself.item == 7 && (itself.score - 1.0).abs() < 0.02, "{itself:?}");
            let back = v.vector(8).unwrap();
            assert!(dot(&back, &all[7]) > [0.0, 0.78, 0.92, 0.0, 0.99, 0.0, 0.0, 0.0, 0.999][bits], "{bits} bits: {}", dot(&back, &all[7]));
        }
    }

    #[test]
    fn the_first_look_finds_the_near_ones() {
        let d = tempfile::tempdir().unwrap();
        let (v, _) = open(d.path(), "m", Shape::new(256, 4));
        let mut rng = StdRng::seed_from_u64(8);
        let subjects: Vec<Vec<f32>> = (0..200).map(|_| random(&mut rng, 256)).collect();
        let all: Vec<Vec<f32>> = (0..20_000).map(|i| near(&mut rng, &subjects[i % 200], 0.6)).collect();
        fill(&v, &all, |i| i % 5 == 0);
        let mut same = 0;
        for about in &subjects[..50] {
            let q = near(&mut rng, about, 0.6);
            let (a, b) = (v.search(&q, 10, false, &Only::ALL), v.search(&q, 10, true, &Only::ALL));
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
        let (v, _) = open(d.path(), "m", Shape::new(256, 2));
        let mut rng = StdRng::seed_from_u64(10);
        let (rabbits, lecture) = (random(&mut rng, 256), random(&mut rng, 256));
        // two films of 100 moments, all of each much alike, and 5000 passages between them
        let film = |rng: &mut StdRng, of: &[f32]| (0..100).map(|_| near(rng, of, 0.7)).collect::<Vec<_>>();
        let all = [film(&mut rng, &rabbits), (0..5000).map(|_| random(&mut rng, 256)).collect(), film(&mut rng, &lecture)].concat();
        let of = |i: usize| if i < 100 { 1 } else if i < 5100 { 10 + i as u32 / 5 } else { 2 };
        v.put(&all.iter().enumerate().map(|(i, x)| new(i as u64 + 1, of(i), of(i) < 10, x)).collect::<Vec<_>>()).unwrap();
        let q = near(&mut rng, &rabbits, 0.7);
        for quick in [false, true] {
            let f = v.search(&q, 300, quick, &Only::ALL);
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
        let of_film: Vec<u64> = (1..=100).collect();
        let f = v.nearest(&q, 5, &of_film, true);
        assert!(f.len() == 5 && f.iter().all(|h| h.item == 1) && v.nearest(&q, 5, &of_film, false).is_empty());
        // a search among a few passages is the same as one that may find only these
        let (a, b) = (v.among(&q, 5, &of_film), v.search(&q, 5, false, &Only { item: Some(&|i| i == 1), ..Only::ALL }));
        assert!(a.pictures == b.pictures && a.texts.is_empty() && b.texts.is_empty() && a.spread(true, 2).count == 100 && b.spread(true, 2).count == 100);
    }

    #[test]
    fn keeps_replaces_removes_and_filters() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(9);
        let x: Vec<Vec<f32>> = (0..40_001).map(|_| random(&mut rng, 64)).collect();
        let shape = Shape::new(64, 4);
        let first = |v: &Vectors, c: usize| v.search(&x[c], 1, false, &Only::ALL).texts[0].chunk;
        {
            let (v, dropped) = open(d.path(), "m", shape);
            assert!(!dropped);
            v.put(&(1..=40_000).map(|i| new(i as u64, i as u32 / 10, false, &x[i])).collect::<Vec<_>>()).unwrap();
            assert_eq!(first(&v, 77), 77);
            v.put(&[new(77, 7, false, &x[5])]).unwrap();
            assert_eq!(v.len(), 40_000);
            v.remove(&(1000..31_000).collect::<Vec<_>>());
            v.remove(&[5]);
            assert_eq!(first(&v, 5), 77);
            assert_ne!(v.search(&x[5], 1, false, &Only { item: Some(&|i| i != 7), ..Only::ALL }).texts[0].chunk, 77);
            assert!(v.tidy().unwrap());
            assert_eq!(v.inner.read().fresh.rows, 9999);
            // a new one makes room for many, which is given back when they do not come
            v.put(&[new(40_001, 4000, false, &x[1])]).unwrap();
            v.remove(&[40_001]);
            assert!(v.inner.read().fresh.room > 11_000 && !v.tidy().unwrap() && v.inner.read().fresh.room == 10_000);
            for c in [1usize, 999, 31_000, 40_000] {
                assert_eq!(first(&v, c), c as u64);
            }
            v.flush().unwrap();
        }
        let (v, dropped) = open(d.path(), "m", shape);
        assert!(!dropped && v.len() == 9999 && !v.has(5));
        assert_eq!(first(&v, 40_000), 40_000);
        assert_eq!(std::fs::metadata(v.dir().join("rest")).unwrap().len(), 10_000 * 8 * 3);
        // another model, or other bits: nothing of the old one may be compared with it, and a search that still goes on
        // in the old one ends as it should
        assert!(open(d.path(), "other", shape).1);
        let (new, dropped) = open(d.path(), "other", Shape::new(64, 2));
        assert!(dropped && new.is_empty());
        assert_eq!(first(&v, 40_000), 40_000);
    }

    /// Texts and pictures around subjects, some items with several.
    fn library(rng: &mut StdRng, n: usize, dims: usize) -> (Vec<Vec<f32>>, Vec<Vec<f32>>) {
        let subjects: Vec<Vec<f32>> = (0..n / 100).map(|_| random(rng, dims)).collect();
        let all = (0..n).map(|i| near(rng, &subjects[i * 7 % subjects.len()], 0.6)).collect();
        (subjects, all)
    }
    fn is_picture(i: usize) -> bool {
        i % 100 > 87
    }
    fn put(v: &Vectors, all: &[Vec<f32>], which: impl Iterator<Item = usize>) {
        v.put(&which.map(|i| new(i as u64 + 1, i as u32 / 2, is_picture(i / 2 * 2), &all[i])).collect::<Vec<_>>()).unwrap();
    }
    fn sort_all(v: &Vectors, from: usize, idle: bool) {
        while v.sort(from, idle, &|| true).unwrap() {}
    }

    /// Knows all that may be found by name.
    struct Named<'a>(&'a Items);
    impl Late for Named<'_> {
        fn may(&self, item: u32) -> bool {
            self.0.has(item)
        }
        fn sieve(&self) -> Option<Sieve> {
            Sieve::of(self.0)
        }
    }

    #[test]
    fn what_is_sorted_is_found_as_before() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(20);
        let (subjects, all) = library(&mut rng, 40_000, 128);
        let shape = Shape::new(128, 2);
        let ask: Vec<Vec<f32>> = (0..60).map(|i| near(&mut rng, &subjects[i * 3], 0.6)).collect();
        let (v, _) = open(d.path(), "m", shape);
        put(&v, &all, 0..40_000);
        let mail: Vec<bool> = (0..7).map(|s| s == 3).collect();
        let (odd, some) = (|i: u32| i % 2 == 1, |i: u32| i % 1000 == 7);
        let these = Items::from_iter((0..80_000).filter(|i| some(*i)));
        let named = Named(&these);
        let ways = [Only::ALL, Only { kinds: 1 << 2, ..Only::ALL }, Only { sources: Some(&mail), ..Only::ALL }, Only { item: Some(&odd), ..Only::ALL }, Only { item: Some(&some), ..Only::ALL }, Only { item: Some(&named), ..Only::ALL }];
        let look = |v: &Vectors, quick: bool| ask.iter().flat_map(|q| ways.iter().map(|w| v.search(q, 50, quick, w)).collect::<Vec<_>>()).collect::<Vec<_>>();
        let before = look(&v, false);
        let vector = v.vector(700).unwrap();
        let same = |now: &[Found], least: f32| {
            for (w, name) in ["all", "a kind", "a source", "half", "few", "few that are named"].iter().enumerate() {
                let (mut there, mut of, mut far) = (0, 0, 0f32);
                for (a, b) in before.iter().zip(now).skip(w).step_by(ways.len()) {
                    for (a, b) in [(&a.texts, &b.texts), (&a.pictures, &b.pictures)] {
                        there += a.iter().filter(|h| b.contains(h)).count();
                        of += a.len();
                        assert!(b.windows(2).all(|h| h[0].score >= h[1].score));
                    }
                    for picture in [false, true] {
                        let (a, b) = (a.spread(picture, 1 << 30), b.spread(picture, 1 << 30));
                        far = far.max((a.mean - b.mean).abs()).max((a.deviation - b.deviation).abs());
                        // of the last ways only a handful may be found: how many can be no more than a guess
                        assert!(w > 3 || (a.count as f32 / b.count as f32 - 1.0).abs() < 0.3, "{name}: {a:?} {b:?}");
                    }
                }
                let share = there as f32 / of as f32;
                // of few rows that may be found, fewer tell for the others
                assert!(share >= least && far < if w == 0 { 0.03 } else { 0.06 }, "{name}: a share of {share} of {of} found, spread off by {far}");
            }
        };
        // in one part, in several, and after those were put together
        assert!(v.sort(39_999, false, &|| true).unwrap() && !v.sort(39_999, true, &|| true).unwrap());
        assert_eq!(v.sorted().iter().map(|p| p.0).collect::<Vec<_>>(), [40_000]);
        same(&look(&v, false), 0.995);
        same(&look(&v, true), 0.93);
        assert_eq!(v.vector(700).unwrap(), vector);
        drop(v);
        let (v, _) = open(d.path(), "other", shape);
        for part in 0..10 {
            put(&v, &all, part * 4000..(part + 1) * 4000);
            if part != 6 {
                assert!(v.sort(3000, false, &|| true).unwrap());
            }
        }
        assert_eq!((v.sorted().len(), v.len()), (9, 40_000));
        same(&look(&v, false), 0.995);
        same(&look(&v, true), 0.93);
        sort_all(&v, 3000, false);
        assert!(v.sorted().len() < 4 && v.len() == 40_000, "{:?}", v.sorted());
        same(&look(&v, true), 0.93);
        let read = v.parts();
        sort_all(&v, 0, true);
        assert_eq!(read.iter().map(|p| p.chunks().count()).sum::<usize>(), 40_000, "who still reads from the old parts can go on");
        drop(read);
        assert_eq!(v.sorted().iter().map(|p| p.0).collect::<Vec<_>>(), [40_000]);
        same(&look(&v, false), 0.995);
        same(&look(&v, true), 0.93);
        assert_eq!(v.vector(700).unwrap(), vector);
        let mut chunks = v.chunks();
        chunks.sort_unstable();
        assert_eq!(chunks, (1..=40_000).collect::<Vec<_>>());
        let files: Vec<String> = std::fs::read_dir(v.dir()).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).filter(|f| f.contains('-')).collect();
        assert!(files.len() == 2, "old parts are gone from the disk: {files:?}");
    }

    #[test]
    fn what_is_sorted_can_change() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(21);
        let (_, all) = library(&mut rng, 9000, 64);
        let shape = Shape::new(64, 2);
        let first = |v: &Vectors, x: usize| { let f = v.search(&all[x], 1, true, &Only::ALL); if is_picture(x / 2 * 2) { f.pictures[0] } else { f.texts[0] }.chunk };
        {
            let (v, _) = open(d.path(), "m", shape);
            assert!(v.unsure());
            v.sure().unwrap();
            put(&v, &all, 0..6000);
            // while they are sorted one goes, and one becomes another
            let once = AtomicBool::new(true);
            assert!(v.sort(100, false, &|| {
                if once.swap(false, Ordering::Relaxed) {
                    v.remove(&[11]);
                    v.put(&[new(21, 10, false, &all[7000])]).unwrap();
                }
                true
            }).unwrap());
            sort_all(&v, 100, true);
            assert!(v.len() == 5999 && v.sorted().len() == 1);
            let left = { let i = v.inner.read(); (i.fresh.of_chunk.len(), i.fresh.of_chunk.capacity()) };
            assert!(left.0 <= 100 && left.1 < 1000, "how many are left, and what the table has room for: {left:?}");
            assert!(!v.has(11) && v.has(21) && first(&v, 7000) == 21 && first(&v, 20) != 21);
            // and the same while parts are put together
            put(&v, &all, 6000..9000);
            while v.inner.read().fresh.of_chunk.len() > 100 {
                assert!(v.sort(100, false, &|| true).unwrap());
            }
            let once = AtomicBool::new(true);
            assert!(v.sort(100, true, &|| {
                if once.swap(false, Ordering::Relaxed) {
                    v.remove(&[12, 6001]);
                    v.put(&[new(31, 15, false, &all[40])]).unwrap();
                }
                true
            }).unwrap());
            assert_eq!((v.len(), v.sorted().len()), (8997, 1));
            assert!([11, 12, 6001].iter().all(|c| !v.has(*c)) && v.vector(12).is_none());
            v.remove(&(1..=5000).collect::<Vec<_>>());
            v.flush().unwrap();
        }
        let (v, _) = open(d.path(), "m", shape);
        assert!(!v.unsure() && v.len() == 3999 && !v.has(700) && v.has(5001) && first(&v, 5400) == 5401);
        assert!(v.search(&all[40], 300, false, &Only::ALL).texts.iter().all(|h| h.chunk > 5000));
        // much is gone: what is left is written anew, and an empty part goes
        let size = |v: &Vectors| v.parts().iter().map(|p| p.size()).sum::<u64>();
        let before = size(&v);
        assert!(v.sort(100, false, &|| true).unwrap() && size(&v) < before * 2 / 3 && v.len() == 3999 && first(&v, 5400) == 5401);
        v.remove(&(1..=9000).collect::<Vec<_>>());
        sort_all(&v, 100, false);
        assert!(v.is_empty() && v.sorted().is_empty() && !v.search(&all[1], 5, true, &Only::ALL).any());
    }

    #[test]
    fn passages_are_found_again_however_far_apart_their_numbers_are() {
        let mut rng = StdRng::seed_from_u64(23);
        let (_, all) = library(&mut rng, 1500, 64);
        for apart in [1, 1000, 1 << 25] {
            let d = tempfile::tempdir().unwrap();
            let (v, _) = open(d.path(), "m", Shape::new(64, 2));
            let number = |i: usize| 5 + i as u64 * apart;
            v.put(&all.iter().enumerate().map(|(i, x)| new(number(i), i as u32, false, x)).collect::<Vec<_>>()).unwrap();
            let before: Vec<_> = (0..1500).map(|i| v.vector(number(i)).unwrap()).collect();
            sort_all(&v, 0, true);
            assert_eq!(v.sorted().len(), 1);
            assert!((0..1500).all(|i| v.vector(number(i)).unwrap() == before[i]), "{apart}");
            let some: Vec<u64> = (0..1500).step_by(7).map(number).collect();
            let more: Vec<u64> = some.iter().copied().chain([1, 4, number(1500), sort::CHUNKS - 1]).chain((0..9).map(|i| number(i) + apart / 2).filter(|_| apart > 1)).collect();
            assert_eq!(v.having(&more), some.iter().copied().collect());
            let mut found: Vec<u64> = v.compare(&all[3], &more).iter().map(|h| h.0.chunk).collect();
            found.sort_unstable();
            assert_eq!(found, some);
            v.remove(&some);
            assert!(v.having(&some).is_empty() && v.len() == 1500 - some.len() && v.chunks().iter().all(|c| !some.contains(c)));
        }
        let d = tempfile::tempdir().unwrap();
        assert!(open(d.path(), "m", Shape::new(64, 2)).0.put(&[new(sort::CHUNKS, 1, false, &all[0])]).is_err());
    }

    #[test]
    fn sorting_can_be_stopped_or_cut_off() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(22);
        let (_, all) = library(&mut rng, 3000, 64);
        let shape = Shape::new(64, 2);
        let files = |v: &Vectors| { let mut f: Vec<String> = std::fs::read_dir(v.dir()).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect(); f.sort(); f };
        let (dir, newest) = {
            let (v, _) = open(d.path(), "m", shape);
            v.sure().unwrap();
            put(&v, &all, 0..2000);
            // told to stop at each place where it asks
            for stop in [0, 1, 3, 8, 12, 14, 16, 17, 18, 19, 20] {
                let asked = AtomicU32::new(0);
                let went = v.sort(10, false, &|| asked.fetch_add(1, Ordering::Relaxed) < stop).unwrap();
                assert!(v.len() == 2000 && !files(&v).iter().any(|f| f.ends_with(".new")), "{stop}: {:?}", files(&v));
                if went {
                    break;
                }
                assert!(v.sorted().is_empty());
            }
            sort_all(&v, 10, true);
            put(&v, &all, 2000..3000);
            v.flush().unwrap();
            (v.dir().to_path_buf(), v.inner.read().fresh.of_chunk.len())
        };
        // cut off while rows were moved: some are in both, and what was not finished lies about
        std::fs::write(dir.join(MOVING), "").unwrap();
        std::fs::write(dir.join("part-77.new"), "x").unwrap();
        std::fs::write(dir.join("part-78"), "x").unwrap();
        {
            let (v, _) = open(d.path(), "m", shape);
            assert!(!v.unsure() && v.len() == 3000 && !files(&v).iter().any(|f| f == MOVING || f.contains("part-7")), "{:?}", files(&v));
            v.put(&[new(5, 2, false, &all[4])]).unwrap();
            let i = v.inner.write();
            // as if the passage had been put in again before the part forgot it
            let gone = i.parts[0].gone_now();
            assert_eq!(gone.iter().map(|x| x.count_ones()).sum::<u32>(), 1);
            i.fresh.flush().unwrap();
        }
        let part = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).find(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("part-"))).unwrap();
        std::fs::remove_file(part.with_file_name(part.file_name().unwrap().to_string_lossy().replace("part", "gone"))).unwrap();
        std::fs::write(dir.join(MOVING), "").unwrap();
        assert_eq!(open(d.path(), "m", shape).0.len(), 3000, "in both, but counted once");
        // a part that is lost: the others stay, and it is said that some are missing
        std::fs::write(&part, "not a part").unwrap();
        let (v, _) = open(d.path(), "m", shape);
        assert!(v.unsure() && v.len() == newest + 1 && v.chunks().len() == newest + 1);
        drop(v);
        // until somebody has made that good
        let (v, _) = open(d.path(), "m", shape);
        assert!(v.unsure());
        v.sure().unwrap();
        drop(v);
        assert!(!open(d.path(), "m", shape).0.unsure());
    }

    #[test]
    fn vectors_of_an_older_crowler_are_taken_over() {
        let d = tempfile::tempdir().unwrap();
        let mut rng = StdRng::seed_from_u64(23);
        let (_, all) = library(&mut rng, 500, 64);
        let shape = Shape::new(64, 2);
        let (dir, found) = {
            let (v, _) = open(d.path(), "m", shape);
            put(&v, &all, 0..500);
            v.remove(&[17]);
            v.flush().unwrap();
            (v.dir().to_path_buf(), v.search(&all[3], 20, false, &Only::ALL).texts)
        };
        // as 0.2 kept them: rows of 12 bytes in a file of their own
        let each = std::fs::read(dir.join("each")).unwrap();
        std::fs::write(dir.join("rows"), each.chunks_exact(16).flat_map(|r| r[..12].to_vec()).collect::<Vec<_>>()).unwrap();
        std::fs::remove_file(dir.join("each")).unwrap();
        let mut head = std::fs::read(dir.join("head")).unwrap();
        head[..8].copy_from_slice(&0x4352_4f57_4c56_3032u64.to_le_bytes());
        std::fs::write(dir.join("head"), head).unwrap();
        let (v, dropped) = Vectors::open(d.path(), "m", shape, &|i| (i as u16 + 1, 3)).unwrap();
        assert!(!dropped && v.unsure() && v.len() == 499 && !v.has(17) && !dir.join("rows").exists());
        assert_eq!(v.search(&all[3], 20, false, &Only::ALL).texts, found);
        let of_one: Vec<bool> = (0..300).map(|s| s == 5).collect();
        assert_eq!(v.search(&all[3], 20, false, &Only { kinds: 1 << 3, sources: Some(&of_one), ..Only::ALL }).texts.iter().map(|h| h.item).collect::<Vec<_>>(), [4]);
    }
}
