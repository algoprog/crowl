//! Collections as others see and change them: the window, the command line, other programs, and AI assistants where the
//! user lets them. What a collection is, `crowler_core::collections` says.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Result;
use crowler_core::collections::EVERYTHING;
use crowler_core::config::{self, Collection, Config, Site};
use crowler_core::query::Filter;
use crowler_core::{Group, said};
use serde_json::{Map, Value, json};

use crate::batch::Unfit;
use crate::engine::Engine;

/// What can be said of a collection. `websites` are addresses: Crowler reads them for it.
const FIELDS: [&str; 11] = ["id", "name", "about", "folders", "skip", "only", "sources", "websites", "apart", "assistants", "settings"];

/// How much there is of it, without what is in these tabs.
fn counted(e: &Engine, id: &str, without: &[Group]) -> Result<(usize, BTreeMap<String, usize>)> {
    let kinds: BTreeMap<String, usize> = e.ix.counts_in(&Filter { collections: vec![id.into()], without: without.to_vec(), ..Default::default() })?.into_iter().map(|(k, n)| (k.id().to_string(), n)).collect();
    Ok((kinds.values().sum(), kinds))
}

/// One of them: its places and settings, what is in it, whether some of that is being read now, and which of its folders
/// are not there.
pub fn one(e: &Engine, id: &str, without: &[Group]) -> Result<Option<Value>> {
    let c = e.ix.config();
    let Some(x) = c.collection(id).cloned().or_else(|| (id == EVERYTHING).then(|| c.everything())) else { return Ok(None) };
    let (items, kinds) = counted(e, id, without)?;
    let missing: Vec<&String> = x.folders.iter().filter(|f| !config::expand(f).is_dir()).collect();
    let reading = |id: &str| e.board.shown(id).is_some_and(|s| s.reading);
    let reads = if id == EVERYTHING { e.board.reading() } else { !x.folders.is_empty() && reading("files") || e.sources()?.iter().any(|s| s.shown.reading && x.has_source(&s.id)) };
    let mut v = serde_json::to_value(&x)?;
    (v["items"], v["kinds"], v["reading"], v["missing"]) = (json!(items), json!(kinds), json!(reads), json!(missing));
    Ok(Some(v))
}
/// All of them, "everything" first.
pub fn list(e: &Engine) -> Result<Vec<Value>> {
    let c = e.ix.config();
    std::iter::once(EVERYTHING).chain(c.collections.iter().map(|c| c.id.as_str())).filter_map(|id| one(e, id, &[]).transpose()).collect()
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

/// Makes a collection of what is said of it. `may` looks at the websites that are new with it.
pub fn add(e: &Arc<Engine>, mut new: Value, may: impl FnOnce(&[Site]) -> Result<()>) -> Result<String> {
    known(&new)?;
    e.change(|c| {
        may(&websites(c, None, &mut new)?)?;
        let new: Collection = serde_json::from_value(new).map_err(|e| Unfit(format!("This cannot be set for a collection: {e}.")))?;
        unfit(c.add_collection(new)).map(|c| c.id.clone())
    })
}
/// Changes some of what a collection has. Lists take the place of those before, but for `websites`, which are added.
pub fn change(e: &Arc<Engine>, id: &str, mut patch: Value, may: impl FnOnce(&[Site]) -> Result<()>) -> Result<()> {
    known(&patch)?;
    e.change(|c| {
        if id == EVERYTHING {
            return unfit(c.change_everything(&patch));
        }
        may(&websites(c, Some(id), &mut patch)?)?;
        unfit(c.change_collection(id, &patch)).map(drop)
    })
}
/// Removes a collection. What was in it stays in everything, but for files in folders that nobody else has. Websites that
/// were read for it stay too: they are the settings' own.
pub fn remove(e: &Arc<Engine>, id: &str) -> Result<bool> {
    e.change(|c| {
        let before = c.collections.len();
        c.collections.retain(|c| c.id != id);
        Ok(c.collections.len() < before)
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

/// What an assistant may not do, when it may make and change collections: reach what no assistant should have, or take
/// back what the user has decided.
pub fn check_for_assistant(v: &Value) -> Result<()> {
    let no = |why: String| Err(Unfit(why).into());
    let home = config::home();
    let home = home.canonicalize().unwrap_or(home);
    for f in v["folders"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let at = config::expand(f.trim());
        let Some(at) = at.canonicalize().ok().filter(|at| at.is_dir()) else { return no(format!("There is no folder {f}. Say its whole path, or one that begins with ~.")) };
        let below: Vec<String> = at.strip_prefix(&home).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        let system = below.first().is_some_and(|f| ["Library", "AppData"].contains(&f.as_str()));
        if below.is_empty() || system || below.iter().any(|f| f.starts_with('.')) {
            return no(format!("The folder {f} can only be added by the user, in Crowler's settings, under Collections. An assistant may add folders below the home folder that are not hidden and not a system's own."));
        }
    }
    let hidden = &v["settings"]["files"]["hidden"];
    if !hidden.is_null() && *hidden != false {
        return no("Only the user can have hidden files read, in Crowler's settings, under Collections.".into());
    }
    if v.get("assistants").is_some() {
        return no("Only the user decides which collections assistants may look in, in Crowler's settings, under Collections.".into());
    }
    Ok(())
}
/// The same for websites that are new with it.
pub fn check_websites(e: &Engine, new: &[Site]) -> Result<()> {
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
        assert!(said(json!({"settings": {"files": {"hidden": true}}})).is_err() && said(json!({"assistants": true})).is_err());
        assert!(said(json!({"name": "Work", "settings": {"files": {"hidden": false}, "indexing": {"learn": {"code": true}}}})).is_ok());
        let v = json!({"id": "a", "about": "", "folders": [], "apart": false, "assistants": true, "settings": {}, "items": 3});
        assert_eq!(Value::Object(short(&v)), json!({"id": "a", "items": 3}));
    }
}
