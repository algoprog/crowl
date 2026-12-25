//! What a page says: its main text without menus, footers and notices, its headings, dates, pictures and links.
//!
//! The main part is found as reading modes do it: paragraphs give points to what holds them, links take points
//! away, and from the best one the search goes up while there is clearly more text around it (the answers of a
//! forum, the sections of a manual). A page that is mostly links is taken whole, as a list.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use crowl_core::Millis;
use ego_tree::{NodeId, NodeRef, iter::Edge};
use scraper::{Html, Node, node::Element};
use serde_json::Value;
use url::Url;

use crate::{address, dates};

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
    /// Heading and the text under it.
    pub parts: Vec<(String, String)>,
    pub pictures: Vec<Shown>,
    pub asks_password: bool,
    /// Empty until its own code has run.
    pub shell: bool,
}

impl Page {
    pub fn text_len(&self) -> usize {
        self.parts.iter().map(|(_, t)| t.chars().count()).sum()
    }
}

/// How deep elements are followed one in another. Real pages stay under 60; the rest is a trap for programs.
const DEEP: usize = 200;

pub fn read(html: &str, at: &Url) -> Page {
    let doc = Html::parse_document(html);
    let mut r = Reading { base: at.clone(), raw: HashMap::new(), stats: HashMap::new(), title: String::new(), total: 0, buttons: false };
    let mut p = Page::default();
    let root = doc.tree.root();
    let mut visible = 0usize;
    let head = r.head(root, at, &mut p, &mut visible);
    r.title = p.title.clone();
    let Some(body) = head.body else { return p };
    r.count(body);
    let main = r.main(body);
    let mut w = Writer::new(&r, false);
    w.block(main, 0);
    let mut got = w.done();
    let len = |g: &Written| g.parts.iter().map(|(_, t)| t.len()).sum::<usize>();
    let whole = r.stats.get(&body.id()).map_or(0, |s| s.text as usize);
    // mostly links, or hardly anything found: the whole page but for what is never content
    if len(&got) < 200 || len(&got) * 5 < whole {
        let mut w = Writer::new(&r, true);
        w.block(body, 0);
        let all = w.done();
        if len(&all) > len(&got) * 5 / 4 {
            let pictures = if got.pictures.is_empty() { all.pictures } else { got.pictures };
            got = Written { parts: all.parts, pictures };
        }
    }
    // some apps set their text on buttons
    if len(&got) < 400 && r.total as usize > 600 && r.total as usize > len(&got) * 3 {
        r.buttons = true;
        r.count(body);
        let mut w = Writer::new(&r, true);
        w.block(body, 0);
        let all = w.done();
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
    p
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

#[derive(Default)]
struct Head<'a> {
    body: Option<NodeRef<'a, Node>>,
    social: Option<Url>,
    social_words: String,
    scripts: usize,
    empty_mount: bool,
    wants_code: bool,
}

#[derive(Clone, Copy, Default)]
struct Stat {
    text: u32,
    link: u32,
    links: u32,
}

struct Reading {
    base: Url,
    /// Letters in each element, menus and all.
    raw: HashMap<NodeId, u32>,
    /// The same without what is never content.
    stats: HashMap<NodeId, Stat>,
    title: String,
    /// Letters of the whole page.
    total: u32,
    /// Buttons are read, too.
    buttons: bool,
}

fn el<'a>(n: &NodeRef<'a, Node>) -> Option<&'a Element> {
    n.value().as_element()
}
fn name<'a>(n: &NodeRef<'a, Node>) -> &'a str {
    el(n).map_or("", |e| e.name())
}
fn letters(s: &str) -> u32 {
    // letters of Chinese, Japanese and Korean say as much as half a word each
    s.chars().filter(|c| !c.is_whitespace()).map(|c| if ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c) { 3 } else { 1 }).sum()
}
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn cut(s: &str, most: usize) -> String {
    s.chars().take(most).collect()
}

/// Class and id as single words: "mainNav top-bar" is main, nav, top, bar.
fn words_of(e: &Element) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for s in [e.attr("class"), e.attr("id")].into_iter().flatten() {
        let mut low = false;
        out.push(String::new());
        for c in s.chars().take(400) {
            if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && low) {
                out.push(String::new());
            }
            low = c.is_ascii_lowercase();
            if c.is_ascii_alphanumeric()
                && let Some(w) = out.last_mut()
            {
                w.push(c.to_ascii_lowercase());
            }
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Never content, whatever else the name says.
const JUNK: &[&str] = &[
    "cookie", "cookies", "consent", "gdpr", "ccpa", "onetrust", "advert", "adverts", "advertisement", "advertising", "adsense", "adsbygoogle", "ads", "adslot", "sponsored", "sponsor", "sponsors", "newsletter", "sidebar", "sidenav",
    "breadcrumb", "breadcrumbs", "navbar", "navbox", "footer", "masthead", "social", "sharing", "sharedaddy", "outbrain", "taboola", "editsection", "popup", "modal", "paywall", "catlinks", "printfooter", "noprint",
    "lightbox", "skiplink", "headerlink", "offcanvas", "megamenu", "tooltip", "gutter", "lineno", "linenos", "linenumber", "linenodiv", "dropdown",
];
/// Not content, unless the same name says it is ("related-article-body").
const DOUBTFUL: &[&str] = &["nav", "navigation", "menu", "related", "recommended", "recommendations", "banner", "promo", "promotion", "share", "subscribe", "widget", "widgets", "pagination", "pager", "toolbar", "toc", "ad", "skip", "trending", "popular", "login", "search", "jump", "sticky"];
const CONTENT: &[&str] = &["article", "content", "main", "post", "entry", "body", "text", "story", "prose", "markdown", "docs", "doc", "thread", "message", "product", "recipe", "column", "blog", "page"];
const NEVER: &[&str] = &["script", "style", "noscript", "template", "svg", "iframe", "object", "embed", "canvas", "button", "input", "select", "textarea", "dialog", "nav", "footer", "aside", "menu", "audio", "video", "head", "map", "progress", "meter", "datalist"];
const BLOCKS: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "center", "dd", "details", "dialog", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main",
    "ol", "p", "pre", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul", "caption", "legend", "option",
];
/// Lines that are buttons in disguise.
const SAYS_NOTHING: &[&str] = &[
    "expand description", "share", "tweet", "print", "save", "copy", "copied!", "copy link", "advertisement", "skip to content", "skip to main content", "read more", "loading", "loading...", "loading…", "follow", "subscribe", "sign in", "log in", "menu", "close",
    "edit", "[edit]", "back to top", "show more", "see more", "next", "previous", "prev", "anzeige", "teilen", "publicité", "publicidad", "related articles", "related posts", "related", "|", "·", "•", "-", "×",
];

