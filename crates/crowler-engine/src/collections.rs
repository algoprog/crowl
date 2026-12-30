//! Collections as others see and change them: the window, the command line, other programs, and AI assistants where the
//! user lets them. What a collection is, `crowler_core::collections` says.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use crowler_core::automatic::Automatic;
use crowler_core::collections::EVERYTHING;
use crowler_core::config::{self, Collection, Config, Site, real};
use crowler_core::index::{Folder, Offer};
use crowler_core::query::Filter;
use crowler_core::{Group, said};
use crowler_files::FilesReader;
use serde_json::{Map, Value, json};

use crate::batch::Unfit;
use crate::engine::Engine;

/// What can be said of a collection. `websites` are addresses: Crowler reads them for it.
const FIELDS: [&str; 12] = ["id", "name", "about", "part_of", "folders", "skip", "only", "sources", "websites", "apart", "assistants", "settings"];

/// How much there is of it, without what is in these tabs.
fn counted(e: &Engine, id: &str, without: &[Group]) -> Result<(usize, BTreeMap<String, usize>)> {
    let kinds: BTreeMap<String, usize> = e.ix.counts_in(&Filter { collections: vec![id.into()], without: without.to_vec(), ..Default::default() })?.into_iter().map(|(k, n)| (k.id().to_string(), n)).collect();
    Ok((kinds.values().sum(), kinds))
}

/// One of them: its places and settings, the names on the way to it, what is in it and in its parts, whether some of that
/// is being read now, and which of its folders are not there.
pub fn one(e: &Engine, id: &str, without: &[Group]) -> Result<Option<Value>> {
    let c = e.ix.config();
    if let Some(a) = Automatic::read(id) {
        let mut v = serde_json::to_value(e.ix.offer(&a, &Filter { without: without.to_vec(), ..Default::default() })?)?;
        (v["kinds"], v["path"]) = (json!(counted(e, &a.to_string(), without)?.1), json!(a.path(|s| e.ix.source_name(s))));
        return Ok(Some(v));
    }
    let Some(x) = c.collection(id).cloned().or_else(|| (id == EVERYTHING).then(|| c.everything())) else { return Ok(None) };
    let (items, kinds) = counted(e, id, without)?;
    let missing: Vec<&String> = x.folders.iter().filter(|f| !config::expand(f).is_dir()).collect();
    let reads = if id == EVERYTHING {
        e.board.reading()
    } else {
        let (parts, reading) = (c.with_parts(|p| p == id), e.board.shown("files").is_some_and(|s| s.reading));
        let parts: Vec<&Collection> = parts.iter().filter_map(|id| c.collection(id)).collect();
        reading && parts.iter().any(|x| !c.folders_of(x).is_empty()) || e.sources()?.iter().any(|s| s.shown.reading && parts.iter().any(|x| x.has_source(&s.id)))
    };
    let mut v = serde_json::to_value(&x)?;
    (v["items"], v["kinds"], v["reading"], v["missing"], v["path"]) = (json!(items), json!(kinds), json!(reads), json!(missing), json!(if id == EVERYTHING { x.name } else { c.path_of(id) }));
    Ok(Some(v))
}
/// All of them, "everything" first, and the parts of one after it.
pub fn list(e: &Engine) -> Result<Vec<Value>> {
    let c = e.ix.config();
    std::iter::once(EVERYTHING).chain(c.laid_out().iter().map(|(_, c)| c.id.as_str())).filter_map(|id| one(e, id, &[]).transpose()).collect()
}
/// The folders with enough in them to be offered like collections: those right in one, or the outermost.
pub fn folders(e: &Engine, of: &str, least: Option<usize>, most: usize) -> Result<Vec<Folder>> {
    match least.unwrap_or(e.ix.config().look.folders_from as usize) {
        0 => Ok(vec![]),
        least => e.ix.folders(of, &Filter::default(), least, most),
    }
}

