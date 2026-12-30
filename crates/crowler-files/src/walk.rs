//! Walks the folders a person chose and hands in what is in them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crowler_core::config::{self, AppSource, Config, Files, Indexing, real};
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, Kind, Media, Millis, Part};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use parking_lot::Mutex;

use crate::helper::no_downloads;
use crate::kinds::{self, Form};
use crate::read::{Going, Read, Trouble, read_going};
use crate::tools::Tools;
use crate::used::{self, Uses};
use crate::{Res, apps};

/// Raised only when the text or the pictures that come out of such files change, since all of them are then read again.
fn reader(form: Form) -> u32 {
    match form {
        Form::Text(_) | Form::Csv | Form::Svg | Form::Calendar | Form::Contacts | Form::Xlsx | Form::Xlsb | Form::Xls | Form::Ods | Form::Zip | Form::Tar | Form::TarGz | Form::Sound | Form::Picture | Form::Name => 2,
        // documents became Markdown, and films are looked at
        _ => 3,
    }
}

/// Folders in folders deeper than this are somebody's mistake.
const DEEP: usize = 200;

/// Where one of these is, a program keeps what it can get again: a cache (see bford.info/cachedir), or packages for
/// Python. They are hundreds of thousands of files that nobody looks for.
const MADE: &[&str] = &["CACHEDIR.TAG", "pyvenv.cfg", "conda-meta"];

/// Folders that people see as one thing.
const BUNDLES: &[&str] = &[
    "app", "bundle", "framework", "plugin", "kext", "xpc", "photoslibrary", "imovielibrary", "tvlibrary", "musiclibrary", "theater", "aplibrary", "fcpbundle", "logicx", "band", "pages", "numbers", "key", "rtfd", "xcodeproj",
    "xcworkspace", "playground", "sparsebundle", "backupbundle", "component", "vst", "vst3", "dsym", "scptd", "workflow", "qlgenerator", "saver", "prefpane", "wdgt", "lrdata", "lrlibrary", "dvtcolortheme",
];

pub(crate) fn millis(t: SystemTime) -> Option<Millis> {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok(),
        Err(e) => i64::try_from(e.duration().as_millis()).ok().map(|m| -m),
    }
}

/// Files and folders of this computer, and its programs. All folders that somebody chose, for everything or for a
/// collection, are gone through in one walk, which sees of each file who wants it.
pub struct FilesReader {
    c: Config,
    /// Those of each collection, in their order, and last those of everything.
    areas: Vec<Area>,
    tools: Arc<Tools>,
    /// Each folder that somebody chose, and those of them that lie in no other.
    starts: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    /// How what is in some of the areas is read, by their numbers.
    how: Mutex<HashMap<Vec<u16>, Arc<How>>>,
    apps: Vec<PathBuf>,
    /// Said already that PDFs cannot be read.
    no_pdf: AtomicBool,
}

/// Folders that are gone through by the same rules.
struct Area {
    /// The collection they were chosen for. None: for everything.
    of: Option<String>,
    cfg: Files,
    roots: Vec<Root>,
}
/// A folder that somebody chose, what is left out in it by name or by the whole path, and what alone is wanted of it.
struct Root {
    at: PathBuf,
    left_out: Arc<Rules>,
    only: Option<Gitignore>,
}
/// Who reads what is in a folder: an area, from one of its roots on, and what is left out for it there.
#[derive(Clone)]
struct Reads {
    area: u16,
    root: u16,
    rules: Arc<Rules>,
}
type Here = Vec<Reads>;
/// What was found out of the folders of files that were asked for one after the other.
#[derive(Default)]
pub struct Asked(Mutex<HashMap<PathBuf, Here>>);
/// Files with many scanned pages, which are read after all others.
type Scans = Mutex<VecDeque<Seen>>;

/// What a folder is to somebody who is kept from some collections.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stands {
    /// It is read, for everything or for a collection, and for none of those.
    Open,
    /// It lies in one of those.
    Closed,
    /// The user or a .gitignore leaves it out, or it lies in no folder that is read.
    Out,
}

/// How something is read, by the settings of the collections it is in.
struct How {
    collections: Vec<String>,
    most_mb: u64,
    ix: Indexing,
}

/// What is left out below one folder; what its own `.gitignore` says goes before what those above say.
struct Rules {
    up: Option<Arc<Rules>>,
    here: Gitignore,
}

impl Rules {
    fn out(&self, path: &Path, folder: bool) -> bool {
        match self.here.matched(path, folder) {
            Match::Ignore(_) => true,
            Match::Whitelist(_) => false,
            Match::None => self.up.as_ref().is_some_and(|u| u.out(path, folder)),
        }
    }
}

/// Something found in a folder. The folder is shared, since half a million paths would take much memory.
struct Seen {
    dir: Arc<Path>,
    name: OsString,
    folder: bool,
    /// Only in the cloud.
    away: bool,
    size: u64,
    modified: Option<Millis>,
    made: Option<Millis>,
    how: Arc<How>,
    /// So many scanned pages of it are in the index already, when it was not read to its end; `ALL` when it is there as
    /// it was before it changed. None: it is new.
    has: Option<u32>,
    /// It did not change, and is only read once more.
    twice: bool,
}

const ALL: u32 = u32::MAX;

impl Seen {
    fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
    fn new(dir: Arc<Path>, name: OsString, m: &Metadata, folder: bool, how: Arc<How>) -> Seen {
        Seen { dir, name, folder, away: away(m), size: if folder { 0 } else { m.len() }, modified: m.modified().ok().and_then(millis), made: m.created().ok().and_then(millis).filter(|t| *t > 0), how, has: None, twice: false }
    }
}

/// Listed here, but its contents are in iCloud, OneDrive or another cloud.
fn away(m: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        m.st_flags() & 0x4000_0000 != 0
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // offline; fetched when opened; fetched when read
        m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = m;
        false
    }
}

fn hidden(name: &str, m: &Metadata) -> bool {
    #[cfg(target_os = "macos")]
    let flag = {
        use std::os::macos::fs::MetadataExt;
        m.st_flags() & 0x8000 != 0
    };
    #[cfg(windows)]
    let flag = {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x6 != 0
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let flag = {
        let _ = m;
        false
    };
    flag || name.starts_with('.')
}

fn bundle(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(a, e)| !a.is_empty() && BUNDLES.contains(&e.to_lowercase().as_str()))
}

/// What a walk sends to the one who writes down.
enum Step {
    Found(Vec<Seen>),
    Closed(PathBuf),
}

struct Walk<'a> {
    me: &'a FilesReader,
    to: SyncSender<Step>,
    stop: &'a AtomicBool,
}