impl Reading {
    /// One way through everything: letters of each element, what the head says, all links.
    fn head<'a>(&mut self, root: NodeRef<'a, Node>, at: &Url, p: &mut Page, visible: &mut usize) -> Head<'a> {
        let mut h = Head::default();
        let mut meta: HashMap<String, String> = HashMap::new();
        let mut data: Vec<Value> = vec![];
        let (mut stack, mut off): (Vec<(NodeId, u32)>, usize) = (vec![], 0);
        let mut title = String::new();
        let (mut h1, mut h2): (Vec<String>, Vec<String>) = (vec![], vec![]);
        let (mut times, mut item_made, mut item_changed, mut by) = (vec![], None, None, String::new());
        let mut icon: (i32, Option<Url>) = (-1, None);
        let mut links: Vec<NodeRef<Node>> = vec![];
        for edge in root.traverse() {
            match edge {
                Edge::Open(n) => match n.value() {
                    Node::Text(t) if off == 0 => {
                        if let Some(s) = stack.last_mut() {
                            s.1 += letters(t);
                        }
                    }
                    Node::Element(e) => {
                        stack.push((n.id(), 0));
                        let tag = e.name();
                        if matches!(tag, "script" | "style" | "noscript" | "template" | "svg" | "head") {
                            off += 1;
                        }
                        let text = || n.first_child().and_then(|c| c.value().as_text().map(|t| t.to_string())).unwrap_or_default();
                        match tag {
                            "base" => {
                                if let Some(u) = e.attr("href").and_then(|b| at.join(b).ok()) {
                                    self.base = u;
                                }
                            }
                            "html" => p.lang = e.attr("lang").or(e.attr("xml:lang")).unwrap_or("").to_string(),
                            "body" => h.body = h.body.or(Some(n)),
                            "title" if title.is_empty() && off <= 1 => title = squeeze(&text()),
                            "h1" if h1.len() < 3 => h1.push(heading(n)),
                            "h2" if h2.len() < 3 => h2.push(heading(n)),
                            "script" => match e.attr("type").unwrap_or("") {
                                "application/ld+json" => data.extend(serde_json::from_str::<Value>(text().trim().trim_end_matches(';')).ok()),
                                _ if e.attr("src").is_some() || text().len() > 200 => h.scripts += 1,
                                _ => {}
                            },
                            "noscript" => h.wants_code |= text().to_lowercase().contains("javascript"),
                            "meta" => {
                                if let Some(c) = e.attr("content").map(str::trim).filter(|c| !c.is_empty()) {
                                    for k in ["property", "name", "itemprop", "http-equiv"] {
                                        if let Some(k) = e.attr(k) {
                                            meta.entry(k.to_lowercase()).or_insert_with(|| c.to_string());
                                        }
                                    }
                                }
                            }
                            "link" => {
                                let rel = e.attr("rel").unwrap_or("").to_lowercase();
                                let to = e.attr("href").and_then(|u| self.base.join(u.trim()).ok());
                                match (rel.as_str(), to) {
                                    ("canonical", Some(u)) if p.canonical.is_none() => p.canonical = Some(address::tidy(&u)),
                                    ("alternate", Some(u)) if matches!(e.attr("type"), Some("application/rss+xml" | "application/atom+xml")) => p.feeds.push(address::tidy(&u)),
                                    ("next", Some(u)) => p.links.push(Link { to: address::tidy(&u), words: "next".into(), nofollow: false }),
                                    (r, Some(u)) if r.split(' ').any(|r| r == "icon" || r == "apple-touch-icon") => {
                                        // one of a size that looks right beside a line of text on a sharp screen
                                        let size: i32 = e.attr("sizes").and_then(|s| s.split(['x', 'X']).next()).and_then(|s| s.parse().ok()).unwrap_or(if r.contains("apple") { 180 } else { 16 });
                                        let good = 1000 - (size - 64).abs().min(900);
                                        if good > icon.0 && u.scheme() != "data" {
                                            icon = (good, Some(u));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            "a" | "area" | "frame" => links.push(n),
                            "time" if times.len() < 8 => times.extend(e.attr("datetime").and_then(dates::read)),
                            "input" => p.asks_password |= e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("password")),
                            _ => {}
                        }
                        if let Some(prop) = e.attr("itemprop") {
                            let value = || e.attr("datetime").or(e.attr("content")).and_then(dates::read);
                            match prop {
                                "datePublished" => item_made = item_made.or_else(value),
                                "dateModified" => item_changed = item_changed.or_else(value),
                                _ => {}
                            }
                        }
                        if by.is_empty() && tag != "meta" && tag != "link" && (e.attr("rel") == Some("author") || e.attr("itemprop") == Some("author") || e.attr("class").is_some_and(|c| c.split(' ').any(|c| matches!(c, "byline" | "author-name" | "p-author")))) {
                            by = cut(&squeeze(&flat_all(n)), 80);
                        }
                    }
                    _ => {}
                },
                Edge::Close(n) => {
                    if let Node::Element(e) = n.value() {
                        if matches!(e.name(), "script" | "style" | "noscript" | "template" | "svg" | "head") {
                            off = off.saturating_sub(1);
                        }
                        if let Some((id, n)) = stack.pop() {
                            self.raw.insert(id, n);
                            if let Some(s) = stack.last_mut() {
                                s.1 += n;
                            }
                        }
                    }
                }
            }
        }
        let m = |keys: &[&str]| keys.iter().find_map(|k| meta.get(*k)).cloned().unwrap_or_default();
        let ld = Linked::read(&data);

        for n in links {
            let Some(e) = el(&n) else { continue };
            let Some(href) = e.attr(if e.name() == "frame" { "src" } else { "href" }).map(str::trim).filter(|h| !h.is_empty() && !h.starts_with('#')) else { continue };
            // a link that says it does more than show is not one to follow
            if e.attr("data-method").is_some_and(|m| !m.eq_ignore_ascii_case("get")) || e.attr("hx-post").is_some() || e.attr("hx-delete").is_some() {
                continue;
            }
            let Ok(to) = self.base.join(href) else { continue };
            if !matches!(to.scheme(), "http" | "https") {
                continue;
            }
            let rel = e.attr("rel").unwrap_or("").to_lowercase();
            p.links.push(Link { to: address::tidy(&to), words: cut(&squeeze(&flat_all(n)), 80), nofollow: rel.split_whitespace().any(|r| matches!(r, "nofollow" | "sponsored")) });
        }

        *visible = h.body.and_then(|b| self.raw.get(&b.id())).copied().unwrap_or(0) as usize;
        if let Some(b) = h.body {
            h.empty_mount = b.descendants().take(400).filter_map(|n| el(&n).map(|e| (n, e))).any(|(n, e)| {
                let known = e.attr("id").is_some_and(|i| matches!(i, "root" | "app" | "__next" | "__nuxt" | "___gatsby" | "react-root" | "app-root" | "application" | "svelte" | "mount" | "main-app"));
                (known || (e.name().contains('-') && n.parent().is_some_and(|p| p.id() == b.id()))) && self.raw.get(&n.id()).copied().unwrap_or(0) < 20
            });
        }

        let robots = format!("{},{}", m(&["robots"]), m(&["crowl"])).to_lowercase();
        let says = |w: &str| robots.split([',', ' ']).any(|r| r == w || r == "none");
        (p.noindex, p.nofollow) = (says("noindex"), says("nofollow"));
        p.site = cut(&squeeze(&first(&[m(&["og:site_name", "application-name"]), ld.site])), 80);
        p.about = cut(&squeeze(&first(&[m(&["description", "og:description", "twitter:description", "dc.description"]), ld.about])), 600);
        p.author = first(&[m(&["author", "dc.creator", "article:author", "parsely-author", "sailthru.author"]), ld.author, by]);
        if p.author.starts_with("http") {
            p.author.clear();
        }
        p.author = cut(squeeze(&p.author).trim_start_matches("By ").trim_start_matches("by "), 80);
        p.sort = first(&[ld.sort, m(&["og:type"])]);
        if p.lang.is_empty() {
            p.lang = m(&["content-language", "og:locale", "dc.language"]);
        }
        p.lang = p.lang.split(['-', '_', ',']).next().unwrap_or("").trim().to_lowercase();
        let day = |keys: &[&str]| keys.iter().filter_map(|k| meta.get(*k)).find_map(|v| dates::read(v));
        p.made = day(&["article:published_time", "datepublished", "date", "dc.date", "dc.date.issued", "dcterms.created", "citation_publication_date", "parsely-pub-date", "pubdate"]).or(ld.made).or(item_made).or(times.first().copied());
        p.changed = day(&["article:modified_time", "og:updated_time", "datemodified", "last-modified", "dcterms.modified", "revised"]).or(ld.changed).or(item_changed);
        p.title = best_title(&m(&["og:title", "twitter:title"]), &title, &h1, &h2, &p.site, at);
        p.icon = icon.1.or_else(|| at.join("/favicon.ico").ok());
        h.social = Some(m(&["og:image:secure_url", "og:image", "og:image:url", "twitter:image", "twitter:image:src"])).filter(|s| !s.is_empty()).or(Some(ld.picture).filter(|s| !s.is_empty())).and_then(|s| self.base.join(&s).ok()).filter(|u| matches!(u.scheme(), "http" | "https"));
        h.social_words = squeeze(&m(&["og:image:alt", "twitter:image:alt"]));
        p.refresh = meta.get("refresh").and_then(|c| {
            let (wait, to) = c.split_once([';', ','])?;
            let at = to.to_ascii_lowercase().find("url")?;
            let to = to[at + 3..].trim_start().strip_prefix('=')?.trim().trim_matches(['"', '\'']);
            (wait.trim().parse::<f32>().ok()? <= 10.0).then(|| self.base.join(to).ok()).flatten()
        });
        h
    }

    /// Whether an element is a menu, a notice, an advert or a tool rather than something to read.
    fn junk(&self, n: &NodeRef<Node>) -> bool {
        let Some(e) = el(n) else { return false };
        let tag = e.name();
        if matches!(tag, "html" | "body" | "main") {
            return false;
        }
        if tag == "button" && self.buttons {
            return false;
        }
        if NEVER.contains(&tag) {
            return true;
        }
        if e.attr("hidden").is_some() || e.attr("aria-hidden") == Some("true") && tag != "img" {
            return true;
        }
        if let Some(s) = e.attr("style") {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
            if s.contains("display:none") || s.contains("visibility:hidden") {
                return true;
            }
        }
        if matches!(e.attr("role"), Some("navigation" | "banner" | "contentinfo" | "complementary" | "search" | "dialog" | "alertdialog" | "menu" | "menubar" | "toolbar" | "button")) {
            return true;
        }
        if tag == "header" {
            let in_article = n.ancestors().any(|a| matches!(name(&a), "article" | "main"));
            return !in_article && !n.descendants().any(|d| matches!(name(&d), "h1"));
        }
        if tag == "sup" {
            return e.attr("class").is_some_and(|c| c.contains("reference"));
        }
        if matches!(tag, "article" | "pre" | "code" | "table" | "h1" | "h2" | "h3" | "p") && !words_of(e).iter().any(|w| matches!(w.as_str(), "navbox" | "cookie" | "ads" | "advertisement")) {
            return false;
        }
        let words = words_of(e);
        let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
        if !(has(JUNK) || (has(DOUBTFUL) && !has(CONTENT))) {
            return false;
        }
        // a frame around everything may be called "has-sidebar"
        let own = self.raw.get(&n.id()).copied().unwrap_or(0);
        own * 2 < self.total || own < 200
    }

    /// Letters, letters in links and links of every element, without junk.
    fn count(&mut self, body: NodeRef<Node>) {
        self.total = self.raw.get(&body.id()).copied().unwrap_or(0);
        let mut stack: Vec<(NodeId, Stat, bool)> = vec![];
        let (mut off, mut in_link) = (0usize, 0usize);
        let mut out = HashMap::with_capacity(self.raw.len());
        for edge in body.traverse() {
            match edge {
                Edge::Open(n) => match n.value() {
                    Node::Text(t) if off == 0 => {
                        if let Some((_, s, _)) = stack.last_mut() {
                            let l = letters(t);
                            s.text += l;
                            if in_link > 0 {
                                s.link += l;
                            }
                        }
                    }
                    Node::Element(e) => {
                        let junk = off > 0 || self.junk(&n);
                        off += junk as usize;
                        in_link += (e.name() == "a") as usize;
                        stack.push((n.id(), Stat { links: (e.name() == "a" && off == 0) as u32, ..Default::default() }, junk));
                    }
                    _ => {}
                },
                Edge::Close(n) => {
                    if let Node::Element(e) = n.value() {
                        in_link -= (e.name() == "a") as usize;
                        if let Some((id, s, junk)) = stack.pop() {
                            off -= junk as usize;
                            if !junk {
                                out.insert(id, s);
                            }
                            if let Some((_, up, _)) = stack.last_mut()
                                && !junk
                            {
                                up.text += s.text;
                                up.link += s.link;
                                up.links += s.links;
                            }
                        }
                    }
                }
            }
        }
        self.stats = out;
    }

    fn stat(&self, n: &NodeRef<Node>) -> Stat {
        self.stats.get(&n.id()).copied().unwrap_or_default()
    }
    fn plain(&self, n: &NodeRef<Node>) -> f32 {
        let s = self.stat(n);
        s.text.saturating_sub(s.link) as f32
    }

    fn main<'a>(&self, body: NodeRef<'a, Node>) -> NodeRef<'a, Node> {
        let mut points: HashMap<NodeId, f32> = HashMap::new();
        for n in body.descendants() {
            if !matches!(name(&n), "p" | "pre" | "td" | "blockquote" | "li" | "dd" | "div" | "section") {
                continue;
            }
            let s = self.stat(&n);
            // of boxes, only those with text of their own
            let own = if matches!(name(&n), "div" | "section" | "td" | "li") { n.children().filter_map(|c| c.value().as_text().map(|t| letters(t))).sum() } else { s.text };
            if own < 25 || s.link * 2 > s.text {
                continue;
            }
            let worth = 1.0 + (own as f32 / 80.0).min(4.0) + (own as f32 / 100.0).min(3.0);
            for (level, up) in n.ancestors().take(4).enumerate() {
                if el(&up).is_none() || matches!(name(&up), "html") {
                    break;
                }
                *points.entry(up.id()).or_insert_with(|| self.start(&up)) += worth / [1.0, 2.0, 6.0, 9.0][level];
            }
        }
        let tree = body.tree();
        let best = points.iter().filter_map(|(id, p)| tree.get(*id).map(|n| (n, p))).map(|(n, p)| {
            let s = self.stat(&n);
            (n, p * (1.0 - s.link as f32 / s.text.max(1) as f32))
        });
        let Some((mut at, _)) = best.max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.id().cmp(&a.0.id()))) else { return body };
        // up, while what is around has clearly more to read
        while let Some(up) = at.parent().filter(|u| el(u).is_some() && name(u) != "html") {
            if self.plain(&up) < self.plain(&at) * 1.2 + 40.0 && !matches!(name(&at), "tbody" | "tr" | "td" | "table") {
                // one step may add nothing and the next a lot
                let more = up.ancestors().take(3).filter(|a| el(a).is_some() && name(a) != "html").any(|a| self.plain(&a) >= self.plain(&at) * 1.3 + 80.0);
                if !more || name(&up) == "body" {
                    break;
                }
            }
            at = up;
        }
        // what the page itself calls its main part, when it holds what was found
        let (all, found) = (self.plain(&body), at.id());
        let holds = |n: &NodeRef<Node>| n.id() == found || n.descendants().any(|d| d.id() == found);
        let within = |n: &NodeRef<Node>| tree.get(found).is_some_and(|f| f.descendants().any(|d| d.id() == n.id()));
        let named = |tag: &str| -> Option<NodeRef<'a, Node>> {
            let mut all = body.descendants().filter(|n| name(n) == tag || el(n).is_some_and(|e| e.attr("role") == Some(tag)));
            let one = all.next()?;
            all.next().is_none().then_some(one)
        };
        if let Some(a) = named("article").filter(|n| self.plain(n) >= all * 0.6 && (holds(n) || within(n))) {
            return a;
        }
        if let Some(m) = named("main").filter(|n| self.plain(n) >= all * 0.4 && (holds(n) || within(n))) {
            return m;
        }
        at
    }

    fn start(&self, n: &NodeRef<Node>) -> f32 {
        let tag = match name(n) {
            "article" | "main" => 10.0,
            "div" | "section" => 3.0,
            "pre" | "td" | "blockquote" => 2.0,
            "form" | "ul" | "ol" | "dl" | "li" | "address" => -3.0,
            _ => 0.0,
        };
        let words = el(n).map(words_of).unwrap_or_default();
        tag + if words.iter().any(|w| CONTENT.contains(&w.as_str())) { 6.0 } else { 0.0 } - if words.iter().any(|w| matches!(w.as_str(), "comment" | "comments" | "meta" | "foot" | "side")) { 6.0 } else { 0.0 }
    }

    /// A box of links: a menu that does not call itself one.
    fn menu(&self, n: &NodeRef<Node>) -> bool {
        let s = self.stat(n);
        s.links >= 3 && s.link * 3 > s.text * 2 && s.text - s.link < 200
    }
}

