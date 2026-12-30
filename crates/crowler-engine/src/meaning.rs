//! The model that turns text and pictures into vectors.
//!
//! On this computer it runs in a process of its own: a fault in it, or a picture that upsets it, never takes the
//! search down, and when it rests all its memory is given back. Questions have a lane of their own there, so that
//! typing is answered at once while a large folder is being read; what only learning needs is there only while there
//! is something to learn. Or a server does it (`meaning.with`: "api").

use std::collections::HashMap;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, channel, sync_channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine as _;
use crowler_core::config;
use crowler_core::{now, said};
use crowler_embed::{Detail, Embedder, Options, Weights};
use image::RgbImage;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::frames;

/// The argument that makes this program the worker.
pub const ASKED: &str = "--crowler-meaning";
/// Goes up when passages are put to the model in another way, so that all vectors are made again.
const MAKING: &str = "1";
/// How long what learns, and what looks at pictures, stays in memory without anything to do.
const SOON: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub model: PathBuf,
    pub vision: Option<PathBuf>,
    pub gpu: bool,
}

#[derive(Serialize, Deserialize)]
enum What {
    Question(String),
    Texts(Vec<String>),
    Picture { before: String, after: String, width: u32, height: u32, squares: u32 },
}
#[derive(Serialize, Deserialize)]
struct Ask {
    id: u64,
    what: What,
}
#[derive(Default, Serialize, Deserialize)]
struct Told {
    id: u64,
    dims: usize,
    /// Which of the texts could not be done.
    bad: Vec<usize>,
    error: Option<String>,
}

// ---- in the worker

/// Ends the worker at once. The usual way out clears up after the graphics card first, while threads still have the model
/// in use, and that crashes. The system takes all the memory back anyway.
pub fn end(code: i32) -> ! {
    unsafe { libc::_exit(code) }
}

