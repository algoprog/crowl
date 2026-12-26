//! Where readers hand in what they find: kept at once, with what is gone taken out at the end.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use crowl_core::index::Index;
use crowl_core::model::hash64;
use crowl_core::source::{Done, Sink};
use crowl_core::{Found, Kind, Media, Millis, Part, now, said};

use crate::engine::Engine;

/// Warnings kept to be shown; the rest are only counted.
const WARNINGS: usize = 50;

pub struct Intake<'a> {
    e: &'a Engine,
    /// Where it goes: the user's index, or that of an app.
    ix: &'a Index,
    pub src: u16,
    id: &'a str,
    stop: &'a AtomicBool,
    scan: Millis,
    cursor: String,
    same: Vec<String>,
    uses: Vec<(String, u32, Option<Millis>)>,
    pub warnings: Vec<String>,
    pub skipped: u64,
    pub taken: u64,
    told: Instant,
}

impl<'a> Intake<'a> {
    pub fn new(e: &'a Engine, id: &'a str, name: &str, stop: &'a AtomicBool) -> Result<Intake<'a>> {
        Intake::into(e, &e.ix, id, name, stop)
    }
    pub fn into(e: &'a Engine, ix: &'a Index, id: &'a str, name: &str, stop: &'a AtomicBool) -> Result<Intake<'a>> {
        let src = ix.source(id, name)?;
        let cursor = ix.store.cursor(src)?;
        Ok(Intake { e, ix, src, id, stop, scan: now(), cursor, same: vec![], uses: vec![], warnings: vec![], skipped: 0, taken: 0, told: Instant::now() - Duration::from_secs(9) })
    }

    /// Films that other programs keep, such as those among the photos, are found by their key moments too. The reader
    /// of files sees to its own, and an app that only searches with Crowl could name one it may not open itself.
    fn look_through(&self, f: &mut Found) {
        if f.kind != Some(Kind::Video) || self.id == "files" || !std::ptr::eq(self.ix, &self.e.ix) || !Path::new(&f.open).is_absolute() {
            return;
        }
        let moments = crowl_files::key_moments(Path::new(&f.open), &self.e.tools, &self.ix.config().indexing);
        if !moments.is_empty() {
            // the small picture that came with it is one of them; the words beside it stay
            let words = |p: Part| match p {
                Part::Picture { words, place, .. } => (!words.is_empty()).then(|| Part::at(words, place)),
                text => Some(text),
            };
            f.parts = std::mem::take(&mut f.parts).into_iter().filter_map(words).chain(moments).collect();
        }
    }

    fn flush(&mut self) -> Result<()> {
        if !self.same.is_empty() {
            self.ix.store.seen(self.src, self.scan, &std::mem::take(&mut self.same))?;
        }
        if !self.uses.is_empty() {
            self.ix.set_uses(self.src, &std::mem::take(&mut self.uses))?;
        }
        Ok(())
    }

    /// The reading ended this way: what was not seen is gone, and the place it got to is kept.
    pub fn finish(mut self, how: &Result<Done>) -> Result<(Vec<String>, u64, u64)> {
        self.flush()?;
        if matches!(how, Ok(Done::Whole)) && !self.stop() {
            let gone = self.ix.store.unseen(self.src, self.scan)?;
            for part in gone.chunks(500) {
                self.ix.remove(part)?;
            }
        }
        self.ix.store.source_read(self.src, &how.as_ref().err().map(said).unwrap_or_default())?;
        self.e.bell.ring();
        Ok((self.warnings, self.skipped, self.taken))
    }
}

impl Sink for Intake<'_> {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.ix.store.version(self.src, ext).ok().flatten().map(|v| v.1)
    }
    fn put(&mut self, mut item: Found) -> Result<()> {
        self.taken += 1;
        self.look_through(&mut item);
        if self.ix.put(self.src, self.scan, item)? != crowl_core::store::Put::Same {
            self.e.bell.ring();
        }
        Ok(())
    }
    fn same(&mut self, ext: &str) {
        self.same.push(ext.into());
        if self.same.len() >= 1000
            && let Err(e) = self.flush()
        {
            self.warn(said(&e));
        }
    }
    fn gone(&mut self, ext: &str) {
        let r = self.ix.store.by_ext(self.src, &[ext.to_string()]).and_then(|ids| self.ix.remove(&ids));
        if let Err(e) = r {
            self.warn(said(&e));
        }
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.uses.push((ext.into(), uses, used));
        if self.uses.len() >= 1000
            && let Err(e) = self.flush()
        {
            self.warn(said(&e));
        }
    }
    fn cursor(&self) -> String {
        self.cursor.clone()
    }
    fn set_cursor(&mut self, cursor: &str) {
        if let Err(e) = self.flush().and_then(|()| self.ix.store.set_cursor(self.src, cursor)) {
            self.warn(said(&e));
            return;
        }
        self.cursor = cursor.into();
    }
    fn inside(&mut self, name: &str, mime: &str, bytes: &[u8]) -> Vec<Part> {
        let c = self.ix.config();
        if !c.indexing.attachments {
            return vec![];
        }
        // one that cannot be read is still found by its name
        match crowl_files::read_bytes(bytes, name, mime, &self.e.tools, &c.indexing).and_then(|mut r| r.settle(self).map(|()| r.parts)) {
            Ok(parts) => parts,
            Err(e) => {
                self.warn(format!("{name}: {}", said(&e)));
                vec![]
            }
        }
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        let small = crowl_files::to_keep(bytes, &self.e.tools);
        let (name, bytes) = match &small {
            Some(b) => (format!("{}.webp", name.rsplit_once('.').map_or(name, |x| x.0)), b.as_slice()),
            None => (name.to_string(), bytes),
        };
        let ending: String = name.rsplit_once('.').map_or("", |x| x.1).chars().filter(char::is_ascii_alphanumeric).take(5).collect();
        let file = format!("{:x}-{:016x}{}{ending}", self.src, hash64(&[&name]), if ending.is_empty() { "" } else { "." });
        let at = self.ix.kept().join(&file);
        if std::fs::metadata(&at).is_ok_and(|m| m.len() == bytes.len() as u64) && std::fs::read(&at)? == bytes {
            return Ok(Media::Kept(file));
        }
        std::fs::create_dir_all(self.ix.kept())?;
        let new = at.with_extension("new");
        std::fs::write(&new, bytes)?;
        std::fs::rename(&new, &at)?;
        Ok(Media::Kept(file))
    }
    fn stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.e.ending.is()
    }
    fn progress(&mut self, done: u64, all: u64) {
        // the window needs no more than a few of these a second, and none of what an app does
        if std::ptr::eq(self.ix, &self.e.ix) && (self.told.elapsed() > Duration::from_millis(250) || done == all) {
            self.told = Instant::now();
            self.e.board.progress(self.id, done, all);
            self.e.tell_status();
        }
    }
    fn warn(&mut self, what: String) {
        self.skipped += 1;
        if self.warnings.len() < WARNINGS {
            self.warnings.push(what);
        }
    }
}
