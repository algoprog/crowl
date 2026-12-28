//! Which part of a page is its text.
//!
//! Boxes that are menus, notices or adverts are told by what they are, by their names, and above all by whether
//! there are sentences in them. Then the main part is found as reading modes do it: paragraphs give points to what
//! holds them, links take points away, and from the best one the search goes up while there is clearly more text
//! around it (the answers of a forum, the sections of a manual). Of a page that is a list, the boxes of one kind
//! with the most in them are its main part.

use std::collections::{HashMap, HashSet};

use ego_tree::{NodeId, NodeRef, iter::Edge};
use scraper::{Node, node::Element};
use url::Url;

use crate::dom::{el, hidden, letters, name, words_of};

/// What is in an element, menus and all.
#[derive(Clone, Copy, Default)]
pub(crate) struct Raw {
    pub letters: u32,
    /// Those outside links, in runs as long as a sentence.
    pub prose: u32,
}
impl Raw {
    /// Whether a good part of it is sentences. That tells what is to be read better than the names people give to boxes:
    /// "widget" is on every paragraph of one kind of site, and on the weather in the margin of another.
    pub fn reads(self) -> bool {
        self.prose >= SENTENCE && self.prose * 3 > self.letters
    }
}
/// Letters of a sentence, without spaces.
pub(crate) const SENTENCE: u32 = 80;

/// Letters in sentences above the comments that make an article.
const SAYS_ENOUGH: u32 = 1500;

#[derive(Clone, Copy, Default)]
pub(crate) struct Stat {
    pub text: u32,
    link: u32,
    links: u32,
    /// Of the text, what is out of sight.
    hidden: u32,
}

pub(crate) struct Reading {
    pub base: Url,
    pub raw: HashMap<NodeId, Raw>,
    /// What holds the first heading of the page.
    pub titled: HashSet<NodeId>,
    /// The comments under an article that says enough by itself.
    comments: HashSet<NodeId>,
    /// The same without what is never content.
    pub stats: HashMap<NodeId, Stat>,
    pub title: String,
    /// Letters of the whole page.
    pub total: u32,
    /// Buttons are read, too.
    pub buttons: bool,
    /// A mail or a chapter of a book: all of it is text.
    pub everything: bool,
}

/// Never content, whatever else the name says.
const JUNK: &[&str] = &[
    "cookie", "cookies", "consent", "gdpr", "ccpa", "onetrust", "advert", "adverts", "advertisement", "advertising", "adsense", "adsbygoogle", "adslot", "sponsored", "sponsor", "sponsors", "newsletter", "sidenav", "breadcrumb",
    "breadcrumbs", "navbar", "navbox", "footer", "masthead", "social", "sharing", "sharedaddy", "outbrain", "taboola", "editsection", "popup", "modal", "paywall", "catlinks", "printfooter", "lightbox", "skiplink",
    "megamenu", "flyout", "signature", "gform", "gfield", "tooltip", "lineno", "linenos", "linenumber", "linenodiv",
];
/// Not content, unless the same name says it is ("related-article-body").
const DOUBTFUL: &[&str] = &["nav", "navigation", "related", "recommended", "recommendations", "promo", "promotion", "share", "subscribe", "pagination", "pager", "toolbar", "trending", "popular", "login", "bio"];
/// Not content either, unless there are sentences in it.
const UNREAD: &[&str] = &["ad", "ads", "banner", "dropdown", "jump", "menu", "noprint", "offcanvas", "sidebar", "sticky", "widget", "widgets"];
/// What opens with a click and is part of the page all the same.
const FOLDS: &[&str] = &["accordion", "accordions", "answer", "collapse", "collapsed", "collapsible", "content", "details", "expandable", "faq", "panel", "region", "tab", "tabs", "tabpanel"];
const CONTENT: &[&str] = &["article", "content", "main", "post", "entry", "body", "text", "story", "prose", "markdown", "docs", "doc", "thread", "message", "product", "recipe", "column", "blog", "page"];
/// Nothing to read in any page or mail.
const NO_TEXT: &[&str] = &["script", "style", "noscript", "template", "svg", "iframe", "object", "embed", "canvas", "input", "select", "textarea", "audio", "video", "head", "map", "progress", "meter", "datalist"];
/// Nor in these, of a website.
const NEVER: &[&str] = &["button", "dialog", "nav", "footer", "aside", "menu"];

impl Reading {
    pub fn new(base: &Url) -> Reading {
        Reading { base: base.clone(), raw: HashMap::new(), titled: HashSet::new(), comments: HashSet::new(), stats: HashMap::new(), title: String::new(), total: 0, buttons: false, everything: false }
    }

