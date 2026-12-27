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
#[cfg(unix)]
const SOME: usize = 16;

/// What was asked for last. To ask once more for what lies beside it costs more than to look at it.
pub struct Asked(Vec<AtomicU32>);
impl Default for Asked {
    fn default() -> Asked {
        Asked((0..1024).map(|_| AtomicU32::new(u32::MAX)).collect())
    }
}
impl Asked {
    /// Whether this place was not asked for yet, as far as that is known.
    pub fn first(&self, at: usize) -> bool {
        let page = (at / page()) as u32;
        let slot = &self.0[page as usize % self.0.len()];
        slot.load(Ordering::Relaxed) != page && slot.swap(page, Ordering::Relaxed) != page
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
        places.iter().step_by(places.len().div_ceil(SOME)).all(|p| {
            let (from, mut is) = ((self.from + p.start) / page() * page(), 0u8);
            unsafe { libc::mincore(from as _, 1, (&raw mut is).cast()) == 0 && is & 1 == 1 }
        })
    }

    /// These places in the file will be looked at soon.
    #[cfg(unix)]
    pub fn expect(&self, places: impl Iterator<Item = Range<usize>>) {
        let (page, places) = (page(), places.collect::<Vec<_>>());
        if places.len() > SOME && self.there(&places) {
            return;
        }
        for p in places {
            let (from, to) = ((self.from + p.start) / page * page, self.from + p.end);
            // of a mapping macOS brings one page while the caller goes on, but of several it waits for the disk. Asked
            // for by the file it does not, but there threads that ask at the same time wait for each other
            #[cfg(target_os = "macos")]
            if to - from > page {
                use std::os::fd::AsRawFd;
                let place = libc::radvisory { ra_offset: p.start as i64, ra_count: p.len().min(i32::MAX as usize) as i32 };
                unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_RDADVISE, &place) };
                continue;
            }
            unsafe { libc::madvise(from as *mut _, to - from, libc::MADV_WILLNEED) };
        }
    }
    #[cfg(windows)]
    pub fn expect(&self, places: impl Iterator<Item = Range<usize>>) {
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
        let all: Vec<Place> = places.filter(|p| !p.is_empty()).map(|p| Place { from: self.from + p.start, bytes: p.len() }).collect();
        if !all.is_empty() {
            unsafe { PrefetchVirtualMemory(GetCurrentProcess(), all.len(), all.as_ptr(), 0) };
        }
    }
}
