//! Tells the system which places of a mapped file will be looked at next. What is not in memory then comes from the disk
//! at the same time, not one place after the other: in an index that is larger than the memory that is most of the time
//! a search takes. For what is in memory already it costs next to nothing. It is only advice: when the system does not
//! take it, the bytes come once they are read.

use std::fs::File;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

/// How much of a file the system brings at least.
fn page() -> usize {
    static PAGE: OnceLock<usize> = OnceLock::new();
    #[cfg(unix)]
    let ask = || usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok().filter(|p| *p > 0).unwrap_or(4096);
    #[cfg(windows)]
    let ask = || 4096;
    *PAGE.get_or_init(ask)
}

/// Of more places than this, so many are looked up before all are asked for.
const SOME: usize = 16;
/// No more than this is asked for as one place.
const AT_ONCE: usize = 1 << 26;

/// What was asked for last of a file with very many small things: to ask once more for what lies beside it costs more
/// than to look at it. None: all of the file seems to be in memory, and nothing has to be asked for.
pub struct Asked(Option<Vec<AtomicU32>>);
impl Asked {
    /// Whether this place was not asked for yet, as far as that is known.
    fn first(&self, at: usize) -> bool {
        self.0.as_ref().is_some_and(|last| {
            let page = (at / page()) as u32;
            let slot = &last[page as usize % last.len()];
            slot.load(Ordering::Relaxed) != page && slot.swap(page, Ordering::Relaxed) != page
        })
    }
}

/// A mapped file, of which places can be asked for before they are looked at.
pub struct Ahead {
    /// Where the file lies in memory.
    from: usize,
    #[cfg(target_os = "macos")]
    file: File,
}

impl Ahead {
    /// `from`: where all of the file is mapped. It has to stay so while anything is asked for.
    pub fn new(file: File, from: *const u8) -> Ahead {
        #[cfg(not(target_os = "macos"))]
        drop(file);
        Ahead {
            from: from as usize,
            #[cfg(target_os = "macos")]
            file,
        }
    }

    /// Whether these places are in memory, as far as some of them tell.
    #[cfg(unix)]
    fn there(&self, places: &[Range<usize>]) -> bool {
        places.iter().step_by(places.len().div_ceil(SOME).max(1)).all(|p| {
            let (from, mut is) = ((self.from + p.start) / page() * page(), 0u8);
            unsafe { libc::mincore(from as _, 1, (&raw mut is).cast()) == 0 && is & 1 == 1 }
        })
    }
    #[cfg(windows)]
    fn there(&self, _places: &[Range<usize>]) -> bool {
        false
    }

    /// For a search that will ask for very many small places, a few at a time. `all`: what the file holds.
    pub fn asking(&self, all: usize) -> Asked {
        let some: Vec<Range<usize>> = (0..all).step_by(all.div_ceil(SOME).max(1)).map(|at| at..at + 1).collect();
        Asked((!self.there(&some)).then(|| (0..1024).map(|_| AtomicU32::new(u32::MAX)).collect()))
    }
    /// These places will be looked at soon, but for what this search asked for already.
    pub fn expect_new(&self, places: impl Iterator<Item = Range<usize>>, asked: &Asked) {
        if asked.0.is_some() {
            self.expect(places.filter(|p| asked.first(p.start)));
        }
    }

