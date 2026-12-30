//! Collections that the user's other computers have too. What this computer puts into one is encrypted here, by Naget's own
//! program, and only then goes to Naget, which keeps it for the others. Naget sees how large that is and when it changes,
//! and can read none of it: the key is in the keychain of each computer, and goes to another only when the user takes it
//! there.
//!
//! What is kept is an index as Naget's program makes it: of each thing its text, and a card with the rest that a search and
//! a list need of it. The files and pictures themselves stay where they are. Each computer writes and takes out only what is
//! its own. What is from the others it has among its own things, as of a source "private:…", and never sends on.
//!
//! https://naget.com/developer/docs/local-indexes

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crowler_core::automatic::WAY;
use crowler_core::chunk::OVERVIEW;
use crowler_core::collections::EVERYTHING;
use crowler_core::config::{Collection, Private};
use crowler_core::model::hash64;
use crowler_core::query::Filter;
use crowler_core::rank::in_one_line;
use crowler_core::source::{Done, Sink};
use crowler_core::{Chunk, Found, Item, Kind, Millis, Part, md, now, said};
use futures_util::future::join_all;
use parking_lot::Mutex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256, Sha512};

use crate::assistants::after;
use crate::batch::Unfit;
use crate::engine::Engine;
use crate::intake::Intake;
use crate::models::{Damaged, fingerprint, room};
use crate::naget::{self, Naget, Refused, is};

/// What the sources of these collections begin with, and the folder for what is kept of them.
pub const PRIVATE: &str = "private";
/// What Naget is asked for, as it stands in what went wrong.
const THIS: &str = "this collection";
/// Files that are fetched or sent at the same time. Each has up to 8 MB.
const TOGETHER: usize = 4;
/// So long one of them is waited for.
const PATIENCE: Duration = Duration::from_secs(300);
/// So long Naget's program may be at one thing.
const LONGEST: Duration = Duration::from_secs(600);
/// So much text is encrypted and sent at once: what comes after it can wait for another time.
const PORTION: usize = 48 << 20;
/// The most documents that Naget's program gives at once, and so many bytes of them are held in memory.
const MOST: u64 = 1000;
const HELD: u64 = 64 << 20;
/// The most of one text, and of one card, in bytes. Naget's program takes 64 MB and 64 kB.
const TEXT: usize = 4 << 20;
const CARD: usize = 60_000;
/// So often it is begun anew when other computers were quicker.
const ROUNDS: usize = 4;

pub fn source(name: &str) -> String {
    format!("{PRIVATE}:{name}")
}
/// Where the key of a collection is in the keychain.
fn key_of(name: &str) -> String {
    format!("naget-index:{name}")
}
/// Whether it can be a name at Naget. It is part of paths and addresses.
pub fn fits(name: &str) -> bool {
    let small = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    name.len() <= 64 && name.as_bytes().first().is_some_and(small) && name.bytes().all(|b| small(&b) || b == b'-' || b == b'_')
}
fn folder(e: &Engine, name: &str) -> PathBuf {
    e.dir.join(PRIVATE).join(name)
}
fn unfit(why: impl Into<String>) -> anyhow::Error {
    Unfit(why.into()).into()
}

// ---- what opens a collection on another computer

/// What it is called here, then its name at Naget and its key.
fn code(title: &str, name: &str, key: &str) -> String {
    format!("{} {name}#{key}", in_one_line(title)).trim_start().into()
}
fn read_code(code: &str) -> Option<(String, String, String)> {
    let code = code.trim();
    let (title, last) = code.rsplit_once(char::is_whitespace).unwrap_or(("", code));
    let (name, key) = last.split_once('#')?;
    (fits(name) && STANDARD.decode(key).is_ok_and(|k| k.len() == 32)).then(|| (title.trim().into(), name.into(), key.into()))
}
/// The code of a collection that is kept here.
pub fn code_of(e: &Engine, name: &str) -> Result<Option<String>> {
    let c = e.ix.config();
    let Some(p) = c.naget.private.iter().find(|p| p.name == name) else { return Ok(None) };
    let key = crate::keys::get(&key_of(name))?.ok_or_else(no_key)?;
    Ok(Some(code(&p.title, name, &key)))
}
fn no_key() -> anyhow::Error {
    unfit("The key of this collection is not on this computer. Take the collection out here, and add it again with its code.")
}

// ---- keeping one, adding one, and taking one out

/// A collection to keep at Naget, and what it is called there for the others; or the code of one that is kept there.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct New {
    pub title: String,
    pub of: String,
    pub code: String,
}