fn first(v: &[String]) -> String {
    v.iter().find(|s| !s.trim().is_empty()).cloned().unwrap_or_default()
}

/// The page's own name without that of its site ("Install | Example Docs").
fn best_title(og: &str, title: &str, h1: &[String], h2: &[String], site: &str, at: &Url) -> String {
    let (og, title) = (squeeze(og), squeeze(title));
    let base = if og.is_empty() { &title } else { &og };
    let host = address::site_of(at);
    let label = host.split('.').next().unwrap_or("").to_lowercase();
    let is_site = |s: &str| {
        let s = s.trim().to_lowercase();
        let tight: String = s.chars().filter(|c| c.is_alphanumeric()).collect();
        s == site.to_lowercase() || s == host || (!label.is_empty() && tight == label)
    };
    let mut t = base.clone();
    for sep in [" | ", " - ", " – ", " — ", " · ", " :: ", " • ", " « ", " » "] {
        if let Some((a, b)) = t.rsplit_once(sep)
            && !a.trim().is_empty()
            && (is_site(b) || h1.iter().chain(h2).any(|h| h == a.trim()))
        {
            t = a.trim().to_string();
            break;
        }
        if let Some((a, b)) = t.split_once(sep)
            && !b.trim().is_empty()
            && is_site(a)
        {
            t = b.trim().to_string();
            break;
        }
    }
    // a title that is only the site's name says less than the heading
    if (t.is_empty() || (is_site(&t) && at.path().len() > 1))
        && let Some(h) = h1.iter().find(|h| !h.is_empty())
    {
        t = h.clone();
    }
    if t.is_empty() { last_name(at) } else { cut(&t, 300) }
}

