//! The reading of a site: what to read next, what became of each page, and when to come back.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use crowler_core::config::Site;
use crowler_core::source::Sink;
use crowler_core::store::damaged;
use crowler_core::{Found, Kind, Media, Millis, Part, now};
use crowler_page::{self as page, From, Link, Page, Shown};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

use crate::address::{self, Named, Pattern, Scope, Traps};
use crate::net::{self, Known, Net, Pace, RobotsKept, Signed, Since, Trouble, Want};
use crate::state::{self, List, Row1, Stand, State};
use crate::{ASKS_TO_SIGN_IN, Changed, Failed, Rendered, Report, Status, Tools, lists, pictures, text};

const HOUR: Millis = 3_600_000;
const DAY: Millis = 24 * HOUR;
/// Raised when pages are read in a new way, so that all are read again.
const WAY: u32 = 4;
/// Single pages read at the same time. Most are of different websites; those of the same one still take turns.
const SINGLES: usize = 6;

pub struct Crawler {
    dir: PathBuf,
    tools: Tools,
    runtime: tokio::runtime::Runtime,
    pace: Arc<Pace>,
    robots: Arc<RobotsKept>,
    /// Sites being read now.
    busy: Mutex<HashSet<String>>,
}

impl Crawler {
    pub fn new(dir: &Path, tools: Tools) -> Result<Crawler> {
        std::fs::create_dir_all(dir).context("the folder for websites could not be made")?;
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 4);
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(threads).thread_name("crowler-crawl").enable_all().build()?;
        Ok(Crawler { dir: dir.to_path_buf(), tools, runtime, pace: Default::default(), robots: Default::default(), busy: Default::default() })
    }

    fn file(&self, site: &str) -> PathBuf {
        // ids are ours, but a name that could leave the folder never becomes a path
        let plain = !site.is_empty() && site.len() <= 64 && site.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
        self.dir.join(if plain { format!("{site}.sqlite") } else { format!("x{:016x}.sqlite", text::hash(site) as u64) })
    }

    fn known_state(&self, site: &str) -> Option<State> {
        let f = self.file(site);
        f.exists().then(|| State::open(&f).ok()).flatten()
    }

    /// Reads what is due of a site, and hands it to `out`. With `force` every page is looked at now (a site is still
    /// asked first whether anything changed). Call it from a thread of its own; several sites can be read at once.
    pub fn crawl(&self, site: &Site, out: &mut dyn Sink, force: bool) -> Result<Report> {
        if !site.on {
            return Ok(Report::default());
        }
        if site.id.is_empty() {
            bail!("This website has no id.");
        }
        let starts = starts(site);
        for s in site.start.iter().filter(|s| address::typed(s).is_none()) {
            out.warn(format!("“{s}” is not a web address. It should look like https://example.com."));
        }
        if starts.is_empty() {
            bail!("This website has no address to start from.");
        }
        if !self.busy.lock().insert(site.id.clone()) {
            bail!("This website is being read already.");
        }
        // taken off the list however the reading ends
        struct Off<'a>(&'a Mutex<HashSet<String>>, &'a str);
        impl Drop for Off<'_> {
            fn drop(&mut self) {
                self.0.lock().remove(self.1);
            }
        }
        let _off = Off(&self.busy, &site.id);
        self.reading(site, starts, out, force)
    }

    fn reading(&self, site: &Site, starts: Vec<Url>, out: &mut dyn Sink, force: bool) -> Result<Report> {
        let file = self.file(&site.id);
        // what is remembered of a site only saves work: when it is damaged, the site is read as if for the first time
        let state = State::open(&file).or_else(|e| if damaged(&e) { state::remove(&file).and_then(|()| State::open(&file)) } else { Err(e) })?;
        let began = Instant::now();
        let r = self.runtime.block_on(async {
            let c = Arc::new(self.ctx(site, &starts, state).await?);
            let mut run = Run::new(c, out, starts, force)?;
            run.all().await?;
            let mut r = run.report;
            r.ms = began.elapsed().as_millis() as u64;
            Ok(r)
        });
        if r.as_ref().is_err_and(damaged) {
            _ = state::remove(&file);
        }
        r
    }

    async fn ctx(&self, site: &Site, starts: &[Url], state: State) -> Result<Ctx> {
        let known = Known {
            local: Default::default(),
            #[cfg(test)]
            pretend: self.tools.pretend.clone(),
        };
        // An address in the user's own network is fine when they typed it. One that was public when they did, and
        // has moved there since, is not what they meant.
        for s in starts {
            let Some(host) = s.host_str() else { continue };
            #[cfg(test)]
            if self.tools.pretend.contains_key(host) {
                continue;
            }
            let key = format!("local:{host}");
            let before = state.kv(&key)?;
            if let Some(local) = Known::is_local(s).await {
                if before.is_empty() {
                    state.set_kv(&key, if local { "1" } else { "0" })?;
                }
                if local && before != "0" {
                    known.local.lock().insert(host.to_string());
                }
            } else if before == "1" {
                known.local.lock().insert(host.to_string());
            }
        }
        let signed = match (&self.tools.cookies, site.signed_in.is_empty()) {
            (_, true) => None,
            (Some(c), _) => Some(Signed { cookies: c.clone(), profile: site.signed_in.clone(), home: starts[0].clone() }),
            (None, _) => bail!("This website is read signed in, and Crowler's windows are not there to ask for the sign-in."),
        };
        let agent = signed.as_ref().map(|s| s.cookies.agent(&s.profile)).transpose()?.filter(|a| !a.is_empty()).unwrap_or_else(|| self.tools.agent.clone());
        let limits = self.tools.limits.clone();
        let net = Net {
            client: Net::client(&known, &limits, &agent)?,
            known,
            pace: self.pace.clone(),
            robots: self.robots.clone(),
            limits: limits.clone(),
            agent,
            pause: Duration::from_millis(site.pause_ms),
            mind: site.robots,
            signed,
        };
        let patterns = |v: &[String]| v.iter().filter_map(|p| Pattern::new(p)).collect::<Vec<_>>();
        let mut sites: HashSet<String> = starts.iter().map(address::site_of).collect();
        // where a start address sends its visitors is the site, too
        sites.extend(state.kv("sites")?.lines().map(String::from));
        let scope = Scope { sites, keep: patterns(&site.keep), skip: patterns(&site.skip) };
        Ok(Ctx { net, site: site.clone(), scope: Mutex::new(Arc::new(scope)), tools: self.tools.clone(), state, in_use: Default::default(), renders: Semaphore::new(limits.renders.max(1)), shrinks: Semaphore::new(3) })
    }

    /// When to read a site again: now, for one never read. None for one switched off.
    pub fn due(&self, site: &Site) -> Option<Millis> {
        if !site.on || starts(site).is_empty() {
            return None;
        }
        let Some(s) = self.known_state(&site.id) else { return Some(now()) };
        let when = || -> Result<Millis> {
            let (last, until) = (s.number("last_read")?, s.number("until")?);
            let way = way(site, &self.tools);
            if s.kv("way")? != way || s.any_other_way(state::mark(&way))? || wants_more(&s, site)? {
                return Ok(now().max(until));
            }
            let room = s.count(Stand::Kept)? < site.pages as u64;
            let next = if room && s.count(Stand::Waiting)? > 0 {
                now()
            } else {
                // not back within the hour for a single page
                s.next_due()?.unwrap_or(last + every(site)).max(last + HOUR)
            };
            Ok(next.max(until))
        };
        Some(when().unwrap_or_else(|_| now()))
    }

    /// Whether all start addresses of a site are on the open internet, for one that was not named by the user. If so, it
    /// is read only there from now on, wherever its name may lead later.
    pub fn only_public(&self, site: &Site) -> Result<bool> {
        let starts = starts(site);
        for s in &starts {
            let Some(local) = self.runtime.block_on(Known::is_local(s)) else { bail!("The website {} cannot be found.", s.host_str().unwrap_or_default()) };
            if local {
                return Ok(false);
            }
        }
        let state = State::open(&self.file(&site.id))?;
        for s in &starts {
            state.set_kv(&format!("local:{}", s.host_str().unwrap_or_default()), "0")?;
        }
        Ok(!starts.is_empty())
    }

    /// Drops all that is remembered of a site. Its pages in the index are the caller's to drop.
    pub fn forget(&self, site: &str) -> Result<()> {
        if self.busy.lock().contains(site) {
            bail!("This website is being read. Stop that first.");
        }
        state::remove(&self.file(site))
    }

    pub fn status(&self, site: &str) -> Result<Status> {
        let Some(s) = self.known_state(site) else { return Ok(Status::default()) };
        let some = |n: Millis| (n > 0).then_some(n);
        let mut left: HashMap<String, u64> = HashMap::new();
        for r in s.left_out()? {
            *left.entry(r.why).or_default() += 1;
        }
        let mut left_out: Vec<(String, u64)> = left.into_iter().collect();
        left_out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        Ok(Status {
            kept: s.count(Stand::Kept)?,
            waiting: s.count(Stand::Waiting)?,
            last_read: some(s.number("last_read")?),
            signed_out: s.kv("signed_out")? == "1",
            wait_until: some(s.number("until")?).filter(|t| *t > now()),
            failed: s.failed()?.into_iter().map(|r| Failed { address: r.address, reason: r.why, at: r.read_at, again: r.due, kept: r.stand == Stand::Kept }).collect(),
            changed: s.changed()?.into_iter().map(|r| Changed { address: r.address, title: r.title, at: r.changed_at.unwrap_or(0), times: r.changes }).collect(),
            left_out,
        })
    }

    /// Reads one page, for a bookmark: its text, without pictures. `profile` is empty for a visitor.
    pub fn read_page(&self, url: &str, profile: &str) -> Result<Found> {
        self.one(url, profile, None)
    }

    /// The same with its pictures, kept in `out` (nothing else of `out` is used).
    pub fn read_page_with(&self, url: &str, profile: &str, out: &mut dyn Sink) -> Result<Found> {
        self.one(url, profile, Some(out))
    }

    /// Reads many single pages as a visitor, several at a time. `each` gets one as soon as it is here, with `out`,
    /// where its pictures are kept, and says whether to go on.
    pub fn read_pages(&self, urls: &[String], out: &mut dyn Sink, mut each: impl FnMut(&mut dyn Sink, &str, Result<Found>) -> Result<bool>) -> Result<()> {
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            let (to, from) = mpsc::sync_channel(SINGLES);
            for _ in 0..SINGLES.min(urls.len()) {
                let (to, next) = (to.clone(), &next);
                s.spawn(move || {
                    while let Some(u) = urls.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if to.send((u, self.runtime.block_on(self.single(u, "", true)))).is_err() {
                            return;
                        }
                    }
                });
            }
            drop(to);
            // when this ends early, each thread still finishes the page it is at
            for (u, got) in from {
                let got = got.and_then(|g| Ok(found(&g.c, &g.at, *g.read, &Row1::default(), false, Some(out))?.0));
                if !each(out, u, got)? {
                    break;
                }
            }
            Ok(())
        })
    }

    /// Whether the internet can be reached at all: then it knows this name, which was made for examples.
    pub fn online(&self) -> bool {
        let ask = async { tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host(("example.com", 80))).await };
        self.runtime.block_on(ask).is_ok_and(|r| r.is_ok_and(|mut a| a.next().is_some()))
    }

    fn one(&self, url: &str, profile: &str, out: Option<&mut dyn Sink>) -> Result<Found> {
        let g = self.runtime.block_on(self.single(url, profile, out.is_some()))?;
        Ok(found(&g.c, &g.at, *g.read, &Row1::default(), false, out)?.0)
    }

    async fn single(&self, url: &str, profile: &str, pictures: bool) -> Result<Single> {
        let u = address::typed(url).ok_or(Trouble::NotAnAddress)?;
        let site = Site { id: "pages".into(), signed_in: profile.into(), pictures, screenshots: false, pause_ms: 250, ..Default::default() };
        let c = Arc::new(self.ctx(&site, std::slice::from_ref(&u), State::open(Path::new(":memory:"))?).await?);
        let row = Row1 { address: u.to_string(), named: true, own: true, ..Default::default() };
        let got = read_one(c.clone(), row).await;
        match got.what {
            What::Read(read) => Ok(Single { c, at: got.at.unwrap_or(u), read }),
            What::LeftOut(why) => bail!(why),
            What::Missing => bail!(Trouble::Status(404)),
            What::Trouble(t) => bail!(t),
            What::List(_) => bail!("This is a list of pages for programs, not a page."),
            What::Same | What::Double(_) => bail!(Trouble::Broken),
        }
    }
}

