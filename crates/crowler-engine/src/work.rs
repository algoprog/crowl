//! What is read when. Every source (the files, each app, browser, website and account) has a place on the board
//! with the moment it is next due; a few threads take what is due and read it. A change on the disk makes its
//! source due at once.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use crowler_apps::Browser;
use crowler_core::config::{Account, AppSource, Collection, Config, Private, Site, Topic};
use crowler_core::source::{Access, Done, Reader};
use crowler_core::{Millis, now, said};
use crowler_files::FilesReader;
use notify::Watcher;
use parking_lot::{Condvar, Mutex};
use serde::Serialize;

use crate::engine::Engine;
use crate::intake::Intake;

const SECOND: Millis = 1000;
const MINUTE: Millis = 60 * SECOND;
const HOUR: Millis = 60 * MINUTE;
const NEVER: Millis = Millis::MAX;
/// After a reading that failed it is tried again: after a minute, as often the internet was only not there yet, then
/// each time after twice as long, up to this.
const FAILED: Millis = 15 * MINUTE;
/// More changed paths at once than this, and looking over everything is quicker.
const MANY: usize = 5000;

/// Who reads it: slow things do not wait for each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Files,
    Apps,
    Web,
    /// These mostly wait for a service that wants to be asked slowly.
    Accounts,
}

/// Where it shows in the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    Files,
    App,
    Session,
    Browser,
    Pages,
    Site,
    Account,
    /// Web pages about a subject, from Naget.
    Topic,
    /// What the user's other computers have in a collection that is kept at Naget.
    Private,
    /// Handed in by another program.
    Own,
}

#[derive(Clone)]
pub enum What {
    Files(Arc<FilesReader>),
    Reader(Arc<dyn Reader>, AppSource),
    Browser(Browser),
    Site(Site),
    Account(Account),
    Topic(Topic),
    Private(Private),
    /// The text of pages the browser knows.
    Pages,
}

#[derive(Clone)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub lane: Lane,
    /// Changes when it has to be read again whatever its time: its settings.
    pub mark: String,
    /// Looked over again after this long, and no sooner than this after the last time.
    pub every: Millis,
    pub least: Millis,
    /// Files and folders that change when there is something new.
    pub roots: Vec<PathBuf>,
    pub what: What,
}

/// How a reading stands, for people.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Shown {
    pub reading: bool,
    pub done: u64,
    pub all: u64,
    pub read_at: Option<Millis>,
    pub due: Option<Millis>,
    pub error: String,
    pub warnings: Vec<String>,
    pub skipped: u64,
}

struct Slot {
    job: Job,
    due: Millis,
    touched: Vec<PathBuf>,
    whole: bool,
    /// How often it failed since it was last read.
    failed: u32,
    stop: Arc<AtomicBool>,
    /// Taken off the board while it was being read.
    gone: bool,
    shown: Shown,
}

impl Slot {
    /// Due a moment later, when more of the same has come in, but not too often.
    fn soon(&mut self) {
        let soon = (now() + 1500).max(self.shown.read_at.unwrap_or(0) + self.job.least);
        self.due = self.due.min(soon);
    }
}

#[derive(Default)]
pub struct Board {
    slots: Mutex<BTreeMap<String, Slot>>,
    changed: Condvar,
}

impl Board {
    /// Puts up what the settings ask for. What is new or set differently is read at once, what is no longer
    /// wanted is stopped.
    pub fn set(&self, jobs: Vec<Job>, last: impl Fn(&str) -> Option<Millis>) {
        let mut s = self.slots.lock();
        for (id, slot) in s.iter_mut() {
            if !jobs.iter().any(|j| j.id == *id) {
                slot.stop.store(true, Ordering::Relaxed);
                slot.gone = true;
            }
        }
        s.retain(|_, slot| !slot.gone || slot.shown.reading);
        for j in jobs {
            match s.get_mut(&j.id) {
                Some(slot) => {
                    if slot.job.mark != j.mark {
                        // what is being read now has the old settings
                        slot.stop.store(true, Ordering::Relaxed);
                        (slot.due, slot.whole) = (now(), true);
                    }
                    slot.gone = false;
                    slot.job = j;
                }
                None => {
                    let read_at = last(&j.id);
                    // files changed while Crowler was off, so they are looked over at each start; the rest keeps its time
                    let due = if matches!(j.lane, Lane::Web | Lane::Accounts) { read_at.map_or(0, |t| t + j.every) } else { now() };
                    s.insert(j.id.clone(), Slot { job: j, due, touched: vec![], whole: true, failed: 0, stop: Arc::default(), gone: false, shown: Shown { read_at, ..Default::default() } });
                }
            }
        }
        self.changed.notify_all();
    }