/// What a page tells search engines about itself (JSON-LD).
#[derive(Default)]
struct Linked {
    site: String,
    about: String,
    author: String,
    sort: String,
    picture: String,
    made: Option<Millis>,
    changed: Option<Millis>,
}

impl Linked {
    fn read(data: &[Value]) -> Linked {
        let mut out = Linked::default();
        let mut all: Vec<&Value> = vec![];
        for v in data {
            match v {
                Value::Array(a) => all.extend(a),
                v => all.push(v),
            }
            if let Some(Value::Array(g)) = v.get("@graph") {
                all.extend(g);
            }
        }
        let text = |v: Option<&Value>| -> String {
            let one = |v: &Value| match v {
                Value::String(s) => s.clone(),
                Value::Object(o) => o.get("name").or(o.get("url")).and_then(Value::as_str).unwrap_or("").to_string(),
                _ => String::new(),
            };
            match v {
                Some(Value::Array(a)) => a.iter().take(4).map(one).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
                Some(v) => one(v),
                None => String::new(),
            }
        };
        const OF_PAGES: &[&str] = &["Article", "NewsArticle", "BlogPosting", "TechArticle", "ScholarlyArticle", "Report", "Product", "Recipe", "Event", "Book", "Movie", "Course", "JobPosting", "QAPage", "DiscussionForumPosting", "SoftwareApplication", "VideoObject", "HowTo", "FAQPage"];
        for v in all {
            let sort = match v.get("@type") {
                Some(Value::String(s)) => s.as_str(),
                Some(Value::Array(a)) => a.first().and_then(Value::as_str).unwrap_or(""),
                _ => "",
            };
            if sort == "WebSite" && out.site.is_empty() {
                out.site = text(v.get("name"));
            }
            if OF_PAGES.contains(&sort) && out.sort.is_empty() {
                out.sort = sort.to_string();
                out.author = text(v.get("author"));
                out.about = text(v.get("description"));
                let p = v.get("image").map(|i| if let Value::Array(a) = i { a.first().unwrap_or(i) } else { i });
                out.picture = p.and_then(|p| p.as_str().or_else(|| p.get("url").and_then(Value::as_str))).filter(|s| s.starts_with("http")).unwrap_or("").to_string();
            }
            let day = |k: &str| v.get(k).and_then(Value::as_str).and_then(dates::read);
            out.made = out.made.or_else(|| day("datePublished"));
            out.changed = out.changed.or_else(|| day("dateModified"));
        }
        out
    }
}

/// All text under an element, as it stands.
fn flat_all(n: NodeRef<Node>) -> String {
    let mut out = String::new();
    let mut off = 0usize;
    for e in n.traverse() {
        match e {
            Edge::Open(c) => match c.value() {
                Node::Text(t) if off == 0 => out.push_str(t),
                Node::Element(e) => {
                    off += matches!(e.name(), "script" | "style" | "noscript" | "svg" | "template") as usize;
                    if e.name() == "br" || BLOCKS.contains(&e.name()) {
                        out.push(' ');
                    }
                }
                _ => {}
            },
            Edge::Close(c) => {
                off -= matches!(name(&c), "script" | "style" | "noscript" | "svg" | "template") as usize;
                if BLOCKS.contains(&name(&c)) {
                    out.push(' ');
                }
            }
        }
    }
    out
}