fn starts(site: &Site) -> Vec<Url> {
    let mut seen = HashSet::new();
    site.start.iter().filter_map(|s| address::typed(s)).filter(|u| seen.insert(u.clone())).collect()
}

/// What of the settings changes how pages are found and read: when it differs, all are read again.
fn way(s: &Site, t: &Tools) -> String {
    json!([WAY, s.start, s.keep, s.skip, s.depth, s.robots, s.javascript, s.pictures, s.screenshots, s.signed_in.is_empty(), t.renderer.is_some(), t.documents.is_some()]).to_string()
}

fn every(site: &Site) -> Millis {
    (site.every_hours as Millis * HOUR).clamp(HOUR, 30 * DAY)
}

/// Whether there is room for more pages than are known, though more were found once and dropped for want of room.
fn wants_more(s: &State, site: &Site) -> Result<bool> {
    Ok(s.kv("trimmed")? == "1" && s.count(Stand::Kept)? + s.count(Stand::Waiting)? < site.pages as u64)
}

/// What one page's reading needs, shared by all that are under way.
struct Ctx {
    net: Net,
    site: Site,
    scope: Mutex<Arc<Scope>>,
    tools: Tools,
    state: State,
    /// Numbers of the pictures that kept pages show. Others may be gone from where they were kept.
    in_use: Mutex<HashSet<i64>>,
    renders: Semaphore,
    shrinks: Semaphore,
}

impl Ctx {
    fn scope(&self) -> Arc<Scope> {
        self.scope.lock().clone()
    }
    fn signed(&self) -> bool {
        self.net.signed.is_some()
    }
    fn can_render(&self) -> bool {
        self.tools.renderer.is_some()
    }

    async fn render(&self, u: &Url, picture: bool) -> Result<Rendered, Trouble> {
        let Some(r) = self.tools.renderer.clone() else { return Err(Trouble::Tool("There is nothing here to open it with.".into())) };
        let _turn = self.renders.acquire().await.map_err(|_| Trouble::Broken)?;
        if let Err(wait) = self.net.pace.turn(u, self.net.pause, false, self.net.limits.patience).await {
            return Err(Trouble::Busy(now() + wait.as_millis() as Millis));
        }
        let (u, profile) = (u.clone(), self.site.signed_in.clone());
        match tokio::task::spawn_blocking(move || r.render(&u, &profile, picture)).await {
            Ok(Ok(r)) => Ok(r),
            _ => Err(Trouble::Tool("The page could not be opened in a window of Crowler.".into())),
        }
    }
}

/// What became of a page asked for.
enum What {
    /// Not changed.
    Same,
    Read(Box<Read>),
    /// Another address is the right one for it.
    Double(Url),
    LeftOut(String),
    /// Not there.
    Missing,
    /// A feed (true) or a sitemap.
    List(bool),
    Trouble(Trouble),
}

/// A page read for itself, not as part of a site.
struct Single {
    c: Arc<Ctx>,
    at: Url,
    read: Box<Read>,
}

struct Got {
    row: Row1,
    /// Where it was found in the end, when it was found.
    at: Option<Url>,
    what: What,
    links: Vec<Link>,
    feeds: Vec<Url>,
    bytes: u64,
    etag: String,
    last_modified: String,
    code: i8,
    needs_code: bool,
}

/// A page as read, before its pictures are handed in.
struct Read {
    page: Page,
    kind: Kind,
    mime: String,
    size: u64,
    words: i64,
    shown: i64,
    bare: i64,
    marks: String,
    pictures: Vec<Picture>,
    shot: Option<pictures::Small>,
    parts: Option<Vec<Part>>,
    /// Something could not be fetched just now, so it is not to be asked "changed since?" next time.
    partly: bool,
    last_modified: String,
}

/// A picture of a page on its way into the index.
struct Picture {
    shown: Shown,
    /// The number of its address; 0 for one written in the page itself.
    id: i64,
    /// The name it is kept under already, or the picture.
    kept: Result<String, pictures::Small>,
}

async fn read_one(c: Arc<Ctx>, row: Row1) -> Got {
    let mut got = Got { at: None, what: What::Trouble(Trouble::NotAnAddress), links: vec![], feeds: vec![], bytes: 0, etag: String::new(), last_modified: String::new(), code: row.code, needs_code: false, row };
    let Ok(u) = Url::parse(&got.row.address) else { return got };
    got.what = match read(&c, u, &mut got).await {
        Ok(w) => w,
        Err(t) => What::Trouble(t),
    };
    got
}

