//! Lists of pages a site gives by itself: sitemaps and feeds.

use std::io::Read;

use anyhow::{Result, bail};
use crowler_core::Millis;
use quick_xml::Reader;
use quick_xml::events::Event;
use url::Url;

use crowler_page::read_date;

use crate::address;

/// The most a sitemap may be once unpacked, as its standard says.
const MOST: u64 = 50 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub address: String,
    pub changed: Option<Millis>,
}

#[derive(Debug, PartialEq)]
pub enum Sitemap {
    Pages(Vec<Entry>),
    /// A list of further sitemaps.
    More(Vec<Entry>),
}

pub fn sitemap(bytes: &[u8]) -> Result<Sitemap> {
    let bytes = unpacked(bytes)?;
    let text = crate::text::decode(&bytes, None);
    let head = text.trim_start();
    if !head.starts_with('<') {
        // the plain form: one address a line
        let all: Vec<Entry> = head.lines().filter(|l| l.starts_with("http")).map(|l| Entry { address: l.trim().into(), changed: None }).collect();
        if all.is_empty() {
            bail!("not a sitemap");
        }
        return Ok(Sitemap::Pages(all));
    }
    let (mut pages, mut maps) = (vec![], vec![]);
    let mut is_map = false;
    walk(&text, |path, value| {
        let n = path.len();
        if n >= 1 && (path[0] == "urlset" || path[0] == "sitemapindex") {
            is_map = true;
        }
        if n < 2 {
            return;
        }
        let list = match path[n - 2].as_str() {
            "url" => &mut pages,
            "sitemap" => &mut maps,
            _ => return,
        };
        match path[n - 1].as_str() {
            "loc" => list.push(Entry { address: value.trim().into(), changed: None }),
            // "lastmod" follows "loc" in practice; one before it would name the entry above
            "lastmod" => {
                if let Some(e) = list.last_mut() {
                    e.changed = read_date(value);
                }
            }
            _ => {}
        }
    });
    match (is_map, pages.is_empty(), maps.is_empty()) {
        (false, true, true) => bail!("not a sitemap"),
        (_, true, false) => Ok(Sitemap::More(maps)),
        _ => Ok(Sitemap::Pages(pages)),
    }
}

/// The entries of an RSS or Atom feed, newest first; none when it is not a feed.
pub fn feed(bytes: &[u8], at: &Url) -> Option<Vec<Entry>> {
    let start = &bytes[..bytes.len().min(2000)];
    if ![&b"<rss"[..], b"<feed", b"<rdf:RDF", b"<RDF"].iter().any(|t| start.windows(t.len()).any(|w| w == *t)) {
        return None;
    }
    let text = crate::text::decode(bytes, None);
    let mut all: Vec<Entry> = vec![];
    // `item` for RSS, `entry` for Atom; an empty value named "#item" opens each
    walk(&text, |path, value| {
        let n = path.len();
        if path.last().is_some_and(|l| l == "#item") {
            all.push(Entry::default());
            return;
        }
        if n < 2 || !matches!(path[n - 2].as_str(), "item" | "entry") {
            return;
        }
        let Some(e) = all.last_mut() else { return };
        match path[n - 1].as_str() {
            "link" if !value.trim().is_empty() => e.address = value.trim().into(),
            "guid" | "id" if e.address.is_empty() && value.trim().starts_with("http") => e.address = value.trim().into(),
            "pubDate" | "updated" | "published" | "date" => e.changed = read_date(value).max(e.changed),
            _ => {}
        }
    });
    for e in &mut all {
        e.address = at.join(&e.address).ok().filter(|_| !e.address.is_empty()).map(|u| address::tidy(&u).to_string()).unwrap_or_default();
    }
    all.retain(|e| !e.address.is_empty());
    all.sort_by_key(|e| std::cmp::Reverse(e.changed));
    Some(all)
}

fn unpacked(bytes: &[u8]) -> Result<Vec<u8>> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes.to_vec());
    }
    let mut out = vec![];
    flate2::read::MultiGzDecoder::new(bytes).take(MOST).read_to_end(&mut out)?;
    Ok(out)
}

