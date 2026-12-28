//! The files that a grep goes through: all below a folder but those that git ignores and the like, as the walker of
//! ripgrep finds them. To open each folder again takes long, above all where another program looks at all that is opened.
//! To ask of each whether it is as it was takes a fraction of that. So the list is kept in memory, each time all
//! folders are asked, and only those that changed are read again. Nothing is taken to be as before without asking.

use std::collections::HashSet;
use std::fs::Metadata;
use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use crowler_core::config::home;
use ignore::gitignore::gitconfig_excludes_path;
use ignore::overrides::OverrideBuilder;
use ignore::types::TypesBuilder;
use ignore::{DirEntry, WalkBuilder, WalkState};
use parking_lot::Mutex;
use rayon::prelude::*;

use crate::asked::{Ignored, Which};

/// One state of a file or a folder: another number after each change. Two of them are beside that.
pub type State = u64;
/// It changed a moment ago. Some disks note times in whole seconds, so the next change might not show: it is never taken
/// to be as it was.
pub const JUST_NOW: State = 0;
const GONE: State = 1;
const MOMENT: Duration = Duration::from_secs(2);

pub fn same(was: State, is: State) -> bool {
    was == is && was != JUST_NOW
}
/// `asked`: when it was asked for.
pub fn state(m: &Metadata, asked: SystemTime) -> State {
    let moment = |t: Duration| asked.duration_since(UNIX_EPOCH).unwrap_or_default().saturating_sub(MOMENT) <= t;
    #[cfg(unix)]
    let (all, changed) = {
        use std::os::unix::fs::MetadataExt;
        // the system itself notes the second time, whatever a program says about the first
        let changed = Duration::new(m.ctime().max(0) as u64, m.ctime_nsec() as u32);
        ([m.dev(), m.ino(), m.size(), m.mtime() as u64, m.mtime_nsec() as u64, m.ctime() as u64, m.ctime_nsec() as u64], changed)
    };
    #[cfg(not(unix))]
    let (all, changed) = {
        let time = |t: std::io::Result<SystemTime>| t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        let (made, changed) = (time(m.created()), time(m.modified()));
        ([m.len(), made.as_secs(), made.subsec_nanos() as u64, changed.as_secs(), changed.subsec_nanos() as u64], changed)
    };
    if moment(changed) {
        return JUST_NOW;
    }
    let bytes: Vec<u8> = all.iter().flat_map(|n| n.to_le_bytes()).collect();
    xxhash_rust::xxh3::xxh3_64(&bytes).max(GONE + 1)
}
fn state_of(path: &Path, asked: SystemTime) -> State {
    std::fs::metadata(path).map_or(GONE, |m| state(&m, asked))
}
/// The number that a folder's marks are kept by.
fn key(path: &Path) -> u64 {
    xxhash_rust::xxh3::xxh3_64(path.as_os_str().as_encoded_bytes())
}

pub struct Folder {
    pub path: PathBuf,
    pub key: u64,
    state: State,
}
impl Folder {
    fn new(path: PathBuf, asked: SystemTime) -> Folder {
        Folder { key: key(&path), state: state_of(&path, asked), path }
    }
}
#[derive(Clone)]
pub struct File {
    pub folder: Arc<Folder>,
    /// The way to it from the folder where the list begins, with zeros between the names: then the order of these is that
    /// of the paths.
    way: Box<[u8]>,
}
/// A way from one folder to another or to a file, with zeros between the names.
fn way(below: &Path) -> Vec<u8> {
    below.as_os_str().as_encoded_bytes().iter().map(|c| if std::path::is_separator(*c as char) { 0 } else { *c }).collect()
}
impl File {
    fn new(from: &Path, path: &Path, folder: Arc<Folder>) -> File {
        File { folder, way: way(path.strip_prefix(from).unwrap_or(path)).into() }
    }
    pub fn name(&self) -> &[u8] {
        &self.way[self.way.iter().rposition(|c| *c == 0).map_or(0, |i| i + 1)..]
    }
    /// Its path, from the folder where the list begins.
    pub fn below(&self) -> PathBuf {
        as_path(self.way.iter().map(|c| if *c == 0 { MAIN_SEPARATOR as u8 } else { *c }).collect())
    }
    pub fn path(&self) -> PathBuf {
        self.folder.path.join(as_path(self.name().to_vec()))
    }
}
/// These bytes are from a path, cut where names end.
fn as_path(bytes: Vec<u8>) -> PathBuf {
    unsafe { std::ffi::OsString::from_encoded_bytes_unchecked(bytes) }.into()
}

