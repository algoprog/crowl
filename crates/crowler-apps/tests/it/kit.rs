use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_apps::{Here, Os, readers_in};
use crowler_core::config::AppSource;
use crowler_core::source::{Done, Reader, Sink, Tray};
use crowler_core::{Found, Media, Millis, Part};
use rusqlite::Connection;

/// 1 March 2026, 12:00:00 UTC, in milliseconds and in Apple's seconds.
pub const T: i64 = 1_772_366_400_000;
pub const A: i64 = 794_059_200;

/// A made-up home folder.
pub struct Home {
    dir: tempfile::TempDir,
    pub os: Os,
}

impl Home {
    pub fn new() -> Home {
        Home::of(Os::Mac)
    }
    pub fn of(os: Os) -> Home {
        Home { dir: tempfile::tempdir().unwrap(), os }
    }
    pub fn here(&self) -> Here {
        Here::made_up(self.dir.path(), self.os)
    }
    /// It as it stands in an address: "/Users/me", on Windows "/c%3A/Users/me".
    pub fn in_address(&self) -> String {
        let home = slashes(&self.dir.path().to_string_lossy());
        if home.starts_with('/') { home } else { format!("/{}%3A{}", home[..1].to_lowercase(), &home[2..]) }
    }
    pub fn path(&self, p: &str) -> PathBuf {
        let p = self.dir.path().join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        p
    }
    pub fn write(&self, p: &str, what: impl AsRef<[u8]>) -> PathBuf {
        let p = self.path(p);
        std::fs::write(&p, what).unwrap();
        p
    }
    pub fn db(&self, p: &str, sql: &str) -> Connection {
        let c = Connection::open(self.path(p)).unwrap();
        c.execute_batch(sql).unwrap();
        c
    }
    pub fn reader(&self, id: &str) -> Box<dyn Reader> {
        readers_in(&self.here(), None).into_iter().find(|r| r.id() == id).unwrap_or_else(|| panic!("no reader {id}"))
    }
}

/// A path with "/" between its parts, as everywhere but on Windows.
pub fn slashes(p: &str) -> String {
    p.replace('\\', "/")
}

/// What Crowler keeps, with what the last reading did to it.
#[derive(Default)]
pub struct Shelf {
    pub tray: Tray,
    pub put: BTreeSet<String>,
    pub same: BTreeSet<String>,
    pub gone: BTreeSet<String>,
}

impl Shelf {
    pub fn read(&mut self, reader: &dyn Reader, how: &AppSource) -> Done {
        self.round(|s| reader.read(how, s)).unwrap()
    }
    pub fn round(&mut self, read: impl FnOnce(&mut Shelf) -> Result<Done>) -> Result<Done> {
        (self.put, self.same, self.gone) = Default::default();
        self.tray.used.clear();
        self.tray.warnings.clear();
        let done = read(self)?;
        if done == Done::Whole {
            let lost: Vec<String> = self.tray.items.keys().filter(|k| !self.put.contains(*k) && !self.same.contains(*k)).cloned().collect();
            for k in lost {
                self.gone(&k);
            }
        }
        Ok(done)
    }
    /// Reads again and checks that there was nothing to do.
    pub fn quiet(&mut self, reader: &dyn Reader, how: &AppSource) {
        self.read(reader, how);
        assert!(self.put.is_empty() && self.gone.is_empty(), "read again without a change, but put {:?} and lost {:?}", self.put, self.gone);
    }
    #[track_caller]
    pub fn did(&self, put: &[&str], gone: &[&str]) {
        // the order in which a reader comes across things does not matter
        let sorted = |l: Vec<&str>| {
            let mut l: Vec<String> = l.into_iter().map(String::from).collect();
            l.sort_unstable();
            l
        };
        let (own_put, own_gone) = (sorted(self.put.iter().map(String::as_str).collect()), sorted(self.gone.iter().map(String::as_str).collect()));
        assert_eq!((own_put, own_gone), (sorted(put.to_vec()), sorted(gone.to_vec())), "(put, gone)");
    }
    #[track_caller]
    pub fn get(&self, ext: &str) -> &Found {
        self.tray.items.get(ext).unwrap_or_else(|| panic!("no {ext} among {:?}", self.names()))
    }
    pub fn names(&self) -> Vec<&str> {
        self.tray.items.keys().map(String::as_str).collect()
    }
    /// The only item whose title starts like this.
    #[track_caller]
    pub fn titled(&self, title: &str) -> &Found {
        let all: Vec<&Found> = self.tray.items.values().filter(|f| f.title.starts_with(title)).collect();
        assert_eq!(all.len(), 1, "items titled {title:?} among {:?}", self.tray.items.values().map(|f| &f.title).collect::<Vec<_>>());
        all[0]
    }
}

pub fn words(f: &Found) -> String {
    f.parts.iter().filter_map(|p| if let Part::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n--\n")
}

pub fn pictures(f: &Found) -> Vec<String> {
    f.parts
        .iter()
        .filter_map(|p| match p {
            Part::Picture { media: Media::File(p), .. } => Some(Path::new(p).file_name().unwrap().to_string_lossy().into_owned()),
            Part::Picture { media: Media::Kept(k), .. } => Some(format!("kept {k}")),
            _ => None,
        })
        .collect()
}

impl Sink for Shelf {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.tray.version(ext)
    }
    fn put(&mut self, item: Found) -> Result<()> {
        assert!(self.put.insert(item.ext.clone()), "{} handed in twice", item.ext);
        assert!(!item.version.is_empty(), "{} has no change mark", item.ext);
        self.tray.put(item)
    }
    fn same(&mut self, ext: &str) {
        self.same.insert(ext.into());
    }
    fn gone(&mut self, ext: &str) {
        self.gone.insert(ext.into());
        self.tray.items.remove(ext);
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.tray.uses(ext, uses, used);
    }
    fn cursor(&self) -> String {
        self.tray.cursor()
    }
    fn set_cursor(&mut self, cursor: &str) {
        self.tray.set_cursor(cursor);
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        self.tray.keep(name, bytes)
    }
    /// Says what it was given, in the place of the real reader of documents.
    fn inside(&mut self, name: &str, mime: &str, bytes: &[u8]) -> Vec<Part> {
        vec![Part::at(format!("inside {name}: {mime}, {} bytes", bytes.len()), "page 1")]
    }
    fn stop(&self) -> bool {
        self.tray.stop()
    }
    fn progress(&mut self, _: u64, _: u64) {}
    fn warn(&mut self, what: String) {
        self.tray.warn(what);
    }
}
