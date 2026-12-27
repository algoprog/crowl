//! Very many vectors in one file that never changes, sorted so that near ones lie together.
//!
//! The rows are in lists of a few hundred around a middle, those of texts and those of pictures apart, and the lists in
//! groups around middles of their own. A search compares the question with the middles and then reads only the nearest
//! lists, some megabytes however large the file is. Nothing of it has to be in memory: the system keeps there what is
//! used. Only what is gone is noted beside it.

use std::fs::{File, OpenOptions};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, ensure};
use memmap2::{Mmap, MmapMut};

use super::{Block, Question, ROW, Row, Shape, scale, worth};

pub const MAGIC: u64 = 0x4352_4f57_4c50_3031; // "CROWLP01"
/// Bits kept of each number of a middle: there are few of them, and which lists are read hangs on them.
pub const MIDDLE_BITS: usize = 4;
/// Passages whose numbers are kept beside each other, for finding one again.
pub const TOGETHER: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Head {
    pub magic: u64,
    pub stamp: u64,
    pub rows: u64,
    pub lists: u64,
    pub groups: u64,
    /// Those of texts, which come first; the others are of pictures.
    pub text_rows: u64,
    pub text_lists: u64,
    pub text_groups: u64,
    /// Bytes a passage's number takes within those it is kept beside: 2 or 4.
    pub narrow: u64,
    /// Where each of the sections below begins.
    pub at: [u64; SECTIONS],
    pub size: u64,
}
pub const SECTIONS: usize = 11;
/// For each list what its rows are, then their first layers.
pub const ROWS: usize = 0;
/// The other layers of every row.
pub const REST: usize = 1;
/// Lists: where each begins, the first layers of their middles, the other layers. The same for groups.
pub const LISTS: usize = 2;
pub const GROUPS: usize = 5;
/// Rows taken here and there: what they are, then all their layers.
pub const SOME: usize = 8;
/// Passages by number: the first of each `TOGETHER`, how far each is behind that, and its row.
pub const CHUNKS: usize = 9;
pub const CHUNK_ROWS: usize = 10;

/// The middle of a list or a group.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Middle {
    /// The row or list it begins with.
    pub from: u32,
    /// The scales of its bits.
    pub first: u16,
    pub whole: u16,
    /// Which kinds there are among its rows, and which sources: a bit for each, some sources share one.
    pub kinds: u32,
    pub sources: u32,
}
pub const MIDDLE: usize = std::mem::size_of::<Middle>();

/// The middles of all lists, or of all groups, with one more that says where the last one ends.
#[derive(Clone, Copy)]
pub struct Middles<'a> {
    pub each: &'a [Middle],
    first: &'a [u8],
    rest: &'a [u8],
    wide: usize,
}
impl<'a> Middles<'a> {
    pub fn len(&self) -> usize {
        self.each.len() - 1
    }
    /// The rows of a list, or the lists of a group.
    pub fn of(&self, i: usize) -> Range<usize> {
        self.each[i].from as usize..self.each[i + 1].from as usize
    }
    /// Which one a row or list belongs to.
    fn having(&self, x: usize) -> usize {
        self.each.partition_point(|m| m.from as usize <= x) - 1
    }
    fn layers(&self, i: usize) -> impl Iterator<Item = &'a [u8]> {
        let more = self.wide * (MIDDLE_BITS - 1);
        std::iter::once(&self.first[i * self.wide..(i + 1) * self.wide]).chain(self.rest[i * more..(i + 1) * more].chunks_exact(self.wide))
    }
    /// The middle as numbers, as good as its bits allow.
    pub fn numbers(&self, i: usize) -> Vec<f32> {
        let mut v = vec![0f32; self.wide * 8];
        for (k, l) in self.layers(i).enumerate() {
            super::bits::add_layer(l, worth(MIDDLE_BITS, k) * scale(self.each[i].whole), &mut v);
        }
        v
    }
    /// The `most` nearest to the question of some of these, in no order. The nearer ones are compared by all layers, the
    /// others by their first. `may` says which count.
    pub fn nearest(&self, q: &Question, among: Range<usize>, most: usize, may: impl Fn(&Middle) -> bool, out: &mut Vec<(f32, u32)>) {
        const WHOLE: usize = 512;
        if among.is_empty() {
            return;
        }
        let mut first = vec![0f32; among.len()];
        q.first.pulls(&self.first[among.start * self.wide..among.end * self.wide], self.wide, &mut first);
        let from = out.len();
        out.extend(first.iter().zip(&self.each[among.clone()]).zip(among).filter(|((_, m), _)| may(m)).map(|((s, m), i)| (s * scale(m.first), i as u32)));
        let all = &mut out[from..];
        let near = all.len().min(WHOLE);
        if near < all.len() {
            all.select_nth_unstable_by(near, |a, b| b.0.total_cmp(&a.0));
        }
        for (s, i) in &mut all[..near] {
            *s = self.layers(*i as usize).enumerate().map(|(k, l)| worth(MIDDLE_BITS, k) * q.whole.pull(l)).sum::<f32>() * scale(self.each[*i as usize].whole);
        }
        if all.len() > most {
            all.select_nth_unstable_by(most, |a, b| b.0.total_cmp(&a.0));
            out.truncate(from + most);
        }
    }
}
/// Leaves the `most` best, in no order.
pub fn best_of<T>(all: &mut Vec<(f32, T)>, most: usize) {
    if all.len() > most && most > 0 {
        all.select_nth_unstable_by(most - 1, |a, b| b.0.total_cmp(&a.0));
        all.truncate(most);
    }
}

