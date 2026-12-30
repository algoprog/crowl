//! Makes clean Markdown of web pages: the main text without menus, footers and notices, with its headings, lists,
//! tables and code, and beside it the page's name, dates, links and pictures.

mod address;
mod dates;
mod details;
mod dom;
mod head;
mod main_part;
mod pictures;
#[cfg(test)]
mod tests;
mod told;
mod write;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use crowler_core::Millis;
use ego_tree::NodeId;
use scraper::Html;
use url::Url;

pub use address::{decoded, site_of, tidy};
pub use dates::read as read_date;
pub use details::Details;
pub use pictures::{picture_stem, unwanted_address};
pub use told::{glance, shown as shown_details};

use dom::el;
use main_part::Reading;
use write::{Writer, Written};

#[derive(Clone, Debug, PartialEq)]
pub enum From {
    Web(Url),
    /// Written into the page itself (a data address).
    Inline(Vec<u8>),
}

/// A picture that may be worth keeping.
#[derive(Clone, Debug)]
pub struct Shown {
    pub from: From,
    pub place: String,
    pub words: String,
    /// The one a page names for sharing. It often is the same on all pages of a site.
    pub social: bool,
}

#[derive(Clone, Debug)]
pub struct Link {
    pub to: Url,
    pub words: String,
    pub nofollow: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: String,
    pub site: String,
    pub author: String,
    pub lang: String,
    pub about: String,
    pub sort: String,
    pub icon: Option<Url>,
    pub made: Option<Millis>,
    pub changed: Option<Millis>,
    pub canonical: Option<Url>,
    /// Sent on by the page itself.
    pub refresh: Option<Url>,
    pub noindex: bool,
    pub nofollow: bool,
    pub feeds: Vec<Url>,
    pub links: Vec<Link>,
    /// The headings above, and the text under them with its own as Markdown. What only its details say comes last, under
    /// `DETAILS`.
    pub parts: Vec<(String, String)>,
    pub pictures: Vec<Shown>,
    /// What it says for programs to read: prices, ratings, reviews, times and the like.
    pub details: Details,
    pub asks_password: bool,
    /// Empty until its own code has run.
    pub shell: bool,
}

/// What the part of a page is called that nobody sees on it: what it says for programs to read.
pub const DETAILS: &str = "Structured details";

impl Page {
    /// The letters one reads on it.
    pub fn text_len(&self) -> usize {
        self.parts.iter().filter(|p| p.0 != DETAILS).map(|(_, t)| t.chars().count()).sum()
    }
}

/// A page of a website: its main part.
pub fn read(html: &str, at: &Url) -> Page {
    let (mut p, without_code) = read_once(html, at);
    // some forums write the whole page a second time for visitors without code, and nothing for the others
    if without_code.len() > 1000 && p.text_len() < 400 {
        let (q, _) = read_once(&without_code, at);
        // a few words that ask for JavaScript are not the page: that comes with its own code
        let note = p.shell && q.text_len() < 600 && q.parts.iter().any(|(_, t)| t.to_lowercase().contains("javascript"));
        if !note && q.text_len() > p.text_len() * 2 {
            p.links.extend(q.links);
            (p.parts, p.pictures, p.shell) = (q.parts, if q.pictures.is_empty() { p.pictures } else { q.pictures }, false);
        }
    }
    let text: String = [&p.title].into_iter().chain(p.parts.iter().flat_map(|(h, t)| [h, t])).fold(String::new(), |all, t| all + t + "\n");
    p.parts.extend(told::words(&p.details, &text).map(|t| (DETAILS.to_string(), t)));
    p
}

/// A page saved as a file. Its title is empty where it has none of its own.
pub fn saved(html: &str, file: Option<&Path>) -> Page {
    let at = file.and_then(|f| Url::from_file_path(f).ok()).or_else(|| Url::parse("about:blank").ok());
    let Some(at) = at else { return Page::default() };
    let mut p = read(html, &at);
    if p.title == last_name(&at) {
        p.title.clear();
    }
    p
}

