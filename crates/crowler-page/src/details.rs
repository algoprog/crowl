//! What a page says for programs to read about what it shows: a product with its price, ratings and reviews, a recipe, an
//! evening, a café with its hours. Websites write it for search engines, as JSON-LD in a script, as marks on the
//! elements of the page (microdata, RDFa), or in its head. Here it takes one plain form: things with a `type` and with
//! properties as schema.org names them, their texts as clean text, and what is said twice only once.

use std::collections::{HashMap, HashSet};

use ego_tree::{NodeId, NodeRef};
use scraper::Node;
use serde_json::{Map, Value, json};
use url::Url;

use crate::Page;
use crate::dom::{cut, el, flat_all, squeeze};
use crate::told::{self, amount, count, number};

pub(crate) type Thing = Map<String, Value>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// Each with its `type`. The one that the page is about comes first, where there is one.
    pub things: Vec<Value>,
    /// What is worth knowing of that one at a glance: `rating` (of `best`, by so many `ratings`), `price`, `starts` …
    pub facts: Thing,
}

/// The letters kept of one page, and of one text.
const MOST: usize = 120_000;
const TEXT: usize = 4_000;
/// The most of one list, of pictures in one, and how far things may lie in each other.
const LIST: usize = 100;
const PICTURES: usize = 4;
const DEEP: usize = 10;

/// What only says that there is a website around the page.
const AROUND: &[&str] = &["", "WebSite", "SearchAction", "ReadAction", "SiteNavigationElement", "WPHeader", "WPFooter", "WPSideBar", "WPAdBlock", "WebPageElement", "ImageObject", "ListItem", "ImageGallery", "Thing"];
/// Pages: they show something else.
const PAGES: &[&str] = &["WebPage", "ItemPage", "CollectionPage", "AboutPage", "ContactPage", "ProfilePage", "CheckoutPage", "SearchResultsPage", "MedicalWebPage"];
/// What stands by itself on a page though it says something of what that is about.
const LOOSE: &[&str] = &["Review", "UserReview", "CriticReview", "AggregateRating", "Offer", "AggregateOffer"];
/// Who is behind a page, and where it is: what it is about only where it bears that name.
const BEHIND: &[&str] = &["Organization", "Corporation", "NewsMediaOrganization", "OnlineStore", "OnlineBusiness", "NGO", "GovernmentOrganization", "EducationalOrganization", "Person", "Brand", "BreadcrumbList", "ItemList", "OfferCatalog", "Place", "LocalBusiness", "ProfessionalService", "Store"];
/// Texts that may stand beside what they are about.
const TEXTS: &[&str] = &["Article", "NewsArticle", "BlogPosting", "TechArticle", "Report", "Blog", "CreativeWork", "WebContent", "SocialMediaPosting", "LiveBlogPosting", "OpinionNewsArticle", "ReportageNewsArticle", "AnalysisNewsArticle", "VideoObject", "AudioObject", "HowTo", "FAQPage"];
/// What is only a part of something: told there, and not once more by itself.
const PARTS: &[&str] = &[
    "Offer", "AggregateOffer", "PriceSpecification", "UnitPriceSpecification", "AggregateRating", "Rating", "Review", "PostalAddress", "GeoCoordinates", "OpeningHoursSpecification", "Person", "Organization", "Corporation", "NewsMediaOrganization", "Brand", "Place", "VirtualLocation", "HowToStep", "HowToSection",
    "NutritionInformation", "Question", "Answer", "Comment", "QuantitativeValue", "MonetaryAmount", "PropertyValue", "MerchantReturnPolicy", "OfferShippingDetails", "ListItem", "BreadcrumbList", "ImageObject",
];
/// Properties that say nothing new, or the text of the page once more.
const LEFT_OUT: &[&str] = &[
    "potentialAction", "mainEntityOfPage", "articleBody", "speakable", "isPartOf", "primaryImageOfPage", "thumbnailUrl", "thumbnail", "inLanguage", "copyrightHolder", "copyrightYear", "copyrightNotice", "publishingPrinciples", "additionalType", "position", "bestRatingExplanation",
];
/// Those whose value is an address.
const ADDRESSES: &[&str] = &["url", "image", "logo", "photo", "sameAs", "contentUrl", "embedUrl", "downloadUrl", "installUrl", "hasMap", "menu", "hasMenu", "discussionUrl", "acquireLicensePage", "license"];
const PICTURED: &[&str] = &["image", "logo", "photo"];