/// The collections that are there by themselves, one for each sort of thing, or the parts of one: with how much of what
/// passes a filter is in each. `all`: also those that the user does not want to be offered.
pub fn automatic(e: &Engine, of: &str, f: &Filter, all: bool, most: usize) -> Result<Vec<Offer>> {
    let c = e.ix.config();
    if !all && !c.look.automatic {
        return Ok(vec![]);
    }
    if of.is_empty() {
        let mut some = e.ix.offered(None, f, most)?;
        some.retain(|o| all || !c.look.automatic_off.iter().any(|off| Automatic::read(&format!("@{off}")).is_some_and(|a| a.to_string() == o.id)));
        return Ok(some);
    }
    let id = unfit(e.ix.called(&[of.to_string()], &[]))?.remove(0);
    match Automatic::read(&id) {
        Some(of) => e.ix.offered(Some(&of), f, most),
        None => Err(Unfit(format!("“{of}” is no collection that is there by itself.")).into()),
    }
}

/// What was asked for cannot be done, and the one who asked can mend it.
fn unfit<T>(r: Result<T>) -> Result<T> {
    r.map_err(|e| Unfit(said(&e)).into())
}
/// The names of what is there are known: one that is not would be passed over, and nobody would hear of it.
fn known(v: &Value) -> Result<()> {
    let Some(v) = v.as_object() else { return Err(Unfit("A collection is an object with some of its fields.".into()).into()) };
    match v.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        Some(k) => Err(Unfit(format!("A collection has no “{k}”. It has {}.", FIELDS.join(", "))).into()),
        None => Ok(()),
    }
}

/// Websites that are named by their addresses are read by Crowler from now on, if they are not yet, and are among the
/// collection's sources. Gives back those that are new.
fn websites(c: &mut Config, id: Option<&str>, v: &mut Value) -> Result<Vec<Site>> {
    let Some(named) = v.as_object_mut().and_then(|v| v.remove("websites")).filter(|v| !v.is_null()) else { return Ok(vec![]) };
    let named: Vec<String> = serde_json::from_value(named).map_err(|_| Unfit("“websites” is a list of addresses.".into()))?;
    let mut sources: Vec<String> = match v.get("sources") {
        Some(some) if !some.is_null() => serde_json::from_value(some.clone()).map_err(|_| Unfit("“sources” is a list of sources, by id.".into()))?,
        _ => id.and_then(|id| c.collection(id)).map_or(vec![], |c| c.sources.clone()),
    };
    let mut new = vec![];
    let same = |a: &str, u: &str| crowler_crawl::address_of(a).is_some_and(|a| a.as_str().trim_end_matches('/') == u.trim_end_matches('/'));
    for typed in named {
        let u = crowler_crawl::address_of(&typed).ok_or_else(|| Unfit(format!("“{typed}” is not the address of a website.")))?;
        let there = c.sites.iter().find(|s| s.start.iter().any(|a| same(a, u.as_str()))).map(|s| s.id.clone());
        let site = there.unwrap_or_else(|| {
            let host = u.host_str().unwrap_or_default().trim_start_matches("www.").to_string();
            let base = host.split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-").to_lowercase();
            let id = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| c.sites.iter().all(|s| s.id != *id)).unwrap_or_default();
            let s = Site { id: id.clone(), name: format!("{host}{}", u.path().trim_end_matches('/')), start: vec![u.to_string()], ..Default::default() };
            c.sites.push(s.clone());
            new.push(s);
            id
        });
        let source = format!("web:{site}");
        if !sources.contains(&source) {
            sources.push(source);
        }
    }
    v["sources"] = json!(sources);
    Ok(new)
}

/// The one that it is a part of may be called by its name, too. All are parts of everything: that says nothing.
fn place(c: &Config, v: &mut Value) {
    let Some(name) = v["part_of"].as_str().map(str::trim).filter(|n| !n.is_empty()) else { return };
    v["part_of"] = json!(match c.collection_called(name) {
        Some(up) => up.id.as_str(),
        None if name.eq_ignore_ascii_case(EVERYTHING) => "",
        None => name,
    });
}

