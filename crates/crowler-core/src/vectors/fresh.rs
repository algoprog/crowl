//! The newest vectors, in files that can be changed: changes and removals count at once, and a search compares with all
//! of them. When there are too many for that, they move to a part of their own (`sort`).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result};
use half::f16;
use memmap2::MmapMut;

use super::bits::Code;
use super::{Block, New, PICTURE, ROW, Row, Shape};

const MAGIC: u64 = 0x4352_4f57_4c56_3033; // "CROWLERV03"
/// The same with shorter rows, which did not say where an item is from and of what kind.
const BEFORE: u64 = 0x4352_4f57_4c56_3032; // "CROWLERV02"
const ROWS_BEFORE: &str = "rows";
const HEAD: usize = 4096;
/// Room for so many rows more, at least, each time the files grow.
const GROW: usize = 128;

pub struct Fresh {
    /// Bytes of one layer, and of all but the first.
    wide: usize,
    more: usize,
    pub rows: usize,
    pub room: usize,
    head: MmapMut,
    /// The first layer of every row, then the other layers of every row, then what each row is.
    first: Option<MmapMut>,
    rest: Option<MmapMut>,
    meta: Option<MmapMut>,
    files: [File; 3],
    pub of_chunk: HashMap<u64, u32>,
    /// How many are of texts, and how many of pictures.
    pub count: [usize; 2],
    free: Vec<u32>,
}

fn open(path: &Path) -> Result<File> {
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).with_context(|| format!("cannot open {}", path.display()))
}

/// For how many rows there is room in all three files.
fn room(files: &[File; 3], wide: usize, more: usize) -> Result<usize> {
    let mut room = usize::MAX;
    for (f, one) in files.iter().zip([wide, more, ROW]).filter(|x| x.1 > 0) {
        room = room.min(f.metadata()?.len() as usize / one);
    }
    Ok(room)
}

impl Fresh {
    /// `of`: the source and kind of an item, for rows of before that do not say. Says whether there were such.
    pub fn open(dir: &Path, stamp: u64, shape: Shape, of: &dyn Fn(u32) -> (u16, u8)) -> Result<(Fresh, bool)> {
        let head_file = open(&dir.join("head"))?;
        crate::longer(&head_file, HEAD as u64).context("no room on the disk for the vectors")?;
        let mut head = unsafe { MmapMut::map_mut(&head_file)? };
        let n = |h: &MmapMut, i: usize| u64::from_le_bytes(h[i * 8..i * 8 + 8].try_into().unwrap_or_default());
        let before = n(&head, 0) == BEFORE && n(&head, 1) == stamp;
        let fresh = !before && (n(&head, 0) != MAGIC || n(&head, 1) != stamp);
        if before {
            longer_rows(dir, n(&head, 2) as usize, of)?;
        }
        let files = [open(&dir.join("first"))?, open(&dir.join("rest"))?, open(&dir.join("each"))?];
        if fresh {
            for f in &files {
                f.set_len(0)?;
            }
            head[16..24].copy_from_slice(&0u64.to_le_bytes());
        }
        if fresh || before {
            head[8..16].copy_from_slice(&stamp.to_le_bytes());
            head[..8].copy_from_slice(&MAGIC.to_le_bytes());
            head.flush()?;
        }
        _ = std::fs::remove_file(dir.join(ROWS_BEFORE));
        let wide = shape.layer();
        let more = wide * (shape.bits - 1);
        let room = room(&files, wide, more)?;
        let rows = (n(&head, 2) as usize).min(room);
        let mut f = Fresh { wide, more, rows, room, head, first: None, rest: None, meta: None, files, of_chunk: HashMap::new(), count: [0; 2], free: vec![] };
        f.map()?;
        let (mut of_chunk, mut free, mut count) = (HashMap::with_capacity(rows), vec![], [0; 2]);
        for (i, r) in f.each().iter().enumerate() {
            if r.used() {
                of_chunk.insert(r.chunk(), i as u32);
                count[r.picture() as usize] += 1;
            } else {
                free.push(i as u32);
            }
        }
        (f.of_chunk, f.free, f.count) = (of_chunk, free, count);
        Ok((f, before))
    }

    pub fn put(&mut self, new: &[New], codes: &[Code]) -> Result<()> {
        let need = new.iter().filter(|n| !self.of_chunk.contains_key(&n.chunk)).count().saturating_sub(self.free.len());
        if self.rows + need > self.room {
            self.grow(need)?;
        }
        for (n, c) in new.iter().zip(codes) {
            let at = match self.of_chunk.get(&n.chunk) {
                Some(r) => {
                    let r = *r as usize;
                    self.count[self.each()[r].picture() as usize] -= 1;
                    r
                }
                None => match self.free.pop() {
                    Some(r) => r as usize,
                    None => {
                        self.rows += 1;
                        self.rows - 1
                    }
                },
            };
            self.write(at, n, c);
            self.of_chunk.insert(n.chunk, at as u32);
            self.count[n.picture as usize] += 1;
        }
        self.note_rows();
        Ok(())
    }
    /// False: it is not here.
    pub fn remove(&mut self, chunk: u64) -> bool {
        let Some(r) = self.of_chunk.remove(&chunk) else { return false };
        self.count[self.each()[r as usize].picture() as usize] -= 1;
        self.each_mut()[r as usize] = Row::default();
        self.free.push(r);
        true
    }
    /// Takes away everything.
    pub fn clear(&mut self) -> Result<()> {
        (self.rows, self.of_chunk, self.count, self.free) = (0, HashMap::new(), [0; 2], vec![]);
        self.note_rows();
        self.head.flush()?;
        self.size(1)
    }

