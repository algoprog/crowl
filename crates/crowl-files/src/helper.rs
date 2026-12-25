//! Reading apart from the app: the same program started once more, which reads one document after another and
//! hands back what is in them. A file that crashes it, takes all the memory or never ends costs that file only.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crowl_core::config::Indexing;
use crowl_core::{Kind, Media, Millis, Part};
use image::RgbImage;
use parking_lot::{Condvar, Mutex};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Res;
use crate::read::{Ctx, Read, Src, Trouble};
use crate::tools::{Limits, Tools};

/// The argument that makes this program a helper.
pub(crate) const ASKED: &str = "--crowl-reads-files";

/// A helper with nothing to do ends itself after this long.
const IDLE: Duration = Duration::from_secs(60);

/// The pace of what somebody waits for. What is read for the index goes at the speed set for it.
pub(crate) const NOW: &str = "now";

#[derive(Serialize, Deserialize)]
struct Ask {
    name: String,
    mime: String,
    path: Option<String>,
    /// The bytes of the file at that path come along.
    held: bool,
    ix: Indexing,
    limits: Limits,
    pdfium: Option<PathBuf>,
    depth: u32,
    /// A picture, opened: the most pixels on its long side.
    picture: Option<u32>,
    /// A page as a picture: its number, and the most pixels.
    page: Option<(u32, u32)>,
    /// Where words stand on a page: its number, and the words.
    marks: Option<(u32, Vec<String>)>,
}

#[derive(Serialize, Deserialize, Default)]
struct Told {
    kind: Option<Kind>,
    mime: String,
    title: String,
    author: String,
    people: Vec<String>,
    created: Option<Millis>,
    parts: Vec<Piece>,
    extra: Map<String, Value>,
    keep: Vec<(String, usize)>,
    warning: Option<String>,
    scans: Vec<u32>,
    size: Option<(u32, u32)>,
    marks: Option<(Vec<[f32; 4]>, bool)>,
    failed: Option<String>,
    /// The helper may not open the file.
    refused: bool,
}

#[derive(Serialize, Deserialize)]
enum Piece {
    Text(String, String),
    Picture(Media, String, String, bool),
}

/// One message: a length and JSON, a length and bytes.
fn send(w: &mut impl Write, head: &impl Serialize, body: &[&[u8]]) -> Res {
    let h = serde_json::to_vec(head)?;
    w.write_all(&(h.len() as u32).to_le_bytes())?;
    w.write_all(&h)?;
    w.write_all(&(body.iter().map(|b| b.len()).sum::<usize>() as u64).to_le_bytes())?;
    for b in body {
        w.write_all(b)?;
    }
    Ok(w.flush()?)
}

fn receive<T: DeserializeOwned>(r: &mut impl std::io::Read) -> Res<(T, Vec<u8>)> {
    let mut n = [0; 4];
    r.read_exact(&mut n)?;
    let mut h = vec![];
    r.take(u32::from_le_bytes(n) as u64).read_to_end(&mut h)?;
    let mut n = [0; 8];
    r.read_exact(&mut n)?;
    let n = u64::from_le_bytes(n);
    if n > 2 << 30 {
        bail!("too much");
    }
    let mut b = Vec::with_capacity(n.min(16 << 20) as usize);
    r.take(n).read_to_end(&mut b)?;
    if b.len() as u64 != n {
        bail!("cut short");
    }
    Ok((serde_json::from_slice(&h)?, b))
}

struct Worker {
    child: Child,
    to: BufWriter<ChildStdin>,
    from: Receiver<(Told, Vec<u8>)>,
    /// What it works at. One that has stepped back for other programs cannot hurry again.
    pace: String,
    used: u32,
    since: Instant,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(pace: &str, tools: &Tools) -> Res<Worker> {
        let [program, args @ ..] = tools.helper.as_deref().context("no helper is set")? else { bail!("no helper is set") };
        let mut c = Command::new(program);
        c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // no black window
            c.creation_flags(0x0800_0000);
        }
        let mut child = c.spawn()?;
        let to = BufWriter::new(child.stdin.take().context("no way in")?);
        let mut out = BufReader::with_capacity(256 << 10, child.stdout.take().context("no way out")?);
        let (tell, from) = sync_channel(1);
        std::thread::Builder::new().name("crowl-reads".into()).spawn(move || {
            while let Ok(m) = receive::<Told>(&mut out) {
                if tell.send(m).is_err() {
                    break;
                }
            }
        })?;
        Ok(Worker { child, to, from, pace: pace.into(), used: 0, since: Instant::now() })
    }
}