/// A heading's words without the marks that link to it.
fn heading(n: NodeRef<Node>) -> String {
    let mut out = String::new();
    let mut off = 0usize;
    let mark = |e: &Element| matches!(e.name(), "script" | "style" | "svg" | "button" | "noscript") || e.attr("class").is_some_and(|c| ["editsection", "headerlink", "anchor-link", "hash-link"].iter().any(|k| c.contains(k)));
    for e in n.traverse() {
        match e {
            Edge::Open(c) => match c.value() {
                Node::Text(t) if off == 0 => out.push_str(t),
                Node::Element(e) => {
                    off += mark(e) as usize;
                    if e.name() == "br" {
                        out.push(' ');
                    }
                }
                _ => {}
            },
            Edge::Close(c) => off -= el(&c).is_some_and(mark) as usize,
        }
    }
    cut(squeeze(&out).trim_start_matches(['§', '#', '¶', ' ']).trim_end_matches(['¶', '#', '§', '🔗', ' ']), 200)
}

struct Written {
    parts: Vec<(String, String)>,
    pictures: Vec<Shown>,
}

/// Writes the main part as plain text, one part for each heading.
struct Writer<'r> {
    r: &'r Reading,
    /// Lists of links too.
    all: bool,
    parts: Vec<(String, String)>,
    pictures: Vec<Shown>,
    seen: HashSet<String>,
    line: String,
    /// Put before the next line: a bullet, a number.
    mark: String,
    /// Headings we are under: level, words, and whether any text named it already.
    heads: Vec<(u8, String, bool)>,
}

impl<'r> Writer<'r> {
    fn new(r: &'r Reading, all: bool) -> Self {
        Writer { r, all, parts: vec![(String::new(), String::new())], pictures: vec![], seen: HashSet::new(), line: String::new(), mark: String::new(), heads: vec![] }
    }

    fn done(mut self) -> Written {
        self.end(false);
        self.leave(0);
        let parts = self.parts.into_iter().map(|(h, t)| (h, t.trim().to_string())).filter(|(_, t)| !t.is_empty()).collect();
        Written { parts, pictures: self.pictures }
    }

    fn put(&mut self, s: &str) {
        for w in s.split_inclusive(char::is_whitespace) {
            let t = w.trim_end();
            self.line.push_str(t);
            if t.len() < w.len() && !self.line.is_empty() && !self.line.ends_with(' ') {
                self.line.push(' ');
            }
        }
    }

    /// Ends a line; `gap` leaves an empty one after it.
    fn end(&mut self, gap: bool) {
        let line = std::mem::take(&mut self.line);
        let line = line.trim();
        if !line.is_empty() {
            if !SAYS_NOTHING.contains(&line.to_lowercase().as_str()) {
                let mark = std::mem::take(&mut self.mark);
                self.push(&format!("{mark}{line}"));
            }
            self.mark.clear();
        }
        if gap
            && let Some((_, t)) = self.parts.last_mut()
            && !t.is_empty()
            && !t.ends_with("\n\n")
        {
            t.push('\n');
        }
    }

    fn push(&mut self, line: &str) {
        let place = self.place();
        let Some((h, t)) = self.parts.last_mut() else { return };
        if *h != place {
            self.parts.push((place, format!("{line}\n")));
            return;
        }
        // the same line twice in a row is a page made for two sizes of screen
        if t.trim_end().rsplit('\n').next() != Some(line) {
            t.push_str(line);
            t.push('\n');
        }
    }

    /// The heading above; with it, those further up that had no text of their own.
    fn place(&mut self) -> String {
        let mut names: Vec<&str> = vec![];
        if let Some((last, up)) = self.heads.split_last() {
            names.extend(up.iter().filter(|(_, _, used)| !used).map(|(_, h, _)| h.as_str()));
            if !last.1.is_empty() && last.1 != self.r.title {
                names.push(&last.1);
            }
        }
        names.join(" › ")
    }

    fn head(&mut self, level: u8, words: String) {
        self.end(false);
        self.leave(level);
        let is_title = words == self.r.title;
        self.heads.push((level, words, is_title));
    }

    /// Leaves the headings of this level and below.
    fn leave(&mut self, level: u8) {
        let place = self.place();
        if self.parts.last().is_some_and(|(h, t)| !t.is_empty() && *h == place) {
            // text came under them, and named them all
            self.heads.iter_mut().for_each(|h| h.2 = true);
        } else if let Some((l, words, named)) = self.heads.last().cloned()
            && l >= level
        {
            // a heading with nothing under it (a list of headlines) is a line of its own
            self.heads.pop();
            if !named && !words.is_empty() {
                self.push(&words);
                self.heads.iter_mut().for_each(|h| h.2 = true);
            }
        }
        self.heads.retain(|h| h.0 < level);
    }

    fn block(&mut self, n: NodeRef<Node>, deep: usize) {
        for c in n.children() {
            self.node(c, deep + 1);
        }
        self.end(true);
    }