/// Gives the name it has at Naget.
pub fn add(e: &Arc<Engine>, new: New) -> Result<String> {
    let n = Naget::signed(e)?;
    if new.code.trim().is_empty() { keep(e, &new) } else { join(e, &n, &new) }
}
/// Has what is in a collection of this computer kept at Naget for others. They get what is in it from now on, and it has
/// what they put there.
fn keep(e: &Arc<Engine>, new: &New) -> Result<String> {
    if new.of.trim().is_empty() {
        return Err(unfit("Say in `of` which collection is to be kept there."));
    }
    let of = e.ix.called(std::slice::from_ref(&new.of), &[]).map_err(|err| unfit(said(&err)))?.remove(0);
    let c = e.ix.config();
    let title = match in_one_line(new.title.trim()) {
        t if t.is_empty() => called(e, &of),
        t => t,
    };
    if c.naget.private.iter().any(|p| p.of == of) {
        return Err(unfit(format!("“{title}” is kept at Naget already.")));
    }
    if in_it(e, &of)?.is_empty() {
        return Err(unfit(format!("There is nothing in “{title}” yet. It can be kept at Naget once there is.")));
    }
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|_| anyhow!("the system gave no random numbers"))?;
    let name = format!("crowler-{}", &crate::secret()?[..12]);
    with_key(&name, &STANDARD.encode(key), || {
        e.change(|c| {
            // what the others put there belongs to it as well
            c.collections.iter_mut().filter(|x| x.id == of).for_each(|x| x.sources.push(source(&name)));
            c.naget.private.push(Private { name: name.clone(), title, of, ..Default::default() });
            Ok(name.clone())
        })
    })
}
/// Has one here that is kept at Naget by another computer: as a collection, to which more can be added here. It may be meant
/// for few eyes, so assistants are let into it by the user alone.
fn join(e: &Arc<Engine>, n: &Naget, new: &New) -> Result<String> {
    let Some((title, name, key)) = read_code(&new.code) else {
        return Err(unfit("This is not the code of a private collection. Copy it on the computer that has the collection, in Settings, under Collections."));
    };
    if e.ix.config().naget.private.iter().any(|p| p.name == name) {
        return Err(unfit("This collection is on this computer already."));
    }
    let there = e.on.block_on(there(n, &name))?.ok_or_else(|| unfit("Naget does not have this collection in your account. It is opened with the account that it was made with."))?;
    ensure!(there.encrypted, unfit("This collection is not encrypted, so Crowler does not take it."));
    let title = [in_one_line(new.title.trim()), title, name.clone()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
    with_key(&name, &key, || {
        e.change(|c| {
            let new = Collection { name: title.replace('/', "-"), about: "From my other computers".into(), sources: vec![source(&name)], assistants: false, ..Default::default() };
            let of = c.add_collection(new).map_err(|err| unfit(said(&err)))?.id.clone();
            c.naget.private.push(Private { name: name.clone(), title, of, ..Default::default() });
            Ok(name.clone())
        })
    })
}
/// The key is there before anything asks for it, and does not stay when nothing comes of it.
fn with_key<T>(name: &str, key: &str, then: impl FnOnce() -> Result<T>) -> Result<T> {
    crate::keys::set(&key_of(name), key)?;
    then().inspect_err(|_| _ = crate::keys::set(&key_of(name), ""))
}
/// What a collection is called.
fn called(e: &Engine, of: &str) -> String {
    let c = e.ix.config();
    match crowler_core::automatic::Automatic::read(of) {
        Some(a) => a.name(|s| e.ix.source_name(s)),
        None if of == EVERYTHING => "Everything".into(),
        None => c.collection(of).map_or_else(|| crowler_core::collections::shown(of), |c| c.name.clone()),
    }
}

/// Takes a collection out here, and with `everywhere` also at Naget, so that no computer has it any more. What this one has
/// put there stays for the others when it is only taken out here.
pub fn remove(e: &Arc<Engine>, name: &str, everywhere: bool) -> Result<bool> {
    let Some(p) = e.ix.config().naget.private.iter().find(|p| p.name == name).cloned() else { return Ok(false) };
    if everywhere {
        let n = Naget::signed(e)?;
        // another computer may put something there just now
        for last in [false, false, true] {
            let Some(there) = e.on.block_on(there(&n, name))? else { break };
            match e.on.block_on(n.ask(n.to(Method::DELETE, &format!("/indexes/{name}?revision={}", there.revision)), THIS)) {
                Err(err) if is(&err, OTHER) && !last => {}
                r => {
                    r?;
                    break;
                }
            }
        }
    }
    e.change(|c| {
        c.naget.private.retain(|p| p.name != name);
        c.collections.iter_mut().for_each(|x| x.sources.retain(|s| *s != source(name)));
        // one that was made for it, and has nothing of this computer
        let bare = |x: &Collection| x.id == p.of && x.folders.is_empty() && x.sources.is_empty() && x.only.is_empty();
        if c.collections.iter().any(bare) && !c.collections.iter().any(|x| x.part_of == p.of) {
            c.remove_collection(&p.of);
        }
        Ok(())
    })?;
    e.take_out(&source(name))?;
    crate::keys::set(&key_of(name), "")?;
    match std::fs::remove_dir_all(folder(e, name)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(true),
    }
}

/// How each of them stands: how many things in it are from here, how much room it takes at Naget, and when it was last the
/// same here and there.
pub fn list(e: &Engine) -> Vec<Value> {
    let c = e.ix.config();
    let one = |p: &Private| {
        let s = State::read(&folder(e, &p.name));
        json!({"name": p.name, "title": p.title, "of": p.of, "on": p.on, "own": s.own.len(), "bytes": size(&s.files), "at": (s.at > 0).then_some(s.at)})
    };
    c.naget.private.iter().filter(|p| fits(&p.name)).map(one).collect()
}
/// An account may have come: those that waited for it are looked at.
pub fn go_on(e: &Engine) {
    e.ix.config().naget.private.iter().filter(|p| p.on).for_each(|p| _ = e.board.now(&source(&p.name)));
}

/// What a computer puts into a collection at Naget: all that is in it here and not from others, but for apps and folders.
/// By number.
fn in_it(e: &Engine, of: &str) -> Result<Vec<u32>> {
    let kinds = Kind::ALL.iter().copied().filter(|k| !matches!(k, Kind::App | Kind::Folder)).collect();
    e.ix.every(&Filter { collections: vec![of.into()], kinds, ..Default::default() }, PRIVATE)
}
/// Those of these things that are in a collection kept at Naget, from here or from elsewhere. Naget cannot read them there,
/// so nothing else of Crowler shows them to it either.
pub fn closed(e: &Engine, items: &[u32]) -> Result<HashSet<u32>> {
    let c = e.ix.config();
    if c.naget.private.is_empty() {
        return Ok(HashSet::new());
    }
    let mut all: HashSet<u32> = e.ix.among(&Filter { sources: vec![PRIVATE.into()], ..Default::default() }, items)?.into_iter().collect();
    for p in c.naget.private.iter().filter(|p| !p.of.is_empty()) {
        all.extend(e.ix.among(&Filter { collections: vec![p.of.clone()], ..Default::default() }, items)?);
    }
    Ok(all)
}

// ---- what is at Naget

/// A file of an index. It is called by its SHA-256, and never changes.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct Piece {
    sha256: String,
    #[serde(rename = "size_bytes")]
    size: u64,
}
fn size(files: &[Piece]) -> u64 {
    files.iter().map(|f| f.size).sum()
}
/// Files as Naget or its program names them. The names become those of files here.
fn pieces(v: &Value) -> Result<Vec<Piece>> {
    let all: Vec<Piece> = serde_json::from_value(v["files"].clone()).map_err(|_| anyhow!(naget::STRANGE))?;
    let hex = |f: &Piece| f.sha256.len() == 64 && f.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ensure!(!all.is_empty() && all.iter().all(hex), naget::STRANGE);
    Ok(all)
}

/// An index as Naget has it now.
struct There {
    revision: u64,
    encrypted: bool,
    files: Vec<Piece>,
}
/// Naget's words for: there is no such index; another computer was quicker; these files are not there yet.
const NONE: &str = "index_not_found";
const OTHER: &str = "index_revision_conflict";
const MISSING: &str = "index_files_missing";