async fn read(c: &Arc<Ctx>, start: Url, got: &mut Got) -> Result<What, Trouble> {
    if c.signed() && address::changes_something(&start, "") {
        return Err(Trouble::Acts);
    }
    let scope = c.scope();
    let (named, signed) = (got.row.named, c.signed());
    let about_that = address::signs_in(&start);
    let may = move |to: &Url| {
        if signed && !about_that && address::signs_in(to) {
            Err(Trouble::SignedOut)
        } else if scope.skips(to) || !(named || scope.has(to)) {
            Err(Trouble::Elsewhere)
        } else {
            Ok(())
        }
    };
    // a page that needs its own code can change while its frame stays the same
    let since = if got.row.code == 1 { Since::default() } else { Since { etag: got.row.etag.clone(), last_modified: got.row.last_modified.clone() } };
    let mut u = start.clone();
    for _ in 0..4 {
        let since = if u == start { since.clone() } else { Since::default() };
        let a = c.net.get(&u, Want::Page, &since, &may).await?;
        let at = a.address.clone().unwrap_or(u.clone());
        got.at = Some(at.clone());
        got.bytes += a.body.len() as u64;
        match a.status {
            200 => {}
            304 => return Ok(What::Same),
            404 | 410 => return Ok(What::Missing),
            401 if signed => return Err(Trouble::SignedOut),
            s => return Err(Trouble::Status(s)),
        }
        got.etag = a.etag.clone();
        got.last_modified = a.last_modified.clone();
        if net::document(&a.mime) {
            return document(c, &at, a, got).await;
        }
        let xml = a.mime.contains("xml") && a.mime != "application/xhtml+xml";
        if xml || a.mime.is_empty() || a.body.trim_ascii_start().starts_with(b"<?xml") || at.path().ends_with(".txt") {
            if lists::feed(&a.body, &at).is_some() {
                return Ok(What::List(true));
            }
            if lists::sitemap(&a.body).is_ok() {
                return Ok(What::List(false));
            }
            if xml {
                return Ok(What::LeftOut("It holds data for programs, nothing to read.".into()));
            }
        }
        if !net::readable(&a.mime) {
            return Ok(What::LeftOut("It is a file that is not read here (a picture, a sound, a program).".into()));
        }
        let html = text::decode(&a.body, a.charset.as_deref());
        let is_html = a.mime.contains("html") || (a.mime.is_empty() && html.contains('<'));
        let mut p = if is_html { page::read(&html, &at) } else { page::plain(&html, &at) };
        if let Some(to) = p.refresh.take().map(|t| address::tidy(&t))
            && to != at
            && p.text_len() < 400
        {
            may(&to)?;
            u = to;
            continue;
        }
        let mind = c.site.robots;
        let nofollow = mind && (p.nofollow || a.nofollow);
        got.feeds = std::mem::take(&mut p.feeds);

        // its own code, where it is empty without it
        let wanted = match c.site.javascript.as_str() {
            "always" => is_html,
            "never" => false,
            _ => p.shell && got.row.code != -1,
        };
        let mut shot = None;
        let mut partly = false;
        if wanted && c.can_render() {
            match c.render(&at, c.site.screenshots).await {
                Ok(r) => {
                    let q = page::read(&r.html, &r.address);
                    let fits = r.address == at || may(&address::tidy(&r.address)).is_ok();
                    if signed && (address::signs_in(&r.address) || (q.asks_password && q.text_len() < 600)) {
                        return Err(Trouble::SignedOut);
                    }
                    partly = c.site.screenshots && r.picture.is_none();
                    shot = r.picture;
                    if fits && (q.text_len() > p.text_len() || q.links.len() > p.links.len()) {
                        got.code = 1;
                        p = Page { canonical: p.canonical.or(q.canonical.clone()), noindex: p.noindex || q.noindex, ..q };
                    } else {
                        got.code = -1;
                    }
                }
                // an empty frame says nothing: what is known of the page stays, and it is tried again
                Err(t) if p.shell || got.row.code == 1 => return Err(t),
                Err(_) => partly = true,
            }
        } else if wanted {
            got.needs_code = true;
        }
        got.links = if nofollow { vec![] } else { std::mem::take(&mut p.links) };
        if mind {
            got.links.retain(|l| !l.nofollow);
        }
        if p.asks_password && p.text_len() < 600 {
            if signed {
                return Err(Trouble::SignedOut);
            }
            return Ok(What::LeftOut(ASKS_TO_SIGN_IN.into()));
        }
        if mind && (p.noindex || a.noindex) {
            return Ok(What::LeftOut("The page asks not to be indexed.".into()));
        }
        if let Some(to) = p.canonical.take().filter(|to| *to != at && !got.row.own && may(to).is_ok() && believable(&at, to)) {
            if !alike(&at, &to) {
                return Ok(What::Double(to));
            }
            // the same page but for a parameter or a slash: no need to ask for it twice
            got.at = Some(to);
            (got.etag, got.last_modified) = Default::default();
        }
        if p.parts.is_empty() && p.pictures.is_empty() && p.about.is_empty() {
            return Ok(What::LeftOut("There is nothing to read on it.".into()));
        }
        if p.text_len() < 200 && !p.about.is_empty() && !p.parts.iter().any(|(_, t)| t.contains(&p.about)) {
            p.parts.insert(0, (String::new(), p.about.clone()));
        }

        let title = p.title.trim_start_matches(|c: char| c == '(' || c == ')' || c.is_ascii_digit()).trim();
        let all = std::iter::once(title).chain(p.parts.iter().filter(|p| p.0 != page::DETAILS).flat_map(|(h, t)| [h.as_str(), t.as_str()])).collect::<Vec<_>>().join("\n");
        let words = text::hash(&text::lasting(&all));
        if !c.site.pictures {
            p.pictures.clear();
        }
        let shown = p.pictures.iter().filter(|s| !s.social).map(|s| name_of(&s.from)).collect::<Vec<_>>().join("\n");
        let shown = if shown.is_empty() { 0 } else { text::hash(&shown) };
        let marks = marks(&p.details);
        if words == got.row.words && shown == got.row.shown && got.row.version.get(READ..) == Some(&marks) && !got.row.partly && got.row.stand == Stand::Kept && got.at.as_ref().is_some_and(|a| a.as_str() == got.row.address) {
            if partly {
                (got.etag, got.last_modified) = Default::default();
            }
            return Ok(What::Same);
        }
        let shown_here = std::mem::take(&mut p.pictures);
        let (kept, missed) = pictures_of(c, shown_here).await;
        partly |= missed;
        if c.site.screenshots && shot.is_none() && is_html && !wanted && c.can_render() {
            shot = c.render(&at, true).await.ok().and_then(|r| r.picture);
            partly |= shot.is_none();
        }
        let shot = match shot {
            Some(b) => shrink(c, b).await.ok().flatten(),
            None => None,
        };
        if partly {
            (got.etag, got.last_modified) = Default::default();
        }
        let bare = state::short(&text::without_numbers(&all));
        let mime = if a.mime.is_empty() { "text/html".into() } else { a.mime };
        return Ok(What::Read(Box::new(Read { page: p, kind: Kind::Page, mime, size: a.body.len() as u64, words, shown, bare, marks, pictures: kept, shot, parts: None, partly, last_modified: a.last_modified })));
    }
    Err(Trouble::TooManyHops)
}

/// A page may name another as the right one. That it is the home page, for one further in, is a common mistake.
fn believable(at: &Url, to: &Url) -> bool {
    to.path().len() > 1 || to.query().is_some() || at.path().len() <= 1 || at.path().starts_with("/index.")
}
fn alike(a: &Url, b: &Url) -> bool {
    address::site_of(a) == address::site_of(b) && a.path().trim_end_matches('/') == b.path().trim_end_matches('/')
}

fn name_of(f: &From) -> String {
    match f {
        From::Web(u) => page::picture_stem(u),
        From::Inline(b) => format!("{:x}", xxhash_rust::xxh3::xxh3_64(b)),
    }
}

async fn document(c: &Arc<Ctx>, at: &Url, a: net::Answer, got: &mut Got) -> Result<What, Trouble> {
    if a.noindex && c.site.robots {
        return Ok(What::LeftOut("The page asks not to be indexed.".into()));
    }
    let Some(d) = c.tools.documents.clone() else { return Ok(What::LeftOut("It is a document, and there is nothing here to read it with.".into())) };
    let words = xxhash_rust::xxh3::xxh3_64(&a.body) as i64;
    if words == got.row.words && got.row.stand == Stand::Kept {
        return Ok(What::Same);
    }
    let (name, mime, size) = (page::last_name(at), a.mime.clone(), a.body.len() as u64);
    let parts = tokio::task::spawn_blocking({
        let (name, mime) = (name.clone(), mime.clone());
        move || d.read(&a.body, &mime, &name)
    })
    .await;
    let Ok(Ok(parts)) = parts else { return Err(Trouble::Tool("The document could not be read. It may be damaged or locked with a password.".into())) };
    let kind = match mime.as_str() {
        m if m.contains("sheet") || m.contains("excel") => Kind::Sheet,
        m if m.contains("presentation") || m.contains("powerpoint") => Kind::Slides,
        _ => Kind::Document,
    };
    let page = Page { title: name, ..Default::default() };
    Ok(What::Read(Box::new(Read { page, kind, mime, size, words, shown: 0, bare: words, marks: marks(&Default::default()), pictures: vec![], shot: None, parts: Some(parts), partly: false, last_modified: a.last_modified })))
}