    pub fn progress(&self, id: &str, done: u64, all: u64) {
        if let Some(s) = self.slots.lock().get_mut(id) {
            (s.shown.done, s.shown.all) = (done, all);
        }
    }
    pub fn shown(&self, id: &str) -> Option<Shown> {
        self.slots.lock().get(id).map(|s| Shown { due: (s.due != NEVER).then_some(s.due), ..s.shown.clone() })
    }
    pub fn reading(&self) -> bool {
        self.slots.lock().values().any(|s| s.shown.reading)
    }
    /// The files and folders that all of it comes from.
    pub fn roots(&self) -> Vec<PathBuf> {
        roots(self.slots.lock().values().filter(|s| !s.gone).map(|s| &s.job))
    }

    /// Reads a source now.
    pub fn now(&self, id: &str) -> bool {
        let mut s = self.slots.lock();
        let Some(slot) = s.get_mut(id) else { return false };
        (slot.due, slot.whole) = (now(), true);
        self.changed.notify_all();
        true
    }
    /// Stops a reading, and waits until it has.
    pub fn stop(&self, id: &str, patience: Duration) -> bool {
        let mut s = self.slots.lock();
        if let Some(slot) = s.get(id) {
            slot.stop.store(true, Ordering::Relaxed);
        }
        let until = std::time::Instant::now() + patience;
        while s.get(id).is_some_and(|x| x.shown.reading) {
            if self.changed.wait_until(&mut s, until).timed_out() {
                return false;
            }
        }
        true
    }
    pub fn stop_all(&self) {
        self.slots.lock().values().for_each(|s| s.stop.store(true, Ordering::Relaxed));
        self.changed.notify_all();
    }

    /// Something changed on the disk.
    pub fn touched(&self, path: &Path) {
        let mut s = self.slots.lock();
        let mut any = false;
        for slot in s.values_mut() {
            if !slot.job.roots.iter().any(|r| path.starts_with(r)) || matches!(&slot.job.what, What::Files(f) if !f.hears(path)) {
                continue;
            }
            any = true;
            if matches!(slot.job.what, What::Files(_)) && !slot.whole {
                slot.touched.push(path.to_path_buf());
                if slot.touched.len() > MANY {
                    slot.touched.clear();
                    slot.whole = true;
                }
            }
            slot.soon();
        }
        if any {
            self.changed.notify_all();
        }
    }

    /// What changed while this one is read, once it is due: for a reader that sees to it in between. Nothing when all of it
    /// is to be read again anyway.
    pub fn changed(&self, id: &str) -> Vec<PathBuf> {
        let mut s = self.slots.lock();
        let Some(slot) = s.get_mut(id).filter(|s| !s.whole && !s.touched.is_empty() && s.due <= now()) else { return vec![] };
        slot.due = NEVER;
        std::mem::take(&mut slot.touched)
    }
    /// All of it is looked over again once this reading is done.
    pub fn look_again(&self, id: &str) {
        if let Some(slot) = self.slots.lock().get_mut(id) {
            slot.whole = true;
            slot.soon();
        }
    }

    /// Reading may go on, or has to stop: those who wait for their turn look again.
    pub fn wake(&self) {
        // held for a moment, so that nobody is between looking and waiting
        drop(self.slots.lock());
        self.changed.notify_all();
    }

    /// There may be something new for this one.
    fn soon(&self, id: &str) {
        if let Some(slot) = self.slots.lock().get_mut(id) {
            slot.soon();
        }
        self.changed.notify_all();
    }

