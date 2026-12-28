//! New versions of Crowler: looks whether there is one, fetches it, and makes sure that it is the published one. Once the
//! app has ended, `swap` puts it in the place of the one before.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use crowler_core::{Millis, now, said};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::task::block_in_place;

use crate::models::{self, Damaged, Fetching, Progress, fingerprint};
use crate::swap::{self, Outcome, Plan, Put};

/// What each version says of itself and of its files.
const LIST: &str = "crowler.json";
const FILE: &str = "application/octet-stream";
const MINUTE: Millis = 60_000;
const NOT_OURS: &str = "The new version was not signed by the makers of Crowler, so it is not used.";
/// What the system's administrator runs to install a package: a copy that no other program can change, and only when
/// it is the published one.
const INSTALL: &str = r#"set -e
d=$(mktemp -d)
trap 'rm -rf "$d"' EXIT
cp -- "$1" "$d/crowler.deb"
echo "$2  $d/crowler.deb" | sha256sum -c --status
if command -v apt-get > /dev/null; then DEBIAN_FRONTEND=noninteractive apt-get install -y "$d/crowler.deb"; else dpkg -i "$d/crowler.deb"; fi"#;

/// Where versions are published.
struct Place {
    open: String,
    /// The same for those who have a key, for as long as it is not open to everyone.
    with_key: String,
    key: fn() -> Option<String>,
}
impl Default for Place {
    fn default() -> Self {
        // to try an update with a server on this computer, and nowhere else
        if let Some(open) = std::env::var("CROWLER_UPDATES").ok().filter(|u| u.starts_with("http://127.0.0.1:")) {
            return Place { open, with_key: String::new(), key: || None };
        }
        Place {
            open: "https://github.com/algoprog/crowler/releases".into(),
            with_key: "https://api.github.com/repos/algoprog/crowler/releases/latest".into(),
            key: || crate::keys::get("updates").ok().flatten(),
        }
    }
}

#[derive(Deserialize)]
struct List {
    version: String,
    /// What is new in it.
    #[serde(default)]
    notes: String,
    /// The oldest macOS it runs on.
    #[serde(default)]
    macos: String,
    files: Vec<File>,
}
#[derive(Clone, Debug, Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: String,
    /// Where it is.
    #[serde(skip)]
    url: String,
}
/// A release as GitHub tells those who have a key.
#[derive(Deserialize)]
struct Release {
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
}

/// A version newer than this one.
#[derive(Clone, Debug)]
struct New {
    version: String,
    notes: String,
    /// The one for this computer; none when this Crowler cannot put it in place.
    file: Option<File>,
    key: Option<String>,
}

