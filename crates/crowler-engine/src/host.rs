//! What only the app's own windows can do, asked of the app: open a page as a browser does, use a sign-in, read an
//! online account. The app listens for calls and answers each by its number; without the app they fail at once, and
//! while it is still starting they wait for it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use crowler_core::config::Account;
use crowler_core::on_the_web;
use crowler_core::source::{Done, Sink};
use crowler_crawl::{Cookies, Rendered, Renderer, Url};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::batch::Batch;
use crate::engine::Engine;

/// How the user's computer is doing, as the app sees it.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Around {
    pub on_battery: bool,
    /// Seconds since a key or the mouse was touched, told when it goes past two minutes and when somebody is back.
    pub idle: u64,
    pub locked: bool,
    /// The search window is open.
    pub open: bool,
}

/// An app that does not listen after this long is not coming any more.
const STARTING: Duration = Duration::from_secs(120);

pub struct Host {
    calls: broadcast::Sender<String>,
    waiting: Mutex<HashMap<u64, SyncSender<Value>>>,
    next: AtomicU64,
    /// How many apps listen.
    pub listening: AtomicUsize,
    /// Until when an app that does not listen yet is waited for.
    comes: Option<Instant>,
}

struct Call<'a> {
    host: &'a Host,
    id: u64,
    answers: Receiver<Value>,
}
impl Drop for Call<'_> {
    fn drop(&mut self) {
        self.host.waiting.lock().remove(&self.id);
    }
}

impl Host {
    /// `comes`: an app has just started this, and listens in a moment.
    pub fn new(comes: bool) -> Host {
        Host { calls: broadcast::channel(256).0, waiting: Mutex::default(), next: AtomicU64::new(1), listening: AtomicUsize::new(0), comes: comes.then(|| Instant::now() + STARTING) }
    }

    pub fn listen(&self) -> broadcast::Receiver<String> {
        self.calls.subscribe()
    }
    /// An answer from the app. False when nobody waits for it any more.
    pub fn answer(&self, id: u64, v: Value) -> bool {
        let to = self.waiting.lock().get(&id).cloned();
        to.is_some_and(|t| t.send(v).is_ok())
    }

    fn call(&self, what: Value) -> Result<Call<'_>> {
        while self.listening.load(Ordering::Relaxed) == 0 {
            if self.comes.is_none_or(|until| Instant::now() > until) {
                bail!("The Crowler app has to be open for this.");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (to, answers) = sync_channel(4);
        self.waiting.lock().insert(id, to);
        let c = Call { host: self, id, answers };
        let mut what = what;
        what["call"] = json!(id);
        self.calls.send(what.to_string()).context("The Crowler app has to be open for this.")?;
        Ok(c)
    }
    /// Asks for one thing, and waits for it.
    pub fn one(&self, what: Value, patience: Duration) -> Result<Value> {
        let c = self.call(what)?;
        let v = c.answers.recv_timeout(patience).context("The app did not answer in time.")?;
        match v["error"].as_str() {
            Some(e) => bail!("{e}"),
            None => Ok(v),
        }
    }

    /// Has the app read an online account: it hands in batches until it is done.
    pub fn account(&self, e: &Engine, a: &Account, key: &str, out: &mut dyn Sink) -> Result<Done> {
        let c = self.call(json!({"do": "account", "account": a, "key": key, "cursor": out.cursor()}))?;
        let mut last = Instant::now();
        loop {
            let v = match c.answers.recv_timeout(Duration::from_secs(1)) {
                Ok(v) => v,
                Err(RecvTimeoutError::Timeout) => {
                    if out.stop() {
                        _ = self.calls.send(json!({"do": "stop", "call": c.id}).to_string());
                        return Ok(Done::Part);
                    }
                    if last.elapsed() > Duration::from_secs(300) || self.listening.load(Ordering::Relaxed) == 0 {
                        bail!("Reading this account stopped half way. It goes on next time.");
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => bail!("The app did not answer."),
            };
            last = Instant::now();
            let mut b: Batch = serde_json::from_value(v).context("the app handed in something Crowler cannot read")?;
            b.items.iter_mut().filter(|i| !on_the_web(&i.url)).for_each(|i| i.url.clear());
            let (error, end, cursor) = (b.error.take(), b.end(), b.cursor.take());
            b.take(e, out)?;
            if let Some(c) = cursor {
                out.set_cursor(&c);
            }
            if let Some(e) = error {
                bail!("{e}");
            }
            if let Some(d) = end {
                return Ok(d);
            }
        }
    }
}

/// The app's hidden windows, for websites that need one.
pub struct Windows(pub std::sync::Weak<Engine>);

impl Renderer for Windows {
    fn render(&self, url: &Url, profile: &str, want_picture: bool) -> Result<Rendered> {
        let e = self.0.upgrade().context("Crowler is closing.")?;
        let v = e.host.one(json!({"do": "render", "url": url.as_str(), "profile": profile, "picture": want_picture}), Duration::from_secs(60))?;
        Ok(Rendered {
            html: v["html"].as_str().unwrap_or_default().into(),
            address: v["url"].as_str().and_then(|u| Url::parse(u).ok()).unwrap_or(url.clone()),
            picture: v["picture"].as_str().and_then(|p| base64::engine::general_purpose::STANDARD.decode(p).ok()),
        })
    }
}

impl Cookies for Windows {
    fn for_address(&self, profile: &str, url: &Url) -> Result<Vec<(String, String)>> {
        let e = self.0.upgrade().context("Crowler is closing.")?;
        let v = e.host.one(json!({"do": "cookies", "url": url.as_str(), "profile": profile}), Duration::from_secs(10))?;
        Ok(v["cookies"].as_array().into_iter().flatten().filter_map(|c| Some((c[0].as_str()?.to_string(), c[1].as_str()?.to_string()))).collect())
    }
    fn agent(&self, profile: &str) -> Result<String> {
        let e = self.0.upgrade().context("Crowler is closing.")?;
        let v = e.host.one(json!({"do": "agent", "profile": profile}), Duration::from_secs(10))?;
        Ok(v["agent"].as_str().unwrap_or_default().into())
    }
}

/// Counts an app that listens, for as long as it does.
pub struct Listening(pub std::sync::Arc<Engine>);
impl Listening {
    pub fn new(e: std::sync::Arc<Engine>) -> Listening {
        e.host.listening.fetch_add(1, Ordering::Relaxed);
        Listening(e)
    }
}
impl Drop for Listening {
    fn drop(&mut self) {
        self.0.host.listening.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Set when Crowler should end.
#[derive(Default)]
pub struct Ending(AtomicBool);
impl Ending {
    pub fn now(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
