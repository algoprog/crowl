//! What reads a source (an app, a browser, a folder, a website, an account), and what it is given to work with.
//!
//! A reader says whether it can read here, then hands in what it finds. It never writes to what it reads, never
//! opens anything on its own before it is switched on, and can be stopped between two items.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::Result;
use serde::Serialize;

use crate::config::AppSource;
use crate::model::{Found, Media, Millis, Part};

/// Whether a source can be read on this computer, now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Access {
    /// Its app is not on this computer.
    Absent,
    Ready,
    /// The user has something to allow or to do first.
    Needs {
        /// In a few words: "Full Disk Access".
        what: String,
        /// The steps, for people who have never done it.
        how: String,
        /// An address that opens the right settings page, when there is one.
        settings: Option<String>,
    },
}

/// How far a reader got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
    /// Everything there is was handed in with `put` or named with `same`: whatever else is kept of this source is gone from it.
    Whole,
    /// Only what is new: the rest stays.
    Part,
}

pub trait Reader: Send + Sync {
    /// Short and never changed: "whatsapp". Settings and kept items go by it.
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    /// What is read, in one line for people: "Chats, photos and voice notes".
    fn about(&self) -> &str;
    fn access(&self) -> Access;
    /// Files and folders that change when there is something new.
    fn watch(&self) -> Vec<PathBuf> {
        vec![]
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done>;
}

/// Where a reader hands in what it finds.
pub trait Sink {
    /// The change mark kept for an item (`Found::version`), or none when it is new. While it is the same, call `same` and read no further.
    fn version(&mut self, ext: &str) -> Option<String>;
    fn put(&mut self, item: Found) -> Result<()>;
    /// Still there, not changed.
    fn same(&mut self, ext: &str);
    /// The same for something that may be in other collections now: it is in these.
    fn same_in(&mut self, ext: &str, _collections: &[String]) {
        self.same(ext);
    }
    /// No longer there.
    fn gone(&mut self, ext: &str);
    /// Only how often it was used changed.
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>);
    /// What is known by a name that begins so cannot be looked at now, as on a disk that is not plugged in: it stays, and
    /// the reading of the rest can still be `Done::Whole`. False where that cannot be minded.
    fn stays(&mut self, _begins: &str) -> bool {
        false
    }

    /// Where the last reading got to, in the reader's own words. Empty the first time.
    fn cursor(&self) -> String;
    /// Kept at once: what was handed in before this is safe, and the next reading goes on from here whatever comes.
    fn set_cursor(&mut self, cursor: &str);

    /// Keeps a picture that has no lasting file of its own, and says where it can be looked at. The same `name` replaces it.
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media>;
    /// The same for one whose words are known already: nobody has to read them later.
    fn keep_read(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        self.keep(name, bytes)
    }

    /// Reads a document that came along with an item, such as an attachment: its text and pictures, to go with the
    /// item. Nothing where it cannot be read or is not wanted.
    fn inside(&mut self, _name: &str, _mime: &str, _bytes: &[u8]) -> Vec<Part> {
        vec![]
    }

    /// Paths that changed on the disk since the reading began, for a reader that sees to them in between. They are not
    /// told again.
    fn changed(&mut self) -> Vec<PathBuf> {
        vec![]
    }
    /// It cannot be told what changed: all of it is to be looked over again after this reading.
    fn look_again(&mut self) {}

    /// True when the reader should end now, with what it has.
    fn stop(&self) -> bool;
    fn progress(&mut self, done: u64, all: u64);
    /// Something could not be read. It is counted and shown, and the reading goes on.
    fn warn(&mut self, what: String);
}

/// A sink that keeps all in memory, for tests and for trying a reader out.
#[derive(Default)]
pub struct Tray {
    pub items: BTreeMap<String, Found>,
    pub same: BTreeSet<String>,
    pub gone: BTreeSet<String>,
    pub used: BTreeMap<String, (u32, Option<Millis>)>,
    pub stays: Vec<String>,
    pub cursor: String,
    pub kept: BTreeMap<String, Vec<u8>>,
    pub warnings: Vec<String>,
    /// Stops after this many items.
    pub most: Option<usize>,
}

impl Tray {
    pub fn new() -> Tray {
        Tray::default()
    }
    /// Reads with `reader` into this tray, as the app would (items kept from the last reading stay known).
    pub fn read(&mut self, reader: &dyn Reader, how: &AppSource) -> Result<Done> {
        self.same.clear();
        self.gone.clear();
        self.stays.clear();
        self.warnings.clear();
        reader.read(how, self)
    }
    /// All the text of an item, for checks.
    pub fn text(&self, ext: &str) -> String {
        self.items.get(ext).map_or(String::new(), |f| {
            f.parts.iter().map(|p| match p { crate::Part::Text { text, .. } => text.as_str(), crate::Part::Picture { words, .. } => words.as_str() }).collect::<Vec<_>>().join("\n")
        })
    }
}

impl Sink for Tray {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.items.get(ext).map(|f| f.version.clone())
    }
    fn put(&mut self, item: Found) -> Result<()> {
        self.items.insert(item.ext.clone(), item);
        Ok(())
    }
    fn same(&mut self, ext: &str) {
        self.same.insert(ext.into());
    }
    fn same_in(&mut self, ext: &str, collections: &[String]) {
        self.same(ext);
        if let Some(i) = self.items.get_mut(ext) {
            i.collections = collections.to_vec();
        }
    }
    fn gone(&mut self, ext: &str) {
        self.items.remove(ext);
        self.gone.insert(ext.into());
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.used.insert(ext.into(), (uses, used));
    }
    fn stays(&mut self, begins: &str) -> bool {
        self.stays.push(begins.into());
        true
    }
    fn cursor(&self) -> String {
        self.cursor.clone()
    }
    fn set_cursor(&mut self, cursor: &str) {
        self.cursor = cursor.into();
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        self.kept.insert(name.into(), bytes.to_vec());
        Ok(Media::Kept(name.into()))
    }
    fn stop(&self) -> bool {
        self.most.is_some_and(|m| self.items.len() >= m)
    }
    fn progress(&mut self, _done: u64, _all: u64) {}
    fn warn(&mut self, what: String) {
        self.warnings.push(what);
    }
}
