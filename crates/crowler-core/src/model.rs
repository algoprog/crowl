//! What Crowler keeps about each thing it finds, and what a reader hands in.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Milliseconds since 1970, in UTC.
pub type Millis = i64;

pub fn now() -> Millis {
    jiff::Timestamp::now().as_millisecond()
}

macro_rules! kinds {
    ($($name:ident = $n:literal, $id:literal, $label:literal, $group:ident;)*) => {
        /// What sort of thing an item is. It picks the tab, the icon and the words the meaning model is told.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "lowercase")]
        #[repr(u8)]
        pub enum Kind { $($name = $n),* }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$name),*];
            pub fn id(self) -> &'static str { match self { $(Kind::$name => $id),* } }
            /// In words, for people and for the meaning model.
            pub fn label(self) -> &'static str { match self { $(Kind::$name => $label),* } }
            pub fn group(self) -> Group { match self { $(Kind::$name => Group::$group),* } }
            pub fn from_u8(n: u8) -> Kind { match n { $($n => Kind::$name,)* _ => Kind::File } }
        }
    };
}

kinds! {
    File = 0, "file", "file", Files;
    Document = 1, "document", "document", Files;
    Sheet = 2, "sheet", "spreadsheet", Files;
    Slides = 3, "slides", "presentation", Files;
    Code = 4, "code", "source code", Files;
    Image = 5, "image", "picture", Pictures;
    Video = 6, "video", "video", Pictures;
    Audio = 7, "audio", "sound recording", Files;
    Page = 8, "page", "web page", Web;
    Bookmark = 9, "bookmark", "bookmark", Web;
    Mail = 10, "mail", "email", Mail;
    Message = 11, "message", "chat message", Messages;
    Note = 12, "note", "note", Notes;
    Event = 13, "event", "calendar event", Notes;
    Task = 14, "task", "task", Notes;
    Contact = 15, "contact", "contact", People;
    App = 16, "app", "app", Apps;
    Folder = 17, "folder", "folder", Files;
    Post = 18, "post", "post", Web;
    Session = 19, "session", "AI session", Sessions;
}

impl Kind {
    pub fn from_id(id: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| k.id() == id)
    }
    /// The date that says most about an item of this kind: when it was made or sent, else changed. Of files and notes the
    /// other way round.
    pub fn dated(self, created: Option<Millis>, modified: Option<Millis>) -> Option<Millis> {
        match self.group() {
            Group::Files | Group::Notes if self != Kind::Event => modified.or(created),
            _ => created.or(modified),
        }
    }
}

/// The tabs over the results.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u8)]
pub enum Group {
    Files,
    Pictures,
    Messages,
    Mail,
    Web,
    Notes,
    /// Conversations with Claude Code, Codex, Hydor and other assistants.
    Sessions,
    People,
    Apps,
}

impl Group {
    pub const ALL: [Group; 9] = [Group::Files, Group::Pictures, Group::Messages, Group::Mail, Group::Web, Group::Notes, Group::Sessions, Group::People, Group::Apps];
    pub fn id(self) -> &'static str {
        ["files", "pictures", "messages", "mail", "web", "notes", "sessions", "people", "apps"][self as usize]
    }
    pub fn from_id(id: &str) -> Option<Group> {
        Group::ALL.into_iter().find(|g| g.id() == id)
    }
}

/// Where a picture can be looked at (again: when the meaning model changes, all pictures are).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Media {
    /// A picture file.
    File(String),
    /// One page of a PDF, a DjVu or a TIFF, from 1.
    PdfPage(String, u32),
    /// What a film shows at a time, in milliseconds.
    Moment(String, u32),
    /// Kept by Crowler, by its name in the media folder: pictures of web pages and of accounts.
    Kept(String),
}

impl Media {
    /// As written in the store.
    pub fn code(&self) -> String {
        match self {
            Media::File(p) => format!("file:{p}"),
            Media::PdfPage(p, n) => format!("pdf:{n}:{p}"),
            Media::Moment(p, at) => format!("film:{at}:{p}"),
            Media::Kept(k) => format!("kept:{k}"),
        }
    }
    pub fn parse(s: &str) -> Option<Media> {
        let (how, rest) = s.split_once(':')?;
        match how {
            "file" => Some(Media::File(rest.into())),
            "pdf" => rest.split_once(':').and_then(|(n, p)| Some(Media::PdfPage(p.into(), n.parse().ok()?))),
            "film" => rest.split_once(':').and_then(|(at, p)| Some(Media::Moment(p.into(), at.parse().ok()?))),
            "kept" => Some(Media::Kept(rest.into())),
            _ => None,
        }
    }
}