    fn node(&mut self, n: NodeRef<Node>, deep: usize) {
        let e = match n.value() {
            Node::Text(t) => return self.put(t),
            Node::Element(e) => e,
            _ => return,
        };
        let tag = e.name();
        if deep > DEEP {
            return self.put(&flat_all(n));
        }
        match tag {
            "img" | "picture" => return self.picture(n),
            "noscript" => return self.lazy(n),
            "br" => return self.end(false),
            "math" => return self.put(e.attr("alttext").unwrap_or("")),
            _ => {}
        }
        if self.r.junk(&n) {
            return;
        }
        let block = BLOCKS.contains(&tag);
        if block && !self.all && !matches!(tag, "p" | "td" | "tr" | "pre" | "tbody" | "li") && self.r.menu(&n) {
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.as_bytes()[1] - b'0';
                let words = heading(n);
                n.descendants().filter(|d| name(d) == "img").for_each(|d| self.picture(d));
                if !words.is_empty() {
                    self.head(level, words);
                }
            }
            "pre" => {
                self.end(true);
                let code = self.code(n);
                let code = code.trim_matches('\n').trim_end();
                if !code.trim().is_empty() {
                    self.push(code);
                }
                self.end(true);
            }
            "table" if self.is_data(n) => {
                self.end(true);
                self.table(n);
                self.end(true);
            }
            "li" => {
                self.end(false);
                let nth = n.parent().filter(|p| name(p) == "ol").map(|_| n.prev_siblings().filter(|s| name(s) == "li").count() + 1);
                let inside = n.ancestors().filter(|a| matches!(name(a), "ul" | "ol")).count().saturating_sub(1).min(4);
                self.mark = format!("{}{}", "  ".repeat(inside), nth.map_or("• ".into(), |i| format!("{i}. ")));
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                self.end(false);
                self.mark.clear();
            }
            _ if block => {
                let gap = matches!(tag, "p" | "ul" | "ol" | "dl" | "table" | "blockquote" | "section" | "article") && !n.ancestors().any(|a| name(&a) == "li");
                self.end(gap);
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                self.end(gap);
            }
            _ => {
                // small marks set beside a word without a space between them
                let mark = matches!(tag, "span" | "a" | "label") && words_of(e).iter().any(|w| matches!(w.as_str(), "badge" | "tag" | "stab" | "label" | "pill" | "chip"));
                if mark {
                    self.put(" ");
                }
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                if mark {
                    self.put(" ");
                }
            }
        }
    }

    /// Code as it is written, line by line, without line numbers.
    fn code(&self, n: NodeRef<Node>) -> String {
        let mut out = String::new();
        let mut off = 0usize;
        let skip = |c: &NodeRef<Node>| el(c).is_some_and(|e| matches!(e.name(), "button" | "script" | "style" | "svg") || words_of(e).iter().any(|w| matches!(w.as_str(), "gutter" | "lineno" | "linenos" | "linenumber" | "copy")));
        for e in n.traverse() {
            match e {
                Edge::Open(c) => match c.value() {
                    Node::Text(t) if off == 0 => out.push_str(t),
                    Node::Element(e) => {
                        off += skip(&c) as usize;
                        if off == 0 && (e.name() == "br" || (matches!(e.name(), "div" | "tr" | "li" | "p") && !out.is_empty() && !out.ends_with('\n'))) {
                            out.push('\n');
                        }
                    }
                    _ => {}
                },
                Edge::Close(c) => off -= skip(&c) as usize,
            }
        }
        out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
    }

    /// A table of facts rather than one used to place things.
    fn is_data(&self, n: NodeRef<Node>) -> bool {
        if el(&n).and_then(|e| e.attr("role")).is_some_and(|r| r == "presentation" || r == "none") {
            return false;
        }
        let (mut rows, mut full, mut named) = (0, 0, false);
        for d in n.descendants().skip(1) {
            match name(&d) {
                "table" => return false,
                "tr" => {
                    rows += 1;
                    full += (d.children().filter(|c| matches!(name(c), "td" | "th") && self.r.raw.get(&c.id()).is_some_and(|n| *n > 0)).count() >= 2) as usize;
                }
                "th" => named = true,
                "td" if self.r.raw.get(&d.id()).copied().unwrap_or(0) > 600 => return false,
                _ => {}
            }
        }
        // one that only places things has mostly empty cells
        full >= 1 && (named || full * 2 > rows) && (named || rows > 1)
    }

    fn table(&mut self, n: NodeRef<Node>) {
        let rows: Vec<NodeRef<Node>> = n.descendants().filter(|d| matches!(name(d), "tr" | "caption")).collect();
        for tr in rows {
            tr.descendants().filter(|d| name(d) == "img").for_each(|d| self.picture(d));
            if name(&tr) == "caption" {
                self.put(&flat_all(tr));
                self.end(false);
                continue;
            }
            let cells: Vec<String> = tr.children().filter(|c| matches!(name(c), "td" | "th")).map(|c| self.cell(c)).collect();
            if cells.iter().any(|c| !c.is_empty()) {
                self.push(cells.join(" | ").trim_end());
            }
        }
    }

    fn cell(&self, n: NodeRef<Node>) -> String {
        let mut out = String::new();
        let mut off = 0usize;
        for e in n.traverse() {
            match e {
                Edge::Open(c) => match c.value() {
                    Node::Text(t) if off == 0 => out.push_str(t),
                    Node::Element(e) => {
                        off += self.r.junk(&c) as usize;
                        if e.name() == "br" || BLOCKS.contains(&e.name()) {
                            out.push(' ');
                        }
                    }
                    _ => {}
                },
                Edge::Close(c) => off -= (el(&c).is_some() && self.r.junk(&c)) as usize,
            }
        }
        squeeze(&out)
    }

    /// Pictures that load late often have their real address only for readers without code.
    fn lazy(&mut self, n: NodeRef<Node>) {
        let html: String = n.children().filter_map(|c| c.value().as_text().map(|t| t.to_string())).collect();
        if html.contains("<img") && html.len() < 20_000 {
            let f = Html::parse_fragment(&html);
            let before = self.pictures.len();
            for d in f.tree.root().descendants().filter(|d| name(d) == "img") {
                self.picture(d);
            }
            for p in &mut self.pictures[before..] {
                if p.words.is_empty() {
                    p.words = caption(&n);
                }
            }
        }
    }

    fn picture(&mut self, n: NodeRef<Node>) {
        let img = if name(&n) == "img" { Some(n) } else { n.descendants().find(|d| name(d) == "img") };
        let Some((img, e)) = img.and_then(|i| el(&i).map(|e| (i, e))) else { return };
        // formulas drawn as pictures are read, not looked at
        let words = words_of(e);
        if words.iter().any(|w| matches!(w.as_str(), "math" | "mwe" | "latex" | "tex" | "katex")) {
            return self.put(e.attr("alt").unwrap_or(""));
        }
        let size = |k: &str| e.attr(k).and_then(|s| s.trim().trim_end_matches("px").parse::<f32>().ok());
        let (w, h) = (size("width"), size("height"));
        if small(w, h) || unwanted_name(&words) || e.attr("role") == Some("presentation") && w.is_none_or(|w| w < 300.0) {
            return;
        }
        // an advert: one of the sizes they are sold in, leading elsewhere
        let to = img.ancestors().take(4).find(|a| name(a) == "a").and_then(|a| el(&a)).and_then(|a| a.attr("href")).and_then(|h| self.r.base.join(h).ok());
        if let (Some(w), Some(h), Some(to)) = (w, h, &to)
            && AD_SIZES.contains(&(w as u32, h as u32))
            && address::site_of(to) != address::site_of(&self.r.base)
        {
            return;
        }
        let sources = img.parent().filter(|p| name(p) == "picture").into_iter().flat_map(|p| p.children()).filter_map(|c| el(&c).filter(|e| e.name() == "source")).filter(|e| !e.attr("type").is_some_and(|t| t.contains("avif") || t.contains("svg") || t.contains("jxl")));
        let sets = sources.flat_map(|s| [s.attr("srcset"), s.attr("data-srcset")]).chain([e.attr("srcset"), e.attr("data-srcset"), e.attr("data-lazy-srcset")]).flatten();
        let best = sets.filter_map(|s| best_of(s, w)).filter_map(|(a, w)| self.r.base.join(&a).ok().map(|u| (u, w))).filter(|(u, _)| u.scheme() != "data").max_by_key(|(_, w)| if *w <= WIDE { *w as i64 } else { WIDE as i64 - *w as i64 });
        let lazy = ["data-src", "data-original", "data-lazy-src", "data-lazy", "data-url", "data-full-src", "data-hi-res-src"].iter().find_map(|k| e.attr(k)).filter(|s| !s.trim().is_empty());
        let from = match (best, lazy, e.attr("src")) {
            (Some((u, _)), ..) => From::Web(u),
            (_, Some(s), _) | (_, None, Some(s)) => match s.trim().strip_prefix("data:") {
                Some(d) => match inline(d) {
                    Some(b) => From::Inline(b),
                    None => return,
                },
                None => match self.r.base.join(s.trim()) {
                    Ok(u) => From::Web(u),
                    Err(_) => return,
                },
            },
            _ => return,
        };
        if let From::Web(u) = &from
            && (!matches!(u.scheme(), "http" | "https") || unwanted_address(u) || !self.seen.insert(picture_stem(u)))
        {
            return;
        }
        let place = self.place();
        let mut words: Vec<String> = vec![];
        for s in [squeeze(e.attr("alt").unwrap_or("")), caption(&img), squeeze(e.attr("title").unwrap_or("")), place.clone()] {
            if !s.is_empty() && !words.iter().any(|w| w.contains(&s)) {
                words.push(cut(&s, 400));
            }
        }
        self.pictures.push(Shown { from, place, words: words.join("\n"), social: false });
    }
}

const WIDE: u32 = 1600;
const AD_SIZES: &[(u32, u32)] = &[(728, 90), (300, 250), (336, 280), (160, 600), (300, 600), (970, 90), (970, 250), (468, 60), (320, 50), (320, 100), (300, 50), (250, 250), (120, 600)];

