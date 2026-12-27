//! What Crowl keeps and how it searches.

mod ahead;
mod best;
pub mod chunk;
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

/// What went wrong, in words for people. A message that is a whole sentence says enough: what caused it, in the words of
/// some library, is then left out.
pub fn said(e: &anyhow::Error) -> String {
    let mut all = String::new();
    for c in e.chain().map(ToString::to_string) {
        if !all.is_empty() {
            all.push_str(": ");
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
    fn a_whole_sentence_says_enough() {
        let e = anyhow!("os error 13").context("may not be opened");
        assert_eq!(super::said(&e.context("notes.txt")), "notes.txt: may not be opened: os error 13");
        assert_eq!(super::said(&anyhow!("os error 13").context("The file may not be opened.")), "The file may not be opened.");
    }
}
