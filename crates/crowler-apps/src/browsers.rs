//! Browsers: the pages visited and the bookmarks of Chrome and its family, Firefox and its family, and Safari.
//!
//! One item for each address, whichever profiles it was opened in: its title, how often and when last. A bookmark is
//! the same item, starred and with its folder. What is only a way to somewhere else is left out (see `address.rs`).
//!
//! Chrome forgets a page 90 days after the last visit. Crowler keeps it as long as the settings say, but what the user
//! deletes in the browser goes here too: `Known::lost` tells the two apart.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use crowler_core::config::Browsers;
use crowler_core::source::{Access, Done, Sink};
use crowler_core::{Found, Kind, Millis, Part, hash64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::address::{clean, noise};
use crate::db::{self, Db, number, text as word, whole};
use crate::here::{Here, Os};
use crate::text;
use crate::times::{self, Dates};

/// Raised when the same data is read better.
const VERSION: u32 = 1;
const DAY: Millis = 86_400_000;
/// No browser forgets a page by itself sooner than this after a visit.
const REMEMBERED: Millis = 85 * DAY;

#[derive(Clone, Debug, Serialize)]
pub struct Browser {
    /// Short and never changed: "chrome". Settings and kept items go by it.
    pub id: String,
    pub name: String,
    pub profiles: Vec<Profile>,
    pub access: Access,
    #[serde(skip)]
    family: Family,
}

#[derive(Clone, Debug, Serialize)]
pub struct Profile {
    /// As the browser shows it: "Work".
    pub name: String,
    #[serde(skip)]
    pub folder: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Family {
    Chrome,
    Firefox,
    Safari,
}

/// Id, name, and the folders with its profiles on macOS, Windows and Linux.
type Known = (&'static str, &'static str, &'static [&'static str], &'static [&'static str], &'static [&'static str]);

const CHROMES: &[Known] = &[
    ("chrome", "Chrome", &["%APPDATA%/Google/Chrome", "%APPDATA%/Google/Chrome Beta", "%APPDATA%/Google/Chrome Canary"], &["%LOCALAPPDATA%/Google/Chrome/User Data"], &["%APPDATA%/google-chrome", "~/.var/app/com.google.Chrome/config/google-chrome"]),
    ("edge", "Edge", &["%APPDATA%/Microsoft Edge"], &["%LOCALAPPDATA%/Microsoft/Edge/User Data"], &["%APPDATA%/microsoft-edge", "~/.var/app/com.microsoft.Edge/config/microsoft-edge"]),
    ("brave", "Brave", &["%APPDATA%/BraveSoftware/Brave-Browser"], &["%LOCALAPPDATA%/BraveSoftware/Brave-Browser/User Data"], &["%APPDATA%/BraveSoftware/Brave-Browser", "~/.var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser"]),
    ("arc", "Arc", &["%APPDATA%/Arc/User Data"], &["%LOCALAPPDATA%/Packages/TheBrowserCompany.Arc_ttt1ap7aakyb4/LocalCache/Local/Arc/User Data"], &[]),
    ("dia", "Dia", &["%APPDATA%/Dia/User Data"], &[], &[]),
    ("comet", "Comet", &["%APPDATA%/Comet"], &["%LOCALAPPDATA%/Perplexity/Comet/User Data"], &[]),
    ("vivaldi", "Vivaldi", &["%APPDATA%/Vivaldi"], &["%LOCALAPPDATA%/Vivaldi/User Data"], &["%APPDATA%/vivaldi"]),
    ("opera", "Opera", &["%APPDATA%/com.operasoftware.Opera", "%APPDATA%/com.operasoftware.OperaGX"], &["%APPDATA%/Opera Software/Opera Stable", "%APPDATA%/Opera Software/Opera GX Stable"], &["%APPDATA%/opera"]),
    ("chromium", "Chromium", &["%APPDATA%/Chromium"], &["%LOCALAPPDATA%/Chromium/User Data"], &["%APPDATA%/chromium", "~/snap/chromium/common/chromium", "~/.var/app/org.chromium.Chromium/config/chromium"]),
];