    /// Whether an element is a menu, a notice, an advert or a tool rather than something to read.
    pub(crate) fn junk(&self, n: &NodeRef<Node>) -> bool {
        let Some(e) = el(n) else { return false };
        let tag = e.name();
        if matches!(tag, "html" | "body" | "main") || tag == "button" && self.buttons {
            return false;
        }
        if self.everything {
            return NO_TEXT.contains(&tag) || hidden(e);
        }
        if self.comments.contains(&n.id()) {
            return true;
        }
        let raw = self.raw(n);
        if NO_TEXT.contains(&tag) || NEVER.contains(&tag) {
            return tag != "aside" || !raw.reads();
        }
        // answers that open with a click are hidden, too
        let folds = || e.attr("role") == Some("tabpanel") || e.attr("role") == Some("region") || words_of(e).iter().any(|w| FOLDS.contains(&w.as_str()));
        if e.attr("aria-hidden") == Some("true") && tag != "img" && !(raw.reads() && folds()) || e.attr("aria-modal") == Some("true") {
            return true;
        }
        // some pages are out of sight until their code has run
        let frame = raw.letters >= 200 && raw.letters * 2 >= self.total;
        if hidden(e) && !frame && !raw.reads() && !folds() {
            return true;
        }
        match e.attr("role") {
            Some("banner" | "button") if raw.reads() => {}
            Some("navigation" | "banner" | "contentinfo" | "complementary" | "search" | "dialog" | "alertdialog" | "menu" | "menubar" | "toolbar" | "button") => return true,
            _ => {}
        }
        if tag == "header" {
            let in_article = n.ancestors().any(|a| matches!(name(&a), "article" | "main"));
            return !in_article && !n.descendants().any(|d| matches!(name(&d), "h1"));
        }
        if tag == "sup" {
            return e.attr("class").is_some_and(|c| c.contains("reference"));
        }
        let words = words_of(e);
        let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
        if matches!(tag, "article" | "pre" | "code" | "table" | "h1" | "h2" | "h3" | "p") && !has(&["navbox", "cookie", "ads", "advertisement"]) || self.titled.contains(&n.id()) {
            return false;
        }
        if tag == "td" && e.attr("class").is_some_and(|c| c.split_whitespace().any(|c| c == "gutter")) {
            return true;
        }
        let search = raw.letters < 300 && !raw.reads() && has(&["search"]);
        // a frame around everything may have any name
        !frame && (has(JUNK) || !has(CONTENT) && (has(DOUBTFUL) || search) || has(UNREAD) && !raw.reads())
    }

    /// Comments are left out where there is an article above them. Where there is hardly any, they are what is read there.
    pub(crate) fn find_comments(&mut self, body: NodeRef<Node>) {
        let (mut under, mut found, mut inside) = (0, HashSet::new(), None);
        for edge in body.traverse() {
            match edge {
                Edge::Open(n) if inside.is_none() => {
                    let Some(e) = el(&n).filter(|e| matches!(e.name(), "div" | "section" | "ol" | "ul" | "aside" | "article" | "li")) else { continue };
                    let words = words_of(e);
                    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
                    let named = has(&["comments", "commentlist", "disqus"]) || has(&["comment"]) && has(&["list", "section", "area", "wrapper", "container", "thread", "block", "form", "respond"]);
                    if named && !self.titled.contains(&n.id()) {
                        under += self.raw(&n).prose;
                        found.insert(n.id());
                        inside = Some(n.id());
                    }
                }
                Edge::Close(n) if inside == Some(n.id()) => inside = None,
                _ => {}
            }
        }
        if !found.is_empty() && self.raw(&body).prose.saturating_sub(under) >= SAYS_ENOUGH {
            self.comments = found;
        }
    }

    /// What was found to be junk when the letters were counted.
    pub(crate) fn left_out(&self, n: &NodeRef<Node>) -> bool {
        !self.stats.contains_key(&n.id())
    }

    pub(crate) fn raw(&self, n: &NodeRef<Node>) -> Raw {
        self.raw.get(&n.id()).copied().unwrap_or_default()
    }