/// Pictures somebody waits for are opened by no more helpers than this at once: a wall of them asks for all at the
/// same moment.
const SHOWING: u32 = 4;

/// Helpers waiting for work. There are as many as files are read at once, and a few for what somebody waits for.
#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<Vec<Worker>>,
    showing: Mutex<u32>,
    shown: Condvar,
}

impl Pool {
    /// The one of this pace that worked last.
    fn waiting(&self, pace: &str) -> Option<Worker> {
        let mut all = self.idle.lock();
        // those that waited long may be ending themselves just now
        let late: Vec<Worker> = all.extract_if(.., |w| w.since.elapsed() > IDLE / 2).collect();
        let one = all.iter().rposition(|w| w.pace == pace).map(|i| all.remove(i));
        drop(all);
        drop(late);
        one
    }

    /// Waits for a turn to have a picture made, and holds it until what is given back is dropped.
    fn turn(&self) -> impl Drop + '_ {
        struct Turn<'a>(&'a Pool);
        impl Drop for Turn<'_> {
            fn drop(&mut self) {
                *self.0.showing.lock() -= 1;
                self.0.shown.notify_one();
            }
        }
        let mut n = self.showing.lock();
        while *n >= SHOWING {
            self.shown.wait(&mut n);
        }
        *n += 1;
        Turn(self)
    }

    fn ask(&self, ask: &Ask, body: &[u8], tools: &Tools) -> Res<(Told, Vec<u8>)> {
        for again in [false, true] {
            let old = if again { None } else { self.waiting(&ask.ix.speed) };
            let fresh = old.is_none();
            let mut w = match old {
                Some(w) => w,
                None => Worker::start(&ask.ix.speed, tools)?,
            };
            let wait = tools.patience() + Duration::from_secs(5);
            let told = std::thread::scope(|s| {
                let Worker { to, from, child, .. } = &mut w;
                // more than fits in the pipe is handed over beside, or one that never reads would hold us up
                if body.len() < 32 << 10 {
                    send(to, ask, &[body]).map_err(|_| RecvTimeoutError::Disconnected)?;
                } else {
                    s.spawn(|| send(to, ask, &[body]));
                }
                let told = from.recv_timeout(wait);
                if told.is_err() {
                    let _ = child.kill();
                }
                told
            });
            match told {
                Ok(t) => {
                    (w.used, w.since) = (w.used + 1, Instant::now());
                    // a new one now and then, so that what libraries forget to give back does not add up
                    if w.used < 2000 {
                        self.idle.lock().push(w);
                    }
                    return Ok(t);
                }
                Err(RecvTimeoutError::Timeout) => bail!(Trouble::Slow),
                Err(RecvTimeoutError::Disconnected) if fresh => bail!(Trouble::Crashed),
                Err(RecvTimeoutError::Disconnected) => {}
            }
        }
        bail!(Trouble::Crashed)
    }

    fn about(src: &Src, name: &str, mime: &str, tools: &Tools, ix: &Indexing, depth: u32) -> Ask {
        let path = src.path().and_then(Path::to_str).map(String::from);
        Ask { name: name.into(), mime: mime.into(), path, held: false, ix: ix.clone(), limits: tools.limits.clone(), pdfium: tools.pdfium.clone(), depth, picture: None, page: None, marks: None }
    }

    /// Asks about a file. The helper opens it itself, unless it is only in memory or the system does not let it: what
    /// the user allowed the app may not hold for a process that has given up its rights.
    fn ask_of(&self, src: &Src, mut ask: Ask, tools: &Tools) -> Res<(Told, Vec<u8>)> {
        if ask.path.is_some() {
            let told = self.ask(&ask, &[], tools)?;
            if !told.0.refused {
                return Ok(told);
            }
            ask.held = true;
        }
        self.ask(&ask, &src.all(1 << 30)?, tools)
    }

    pub fn read(&self, src: &Src, name: &str, mime: &str, tools: &Tools, ix: &Indexing, depth: u32) -> Read {
        match self.ask_of(src, Pool::about(src, name, mime, tools, ix, depth), tools) {
            Ok((t, body)) => t.into_read(body),
            Err(e) => Read { warning: Some(e.downcast_ref::<Trouble>().unwrap_or(&Trouble::Crashed).to_string()), ..Default::default() },
        }
    }

    /// The same for something of a file, at a pace of its own.
    fn part(src: &Src, name: &str, pace: &str, tools: &Tools) -> Ask {
        Pool::about(src, name, "", tools, &Indexing { speed: pace.into(), ..Default::default() }, 0)
    }

    /// What the helper draws or opens, as pixels.
    fn drawn(&self, src: &Src, ask: Ask, tools: &Tools) -> Res<RgbImage> {
        let _turn = (ask.ix.speed == NOW).then(|| self.turn());
        let (t, body) = self.ask_of(src, ask, tools)?;
        match (t.size, t.failed) {
            (Some((w, h)), None) => RgbImage::from_raw(w, h, body).context("no picture"),
            (_, why) => bail!("{}", why.unwrap_or_else(|| "no picture".into())),
        }
    }

    pub fn page(&self, src: &Src, n: u32, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
        self.drawn(src, Ask { page: Some((n, most)), ..Pool::part(src, "a.pdf", pace, tools) }, tools)
    }

    pub fn picture(&self, src: &Src, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
        self.drawn(src, Ask { picture: Some(most), ..Pool::part(src, "", pace, tools) }, tools)
    }

    pub fn marks(&self, src: &Src, n: u32, words: &[String], tools: &Tools) -> Res<(Vec<[f32; 4]>, bool)> {
        let (t, _) = self.ask_of(src, Ask { marks: Some((n, words.to_vec())), ..Pool::part(src, "a.pdf", NOW, tools) }, tools)?;
        match (t.marks, t.failed) {
            (Some(m), None) => Ok(m),
            (_, why) => bail!("{}", why.unwrap_or_else(|| "the page could not be read".into())),
        }
    }
}

