//! Downloads of one's own data, as services hand them out on request: one source for all of them.
//!
//! The user names folders or .zip files. What is in them is recognised by its files, never by how the archive is
//! called: services name their folders in the language of the account. Several downloads of one service are read as
//! one. What is in more than one comes in once, as the newest has it, because a newer download may hold only the last
//! months, or only a part. What the service itself no longer has goes when the user removes the older download.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, Kind, Media, Millis, Part, hash64, said};
use serde_json::Value;

use crate::chats::{self, Chat, Message, version};
use crate::here::{Here, inside};
use crate::ledger::{Ledger, skipped};
use crate::recipe::{is_picture, picture_type};
use crate::{text, times};

mod apple;
mod assistants;
mod books;
mod calendar;
mod cards;
mod chat_exports;
mod csv;
mod dates;
mod dayone;
mod discord;
mod evernote;
mod films;
mod google;
mod json;
mod linkedin;
mod meta;
mod notion;
mod pack;
mod pages;
mod recognise;
mod reddit;
mod slack;
mod spotify;
mod x;

use pack::Entry;
use recognise::Service;

/// Raised when downloads are read better, so that all are read again.
const VERSION: u32 = 1;
/// A picture larger than this is not looked at.
const PICTURE: u64 = 60 << 20;
/// Pictures of one item that are kept.
const PICTURES: usize = 20;

pub struct Downloads {
    pub here: Here,
}

/// The files of one service in one folder or archive.
pub struct Root {
    /// The name of the archive or folder they are in.
    pub name: String,
    pub at: Millis,
    /// Their paths start where the service's own folders do.
    pub files: Vec<Entry>,
    by_path: HashMap<String, usize>,
}

impl Root {
    fn new(name: String, at: Millis, files: Vec<Entry>) -> Root {
        let by_path = files.iter().enumerate().map(|(i, f)| (f.path.to_lowercase(), i)).collect();
        Root { name, at, files, by_path }
    }
    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.by_path.get(&path.to_lowercase()).map(|i| &self.files[*i])
    }
}

/// All downloads of one service, the newest first.
#[derive(Default)]
pub struct Set {
    pub roots: Vec<Root>,
}

impl Set {
    pub fn files(&self) -> impl Iterator<Item = &Entry> {
        self.roots.iter().flat_map(|r| r.files.iter())
    }
    /// A file by its path, in whichever archive it is: a large download comes in several.
    pub fn find(&self, path: &str) -> Option<&Entry> {
        let path = path.trim_start_matches("./").trim_start_matches('/');
        self.roots.iter().find_map(|r| r.find(path))
    }
    /// The files this is true for, the newest download first.
    pub fn those(&self, fits: impl Fn(&Entry) -> bool) -> Vec<&Entry> {
        self.files().filter(|e| fits(e)).collect()
    }
    /// The files with one of these names, also with a number at the end ("posts_2.json", "tweets-part1.js").
    pub fn named(&self, names: &[&str], endings: &[&str]) -> Vec<&Entry> {
        self.those(|e| endings.contains(&e.ending().as_str()) && names.iter().any(|n| base(e.stem()) == *n))
    }
}

/// "Posts_12" and "tweets-part3" without what counts them, in small letters.
fn base(stem: &str) -> String {
    let s = stem.to_lowercase();
    let cut = s.trim_end_matches(|c: char| c.is_ascii_digit());
    if cut.len() == s.len() { s } else { cut.trim_end_matches("-part").trim_end_matches(['_', '-', ' ']).to_string() }
}

/// One mark for some files.
fn mark(files: &[&Entry]) -> String {
    format!("{:x}", hash64(&[&files.iter().map(|e| format!("{} {:x}", e.path, e.mark)).collect::<Vec<_>>().join("\n")]))
}

/// A short name for what has none of its own: always the same for the same words.
pub fn short(words: &[&str]) -> String {
    format!("{:016x}", hash64(words))
}

/// A picture in an archive, or in a file with other things: kept by Crowler when, and only when, its item is handed in.
enum Stand {
    In(Entry),
    Here(Vec<u8>),
}

/// The real sink, with the pictures of archives kept on the way.
pub struct Through<'a> {
    out: &'a mut dyn Sink,
    stand: HashMap<String, Stand>,
}