impl Walk<'_> {
    /// Begins in each of these folders, with those who read it.
    fn all<'s>(&'s self, s: &rayon::Scope<'s>, from: Vec<(PathBuf, Here)>) {
        for (dir, here) in from {
            s.spawn(move |s| self.folder(s, dir.into(), here, 0));
        }
    }
    fn folder<'s>(&'s self, s: &rayon::Scope<'s>, dir: Arc<Path>, mut above: Here, depth: usize) {
        if depth > DEEP || self.stop.load(Ordering::Relaxed) {
            return;
        }
        // (a folder that somebody chose is read whatever it is)
        if depth > 0 {
            self.me.leave_made(&dir, &mut above);
        }
        if above.is_empty() {
            return;
        }
        let list = match std::fs::read_dir(&dir) {
            Ok(l) => l,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::PermissionDenied {
                    let _ = self.to.send(Step::Closed(dir.to_path_buf()));
                }
                return;
            }
        };
        let here = self.me.rules_in(&dir, above);
        let mut found = vec![];
        for e in list.flatten() {
            let (Ok(t), name) = (e.file_type(), e.file_name()) else { continue };
            // links lead elsewhere: what they lead to is found where it is
            if t.is_symlink() || !(t.is_dir() || t.is_file()) {
                continue;
            }
            // this does not follow links, and is the one question asked about each file
            let Ok(m) = e.metadata() else { continue };
            let (label, path) = (name.to_string_lossy(), dir.join(&name));
            let by = self.me.wanted(&here, &path, &label, &m, t.is_dir());
            if by.is_empty() {
                continue;
            }
            let folder = t.is_dir() && !bundle(&label);
            if let Some(how) = self.me.how(&by, &path, &label, folder) {
                found.push(Seen::new(dir.clone(), name.clone(), &m, folder, how));
            }
            // one that somebody chose is begun in by itself
            if folder && !away(&m) && !self.me.starts.contains(&path) {
                s.spawn(move |s| self.folder(s, path.into(), by, depth + 1));
            }
            if found.len() >= 1000 {
                let _ = self.to.send(Step::Found(std::mem::take(&mut found)));
            }
        }
        if !found.is_empty() {
            let _ = self.to.send(Step::Found(found));
        }
    }
}

/// Files found by name only that one thread takes at a time.
const BATCH: usize = 64;

/// So many new files are listed before the first of them is read. In a folder with very many more the others wait, since
/// the list of all would take too much memory.
const LISTED: usize = if cfg!(test) { 10 } else { 1 << 18 };
/// While files are read it is asked this often what has changed in the meantime.
const ASKED: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 1000 });

/// Not the version the walk sees: what stood in the way may be gone the next time, and the file still the same.
const AGAIN: &str = "-again";
/// The same for a long scan that is still being read, before the number of its pages that are.
const SO_FAR: &str = "-pages-";

/// How what lies in a folder that cannot be opened now may be known: by the way to it that somebody typed, or by the one
/// path that it had when it could be. That may lead over a link to a disk that is not plugged in.
fn known_as(folder: &Path) -> Vec<String> {
    let there = |p: &Path| p.ancestors().skip(1).find_map(|a| real(a).zip(p.strip_prefix(a).ok())).map(|(a, rest)| a.join(rest));
    let mut all = vec![folder.to_path_buf()];
    all.extend(there(folder));
    if let Ok(to) = std::fs::read_link(folder) {
        let to = folder.parent().unwrap_or(folder).join(to);
        all.extend(there(&to));
        all.push(to);
    }
    // (with the sign that ends a folder's name)
    let mut all: Vec<String> = all.iter().map(|p| p.join("").to_string_lossy().into_owned()).collect();
    all.sort();
    all.dedup();
    all
}

/// What is left out, as a pattern for the folder it is looked for in. The whole path of a file or a folder that is there
/// means just that one, whatever signs are in its name.
fn within(root: &Path, typed: &str) -> String {
    let at = config::expand(typed.trim());
    if !at.is_absolute() {
        return typed.into();
    }
    let there = real(&at);
    let Some(rest) = there.as_deref().unwrap_or(&at).strip_prefix(root).ok().or(at.strip_prefix(root).ok()) else { return typed.into() };
    let mut p = String::new();
    for part in rest.components() {
        p.push('/');
        for c in part.as_os_str().to_string_lossy().chars() {
            if there.is_some() && matches!(c, '*' | '?' | '[' | ']' | '\\' | '{' | '}' | '!' | '#') || c == ' ' {
                p.push('\\');
            }
            p.push(c);
        }
    }
    p
}

impl Area {
    fn new(of: Option<String>, cfg: Files, folders: &[String], only: &[String]) -> Area {
        let mut all: Vec<PathBuf> = folders.iter().filter(|f| !f.trim().is_empty()).map(|f| config::expand(f.trim())).map(|f| real(&f).unwrap_or(f)).collect();
        all.sort();
        all.dedup();
        let patterns = |root: &Path, some: &[String]| {
            let mut b = GitignoreBuilder::new(root);
            for s in some {
                // one that cannot be read stands for nothing
                let _ = b.add_line(None, &within(root, s));
            }
            b.build().unwrap_or_else(|_| Gitignore::empty())
        };
        let roots = all.into_iter().map(|at| Root { left_out: Arc::new(Rules { up: None, here: patterns(&at, &cfg.skip) }), only: (!only.is_empty()).then(|| patterns(&at, only)), at }).collect();
        Area { of, cfg, roots }
    }
}

impl FilesReader {
    pub fn new(cfg: Files, ix: Indexing, tools: Arc<Tools>) -> FilesReader {
        FilesReader::of(Config { files: cfg, indexing: ix, ..Config::default() }, tools)
    }
    /// With the folders of all collections.
    pub fn of(c: Config, tools: Arc<Tools>) -> FilesReader {
        let own = |x: &config::Collection| {
            let mut files = c.with_own(|o| o.id == x.id).map_or_else(|| c.files.clone(), |c| c.files);
            files.skip.extend(c.skip_of(x));
            Area::new(Some(x.id.clone()), files, c.folders_of(x), c.only_of(x))
        };
        let mut areas: Vec<Area> = c.collections.iter().map(own).collect();
        areas.push(Area::new(None, c.files.clone(), &c.files.folders, &[]));
        let mut starts: Vec<PathBuf> = areas.iter().flat_map(|a| a.roots.iter().map(|r| r.at.clone())).collect();
        starts.sort();
        starts.dedup();
        let roots = starts.iter().filter(|r| !starts.iter().any(|o| o != *r && r.starts_with(o))).cloned().collect();
        let apps = if c.files.apps { apps::folders() } else { vec![] };
        FilesReader { c, areas, tools, starts, roots, how: Mutex::default(), apps, no_pdf: AtomicBool::new(false) }
    }

