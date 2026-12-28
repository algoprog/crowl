//! The pages of a TIFF. Scanners and fax programs put a whole letter into one file, of which programs for pictures show
//! the first page only.

use std::io::{self, Read, Seek, SeekFrom};

use crate::Res;
use crate::read::Src;

/// One of its pages: which of all pictures in the file it is, and where what is said of it begins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Leaf {
    pub nth: usize,
    pub at: u64,
    /// There are pictures in the file that are no pages.
    pub mixed: bool,
}

/// More pages than this no letter has.
const MOST: usize = 5000;

/// Its pages in their order, without the smaller copies and the masks that some programs put beside a picture. Of a file
/// that is damaged, those before the damage.
pub(crate) fn leaves(src: &Src) -> Vec<Leaf> {
    let mut out = vec![];
    let _ = walk(src, &mut out);
    let mixed = out.last().is_some_and(|l: &Leaf| l.nth >= out.len());
    out.iter_mut().for_each(|l| l.mixed = mixed);
    out
}

fn walk(src: &Src, out: &mut Vec<Leaf>) -> Res {
    let mut f = src.open()?;
    let mut head = [0; 8];
    f.read_exact(&mut head)?;
    let low = match &head[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        // one of more than 4 GB, or no TIFF
        _ => return Ok(()),
    };
    let two = |b: &[u8]| if low { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) };
    let four = |b: &[u8]| if low { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) };
    let mut at = four(&head[4..]) as u64;
    let mut seen = std::collections::HashSet::new();
    for nth in 0.. {
        // the list leads back to where it was, or goes on for ever
        if at == 0 || nth >= MOST || !seen.insert(at) {
            break;
        }
        f.seek(SeekFrom::Start(at))?;
        let mut n = [0; 2];
        f.read_exact(&mut n)?;
        let mut facts = vec![0; two(&n) as usize * 12 + 4];
        f.read_exact(&mut facts)?;
        let (all, next) = facts.split_at(facts.len() - 4);
        // what kind of picture it is (tag 254): 1 is a smaller copy of another, 4 a mask
        let kind = all.chunks_exact(12).find(|e| two(e) == 254).map_or(0, |e| four(&e[8..]));
        if kind & 5 == 0 {
            out.push(Leaf { nth, at, mixed: false });
        }
        at = four(next) as u64;
    }
    Ok(())
}

/// The file as if one of its pages were the first: for readers that only open that one.
pub(crate) struct From<R> {
    file: R,
    head: [u8; 8],
    at: u64,
}

impl<R: Read + Seek> From<R> {
    pub fn page(mut file: R, page: Leaf) -> io::Result<From<R>> {
        let mut head = [0; 8];
        file.read_exact(&mut head)?;
        let at = page.at as u32;
        let low = head[0] == b'I';
        head[4..].copy_from_slice(&if low { at.to_le_bytes() } else { at.to_be_bytes() });
        Ok(From { file, head, at: 0 })
    }
}

impl<R: Read + Seek> Read for From<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        let n = if self.at < 8 {
            let left = &self.head[self.at as usize..];
            let n = left.len().min(to.len());
            to[..n].copy_from_slice(&left[..n]);
            if self.at as usize + n == 8 {
                self.file.seek(SeekFrom::Start(8))?;
            }
            n
        } else {
            self.file.read(to)?
        };
        self.at += n as u64;
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for From<R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = match to {
            SeekFrom::Current(n) => self.file.seek(SeekFrom::Start(self.at.saturating_add_signed(n)))?,
            to => self.file.seek(to)?,
        };
        Ok(self.at)
    }
}

#[cfg(test)]
#[path = "../../tests/make/tiff.rs"]
mod make;

#[cfg(test)]
mod tests {
    use super::make::tiff as of;
    use super::*;

    #[test]
    fn finds_and_opens_each_page() {
        let grey = |v: u8, w: u32| image::GrayImage::from_pixel(w, 90, image::Luma([v]));
        for low in [true, false] {
            // the second is a small copy of the first
            let b = of(&[grey(10, 80), grey(10, 20), grey(120, 70), grey(230, 60)], low, |i| (i == 1) as u32);
            let all = leaves(&Src::Bytes(&b));
            assert_eq!(all.iter().map(|l| l.nth).collect::<Vec<_>>(), [0, 2, 3]);
            for (l, (v, w)) in all.iter().zip([(10, 80), (120, 70), (230, 60)]) {
                let mut whole = vec![];
                From::page(io::Cursor::new(&b), *l).unwrap().read_to_end(&mut whole).unwrap();
                assert!(whole.len() == b.len() && whole[8..] == b[8..]);
                let i = crate::picture::open_page(&Src::Bytes(&b), *l, 500).unwrap();
                assert_eq!((i.dimensions(), i.get_pixel(5, 5).0), ((w, 90), [v; 3]), "{low}");
                // as Windows and Linux open it
                let i = crate::picture::other::open(&Src::Bytes(&b), Some(*l), 500).unwrap();
                assert_eq!((i.dimensions(), i.get_pixel(5, 5).0), ((w, 90), [v; 3]), "{low}");
            }
        }
    }

    #[test]
    fn damage_ends_the_list() {
        let page = image::GrayImage::from_pixel(30, 30, image::Luma([9]));
        let b = of(&[page.clone(), page.clone(), page], true, |_| 2);
        assert_eq!(leaves(&Src::Bytes(&b)).len(), 3);
        assert_eq!(leaves(&Src::Bytes(&b[..b.len() / 2])).len(), 2);
        for n in 0..b.len().min(300) {
            leaves(&Src::Bytes(&b[..n]));
        }
        // the first leads back to itself
        let mut round = b.clone();
        let next = 8 + 2 + 10 * 12;
        round[next..next + 4].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(leaves(&Src::Bytes(&round)).len(), 1);
        assert!(leaves(&Src::Bytes(b"%PDF-1.4 and so on")).is_empty() && leaves(&Src::Bytes(b"")).is_empty());
    }
}
