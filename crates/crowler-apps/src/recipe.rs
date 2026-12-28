//! Recipes: apps described in a small file instead of in code (docs/recipes.md says how to write one).
//!
//! A recipe names where an app keeps its data and how to turn it into items: a question in SQL, a path into JSON, or a
//! folder of notes. The ones that come with Crowler are in /recipes/apps; the user's own folder adds more.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, Kind, Media, Part, hash64, on_the_web, said};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rusqlite::types::{Value as Sql, ValueRef};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::chats;
use crate::db::{self, Db};
use crate::here::{Here, Os, changed, inside, newest, stamp};
use crate::ledger::{Ledger, settings, skipped};
use crate::text;
use crate::times::{self, Dates};

include!(concat!(env!("OUT_DIR"), "/recipes.rs"));

/// Raised when recipes are read better than before, so that all is read again.
const VERSION: u32 = 1;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub about: String,
    /// Bundles of the app on a Mac ("Things3.app"), so that Crowler can say what to allow before it may look for the files.
    /// None: an app every Mac has.
    #[serde(default)]
    pub apps: Vec<String>,
    pub files: Places,
    /// Other databases asked together with the first, by the name they have in the SQL.
    #[serde(default)]
    pub also: BTreeMap<String, Places>,
    pub read: Vec<Read>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Places {
    #[serde(default)]
    pub macos: Vec<String>,
    #[serde(default)]
    pub windows: Vec<String>,
    #[serde(default)]
    pub linux: Vec<String>,
    /// Which of the files found: the "newest" (the default) or "all".
    #[serde(default, rename = "use")]
    pub which: Which,
    /// The files found are JSON, and the real ones are named in it, at this path ("vaults.*.path").
    #[serde(default)]
    pub listed: String,
    /// Added to each place named there ("metadata.db").
    #[serde(default)]
    pub then: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Which {
    #[default]
    Newest,
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum From {
    #[default]
    Sqlite,
    Json,
    Jsonl,
    /// A folder: each file in it is an item.
    Files,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextIs {
    #[default]
    Plain,
    Html,
    Markdown,
    Rtf,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Read {
    #[serde(default)]
    pub from: From,
    pub kind: String,
    /// What opens an item, with {ext} or any other column in it.
    #[serde(default)]
    pub open: String,
    /// What dates count from.
    #[serde(default)]
    pub dates: String,
    #[serde(default)]
    pub text_is: TextIs,

    #[serde(default)]
    pub sql: String,
    /// Tables ("ZNOTE") and columns ("ZNOTE.ZTEXT") without which this part is passed over.
    #[serde(default)]
    pub needs: Vec<String>,
    /// Columns as written in the SQL that some versions of the app lack: there they are empty.
    #[serde(default)]
    pub optional: Vec<String>,

    /// Path to the items in JSON ("notes.*"). Empty: the whole.
    #[serde(default)]
    pub items: String,
    /// Fields of an item, each with its path in the JSON.
    #[serde(default)]
    pub fields: BTreeMap<String, String>,

    /// Files taken, by name ("*.md"), and folders and files left out.
    #[serde(default, rename = "match")]
    pub matching: Vec<String>,
    #[serde(default)]
    pub skip: Vec<String>,
}

const COLUMNS: [&str; 20] = [
    "ext", "title", "text", "html", "at", "place", "author", "people", "created", "modified", "used", "uses", "starred", "open", "mime", "size", "picture", "caption", "version", "kind",
];

impl Recipe {
    pub fn parse(toml: &str) -> Result<Recipe> {
        let r: Recipe = toml::from_str(toml).map_err(|e| anyhow!("{}", e.to_string().trim()))?;
        if r.id.is_empty() || !r.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            bail!("`id` must be small letters, digits and dashes, and not empty");
        }
        if r.read.is_empty() {
            bail!("there is no [[read]] part, so nothing would be read");
        }
        for (i, q) in r.read.iter().enumerate() {
            q.check().with_context(|| format!("[[read]] number {}", i + 1))?;
        }
        Ok(r)
    }
}

impl Read {
    fn check(&self) -> Result<()> {
        if Kind::from_id(&self.kind).is_none() {
            bail!("`kind` is \"{}\", but it must be one of: {}", self.kind, Kind::ALL.iter().map(|k| k.id()).collect::<Vec<_>>().join(", "));
        }
        if !self.dates.is_empty() && Dates::parse(&self.dates).is_none() {
            bail!("`dates` is \"{}\", but it must be one of: {}", self.dates, Dates::NAMES.map(|(n, _)| n).join(", "));
        }
        match self.from {
            From::Sqlite if self.sql.trim().is_empty() => bail!("`sql` is missing"),
            From::Json | From::Jsonl if !self.fields.contains_key("ext") => bail!("[read.fields] needs `ext`: what names an item, the same each time"),
            From::Files if self.matching.is_empty() => bail!("`match` is missing: which files to take, like [\"*.md\"]"),
            _ => {}
        }
        for f in self.fields.keys() {
            known(f)?;
        }
        Ok(())
    }
}

fn known(column: &str) -> Result<()> {
    if COLUMNS.contains(&column) || column.starts_with("extra_") {
        return Ok(());
    }
    bail!("Crowler does not know the column \"{column}\". It knows: {}, and any that starts with extra_", COLUMNS.join(", "))
}

/// All recipes: those that come with Crowler, then the user's own, which replace one with the same id. What cannot be
/// used is a reader too, one that says what is wrong with it.
pub fn readers(here: &Here, own: Option<&Path>) -> Vec<Box<dyn Reader>> {
    let mut all: Vec<Box<dyn Reader>> = vec![];
    let mut add = |file: &str, toml: Result<String>| {
        let r: Box<dyn Reader> = match toml.and_then(|t| Recipe::parse(&t)) {
            Ok(recipe) => Box::new(App { recipe, here: here.clone() }),
            Err(e) => Box::new(Broken { id: file.trim_end_matches(".toml").to_lowercase(), name: file.into(), wrong: said(&e) }),
        };
        match all.iter_mut().find(|a| a.id() == r.id()) {
            Some(same) => *same = r,
            None => all.push(r),
        }
    };
    for (file, toml) in BUILT_IN {
        add(file, Ok(toml.to_string()));
    }
    let mut files: Vec<PathBuf> = own.and_then(|d| fs::read_dir(d).ok()).map(|d| d.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect()).unwrap_or_default();
    files.sort();
    for f in files {
        add(&f.file_name().unwrap_or_default().to_string_lossy(), fs::read_to_string(&f).map_err(|e| anyhow!(db::plain(&e))));
    }
    all
}

struct Broken {
    id: String,
    name: String,
    wrong: String,
}

impl Reader for Broken {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn about(&self) -> &str {
        "A recipe that cannot be used yet"
    }
    fn access(&self) -> Access {
        Access::Needs { what: "A correction in the recipe".into(), how: format!("{}: {}", self.name, self.wrong), settings: None }
    }
    fn read(&self, _: &AppSource, _: &mut dyn Sink) -> Result<Done> {
        bail!("the recipe {} cannot be used: {}", self.name, self.wrong)
    }
}

pub struct App {
    pub recipe: Recipe,
    pub here: Here,
}

impl Places {
    /// The same places on every system, for a reader that finds them out itself.
    pub fn set(&mut self, places: Vec<String>) {
        (self.macos, self.windows, self.linux) = (places.clone(), places.clone(), places);
    }

    fn patterns(&self, os: Os) -> &[String] {
        match os {
            Os::Mac => &self.macos,
            Os::Windows => &self.windows,
            Os::Linux => &self.linux,
        }
    }

    fn find(&self, here: &Here) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = vec![];
        for p in self.patterns(here.os) {
            for f in here.find(p) {
                if !found.contains(&f) {
                    found.push(f);
                }
            }
        }
        if !self.listed.is_empty() {
            let lists = std::mem::take(&mut found);
            for l in lists {
                let Some(v) = fs::read_to_string(l).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) else { continue };
                for (_, v) in at_path(&v, &self.listed) {
                    if let Some(s) = v.as_str() {
                        let p = here.path(s);
                        let p = if self.then.is_empty() { p } else { p.join(&self.then) };
                        if p.exists() && !found.contains(&p) {
                            found.push(p);
                        }
                    }
                }
            }
        }
        match self.which {
            Which::All => found,
            Which::Newest => newest(found).into_iter().collect(),
        }
    }
}

impl App {
    /// The data of this app: where the user said, else where it usually is.
    fn files(&self, how: &AppSource) -> Vec<PathBuf> {
        let Some(said) = how.with.get("folder").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            return self.recipe.files.find(&self.here);
        };
        let said = self.here.path(said);
        if said.is_file() || self.recipe.read.iter().any(|r| r.from == From::Files) {
            return vec![said];
        }
        let names = self.recipe.files.patterns(self.here.os).iter().filter_map(|p| Path::new(p).file_name()).map(|n| n.to_string_lossy().into_owned());
        let names: HashSet<String> = names.chain((!self.recipe.files.then.is_empty()).then(|| self.recipe.files.then.clone())).collect();
        names.iter().flat_map(|n| glob::glob(&format!("{}/{n}", glob::Pattern::escape(&said.to_string_lossy()))).into_iter().flatten().flatten()).collect()
    }
}