/// Whether a change may be made: the settings before it and with it, and the websites that are new.
pub type May<'a> = &'a dyn Fn(&Config, &Config, &[Site]) -> Result<()>;
/// The user may do anything.
pub const ANYTHING: May = &|_, _, _| Ok(());

/// Makes a collection of what is said of it, and gives back its id.
pub fn add(e: &Arc<Engine>, mut new: Value, may: May) -> Result<String> {
    known(&new)?;
    e.change(|c| {
        let before = c.clone();
        let sites = websites(c, None, &mut new)?;
        place(c, &mut new);
        let new: Collection = serde_json::from_value(new).map_err(|e| Unfit(format!("This cannot be set for a collection: {e}.")))?;
        let id = unfit(c.add_collection(new))?.id.clone();
        may(&before, c, &sites).map(|()| id)
    })
}
/// Changes some of what a collection has. Lists take the place of those before, but for `websites`, which are added.
pub fn change(e: &Arc<Engine>, id: &str, mut patch: Value, may: May) -> Result<()> {
    known(&patch)?;
    e.change(|c| {
        if id == EVERYTHING {
            return unfit(c.change_everything(&patch));
        }
        let before = c.clone();
        let sites = websites(c, Some(id), &mut patch)?;
        place(c, &mut patch);
        unfit(c.change_collection(id, &patch))?;
        may(&before, c, &sites)
    })
}
/// Removes a collection. What was in it stays in everything, but for files in folders that nobody else has, and its parts
/// stay a level up. Websites that were read for it stay too: they are the settings' own.
pub fn remove(e: &Arc<Engine>, id: &str, may: May) -> Result<bool> {
    e.change(|c| {
        let before = c.clone();
        if !c.remove_collection(id) {
            return Ok(false);
        }
        may(&before, c, &[]).map(|()| true)
    })
}

impl Engine {
    /// Nothing is in a collection any more that the settings do not know.
    pub fn forget_collections(&self) {
        let c = self.ix.config();
        let gone: BTreeSet<String> = self.ix.store.sets().iter().flat_map(|s| s.iter()).filter(|id| c.collection(id).is_none()).cloned().collect();
        for id in gone {
            if let Err(e) = self.ix.store.empty_collection(&id) {
                tracing::warn!("a collection could not be emptied: {}", said(&e));
            }
        }
    }
}