async fn shrink(c: &Ctx, bytes: Vec<u8>) -> Result<Option<pictures::Small>> {
    let _turn = c.shrinks.acquire().await?;
    let (most, least, quality) = (c.tools.limits.picture_side, c.tools.limits.picture_least, c.tools.limits.picture_quality);
    tokio::task::spawn_blocking(move || pictures::shrink(&bytes, most, least, quality)).await?
}

/// Fetches the pictures of a page, each address once. Says whether one was missed that may be there later.
async fn pictures_of(c: &Arc<Ctx>, all: Vec<Shown>) -> (Vec<Picture>, bool) {
    let most = c.tools.limits.pictures;
    let mut out: Vec<(usize, Picture)> = vec![];
    let mut missed = false;
    // twice as many are looked at as are kept: some turn out to be small
    let mut left: VecDeque<(usize, Shown)> = all.into_iter().take(most * 2).enumerate().collect();
    let mut set: JoinSet<(usize, Shown, Result<Option<pictures::Small>, bool>)> = JoinSet::new();
    let mut waiting = 0;
    loop {
        while set.len() < 4 && out.len() + waiting < most {
            let Some((i, s)) = left.pop_front() else { break };
            let id = if let From::Web(u) = &s.from { state::number_of(u.as_str()) } else { 0 };
            if id != 0
                && let Ok(Some((name, pages))) = c.state.picture(id)
                && (name.is_empty() || c.in_use.lock().contains(&id))
            {
                // one picture for sharing on every page is the site's sign, not the page's
                if !name.is_empty() && !(s.social && pages >= 3) {
                    if s.social {
                        let _ = c.state.set_picture(id, &name);
                    }
                    out.push((i, Picture { shown: s, id, kept: Ok(name) }));
                }
                continue;
            }
            waiting += 1;
            let c = c.clone();
            set.spawn(async move {
                let bytes = match &s.from {
                    From::Inline(b) => Ok(b.clone()),
                    From::Web(u) => fetch_picture(&c, u).await,
                };
                let small = match bytes {
                    Ok(b) => Ok(shrink(&c, b).await.unwrap_or(None)),
                    Err(later) => Err(later),
                };
                (i, s, small)
            });
        }
        let Some(r) = set.join_next().await else { break };
        waiting -= 1;
        let Ok((i, s, small)) = r else { continue };
        let id = if let From::Web(u) = &s.from { state::number_of(u.as_str()) } else { 0 };
        match small {
            Ok(Some(p)) => out.push((i, Picture { shown: s, id, kept: Err(p) })),
            Err(true) => missed = true,
            // not worth keeping, or not there: not asked for again
            _ if id != 0 => {
                let _ = c.state.set_picture(id, "");
            }
            _ => {}
        }
    }
    out.sort_by_key(|o| o.0);
    (out.into_iter().map(|o| o.1).collect(), missed)
}

/// `Err(true)` when it may work later.
async fn fetch_picture(c: &Ctx, u: &Url) -> Result<Vec<u8>, bool> {
    let scope = c.scope();
    if scope.skips(u) || (c.signed() && address::changes_something(u, "")) {
        return Err(false);
    }
    match c.net.get(u, Want::Picture, &Since::default(), &|to: &Url| if page::unwanted_address(to) { Err(Trouble::Elsewhere) } else { Ok(()) }).await {
        Ok(a) if a.status == 200 && (a.mime.starts_with("image/") || a.mime.is_empty() || a.mime == "application/octet-stream" || a.mime == "binary/octet-stream") && !a.mime.contains("svg") => Ok(a.body),
        Ok(a) => Err(a.status >= 500),
        Err(t) => Err(t.passes()),
    }
}

/// The digits of a version (of sixteen) that stand for what one reads and sees on a page, and those up to which it goes on
/// with what it costs and when it is. The others stand for all else that it says for programs to read.
const READ: usize = 9;
const COSTS: usize = 12;

/// The digits for what a page says for programs to read: a new price is a change of the page, one rating more is none.
fn marks(d: &page::Details) -> String {
    let costs: Vec<String> = ["price", "price_to", "currency", "stock", "starts", "status"].iter().filter_map(|k| d.facts.get(*k)).map(Value::to_string).collect();
    let all = json!([d.facts, d.things]).to_string();
    format!("{:03x}{:04x}", text::hash(&costs.join("\n")) as u64 & 0xfff, text::hash(&all) as u64 & 0xffff)
}
/// Whether a page changed for those who read it. What it costs cannot be told for one that was read in another way.
fn differs(before: &str, now: &str, other_way: bool) -> bool {
    !before.is_empty() && (before.get(..READ) != now.get(..READ) || !other_way && before.get(READ..COSTS) != now.get(READ..COSTS))
}

/// The item for the index, how many pictures were new, and the numbers of all it shows. New ones are kept through
/// `out`, which says under what name; without it pictures are left out.
fn found(c: &Ctx, at: &Url, r: Read, before: &Row1, other_way: bool, out: Option<&mut dyn Sink>) -> Result<(Found, u64, Vec<i64>)> {
    let p = r.page;
    let host = address::site_of(at);
    let place = [&c.site.name, &p.site, &host].into_iter().find(|s| !s.is_empty()).cloned().unwrap_or_default();
    let mut f = Found::new(r.kind, at.as_str(), p.title.clone());
    f.open = at.to_string();
    f.place = place;
    f.people = if p.author.is_empty() { vec![] } else { vec![p.author.clone()] };
    f.author = p.author;
    f.mime = r.mime;
    f.size = r.size;
    f.created = p.made;
    f.parts = r.parts.unwrap_or_else(|| p.parts.into_iter().map(|(h, t)| Part::at(t, h)).collect());
    let has_shot = r.shot.is_some() && out.is_some();
    let (mut kept, mut names, mut shows) = (0, vec![], vec![]);
    if let Some(out) = out {
        let mut keep = |s: &pictures::Small, read: bool| {
            kept += 1;
            let name = format!("{}/{}", c.site.id, s.name());
            if read { out.keep_read(&name, &s.webp) } else { out.keep(&name, &s.webp) }
        };
        if let Some(s) = &r.shot {
            // (what stands on it is the text of the page)
            f.parts.push(Part::Picture { media: keep(s, true)?, place: String::new(), words: p.title.clone(), page: true });
        }
        let mut seen = HashSet::new();
        for p in r.pictures {
            let media = match p.kept {
                Ok(name) => Media::Kept(name),
                Err(s) => keep(&s, false)?,
            };
            if let Media::Kept(name) = &media
                && p.id != 0
            {
                if c.in_use.lock().insert(p.id) {
                    c.state.set_picture(p.id, name)?;
                }
                shows.push(p.id);
            }
            let name = media.code();
            if seen.insert(name.clone()) {
                if !p.shown.social {
                    names.push(name);
                }
                f.parts.push(Part::Picture { media, place: p.shown.place, words: p.shown.words, page: false });
            }
        }
    }
    let seen = format!("{:016x}", text::hash(&format!("{}\n{}\n{has_shot}", r.words, names.join("\n"))) as u64);
    f.version = format!("{}{}", &seen[..READ], r.marks);
    // when it last changed: what we saw ourselves, else what the page or its server says
    let said = p.changed.or_else(|| page::read_date(&r.last_modified).filter(|t| *t < now() - HOUR)).or(p.made);
    f.modified = if before.stand == Stand::Kept && differs(&before.version, &f.version, other_way) { Some(p.changed.filter(|t| Some(*t) > before.modified).unwrap_or_else(now)) } else { before.modified.or(said) };
    let mut x = Map::new();
    let mut add = |k: &str, v: Value| {
        if !matches!(&v, Value::String(s) if s.is_empty()) && v != Value::Null {
            x.insert(k.into(), v);
        }
    };
    add("site", p.site.into());
    add("host", host.into());
    add("about", p.about.into());
    add("lang", p.lang.into());
    add("type", p.sort.into());
    add("icon", p.icon.map(String::from).into());
    if !p.details.facts.is_empty() {
        add("facts", p.details.facts.into());
    }
    f.details = p.details.things;
    f.extra = x;
    Ok((f, kept, shows))
}

type Next = Reverse<(u8, u32, Reverse<Millis>, u64, String)>;