fn small(w: Option<f32>, h: Option<f32>) -> bool {
    match (w, h) {
        (Some(w), Some(h)) => w < 150.0 || h < 120.0 || w * h < 35_000.0,
        (Some(x), None) | (None, Some(x)) => x < 100.0,
        _ => false,
    }
}

fn unwanted_name(words: &[String]) -> bool {
    words.iter().any(|w| matches!(w.as_str(), "icon" | "icons" | "logo" | "sprite" | "avatar" | "emoji" | "badge" | "pixel" | "spacer" | "tracking" | "gravatar" | "spinner" | "loader" | "ad" | "ads" | "advert" | "favicon" | "userpic" | "flag"))
}

/// Told by its name alone that a picture is an icon, a tracker, an advert or of a form that is not read.
pub fn unwanted_address(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("");
    if ["doubleclick.net", "googlesyndication.com", "google-analytics.com", "adservice.google.com", "amazon-adsystem.com", "taboola.com", "outbrain.com", "criteo.com", "scorecardresearch.com", "facebook.com", "gravatar.com", "shields.io", "badgen.net", "adnxs.com", "quantserve.com"].iter().any(|h| host == *h || host.strip_suffix(h).is_some_and(|r| r.ends_with('.'))) {
        return true;
    }
    let path = u.path().to_ascii_lowercase();
    if [".svg", ".ico", ".avif", ".svgz"].iter().any(|e| path.ends_with(e)) {
        return true;
    }
    let file = path.rsplit('/').next().unwrap_or("");
    let words: Vec<String> = file.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    unwanted_name(&words) || words.iter().any(|w| matches!(w.as_str(), "blank" | "transparent" | "placeholder" | "1x1" | "clear" | "loading"))
}

/// The name of a picture without its size ("tiles-300x200.jpg", "/320px-tiles.jpg", "?w=300"), so that one picture in two sizes is kept once.
pub fn picture_stem(u: &Url) -> String {
    let path = u.path();
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let file = file.split_once("px-").filter(|(n, _)| n.bytes().all(|b| b.is_ascii_digit())).map_or(file, |(_, f)| f);
    let (stem, end) = file.rsplit_once('.').unwrap_or((file, ""));
    let stem = match stem.rsplit_once('-') {
        Some((s, size)) if size == "scaled" || size.split_once('x').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())) => s,
        _ => stem,
    };
    // where the picture itself is a parameter, that is its name
    let named = u.query_pairs().find(|(k, _)| matches!(k.as_ref(), "url" | "src" | "image" | "id" | "file" | "img")).map(|(_, v)| v.into_owned()).unwrap_or_default();
    format!("{}{dir}/{stem}.{end}?{named}", u.host_str().unwrap_or(""))
}

/// The best of a srcset: the widest up to 1600, else the narrowest above.
fn best_of(set: &str, width: Option<f32>) -> Option<(String, u32)> {
    let mut all: Vec<(String, u32)> = vec![];
    // addresses may have commas of their own; what parts candidates is a comma with white space after it, or one after a size
    let mut words = set.split_whitespace().peekable();
    while let Some(w) = words.next() {
        let bare = w.trim_start_matches(',');
        if bare.is_empty() {
            continue;
        }
        let (a, ended) = (bare.trim_end_matches(','), bare.ends_with(','));
        let size = if ended { None } else { words.next_if(|n| n.trim_end_matches(',').strip_suffix(['w', 'x', 'h']).is_some_and(|n| n.parse::<f32>().is_ok())) };
        let size = size.map(|s| s.trim_end_matches(','));
        let n = match size {
            Some(s) if s.ends_with('w') => s.trim_end_matches('w').parse::<f32>().unwrap_or(0.0),
            Some(s) => s.trim_end_matches(['x', 'h']).parse::<f32>().unwrap_or(1.0) * width.unwrap_or(600.0),
            None => width.unwrap_or(600.0),
        };
        all.push((a.to_string(), n as u32));
    }
    all.into_iter().max_by_key(|(_, w)| if *w <= WIDE { *w as i64 } else { WIDE as i64 - *w as i64 })
}

/// A picture written into the page. Small ones stand in for others that load later.
fn inline(data: &str) -> Option<Vec<u8>> {
    let (head, body) = data.split_once(',')?;
    if !head.starts_with("image/") || head.contains("svg") || !head.contains("base64") || body.len() < 3000 || body.len() > 20 << 20 {
        return None;
    }
    let clean: String = body.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD.decode(clean).ok()
}