    /// Programs are looked for in these folders instead of the system's own.
    #[doc(hidden)]
    pub fn with_apps(mut self, folders: Vec<PathBuf>) -> FilesReader {
        self.apps = folders;
        self
    }

    /// Whether a change there can matter. It is asked of everything that changes below the folders, which in a home
    /// folder is much and all the time, so it goes by the path alone.
    pub fn hears(&self, path: &Path) -> bool {
        // the programs may be in the home folder, where they are left out as files
        if self.apps.iter().any(|a| path.starts_with(a)) {
            return true;
        }
        // what a .gitignore says holds for the folder it is in
        let at = if path.file_name().is_some_and(|n| n == ".gitignore") { path.parent().unwrap_or(path) } else { path };
        let secret = |p: &Path| p.components().any(|c| c.as_os_str().as_encoded_bytes().starts_with(b"."));
        let mut known = false;
        for (a, r) in self.areas.iter().flat_map(|a| a.roots.iter().map(move |r| (a, r))).filter(|(_, r)| path.starts_with(&r.at)) {
            known = true;
            if (a.cfg.hidden || !at.strip_prefix(&r.at).is_ok_and(secret)) && !(at.starts_with(&r.at) && r.left_out.here.matched_path_or_any_parents(at, false).is_ignore()) {
                return true;
            }
        }
        !known
    }

    /// Who reads what is in a folder, when its own .gitignore is minded.
    fn rules_in(&self, dir: &Path, mut here: Here) -> Here {
        // people who keep their settings in git have a ".gitignore" that leaves out all of their home folder
        if dir == config::home() || !here.iter().any(|r| self.area(r).cfg.gitignore) {
            return here;
        }
        let f = dir.join(".gitignore");
        if !f.is_file() {
            return here;
        }
        // read by this same path, or "a/b" in it would mean another folder
        let mut b = GitignoreBuilder::new(dir);
        b.add(f);
        if let Ok(own) = b.build() && !own.is_empty() {
            for r in here.iter_mut().filter(|r| self.area(r).cfg.gitignore) {
                r.rules = Arc::new(Rules { up: Some(r.rules.clone()), here: own.clone() });
            }
        }
        here
    }
    fn area(&self, r: &Reads) -> &Area {
        &self.areas[r.area as usize]
    }

    /// What is in some folders can be made or fetched again: those who mind that leave it out.
    fn leave_made(&self, dir: &Path, here: &mut Here) {
        if here.iter().any(|r| self.area(r).cfg.gitignore) && MADE.iter().any(|m| dir.join(m).symlink_metadata().is_ok()) {
            here.retain(|r| !self.area(r).cfg.gitignore);
        }
    }

    /// Those of them who want something in the folder they read.
    fn wanted(&self, here: &Here, path: &Path, name: &str, m: &Metadata, folder: bool) -> Here {
        if name == ".git" {
            return vec![];
        }
        let hidden = hidden(name, m);
        here.iter().filter(|r| (!hidden || self.area(r).cfg.hidden) && !r.rules.out(path, folder)).cloned().collect()
    }

    /// How something is read that they want, if one of them has a use for its kind.
    fn how(&self, by: &Here, path: &Path, name: &str, folder: bool) -> Option<Arc<How>> {
        let kind = if folder { Kind::Folder } else { kinds::kind_of(name) };
        let has_use = |r: &&Reads| {
            let (kinds, only) = (&self.area(r).cfg.kinds, &self.area(r).roots[r.root as usize].only);
            (kinds.is_empty() || kinds.iter().any(|w| w == kind.id())) && only.as_ref().is_none_or(|o| !folder && o.matched_path_or_any_parents(path, false).is_ignore())
        };
        let areas: Vec<u16> = by.iter().filter(has_use).map(|r| r.area).collect();
        if areas.is_empty() {
            return None;
        }
        let mut known = self.how.lock();
        if let Some(h) = known.get(&areas) {
            return Some(h.clone());
        }
        let collections: Vec<String> = areas.iter().filter_map(|a| self.areas[*a as usize].of.clone()).collect();
        let c = self.c.with_own(|c| collections.contains(&c.id) || c.has_source(self.id())).unwrap_or_else(|| self.c.clone());
        let how = Arc::new(How { collections, most_mb: c.files.most_mb, ix: c.indexing });
        known.insert(areas, how.clone());
        Some(how)
    }

    /// Who reads a folder, before its own .gitignore is minded: those who come to it from above, and those who begin there.
    /// `known`: what is in the folders that were asked for already.
    fn into(&self, dir: &Path, known: &mut HashMap<PathBuf, Here>) -> Here {
        let mut here = vec![];
        if let Some(up) = dir.parent().filter(|up| self.roots.iter().any(|r| up.starts_with(r))) {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            if let Ok(m) = std::fs::symlink_metadata(dir)
                && m.is_dir()
                && !bundle(&name)
            {
                here = self.wanted(&self.inside(up, known), dir, &name, &m, true);
                self.leave_made(dir, &mut here);
            }
        }
        for (a, area) in self.areas.iter().enumerate() {
            if let Some(n) = area.roots.iter().position(|r| r.at == dir) {
                here.retain(|r| r.area as usize != a);
                here.push(Reads { area: a as u16, root: n as u16, rules: area.roots[n].left_out.clone() });
            }
        }
        here.sort_by_key(|r| r.area);
        here
    }
    /// The same for what is in it.
    fn inside(&self, dir: &Path, known: &mut HashMap<PathBuf, Here>) -> Here {
        if let Some(h) = known.get(dir) {
            return h.clone();
        }
        let here = self.into(dir, known);
        let here = if here.is_empty() { here } else { self.rules_in(dir, here) };
        known.insert(dir.into(), here.clone());
        here
    }

    /// Whether somebody who reads a folder above this one leaves this one out.
    pub fn leaves_out(&self, dir: &Path) -> bool {
        let dir = real(dir).unwrap_or(dir.into());
        let here = self.into(&dir, &mut HashMap::new());
        self.areas.iter().enumerate().any(|(n, a)| a.roots.iter().any(|r| dir.starts_with(&r.at)) && here.iter().all(|r| r.area as usize != n))
    }

    /// Whether the user leaves out this folder or one that it lies in, by name or by the whole path. What is hidden, and
    /// what a .gitignore says, does not count.
    pub fn skips(&self, dir: &Path) -> bool {
        let whole = |s: &String| Some(config::expand(s.trim())).filter(|at| at.is_absolute()).is_some_and(|at| dir.starts_with(real(&at).unwrap_or(at)));
        let by_name = |r: &Root| dir.starts_with(&r.at) && r.left_out.here.matched_path_or_any_parents(dir, true).is_ignore();
        self.areas.iter().any(|a| a.cfg.skip.iter().any(whole) || a.roots.iter().any(by_name))
    }