const FIREFOXES: &[Known] = &[
    ("firefox", "Firefox", &["%APPDATA%/Firefox"], &["%APPDATA%/Mozilla/Firefox"], &["~/.mozilla/firefox", "%APPDATA%/mozilla/firefox", "~/snap/firefox/common/.mozilla/firefox", "~/.var/app/org.mozilla.firefox/.mozilla/firefox"]),
    ("zen", "Zen", &["%APPDATA%/zen"], &["%APPDATA%/zen"], &["~/.zen", "%APPDATA%/zen", "~/.var/app/app.zen_browser.zen/.zen"]),
    ("librewolf", "LibreWolf", &["%APPDATA%/librewolf"], &["%APPDATA%/librewolf"], &["~/.librewolf", "~/.var/app/io.gitlab.librewolf-community/.librewolf"]),
];

/// Every browser Crowler knows, whether it is here or not (`access` says so).
pub fn browsers() -> Vec<Browser> {
    browsers_in(&Here::real())
}

/// The same for another home folder.
pub fn browsers_in(here: &Here) -> Vec<Browser> {
    let mut all = vec![];
    if here.os == Os::Mac {
        all.push(safari(here));
    }
    for (family, list) in [(Family::Chrome, CHROMES), (Family::Firefox, FIREFOXES)] {
        for (id, name, mac, windows, linux) in list {
            let places = match here.os {
                Os::Mac => mac,
                Os::Windows => windows,
                Os::Linux => linux,
            };
            let mut profiles: Vec<Profile> = vec![];
            for p in places.iter().map(|p| here.path(p)) {
                profiles.extend(if family == Family::Chrome { chrome_profiles(&p) } else { firefox_profiles(&p) });
            }
            let access = if profiles.is_empty() { Access::Absent } else { Access::Ready };
            all.push(Browser { id: id.to_string(), name: name.to_string(), profiles, access, family });
        }
    }
    all
}

fn safari(here: &Here) -> Browser {
    let mut b = Browser { id: "safari".into(), name: "Safari".into(), profiles: vec![], access: Access::Absent, family: Family::Safari };
    if !here.full_disk() {
        b.access = crate::here::needs_full_disk();
        return b;
    }
    let main = here.path("~/Library/Safari");
    if main.join("History.db").exists() || main.join("Bookmarks.plist").exists() {
        b.profiles.push(Profile { name: "Personal".into(), folder: main });
    }
    let within = here.path("~/Library/Containers/com.apple.Safari/Data/Library/Safari");
    let names = safari_names(&within.join("SafariTabs.db")).unwrap_or_default();
    for f in here.find("~/Library/Containers/com.apple.Safari/Data/Library/Safari/Profiles/*/History.db") {
        let Some(folder) = f.parent() else { continue };
        let id = folder.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
        let name = names.get(&id).cloned().unwrap_or_else(|| format!("Profile {}", b.profiles.len() + 1));
        b.profiles.push(Profile { name, folder: folder.into() });
    }
    if !b.profiles.is_empty() {
        b.access = Access::Ready;
    }
    b
}

/// The names of Safari's profiles are kept with its tabs.
fn safari_names(file: &Path) -> Result<HashMap<String, String>> {
    if !file.exists() {
        return Ok(HashMap::new());
    }
    let d = Db::open(file)?;
    let mut q = d.prepare("SELECT external_uuid, title FROM bookmarks WHERE subtype = 2 AND title <> ''")?;
    Ok(q.query_map([], |r| Ok((word(r, 0).to_uppercase(), word(r, 1))))?.flatten().collect())
}