impl Sink for Through<'_> {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.out.version(ext)
    }
    fn put(&mut self, mut item: Found) -> Result<()> {
        let mut parts = vec![];
        for p in std::mem::take(&mut item.parts) {
            let Part::Picture { media: Media::Kept(name), place, words, page } = p else {
                parts.push(p);
                continue;
            };
            let bytes = match self.stand.get(&name) {
                Some(Stand::In(e)) => e.bytes(PICTURE).ok(),
                Some(Stand::Here(b)) => Some(b.clone()),
                // out of a document that came with it: kept already
                None => {
                    parts.push(Part::Picture { media: Media::Kept(name), place, words, page });
                    continue;
                }
            };
            match bytes.filter(|b| can_be_seen(b)) {
                Some(b) => parts.push(Part::Picture { media: self.out.keep(&name, &b)?, place, words, page }),
                // the words that came with it are worth keeping
                None if !words.is_empty() => parts.push(Part::Text { text: words, place }),
                None => {}
            }
        }
        item.parts = parts;
        self.out.put(item)
    }
    fn same(&mut self, ext: &str) {
        self.out.same(ext);
    }
    fn gone(&mut self, ext: &str) {
        self.out.gone(ext);
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.out.uses(ext, uses, used);
    }
    fn cursor(&self) -> String {
        self.out.cursor()
    }
    fn set_cursor(&mut self, cursor: &str) {
        self.out.set_cursor(cursor);
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> Result<Media> {
        self.out.keep(name, bytes)
    }
    fn inside(&mut self, name: &str, mime: &str, bytes: &[u8]) -> Vec<Part> {
        self.out.inside(name, mime, bytes)
    }
    fn stop(&self) -> bool {
        self.out.stop()
    }
    fn progress(&mut self, done: u64, all: u64) {
        self.out.progress(done, all);
    }
    fn warn(&mut self, what: String) {
        self.out.warn(what);
    }
}

/// Pictures of iPhones (HEIC) can be opened by the Mac, and by nothing Crowler has elsewhere.
fn can_be_seen(b: &[u8]) -> bool {
    picture_type(b).is_some() || cfg!(target_os = "macos") && b.get(4..8) == Some(b"ftyp") && b.get(8..12).is_some_and(|k| [b"heic", b"heix", b"mif1", b"msf1", b"hevc"].contains(&k.try_into().unwrap_or(b"none")))
}

/// What the reader of a service works with.
pub struct Desk<'a> {
    pub here: &'a Here,
    pub how: &'a AppSource,
    pub ledger: Ledger,
    pub out: Through<'a>,
    pub service: Service,
    /// Files that could not be read are told once.
    told: HashSet<String>,
    /// A file of the part being read could not be read to its end.
    broken: bool,
}

/// Why a service was not read to its end, when nobody has to be told any more.
#[derive(Debug, PartialEq)]
enum Ended {
    /// The user stopped it, or the app closes.
    Stopped,
    /// A file could not be read, and that was told.
    Told,
}
impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if *self == Ended::Stopped { "stopped" } else { "a file could not be read" })
    }
}
impl std::error::Error for Ended {}

impl<'a> Desk<'a> {
    pub fn go_on(&self) -> Result<()> {
        if self.out.stop() { Err(Ended::Stopped.into()) } else { Ok(()) }
    }

    /// Starts a part of a download, such as "posts". None when there is nothing to do: it is as it was, there is none,
    /// or the user left it out.
    pub fn part(&mut self, name: &str, files: &[&Entry]) -> Result<Option<Items>> {
        self.go_on()?;
        if files.is_empty() {
            return Ok(None);
        }
        let key = format!("{} {name}", self.service.key());
        let mark = mark(files);
        if self.ledger.same(&key, &mark) {
            return Ok(None);
        }
        let s = self.service.name();
        if skipped(self.how, &[name, &format!("{s} {name}")]) {
            self.ledger.keep(&mut self.out, &key, mark, vec![], Value::Null);
            return Ok(None);
        }
        self.broken = false;
        Ok(Some(Items { key, mark, seen: HashSet::new(), names: vec![], since: times::since(self.how.days) }))
    }