/// How this Crowler came to be here, which says how another one takes its place.
#[derive(Clone, Debug, PartialEq)]
enum Here {
    /// It is one thing that can be moved: the app on a Mac, or an AppImage.
    Alone(PathBuf),
    /// Its installer for Windows put it here.
    Installed,
    /// The system's package manager did.
    Packaged,
    /// It cannot be replaced from within, for this reason.
    Stuck(&'static str),
}
impl Here {
    fn find() -> Here {
        let me = std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default();
        let up = |n: usize| me.ancestors().nth(n).unwrap_or(&me).to_path_buf();
        if cfg!(target_os = "macos") {
            // Crowler.app/Contents/Resources/engine/crowler-engine
            let app = up(4);
            if app.extension().is_some_and(|e| e == "app") {
                let at = app.to_string_lossy();
                return match may_write(&up(5)) && may_write(&app) {
                    true => Here::Alone(app),
                    false if at.contains("/AppTranslocation/") || at.starts_with("/Volumes/") => Here::Stuck("Move Crowler to your Applications folder. From there it can update itself."),
                    false => Here::Stuck("Crowler is in a folder that you may not change, so it cannot update itself."),
                };
            }
        } else if cfg!(windows) {
            // Crowler\resources\engine\crowler-engine.exe
            if up(3).join("Uninstall Crowler.exe").is_file() {
                return Here::Installed;
            }
        } else {
            // these may also be left from another program that started this one
            let var = |n: &str| std::env::var_os(n).map(PathBuf::from).filter(|p| p.is_absolute());
            if let (Some(image), Some(open)) = (var("APPIMAGE"), var("APPDIR"))
                && std::fs::canonicalize(open).is_ok_and(|o| me.starts_with(o))
            {
                return match image.parent().is_some_and(may_write) {
                    true => Here::Alone(image),
                    false => Here::Stuck("Crowler is in a folder that you may not change, so it cannot update itself."),
                };
            }
            if std::fs::read_to_string("/var/lib/dpkg/info/crowler.list").is_ok_and(|l| l.lines().any(|l| Path::new(l) == me)) {
                return Here::Packaged;
            }
        }
        Here::Stuck("This copy of Crowler was not installed, so it cannot update itself.")
    }
    /// How the name of the file for it ends.
    fn ending(&self) -> Option<&'static str> {
        let arm = cfg!(target_arch = "aarch64");
        Some(match self {
            Here::Alone(_) if cfg!(target_os = "macos") => if arm || apple_chip() { "-mac-arm64.zip" } else { "-mac-x64.zip" },
            Here::Alone(_) => if arm { "-linux-arm64.AppImage" } else { "-linux-x86_64.AppImage" },
            Here::Installed => "-win-x64.exe",
            Here::Packaged => if arm { "-linux-arm64.deb" } else { "-linux-amd64.deb" },
            Here::Stuck(_) => return None,
        })
    }
}
fn may_write(at: &Path) -> bool {
    #[cfg(unix)]
    return rustix::fs::access(at, rustix::fs::Access::WRITE_OK).is_ok();
    #[cfg(not(unix))]
    std::fs::metadata(at).is_ok_and(|m| !m.permissions().readonly())
}
/// What a program of the system says.
fn told(program: &str, args: &[&str]) -> String {
    Command::new(program).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}
/// Also said to a program made for Intel, which such a Mac translates.
fn apple_chip() -> bool {
    told("/usr/sbin/sysctl", &["-in", "hw.optional.arm64"]) == "1"
}

/// "1.2.10" as numbers, which are ordered as versions are.
fn numbers(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}

/// Nothing is published that everyone may see, and there is no key that opens it.
#[derive(Debug)]
struct Closed;
impl std::fmt::Display for Closed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Crowler’s versions are not open to everyone yet.")
    }
}
impl std::error::Error for Closed {}

/// How it stands, for the window.
#[derive(Clone, Debug, Serialize)]
pub struct State {
    /// The version that runs. Empty when this engine belongs to no app.
    version: String,
    /// Why this Crowler cannot update itself; empty when it can.
    stuck: &'static str,
    new: Option<Told>,
    looking: bool,
    /// When it last heard which version is the newest.
    looked_at: Millis,
    error: String,
    /// It needs a key to look.
    closed: bool,
    download: Progress,
    /// The new version waits to take the place of this one.
    ready: bool,
    /// The system will ask for a password.
    asks: bool,
    /// It may go in by itself, while nobody uses Crowler.
    alone: bool,
    /// How the last update went.
    outcome: Option<Outcome>,
}
#[derive(Clone, Debug, Serialize)]
struct Told {
    version: String,
    notes: String,
    size: u64,
}

#[derive(Default)]
struct Known {
    new: Option<New>,
    looked_at: Millis,
    error: String,
    closed: bool,
    ready: bool,
}

pub struct Versions {
    /// The version of the app this engine belongs to. Without one it never looks.
    app: Option<String>,
    /// Where a new version waits, in a folder of its name.
    dir: PathBuf,
    here: Here,
    place: Place,
    known: Mutex<Known>,
    looking: AtomicBool,
    fetching: Fetching,
    /// It looks again by itself after this.
    next: AtomicI64,
    outcome: Option<Outcome>,
    changed: AtomicBool,
}