/// Folders in the home folder where a system keeps its own things and those of programs.
pub const SYSTEM: [&str; 2] = ["Library", "AppData"];
/// The names of the folders that lead from the home folder to this one; none when it does not lie below it.
pub fn below_home(at: &Path) -> Vec<String> {
    let home = config::home();
    let below = real(&home).and_then(|h| at.strip_prefix(h).ok()).or_else(|| at.strip_prefix(&home).ok());
    below.into_iter().flat_map(Path::components).map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()
}
/// What an assistant may not do, when it may make and change collections: reach what no assistant should have, or take
/// back what the user has decided.
pub fn check_for_assistant(v: &Value) -> Result<()> {
    let no = |why: String| Err(Unfit(why).into());
    for f in v["folders"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let at = config::expand(f.trim());
        let Some(at) = real(&at).filter(|at| at.is_dir()) else { return no(format!("There is no folder {f}. Say its whole path, or one that begins with ~.")) };
        let below = below_home(&at);
        if below.first().is_none_or(|f| SYSTEM.contains(&&**f)) || below.iter().any(|f| f.starts_with('.')) {
            return no(format!("The folder {f} can only be added by the user, in Crowler's settings, under Collections. An assistant may add folders below the home folder that are not hidden and not a system's own."));
        }
    }
    if v.get("assistants").is_some() {
        return no("Only the user decides which collections assistants may look in, in Crowler's settings, under Collections.".into());
    }
    Ok(())
}
/// Nor may it have files read that were left out until now: in a folder where the user leaves them out, or in one that is
/// new. That can come of a collection's own settings, of where it stands among the others, and of one that is removed.
fn check_left_out(before: &Config, now: &Config) -> Result<()> {
    let left_out = |c: &Config, x: Option<&Collection>| {
        let files = x.and_then(|x| c.with_own(|o| o.id == x.id)).map_or_else(|| c.files.clone(), |c| c.files);
        let folders = x.map_or(vec![], |x| c.folders_of(x).to_vec());
        let skip = files.skip.iter().cloned().chain(x.map_or(vec![], |x| c.skip_of(x))).collect::<Vec<_>>();
        (files, folders, skip)
    };
    for x in &now.collections {
        let there = before.collection(&x.id);
        let ((was, had, out), (is, has, still)) = (left_out(before, there), left_out(now, Some(x)));
        let (own, new) = (|say: &str| Err(Unfit(format!("“{}”: {say}", x.name)).into()), has.iter().any(|f| !had.contains(f)));
        if is.hidden && !has.is_empty() && (new || !was.hidden) {
            return own("hidden files would be read there. Set `settings.files.hidden` to false for it: only the user can have them read, in Crowler's settings, under Collections.");
        }
        if !is.gitignore && !has.is_empty() && (new || was.gitignore) {
            return own("files that a .gitignore leaves out would be read there. Set `settings.files.gitignore` to true for it: only the user can have them read, in Crowler's settings, under Collections.");
        }
        if let Some(gone) = out.iter().find(|o| !still.contains(o)) {
            return own(&format!("“{gone}” is left out there, and only the user can change that, in Crowler's settings, under Collections. In `skip` you can name more to leave out, beside what it has."));
        }
    }
    Ok(())
}
/// Nor may it keep out of a search in everything what the user has found there until now.
fn check_apart(before: &Config, now: &Config, new: &[Site]) -> Result<()> {
    let apart = |c: &Config| c.with_parts(|id| c.collection(id).is_some_and(|c| c.apart));
    let at = |f: &String| { let at = config::expand(f.trim()); real(&at).unwrap_or(at) };
    // the folders of these collections, with which files alone are wanted there, and their sources
    let places = |c: &Config, of: &dyn Fn(&str) -> bool| -> (BTreeSet<(PathBuf, Vec<String>)>, BTreeSet<String>) {
        let some: Vec<&Collection> = c.collections.iter().filter(|c| of(&c.id)).collect();
        (some.iter().flat_map(|x| c.folders_of(x).iter().map(|f| (at(f), c.only_of(x).to_vec()))).collect(), some.iter().flat_map(|x| x.sources.iter().cloned()).collect())
    };
    let (was, is) = (apart(before), apart(now));
    let ((had, knew), (has, knows)) = (places(before, &|id| was.iter().any(|w| w == id)), places(now, &|id| is.iter().any(|i| i == id)));
    let found: Vec<PathBuf> = places(before, &|id| !was.iter().any(|w| w == id)).0.into_iter().map(|f| f.0).chain(before.files.folders.iter().map(at)).collect();
    let folder = has.difference(&had).map(|f| &f.0).find(|f| found.iter().any(|o| f.starts_with(o) || o.starts_with(f))).map(|f| config::short(&f.to_string_lossy()));
    match folder.or_else(|| knows.difference(&knew).find(|s| !new.iter().any(|n| **s == format!("web:{}", n.id))).cloned()) {
        Some(what) => Err(Unfit(format!("What is in {what} is found among everything until now, and only the user can change that, in Crowler's settings, under Collections. Leave out `apart`.")).into()),
        None => Ok(()),
    }
}
/// What an assistant may not do is seen best by what comes of it: these are the settings before a change and with it, and
/// the websites that are new.
pub fn check_change(e: &Engine, before: &Config, now: &Config, new: &[Site]) -> Result<()> {
    check_left_out(before, now)?;
    check_apart(before, now, new)?;
    let folders = |c: &Config| c.collections.iter().flat_map(|c| c.folders.iter().cloned()).collect::<BTreeSet<_>>();
    let (had, reader) = (folders(before), FilesReader::of(before.clone(), e.tools.clone()));
    if let Some(f) = folders(now).iter().find(|f| !had.contains(*f) && reader.leaves_out(&config::expand(f.trim()))) {
        return Err(Unfit(format!("The user leaves the folder {f} out. Only they can add it, in Crowler's settings, under Collections.")).into());
    }
    for s in new {
        if !unfit(e.crawler()?.only_public(s))? {
            return Err(Unfit(format!("{} is in the user's own network. Only they can add it, in Crowler's settings, under Websites.", s.name)).into());
        }
    }
    Ok(())
}