#[derive(Clone)]
pub struct List {
    /// Where it begins, which files are in it, and from which folder the patterns for paths are read.
    pub at: PathBuf,
    pub which: Which,
    here: PathBuf,
    pub folders: Vec<Arc<Folder>>,
    /// In the order of their paths.
    pub files: Vec<File>,
    /// The files that say what is left out, and those that would if they were there.
    rules: Vec<(PathBuf, State)>,
    /// What could not be looked into, and why.
    pub closed: Vec<String>,
    /// So many folders were read again since it was written down.
    pub since: usize,
}

/// What a walk came by.
#[derive(Default)]
struct Found {
    folders: Vec<Arc<Folder>>,
    files: Vec<PathBuf>,
    closed: Vec<String>,
}

const RULES: [&str; 3] = [".gitignore", ".ignore", ".rgignore"];
/// With more changed folders than this all is gone through again.
const FEW: usize = 32;

/// The walker, as ripgrep sets it up. What cannot be read of the patterns is said.
fn walker(at: &Path, which: &Which, here: &Path) -> Result<WalkBuilder> {
    let mut globs = OverrideBuilder::new(here);
    for g in &which.globs {
        globs.add(g).with_context(|| format!("“{g}” is not a pattern for files."))?;
    }
    // (this holds for those that come after it)
    globs.case_insensitive(true)?;
    for g in &which.any_case {
        globs.add(g).with_context(|| format!("“{g}” is not a pattern for files."))?;
    }
    let mut types = TypesBuilder::new();
    types.add_defaults();
    which.types.iter().for_each(|t| _ = types.select(t));
    which.not_types.iter().for_each(|t| _ = types.negate(t));
    let types = types.build().context("Not a kind of files. Kinds are named as in ripgrep: rust, ts, py, md …")?;
    let (git, any) = (which.ignored == Ignored::No, which.ignored != Ignored::All);
    let mut w = WalkBuilder::new(at);
    w.overrides(globs.build()?).types(types).current_dir(here).max_depth(which.depth).follow_links(which.follow).hidden(!which.hidden);
    w.parents(any).ignore(any).git_ignore(git).git_global(git).git_exclude(git);
    if any {
        w.add_custom_ignore_filename(".rgignore");
    }
    Ok(w)
}

impl Found {
    fn add(&mut self, e: Result<DirEntry, ignore::Error>, asked: SystemTime) {
        match e {
            // a folder is asked how it is before it is read, or a change between the two would be missed
            Ok(e) if e.file_type().is_some_and(|t| t.is_dir()) => self.folders.push(Arc::new(Folder::new(e.into_path(), asked))),
            Ok(e) if e.file_type().is_some_and(|t| t.is_file()) => self.files.push(e.into_path()),
            Ok(_) => {}
            Err(e) => self.closed.push(e.to_string()),
        }
    }
    fn append(&mut self, mut other: Found) {
        self.folders.append(&mut other.folders);
        self.files.append(&mut other.files);
        self.closed.append(&mut other.closed);
    }
}

/// All below a folder, by several threads.
fn walk(w: &WalkBuilder, asked: SystemTime) -> Found {
    /// Each thread gathers for itself, and hands it in when it is done.
    struct Mine<'a>(Found, &'a Mutex<Found>);
    impl Drop for Mine<'_> {
        fn drop(&mut self) {
            self.1.lock().append(std::mem::take(&mut self.0));
        }
    }
    let all = Mutex::new(Found::default());
    w.build_parallel().run(|| {
        let mut mine = Mine(Found::default(), &all);
        Box::new(move |e| {
            mine.0.add(e, asked);
            WalkState::Continue
        })
    });
    all.into_inner()
}

impl List {
    pub fn new(at: &Path, which: &Which, here: &Path) -> Result<List> {
        let asked = SystemTime::now();
        let found = walk(&walker(at, which, here)?, asked);
        let mut l = List { at: at.into(), which: which.clone(), here: here.into(), folders: found.folders, files: vec![], rules: vec![], closed: found.closed, since: usize::MAX };
        l.files = l.in_order(found.files, &l.folders);
        l.closed.sort();
        l.rules = l.all_rules(asked);
        Ok(l)
    }
    /// Whether it is the one for this.
    pub fn is(&self, at: &Path, which: &Which, here: &Path) -> bool {
        self.at == at && self.which == *which && (self.here == here || !minds_where(which))
    }
    /// What is left out of it by its name or kind may be in the same folders.
    pub fn narrow(&self) -> bool {
        let w = &self.which;
        !w.hidden || !w.globs.is_empty() || !w.any_case.is_empty() || !w.types.is_empty() || !w.not_types.is_empty()
    }