impl Versions {
    pub fn new(dir: PathBuf, app: Option<String>) -> Versions {
        let here = if app.is_some() { Here::find() } else { Here::Stuck("This Crowler was started without its app.") };
        Versions { outcome: swap::outcome(&dir), app, dir, here, place: Place::default(), known: Mutex::default(), looking: AtomicBool::new(false), fetching: Fetching::default(), next: AtomicI64::new(now() + MINUTE), changed: AtomicBool::new(false) }
    }

    pub fn state(&self, automatic: bool) -> State {
        let k = self.known.lock();
        let asks = self.here == Here::Packaged;
        State {
            version: self.app.clone().unwrap_or_default(),
            stuck: if let Here::Stuck(why) = self.here { why } else { "" },
            new: k.new.as_ref().map(|n| Told { version: n.version.clone(), notes: n.notes.clone(), size: n.file.as_ref().map_or(0, |f| f.size) }),
            looking: self.looking.load(Ordering::Relaxed),
            looked_at: k.looked_at,
            error: k.error.clone(),
            closed: k.closed,
            download: self.fetching.now(),
            ready: k.ready,
            asks,
            alone: automatic && k.ready && !asks && !k.new.as_ref().is_some_and(|n| self.failed(n)),
            outcome: self.outcome.clone(),
        }
    }
    /// Something in `state` changed; it is told a little later.
    fn tell(&self) {
        self.changed.store(true, Ordering::Relaxed);
    }
    pub fn to_tell(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }

    /// Whether this version was tried before and did not come up. Then it is not tried again by itself.
    fn failed(&self, n: &New) -> bool {
        self.outcome.as_ref().is_some_and(|o| !o.error.is_empty() && o.to == n.version)
    }
    /// It is time to look again.
    pub fn due(&self) -> bool {
        self.app.is_some() && now() >= self.next.load(Ordering::Relaxed) && !self.looking.load(Ordering::Relaxed) && !self.fetching.now().running
    }
    fn again_in(&self, minutes: Millis) {
        self.next.store(now() + minutes * MINUTE, Ordering::Relaxed);
    }
    /// There is a new version that should be fetched without being asked for.
    pub fn wanted(&self) -> bool {
        let k = self.known.lock();
        !k.ready && k.new.as_ref().is_some_and(|n| n.file.is_some() && !self.failed(n))
    }