impl Reader for App {
    fn id(&self) -> &str {
        &self.recipe.id
    }
    fn name(&self) -> &str {
        &self.recipe.name
    }
    fn about(&self) -> &str {
        &self.recipe.about
    }
    fn access(&self) -> Access {
        let apps: Vec<&str> = self.recipe.apps.iter().map(String::as_str).collect();
        self.here.access(self.recipe.files.patterns(self.here.os), &apps)
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.recipe.files.find(&self.here).into_iter().map(|f| if f.is_file() { f.parent().map(Path::to_path_buf).unwrap_or(f) } else { f }).collect()
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let files = self.files(how);
        if files.is_empty() {
            bail!("no data of {} was found on this computer", self.recipe.name);
        }
        let mut ledger = Ledger::with(out, format!("{}|{:x}", settings(how, VERSION), hash64(&[&format!("{:?}", self.recipe)])));
        let many = self.recipe.files.which == Which::All;
        let mut all = true;
        for f in &files {
            if out.stop() {
                all = false;
                break;
            }
            let key = f.to_string_lossy().into_owned();
            let also: BTreeMap<&String, PathBuf> = self.recipe.also.iter().filter_map(|(n, p)| Some((n, p.find(&self.here).into_iter().next()?))).collect();
            // a folder is always gone through: only its files say what changed
            let mark = if f.is_dir() { String::new() } else { std::iter::once(f).chain(also.values()).map(|f| db::mark(f)).collect::<Vec<_>>().join(" ") };
            if ledger.same(&key, &mark) {
                continue;
            }
            let mut hand = Hand { app: self, how, out, names: vec![], seen: HashSet::new(), twice: 0, prefix: if many && !f.is_dir() { format!("{:04x}:", hash64(&[&key]) as u16) } else { String::new() }, n: 0 };
            match hand.file(f, &also) {
                Ok(done) => {
                    let (names, twice) = (hand.names, hand.twice);
                    if twice > 0 {
                        out.warn(format!("{}: {twice} rows have the same `ext` as an earlier item and were left out (rows of one item must follow each other)", self.recipe.name));
                    }
                    if done {
                        ledger.keep(out, &key, mark, names, Value::Null);
                    } else {
                        ledger.failed(&key);
                        all = false;
                        break;
                    }
                }
                Err(e) => {
                    out.warn(format!("{}: {}", self.recipe.name, said(&e)));
                    ledger.failed(&key);
                }
            }
        }
        Ok(ledger.close(out, all))
    }
}

