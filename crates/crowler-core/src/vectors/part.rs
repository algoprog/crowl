//! Very many vectors in one file that never changes, sorted so that near ones lie together.
//!
//! The rows are in lists of a few hundred around a middle, those of texts and those of pictures apart, and the lists in
//! groups around middles of their own. A search compares the question with the middles and then reads only the nearest
//! lists, some megabytes however large the file is. All of a list lies in one place, so that the disk is asked for it
//! once. Nothing of it has to be in memory: the system keeps there what is used. Only what is gone is noted beside it.

use std::fs::{File, OpenOptions};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context, Result, ensure};
use memmap2::{Mmap, MmapMut};

use super::{Block, Question, ROW, Row, Shape, scale, worth};
use crate::ahead::Ahead;

pub const MAGIC: u64 = 0x4352_4f57_4c50_3032; // "CROWLERP02"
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
    /// Bytes a passage's number takes within those it is kept beside: 2, 4 or 8.
    pub narrow: u64,
    /// Where each of the sections below begins.
    pub at: [u64; SECTIONS],
    pub size: u64,
}
pub const SECTIONS: usize = 10;
/// For each list what its rows are, then their first layers, then the other layers of each.
pub const ROWS: usize = 0;
/// Lists: where each begins, the first layers of their middles, the other layers. The same for groups.
pub const LISTS: usize = 1;
pub const GROUPS: usize = 4;
/// Rows taken here and there: what they are, then all their layers.
pub const SOME: usize = 7;
/// Passages by number: the first of each `TOGETHER`, how far each is behind that, and its row.
pub const CHUNKS: usize = 8;
pub const CHUNK_ROWS: usize = 9;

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
    /// Where they and their first layers are in the file.
    at: [usize; 2],
    file: &'a Ahead,
}
impl<'a> Middles<'a> {
    pub fn len(&self) -> usize {
        self.each.len() - 1
    }
    /// The rows of a list, or the lists of a group.
    pub fn of(&self, i: usize) -> Range<usize> {
        self.each[i].from as usize..self.each[i + 1].from as usize
    }
    fn layers(&self, i: usize) -> impl Iterator<Item = &'a [u8]> {
        let more = self.wide * (MIDDLE_BITS - 1);
        std::iter::once(&self.first[i * self.wide..(i + 1) * self.wide]).chain(self.rest[i * more..(i + 1) * more].chunks_exact(self.wide))
    }
    /// All of these will be compared soon.
    pub fn expect(&self, those: impl Iterator<Item = Range<usize>>) {
        self.file.expect(those.flat_map(|r| [(self.at[0], MIDDLE), (self.at[1], self.wide)].map(|(at, one)| at + r.start * one..at + r.end * one)));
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
    ahead: Ahead,
    /// A bit for each row that is gone, after a count of them.
    gone: MmapMut,
    gone_ahead: Ahead,
    /// The last of all, so that nothing is read from them any more when they go.
    files: Files,
}