// ---- out of scripts

/// JSON as people write it into pages: in a comment, with line breaks in its texts, a comma or a semicolon too many.
pub(crate) fn written(text: &str) -> Vec<Value> {
    let read = |t: &str| serde_json::Deserializer::from_str(t).into_iter::<Value>().collect::<Result<Vec<_>, _>>().ok().filter(|v| !v.is_empty());
    let mut t = text.trim();
    for sign in ["<!--", "//<![CDATA[", "/*<![CDATA[*/", "<![CDATA["] {
        t = t.strip_prefix(sign).unwrap_or(t).trim_start();
    }
    for sign in ["-->", "//]]>", "/*]]>*/", "]]>"] {
        t = t.strip_suffix(sign).unwrap_or(t).trim_end();
    }
    read(t).or_else(|| read(&mended(t))).unwrap_or_default()
}
fn mended(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    let (mut inside, mut all) = (false, t.chars());
    while let Some(c) = all.next() {
        match c {
            '"' => {
                inside = !inside;
                out.push(c);
            }
            '\\' if inside => match all.next() {
                Some(n) if "\"\\/bfnrtu".contains(n) => out.extend(['\\', n]),
                Some(n) => out.push(n),
                None => {}
            },
            c if inside && c.is_control() => out.push(' '),
            '}' | ']' if !inside => {
                let end = out.trim_end().trim_end_matches(',').len();
                out.truncate(end);
                out.push(c);
            }
            ';' if !inside => {}
            c => out.push(c),
        }
    }
    out
}

/// The things at the top of what was written, each by itself.
fn tops<'a>(v: &'a Value, out: &mut Vec<&'a Thing>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| tops(v, out)),
        Value::Object(o) => {
            if let Some(g) = o.get("@graph") {
                tops(g, out);
            }
            if o.keys().any(|k| !k.starts_with('@')) {
                out.push(o);
            }
        }
        _ => {}
    }
}

/// Makes the plain form of what is written, as long as there is room.
struct Tidy<'a> {
    base: &'a Url,
    left: usize,
    /// Things that are written in one place, and named by their id in others.
    ids: HashMap<&'a str, &'a Thing>,
    /// Those of them that are a part of another by now. What a page names itself is no part of it.
    within: HashSet<&'a str>,
    owns: bool,
}
impl<'a> Tidy<'a> {
    fn named(&mut self, v: &'a Value) {
        match v {
            Value::Array(a) => a.iter().for_each(|v| self.named(v)),
            Value::Object(o) => {
                if let Some(id) = o.get("@id").and_then(Value::as_str).filter(|_| o.keys().any(|k| !k.starts_with('@'))) {
                    let known = self.ids.entry(id).or_insert(o);
                    if known.len() < o.len() {
                        *known = o;
                    }
                }
                o.values().for_each(|v| self.named(v));
            }
            _ => {}
        }
    }
    fn value(&mut self, name: &str, v: &'a Value, way: &mut Vec<&'a str>) -> Option<Value> {
        match v {
            _ if self.left == 0 => None,
            Value::Null => None,
            Value::Bool(_) | Value::Number(_) => {
                self.left = self.left.saturating_sub(8);
                Some(v.clone())
            }
            Value::String(s) => self.text(name, s),
            Value::Array(a) => several(a.iter().take(if PICTURED.contains(&name) { PICTURES } else { LIST }).filter_map(|v| self.value(name, v, way)).collect()),
            Value::Object(o) => self.thing(name, o, way),
        }
    }
    fn thing(&mut self, name: &str, o: &'a Thing, way: &mut Vec<&'a str>) -> Option<Value> {
        if let Some(v) = ["@value", "@list", "@set"].iter().find_map(|k| o.get(*k)) {
            return self.value(name, v, way);
        }
        let id = o.get("@id").and_then(Value::as_str);
        if o.keys().all(|k| k.starts_with('@')) {
            // only named here
            let id = id?;
            return match self.ids.get(id).copied() {
                Some(o) => {
                    if self.owns && PARTS.contains(&type_of(o.get("@type"))) {
                        self.within.insert(id);
                    }
                    self.thing(name, o, way)
                }
                None => id.starts_with("http").then(|| self.text("url", id)).flatten(),
            };
        }
        if way.len() >= DEEP || id.is_some_and(|id| way.contains(&id)) {
            return None;
        }
        let kind = type_of(o.get("@type"));
        // of people, companies and pages that something names, who they are
        let brief = !way.is_empty() && (PAGES.contains(&kind) || matches!(kind, "WebSite" | "Person" | "Organization" | "Corporation" | "NewsMediaOrganization" | "Brand"));
        way.push(id.unwrap_or(""));
        let mut out = Thing::new();
        for (k, v) in o {
            if let Some(k) = property(k).filter(|k| !brief || matches!(*k, "name" | "url" | "jobTitle"))
                && let Some(v) = self.value(k, v, way)
            {
                add(&mut out, k, v);
            }
        }
        way.pop();
        finished(kind, out)
    }
    fn text(&mut self, name: &str, s: &str) -> Option<Value> {
        let t = clean(name, s, self.base)?;
        self.left = self.left.saturating_sub(t.len());
        Some(t.into())
    }
}