    /// What a folder is to somebody who is kept from the collections `closed`.
    pub fn stands(&self, dir: &Path, closed: &[String]) -> Stands {
        let mut known = HashMap::new();
        let in_one = |here: &Here| here.iter().any(|r| self.area(r).of.as_ref().is_some_and(|c| closed.contains(c)));
        let here = self.into(dir, &mut known);
        if !here.is_empty() && !in_one(&here) {
            return Stands::Open;
        }
        // (what is left out in one that is closed is not told apart from the rest of it)
        if dir.ancestors().any(|d| in_one(&self.into(d, &mut known))) { Stands::Closed } else { Stands::Out }
    }
    /// The folders that somebody chose and that are open to one who is kept from the collections `closed`, without those that
    /// lie in another.
    pub fn folders(&self, closed: &[String]) -> Vec<&Path> {
        let open: Vec<&PathBuf> = self.starts.iter().filter(|s| self.stands(s, closed) == Stands::Open).collect();
        open.iter().filter(|s| !open.iter().any(|o| o != *s && s.starts_with(o))).map(|s| s.as_path()).collect()
    }
    /// Whether a file is read for everything or for a collection, and for none of the collections `closed`. That goes by
    /// where it is and how it is called, not by what is in the index.
    pub fn reads(&self, file: &Path, closed: &[String], asked: &Asked) -> bool {
        let (Some(dir), Some(name), Ok(m)) = (file.parent(), file.file_name(), std::fs::symlink_metadata(file)) else { return false };
        let name = name.to_string_lossy();
        let here = self.inside(dir, &mut asked.0.lock());
        let how = self.how(&self.wanted(&here, file, &name, &m, false), file, &name, false);
        how.is_some_and(|h| !h.collections.iter().any(|c| closed.contains(c)))
    }

    /// Changes with the file, and with the settings that change what is read of it.
    fn version(&self, s: &Seen) -> String {
        let (at, ix) = (s.modified.unwrap_or(0), &s.how.ix);
        if s.folder {
            return format!("{at}");
        }
        if !self.read_whole(s) {
            return format!("{at}-{}-name", s.size);
        }
        let t = kinds::by_name(&s.name.to_string_lossy()).unwrap_or(kinds::UNKNOWN);
        let how = match t.form {
            Form::Picture => format!("-{}{}", ix.read_pictures as u8, if crate::has_pages(&s.name.to_string_lossy()) { "p" } else { "" }),
            Form::Pdf | Form::Djvu | Form::Docx | Form::Pptx | Form::Odt | Form::Odp | Form::Epub | Form::Iwork => format!("-{}{}{}", ix.read_pictures as u8, ix.pages_as_pictures.get(..1).unwrap_or(""), ix.page_pictures),
            // one that could not be opened is tried again once there is a program for it
            Form::Video => format!("-{}{}{}", ix.read_pictures as u8, ix.video_pictures, if self.tools.ffmpeg.is_some() { "f" } else { "" }),
            _ => String::new(),
        };
        format!("{at}-{}-{}{how}", s.size, reader(t.form))
    }

    /// Whether what is in it is read too, or only its name.
    fn read_whole(&self, s: &Seen) -> bool {
        let form = kinds::by_name(&s.name.to_string_lossy()).map(|t| t.form);
        !s.folder && !s.away && form != Some(Form::Name) && (s.size <= s.how.most_mb << 20 || form.is_some_and(Form::only_tags))
    }

    /// Documents first, pictures (which take longer, for the words in them) after.
    fn turn(&self, s: &Seen) -> u8 {
        if !self.read_whole(s) {
            return 0;
        }
        match kinds::kind_of(&s.name.to_string_lossy()) {
            Kind::Image => 2,
            Kind::Video => 3,
            _ => 1,
        }
    }

    fn found(&self, s: &Seen, uses: &Uses) -> Found {
        let path = s.path();
        let name = s.name.to_string_lossy().into_owned();
        let ext = path.to_string_lossy().into_owned();
        let kind = if s.folder { Kind::Folder } else { kinds::kind_of(&name) };
        let mut f = Found::new(kind, &ext, name);
        f.version = self.version(s);
        f.collections = s.how.collections.clone();
        f.open = ext;
        f.place = config::short(&s.dir.to_string_lossy());
        (f.created, f.modified, f.size) = (s.made, s.modified, s.size);
        if let Some(t) = (!s.folder).then(|| kinds::by_name(&f.title)).flatten() {
            f.mime = t.mime.into();
        }
        if let Some(u) = uses.get(&path) {
            (f.uses, f.used) = (u.times, u.last);
        }
        if s.away {
            f.extra.insert("in_cloud".into(), true.into());
        }
        // (code comes with a project, not file by file)
        if !s.folder && !s.away && kind != Kind::Code
            && let Some(from) = used::origin(&path)
        {
            f.extra.insert("from".into(), from.into());
        }
        f
    }

    /// Whether it has to be read. One that is in the index as it is stays there; of another it is noted how much is.
    fn is_new(&self, s: &mut Seen, out: &mut dyn Sink) -> bool {
        let ext = s.path().to_string_lossy().into_owned();
        let (was, now) = (out.version(&ext), self.version(s));
        if was.as_ref() == Some(&now) {
            out.same_in(&ext, &s.how.collections);
            return false;
        }
        s.twice = was.as_ref().and_then(|w| w.strip_prefix(&now)) == Some(AGAIN);
        s.has = was.map(|w| w.strip_prefix(&now).and_then(|w| w.strip_prefix(SO_FAR)?.parse().ok()).unwrap_or(ALL));
        true
    }

    /// What was read of a file, put together with what its folder says of it. `twice`: it was read once more.
    fn with(&self, mut f: Found, mut r: Read, twice: bool) -> (Found, Option<Read>) {
        f.kind = r.kind.or(f.kind);
        f.mime = std::mem::take(&mut r.mime);
        f.author = std::mem::take(&mut r.author);
        f.people = std::mem::take(&mut r.people);
        f.created = r.created.or(f.created);
        f.extra.append(&mut r.extra);
        // (a picture gets a second time, not one after the other: it may upset what reads it)
        if r.warning == Some(Trouble::NoPdf.to_string()) || r.unread && !twice {
            f.version.push_str(AGAIN);
        }
        if let Some(n) = r.more {
            f.version.push_str(&format!("{SO_FAR}{n}"));
        }
        // people know the file's name; the document's own title is found too
        if !r.title.is_empty() {
            titled(&mut r.parts, &r.title);
        }
        (f, Some(r))
    }

