//! Files as text and pictures: walks the folders a person chose, reads what is in their files, and gives the
//! rest of Crowler its pictures (decoded, small, pages of PDFs, and the words in them).
//!
//! A file is untrusted. Everything here has a limit (size, unpacked size, pages, nesting, time), and the formats
//! read by large libraries are read in a helper process when one is set ([`Tools::helper`]), so that a hostile
//! file can end the helper but never Crowler. On a Mac the helper also gives up all it does not need ([`shut_in`]).

mod apps;
mod archive;
mod cards;
mod djvu;
mod figures;
mod helper;
mod html;
mod kinds;
mod layout;
mod mail;
mod marks;
mod media;
mod office;
mod old;
mod pages;
mod pdf;
mod picture;
mod read;
mod sheet;
mod shut;
mod signs;
mod text;
mod tools;
mod used;
mod video;
mod walk;

pub use cards::{Calendar, Event, events};
pub use helper::serve_if_asked;
pub use kinds::kind_of;
pub use marks::marks;
pub use pages::has_pages;
pub use picture::{Line, look, looks_like_page, small, to_keep, webp, words_in, words_of};
pub use read::{Read, read_beginning, read_bytes, read_file};
pub use shut::shut_in;
pub use tools::{Limits, Tools};
pub use video::key_moments;
pub use walk::{Asked, FilesReader, Stands};

/// `with_context` and friends print paths; a message for people never holds what is in a file.
pub(crate) type Res<T = ()> = anyhow::Result<T>;