/// The files of a part.
struct Files {
    both: [PathBuf; 2],
    /// Whether they go with the last who reads from them.
    late: AtomicBool,
}
impl Files {
    /// False: one of them cannot be removed yet.
    fn remove(&self) -> bool {
        self.both.iter().filter(|f| std::fs::remove_file(f).is_err()).count() == 0
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        if self.late.load(Ordering::Relaxed) {
            self.remove();
        }
    }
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
        let both = [name(number), gone_name(number)].map(|f| dir.join(f));
        let path = &both[0];
        let from = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
        let file = unsafe { Mmap::map(&from)? };
        let ahead = Ahead::new(from, file.as_ptr());
        ensure!(file.len() >= std::mem::size_of::<Head>(), "{} is cut off", path.display());
        let head = cast::<Head>(&file[..std::mem::size_of::<Head>()])[0];
        ensure!(head.magic == MAGIC && head.stamp == stamp && head.size == file.len() as u64, "{} is not whole", path.display());
        let of_gone = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&both[1])?;
        crate::longer(&of_gone, 8 + head.rows.div_ceil(64) * 8).context("no room on the disk for the vectors")?;
        let gone = unsafe { MmapMut::map_mut(&of_gone)? };
        let wide = shape.layer();
        Ok(Part { number, head, wide, more: wide * (shape.bits - 1), file, ahead, gone_ahead: Ahead::new(of_gone, gone.as_ptr()), gone, files: Files { both, late: AtomicBool::new(false) } })
    }

    pub fn rows(&self) -> usize {
        self.head.rows as usize
    }
    /// Rows that are not gone.
    pub fn len(&self) -> usize {
        self.rows().saturating_sub(self.gone()[0].load(Ordering::Relaxed) as usize)
    }
    /// Where some of a section is in the file.
    fn place(&self, which: usize, from: usize, len: usize) -> Range<usize> {
        let at = self.head.at[which] as usize + from;
        at..at + len
    }
    fn section(&self, which: usize, from: usize, len: usize) -> &[u8] {
        &self.file[self.place(which, from, len)]
    }
    fn middles(&self, which: usize, n: usize) -> Middles<'_> {
        Middles {
            each: cast(self.section(which, 0, (n + 1) * MIDDLE)),
            first: self.section(which + 1, 0, n * self.wide),
            rest: self.section(which + 2, 0, n * self.wide * (MIDDLE_BITS - 1)),
            wide: self.wide,
            at: [which, which + 1].map(|w| self.head.at[w] as usize),
            file: &self.ahead,
        }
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

    /// Where all of a list is.
    fn all_of(&self, rows: &Range<usize>) -> Range<usize> {
        let one = ROW + self.wide + self.more;
        self.place(ROWS, rows.start * one, rows.len() * one)
    }
    /// These lists will be looked at soon. `whole`: not only what their rows are.
    pub fn expect(&self, lists: impl Iterator<Item = usize> + Clone, whole: bool) {
        let all = self.lists();
        self.ahead.expect(lists.clone().map(|l| {
            let (rows, at) = (all.of(l), self.all_of(&all.of(l)));
            if whole { at } else { at.start..at.start + rows.len() * ROW }
        }));
        self.gone_ahead.expect(lists.map(|l| self.gone_at(all.of(l))));
    }
    pub fn list(&self, l: usize) -> Block<'_> {
        self.block(self.lists().of(l))
    }
    /// All of a list, by its rows.
    fn block(&self, rows: Range<usize>) -> Block<'_> {
        let (each, layers) = self.file[self.all_of(&rows)].split_at(rows.len() * ROW);
        let (first, rest) = layers.split_at(rows.len() * self.wide);
        Block { rows: cast(each), first, rest, of: Some((self, rows.start)) }
    }
    /// For each of these rows, which grow, the list that has it, and at which place.
    pub fn having(&self, rows: &[usize]) -> Vec<(Block<'_>, usize)> {
        let (lists, those) = (self.lists(), rows.iter().map(|r| *r as u64).collect::<Vec<_>>());
        let of = self.ahead.upto(lists.at[0], &lists.each[..lists.len()], |m| m.from as u64, &those);
        self.those(&of.into_iter().zip(rows).map(|(n, row)| (n - 1, row - lists.of(n - 1).start)).collect::<Vec<_>>())
    }
    /// These rows, each told by its list and its place in that. Of the disk no more is asked for than they are.
    pub fn those(&self, those: &[(usize, usize)]) -> Vec<(Block<'_>, usize)> {
        let lists = self.lists();
        for (before, one) in [(0, ROW), (ROW, self.wide), (ROW + self.wide, self.more)] {
            self.ahead.expect(those.iter().map(|(l, i)| {
                let rows = lists.of(*l);
                let at = self.all_of(&rows).start + rows.len() * before + i * one;
                at..at + one
            }));
        }
        those.iter().map(|(l, i)| (self.list(*l), *i)).collect()
    }
    /// Some of the texts, or of the pictures (`told` says which): what they are, and all layers of each.
    pub fn some(&self, picture: bool) -> (&[Row], &[u8]) {
        let [of, ..] = self.of(picture);
        let n = super::sampled(of.len());
        let (before, all) = (if picture { super::sampled(of.start) } else { 0 }, super::sampled(self.of(false)[0].len()) + super::sampled(self.of(true)[0].len()));
        let one = self.wide + self.more;
        let both = [(before * ROW, n * ROW), (all * ROW + before * one, n * one)].map(|(from, len)| self.place(SOME, from, len));
        self.ahead.expect(both.iter().cloned());
        let [rows, layers] = both.map(|b| &self.file[b]);
        (cast(rows), layers)
    }

    // ---- what is gone

    /// Where it is written whether these are gone.
    fn gone_at(&self, rows: Range<usize>) -> Range<usize> {
        8 + rows.start / 64 * 8..8 + rows.end.div_ceil(64) * 8
    }
    fn gone(&self) -> &[AtomicU64] {
        unsafe { std::slice::from_raw_parts(self.gone.as_ptr().cast(), self.gone.len() / 8) }
    }
    #[inline]
    pub fn is_gone(&self, row: usize) -> bool {
        self.gone()[1 + row / 64].load(Ordering::Relaxed) >> (row % 64) & 1 == 1
    }
    /// Takes these out, as they were found.
    pub fn take_out(&self, found: &[(u64, usize)]) {
        for (_, row) in found {
            if self.gone()[1 + row / 64].fetch_or(1 << (row % 64), Ordering::Relaxed) >> (row % 64) & 1 == 0 {
                self.gone()[0].fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    /// What is gone now, to be told apart later from what went since.
    pub fn gone_now(&self) -> Vec<u64> {
        self.gone()[1..].iter().map(|x| x.load(Ordering::Relaxed)).collect()
    }
    /// The passages that went since. The next time, only those that go from now on.
    pub fn gone_since(&self, then: &mut [u64]) -> Vec<u64> {
        let mut rows = vec![];
        for (i, (now, then)) in self.gone()[1..].iter().zip(then).enumerate() {
            let now = now.load(Ordering::Relaxed);
            let new = now & !std::mem::replace(then, now);
            rows.extend((0..64).filter(|b| new >> b & 1 == 1).map(|b| i * 64 + b));
        }
        self.having(&rows).into_iter().map(|(b, i)| b.rows[i].chunk()).collect()
    }
    pub fn flush(&self) -> Result<()> {
        Ok(self.gone.flush()?)
    }

    /// The first of each `TOGETHER` passages.
    fn heads(&self) -> &[u64] {
        cast(self.section(CHUNKS, 0, self.rows().div_ceil(TOGETHER) * 8))
    }
    /// Where it stands how far these are behind the first of theirs.
    fn behind_at(&self, those: Range<usize>) -> Range<usize> {
        let narrow = self.head.narrow as usize;
        self.place(CHUNKS, self.rows().div_ceil(TOGETHER) * 8 + those.start * narrow, those.len() * narrow)
    }
    fn behind(&self, i: usize) -> u64 {
        let mut b = [0; 8];
        b[..self.head.narrow as usize].copy_from_slice(&self.file[self.behind_at(i..i + 1)]);
        u64::from_le_bytes(b)
    }
    fn chunk_row(&self, i: usize) -> usize {
        cast::<u32>(self.section(CHUNK_ROWS, i * 4, 4))[0] as usize
    }
    /// Which of these passages are here and not gone, and their rows. What that needs of the disk is asked for step by
    /// step for all of them, not for one after the other.
    pub fn find(&self, chunks: &[u64]) -> Vec<(u64, usize)> {
        let mut those = chunks.to_vec();
        those.sort_unstable();
        let heads = self.heads();
        let n = self.ahead.upto(self.head.at[CHUNKS] as usize, heads, |h| *h, &those);
        // for each those it may be one of
        let among: Vec<(u64, Range<usize>)> = those.into_iter().zip(n).filter(|x| x.1 > 0).map(|(c, n)| (c, (n - 1) * TOGETHER..(n * TOGETHER).min(self.rows()))).collect();
        self.ahead.expect(among.iter().map(|(_, r)| self.behind_at(r.clone())));
        self.ahead.expect(among.iter().map(|(_, r)| self.place(CHUNK_ROWS, r.start * 4, r.len() * 4)));
        let mut found: Vec<(u64, usize)> = among.into_iter().filter_map(|(c, r)| {
            let (mut from, mut to) = (r.start, r.end);
            while to - from > 1 {
                let mid = (from + to) / 2;
                if heads[r.start / TOGETHER] + self.behind(mid) <= c { from = mid } else { to = mid }
            }
            (heads[r.start / TOGETHER] + self.behind(from) == c).then(|| (c, self.chunk_row(from)))
        }).collect();
        self.gone_ahead.expect(found.iter().map(|x| self.gone_at(x.1..x.1 + 1)));
        found.retain(|x| !self.is_gone(x.1));
        found
    }
    /// All passages that are here and not gone, by number.
    pub fn chunks(&self) -> impl Iterator<Item = u64> {
        let heads = self.heads();
        (0..self.rows()).filter(|i| !self.is_gone(self.chunk_row(*i))).map(|i| heads[i / TOGETHER] + self.behind(i))
    }

    /// Bytes on the disk.
    #[cfg(test)]
    pub fn size(&self) -> u64 {
        self.head.size
    }
    /// It is no longer wanted. Whoever still reads from it can go on, and Windows keeps the files as long.
    pub fn delete(&self) {
        self.files.late.store(!self.files.remove(), Ordering::Relaxed);
    }
}
