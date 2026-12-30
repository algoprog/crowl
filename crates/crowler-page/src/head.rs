//! What a page says of itself: its name, who wrote it and when, its links, and how much text is in each element.

use std::collections::HashMap;

use crowler_core::Millis;
use ego_tree::{NodeId, NodeRef, iter::Edge};
use scraper::Node;
use serde_json::Value;
use url::Url;

use crate::dom::{BLOCKS, cut, el, flat_all, heading, letters, squeeze};
use crate::main_part::{Raw, Reading, SENTENCE};
use crate::{Link, Page, address, dates, details, last_name};

#[derive(Default)]
pub(crate) struct Head<'a> {
    pub body: Option<NodeRef<'a, Node>>,
    pub social: Option<Url>,
    pub social_words: String,
    pub scripts: usize,
    pub empty_mount: bool,
    pub wants_code: bool,
    /// The longest text for visitors whose browser runs no code.
    pub without_code: String,
    pub heading: String,
    /// What it says for programs to read, in scripts and in its head, where a name may come more than once.
    pub data: Vec<Value>,
    pub meta: Vec<(String, String)>,
}

impl Reading {
    /// One way through everything: letters of each element, what the head says, all links.
    pub(crate) fn head<'a>(&mut self, root: NodeRef<'a, Node>, at: &Url, p: &mut Page, visible: &mut usize) -> Head<'a> {
        let mut h = Head::default();
        let mut meta: HashMap<String, String> = HashMap::new();
        let mut data: Vec<Value> = vec![];
        let (mut stack, mut off): (Vec<(NodeId, Raw)>, usize) = (vec![], 0);
        // letters since the last border of a block, and links we are in
        let (mut run, mut in_link) = (0, 0usize);
        let settle = |stack: &mut Vec<(NodeId, Raw)>, run: &mut u32| {
            if let Some(s) = stack.last_mut().filter(|_| *run >= SENTENCE) {
                s.1.prose += *run;
            }
            *run = 0;
        };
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
                            let l = letters(t);
                            s.1.letters += l;
                            run += if in_link == 0 { l } else { 0 };
                        }
                    }
                    Node::Element(e) => {
                        let tag = e.name();
                        if BLOCKS.contains(&tag) {
                            settle(&mut stack, &mut run);
                        }
                        in_link += (tag == "a") as usize;
                        stack.push((n.id(), Raw::default()));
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
                            "h1" if h1.len() < 3 => {
                                if h1.is_empty() {
                                    self.titled = stack.iter().map(|(id, _)| *id).collect();
                                }
                                h1.push(heading(n));
                            }
                            "h2" if h2.len() < 3 => h2.push(heading(n)),
                            "script" => match e.attr("type").unwrap_or("") {
                                t if t.trim().eq_ignore_ascii_case("application/ld+json") => data.extend(details::written(&text())),
                                _ if e.attr("src").is_some() || text().len() > 200 => h.scripts += 1,
                                _ => {}
                            },
                            "noscript" => {
                                let t = text();
                                h.wants_code |= t.to_lowercase().contains("javascript");
                                if t.len() > h.without_code.len() {
                                    h.without_code = t;
                                }
                            }
                            "meta" => {
                                if let Some(c) = e.attr("content").map(str::trim).filter(|c| !c.is_empty()) {
                                    for k in ["property", "name", "itemprop", "http-equiv"] {
                                        if let Some(k) = e.attr(k).map(str::to_lowercase) {
                                            if h.meta.len() < 300 {
                                                h.meta.push((k.clone(), c.to_string()));
                                            }
                                            meta.entry(k).or_insert_with(|| c.to_string());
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
                            "time" if times.len() < 8 => times.extend(e.attr("datetime").and_then(dates::day)),
                            "input" => p.asks_password |= e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("password")),
                            _ => {}
                        }
                        if let Some(prop) = e.attr("itemprop") {
                            let value = || e.attr("datetime").or(e.attr("content")).and_then(dates::day);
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
                        if BLOCKS.contains(&e.name()) {
                            settle(&mut stack, &mut run);
                        }
                        in_link -= (e.name() == "a") as usize;
                        if let Some((id, n)) = stack.pop() {
                            self.raw.insert(id, n);
                            if let Some(s) = stack.last_mut() {
                                s.1.letters += n.letters;
                                s.1.prose += n.prose;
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

        *visible = h.body.map_or(0, |b| self.raw(&b).letters) as usize;
        if let Some(b) = h.body {
            h.empty_mount = b.descendants().take(400).filter_map(|n| el(&n).map(|e| (n, e))).any(|(n, e)| {
                let known = e.attr("id").is_some_and(|i| matches!(i, "root" | "app" | "__next" | "__nuxt" | "___gatsby" | "react-root" | "app-root" | "application" | "svelte" | "mount" | "main-app"));
                (known || (e.name().contains('-') && n.parent().is_some_and(|p| p.id() == b.id()))) && self.raw(&n).letters < 20
            });
        }

        let robots = format!("{},{}", m(&["robots"]), m(&["crowler"])).to_lowercase();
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
        let day = |keys: &[&str]| keys.iter().filter_map(|k| meta.get(*k)).find_map(|v| dates::day(v));
        p.made = day(&["article:published_time", "datepublished", "date", "dc.date", "dc.date.issued", "dcterms.created", "citation_publication_date", "parsely-pub-date", "pubdate"]).or(ld.made).or(item_made).or(times.first().copied());
        p.changed = day(&["article:modified_time", "og:updated_time", "datemodified", "last-modified", "dcterms.modified", "revised"]).or(ld.changed).or(item_changed);
        p.title = best_title(&m(&["og:title", "twitter:title"]), &title, &h1, &h2, &p.site, at);
        p.icon = icon.1.or_else(|| at.join("/favicon.ico").ok());
        (h.heading, h.data) = (h1.into_iter().next().unwrap_or_default(), data);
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
            let day = |k: &str| v.get(k).and_then(Value::as_str).and_then(dates::day);
            out.made = out.made.or_else(|| day("datePublished"));
            out.changed = out.changed.or_else(|| day("dateModified"));
        }
        out
    }
}
