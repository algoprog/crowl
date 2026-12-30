//! Collections: parts of all that is kept, each with places and settings of its own. There is one index for all of them.
//! What lies in several is read, kept and learned once, and beside its kind and source stands a number for the set of
//! collections it is in. So a search in one of them passes over the rest, and one that is removed leaves nothing to do.
//!
//! A collection can be a part of another: who looks in that one looks in its parts too, however deep. Things are only
//! noted to be in the one they were found for, so that a part can be moved elsewhere and nothing changes for them. What a
//! part does not say itself (its settings, and which files it wants) it takes from the one it is a part of.
//!
//! Each folder is a collection too, without anybody making one: it goes by its path, and the word index has a list of
//! what is in it, at every level.
//!
//! "Everything" is always there: all that is kept, but for what a collection keeps apart.

use std::collections::HashMap;

use anyhow::{Result, bail, ensure};
use serde_json::{Map, Value};

use crate::config::{Collection, Config, expand, merge, real, short};
use crate::words::fold;

pub const EVERYTHING: &str = "everything";
/// Between the name of a collection and that of a part of it: "Taxes/2025".
pub const PART: char = '/';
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
    id_among(name, "collection", |id| id == EVERYTHING || taken.iter().any(|c| c.id == id))
}
/// An id made from a name, which no other thing of its sort has. `plain`: for a name without letters.
pub fn id_among(name: &str, plain: &str, taken: impl Fn(&str) -> bool) -> String {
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
        "" => plain,
        id => id,
    };
    if taken(id) { (2..).map(|n| format!("{id}-{n}")).find(|i| !taken(i)).unwrap_or_default() } else { id.into() }
}

/// Whether something names a folder by its whole path, or the beginning of an address on the web, and no collection.
pub fn is_folder(name: &str) -> bool {
    let drive = |b: &[u8]| b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\');
    name == "~" || ["/", "\\\\", "~/", "~\\", "https://", "http://"].iter().any(|s| name.starts_with(s)) || drive(name.as_bytes())
}
/// The sign that ends the name of a folder in a path like this one.
fn sign(path: &str) -> char {
    if path.contains('/') || !path.contains('\\') { '/' } else { '\\' }
}
/// A folder as the index names it: by its one whole path, with the sign that ends it.
pub fn folder(name: &str) -> String {
    let name = name.trim();
    let mut at = if name.contains("://") {
        name.split(['?', '#']).next().unwrap_or_default().to_string()
    } else {
        let at = expand(name);
        real(&at).unwrap_or(at).to_string_lossy().into_owned()
    };
    if !at.ends_with(['/', '\\']) {
        at.push(sign(&at));
    }
    at
}
/// The folders on the way to a file, or the beginnings of the address of a page, the outermost first, as the index names
/// them. A folder is not in itself.
pub fn folders(at: &str) -> impl Iterator<Item = &str> {
    let page = at.starts_with("http") && at.contains("://");
    let at = if page { at.split(['?', '#']).next().unwrap_or_default() } else if is_folder(at) && !at.starts_with('~') { at } else { "" };
    let (from, sign) = (at.find("://").map_or(0, |n| n + 3), sign(at));
    at[from..].match_indices(sign).map(move |(i, _)| &at[..from + i + sign.len_utf8()])
}
/// The folder that something lies in, as the index names it, and what it is called there. None for what has no path on this
/// computer.
pub fn folder_of(at: &str) -> Option<(&str, &str)> {
    let at = Some(at).filter(|at| is_folder(at) && !at.starts_with('~') && !at.contains("://"))?;
    Some(at.split_at(at.rfind(sign(at))? + 1)).filter(|(_, name)| !name.is_empty())
}
/// A folder without the sign that ends its name, which only the outermost ones keep.
pub fn bare(folder: &str) -> &str {
    let cut = folder.trim_end_matches(['/', '\\']);
    if cut.is_empty() || cut.ends_with(':') { folder } else { cut }
}
/// A folder as people write it.
pub fn shown(folder: &str) -> String {
    short(bare(folder))
}