impl Told {
    fn from_read(r: Read) -> (Told, Vec<Vec<u8>>) {
        let keep = r.keep.iter().map(|(n, b)| (n.clone(), b.len())).collect();
        let parts = r
            .parts
            .into_iter()
            .map(|p| match p {
                Part::Text { text, place } => Piece::Text(text, place),
                Part::Picture { media, place, words, page } => Piece::Picture(media, place, words, page),
            })
            .collect();
        let t = Told { kind: r.kind, mime: r.mime, title: r.title, author: r.author, people: r.people, created: r.created, parts, extra: r.extra, keep, warning: r.warning, scans: r.scans, ..Default::default() };
        (t, r.keep.into_iter().map(|k| k.1).collect())
    }

    fn into_read(self, body: Vec<u8>) -> Read {
        let mut at = 0;
        let keep = self
            .keep
            .into_iter()
            .filter_map(|(name, n)| {
                let b = body.get(at..at + n)?.to_vec();
                at += n;
                Some((name, b))
            })
            .collect();
        let parts = self
            .parts
            .into_iter()
            .map(|p| match p {
                Piece::Text(text, place) => Part::Text { text, place },
                Piece::Picture(media, place, words, page) => Part::Picture { media, place, words, page },
            })
            .collect();
        Read { kind: self.kind, mime: self.mime, title: self.title, author: self.author, people: self.people, created: self.created, parts, extra: self.extra, keep, warning: self.warning, scans: self.scans }
    }
}

// ---- in the helper

/// When the helper last had something to do, in milliseconds since it began.
static BUSY: AtomicU64 = AtomicU64::new(0);
/// The most memory it may use, in bytes. 0: not told yet.
static MOST: AtomicU64 = AtomicU64::new(0);

