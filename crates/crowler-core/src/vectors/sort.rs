//! Sorts vectors into a new part: out of the newest ones, or out of several smaller parts.
//!
//! First the middles are found, from a sample. Rows go to the nearest of a few middles, each middle moves to the mean of
//! its rows, and that some times over (k-means); very many lists are found in steps, first the groups and then the lists
//! of each. Then every row goes to the list whose middle is nearest, looked for only near the list it lay in before. So
//! the work for a row is about the same however many there are, and only small parts of it are in memory at a time. The
//! bits of a row stay as they are, however often it is moved.

use std::fs::File;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result};
use half::f16;
use rand::rngs::SmallRng;
use rand::{Rng, SeedableRng};
use rayon::prelude::*;

use super::bits::{Asked, add_layer, code_with, unit};
use super::part::{self, Head, MIDDLE, MIDDLE_BITS, Middle, Part, TOGETHER, bytes};
use super::{Block, Question, ROW, Row, Shape, sampled, scale, step, told, worth};

/// Rows a list should have: few, so that only near ones are read, but enough that the middles take little room.
const LIST: usize = 256;
/// Lists of a group, about.
const GROUP: usize = 128;
/// Rows looked at to find a middle, and how often it moves.
const SAMPLE: usize = 64;
const ROUNDS: usize = 7;
/// Groups near a row's old list, and lists of theirs, that it may go to.
const NEAR_GROUPS: usize = 12;
const NEAR_LISTS: usize = 128;
/// A passage's number (from the least on) and its row are sorted as one number: bits for the row.
const ROW_BITS: u32 = 28;
/// So all of these are smaller.
pub const CHUNKS: u64 = 1 << (64 - ROW_BITS);

/// Copies of rows that could change meanwhile, first of texts, then of pictures.
#[derive(Default)]
pub struct Copied {
    pub rows: Vec<Row>,
    pub first: Vec<u8>,
    pub rest: Vec<u8>,
}
pub enum Source<'a> {
    Part(&'a Part),
    Copied(&'a Copied),
}

/// All rows there are to sort, in blocks of texts alone or pictures alone.
struct Rows<'a> {
    from: &'a [Source<'a>],
    /// Which source, and which list of it or which rows.
    blocks: Vec<(u32, u32, u32)>,
    /// The number of each block's first row among all, and how many there are.
    starts: Vec<u32>,
    shape: Shape,
}
impl<'a> Rows<'a> {
    fn new(from: &'a [Source<'a>], shape: Shape) -> Rows<'a> {
        let mut all = Rows { from, blocks: vec![], starts: vec![0], shape };
        for (s, x) in from.iter().enumerate() {
            match x {
                Source::Part(p) => all.blocks.extend((0..p.lists().len() as u32).map(|l| (s as u32, l, 0))),
                Source::Copied(c) => {
                    let texts = c.rows.partition_point(|r| !r.picture());
                    for of in [0..texts, texts..c.rows.len()] {
                        all.blocks.extend(of.clone().step_by(LIST).map(|b| (s as u32, b as u32, (b + LIST).min(of.end) as u32)));
                    }
                }
            }
        }
        for b in 0..all.blocks.len() {
            all.starts.push(all.starts[b] + all.block(b).rows.len() as u32);
        }
        all
    }
    fn block(&self, b: usize) -> Block<'a> {
        let (s, l, to) = self.blocks[b];
        match &self.from[s as usize] {
            Source::Part(p) => p.list(l as usize),
            Source::Copied(c) => {
                let (from, to) = (l as usize, to as usize);
                let (wide, more) = (self.shape.layer(), self.shape.layer() * (self.shape.bits - 1));
                Block { rows: &c.rows[from..to], first: &c.first[from * wide..to * wide], rest: &c.rest[from * more..to * more], of: None }
            }
        }
    }
    /// A row by its number among all.
    fn row(&self, n: u32) -> (Block<'a>, usize) {
        let b = self.starts.partition_point(|s| *s <= n) - 1;
        (self.block(b), (n - self.starts[b]) as usize)
    }
    /// All layers of these rows, one row after the other.
    fn copy(&self, rows: &[u32]) -> Vec<u8> {
        let (wide, all) = (self.shape.layer(), self.shape.layer() * self.shape.bits);
        let mut out = vec![0; rows.len() * all];
        out.par_chunks_mut(all).with_min_len(256).zip(rows).for_each(|(out, n)| {
            let (b, i) = self.row(*n);
            let (first, rest) = b.layers(i);
            out[..wide].copy_from_slice(first);
            out[wide..].copy_from_slice(rest);
        });
        out
    }
}

