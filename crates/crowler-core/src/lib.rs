//! What Crowler keeps and how it searches.

mod ahead;
pub mod automatic;
mod best;
pub mod chunk;
pub mod collections;
pub mod config;
pub mod facts;
pub mod index;
pub mod items;
pub mod lexical;
pub mod md;
pub mod model;
pub mod pack;
pub mod query;
pub mod rank;
pub mod source;
pub mod store;
pub mod vectors;
pub mod words;
pub mod worth;

pub use config::Config;
pub use model::*;

/// Makes a file longer, with zeros. The disk gives the room for them now, or says that it has none: to whoever writes to
/// a mapped file it cannot say so any more.
fn longer(f: &std::fs::File, to: u64) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let (from, mut f) = (f.metadata()?.len(), f);
    if from >= to {
        return Ok(());
    }
    f.seek(SeekFrom::Start(from))?;
    // what was added so far is given back when there is no room for all of it
    std::io::copy(&mut std::io::Read::take(std::io::repeat(0), to - from), &mut f).and_then(|_| f.flush()).inspect_err(|_| _ = f.set_len(from))
}

/// Whether the disk has room for so many bytes, and for as much again that is wanted for something else meanwhile.
fn fits(dir: &std::path::Path, bytes: u64) -> bool {
    fs4::available_space(dir).map_or(true, |free| free / 2 >= bytes)
}

const NO_ROOM: &str = "The disk is full. Make some room on it.";
/// How systems and libraries say that. Some only say that something went wrong: `why` looks.
const FULL: [&str; 4] = ["No space left on device", "disk is full", "not enough space on the disk", "StorageFull"];

/// Why something in this folder could not be read or written.
fn why(dir: &std::path::Path, e: anyhow::Error) -> anyhow::Error {
    if fs4::available_space(dir).is_ok_and(|free| free < 16 << 20) { e.context(NO_ROOM) } else { e }
}

/// What went wrong, in words for people. A message that is a whole sentence says enough: what caused it, in the words of
/// some library, is then left out.
pub fn said(e: &anyhow::Error) -> String {
    let mut all = String::new();
    for c in e.chain().map(ToString::to_string) {
        if !all.is_empty() {
            all.push_str(": ");
        }
        if FULL.iter().any(|f| c.contains(f)) {
            all.push_str(NO_ROOM);
            break;
        }
        all.push_str(&c);
        if c.ends_with(['.', '!', '?']) {
            break;
        }
    }
    all
}

/// Tells the system that this thread's work can wait for others'.
pub fn in_background() {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }
        // "utility": may use the efficient cores, and gives way to what the user does
        pthread_set_qos_class_self_np(0x11, 0);
    }
    #[cfg(target_os = "linux")]
    unsafe {
        unsafe extern "C" {
            fn nice(by: i32) -> i32;
        }
        nice(10);
    }
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    #[test]
    fn a_file_is_made_longer_and_keeps_what_it_has() {
        use std::io::{Read, Seek, Write};
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(b"here").unwrap();
        super::longer(&f, 70_000).unwrap();
        super::longer(&f, 10).unwrap();
        let mut all = vec![];
        f.rewind().unwrap();
        f.read_to_end(&mut all).unwrap();
        assert!(all.len() == 70_000 && all.starts_with(b"here") && all[4..].iter().all(|b| *b == 0));
        // the room is there, not only promised
        #[cfg(unix)]
        assert!(std::os::unix::fs::MetadataExt::blocks(&f.metadata().unwrap()) * 512 >= 70_000);
    }

    #[test]
    fn a_whole_sentence_says_enough() {
        let e = anyhow!("os error 13").context("may not be opened");
        assert_eq!(super::said(&e.context("notes.txt")), "notes.txt: may not be opened: os error 13");
        assert_eq!(super::said(&anyhow!("os error 13").context("The file may not be opened.")), "The file may not be opened.");
        assert_eq!(super::said(&anyhow!("Error code 13: database or disk is full").context("the note")), "the note: The disk is full. Make some room on it.");
    }
}