/// To be called first in `main` of a program that is its own helper: when it was started as one, it reads files
/// until there are no more, and does not come back.
pub fn serve_if_asked() {
    if std::env::args_os().nth(1).is_none_or(|a| a != ASKED) {
        return;
    }
    // what is in a file does not belong in a log
    std::panic::set_hook(Box::new(|_| {}));
    crate::shut_in();
    no_downloads(true);
    let start = Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let most = MOST.load(Ordering::Relaxed);
            if most > 0 && memory() > most {
                std::process::exit(3);
            }
            let busy = BUSY.load(Ordering::Relaxed);
            if busy > 0 && start.elapsed().as_millis() as u64 > busy + IDLE.as_millis() as u64 {
                std::process::exit(0);
            }
        }
    });
    let (mut from, mut to) = (BufReader::new(std::io::stdin().lock()), BufWriter::with_capacity(256 << 10, std::io::stdout().lock()));
    let mut gentle = false;
    let quit = loop {
        BUSY.store(start.elapsed().as_millis() as u64 + 1, Ordering::Relaxed);
        let Ok((ask, body)) = receive::<Ask>(&mut from) else { break 0 };
        // busy: no end by itself while a file is read
        BUSY.store(0, Ordering::Relaxed);
        MOST.store(ask.limits.memory_mb << 20, Ordering::Relaxed);
        if !gentle && !["fast", NOW].contains(&&*ask.ix.speed) {
            gentle = true;
            step_back(ask.ix.speed == "gentle");
        }
        let (told, bodies) = answer(&ask, &body);
        let bodies: Vec<&[u8]> = bodies.iter().map(|b| &b[..]).collect();
        if send(&mut to, &told, &bodies).is_err() {
            break 1;
        }
    };
    std::process::exit(quit);
}

fn answer(ask: &Ask, body: &[u8]) -> (Told, Vec<Vec<u8>>) {
    let tools = Tools { pdfium: ask.pdfium.clone(), limits: ask.limits.clone(), ..Default::default() };
    let src = match &ask.path {
        Some(p) if ask.held => Src::Held(p.into(), body),
        Some(p) => match File::open(p).and_then(|f| f.metadata()) {
            Ok(m) => Src::Path(p.into(), m.len()),
            Err(_) => return (Told { refused: true, ..Default::default() }, vec![]),
        },
        None => Src::Bytes(body),
    };
    let picture = match (ask.page, ask.picture) {
        (Some((n, most)), _) => Some(crate::pdf::draw(&src, n, most, &tools)),
        (_, Some(most)) => Some(crate::picture::open_here(&src, most)),
        _ => None,
    };
    if let Some(p) = picture {
        return match p {
            Ok(i) => (Told { size: Some(i.dimensions()), ..Default::default() }, vec![i.into_raw()]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    if let Some((n, words)) = &ask.marks {
        return match crate::pdf::find(&src, *n, words, &tools) {
            Ok(m) => (Told { marks: Some(m), ..Default::default() }, vec![]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    let head = src.head(8192).unwrap_or_default();
    let t = crate::kinds::settle(&ask.name, &ask.mime, &head);
    let cx = Ctx { name: &ask.name, ix: &ask.ix, tools: &tools, until: Instant::now() + tools.patience(), depth: ask.depth };
    Told::from_read(crate::read::inside(&src, t, &head, &cx))
}

/// The most memory this process has had, in bytes.
fn memory() -> u64 {
    #[cfg(unix)]
    {
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) } != 0 {
            return 0;
        }
        u.ru_maxrss as u64 * if cfg!(target_os = "macos") { 1 } else { 1024 }
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        let n = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe { K32GetProcessMemoryInfo(windows::Win32::System::Threading::GetCurrentProcess(), &mut c, n) };
        if ok.as_bool() { c.PeakPagefileUsage as u64 } else { 0 }
    }
}

/// Lets the person's own programs go first.
fn step_back(far: bool) {
    #[cfg(unix)]
    unsafe {
        #[cfg(target_os = "macos")]
        if far {
            // 4: a whole process. It then also uses the slow, cool cores.
            libc::setpriority(4, 0, libc::PRIO_DARWIN_BG);
            return;
        }
        libc::setpriority(libc::PRIO_PROCESS as _, 0, if far { 15 } else { 5 });
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::*;
        let _ = SetPriorityClass(GetCurrentProcess(), if far { IDLE_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS });
    }
}

/// From now on, opening a file that is only in the cloud fails instead of fetching it: for this thread, or for
/// the whole process.
pub(crate) fn no_downloads(process: bool) {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
        }
        // from <sys/resource.h>: files without data, scope, off
        unsafe { setiopolicy_np(3, if process { 0 } else { 1 }, 1) };
    }
    let _ = process;
}