    /// Reads one file. `later`: the pages of a scan are left for the next time. `early` is given what is read so far of a
    /// long one, unless as much of it is in the index already.
    fn full(&self, s: &Seen, uses: &Uses, stop: &AtomicBool, later: bool, early: &dyn Fn((Found, Option<Read>))) -> (Found, Option<Read>) {
        let mut f = self.found(s, uses);
        if !self.read_whole(s) {
            return (f, None);
        }
        let so_far = |r: Read| if r.more > s.has { early(self.with(f.clone(), r, s.twice)) };
        match read_going(&s.path(), &self.tools, &s.how.ix, &Going { stop: &|| stop.load(Ordering::Relaxed), later, so_far: Some(&so_far) }) {
            Ok(r) => self.with(f, r, s.twice),
            Err(e) => {
                let why = match e.downcast_ref::<std::io::Error>().map(|e| e.kind()) {
                    // gone since the walk saw it
                    Some(std::io::ErrorKind::NotFound) => return (f, None),
                    Some(std::io::ErrorKind::PermissionDenied) => "Your account may not open it, so it is found by its name only.",
                    _ => "It could not be opened, so it is found by its name only.",
                };
                f.version.push_str(AGAIN);
                (f, Some(Read { warning: Some(why.into()), ..Default::default() }))
            }
        }
    }

    fn hand_in(&self, (mut f, r): (Found, Option<Read>), out: &mut dyn Sink) -> Res {
        if let Some(mut r) = r {
            if let Err(e) = r.settle(out) {
                r.parts.retain(|p| !matches!(p, Part::Picture { media: Media::Kept(_), .. }));
                out.warn(format!("{}: its pictures could not be kept ({e}).", f.title));
            }
            match r.warning {
                // the same for every PDF: said once
                Some(w) if w == Trouble::NoPdf.to_string() => {
                    let said = self.no_pdf.swap(true, Ordering::Relaxed);
                    if !said {
                        out.warn(w);
                    }
                }
                // (the rest of it is still to be read, and says the same)
                Some(w) if r.more.is_none() => out.warn(format!("{}: {w}", config::short(&f.ext))),
                _ => {}
            }
            f.parts = r.parts;
        }
        out.put(f)
    }

    fn threads(&self) -> usize {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        match self.c.indexing.speed.as_str() {
            "gentle" => 1,
            "fast" => cores,
            _ => cores.div_ceil(2),
        }
    }

    /// Paths that something said have changed: read again, or taken out when they are gone. Returns false when it
    /// cannot tell all that changed (a folder is gone, and with it files nobody named): then have `read` look over
    /// everything soon, which takes one look a file.
    pub fn touch(&self, paths: &[PathBuf], out: &mut dyn Sink) -> bool {
        self.changed(paths, &AtomicBool::new(false), None, out)
    }

    /// The same. `scans`: long scans are left to those who read these.
    fn changed(&self, paths: &[PathBuf], stop: &AtomicBool, scans: Option<&Scans>, out: &mut dyn Sink) -> bool {
        if !self.c.files.on {
            return true;
        }
        no_downloads(false);
        // who reads each folder on the way
        let mut known: HashMap<PathBuf, Here> = HashMap::new();
        let (mut sure, mut programs, mut new) = (true, false, vec![]);
        let mut paths: Vec<&PathBuf> = paths.iter().collect();
        paths.sort();
        paths.dedup();
        for p in paths {
            if out.stop() {
                return false;
            }
            if self.apps.iter().any(|a| p.starts_with(a)) {
                if let Some(app) = p.ancestors().find(|a| apps::is_one(a)) {
                    if app.symlink_metadata().is_err() {
                        out.gone(&app.to_string_lossy());
                    }
                } else {
                    // a folder with programs in it
                    sure &= p.symlink_metadata().is_ok();
                }
                programs = true;
                continue;
            }
            // a watcher may name a folder by another way to it ("/var" and "/private/var" on a Mac)
            let p = if self.roots.iter().any(|r| p.starts_with(r)) { p.clone() } else { p.parent().and_then(real).zip(p.file_name()).map_or(p.clone(), |(d, n)| d.join(n)) };
            let Some(root) = self.roots.iter().find(|r| p.starts_with(r)) else { continue };
            if p == *root {
                sure &= root.is_dir();
                continue;
            }
            // other files are left out now
            sure &= !(p.file_name().is_some_and(|n| n == ".gitignore") && self.areas.iter().any(|a| a.cfg.gitignore));
            // from the root down, each part of the way
            let mut at = root.clone();
            let steps: Vec<_> = p.strip_prefix(root).map(|r| r.components().map(|c| c.as_os_str().to_owned()).collect()).unwrap_or_default();
            let (mut item, mut left_out) = (None, false);
            for (i, name) in steps.iter().enumerate() {
                let next = at.join(name);
                let Ok(m) = std::fs::symlink_metadata(&next) else { break };
                // one that somebody chose is read, and may be in a folder that is left out
                let (label, leads) = (name.to_string_lossy(), self.starts.iter().any(|s| s.starts_with(&next)));
                let by = if m.is_symlink() { vec![] } else { self.wanted(&self.inside(&at, &mut known), &next, &label, &m, m.is_dir()) };
                let whole = m.is_dir() && !leads && bundle(&label);
                if by.is_empty() && !leads {
                    left_out = true;
                    break;
                }
                if i + 1 == steps.len() || whole {
                    let folder = m.is_dir() && !whole;
                    let how = self.how(&by, &next, &label, folder);
                    // nobody has a use for a file like this one any more, as when the settings changed
                    left_out = how.is_none() && !folder;
                    item = (!left_out).then(|| (next.clone(), folder, how.map(|how| Seen::new(at.as_path().into(), name.clone(), &m, folder, how))));
                    break;
                }
                if !leads && self.inside(&next, &mut known).is_empty() {
                    left_out = true;
                    break;
                }
                at = next;
            }
            let Some((path, folder, s)) = item else {
                let ext = p.to_string_lossy();
                sure &= match out.version(&ext) {
                    // the version of a file says its size too, that of a folder does not
                    Some(v) => v.get(1..).is_some_and(|v| v.contains('-')),
                    // never handed in: not a folder with anything in it, unless folders are not
                    None => left_out || p.extension().is_some() || self.areas.iter().all(|a| a.roots.iter().all(|r| r.only.is_none()) && (a.cfg.kinds.is_empty() || a.cfg.kinds.iter().any(|k| k == Kind::Folder.id()))),
                };
                out.gone(&ext);
                continue;
            };
            new.extend(s);
            if folder {
                // new here, or moved here with all that is in it
                let mut more = vec![];
                self.below(&path, &mut known, &mut more);
                new.extend(more);
            }
        }
        new.retain_mut(|s| self.is_new(s, out));
        let uses: Uses = new.iter().filter(|s| !s.folder).map(|s| s.path()).map(|p| { let u = used::one(&p); (p, u) }).collect();
        let n = new.len() as u64;
        if let Err(e) = self.read_these(new, &uses, stop, (0, n), scans, out) {
            out.warn(format!("What changed could not be kept ({e})."));
            return false;
        }
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        if programs && let Err(e) = apps::read(&self.apps, out) {
            out.warn(format!("The apps on this computer could not be looked up ({e})."));
        }
        sure
    }