    /// These places in the file will be looked at soon.
    pub fn expect(&self, places: impl Iterator<Item = Range<usize>>) {
        let page = page();
        let mut places: Vec<Range<usize>> = places.filter(|p| !p.is_empty()).map(|p| p.start / page * page..p.end).collect();
        // those that lie side by side are asked for as one: of the disk that is less, and none waits for the one before
        places.dedup_by(|next, p| {
            let beside = next.start >= p.start && next.start <= p.end.div_ceil(page) * page && p.len() < AT_ONCE;
            if beside {
                p.end = p.end.max(next.end);
            }
            beside
        });
        if places.is_empty() || places.len() > SOME && self.there(&places) {
            return;
        }
        self.ask(&places, page);
    }
    #[cfg(unix)]
    fn ask(&self, places: &[Range<usize>], page: usize) {
        for p in places {
            // of a mapping macOS brings one page while the caller goes on, but of several it waits for the disk. Asked
            // for by the file it does not, but there threads that ask at the same time wait for each other
            #[cfg(target_os = "macos")]
            if p.len() > page {
                use std::os::fd::AsRawFd;
                let place = libc::radvisory { ra_offset: p.start as i64, ra_count: p.len().min(i32::MAX as usize) as i32 };
                unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_RDADVISE, &place) };
                continue;
            }
            #[cfg(not(target_os = "macos"))]
            let _ = page;
            unsafe { libc::madvise((self.from + p.start) as *mut _, p.len(), libc::MADV_WILLNEED) };
        }
    }
    #[cfg(windows)]
    fn ask(&self, places: &[Range<usize>], _page: usize) {
        #[repr(C)]
        struct Place {
            from: usize,
            bytes: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> isize;
            fn PrefetchVirtualMemory(process: isize, n: usize, places: *const Place, flags: u32) -> i32;
        }
        let all: Vec<Place> = places.iter().map(|p| Place { from: self.from + p.start, bytes: p.len() }).collect();
        unsafe { PrefetchVirtualMemory(GetCurrentProcess(), all.len(), all.as_ptr(), 0) };
    }

    /// For each of `those`, which grow, how many of `all`, which grow too, are not larger. They are looked up side by
    /// side, so that what a step needs comes from the disk at once. `at`: where `all` is in the file.
    pub fn upto<T>(&self, at: usize, all: &[T], number: impl Fn(&T) -> u64, those: &[u64]) -> Vec<usize> {
        let (one, mut from, mut left) = (std::mem::size_of::<T>(), vec![0; those.len()], all.len());
        let mut near = false;
        while left > 0 {
            let half = left / 2;
            if !near {
                near = left * one <= page();
                let (skip, n) = if near { (0, left) } else { (half - 1, 1) };
                self.expect(from.iter().map(|f| at + (f + skip) * one..at + (f + skip + n) * one));
            }
            // of one that is left it is said whether that is larger, too
            let step = half.max(1);
            from.iter_mut().zip(those).filter(|(f, x)| number(&all[**f + step - 1]) <= **x).for_each(|(f, _)| *f += step);
            left = if left == 1 { 0 } else { left - half };
        }
        from
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    #[test]
    fn many_are_looked_up_side_by_side() {
        let mut rng = StdRng::seed_from_u64(9);
        for n in [1, 2, 3, 5000, 70_001] {
            let mut all: Vec<u32> = (0..n).map(|_| rng.random_range(5..3 * n + 6)).collect();
            all.sort_unstable();
            let mut f = tempfile::tempfile().unwrap();
            // something else stands before them
            std::io::Write::write_all(&mut f, &[&[0u32; 9], &all[..]].concat().iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>()).unwrap();
            let map = unsafe { memmap2::Mmap::map(&f).unwrap() };
            let numbers = unsafe { std::slice::from_raw_parts(map.as_ptr().cast::<u32>().add(9), n as usize) };
            let mut those: Vec<u64> = (0..300).map(|_| rng.random_range(0..3 * n as u64 + 9)).chain([0, *all.last().unwrap() as u64]).collect();
            those.sort_unstable();
            let a = Ahead::new(f, map.as_ptr());
            assert_eq!(a.upto(36, numbers, |x| *x as u64, &those), those.iter().map(|t| all.partition_point(|x| *x as u64 <= *t)).collect::<Vec<_>>(), "{n}");
            assert!(a.upto(36, &numbers[..0], |x| *x as u64, &those).iter().all(|x| *x == 0) && a.upto(36, numbers, |x| *x as u64, &[]).is_empty());
        }
    }
}