fn chrome_profiles(root: &Path) -> Vec<Profile> {
    let state: Value = fs::read(root.join("Local State")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Opera's own folder is a profile
    let mut folders = vec![root.to_path_buf()];
    folders.extend(fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    folders.sort();
    folders
        .into_iter()
        .filter(|f| CHROME_FILES.iter().any(|n| f.join(n).is_file()))
        .filter_map(|folder| {
            let dir = folder.file_name()?.to_string_lossy().into_owned();
            if dir == "Guest Profile" || dir == "System Profile" {
                return None;
            }
            let name = state["profile"]["info_cache"][&dir]["name"].as_str().filter(|n| !n.is_empty()).map_or(dir, str::to_string);
            Some(Profile { name, folder })
        })
        .collect()
}

fn firefox_profiles(root: &Path) -> Vec<Profile> {
    let Ok(ini) = fs::read_to_string(root.join("profiles.ini")) else { return vec![] };
    let mut all: Vec<Profile> = vec![];
    for section in ini.split("\n[").filter(|s| s.trim_start_matches('[').starts_with("Profile")) {
        let value = |key: &str| section.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim().to_string());
        let Some(path) = value("Path") else { continue };
        let folder = if value("IsRelative").as_deref() == Some("0") { PathBuf::from(&path) } else { root.join(&path) };
        if folder.join("places.sqlite").is_file() {
            all.push(Profile { name: value("Name").unwrap_or(path), folder });
        }
    }
    all
}

const CHROME_FILES: [&str; 3] = ["History", "Bookmarks", "AccountBookmarks"];

impl Browser {
    fn files(&self) -> Vec<PathBuf> {
        let names: &[&str] = match self.family {
            Family::Chrome => &CHROME_FILES,
            Family::Firefox => &["places.sqlite"],
            Family::Safari => &["History.db", "Bookmarks.plist"],
        };
        self.profiles.iter().flat_map(|p| names.iter().map(|n| p.folder.join(n))).filter(|f| f.is_file()).collect()
    }

    /// Folders that change when there is something new.
    pub fn watch(&self) -> Vec<PathBuf> {
        self.profiles.iter().map(|p| p.folder.clone()).collect()
    }
}

/// What is known of an address, from all profiles.
#[derive(Default)]
struct Page {
    address: String,
    title: String,
    site: String,
    uses: u32,
    used: Option<Millis>,
    first: Option<Millis>,
    /// The page's own description, where the browser keeps it.
    words: String,
    profiles: BTreeSet<String>,
    bookmark: Option<Bookmark>,
}

#[derive(Default)]
struct Bookmark {
    title: String,
    folder: String,
    added: Option<Millis>,
    tags: Vec<String>,
    words: String,
}

struct Pages<'a> {
    how: &'a Browsers,
    since: Option<Millis>,
    all: BTreeMap<String, Page>,
    /// The oldest visit any profile still has.
    oldest: Option<Millis>,
}

struct Visits {
    address: String,
    title: String,
    count: i64,
    first: Option<Millis>,
    last: Option<Millis>,
    words: String,
}

impl Pages<'_> {
    fn page(&mut self, address: &str, profile: &str, bookmark: bool) -> Option<&mut Page> {
        let a = clean(address)?;
        if left_out(self.how, &a.site) || !bookmark && noise(&a) {
            return None;
        }
        let p = self.all.entry(format!("{:016x}", hash64(&[&a.key]))).or_default();
        if p.address.is_empty() || a.address.starts_with("https:") && p.address.starts_with("http:") {
            p.address = a.address;
        }
        p.site = a.site;
        p.profiles.insert(profile.into());
        Some(p)
    }

    fn visits(&mut self, v: Visits, profile: &str) {
        self.oldest = [self.oldest, v.first].into_iter().flatten().min();
        let title = tidy_title(&v.title);
        if v.count < 1 || v.last < self.since || empty_title(&title) && !named_file(&v.address) {
            return;
        }
        let Some(p) = self.page(&v.address, profile, false) else { return };
        if v.last > p.used || p.title.is_empty() {
            p.title = title;
            p.words = v.words;
        }
        p.uses = p.uses.saturating_add(u32::try_from(v.count).unwrap_or(u32::MAX));
        p.used = p.used.max(v.last);
        p.first = [p.first, v.first].into_iter().flatten().min();
    }

    fn bookmark(&mut self, address: &str, b: Bookmark, profile: &str) {
        if let Some(p) = self.page(address, profile, true) {
            p.bookmark.get_or_insert(b);
        }
    }
}