/// A text without the marks and the spaces in it, a word of schema.org by itself, an address as a whole one.
fn clean(name: &str, s: &str, base: &Url) -> Option<String> {
    let s = s.trim();
    let own = ["http://", "https://"].iter().find_map(|h| s.strip_prefix(h)).map(|s| s.strip_prefix("www.").unwrap_or(s)).and_then(|s| s.strip_prefix("schema.org/")).or(s.strip_prefix("schema:"));
    let t = if let Some(word) = own.filter(|w| !w.is_empty() && !w.contains(['/', ' '])) {
        word.to_string()
    } else if ADDRESSES.contains(&name) {
        // (some name what is there instead: a kind of licence, a menu)
        match base.join(s) {
            Ok(u) if matches!(u.scheme(), "http" | "https") && !s.contains(' ') => u.to_string(),
            Ok(_) => return None,
            _ => squeeze(s),
        }
    } else if s.contains(['<', '&']) {
        crate::line(s)
    } else {
        s.lines().map(squeeze).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
    };
    (!t.is_empty()).then(|| cut(&t, TEXT))
}
/// "https://schema.org/name", "schema:name" and "name" are the same one.
fn property(k: &str) -> Option<&str> {
    let k = if k.starts_with("http") { k.rsplit(['/', '#']).next()? } else { k.strip_prefix("schema:").unwrap_or(k) };
    (!k.is_empty() && !k.contains(['@', ':', ' ', '.']) && !LEFT_OUT.contains(&k)).then_some(k)
}
/// The first name of a type that says more than that it is a thing or a page.
fn type_of(v: Option<&Value>) -> &str {
    let all: Vec<&str> = match v {
        Some(Value::String(s)) => s.split_whitespace().collect(),
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    let mut all = all.into_iter().map(|t| t.rsplit(['/', '#', ':']).next().unwrap_or(t).trim()).filter(|t| !t.is_empty());
    let first = all.clone().next().unwrap_or("");
    all.find(|t| !PAGES.contains(t) && !AROUND.contains(t) && !matches!(*t, "CreativeWork" | "LocalBusiness" | "Organization" | "Place")).unwrap_or(first)
}
fn several(mut all: Vec<Value>) -> Option<Value> {
    match all.len() {
        0 | 1 => all.pop(),
        _ => Some(Value::Array(all)),
    }
}
fn add(to: &mut Thing, k: &str, v: Value) {
    match to.get_mut(k) {
        None => _ = to.insert(k.into(), v),
        Some(old) => {
            let new = if let Value::Array(a) = v { a } else { vec![v] };
            let mut all = match old.take() {
                Value::Array(a) => a,
                one => vec![one],
            };
            for v in new {
                if !all.contains(&v) && all.len() < if PICTURED.contains(&k) { PICTURES } else { LIST } {
                    all.push(v);
                }
            }
            *old = several(all).unwrap_or_default();
        }
    }
}
/// A thing with something in it. A picture is its address.
fn finished(kind: &str, mut o: Thing) -> Option<Value> {
    if kind == "ImageObject" {
        return o.remove("contentUrl").or_else(|| o.remove("url"));
    }
    if o.is_empty() {
        return None;
    }
    if !kind.is_empty() {
        o.insert("type".into(), kind.into());
    }
    Some(Value::Object(o))
}

// ---- on the elements of the page

/// Things that are marked where they stand: `itemscope` and `itemprop`, or `typeof` and `property`.
fn marked(root: NodeRef<Node>, base: &Url) -> Vec<Value> {
    const MARKS: usize = 5_000;
    /// Where another thing lies in this one, until all are known.
    const HERE: &str = "@here";
    let rdfa = root.descendants().any(|n| el(&n).is_some_and(|e| e.attr("vocab").is_some_and(|v| v.contains("schema.org")) || e.attr("typeof").is_some_and(|t| t.starts_with("schema:") || t.contains("schema.org/"))));
    let mut all: Vec<(String, Thing, bool)> = vec![];
    let mut scopes: HashMap<NodeId, usize> = HashMap::new();
    // what is said elsewhere on the page, by the id of the element where that is
    let mut elsewhere: HashMap<String, usize> = HashMap::new();
    for n in root.descendants() {
        let Some(e) = el(&n) else { continue };
        let kind = if e.attr("itemscope").is_some() { Some(e.attr("itemtype").unwrap_or("")) } else { e.attr("typeof").filter(|_| rdfa) };
        let names = e.attr("itemprop").or_else(|| e.attr("property").filter(|_| rdfa));
        if kind.is_none() && names.is_none() {
            continue;
        }
        let of = n.ancestors().find_map(|a| scopes.get(&a.id()).copied().or_else(|| el(&a)?.attr("id").and_then(|i| elsewhere.get(i).copied()))).or_else(|| e.attr("id").and_then(|i| elsewhere.get(i).copied()));
        let names: Vec<&str> = names.unwrap_or("").split_whitespace().filter_map(property).collect();
        if all.len() + scopes.len() > MARKS {
            break;
        }
        let v = if let Some(kind) = kind {
            let i = all.len();
            scopes.insert(n.id(), i);
            for id in e.attr("itemref").unwrap_or("").split_whitespace() {
                elsewhere.insert(id.into(), i);
            }
            all.push((type_of(Some(&kind.into())).to_string(), Thing::new(), of.is_some() && !names.is_empty()));
            json!({HERE: i})
        } else {
            let at = |k: &str| e.attr(k).map(String::from);
            let said = match e.name() {
                "meta" => at("content"),
                "a" | "area" | "link" => at("href").filter(|_| names.iter().any(|n| ADDRESSES.contains(n)) || e.name() == "link").or_else(|| at("content")),
                "img" | "audio" | "video" | "source" | "iframe" | "embed" => at("src").or_else(|| at("data-src")).or_else(|| at("content")),
                "time" => at("datetime").or_else(|| at("content")),
                "data" | "meter" => at("value"),
                "object" => at("data"),
                _ => at("content"),
            };
            match clean(names.first().unwrap_or(&""), &said.unwrap_or_else(|| flat_all(n)), base) {
                Some(t) => t.into(),
                None => continue,
            }
        };
        if let Some((_, to, _)) = of.and_then(|i| all.get_mut(i)) {
            names.iter().for_each(|k| add(to, k, v.clone()));
        }
    }
    // those further in are finished first: each comes after the one it lies in
    let mut done: Vec<Option<Value>> = vec![None; all.len()];
    let mut top = vec![];
    fn put(v: Value, done: &[Option<Value>]) -> Option<Value> {
        match v {
            Value::Array(a) => several(a.into_iter().filter_map(|v| put(v, done)).collect()),
            Value::Object(o) => o.get(HERE).and_then(Value::as_u64).and_then(|i| done.get(i as usize)?.clone()),
            v => Some(v),
        }
    }
    for (i, (kind, o, inner)) in all.into_iter().enumerate().rev() {
        let o = o.into_iter().filter_map(|(k, v)| Some((k, put(v, &done)?))).collect();
        done[i] = finished(&kind, o);
        if !inner {
            top.extend(done[i].clone());
        }
    }
    top.reverse();
    top
}

// ---- in the head

/// What the head says of a product, a text or a place, as one thing.
fn in_head(meta: &[(String, String)], base: &Url) -> Option<Value> {
    let get = |keys: &[&str]| keys.iter().find_map(|k| meta.iter().find(|m| m.0 == *k)).map(|m| m.1.as_str());
    let all = |keys: &[&str]| several(meta.iter().filter(|m| keys.contains(&m.0.as_str())).filter_map(|m| clean("", &m.1, base)).map(Value::from).collect());
    let mut o = Thing::new();
    let mut put = |k: &str, v: Option<Value>| if let Some(v) = v { add(&mut o, k, v) };
    let sort = get(&["og:type"]).unwrap_or("").to_lowercase();
    let price = get(&["product:sale_price:amount", "product:price:amount", "og:price:amount"]);
    let stock = get(&["product:availability", "og:availability"]).map(|s| match s.to_lowercase().replace([' ', '_', '-'], "").as_str() {
        "instock" | "in" | "available" => "InStock".to_string(),
        "oos" | "outofstock" | "soldout" => "OutOfStock".into(),
        "preorder" | "pending" => "PreOrder".into(),
        _ => s.to_string(),
    });
    if price.is_some() || stock.is_some() {
        let mut offer = json!({"type": "Offer"});
        for (k, v) in [("price", price.map(String::from)), ("priceCurrency", get(&["product:sale_price:currency", "product:price:currency", "og:price:currency"]).map(String::from)), ("availability", stock), ("itemCondition", get(&["product:condition"]).map(String::from))] {
            if let Some(v) = v {
                offer[k] = v.into();
            }
        }
        put("offers", Some(offer));
    }
    for (k, keys) in [
        ("brand", &["product:brand", "og:brand"][..]), ("sku", &["product:retailer_item_id"]), ("gtin", &["product:ean", "product:upc", "product:gtin"]), ("mpn", &["product:mfr_part_no"]), ("color", &["product:color"]), ("material", &["product:material"]), ("size", &["product:size"]),
        ("category", &["product:category"]), ("isbn", &["book:isbn", "product:isbn", "citation_isbn"]), ("author", &["book:author", "citation_author"]), ("articleSection", &["article:section"]), ("keywords", &["article:tag", "book:tag", "video:tag", "citation_keywords"]), ("director", &["video:director"]), ("actor", &["video:actor"]),
        ("isPartOf", &["citation_journal_title", "citation_conference_title"]), ("doi", &["citation_doi"]), ("arxivId", &["citation_arxiv_id"]), ("datePublished", &["citation_publication_date", "citation_date"]), ("volumeNumber", &["citation_volume"]), ("issueNumber", &["citation_issue"]), ("publisher", &["citation_publisher"]),
        ("latitude", &["place:location:latitude", "og:latitude"]), ("longitude", &["place:location:longitude", "og:longitude"]), ("address", &["og:street-address", "business:contact_data:street_address"]), ("telephone", &["og:phone_number", "business:contact_data:phone_number"]),
    ] {
        put(k, all(keys));
    }
    // "Reading time: 4 minutes", as it stands under a link that is shared
    for (l, d) in [("twitter:label1", "twitter:data1"), ("twitter:label2", "twitter:data2"), ("twitter:label3", "twitter:data3"), ("twitter:label4", "twitter:data4")] {
        if let (Some(l), Some(d)) = (get(&[l]), get(&[d])) {
            put("additionalProperty", Some(json!({"type": "PropertyValue", "name": squeeze(l), "value": squeeze(d)})));
        }
    }
    let kind = match sort.as_str() {
        _ if o.contains_key("offers") || sort.contains("product") => "Product",
        _ if get(&["citation_title"]).is_some() => "ScholarlyArticle",
        "book" | "books.book" => "Book",
        "article" => "Article",
        s if s.starts_with("video.movie") => "Movie",
        _ => "",
    };
    if o.is_empty() {
        return None;
    }
    if let Some(name) = get(&["og:title", "citation_title"]) {
        o.insert("name".into(), squeeze(name).into());
    }
    finished(kind, o)
}

// ---- all of it together

struct Top {
    thing: Thing,
    /// It names this page as the one about it; or another one.
    here: bool,
    other: bool,
}
impl Top {
    fn kind(&self) -> &str {
        self.thing.get("type").and_then(Value::as_str).unwrap_or("")
    }
    fn is(&self, some: &[&str]) -> bool {
        some.contains(&self.kind())
    }
    fn name(&self) -> String {
        plain(["name", "headline", "title"].iter().find_map(|k| self.thing.get(*k)))
    }
}
/// A name as it is compared.
fn plain(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
fn alike(a: &str, b: &str) -> bool {
    a == b || a.len().min(b.len()) >= 5 && (a.contains(b) || b.contains(a))
}
/// What is the same of two addresses of a page.
fn bare(u: &str) -> &str {
    let u = u.split(['#', '?']).next().unwrap_or(u);
    let u = u.strip_prefix("https://").or(u.strip_prefix("http://")).unwrap_or(u);
    u.strip_prefix("www.").unwrap_or(u).trim_end_matches('/')
}

/// All that a page says, once, with what it is about first.
pub(crate) fn of(root: NodeRef<Node>, data: &[Value], meta: &[(String, String)], heading: &str, base: &Url, at: &Url, p: &Page) -> Details {
    let mut t = Tidy { base, left: MOST, ids: Default::default(), within: Default::default(), owns: true };
    data.iter().for_each(|v| t.named(v));
    let mut written = vec![];
    data.iter().for_each(|v| tops(v, &mut written));
    let pages: Vec<String> = [Some(at), p.canonical.as_ref()].into_iter().flatten().map(|u| bare(u.as_str()).to_string()).collect();
    let is_here = |u: &str| base.join(u).is_ok_and(|u| pages.iter().any(|p| p == bare(u.as_str())));
    let mut all: Vec<Top> = vec![];
    let mut ids: Vec<Option<&str>> = vec![];
    for o in written {
        let kind = type_of(o.get("@type"));
        if AROUND.contains(&kind) {
            continue;
        }
        t.owns = !PAGES.contains(&kind);
        let id = o.get("@id").and_then(Value::as_str);
        let of_it = o.get("mainEntityOfPage").and_then(|m| m.as_str().or_else(|| m.get("@id").or(m.get("url")).and_then(Value::as_str)));
        let own = o.get("url").and_then(Value::as_str);
        if let Some(Value::Object(thing)) = t.thing("", o, &mut vec![]) {
            let here = [of_it, own].into_iter().flatten().any(is_here);
            all.push(Top { thing, here, other: !here && own.is_some_and(|u| !u.is_empty()) });
            ids.push(id);
        }
    }
    // what is a part of something else is not told by itself
    let mut kept = ids.iter().map(|id| !id.is_some_and(|id| t.within.contains(id)));
    all.retain(|_| kept.next().unwrap_or(true));
    let on_it = marked(root, base).into_iter().filter_map(|v| if let Value::Object(o) = v { Some(o) } else { None }).map(|thing| {
        let own = thing.get("url").and_then(Value::as_str);
        let here = own.is_some_and(is_here);
        Top { here, other: own.is_some() && !here, thing }
    });
    all.extend(on_it);
    // what a page says it is about
    let mut lifted = vec![];
    for t in all.iter_mut().filter(|t| t.is(PAGES)) {
        let about = t.thing.remove("mainEntity");
        let one = about.as_ref().is_some_and(Value::is_object);
        let about = if let Some(Value::Array(a)) = about { a } else { about.into_iter().collect() };
        lifted.extend(about.into_iter().filter_map(|v| if let Value::Object(thing) = v { Some(Top { thing, here: one, other: false }) } else { None }));
    }
    all.extend(lifted);
    all.retain(|t| !t.is(AROUND) && !(t.is(PAGES) && t.thing.keys().all(|k| ["type", "name", "headline", "url", "description", "image", "breadcrumb", "about", "author", "publisher", "keywords", "lastReviewed", "reviewedBy"].contains(&k.as_str()) || k.starts_with("date"))));

    // the same thing twice, in two of the ways
    let mut some: Vec<Top> = vec![];
    for t in all {
        let name = t.name();
        match some.iter_mut().find(|o| o.kind() == t.kind() && (o.thing == t.thing || !name.is_empty() && o.name() == name)) {
            Some(o) => {
                (o.here, o.other) = (o.here || t.here, o.other && t.other);
                for (k, v) in t.thing {
                    let more = |a: &Value, b: &Value| a.as_array().map_or(1, Vec::len) > b.as_array().map_or(1, Vec::len);
                    match o.thing.get_mut(&k) {
                        None => _ = o.thing.insert(k, v),
                        Some(old) if k == "review" && more(&v, old) => *old = v,
                        _ => {}
                    }
                }
            }
            None => some.push(t),
        }
    }

    // reviews, ratings and prices that stand by themselves belong to what they name, or to what the page is about
    let (loose, mut some): (Vec<Top>, Vec<Top>) = some.into_iter().partition(|t| t.is(LOOSE));
    let mut main = main_of(&some, p, heading, at);
    for t in loose {
        let of = t.thing.get("itemReviewed").and_then(Value::as_object).map(|o| plain(o.get("name"))).filter(|n| !n.is_empty());
        let to = match &of {
            Some(name) => some.iter().position(|s| s.name() == *name),
            None => main,
        };
        let key = match t.kind() {
            "AggregateRating" => "aggregateRating",
            "Offer" | "AggregateOffer" => "offers",
            _ => "review",
        };
        match to {
            Some(i) if key == "review" || !some[i].thing.contains_key(key) => {
                let mut v = t.thing;
                v.remove("itemReviewed");
                add(&mut some[i].thing, key, v.into());
            }
            Some(_) => {}
            None => some.push(t),
        }
    }
    if main.is_none() {
        main = main_of(&some, p, heading, at);
    }
    // and what the head says of it, where nothing else does
    if let Some(Value::Object(head)) = in_head(meta, base) {
        let kind = head.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        match main {
            Some(i) if kind.is_empty() || some[i].kind() == kind || TEXTS.contains(&kind.as_str()) || some[i].thing.contains_key("offers") => {
                for (k, v) in head {
                    some[i].thing.entry(k).or_insert(v);
                }
            }
            // a page of a shop with many things in it names no price of its own
            _ if !kind.is_empty() || head.contains_key("additionalProperty") => {
                some.push(Top { thing: head, here: true, other: false });
                if !kind.is_empty() && main.is_none_or(|i| some[i].is(TEXTS)) {
                    main = Some(some.len() - 1);
                }
            }
            _ => {}
        }
    }
    if let Some(i) = main {
        let t = some.remove(i);
        some.insert(0, t);
    }
    let facts = main.and(some.first()).map(|t| facts(&t.thing)).unwrap_or_default();
    // who is behind the page comes last
    let last = main.is_some() as usize;
    some[last..].sort_by_key(|t| t.is(BEHIND) as u8 + t.is(PAGES) as u8 * 2);
    let mut left = MOST;
    let things = some.into_iter().map(|t| Value::Object(t.thing)).take_while(|v| { let n = v.to_string().len(); let fits = n <= left; left = left.saturating_sub(n); fits }).collect();
    Details { things, facts }
}

/// Which of them the page is about. None where it lists many of a kind.
fn main_of(all: &[Top], p: &Page, heading: &str, at: &Url) -> Option<usize> {
    let names = [&p.title, heading].map(|n| plain(Some(&Value::from(n))));
    let first_page = at.path().len() <= 1;
    let worth = |t: &Top| {
        let name = t.name();
        let named = !name.is_empty() && names.iter().any(|n| !n.is_empty() && alike(n, &name));
        let place = t.is(BEHIND) || ["address", "openingHours", "openingHoursSpecification", "telephone"].iter().any(|k| t.thing.contains_key(*k)) && !["offers", "startDate", "price"].iter().any(|k| t.thing.contains_key(*k));
        if t.is(AROUND) || t.is(PAGES) || t.is(&["BreadcrumbList", "ItemList"]) || place && !named && !(first_page && !t.is(&["Person"])) || t.other && !named {
            return 0;
        }
        named as u32 * 4 + t.here as u32 * 2 + !t.is(TEXTS) as u32 * 2 + 1
    };
    let (i, best) = all.iter().map(worth).enumerate().rev().max_by_key(|x| x.1).filter(|x| x.1 > 0)?;
    // one of many alike, and nothing says that it is this one
    let many = best < 4 && all.iter().enumerate().any(|(j, t)| j != i && t.kind() == all[i].kind() && worth(t) == best);
    (!many).then_some(i)
}

pub(crate) fn is_text(kind: &str) -> bool {
    TEXTS.contains(&kind)
}

/// What is worth knowing of a thing at a glance.
pub(crate) fn facts(t: &Thing) -> Thing {
    let mut f = Thing::new();
    let each = |v: Option<&Value>| -> Vec<Thing> { v.map(|v| if let Value::Array(a) = v { a.clone() } else { vec![v.clone()] }).unwrap_or_default().into_iter().filter_map(|v| if let Value::Object(o) = v { Some(o) } else { None }).collect() };
    let text = |o: &Thing, k: &str| o.get(k).map(told::plain).filter(|s| !s.is_empty());
    let mut put = |k: &str, v: Option<Value>| if let Some(v) = v { f.insert(k.into(), v) } else { None };

    // how it is rated: by all, or by the one whose review this is
    if let Some(r) = each(t.get("aggregateRating").or(t.get("reviewRating"))).first()
        && let Some((rating, best)) = told::rating(r)
    {
        put("rating", Some(number(rating)));
        put("best", Some(number(best)));
        put("ratings", r.get("ratingCount").or(r.get("reviewCount")).and_then(count).filter(|n| *n > 0).map(Value::from));
    }

    // what it costs: the least and the most of all ways to buy it
    let mut offers = each(t.get("offers"));
    each(t.get("hasVariant")).iter().for_each(|v| offers.extend(each(v.get("offers"))));
    let inner: Vec<Thing> = offers.iter().flat_map(|o| each(o.get("offers"))).collect();
    offers.extend(inner);
    let mut prices: Vec<(f64, String)> = vec![];
    let mut was = None;
    for o in &offers {
        let money = text(o, "priceCurrency").unwrap_or_default();
        for k in ["price", "lowPrice", "highPrice"] {
            prices.extend(o.get(k).and_then(amount).map(|p| (p, money.clone())));
        }
        for s in each(o.get("priceSpecification")) {
            let money = text(&s, "priceCurrency").unwrap_or_else(|| money.clone());
            let Some(p) = s.get("price").and_then(amount) else { continue };
            match text(&s, "priceType").unwrap_or_default().as_str() {
                "ListPrice" | "StrikethroughPrice" | "SRP" | "MSRP" | "RegularPrice" => was = Some(p),
                _ if o.contains_key("price") => {}
                _ => prices.push((p, money)),
            }
        }
    }
    let shop = t.get("type").and_then(Value::as_str).is_some_and(|k| k.contains("Product") || k == "Vehicle");
    let money = prices.iter().map(|p| p.1.clone()).find(|m| !m.is_empty()).unwrap_or_default();
    prices.retain(|p| (p.1 == money || p.1.is_empty()) && (p.0 > 0.0 || !shop));
    prices.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let (Some(low), Some(high)) = (prices.first(), prices.last()) {
        put("price", Some(number(low.0)));
        put("price_to", (high.0 > low.0).then(|| number(high.0)));
        put("currency", (!money.is_empty()).then(|| money.to_uppercase().into()));
        put("was", was.filter(|w| *w > high.0).map(number));
    }
    let stocks: Vec<String> = offers.iter().filter_map(|o| text(o, "availability")).collect();
    put("stock", stocks.iter().find(|s| s.contains("InStock")).or(stocks.first()).filter(|s| s.len() < 40).map(|s| s.as_str().into()));

    // when and where, how long, and by whom
    for (k, from) in [("starts", "startDate"), ("ends", "endDate"), ("until", "validThrough")] {
        // (as the page writes them, so that programs can compare them)
        put(k, t.get(from).and_then(|d| if let Value::Array(a) = d { a.first() } else { Some(d) }).and_then(Value::as_str).filter(|d| d.len() < 40).map(Value::from));
    }
    put("status", text(t, "eventStatus").filter(|s| !s.contains("Scheduled")).map(Value::from));
    put("where", ["location", "jobLocation"].iter().find_map(|k| each(t.get(*k)).first().and_then(|p| text(p, "name").or_else(|| text(p, "address"))).or_else(|| t.get(*k)?.as_str().map(String::from))).or_else(|| t.contains_key("openingHoursSpecification").then(|| text(t, "address")).flatten()).map(|w| cut(&w, 120).into()));
    let minutes = |k: &str| t.get(k).and_then(Value::as_str).and_then(told::seconds).map(|s| (s / 60.0).round() as u64).filter(|m| *m > 0);
    put("minutes", minutes("totalTime").or_else(|| Some(minutes("prepTime")? + minutes("cookTime")?)).or_else(|| minutes("cookTime")).or_else(|| minutes("duration")).or_else(|| minutes("timeRequired")).map(Value::from));
    put("by", ["brand", "hiringOrganization", "manufacturer"].iter().find_map(|k| text(t, k)).map(|b| cut(&b, 60).into()));
    if let Some(pay) = each(t.get("baseSalary")).first() {
        put("pay", Some(told::plain(&Value::Object(pay.clone())).into()).filter(|v| v != ""));
    }
    if !f.is_empty() {
        f.insert("is".into(), t.get("type").cloned().unwrap_or_default());
    }
    f
}