    /// Looks which version is the newest.
    pub async fn look(&self, web: &reqwest::Client) {
        let Some(app) = &self.app else { return };
        if self.fetching.now().running || self.looking.swap(true, Ordering::Relaxed) {
            return;
        }
        self.tell();
        let found = self.find(web, app).await;
        let mut k = self.known.lock();
        (k.closed, k.error) = (false, String::new());
        match found {
            Ok(new) => {
                self.again_in(4 * 60);
                k.looked_at = now();
                k.ready &= new.as_ref().map(|n| &n.version) == k.new.as_ref().map(|n| &n.version);
                k.new = new;
                self.clear(k.new.as_ref().map(|n| n.version.as_str()));
            }
            Err(e) if e.is::<Closed>() => {
                self.again_in(4 * 60);
                k.closed = true;
            }
            Err(e) => {
                self.again_in(15);
                k.error = said(&e);
            }
        }
        drop(k);
        self.looking.store(false, Ordering::Relaxed);
        self.tell();
    }
    /// The newest version, when it is newer than this one.
    async fn find(&self, web: &reqwest::Client, app: &str) -> Result<Option<New>> {
        let open = &self.place.open;
        let (list, urls, key) = match read::<List>(web, &format!("{open}/latest/download/{LIST}"), FILE, None).await? {
            Some(list) => (list, None, None),
            None => {
                let key = block_in_place(self.place.key).ok_or(Closed)?;
                let all: Release = read(web, &self.place.with_key, "application/json", Some(&key)).await?.ok_or(Closed)?;
                let urls: HashMap<String, String> = all.assets.into_iter().map(|a| (a.name, a.url)).collect();
                let list = read(web, urls.get(LIST).ok_or(Closed)?, FILE, Some(&key)).await?.ok_or(Closed)?;
                (list, Some(urls), Some(key))
            }
        };
        let List { version, notes, macos, files } = list;
        let (new, old) = numbers(&version).filter(|n| n.len() == 3).zip(numbers(app)).context("GitHub answered in a way that this Crowler does not understand.")?;
        if new <= old {
            return Ok(None);
        }
        let mut file = None;
        if let Some(ending) = self.here.ending() {
            if cfg!(target_os = "macos")
                && let Some((need, have)) = numbers(&macos).zip(numbers(&told("/usr/bin/sw_vers", &["-productVersion"])))
            {
                ensure!(have >= need, "Crowler {version} needs macOS {} or newer.", macos.trim_end_matches(".0"));
            }
            let mut f = files.into_iter().find(|f| f.name.ends_with(ending) && !f.name.contains(['/', '\\'])).with_context(|| format!("Crowler {version} is out, but not yet for this kind of computer."))?;
            f.url = match &urls {
                Some(u) => u.get(&f.name).cloned().ok_or(Closed)?,
                None => format!("{open}/download/v{version}/{}", f.name),
            };
            file = Some(f);
        }
        Ok(Some(New { version, notes, file, key }))
    }
    /// Takes away what is left of other versions than this one.
    fn clear(&self, keep: Option<&str>) {
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if f.path().is_dir() && f.file_name().to_str() != keep {
                _ = std::fs::remove_dir_all(f.path());
            }
        }
        if let Here::Alone(app) = &self.here {
            swap::settle(app);
        }
    }

    /// Fetches the new version, and has it wait to take the place of this one.
    pub async fn fetch(&self, web: &reqwest::Client, go_on: impl Fn() -> bool) {
        let Some(new) = self.known.lock().new.clone() else { return };
        let Some(file) = &new.file else { return };
        if !self.fetching.begin() {
            return;
        }
        self.tell();
        let mut stopped = false;
        let on = |done| {
            self.tell();
            stopped = !(self.fetching.far(Progress { running: true, file: file.name.clone(), done, all: file.size, error: String::new() }) && go_on());
            !stopped
        };
        let r = self.bring(web, &new, file, on).await;
        match &r {
            Err(e) if !stopped => self.again_in(if e.is::<Damaged>() { 24 * 60 } else { 60 }),
            _ => {}
        }
        self.known.lock().ready = r.is_ok();
        // stopped by the user is no failure
        self.fetching.end(if stopped { Ok(()) } else { r });
        self.tell();
    }
    pub fn stop(&self) {
        self.fetching.stop();
    }
    async fn bring(&self, web: &reqwest::Client, new: &New, file: &File, on: impl FnMut(u64) -> bool) -> Result<()> {
        if block_in_place(|| self.waits(new)).is_ok() {
            return Ok(());
        }
        let dir = self.dir.join(&new.version);
        std::fs::create_dir_all(&dir)?;
        // on a Mac it is there packed and unpacked for a moment
        models::room(&dir, file.size * if cfg!(target_os = "macos") { 4 } else { 1 })?;
        let part = dir.join(format!("{}.part", file.name));
        models::whole(|| ask(web, &file.url, FILE, new.key.as_deref()), &part, file.size, Some(&file.sha256), on).await?;
        block_in_place(|| {
            if cfg!(target_os = "macos") {
                let to = dir.join("new");
                _ = std::fs::remove_dir_all(&to);
                let s = Command::new("/usr/bin/ditto").args(["-x", "-k"]).args([&part, &to]).status()?;
                std::fs::remove_file(&part)?;
                ensure!(s.success(), "The new version could not be unpacked.");
            } else {
                #[cfg(unix)]
                std::fs::set_permissions(&part, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
                std::fs::rename(&part, dir.join(&file.name))?;
            }
            self.waits(new).map(|_| ())
        })
    }
    /// The new version, when all of it is here and it is the one meant.
    fn waits(&self, new: &New) -> Result<PathBuf> {
        let (dir, file) = (self.dir.join(&new.version), new.file.as_ref().context(Damaged)?);
        if cfg!(target_os = "macos")
            && let Here::Alone(old) = &self.here
        {
            let app = std::fs::read_dir(dir.join("new"))?.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "app")).context(Damaged)?;
            return ours(&app, old, &new.version).map(|()| app);
        }
        let it = dir.join(&file.name);
        ensure!(fingerprint(&it)? == file.sha256, Damaged);
        Ok(it)
    }

    /// This version is up, which the helper that put it in place may wait for.
    pub fn up(&self) -> Result<()> {
        self.app.as_ref().map_or(Ok(()), |v| swap::up(&self.dir, v))
    }
    /// What is to be done to put the new version in place, and the program that does it: a copy of this one, which is
    /// not in the way of what it replaces.
    pub fn plan(&self) -> Result<(PathBuf, Plan)> {
        let new = {
            let k = self.known.lock();
            k.new.clone().filter(|_| k.ready).context("There is no new version to put in place.")?
        };
        // it may have waited for days
        let Ok(it) = self.waits(&new) else {
            self.known.lock().ready = false;
            self.again_in(0);
            self.tell();
            bail!("The new version is damaged, so Crowler fetches it again. Try again in a few minutes.");
        };
        let helper = self.dir.join(&new.version).join(if cfg!(windows) { "crowler-swap.exe" } else { "crowler-swap" });
        std::fs::copy(std::env::current_exe()?, &helper).context("The new version could not be put in place")?;
        let mut p = Plan { from: self.app.clone().unwrap_or_default(), to: new.version, dir: self.dir.clone(), put: None, run: vec![], open: vec![] };
        let path = it.to_str().context("The folder of Crowler has a name that cannot be used.")?.to_string();
        match &self.here {
            Here::Alone(app) => p.put = Some(Put { new: it, app: app.clone() }),
            Here::Installed => p.run = vec![path, "/S".into(), "--updated".into()],
            Here::Packaged => p.run = ["pkexec", "/bin/sh", "-c", INSTALL, "crowler", &path, &new.file.map(|f| f.sha256).unwrap_or_default()].map(String::from).into(),
            Here::Stuck(why) => bail!(*why),
        }
        Ok((helper, p))
    }
}