/// The words under a picture.
fn caption(img: &NodeRef<Node>) -> String {
    for (i, a) in img.ancestors().take(6).enumerate() {
        if name(&a) == "figure" {
            return a.descendants().find(|d| name(d) == "figcaption").map(|c| cut(&squeeze(&flat_all(c)), 400)).unwrap_or_default();
        }
        let has = el(&a).is_some_and(|e| words_of(e).iter().any(|w| matches!(w.as_str(), "caption" | "thumb" | "thumbinner")));
        if i < 4 && has {
            let c = a.descendants().find(|d| d.id() != a.id() && el(d).is_some_and(|e| e.attr("class").is_some_and(|c| c.contains("caption"))));
            if let Some(c) = c {
                return cut(&squeeze(&flat_all(c)), 400);
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(html: &str, at: &str) -> Page {
        read(html, &Url::parse(at).unwrap())
    }
    fn all(p: &Page) -> String {
        p.parts.iter().map(|(h, t)| format!("[{h}]\n{t}")).collect::<Vec<_>>().join("\n")
    }
    fn addresses(p: &Page) -> Vec<String> {
        p.pictures.iter().map(|p| match &p.from { From::Web(u) => u.path().to_string(), From::Inline(b) => format!("{} bytes", b.len()) }).collect()
    }

    #[test]
    fn an_article() {
        let p = open(include_str!("../tests/pages/article.html"), "https://tram.example/tiles?x=1");
        assert_eq!((p.title.as_str(), p.site.as_str(), p.author.as_str(), p.lang.as_str(), p.sort.as_str()), ("How Lisbon keeps its tiles", "The Tram Post", "Ines Made-Up", "en", "NewsArticle"));
        assert_eq!((p.made, p.changed), (dates::read("2024-05-12T08:00:00Z"), dates::read("2024-05-14T09:30:00Z")));
        let t = all(&p);
        for s in ["nobody makes any more", "[A colour nobody can buy]\nThe blue is the hard part", "never see", "• A small wall takes two weeks.\n• A church front", "first tiles fall"] {
            assert!(t.contains(s), "{s} is missing in\n{t}");
        }
        for s in ["cookies", "Sports", "discount", "Tweet", "custard", "weather tomorrow", "All rights reserved", "color:red"] {
            assert!(!t.contains(s), "{s} is in\n{t}");
        }
        assert_eq!(p.canonical.unwrap().as_str(), "https://tram.example/tiles");
        assert_eq!((p.icon.unwrap().path(), p.feeds[0].path()), ("/fav32.png", "/feed.xml"));
        assert!(p.links.iter().any(|l| l.to.path() == "/sports") && p.links.iter().any(|l| l.to.path() == "/a2"));
        assert_eq!(p.pictures.len(), 2, "{:?}", p.pictures);
        assert!(p.pictures[0].social && !p.pictures[1].social);
        assert!(matches!(&p.pictures[1].from, From::Web(u) if u.path() == "/img/yard-1600.webp"), "{:?}", p.pictures[1]);
        assert_eq!(p.pictures[1].words, "Tiles drying in the sun\nThe yard on a dry day in spring.");
        assert!(!p.shell && !p.noindex);
    }

    #[test]
    fn a_manual_with_code_and_tables() {
        let p = open(include_str!("../tests/pages/docs.html"), "https://docs.example/pipes.html");
        let t = all(&p);
        assert_eq!(p.title, "Pipes");
        assert!(t.contains("def flow(tank):\n    for drop in tank:\n        yield drop * 2"), "{t}");
        assert!(t.contains("[Making one › In Python]"), "{t}");
        assert!(t.contains("[Options]\nWhat can be set\nName | Default | Meaning\nwidth | 12 | In millimetres\nslope | 0.5 | Downhill, in per cent"), "{t}");
        assert!(t.contains("1. Measure twice.\n2. Cut once.\n  • With a saw."), "{t}");
        assert!(t.contains("leak") && t.contains("pipe()") && !t.contains("Valves") && !t.contains("generator") && !t.contains("¶") && !t.contains("Copy") && !t.contains("1\n2\n3"), "{t}");
    }

    #[test]
    fn a_thread_with_all_its_answers() {
        let p = open(include_str!("../tests/pages/forum.html"), "https://rail.example/t/28");
        let t = all(&p);
        assert!(["stands still for five minutes", "comes up the hill", "man with a flag", "old_rails"].iter().all(|s| t.contains(s)), "{t}");
        assert!(!t.contains("Powered") && !t.contains("Rules") && !t.contains("Next"), "{t}");
        assert_eq!(p.title, "Tram 28 stops for no reason?");
        assert!(p.pictures.is_empty(), "{:?}", p.pictures);
    }

    #[test]
    fn a_product() {
        let p = open(include_str!("../tests/pages/product.html"), "https://shop.example/kannen/azul");
        let t = all(&p);
        assert!(["39,90 €", "Handbemalte Kanne", "Inhalt | 1,2 Liter", "Höhe | 16 cm"].iter().all(|s| t.contains(s)), "{t}");
        assert!(!t.contains("Teller Azul") && !t.contains("Impressum") && !t.contains("Warenkorb"), "{t}");
        assert_eq!((p.title.as_str(), p.sort.as_str(), p.lang.as_str()), ("Teekanne „Azul“, 1,2 l", "Product", "de"));
        // the shared picture is the same one, larger
        assert_eq!(addresses(&p), ["/p/azul-600x600.jpg"]);
        assert_eq!(p.pictures[0].words, "Teekanne mit blauem Muster");
    }

    #[test]
    fn short_foreign_and_list_pages() {
        let p = open(include_str!("../tests/pages/short.html"), "https://a.example/");
        assert_eq!((p.title.as_str(), all(&p).as_str(), p.shell), ("Closed", "[]\nWe are back on Monday.", false));
        let p = open(include_str!("../tests/pages/greek.html"), "https://a.example/limani");
        let t = all(&p);
        assert!(t.contains("έφερναν σιτάρι") && t.contains("[Οι αποθήκες]\nΟι τοίχοι") && !t.contains("δικαιώματα") && !t.contains("Αρχική"), "{t}");
        let p = open(include_str!("../tests/pages/links.html"), "https://a.example/links");
        assert!(all(&p).contains("• Seeds that need the cold\n• What earthworms do for soil"), "{}", all(&p));
        assert_eq!(p.links.len(), 5);
    }

    #[test]
    fn empty_frames_are_told_from_short_pages() {
        let shell = |b: &str| open(&format!("<html><head><title>App</title><script src=/a.js></script></head><body>{b}</body></html>"), "https://a.example/").shell;
        assert!(shell("<div id=root></div>") && shell("<noscript>You need to enable JavaScript to run this app.</noscript><div id=app><p>Loading</p></div>") && shell("<app-main></app-main>"));
        assert!(!shell(&format!("<p>{}</p>", "Words that are really there. ".repeat(20))));
        assert!(!open("<html><title>x</title><body><p>Short, and that is all.</p></body></html>", "https://a.example/").shell);
        // a short page with a counter in it
        // an app that puts its text on buttons
        let list: String = ["pet", "store", "user", "order"].iter().map(|s| format!("<div><button><span>/{s}</span> <span>{}</span></button></div>", format!("What can be done with a {s}, and how to ask for it. ").repeat(5))).collect();
        assert!(all(&open(&format!("<body><p>An interface.</p>{list}</body>"), "https://a.example/")).contains("/order What can be done with a order"));
        assert!(!shell("<h1>Example</h1><p>This address is for use in examples, and there is nothing more to say about it than that.</p>"));
    }

    #[test]
    fn what_a_page_asks_for() {
        let p = open("<head><meta name=robots content='noindex, NOFOLLOW'><meta http-equiv=refresh content='0; url=/new'><base href='https://a.example/sub/'></head><body><a href=x rel='nofollow ugc'>x</a><a href=y>y</a><a data-method=delete href=z>z</a>", "https://a.example/");
        assert!(p.noindex && p.nofollow && p.refresh.unwrap().path() == "/new");
        assert_eq!(p.links.iter().map(|l| (l.to.path(), l.nofollow)).collect::<Vec<_>>(), [("/sub/x", true), ("/sub/y", false)]);
    }

    #[test]
    fn the_best_of_several_sizes() {
        let b = |s: &str| best_of(s, None).unwrap();
        assert_eq!(b("a.jpg 400w, b.jpg 1200w, c.jpg 2400w"), ("b.jpg".into(), 1200));
        assert_eq!(b("a.jpg 1800w,b.jpg 2400w").0, "a.jpg");
        assert_eq!(b("a.jpg 1x, b.jpg 2x"), ("b.jpg".into(), 1200));
        assert_eq!(b("/i/w_400,h_300/a.jpg 400w, /i/w_800,h_600/a.jpg 800w").0, "/i/w_800,h_600/a.jpg");
        let stem = |s: &str| picture_stem(&Url::parse(s).unwrap());
        assert_eq!(stem("https://a.example/i/t-300x200.jpg?w=3"), stem("https://a.example/i/t.jpg"));
        assert_ne!(stem("https://a.example/i?url=1.jpg"), stem("https://a.example/i?url=2.jpg"));
    }

    #[test]
    fn tables_that_place_things_are_not_tables() {
        let row = |t: &str| format!("<tr><td></td><td></td><td>{t} said that the tram was late again, and that nobody had told them why it was.</td></tr>");
        let t = all(&open(&format!("<body><table>{}{}{}</table>", row("Ana"), row("Rui"), row("Eva")), "https://a.example/"));
        assert!(t.contains("Ana said") && t.contains("Eva said") && !t.contains('|'), "{t}");
        let t = all(&open("<body><table><tr><td>Line 28</td><td>every 9 minutes</td></tr><tr><td>Line 12</td><td>every 15 minutes</td></tr></table>", "https://a.example/"));
        assert!(t.contains("Line 28 | every 9 minutes\nLine 12 | every 15"), "{t}");
    }

    #[test]
    fn a_page_nested_without_end_is_survived() {
        let deep = format!("<body>{}<p>The end of it all, which is a long way down.</p>", "<div>".repeat(50_000));
        assert!(open(&deep, "https://a.example/").parts.len() <= 1);
    }
}
