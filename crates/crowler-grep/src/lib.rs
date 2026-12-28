//! Finds lines in files, as ripgrep does: with its walker, its searcher and its printer, so that nothing comes out
//! otherwise. What takes long about that is to open and read every file each time, when nearly none has what is looked for.
//! So of each file that was read a small mark is kept, which tells what it cannot hold (see `marks`), and of each folder
//! what is in it. The next time all are only asked whether they are still as they were, which takes a fraction of the time,
//! and those are read that changed or may have it. So what is found is always what the files hold at that moment.

pub mod asked;
mod kept;
mod list;
mod look;
mod marks;

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use crowler_core::config::real;
use parking_lot::Mutex;
use rayon::prelude::*;

pub use asked::{Asked, Case, HELP, Ignored, NoText, Said, Show, Sort, Which};
use kept::{Kept, Mark, Told, name_key};
use list::{File, JUST_NOW, List, state};
use look::{Desk, Ready, Seen};

/// Files looked at before the first of them are told of, and so many at most from then on.
const FIRST: usize = 64;
const MOST: usize = 2048;
/// So many lists stay in memory. One is written down again once so many of its folders have changed.
const LISTS: usize = 16;
const CHANGED: usize = 8;

/// Which files may be looked at, by their path.
pub type May<'a> = &'a (dyn Fn(&Path) -> bool + Sync);

/// Finds lines, and remembers which files need not be looked at.
pub struct Greps {
    kept: Kept,
    lists: Mutex<Vec<Arc<List>>>,
    used: Mutex<Instant>,
}

/// What came of it.
#[derive(Debug, Default)]
pub struct Done {
    pub found: bool,
    /// Files that could not be read and the like, and why.
    pub wrong: Vec<String>,
    /// How many files there are, and how many of them were looked at.
    pub files: usize,
    pub looked_at: usize,
    /// Files that are only in the cloud. To look at them would fetch them.
    pub away: usize,
    /// Nobody wanted more. What was not looked at then is not marked yet.
    pub stopped: bool,
}
impl Done {
    /// As ripgrep ends: 0 when something was found, 1 when nothing was, 2 when something went wrong.
    pub fn code(&self, show: Show) -> i32 {
        match (self.found, self.wrong.is_empty()) {
            (true, true) => 0,
            (true, false) if show == Show::Nothing => 0,
            (_, false) => 2,
            (false, true) => 1,
        }
    }
}

/// What is found in a file, as it is shown, with what goes between it and the one before.
pub struct Piece<'a> {
    pub file: &'a Path,
    pub between: &'a str,
    pub text: &'a [u8],
}

/// What becomes of a file.
#[derive(Clone, Copy, PartialEq)]
enum Fate {
    Read,
    /// It cannot hold it.
    Pass,
    Out,
    Away,
}

impl Greps {
    /// `file`: where what they learn is kept, in at most so many bytes. None: only in memory.
    pub fn new(file: Option<&Path>, most: u64) -> Greps {
        Greps { kept: Kept::new(file, most), lists: Mutex::default(), used: Mutex::new(Instant::now()) }
    }

    /// Looks for what is asked in something that is handed in, not in files. `tell` gets what is found as soon as it is, and
    /// says whether to go on.
    pub fn handed(&self, a: &Asked, from: impl Read, tell: &mut dyn FnMut(&[u8]) -> bool) -> Result<Done> {
        let mut a = a.clone();
        let mut stopped = false;
        let to_it = &mut |b: &[u8]| {
            stopped = stopped || !tell(b);
            !stopped
        };
        a.names.get_or_insert(false);
        let (found, wrong) = Ready::new(&a)?.handed(from, to_it);
        Ok(Done { found, wrong: wrong.into_iter().filter(|_| !stopped).collect(), stopped, ..Done::default() })
    }