/// "(3) Inbox" says something else each time: the count goes.
fn tidy_title(t: &str) -> String {
    let t = t.trim().trim_start_matches(['•', '●', '*', ' ']);
    let counted = t.strip_prefix('(').and_then(|r| r.split_once(") ")).filter(|(n, _)| !n.is_empty() && n.trim_end_matches('+').chars().all(|c| c.is_ascii_digit()));
    text::title(counted.map_or(t, |(_, rest)| rest), 300)
}

/// Titles of pages that did not open, or had not yet.
fn empty_title(t: &str) -> bool {
    const NONE: [&str; 14] = ["", "loading", "untitled", "redirecting", "redirect", "just a moment", "one moment, please", "404 not found", "403 forbidden", "502 bad gateway", "503 service temporarily unavailable", "504 gateway time-out", "attention required! | cloudflare", "problem loading page"];
    NONE.contains(&t.trim_end_matches(['.', '…', ' ']).to_lowercase().as_str())
}

/// A document opened in the browser has no title but its name.
fn named_file(address: &str) -> bool {
    file_name(address).is_some()
}
fn file_name(address: &str) -> Option<String> {
    let u = url::Url::parse(address).ok()?;
    let last = u.path_segments()?.next_back()?.to_string();
    let name = percent_encoding::percent_decode_str(&last).decode_utf8_lossy().into_owned();
    let ending = name.rsplit_once('.')?.1.to_lowercase();
    ["pdf", "docx", "pptx", "xlsx", "epub", "txt", "md", "csv", "jpg", "jpeg", "png", "mp4", "mp3"].contains(&ending.as_str()).then_some(name)
}

/// Whether the user left this site out: "bank.example" also covers "www.bank.example".
fn left_out(how: &Browsers, site: &str) -> bool {
    how.skip.iter().map(|s| s.trim().trim_start_matches("*.").trim_start_matches("www.").to_lowercase()).filter(|s| !s.is_empty()).any(|s| site == s || site.strip_suffix(&s).is_some_and(|r| r.ends_with('.')))
}

/// What the last reading knew of each address.
#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    how: String,
    files: String,
    pages: BTreeMap<String, Before>,
}

/// Its mark (the title and all else but the visits), visits, last visit, site, and whether it was a bookmark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Before(String, u32, Option<Millis>, String, bool);

