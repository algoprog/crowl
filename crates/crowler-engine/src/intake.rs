//! Where readers hand in what they find: kept at once, with what is gone taken out at the end.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use crowler_core::config::Config;
use crowler_core::index::Index;
use crowler_core::model::hash64;
use crowler_core::source::{Done, Sink};
use crowler_core::store::{Put, Seen};
use crowler_core::{Found, Kind, Media, Millis, Part, now, said};

use crate::engine::Engine;

/// Warnings kept to be shown; the rest are only counted.
const WARNINGS: usize = 50;
/// So many items are written down together, or those with so many letters, or all that come within this time of the last
/// ones. Of a reader that is slower than that each is kept at once.
const TOGETHER: usize = 200;
const LETTERS: usize = 1 << 20;
const SOON: Duration = Duration::from_millis(300);

pub struct Intake<'a> {
    e: &'a Engine,
    /// Where it goes: the user's index, or that of an app.
    ix: &'a Index,
    pub src: u16,
    id: &'a str,
    stop: &'a AtomicBool,
    scan: Millis,
    cursor: String,
    /// What is not written down yet, how many letters that has, and when the last was.
    new: Vec<Found>,
    letters: usize,
    written: Instant,
    /// What could not be written down, and why.
    lost: Option<String>,
    /// What was asked for last, with its number and its set of collections: the reader says next what became of it.
    asked: Option<(String, u32, u16)>,
    same: Vec<String>,
    seen: Seen,
    /// What begins so cannot be looked at now.
    stays: Vec<String>,
    /// What is in other collections now.
    moved: Vec<(u32, u16)>,
    uses: Vec<(String, u32, Option<Millis>)>,
    /// Pictures that were kept for items to come, and whose words are known already.
    read: HashSet<String>,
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
        let before = Instant::now() - Duration::from_secs(9);
        Ok(Intake { e, ix, src, id, stop, scan: now(), cursor, new: vec![], letters: 0, written: before, lost: None, asked: None, same: vec![], seen: Seen::default(), stays: vec![], moved: vec![], uses: vec![], read: HashSet::new(), warnings: vec![], skipped: 0, taken: 0, told: before })
    }
    /// Says whether this reading is to stop, to whoever cannot ask it while it is handed something.
    pub fn stopping(&self) -> impl Fn() -> bool + Sync + use<'a> {
        let (e, stop) = (self.e, self.stop);
        move || stop.load(Ordering::Relaxed) || e.ending.is()
    }
    /// The settings for something that is read now, by the collections it is in.
    fn settings(&self, collections: &[String]) -> Arc<Config> {
        self.ix.store.set_of(collections).map_or_else(|_| self.ix.config(), |set| self.ix.config_for(self.id, set))
    }

    /// Films that other programs keep, such as those among the photos, are found by their key moments too. The reader
    /// of files sees to its own, and an app that only searches with Crowler could name one it may not open itself.
    fn look_through(&self, f: &mut Found) {
        if f.kind != Some(Kind::Video) || self.id == "files" || !std::ptr::eq(self.ix, &self.e.ix) || !Path::new(&f.open).is_absolute() {
            return;
        }
        let moments = crowler_files::key_moments(Path::new(&f.open), &self.e.tools, &self.settings(&f.collections).indexing);
        if !moments.is_empty() {
            // the small picture that came with it is one of them; the words beside it stay
            let words = |p: Part| match p {
                Part::Picture { words, place, .. } => (!words.is_empty()).then(|| Part::at(words, place)),
                text => Some(text),
            };
            f.parts = std::mem::take(&mut f.parts).into_iter().filter_map(words).chain(moments).collect();
        }
    }

    /// Does what was put off. Once that fails, this reading is over: the place it got to is not kept, or nobody would
    /// read again what was lost, and nothing counts as gone.
    fn now(&mut self, what: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        if let Some(why) = &self.lost {
            bail!("{why}");
        }
        what(self).inspect_err(|e| self.lost = Some(said(e)))
    }
    /// Writes down the items that wait for it.
    pub fn write(&mut self) -> Result<()> {
        self.now(|i| {
            i.letters = 0;
            let new = std::mem::take(&mut i.new);
            if !new.is_empty() && i.ix.put_all(i.src, i.scan, new)?.iter().any(|p| *p != Put::Same) {
                i.e.bell.ring();
            }
            i.written = Instant::now();
            Ok(())
        })
    }
    fn flush(&mut self) -> Result<()> {
        self.write()?;
        self.now(|i| {
            i.ix.store.by_ext(i.src, &std::mem::take(&mut i.same))?.into_iter().for_each(|id| i.seen.add(id));
            i.ix.moved(&std::mem::take(&mut i.moved))?;
            i.ix.set_uses(i.src, &std::mem::take(&mut i.uses))
        })
    }
    /// What waits is written down once there is enough of it.
    fn enough(&mut self) {
        if self.same.len().max(self.moved.len()).max(self.uses.len()) >= 1000
            && let Err(e) = self.flush()
        {
            self.warn(said(&e));
        }
    }

    /// The reading ended this way: what was not seen is gone, and the place it got to is kept.
    pub fn finish(mut self, how: &Result<Done>) -> Result<(Vec<String>, u64, u64)> {
        let done = self.flush();
        if done.is_ok() && matches!(how, Ok(Done::Whole)) && !self.stop() {
            let gone = self.ix.store.unseen(self.src, self.scan, &self.seen, &self.stays)?;
            for part in gone.chunks(500) {
                self.ix.remove(part)?;
            }
        }
        self.ix.store.source_read(self.src, &how.as_ref().err().or(done.as_ref().err()).map(said).unwrap_or_default())?;
        self.e.bell.ring();
        done.map(|()| (self.warnings, self.skipped, self.taken))
    }
}