    /// Waits for something due in this lane.
    fn take(&self, e: &Engine, lane: Lane) -> Option<(Job, Vec<PathBuf>, bool, Arc<AtomicBool>)> {
        let mut s = self.slots.lock();
        loop {
            if e.ending.is() {
                return None;
            }
            let t = now();
            let paused = e.paused();
            let next = s.values_mut().filter(|x| x.job.lane == lane && !x.shown.reading && !x.gone).min_by_key(|x| x.due);
            let wait = match next {
                Some(slot) if slot.due <= t && !paused => {
                    slot.stop = Arc::default();
                    slot.shown = Shown { reading: true, read_at: slot.shown.read_at, ..Default::default() };
                    slot.due = NEVER;
                    return Some((slot.job.clone(), std::mem::take(&mut slot.touched), std::mem::take(&mut slot.whole), slot.stop.clone()));
                }
                Some(slot) if !paused => (slot.due - t).clamp(20, MINUTE),
                _ => 5 * SECOND,
            };
            self.changed.wait_for(&mut s, Duration::from_millis(wait as u64));
        }
    }

    fn done(&self, id: &str, r: Result<(Vec<String>, u64)>, again: Option<Millis>, whole_next: bool) {
        let mut s = self.slots.lock();
        if let Some(slot) = s.get_mut(id) {
            slot.shown.reading = false;
            let t = now();
            let next = match r {
                Ok((warnings, skipped)) => {
                    slot.shown.read_at = Some(t);
                    (slot.shown.warnings, slot.shown.skipped, slot.failed) = (warnings, skipped, 0);
                    again.unwrap_or(t + slot.job.every)
                }
                Err(e) => {
                    slot.shown.error = said(&e);
                    let wait = (MINUTE << slot.failed.min(4)).min(FAILED).min(slot.job.every);
                    slot.failed += 1;
                    // one that failed before it began says that it is due now
                    again.unwrap_or(0).max(t + wait)
                }
            };
            // what changed while it was read is due already
            slot.due = slot.due.min(next).max(t + slot.job.least.min(5 * SECOND));
            slot.whole |= whole_next || slot.touched.is_empty();
            if slot.gone {
                s.remove(id);
            }
        }
        self.changed.notify_all();
    }
}

/// What an account is called in results, and in what the models read of its items: "Slack, Harbour Transport".
pub fn account(service: &str, name: &str) -> String {
    let service = service.split('-').next().unwrap_or(service);
    let known = ["BookStack", "ChatGPT", "ClickUp", "GitHub", "GitLab", "iCloud"].into_iter().find(|k| k.eq_ignore_ascii_case(service)).map(String::from);
    let service = known.unwrap_or_else(|| service.chars().take(1).flat_map(char::to_uppercase).chain(service.chars().skip(1)).collect());
    if name.is_empty() || name.to_lowercase().contains(&service.to_lowercase()) {
        return if name.is_empty() { service } else { name.into() };
    }
    format!("{service}, {name}")
}

