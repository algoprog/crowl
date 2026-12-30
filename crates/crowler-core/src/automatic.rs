//! Collections that are there by themselves: one for each sort of thing, such as emails, messages, images and documents,
//! with parts by where the things come from. A part is an app, an account or a website, a place in one of these (a mail
//! folder, a chat, a notebook, an album), or a folder of files, and has parts again. Nobody makes them and nothing is
//! noted for them: which sort a thing is of, and where it lies, is known of each thing anyway.
//!
//! They go by an id as other collections do. It begins with a sign that no other id can have, and says after a colon
//! which part is meant: "@emails", "@emails:outlook-work:anna", "@emails:outlook-work:anna/Inbox / Harbour",
//! "@images:~/Photos/2025".

use std::fmt;

use crate::collections::{PART, bare, folder, is_folder};
use crate::model::Kind;
use crate::words::fold;

/// What an id of these begins with.
pub const SIGN: char = '@';
/// Between the names on the way to a place in a source, as readers write them.
pub const WAY: &str = " / ";
/// The source of all that lies in folders.
pub const FILES: &str = "files";
/// The source whose things can be in several places at once, with a comma between them: albums.
const ALBUMS: &str = "photos";

/// A sort of things that belong together.
#[derive(Debug, PartialEq)]
pub struct Sort {
    pub id: &'static str,
    pub name: &'static str,
    /// What people call it as well.
    also: &'static [&'static str],
    /// The sort that it is a part of. Empty: of none.
    pub part_of: &'static str,
    kinds: &'static [Kind],
    /// Of these only files with one of these endings.
    pub endings: &'static [&'static str],
}

const fn sort(id: &'static str, name: &'static str, also: &'static [&'static str], kinds: &'static [Kind]) -> Sort {
    Sort { id, name, also, part_of: "", kinds, endings: &[] }
}
const fn part(of: &'static str, s: Sort, endings: &'static [&'static str]) -> Sort {
    Sort { part_of: of, endings, ..s }
}

/// All there are, in the order in which they are offered, each part after what it is a part of.
pub const SORTS: &[Sort] = &[
    sort("emails", "Emails", &["email", "mail", "mails", "e-mails"], &[Kind::Mail]),
    sort("messages", "Messages", &["message", "chats", "chat"], &[Kind::Message]),
    sort("documents", "Documents", &["document", "docs"], &[Kind::Document, Kind::Sheet, Kind::Slides]),
    part("documents", sort("pdfs", "PDFs", &["pdf"], &[Kind::Document]), &["pdf"]),
    part("documents", sort("letters", "Word documents", &["word", "letter"], &[Kind::Document]), &["doc", "docx", "docm", "dot", "dotx", "dotm", "odt", "ott", "rtf", "pages"]),
    part("documents", sort("sheets", "Spreadsheets", &["sheet", "spreadsheet", "excel", "tables"], &[Kind::Sheet]), &[]),
    part("documents", sort("slides", "Presentations", &["slide", "presentation", "powerpoint"], &[Kind::Slides]), &[]),
    part("documents", sort("texts", "Text files", &["text", "markdown"], &[Kind::Document]), &["txt", "text", "md", "markdown", "mdx", "rst", "adoc", "org", "tex", "log"]),
    sort("images", "Images", &["image", "pictures", "picture", "photos", "photo"], &[Kind::Image]),
    sort("videos", "Videos", &["video", "films", "movies"], &[Kind::Video]),
    sort("audio", "Audio", &["sound", "music", "recordings"], &[Kind::Audio]),
    sort("notes", "Notes", &["note"], &[Kind::Note]),
    sort("calendar", "Calendar", &["events", "event", "appointments"], &[Kind::Event]),
    sort("tasks", "Tasks", &["task", "todos", "issues"], &[Kind::Task]),
    sort("contacts", "Contacts", &["contact", "people"], &[Kind::Contact]),
    sort("web", "Web pages", &["pages", "webpages"], &[Kind::Page]),
    sort("bookmarks", "Bookmarks", &["bookmark"], &[Kind::Bookmark]),
    sort("posts", "Posts", &["post"], &[Kind::Post]),
    sort("sessions", "AI sessions", &["session"], &[Kind::Session]),
    sort("code", "Code", &["source code"], &[Kind::Code]),
];

impl Sort {
    /// The one that is called so.
    pub fn called(name: &str) -> Option<&'static Sort> {
        let name = fold(name.trim());
        let is = |s: &&Sort| s.id == name || fold(s.name) == name || s.also.contains(&name.as_str());
        SORTS.iter().find(is)
    }
    /// A bit for each kind of thing in it.
    pub fn kinds(&self) -> u32 {
        self.kinds.iter().fold(0, |all, k| all | 1 << *k as u8)
    }
    pub fn parts(&self) -> impl Iterator<Item = &'static Sort> {
        let id = self.id;
        SORTS.iter().filter(move |s| s.part_of == id)
    }
    /// All that it is called, itself first: "Documents/PDFs", "pdfs", "pdf".
    pub fn names(&self) -> impl Iterator<Item = String> {
        let of = SORTS.iter().find(|s| s.id == self.part_of).map_or(String::new(), |s| format!("{}{PART}", s.name));
        std::iter::once(format!("{of}{}", self.name)).chain([self.id, self.name].into_iter().chain(self.also.iter().copied()).map(String::from))
    }
}