async fn there(n: &Naget, name: &str) -> Result<Option<There>> {
    let v = match n.ask(n.to(Method::GET, &format!("/indexes/{name}/files")), THIS).await {
        Ok(a) => Naget::json(a).await?,
        Err(err) if is(&err, NONE) => return Ok(None),
        Err(err) => return Err(err),
    };
    Ok(Some(There { revision: v["revision"].as_u64().context(naget::STRANGE)?, encrypted: v["encrypted"] == true, files: pieces(&v)? }))
}

// ---- Naget's program

/// The version of the program that encrypts and opens an index, and its packages: for which system, what they are called, and
/// the SHA-512 of what is fetched. They are published at https://www.npmjs.com/package/@naget/local-darwin-arm64 and beside it.
const VERSION: &str = "0.17.0";
const PROGRAMS: [(&str, &str, &str, &str); 6] = [
    ("macos", "aarch64", "darwin-arm64", "enPe1Y9b/ctD3eLw21485rfz/GEk5N2cTirI1QMxoxe//VqZnge2uLa+SZQPo7H4wuRoivd0Zv9HZDgxpyUcZQ=="),
    ("macos", "x86_64", "darwin-x64", "3lLHK1DsGPujQMisIq3DgK2y9ozltVUw3uAU0Wg52svwXbkDjhwdr4EuT982GQtBXJXI78bfcjt8jnv9G77AVg=="),
    ("linux", "x86_64", "linux-x64", "dIHeR9/rj0jl5Qm3atW8WS3J90VwCRN+7iueO8iqiKSs/3BJEEm8sn4jX3dgUbsUV9p47GH0DqFEj5ryp18t7g=="),
    ("linux", "aarch64", "linux-arm64", "u5q12yfpVFvMY6rAFIaraLNUBVTMUhx3rHbu2ct6sT3HkIob56bZXg6lhexn64iWAyOQDjssPh3Np3C8pRvZ0g=="),
    ("windows", "x86_64", "win32-x64", "jJXeJpAC9eE1VLG4VbAmaCbdMKJw0UVtMSbObmzBhcbkKM+QBVSQuGXFho6ksTD3jjK7MEkEiK2dr3AEpLEXkA=="),
    ("windows", "aarch64", "win32-arm64", "bRDYwbwaKGn3rvepqnV3ifo+4DOfArHzY1AcX3Ghq5G1cHy+b+S2HdXh7bzwkwKx6p7sVVPy/gNCC42wXg3BNQ=="),
];
/// Names another copy of it. Naget's own libraries mind this name, too.
const COPY: &str = "NAGET_LOCAL_BIN";
/// How the index is made so that it needs no model. Crowler looks for nothing in it: it takes all that is there.
const MODEL: &str = "subword-256";

/// The program, which is fetched the first time that it is needed. It is Naget's own and not free software, so Crowler does
/// not come with it, and runs it beside itself.
fn program(e: &Engine) -> Result<PathBuf> {
    if let Some(own) = std::env::var_os(COPY).filter(|p| !p.is_empty()) {
        return Ok(own.into());
    }
    let dir = e.dir.join(PRIVATE);
    let at = dir.join(format!("naget-local-{VERSION}{}", std::env::consts::EXE_SUFFIX));
    if at.is_file() {
        return Ok(at);
    }
    let (.., system, sum) = PROGRAMS.iter().find(|p| p.0 == std::env::consts::OS && p.1 == std::env::consts::ARCH).ok_or_else(|| unfit("Naget has no program that encrypts for this kind of computer."))?;
    std::fs::create_dir_all(&dir)?;
    let url = format!("https://registry.npmjs.org/@naget/local-{system}/-/local-{system}-{VERSION}.tgz");
    let packed = e.on.block_on(async {
        let a = e.web.get(url).timeout(PATIENCE).send().await.and_then(|a| a.error_for_status());
        a.map_err(|err| anyhow!("Naget's program, which encrypts, could not be fetched: {}.", crate::llm::plain(&err)))?.bytes().await.map_err(|_| anyhow!("The download broke off."))
    })?;
    ensure!(STANDARD.encode(Sha512::digest(&packed)) == *sum, Damaged);
    let new = at.with_extension("new");
    std::fs::write(&new, unpacked(&packed)?)?;
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    std::fs::rename(&new, &at)?;
    // those of versions before
    for old in std::fs::read_dir(&dir)?.flatten().filter(|f| f.path() != at && f.file_name().to_string_lossy().starts_with("naget-local-")) {
        _ = std::fs::remove_file(old.path());
    }
    Ok(at)
}
/// The program in its package.
fn unpacked(packed: &[u8]) -> Result<Vec<u8>> {
    let mut all = tar::Archive::new(flate2::read::GzDecoder::new(packed));
    for f in all.entries()? {
        let mut f = f?;
        if f.path()?.file_stem().is_some_and(|n| n == "naget-local") && f.header().entry_type().is_file() {
            let mut b = vec![];
            f.read_to_end(&mut b)?;
            return Ok(b);
        }
    }
    bail!("Naget's program is not in the package it should be in.")
}

/// It was told to stop before it was done.
#[derive(Debug)]
struct Stopped;
/// More came out than Naget's program gives at once.
#[derive(Debug)]
struct TooMuch;
/// Something is wrong with the files here.
#[derive(Debug)]
struct Broken;
impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stopped.")
    }
}
impl fmt::Display for TooMuch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("A single text in this collection is too long.")
    }
}
impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("What is kept of this collection on this computer is damaged, and is fetched again.")
    }
}
impl std::error::Error for Stopped {}
impl std::error::Error for TooMuch {}
impl std::error::Error for Broken {}

/// What it says when something is wrong are fixed words. Anything else could be a text or a key, and is not told on.
fn wrong(said: &str) -> anyhow::Error {
    match said {
        "invalid index, name or key" => unfit("The key of this collection does not open it. Take the collection out here, and add it again with the code that another computer shows."),
        "damaged index" | "index file not found" => Broken.into(),
        "the results are too large" => TooMuch.into(),
        "index too large" => unfit("There is more in this collection than Naget's program can encrypt together. Choose a smaller one."),
        "cannot write index files" => anyhow!("Naget's program could not write what it encrypted. Is there room on the disk?"),
        _ => anyhow!("Naget's program, which encrypts, did not work."),
    }
}

// ---- what is kept of one here