/// How the collections lie in each other. A search asks this of every set of them that there is, so it is worked out once.
#[derive(Debug, Default)]
pub struct Tree {
    /// In the order of the list.
    all: Vec<Stands>,
    /// Where in the list one is, by its id.
    at: HashMap<String, usize>,
    /// Each as it comes when the tree is read from top to bottom, with how deep it is; and when parts go before the whole.
    down: Vec<(usize, usize)>,
    parts_first: Vec<usize>,
}
#[derive(Debug)]
struct Stands {
    id: String,
    /// The place in the list of the one that it is right in.
    up: Option<usize>,
    /// The names on the way to it: "Taxes/2025".
    path: String,
}
impl Tree {
    pub fn of(list: &[Collection]) -> Tree {
        let mut at = HashMap::new();
        list.iter().enumerate().for_each(|(i, c)| _ = at.entry(c.id.clone()).or_insert(i));
        let up: Vec<Option<usize>> = list.iter().map(|c| at.get(&c.part_of).copied()).collect();
        // one that goes round in a circle, in a file written by hand, is in none
        let round = |i: usize| std::iter::successors(up[i], |u| up[*u]).take(up.len()).any(|u| u == i);
        let up: Vec<Option<usize>> = (0..up.len()).map(|i| up[i].filter(|_| !round(i))).collect();
        let path = |i: usize| {
            let mut names: Vec<&str> = std::iter::successors(Some(i), |i| up[*i]).map(|i| list[i].name.as_str()).collect();
            names.reverse();
            names.join(&PART.to_string())
        };
        let all: Vec<Stands> = list.iter().enumerate().map(|(i, c)| Stands { id: c.id.clone(), up: up[i], path: path(i) }).collect();

        // the parts of none, then those of each
        let mut parts = vec![vec![]; all.len() + 1];
        all.iter().enumerate().for_each(|(i, s)| parts[s.up.map_or(0, |u| u + 1)].push(i));
        fn below(parts: &[Vec<usize>], of: usize, deep: usize, down: &mut Vec<(usize, usize)>, parts_first: &mut Vec<usize>) {
            for i in &parts[of] {
                down.push((*i, deep));
                below(parts, i + 1, deep + 1, down, parts_first);
                parts_first.push(*i);
            }
        }
        let (mut down, mut parts_first) = (vec![], vec![]);
        below(&parts, 0, 0, &mut down, &mut parts_first);
        Tree { all, at, down, parts_first }
    }
    /// The places in the list of a collection and of all it is a part of, the nearest first.
    fn from(&self, id: &str) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.at.get(id).copied(), |i| self.all[*i].up)
    }
    /// Whether a collection is one of those that `has` names by id, or a part of one.
    pub fn is_within(&self, id: &str, has: impl Fn(&str) -> bool) -> bool {
        has(id) || self.from(id).any(|i| has(&self.all[i].id))
    }
    /// Those for which `has` holds and all that they are a part of, by their places in the list: a part before the whole.
    pub fn with_above(&self, has: impl Fn(usize) -> bool) -> Vec<usize> {
        let mut all = vec![false; self.all.len()];
        for i in (0..all.len()).filter(|i| has(*i)) {
            std::iter::successors(Some(i), |i| self.all[*i].up).for_each(|i| all[i] = true);
        }
        self.parts_first.iter().copied().filter(|i| all[*i]).collect()
    }
    /// Each with the names on the way to it.
    pub fn paths(&self) -> impl Iterator<Item = (&str, &str)> {
        self.all.iter().map(|s| (s.id.as_str(), s.path.as_str()))
    }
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
    /// The one that is called so: by its id, by its name, or by the names on the way to it ("Taxes/2025").
    pub fn collection_called(&self, name: &str) -> Option<&Collection> {
        let called = fold(name.trim());
        let is = |c: &Collection, called: &str| c.id == called || fold(&c.name) == called;
        let on_the_way = |c: &&Collection| {
            let mut up = std::iter::once(*c).chain(self.above(&c.id));
            called.rsplit(PART).all(|name| up.next().is_some_and(|c| is(c, name.trim())))
        };
        self.collection(name).or_else(|| self.collections.iter().find(|c| is(c, &called))).or_else(|| self.collections.iter().filter(|_| called.contains(PART)).find(on_the_way))
    }
    pub fn tree(&self) -> Tree {
        Tree::of(&self.collections)
    }
    /// The collections that one is a part of, the nearest first.
    pub fn above(&self, id: &str) -> Vec<&Collection> {
        self.tree().from(id).skip(1).map(|i| &self.collections[i]).collect()
    }
    /// Those that `has` names by id, and all their parts.
    pub fn with_parts(&self, has: impl Fn(&str) -> bool) -> Vec<String> {
        let tree = self.tree();
        self.collections.iter().filter(|c| tree.is_within(&c.id, &has)).map(|c| c.id.clone()).collect()
    }
    /// All of them, each with how deep it is: the parts of one follow it, in the order that they have in the list.
    pub fn laid_out(&self) -> Vec<(usize, &Collection)> {
        self.tree().down.into_iter().map(|(i, deep)| (deep, &self.collections[i])).collect()
    }
    /// The names on the way to a collection: "Taxes/2025".
    pub fn path_of(&self, id: &str) -> String {
        let tree = self.tree();
        tree.at.get(id).map(|i| tree.all[*i].path.clone()).unwrap_or_default()
    }
    /// The folders a collection is about. One that only says which files it wants looks for them in those of the nearest
    /// one above that has some, or in those of everything.
    pub fn folders_of<'a>(&'a self, c: &'a Collection) -> &'a [String] {
        if !c.folders.is_empty() || c.only.is_empty() {
            return &c.folders;
        }
        self.above(&c.id).iter().find(|c| !c.folders.is_empty()).map_or(&self.files.folders, |c| &c.folders)
    }
    /// Which files alone are wanted in it: by its own word, or by that of the nearest above.
    pub fn only_of<'a>(&'a self, c: &'a Collection) -> &'a [String] {
        std::iter::once(c).chain(self.above(&c.id)).find(|c| !c.only.is_empty()).map_or(&[], |c| &c.only)
    }
    /// What is left out in it, beside what its settings leave out: also what is left out above.
    pub fn skip_of(&self, c: &Collection) -> Vec<String> {
        // what comes last goes first, as in a .gitignore
        self.above(&c.id).into_iter().rev().chain([c]).flat_map(|c| c.skip.iter().cloned()).collect()
    }

    /// The ids of the collections that are called so, and folders by their paths as the index names them. Of those in
    /// `closed` it knows nothing.
    pub fn collections_called(&self, names: &[String], closed: &[String]) -> Result<Vec<String>> {
        let id = |name: &String| match self.collection_called(name).filter(|c| !closed.contains(&c.id)) {
            Some(c) => Ok(c.id.clone()),
            None if fold(name.trim()) == EVERYTHING => Ok(EVERYTHING.into()),
            None if is_folder(name.trim()) => Ok(folder(name)),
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
    /// Whether each collection has an id of its own, settings that can be read, and a place among the others. A file may be
    /// written by hand.
    pub fn check_collections(&self) -> Result<()> {
        for (i, c) in self.collections.iter().enumerate() {
            c.check(self)?;
            ensure!(self.collections[..i].iter().all(|o| o.id != c.id), "There are two collections with the id “{}”.", c.id);
            self.check_place(c)?;
        }
        Ok(())
    }
    /// It can be a part of another one, but not of itself.
    fn check_place(&self, c: &Collection) -> Result<()> {
        if c.part_of.is_empty() {
            return Ok(());
        }
        let Some(up) = self.collection(&c.part_of) else { bail!("There is no collection “{}” that “{}” could be a part of.", c.part_of, c.name) };
        let mut above = std::iter::successors(Some(up), |up| self.collection(&up.part_of)).take(self.collections.len());
        ensure!(above.all(|up| up.id != c.id), "“{}” cannot be a part of itself.", c.name);
        Ok(())
    }
    /// The settings for what is in the collections that `has` names: of each setting, the first of them that has it says how
    /// it is, and a part goes before the one it is a part of. None: they are as for everything.
    pub fn with_own(&self, has: impl Fn(&Collection) -> bool) -> Option<Config> {
        if self.collections.iter().all(|c| c.settings.is_empty()) {
            return None;
        }
        let own: Vec<&Collection> = self.tree().with_above(|i| has(&self.collections[i])).into_iter().map(|i| &self.collections[i]).filter(|c| !c.settings.is_empty()).collect();
        // what comes last is said last
        own.into_iter().rev().fold(None, |so_far: Option<Config>, c| {
            let mut settings = c.settings.clone();
            settings.retain(|group, _| OWN.iter().any(|o| o.0 == group));
            so_far.as_ref().unwrap_or(self).patched(&Value::Object(settings)).inspect_err(|e| tracing::warn!("the settings of a collection cannot be read: {e:#}")).ok().or(so_far)
        })
    }

    /// Adds a collection. It may come without an id, and gets one from its name. With the names of those that it is to be a
    /// part of before its own ("Taxes/2025") it becomes a part of them.
    pub fn add_collection(&mut self, mut c: Collection) -> Result<&Collection> {
        c.name = c.name.trim().into();
        if c.part_of.is_empty()
            && let Some((of, name)) = c.name.rsplit_once(PART)
            && !name.trim().is_empty()
            && let Some(up) = self.collection_called(of)
        {
            (c.part_of, c.name) = (up.id.clone(), name.trim().into());
        }
        if c.id.is_empty() {
            c.id = id_of(&c.name, &self.collections);
        }
        ensure!(self.collection(&c.id).is_none(), "There is a collection “{}” already.", c.id);
        c.check(self)?;
        self.check_place(&c)?;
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
        self.check_place(&new)?;
        self.collections[at] = new;
        Ok(&self.collections[at])
    }
    /// Removes a collection. Its parts stay, one level up. False: there was none.
    pub fn remove_collection(&mut self, id: &str) -> bool {
        let Some(at) = self.collections.iter().position(|c| c.id == id) else { return false };
        let gone = self.collections.remove(at);
        self.collections.iter_mut().filter(|c| c.part_of == gone.id).for_each(|c| c.part_of = gone.part_of.clone());
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn some(v: Value) -> Collection {
        serde_json::from_value(v).unwrap()
    }

    /// A folder that is not there, as somebody may write it, and as the index names it.
    const NOWHERE: (&str, &str) = if cfg!(windows) { ("Q:/nowhere/at/all", r"Q:\nowhere\at\all\") } else { ("/nowhere/at/all", "/nowhere/at/all/") };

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
    fn a_part_takes_from_the_whole_what_it_does_not_say_itself() {
        let mut c = Config::default();
        c.files.folders = vec!["~/All".into()];
        c.add_collection(some(json!({"name": "Work", "folders": ["~/Work"], "only": ["*.md"], "skip": ["*.log"], "settings": {"indexing": {"passage": 900, "read_pictures": false}, "files": {"hidden": true}}}))).unwrap();
        c.add_collection(some(json!({"name": "Code"}))).unwrap();
        c.add_collection(some(json!({"name": "Ferry", "part_of": "work", "folders": ["~/Ferry"], "skip": ["/old/"], "settings": {"indexing": {"passage": 400}}}))).unwrap();
        // named with the way to it, it becomes a part of that one; a name with the same sign may also be just a name
        assert_eq!(c.add_collection(some(json!({"name": "work/ferry/Guides", "only": ["*.txt"]}))).unwrap().part_of, "ferry");
        assert_eq!(c.add_collection(some(json!({"name": "A/B trials", "only": ["*.csv"]}))).unwrap().id, "a-b-trials");
        assert_eq!(c.laid_out().iter().map(|(deep, c)| format!("{deep}{}", c.id)).collect::<Vec<_>>(), ["0work", "1ferry", "2guides", "0code", "0a-b-trials"]);
        assert_eq!((c.path_of("guides"), c.path_of("code"), c.above("guides").len()), ("Work/Ferry/Guides".into(), "Code".into(), 2));
        assert_eq!((c.with_parts(|id| id == "work"), c.with_parts(|id| id == "ferry")), (vec!["work".to_string(), "ferry".into(), "guides".into()], vec!["ferry".to_string(), "guides".into()]));

        // the part goes before the whole, wherever they stand in the list
        let own = |c: &Config, id: &str| c.with_own(|x| x.id == id).unwrap_or_default();
        assert_eq!((own(&c, "guides").indexing.passage, own(&c, "guides").files.hidden, own(&c, "work").indexing.passage), (400, true, 900));
        assert!(!own(&c, "ferry").indexing.read_pictures && c.with_own(|x| x.id == "code").is_none());
        let of = |id: &str| { let x = c.collection(id).unwrap(); (c.folders_of(x).to_vec(), c.only_of(x).to_vec(), c.skip_of(x)) };
        let list = |all: &[&str]| all.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(of("guides"), (list(&["~/Ferry"]), list(&["*.txt"]), list(&["*.log", "/old/"])));
        assert_eq!((of("ferry").1, of("code").0, of("a-b-trials").0), (list(&["*.md"]), list(&[]), list(&["~/All"])));

        // called by its names from any of those above it on
        let called = |c: &Config, name: &str| c.collection_called(name).map(|c| c.id.clone());
        assert_eq!(["Guides", "ferry/guides", "Work / Ferry / guides", "a/b trials"].map(|n| called(&c, n).unwrap()), ["guides", "guides", "guides", "a-b-trials"]);
        assert_eq!(["code/guides", "work/guides", "guides/ferry"].map(|n| called(&c, n)), [None, None, None]);

        // moved, and removed: what was in it stays, a level up
        assert_eq!(c.change_collection("work", &json!({"part_of": "guides"})).unwrap_err().to_string(), "“Work” cannot be a part of itself.");
        assert!(c.change_collection("work", &json!({"part_of": "work"})).is_err() && c.change_collection("work", &json!({"part_of": "none"})).unwrap_err().to_string().contains("no collection “none”"));
        c.change_collection("ferry", &json!({"part_of": "code"})).unwrap();
        assert_eq!((c.path_of("guides"), own(&c, "guides").indexing.read_pictures), ("Code/Ferry/Guides".into(), true));
        assert!(c.remove_collection("ferry") && !c.remove_collection("ferry"));
        assert_eq!((c.path_of("guides"), c.check_collections().is_ok()), ("Code/Guides".into(), true));

        // a file that was written by hand may go round in a circle: that is said, and nothing waits for its end
        c.collections[1].part_of = "guides".into();
        assert!(c.check_collections().is_err() && c.above("guides").is_empty() && c.laid_out().len() == c.collections.len());
    }

    #[test]
    fn folders_go_by_their_paths() {
        let all = |at: &str| folders(at).map(String::from).collect::<Vec<_>>();
        assert_eq!(all("/home/anna/a.txt"), ["/", "/home/", "/home/anna/"]);
        assert_eq!(all(r"C:\Users\anna\a.txt"), [r"C:\", r"C:\Users\", r"C:\Users\anna\"]);
        assert_eq!(all("https://www.example.com/docs/boats.html?in=/home#/top"), ["https://www.example.com/", "https://www.example.com/docs/"]);
        assert_eq!((all("https://example.com/docs/").len(), all("app://entry/7").len(), all("notes/a.txt").len(), all("~/a").len()), (2, 0, 0, 0));
        assert_eq!(["/", "~", "~/Work", r"C:\Users", "https://example.com"].map(is_folder), [true; 5]);
        assert_eq!(["work", "work/ferry", "c:", "a:b", "app://x", "~work", ""].map(is_folder), [false; 7]);
        // one that is there goes by its one real path, one that is not by what was typed
        let d = tempfile::tempdir().unwrap();
        let at = real(d.path()).unwrap().to_string_lossy().into_owned();
        assert_eq!(bare(&folder(&d.path().to_string_lossy())), at);
        let (typed, named) = NOWHERE;
        assert_eq!(folder(&format!(" {typed} ")), named);
        assert_eq!((folder("https://example.com/docs?x=1#y"), bare("/"), bare("/a/b/"), bare(r"C:\")), ("https://example.com/docs/".into(), "/", "/a/b", r"C:\"));
        assert_eq!(shown(&format!("{}{}", crate::config::home().join("Work").display(), std::path::MAIN_SEPARATOR)), format!("~{}Work", std::path::MAIN_SEPARATOR));
        assert_eq!(["/a/b c/d.md", "/d.md", r"C:\a\d.md", r"\\nas\a\d.md"].map(folder_of), [("/a/b c/", "d.md"), ("/", "d.md"), (r"C:\a\", "d.md"), (r"\\nas\a\", "d.md")].map(Some));
        assert_eq!(["https://a.example/b", "~/a", "a/b", "m1", "", "/a/"].map(folder_of), [None; 6]);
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
        assert_eq!(called(&c, NOWHERE.0, &[]).unwrap(), [NOWHERE.1]);
    }
}