/// Where in a sort of things.
#[derive(Clone, Debug, PartialEq)]
pub enum At {
    All,
    /// What comes from a source, and there from a place with these names on the way to it.
    Source(String, Vec<String>),
    /// The files in a folder and below it, or the pages whose address begins so. As the index names folders.
    Folder(String),
}
/// An automatic collection, or a part of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Automatic {
    pub sort: &'static Sort,
    pub at: At,
}

/// Whether this is meant to be the id of an automatic collection.
pub fn is_automatic(id: &str) -> bool {
    id.starts_with(SIGN)
}

impl Automatic {
    pub fn all(sort: &'static Sort) -> Automatic {
        Automatic { sort, at: At::All }
    }
    pub fn of(&self, at: At) -> Automatic {
        Automatic { sort: self.sort, at }
    }
    /// The one with this id. None: there is no such sort.
    pub fn read(id: &str) -> Option<Automatic> {
        let id = id.trim().strip_prefix(SIGN)?;
        let (sort, at) = id.split_once(':').unwrap_or((id, ""));
        let sort = Sort::called(sort)?;
        let at = match at.trim() {
            "" => At::All,
            at if is_folder(at) => At::Folder(folder(at)),
            at => {
                let (source, way) = at.split_once(PART).unwrap_or((at, ""));
                At::Source(source.into(), names(way).map(String::from).collect())
            }
        };
        Some(Automatic { sort, at })
    }
    /// What it is called: a part by the last name on the way to it. `source`: what a source is called.
    pub fn name(&self, source: impl Fn(&str) -> String) -> String {
        match &self.at {
            At::All => self.sort.name.into(),
            At::Source(id, way) => way.last().map_or_else(|| source(id), |last| last_of(last).into()),
            At::Folder(path) => last_of(path).into(),
        }
    }
    /// The names on the way to it: "Emails/Outlook, anna/Inbox".
    pub fn path(&self, source: impl Fn(&str) -> String) -> String {
        let mut all = vec![self.sort.name.to_string()];
        match &self.at {
            At::All => {}
            At::Source(id, way) => {
                all.push(source(id));
                all.extend(way.iter().cloned());
            }
            At::Folder(path) => all.push(crate::collections::shown(path)),
        }
        all.join(&PART.to_string())
    }
}
impl fmt::Display for Automatic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{SIGN}{}", self.sort.id)?;
        match &self.at {
            At::All => Ok(()),
            At::Source(id, way) if way.is_empty() => write!(f, ":{id}"),
            At::Source(id, way) => write!(f, ":{id}{PART}{}", way.join(WAY)),
            At::Folder(path) => write!(f, ":{path}"),
        }
    }
}

/// The last name of a path; a name that is no path stays as it is.
fn last_of(name: &str) -> &str {
    if !is_folder(name) {
        return name;
    }
    let name = bare(name);
    name.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or(name)
}
fn names(way: &str) -> impl Iterator<Item = &str> {
    way.split(WAY).map(str::trim).filter(|n| !n.is_empty())
}