/// What is known of an index beside its files.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct State {
    /// The last one that is here and taken in. 0: none.
    revision: u64,
    /// The first of them is the root, which names the others.
    files: Vec<Piece>,
    /// The documents in it that are from this computer, each with the mark of what it was made of.
    own: BTreeMap<String, String>,
    /// When it was last the same here and there.
    at: Millis,
}
const STATE: &str = "state.json";
impl State {
    fn read(dir: &Path) -> State {
        std::fs::read(dir.join(STATE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, dir: &Path) -> Result<()> {
        let new = dir.join("state.new");
        std::fs::write(&new, serde_json::to_vec(self)?)?;
        Ok(std::fs::rename(&new, dir.join(STATE))?)
    }
}

/// An index, with its files on this computer.
struct Shelf<'a> {
    dir: PathBuf,
    name: &'a str,
    key: String,
    program: PathBuf,
    stop: &'a (dyn Fn() -> bool + Sync),
}

/// Lets the one who watches go, however it ends.
struct Over<'a>(&'a AtomicBool);
impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl Shelf<'_> {
    fn at(&self, f: &Piece) -> PathBuf {
        self.dir.join(&f.sha256)
    }
    fn has(&self, f: &Piece) -> bool {
        std::fs::metadata(self.at(f)).is_ok_and(|m| m.len() == f.size)
    }
    fn go_on(&self) -> Result<()> {
        if (self.stop)() { bail!(Stopped) } else { Ok(()) }
    }

    /// Runs Naget's program: a request, then documents, each on a line of its own. Its answer is one line. It is told nothing
    /// else of this computer.
    fn run(&self, how: &str, mut ask: Value, lines: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<Value> {
        self.go_on()?;
        (ask["name"], ask["key"]) = (json!(self.name), json!(self.key));
        let mut c = Command::new(&self.program);
        c.arg(how).env_clear().envs(["PATH", "SystemRoot"].iter().filter_map(|n| Some((n, std::env::var_os(n)?))));
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // no black window
            c.creation_flags(0x0800_0000);
        }
        let mut child = c.spawn().context("Naget's program, which encrypts, could not be started")?;
        let (to, mut from) = (child.stdin.take().context("no way in")?, child.stdout.take().context("no way out")?);
        let (child, over, late) = (Mutex::new(child), AtomicBool::new(false), AtomicBool::new(false));
        let (wrote, answer) = std::thread::scope(|s| {
            let over = Over(&over);
            let (gone, child, late) = (over.0, &child, &late);
            s.spawn(move || {
                let began = Instant::now();
                while !gone.load(Ordering::Relaxed) {
                    late.store(began.elapsed() > LONGEST, Ordering::Relaxed);
                    if (self.stop)() || late.load(Ordering::Relaxed) {
                        _ = child.lock().kill();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });
            let answer = s.spawn(move || {
                let mut all = vec![];
                from.read_to_end(&mut all).map(|_| all).unwrap_or_default()
            });
            let mut to = BufWriter::with_capacity(1 << 20, to);
            let wrote = writeln!(to, "{ask}").map_err(anyhow::Error::from).and_then(|()| lines(&mut to)).and_then(|()| Ok(to.flush()?));
            // (it would be written once more, now that nobody may be there to read it)
            drop(to.into_parts());
            let answer = answer.join().unwrap_or_default();
            drop(over);
            (wrote, answer)
        });
        _ = child.lock().wait();
        self.go_on()?;
        ensure!(!late.into_inner(), "Naget's program, which encrypts, took too long.");
        let v: Value = serde_json::from_slice(&answer).unwrap_or_default();
        // it may end before it has read everything, and says why
        if let Some(said) = v["error"].as_str() {
            return Err(wrong(said));
        }
        // what was not handed over whole says nothing of what is there
        wrote?;
        if v.is_object() { Ok(v) } else { Err(wrong("")) }
    }

    /// Makes an index with these documents, or changes the one in `files`: some are taken out, and one that is there already is
    /// put in its place. Gives the files of the new one; those before stay for now.
    fn write(&self, files: &[Piece], gone: &[&str], documents: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<Vec<Piece>> {
        let ask = if files.is_empty() { json!({"output": self.dir, "model": MODEL}) } else { json!({"output": self.dir, "directory": self.dir, "files": files, "delete": gone}) };
        pieces(&self.run("write", ask, documents)?)
    }

    /// Tells of each document in these files. The program has no list of them: it gives the first of all that are there, and
    /// then the first of what is left without those, until nothing is.
    fn each(&self, files: &[Piece], mut tell: impl FnMut(&str, &Value) -> Result<()>) -> Result<()> {
        let (mut now, mut seen, mut most) = (files.to_vec(), HashSet::new(), (MOST * HELD / size(files).max(1)).clamp(10, MOST));
        loop {
            let ask = json!({"directory": self.dir, "files": now, "query": "*", "k": most});
            let v = match self.run("find", ask, |_| Ok(())) {
                Err(err) if err.is::<TooMuch>() && most > 1 => {
                    most = (most / 4).max(1);
                    continue;
                }
                r => r?,
            };
            let mut ids = vec![];
            for d in v["data"].as_array().into_iter().flatten() {
                let id = d["id"].as_str().context(naget::STRANGE)?;
                if seen.insert(id.to_string()) {
                    tell(id, d)?;
                    ids.push(id);
                }
            }
            if ids.is_empty() {
                return Ok(());
            }
            now = self.write(&now, &ids, |_| Ok(()))?;
        }
    }

    /// Fetches those of these files that are not here.
    fn fetch(&self, e: &Engine, n: &Naget, files: &[Piece], mut far: impl FnMut(u64, u64)) -> Result<()> {
        let want: Vec<&Piece> = files.iter().filter(|f| !self.has(f)).collect();
        room(&self.dir, want.iter().map(|f| f.size).sum())?;
        for (i, some) in want.chunks(TOGETHER).enumerate() {
            self.go_on()?;
            far((i * TOGETHER) as u64, want.len() as u64);
            for r in e.on.block_on(join_all(some.iter().map(|f| self.one(n, f)))) {
                r?;
            }
        }
        Ok(())
    }
    async fn one(&self, n: &Naget, f: &Piece) -> Result<()> {
        let ask = || n.to(Method::GET, &format!("/indexes/{}/files/{}", self.name, f.sha256)).timeout(PATIENCE);
        let b = n.ask_on(ask, THIS, self.stop).await?.bytes().await.map_err(|err| anyhow!("The download broke off: {}.", crate::llm::plain(&err)))?;
        ensure!(b.len() as u64 == f.size && hex(&Sha256::digest(&b)) == f.sha256, Damaged);
        let part = self.at(f).with_extension("part");
        std::fs::write(&part, &b)?;
        Ok(std::fs::rename(&part, self.at(f))?)
    }

    /// Makes these files the collection at Naget, in place of what it had when this was `before`, and sends those that it
    /// does not have. Gives the number of the new one.
    fn publish(&self, e: &Engine, n: &Naget, before: u64, files: &[Piece], mut far: impl FnMut(u64, u64)) -> Result<u64> {
        let names: Vec<&str> = files.iter().map(|f| f.sha256.as_str()).collect();
        let mut body = json!({"base_revision": before, "encrypted": true, "files": names});
        if before == 0 {
            body["visibility"] = json!("private");
        }
        let mut sent: HashSet<&str> = HashSet::new();
        loop {
            let ask = || n.to(Method::PUT, &format!("/indexes/{}", self.name)).timeout(PATIENCE).json(&body);
            let err = match e.on.block_on(n.ask_on(ask, THIS, self.stop)) {
                Ok(a) => return e.on.block_on(Naget::json(a))?["revision"].as_u64().context(naget::STRANGE),
                Err(err) => err,
            };
            let Some(no) = err.downcast_ref::<Refused>().filter(|r| r.code == MISSING) else { return Err(err) };
            let missing: HashSet<&str> = no.details["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            // only files of this collection, whatever is asked for, and none twice
            let these: Vec<&Piece> = files.iter().filter(|f| missing.contains(f.sha256.as_str()) && sent.insert(&f.sha256)).collect();
            if these.is_empty() {
                return Err(err);
            }
            for some in these.chunks(TOGETHER) {
                self.go_on()?;
                far((sent.len() - these.len()) as u64, files.len() as u64);
                for r in e.on.block_on(join_all(some.iter().map(|f| self.send(n, f)))) {
                    r?;
                }
            }
        }
    }
    async fn send(&self, n: &Naget, f: &Piece) -> Result<()> {
        let b = std::fs::read(self.at(f))?;
        let ask = || n.to(Method::PUT, &format!("/indexes/{}/files/{}", self.name, f.sha256)).timeout(PATIENCE).header("content-type", "application/octet-stream").body(b.clone());
        n.ask_on(ask, THIS, self.stop).await.map(drop)
    }

    /// Takes away the files that belong to nothing any more.
    fn sweep(&self, files: &[Piece]) {
        let stays: HashSet<&str> = files.iter().map(|f| f.sha256.as_str()).chain([STATE]).collect();
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten().filter(|f| !stays.contains(&*f.file_name().to_string_lossy())) {
            _ = std::fs::remove_file(f.path());
        }
    }
    /// Takes away those of these files that are not what they were. False: there is nothing wrong with any of them here.
    fn mend(&self, files: &[Piece]) -> bool {
        let bad: Vec<PathBuf> = files.iter().filter(|f| fingerprint(&self.at(f)).ok().as_ref() != Some(&f.sha256)).map(|f| self.at(f)).collect();
        bad.iter().for_each(|f| _ = std::fs::remove_file(f));
        !bad.is_empty()
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- a thing as the others get it

/// What goes with a text: all that a search finds it by, and a list and a preview show of it. What is said as it is not is
/// left out.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Card {
    title: String,
    kind: String,
    /// An address. What lies on a disk is opened on that computer alone.
    open: String,
    place: String,
    /// What it is from there ("Outlook, anna@example.org"), and which computer that is.
    from: String,
    computer: String,
    author: String,
    people: Vec<String>,
    created: Option<Millis>,
    modified: Option<Millis>,
    mime: String,
    size: u64,
    starred: bool,
    /// The parts of its text: what the place of each is called, and how long it is in bytes.
    parts: Vec<(String, usize)>,
    extra: Map<String, Value>,
    details: Vec<Value>,
}
impl Card {
    /// No more than Naget's program takes: what can be missed most easily goes first.
    fn fitting(mut self) -> Value {
        let short = |c: &Card| Value::Object(crate::collections::short(&json!(c)));
        let fits = |v: &Value| v.to_string().len() <= CARD;
        for s in [&mut self.title, &mut self.open, &mut self.place, &mut self.author] {
            s.truncate(s.floor_char_boundary(4000));
        }
        let less: [fn(&mut Card); 4] = [|c| c.details.clear(), |c| c.extra.clear(), |c| c.parts.clear(), |c| c.people.clear()];
        let mut v = short(&self);
        for leave in less {
            if fits(&v) {
                break;
            }
            leave(&mut self);
            v = short(&self);
        }
        v
    }
}

/// An address, which means the same on each computer. A path, or what begins like one of Windows' drives, means something
/// else there; which addresses may be opened at all, the window says.
fn address(open: &str) -> &str {
    let scheme = open.split_once(':').map_or("", |x| x.0);
    let is = scheme.len() > 1 && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)) && !scheme.eq_ignore_ascii_case("file");
    if is { open } else { "" }
}

/// The text of a thing as it was before it was cut into passages: its parts, each with what its place is called.
fn texts(passages: &[Chunk]) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = vec![];
    let (mut heads, mut before): (Vec<String>, Option<&Chunk>) = (vec![], None);
    // what says how a long one begins and what its parts are called is made anew
    for c in passages.iter().filter(|c| c.place != OVERVIEW && !c.text.trim().is_empty()) {
        // further down the place also says which heading it is under, and that stands in the text
        let place = c.place.split(" › ").next().unwrap_or_default();
        let under = !place.is_empty() && heads.iter().any(|h| h.starts_with(place));
        let next = before.is_some_and(|b| b.ord + 1 == c.ord && b.media.is_none() && c.media.is_none());
        let own = before.filter(|_| next).map_or(c.text.as_str(), |b| after(&b.text, &c.text));
        match all.last_mut().filter(|l| next && (under || l.0 == place)) {
            Some(last) => last.1.push_str(&format!("\n\n{}", own.trim_start_matches('\n'))),
            None => all.push((place.into(), own.into())),
        }
        heads.extend(c.text.lines().filter_map(|l| md::heading_of(l.trim_end())).map(|h| h.1.to_string()));
        before = Some(c);
    }
    all
}

/// A thing as a document for Naget's program.
fn document(id: &str, i: &Item, passages: &[Chunk], details: Vec<Value>, from: String, computer: &str) -> Value {
    let (mut text, mut parts) = (String::new(), vec![]);
    for (place, part) in texts(passages) {
        let room = TEXT.saturating_sub(text.len());
        let part = &part[..part.floor_char_boundary(room)];
        text.push_str(part);
        parts.push((place, part.len()));
    }
    // of one that is of a piece there is nothing to say
    if parts.iter().all(|p| p.0.is_empty()) && parts.len() < 2 {
        parts.clear();
    }
    let card = Card {
        title: i.title.clone(),
        kind: i.kind.id().into(),
        open: address(&i.open).into(),
        place: i.place.clone(),
        from,
        computer: computer.into(),
        author: i.author.clone(),
        people: i.people.clone(),
        created: i.created,
        modified: i.modified,
        mime: i.mime.clone(),
        size: i.size,
        starred: i.starred,
        parts,
        extra: i.extra.clone(),
        details,
    };
    json!({"id": id, "text": text, "metadata": card.fitting()})
}

/// What a document of another computer is here. One that another program put there, with Naget's own libraries, is found by
/// what it says as well.
fn found(id: &str, d: &Value) -> Option<Found> {
    let (text, m) = (d["text"].as_str()?, &d["metadata"]);
    let c: Card = serde_json::from_value(m.clone()).unwrap_or_else(|_| {
        let said = |k: &str| m[k].as_str().unwrap_or_default().to_string();
        Card { title: said("title"), open: said("url"), ..Default::default() }
    });
    let first = || text.lines().map(|l| l.trim_matches(['#', ' ', '*'])).find(|l| !l.is_empty()).map(|l| l[..l.floor_char_boundary(160)].to_string());
    let title = Some(in_one_line(c.title.trim())).filter(|t| !t.is_empty()).or_else(first).unwrap_or_else(|| id.into());
    let (mut parts, mut at) = (vec![], 0);
    for (place, n) in &c.parts {
        let Some(part) = text.get(at..at + n) else { break };
        parts.push(Part::at(part, place.as_str()));
        at += n;
    }
    if at != text.len() {
        parts = vec![Part::text(text)];
    }
    let place = [c.computer.as_str(), c.place.as_str()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(WAY);
    let mut extra = c.extra;
    for (k, v) in [("from", c.from), ("computer", c.computer)].into_iter().filter(|x| !x.1.is_empty()) {
        extra.insert(k.into(), json!(v));
    }
    Some(Found {
        ext: id.into(),
        kind: Some(Kind::from_id(&c.kind).unwrap_or(Kind::Document)),
        title,
        open: address(&c.open).into(),
        place,
        author: c.author,
        people: c.people,
        created: c.created,
        modified: c.modified,
        version: version(d),
        mime: c.mime,
        size: c.size,
        starred: c.starred,
        parts,
        extra,
        details: c.details,
        ..Default::default()
    })
}
/// Changes when anything in a document does.
fn version(d: &Value) -> String {
    format!("{:x}", hash64(&[d["text"].as_str().unwrap_or_default(), &d["metadata"].to_string()]))
}

/// What the documents of this computer begin with. It is made by chance, and beside the index, which may be made anew.
fn device(e: &Engine) -> Result<String> {
    let at = e.dir.join(PRIVATE).join("computer");
    match std::fs::read_to_string(&at) {
        Ok(s) if s.len() == 16 => Ok(s),
        _ => {
            let new = crate::secret()?[..16].to_string();
            std::fs::create_dir_all(e.dir.join(PRIVATE))?;
            std::fs::write(&at, &new)?;
            Ok(new)
        }
    }
}
/// The document of a thing: short, however long its name is in its source.
fn id_of(device: &str, source: &str, ext: &str) -> String {
    format!("{device}/{}", &hex(&Sha256::digest(format!("{source}\n{ext}")))[..32])
}
/// What this computer is called.
fn computer() -> String {
    #[cfg(unix)]
    let name = rustix::system::uname().nodename().to_string_lossy().into_owned();
    // (the variable COMPUTERNAME is not there in every program that starts another)
    #[cfg(windows)]
    let name = {
        use winapi_util::sysinfo::{ComputerNameKind, get_computer_name};
        get_computer_name(ComputerNameKind::PhysicalDnsHostname).unwrap_or_default().to_string_lossy().into_owned()
    };
    name.split('.').next().unwrap_or_default().trim().into()
}

// ---- keeping in step

/// Has a collection the same here and at Naget: takes in what others changed there, then sends what changed here.
pub fn read(e: &Engine, p: &Private, out: &mut Intake, again: &mut Option<Millis>) -> Result<Done> {
    let stop = out.stopping();
    let r = in_step(e, p, out, &stop);
    let Err(err) = &r else { return Ok(Done::Part) };
    if stop() || err.is::<Stopped>() {
        *again = Some(now() + 60_000);
        return Ok(Done::Part);
    }
    // what only the user can put right is not tried more often than it is looked at anyway
    if err.is::<Unfit>() || err.downcast_ref::<Refused>().is_some_and(|r| r.status < 500 && r.status != 429) {
        *again = Some(now() + p.every_minutes.max(5) as Millis * 60_000);
    }
    r.map(|()| Done::Part)
}

fn in_step(e: &Engine, p: &Private, out: &mut Intake, stop: &(dyn Fn() -> bool + Sync)) -> Result<()> {
    let n = Naget::signed(e)?;
    let key = crate::keys::get(&key_of(&p.name))?.ok_or_else(no_key)?;
    let dir = folder(e, &p.name);
    std::fs::create_dir_all(&dir)?;
    let (shelf, mut state) = (Shelf { program: program(e)?, name: &p.name, key, stop, dir }, State::read(&folder(e, &p.name)));
    let r = (|| {
        for _ in 0..ROUNDS {
            shelf.go_on()?;
            match e.on.block_on(there(&n, &p.name))? {
                Some(there) => {
                    ensure!(there.encrypted, unfit("This collection is not encrypted at Naget, so Crowler does not take part in it."));
                    if there.revision != state.revision || there.files.iter().any(|f| !shelf.has(f)) {
                        shelf.fetch(e, &n, &there.files, |done, all| out.progress(done, all))?;
                        let own = take_in(e, &shelf, &there.files, out)?;
                        // of what is there from this computer and not known here, nothing is known: it is written again, or goes
                        let own = own.into_iter().map(|id| { let mark = state.own.remove(&id).unwrap_or_default(); (id, mark) }).collect();
                        state = State { revision: there.revision, files: there.files, own, at: state.at };
                        state.save(&shelf.dir)?;
                    }
                }
                None if state.revision > 0 => return Err(unfit("Naget does not have this collection any more: it was taken out there. Take it out here as well, or keep it anew.")),
                None => {}
            }
            if put_in(e, p, &n, &shelf, &mut state, out)? {
                state.at = now();
                return state.save(&shelf.dir);
            }
        }
        bail!("Your other computers are changing this collection at the same moment. It is tried again soon.")
    })();
    if r.as_ref().is_err_and(|err| err.is::<Broken>()) && !shelf.mend(&state.files) && !state.files.is_empty() {
        return Err(unfit("This collection is damaged at Naget. Take it out there as well, and keep it anew."));
    }
    shelf.sweep(&state.files);
    r
}

/// Takes in what is from other computers, and takes away what no longer is. Gives the names of the documents that are from
/// this one.
fn take_in(e: &Engine, shelf: &Shelf, files: &[Piece], out: &mut Intake) -> Result<Vec<String>> {
    let (device, mut own, mut came) = (format!("{}/", device(e)?), vec![], HashSet::new());
    shelf.each(files, |id, d| {
        if id.starts_with(&device) {
            own.push(id.to_string());
            return Ok(());
        }
        came.insert(id.to_string());
        if out.version(id).as_deref() == Some(&version(d)) {
            out.same(id);
            return Ok(());
        }
        found(id, d).map_or(Ok(()), |f| out.put(f))
    })?;
    out.write()?;
    let gone: Vec<String> = e.ix.store.read_times(out.src)?.into_keys().filter(|id| !came.contains(id)).collect();
    for some in gone.chunks(500) {
        e.ix.remove(&e.ix.store.by_ext(out.src, some)?)?;
    }
    Ok(own)
}

/// Sends what changed in the things of this computer. False: another one was quicker, and its changes come first.
fn put_in(e: &Engine, p: &Private, n: &Naget, shelf: &Shelf, state: &mut State, out: &mut Intake) -> Result<bool> {
    let (device, computer) = (device(e)?, computer());
    let mut there = HashSet::new();
    let mut write: Vec<(u32, String, String)> = vec![];
    if !p.of.is_empty() {
        e.ix.called(std::slice::from_ref(&p.of), &[]).map_err(|_| unfit("The collection that this computer puts there is gone. Choose another for it, or take this out."))?;
        for (item, source, ext, mark) in e.ix.store.marks(&in_it(e, &p.of)?)? {
            let id = id_of(&device, &source, &ext);
            if state.own.get(&id) != Some(&mark) {
                write.push((item, id.clone(), mark));
            }
            there.insert(id);
        }
    }
    let mut gone: Vec<String> = state.own.keys().filter(|id| !there.contains(*id)).cloned().collect();
    // in an index that is made anew most is not there yet
    if !gone.is_empty() && still_coming(e)? {
        gone.clear();
    }
    let (all, mut done) = (write.len(), 0);
    while done < all || !gone.is_empty() {
        shelf.go_on()?;
        out.progress(done as u64, all as u64);
        let (mut bytes, mut wrote) = (0, vec![]);
        let files = shelf.write(&state.files, &gone.iter().map(String::as_str).collect::<Vec<_>>(), |to| {
            while done < all && bytes < PORTION {
                let some = &write[done..all.min(done + 100)];
                done += some.len();
                // (what is gone since is taken out the next time)
                for ((i, passages), (_, id, mark)) in e.ix.store.whole(&some.iter().map(|w| w.0).collect::<Vec<_>>())?.iter().filter_map(|w| Some((w.1.as_ref()?, some.iter().find(|s| s.0 == w.0)?))) {
                    let line = document(id, i, passages, e.ix.store.details(i.id)?, e.ix.source_name(&i.source), &computer).to_string();
                    writeln!(to, "{line}")?;
                    bytes += line.len();
                    wrote.push((id.clone(), mark.clone()));
                }
            }
            Ok(())
        })?;
        if size(&files) > p.most_mb * 1_000_000 {
            return Err(unfit(format!("At Naget this would take {} MB, and you allow it {}. Choose a smaller collection, or allow it more.", size(&files) / 1_000_000, p.most_mb)));
        }
        let revision = match shelf.publish(e, n, state.revision, &files, |_, _| {}) {
            Err(err) if is(&err, OTHER) => return Ok(false),
            r => r?,
        };
        (state.revision, state.files) = (revision, files);
        gone.drain(..).for_each(|id| _ = state.own.remove(&id));
        state.own.extend(wrote);
        state.save(&shelf.dir)?;
    }
    Ok(true)
}
/// Whether something that is read now was never read whole: what is not there yet may still come.
fn still_coming(e: &Engine) -> Result<bool> {
    let first = |id: &str| e.board.shown(id).is_some_and(|s| s.reading || s.due.is_some_and(|d| d <= now()));
    Ok(e.ix.store.sources()?.iter().any(|s| s.2.is_none() && !s.1.starts_with(PRIVATE) && first(&s.1)))
}

#[cfg(test)]
mod tests {
    use crowler_core::Media;
    use crowler_core::chunk::{Form, Sizes, pieces as cut};

    use super::*;

    #[test]
    fn a_code_opens_a_collection_elsewhere() {
        let key = STANDARD.encode([7; 32]);
        let made = code("Boats and\ntides", "crowler-1f00aa", &key);
        assert_eq!(made, format!("Boats and tides crowler-1f00aa#{key}"));
        assert_eq!(read_code(&format!("  {made}\n")), Some(("Boats and tides".into(), "crowler-1f00aa".into(), key.clone())));
        // one that another program made has no title, and may have any name that Naget takes
        assert_eq!(read_code(&format!("my_notes#{key}")), Some((String::new(), "my_notes".into(), key.clone())));
        for wrong in ["", "crowler-1f00aa", "crowler-1f00aa#", "crowler-1f00aa#c2hvcnQ=", &format!("../notes#{key}"), &format!("Notes#{key}"), &format!("#{key}"), &format!("a?b#{key}")] {
            assert_eq!(read_code(wrong), None, "{wrong}");
        }
    }

    fn item(kind: Kind) -> Item {
        Item { id: 1, source: "files".into(), ext: "/Users/ada/Boats/plan.pdf".into(), kind, title: "plan.pdf".into(), open: "/Users/ada/Boats/plan.pdf".into(), place: "~/Boats".into(), author: "Ada".into(), people: vec!["Ada".into(), "Ben".into()], created: Some(1_000), modified: None, added: 5, mime: "application/pdf".into(), size: 77, uses: 3, used: None, opens: 1, opened: None, starred: true, pinned: true, category: "Boats".into(), keywords: vec![], summary: String::new(), extra: Map::from_iter([("pages".to_string(), json!(2))]), hash: 0, set: 0 }
    }
    fn passages(parts: Vec<Part>, kind: Kind) -> Vec<Chunk> {
        cut(parts, Form::of(kind, ""), Sizes::default()).into_iter().enumerate().map(|(n, p)| Chunk { id: n as u64, item: 1, ord: n as u32, text: p.text, place: p.place, media: p.media, page: p.page }).collect()
    }

    #[test]
    fn a_thing_is_the_same_on_the_other_computer_but_for_where_it_is() {
        let parts = vec![Part::at("The hull is red.", "page 1"), Part::at("The mast is oak. — Ärger", "page 2"), Part::Picture { media: Media::Kept("a.webp".into()), place: "page 2".into(), words: "a boat at the quay".into(), page: false }];
        let details = vec![json!({"type": "Product", "rating": 4.5})];
        let d = document("aa/bb", &item(Kind::Document), &passages(parts, Kind::Document), details.clone(), "Files".into(), "attic");
        let f = found("aa/bb", &d).unwrap();
        assert_eq!((f.ext.as_str(), f.kind, f.title.as_str(), f.place.as_str(), f.author.as_str()), ("aa/bb", Some(Kind::Document), "plan.pdf", "attic / ~/Boats", "Ada"));
        assert_eq!((f.created, f.modified, f.size, f.starred, &f.details), (Some(1_000), None, 77, true, &details));
        assert_eq!(f.extra, Map::from_iter([("pages", json!(2)), ("from", json!("Files")), ("computer", json!("attic"))].map(|(k, v)| (k.to_string(), v))));
        // nothing of this computer is opened by what another one says
        assert_eq!(f.open, "");
        assert!(!d.to_string().contains("/Users/ada"), "{d}");
        let texts: Vec<(&str, &str)> = f.parts.iter().map(|p| if let Part::Text { text, place } = p { (place.as_str(), text.as_str()) } else { panic!("{p:?}") }).collect();
        assert_eq!(texts, [("page 1", "The hull is red."), ("page 2", "The mast is oak. — Ärger"), ("page 2", "a boat at the quay")]);
        // the same again has the same mark, and another text has another
        assert_eq!(f.version, version(&d));
        let mut other = d.clone();
        other["text"] = json!("Else.");
        assert!(version(&other) != f.version && found("aa/bb", &other).unwrap().parts.len() == 1);
    }

    #[test]
    fn a_long_text_is_put_together_again() {
        let part = |n: usize| (0..60).map(|i| format!("Sentence {i} of chapter {n} tells of the sea and of the boats on it.")).collect::<Vec<_>>().join(if n == 2 { "\n\n" } else { " " });
        let whole = format!("# The sea\n\nIt is large.\n\n## Tides\n\n{}\n\n## Boats\n\n{}", part(1), part(2));
        let cut = passages(vec![Part::text(whole.as_str())], Kind::Document);
        assert!(cut.len() > 8 && cut.iter().any(|c| c.place == "Boats") && cut.iter().any(|c| c.place == OVERVIEW), "{}", cut.len());
        let again = texts(&cut);
        assert_eq!(again.len(), 1, "{:?}", again.iter().map(|t| &t.0).collect::<Vec<_>>());
        let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(flat(&again[0].1), flat(&whole));
        assert_eq!(again[0].0, "");
    }

    #[test]
    fn a_card_is_no_larger_than_it_may_be() {
        let mut i = item(Kind::Page);
        (i.open, i.people) = ("https://example.com/a".into(), (0..9000).map(|n| format!("Person {n}")).collect());
        let d = document("a/b", &i, &passages(vec![Part::text("Hello there")], Kind::Page), vec![json!({"type": "Review", "text": "x".repeat(70_000)})], "Web".into(), "attic");
        assert!(d["metadata"].to_string().len() <= CARD);
        let f = found("a/b", &d).unwrap();
        assert_eq!((f.open.as_str(), f.people.len(), f.details.len(), f.kind), ("https://example.com/a", 0, 0, Some(Kind::Page)));
    }

    #[test]
    fn what_other_programs_keep_there_is_found_too() {
        let of = |v: Value| found("7", &v).unwrap();
        let f = of(json!({"id": "7", "text": "# Knots\n\nA bowline holds.", "metadata": {"url": "https://knots.example/", "created": "yesterday", "title": "All knots"}}));
        assert_eq!((f.title.as_str(), f.open.as_str(), f.kind), ("All knots", "https://knots.example/", Some(Kind::Document)));
        let f = of(json!({"id": "7", "text": "# Knots\n\nA bowline holds.", "metadata": {}}));
        assert_eq!((f.title.as_str(), f.place.as_str(), f.parts.len()), ("Knots", "", 1));
        assert_eq!(of(json!({"id": "7", "text": " ", "metadata": {}})).title, "7");
        for (open, is) in [("/Applications/Evil.app", ""), ("C:\\evil.exe", ""), ("file:///etc/hosts", ""), ("evil", ""), ("message://%3Ca%3E", "message://%3Ca%3E"), ("https://a.example", "https://a.example")] {
            assert_eq!(address(open), is, "{open}");
        }
    }

    #[test]
    fn the_program_is_found_in_its_package() {
        let mut all = tar::Builder::new(flate2::write::GzEncoder::new(vec![], Default::default()));
        for (name, holds) in [("package/README.md", "read me"), ("package/naget-local", "a program"), ("package/package.json", "{}")] {
            let mut h = tar::Header::new_gnu();
            h.set_size(holds.len() as u64);
            h.set_cksum();
            all.append_data(&mut h, name, holds.as_bytes()).unwrap();
        }
        let packed = all.into_inner().unwrap().finish().unwrap();
        assert_eq!(unpacked(&packed).unwrap(), b"a program");
        assert!(unpacked(&packed[..20]).is_err());
        // each package is told from the others, and there is one for each computer that Crowler is made for
        assert_eq!(PROGRAMS.iter().map(|p| p.3).collect::<HashSet<_>>().len(), 6);
        assert!(PROGRAMS.iter().all(|p| STANDARD.decode(p.3).unwrap().len() == 64));
    }
}
