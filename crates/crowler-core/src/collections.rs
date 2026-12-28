//! Collections: parts of all that is kept, each with places and settings of its own. There is one index for all of them.
//! What lies in several is read, kept and learned once, and beside its kind and source stands a number for the set of
//! collections it is in. So a search in one of them passes over the rest, and one that is removed leaves nothing to do.
//!
//! "Everything" is always there: all that is kept, but for what a collection keeps apart.

use anyhow::{Result, bail, ensure};
use serde_json::{Map, Value};

use crate::config::{Collection, Config, merge};
use crate::words::fold;

pub const EVERYTHING: &str = "everything";
const LONGEST_ID: usize = 60;

/// What a collection may set otherwise. The rest holds for the computer, or is asked of all at once.
const OWN: [(&str, &[&str]); 3] = [
    ("files", &["skip", "gitignore", "hidden", "most_mb", "kinds"]),
    ("indexing", &["passages", "passage", "overlap", "read_pictures", "attachments", "pages_as_pictures", "page_pictures", "video_pictures", "learn"]),
    ("ranking", &["words", "meaning", "used", "fresh", "picked", "people", "pinned", "variety", "sources", "kinds", "half_life_days"]),
];

/// Takes out what holds nothing, however deep it is.
fn without_empty(v: &mut Value) {
    if let Some(all) = v.as_object_mut() {
        all.values_mut().for_each(without_empty);
        all.retain(|_, some| some.as_object().is_none_or(|s| !s.is_empty()));
    }
}

/// An id made from a name, which none of these has: "Tax papers, 2026" is "tax-papers-2026".
pub fn id_of(name: &str, taken: &[Collection]) -> String {
    let mut id = String::new();
    for c in fold(name).chars() {
        if id.len() >= LONGEST_ID {
            break;
        }
        if c.is_alphanumeric() {
            id.push(c);
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = match id.trim_end_matches('-') {
        "" => "collection",
        id => id,
    };
    let free = |id: &str| id != EVERYTHING && taken.iter().all(|c| c.id != id);
    if free(id) { id.into() } else { (2..).map(|n| format!("{id}-{n}")).find(|i| free(i)).unwrap_or_default() }
}

impl Collection {
    /// Whether it has a source as a whole.
    pub fn has_source(&self, source: &str) -> bool {
        self.sources.iter().any(|s| crate::query::is_of(source, s))
    }
    /// What it may not set, or has set in the wrong form, in words for whoever set it.
    fn check(&self, all: &Config) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), "A collection needs a name.");
        let id = !self.id.is_empty() && self.id.len() <= LONGEST_ID + 8 && self.id.chars().all(|c| c.is_alphanumeric() && !c.is_uppercase() || matches!(c, '-' | '_'));
        ensure!(id && self.id != EVERYTHING, "“{}” cannot be the id of a collection. It may have small letters, digits and dashes.", self.id);
        for (group, some) in &self.settings {
            let may = OWN.iter().find(|o| o.0 == group).map(|o| o.1);
            let Some(may) = may else { bail!("A collection has no settings of its own for “{group}”. It may have some of “files”, “indexing” and “ranking”.") };
            for name in some.as_object().into_iter().flat_map(Map::keys) {
                ensure!(may.contains(&name.as_str()), "“{group}.{name}” cannot be set for one collection. Of “{group}” these can: {}.", may.join(", "));
            }
        }
        all.patched(&Value::Object(self.settings.clone())).map(drop)
    }
}