/// A mail or a chapter of a book: all there is to read in it, as it stands. `file` is the chapter's name in the book:
/// its pictures are named from there.
pub fn whole(html: &str, file: Option<&str>) -> Page {
    let doc = Html::parse_document(&shallow(html));
    let mut p = Page::default();
    let Ok(at) = file.map_or_else(|| Url::parse("about:blank"), |f| Url::parse("http://book.invalid/").and_then(|b| b.join(f))) else { return p };
    let mut r = Reading::new(&at);
    r.everything = true;
    let head = r.head(doc.tree.root(), &at, &mut p, &mut 0);
    if let Some(body) = head.body {
        r.count(body);
        let w = Writer::new(&r, true, None).write(body);
        (p.parts, p.pictures) = (w.parts, w.pictures);
    }
    p
}

/// One line of a page as plain words.
pub fn line(s: &str) -> String {
    if !s.contains(['<', '&']) {
        return s.into();
    }
    let f = Html::parse_fragment(s);
    dom::flat_all(f.tree.root()).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The page, and what it has for visitors whose browser runs no code.
fn read_once(html: &str, at: &Url) -> (Page, String) {
    let mut doc = Html::parse_document(&shallow(html));
    if html.contains("id=\"S:") {
        in_place(&mut doc);
    }
    let mut r = Reading::new(at);
    let mut p = Page::default();
    let root = doc.tree.root();
    let mut visible = 0usize;
    let head = r.head(root, at, &mut p, &mut visible);
    r.title = p.title.clone();
    p.details = details::of(root, &head.data, &head.meta, &head.heading, &r.base, at, &p);
    let Some(body) = head.body else { return (p, head.without_code) };
    if !matches!(p.sort.as_str(), "QAPage" | "DiscussionForumPosting") {
        r.find_comments(body);
    }
    r.count(body);
    let (main, cards) = r.main(body);
    let mut got = Writer::new(&r, cards == Some(main.id()), cards).write(main);
    let len = |g: &Written| g.parts.iter().map(|(_, t)| t.len()).sum::<usize>();
    let whole = r.stats.get(&body.id()).map_or(0, |s| s.text as usize);
    // mostly links, or hardly anything found: the whole page but for what is never content
    if len(&got) < 200 || len(&got) * 5 < whole {
        let all = Writer::new(&r, true, None).write(body);
        if len(&all) > len(&got) * 5 / 4 {
            let pictures = if got.pictures.is_empty() { all.pictures } else { got.pictures };
            got = Written { parts: all.parts, pictures };
        }
    }
    // some apps set their text on buttons
    if len(&got) < 400 && r.total as usize > 600 && r.total as usize > len(&got) * 3 {
        r.buttons = true;
        r.count(body);
        let all = Writer::new(&r, true, None).write(body);
        if len(&all) > len(&got) * 2 {
            got.parts = all.parts;
        }
    }
    p.parts = got.parts;
    // hardly any text, code that could bring more, and a sign that it does: an empty place for it, a note to
    // visitors without JavaScript, or not one whole sentence on the page
    let sentence = p.parts.iter().flat_map(|(_, t)| t.lines()).any(|l| l.chars().count() >= 60);
    p.shell = p.text_len() < 200 && head.scripts > 0 && (head.empty_mount || head.wants_code || (visible < 200 && !sentence));
    // the shared picture first, unless the page shows it itself
    let stem = |f: &From| match f {
        From::Web(u) => picture_stem(u),
        From::Inline(_) => String::new(),
    };
    let social = head.social.filter(|u| !got.pictures.iter().any(|g| stem(&g.from) == picture_stem(u))).filter(|u| !unwanted_address(u));
    p.pictures = social.map(|u| Shown { from: From::Web(u), place: String::new(), words: if head.social_words.is_empty() { p.title.clone() } else { head.social_words.clone() }, social: true }).into_iter().chain(got.pictures).collect();
    (p, head.without_code)
}

/// Tags opened in one another without end cost the parser more with each level, which is a trap for programs.
/// Real pages stay under 60 levels, and browsers stop at 512. Beyond that only the text is kept.
fn shallow(html: &str) -> Cow<'_, str> {
    const MOST: usize = 500;
    // some of these are never closed, and for others the next one of their kind does it
    const FLAT: &[&str] = &["area", "base", "br", "col", "dd", "dt", "embed", "hr", "img", "input", "li", "link", "meta", "option", "p", "param", "source", "tbody", "td", "tfoot", "th", "thead", "tr", "track", "wbr"];
    let mut out: Option<String> = None;
    let (mut deep, mut from, mut at) = (0usize, 0, 0);
    while let Some(i) = html[at..].find('<').map(|i| at + i) {
        let rest = &html[i + 1..];
        let closes = rest.starts_with('/');
        let name: String = rest[closes as usize..].chars().take(12).take_while(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
        let end = rest.find('>').map_or(html.len(), |e| i + e + 2);
        at = if name.is_empty() { i + 1 } else { end };
        // a drawing's shapes close themselves; a box that says so is opened all the same
        let shape = html[i..end].ends_with("/>") && !matches!(name.as_str(), "div" | "span" | "a" | "b" | "i" | "font" | "section" | "article" | "table" | "ul" | "ol" | "form");
        if name.is_empty() || shape || FLAT.contains(&name.as_str()) {
            continue;
        }
        if !closes && matches!(name.as_str(), "script" | "style" | "textarea" | "title") {
            // what is in them is not tags
            at = html[at..].find(&format!("</{name}")).map_or(html.len(), |e| at + e);
        }
        if deep >= MOST {
            let o = out.get_or_insert_default();
            o.push_str(&html[from..i]);
            from = end;
        }
        deep = if closes { deep.saturating_sub(1) } else { deep + 1 };
    }
    match out {
        Some(mut o) => {
            o.push_str(&html[from.min(html.len())..]);
            o.into()
        }
        None => html.into(),
    }
}

/// Parts that came late stand at the end of a page, out of sight, until its code puts them where a mark waits for them
/// (React does: `<div hidden id="S:1">` belongs where `<template id="B:1">` is).
fn in_place(doc: &mut Html) {
    let mut parts: HashMap<String, NodeId> = HashMap::new();
    let mut marks: Vec<(String, NodeId)> = vec![];
    for n in doc.tree.root().descendants() {
        let Some(id) = el(&n).and_then(|e| e.attr("id")) else { continue };
        if let Some(i) = id.strip_prefix("S:") {
            parts.insert(i.to_string(), n.id());
        } else if let Some(i) = id.strip_prefix("B:").or(id.strip_prefix("P:")) {
            marks.push((i.to_string(), n.id()));
        }
    }
    for (i, mark) in marks {
        let Some(part) = parts.get(&i).copied() else { continue };
        // a mark inside the part itself would tie a knot
        if doc.tree.get(mark).is_none_or(|m| m.ancestors().any(|a| a.id() == part)) {
            continue;
        }
        let inner: Vec<NodeId> = doc.tree.get(part).map(|p| p.children().map(|c| c.id()).collect()).unwrap_or_default();
        if let Some(mut m) = doc.tree.get_mut(mark) {
            for c in inner {
                m.insert_id_before(c);
            }
        }
    }
}

/// A text file or a page of plain text.
pub fn plain(text: &str, at: &Url) -> Page {
    let title = text.lines().map(|l| l.trim_start_matches(['#', ' ', '=']).trim()).find(|l| !l.is_empty()).filter(|l| l.chars().count() <= 120).map(String::from);
    Page { title: title.unwrap_or_else(|| last_name(at)), parts: vec![(String::new(), text.trim().to_string())], ..Default::default() }
}

/// The last part of an address, read as a name.
pub fn last_name(u: &Url) -> String {
    let last = u.path_segments().and_then(|mut s| s.rfind(|s| !s.is_empty())).map(address::decoded).unwrap_or_default();
    if last.is_empty() { u.host_str().unwrap_or("").to_string() } else { last }
}