/// Every source the settings ask for.
pub fn jobs(e: &Engine, c: &Config) -> Vec<Job> {
    let mut all = vec![];
    let mark = |v: &dyn erased::Json| v.json();
    if c.files.on && (!c.files.folders.is_empty() || c.collections.iter().any(|c| !c.folders.is_empty())) {
        let r = Arc::new(FilesReader::of(c.clone(), e.tools.clone()));
        // what of a collection says which files are read, and how, also of one above it; their order says whose word goes first
        let own = |x: &Collection| {
            let mut own = x.settings.clone();
            own.retain(|group, _| group != "ranking");
            mark(&(&x.id, &x.part_of, &x.folders, &x.skip, &x.only, x.has_source("files"), own))
        };
        let with_files = c.tree().with_above(|i| !c.folders_of(&c.collections[i]).is_empty() || c.collections[i].has_source("files"));
        let marks = [mark(&c.files), mark(&(c.indexing.read_pictures, &c.indexing.pages_as_pictures, c.indexing.page_pictures, c.indexing.video_pictures))].into_iter().chain(with_files.into_iter().map(|i| own(&c.collections[i])));
        all.push(Job { id: "files".into(), name: "Files".into(), lane: Lane::Files, mark: marks.collect(), every: 12 * HOUR, least: 0, roots: r.watch(), what: What::Files(r) });
    }
    for r in &e.readers {
        let Some(how) = c.apps.get(r.id()).filter(|a| a.on) else { continue };
        let access = r.access();
        if access == Access::Absent {
            continue;
        }
        // macOS asks the user about some of these folders when they are opened. While a permission is missing, they are not
        // read whatever the answer is
        let roots = if access == Access::Ready { r.watch() } else { vec![] };
        all.push(Job { id: r.id().into(), name: r.name().into(), lane: Lane::Apps, mark: mark(how), every: 30 * MINUTE, least: 20 * SECOND, roots, what: What::Reader(r.clone(), how.clone()) });
    }
    for b in &e.browsers {
        if !c.browsers.on.contains(&b.id) || b.access == Access::Absent {
            continue;
        }
        let roots = if b.access == Access::Ready { b.watch() } else { vec![] };
        // a history file changes with every page: not after each
        all.push(Job { id: b.id.clone(), name: b.name.clone(), lane: Lane::Apps, mark: mark(&(c.browsers.history, c.browsers.bookmarks, c.browsers.days, &c.browsers.skip)), every: 30 * MINUTE, least: 3 * MINUTE, roots, what: What::Browser(b.clone()) });
    }
    if !c.browsers.on.is_empty() && c.browsers.read_pages != "none" {
        all.push(Job { id: "pages".into(), name: "Pages you keep".into(), lane: Lane::Web, mark: mark(&(&c.browsers.read_pages, &c.browsers.on)), every: 6 * HOUR, least: 2 * SECOND, roots: vec![], what: What::Pages });
    }
    for s in c.sites.iter().filter(|s| s.on && !s.id.is_empty()) {
        all.push(Job { id: format!("web:{}", s.id), name: if s.name.is_empty() { s.start.first().cloned().unwrap_or_default() } else { s.name.clone() }, lane: Lane::Web, mark: mark(s), every: s.every_hours.max(1) as Millis * HOUR, least: MINUTE, roots: vec![], what: What::Site(s.clone()) });
    }
    for a in c.accounts.iter().filter(|a| a.on && !a.id.is_empty()) {
        all.push(Job { id: format!("{}:{}", a.service, a.id), name: account(&a.service, &a.name), lane: Lane::Accounts, mark: mark(a), every: a.every_minutes.max(5) as Millis * MINUTE, least: MINUTE, roots: vec![], what: What::Account(a.clone()) });
    }
    // nothing makes these due: their pages cost something, so the user says when
    for t in c.naget.topics.iter().filter(|t| t.on && !t.id.is_empty()) {
        all.push(Job { id: crate::offline::source(&t.id), name: t.name.clone(), lane: Lane::Accounts, mark: String::new(), every: 36_500 * 24 * HOUR, least: 0, roots: vec![], what: What::Topic(t.clone()) });
    }
    for p in c.naget.private.iter().filter(|p| p.on && crate::private::fits(&p.name)) {
        all.push(Job { id: crate::private::source(&p.name), name: p.title.clone(), lane: Lane::Accounts, mark: mark(&(&p.of, p.most_mb)), every: p.every_minutes.max(5) as Millis * MINUTE, least: MINUTE, roots: vec![], what: What::Private(p.clone()) });
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_are_called_by_service_and_name() {
        let names = [("slack", "Harbour Transport"), ("outlook-personal", "ben@example.org"), ("chatgpt", ""), ("teams", "Ben on Teams")].map(|(s, n)| account(s, n));
        assert_eq!(names, ["Slack, Harbour Transport", "Outlook, ben@example.org", "ChatGPT", "Ben on Teams"]);
    }

    #[test]
    fn what_fails_is_tried_again_soon_and_then_less_often() {
        let b = Board::default();
        b.set(vec![Job { id: "a".into(), name: "A".into(), lane: Lane::Web, mark: String::new(), every: HOUR, least: MINUTE, roots: vec![], what: What::Pages }], |_| None);
        // the minutes until it is due again
        let after = |r: Result<(Vec<String>, u64)>, again: Option<Millis>| {
            b.slots.lock().get_mut("a").unwrap().due = NEVER;
            b.done("a", r, again, false);
            (b.shown("a").unwrap().due.unwrap() - now() + SECOND) / MINUTE
        };
        let fails = |again| after(Err(anyhow!("no")), again);
        assert_eq!([0; 6].map(|_| fails(None)), [1, 2, 4, 8, 15, 15]);
        assert_eq!(b.shown("a").unwrap().error, "no");
        assert_eq!(after(Ok((vec![], 0)), None), 60);
        // it would come at once, or not for hours
        assert_eq!([fails(Some(0)), fails(Some(now() + 3 * HOUR))], [1, 180]);
    }

    #[test]
    fn what_is_not_wanted_any_more_or_gone_is_let_go_and_comes_back_when_the_settings_change() {
        let d = tempfile::tempdir().unwrap();
        let [a, b, disk] = ["a", "b", "disk"].map(|n| d.path().join(n));
        for f in [&a, &b] {
            std::fs::create_dir(f).unwrap();
        }
        let mut w = Watch { watcher: notify::recommended_watcher(|_| {}).ok(), roots: vec![], asked: None };
        let [two, all, others] = [vec![a.clone(), b.clone()], vec![a.clone(), b, disk.clone()], vec![a.clone(), disk.clone()]];
        w.set(all.clone());
        assert_eq!(w.roots, two);
        // it is not looked for before each reading, only once the settings have changed
        std::fs::create_dir(&disk).unwrap();
        w.set(all.clone());
        assert_eq!(w.roots, two);
        w.leave(&all);
        w.set(all.clone());
        assert_eq!(w.roots, all);
        w.leave(&others);
        assert_eq!(w.roots, others);
        std::fs::remove_dir(&disk).unwrap();
        w.leave(&others);
        assert_eq!(w.roots, [a]);
    }

    #[test]
    fn what_changes_during_a_reading_is_told_once_when_it_is_due() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let files = crowler_core::config::Files { folders: vec![root.to_string_lossy().into()], ..Default::default() };
        let r = Arc::new(FilesReader::new(files, Default::default(), Arc::new(crowler_files::Tools::new(None, None))));
        let job = |mark: &str| Job { id: "files".into(), name: "Files".into(), lane: Lane::Files, mark: mark.into(), every: HOUR, least: 0, roots: vec![root.clone()], what: What::Files(r.clone()) };
        let b = Board::default();
        b.set(vec![job("one")], |_| None);
        let becomes = |whole: bool, due: Millis| {
            let mut s = b.slots.lock();
            let slot = s.get_mut("files").unwrap();
            (slot.whole, slot.due) = (whole, due);
        };
        // it is being read
        becomes(false, NEVER);
        let new = root.join("new.txt");
        b.touched(&new);
        assert!(b.changed("files").is_empty(), "more of the same may come in");
        becomes(false, now());
        assert_eq!((b.changed("files"), b.changed("files"), b.shown("files").unwrap().due), (vec![new.clone()], vec![], None));
        b.look_again("files");
        assert!(b.slots.lock()["files"].whole && b.shown("files").unwrap().due.is_some());
        // new settings have all of it read, and it stays due for that
        becomes(false, NEVER);
        b.touched(&new);
        b.set(vec![job("two")], |_| None);
        assert!(b.changed("files").is_empty() && b.shown("files").unwrap().due <= Some(now()));
    }
}

