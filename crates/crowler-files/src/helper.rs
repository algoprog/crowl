//! Reading apart from the app: the same program started once more, which reads one document after another and
//! hands back what is in them. A file that crashes it, takes all the memory or never ends costs that file only.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crowler_core::config::Indexing;
use crowler_core::{Kind, Media, Millis, Part};
use image::RgbImage;
use parking_lot::{Condvar, Mutex};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Res;
use crate::picture::{Line, Of, Seen};
use crate::read::{Ctx, Read, Src, Trouble};
use crate::tools::{Limits, Tools};
use crate::video::Film;

/// The argument that makes this program a helper.
pub(crate) const ASKED: &str = "--crowler-reads-files";
/// The one after it, of a helper that gives up nothing of what it may do.
const OPEN: &str = "open";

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
    /// The words in a picture of this size, which comes along, and the folder of the reader for them.
    words: Option<(u32, u32)>,
    letters: Option<PathBuf>,
    /// The key moments of a film: how many at most.
    film: Option<usize>,
    /// What a film shows at a time, in milliseconds, and the most pixels.
    frame: Option<(u32, u32)>,
    /// Not the picture is wanted but the words in it: in these parts of it, or in all of it.
    said: Option<Vec<[f32; 4]>>,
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
    scans: Vec<(u32, Vec<[f32; 4]>)>,
    size: Option<(u32, u32)>,
    marks: Option<(Vec<[f32; 4]>, bool)>,
    words: Option<Vec<Line>>,
    said: Option<Vec<Seen>>,
    film: Option<Film>,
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
    child: Arc<Mutex<Child>>,
    to: BufWriter<ChildStdin>,
    from: Receiver<(Told, Vec<u8>)>,
    /// What it works at. One that has stepped back for other programs cannot hurry again.
    pace: String,
    open: bool,
    used: u32,
    since: Instant,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let mut c = self.child.lock();
        let _ = c.kill();
        let _ = c.wait();
    }
}

impl Worker {
    fn start(pace: &str, open: bool, tools: &Tools) -> Res<Worker> {
        let [program, args @ ..] = tools.helper.as_deref().context("no helper is set")? else { bail!("no helper is set") };
        let mut c = Command::new(program);
        c.args(args).args(open.then_some(OPEN)).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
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
        let child = Arc::new(Mutex::new(child));
        let own = child.clone();
        std::thread::Builder::new().name("crowler-reads".into()).spawn(move || {
            while let Ok(m) = receive::<Told>(&mut out) {
                if tell.send(m).is_err() {
                    return;
                }
            }
            // it ended by itself, or says what nobody understands: of no use any more. The system keeps it in its list
            // until somebody asks how it ended
            drop(tell);
            let mut c = own.lock();
            let _ = c.kill();
            let _ = c.wait();
        })?;
        Ok(Worker { child, to, from, pace: pace.into(), open, used: 0, since: Instant::now() })
    }
}

/// Pictures somebody waits for are opened by no more helpers than this at once: a wall of them asks for all at the
/// same moment.
const SHOWING: u32 = 4;

/// No more than so many do something at the same time. The others wait for their turn.
#[derive(Default)]
struct Turns {
    taken: Mutex<u32>,
    free: Condvar,
}

/// One of them, until it is dropped.
struct Turn<'a>(&'a Turns);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        *self.0.taken.lock() -= 1;
        self.0.free.notify_all();
    }
}

impl Turns {
    /// Waits for a turn. How many there are is asked each time one is free.
    fn take(&self, most: impl Fn() -> u32) -> Turn<'_> {
        let mut n = self.taken.lock();
        while *n >= most().max(1) {
            self.free.wait(&mut n);
        }
        *n += 1;
        Turn(self)
    }
}

/// Helpers waiting for work. There are as many as files are read at once, and a few for what somebody waits for.
#[derive(Default)]
pub(crate) struct Pool {
    idle: Mutex<Vec<Worker>>,
    showing: Turns,
    /// Those that read the words in pictures for the index, of all files together.
    reading: Turns,
    /// The words of a picture were read since the app started.
    reads: AtomicBool,
}

/// The first picture that a program has read on a new macOS (27) can take minutes: the system gets its models ready for
/// it. Ended before that, a helper would leave the next one to begin all over.
const FIRST: Duration = Duration::from_secs(5 * 60);