    fn in_order(&self, files: Vec<PathBuf>, folders: &[Arc<Folder>]) -> Vec<File> {
        let of: std::collections::HashMap<&Path, &Arc<Folder>> = folders.iter().map(|f| (&*f.path, f)).collect();
        let mut files: Vec<File> = files.par_iter().filter_map(|p| Some(File::new(&self.at, p, Arc::clone(of.get(p.parent()?)?)))).collect();
        files.par_sort_unstable_by(|a, b| a.way.cmp(&b.way));
        files
    }

    fn all_rules(&self, asked: SystemTime) -> Vec<(PathBuf, State)> {
        if self.which.ignored == Ignored::All {
            return vec![];
        }
        let config = |name: &str| home().join(".config/git").join(name);
        let mut rules = vec![home().join(".gitconfig"), config("config"), config("ignore")];
        rules.extend(gitconfig_excludes_path());
        // above the folder one may still come. In it one that comes shows, since then the folder has changed
        for up in self.at.ancestors().skip(1) {
            rules.extend(RULES.map(|r| up.join(r)));
            rules.extend([up.join(".git"), up.join(".git/info/exclude")]);
        }
        rules.par_extend(self.folders.par_iter().flat_map_iter(|f| rules_in(&f.path)));
        rules.into_par_iter().map(|r| (rule_state(&r, asked), r)).map(|(s, r)| (r, s)).collect()
    }

    /// This list as it is now. None: nothing has changed.
    pub fn now(&self) -> Result<Option<List>> {
        let asked = SystemTime::now();
        // behind a link things may change that are not asked
        let whole = || List::new(&self.at, &self.which, &self.here).map(Some);
        if self.which.follow || !self.rules.par_iter().all(|(r, was)| same(*was, rule_state(r, asked))) {
            return whole();
        }
        let changed: Vec<&Arc<Folder>> = self.folders.par_iter().filter(|f| !same(f.state, state_of(&f.path, asked))).collect();
        if changed.is_empty() {
            return Ok(None);
        }
        let known: HashSet<&Path> = self.rules.iter().map(|r| &*r.0).collect();
        if self.which.depth.is_some() || !self.closed.is_empty() || changed.len() > FEW || changed.iter().any(|f| f.path == self.at && !f.path.is_dir() || rules_in(&f.path).iter().any(|r| !known.contains(&**r))) {
            return whole();
        }

        // what lies in each of these now, and which folders in it came or went
        let there: HashSet<&Path> = self.folders.iter().map(|f| &*f.path).collect();
        let (mut now, mut gone) = (Found::default(), vec![]);
        for f in &changed {
            if !f.path.is_dir() {
                gone.push(f.path.clone());
                continue;
            }
            let mut here = Found::default();
            walker(&f.path, &self.which, &self.here)?.max_depth(Some(1)).build().for_each(|e| here.add(e, asked));
            let below: HashSet<PathBuf> = here.folders.iter().filter(|x| x.path != f.path).map(|x| x.path.clone()).collect();
            gone.extend(self.folders.iter().filter(|x| x.path.parent() == Some(&f.path) && !below.contains(&x.path)).map(|x| x.path.clone()));
            here.folders.retain(|x| x.path == f.path);
            for new in below.iter().filter(|b| !there.contains(b.as_path())) {
                here.append(walk(&walker(new, &self.which, &self.here)?, asked));
            }
            now.append(here);
        }
        let again: HashSet<&Path> = changed.iter().map(|f| &*f.path).collect();
        let stays = |f: &Folder| !again.contains(&*f.path) && !gone.iter().any(|g| f.path.starts_with(g));
        // one that is new brings its rules with it
        let mut rules = self.rules.clone();
        for r in now.folders.iter().filter(|f| !again.contains(&*f.path)).flat_map(|f| rules_in(&f.path)) {
            rules.push((r.clone(), rule_state(&r, asked)));
        }
        rules.retain(|(r, _)| !gone.iter().any(|g| r.starts_with(g)));
        let folders: Vec<Arc<Folder>> = self.folders.iter().filter(|f| stays(f)).cloned().chain(now.folders).collect();
        let staying: HashSet<*const Folder> = folders.iter().map(Arc::as_ptr).collect();
        let mut files = self.in_order(now.files, &folders);
        files.extend(self.files.iter().filter(|f| staying.contains(&Arc::as_ptr(&f.folder))).cloned());
        files.par_sort_unstable_by(|a, b| a.way.cmp(&b.way));
        Ok(Some(List { at: self.at.clone(), which: self.which.clone(), here: self.here.clone(), folders, files, rules, closed: now.closed, since: self.since.saturating_add(changed.len()) }))
    }