impl Config {
    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }
    /// The one that is called so, by its id or its name.
    pub fn collection_called(&self, name: &str) -> Option<&Collection> {
        let called = fold(name.trim());
        self.collection(name).or_else(|| self.collections.iter().find(|c| c.id == called || fold(&c.name) == called))
    }
    /// The ids of the collections that are called so. Of those in `closed` it knows nothing.
    pub fn collections_called(&self, names: &[String], closed: &[String]) -> Result<Vec<String>> {
        let id = |name: &String| match self.collection_called(name).filter(|c| !closed.contains(&c.id)) {
            Some(c) => Ok(c.id.clone()),
            None if fold(name.trim()) == EVERYTHING => Ok(EVERYTHING.into()),
            None => {
                let all: Vec<&str> = std::iter::once(EVERYTHING).chain(self.collections.iter().map(|c| c.id.as_str()).filter(|id| !closed.iter().any(|c| c == id))).collect();
                bail!("There is no collection “{name}”. There {} {}.", if all.len() == 1 { "is only" } else { "are" }, all.join(", "))
            }
        };
        names.iter().map(id).collect()
    }
    /// All that is kept, written as a collection: its places and settings are those of the file itself.
    pub fn everything(&self) -> Collection {
        let value = |c: &Config| serde_json::to_value(c).unwrap_or_default();
        let (mine, plain) = (value(self), value(&Config::default()));
        let differs = |group: &str, some: &[&str]| -> Map<String, Value> { some.iter().filter(|n| **n != "skip" && mine[group][**n] != plain[group][**n]).map(|n| (n.to_string(), mine[group][*n].clone())).collect() };
        let settings = OWN.iter().map(|(group, some)| (group.to_string(), differs(group, some))).filter(|(_, some)| !some.is_empty()).map(|(group, some)| (group, some.into())).collect();
        Collection { id: EVERYTHING.into(), name: "Everything".into(), about: "All that Crowler keeps, but for what a collection keeps apart.".into(), folders: self.files.folders.clone(), skip: self.files.skip.clone(), settings, ..Default::default() }
    }
    /// Changes the places and settings of everything, written as those of a collection.
    pub fn change_everything(&mut self, patch: &Value) -> Result<()> {
        // (a `null` in it puts back what is usual, and has to stay one)
        let mut new = serde_json::json!({"files": {}, "indexing": {}, "ranking": {}});
        for (key, v) in patch.as_object().into_iter().flatten() {
            match (key.as_str(), v) {
                ("folders" | "skip", _) => new["files"][key] = v.clone(),
                ("settings", Value::Object(own)) => {
                    Collection { id: "x".into(), name: "x".into(), settings: own.clone(), ..Default::default() }.check(self)?;
                    for (group, some) in own {
                        some.as_object().into_iter().flatten().for_each(|(name, v)| new[group][name] = v.clone());
                    }
                }
                _ => bail!("Of “everything” only `folders`, `skip` and `settings` can be changed."),
            }
        }
        *self = self.patched(&new)?;
        Ok(())
    }
    /// Gives an id to those that were written into the file without one.
    pub(crate) fn name_collections(&mut self) {
        for i in 0..self.collections.len() {
            if self.collections[i].id.is_empty() {
                self.collections[i].id = id_of(&self.collections[i].name, &self.collections);
            }
        }
    }
    /// Those of the collections that have an id of their own and settings that can be read. A file may be written by hand.
    pub fn check_collections(&self) -> Result<()> {
        for (i, c) in self.collections.iter().enumerate() {
            c.check(self)?;
            ensure!(self.collections[..i].iter().all(|o| o.id != c.id), "There are two collections with the id “{}”.", c.id);
        }
        Ok(())
    }
    /// The settings for what is in the collections that `has` names: of each setting, the first of them that has it says how
    /// it is. None: they are as for everything.
    pub fn with_own(&self, has: impl Fn(&Collection) -> bool) -> Option<Config> {
        let own: Vec<&Collection> = self.collections.iter().filter(|c| !c.settings.is_empty() && has(c)).collect();
        // what comes last is said last
        own.into_iter().rev().fold(None, |so_far: Option<Config>, c| {
            let mut settings = c.settings.clone();
            settings.retain(|group, _| OWN.iter().any(|o| o.0 == group));
            so_far.as_ref().unwrap_or(self).patched(&Value::Object(settings)).inspect_err(|e| tracing::warn!("the settings of a collection cannot be read: {e:#}")).ok().or(so_far)
        })
    }

    /// Adds a collection. It may come without an id, and gets one from its name.
    pub fn add_collection(&mut self, mut c: Collection) -> Result<&Collection> {
        c.name = c.name.trim().into();
        if c.id.is_empty() {
            c.id = id_of(&c.name, &self.collections);
        }
        ensure!(self.collection(&c.id).is_none(), "There is a collection “{}” already.", c.id);
        c.check(self)?;
        self.collections.push(c);
        Ok(&self.collections[self.collections.len() - 1])
    }
    /// Changes some of what a collection has: as with all settings, `null` takes an own setting back.
    pub fn change_collection(&mut self, id: &str, patch: &Value) -> Result<&Collection> {
        let Some(at) = self.collections.iter().position(|c| c.id == id) else { bail!("There is no collection “{id}”.") };
        let mut v = serde_json::to_value(&self.collections[at])?;
        merge(&mut v, patch);
        // what is set otherwise is told by its groups: one with nothing in it says nothing
        if let Some(own) = v.get_mut("settings") {
            without_empty(own);
        }
        let new: Collection = serde_json::from_value(v).map_err(|e| anyhow::anyhow!("This cannot be set for a collection: {e}."))?;
        ensure!(new.id == id, "The id of a collection stays as it is, since others go by it.");
        new.check(self)?;
        self.collections[at] = new;
        Ok(&self.collections[at])
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn some(v: Value) -> Collection {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn ids_come_from_names_and_are_never_the_same() {
        let mut c = Config::default();
        let ids: Vec<String> = ["Tax papers, 2026", "tax papers 2026", "Έγγραφα", "東京", "—", "Everything", &"long ".repeat(30)].map(|n| c.add_collection(some(json!({"name": n}))).unwrap().id.clone()).into();
        assert_eq!(ids[..6], ["tax-papers-2026", "tax-papers-2026-2", "εγγραφα", "東京", "collection", "everything-2"]);
        assert!(ids[6].len() <= LONGEST_ID && !ids[6].ends_with('-') && c.check_collections().is_ok());
        assert_eq!(c.add_collection(some(json!({"id": "東京", "name": "x"}))).unwrap_err().to_string(), "There is a collection “東京” already.");
        for id in ["Big", "a b", "everything", "a/b"] {
            assert!(c.add_collection(some(json!({"id": id, "name": "x"}))).unwrap_err().to_string().contains("cannot be the id"), "{id}");
        }
        assert!(c.add_collection(some(json!({"id": "x", "name": " "}))).is_err());
    }

    #[test]
    fn the_first_collection_that_has_a_setting_says_how_it_is() {
        let mut c = Config::default();
        c.add_collection(some(json!({"name": "Code", "settings": {"indexing": {"learn": {"code": true}}, "files": {"hidden": true}}}))).unwrap();
        c.add_collection(some(json!({"name": "Work", "settings": {"indexing": {"learn": {"code": false, "mail": false}, "read_pictures": false}}}))).unwrap();
        c.add_collection(some(json!({"name": "Plain"}))).unwrap();
        let own = c.with_own(|x| x.id != "plain").unwrap();
        assert_eq!(own.indexing.learn, [("code", true), ("data", false), ("mail", false)].map(|(k, v)| (k.to_string(), v)).into());
        assert!(own.files.hidden && !own.indexing.read_pictures && own.files.skip == c.files.skip);
        assert!(!c.with_own(|x| x.id == "work").unwrap().files.hidden);
        assert!(c.with_own(|x| x.id == "plain").is_none() && c.with_own(|_| false).is_none());
        // one that was written by hand in a wrong form changes nothing
        c.collections[0].settings = json!({"indexing": {"learn": 3}, "look": {"theme": "dark"}}).as_object().unwrap().clone();
        assert!(!c.with_own(|_| true).unwrap().indexing.read_pictures && c.with_own(|_| true).unwrap().look.theme == "system");
        assert!(c.check_collections().is_err());
    }

    #[test]
    fn changes_some_of_it_and_says_what_cannot_be_set() {
        let mut c = Config::default();
        c.add_collection(some(json!({"name": "Papers", "folders": ["~/Papers"], "settings": {"indexing": {"passage": 900}, "files": {"hidden": true}}}))).unwrap();
        let p = c.change_collection("papers", &json!({"name": "My papers", "sources": ["web:docs"], "settings": {"indexing": {"passage": null, "read_pictures": false}, "files": {"hidden": null}}})).unwrap();
        assert_eq!((p.name.as_str(), p.folders.len(), p.sources.len()), ("My papers", 1, 1));
        assert_eq!(Value::Object(p.settings.clone()), json!({"indexing": {"read_pictures": false}}));
        // taken back however deep it is, it leaves nothing behind
        let mut own = |v: Value| Value::Object(c.change_collection("papers", &json!({"settings": {"indexing": {"learn": {"code": v}}}})).unwrap().settings.clone());
        assert_eq!((own(json!(true)), own(Value::Null)), (json!({"indexing": {"learn": {"code": true}, "read_pictures": false}}), json!({"indexing": {"read_pictures": false}})));
        let said = |c: &mut Config, patch: Value| c.change_collection("papers", &patch).unwrap_err().to_string();
        assert_eq!(said(&mut c, json!({"settings": {"look": {"theme": "dark"}}})), "A collection has no settings of its own for “look”. It may have some of “files”, “indexing” and “ranking”.");
        assert!(said(&mut c, json!({"settings": {"indexing": {"speed": "fast"}}})).starts_with("“indexing.speed” cannot be set for one collection. Of “indexing” these can: passages, passage,"));
        assert!(said(&mut c, json!({"id": "other"})).contains("stays as it is") && said(&mut c, json!({"folders": "~/x"})).contains("cannot be set"));
        assert!(said(&mut c, json!({"settings": {"indexing": {"passage": "long"}}})).contains("wrong form"));
        assert!(c.change_collection("none", &json!({})).unwrap_err().to_string().contains("no collection “none”"));
        assert_eq!(c.collection("papers").unwrap().folders, ["~/Papers"]);
        // whole sources go by their beginning, as with a filter
        assert!(some(json!({"sources": ["slack", "web:docs"]})).has_source("slack:harbour") && !some(json!({"sources": ["web:docs"]})).has_source("web:other"));
    }

    #[test]
    fn everything_reads_and_changes_like_a_collection() {
        let mut c = Config::default();
        c.change_everything(&json!({"folders": ["~/Work"], "settings": {"files": {"hidden": true}, "indexing": {"passage": 900}}})).unwrap();
        assert_eq!((c.files.folders.as_slice(), c.files.hidden, c.indexing.passage), (&["~/Work".to_string()][..], true, 900));
        let all = c.everything();
        assert_eq!((all.id.as_str(), all.folders.len(), Value::Object(all.settings)), (EVERYTHING, 1, json!({"files": {"hidden": true}, "indexing": {"passage": 900}})));
        c.change_everything(&json!({"folders": null, "settings": {"files": {"hidden": null}}})).unwrap();
        assert_eq!((c.files.clone(), c.indexing.passage), (Config::default().files, 900));
        for wrong in [json!({"name": "All"}), json!({"apart": true}), json!({"settings": {"look": {}}}), json!({"settings": {"indexing": {"speed": "fast"}}}), json!({"folders": "~/x"})] {
            assert!(c.change_everything(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn they_are_called_by_id_or_by_name() {
        let mut c = Config::default();
        let called = |c: &Config, name: &str, closed: &[&str]| c.collections_called(&[name.into()], &closed.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map_err(|e| e.to_string());
        assert_eq!(called(&c, "Work", &[]).unwrap_err(), "There is no collection “Work”. There is only everything.");
        c.collections = vec![some(json!({"name": "My Papers"})), some(json!({"id": "work", "name": "Harbour"})), some(json!({"name": "My papers"}))];
        c.name_collections();
        assert_eq!(c.collections.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["my-papers", "work", "my-papers-2"]);
        assert_eq!(["work", "HARBOUR", " my papers", "my-papers-2", "Everything"].map(|n| called(&c, n, &[]).unwrap().remove(0)), ["work", "work", "my-papers", "my-papers-2", "everything"]);
        assert_eq!(called(&c, "harbour", &["work"]).unwrap_err(), "There is no collection “harbour”. There are everything, my-papers, my-papers-2.");
    }
}
