//! Everything together: the index, the models, the readers and the threads that keep them busy.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use crowler_apps::Browser;
use crowler_core::config::Config;
use crowler_core::index::{Answer, Index, Request};
use crowler_core::source::{Access, Reader};
use crowler_core::{Kind, Media, Millis, now, said};
use crowler_crawl::Crawler;
use crowler_grep::Greps;
use parking_lot::{Condvar, Mutex, RwLock};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::broadcast;

use crate::alike::Gists;
use crate::assistants::Asks;
use crate::connect;
use crate::guests::{Guest, Guests, Model};
use crate::host::{Around, Ending, Host, Windows};
use crate::llm::Llm;
use crate::meaning::Meaning;
use crate::models::{self, Fetching};
use crate::naget::Sifted;
use crate::offline;
use crate::pictures::Thumbs;
use crate::private;
use crate::versions::Versions;
use crate::web::{Lately, Turns};
use crate::work::{self, Board, Lane, Shown, Sort, Watch};

/// Heavy work waits this long after a search.
const HUSH: Millis = 1500;
const BY_HAND: &str = "settings.json was changed but cannot be used";
const ANEW: &str = "Crowler’s index was damaged and is being made anew. What you had pinned has to be pinned again.";
const NOT_YET: &str = "Crowler is still getting ready to search by meaning. Try again in a few minutes.";
/// Texts given to the model at once for an app.
const AT_ONCE: usize = 32;

/// Wakes threads that wait for something to do.
#[derive(Default)]
pub struct Bell {
    n: Mutex<u64>,
    rung: Condvar,
}
impl Bell {
    pub fn ring(&self) {
        *self.n.lock() += 1;
        self.rung.notify_all();
    }
    /// Until it rings (again, since `seen`), or this long.
    pub fn wait(&self, seen: &mut u64, most: Duration) {
        let mut n = self.n.lock();
        if *n == *seen {
            self.rung.wait_for(&mut n, most);
        }
        *seen = *n;
    }
}

/// The vectors of the last questions: going back a letter costs nothing.
#[derive(Default)]
struct Recent {
    by: HashMap<String, Arc<Vec<f32>>>,
    order: VecDeque<String>,
}
impl Recent {
    fn keep(&mut self, question: String, v: Arc<Vec<f32>>) {
        if self.by.insert(question.clone(), v).is_none() {
            self.order.push_back(question);
        }
        if self.order.len() > 300
            && let Some(old) = self.order.pop_front()
        {
            self.by.remove(&old);
        }
    }
}
/// Told apart from what is typed.
fn picture_key(name: &str) -> String {
    format!("\0picture {name}")
}

/// Whose things a request is about.
#[derive(Clone)]
pub enum Whose {
    User,
    /// The app with this id.
    App(Arc<str>),
}
/// An index with what goes with it: the user's own, or that of an app.
pub enum Place<'a> {
    User(&'a Engine),
    App(Arc<Guest>),
}
impl Place<'_> {
    pub fn ix(&self) -> &Index {
        match self {
            Place::User(e) => &e.ix,
            Place::App(g) => &g.ix,
        }
    }
    pub fn thumbs(&self) -> &Thumbs {
        match self {
            Place::User(e) => &e.thumbs,
            Place::App(g) => &g.thumbs,
        }
    }
    /// What came in is found from now on. For the user's own things that is done a moment later, many at a time.
    pub fn settle(&self) -> Result<()> {
        if let Place::App(g) = self { g.settle() } else { Ok(()) }
    }
}

pub struct Engine {
    pub dir: PathBuf,
    settings: PathBuf,
    /// What the settings file held when it was last read or written here. Its time would not do: two changes soon after
    /// one another can have the same.
    settings_seen: Mutex<Option<Vec<u8>>>,
    pub ix: Index,
    pub tools: Arc<crowler_files::Tools>,
    pub thumbs: Thumbs,
    crawler: OnceLock<Crawler>,
    pub readers: Vec<Arc<dyn Reader>>,
    pub browsers: Vec<Browser>,
    pub host: Arc<Host>,
    pub llm: Llm,
    pub web: reqwest::Client,
    pub board: Board,
    pub bell: Bell,
    pub ending: Ending,
    watch: Mutex<Option<Watch>>,
    meaning: RwLock<Option<Arc<Meaning>>>,
    recent: Mutex<Recent>,
    pub gists: Mutex<Gists>,
    /// What the web was asked last, and who asks it next.
    pub lately: Lately,
    pub turns: Turns,
    /// What the context filter said last.
    pub sifted: Sifted,
    /// Other apps that search with Crowler.
    pub guests: Guests,
    /// What AI assistants asked for.
    pub assistants: Asks,
    /// What was learned of files in which lines were looked for.
    greps: RwLock<Arc<Greps>>,
    pub around: Mutex<Around>,
    /// When somebody searched last.
    pub(crate) asked_at: AtomicI64,
    paused_until: AtomicI64,
    /// The user has not chosen yet what may be read.
    untold: AtomicBool,
    status_changed: AtomicBool,
    index_changed: AtomicBool,
    events: broadcast::Sender<String>,
    /// Something to tell the first who listens.
    pub news: Mutex<Option<String>>,
    model_files: Fetching,
    /// The model's files are not asked for again before this, after they did not come through.
    fetch_after: AtomicI64,
    pub versions: Versions,
    pub on: Handle,
}