/// Reads what is asked from standard input until it ends.
pub fn work() -> Result<()> {
    let mut input = BufReader::new(std::io::stdin().lock());
    let out = Arc::new(Mutex::new(BufWriter::new(std::io::stdout())));
    let (start, _): (Start, _) = frames::read(&mut input)?;
    let mut o = Options::new(&start.model);
    (o.vision, o.gpu, o.pass_texts) = (start.vision, start.gpu, 32);
    let loaded = Weights::load(o.clone()).and_then(|w| Ok((w.dims(), w.embedder_with(&o.clone().for_queries(), false)?, w)));
    let (dims, mut quick, weights) = match loaded {
        Ok(x) => x,
        Err(e) => {
            frames::write(&mut *out.lock(), &Told { error: Some(said(&e)), ..Default::default() }, &[])?;
            return Ok(());
        }
    };
    // the first pass sets the graphics card up; better now than at the first question
    quick.text("Query: ")?;
    frames::write(&mut *out.lock(), &Told { dims, ..Default::default() }, &[])?;

    let answer = {
        let out = out.clone();
        move |id: u64, got: Result<(Vec<f32>, Vec<usize>)>| {
            let r = match got {
                Ok((v, bad)) => frames::write(&mut *out.lock(), &Told { id, dims, bad, error: None }, &frames::bytes(&v)),
                Err(e) => frames::write(&mut *out.lock(), &Told { id, error: Some(said(&e)), ..Default::default() }, &[]),
            };
            // nobody listens any more
            if r.is_err() {
                end(0);
            }
        }
    };
    let (to_quick, for_quick) = channel::<(u64, String)>();
    let (to_slow, for_slow) = channel::<(Ask, Vec<u8>)>();
    let reply = answer.clone();
    std::thread::spawn(move || {
        while let Ok((id, text)) = for_quick.recv() {
            reply(id, quick.text(&text).map(|v| (v, vec![])));
        }
    });
    std::thread::spawn(move || {
        crowler_core::in_background();
        let mut learns: Option<Embedder> = None;
        let mut looked = Instant::now();
        loop {
            let next = if learns.is_some() { for_slow.recv_timeout(SOON) } else { for_slow.recv().map_err(|_| RecvTimeoutError::Disconnected) };
            let (ask, body) = match next {
                Ok(x) => x,
                Err(RecvTimeoutError::Timeout) => {
                    learns = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let slow = match &mut learns {
                Some(e) => e,
                None => match weights.embedder(false) {
                    Ok(e) => learns.insert(e),
                    Err(e) => {
                        answer(ask.id, Err(e));
                        continue;
                    }
                },
            };
            if matches!(ask.what, What::Picture { .. }) {
                looked = Instant::now();
            } else if looked.elapsed() > SOON {
                slow.drop_vision();
            }
            let got = match ask.what {
                What::Texts(t) => slow.texts(&t).map(|v| (v.concat(), vec![])).or_else(|_| {
                    // one of them upsets it: find out which, and do the others
                    let mut bad = vec![];
                    let all: Vec<Vec<f32>> = t.iter().enumerate().map(|(i, t)| slow.text(t).unwrap_or_else(|_| { bad.push(i); vec![0.0; dims] })).collect();
                    ensure!(bad.len() < t.len(), "none of these passages could be learned");
                    Ok((all.concat(), bad))
                }),
                What::Picture { before, after, width, height, squares } => RgbImage::from_raw(width, height, body).context("a picture of the wrong size").and_then(|p| slow.picture(&p, &before, &after, Detail::Tokens(squares))).map(|v| (v, vec![])),
                What::Question(_) => continue,
            };
            answer(ask.id, got);
        }
    });
    while let Ok((ask, body)) = frames::read::<Ask>(&mut input) {
        match ask.what {
            What::Question(t) => to_quick.send((ask.id, t))?,
            _ => to_slow.send((ask, body))?,
        }
    }
    Ok(())
}

// ---- in the engine

struct Running {
    child: Mutex<Child>,
    input: Mutex<BufWriter<ChildStdin>>,
    waiting: Arc<Mutex<HashMap<u64, SyncSender<(Told, Vec<u8>)>>>>,
    next: AtomicU64,
    dims: usize,
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut c = self.child.lock();
        _ = c.kill();
        _ = c.wait();
    }
}

enum State {
    Off,
    Starting,
    On(Arc<Running>),
    /// Did not start, or keeps ending: not before this moment again.
    Failed(String, Instant),
}

pub struct Local {
    start: Start,
    program: Vec<std::ffi::OsString>,
    state: Mutex<State>,
    changed: Condvar,
    dims: AtomicUsize,
    /// When it was last asked something.
    used: AtomicI64,
    ended: AtomicU32,
}

impl Local {
    pub fn new(start: Start) -> Result<Local> {
        let program = vec![std::env::current_exe()?.into_os_string(), ASKED.into()];
        Ok(Local { start, program, state: Mutex::new(State::Off), changed: Condvar::new(), dims: AtomicUsize::new(0), used: AtomicI64::new(0), ended: AtomicU32::new(0) })
    }

    fn launch(&self) -> Result<Running> {
        let mut child = Command::new(&self.program[0]).args(&self.program[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().context("search by meaning could not be started")?;
        let mut input = BufWriter::new(child.stdin.take().context("no way in")?);
        let mut output = BufReader::new(child.stdout.take().context("no way out")?);
        let first = frames::write(&mut input, &self.start, &[]).and_then(|()| frames::read::<Told>(&mut output));
        let told = match first {
            Ok((t, _)) => t,
            Err(_) => {
                _ = child.kill();
                _ = child.wait();
                bail!("Search by meaning could not start. There may be too little free memory.");
            }
        };
        if let Some(e) = told.error {
            _ = child.wait();
            bail!("Search by meaning could not start ({e}).");
        }
        let waiting: Arc<Mutex<HashMap<u64, SyncSender<(Told, Vec<u8>)>>>> = Default::default();
        let w = waiting.clone();
        std::thread::spawn(move || {
            while let Ok((t, body)) = frames::read::<Told>(&mut output) {
                if let Some(to) = w.lock().remove(&t.id) {
                    _ = to.send((t, body));
                }
            }
            // it ended: whoever waits hears of it by the closed channel
            w.lock().clear();
        });
        Ok(Running { child: Mutex::new(child), input: Mutex::new(input), waiting, next: AtomicU64::new(1), dims: told.dims })
    }

    /// The running worker; started when there is none, which takes up to `patience`.
    fn running(&self, patience: Duration) -> Result<Arc<Running>> {
        let until = Instant::now() + patience;
        let mut s = self.state.lock();
        loop {
            match &*s {
                State::On(r) => return Ok(r.clone()),
                State::Failed(e, again) if Instant::now() < *again => bail!("{e}"),
                State::Starting => {
                    if self.changed.wait_until(&mut s, until).timed_out() {
                        bail!("Search by meaning is still starting.");
                    }
                }
                _ => {
                    *s = State::Starting;
                    drop(s);
                    let r = self.launch();
                    s = self.state.lock();
                    *s = match r {
                        Ok(r) => {
                            self.dims.store(r.dims, Ordering::Relaxed);
                            State::On(Arc::new(r))
                        }
                        Err(e) => State::Failed(said(&e), Instant::now() + Duration::from_secs(30)),
                    };
                    self.changed.notify_all();
                }
            }
        }
    }

    fn ask(&self, what: What, body: &[u8], patience: Duration) -> Result<(Told, Vec<u8>)> {
        self.used.store(now(), Ordering::Relaxed);
        let r = self.running(patience)?;
        let id = r.next.fetch_add(1, Ordering::Relaxed);
        let (to, from) = sync_channel(1);
        r.waiting.lock().insert(id, to);
        let sent = frames::write(&mut *r.input.lock(), &Ask { id, what }, body);
        let got = if sent.is_ok() { from.recv_timeout(patience) } else { Err(RecvTimeoutError::Disconnected) };
        match got {
            Ok((Told { error: Some(e), .. }, _)) => bail!(e),
            Ok(x) => {
                self.ended.store(0, Ordering::Relaxed);
                Ok(x)
            }
            Err(RecvTimeoutError::Timeout) => {
                r.waiting.lock().remove(&id);
                bail!("Search by meaning took too long.")
            }
            Err(RecvTimeoutError::Disconnected) => {
                let mut s = self.state.lock();
                if matches!(&*s, State::On(x) if Arc::ptr_eq(x, &r)) {
                    let n = self.ended.fetch_add(1, Ordering::Relaxed) + 1;
                    // ending once can be the fault of what it was given; again and again it is something else
                    *s = if n < 5 { State::Off } else { State::Failed("Search by meaning keeps breaking off.".into(), Instant::now() + Duration::from_secs(60 * n.min(30) as u64)) };
                }
                Err(anyhow!(Ended))
            }
        }
    }
}

/// The worker ended while it was busy with this.
#[derive(Debug)]
pub struct Ended;
impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Search by meaning broke off while it read this.")
    }
}
impl std::error::Error for Ended {}

/// Passages given to a model at once.
pub const TEXTS: usize = 32;

/// A server that speaks OpenAI's embeddings.
pub struct Api {
    base: String,
    model: String,
    key: Option<String>,
    pictures: bool,
    at_once: usize,
    web: reqwest::Client,
    on: tokio::runtime::Handle,
}

impl Api {
    fn embed(&self, input: Value, patience: Duration) -> Result<Vec<Vec<f32>>> {
        #[derive(Deserialize)]
        struct One {
            embedding: Vec<f32>,
            #[serde(default)]
            index: usize,
        }
        #[derive(Deserialize)]
        struct All {
            data: Vec<One>,
        }
        let mut r = self.web.post(format!("{}/embeddings", self.base)).timeout(patience).json(&json!({"model": self.model, "input": input, "encoding_format": "float"}));
        if let Some(k) = &self.key {
            r = r.bearer_auth(k);
        }
        let all: All = self.on.block_on(async {
            let a = r.send().await.map_err(|e| anyhow!("The embedding server does not answer ({}).", crate::llm::plain(&e)))?;
            if !a.status().is_success() {
                bail!("The embedding server refused: {}", crate::llm::said(a).await);
            }
            a.json().await.context("The embedding server's answer has another form than OpenAI's.")
        })?;
        let mut data = all.data;
        data.sort_by_key(|d| d.index);
        Ok(data.into_iter().map(|d| d.embedding).collect())
    }
}

/// What makes vectors, whichever way it is set.
pub enum Meaning {
    Local(Local),
    Api(Api),
}

/// Whether a server runs on this computer.
pub fn is_here(address: &str) -> bool {
    let host = reqwest::Url::parse(address).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    host == "localhost" || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|a| a.is_loopback())
}