mod erased {
    /// Anything that can be written as JSON, to see whether it changed.
    pub trait Json {
        fn json(&self) -> String;
    }
    impl<T: serde::Serialize> Json for T {
        fn json(&self) -> String {
            serde_json::to_string(self).unwrap_or_default()
        }
    }
}

/// Takes what is due in a lane and reads it, until Crowler ends.
pub fn lane(e: Arc<Engine>, lane: Lane) {
    crowler_core::in_background();
    while let Some((job, touched, whole, stop)) = e.board.take(&e, lane) {
        e.tell_status();
        // first watched, then read: else what changes in between is missed
        if !job.roots.is_empty() {
            e.watch();
        }
        let (mut whole_next, mut again) = (false, None);
        let r = Intake::new(&e, &job.id, &job.name, &stop).and_then(|mut out| {
            // a fault in one reader ends that reading only
            let r = catch_unwind(AssertUnwindSafe(|| read(&e, &job, &touched, whole, &mut out, &mut whole_next, &mut again))).unwrap_or_else(|_| Err(anyhow!("Reading this ended with a fault.")));
            let (warnings, skipped, _) = out.finish(&r)?;
            r.map(|_| (warnings, skipped))
        });
        if let What::Site(s) = &job.what {
            again = e.crawler().ok().and_then(|c| c.due(s));
        }
        // stopped by the user or by new settings, which have set their own time
        e.board.done(&job.id, r, again, whole_next);
        // there may be new bookmarks, whose pages are read too
        if matches!(job.what, What::Browser(_)) {
            e.board.soon("pages");
        }
        e.tell_status();
    }
}