/// Reads the history and the bookmarks of a browser. Nothing is read unless it is switched on (`how.on`).
pub fn read_browser(browser: &Browser, how: &Browsers, out: &mut dyn Sink) -> Result<Done> {
    if !how.on.contains(&browser.id) {
        return Ok(Done::Part);
    }
    let now = crowler_core::now();
    let since = times::since(how.days);
    let mut cursor: Cursor = serde_json::from_str(&out.cursor()).unwrap_or_default();
    // the day counts: with it, the oldest pages leave
    let settings = format!("{VERSION}|{}|{}|{}|{}", how.history, how.bookmarks, since.unwrap_or(0) / DAY, how.skip.join("\n"));
    let files = browser.files().iter().map(|f| db::mark(f)).collect::<Vec<_>>().join(" ");
    if cursor.how == settings && cursor.files == files {
        return Ok(Done::Part);
    }
    let mut pages = Pages { how, since, all: BTreeMap::new(), oldest: None };
    let mut failed = false;
    for p in &browser.profiles {
        let read = match browser.family {
            Family::Chrome => chrome(p, &mut pages),
            Family::Firefox => firefox(p, &mut pages),
            Family::Safari => safari_profile(p, &mut pages),
        };
        if let Err(e) = read {
            failed = true;
            out.warn(format!("{}: a profile could not be read ({})", browser.name, plainly(&e)));
        }
    }
    let version = VERSION.to_string();
    let mut known = std::mem::take(&mut cursor.pages);
    // when marks are made in another way, all that is here is handed in again
    if !cursor.how.starts_with(&format!("{version}|")) {
        known.values_mut().for_each(|b| b.0.clear());
    }
    let mut kept = BTreeMap::new();
    let several = browser.profiles.len() > 1;
    let all = pages.all.len() as u64;
    let mut stopped = false;
    for (i, (ext, page)) in pages.all.iter().enumerate() {
        if out.stop() {
            stopped = true;
            break;
        }
        let item = found(ext, page, browser, several);
        let is = Before(item.version.clone(), page.uses, page.used, page.site.clone(), page.bookmark.is_some());
        match known.remove(ext) {
            Some(before) if before == is => {}
            Some(before) if before.0 == is.0 => out.uses(ext, is.1, is.2),
            _ => out.put(item)?,
        }
        kept.insert(ext.clone(), is);
        if i % 500 == 0 {
            out.progress(i as u64, all);
        }
    }
    // what is no longer there: forgotten by the browser with time, or deleted by the user?
    let cleared = pages.oldest.is_none_or(|o| known.iter().any(|(k, b)| !pages.all.contains_key(k) && !b.4 && b.2.is_some_and(|u| u < o && u > now - REMEMBERED)));
    for (ext, b) in known {
        let forgotten = how.history && !cleared && !b.4 && b.2.is_some_and(|u| u < now - REMEMBERED && since.is_none_or(|s| u >= s)) && !left_out(how, &b.3);
        if failed || stopped || forgotten {
            kept.insert(ext, b);
        } else {
            out.gone(&ext);
        }
    }
    let done = !failed && !stopped;
    let cursor = Cursor { how: settings, files: if done { files } else { String::new() }, pages: kept };
    out.set_cursor(&serde_json::to_string(&cursor)?);
    // never `Whole`: pages the browser has forgotten stay
    Ok(Done::Part)
}

fn plainly(e: &anyhow::Error) -> String {
    match e.downcast_ref::<std::io::Error>() {
        Some(io) => db::plain(io),
        None => "its files are not in the form expected".into(),
    }
}

fn found(ext: &str, p: &Page, browser: &Browser, several: bool) -> Found {
    let mut f = Found::new(if p.bookmark.is_some() { Kind::Bookmark } else { Kind::Page }, ext, p.title.clone());
    f.open = p.address.clone();
    f.place = p.site.clone();
    f.created = p.first;
    f.uses = p.uses;
    f.used = p.used;
    f.extra.insert("browser".into(), json!(browser.name));
    if several {
        f.extra.insert("profile".into(), json!(p.profiles.iter().cloned().collect::<Vec<_>>().join(", ")));
    }
    let mut words = vec![p.words.trim()];
    if let Some(b) = &p.bookmark {
        f.starred = true;
        f.created = b.added.or(p.first);
        if !b.title.trim().is_empty() {
            f.title = text::title(&b.title, 300);
        }
        if !b.folder.is_empty() {
            f.extra.insert("folder".into(), json!(b.folder));
            f.place = format!("{} · {}", p.site, b.folder);
        }
        if !b.tags.is_empty() {
            f.extra.insert("tags".into(), json!(b.tags));
        }
        words.push(b.words.trim());
        if p.title != f.title {
            words.push(&p.title);
        }
    }
    if f.title.is_empty() {
        f.title = file_name(&p.address).unwrap_or_else(|| p.site.clone());
    }
    words.dedup();
    let words = words.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join("\n");
    if !words.is_empty() {
        f.parts.push(Part::text(words));
    }
    // all but the visits, and the first visit, which moves as the browser forgets
    let marks = json!([f.title, f.open, f.place, f.starred, p.bookmark.as_ref().map(|b| b.added), f.extra, f.parts.iter().map(|p| if let Part::Text { text, .. } = p { text.as_str() } else { "" }).collect::<String>()]);
    f.version = format!("{:x}", hash64(&[&marks.to_string()]));
    f
}