impl Meaning {
    /// As the settings say; none when it is off or its files are not here yet.
    pub fn new(c: &config::Meaning, models: &Path, on: tokio::runtime::Handle) -> Result<Option<Meaning>> {
        match c.with.as_str() {
            "local" => {
                let Some((model, vision)) = files(c, models) else { return Ok(None) };
                Ok(Some(Meaning::Local(Local::new(Start { model, vision, gpu: c.gpu })?)))
            }
            "api" if !c.api.model.is_empty() => Ok(Some(Meaning::Api(Api {
                base: c.api.base_url.trim_end_matches('/').to_string(),
                model: c.api.model.clone(),
                key: crate::keys::get(&c.api.key)?,
                pictures: c.api.pictures,
                at_once: c.api.at_once.clamp(1, 256),
                web: crate::llm::web()?,
                on,
            }))),
            _ => Ok(None),
        }
    }

    /// The name vectors are kept under: when it changes they are all made again.
    pub fn name(c: &config::Meaning, models: &Path) -> String {
        let of = match c.with.as_str() {
            "api" => format!("{} {}", c.api.base_url, c.api.model),
            _ => files(c, models).map_or(String::new(), |(m, _)| format!("{} {}", m.file_name().unwrap_or_default().to_string_lossy(), std::fs::metadata(&m).map_or(0, |m| m.len()))),
        };
        format!("{of}|{}|{MAKING}", c.passage_prefix)
    }