    /// The number that the list for this is kept by.
    pub fn key(at: &Path, which: &Which, here: &Path) -> u64 {
        let here = if minds_where(which) { here } else { Path::new("") };
        key(Path::new(&format!("{which:?}\0{}\0{}", at.display(), here.display())))
    }
    /// It written down: its folders, the files in the order they have, each with the number of its folder, the rules, and
    /// what was closed.
    pub fn written(&self) -> Vec<u8> {
        let mut out = vec![];
        let put = |out: &mut Vec<u8>, b: &[u8]| {
            out.extend((b.len() as u32).to_le_bytes());
            out.extend(b);
        };
        let number = |n: usize| (n as u32).to_le_bytes();
        out.extend(number(self.folders.len()));
        for f in &self.folders {
            out.extend(f.state.to_le_bytes());
            put(&mut out, f.path.as_os_str().as_encoded_bytes());
        }
        let numbers: std::collections::HashMap<*const Folder, usize> = self.folders.iter().enumerate().map(|(i, f)| (Arc::as_ptr(f), i)).collect();
        out.extend(number(self.files.len()));
        for f in &self.files {
            out.extend(number(numbers.get(&Arc::as_ptr(&f.folder)).copied().unwrap_or(usize::MAX)));
            put(&mut out, f.name());
        }
        out.extend(number(self.rules.len()));
        for (r, state) in &self.rules {
            out.extend(state.to_le_bytes());
            put(&mut out, r.as_os_str().as_encoded_bytes());
        }
        out.extend(number(self.closed.len()));
        self.closed.iter().for_each(|c| put(&mut out, c.as_bytes()));
        out
    }
    pub fn read(b: &[u8], at: &Path, which: &Which, here: &Path) -> Option<List> {
        let mut b = Pieces(b);
        let folders: Vec<Arc<Folder>> = b.all(|b| {
            let state = b.state()?;
            let path = as_path(b.piece()?.to_vec());
            Some(Arc::new(Folder { key: key(&path), path, state }))
        })?;
        let ways: Vec<Vec<u8>> = folders.iter().map(|f| {
            let mut w = way(f.path.strip_prefix(at).ok()?);
            if !w.is_empty() {
                w.push(0);
            }
            Some(w)
        }).collect::<Option<_>>()?;
        let files = b.all(|b| {
            let folder = b.number()?;
            let way = [ways.get(folder)?, b.piece()?].concat();
            Some(File { folder: folders[folder].clone(), way: way.into() })
        })?;
        let rules = b.all(|b| {
            let state = b.state()?;
            Some((as_path(b.piece()?.to_vec()), state))
        })?;
        let closed = b.all(|b| Some(String::from_utf8_lossy(b.piece()?).into_owned()))?;
        Some(List { at: at.into(), which: which.clone(), here: here.into(), folders, files, rules, closed, since: 0 })
    }
}

/// Where it is asked only matters to patterns for paths.
fn minds_where(which: &Which) -> bool {
    !which.globs.is_empty() || !which.any_case.is_empty()
}

/// Reads what was written down, piece by piece.
struct Pieces<'a>(&'a [u8]);
impl<'a> Pieces<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (piece, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(piece)
    }
    fn number(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }
    fn state(&mut self) -> Option<State> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn piece(&mut self) -> Option<&'a [u8]> {
        let n = self.number()?;
        self.take(n)
    }
    fn all<T>(&mut self, one: impl Fn(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        (0..self.number()?).map(|_| one(self)).collect()
    }
}

/// The files in a folder that say what is left out below it. A folder with a ".git" is where one repository ends and
/// another begins.
fn rules_in(folder: &Path) -> Vec<PathBuf> {
    let there = |name: &str| Some(folder.join(name)).filter(|p| p.symlink_metadata().is_ok());
    let mut all: Vec<PathBuf> = RULES.iter().filter_map(|r| there(r)).collect();
    if let Some(git) = there(".git") {
        all.push(git.join("info/exclude"));
        all.push(git);
    }
    all
}
/// Of ".git" it only matters that it is there: something in it changes all the time.
fn rule_state(rule: &Path, asked: SystemTime) -> State {
    if rule.ends_with(".git") {
        return if rule.symlink_metadata().is_ok() { GONE + 1 } else { GONE };
    }
    state_of(rule, asked)
}