    /// Each of these folders where a walk begins, with those who read it.
    fn begins(&self, starts: impl Iterator<Item = PathBuf>, known: &mut HashMap<PathBuf, Here>) -> Vec<(PathBuf, Here)> {
        starts.map(|dir| { let here = self.into(&dir, known); (dir, here) }).collect()
    }

    fn below(&self, dir: &Path, known: &mut HashMap<PathBuf, Here>, found: &mut Vec<Seen>) {
        let starts = self.begins(std::iter::once(dir.to_path_buf()).chain(self.starts.iter().filter(|s| *s != dir && s.starts_with(dir)).cloned()), known);
        let stop = AtomicBool::new(false);
        let (to, from) = sync_channel(64);
        std::thread::scope(|t| {
            t.spawn(|| {
                let w = Walk { me: self, to, stop: &stop };
                if let Ok(pool) = walkers(2) {
                    pool.scope(|s| w.all(s, starts));
                }
            });
            for s in from {
                if let Step::Found(mut v) = s {
                    found.append(&mut v);
                }
            }
        });
    }
}

/// The document's own title, before its text.
fn titled(parts: &mut Vec<Part>, title: &str) {
    match parts.iter_mut().find_map(|p| if let Part::Text { text, .. } = p { Some(text) } else { None }) {
        Some(t) if t.get(..t.len().min(600)).unwrap_or(t).split_whitespace().collect::<Vec<_>>().join(" ").contains(title) => {}
        Some(t) => t.insert_str(0, &format!("{title}\n\n")),
        None => parts.insert(0, Part::text(title)),
    }
}

fn walkers(n: usize) -> Result<rayon::ThreadPool, rayon::ThreadPoolBuildError> {
    // looking into a folder that is only in the cloud would fetch its list: not on these threads
    rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("crowler-walk-{i}")).start_handler(|_| no_downloads(false)).build()
}

/// Lets the person's own work go first on this thread.
fn step_back(speed: &str) {
    #[cfg(target_os = "macos")]
    {
        // "background" and "utility" of <sys/qos.h>: the slow, cool cores, and less than what a person waits for
        let class = match speed {
            "gentle" => libc::qos_class_t::QOS_CLASS_BACKGROUND,
            "fast" => return,
            _ => libc::qos_class_t::QOS_CLASS_UTILITY,
        };
        unsafe { libc::pthread_set_qos_class_self_np(class, 0) };
    }
    let _ = speed;
}

impl Reader for FilesReader {
    fn id(&self) -> &str {
        "files"
    }
    fn name(&self) -> &str {
        "Files"
    }
    fn about(&self) -> &str {
        "Documents, pictures, sound, video and code in your folders, and the apps on this computer"
    }

    fn access(&self) -> Access {
        for r in &self.starts {
            if let Err(e) = std::fs::read_dir(r)
                && e.kind() == std::io::ErrorKind::PermissionDenied
            {
                let mac = cfg!(target_os = "macos");
                return Access::Needs {
                    what: format!("Access to {}", config::short(&r.to_string_lossy())),
                    how: if mac { "Open System Settings, then Privacy & Security, then Files and Folders. Find Crowler in the list and switch on the folder. Then come back here.".into() } else { "Your account may not open this folder. Change who may read it, or take it out of the list of folders.".into() },
                    settings: mac.then(|| "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders".into()),
                };
            }
        }
        Access::Ready
    }

    fn watch(&self) -> Vec<PathBuf> {
        if !self.c.files.on {
            return vec![];
        }
        self.roots.iter().chain(&self.apps).filter(|p| p.is_dir()).cloned().collect()
    }

    fn read(&self, _how: &AppSource, out: &mut dyn Sink) -> Res<Done> {
        if !self.c.files.on {
            return Ok(Done::Part);
        }
        let began = crowler_core::now();
        self.no_pdf.store(false, Ordering::Relaxed);
        let last: Millis = out.cursor().parse().unwrap_or(0);
        let mut whole = true;
        if self.c.files.apps {
            apps::read(&self.apps, out)?;
        }
        let mut there = HashSet::new();
        for r in &self.starts {
            match std::fs::read_dir(r) {
                Ok(_) => _ = there.insert(r.clone()),
                // a disk that is not plugged in, a folder that may not be read: what is known of it stays
                Err(_) => {
                    whole &= known_as(r).iter().all(|a| out.stays(a));
                    out.warn(format!("The folder {} cannot be opened now. What was found in it before is kept.", config::short(&r.to_string_lossy())));
                }
            }
        }
        let roots: Vec<PathBuf> = self.roots.iter().filter(|r| there.contains(*r)).cloned().collect();
        let starts = self.begins(self.starts.iter().filter(|r| there.contains(*r)).cloned(), &mut HashMap::new());
        let stop = AtomicBool::new(false);
        let (mut same, mut listed, mut done) = (0u64, 0u64, 0u64);
        let (to, from) = sync_channel::<Step>(64);
        std::thread::scope(|t| -> Res {
            let mut asked = Some(t.spawn(|| used::all(&roots)));
            t.spawn(|| {
                let w = Walk { me: self, to, stop: &stop };
                // waiting for the disk, not work: more of them than cores helps little, all cores is much
                let n = if self.c.indexing.speed == "gentle" { 2 } else { self.threads().clamp(2, 8) };
                if let Ok(pool) = walkers(n) {
                    pool.scope(|s| w.all(s, starts));
                }
            });
            let (mut uses, mut from, mut more) = (Uses::new(), from.into_iter(), true);
            while more {
                let mut new = vec![];
                more = loop {
                    let Some(step) = from.next() else { break false };
                    match step {
                        Step::Found(v) => {
                            for mut s in v {
                                if self.is_new(&mut s, out) {
                                    new.push(s);
                                    listed += 1;
                                } else {
                                    same += 1;
                                }
                            }
                        }
                        Step::Closed(p) => out.warn(format!("The folder {} may not be opened, so what is in it is not found.", config::short(&p.to_string_lossy()))),
                    }
                    out.progress(same + done, same + listed);
                    if out.stop() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    if new.len() >= LISTED {
                        break true;
                    }
                };
                if let Some(a) = asked.take() {
                    uses = a.join().unwrap_or_default();
                    // opened since the last time, and otherwise maybe the same
                    for (path, u) in uses.iter().filter(|(_, u)| u.last.is_none_or(|l| l >= last)) {
                        let ext = path.to_string_lossy();
                        if out.version(&ext).is_some() {
                            out.uses(&ext, u.times, u.last);
                        }
                    }
                }
                self.read_these(new, &uses, &stop, (same + done, same + listed), None, out)?;
                done = listed;
            }
            Ok(())
        })?;
        if stop.load(Ordering::Relaxed) {
            return Ok(Done::Part);
        }
        out.set_cursor(&began.to_string());
        Ok(if whole { Done::Whole } else { Done::Part })
    }
}