    /// Goes through a file; what cannot be read is told, and the rest of the download is read all the same.
    pub fn file(&mut self, e: &Entry, read: impl FnOnce(&mut Desk<'a>) -> Result<()>) -> Result<()> {
        self.go_on()?;
        match read(self) {
            Err(why) if !why.is::<Ended>() => {
                self.broken = true;
                self.unread(e, &why);
                Ok(())
            }
            r => r,
        }
    }
    pub fn unread(&mut self, e: &Entry, why: &anyhow::Error) {
        if self.told.insert(e.path.clone()) && self.told.len() <= 20 {
            let line = format!("{}: {} could not be read: {}", self.service.name(), e.name(), said(why));
            self.out.warn(line);
        }
    }

    /// A picture to go with an item. None for a file that is not one.
    pub fn picture(&mut self, e: &Entry) -> Option<Media> {
        let by_name = is_picture(Path::new(e.name()));
        // ChatGPT gives pictures names that do not say what they are
        if !by_name && !["dat", "jfif"].contains(&e.ending().as_str()) {
            return None;
        }
        e.on_disk().filter(|_| by_name).or_else(|| self.stand(e))
    }
    fn stand(&mut self, e: &Entry) -> Option<Media> {
        let name = format!("{}.{}", short(&[self.service.key(), &e.path, &format!("{:x}", e.mark)]), e.ending());
        self.out.stand.insert(name.clone(), Stand::In(e.clone()));
        Some(Media::Kept(name))
    }
    /// A picture that is inside another file.
    pub fn picture_of(&mut self, bytes: Vec<u8>) -> Option<Media> {
        let ending = picture_type(&bytes)?.rsplit('/').next().unwrap_or("jpeg");
        let name = format!("{:016x}{:x}.{ending}", hash64(&[&String::from_utf8_lossy(&bytes)]), bytes.len());
        self.out.stand.insert(name.clone(), Stand::Here(bytes));
        Some(Media::Kept(name))
    }

    /// Hands in a chat that was put together from all downloads, when anything in it changed.
    pub fn whole_chat(&mut self, chat: &Chat, messages: Vec<Message>) -> Result<()> {
        self.go_on()?;
        let mut all: Vec<String> = messages.iter().map(|m| format!("{} {} {}", m.id, m.who, short(&[&m.text, &m.pictures.iter().map(|(p, w)| format!("{} {w}", p.code())).collect::<String>()]))).collect();
        all.sort();
        all.dedup();
        let mark = short(&[&chat.name, &chat.open, &chat.people.join("\n"), &all.join("\n")]);
        if self.ledger.same(&chat.id, &mark) {
            self.out.stand.clear();
            return Ok(());
        }
        self.chat(chat, &mark, messages)
    }

    /// Hands in a chat. Its messages come from all downloads: what is there twice is taken once.
    pub fn chat(&mut self, chat: &Chat, mark: &str, mut messages: Vec<Message>) -> Result<()> {
        let mut seen = HashSet::new();
        messages.retain(|m| seen.insert(m.id.clone()));
        messages.sort_by_key(|m| m.at);
        let done = chats::hand_in(chat, mark, messages, self.how, &mut self.ledger, &mut self.out);
        self.out.stand.clear();
        done
    }
}

/// The items of one part of a download while it is read.
pub struct Items {
    key: String,
    mark: String,
    seen: HashSet<String>,
    names: Vec<String>,
    since: Option<Millis>,
}

impl Items {
    /// An item to fill in and give to `add`. `id` is the service's own, or `short` of what never changes about it.
    pub fn make(&self, kind: Kind, id: &str, title: &str) -> Found {
        Found::new(kind, self.name(id), text::title(title, 200))
    }
    /// The name an item of this part has.
    pub fn name(&self, id: &str) -> String {
        format!("{}:{id}", self.key)
    }
    /// Whether a newer download had it already.
    pub fn has(&self, id: &str) -> bool {
        self.seen.contains(&self.name(id))
    }
    pub fn add(&mut self, desk: &mut Desk, mut f: Found) -> Result<()> {
        let old = self.since.is_some_and(|s| f.used.or(f.modified).or(f.created).is_some_and(|t| t < s));
        if self.seen.insert(f.ext.clone()) && !old {
            let mut pictures = 0;
            f.parts.retain(|p| {
                pictures += usize::from(matches!(p, Part::Picture { .. }));
                pictures <= PICTURES || matches!(p, Part::Text { .. })
            });
            if f.place.is_empty() {
                f.place = desk.service.name().into();
            }
            // others may have written it, so a path is only taken for a file of the download itself
            if !f.open.contains("://") && !places(desk.here, desk.how).iter().any(|p| inside(&f.open, p)) {
                f.open.clear();
            }
            f.version = if f.uses > 0 { format!("{}.{}.{}", version(&f), f.uses, f.used.unwrap_or(0)) } else { version(&f) };
            self.names.push(f.ext.clone());
            if desk.out.version(&f.ext).is_some_and(|v| v == f.version) {
                desk.out.same(&f.ext);
            } else {
                desk.go_on()?;
                desk.out.put(f)?;
            }
        }
        desk.out.stand.clear();
        Ok(())
    }
    pub fn end(mut self, desk: &mut Desk) {
        if desk.broken {
            // what was there before may only be out of sight: it stays, and all is read again the next time
            let known: HashSet<&String> = self.names.iter().collect();
            let mut before = desk.ledger.before(&self.key).map(|u| u.items(&self.key)).unwrap_or_default();
            before.retain(|b| !known.contains(b));
            self.names.append(&mut before);
            self.mark.clear();
        }
        desk.ledger.keep(&mut desk.out, &self.key, self.mark, self.names, Value::Null);
    }
}

/// Words as an item's text, when there are any.
pub fn words(f: &mut Found, s: &str) {
    let s = text::tidy(s);
    if !s.trim().is_empty() {
        f.parts.push(Part::text(s));
    }
}

/// The name of a file at the end of an address or a path: "[holiday.mp4]".
pub fn file_named(address: &str) -> String {
    let last = address.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').rsplit(['/', '\\']).next().unwrap_or("");
    let last = percent_encoding::percent_decode_str(last).decode_utf8_lossy();
    if last.is_empty() { String::new() } else { format!("[{last}]") }
}

/// The folders and archives the user named: one as text, or a list.
fn places(here: &Here, how: &AppSource) -> Vec<PathBuf> {
    let named: Vec<&str> = match how.with.get("folder") {
        Some(Value::String(s)) => s.lines().collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    let mut all: Vec<PathBuf> = named.into_iter().map(str::trim).filter(|s| !s.is_empty()).map(|s| here.path(s)).collect();
    // one inside another is read with it
    all.sort();
    all.dedup_by(|b, a| b.starts_with(&*a));
    all
}

impl Reader for Downloads {
    fn id(&self) -> &str {
        "downloads"
    }
    fn name(&self) -> &str {
        "Downloaded data"
    }
    fn about(&self) -> &str {
        "The files a service gives you when you ask for your own data, such as Discord, Instagram, LinkedIn, X, Google, ChatGPT or Spotify, from the folders or .zip files you name"
    }
    /// The folder is known only from the settings, which this question does not come with: `read` says when it is missing.
    fn access(&self) -> Access {
        Access::Ready
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let named = places(&self.here, how);
        if named.is_empty() {
            bail!("Choose the folder or the .zip files with your downloaded data in the settings of this source.");
        }
        let (there, away): (Vec<PathBuf>, Vec<PathBuf>) = named.into_iter().partition(|p| p.exists());
        if there.is_empty() {
            bail!("The folder with your downloaded data is not there. If it is on a drive, plug the drive in, or choose the folder again.");
        }
        for p in &away {
            out.warn(format!("{} is not there now: what was read from it stays", p.file_name().unwrap_or_default().to_string_lossy()));
        }
        let (disk, mark) = pack::on_disk(&there);
        let mut ledger = Ledger::open(out, how, VERSION);
        if away.is_empty() && ledger.untouched(&mark) {
            return Ok(ledger.close(out, true));
        }
        let found = pack::open(disk, &|| out.stop());
        // while something is out of sight, nothing counts as gone
        let mut all = away.is_empty() && found.wrong.is_empty() && !out.stop();
        for (name, why) in &found.wrong {
            out.warn(format!("{name} could not be opened: {why}"));
        }
        let sets = recognise::sets(found.packs);
        if sets.is_empty() && all {
            out.warn("Nothing Crowler knows was found in the folder with your downloaded data. It has to be the download as the service gave it, packed or unpacked.".into());
        }
        let many = sets.len() as u64;
        let mut desk = Desk { here: &self.here, how, ledger, out: Through { out, stand: HashMap::new() }, service: Service::Discord, told: HashSet::new(), broken: false };
        for (i, (service, set)) in sets.iter().enumerate() {
            desk.service = *service;
            if skipped(how, &[service.name()]) {
                continue;
            }
            let read = match service {
                Service::Discord => discord::read(set, &mut desk),
                Service::Instagram | Service::Facebook => meta::read(set, &mut desk),
                Service::LinkedIn => linkedin::read(set, &mut desk),
                Service::X => x::read(set, &mut desk),
                Service::Google => google::read(set, &mut desk),
                Service::ChatGpt => assistants::chatgpt(set, &mut desk),
                Service::Claude => assistants::claude(set, &mut desk),
                Service::Reddit => reddit::read(set, &mut desk),
                Service::Slack => slack::read(set, &mut desk),
                Service::Telegram | Service::WhatsApp => chat_exports::read(set, &mut desk),
                Service::Apple => apple::read(set, &mut desk),
                Service::Spotify => spotify::read(set, &mut desk),
                Service::Netflix => films::netflix(set, &mut desk),
                Service::Letterboxd => films::letterboxd(set, &mut desk),
                Service::Goodreads => books::goodreads(set, &mut desk),
                Service::Pocket => pages::pocket(set, &mut desk),
                Service::Evernote => evernote::read(set, &mut desk),
                Service::Notion => notion::read(set, &mut desk),
                Service::DayOne => dayone::read(set, &mut desk),
            };
            if let Err(e) = read {
                all = false;
                match e.downcast_ref::<Ended>() {
                    Some(Ended::Stopped) => break,
                    Some(Ended::Told) => {}
                    None => {
                        let line = format!("{}: {}", service.name(), said(&e));
                        desk.out.warn(line);
                    }
                }
            }
            desk.out.progress(i as u64 + 1, many);
        }
        let Desk { ledger, mut out, .. } = desk;
        Ok(ledger.close(&mut out, all))
    }
}