    pub fn sees(&self) -> bool {
        match self {
            Meaning::Local(l) => l.start.vision.is_some(),
            Meaning::Api(a) => a.pictures,
        }
    }
    /// How many times `TEXTS` passages, or how many pictures, it is given at the same time.
    pub fn at_once(&self) -> usize {
        match self {
            Meaning::Local(_) => 1,
            Meaning::Api(a) => a.at_once,
        }
    }
    /// Whether what it is given stays on this computer.
    pub fn stays_here(&self) -> bool {
        match self {
            Meaning::Local(_) => true,
            Meaning::Api(a) => is_here(&a.base),
        }
    }

    /// How many numbers its vectors have. Loads it when that is not known yet.
    pub fn dims(&self) -> Result<usize> {
        match self {
            Meaning::Local(l) => match l.dims.load(Ordering::Relaxed) {
                0 => Ok(l.running(Duration::from_secs(120))?.dims),
                n => Ok(n),
            },
            Meaning::Api(a) => Ok(a.embed(json!(["size"]), Duration::from_secs(60))?.first().context("The embedding server gave nothing back.")?.len()),
        }
    }

    pub fn question(&self, text: &str, patience: Duration) -> Result<Vec<f32>> {
        match self {
            Meaning::Local(l) => Ok(frames::floats(&l.ask(What::Question(text.into()), &[], patience)?.1)),
            Meaning::Api(a) => a.embed(json!([text]), patience)?.pop().context("The embedding server gave nothing back."),
        }
    }

