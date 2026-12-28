//! Tries a reader out and prints what it found in numbers only: never a title, a name or a text.
//!
//!     cargo run -p crowler-apps --example try -- <reader id> [--fixture DIR] [--recipes DIR] [--with JSON] [--days N]
//!     cargo run -p crowler-apps --example try -- list [--fixture DIR] [--recipes DIR]
//!
//! `--fixture` reads a made-up home folder instead of your own; `--recipes` adds a folder of recipes. Nothing is kept:
//! a second reading follows the first, to see that it finds nothing to do.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Result, bail};
use crowler_apps::{Here, Os, browsers_in, read_browser, readers_in};
use crowler_core::config::{AppSource, Browsers};
use crowler_core::source::{Access, Done, Sink};
use crowler_core::{Found, Media, Millis, Part};

/// Counts what is handed in, and keeps no more of it than its name and change mark.
#[derive(Default)]
struct Count {
    versions: BTreeMap<String, String>,
    cursor: String,
    kinds: BTreeMap<String, usize>,
    put: usize,
    same: usize,
    gone: usize,
    used: usize,
    passages: usize,
    characters: usize,
    pictures: usize,
    missing: usize,
    kept: usize,
    without: BTreeMap<&'static str, usize>,
    first: Option<Millis>,
    last: Option<Millis>,
    warnings: BTreeSet<String>,
}

impl Sink for Count {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.versions.get(ext).cloned()
    }
    fn put(&mut self, f: Found) -> Result<()> {
        self.put += 1;
        *self.kinds.entry(f.kind.map_or("?".into(), |k| k.id().to_string())).or_default() += 1;
        for (what, empty) in [("title", f.title.is_empty()), ("address to open", f.open.is_empty()), ("date", f.created.or(f.modified).or(f.used).is_none()), ("change mark", f.version.is_empty()), ("place", f.place.is_empty())] {
            if empty {
                *self.without.entry(what).or_default() += 1;
            }
        }
        if let Some(d) = f.created.or(f.modified).or(f.used) {
            self.first = Some(self.first.map_or(d, |x| x.min(d)));
            self.last = Some(self.last.map_or(d, |x| x.max(d)));
        }
        for p in &f.parts {
            match p {
                Part::Text { text, .. } => {
                    self.passages += 1;
                    self.characters += text.chars().count();
                }
                Part::Picture { media, .. } => {
                    self.pictures += 1;
                    if let Media::File(p) = media
                        && !std::path::Path::new(p).exists()
                    {
                        self.missing += 1;
                    }
                }
            }
        }
        self.versions.insert(f.ext, f.version);
        Ok(())
    }
    fn same(&mut self, _: &str) {
        self.same += 1;
    }
    fn gone(&mut self, ext: &str) {
        self.gone += 1;
        self.versions.remove(ext);
    }
    fn uses(&mut self, _: &str, _: u32, _: Option<Millis>) {
        self.used += 1;
    }
    fn cursor(&self) -> String {
        self.cursor.clone()
    }
    fn set_cursor(&mut self, cursor: &str) {
        self.cursor = cursor.into();
    }
    fn keep(&mut self, name: &str, _: &[u8]) -> Result<Media> {
        self.kept += 1;
        Ok(Media::Kept(name.into()))
    }
    fn stop(&self) -> bool {
        false
    }
    fn progress(&mut self, _: u64, _: u64) {}
    fn warn(&mut self, what: String) {
        self.warnings.insert(what);
    }
}

fn day(ms: Option<Millis>) -> String {
    ms.and_then(|m| jiff::Timestamp::from_millisecond(m).ok()).map_or("-".into(), |t| t.strftime("%Y-%m-%d").to_string())
}

fn state(a: &Access) -> String {
    match a {
        Access::Absent => "not here".into(),
        Access::Ready => "ready".into(),
        Access::Needs { what, .. } => format!("needs: {what}"),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(id) = args.next() else { bail!("say which reader, or \"list\"") };
    let (mut here, mut how) = (Here::real(), AppSource { on: true, ..Default::default() });
    let mut recipes: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        let value = args.next().unwrap_or_default();
        match a.as_str() {
            "--fixture" => here = Here::made_up(std::path::absolute(&value)?, Os::now()),
            "--recipes" => recipes = Some(PathBuf::from(&value)),
            "--with" => how.with = serde_json::from_str(&value)?,
            "--days" => how.days = value.parse()?,
            _ => bail!("{a} is not known here"),
        }
    }
    let (readers, browsers) = (readers_in(&here, recipes.as_deref()), browsers_in(&here));
    if id == "list" {
        for (id, name, access) in readers.iter().map(|r| (r.id(), r.name(), r.access())).chain(browsers.iter().map(|b| (b.id.as_str(), b.name.as_str(), b.access.clone()))) {
            println!("{id:<22} {name:<24} {}", state(&access));
        }
        return Ok(());
    }
    let reader = readers.iter().find(|r| r.id() == id);
    let browser = browsers.iter().find(|b| b.id == id);
    let access = match (reader, browser) {
        (Some(r), _) => r.access(),
        (_, Some(b)) => b.access.clone(),
        _ => bail!("there is no reader {id}: \"list\" shows them all"),
    };
    println!("{id}: {}", state(&access));
    if access != Access::Ready {
        return Ok(());
    }
    let sites = Browsers { on: vec![id.clone()], days: if how.days > 0 { how.days } else { 365 }, ..Default::default() };
    let mut c = Count::default();
    for round in ["first reading", "second reading"] {
        (c.put, c.same, c.gone, c.used) = (0, 0, 0, 0);
        let start = Instant::now();
        let done = match (reader, browser) {
            (Some(r), _) => r.read(&how, &mut c)?,
            (_, Some(b)) => read_browser(b, &sites, &mut c)?,
            _ => Done::Part,
        };
        println!("{round}: {done:?} in {:.2} s, handed in {}, the same {}, gone {}, only used {}", start.elapsed().as_secs_f64(), c.put, c.same, c.gone, c.used);
    }
    println!("kinds: {}", c.kinds.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "));
    println!("dates: {} to {}", day(c.first), day(c.last));
    println!("passages: {}, characters: {}, pictures: {} ({} not on this computer, {} kept)", c.passages, c.characters, c.pictures, c.missing, c.kept);
    if !c.without.is_empty() {
        println!("items without: {}", c.without.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", "));
    }
    println!("remembered between readings: {} KB", c.cursor.len() / 1024);
    for w in &c.warnings {
        println!("warning: {w}");
    }
    Ok(())
}