/// Leaves out what says nothing: empty lists and texts, and what is as usual.
pub fn short(v: &Value) -> Map<String, Value> {
    let says = |k: &str, v: &Value| match v {
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Bool(b) => *b != (k == "assistants"),
        _ => !v.is_null(),
    };
    v.as_object().into_iter().flatten().filter(|(k, v)| says(k, v)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websites_are_named_by_their_addresses() {
        let mut c = Config::default();
        c.sites.push(Site { id: "own".into(), start: vec!["https://docs.example.com/guide/".into()], ..Default::default() });
        let mut v = json!({"name": "Docs", "sources": ["slack"], "websites": ["docs.example.com/guide", "https://www.example.org", "https://example.org/two/"]});
        let new = websites(&mut c, None, &mut v).unwrap();
        assert_eq!(new.iter().map(|s| (s.id.as_str(), s.name.as_str())).collect::<Vec<_>>(), [("example-org", "example.org"), ("example-org-2", "example.org/two")]);
        assert_eq!((&v["sources"], v.get("websites"), c.sites.len()), (&json!(["slack", "web:own", "web:example-org", "web:example-org-2"]), None, 3));
        // with none, nothing else is touched
        let mut v = json!({"name": "Docs"});
        assert!(websites(&mut c, None, &mut v).unwrap().is_empty() && v.get("sources").is_none());
        for wrong in [json!({"websites": ["not an address"]}), json!({"websites": "example.org"}), json!({"websites": ["example.org"], "sources": 3})] {
            assert!(websites(&mut c, None, &mut wrong.clone()).unwrap_err().is::<Unfit>(), "{wrong}");
        }
    }

    #[test]
    fn an_assistant_cannot_reach_what_is_not_for_it() {
        let said = |v: Value| check_for_assistant(&v).map_err(|e| e.to_string());
        for f in ["~", "/", "/etc", "~/nowhere/at/all", "Documents"] {
            assert!(said(json!({"folders": [f]})).is_err(), "{f}");
        }
        assert!(said(json!({"assistants": true})).is_err() && said(json!({"name": "Work", "settings": {"indexing": {"learn": {"code": true}}}})).is_ok());
        let v = json!({"id": "a", "about": "", "folders": [], "apart": false, "assistants": true, "settings": {}, "items": 3});
        assert_eq!(Value::Object(short(&v)), json!({"id": "a", "items": 3}));
    }

    #[test]
    fn an_assistant_cannot_have_read_what_is_left_out() {
        let mut c = Config::default();
        for new in [json!({"name": "Work", "folders": ["~/Work"], "skip": ["private/"], "settings": {"files": {"hidden": true}}}), json!({"name": "Ferry", "part_of": "work"}), json!({"name": "Notes", "folders": ["~/Notes"], "skip": ["*.key"]})] {
            c.add_collection(serde_json::from_value(new).unwrap()).unwrap();
        }
        let general = c.files.skip.clone();
        let change = |id: &str, patch: Value| { let mut now = c.clone(); now.change_collection(id, &patch).unwrap(); check_left_out(&c, &now).map_err(|e| e.to_string()) };
        let refused = |r: Result<(), String>, why: &str| assert!(r.as_ref().is_err_and(|e| e.contains(why)), "{why}: {r:?}");
        for fine in [json!({"about": "x"}), json!({"skip": ["more/", "private/"]}), json!({"settings": {"files": {"hidden": false}}}), json!({"settings": {"files": {"hidden": null}}, "folders": ["~/Other"]})] {
            assert_eq!(change("work", fine), Ok(()));
        }
        refused(change("work", json!({"skip": []})), "“private/” is left out there");
        refused(change("work", json!({"folders": ["~/Work", "~/Other"]})), "hidden files would be read");
        refused(change("notes", json!({"settings": {"files": {"hidden": true}}})), "“Notes”: hidden files");
        refused(change("notes", json!({"settings": {"files": {"gitignore": false}}})), ".gitignore leaves out");
        refused(change("notes", json!({"settings": {"files": {"skip": general[1..]}}})), &general[0]);
        // by where it stands: what is left out above is left out in it, and what is read above would be read in it
        refused(change("notes", json!({"part_of": "work"})), "hidden files would be read");
        refused(change("ferry", json!({"folders": ["~/Ferry"]})), "hidden files would be read");
        assert_eq!(change("ferry", json!({"folders": ["~/Ferry"], "settings": {"files": {"hidden": false}}})), Ok(()));
        refused(change("ferry", json!({"part_of": ""})), "“private/” is left out there");
        let mut now = c.clone();
        assert!(now.remove_collection("work") && check_left_out(&c, &now).is_err());
    }

    #[test]
    fn an_assistant_cannot_hide_what_the_user_finds() {
        // (not in the home folder of whoever runs this, where some of these may be: here “~” is a folder with nothing in it)
        let d = tempfile::tempdir().unwrap();
        let home = real(d.path()).unwrap().to_string_lossy().replace('\\', "/");
        let its_name = home.rsplit('/').next().unwrap();
        let here = |v: Value| -> Value { serde_json::from_str(&v.to_string().replace('~', &home)).unwrap() };
        let mut c = Config::default();
        c.files.folders = vec![format!("{home}/Documents")];
        for new in [json!({"name": "Work", "folders": ["~/Work"]}), json!({"name": "Drafts", "folders": ["~/Drafts", "~/Documents/old"], "only": ["*.md"], "apart": true})] {
            c.add_collection(serde_json::from_value(here(new)).unwrap()).unwrap();
        }
        let docs = Site { id: "docs".into(), ..Default::default() };
        let checked = |now: &Config| check_apart(&c, now, std::slice::from_ref(&docs)).map_err(|e| e.to_string());
        let make = |new: Value| { let mut now = c.clone(); now.add_collection(serde_json::from_value(here(new)).unwrap()).unwrap(); checked(&now) };
        let change = |id: &str, patch: Value| { let mut now = c.clone(); now.change_collection(id, &here(patch)).unwrap(); checked(&now) };
        // what nobody has read so far, and what is apart already
        for fine in [json!({"name": "New", "folders": ["~/New"], "sources": ["web:docs"], "apart": true}), json!({"name": "All", "folders": ["~/Documents"], "sources": ["mail"]}), json!({"name": "Old", "part_of": "drafts"})] {
            assert_eq!(make(fine), Ok(()));
        }
        assert_eq!((change("drafts", json!({"about": "x", "folders": ["~/Drafts", "~/Letters"]})), change("drafts", json!({"apart": false}))), (Ok(()), Ok(())));
        for (r, what) in [
            (make(json!({"name": "New", "folders": ["~/Documents/taxes"], "apart": true})), "Documents/taxes"),
            (make(json!({"name": "New", "folders": ["~"], "apart": true})), its_name),
            (make(json!({"name": "New", "sources": ["mail"], "apart": true})), "mail"),
            (make(json!({"name": "New", "only": ["*.pdf"], "apart": true})), "Documents"),
            (make(json!({"name": "New", "folders": ["~/Work/ferry"], "part_of": "drafts"})), "Work/ferry"),
            (change("work", json!({"apart": true})), "Work"),
            (change("work", json!({"part_of": "drafts"})), "Work"),
            (change("drafts", json!({"only": []})), "Documents/old"),
        ] {
            assert!(r.as_ref().is_err_and(|e| e.starts_with("What is in ") && e.split(" is found").next().unwrap().replace('\\', "/").ends_with(what)), "{what}: {r:?}");
        }
    }
}