    /// Looks for what is asked, seen from the folder `here`. `tell` gets what is found in each file, in order, and says
    /// whether to go on. `may`: all other files are passed over in silence, and so are folders that cannot be opened.
    pub fn grep(&self, a: &Asked, here: &Path, may: Option<May>, tell: &mut dyn FnMut(Piece) -> bool) -> Result<Done> {
        let mut a = a.clone();
        let all: Vec<(PathBuf, PathBuf)> = if a.paths.is_empty() { vec![(here.into(), PathBuf::new())] } else { a.paths.iter().map(|p| (here.join(p), p.clone())).collect() };
        a.names.get_or_insert(all.len() > 1 || !all[0].0.is_file());
        let ready = if a.show == Show::All { None } else { Some(Ready::new(&a)?) };
        let mut done = Done::default();
        let between = match a.show {
            Show::Lines if a.heading == Some(true) => "\n",
            Show::Lines if a.before + a.after > 0 => "--\n",
            _ => "",
        };
        let mut first = true;
        let mut give = |file: &Path, seen: Seen, done: &mut Done| {
            done.found |= seen.matched;
            done.wrong.extend(seen.wrong);
            let more = seen.out.is_empty() || tell(Piece { file, between: if first { "" } else { between }, text: &seen.out });
            first &= seen.out.is_empty();
            more && !(a.show == Show::Nothing && seen.matched)
        };
        let here = real(here).unwrap_or(here.into());
        for (at, shown) in all {
            let more = match (at.is_dir(), &ready) {
                (true, _) => self.below(&a, ready.as_ref(), &real(&at).unwrap_or(at), &shown, &here, may, &mut give, &mut done)?,
                (false, _) if may.is_some_and(|may| !may(&at)) => {
                    done.files += 1;
                    true
                }
                (false, Some(r)) => {
                    done.files += 1;
                    done.looked_at += 1;
                    give(&shown, r.file(&at, &shown), &mut done)
                }
                (false, None) => give(&shown, listed(&shown, a.zeros), &mut done),
            };
            if !more {
                done.stopped = true;
                break;
            }
        }
        *self.used.lock() = Instant::now();
        Ok(done)
    }

    #[allow(clippy::too_many_arguments)]
    fn below(&self, a: &Asked, ready: Option<&Ready>, at: &Path, shown: &Path, here: &Path, may: Option<May>, give: &mut dyn FnMut(&Path, Seen, &mut Done) -> bool, done: &mut Done) -> Result<bool> {
        let list = self.list(at, &a.which, here)?;
        if may.is_none() {
            done.wrong.extend(list.closed.iter().cloned());
        }
        done.files += list.files.len();
        let shown_as = |f: &File| if shown.as_os_str().is_empty() { f.below() } else { shown.join(f.below()) };
        let mut folders: Vec<u64> = list.folders.iter().map(|f| f.key).collect();
        folders.sort_unstable();
        folders.dedup();
        let marks = self.kept.marks(&folders);
        let may = |f: &File| may.is_none_or(|may| may(&f.path()));

        // each file is asked how it is
        let without = a.show == Show::Without;
        let asked = SystemTime::now();
        let ask = ready.is_some() || a.largest.is_some() || a.sort == Sort::Modified;
        let fate = |f: &File| -> (Fate, SystemTime) {
            let Ok(m) = std::fs::metadata(f.path()) else { return (Fate::Read, asked) };
            let when = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if a.largest.is_some_and(|l| m.len() > l) {
                return (Fate::Out, when);
            }
            let Some(r) = ready else { return (Fate::Pass, when) };
            let state = state(&m, asked);
            let mark = if state == JUST_NOW { None } else { marks.get(&f.folder.key).and_then(|m| m.of(name_key(f.name()), state)) };
            let fate = match mark {
                Some((bits, Told::All)) if !r.needs.may(bits) => Fate::Pass,
                // (among the files without a match these are neither named nor passed over)
                Some((_, Told::Nothing)) if r.far != Told::All && !without => Fate::Out,
                Some((bits, Told::ToZero)) if r.far == Told::ToZero && !without && !r.needs.may(bits) => Fate::Out,
                _ if away(&m) => Fate::Away,
                _ => Fate::Read,
            };
            (fate, when)
        };
        let fates: Vec<(Fate, SystemTime)> = if ask { list.files.par_iter().map(fate).collect() } else { vec![] };
        done.away += fates.iter().filter(|f| f.0 == Fate::Away).count();

        let Some(ready) = ready else {
            let mut all: Vec<usize> = (0..list.files.len()).filter(|i| fates.get(*i).is_none_or(|f| f.0 != Fate::Out)).collect();
            in_order(a, &mut all, &fates);
            return Ok(all.into_iter().filter(|i| may(&list.files[*i])).all(|i| {
                let p = shown_as(&list.files[i]);
                give(&p, listed(&p, a.zeros), done)
            }));
        };
        let mut todo: Vec<usize> = (0..fates.len()).filter(|i| fates[*i].0 == Fate::Read || without && fates[*i].0 == Fate::Pass).collect();
        in_order(a, &mut todo, &fates);

        let desks: Mutex<Vec<Desk>> = Mutex::default();
        let mut new: HashMap<u64, Vec<Mark>> = HashMap::new();
        let (mut from, mut step, mut more) = (0, FIRST, true);
        while more && from < todo.len() {
            let some = &todo[from..(from + step).min(todo.len())];
            let look = |i: &usize| {
                let (f, name) = (&list.files[*i], name_key(list.files[*i].name()));
                let p = shown_as(f);
                if !may(f) {
                    return (Seen::default(), p);
                }
                let mut desk = desks.lock().pop().unwrap_or_else(|| ready.desk());
                let known = |s| marks.get(&f.folder.key).is_some_and(|m| m.of(name, s).is_some());
                let seen = if fates[*i].0 == Fate::Pass { ready.nothing(&p, &mut desk) } else { ready.found(&f.path(), &p, known, &mut desk) };
                desks.lock().push(desk);
                (seen, p)
            };
            let seen: Vec<(Seen, PathBuf)> = some.par_iter().map(look).collect();
            for (i, (mut seen, p)) in some.iter().zip(seen) {
                done.looked_at += (fates[*i].0 == Fate::Read) as usize;
                let f = &list.files[*i];
                if let Some((state, told, bits)) = seen.mark.take() {
                    new.entry(f.folder.key).or_default().push(Mark { name: name_key(f.name()), state, told, bits });
                }
                more = more && give(&p, seen, done);
            }
            (from, step) = (from + step, (step * 2).min(MOST));
        }
        self.keep(&list, new);
        Ok(more)
    }