impl Pool {
    /// The one of this pace that worked last.
    fn waiting(&self, pace: &str, open: bool) -> Option<Worker> {
        let mut all = self.idle.lock();
        // those that waited long may be ending themselves just now
        let late: Vec<Worker> = all.extract_if(.., |w| w.since.elapsed() > IDLE / 2).collect();
        let one = all.iter().rposition(|w| w.pace == pace && w.open == open).map(|i| all.remove(i));
        drop(all);
        drop(late);
        one
    }

    fn ask(&self, ask: &Ask, body: &[u8], tools: &Tools) -> Res<(Told, Vec<u8>)> {
        self.ask_one(false, ask, body, tools)
    }

    fn ask_one(&self, open: bool, ask: &Ask, body: &[u8], tools: &Tools) -> Res<(Told, Vec<u8>)> {
        for again in [false, true] {
            let old = if again { None } else { self.waiting(&ask.ix.speed, open) };
            let fresh = old.is_none();
            let mut w = match old {
                Some(w) => w,
                None => Worker::start(&ask.ix.speed, open, tools)?,
            };
            let first = cfg!(target_os = "macos") && (ask.said.is_some() || ask.words.is_some()) && !self.reads.load(Ordering::Relaxed);
            let wait = if first { tools.patience().max(FIRST) } else { tools.patience() + Duration::from_secs(5) };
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
                    let _ = child.lock().kill();
                }
                told
            });
            match told {
                Ok(t) => {
                    if t.0.said.is_some() || t.0.words.is_some() {
                        self.reads.store(true, Ordering::Relaxed);
                    }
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
        Ask { name: name.into(), mime: mime.into(), path, held: false, ix: ix.clone(), limits: tools.limits.clone(), pdfium: tools.pdfium.clone(), depth, picture: None, page: None, marks: None, words: None, letters: None, film: None, frame: None, said: None }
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

    /// Asks about a film or a sound, which may be too large to hand over: one that may not be opened by a helper that
    /// has given up its rights is opened by one that has not.
    fn ask_of_film(&self, src: &Src, ask: Ask, tools: &Tools) -> Res<(Told, Vec<u8>)> {
        if ask.path.is_none() {
            return self.ask_of(src, ask, tools);
        }
        let told = self.ask(&ask, &[], tools)?;
        if told.0.refused { self.ask_one(true, &ask, &[], tools) } else { Ok(told) }
    }

    pub fn read(&self, src: &Src, name: &str, mime: &str, tools: &Tools, ix: &Indexing, depth: u32) -> Read {
        let ask = Pool::about(src, name, mime, tools, ix, depth);
        let film = crate::kinds::by_name(name).is_some_and(|t| t.form.only_tags());
        match if film { self.ask_of_film(src, ask, tools) } else { self.ask_of(src, ask, tools) } {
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
        let _turn = (ask.ix.speed == NOW).then(|| self.showing.take(|| SHOWING));
        let (t, body) = if ask.frame.is_some() { self.ask_of_film(src, ask, tools)? } else { self.ask_of(src, ask, tools)? };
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

    pub fn frame(&self, src: &Src, at: u32, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
        self.drawn(src, Ask { frame: Some((at, most)), ..Pool::part(src, "", pace, tools) }, tools)
    }

    pub fn film(&self, src: &Src, most: usize, pace: &str, tools: &Tools) -> Res<Film> {
        let (t, _) = self.ask_of_film(src, Ask { film: Some(most), ..Pool::part(src, "", pace, tools) }, tools)?;
        match (t.film, t.failed) {
            (Some(f), None) => Ok(f),
            (_, why) => bail!("{}", why.unwrap_or_else(|| "the film could not be opened".into())),
        }
    }

    /// To be asked for the words in a picture, in its turn.
    fn to_read(&self, src: &Src, pace: &str, tools: &Tools) -> (Ask, Option<Turn<'_>>) {
        // (the first one alone, while the system may still get ready for it)
        let first = || cfg!(target_os = "macos") && !self.reads.load(Ordering::Relaxed);
        let turn = (pace != NOW).then(|| self.reading.take(|| if first() { 1 } else { tools.pictures_at_once(pace) }));
        let mut ask = Ask { letters: tools.letters.clone(), ..Pool::part(src, "", pace, tools) };
        if pace != NOW {
            // several pictures at once by one thread each are read sooner than one after the other by several
            ask.limits.threads = 1;
        }
        (ask, turn)
    }

    /// What is said in a picture, or in these parts of it.
    pub fn said(&self, src: &Src, of: Of, parts: &[[f32; 4]], pace: &str, tools: &Tools) -> Res<Vec<Seen>> {
        let (ask, _turn) = self.to_read(src, pace, tools);
        let ask = Ask { said: Some(parts.to_vec()), ..ask };
        let (t, _) = match of {
            Of::Picture => self.ask_of(src, Ask { picture: Some(crate::picture::FINE), ..ask }, tools)?,
            Of::Page(n) => self.ask_of(src, Ask { page: Some((n, crate::picture::FINE)), ..ask }, tools)?,
            Of::Moment(at, most) => self.ask_of_film(src, Ask { frame: Some((at, most)), ..ask }, tools)?,
        };
        match (t.said, t.failed) {
            (Some(s), None) => Ok(s),
            (_, why) => bail!("{}", why.unwrap_or_else(|| "the picture could not be read".into())),
        }
    }

    pub fn words(&self, img: &RgbImage, pace: &str, tools: &Tools) -> Res<Vec<Line>> {
        let (ask, _turn) = self.to_read(&Src::Bytes(&[]), pace, tools);
        let (t, _) = self.ask(&Ask { words: Some(img.dimensions()), ..ask }, img.as_raw(), tools)?;
        match (t.words, t.failed) {
            (Some(w), None) => Ok(w),
            (_, why) => bail!("{}", why.unwrap_or_else(|| "the picture could not be read".into())),
        }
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
        Read { kind: self.kind, mime: self.mime, title: self.title, author: self.author, people: self.people, created: self.created, parts, extra: self.extra, keep, warning: self.warning, scans: self.scans, more: None, unread: false }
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
    if std::env::args_os().nth(2).is_none_or(|a| a != OPEN) {
        crate::shut_in();
    }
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
    let tools = Tools { pdfium: ask.pdfium.clone(), letters: ask.letters.clone(), limits: ask.limits.clone(), ..Default::default() };
    if let Some((w, h)) = ask.words {
        return match crate::picture::from_raw(w, h, body.to_vec()).and_then(|i| crate::picture::words_here(&i, &tools)) {
            Ok(l) => (Told { words: Some(l), ..Default::default() }, vec![]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    let src = match &ask.path {
        Some(p) if ask.held => Src::Held(p.into(), body),
        Some(p) => match File::open(p).and_then(|f| f.metadata()) {
            Ok(m) => Src::Path(p.into(), m.len()),
            Err(_) => return (Told { refused: true, ..Default::default() }, vec![]),
        },
        None => Src::Bytes(body),
    };
    let film = |src: &Src| src.path().map(Path::to_path_buf).context("no film");
    if let Some(most) = ask.film {
        return match film(&src).and_then(|p| crate::video::film_here(&p, most, crate::video::enough(&tools))) {
            Ok(f) => (Told { film: Some(f), ..Default::default() }, vec![]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    let picture = match (ask.page, ask.picture, ask.frame) {
        (Some((n, most)), _, _) => Some(crate::pages::draw(&src, n, most, &tools)),
        (_, Some(most), _) => Some(crate::picture::open_here(&src, most)),
        (_, _, Some((at, most))) => Some(film(&src).and_then(|p| crate::video::frame_here(&p, at, most))),
        _ => None,
    };
    if let (Some(p), Some(parts)) = (&picture, &ask.said) {
        return match p.as_ref().map_err(|e| anyhow::anyhow!("{e}")).and_then(|i| crate::picture::said_here(i, parts, &tools)) {
            Ok(s) => (Told { said: Some(s), ..Default::default() }, vec![]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    if let Some(p) = picture {
        return match p {
            Ok(i) => (Told { size: Some(i.dimensions()), ..Default::default() }, vec![i.into_raw()]),
            Err(e) => (Told { failed: Some(e.to_string()), ..Default::default() }, vec![]),
        };
    }
    if let Some((n, words)) = &ask.marks {
        return match crate::pages::find(&src, *n, words, &tools) {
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