/// How the program that starts the engine wants it.
pub struct Start {
    /// `--waiting`: the user has not said yet what may be read, so nothing is before `pause(0)` is called.
    pub waiting: bool,
    /// `--with-windows`: that program listens in a moment, and does what only the windows of an app can do.
    pub windows: bool,
    /// `--app`: the version of the app it belongs to.
    pub app: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub about: String,
    pub sort: Sort,
    pub on: bool,
    pub access: Access,
    pub items: u32,
    #[serde(flatten)]
    pub shown: Shown,
    /// A download that was interrupted, and can go on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unfinished: bool,
}

/// Finds lines in files. What was learned before goes when the user does not want it kept.
fn greps(dir: &Path, c: &Config) -> Arc<Greps> {
    let file = dir.join(crate::grep::FILE);
    if !c.grep.remember {
        _ = std::fs::remove_file(&file);
    }
    Arc::new(Greps::new(c.grep.remember.then_some(&*file), c.grep.most_mb << 20))
}

impl Engine {
    /// Opens what is kept in `dir` and starts working.
    pub fn start(dir: &Path, on: Handle, how: Start) -> Result<Arc<Engine>> {
        std::fs::create_dir_all(dir)?;
        // a browser that version 0.2.0 could fetch for websites, of 70 MB, and nothing uses any more
        for f in std::fs::read_dir(dir.join("tools")).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("obscura")) {
            _ = if f.path().is_dir() { std::fs::remove_dir_all(f.path()) } else { std::fs::remove_file(f.path()) };
        }
        let settings = dir.join("settings.json");
        let config = Config::load(&settings)?;
        let versions = Versions::new(dir.join("updates"), how.app);
        // nobody may bring back the version before when it could not read the index any more
        if Index::older(&dir.join("index")) {
            versions.up()?;
        }
        let ix = Index::open(&dir.join("index"), config.clone())?;
        let anew = ix.anew();
        let mut own = std::env::current_exe()?;
        // started by a link to it, as assistants and the command line do
        if cfg!(unix) && let Ok(real) = own.canonicalize() {
            own = real;
        }
        let beside = own.parent().map(Path::to_path_buf).unwrap_or_default();
        let tools = Arc::new(crowler_files::Tools::find(&[&dir.join("tools"), &beside, &beside.join("tools")]));
        crate::alike::clear(dir);
        let greps = greps(dir, &config);
        let e = Arc::new(Engine {
            dir: dir.to_path_buf(),
            settings_seen: Mutex::new(std::fs::read(&settings).ok()),
            settings,
            thumbs: Thumbs::new(dir.join("small pictures")),
            ix,
            tools: tools.clone(),
            crawler: OnceLock::new(),
            readers: crowler_apps::readers(Some(&dir.join("recipes"))).into_iter().map(Arc::from).collect(),
            browsers: crowler_apps::browsers(),
            host: Arc::new(Host::new(how.windows)),
            llm: Llm::new()?,
            web: crate::llm::web()?,
            board: Board::default(),
            bell: Bell::default(),
            ending: Ending::default(),
            watch: Mutex::default(),
            meaning: RwLock::default(),
            recent: Mutex::default(),
            gists: Mutex::default(),
            lately: Lately::default(),
            turns: Turns::default(),
            sifted: Sifted::default(),
            guests: Guests::new(dir.join("apps"), config),
            assistants: Asks::default(),
            greps: RwLock::new(greps),
            around: Mutex::default(),
            asked_at: AtomicI64::new(0),
            paused_until: AtomicI64::new(if how.waiting { Millis::MAX } else { 0 }),
            untold: AtomicBool::new(how.waiting),
            fetch_after: AtomicI64::new(0),
            status_changed: AtomicBool::new(true),
            index_changed: AtomicBool::new(true),
            events: broadcast::channel(256).0,
            news: Mutex::new(anew.then(|| ANEW.into())),
            model_files: Fetching::default(),
            versions,
            on,
        });
        let windows = Arc::new(Windows(Arc::downgrade(&e)));
        let documents = Arc::new(Documents { tools, of: Arc::downgrade(&e) });
        let crawler = Crawler::new(&dir.join("sites"), crowler_crawl::Tools { renderer: Some(windows.clone()), cookies: Some(windows), documents: Some(documents), ..Default::default() })?;
        _ = e.crawler.set(crawler);
        *e.watch.lock() = Some(Watch::new(&e));
        e.forget_collections();
        if let Err(err) = e.ix.config().check_collections() {
            e.news.lock().get_or_insert(format!("{BY_HAND}: {}", said(&err)));
        }
        e.set_meaning();
        e.plan();
        // before the first come in: else some are learned without the words in them, and then once more with these
        if e.ix.items() == 0
            && let Err(err) = crate::background::note_whose(&e.ix)
        {
            tracing::warn!("whose pictures are to be read is not noted yet: {err:#}");
        }
        let run = |name: &str, f: fn(Arc<Engine>)| -> Result<()> {
            let e = e.clone();
            // a fault ends what it was at, not its work for good
            let go = move || {
                while catch_unwind(AssertUnwindSafe(|| f(e.clone()))).is_err() {
                    std::thread::sleep(Duration::from_secs(10));
                }
            };
            std::thread::Builder::new().name(name.into()).spawn(go)?;
            Ok(())
        };
        run("files", |e| work::lane(e, Lane::Files))?;
        // two, so that looking through a library of films does not keep all others waiting
        run("apps 1", |e| work::lane(e, Lane::Apps))?;
        run("apps 2", |e| work::lane(e, Lane::Apps))?;
        run("web 1", |e| work::lane(e, Lane::Web))?;
        run("web 2", |e| work::lane(e, Lane::Web))?;
        for n in 1..=4 {
            run(&format!("accounts {n}"), |e| work::lane(e, Lane::Accounts))?;
        }
        run("words", crate::background::words)?;
        run("pictures", crate::background::pictures)?;
        run("vectors", crate::background::vectors)?;
        run("sorting", crate::background::sorting)?;
        run("labels", crate::background::labels)?;
        run("minutes", crate::background::minutes)?;
        Ok(e)
    }

    pub fn greps(&self) -> Arc<Greps> {
        self.greps.read().clone()
    }
    /// Lets go of what greps hold in memory once nobody needs it, and of what is on the disk when the user does not want
    /// it there: a grep that was at work when they said so still had it open.
    pub fn rest_greps(&self) {
        let c = self.ix.config().grep.clone();
        self.greps().rest(Duration::from_secs(60 * c.rest_minutes as u64));
        if !c.remember {
            _ = std::fs::remove_file(self.dir.join(crate::grep::FILE));
        }
    }

    pub fn crawler(&self) -> Result<&Crawler> {
        self.crawler.get().context("Crowler is still starting.")
    }

    pub fn stop(&self) {
        self.ending.now();
        self.board.stop_all();
        self.bell.ring();
        for ix in self.guests.open().iter().map(|g| &g.ix).chain([&self.ix]) {
            _ = ix.written();
        }
        *self.meaning.write() = None;
    }

    // ---- settings

    /// Changes some settings, keeps them, and works by them at once.
    pub fn change_settings(self: &Arc<Self>, patch: &Value) -> Result<Arc<Config>> {
        self.change(|c| c.patched(patch).map(|new| *c = new))?;
        Ok(self.ix.config())
    }
    /// One change waits for the other, so that none is lost, and what the user has just written into the file by hand
    /// counts too.
    pub fn change<T>(self: &Arc<Self>, how: impl FnOnce(&mut Config) -> Result<T>) -> Result<T> {
        let mut seen = self.settings_seen.lock();
        let now = if std::fs::read(&self.settings).ok() == *seen { self.ix.config() } else { Arc::new(Config::load(&self.settings).context(BY_HAND)?) };
        let mut new = (*now).clone();
        let done = how(&mut new)?;
        if new.collections != now.collections {
            new.check_collections()?;
        }
        new.save(&self.settings)?;
        *seen = std::fs::read(&self.settings).ok();
        self.apply(new)?;
        Ok(done)
    }
    fn apply(self: &Arc<Self>, new: Config) -> Result<()> {
        let old = self.ix.config();
        self.ix.set_config(new.clone())?;
        self.guests.set_config(&new)?;
        if old.meaning != new.meaning {
            self.set_meaning();
        }
        if new.assistants.on && !old.assistants.on {
            connect::keep(&self.dir, true);
        }
        if new.grep != old.grep {
            let mut now = self.greps.write();
            // (those before let go of the file first: Windows takes none away that is open)
            *now = Arc::new(Greps::new(None, 0));
            *now = greps(&self.dir, &new);
        }
        self.forget_collections();
        self.plan();
        self.bell.ring();
        self.tell("settings", json!(new));
        self.tell_status();
        Ok(())
    }
    /// Takes in what the user changed in the file by hand. What is wrong in it is said, and the old settings stay.
    pub fn reread_settings(self: &Arc<Self>) {
        let mut seen = self.settings_seen.lock();
        let now = std::fs::read(&self.settings).ok();
        if now == *seen {
            return;
        }
        *seen = now;
        match Config::load(&self.settings).and_then(|c| c.check_collections().and_then(|()| self.apply(c))) {
            Ok(()) => self.tell("settings-error", Value::Null),
            Err(e) => self.tell("settings-error", json!(format!("{BY_HAND}: {}", said(&e)))),
        }
    }
    pub fn settings_file(&self) -> &Path {
        &self.settings
    }

    /// Puts up the sources the settings ask for.
    fn plan(self: &Arc<Self>) {
        let jobs = work::jobs(self, &self.ix.config());
        // most are not read right away, but what they hold is found at once
        jobs.iter().for_each(|j| self.ix.call(&j.id, &j.name));
        // what is new is watched by those who are about to read it. While one of them waits, it is done then
        if let Some(mut w) = self.watch.try_lock()
            && let Some(w) = w.as_mut()
        {
            w.leave(&work::roots(jobs.iter()));
        }
        let kept = self.ix.store.sources().unwrap_or_default();
        let last: HashMap<&str, Option<Millis>> = kept.iter().map(|s| (s.1.as_str(), s.2)).collect();
        // what the settings no longer ask for stays in the index until it is taken out, but is not found
        let on: HashSet<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
        let ours = |id: &str| id.contains(':') || id == "files" || id == "pages" || self.readers.iter().any(|r| r.id() == id) || self.browsers.iter().any(|b| b.id == id);
        self.ix.hide(kept.iter().map(|s| s.1.as_str()).filter(|id| ours(id) && !on.contains(id)).map(String::from).collect());
        let c = self.ix.config();
        self.ix.set_aside(if c.naget.topics_everywhere { HashSet::new() } else { c.naget.topics.iter().map(|t| offline::source(&t.id)).collect() });
        // a download that was interrupted goes on
        self.board.set(jobs, |id| last.get(id).copied().flatten().filter(|_| !id.strip_prefix("topic:").is_some_and(|t| offline::unfinished(self, t))));
    }

    /// Watches all that the settings ask for from now on. `Watch::set` says who may do that.
    pub fn watch(&self) {
        if let Some(w) = self.watch.lock().as_mut() {
            w.set(self.board.roots());
        }
    }

    // ---- meaning

    pub fn models(&self) -> PathBuf {
        self.dir.join("models")
    }
    pub fn meaning(&self) -> Option<Arc<Meaning>> {
        self.meaning.read().clone()
    }
    /// Sets the meaning model up as the settings say, and opens the vectors made with it.
    pub fn set_meaning(self: &Arc<Self>) {
        let c = self.ix.config();
        self.fetch_after.store(0, Ordering::Relaxed);
        let new = Meaning::new(&c.meaning, &self.models(), self.on.clone()).unwrap_or_else(|e| {
            self.tell("trouble", json!(said(&e)));
            None
        });
        self.ix.no_model();
        _ = self.guests.set_model(None);
        *self.meaning.write() = new.map(Arc::new);
        *self.recent.lock() = Recent::default();
        *self.gists.lock() = Gists::default();
        let Some(m) = self.meaning() else { return };
        let name = Meaning::name(&c.meaning, &self.models());
        let key = format!("dims:{name}");
        let known = self.ix.store.get(&key).ok().flatten().and_then(|d| d.parse().ok());
        let here = m.stays_here();
        let open = move |e: &Engine, dims: usize| {
            if let Err(err) = e.ix.set_model(&name, dims).and_then(|()| e.guests.set_model(Some(Model { name: name.clone(), dims, here }))) {
                e.tell("trouble", json!(said(&err)));
            }
            e.bell.ring();
        };
        match known {
            Some(d) => open(self, d),
            None => {
                // it has to be loaded to know: not while somebody waits
                let e = self.clone();
                std::thread::spawn(move || {
                    for n in 0u32.. {
                        match m.dims() {
                            Ok(d) => {
                                _ = e.ix.store.set(&key, &d.to_string());
                                open(&e, d);
                                e.tell_status();
                                return;
                            }
                            // said once, and tried again later and later: memory may be free then, a server be up
                            Err(err) if n == 0 => e.tell("trouble", json!(said(&err))),
                            Err(_) => {}
                        }
                        for _ in 0..30 << n.min(6) {
                            std::thread::sleep(Duration::from_secs(1));
                            if e.ending.is() || !e.meaning().is_some_and(|now| Arc::ptr_eq(&now, &m)) {
                                return;
                            }
                        }
                    }
                });
            }
        }
    }

    /// Fetches the model's files that are not here, in the background. Called again and again: after a pause it goes
    /// on where it stopped, and after a failure it waits a while. It begins before the user has chosen what may be
    /// read, because it says nothing of theirs.
    pub fn fetch_model(self: &Arc<Self>) {
        let c = self.ix.config();
        let held = |e: &Engine| e.ending.is() || e.paused() && !e.untold.load(Ordering::Relaxed);
        if held(self) || now() < self.fetch_after.load(Ordering::Relaxed) || models::missing(&c.meaning, &self.models()).is_empty() || !self.model_files.begin() {
            return;
        }
        let e = self.clone();
        self.on.spawn(async move {
            let r = models::fetch(&e.web, &c.meaning, &e.models(), |p| {
                e.tell_status();
                e.model_files.far(p) && !held(&e)
            })
            .await;
            match &r {
                Ok(()) => {
                    let f = e.clone();
                    _ = tokio::task::spawn_blocking(move || f.set_meaning()).await;
                }
                Err(err) => e.fetch_after.store(now() + if err.is::<models::Damaged>() { 24 * 3_600_000 } else { 5 * 60_000 }, Ordering::Relaxed),
            }
            if held(&e) {
                // not a failure: the user wants it to wait
                e.fetch_after.store(0, Ordering::Relaxed);
                e.model_files.end(Ok(()));
            } else {
                e.model_files.end(r);
            }
            e.tell_status();
        });
    }

    // ---- new versions of Crowler itself

    /// How it stands with them.
    pub fn update(&self) -> Value {
        json!(self.versions.state(self.ix.config().updates.automatic))
    }
    /// Looks for a new version when it is time to. Called again and again.
    pub fn look_in_time(self: &Arc<Self>) {
        if self.ix.config().updates.automatic && self.versions.due() {
            let e = self.clone();
            self.on.spawn(async move { e.look_for_new().await });
        }
    }
    /// Looks for a new version now, and fetches it when that is to happen by itself.
    pub async fn look_for_new(self: &Arc<Self>) {
        self.versions.look(&self.web).await;
        if self.ix.config().updates.automatic && self.versions.wanted() {
            self.fetch_new();
        }
    }
    pub fn fetch_new(self: &Arc<Self>) {
        let e = self.clone();
        self.on.spawn(async move { e.versions.fetch(&e.web, || !e.ending.is()).await });
    }

    // ---- searching

    fn vector_of(&self, m: &Arc<Meaning>, question: &str, patience: Duration) -> Option<Arc<Vec<f32>>> {
        if let Some(v) = self.recent.lock().by.get(question) {
            return Some(v.clone());
        }
        let v = Arc::new(m.question(question, patience).ok()?);
        // of another model by now, it would be compared with what it cannot be compared with
        let mut recent = self.recent.lock();
        if self.meaning().is_some_and(|now| Arc::ptr_eq(&now, m)) {
            recent.keep(question.into(), v.clone());
        }
        Some(v)
    }

    /// What a question means, to compare it with others. Only with the model Crowler comes with: how alike two
    /// questions are in numbers is something else for each model.
    pub fn meant(&self, question: &str) -> Option<Arc<Vec<f32>>> {
        let c = self.ix.config();
        let known = c.meaning.model == Config::default().meaning.model && c.meaning.model_path.is_empty();
        let m = self.meaning().filter(|m| known && matches!(**m, Meaning::Local(_)))?;
        self.vector_of(&m, &format!("{}{question}", c.meaning.query_prefix), Duration::from_secs(5))
    }

    /// Looks at a picture somebody searches with. Gives back the name to search for it by.
    pub fn look(&self, bytes: &[u8]) -> Result<String> {
        self.asked_at.store(now(), Ordering::Relaxed);
        let m = self.meaning().filter(|m| m.sees()).with_context(|| match models::missing(&self.ix.config().meaning, &self.models()).is_empty() {
            true => "Searching with a picture is switched off in the settings file.",
            false => "Crowler is still getting ready to search with pictures. Try again in a few minutes.",
        })?;
        let name = format!("{:016x}", crowler_core::model::hash64(&[&base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)]));
        if self.recent.lock().by.contains_key(&picture_key(&name)) {
            return Ok(name);
        }
        // opened like any other picture, which may be in a form only the system knows
        let file = self.dir.join(format!("asked-{name}"));
        std::fs::write(&file, bytes)?;
        let p = crowler_files::look(&Media::File(file.to_string_lossy().into_owned()), &self.ix.kept(), 1100, &self.tools);
        _ = std::fs::remove_file(&file);
        let (p, c) = (p.context("This picture cannot be read.")?, self.ix.config());
        let squares = if crowler_files::looks_like_page(&p) { c.indexing.page_tokens } else { c.indexing.photo_tokens };
        let v = m.picture(&p, &c.meaning.passage_prefix, "", squares)?;
        self.recent.lock().keep(picture_key(&name), Arc::new(v));
        Ok(name)
    }

    pub fn place(&self, whose: &Whose) -> Result<Place<'_>> {
        Ok(match whose {
            Whose::User => Place::User(self),
            Whose::App(id) => Place::App(self.guests.get(id)?),
        })
    }

    /// Searches. While the meaning model loads, by words alone: `Answer::took[1]` is then below zero, and asking
    /// again a moment later gives the whole answer.
    pub fn search(&self, p: &Place, r: &Request, patience: Duration) -> Result<Answer> {
        let ix = p.ix();
        // the user waits for this one
        if matches!(p, Place::User(_)) && !r.again {
            self.asked_at.store(now(), Ordering::Relaxed);
        }
        // the model first: an index has no vectors for a model its texts must not be given to
        let m = self.meaning();
        let question = ix.question(r).filter(|_| ix.vectors().is_some_and(|v| !v.is_empty()));
        let t = Instant::now();
        let mut v = m.zip(question.as_ref()).and_then(|(m, q)| self.vector_of(&m, q, patience));
        if !r.picture.is_empty() {
            let p = self.recent.lock().by.get(&picture_key(&r.picture)).cloned().context("This picture is no longer at hand. Paste it again.")?;
            // with words beside it, both count
            v = Some(v.map_or(p.clone(), |w| Arc::new(p.iter().zip(w.iter()).map(|(a, b)| a + b).collect())));
        }
        let asked = t.elapsed().as_secs_f32() * 1e3;
        let mut a = ix.search(r, v.as_ref().map(|v| v.as_slice()))?;
        a.took[1] = if question.is_some() && v.is_none() { -1.0 } else { a.took[1] + asked };
        Ok(a)
    }

    /// The vectors of texts, for an app that compares them itself; none for a text that cannot be read. With them the
    /// name of what they can be compared with: vectors made under another name are something else.
    pub fn vectors_of(&self, whose: &Whose, texts: &[String], questions: bool) -> Result<(String, Vec<Option<Vec<f32>>>)> {
        let app = if let Whose::App(id) = whose { Some(&**id) } else { None };
        let (Some(m), Some((Model { name, .. }, suits))) = (self.meaning(), self.guests.model(app)) else { bail!(self.not_ready()) };
        ensure!(suits, "Crowler uses a server for this now, and the texts of this app are to stay on this computer.");
        let c = self.ix.config();
        let mut all = Vec::with_capacity(texts.len());
        if questions {
            for t in texts {
                let v = self.vector_of(&m, &format!("{}{t}", c.meaning.query_prefix), Duration::from_secs(20)).with_context(|| self.not_ready())?;
                all.push(Some(v.to_vec()));
            }
        } else {
            for some in texts.chunks(AT_ONCE) {
                // a search of the user goes first
                for _ in 0..25 {
                    match self.hold() {
                        Some("ending" | "paused") => bail!("Crowler is paused."),
                        Some("searching") => std::thread::sleep(Duration::from_millis(100)),
                        _ => break,
                    }
                }
                let t = Instant::now();
                all.extend(m.texts_apart(some.iter().map(|t| format!("{}{t}", c.meaning.passage_prefix)).collect())?);
                if all.len() < texts.len() {
                    std::thread::sleep(self.breath(t.elapsed()));
                }
            }
        }
        // another model may have come meanwhile
        ensure!(self.guests.model(app).is_some_and(|now| now.0.name == name), self.not_ready());
        Ok((space(&name), all))
    }
    /// Why vectors cannot be made now.
    fn not_ready(&self) -> String {
        match self.meaning().map(|m| m.state()) {
            Some(("failed", why)) if !why.is_empty() => why,
            None if self.ix.config().meaning.with == "off" => "Searching by meaning is switched off in Crowler.".into(),
            _ => NOT_YET.into(),
        }
    }
    /// What an app is told of itself, and of what Crowler can do for it now.
    pub fn status_of(&self, g: &Guest) -> Result<Value> {
        // before what waits, as in `status`
        let items = g.ix.items();
        let (passages, vectors, _) = g.ix.store.waiting()?;
        let (meaning, model) = (self.meaning(), self.guests.model(Some(&g.id)));
        let now = match (&meaning, &model) {
            (Some(_), Some((_, false))) => "off",
            (Some(m), Some(_)) if m.state().0 != "failed" => "ready",
            (None, _) if self.ix.config().meaning.with == "off" => "off",
            _ => "soon",
        };
        Ok(json!({
            "id": g.id,
            "items": items,
            "passages": passages,
            "learning": if model.as_ref().is_some_and(|m| m.1) { vectors } else { 0 },
            "meaning": now,
            "vectors": model.map(|(m, _)| json!({"model": space(&m.name), "dimensions": m.dims, "local": m.here})),
        }))
    }
    pub fn question_vector(&self, r: &Request, patience: Duration) -> Option<Arc<Vec<f32>>> {
        self.asked_at.store(now(), Ordering::Relaxed);
        self.ix.question(r).and_then(|q| self.vector_of(&self.meaning()?, &q, patience))
    }

    // ---- when to work

    pub fn paused(&self) -> bool {
        self.paused_until.load(Ordering::Relaxed) > now()
    }
    /// Nothing is read or indexed until then. 0 goes on.
    pub fn pause(&self, until: Millis) {
        self.untold.store(false, Ordering::Relaxed);
        self.paused_until.store(until, Ordering::Relaxed);
        self.board.wake();
        self.bell.ring();
        self.tell_status();
    }
    /// Why heavy work waits now, if it does.
    pub fn hold(&self) -> Option<&'static str> {
        let a = *self.around.lock();
        match () {
            _ if self.ending.is() => Some("ending"),
            _ if self.paused() => Some("paused"),
            _ if a.on_battery && self.ix.config().indexing.pause_on_battery => Some("battery"),
            _ if now() - self.asked_at.load(Ordering::Relaxed) < HUSH => Some("searching"),
            _ => None,
        }
    }
    /// Nobody is at the computer. The app tells when this changes, not each second.
    pub fn away(&self) -> bool {
        let a = *self.around.lock();
        a.idle > 120 || a.locked
    }
    /// How long to rest after work that took this long, so that the computer stays quick.
    pub fn breath(&self, took: Duration) -> Duration {
        match self.ix.config().indexing.speed.as_str() {
            "fast" => Duration::ZERO,
            _ if self.away() => Duration::ZERO,
            "gentle" => took * 2,
            _ => took / 4,
        }
    }

    // ---- telling

    pub fn listen(&self) -> broadcast::Receiver<String> {
        self.events.subscribe()
    }
    pub fn tell(&self, what: &str, v: Value) {
        _ = self.events.send(json!({"what": what, "value": v}).to_string());
    }
    /// Something in `status` changed; it is told a little later, together with what else does.
    pub fn tell_status(&self) {
        self.status_changed.store(true, Ordering::Relaxed);
    }
    pub fn status_to_tell(&self) -> bool {
        self.status_changed.swap(false, Ordering::Relaxed)
    }
    /// More can be found now than before. Told once a second at most.
    pub fn tell_index(&self) {
        self.index_changed.store(true, Ordering::Relaxed);
    }
    pub fn index_to_tell(&self) -> bool {
        self.index_changed.swap(false, Ordering::Relaxed)
    }

    /// Every source there is or could be.
    pub fn sources(&self) -> Result<Vec<SourceInfo>> {
        let c = self.ix.config();
        let mut n: HashMap<String, u32> = HashMap::new();
        for (s, _, k) in self.ix.store.counts()? {
            *n.entry(s).or_default() += k;
        }
        let one = |id: String, name: String, about: &str, sort: Sort, on: bool, access: Access| SourceInfo { items: n.get(&id).copied().unwrap_or(0), shown: self.board.shown(&id).unwrap_or_default(), id, name, about: about.into(), sort, on, access, unfinished: false };
        let mut all = vec![one("files".into(), "Files".into(), "Documents, pictures, code and apps in the folders you choose", Sort::Files, c.files.on, Access::Ready)];
        for b in &self.browsers {
            all.push(one(b.id.clone(), b.name.clone(), "History and bookmarks", Sort::Browser, c.browsers.on.contains(&b.id), b.access.clone()));
        }
        if !c.browsers.on.is_empty() || n.contains_key("pages") {
            all.push(one("pages".into(), "Pages you keep".into(), "What is on the pages you bookmarked or visit often", Sort::Pages, !c.browsers.on.is_empty() && c.browsers.read_pages != "none", Access::Ready));
        }
        for r in &self.readers {
            let sort = if SESSIONS.contains(&r.id()) { Sort::Session } else { Sort::App };
            all.push(one(r.id().into(), r.name().into(), r.about(), sort, c.apps.get(r.id()).is_some_and(|a| a.on), r.access()));
        }
        for s in &c.sites {
            all.push(one(format!("web:{}", s.id), if s.name.is_empty() { s.start.first().cloned().unwrap_or_default() } else { s.name.clone() }, "Website", Sort::Site, s.on, Access::Ready));
        }
        for a in &c.accounts {
            all.push(one(format!("{}:{}", a.service, a.id), work::account(&a.service, &a.name), "Online account", Sort::Account, a.on, Access::Ready));
        }
        for t in &c.naget.topics {
            all.push(SourceInfo { unfinished: offline::unfinished(self, &t.id), ..one(offline::source(&t.id), t.name.clone(), "Pages of the web about it, kept here", Sort::Topic, t.on, Access::Ready) });
        }
        for p in &c.naget.private {
            all.push(one(private::source(&p.name), p.title.clone(), "From your other computers, encrypted on the way", Sort::Private, p.on, Access::Ready));
        }
        let mut handed: Vec<&String> = n.keys().filter(|id| !id.contains(':') && !all.iter().any(|s| s.id == **id)).collect();
        handed.sort();
        let handed: Vec<_> = handed.into_iter().map(|id| one(id.clone(), self.ix.source_name(id), "Handed in by another program", Sort::Own, true, Access::Ready)).collect();
        all.extend(handed);
        Ok(all)
    }

    /// Takes a source out, with all that came from it.
    pub fn take_out(&self, id: &str) -> Result<usize> {
        anyhow::ensure!(self.board.stop(id, Duration::from_secs(60)), "This source is still being read. Try again in a moment.");
        let n = self.ix.remove_source(id)?;
        if let Some(site) = id.strip_prefix("web:") {
            self.crawler()?.forget(site)?;
        }
        self.bell.ring();
        self.tell_status();
        Ok(n)
    }

    pub fn status(&self) -> Result<Value> {
        let c = self.ix.config();
        // counted before what waits: one that comes in between is not to be told as ready. So are the pictures, for the words
        // in one wait for the word index from the moment it is read
        let (items, pictures) = (self.ix.items(), self.ix.store.unread()?);
        let (passages, vectors, words) = self.ix.store.waiting()?;
        let (state, why) = match self.meaning() {
            Some(m) => m.state(),
            None if c.meaning.with == "off" => ("off", String::new()),
            None => ("missing", String::new()),
        };
        // without a model there is nothing they wait for
        let vectors = if matches!(state, "off" | "missing") { 0 } else { vectors };
        let mut kinds: HashMap<Kind, u32> = HashMap::new();
        for (_, k, n) in self.ix.store.counts()? {
            *kinds.entry(k).or_default() += n;
        }
        let size = self.ix.size();
        Ok(json!({
            "items": items,
            "kinds": kinds.iter().map(|(k, n)| (k.id().to_string(), *n)).collect::<std::collections::BTreeMap<String, u32>>(),
            "passages": passages,
            "learned": self.ix.vectors().map_or(0, |v| v.len()),
            "waiting": {"vectors": vectors, "words": words, "pictures": pictures},
            "reading": self.board.reading(),
            "hold": self.hold().filter(|h| *h != "searching"),
            "model": {"state": state, "error": why, "download": self.model_files.now()},
            "size": {"texts": size[0], "words": size[1], "vectors": size[2], "pictures": size[3]},
            "settings_file": self.settings_file(),
            "app": self.host.listening.load(Ordering::Relaxed) > 0,
        }))
    }
}

/// The name of a model's vectors for others. It says nothing but when vectors can be compared.
fn space(name: &str) -> String {
    format!("crowler-{:016x}", crowler_core::model::hash64(&[name]))
}

const SESSIONS: &[&str] = &["claude-code", "codex", "hydor", "cursor", "copilot-chat", "gemini-cli", "opencode", "zed", "continue", "lm-studio", "aider"];

/// PDF and Office files met on websites.
struct Documents {
    tools: Arc<crowler_files::Tools>,
    of: std::sync::Weak<Engine>,
}
impl crowler_crawl::Documents for Documents {
    fn read(&self, bytes: &[u8], mime: &str, name: &str) -> Result<Vec<crowler_core::Part>> {
        let e = self.of.upgrade().ok_or_else(|| anyhow!("Crowler is closing."))?;
        let mut r = crowler_files::read_bytes(bytes, name, mime, &self.tools, &e.ix.config().indexing).context("this document cannot be read")?;
        // pictures inside it are left out: only its words count here
        r.parts.retain(|p| matches!(p, crowler_core::Part::Text { .. }));
        Ok(r.parts)
    }
}