/// Where something lies in its source, with all names on the way there: mostly one place, a photo may be in several
/// albums. What is said in a chat lies in that, which is its title.
pub fn places(source: &str, kind: Kind, place: &str, title: &str) -> Vec<String> {
    if source == ALBUMS {
        return place.split(", ").map(str::trim).filter(|a| !a.is_empty()).map(String::from).collect();
    }
    let mut way: Vec<&str> = names(place).collect();
    if kind == Kind::Message && way.last() != Some(&title.trim()) {
        way.extend(names(title));
    }
    vec![way.join(WAY)]
}
/// The names that go on from a place to one below it. None: that one lies elsewhere.
pub fn below<'a>(way: &str, place: &'a str) -> Option<&'a str> {
    if way.is_empty() { Some(place) } else { place.strip_prefix(way)?.strip_prefix(WAY) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_the_sort_and_where() {
        let read = |id: &str| Automatic::read(id).map(|a| (a.sort.id, a.at.clone(), a.to_string()));
        assert_eq!(read("@emails"), Some(("emails", At::All, "@emails".into())));
        assert_eq!(read(" @Mail "), Some(("emails", At::All, "@emails".into())));
        assert_eq!(read("@emails:outlook-work:anna"), Some(("emails", At::Source("outlook-work:anna".into(), vec![]), "@emails:outlook-work:anna".into())));
        let way = vec!["Inbox".to_string(), "Harbour/Ferry".into()];
        assert_eq!(read("@emails:outlook-work:anna/Inbox / Harbour/Ferry"), Some(("emails", At::Source("outlook-work:anna".into(), way), "@emails:outlook-work:anna/Inbox / Harbour/Ferry".into())));
        assert_eq!(read("@web:https://docs.example.com/guide?x#y"), Some(("web", At::Folder("https://docs.example.com/guide/".into()), "@web:https://docs.example.com/guide/".into())));
        for wrong in ["emails", "@", "@none", "@none:slack", "tax-papers"] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
        // what is read of an id that was written is the same again
        for id in ["@images", "@messages:slack:harbour/#ferry", "@web:https://example.com/a/"] {
            assert_eq!(Automatic::read(id).map(|a| a.to_string()).as_deref(), Some(id));
        }
    }

    #[test]
    fn each_sort_has_names_of_its_own() {
        for s in SORTS {
            assert_eq!(Sort::called(s.id), Some(s));
            for name in s.names().skip(1) {
                assert_eq!(Sort::called(&name), Some(s), "{name}");
            }
            assert!(s.part_of.is_empty() || SORTS.iter().any(|o| o.id == s.part_of && o.kinds() & s.kinds() == s.kinds()), "{}", s.id);
        }
        assert_eq!(Sort::called("documents").unwrap().parts().map(|s| s.id).collect::<Vec<_>>(), ["pdfs", "letters", "sheets", "slides", "texts"]);
        assert_eq!(Sort::called("pdf").unwrap().names().next().unwrap(), "Documents/PDFs");
    }

    #[test]
    fn places_are_told_from_the_outermost_on() {
        let at = |source: &str, kind: Kind, place: &str, title: &str| places(source, kind, place, title);
        assert_eq!(at("outlook-work:anna", Kind::Mail, "Inbox / Harbour", "Lease"), ["Inbox / Harbour"]);
        assert_eq!(at("slack:harbour", Kind::Message, "Harbour", "#ferry"), ["Harbour / #ferry"]);
        assert_eq!(at("slack:harbour", Kind::Message, "#ferry", "#ferry"), ["#ferry"]);
        assert_eq!(at("photos", Kind::Image, "Lisbon, Family", "IMG_1"), ["Lisbon", "Family"]);
        assert_eq!(at("notes", Kind::Note, "", "x"), [""]);
        assert_eq!((below("", "a / b"), below("a", "a / b"), below("a", "ab / c"), below("a", "a")), (Some("a / b"), Some("b"), None, None));
        let named = |id: &str| Automatic::read(id).unwrap().name(|s| format!("<{s}>"));
        assert_eq!([named("@images"), named("@images:photos"), named("@images:photos/Lisbon"), named("@sessions:claude/~/Code/ferry")], ["Images", "<photos>", "Lisbon", "ferry"]);
        assert_eq!(Automatic::read("@emails:outlook:a/Inbox / Old").unwrap().path(|_| "Outlook".into()), "Emails/Outlook/Inbox/Old");
    }
}