/// Middles while they are looked for: all layers of each side by side, the one that says least first, as a question has them.
#[derive(Default)]
struct Mids {
    bits: Vec<u8>,
    scales: Vec<(f32, f32)>,
}
impl Mids {
    fn of(vectors: impl Iterator<Item = Vec<f32>>) -> Mids {
        let mut m = Mids::default();
        vectors.for_each(|v| m.push(&v));
        m
    }
    fn push(&mut self, v: &[f32]) {
        // the best step for numbers that are spread as evenly as these is among a few
        let c = code_with(v, MIDDLE_BITS, 7..=12);
        c.layers.chunks_exact(v.len() / 8).rev().for_each(|l| self.bits.extend_from_slice(l));
        self.scales.push((c.first, c.whole));
    }
    fn append(&mut self, o: Mids) {
        self.bits.extend(o.bits);
        self.scales.extend(o.scales);
    }
    fn len(&self) -> usize {
        self.scales.len()
    }
    fn wide(&self) -> usize {
        self.bits.len() / self.len().max(1) / MIDDLE_BITS
    }
    fn layers(&self, i: usize) -> &[u8] {
        let all = self.wide() * MIDDLE_BITS;
        &self.bits[i * all..(i + 1) * all]
    }
    fn ask(&self, i: usize) -> Asked<'_> {
        Asked::of(self.layers(i), self.wide() * 8, MIDDLE_BITS, self.scales[i].1 * 0.5)
    }
    fn all(&self) -> Vec<Asked<'_>> {
        (0..self.len()).map(|i| self.ask(i)).collect()
    }
    fn numbers(&self, i: usize) -> Vec<f32> {
        let mut v = vec![0f32; self.wide() * 8];
        for (k, l) in self.layers(i).chunks_exact(self.wide()).rev().enumerate() {
            add_layer(l, worth(MIDDLE_BITS, k) * self.scales[i].1, &mut v);
        }
        v
    }
    /// The nearest `most` of some of these, by the first layer of each.
    fn nearest(&self, q: &Question, among: Range<usize>, most: usize, out: &mut Vec<(f32, u32)>) {
        if among.is_empty() {
            return;
        }
        let (wide, all) = (self.wide(), self.wide() * MIDDLE_BITS);
        let mut s = vec![0f32; among.len()];
        q.first.pulls(&self.bits[among.start * all + all - wide..], all, &mut s);
        let mut near: Vec<(f32, u32)> = s.into_iter().zip(among).map(|(s, i)| (s * self.scales[i].0, i as u32)).collect();
        part::best_of(&mut near, most);
        out.append(&mut near);
    }
}

/// How well a middle fits each of some rows, up to a scale of the row's own. The first layers of the rows, and their
/// others, each lie so many bytes apart.
fn fits(a: &Asked, first: (&[u8], usize), rest: (&[u8], usize), shape: Shape, out: &mut [f32], one: &mut [f32]) {
    a.pulls(first.0, first.1, out);
    out.iter_mut().for_each(|s| *s *= worth(shape.bits, 0));
    for k in 1..shape.bits {
        a.pulls(&rest.0[(k - 1) * shape.layer()..], rest.1, one);
        let w = worth(shape.bits, k);
        out.iter_mut().zip(&*one).for_each(|(s, x)| *s += w * x);
    }
}

