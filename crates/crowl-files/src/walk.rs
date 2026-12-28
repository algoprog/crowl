//! Walks the folders a person chose and hands in what is in them.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crowl_core::config::{self, AppSource, Files, Indexing};
use crowl_core::source::{Access, Done, Reader, Sink};
use crowl_core::{Found, Kind, Media, Millis, Part};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use parking_lot::Mutex;

use crate::helper::no_downloads;
use crate::kinds::{self, Form};
use crate::read::{Read, Trouble, read_file};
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

/// Files and folders of this computer, and its programs.
pub struct FilesReader {
    cfg: Files,
    ix: Indexing,
    tools: Arc<Tools>,
    roots: Vec<PathBuf>,
    /// Of each of these folders, what the user leaves out by name, or by the whole path.
    left_out: Vec<Arc<Rules>>,
    apps: Vec<PathBuf>,
    /// Said already that PDFs cannot be read.
    no_pdf: AtomicBool,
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
}

impl Seen {
    fn path(&self) -> PathBuf {
        self.dir.join(&self.name)
    }
    fn new(dir: Arc<Path>, name: OsString, m: &Metadata, folder: bool) -> Seen {
        Seen { dir, name, folder, away: away(m), size: if folder { 0 } else { m.len() }, modified: m.modified().ok().and_then(millis), made: m.created().ok().and_then(millis).filter(|t| *t > 0) }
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
    fn folder<'s>(&'s self, s: &rayon::Scope<'s>, dir: Arc<Path>, rules: Arc<Rules>, depth: usize) {
        // (a folder that the user chose is read whatever it is)
        if depth > DEEP || self.stop.load(Ordering::Relaxed) || depth > 0 && self.me.made(&dir) {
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
        let rules = self.me.rules_in(&dir, rules);
        let mut found = vec![];
        for e in list.flatten() {
            let (Ok(t), name) = (e.file_type(), e.file_name()) else { continue };
            // links lead elsewhere: what they lead to is found where it is
            if t.is_symlink() || !(t.is_dir() || t.is_file()) {
                continue;
            }
            // this does not follow links, and is the one question asked about each file
            let Ok(m) = e.metadata() else { continue };
            let label = name.to_string_lossy();
            if !self.me.wanted(&dir.join(&name), &label, &m, t.is_dir(), &rules) {
                continue;
            }
            let whole = t.is_dir() && bundle(&label);
            let seen = Seen::new(dir.clone(), name.clone(), &m, t.is_dir() && !whole);
            if seen.folder && !seen.away {
                let (dir, rules): (Arc<Path>, _) = (seen.path().into(), rules.clone());
                s.spawn(move |s| self.folder(s, dir, rules, depth + 1));
            }
            if self.me.kind_wanted(if seen.folder { Kind::Folder } else { kinds::kind_of(&label) }) {
                found.push(seen);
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

/// Not the version the walk sees: what stood in the way may be gone the next time, and the file still the same.
const AGAIN: &str = "-again";

/// The one path to a file or folder that is there, without links. Windows writes it in a form that no program shows and
/// few open ("\\?\C:\x", "\\?\UNC\server\x"): here it is as people know it.
fn real(p: &Path) -> Option<PathBuf> {
    let p = p.canonicalize().ok()?;
    let usual = p.to_str().and_then(|s| s.strip_prefix(r"\\?\")).map(|s| s.strip_prefix(r"UNC\").map_or(s.into(), |s| format!(r"\\{s}")));
    Some(usual.map_or(p, PathBuf::from))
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

impl FilesReader {
    pub fn new(cfg: Files, ix: Indexing, tools: Arc<Tools>) -> FilesReader {
        // the same folder twice, or one inside another, is walked once
        let mut roots: Vec<PathBuf> = cfg.folders.iter().filter(|f| !f.trim().is_empty()).map(|f| config::expand(f.trim())).map(|f| real(&f).unwrap_or(f)).collect();
        roots.sort();
        roots.dedup();
        let all = roots.clone();
        roots.retain(|r| !all.iter().any(|o| o != r && r.starts_with(o)));
        let left_out = roots.iter().map(|root| {
            let mut b = GitignoreBuilder::new(root);
            for s in &cfg.skip {
                // a pattern that cannot be read leaves nothing out
                let _ = b.add_line(None, &within(root, s));
            }
            Arc::new(Rules { up: None, here: b.build().unwrap_or_else(|_| Gitignore::empty()) })
        }).collect();
        let apps = if cfg.apps { apps::folders() } else { vec![] };
        FilesReader { cfg, ix, tools, roots, left_out, apps, no_pdf: AtomicBool::new(false) }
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
        let Some((root, rules)) = self.roots.iter().zip(&self.left_out).find(|(r, _)| path.starts_with(r)) else { return true };
        // what a .gitignore says holds for the folder it is in
        let at = if path.file_name().is_some_and(|n| n == ".gitignore") { path.parent().unwrap_or(path) } else { path };
        let secret = |p: &Path| p.components().any(|c| c.as_os_str().as_encoded_bytes().starts_with(b"."));
        (self.cfg.hidden || !at.strip_prefix(root).is_ok_and(secret)) && !rules.here.matched_path_or_any_parents(at, false).is_ignore()
    }

    fn rules_in(&self, dir: &Path, up: Arc<Rules>) -> Arc<Rules> {
        // people who keep their settings in git have a ".gitignore" that leaves out all of their home folder
        if !self.cfg.gitignore || dir == config::home() {
            return up;
        }
        let f = dir.join(".gitignore");
        if !f.is_file() {
            return up;
        }
        // read by this same path, or "a/b" in it would mean another folder
        let mut b = GitignoreBuilder::new(dir);
        b.add(f);
        match b.build() {
            Ok(here) if !here.is_empty() => Arc::new(Rules { up: Some(up), here }),
            _ => up,
        }
    }

    /// Whether what is in a folder can be made or fetched again, and so is left out.
    fn made(&self, dir: &Path) -> bool {
        self.cfg.gitignore && MADE.iter().any(|m| dir.join(m).symlink_metadata().is_ok())
    }

    fn wanted(&self, path: &Path, name: &str, m: &Metadata, folder: bool, rules: &Rules) -> bool {
        name != ".git" && (self.cfg.hidden || !hidden(name, m)) && !rules.out(path, folder)
    }

    fn kind_wanted(&self, k: Kind) -> bool {
        self.cfg.kinds.is_empty() || self.cfg.kinds.iter().any(|w| w == k.id())
    }

    /// Changes with the file, and with the settings that change what is read of it.
    fn version(&self, s: &Seen) -> String {
        let at = s.modified.unwrap_or(0);
        if s.folder {
            return format!("{at}");
        }
        if !self.read_whole(s) {
            return format!("{at}-{}-name", s.size);
        }
        let t = kinds::by_name(&s.name.to_string_lossy()).unwrap_or(kinds::UNKNOWN);
        let how = match t.form {
            Form::Picture => format!("-{}", self.ix.read_pictures as u8),
            Form::Pdf | Form::Docx | Form::Pptx | Form::Odt | Form::Odp | Form::Epub | Form::Iwork => format!("-{}{}{}", self.ix.read_pictures as u8, &self.ix.pages_as_pictures.get(..1).unwrap_or(""), self.ix.page_pictures),
            // one that could not be opened is tried again once there is a program for it
            Form::Video => format!("-{}{}{}", self.ix.read_pictures as u8, self.ix.video_pictures, if self.tools.ffmpeg.is_some() { "f" } else { "" }),
            _ => String::new(),
        };
        format!("{at}-{}-{}{how}", s.size, reader(t.form))
    }

    /// Whether what is in it is read too, or only its name.
    fn read_whole(&self, s: &Seen) -> bool {
        let form = kinds::by_name(&s.name.to_string_lossy()).map(|t| t.form);
        !s.folder && !s.away && form != Some(Form::Name) && (s.size <= self.cfg.most_mb << 20 || form.is_some_and(Form::only_tags))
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

    /// Reads one file and puts it together with what its folder says of it.
    fn full(&self, s: &Seen, uses: &Uses) -> (Found, Option<Read>) {
        let mut f = self.found(s, uses);
        if !self.read_whole(s) {
            return (f, None);
        }
        match read_file(&s.path(), &self.tools, &self.ix) {
            Ok(mut r) => {
                f.kind = r.kind.or(f.kind);
                f.mime = std::mem::take(&mut r.mime);
                f.author = std::mem::take(&mut r.author);
                f.people = std::mem::take(&mut r.people);
                f.created = r.created.or(f.created);
                f.extra.append(&mut r.extra);
                if r.warning == Some(Trouble::NoPdf.to_string()) {
                    f.version.push_str(AGAIN);
                }
                // people know the file's name; the document's own title is found too
                if !r.title.is_empty() {
                    titled(&mut r.parts, &r.title);
                }
                (f, Some(r))
            }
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
                Some(w) => out.warn(format!("{}: {w}", config::short(&f.ext))),
                None => {}
            }
            f.parts = r.parts;
        }
        out.put(f)
    }

    fn threads(&self) -> usize {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        match self.ix.speed.as_str() {
            "gentle" => 1,
            "fast" => cores,
            _ => cores.div_ceil(2),
        }
    }

    /// Paths that something said have changed: read again, or taken out when they are gone. Returns false when it
    /// cannot tell all that changed (a folder is gone, and with it files nobody named): then have `read` look over
    /// everything soon, which takes one look a file.
    pub fn touch(&self, paths: &[PathBuf], out: &mut dyn Sink) -> bool {
        if !self.cfg.on {
            return true;
        }
        no_downloads(false);
        // what is left out in each folder on the way; None: all of it
        let mut on_the_way: HashMap<PathBuf, Option<Arc<Rules>>> = HashMap::new();
        let (mut sure, mut programs) = (true, false);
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
            let Some((root, left_out)) = self.roots.iter().zip(&self.left_out).find(|(r, _)| p.starts_with(r)) else { continue };
            if p == *root {
                sure &= root.is_dir();
                continue;
            }
            // other files are left out now
            sure &= !(self.cfg.gitignore && p.file_name().is_some_and(|n| n == ".gitignore"));
            // rules from the root down, each part of the way
            let mut rules = on_the_way.entry(root.clone()).or_insert_with(|| Some(self.rules_in(root, left_out.clone()))).clone().unwrap_or_else(|| left_out.clone());
            let mut at = root.clone();
            let steps: Vec<_> = p.strip_prefix(root).map(|r| r.components().map(|c| c.as_os_str().to_owned()).collect()).unwrap_or_default();
            let (mut item, mut left_out) = (None, false);
            for (i, name) in steps.iter().enumerate() {
                let next = at.join(name);
                let Ok(m) = std::fs::symlink_metadata(&next) else { break };
                let label = name.to_string_lossy();
                if m.is_symlink() || !self.wanted(&next, &label, &m, m.is_dir(), &rules) {
                    left_out = true;
                    break;
                }
                let whole = m.is_dir() && bundle(&label);
                if i + 1 == steps.len() || whole {
                    item = Some((Seen::new(at.as_path().into(), name.clone(), &m, m.is_dir() && !whole), rules.clone()));
                    break;
                }
                let Some(here) = on_the_way.entry(next.clone()).or_insert_with(|| (!self.made(&next)).then(|| self.rules_in(&next, rules))) else {
                    left_out = true;
                    break;
                };
                (rules, at) = (here.clone(), next);
            }
            let Some((s, rules)) = item else {
                let ext = p.to_string_lossy();
                sure &= match out.version(&ext) {
                    // the version of a file says its size too, that of a folder does not
                    Some(v) => v.get(1..).is_some_and(|v| v.contains('-')),
                    // never handed in: not a folder with anything in it, unless folders are not
                    None => left_out || self.kind_wanted(Kind::Folder) || p.extension().is_some(),
                };
                out.gone(&ext);
                continue;
            };
            let folder = s.folder;
            let path = s.path();
            self.renew(&s, out);
            if folder && !self.made(&path) {
                // new here, or moved here with all that is in it
                let mut more = vec![];
                self.below(&path, rules, &mut more);
                for s in more {
                    if out.stop() {
                        return false;
                    }
                    self.renew(&s, out);
                }
            }
        }
        if programs && let Err(e) = apps::read(&self.apps, out) {
            out.warn(format!("The apps on this computer could not be looked up ({e})."));
        }
        sure
    }

    /// One thing, read when it is not as it was.
    fn renew(&self, s: &Seen, out: &mut dyn Sink) {
        let kind = if s.folder { Kind::Folder } else { kinds::kind_of(&s.name.to_string_lossy()) };
        if !self.kind_wanted(kind) {
            return;
        }
        let path = s.path();
        let ext = path.to_string_lossy().into_owned();
        if out.version(&ext).as_deref() == Some(&self.version(s)) {
            return out.same(&ext);
        }
        let uses: Uses = if s.folder { Uses::new() } else { [(path.clone(), used::one(&path))].into() };
        if let Err(e) = self.hand_in(self.full(s, &uses), out) {
            out.warn(format!("{}: it could not be kept ({e}).", config::short(&ext)));
        }
    }

    fn below(&self, dir: &Path, rules: Arc<Rules>, found: &mut Vec<Seen>) {
        let stop = AtomicBool::new(false);
        let (to, from) = sync_channel(64);
        std::thread::scope(|t| {
            t.spawn(|| {
                let w = Walk { me: self, to, stop: &stop };
                if let Ok(pool) = walkers(2) {
                    pool.scope(|s| w.folder(s, dir.into(), rules, 0));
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
    rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("crowl-walk-{i}")).start_handler(|_| no_downloads(false)).build()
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
        for r in &self.roots {
            if let Err(e) = std::fs::read_dir(r)
                && e.kind() == std::io::ErrorKind::PermissionDenied
            {
                let mac = cfg!(target_os = "macos");
                return Access::Needs {
                    what: format!("Access to {}", config::short(&r.to_string_lossy())),
                    how: if mac { "Open System Settings, then Privacy & Security, then Files and Folders. Find Crowl in the list and switch on the folder. Then come back here.".into() } else { "Your account may not open this folder. Change who may read it, or take it out of the list of folders.".into() },
                    settings: mac.then(|| "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders".into()),
                };
            }
        }
        Access::Ready
    }

    fn watch(&self) -> Vec<PathBuf> {
        if !self.cfg.on {
            return vec![];
        }
        self.roots.iter().chain(&self.apps).filter(|p| p.is_dir()).cloned().collect()
    }

    fn read(&self, _how: &AppSource, out: &mut dyn Sink) -> Res<Done> {
        if !self.cfg.on {
            return Ok(Done::Part);
        }
        let began = crowl_core::now();
        self.no_pdf.store(false, Ordering::Relaxed);
        let last: Millis = out.cursor().parse().unwrap_or(0);
        let mut whole = true;
        if self.cfg.apps {
            apps::read(&self.apps, out)?;
        }
        let mut roots = vec![];
        for r in &self.roots {
            match std::fs::read_dir(r) {
                Ok(_) => roots.push(r.clone()),
                // a disk that is not plugged in, a folder that may not be read: what is known of it stays
                Err(_) => {
                    whole = false;
                    out.warn(format!("The folder {} cannot be opened now. What was found in it before is kept.", config::short(&r.to_string_lossy())));
                }
            }
        }
        let stop = AtomicBool::new(false);
        let (mut same, mut listed, mut done) = (0u64, 0u64, 0u64);
        let (to, from) = sync_channel::<Step>(64);
        std::thread::scope(|t| -> Res {
            let mut asked = Some(t.spawn(|| used::all(&roots)));
            t.spawn(|| {
                let w = Walk { me: self, to, stop: &stop };
                // waiting for the disk, not work: more of them than cores helps little, all cores is much
                let n = if self.ix.speed == "gentle" { 2 } else { self.threads().clamp(2, 8) };
                if let Ok(pool) = walkers(n) {
                    let w = &w;
                    pool.scope(|s| {
                        for (r, rules) in self.roots.iter().zip(&self.left_out).filter(|(r, _)| roots.contains(r)) {
                            let (dir, rules): (Arc<Path>, _) = (r.as_path().into(), rules.clone());
                            s.spawn(move |s| w.folder(s, dir, rules, 0));
                        }
                    });
                }
            });
            let (mut uses, mut from, mut more) = (Uses::new(), from.into_iter(), true);
            while more {
                let mut new = vec![];
                more = loop {
                    let Some(step) = from.next() else { break false };
                    match step {
                        Step::Found(v) => {
                            for s in v {
                                let ext = s.path().to_string_lossy().into_owned();
                                if out.version(&ext).as_deref() == Some(&self.version(&s)) {
                                    out.same(&ext);
                                    same += 1;
                                } else {
                                    new.push(s);
                                    listed += 1;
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
                self.read_these(new, &uses, &stop, (same + done, same + listed), out)?;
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
    /// what people look for is to come soon. `so_far`: how many are done, and how many there are.
    fn read_these(&self, mut new: Vec<Seen>, uses: &Uses, stop: &AtomicBool, so_far: (u64, u64), out: &mut dyn Sink) -> Res {
        new.sort_by_cached_key(|s| (self.turn(s), Reverse(s.modified)));
        let (mut done, all) = so_far;
        let next = Mutex::new(new.into_iter());
        let (to, from) = sync_channel(32);
        let mut failed = None;
        std::thread::scope(|t| {
            for i in 0..self.threads() {
                let (to, next) = (to.clone(), &next);
                let work = move || {
                    no_downloads(false);
                    step_back(&self.ix.speed);
                    while !stop.load(Ordering::Relaxed) {
                        let some = {
                            let mut next = next.lock();
                            // of what is found by name only there is much, and each takes no time: many at once
                            let quick = next.as_slice().iter().take(BATCH).take_while(|s| self.turn(s) == 0).count();
                            next.by_ref().take(quick.max(1)).collect::<Vec<_>>()
                        };
                        if some.is_empty() || to.send(some.iter().map(|s| self.full(s, uses)).collect::<Vec<_>>()).is_err() {
                            break;
                        }
                    }
                };
                let _ = std::thread::Builder::new().name(format!("crowl-read-{i}")).spawn_scoped(t, work);
            }
            drop(to);
            loop {
                // look up now and then, also while a long document is read
                match from.recv_timeout(Duration::from_millis(200)) {
                    Ok(some) => {
                        for f in some {
                            if failed.is_some() || stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Err(e) = self.hand_in(f, out) {
                                failed = Some(e);
                                stop.store(true, Ordering::Relaxed);
                            }
                            done += 1;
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
            }
        });
        failed.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowl_core::source::Tray;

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
        let dir = tempfile::Builder::new().prefix("crowl").tempdir().unwrap();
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