fn chrome(p: &Profile, pages: &mut Pages) -> Result<()> {
    if pages.how.history && p.folder.join("History").is_file() {
        let d = Db::open(&p.folder.join("History"))?;
        let (first, visits) = if d.has("visits", "visit_time") { ("v.first", "LEFT JOIN (SELECT url, min(visit_time) AS first FROM visits GROUP BY url) v ON v.url = u.id") } else { ("NULL", "") };
        let hidden = d.col("urls", "u", &["hidden"]);
        let mut q = d.prepare(&format!("SELECT u.url, u.title, u.visit_count, {first}, u.last_visit_time FROM urls u {visits} WHERE coalesce({hidden}, 0) = 0"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let at = |i| number(r, i).and_then(|n| Dates::Webkit.number(n));
            pages.visits(Visits { address: word(r, 0), title: word(r, 1), count: whole(r, 2), first: at(3), last: at(4), words: String::new() }, &p.name);
        }
    }
    if pages.how.bookmarks {
        for name in &CHROME_FILES[1..] {
            let Ok(bytes) = fs::read(p.folder.join(name)) else { continue };
            let all: Value = serde_json::from_slice(&bytes)?;
            for (root, shown) in [("bookmark_bar", "Bookmarks bar"), ("other", "Other bookmarks"), ("synced", "Mobile bookmarks")] {
                chrome_folder(&all["roots"][root], shown, &p.name, pages);
            }
        }
    }
    Ok(())
}

fn chrome_folder(folder: &Value, path: &str, profile: &str, pages: &mut Pages) {
    for c in folder["children"].as_array().into_iter().flatten() {
        let name = c["name"].as_str().unwrap_or("");
        match c["url"].as_str() {
            Some(address) => {
                let added = c["date_added"].as_str().and_then(|s| s.parse().ok()).and_then(|n| Dates::Webkit.number(n));
                pages.bookmark(address, Bookmark { title: name.into(), folder: path.into(), added, ..Default::default() }, profile);
            }
            None => chrome_folder(c, &format!("{path} / {name}"), profile, pages),
        }
    }
}

fn firefox(p: &Profile, pages: &mut Pages) -> Result<()> {
    let d = Db::open(&p.folder.join("places.sqlite"))?;
    let about = d.col("moz_places", "p", &["description"]);
    if pages.how.history {
        let mut q = d.prepare(&format!("SELECT p.url, p.title, p.visit_count, v.first, p.last_visit_date, {about} FROM moz_places p LEFT JOIN (SELECT place_id, min(visit_date) AS first FROM moz_historyvisits GROUP BY place_id) v ON v.place_id = p.id WHERE p.hidden = 0 AND p.visit_count > 0"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let at = |i| number(r, i).and_then(|n| Dates::UnixUs.number(n));
            pages.visits(Visits { address: word(r, 0), title: word(r, 1), count: whole(r, 2), first: at(3), last: at(4), words: word(r, 5) }, &p.name);
        }
    }
    if !pages.how.bookmarks || !d.has_table("moz_bookmarks") {
        return Ok(());
    }
    // folders first, then what is in them; a tag is a folder too, with its pages in it once more
    let mut folders: HashMap<i64, (i64, String, String)> = HashMap::new();
    let mut q = d.prepare("SELECT id, parent, coalesce(title, ''), coalesce(guid, '') FROM moz_bookmarks WHERE type = 2")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        folders.insert(whole(r, 0), (whole(r, 1), word(r, 2), word(r, 3)));
    }
    let path = |mut id: i64| {
        let mut names: Vec<String> = vec![];
        while let Some((parent, title, guid)) = folders.get(&id).filter(|_| names.len() < 20) {
            match guid.as_str() {
                "root________" => break,
                "tags________" => return None,
                "menu________" => names.push("Bookmarks menu".into()),
                "toolbar_____" => names.push("Bookmarks toolbar".into()),
                "unfiled_____" => names.push("Other bookmarks".into()),
                "mobile______" => names.push("Mobile bookmarks".into()),
                _ => names.push(title.clone()),
            }
            id = *parent;
        }
        names.reverse();
        Some(names.join(" / "))
    };
    let mut q = d.prepare(&format!("SELECT p.id, p.url, coalesce(b.title, ''), b.parent, b.dateAdded, {about} FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk WHERE b.type = 1 ORDER BY b.id"))?;
    let rows: Vec<(i64, String, String, i64, Option<f64>, String)> = q.query_map([], |r| Ok((whole(r, 0), word(r, 1), word(r, 2), whole(r, 3), number(r, 4), word(r, 5))))?.flatten().collect();
    let mut tags: HashMap<i64, Vec<String>> = HashMap::new();
    for (place, .., parent, _, _) in rows.iter().map(|(a, b, c, d, e, f)| (a, b, c, d, e, f)) {
        if path(*parent).is_none() {
            tags.entry(*place).or_default().push(folders.get(parent).map(|f| f.1.clone()).unwrap_or_default());
        }
    }
    for (place, address, title, parent, added, words) in rows {
        let Some(folder) = path(parent) else { continue };
        let mut tags = tags.get(&place).cloned().unwrap_or_default();
        tags.sort();
        pages.bookmark(&address, Bookmark { title, folder, added: added.and_then(|n| Dates::UnixUs.number(n)), tags, words }, &p.name);
    }
    Ok(())
}

fn safari_profile(p: &Profile, pages: &mut Pages) -> Result<()> {
    if pages.how.history && p.folder.join("History.db").is_file() {
        let d = Db::open(&p.folder.join("History.db"))?;
        // the title is each visit's: SQLite gives that of the row with the latest time
        let mut q = d.prepare("SELECT i.url, v.title, i.visit_count, min(w.first), max(v.visit_time) FROM history_items i JOIN history_visits v ON v.history_item = i.id JOIN (SELECT history_item, min(visit_time) AS first FROM history_visits GROUP BY history_item) w ON w.history_item = i.id GROUP BY i.id")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let at = |i| number(r, i).and_then(|n| Dates::Apple.number(n));
            pages.visits(Visits { address: word(r, 0), title: word(r, 1), count: whole(r, 2).max(1), first: at(3), last: at(4), words: String::new() }, &p.name);
        }
    }
    let file = p.folder.join("Bookmarks.plist");
    if pages.how.bookmarks && file.is_file() {
        safari_folder(&plist::Value::from_reader(std::io::Cursor::new(fs::read(file)?))?, "", &p.name, pages);
    }
    Ok(())
}