struct Run<'a> {
    c: Arc<Ctx>,
    out: &'a mut dyn Sink,
    starts: Vec<Url>,
    /// The start addresses and where they lead to: what lies beneath them is what the user meant.
    parts: Vec<Url>,
    force: bool,
    report: Report,
    /// Known pages to look at again, and new ones.
    old: BinaryHeap<Next>,
    new: BinaryHeap<Next>,
    /// Every address known, with its distance from the start and its rank.
    known: HashMap<String, (u32, u8)>,
    /// Those that were gone, and when that was last seen.
    gone: HashMap<String, Millis>,
    /// Handed in or left alone in this reading.
    done: HashSet<String>,
    asked: HashSet<String>,
    begun: HashSet<String>,
    traps: Traps,
    year: i16,
    kept: u64,
    new_under_way: u64,
    /// Start pages on their way: what they show off is worth waiting for.
    starts_under_way: u64,
    waiting: u64,
    order: u64,
    /// Could not be reached, one after another.
    unreached: u32,
    ended: bool,
    /// The settings of this reading, as a hash.
    way: i64,
    /// More pages were found than there is room for, and most of them dropped.
    trimmed: bool,
}

impl<'a> Run<'a> {
    fn new(c: Arc<Ctx>, out: &'a mut dyn Sink, starts: Vec<Url>, force: bool) -> Result<Run<'a>> {
        let year = jiff::Timestamp::now().to_zoned(jiff::tz::TimeZone::UTC).year();
        let traps = Traps::new(c.site.pages);
        Ok(Run {
            c,
            out,
            parts: starts.clone(),
            starts,
            force,
            report: Report::default(),
            old: Default::default(),
            new: Default::default(),
            known: Default::default(),
            gone: Default::default(),
            done: Default::default(),
            asked: Default::default(),
            begun: Default::default(),
            traps,
            year,
            kept: 0,
            new_under_way: 0,
            starts_under_way: 0,
            waiting: 0,
            order: 0,
            unreached: 0,
            ended: false,
            way: 0,
            trimmed: false,
        })
    }

    fn base(&self) -> Millis {
        every(&self.c.site)
    }

    async fn all(&mut self) -> Result<()> {
        let until = self.c.state.number("until")?;
        if until > now() && !self.force {
            self.report.wait_until = Some(until);
            self.report.waiting = self.c.state.count(Stand::Waiting)?;
            return Ok(());
        }
        self.c.state.set_kv("until", "0")?;
        self.prepare()?;
        if self.c.site.depth > 0 {
            self.read_lists().await?;
        }
        self.pages().await?;
        let s = &self.c.state;
        s.set_kv("last_read", &now().to_string())?;
        s.set_kv("signed_out", if self.report.signed_out { "1" } else { "0" })?;
        if let Some(t) = self.report.wait_until {
            s.set_kv("until", &t.to_string())?;
        }
        let most = self.c.site.pages as u64;
        self.report.waiting = if self.kept < most { s.count(Stand::Waiting)? } else { 0 };
        // a full site needs only a few pages to fall back on when others vanish
        if self.kept >= most && s.trim((most / 5).max(100))? > 0 {
            s.set_kv("trimmed", "1")?;
        }
        s.rest()?;
        Ok(())
    }

    /// Brings what is remembered in line with the settings, and lines up what is due.
    fn prepare(&mut self) -> Result<()> {
        let c = self.c.clone();
        let s = &c.site;
        let way = way(s, &c.tools);
        let more = wants_more(&c.state, s)?;
        if c.state.kv("way")? != way || more {
            if more {
                c.state.forget_ways()?;
            }
            c.state.set_kv("trimmed", "")?;
            // lists are read whole again: other pages of them may be wanted now
            c.state.forget_lists()?;
            c.state.set_kv("way", &way)?;
        }
        self.way = state::mark(&way);
        self.trimmed = c.state.kv("trimmed")? == "1";
        c.state.begin()?;
        let scope = c.scope();
        let mut rows = c.state.all()?;

        // addresses to start from: new ones come in, old ones become pages like others
        let starts: Vec<String> = self.starts.iter().map(|u| u.to_string()).collect();
        for r in rows.iter_mut().filter(|r| r.rank == 0 && !starts.contains(&r.address)) {
            // where a start leads to stands in for it
            if !rows_lead(&c.state, &starts, &r.address)? {
                (r.rank, r.named, r.depth) = (2, false, r.depth.max(1));
                c.state.put(r)?;
            }
        }
        for a in &starts {
            match rows.iter_mut().find(|r| r.address == *a) {
                Some(r) if r.rank != 0 || !r.named || r.depth != 0 => {
                    (r.rank, r.named, r.depth) = (0, true, 0);
                    c.state.put(r)?;
                }
                Some(_) => {}
                None => {
                    let r = Row1 { address: a.clone(), rank: 0, named: true, ..Default::default() };
                    c.state.put(&r)?;
                    rows.push(r);
                }
            }
        }

        self.parts.extend(rows.iter().filter(|r| r.rank == 0 && !starts.contains(&r.address)).filter_map(|r| Url::parse(&r.address).ok()));

        // pages the settings no longer want
        let mut kept: Vec<Row1> = vec![];
        for r in std::mem::take(&mut rows) {
            let wanted = r.named || (r.depth <= s.depth && Url::parse(&r.address).is_ok_and(|u| scope.has(&u)));
            if wanted {
                kept.push(r);
                continue;
            }
            if r.stand == Stand::Kept {
                self.out.gone(&r.address);
                self.report.gone += 1;
            }
            c.state.drop_page(&r.address)?;
        }
        let mut rows = kept;
        let over = rows.iter().filter(|r| r.stand == Stand::Kept).count().saturating_sub(s.pages as usize);
        if over > 0 {
            let mut last: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].stand == Stand::Kept).collect();
            last.sort_by_key(|i| Reverse((!rows[*i].named, rows[*i].depth, rows[*i].nr)));
            for i in last.into_iter().take(over) {
                let r = &mut rows[i];
                self.out.gone(&r.address);
                self.report.gone += 1;
                *r = Row1 { nr: r.nr, address: r.address.clone(), depth: r.depth, rank: r.rank, ..Default::default() };
                c.state.put(r)?;
            }
        }

        // an index that was made anew knows none of them
        let mut lost = HashSet::new();
        for r in rows.iter().filter(|r| r.stand == Stand::Kept) {
            if self.out.version(&r.address).is_none() {
                lost.insert(r.address.clone());
            }
        }
        if !lost.is_empty() && lost.len() == rows.iter().filter(|r| r.stand == Stand::Kept).count() {
            c.state.forget_pictures()?;
        }

        *c.in_use.lock() = rows.iter().filter(|r| r.stand == Stand::Kept && !lost.contains(&r.address)).flat_map(|r| r.pictures.iter().copied()).collect();