/// A row, by the names of its columns.
type Fields = HashMap<String, Sql>;

/// Hands in the items of one file.
struct Hand<'a> {
    app: &'a App,
    how: &'a AppSource,
    out: &'a mut dyn Sink,
    names: Vec<String>,
    seen: HashSet<String>,
    twice: usize,
    prefix: String,
    n: u64,
}

impl Hand<'_> {
    /// False when it was stopped before the end.
    fn file(&mut self, file: &Path, also: &BTreeMap<&String, PathBuf>) -> Result<bool> {
        let mut open: Option<Db> = None;
        for q in &self.app.recipe.read {
            // a part that asks a database that is not here (no highlights yet) is passed over
            if self.app.recipe.also.keys().any(|n| q.sql.contains(&format!("{n}.")) && !also.contains_key(n)) {
                continue;
            }
            let done = match q.from {
                From::Sqlite => {
                    if open.is_none() {
                        let mut d = Db::open(file)?;
                        for (name, f) in also {
                            d.attach(f, name)?;
                        }
                        open = Some(d);
                    }
                    let Some(d) = &open else { continue };
                    self.rows(d, q, file)?
                }
                From::Json | From::Jsonl => self.json(q, file)?,
                From::Files => self.folder(q, file)?,
            };
            if !done {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn rows(&mut self, d: &Db, q: &Read, file: &Path) -> Result<bool> {
        for n in &q.needs {
            let there = match n.split_once('.') {
                Some((t, c)) => d.has(t, c),
                None => d.has_table(n),
            };
            if !there {
                return Ok(true);
            }
        }
        let mut sql = q.sql.clone();
        let mut ask = loop {
            match d.prepare(&sql) {
                Ok(s) => break s,
                Err(e) => sql = without(&sql, &e, &q.optional)?,
            }
        };
        let columns: Vec<String> = ask.column_names().map(|c| c.to_lowercase()).collect();
        for c in &columns {
            known(c)?;
        }
        if !columns.iter().any(|c| c == "ext") {
            bail!("the SQL gives no column `ext`: what names an item, the same each time");
        }
        let mut rows = ask.query([])?;
        let mut item: Vec<Fields> = vec![];
        while let Some(r) = rows.next()? {
            let row: Fields = columns.iter().enumerate().map(|(i, c)| (c.clone(), r.get_ref(i).map(owned).unwrap_or(Sql::Null))).collect();
            if item.last().is_some_and(|before| as_text(before.get("ext")) != as_text(row.get("ext"))) {
                self.item(q, std::mem::take(&mut item), file)?;
                if self.out.stop() {
                    return Ok(false);
                }
            }
            item.push(row);
        }
        self.item(q, item, file)?;
        Ok(true)
    }

    fn json(&mut self, q: &Read, file: &Path) -> Result<bool> {
        let s = fs::read_to_string(file).map_err(|e| anyhow!(db::plain(&e)))?;
        let whole: Vec<Value> = if q.from == From::Jsonl {
            s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
        } else {
            vec![serde_json::from_str(&s).context("it is not JSON as expected")?]
        };
        for v in &whole {
            for (key, v) in at_path(v, &q.items) {
                let row: Fields = q.fields.iter().map(|(name, path)| (name.clone(), if path == "$key" { Sql::Text(key.clone()) } else { from_json(&at_path(v, path)) })).collect();
                self.item(q, vec![row], file)?;
                if self.out.stop() {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn item(&mut self, q: &Read, rows: Vec<Fields>, file: &Path) -> Result<()> {
        let Some(first) = rows.first() else { return Ok(()) };
        let ext = as_text(first.get("ext"));
        if ext.is_empty() {
            return Ok(());
        }
        let ext = format!("{}{ext}", self.prefix);
        if !self.seen.insert(ext.clone()) {
            self.twice += 1;
            return Ok(());
        }
        let dates = Dates::parse(&q.dates).unwrap_or(Dates::Unix);
        let date = |c: &str| match first.get(c) {
            Some(Sql::Integer(n)) => dates.number(*n as f64),
            Some(Sql::Real(n)) => dates.number(*n),
            Some(Sql::Text(s)) => dates.text(s),
            _ => None,
        };
        let kind = Kind::from_id(&as_text(first.get("kind"))).or(Kind::from_id(&q.kind)).unwrap_or(Kind::File);
        let mut f = Found::new(kind, ext, text::clip(&as_text(first.get("title")), 300));
        f.place = as_text(first.get("place"));
        f.author = as_text(first.get("author"));
        f.created = date("created");
        f.modified = date("modified");
        f.used = date("used");
        f.uses = as_number(first.get("uses")) as u32;
        f.size = as_number(first.get("size")) as u64;
        f.mime = as_text(first.get("mime"));
        f.starred = as_number(first.get("starred")) != 0.0;
        let folder = file.parent().unwrap_or(file);
        f.open = trusted(as_text(first.get("open")), q, folder);
        if f.open.is_empty() {
            f.open = filled(&q.open, first, file);
        }
        if f.open.is_empty() {
            // nothing opens the item itself: then its app
            f.open = self.app.recipe.apps.iter().find_map(|a| self.app.here.app(a)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        } else if !f.open.contains(':') && !Path::new(&f.open).is_absolute() {
            f.open = folder.join(&f.open).to_string_lossy().into_owned();
        }
        let mut parts_of_place: Vec<&str> = f.place.split(" / ").collect();
        parts_of_place.push(&f.place);
        if skipped(self.how, &parts_of_place) {
            return Ok(());
        }
        let latest = [f.created, f.modified, f.used].into_iter().flatten().max();
        if let (Some(since), Some(at)) = (times::since(self.how.days), latest)
            && at < since
        {
            return Ok(());
        }
        for (i, r) in rows.iter().enumerate() {
            for p in as_text(r.get("people")).lines().chain((i == 0).then_some(f.author.as_str())).map(str::trim).filter(|p| !p.is_empty()) {
                if !f.people.iter().any(|q| q == p) {
                    f.people.push(p.into());
                }
            }
            let at = as_text(r.get("at"));
            let html = as_text(r.get("html"));
            let raw = as_text(r.get("text"));
            let plain = match q.text_is {
                TextIs::Html => text::from_html(&raw),
                TextIs::Rtf => text::from_rtf(raw.as_bytes()),
                _ => raw,
            };
            for t in [plain, text::from_html(&html)] {
                if !t.trim().is_empty() {
                    f.parts.push(Part::at(t, at.clone()));
                }
            }
            if let Some(media) = self.picture(r.get("picture"), file, &f.ext, i)? {
                f.parts.push(Part::Picture { media, place: at, words: as_text(r.get("caption")), page: false });
            }
        }
        for (name, v) in first.iter().filter_map(|(c, v)| Some((c.strip_prefix("extra_")?, v))) {
            let v = match v {
                Sql::Integer(n) => json!(n),
                Sql::Real(x) => json!(x),
                Sql::Text(s) if !s.is_empty() => json!(s),
                _ => continue,
            };
            f.extra.insert(name.into(), v);
        }
        if f.title.is_empty() {
            f.title = f.parts.iter().find_map(|p| if let Part::Text { text: t, .. } = p { Some(text::title(t, 80)) } else { None }).unwrap_or_default();
        }
        if f.title.is_empty() && f.parts.is_empty() {
            return Ok(());
        }
        let (uses, used) = (f.uses, f.used);
        f.version = as_text(first.get("version"));
        if f.version.is_empty() {
            f.version = chats::version(&f);
        }
        self.hand_in(f, uses, used)
    }

    fn hand_in(&mut self, f: Found, uses: u32, used: Option<i64>) -> Result<()> {
        self.n += 1;
        self.out.progress(self.n, 0);
        self.names.push(f.ext.clone());
        if self.out.version(&f.ext).is_some_and(|v| v == f.version) {
            self.out.same(&f.ext);
            if uses > 0 {
                self.out.uses(&f.ext, uses, used);
            }
            return Ok(());
        }
        self.out.put(f)
    }

    fn picture(&mut self, v: Option<&Sql>, file: &Path, ext: &str, i: usize) -> Result<Option<Media>> {
        Ok(match v {
            Some(Sql::Text(p)) if !p.is_empty() => {
                let p = self.app.here.path(p);
                let p = if p.is_absolute() { p } else { file.parent().unwrap_or(file).join(p) };
                (p.is_file() && is_picture(&p)).then(|| Media::File(p.to_string_lossy().into_owned()))
            }
            Some(Sql::Blob(b)) if picture_type(b).is_some() => Some(self.out.keep(&format!("{}-{:016x}-{i}", self.app.recipe.id, hash64(&[ext])), b)?),
            _ => None,
        })
    }

    fn folder(&mut self, q: &Read, folder: &Path) -> Result<bool> {
        let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let how = glob::MatchOptions { case_sensitive: false, ..Default::default() };
        let patterns = |all: &[String]| -> Vec<glob::Pattern> { all.iter().filter_map(|p| glob::Pattern::new(p).ok()).collect() };
        let (take, leave) = (patterns(&q.matching), patterns(&q.skip));
        let fits = |all: &[glob::Pattern], n: &str| all.iter().any(|p| p.matches_with(n, how));
        let (mut files, mut pictures) = (vec![], HashMap::new());
        let walk = walkdir::WalkDir::new(folder).follow_links(false).sort_by_file_name();
        for e in walk.into_iter().filter_entry(|e| e.depth() == 0 || !fits(&leave, &e.file_name().to_string_lossy())) {
            match e {
                Ok(e) if e.file_name().to_str().is_some_and(|n| fits(&take, n)) => files.push(e),
                Ok(e) if e.file_type().is_file() && is_picture(e.path()) => {
                    pictures.insert(e.file_name().to_string_lossy().to_lowercase(), e.path().to_path_buf());
                }
                Ok(_) => {}
                Err(_) if files.is_empty() && !folder.is_dir() => bail!("the folder {name} is not there"),
                Err(_) => self.out.warn(format!("{}: a folder in {name} cannot be opened", self.app.recipe.name)),
            }
        }
        for e in files {
            if self.out.stop() {
                return Ok(false);
            }
            let path = e.path();
            // a bundle (a folder that looks like a file) has its words in a file inside
            let inside = if e.file_type().is_dir() { path.join("TXT.rtf") } else { path.to_path_buf() };
            let Ok(meta) = fs::metadata(&inside) else { continue };
            let ext = path.to_string_lossy().into_owned();
            let place: Vec<String> = std::iter::once(name.clone()).chain(path.parent().and_then(|p| p.strip_prefix(folder).ok()).into_iter().flat_map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()))).collect();
            if skipped(self.how, &place.iter().map(String::as_str).collect::<Vec<_>>()) || times::since(self.how.days).is_some_and(|s| changed(&meta) < s) {
                continue;
            }
            let version = stamp(&inside);
            if self.out.version(&ext).is_some_and(|v| v == version) {
                self.names.push(ext.clone());
                self.out.same(&ext);
                continue;
            }
            let Ok(bytes) = fs::read(&inside) else {
                self.out.warn(format!("{}: a note cannot be read", self.app.recipe.name));
                // it is still there: what is known of it stays
                self.names.push(ext);
                continue;
            };
            let raw = String::from_utf8_lossy(&bytes);
            let (front, body) = if q.text_is == TextIs::Markdown { front_matter(&raw) } else { (Map::new(), raw.as_ref()) };
            let words = match q.text_is {
                TextIs::Html => text::from_html(body),
                TextIs::Rtf => text::from_rtf(&bytes),
                _ => body.to_string(),
            };
            let kind = Kind::from_id(&q.kind).unwrap_or(Kind::Note);
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let title = front.get("title").and_then(Value::as_str).map(str::to_string).filter(|t| !t.is_empty());
            // Stickies names its files by number: there the first line says more. Logseq writes "a/b" as "a___b"
            let title = title.unwrap_or_else(|| if q.text_is == TextIs::Rtf { text::title(&words, 80) } else { percent_encoding::percent_decode_str(&stem).decode_utf8_lossy().replace("___", "/") });
            let mut f = Found::new(kind, ext, title);
            f.place = place.join(" / ");
            f.modified = Some(changed(&meta)).filter(|t| *t > 0);
            f.created = front.get("created").or(front.get("date")).and_then(times::json).or(meta.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64));
            f.size = meta.len();
            let mut fields: Fields = [("ext", f.ext.clone()), ("path", f.ext.clone()), ("title", f.title.clone())].map(|(k, v)| (k.to_string(), Sql::Text(v))).into();
            fields.insert("folder".into(), Sql::Text(name.clone()));
            f.open = if q.open.is_empty() { f.ext.clone() } else { filled(&q.open, &fields, folder) };
            if let Some(tags) = front.get("tags") {
                f.extra.insert("tags".into(), tags.clone());
            }
            if !words.trim().is_empty() {
                f.parts.push(Part::text(words));
            }
            if q.text_is == TextIs::Markdown {
                for (address, caption) in pictures_in(body) {
                    let near = path.parent().unwrap_or(folder).join(&address);
                    let p = if near.is_file() { Some(near) } else { Path::new(&address).file_name().and_then(|n| pictures.get(&n.to_string_lossy().to_lowercase())).cloned() };
                    if let Some(p) = p.filter(|p| is_picture(p)) {
                        f.parts.push(Part::Picture { media: Media::File(p.to_string_lossy().into_owned()), place: String::new(), words: caption, page: false });
                    }
                }
            }
            f.version = version;
            self.hand_in(f, 0, None)?;
        }
        Ok(true)
    }
}

/// The SQL without a column this version of the app does not have, when the recipe allows for it.
fn without(sql: &str, e: &rusqlite::Error, optional: &[String]) -> Result<String> {
    let rusqlite::Error::SqlInputError { msg, offset, .. } = e else { return Err(anyhow!("the SQL does not work: {e}")) };
    let Some(column) = msg.strip_prefix("no such column: ").map(|c| c.split(" - ").next().unwrap_or(c)) else { bail!("the SQL does not work: {msg}") };
    let at = *offset as usize;
    match optional.iter().any(|o| o.eq_ignore_ascii_case(column)) && sql.get(at..at + column.len()).is_some_and(|s| s.eq_ignore_ascii_case(column)) {
        true => Ok(format!("{}NULL{}", &sql[..at], &sql[at + column.len()..])),
        false => bail!("this version of the app has no {column} (name it in `optional` when some versions lack it)"),
    }
}

const PATH: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// What a column says opens an item, if it may. Anyone can have written it, such as the author of a news feed, so it is
/// a page on the web, an address the recipe itself puts together, or a file of the app's own. Else nothing.
fn trusted(open: String, q: &Read, folder: &Path) -> String {
    let fine = match open.split_once("://") {
        Some((app, _)) => on_the_web(&open) || q.sql.contains(&format!("'{app}://")),
        None => inside(&folder.join(&open).to_string_lossy(), folder),
    };
    if fine { open } else { String::new() }
}

/// "things:///show?id={ext}" with the row's values in it.
fn filled(template: &str, row: &Fields, file: &Path) -> String {
    let address = template.contains("://");
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('}') else { break };
        let name = &rest[i + 1..i + end];
        let v = if name == "data" { file.parent().unwrap_or(file).to_string_lossy().into_owned() } else { as_text(row.get(name)) };
        if v.is_empty() {
            return String::new();
        }
        if address && !v.contains("://") {
            out.extend(utf8_percent_encode(&v, PATH));
        } else {
            out.push_str(&v);
        }
        rest = &rest[i + end + 1..];
    }
    out + rest
}

/// The values at a path in JSON, each with the name it has there. "*" is every one of a list or an object.
pub fn at_path<'v>(v: &'v Value, path: &str) -> Vec<(String, &'v Value)> {
    let mut now = vec![(String::new(), v)];
    for step in path.split('.').filter(|s| !s.is_empty()) {
        now = now
            .into_iter()
            .flat_map(|(_, v)| match (step, v) {
                ("*", Value::Array(a)) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
                ("*", Value::Object(o)) => o.iter().map(|(k, v)| (k.clone(), v)).collect(),
                (s, Value::Array(a)) => s.parse::<usize>().ok().and_then(|i| a.get(i)).map(|v| vec![(s.to_string(), v)]).unwrap_or_default(),
                (s, v) => v.get(s).map(|v| vec![(s.to_string(), v)]).unwrap_or_default(),
            })
            .collect();
    }
    now
}

fn from_json(all: &[(String, &Value)]) -> Sql {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    };
    match all {
        [] => Sql::Null,
        [(_, Value::Bool(b))] => Sql::Integer(*b as i64),
        [(_, Value::Number(n))] => n.as_i64().map(Sql::Integer).or(n.as_f64().map(Sql::Real)).unwrap_or(Sql::Null),
        [(_, v)] => Sql::Text(text(v)),
        many => Sql::Text(many.iter().map(|(_, v)| text(v)).collect::<Vec<_>>().join("\n")),
    }
}

fn owned(v: ValueRef) -> Sql {
    match v {
        ValueRef::Null => Sql::Null,
        ValueRef::Integer(n) => Sql::Integer(n),
        ValueRef::Real(x) => Sql::Real(x),
        ValueRef::Text(t) => Sql::Text(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Sql::Blob(b.to_vec()),
    }
}

fn as_text(v: Option<&Sql>) -> String {
    match v {
        Some(Sql::Text(s)) => s.clone(),
        Some(Sql::Integer(n)) => n.to_string(),
        Some(Sql::Real(x)) => x.to_string(),
        Some(Sql::Blob(b)) => std::str::from_utf8(b).map(str::to_string).unwrap_or_default(),
        _ => String::new(),
    }
}

fn as_number(v: Option<&Sql>) -> f64 {
    match v {
        Some(Sql::Integer(n)) => *n as f64,
        Some(Sql::Real(x)) => *x,
        Some(Sql::Text(s)) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// The facts between two "---" lines at the top of a note, and the note below them.
fn front_matter(s: &str) -> (Map<String, Value>, &str) {
    let s = s.trim_start_matches('\u{feff}');
    let mut facts = Map::new();
    let Some(rest) = s.strip_prefix("---\n").or(s.strip_prefix("---\r\n")) else { return (facts, s) };
    let Some(end) = rest.find("\n---").filter(|i| rest[i + 4..].is_empty() || rest[i + 4..].starts_with(['\n', '\r'])) else { return (facts, s) };
    let mut list: Option<String> = None;
    for l in rest[..end].lines() {
        let plain = |v: &str| v.trim().trim_matches(['"', '\'']).to_string();
        if let (Some(k), Some(v)) = (&list, l.trim_start().strip_prefix("- ")) {
            if let Some(Value::Array(a)) = facts.get_mut(k) {
                a.push(json!(plain(v)));
            }
            continue;
        }
        list = None;
        let Some((k, v)) = l.split_once(':').filter(|(k, _)| !k.starts_with([' ', '\t'])) else { continue };
        let (k, v) = (k.trim().to_lowercase(), v.trim());
        if v.is_empty() {
            facts.insert(k.clone(), json!([]));
            list = Some(k);
        } else if let Some(v) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
            facts.insert(k, json!(v.split(',').map(plain).filter(|v| !v.is_empty()).collect::<Vec<_>>()));
        } else {
            facts.insert(k, json!(plain(v)));
        }
    }
    let body = &rest[end + 4..];
    (facts, body.trim_start_matches(['\r', '\n']))
}

/// The pictures a Markdown note shows: `![caption](address)` and `![[name|size]]`.
pub fn pictures_in(s: &str) -> Vec<(String, String)> {
    let mut all = vec![];
    let mut rest = s;
    while let Some(i) = rest.find("![") {
        rest = &rest[i + 2..];
        if let Some(r) = rest.strip_prefix('[') {
            if let Some(end) = r.find("]]") {
                all.push((r[..end].split(['|', '#']).next().unwrap_or("").trim().to_string(), String::new()));
            }
        } else if let Some((caption, r)) = rest.split_once("](").filter(|(c, _)| !c.contains('\n')) {
            let address = r.split([')', '\n']).next().unwrap_or("").trim();
            let address = address.split(" \"").next().unwrap_or(address).trim_matches(['<', '>']);
            if !address.contains("://") {
                all.push((percent_encoding::percent_decode_str(address).decode_utf8_lossy().into_owned(), caption.trim().into()));
            }
        }
    }
    all
}

pub fn is_picture(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif"].contains(&e.to_ascii_lowercase().as_str()))
}

/// The type of a picture by its first bytes.
pub fn picture_type(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        _ if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" => Some("image/webp"),
        _ => None,
    }
}