impl FilesReader {
    /// Reads these files and hands them in: names first, then documents, then pictures, each from the newest on, since
    /// what people look for is to come soon. The pages of long scans come after all else; until then these are found by
    /// what else is known of them. What changes on the disk in the meantime is read in between. `so_far`: how many files
    /// are done, and how many there are. `others`: this is such a change, and those who read these also read its scans.
    fn read_these(&self, mut new: Vec<Seen>, uses: &Uses, stop: &AtomicBool, so_far: (u64, u64), others: Option<&Scans>, out: &mut dyn Sink) -> Res {
        new.sort_by_cached_key(|s| (self.turn(s), Reverse(s.modified)));
        let (mut done, all) = so_far;
        let own = Scans::default();
        let (next, scans) = (Mutex::new(new.into_iter()), others.unwrap_or(&own));
        // each with whether that is all of it
        let (to, from) = sync_channel::<Vec<(bool, (Found, Option<Read>))>>(32);
        let (mut failed, mut looked) = (None, Instant::now());
        std::thread::scope(|t| {
            for i in 0..self.threads() {
                let (to, next) = (to.clone(), &next);
                let work = move || {
                    no_downloads(false);
                    step_back(&self.c.indexing.speed);
                    let early = |f| _ = to.send(vec![(false, f)]);
                    while !stop.load(Ordering::Relaxed) {
                        let some = {
                            let mut next = next.lock();
                            // of what is found by name only there is much, and each takes no time: many at once
                            let quick = next.as_slice().iter().take(BATCH).take_while(|s| self.turn(s) == 0).count();
                            next.by_ref().take(quick.max(1)).collect::<Vec<_>>()
                        };
                        if some.is_empty() {
                            let Some(s) = others.is_none().then(|| scans.lock().pop_front()).flatten() else { break };
                            if to.send(vec![(true, self.full(&s, uses, stop, false, &early))]).is_err() {
                                break;
                            }
                            continue;
                        }
                        let mut done = Vec::with_capacity(some.len());
                        for s in some {
                            let f = self.full(&s, uses, stop, true, &early);
                            let more = f.1.as_ref().and_then(|r| r.more);
                            // one whose old words are still in the index keeps them until all is read
                            if more.is_none() || more > s.has {
                                done.push((more.is_none(), f));
                            }
                            if more.is_some() {
                                scans.lock().push_back(s);
                            }
                        }
                        if to.send(done).is_err() {
                            break;
                        }
                    }
                };
                let _ = std::thread::Builder::new().name(format!("crowler-read-{i}")).spawn_scoped(t, work);
            }
            drop(to);
            loop {
                // look up now and then, also while a long document is read
                match from.recv_timeout(Duration::from_millis(200)) {
                    Ok(some) => {
                        for (all_of_it, f) in some {
                            if failed.is_some() || stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Err(e) = self.hand_in(f, out) {
                                failed = Some(e);
                                stop.store(true, Ordering::Relaxed);
                            }
                            done += all_of_it as u64;
                            if out.stop() {
                                stop.store(true, Ordering::Relaxed);
                            }
                        }
                        out.progress(done, all);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => break,
                }
                if out.stop() {
                    stop.store(true, Ordering::Relaxed);
                }
                if others.is_none() && looked.elapsed() > ASKED && failed.is_none() && !stop.load(Ordering::Relaxed) {
                    let paths = out.changed();
                    if !paths.is_empty() && !self.changed(&paths, stop, Some(scans), out) {
                        out.look_again();
                    }
                    looked = Instant::now();
                }
            }
        });
        if let Some(e) = failed {
            return Err(e);
        }
        // one that came in between when nobody was left to read it
        let left = std::mem::take(&mut *own.lock());
        if left.is_empty() || stop.load(Ordering::Relaxed) { Ok(()) } else { self.read_these(left.into(), uses, stop, (done, all), None, out) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::source::Tray;

    /// Takes its time. Once a hundred have come in, something else happens on the disk.
    #[derive(Default)]
    struct Slow {
        tray: Tray,
        order: Vec<String>,
        then: Option<Box<dyn FnOnce() -> Vec<PathBuf>>>,
        again: bool,
    }
    impl Sink for Slow {
        fn version(&mut self, ext: &str) -> Option<String> {
            self.tray.version(ext)
        }
        fn put(&mut self, item: Found) -> Res {
            std::thread::sleep(Duration::from_millis(3));
            self.order.push(item.title.clone());
            self.tray.put(item)
        }
        fn same(&mut self, ext: &str) {
            self.tray.same(ext)
        }
        fn gone(&mut self, ext: &str) {
            self.tray.gone(ext)
        }
        fn uses(&mut self, _ext: &str, _uses: u32, _used: Option<Millis>) {}
        fn cursor(&self) -> String {
            self.tray.cursor()
        }
        fn set_cursor(&mut self, cursor: &str) {
            self.tray.set_cursor(cursor)
        }
        fn keep(&mut self, name: &str, bytes: &[u8]) -> Res<Media> {
            self.tray.keep(name, bytes)
        }
        fn changed(&mut self) -> Vec<PathBuf> {
            self.then.take_if(|_| self.order.len() >= 100).map_or(vec![], |then| then())
        }
        fn look_again(&mut self) {
            self.again = true;
        }
        fn stop(&self) -> bool {
            false
        }
        fn progress(&mut self, _done: u64, _all: u64) {}
        fn warn(&mut self, what: String) {
            self.tray.warn(what)
        }
    }

    #[test]
    fn what_changes_while_others_are_read_is_read_in_between() {
        let dir = tempfile::Builder::new().prefix("crowler").tempdir().unwrap();
        let root = real(dir.path()).unwrap();
        for i in 0..300 {
            std::fs::write(root.join(format!("{i}.txt")), "words").unwrap();
        }
        let r = FilesReader::new(Files { folders: vec![root.to_string_lossy().into()], apps: false, ..Default::default() }, Indexing::default(), Arc::new(Tools::new(None, None)));
        let late = root.join("late");
        let then = {
            let late = late.clone();
            move || {
                std::fs::create_dir(&late).unwrap();
                std::fs::write(late.join("new.txt"), "a letter that came late").unwrap();
                vec![late.with_file_name("gone.txt"), late]
            }
        };
        let mut t = Slow { then: Some(Box::new(then)), ..Default::default() };
        r.read(&AppSource::default(), &mut t).unwrap();
        let at = t.order.iter().position(|n| n == "new.txt").unwrap();
        assert!((100..290).contains(&at) && t.order.iter().filter(|n| *n == "new.txt").count() == 1, "{at} of {}", t.order.len());
        assert!(t.tray.gone.iter().any(|g| g.ends_with("gone.txt")) && !t.again);
        // a folder that is gone may have had more in it than anybody said
        std::fs::remove_dir_all(&late).unwrap();
        (0..300).for_each(|i| std::fs::write(root.join(format!("{i}.txt")), "other words").unwrap());
        let mut t = Slow { then: Some(Box::new(move || vec![late])), tray: t.tray, ..Default::default() };
        r.read(&AppSource::default(), &mut t).unwrap();
        assert!(t.again && t.order.len() == 300);
    }

    /// Has no room for more than so many. Notes how far it is said to be.
    struct Full(Tray, usize, (u64, u64));
    impl Sink for Full {
        fn version(&mut self, ext: &str) -> Option<String> {
            self.0.version(ext)
        }
        fn put(&mut self, item: Found) -> Res {
            anyhow::ensure!(self.0.items.len() < self.1, "The disk is full.");
            self.0.put(item)
        }
        fn same(&mut self, ext: &str) {
            self.0.same(ext)
        }
        fn gone(&mut self, ext: &str) {
            self.0.gone(ext)
        }
        fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
            self.0.uses(ext, uses, used)
        }
        fn cursor(&self) -> String {
            self.0.cursor()
        }
        fn set_cursor(&mut self, cursor: &str) {
            self.0.set_cursor(cursor)
        }
        fn keep(&mut self, name: &str, bytes: &[u8]) -> Res<Media> {
            self.0.keep(name, bytes)
        }
        fn stop(&self) -> bool {
            false
        }
        fn progress(&mut self, done: u64, all: u64) {
            assert!(done <= all);
            self.2 = (done, all);
        }
        fn warn(&mut self, what: String) {
            self.0.warn(what)
        }
    }

    #[test]
    fn a_very_large_folder_is_read_in_portions() {
        let dir = tempfile::Builder::new().prefix("crowler").tempdir().unwrap();
        let root = real(dir.path()).unwrap();
        // more folders than the walk may be ahead of the reading
        for i in 0..150 {
            let f = root.join(format!("f{i}"));
            std::fs::create_dir(&f).unwrap();
            ["a.txt", "b.txt"].iter().for_each(|n| std::fs::write(f.join(n), "words").unwrap());
        }
        let r = FilesReader::new(Files { folders: vec![root.to_string_lossy().into()], apps: false, ..Default::default() }, Indexing::default(), Arc::new(Tools::new(None, None)));
        let how = AppSource::default();
        let mut t = Full(Tray::new(), 1000, (0, 0));
        assert_eq!((r.read(&how, &mut t).unwrap(), t.0.items.len(), t.2, t.0.cursor.is_empty()), (Done::Whole, 450, (450, 450), false));
        // Windows may say only now that something was put into a folder
        r.read(&how, &mut t).unwrap();
        t.0.same.clear();
        std::fs::write(root.join("f7/a.txt"), "other words").unwrap();
        assert_eq!((r.read(&how, &mut t).unwrap(), t.0.same.len(), t.2), (Done::Whole, 449, (450, 450)));
        // one folder in the other, for collections: each file is listed once
        let some = ["", "f7", "f8"].iter().enumerate().map(|(i, f)| config::Collection { id: i.to_string(), name: i.to_string(), folders: vec![root.join(f).to_string_lossy().into()], ..Default::default() }).collect();
        let more = FilesReader::of(Config { collections: some, ..r.c.clone() }, r.tools.clone());
        let mut u = Full(Tray::new(), 1000, (0, 0));
        assert_eq!((more.read(&how, &mut u).unwrap(), u.0.items.len(), u.2), (Done::Whole, 450, (450, 450)));
        let at = |f: &str| root.join(f.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy().into_owned();
        assert_eq!(["f7/a.txt", "f7", "f9/b.txt"].map(|f| u.0.items[&at(f)].collections.join(" ")), ["0 1", "0", "0"]);
        // told to stop, or nobody can keep them: it ends in the middle
        let mut t = Tray { most: Some(25), ..Default::default() };
        assert!(r.read(&how, &mut t).unwrap() == Done::Part && (25..60).contains(&t.items.len()));
        let mut t = Full(Tray::new(), 25, (0, 0));
        assert!(r.read(&how, &mut t).unwrap_err().to_string().contains("full") && t.0.items.len() == 25 && t.0.cursor.is_empty());
    }

    #[test]
    fn what_is_left_out_by_its_whole_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = real(dir.path()).unwrap();
        std::fs::create_dir(root.join("Old [2019]")).unwrap();
        std::fs::write(root.join("Old [2019]/plan [b].txt"), "x").unwrap();
        let out = |typed: &str, path: &str| {
            let mut b = GitignoreBuilder::new(&root);
            b.add_line(None, &within(&root, typed)).unwrap();
            b.build().unwrap().matched_path_or_any_parents(root.join(path), false).is_ignore()
        };
        let whole = |p: &str| root.join(p).to_string_lossy().into_owned();
        assert!(out(&whole("Old [2019]/plan [b].txt"), "Old [2019]/plan [b].txt"));
        assert!(!out(&whole("Old [2019]/plan [b].txt"), "Old [2019]/plan b.txt"));
        assert!(out(&whole("Old [2019]"), "Old [2019]/plan b.txt") && !out(&whole("Old [2019]"), "New/Old [2019]"));
        // with signs that stand for something, and by name as ever
        assert!(out(&whole("New/*.txt"), "New/a.txt") && !out(&whole("New/*.txt"), "New/a.md") && out("*.tmp", "New/a.tmp") && !out("/elsewhere/a.txt", "a.txt"));
    }
}