impl Sink for Intake<'_> {
    fn version(&mut self, ext: &str) -> Option<String> {
        if let Some(f) = self.new.iter().rfind(|f| f.ext == ext) {
            return Some(f.version.clone());
        }
        let (id, version, set) = self.ix.store.version(self.src, ext).ok().flatten()?;
        self.asked = Some((ext.into(), id, set));
        Some(version)
    }
    fn put(&mut self, mut item: Found) -> Result<()> {
        self.taken += 1;
        self.look_through(&mut item);
        if self.id != "files" {
            // an app that only searches with Crowler gets nothing read but what it handed in itself
            let own = std::ptr::eq(self.ix, &self.e.ix);
            let kept = |p: &Part| if let Part::Picture { media: Media::Kept(n), .. } = p { Some(n.clone()) } else { None };
            let unread = |m: &Media| match m { Media::Kept(n) => !self.read.contains(n), Media::File(_) => own, _ => false };
            item.to_read = item.parts.iter().filter_map(|p| if let Part::Picture { media, .. } = p { unread(media).then(|| media.code()) } else { None }).collect();
            item.parts.iter().filter_map(kept).for_each(|n| _ = self.read.remove(&n));
        }
        self.letters += item.parts.iter().map(|p| match p { Part::Text { text, .. } => text.len(), Part::Picture { words, .. } => words.len() }).sum::<usize>();
        self.new.push(item);
        if self.new.len() >= TOGETHER || self.letters >= LETTERS || self.written.elapsed() >= SOON { self.write() } else { Ok(()) }
    }
    fn same(&mut self, ext: &str) {
        match self.asked.take_if(|a| a.0 == ext) {
            Some((_, id, _)) => self.seen.add(id),
            None => {
                self.same.push(ext.into());
                self.enough();
            }
        }
    }
    fn same_in(&mut self, ext: &str, collections: &[String]) {
        let was = self.asked.as_ref().filter(|a| a.0 == ext).map(|a| (a.1, a.2));
        self.same(ext);
        let set = match self.ix.store.set_of(collections) {
            Ok(set) => set,
            Err(e) => return self.warn(said(&e)),
        };
        // one that was handed in a moment ago came with its collections
        if let Some((id, _)) = was.filter(|w| w.1 != set) {
            self.moved.push((id, set));
            self.enough();
        }
    }
    fn gone(&mut self, ext: &str) {
        let r = self.write().and_then(|()| self.ix.store.by_ext(self.src, &[ext.to_string()])).and_then(|ids| self.ix.remove(&ids));
        if let Err(e) = r {
            self.warn(said(&e));
        }
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.uses.push((ext.into(), uses, used));
        self.enough();
    }
    fn stays(&mut self, begins: &str) -> bool {
        self.stays.push(begins.into());
        true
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
        let c = self.settings(&[]);
        if !c.indexing.attachments {
            return vec![];
        }
        // one that cannot be read is still found by its name
        match crowler_files::read_bytes(bytes, name, mime, &self.e.tools, &c.indexing).and_then(|mut r| r.settle(self).map(|()| r.parts)) {
            Ok(parts) => parts,
            Err(e) => {
                self.warn(format!("{name}: {}", said(&e)));
                vec![]
            }
        }
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        let small = crowler_files::to_keep(bytes, &self.e.tools);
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
    fn changed(&mut self) -> Vec<PathBuf> {
        if std::ptr::eq(self.ix, &self.e.ix) { self.e.board.changed(self.id) } else { vec![] }
    }
    fn look_again(&mut self) {
        self.e.board.look_again(self.id);
    }
    fn keep_read(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        let m = self.keep(name, bytes)?;
        if let Media::Kept(n) = &m {
            self.read.insert(n.clone());
        }
        Ok(m)
    }
    fn stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.lost.is_some() || self.e.ending.is()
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