pub struct Part {
    pub number: u32,
    pub head: Head,
    /// Bytes of one layer, and of all but the first.
    wide: usize,
    more: usize,
    file: Mmap,
    path: PathBuf,
    /// A bit for each row that is gone, after a count of them.
    gone: MmapMut,
}

/// Plain numbers read where they lie in the file.
fn cast<T: Copy>(b: &[u8]) -> &[T] {
    debug_assert!(b.as_ptr().cast::<T>().is_aligned());
    unsafe { std::slice::from_raw_parts(b.as_ptr().cast(), b.len() / std::mem::size_of::<T>()) }
}
pub fn bytes<T: Copy>(x: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(x.as_ptr().cast(), std::mem::size_of_val(x)) }
}

pub fn name(number: u32) -> String {
    format!("part-{number}")
}
pub fn gone_name(number: u32) -> String {
    format!("gone-{number}")
}

impl Part {
    pub fn open(dir: &Path, number: u32, stamp: u64, shape: Shape) -> Result<Part> {
        let path = dir.join(name(number));
        let file = unsafe { Mmap::map(&File::open(&path).with_context(|| format!("cannot open {}", path.display()))?)? };
        ensure!(file.len() >= std::mem::size_of::<Head>(), "{} is cut off", path.display());
        let head = cast::<Head>(&file[..std::mem::size_of::<Head>()])[0];
        ensure!(head.magic == MAGIC && head.stamp == stamp && head.size == file.len() as u64, "{} is not whole", path.display());
        let gone = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(gone_name(number)))?;
        gone.set_len(8 + head.rows.div_ceil(64) * 8)?;
        let wide = shape.layer();
        Ok(Part { number, head, wide, more: wide * (shape.bits - 1), file, path, gone: unsafe { MmapMut::map_mut(&gone)? } })
    }

    pub fn rows(&self) -> usize {
        self.head.rows as usize
    }
    /// Rows that are not gone.
    pub fn len(&self) -> usize {
        self.rows().saturating_sub(self.gone()[0].load(Ordering::Relaxed) as usize)
    }
    fn section(&self, which: usize, from: usize, len: usize) -> &[u8] {
        let at = self.head.at[which] as usize + from;
        &self.file[at..at + len]
    }
    fn middles(&self, which: usize, n: usize) -> Middles<'_> {
        Middles { each: cast(self.section(which, 0, (n + 1) * MIDDLE)), first: self.section(which + 1, 0, n * self.wide), rest: self.section(which + 2, 0, n * self.wide * (MIDDLE_BITS - 1)), wide: self.wide }
    }
    pub fn lists(&self) -> Middles<'_> {
        self.middles(LISTS, self.head.lists as usize)
    }
    pub fn groups(&self) -> Middles<'_> {
        self.middles(GROUPS, self.head.groups as usize)
    }
    /// The rows, lists and groups that are of texts, or of pictures.
    pub fn of(&self, picture: bool) -> [Range<usize>; 3] {
        let h = &self.head;
        [(h.text_rows, h.rows), (h.text_lists, h.lists), (h.text_groups, h.groups)].map(|(texts, all)| if picture { texts as usize..all as usize } else { 0..texts as usize })
    }

    /// What the rows of a list are, and their first layers.
    fn firsts(&self, rows: Range<usize>) -> (&[Row], &[u8]) {
        let n = rows.len();
        let b = self.section(ROWS, rows.start * (ROW + self.wide), n * (ROW + self.wide));
        (cast(&b[..n * ROW]), &b[n * ROW..])
    }
    pub fn list(&self, l: usize) -> Block<'_> {
        let rows = self.lists().of(l);
        let (each, first) = self.firsts(rows.clone());
        Block { rows: each, first, rest: self.section(REST, rows.start * self.more, rows.len() * self.more), of: Some((self, rows.start)) }
    }
    /// The list that has a row, and at which place.
    pub fn having(&self, row: usize) -> (Block<'_>, usize) {
        let lists = self.lists();
        let l = lists.having(row);
        (self.list(l), row - lists.of(l).start)
    }
    /// Some of the texts, or of the pictures (`told` says which): what they are, and all layers of each.
    pub fn some(&self, picture: bool) -> (&[Row], &[u8]) {
        let [of, ..] = self.of(picture);
        let n = super::sampled(of.len());
        let (before, all) = (if picture { super::sampled(of.start) } else { 0 }, super::sampled(self.of(false)[0].len()) + super::sampled(self.of(true)[0].len()));
        let one = self.wide + self.more;
        (cast(self.section(SOME, before * ROW, n * ROW)), self.section(SOME, all * ROW + before * one, n * one))
    }

    // ---- what is gone

    fn gone(&self) -> &[AtomicU64] {
        unsafe { std::slice::from_raw_parts(self.gone.as_ptr().cast(), self.gone.len() / 8) }
    }
    #[inline]
    pub fn is_gone(&self, row: usize) -> bool {
        self.gone()[1 + row / 64].load(Ordering::Relaxed) >> (row % 64) & 1 == 1
    }
    /// Takes a row out. False: it was already.
    pub fn take_out(&self, row: usize) -> bool {
        let new = self.gone()[1 + row / 64].fetch_or(1 << (row % 64), Ordering::Relaxed) >> (row % 64) & 1 == 0;
        if new {
            self.gone()[0].fetch_add(1, Ordering::Relaxed);
        }
        new
    }
    /// What is gone now, to be told apart later from what went since.
    pub fn gone_now(&self) -> Vec<u64> {
        self.gone()[1..].iter().map(|x| x.load(Ordering::Relaxed)).collect()
    }
    /// The passages that went since.
    pub fn gone_since(&self, then: &[u64]) -> Vec<u64> {
        let new = self.gone()[1..].iter().zip(then).enumerate().map(|(i, (now, then))| (i, now.load(Ordering::Relaxed) & !then)).filter(|x| x.1 != 0);
        new.flat_map(|(i, bits)| (0..64).filter(move |b| bits >> b & 1 == 1).map(move |b| i * 64 + b)).map(|row| { let (b, i) = self.having(row); b.rows[i].chunk() }).collect()
    }
    pub fn flush(&self) -> Result<()> {
        Ok(self.gone.flush()?)
    }

    fn chunk_row(&self, i: usize) -> usize {
        cast::<u32>(self.section(CHUNK_ROWS, i * 4, 4))[0] as usize
    }
    /// The row of a passage, when it is here and not gone.
    pub fn find(&self, chunk: u64) -> Option<usize> {
        let heads: &[u64] = cast(self.section(CHUNKS, 0, self.rows().div_ceil(TOGETHER) * 8));
        let b = heads.partition_point(|h| *h <= chunk).checked_sub(1)?;
        let (from, to) = (b * TOGETHER, ((b + 1) * TOGETHER).min(self.rows()));
        let (behind, narrow, before) = (chunk - heads[b], self.head.narrow as usize, heads.len() * 8);
        let list = self.section(CHUNKS, before + from * narrow, (to - from) * narrow);
        let i = if narrow == 2 { cast::<u16>(list).binary_search(&u16::try_from(behind).ok()?).ok()? } else { cast::<u32>(list).binary_search(&u32::try_from(behind).ok()?).ok()? };
        let row = self.chunk_row(from + i);
        (!self.is_gone(row)).then_some(row)
    }
    /// All passages that are here and not gone, by number.
    pub fn chunks(&self) -> impl Iterator<Item = u64> {
        let heads: &[u64] = cast(self.section(CHUNKS, 0, self.rows().div_ceil(TOGETHER) * 8));
        let narrow = self.head.narrow as usize;
        let list = self.section(CHUNKS, heads.len() * 8, self.rows() * narrow);
        let behind = move |i: usize| if narrow == 2 { cast::<u16>(list)[i] as u64 } else { cast::<u32>(list)[i] as u64 };
        (0..self.rows()).filter(|i| !self.is_gone(self.chunk_row(*i))).map(move |i| heads[i / TOGETHER] + behind(i))
    }

    /// Bytes on the disk.
    #[cfg(test)]
    pub fn size(&self) -> u64 {
        self.head.size
    }
    pub fn delete(&self) {
        // Windows keeps what is still read from; it goes at the next start
        _ = std::fs::remove_file(&self.path);
        _ = std::fs::remove_file(self.path.with_file_name(gone_name(self.number)));
    }
}