    /// One vector for each text; none for those it cannot read.
    pub fn texts(&self, texts: Vec<String>) -> Result<Vec<Option<Vec<f32>>>> {
        let n = texts.len();
        match self {
            Meaning::Local(l) => {
                let (t, b) = l.ask(What::Texts(texts), &[], Duration::from_secs(180))?;
                let v = frames::floats(&b);
                ensure!(t.dims > 0 && v.len() == n * t.dims, "search by meaning gave back too little");
                Ok(v.chunks_exact(t.dims).enumerate().map(|(i, v)| (!t.bad.contains(&i)).then(|| v.to_vec())).collect())
            }
            Meaning::Api(a) => {
                let v = std::thread::scope(|s| {
                    let all: Vec<_> = texts.chunks(TEXTS).map(|t| s.spawn(move || a.embed(json!(t), Duration::from_secs(180)))).collect();
                    all.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(anyhow!("The embedding server could not be asked.")))).collect::<Result<Vec<_>>>()
                })?
                .concat();
                ensure!(v.len() == n, "The embedding server gave back {} vectors for {n} texts.", v.len());
                Ok(v.into_iter().map(Some).collect())
            }
        }
    }

    /// The same, also when one of them ends the model: then each goes by itself, and that one is left out.
    pub fn texts_apart(&self, texts: Vec<String>) -> Result<Vec<Option<Vec<f32>>>> {
        let ended = |e: &anyhow::Error| e.is::<Ended>();
        match self.texts(texts.clone()) {
            Err(e) if ended(&e) => texts.into_iter().map(|t| self.texts(vec![t]).map(|mut v| v.pop().flatten()).or_else(|e| if ended(&e) { Ok(None) } else { Err(e) })).collect(),
            other => other,
        }
    }

    pub fn picture(&self, p: &RgbImage, before: &str, after: &str, squares: u32) -> Result<Vec<f32>> {
        match self {
            Meaning::Local(l) => {
                let what = What::Picture { before: before.into(), after: after.into(), width: p.width(), height: p.height(), squares };
                Ok(frames::floats(&l.ask(what, p.as_raw(), Duration::from_secs(120))?.1))
            }
            Meaning::Api(a) => {
                let data = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(crate::pictures::jpeg(p, 88)?));
                a.embed(json!([{"image": data, "text": format!("{before}{after}")}]), Duration::from_secs(120))?.pop().context("The embedding server gave nothing back.")
            }
        }
    }

    /// Loads it, so that the first question is answered at once.
    pub fn wake(&self) {
        if let Meaning::Local(l) = self {
            _ = l.running(Duration::from_secs(60));
            l.used.store(now(), Ordering::Relaxed);
        }
    }

    /// Gives all its memory back after `minutes` without anything to do.
    pub fn rest(&self, minutes: u32) {
        let Meaning::Local(l) = self else { return };
        if minutes > 0 && now() - l.used.load(Ordering::Relaxed) > minutes as i64 * 60_000 {
            let mut s = l.state.lock();
            if matches!(&*s, State::On(r) if r.waiting.lock().is_empty()) {
                *s = State::Off;
            }
        }
    }

    /// It would have to be loaded first.
    pub fn rests(&self) -> bool {
        matches!(self, Meaning::Local(l) if matches!(&*l.state.lock(), State::Off))
    }

    /// "resting", "loading", "ready", or "failed" with what is wrong.
    pub fn state(&self) -> (&'static str, String) {
        match self {
            Meaning::Local(l) => match &*l.state.lock() {
                State::Off => ("resting", String::new()),
                State::Starting => ("loading", String::new()),
                State::On(_) => ("ready", String::new()),
                State::Failed(e, _) => ("failed", e.clone()),
            },
            Meaning::Api(_) => ("ready", String::new()),
        }
    }
}

/// The model's files, when they are all here.
pub fn files(c: &config::Meaning, models: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let at = |own: &str, name: &str| -> Option<PathBuf> {
        let p = if own.is_empty() { models.join(name) } else { config::expand(own) };
        (!own.is_empty() || !name.is_empty()).then_some(p).filter(|p| p.is_file())
    };
    let model = at(&c.model_path, &c.model)?;
    let wanted = !c.vision.is_empty() || !c.vision_path.is_empty();
    let vision = at(&c.vision_path, &c.vision);
    (vision.is_some() || !wanted).then_some((model, vision))
}

#[cfg(test)]
mod tests {
    #[test]
    fn tells_a_server_here_from_one_elsewhere() {
        for a in ["http://127.0.0.1:8000/v1", "http://localhost:11434/v1", "http://[::1]:8000/v1"] {
            assert!(super::is_here(a), "{a}");
        }
        for a in ["https://api.example.com/v1", "http://192.168.1.4:8000/v1", "http://localhost.example.com/v1", "http://127.0.0.1.example.com/v1", "nonsense", ""] {
            assert!(!super::is_here(a), "{a}");
        }
    }
}