fn safari_folder(folder: &plist::Value, path: &str, profile: &str, pages: &mut Pages) {
    for c in folder.as_dictionary().and_then(|d| d.get("Children")).and_then(|c| c.as_array()).into_iter().flatten().filter_map(|c| c.as_dictionary()) {
        let of = |d: &plist::Dictionary, key: &str| d.get(key).and_then(|v| v.as_string()).unwrap_or("").to_string();
        let address = of(c, "URLString");
        if address.is_empty() {
            let name = match of(c, "Title").as_str() {
                "BookmarksBar" => "Favourites".into(),
                "BookmarksMenu" => "Bookmarks menu".into(),
                "com.apple.ReadingList" => "Reading list".into(),
                t => t.to_string(),
            };
            let below = if path.is_empty() { name } else { format!("{path} / {name}") };
            safari_folder(&plist::Value::Dictionary(c.clone()), &below, profile, pages);
            continue;
        }
        let title = c.get("URIDictionary").and_then(|d| d.as_dictionary()).map(|d| of(d, "title")).unwrap_or_default();
        let list = c.get("ReadingList").and_then(|d| d.as_dictionary());
        let added = list.and_then(|l| l.get("DateAdded")).and_then(|d| d.as_date()).and_then(|d| times::written(&d.to_xml_format()));
        pages.bookmark(&address, Bookmark { title, folder: path.into(), added, words: list.map(|l| of(l, "PreviewText")).unwrap_or_default(), ..Default::default() }, profile);
    }
}