fn ask(web: &reqwest::Client, url: &str, accept: &str, key: Option<&str>) -> reqwest::RequestBuilder {
    let r = web.get(url).header("accept", accept);
    if let Some(k) = key { r.bearer_auth(k) } else { r }
}
/// Reads what is at an address; none when there is nothing, or nothing for the one who asks.
async fn read<T: DeserializeOwned>(web: &reqwest::Client, url: &str, accept: &str, key: Option<&str>) -> Result<Option<T>> {
    let a = ask(web, url, accept, key).timeout(Duration::from_secs(30)).send().await.map_err(|e| anyhow!("GitHub cannot be reached: {}.", crate::llm::plain(&e)))?;
    match a.status().as_u16() {
        200..=299 => Ok(Some(a.json().await.map_err(|_| anyhow!("GitHub answered in a way that this Crowler does not understand."))?)),
        401 | 404 => Ok(None),
        n => bail!("GitHub does not answer as it should (error {n})."),
    }
}

/// Makes sure that an app is this version of Crowler, signed by those who signed the one that runs. One that somebody
/// built for themselves has no such signature.
fn ours(new: &Path, old: &Path, version: &str) -> Result<()> {
    let info = plist::Value::from_file(new.join("Contents/Info.plist")).context(Damaged)?;
    ensure!(info.as_dictionary().and_then(|d| d.get("CFBundleShortVersionString")).and_then(|v| v.as_string()) == Some(version), Damaged);
    let (codesign, old) = ("/usr/bin/codesign", old.to_string_lossy());
    if let Some(who) = told(codesign, &["-d", "-r-", &old]).lines().find_map(|l| Some(l.split_once("designated => ")?.1.to_string())).filter(|w| w.contains("anchor apple")) {
        let s = Command::new(codesign).args(["--verify", "--deep", "--strict", &format!("-R={who}")]).arg(new).output()?;
        ensure!(s.status.success(), NOT_OURS);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;

    use super::*;

    type Has = Vec<(&'static str, Vec<u8>)>;
    /// Gives out what it has; with a key, only to those who show it. An address that begins with http is where a file
    /// really is, as on GitHub. The first time a large file is asked for, it breaks off halfway.
    fn server(key: Option<&'static str>, has: impl Fn(&str) -> Has) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        let has = has(&at);
        let mut broke = false;
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let head: Vec<String> = BufReader::new(s.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
                let of = |n: &str| head.iter().find_map(|l| l.to_lowercase().strip_prefix(&format!("{n}: ")).map(String::from));
                let path = head[0].split(' ').nth(1).unwrap();
                let from: usize = of("range").map_or(0, |r| r.trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap());
                let body = has.iter().find(|h| h.0 == path && of("authorization") == key.map(|k| format!("bearer {k}"))).map(|h| &h.1);
                _ = match body {
                    None => write!(s, "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"),
                    Some(b) if b.starts_with(b"http") => write!(s, "HTTP/1.1 302 Found\r\nlocation: {}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n", String::from_utf8_lossy(b)),
                    Some(b) => {
                        let rest = &b[from..];
                        let much = if rest.len() > 1000 && !std::mem::replace(&mut broke, true) { rest.len() / 2 } else { rest.len() };
                        write!(s, "HTTP/1.1 {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", if from > 0 { "206 Partial Content" } else { "200 OK" }, rest.len()).and_then(|()| s.write_all(&rest[..much]))
                    }
                };
            }
        });
        at
    }
    fn list(version: &str, name: &str, bytes: &[u8]) -> Vec<u8> {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("it"), bytes).unwrap();
        serde_json::to_vec(&serde_json::json!({"version": version, "notes": "- Finds more.", "macos": "11.0", "files": [{"name": "Crowler-other.txt", "size": 1, "sha256": ""}, {"name": name, "size": bytes.len(), "sha256": fingerprint(&d.path().join("it")).unwrap()}]})).unwrap()
    }

    /// Crowler 1.0.0 in a folder of its own, and version 2.0.0 as it is published for it: an app in a zip on a Mac, one
    /// file elsewhere.
    fn installed(d: &Path) -> (Versions, String, Vec<u8>) {
        let mac = cfg!(target_os = "macos");
        let app = d.join(if mac { "apps/Crowler.app" } else { "apps/Crowler.AppImage" });
        let here = if cfg!(windows) { Here::Installed } else { Here::Alone(app.clone()) };
        let name = format!("Crowler-2.0.0{}", here.ending().unwrap());
        let make = |app: &Path, version: &str| {
            if !mac {
                std::fs::create_dir_all(app.parent().unwrap()).unwrap();
                return std::fs::write(app, version.repeat(5000)).unwrap();
            }
            std::fs::create_dir_all(app.join("Contents")).unwrap();
            let info: plist::Dictionary = [("CFBundleShortVersionString".to_string(), plist::Value::from(version))].into_iter().collect();
            plist::Value::from(info).to_file_xml(app.join("Contents/Info.plist")).unwrap();
            std::fs::write(app.join("Contents/more"), (0..40_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect::<Vec<_>>()).unwrap();
        };
        make(&app, "1.0.0");
        let new = d.join(if mac { "made/Crowler.app" } else { "made/Crowler" });
        make(&new, "2.0.0");
        let bytes = if mac {
            assert!(Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).args([&new, &d.join("made/it.zip")]).status().unwrap().success());
            std::fs::read(d.join("made/it.zip")).unwrap()
        } else {
            std::fs::read(&new).unwrap()
        };
        let mut v = Versions::new(d.join("updates"), Some("1.0.0".into()));
        v.here = here;
        (v, name, bytes)
    }
    fn web() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }
    fn at(open: String) -> Place {
        Place { open, with_key: String::new(), key: || None }
    }
    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    #[test]
    fn versions_are_ordered_by_their_numbers() {
        assert!(numbers("0.10.0") > numbers("0.9.9") && numbers("1.0.0") > numbers("0.99.0") && numbers("15.7.4") >= numbers("13.0"));
        assert!(numbers("1.0.0-beta").is_none() && numbers("").is_none() && numbers("../../x").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_new_version_is_found_fetched_and_ready_to_take_the_place() {
        let d = tempfile::tempdir().unwrap();
        let (mut v, name, bytes) = installed(d.path());
        let (l, file) = (list("2.0.0", &name, &bytes), leak(format!("/download/v2.0.0/{name}")));
        v.place = at(server(None, |_| vec![("/latest/download/crowler.json", l.clone()), (file, bytes.clone())]));
        let v = Arc::new(v);
        assert!(!v.due(), "not in the first minute");
        std::fs::create_dir_all(d.path().join("updates/1.5.0")).unwrap();

        v.look(&web()).await;
        let s = v.state(true);
        let n = s.new.as_ref().unwrap();
        assert_eq!((n.version.as_str(), n.notes.as_str(), s.error.as_str(), s.ready), ("2.0.0", "- Finds more.", "", false));
        assert!(v.wanted() && !d.path().join("updates/1.5.0").exists());

        // told to stop, it stops, and that is no failure; the next time it goes on from there
        v.fetch(&web(), || false).await;
        let s = v.state(true);
        assert_eq!((s.ready, s.download.error.as_str()), (false, ""));
        v.fetch(&web(), || true).await;
        let s = v.state(true);
        assert_eq!((s.download.error.as_str(), s.ready, s.alone, v.state(false).alone), ("", true, true, false));

        let (helper, p) = v.plan().unwrap();
        assert!(helper.is_file() && (p.from.as_str(), p.to.as_str()) == ("1.0.0", "2.0.0"));
        match &p.put {
            Some(p) => assert!(p.new.exists() && p.new.starts_with(d.path().join("updates/2.0.0"))),
            None => assert!(p.run[0].ends_with(&name) && p.run[1] == "/S"),
        }
        // after another start it is there at once
        let other = Versions { known: Mutex::default(), fetching: Fetching::default(), place: at(v.place.open.clone()), here: v.here.clone(), ..Versions::new(d.path().join("updates"), Some("1.0.0".into())) };
        other.look(&web()).await;
        other.fetch(&web(), || panic!("it is fetched again")).await;
        assert!(other.state(true).ready);

        // what was changed since is not put in place
        let it = p.put.map_or(PathBuf::from(p.run.first().cloned().unwrap_or_default()), |p| if cfg!(target_os = "macos") { p.new.join("Contents/Info.plist") } else { p.new });
        std::fs::write(it, "something else").unwrap();
        assert!(v.plan().unwrap_err().to_string().contains("damaged") && !v.state(true).ready && v.due());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_not_the_published_file_is_not_taken() {
        let d = tempfile::tempdir().unwrap();
        let (mut v, name, bytes) = installed(d.path());
        let (l, file) = (list("2.0.0", &name, &bytes), leak(format!("/download/v2.0.0/{name}")));
        let other: Vec<u8> = bytes.iter().map(|b| b ^ 1).collect();
        v.place = at(server(None, |_| vec![("/latest/download/crowler.json", l.clone()), (file, other.clone())]));
        v.look(&web()).await;
        v.fetch(&web(), || true).await;
        let s = v.state(true);
        assert_eq!((s.ready, s.download.error.as_str()), (false, "The download arrived damaged."));
        assert!(v.plan().is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_same_or_an_older_version_is_none_and_what_is_wrong_is_said() {
        let d = tempfile::tempdir().unwrap();
        let (mut v, name, bytes) = installed(d.path());
        for (l, error) in [
            (list("1.0.0", &name, &bytes), ""),
            (list("0.9.12", &name, &bytes), ""),
            (list("2.0.0", "Crowler-2.0.0-amiga.lha", &bytes), "Crowler 2.0.0 is out, but not yet for this kind of computer."),
            (list("2.0/../..", &name, &bytes), "GitHub answered in a way that this Crowler does not understand."),
            (b"<html>".to_vec(), "GitHub answered in a way that this Crowler does not understand."),
        ] {
            v.place = at(server(None, |_| vec![("/latest/download/crowler.json", l.clone())]));
            v.look(&web()).await;
            let s = v.state(true);
            assert_eq!((s.new.is_none(), s.error.as_str(), s.looking, s.closed), (true, error, false, false));
        }
        v.place = at("http://127.0.0.1:1".into());
        v.look(&web()).await;
        assert_eq!(v.state(true).error, "GitHub cannot be reached: nothing answers at its address.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_place_that_is_not_open_needs_a_key_which_goes_nowhere_else() {
        let d = tempfile::tempdir().unwrap();
        let (mut v, name, bytes) = installed(d.path());
        v.place = at(server(None, |_| vec![]));
        v.look(&web()).await;
        assert!(v.state(true).closed && v.state(true).error.is_empty());

        // where the files really are, a request with a key is turned away
        let files = server(None, |_| vec![("/list", list("2.0.0", &name, &bytes)), ("/file", bytes.clone())]);
        let api = server(Some("made-up"), |at| {
            let all = serde_json::json!({"assets": [{"name": LIST, "url": format!("{at}/1")}, {"name": name, "url": format!("{at}/2")}]});
            vec![("/latest", serde_json::to_vec(&all).unwrap()), ("/1", format!("{files}/list").into_bytes()), ("/2", format!("{files}/file").into_bytes())]
        });
        v.place = Place { with_key: format!("{api}/latest"), key: || Some("made-up".into()), ..v.place };
        v.look(&web()).await;
        v.fetch(&web(), || true).await;
        let s = v.state(true);
        assert_eq!((s.closed, s.error.as_str(), s.download.error.as_str(), s.ready), (false, "", "", true));

        v.place.key = || Some("another".into());
        v.look(&web()).await;
        assert!(v.state(true).closed);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_version_that_did_not_come_up_is_tried_again_only_when_asked_for() {
        let d = tempfile::tempdir().unwrap();
        let (mut v, name, bytes) = installed(d.path());
        let (l, file) = (list("2.0.0", &name, &bytes), leak(format!("/download/v2.0.0/{name}")));
        v.place = at(server(None, |_| vec![("/latest/download/crowler.json", l.clone()), (file, bytes.clone())]));
        v.outcome = Some(Outcome { from: "1.0.0".into(), to: "2.0.0".into(), at: 1, error: "It did not start.".into() });
        v.look(&web()).await;
        assert!(v.state(true).new.is_some() && !v.wanted());
        v.fetch(&web(), || true).await;
        assert!(v.state(true).ready && !v.state(true).alone);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_by_others_is_not_ours() {
        let (a, b) = (Path::new("/System/Applications/Calculator.app"), Path::new("/System/Applications/Chess.app"));
        let version = |p: &Path| told("/usr/bin/plutil", &["-extract", "CFBundleShortVersionString", "raw", &p.join("Contents/Info.plist").to_string_lossy()]);
        ours(a, a, &version(a)).unwrap();
        assert_eq!(ours(b, a, &version(b)).unwrap_err().to_string(), NOT_OURS);
        assert!(ours(a, a, "0.0.1").unwrap_err().is::<Damaged>());
    }
}