/// For each row (all layers of each side by side), which of these is nearest.
fn nearest(rows: &[u8], shape: Shape, mids: &[Asked]) -> Vec<u32> {
    const N: usize = 64;
    let (wide, all) = (shape.layer(), shape.layer() * shape.bits);
    let mut to = vec![0u32; rows.len() / all];
    to.par_chunks_mut(N).zip(rows.par_chunks(N * all)).for_each(|(to, rows)| {
        let n = to.len();
        let (mut best, mut sum, mut one) = ([f32::MIN; N], [0f32; N], [0f32; N]);
        for (m, a) in mids.iter().enumerate() {
            fits(a, (rows, all), (&rows[wide..], all), shape, &mut sum[..n], &mut one[..n]);
            for i in 0..n {
                if sum[i] > best[i] {
                    (best[i], to[i]) = (sum[i], m as u32);
                }
            }
        }
    });
    to
}

/// `k` middles for these rows: each row goes to the nearest, each middle to the mean of its rows, some times over.
fn middles(rows: &[u8], shape: Shape, k: usize, rng: &mut SmallRng) -> Mids {
    let (wide, all) = (shape.layer(), shape.layer() * shape.bits);
    let n = rows.len() / all;
    let add = |i: usize, sum: &mut [f32]| (0..shape.bits).for_each(|l| add_layer(&rows[i * all + l * wide..i * all + (l + 1) * wide], worth(shape.bits, l), sum));
    let mean = |of: &[usize]| {
        let mut sum = vec![0f32; wide * 8];
        of.iter().for_each(|i| add(*i, &mut sum));
        unit(&sum)
    };
    let mut mids = Mids::of(rand::seq::index::sample(rng, n, k.min(n)).into_iter().map(|i| mean(&[i])));
    for _ in 0..ROUNDS {
        let mut of = vec![vec![]; mids.len()];
        nearest(rows, shape, &mids.all()).iter().enumerate().for_each(|(i, m)| of[*m as usize].push(i));
        // one without rows of its own begins again at a row of the largest
        let largest = (0..of.len()).max_by_key(|m| of[*m].len()).unwrap_or_default();
        for m in 0..of.len() {
            if of[m].is_empty() {
                of[m] = vec![of[largest][rng.random_range(0..of[largest].len())]];
            }
        }
        mids = Mids::of(of.par_iter().map(|o| mean(o)).collect::<Vec<_>>().into_iter());
    }
    mids
}

/// Middles for about `want` lists, in groups of such as lie close together.
fn groups(rows: &Rows, sample: &[u32], want: usize, seed: u64, go_on: &(dyn Fn() -> bool + Sync)) -> Vec<Mids> {
    let mut rng = SmallRng::seed_from_u64(seed);
    if want <= GROUP * 3 / 2 || !go_on() {
        return vec![middles(&rows.copy(sample), rows.shape, want, &mut rng)];
    }
    let k = want.div_ceil(GROUP).min(GROUP);
    let few: Vec<u32> = sample.iter().step_by((sample.len() / (k * SAMPLE * 2)).max(1)).copied().collect();
    let mids = middles(&rows.copy(&few), rows.shape, k, &mut rng);
    let ask = mids.all();
    let mut of = vec![vec![]; mids.len()];
    for some in sample.chunks(1 << 16) {
        some.iter().zip(nearest(&rows.copy(some), rows.shape, &ask)).for_each(|(n, m)| of[m as usize].push(*n));
    }
    of.into_par_iter()
        .enumerate()
        .filter(|(_, o)| !o.is_empty())
        .flat_map_iter(|(i, o)| groups(rows, &o, (want * o.len()).div_ceil(sample.len()), seed * 131 + i as u64 + 1, go_on))
        .collect()
}