    /// Rows that lie side by side.
    pub fn block(&self, rows: Range<usize>) -> Block<'_> {
        let first = self.first.as_ref().map_or(&[][..], |m| &m[rows.start * self.wide..rows.end * self.wide]);
        let rest = self.rest.as_ref().map_or(&[][..], |m| &m[rows.start * self.more..rows.end * self.more]);
        Block { rows: &self.each()[rows], first, rest, of: None }
    }

    /// Gives the room made ahead back to the disk, and first closes the gaps removals left, when they are worth it.
    /// Says whether it did.
    pub fn tidy(&mut self) -> Result<bool> {
        // the table keeps the room of the most it ever held
        if self.of_chunk.capacity() / 8 > self.of_chunk.len() {
            self.of_chunk.shrink_to(self.of_chunk.len() * 2);
        }
        if self.free.len() < GROW || self.free.len() * 8 < self.rows {
            if self.room > self.rows + GROW {
                self.size(self.rows.max(1))?;
            }
            return Ok(false);
        }
        let mut free = std::mem::take(&mut self.free);
        free.sort_unstable_by(|a, b| b.cmp(a));
        // the last rows move into the gaps
        while let Some(gap) = free.pop() {
            while self.rows > 0 && !self.each()[self.rows - 1].used() {
                self.rows -= 1;
            }
            let last = self.rows.saturating_sub(1);
            if gap as usize >= last {
                break;
            }
            self.move_row(last, gap as usize);
            let chunk = self.each()[gap as usize].chunk();
            self.of_chunk.insert(chunk, gap);
            self.rows -= 1;
        }
        self.note_rows();
        self.size(self.rows.max(1))?;
        Ok(true)
    }

    fn map(&mut self) -> Result<()> {
        (self.first, self.rest, self.meta) = (None, None, None);
        if self.room > 0 {
            unsafe {
                self.first = Some(MmapMut::map_mut(&self.files[0])?);
                if self.more > 0 {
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
        let done = self.files.iter().zip([self.wide, self.more, ROW]).try_for_each(|(f, one)| {
            let len = (room * one) as u64;
            if f.metadata()?.len() < len { crate::longer(f, len) } else { f.set_len(len) }
        });
        // when that did not work, what there was before is still found
        self.room = self::room(&self.files, self.wide, self.more)?;
        self.map()?;
        done.context("no room on the disk for the vectors")
    }
    fn note_rows(&mut self) {
        let rows = self.rows as u64;
        self.head[16..24].copy_from_slice(&rows.to_le_bytes());
    }
    pub fn each(&self) -> &[Row] {
        match &self.meta {
            Some(m) => unsafe { std::slice::from_raw_parts(m.as_ptr().cast(), self.rows) },
            None => &[],
        }
    }
    fn each_mut(&mut self) -> &mut [Row] {
        let rows = self.rows;
        match &mut self.meta {
            Some(m) => unsafe { std::slice::from_raw_parts_mut(m.as_mut_ptr().cast(), rows) },
            None => &mut [],
        }
    }
    fn write(&mut self, at: usize, n: &New, c: &Code) {
        let (wide, more) = (self.wide, self.more);
        if let Some(m) = &mut self.first {
            m[at * wide..(at + 1) * wide].copy_from_slice(&c.layers[..wide]);
        }
        if let Some(m) = &mut self.rest {
            m[at * more..(at + 1) * more].copy_from_slice(&c.layers[wide..]);
        }
        self.each_mut()[at] = Row { chunk: n.chunk as u32, high: (n.chunk >> 32) as u8, item: n.item | if n.picture { PICTURE } else { 0 }, first: f16::from_f32(c.first).to_bits(), whole: f16::from_f32(c.whole).to_bits(), src: n.src, kind: n.kind };
    }
    fn move_row(&mut self, from: usize, to: usize) {
        for (m, one) in [(&mut self.first, self.wide), (&mut self.rest, self.more), (&mut self.meta, ROW)] {
            if let Some(m) = m {
                m.copy_within(from * one..(from + 1) * one, to * one);
            }
        }
    }
    /// Writes everything down to the disk.
    pub fn flush(&self) -> Result<()> {
        for m in [&self.first, &self.rest, &self.meta].into_iter().flatten() {
            m.flush()?;
        }
        Ok(self.head.flush()?)
    }
}

/// Rows as they were kept before: the passage, the item, two scales. They stay until the head says that there are new ones.
fn longer_rows(dir: &Path, rows: usize, of: &dyn Fn(u32) -> (u16, u8)) -> Result<()> {
    let old = std::fs::read(dir.join(ROWS_BEFORE))?;
    let mut new = Vec::with_capacity(rows * ROW);
    for r in old.chunks_exact(12).take(rows) {
        let item = u32::from_le_bytes([r[4], r[5], r[6], r[7]]) & !PICTURE;
        let (src, kind) = if r[..4] == [0; 4] { (0, 0) } else { of(item) };
        new.extend_from_slice(r);
        new.extend_from_slice(&src.to_le_bytes());
        new.extend_from_slice(&[kind, 0]);
    }
    std::fs::write(dir.join("each"), new).context("no room on the disk for the vectors")
}