/// A piece of an item: some text, or a picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text {
        text: String,
        /// Where in the item, for people: "page 3", "slide 5", a heading, a time.
        place: String,
    },
    Picture {
        media: Media,
        place: String,
        /// Words that belong to the picture: its caption, the text beside it.
        words: String,
        /// A page or a screenshot, where small print matters (looked at more finely than a photo).
        page: bool,
    },
}

impl Part {
    pub fn text(text: impl Into<String>) -> Part {
        Part::Text { text: text.into(), place: String::new() }
    }
    pub fn at(text: impl Into<String>, place: impl Into<String>) -> Part {
        Part::Text { text: text.into(), place: place.into() }
    }
}

/// An item as a reader hands it in.
#[derive(Clone, Debug, Default)]
pub struct Found {
    /// Its name in its source, the same each time it is read (a path, a message id, an address).
    pub ext: String,
    pub kind: Option<Kind>,
    pub title: String,
    /// What opens it: a path or an address.
    pub open: String,
    /// Where it is, for people: a folder, a channel, a mailbox, a site.
    pub place: String,
    /// Who made or sent it.
    pub author: String,
    /// Everyone in it, the author too: names, and addresses where there is no name.
    pub people: Vec<String>,
    pub created: Option<Millis>,
    pub modified: Option<Millis>,
    /// Changes whenever the item does (a time and a size, an ETag): while it stays the same, nothing is read again.
    pub version: String,
    pub mime: String,
    pub size: u64,
    /// How often it was opened outside Crowler, and when last (visits of a page, opens of a file).
    pub uses: u32,
    pub used: Option<Millis>,
    /// Starred, flagged, bookmarked or pinned where it comes from.
    pub starred: bool,
    /// It is to be found by its words alone, whatever the settings say.
    pub words_only: bool,
    /// The collections it is in, by id, beside those that have all of its source.
    pub collections: Vec<String>,
    pub parts: Vec<Part>,
    /// Those of its pictures (`Media::code`) that may have words in them which nobody has read yet.
    pub to_read: Vec<String>,
    /// Small facts for the preview: width, height, duration, camera, status, reactions.
    pub extra: Map<String, Value>,
    /// All that it says for programs to read, such as prices, ratings and reviews: things with a `type`. Kept beside it, and
    /// not looked through: what is to be found by it stands among its parts.
    pub details: Vec<Value>,
}

/// Whether an address leads to a page on the web. Where anyone may have written what opens an item, such as in a news
/// feed, nothing else is taken: it could name a program on this computer.
pub fn on_the_web(address: &str) -> bool {
    address.split_once("://").is_some_and(|(how, to)| ["http", "https"].iter().any(|h| how.eq_ignore_ascii_case(h)) && !to.is_empty())
}

impl Found {
    pub fn new(kind: Kind, ext: impl Into<String>, title: impl Into<String>) -> Found {
        Found { ext: ext.into(), kind: Some(kind), title: title.into(), ..Default::default() }
    }
}

/// An item as kept.
#[derive(Clone, Debug, Serialize)]
pub struct Item {
    pub id: u32,
    pub source: String,
    pub ext: String,
    pub kind: Kind,
    pub title: String,
    pub open: String,
    pub place: String,
    pub author: String,
    pub people: Vec<String>,
    pub created: Option<Millis>,
    pub modified: Option<Millis>,
    pub added: Millis,
    pub mime: String,
    pub size: u64,
    pub uses: u32,
    pub used: Option<Millis>,
    pub opens: u32,
    pub opened: Option<Millis>,
    pub starred: bool,
    pub pinned: bool,
    pub category: String,
    pub keywords: Vec<String>,
    pub summary: String,
    pub extra: Map<String, Value>,
    /// Of all its text: the same thing found in two places has the same. 0: too little text to tell.
    #[serde(skip)]
    pub hash: i64,
    /// The number of the set of collections it is in.
    #[serde(skip)]
    pub set: u16,
}

impl Item {
    /// The date that says most about it, or when it was found.
    pub fn date(&self) -> Millis {
        self.kind.dated(self.created, self.modified).unwrap_or(self.added)
    }
}

/// A passage or picture of an item, as kept.
#[derive(Clone, Debug, Serialize)]
pub struct Chunk {
    pub id: u64,
    pub item: u32,
    pub ord: u32,
    /// Text of a passage, or the words that belong to a picture.
    pub text: String,
    pub place: String,
    #[serde(skip)]
    pub media: Option<Media>,
    #[serde(skip)]
    pub page: bool,
}

pub fn hash64(parts: &[&str]) -> u64 {
    let mut h = xxhash_rust::xxh3::Xxh3::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update(&[0]);
    }
    h.digest()
}