    /// Letters, letters in links and links of every element, without junk.
    pub(crate) fn count(&mut self, body: NodeRef<Node>) {
        self.total = self.raw(&body).letters;
        let mut stack: Vec<(NodeId, Stat, bool)> = vec![];
        let (mut off, mut in_link, mut out_of_sight) = (0usize, 0usize, 0usize);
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
                            } else if out_of_sight > 0 {
                                s.hidden += l;
                            }
                        }
                    }
                    Node::Element(e) => {
                        let junk = off > 0 || self.junk(&n);
                        off += junk as usize;
                        in_link += (e.name() == "a") as usize;
                        out_of_sight += self.unseen(e) as usize;
                        stack.push((n.id(), Stat { links: (e.name() == "a" && off == 0) as u32, ..Default::default() }, junk));
                    }
                    _ => {}
                },
                Edge::Close(n) => {
                    if let Node::Element(e) = n.value() {
                        in_link -= (e.name() == "a") as usize;
                        out_of_sight -= self.unseen(e) as usize;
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
                                up.hidden += s.hidden;
                            }
                        }
                    }
                }
            }
        }
        self.stats = out;
    }

    pub(crate) fn stat(&self, n: &NodeRef<Node>) -> Stat {
        self.stats.get(&n.id()).copied().unwrap_or_default()
    }

    /// Letters outside links, in sight.
    fn plain(&self, n: &NodeRef<Node>) -> f32 {
        let s = self.stat(n);
        s.text.saturating_sub(s.link + s.hidden) as f32
    }

    fn unseen(&self, e: &Element) -> bool {
        hidden(e) || e.attr("aria-hidden") == Some("true")
    }

    /// The element with the page's main text, and in it the boxes of one kind that make up a list, where it is one.
    pub(crate) fn main<'a>(&self, body: NodeRef<'a, Node>) -> (NodeRef<'a, Node>, Option<NodeId>) {
        let mut points: HashMap<NodeId, f32> = HashMap::new();
        for n in body.descendants() {
            if !matches!(name(&n), "p" | "pre" | "td" | "blockquote" | "li" | "dd" | "div" | "section") {
                continue;
            }
            let s = self.stat(&n);
            // of boxes, only those with text of their own
            let own = if matches!(name(&n), "div" | "section" | "td" | "li") { n.children().filter_map(|c| c.value().as_text().map(|t| letters(t))).sum() } else { s.text };
            if own < 25 || s.link * 2 > s.text || s.hidden * 2 > s.text {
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
        let Some((mut at, _)) = best.max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.id().cmp(&a.0.id()))) else { return (body, None) };
        // the other posts of a thread, the other answers: boxes like the one around it, side by side
        let mut inner = at;
        for up in at.ancestors().take(14).filter(|a| el(a).is_some()) {
            let more: f32 = up.children().filter(|c| c.id() != inner.id() && alike(c, &inner)).map(|c| self.plain(&c)).sum();
            if more > 60.0 && more > self.plain(&inner) * 0.25 {
                at = up;
            }
            inner = up;
        }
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
        // shops, fronts of papers, results: many boxes of one kind, with more in them than the text beside them
        let group = self.group(body).filter(|(_, most)| *most > self.stat(&at).text as f32 || *most > self.plain(&at));
        let cards = group.map(|(g, _)| g.id());
        if let Some((group, most)) = group
            && !group.ancestors().any(|a| a.id() == at.id())
        {
            let around: HashSet<NodeId> = at.ancestors().chain([at]).map(|a| a.id()).collect();
            at = group;
            if let Some(both) = group.ancestors().find(|a| around.contains(&a.id())).filter(|b| el(b).is_some() && (self.stat(b).text as f32) < most * 2.0) {
                at = both;
            }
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
            return (a, cards);
        }
        if let Some(m) = named("main").filter(|n| self.plain(n) >= all * 0.4 && (holds(n) || within(n))) {
            return (m, cards);
        }
        (at, cards)
    }

    /// The box with the most text in boxes of one kind side by side, each with a link, and that text.
    fn group<'a>(&self, body: NodeRef<'a, Node>) -> Option<(NodeRef<'a, Node>, f32)> {
        let mut best: Option<(NodeRef<'a, Node>, f32)> = None;
        for up in body.descendants().filter(|n| el(n).is_some()) {
            let all = self.stat(&up).text as f32;
            if all < 400.0 || best.is_some_and(|(_, most)| all <= most) {
                continue;
            }
            let of: Vec<NodeRef<Node>> = up.children().filter(|c| el(c).is_some() && self.stat(c).text >= 10).collect();
            if of.len() < 4 {
                continue;
            }
            // the kind most of them are of
            let kind = of.iter().take(12).map(|a| (a, of.iter().filter(|b| alike(a, b)).count())).max_by_key(|(_, n)| *n);
            let Some((kind, _)) = kind else { continue };
            let (mut n, mut text, mut links) = (0, 0, 0);
            for c in of.iter().filter(|c| alike(c, kind)) {
                let s = self.stat(c);
                n += 1;
                text += s.text;
                links += (s.links > 0) as u32;
            }
            // entries of a menu are short
            if n >= 4 && links * 2 >= n && text >= n * 40 && text as f32 * 2.0 > all && best.is_none_or(|(_, most)| text as f32 > most) {
                best = Some((up, text as f32));
            }
        }
        best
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
    pub(crate) fn menu(&self, n: &NodeRef<Node>) -> bool {
        let s = self.stat(n);
        s.links >= 3 && s.link * 3 > s.text * 2 && s.text - s.link < 200
    }
}

/// Two boxes of one kind: the same element with a class in common, or without any.
fn alike(a: &NodeRef<Node>, b: &NodeRef<Node>) -> bool {
    let (Some(a), Some(b)) = (el(a), el(b)) else { return false };
    let of = |e: &Element| e.attr("class").unwrap_or("").split_whitespace().map(String::from).collect::<Vec<_>>();
    let (x, y) = (of(a), of(b));
    a.name() == b.name() && (x.is_empty() && y.is_empty() || x.iter().any(|c| y.contains(c)))
}