/// Writes at a place in a file, whatever other threads write elsewhere.
fn write_at(f: &File, b: &[u8], at: u64) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::FileExt::write_all_at(f, b, at).context("no room on the disk for the vectors")?;
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < b.len() {
            done += std::os::windows::fs::FileExt::seek_write(f, &b[done..], at + done as u64).context("no room on the disk for the vectors")?;
        }
    }
    Ok(())
}
/// Reads what was written there.
fn read_at(f: &File, b: &mut [u8], at: u64) -> Result<()> {
    #[cfg(unix)]
    std::os::unix::fs::FileExt::read_exact_at(f, b, at)?;
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < b.len() {
            let n = std::os::windows::fs::FileExt::seek_read(f, &mut b[done..], at + done as u64)?;
            anyhow::ensure!(n > 0, "the vectors are cut off");
            done += n;
        }
    }
    Ok(())
}

/// Writes the sections behind the rows one after the other, each piece by piece: some are too large to be made whole.
struct Sections<'a> {
    file: &'a File,
    end: u64,
}
impl Sections<'_> {
    fn add<B: AsRef<[u8]>>(&mut self, head: &mut Head, which: usize, pieces: impl Iterator<Item = B>) -> Result<()> {
        self.end = self.end.next_multiple_of(64);
        head.at[which] = self.end;
        for p in pieces {
            write_at(self.file, p.as_ref(), self.end)?;
            self.end += p.as_ref().len() as u64;
        }
        Ok(())
    }
}

/// A slice cut at these places, so that several threads can fill it.
fn cut<'a, T>(mut all: &'a mut [T], at: &[usize]) -> Vec<&'a mut [T]> {
    let mut out = vec![];
    for w in at.windows(2) {
        let (one, more) = all.split_at_mut(w[1] - w[0]);
        out.push(one);
        all = more;
    }
    out
}

/// What one group became.
#[derive(Default)]
struct Sorted {
    /// Its lists, and of their middles the first layer of each and the others.
    lists: Vec<Middle>,
    first: Vec<u8>,
    rest: Vec<u8>,
    /// The sum of these middles.
    sum: Vec<f32>,
    /// Rows taken here and there.
    some: Vec<Row>,
    layers: Vec<u8>,
    /// The least number of a passage.
    least: u64,
}
/// A middle as it is kept: its scales go to `m`.
fn kept(v: &[f32], m: &mut Middle) -> Vec<u8> {
    let c = code_with(v, MIDDLE_BITS, 5..=13);
    (m.first, m.whole) = (f16::from_f32(c.first).to_bits(), f16::from_f32(c.whole).to_bits());
    c.layers
}