fn read(e: &Engine, job: &Job, touched: &[PathBuf], whole: bool, out: &mut Intake, whole_next: &mut bool, again: &mut Option<Millis>) -> Result<Done> {
    match &job.what {
        What::Files(f) if whole => f.read(&AppSource::default(), out),
        What::Files(f) => {
            *whole_next = !f.touch(touched, out);
            Ok(Done::Part)
        }
        What::Reader(r, how) => match r.access() {
            Access::Ready => r.read(how, out),
            Access::Needs { what, .. } => bail!("It needs your permission: {what}."),
            Access::Absent => bail!("It is not on this computer any more."),
        },
        What::Browser(b) => crowler_apps::read_browser(b, &e.ix.config().browsers, out),
        What::Site(s) => {
            let r = e.crawler()?.crawl(s, out, false)?;
            if r.signed_out {
                bail!("The sign-in has ended. Sign in again in Settings, under Websites.");
            }
            let now = e.crawler()?.status(&s.id)?;
            if now.kept == 0 && s.signed_in.is_empty() && now.left_out.iter().any(|(why, _)| why == crowler_crawl::ASKS_TO_SIGN_IN) {
                bail!("This site asks you to sign in. Choose “Sign in…” in its settings.");
            }
            Ok(Done::Part)
        }
        What::Account(a) => {
            let key = crate::keys::get(&format!("account:{}", a.id)).map(Option::unwrap_or_default);
            match crate::mail::own(&a.with) {
                Some(own) => crate::mail::read(e, a, &own, &key?, out),
                None => e.host.account(e, a, &key.unwrap_or_default(), out),
            }
        }
        What::Topic(t) => crate::offline::read(e, t, out, again),
        What::Private(p) => crate::private::read(e, p, out, again),
        What::Pages => crate::pages::read(e, out, again),
    }
}

/// The files and folders that these come from.
pub fn roots<'a>(jobs: impl Iterator<Item = &'a Job>) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = jobs.flat_map(|j| &j.roots).cloned().collect();
    all.sort();
    all.dedup();
    all
}

/// Watches the folders on the board and marks what changes.
pub struct Watch {
    watcher: Option<notify::RecommendedWatcher>,
    roots: Vec<PathBuf>,
    /// What it was to watch when it was last asked, whether that was there or not. None: the settings changed since then.
    asked: Option<Vec<PathBuf>>,
}

impl Watch {
    pub fn new(e: &Arc<Engine>) -> Watch {
        let to = Arc::downgrade(e);
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            let (Some(e), Ok(ev)) = (to.upgrade(), ev) else { return };
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            ev.paths.iter().for_each(|p| e.board.touched(p));
        });
        Watch { watcher: watcher.ok(), roots: vec![], asked: None }
    }

    /// Watches these, and no others. macOS asks the user before anybody may look into some folders, and whoever does so
    /// waits for the answer: this is for a thread that is about to read them, not for one that somebody waits for.
    pub fn set(&mut self, wanted: Vec<PathBuf>) {
        if self.asked.as_ref() == Some(&wanted) {
            return;
        }
        self.leave(&wanted);
        let Some(w) = &mut self.watcher else { return };
        for r in wanted.iter().filter(|r| r.exists()) {
            if self.roots.contains(r) {
                continue;
            }
            // where it cannot be watched, the look over everything now and then still finds what changed
            if let Err(err) = w.watch(r, notify::RecursiveMode::Recursive) {
                tracing::warn!("a folder cannot be watched: {:?}", err.kind);
            }
            self.roots.push(r.clone());
        }
        self.asked = Some(wanted);
    }

    /// Lets go of what is not among these, or is gone.
    pub fn leave(&mut self, wanted: &[PathBuf]) {
        self.asked = None;
        let Some(w) = &mut self.watcher else { return };
        self.roots.retain(|r| {
            let stays = wanted.contains(r) && r.exists();
            if !stays {
                _ = w.unwatch(r);
            }
            stays
        });
    }
}