        // pages due soon are taken along
        let soon = now() + (self.base() / 10).min(HOUR);
        for r in rows {
            self.known.insert(r.address.clone(), (r.depth, r.rank));
            if let Ok(u) = Url::parse(&r.address) {
                if !r.named {
                    self.traps.cut(&u, self.year);
                }
                if r.stand == Stand::Kept && r.bare != 0 {
                    self.traps.read(&u, r.bare);
                }
            }
            match r.stand {
                Stand::Kept => {
                    self.kept += 1;
                    if self.force || r.way != self.way || r.due <= soon || lost.contains(&r.address) {
                        self.line_up(&r);
                    }
                }
                Stand::Waiting => {
                    self.waiting += 1;
                    self.line_up(&r);
                }
                _ => {
                    if r.stand == Stand::Gone {
                        self.gone.insert(r.address.clone(), r.read_at.unwrap_or(0));
                    }
                    if self.force || r.way != self.way || r.due <= soon {
                        self.line_up(&r);
                    }
                }
            }
        }
        Ok(())
    }

    fn line_up(&mut self, r: &Row1) {
        if self.asked.insert(r.address.clone()) {
            self.push(r);
        }
    }

    /// Puts it in line, again if need be: it is read when its first turn comes.
    fn push(&mut self, r: &Row1) {
        self.order += 1;
        let next = Reverse((r.rank, r.depth, Reverse(r.listed.unwrap_or(0)), self.order, r.address.clone()));
        if r.stand == Stand::Kept { self.old.push(next) } else { self.new.push(next) }
    }

    /// Sitemaps and feeds: new pages, and which of the known ones changed.
    async fn read_lists(&mut self) -> Result<()> {
        let c = self.c.clone();
        let mut todo: VecDeque<List> = c.state.lists()?.into();
        let listed: HashSet<String> = todo.iter().map(|l| l.address.clone()).collect();
        let mut first: Vec<String> = vec![];
        let mut hosts = HashSet::new();
        for s in self.starts.clone().iter().filter(|s| hosts.insert(address::site_of(s))) {
            let named = c.net.robots_of(s).await.map(|r| r.sitemaps.clone()).unwrap_or_default();
            if named.is_empty() {
                first.extend(s.join("/sitemap.xml").map(String::from));
            }
            first.extend(named.iter().take(20).filter_map(|m| s.join(m).ok()).map(String::from));
        }
        todo.extend(first.into_iter().filter(|m| !listed.contains(m)).map(|address| List { address, ..Default::default() }));
        let mut seen: HashSet<String> = HashSet::new();
        // a site may split its sitemap into thousands: the first fifty of one reading are plenty, and five in a row
        // that name nothing of the part the user wants
        let (mut files, mut beside) = (0, 0);
        while let Some(l) = todo.pop_front() {
            if files >= 50 || beside >= 5 || self.out.stop() {
                break;
            }
            if !seen.insert(l.address.clone()) {
                continue;
            }
            files += 1;
            let (more, useful) = self.read_list(l).await?;
            beside = if useful { 0 } else { beside + 1 };
            todo.extend(more);
        }
        Ok(())
    }

    /// Whether a page is one the user surely meant: beneath a start address, or within `keep`. Who
    /// starts at one project of a site with thousands does not want the others; links may still lead to them.
    fn meant(&self, u: &Url) -> bool {
        let mut here = self.parts.iter().filter(|s| address::site_of(s) == address::site_of(u)).peekable();
        !self.c.site.keep.is_empty() || here.peek().is_none() || here.any(|s| address::beneath(s, u))
    }

    /// One sitemap or feed. Gives back the further ones it names, and false when it named only pages nobody meant.
    async fn read_list(&mut self, mut l: List) -> Result<(Vec<List>, bool)> {
        let c = self.c.clone();
        let Ok(u) = Url::parse(&l.address) else { return Ok((vec![], true)) };
        let since = Since { etag: l.etag.clone(), last_modified: l.last_modified.clone() };
        let a = match c.net.get(&u, Want::List, &since, &|_: &Url| Ok(())).await {
            Ok(a) if a.status == 200 => a,
            // not changed, not there, or not now: what is known stays
            _ => return Ok((vec![], true)),
        };
        self.report.bytes += a.body.len() as u64;
        (l.etag, l.last_modified, l.read_at) = (a.etag, a.last_modified, now());
        let mut more = vec![];
        let mut entries = if l.feed {
            let Some(e) = lists::feed(&a.body, a.address.as_ref().unwrap_or(&u)) else { return Ok((vec![], true)) };
            e
        } else {
            match lists::sitemap(&a.body) {
                Ok(lists::Sitemap::Pages(p)) => p,
                Ok(lists::Sitemap::More(m)) => {
                    let known: HashMap<String, Millis> = c.state.lists()?.into_iter().map(|l| (l.address, l.read_at)).collect();
                    // the parts that changed since, newest first
                    let mut m = m;
                    m.sort_by_key(|e| Reverse(e.changed));
                    more = m.into_iter().filter(|e| known.get(&e.address).is_none_or(|at| e.changed.is_none_or(|t| t > *at))).map(|e| List { address: e.address, ..Default::default() }).collect();
                    // the list itself is asked for in full each time: its parts change without it
                    (l.etag, l.last_modified) = Default::default();
                    vec![]
                }
                Err(_) => return Ok((vec![], true)),
            }
        };
        c.state.set_list(&l)?;
        entries.sort_by_key(|e| Reverse(e.changed));
        let map = state::short(&l.address);
        let scope = c.scope();
        let mut all = HashSet::new();
        let mut rows: Vec<Row1> = vec![];
        let room = (c.site.pages as usize * 4).max(1000);
        let lately = now() - 30 * DAY;
        let all_meant = l.named || (l.feed && self.meant(&u));
        let mut useful = entries.is_empty();
        for e in &entries {
            let Ok(to) = Url::parse(&e.address) else { continue };
            let to = address::tidy(&to);
            if !(l.named || scope.has(&to)) || scope.skips(&to) || !self.wants(&to) || !all.insert(to.to_string()) {
                continue;
            }
            if let Some(mut r) = self.known.contains_key(to.as_str()).then(|| c.state.get(to.as_str())).transpose()?.flatten() {
                let news = e.changed.is_some_and(|t| t > r.read_at.unwrap_or(0));
                if !l.feed {
                    (r.map, r.left_map) = (map, false);
                }
                r.listed = e.changed.or(r.listed);
                r.depth = r.depth.min(1);
                if news && r.stand == Stand::Waiting && r.rank > 1 && (l.feed || e.changed.is_some_and(|t| t > lately)) {
                    r.rank = 1;
                    self.push(&r);
                } else if news && r.stand != Stand::Waiting {
                    r.due = now();
                    r.rank = r.rank.min(1);
                    if r.stand == Stand::Gone {
                        (r.stand, r.misses) = (Stand::Waiting, 0);
                    }
                    self.line_up(&r);
                }
                rows.push(r);
                useful = true;
            } else if !all_meant && !self.meant(&to) {
                continue;
            } else if self.waiting < room as u64 {
                useful = true;
                let r = Row1 {
                    address: to.to_string(),
                    depth: 1,
                    rank: if l.feed || e.changed.is_some_and(|t| t > lately) { 1 } else { 3 },
                    named: l.named,
                    listed: e.changed,
                    map: if l.feed { 0 } else { map },
                    ..Default::default()
                };
                self.known.insert(r.address.clone(), (1, r.rank));
                self.waiting += 1;
                self.line_up(&r);
                rows.push(r);
            }
        }
        if !l.feed && !entries.is_empty() {
            for mut r in c.state.of_map(map)? {
                if !all.contains(&r.address) {
                    r.left_map = true;
                    // it may be gone: look soon
                    r.due = r.due.min(now());
                    self.line_up(&r);
                    rows.push(r);
                }
            }
        }
        c.state.put_all(&rows)?;
        Ok((more, useful))
    }

    /// Whether an address may hold something that can be read here.
    fn wants(&self, u: &Url) -> bool {
        match address::named(u) {
            Named::Page => true,
            Named::Document => self.c.tools.documents.is_some(),
            Named::Other => false,
        }
    }

    fn next(&mut self) -> Result<Option<Row1>> {
        loop {
            let room = self.kept + self.new_under_way < self.c.site.pages as u64;
            let from_new = match (self.old.peek(), self.new.peek()) {
                // both are turned round, so the greater comes first
                (Some(o), Some(n)) => room && n > o,
                (None, Some(_)) => room,
                _ => false,
            };
            if from_new && self.starts_under_way > 0 && self.new.peek().is_some_and(|Reverse((rank, ..))| *rank >= 2) {
                return Ok(None);
            }
            let Some(Reverse((.., a))) = (if from_new { self.new.pop() } else { self.old.pop() }) else { return Ok(None) };
            if self.done.contains(&a) || !self.begun.insert(a.clone()) {
                continue;
            }
            let Some(mut r) = self.c.state.get(&a)? else { continue };
            if from_new && r.rank >= 2 && !r.named && r.depth > self.c.site.depth {
                continue;
            }
            // the index is what counts: what it does not have is read whole
            let has = r.stand == Stand::Kept && self.out.version(&a).is_some_and(|v| v == r.version);
            if !has || r.way != self.way {
                (r.etag, r.last_modified, r.words, r.code) = Default::default();
            }
            if from_new && !r.named && r.stand == Stand::Waiting && Url::parse(&a).is_ok_and(|u| self.traps.spent(&u)) {
                self.waiting = self.waiting.saturating_sub(1);
                self.left_out(&mut r, "It is one of a series that goes on without saying anything new.", "")?;
                self.c.state.put(&r)?;
                continue;
            }
            self.new_under_way += (r.stand != Stand::Kept) as u64;
            self.starts_under_way += (r.rank == 0) as u64;
            return Ok(Some(r));
        }
    }

    async fn pages(&mut self) -> Result<()> {
        let mut set: JoinSet<Got> = JoinSet::new();
        let mut under_way: HashMap<tokio::task::Id, Row1> = HashMap::new();
        let at_once = self.c.site.at_once.clamp(1, 64) as usize;
        let mut told = 0;
        loop {
            while !self.ended && set.len() < at_once {
                if self.out.stop() {
                    (self.report.stopped, self.ended) = (true, true);
                    break;
                }
                let Some(r) = self.next()? else { break };
                let id = set.spawn(read_one(self.c.clone(), r.clone())).id();
                under_way.insert(id, r);
            }
            if set.is_empty() {
                return Ok(());
            }
            tokio::select! {
                got = set.join_next_with_id() => match got {
                    Some(Ok((id, got))) => {
                        under_way.remove(&id);
                        self.new_under_way -= (got.row.stand != Stand::Kept) as u64;
                        self.starts_under_way -= (got.row.rank == 0) as u64;
                        self.take(got).await?;
                    }
                    Some(Err(e)) => {
                        // a page that breaks the reader does not end the reading of the others
                        if let Some(r) = under_way.remove(&e.id()) {
                            self.new_under_way -= (r.stand != Stand::Kept) as u64;
                            self.starts_under_way -= (r.rank == 0) as u64;
                            self.trouble(r, Trouble::Tool("The page could not be made sense of.".into()))?;
                        }
                    }
                    None => return Ok(()),
                },
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            if self.out.stop() {
                self.report.stopped = true;
                set.abort_all();
                return Ok(());
            }
            if self.report.read != told {
                told = self.report.read;
                let room = (self.c.site.pages as u64).saturating_sub(self.kept);
                self.out.progress(told, told + set.len() as u64 + self.old.len() as u64 + (self.new.len() as u64).min(room));
            }
        }
    }

    /// Files what became of a page.
    async fn take(&mut self, mut got: Got) -> Result<()> {
        self.report.read += 1;
        self.report.bytes += got.bytes;
        self.report.need_code += got.needs_code as u64;
        let c = self.c.clone();
        let asked = got.row.address.clone();
        if !matches!(&got.what, What::Trouble(t) if t.passes()) {
            self.unreached = 0;
        }
        // the row may have learned more while the page was on its way
        let mut row = c.state.get(&asked)?.unwrap_or(got.row.clone());
        let other_way = std::mem::replace(&mut row.way, self.way) != self.way;
        self.waiting = self.waiting.saturating_sub((row.stand == Stand::Waiting) as u64);
        self.done.insert(asked.clone());
        let at = got.at.clone().map(String::from).unwrap_or(asked.clone());

        // a start address that sends on names the site it sends to
        if row.rank == 0
            && let Some(u) = got.at.as_ref()
            && !c.scope().sites.contains(&address::site_of(u))
            && !matches!(got.what, What::Trouble(_) | What::Missing)
        {
            let site = address::site_of(u);
            let mut s = (*c.scope()).clone();
            s.sites.insert(site.clone());
            *c.scope.lock() = Arc::new(s);
            c.state.set_kv("sites", format!("{}\n{site}", c.state.kv("sites")?).trim_start())?;
        }
        if row.rank == 0
            && let Some(u) = got.at.as_ref()
            && matches!(got.what, What::Read(_))
            && !self.parts.iter().any(|p| address::beneath(p, u))
        {
            self.parts.push(u.clone());
            // the site's lists were read without knowing this: they are read whole the next time
            c.state.forget_lists()?;
        }

        let links = std::mem::take(&mut got.links);
        let feeds = std::mem::take(&mut got.feeds);
        let depth = row.depth;
        let base = self.base();
        match got.what {
            What::Trouble(t) => {
                if other_way {
                    // not read in the new way yet: next time it is read whole
                    (row.etag, row.last_modified, row.words) = Default::default();
                }
                return self.trouble(row, t);
            }
            What::Missing => return self.missing(row),
            What::Same => {
                self.report.same += 1;
                self.out.same(&asked);
                row.why.clear();
                (row.misses, row.errors, row.left_map) = (0, 0, false);
                row.code = got.code;
                if !got.etag.is_empty() || !got.last_modified.is_empty() || got.bytes > 0 {
                    (row.etag, row.last_modified) = (got.etag, got.last_modified);
                }
                row.read_at = Some(now());
                let more = self.add(depth, links)?;
                // a page that only leads to others is worth coming back to when there are new ones
                self.rhythm(&mut row, more > 0);
                c.state.put(&row)?;
            }
            What::List(feed) => {
                self.left_out(&mut row, "It is a list of pages, which are read instead.", "")?;
                row.due = now() + base;
                c.state.put(&row)?;
                if c.site.depth > 0 {
                    let mut more = VecDeque::from([List { address: at, feed, named: row.named && feed, ..Default::default() }]);
                    let mut files = 0;
                    while let Some(l) = more.pop_front().filter(|_| files < 50) {
                        files += 1;
                        more.extend(self.read_list(l).await?.0);
                    }
                }
            }
            What::LeftOut(why) => {
                self.left_out(&mut row, &why, "")?;
                c.state.put(&row)?;
                self.add(depth, links)?;
            }
            What::Double(to) => {
                let mut to = to.to_string();
                let mut other = c.state.get(&to)?;
                // that one is a double itself: what it leads to is meant
                if let Some(o) = &other
                    && o.same_as != 0
                    && o.same_as != state::number_of(&asked)
                    && let Some(further) = c.state.numbered(o.same_as)?
                {
                    to = further.address.clone();
                    other = Some(further);
                }
                // the page it names is not there: then this one counts
                if other.as_ref().is_some_and(|o| matches!(o.stand, Stand::Failed | Stand::Gone | Stand::LeftOut)) {
                    row.own = true;
                    self.again(row)?;
                    return Ok(());
                }
                self.left_out(&mut row, "It is the same as another page.", &to)?;
                c.state.put(&row)?;
                self.lead(&row, other, &to)?;
                self.add(depth, links)?;
            }
            What::Read(read) => {
                let mut read = *read;
                let to = at;
                if to != asked {
                    // found elsewhere: that address is its name from now on
                    let other = c.state.get(&to)?;
                    self.left_out(&mut row, "It is the same as another page.", &to)?;
                    c.state.put(&row)?;
                    let known = other.as_ref().is_some_and(|o| o.stand == Stand::Kept || (self.done.contains(&to) && o.same_as != state::number_of(&asked)));
                    let new = self.lead(&row, other, &to)?;
                    if known {
                        self.add(depth, links)?;
                        return Ok(());
                    }
                    row = Row1 { way: self.way, ..new };
                    self.waiting = self.waiting.saturating_sub(1);
                    self.done.insert(to.clone());
                }
                if let Ok(u) = Url::parse(&to) {
                    self.traps.read(&u, read.bare);
                }
                let long = read.page.text_len() >= 200;
                if row.stand != Stand::Kept
                    && long
                    && let Some(twin) = c.state.twin(read.words, read.shown, &to)?
                {
                    self.left_out(&mut row, "It is the same as another page.", &twin)?;
                    c.state.put(&row)?;
                    self.add(depth, links)?;
                    return Ok(());
                }
                let (words, shown, bare, partly) = (read.words, read.shown, read.bare, read.partly);
                read.page.links.clear();
                let Ok(u) = Url::parse(&to) else { return Ok(()) };
                let (mut f, kept, shows) = found(&c, &u, read, &row, other_way, Some(&mut *self.out))?;
                self.report.pictures += kept;
                let was = row.stand == Stand::Kept;
                let before = self.out.version(&to);
                let changed = was && differs(&row.version, &f.version, other_way);
                if changed {
                    row.changes += 1;
                    row.changed_at = Some(now());
                    self.report.changed += 1;
                } else if !was {
                    self.report.new += 1;
                    self.kept += 1;
                } else {
                    self.report.same += 1;
                }
                (row.stand, row.why, row.same_as) = (Stand::Kept, String::new(), 0);
                (row.misses, row.errors, row.left_map) = (0, 0, false);
                (row.words, row.shown, row.bare, row.code, row.pictures) = (words, shown, bare, got.code, shows);
                (row.etag, row.last_modified, row.partly) = (got.etag, got.last_modified, partly);
                (row.title, row.version, row.modified) = (f.title.clone(), f.version.clone(), f.modified);
                row.read_at = Some(now());
                if row.changes > 0 {
                    f.extra.insert("changed_times".into(), row.changes.into());
                }
                if before.as_deref() == Some(f.version.as_str()) {
                    self.out.same(&to);
                } else {
                    self.out.put(f)?;
                }
                let more = self.add(depth, links)?;
                if was {
                    self.rhythm(&mut row, changed || more > 0);
                } else {
                    row.every = base;
                    row.due = now() + base;
                }
                c.state.put(&row)?;
                if depth == 0 && c.site.depth > 0 {
                    self.feeds(feeds).await?;
                }
            }
        }
        Ok(())
    }

    /// Makes sure the address another one leads to is known, at least as near and as wanted as that one.
    fn lead(&mut self, from: &Row1, other: Option<Row1>, to: &str) -> Result<Row1> {
        let new = other.is_none();
        let mut r = other.unwrap_or_else(|| Row1 { address: to.to_string(), depth: from.depth, rank: from.rank, ..Default::default() });
        (r.depth, r.rank, r.named) = (r.depth.min(from.depth), r.rank.min(from.rank), r.named || from.named);
        if new {
            self.known.insert(to.to_string(), (r.depth, r.rank));
            self.waiting += 1;
        }
        self.c.state.put(&r)?;
        if r.stand == Stand::Waiting {
            self.line_up(&r);
        }
        Ok(r)
    }

    /// Feeds a start page announces: they name what is new first.
    async fn feeds(&mut self, feeds: Vec<Url>) -> Result<()> {
        let known: HashSet<String> = self.c.state.lists()?.into_iter().map(|l| l.address).collect();
        let feeds: Vec<Url> = feeds.into_iter().filter(|f| !f.path().contains("comments") && self.starts.iter().any(|s| address::same_owner(s, f))).take(3).collect();
        for f in feeds {
            if !known.contains(f.as_str()) {
                self.read_list(List { address: f.to_string(), feed: true, ..Default::default() }).await?;
            }
        }
        Ok(())
    }

    fn left_out(&mut self, row: &mut Row1, why: &str, same_as: &str) -> Result<()> {
        let double = if same_as.is_empty() { 0 } else { state::number_of(same_as) };
        if row.stand == Stand::Kept {
            self.out.gone(&row.address);
            self.report.gone += 1;
            self.kept = self.kept.saturating_sub(1);
            if same_as.is_empty() {
                self.free(&row.address)?;
            } else {
                // it moved, and its doubles with it
                for mut r in self.c.state.doubles_of(&row.address)?.into_iter().filter(|r| r.address != same_as) {
                    r.same_as = double;
                    self.c.state.put(&r)?;
                }
            }
        }
        self.report.left_out += 1;
        let same = row.stand == Stand::LeftOut && row.why == why && row.same_as == double;
        (row.stand, row.why, row.same_as) = (Stand::LeftOut, why.into(), double);
        (row.version, row.misses, row.errors, row.left_map) = (String::new(), 0, 0, false);
        row.pictures.clear();
        row.read_at = Some(now());
        if row.rank == 0 {
            // a start is always looked at: where it leads may change
            (row.every, row.due) = (self.base(), now() + self.base());
        } else {
            row.every = if same { (row.every * 2).min(30 * DAY) } else { self.base().clamp(7 * DAY, 30 * DAY) };
            row.due = now() + row.every;
        }
        Ok(())
    }

    /// Doubles of a page that is no longer kept get their own turn.
    fn free(&mut self, address: &str) -> Result<()> {
        for mut r in self.c.state.doubles_of(address)? {
            (r.stand, r.same_as, r.own, r.why) = (Stand::Waiting, 0, true, String::new());
            self.waiting += 1;
            self.again(r)?;
        }
        Ok(())
    }

    /// Lines a page up a second time in this reading.
    fn again(&mut self, r: Row1) -> Result<()> {
        self.done.remove(&r.address);
        self.asked.remove(&r.address);
        self.begun.remove(&r.address);
        self.c.state.put(&r)?;
        self.line_up(&r);
        Ok(())
    }

    fn missing(&mut self, mut row: Row1) -> Result<()> {
        row.misses += 1;
        row.read_at = Some(now());
        row.why = Trouble::Status(404).to_string();
        if row.stand == Stand::Kept {
            // once may be a fault of the site; twice, or once and out of its sitemap, is not
            if row.misses >= 2 || row.left_map {
                self.out.gone(&row.address);
                self.report.gone += 1;
                self.kept = self.kept.saturating_sub(1);
                row.stand = Stand::Gone;
                row.pictures.clear();
                row.due = now() + 30 * DAY;
                self.gone.insert(row.address.clone(), now());
                self.c.state.put(&row)?;
                return self.free(&row.address);
            }
            self.out.same(&row.address);
            row.due = now() + HOUR;
        } else if row.stand == Stand::Gone {
            row.due = now() + 30 * DAY;
        } else {
            if row.stand != Stand::Failed {
                self.report.failed += 1;
                self.out.warn(format!("{}: {}", short(&row.address), row.why));
            }
            row.stand = Stand::Failed;
            row.due = now() + (DAY << row.misses.min(5)).min(30 * DAY);
            self.c.state.put(&row)?;
            return self.free(&row.address);
        }
        self.c.state.put(&row)
    }

    fn trouble(&mut self, mut row: Row1, t: Trouble) -> Result<()> {
        match &t {
            Trouble::SignedOut => {
                if !self.report.signed_out {
                    self.out.warn(t.to_string());
                }
                (self.report.signed_out, self.ended) = (true, true);
                // not the page's fault: it stays as it was, and is tried when the user is back
                return Ok(());
            }
            Trouble::Busy(until) => {
                self.report.wait_until = self.report.wait_until.max(Some(*until));
                if !self.ended {
                    self.out.warn(t.to_string());
                }
                self.ended = true;
                return Ok(());
            }
            Trouble::RobotsUnknown => {
                self.report.wait_until = self.report.wait_until.max(Some(now() + HOUR));
                if !self.ended {
                    self.out.warn(t.to_string());
                }
                self.ended = true;
                return Ok(());
            }
            Trouble::NoSuchHost | Trouble::Connect | Trouble::Slow => {
                self.unreached += 1;
                // the computer is offline or the site is down: no use in trying the other pages
                if self.unreached >= 5 && !self.ended {
                    self.ended = true;
                    self.report.wait_until = self.report.wait_until.max(Some(now() + HOUR / 2));
                    self.out.warn(t.to_string());
                    return Ok(());
                }
            }
            // left alone at the site's wish, or beyond the source: not a fault
            Trouble::Robots | Trouble::Elsewhere | Trouble::Acts => {
                self.left_out(&mut row, &t.to_string(), "")?;
                return self.c.state.put(&row);
            }
            _ => {}
        }
        row.errors += 1;
        row.read_at = Some(now());
        row.why = t.to_string();
        row.due = now() + (HOUR << (row.errors - 1).min(8)).min(7 * DAY);
        self.report.failed += 1;
        self.out.warn(format!("{}: {t}", short(&row.address)));
        if row.stand == Stand::Kept {
            self.out.same(&row.address);
            return self.c.state.put(&row);
        }
        row.stand = Stand::Failed;
        self.c.state.put(&row)?;
        self.free(&row.address)
    }

    /// When to look again: half as long after a change, half as long again when nothing changed; between an hour
    /// and 30 days, a start never later than the site's own rhythm.
    fn rhythm(&self, row: &mut Row1, changed: bool) {
        let base = self.base();
        let now_every = if row.every > 0 { row.every } else { base };
        let most = if row.rank == 0 { base } else { 30 * DAY };
        row.every = if changed { now_every.min(base) / 2 } else { now_every * 3 / 2 }.clamp(HOUR, most);
        row.due = now() + row.every;
    }

    /// Takes in the links of a page. Says how many led to something new.
    fn add(&mut self, from: u32, links: Vec<Link>) -> Result<usize> {
        let c = self.c.clone();
        let depth = from + 1;
        if depth > c.site.depth {
            return Ok(0);
        }
        let scope = c.scope();
        let room = (c.site.pages as u64 * 20).clamp(1000, 200_000);
        let (mut rows, mut new) = (vec![], 0);
        for l in links {
            let a = l.to.as_str();
            // links that leave the part the user started at come after those that stay
            let best = if self.meant(&l.to) { 2 } else { 3 };
            if let Some((d, rank)) = self.known.get_mut(a) {
                if *d > depth || (*rank > best && depth <= 2) {
                    // a shorter way to a page lets its links count, too, and one the site shows off comes before
                    // one that is only in its sitemap
                    (*d, *rank) = (depth.min(*d), best.min(*rank));
                    let (d, rank) = (*d, *rank);
                    if let Some(mut r) = c.state.get(a)? {
                        (r.depth, r.rank) = (d, r.rank.min(rank));
                        if r.stand == Stand::Waiting {
                            self.push(&r);
                        }
                        rows.push(r);
                    }
                }
                // a page still linked may be back after a fault of the site
                if self.gone.get(a).is_some_and(|t| *t < now() - DAY) {
                    self.gone.remove(a);
                    if let Some(mut r) = c.state.get(a)?.filter(|r| r.stand == Stand::Gone) {
                        (r.stand, r.misses) = (Stand::Waiting, 0);
                        self.waiting += 1;
                        self.line_up(&r);
                        rows.push(r);
                    }
                }
                continue;
            }
            if !scope.has(&l.to) || !self.wants(&l.to) || (c.signed() && address::changes_something(&l.to, &l.words)) || self.waiting >= room || self.traps.cut(&l.to, self.year) {
                continue;
            }
            let r = Row1 { address: a.to_string(), depth, rank: best, ..Default::default() };
            self.known.insert(r.address.clone(), (depth, best));
            new += 1;
            self.waiting += 1;
            self.line_up(&r);
            rows.push(r);
        }
        c.state.put_all(&rows)?;
        // links dropped the last time for want of room come back with every reading and are no news
        Ok(if self.trimmed { 0 } else { new })
    }
}

/// Whether one of the starts leads to this address.
fn rows_lead(s: &State, starts: &[String], to: &str) -> Result<bool> {
    Ok(s.doubles_of(to)?.iter().any(|r| starts.contains(&r.address)))
}

/// An address as shown in messages: without its parameters, which may hold what is nobody's business.
fn short(a: &str) -> &str {
    a.split('?').next().unwrap_or(a)
}