/// Makes a part of all rows of these sources that are not gone. None when it was told to stop, or there are none.
pub fn sort(dir: &Path, number: u32, stamp: u64, shape: Shape, from: &[Source], go_on: &(dyn Fn() -> bool + Sync)) -> Result<Option<Part>> {
    let rows = Rows::new(from, shape);
    let (wide, bits) = (shape.layer(), shape.bits);
    let more = wide * (bits - 1);
    let blocks = rows.blocks.len();
    let all = rows.starts[blocks] as usize;
    // texts, and pictures
    let picture: Vec<bool> = (0..blocks).map(|b| rows.block(b).rows.first().is_some_and(Row::picture)).collect();
    let here: Vec<usize> = (0..blocks).into_par_iter().map(|b| { let b = rows.block(b); (0..b.rows.len()).filter(|i| b.here(*i)).count() }).collect();
    let n = [false, true].map(|p| (0..blocks).filter(|b| picture[*b] == p).map(|b| here[b]).sum::<usize>());
    if n == [0, 0] {
        return Ok(None);
    }

    // the middles, each kind's from a sample of its own
    let mut mids = Mids::default();
    let mut over = Mids::default();
    let mut group_from = vec![0usize];
    let mut of_texts = 0;
    for (kind, n) in n.into_iter().enumerate() {
        let want = n.div_ceil(LIST);
        let share = ((want * SAMPLE) as f64 / n.max(1) as f64).min(1.0);
        let mut rng = SmallRng::seed_from_u64(n as u64);
        let mut sample = vec![];
        for b in (0..blocks).filter(|b| picture[*b] == (kind == 1)) {
            let x = rows.block(b);
            sample.extend((0..x.rows.len()).filter(|i| x.here(*i) && (share >= 1.0 || rng.random::<f64>() < share)).map(|i| rows.starts[b] + i as u32));
        }
        if !sample.is_empty() {
            for g in groups(&rows, &sample, want, 1, go_on) {
                let mut sum = vec![0f32; wide * 8];
                (0..g.len()).for_each(|i| sum.iter_mut().zip(g.numbers(i)).for_each(|(s, x)| *s += x));
                over.push(&unit(&sum));
                mids.append(g);
                group_from.push(mids.len());
            }
        }
        if kind == 0 {
            of_texts = over.len();
        }
    }
    if !go_on() {
        return Ok(None);
    }

    // every row to a list: of those that are near the one it lay in before
    let lists = mids.len();
    let mut to = vec![u32::MAX; all];
    let starts: Vec<usize> = rows.starts.iter().map(|s| *s as usize).collect();
    cut(&mut to, &starts).into_par_iter().enumerate().for_each(|(b, to)| {
        if !go_on() {
            return;
        }
        let of = if picture[b] { of_texts..over.len() } else { 0..of_texts };
        let own = group_from[of.start]..group_from[of.end];
        let choice: Vec<u32> = match &rows.from[rows.blocks[b].0 as usize] {
            Source::Part(p) if own.len() > NEAR_LISTS * 2 => {
                let q = Question::new(&unit(&p.lists().numbers(rows.blocks[b].1 as usize)), bits);
                let (mut near, mut out) = (vec![], vec![]);
                over.nearest(&q, of, NEAR_GROUPS, &mut near);
                near.iter().for_each(|(_, g)| mids.nearest(&q, group_from[*g as usize]..group_from[*g as usize + 1], NEAR_LISTS, &mut out));
                part::best_of(&mut out, NEAR_LISTS);
                out.into_iter().map(|x| x.1).collect()
            }
            _ => own.map(|l| l as u32).collect(),
        };
        let x = rows.block(b);
        let (mut best, mut sum, mut one) = (vec![f32::MIN; to.len()], vec![0f32; to.len()], vec![0f32; to.len()]);
        for l in choice {
            fits(&mids.ask(l as usize), (x.first, wide), (x.rest, more), shape, &mut sum, &mut one);
            for i in 0..to.len() {
                if sum[i] > best[i] {
                    (best[i], to[i]) = (sum[i], l);
                }
            }
        }
        to.iter_mut().enumerate().filter(|(i, _)| !x.here(*i)).for_each(|(_, t)| *t = u32::MAX);
    });
    if !go_on() {
        return Ok(None);
    }

    // the rows of each list, by their number among all
    let mut starts = vec![0usize; lists + 1];
    to.iter().filter(|t| **t != u32::MAX).for_each(|t| starts[*t as usize + 1] += 1);
    (0..lists).for_each(|l| starts[l + 1] += starts[l]);
    let (n, texts) = (starts[lists], starts[group_from[of_texts]]);
    let mut next = starts.clone();
    let mut of = vec![0u32; n];
    for (i, t) in to.iter().enumerate().filter(|(_, t)| **t != u32::MAX) {
        of[next[*t as usize]] = i as u32;
        next[*t as usize] += 1;
    }
    drop((to, next, mids, over));

    // the file: the rows group by group, then what is small
    let path = dir.join(part::name(number));
    let beside = path.with_extension("new");
    let file = File::options().read(true).write(true).create(true).truncate(true).open(&beside).with_context(|| format!("cannot write {}", beside.display()))?;
    let mut head = Head { stamp, rows: n as u64, text_rows: texts as u64, ..Default::default() };
    head.at[part::ROWS] = 1 << 14;
    let one = ROW + wide * bits;
    let mut sorted: Vec<Sorted> = (0..group_from.len() - 1)
        .into_par_iter()
        .map(|g| -> Result<Sorted> {
            let mut s = Sorted { sum: vec![0.0; wide * 8], least: u64::MAX, ..Default::default() };
            let all = starts[group_from[g]]..starts[group_from[g + 1]];
            if all.is_empty() || !go_on() {
                return Ok(s);
            }
            let mut out = Vec::with_capacity(all.len() * one);
            let mut row = all.start;
            for l in group_from[g]..group_from[g + 1] {
                let mine = &of[starts[l]..starts[l + 1]];
                let layers = rows.copy(mine);
                let layers = |i: usize| &layers[i * wide * bits..(i + 1) * wide * bits];
                for these in apart(mine.len(), &layers, shape, g as u64) {
                    let mut sum = vec![0f32; wide * 8];
                    let mut m = Middle { from: row as u32, ..Default::default() };
                    for i in &these {
                        let (b, r) = rows.row(mine[*i]);
                        let r = b.rows[r];
                        out.extend_from_slice(bytes(&[r]));
                        layers(*i).chunks_exact(wide).enumerate().for_each(|(k, l)| add_layer(l, worth(bits, k) * scale(r.whole), &mut sum));
                        m.kinds |= r.kinds();
                        m.sources |= r.sources();
                        s.least = s.least.min(r.chunk());
                        let (nth, of) = if r.picture() { (row - texts, n - texts) } else { (row, texts) };
                        if nth == told(nth / step(of), of) {
                            s.some.push(r);
                            s.layers.extend_from_slice(layers(*i));
                        }
                        row += 1;
                    }
                    these.iter().for_each(|i| out.extend_from_slice(&layers(*i)[..wide]));
                    these.iter().for_each(|i| out.extend_from_slice(&layers(*i)[wide..]));
                    let middle = unit(&sum);
                    s.sum.iter_mut().zip(&middle).for_each(|(s, x)| *s += x);
                    let layers = kept(&middle, &mut m);
                    s.first.extend_from_slice(&layers[..wide]);
                    s.rest.extend_from_slice(&layers[wide..]);
                    s.lists.push(m);
                }
            }
            write_at(&file, &out, head.at[part::ROWS] + (all.start * one) as u64)?;
            Ok(s)
        })
        .collect::<Result<_>>()?;
    if !go_on() {
        drop(file);
        std::fs::remove_file(&beside)?;
        return Ok(None);
    }
    drop((of, starts));
    sorted.retain(|s| !s.lists.is_empty());

    let mut to = Sections { file: &file, end: head.at[part::ROWS] + (n * one) as u64 };
    // some of all rows, first what they are
    debug_assert_eq!(sorted.iter().map(|s| s.some.len()).sum::<usize>(), sampled(texts) + sampled(n - texts));
    to.add(&mut head, part::SOME, sorted.iter().map(|s| bytes(&s.some)).chain(sorted.iter().map(|s| &s.layers[..])))?;
    // the middles of groups, and of lists; behind the last of them stands where it ends
    let (mut each, mut layers) = (vec![], vec![]);
    for s in &sorted {
        let mut m = Middle { from: head.lists as u32, ..Default::default() };
        s.lists.iter().for_each(|l| (m.kinds, m.sources) = (m.kinds | l.kinds, m.sources | l.sources));
        layers.push(kept(&unit(&s.sum), &mut m));
        each.push(m);
        (head.groups, head.lists) = (head.groups + 1, head.lists + s.lists.len() as u64);
        if (s.lists[0].from as usize) < texts {
            (head.text_groups, head.text_lists) = (head.groups, head.lists);
        }
    }
    let end = |n: u64| Middle { from: n as u32, ..Default::default() };
    each.push(end(head.lists));
    to.add(&mut head, part::GROUPS, std::iter::once(bytes(&each)))?;
    to.add(&mut head, part::GROUPS + 1, layers.iter().map(|l| &l[..wide]))?;
    to.add(&mut head, part::GROUPS + 2, layers.iter().map(|l| &l[wide..]))?;
    to.add(&mut head, part::LISTS, sorted.iter().map(|s| bytes(&s.lists)).chain([bytes(&[end(n as u64)])]))?;
    to.add(&mut head, part::LISTS + 1, sorted.iter().map(|s| &s.first))?;
    to.add(&mut head, part::LISTS + 2, sorted.iter().map(|s| &s.rest))?;

    // where each passage went: read from the rows, since to remember it all the while would take a lot of memory
    let least = sorted.iter().map(|s| s.least).min().unwrap_or(0);
    let begins: Vec<usize> = sorted.iter().flat_map(|s| s.lists.iter().map(|l| l.from as usize)).chain([n]).collect();
    drop(sorted);
    let mut keys = vec![0u64; n];
    cut(&mut keys, &begins).into_par_iter().zip(&begins).try_for_each(|(keys, from)| {
        let mut here = vec![0; keys.len() * ROW];
        read_at(&file, &mut here, head.at[part::ROWS] + (from * one) as u64)?;
        keys.iter_mut().zip(here.as_chunks::<ROW>().0).enumerate().for_each(|(i, (k, r))| *k = (Row::read(r).chunk() - least) << ROW_BITS | (from + i) as u64);
        Ok::<_, anyhow::Error>(())
    })?;
    keys.par_sort_unstable();
    let heads: Vec<u64> = keys.iter().step_by(TOGETHER).map(|k| (k >> ROW_BITS) + least).collect();
    let behind = |i: usize| (keys[i] >> ROW_BITS) + least - heads[i / TOGETHER];
    let widest = (0..n).into_par_iter().map(behind).max().unwrap_or(0);
    let narrow = if widest <= u16::MAX as u64 { 2 } else if widest <= u32::MAX as u64 { 4 } else { 8 };
    head.narrow = narrow as u64;
    let pieces = || (0..n).step_by(1 << 16).map(|from| from..(from + (1 << 16)).min(n));
    let of_chunks = pieces().map(|p| p.flat_map(|i| behind(i).to_le_bytes().into_iter().take(narrow)).collect::<Vec<u8>>());
    to.add(&mut head, part::CHUNKS, std::iter::once(bytes(&heads).to_vec()).chain(of_chunks))?;
    to.add(&mut head, part::CHUNK_ROWS, pieces().map(|p| keys[p].iter().flat_map(|k| ((k & ((1 << ROW_BITS) - 1)) as u32).to_ne_bytes()).collect::<Vec<u8>>()))?;

    (head.magic, head.size) = (part::MAGIC, to.end);
    file.set_len(to.end)?;
    write_at(&file, bytes(&[head]), 0)?;
    file.sync_all()?;
    drop(file);
    _ = std::fs::remove_file(dir.join(part::gone_name(number)));
    std::fs::rename(&beside, &path)?;
    Part::open(dir, number, stamp, shape).map(Some)
}

/// The rows of a list, cut in several when there are too many: near ones stay together, unless all are the same.
fn apart<'a>(n: usize, layers: &impl Fn(usize) -> &'a [u8], shape: Shape, seed: u64) -> Vec<Vec<usize>> {
    if n <= LIST * 2 {
        return if n == 0 { vec![] } else { vec![(0..n).collect()] };
    }
    let rows: Vec<u8> = (0..n).flat_map(layers).copied().collect();
    let mids = middles(&rows, shape, n.div_ceil(LIST), &mut SmallRng::seed_from_u64(seed));
    let mut of = vec![vec![]; mids.len()];
    nearest(&rows, shape, &mids.all()).into_iter().enumerate().for_each(|(i, m)| of[m as usize].push(i));
    of.iter().flat_map(|o| o.chunks(LIST * 2)).map(<[usize]>::to_vec).collect()
}

// a middle takes as much as its place in the file says, and a list fits in what is looked at together
const _: () = assert!(MIDDLE == 16 && LIST * 2 <= super::BLOCK);