    /// The files below a folder as they are now.
    fn list(&self, at: &Path, which: &Which, here: &Path) -> Result<Arc<List>> {
        let (known, key) = (self.lists.lock().iter().find(|l| l.is(at, which, here)).cloned(), List::key(at, which, here));
        let known = known.or_else(|| List::read(&self.kept.list(key)?, at, which, here).map(Arc::new));
        let mut list = match known {
            Some(l) => l.now()?.map_or(l, Arc::new),
            None => Arc::new(List::new(at, which, here)?),
        };
        if list.since > CHANGED {
            Arc::make_mut(&mut list).since = 0;
            if let Err(e) = self.kept.put_list(key, &list.written()) {
                tracing::info!("a list of files is not kept: {e:#}");
            }
        }
        let mut lists = self.lists.lock();
        lists.retain(|l| !l.is(at, which, here));
        lists.insert(0, list.clone());
        lists.truncate(LISTS);
        Ok(list)
    }

    /// What was learned is only of use the next time: that it cannot be kept is no reason to fail.
    fn keep(&self, list: &List, new: HashMap<u64, Vec<Mark>>) {
        if new.is_empty() {
            return;
        }
        let mut there: HashMap<u64, HashSet<u32>> = HashMap::new();
        for f in list.files.iter().filter(|f| new.contains_key(&f.folder.key)) {
            there.entry(f.folder.key).or_default().insert(name_key(f.name()));
        }
        // a list may leave out files that others have, but not many times as many as it has
        let stays = |folder: u64, name: u32, of: usize| there.get(&folder).is_some_and(|t| t.contains(&name) || list.narrow() && of < 100 + 4 * t.len());
        if let Err(e) = self.kept.put(new, stays) {
            tracing::info!("what a grep learned is not kept: {e:#}");
        }
    }

    /// Lets go of the memory once nobody has asked for something for so long.
    pub fn rest(&self, after: Duration) {
        if self.used.lock().elapsed() >= after {
            self.lists.lock().clear();
            self.kept.rest();
        }
    }
    /// Bytes that the marks in memory take.
    pub fn room(&self) -> usize {
        self.kept.room()
    }
}

/// The kinds of files there are for -t, each with the names that belong to it.
pub fn kinds() -> String {
    let mut all = ignore::types::TypesBuilder::new();
    all.add_defaults();
    all.definitions().iter().map(|k| format!("{}: {}\n", k.name(), k.globs().join(", "))).collect()
}

fn listed(p: &Path, zeros: bool) -> Seen {
    let mut out = p.as_os_str().as_encoded_bytes().to_vec();
    out.push(if zeros { 0 } else { b'\n' });
    Seen { out, matched: true, ..Seen::default() }
}
fn in_order(a: &Asked, all: &mut [usize], fates: &[(Fate, SystemTime)]) {
    if a.sort == Sort::Modified {
        all.sort_by_key(|i| fates[*i].1);
    }
    if a.backwards {
        all.reverse();
    }
}

/// Listed here, but what is in it is in iCloud, OneDrive or another cloud.
fn away(m: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        m.st_flags() & 0x4000_0000 != 0
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = m;
        false
    }
}