/// Goes through XML and names each text with the elements it is in (without their prefixes). What is broken ends
/// the walk; what came before it counts.
fn walk(xml: &str, mut f: impl FnMut(&[String], &str)) {
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    let mut path: Vec<String> = vec![];
    let mut text = String::new();
    // "image:loc" is not "loc", but some write all of a sitemap or feed with a prefix
    let own = |n: &str| match n.split_once(':') {
        Some(("dc" | "atom" | "sm" | "rdf", local)) => local.to_string(),
        _ => n.to_string(),
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let name = own(e.name().as_ref());
                text.clear();
                if matches!(name.as_str(), "item" | "entry") {
                    path.push("#item".into());
                    f(&path, "");
                    path.pop();
                }
                path.push(name);
                href(&e, &mut path, &mut f);
            }
            Ok(Event::Empty(e)) => {
                path.push(own(e.name().as_ref()));
                href(&e, &mut path, &mut f);
                path.pop();
            }
            Ok(Event::Text(t)) => text.push_str(&t),
            Ok(Event::CData(t)) => text.push_str(&t),
            Ok(Event::GeneralRef(e)) => match e.resolve_char_ref() {
                Ok(Some(c)) => text.push(c),
                _ => text.push_str(match &e[..] {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => " ",
                }),
            },
            Ok(Event::End(_)) => {
                if !text.trim().is_empty() {
                    f(&path, &text);
                }
                text.clear();
                path.pop();
            }
            Ok(Event::Eof) | Err(_) => return,
            _ => {}
        }
        if path.len() > 64 {
            return;
        }
    }
}

/// Atom gives its links as `<link href>`; only the one to the page itself counts.
fn href(e: &quick_xml::events::BytesStart, path: &mut [String], f: &mut impl FnMut(&[String], &str)) {
    if path.last().is_none_or(|n| n != "link") {
        return;
    }
    let get = |k: &str| e.try_get_attribute(k).ok().flatten().map(|a| crate::text::entities(&a.value));
    if get("rel").is_none_or(|r| r == "alternate")
        && let Some(h) = get("href")
    {
        f(path, &h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_sitemap_plain_and_packed() {
        let xml = r#"<?xml version="1.0"?><urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:image="x">
            <url><loc>https://a.example/1?a=1&amp;b=2</loc><lastmod>2024-05-12</lastmod><image:image><image:loc>https://a.example/p.jpg</image:loc></image:image></url>
            <url><loc><![CDATA[https://a.example/2]]></loc></url></urlset>"#;
        let want = Sitemap::Pages(vec![Entry { address: "https://a.example/1?a=1&b=2".into(), changed: Some(1_715_472_000_000) }, Entry { address: "https://a.example/2".into(), changed: None }]);
        assert_eq!(sitemap(xml.as_bytes()).unwrap(), want);
        let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        z.write_all(xml.as_bytes()).unwrap();
        assert_eq!(sitemap(&z.finish().unwrap()).unwrap(), want);
        assert!(sitemap(b"<html><body>Not found</body></html>").is_err() && sitemap(b"nothing").is_err());
        assert_eq!(sitemap(b"https://a.example/1\nhttps://a.example/2\n").unwrap(), Sitemap::Pages(vec![Entry { address: "https://a.example/1".into(), changed: None }, Entry { address: "https://a.example/2".into(), changed: None }]));
    }

    #[test]
    fn a_list_of_sitemaps() {
        let xml = "<sitemapindex><sitemap><loc>https://a.example/m1.xml.gz</loc></sitemap><sitemap><loc>https://a.example/m2.xml</loc></sitemap></sitemapindex>";
        assert!(matches!(sitemap(xml.as_bytes()).unwrap(), Sitemap::More(m) if m.len() == 2 && m[0].address.ends_with("m1.xml.gz")));
    }

    #[test]
    fn feeds_newest_first() {
        let at = Url::parse("https://a.example/feed").unwrap();
        let rss = "<rss version='2.0'><channel><title>T</title><link>https://a.example/</link>
            <item><title>Old</title><link>https://a.example/old?utm_source=rss</link><pubDate>Sun, 12 May 2024 00:00:00 GMT</pubDate></item>
            <item><title>New</title><guid isPermaLink='true'>https://a.example/new</guid><pubDate>Mon, 13 May 2024 00:00:00 GMT</pubDate></item></channel></rss>";
        let got = feed(rss.as_bytes(), &at).unwrap();
        assert_eq!(got.iter().map(|e| e.address.as_str()).collect::<Vec<_>>(), ["https://a.example/new", "https://a.example/old"]);
        let atom = "<feed xmlns='http://www.w3.org/2005/Atom'><link href='https://a.example/'/><entry><link rel='edit' href='/edit/1'/><link href='/one?a=1&amp;b=2'/><updated>2024-05-12T00:00:00Z</updated></entry></feed>";
        assert_eq!(feed(atom.as_bytes(), &at).unwrap(), vec![Entry { address: "https://a.example/one?a=1&b=2".into(), changed: Some(1_715_472_000_000) }]);
        assert!(feed(b"<html><body>no</body></html>", &at).is_none());
    }
}
