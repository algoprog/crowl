//! The pictures of a page that are worth a look: not icons, trackers or adverts, and each in its best size.

use base64::Engine;
use ego_tree::NodeRef;
use scraper::{Html, Node};
use url::Url;

use crate::dom::{cut, el, flat_all, name, squeeze, words_of};
use crate::write::Writer;
use crate::{From, Shown, address};

impl Writer<'_> {
    /// Pictures that load late often have their real address only for readers without code.
    pub(crate) fn lazy(&mut self, n: NodeRef<Node>) {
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

    pub(crate) fn picture(&mut self, n: NodeRef<Node>) {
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
pub(crate) fn best_of(set: &str, width: Option<f32>) -> Option<(String, u32)> {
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
