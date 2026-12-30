//! The crawler against a small website on this computer. Nothing here leaves it.

mod server;

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crowler_core::config::Site;
use crowler_core::source::{Sink, Tray};
use crowler_core::{Found, Kind, Media, Part, now};
use serde_json::json;
use tempfile::TempDir;
use url::Url;

use self::server::{Page, Server};
use crate::state::{Stand, State};
use crate::*;

struct Bench {
    s: Server,
    dir: TempDir,
    c: Crawler,
    tray: Tray,
}

fn quick() -> Tools {
    let ms = Duration::from_millis;
    Tools { limits: Limits { whole: ms(400), quiet: ms(300), again: ms(10), pause: ms(50), patience: ms(1500), ..Default::default() }, ..Default::default() }
}

impl Bench {
    fn new() -> Bench {
        Bench::with(quick())
    }
    fn with(tools: Tools) -> Bench {
        let (s, dir) = (Server::new(), TempDir::new().unwrap());
        Bench { c: Crawler::new(dir.path(), tools).unwrap(), s, dir, tray: Tray::new() }
    }
    fn site(&self) -> Site {
        Site { id: "t".into(), name: "Test".into(), start: vec![self.s.url("/")], pause_ms: 0, screenshots: false, ..Default::default() }
    }
    fn read(&mut self, site: &Site, force: bool) -> Report {
        (self.tray.same, self.tray.gone, self.tray.warnings) = Default::default();
        self.c.crawl(site, &mut self.tray, force).unwrap()
    }
    /// The paths of all kept pages.
    fn kept(&self) -> Vec<String> {
        let mut v: Vec<String> = self.tray.items.keys().map(|k| k.strip_prefix(&self.s.url("")).unwrap_or(k).to_string()).collect();
        v.sort();
        v
    }
    fn item(&self, path: &str) -> &Found {
        &self.tray.items[&self.s.url(path)]
    }
    fn state(&self) -> State {
        State::open(&self.dir.path().join("t.sqlite")).unwrap()
    }
    fn asked(&self) -> Vec<String> {
        self.s.log().into_iter().map(|a| a.path).filter(|p| p != "/robots.txt" && p != "/sitemap.xml").collect()
    }
}

fn page(title: &str, body: &str) -> String {
    format!("<html><head><title>{title}</title></head><body><nav><a href='/'>Home</a></nav><main><h1>{title}</h1>{body}</main></body></html>")
}
/// Enough words to be a page of its own.
fn words(about: &str) -> String {
    format!("<p>{}</p>", format!("All there is to say about {about}, said slowly and with care. ").repeat(6))
}
/// A number in letters: texts that differ only in numbers count as the same.
fn spelled(n: usize) -> String {
    format!("{n:04}").bytes().map(|b| ["ka", "lo", "mi", "ne", "pu", "ra", "so", "te", "vi", "zu"][(b - b'0') as usize]).collect()
}
fn numbered(p: &str) -> Option<Page> {
    let n: usize = p.strip_prefix("/p")?.parse().ok()?;
    Some(Page::html(&page(&spelled(n), &words(&spelled(n)))))
}
fn links(to: &[&str]) -> String {
    to.iter().map(|t| format!("<p>Something about <a href='{t}'>this</a> and why it matters to those who read it.</p>")).collect()
}
fn photo(seed: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![];
    image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * seed % 251) as u8, (y * 3 % 251) as u8, ((x + y) * seed % 199) as u8])).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

#[test]
fn follows_links_within_the_site_its_patterns_and_depth() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &links(&["/a", "/b?utm_source=x", "/b#part", "https://elsewhere.example/x", "/skip/1", "/file.zip", "mailto:a@b.example"])));
    b.s.html("/a", &page("A", &(words("a") + &links(&["/deep"]))));
    b.s.html("/b", &page("B", &words("b")));
    b.s.html("/deep", &page("Deep", &(words("deep") + &links(&["/deeper"]))));
    b.s.html("/deeper", &page("Deeper", &words("deeper")));
    b.s.html("/skip/1", &page("Skip", &words("skip")));
    let site = Site { depth: 2, skip: vec!["/skip/*".into()], ..b.site() };
    let r = b.read(&site, false);
    assert_eq!(b.kept(), ["/", "/a", "/b", "/deep"]);
    assert_eq!((r.new, r.failed, r.read, r.stopped), (4, 0, 4, false));
    assert_eq!(b.s.times("/b"), 1);
    let f = b.item("/a");
    assert_eq!((f.kind, f.title.as_str(), f.place.as_str(), f.open.as_str(), f.mime.as_str()), (Some(Kind::Page), "A", "Test", b.s.url("/a").as_str(), "text/html"));
    assert!(b.s.log().iter().all(|a| a.head["user-agent"] == "Crowler/0.1 (personal search)" && !a.head.contains_key("cookie") && !a.head.contains_key("referer")));

    // only a part of it, told by a pattern
    let part = Site { keep: vec![format!("{}/a*", b.s.url(""))], depth: 4, ..b.site() };
    let r = b.read(&part, false);
    assert_eq!((b.kept(), r.gone), (vec!["/".to_string(), "/a".into()], 2));
    // and back
    b.read(&site, false);
    assert_eq!(b.kept(), ["/", "/a", "/b", "/deep"]);
    // switched off
    let off = Site { on: false, ..site };
    assert_eq!((b.read(&off, true), b.c.due(&off)), (Report::default(), None));
}

#[test]
fn keeps_to_the_number_of_pages() {
    let mut b = Bench::new();
    let all: Vec<String> = (0..30).map(|i| format!("/p{i}")).collect();
    b.s.html("/", &page("Home", &links(&all.iter().map(String::as_str).collect::<Vec<_>>())));
    b.s.rule(numbered);
    let r = b.read(&Site { pages: 10, ..b.site() }, false);
    assert_eq!((b.kept().len(), r.read, r.waiting), (10, 10, 0));
    // more are wanted: the ones already found are read
    let r = b.read(&Site { pages: 20, ..b.site() }, false);
    assert_eq!((b.kept().len(), r.new), (20, 10));
    let r = b.read(&Site { pages: 5, ..b.site() }, false);
    assert_eq!((b.kept().len(), r.gone), (5, 15));
    assert!(b.kept().contains(&"/".to_string()));
}

#[test]
fn minds_robots_and_what_pages_ask() {
    let mut b = Bench::new();
    b.s.set("/robots.txt", Page::new("text/plain", "User-agent: *\nDisallow: /private\n\nUser-agent: crowler\nDisallow: /closed\nCrawl-delay: 0.12"));
    b.s.html("/", &page("Home", &(links(&["/closed/1", "/private/1", "/hidden", "/header", "/last"]) + "<a rel=nofollow href=/no>no</a>")));
    b.s.html("/hidden", &format!("<head><meta name=robots content=noindex></head>{}", page("Hidden", &(words("h") + &links(&["/behind"])))));
    b.s.set("/header", Page::html(&page("Header", &(words("x") + &links(&["/never"])))).with("x-robots-tag", "noindex, nofollow"));
    for p in ["/closed/1", "/private/1", "/no", "/behind", "/last", "/never"] {
        b.s.html(p, &page(p, &words(p)));
    }
    let r = b.read(&b.site(), false);
    assert_eq!(b.kept(), ["/", "/behind", "/last", "/private/1"]);
    assert_eq!((r.left_out, r.failed, b.s.times("/closed/1"), b.s.times("/no")), (3, 0, 0, 0));
    let t: Vec<Instant> = b.s.log().iter().filter(|a| a.path != "/robots.txt").map(|a| a.at).collect();
    // without the pause they would come a few milliseconds apart; on a busy computer one may arrive late, and the next
    // then soon after it
    let whole = *t.last().unwrap() - t[0];
    let short = t.windows(2).filter(|w| w[1] - w[0] < Duration::from_millis(50)).count();
    assert!(whole >= Duration::from_millis(110) * (t.len() as u32 - 1) && short <= 1, "the pause it asks for is kept: {whole:?}, {short} short");
    let why: Vec<String> = b.c.status("t").unwrap().left_out.into_iter().map(|l| l.0).collect();
    assert!(why.iter().any(|w| w.contains("robots.txt")) && why.iter().any(|w| w.contains("not to be indexed")), "{why:?}");
    // a site of one's own
    b.read(&Site { robots: false, ..b.site() }, false);
    assert_eq!(b.kept(), ["/", "/behind", "/closed/1", "/header", "/hidden", "/last", "/never", "/no", "/private/1"]);
}

#[test]
fn leaves_a_site_alone_whose_rules_cannot_be_read() {
    let mut b = Bench::new();
    b.s.set("/robots.txt", Page::status(500));
    b.s.html("/", &page("Home", &words("home")));
    let r = b.read(&b.site(), false);
    assert!(b.kept().is_empty() && r.wait_until.is_some_and(|t| t > now()) && b.tray.warnings[0].contains("rules for programs"), "{r:?}");
    assert!(b.c.due(&b.site()).unwrap() > now() + 1_800_000);
}

#[test]
fn sitemaps_name_pages_and_what_changed() {
    let mut b = Bench::new();
    let base = b.s.url("");
    let map = |days: &[(&str, &str)]| format!("<urlset>{}</urlset>", days.iter().map(|(p, d)| format!("<url><loc>{base}{p}</loc><lastmod>{d}</lastmod></url>")).collect::<String>());
    let day = |ago: i64| jiff::Timestamp::from_millisecond(now() - ago * 86_400_000).unwrap().to_string();
    let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    z.write_all(map(&[("/old", &day(900)), ("/new", &day(2)), ("/mid", &day(9))]).as_bytes()).unwrap();
    b.s.set("/robots.txt", Page::new("text/plain", format!("Sitemap: {}", b.s.url("/maps.xml"))));
    b.s.set("/maps.xml", Page::new("application/xml", format!("<sitemapindex><sitemap><loc>{}</loc></sitemap></sitemapindex>", b.s.url("/m1.xml.gz"))));
    b.s.set("/m1.xml.gz", Page::new("application/gzip", z.finish().unwrap()));
    for p in ["/", "/old", "/new", "/mid"] {
        b.s.html(p, &page(p, &words(p)));
    }
    let site = Site { at_once: 1, ..b.site() };
    b.read(&site, false);
    assert_eq!(b.asked().into_iter().filter(|p| !p.contains(".xml")).collect::<Vec<_>>(), ["/", "/new", "/mid", "/old"]);
    // nothing is due; then the sitemap says one page changed
    b.s.clear();
    b.read(&site, false);
    assert!(!b.asked().iter().any(|p| !p.contains(".xml")), "{:?}", b.asked());
    b.s.html("/old", &page("/old", &words("something else")));
    let soon = jiff::Timestamp::from_millisecond(now() + 1000).unwrap().to_string();
    b.s.set("/m1.xml.gz", Page::new("application/xml", map(&[("/old", &soon), ("/new", &day(2)), ("/mid", &day(9))])));
    b.s.clear();
    let r = b.read(&site, false);
    assert_eq!((r.read, r.changed, b.s.times("/old")), (1, 1, 1));
    // out of the sitemap and not there: gone at once
    b.s.drop_page("/mid");
    b.s.set("/m1.xml.gz", Page::new("application/xml", map(&[("/old", &soon), ("/new", &day(2))])));
    let r = b.read(&site, false);
    assert_eq!((r.gone, b.kept()), (1, vec!["/".to_string(), "/new".into(), "/old".into()]));
}

#[test]
fn what_a_site_shows_off_comes_before_the_rest_of_its_sitemap() {
    let mut b = Bench::new();
    let base = b.s.url("");
    b.s.html("/", &(page("Home", &links(&["/p3"])).replace("</head>", "<link rel=alternate type='application/rss+xml' href='/feed.xml'></head>")));
    b.s.set("/sitemap.xml", Page::new("application/xml", format!("<urlset>{}</urlset>", (1..=6).map(|i| format!("<url><loc>{base}/p{i}</loc></url>")).collect::<String>())));
    b.s.set("/feed.xml", Page::new("application/rss+xml", format!("<rss><channel><item><link>{base}/p5</link><pubDate>01 May 2024 08:00:00 GMT</pubDate></item></channel></rss>")));
    b.s.rule(numbered);
    let r = b.read(&Site { at_once: 2, pages: 4, pause_ms: 30, ..b.site() }, false);
    // the feed's and the start page's own go out together, and before the rest
    let mut asked = b.asked();
    asked[2..4].sort();
    assert_eq!(asked, ["/", "/feed.xml", "/p3", "/p5", "/p1"]);
    assert_eq!(r.new, 4);
}

#[test]
fn who_starts_at_one_part_of_a_site_gets_that_part() {
    let mut b = Bench::new();
    let base = b.s.url("");
    let day = jiff::Timestamp::now().to_string();
    let map = |paths: Vec<String>| Page::new("application/xml", format!("<urlset>{}</urlset>", paths.iter().map(|p| format!("<url><loc>{base}{p}</loc><lastmod>{day}</lastmod></url>")).collect::<String>()));
    b.s.set("/robots.txt", Page::new("text/plain", (0..20).map(|i| format!("Sitemap: {base}/map{i}.xml\n")).collect::<String>()));
    (0..20).for_each(|i| b.s.set(&format!("/map{i}.xml"), map(if i == 0 { vec!["/tram/two".into(), "/bus/9".into()] } else { vec![format!("/bus/{i}")] })));
    b.s.html("/tram", &page("Trams", &links(&["/tram/one", "/bus/linked"])));
    b.s.rule(|p| (!p.contains('.')).then(|| Page::html(&page(p, &words(p)))));
    let site = Site { start: vec![b.s.url("/tram")], ..b.site() };
    b.read(&site, false);
    // every page links home
    assert_eq!(b.kept(), ["/", "/bus/linked", "/tram", "/tram/one", "/tram/two"]);
    // what the user started at comes first, even where a link out of it stands before
    let mut b3 = Bench::new();
    b3.s.html("/tram", &page("Trams", &links(&["/bus/a", "/tram/one"])));
    b3.s.html("/tram/one", &page("One", &links(&["/tram/two"])));
    b3.s.rule(|p| (!p.contains('.')).then(|| Page::html(&page(p, &words(p)))));
    b3.read(&Site { start: vec![b3.s.url("/tram")], pages: 3, at_once: 1, ..b3.site() }, false);
    assert_eq!(b3.kept(), ["/tram", "/tram/one", "/tram/two"]);
    // where the start leads to is that part, too: its list is used from the next reading on
    let mut b4 = Bench::new();
    let base4 = b4.s.url("");
    b4.s.set("/tram", Page::to("/en/tram/"));
    b4.s.set("/sitemap.xml", Page::new("application/xml", format!("<urlset><url><loc>{base4}/en/tram/9</loc></url><url><loc>{base4}/en/bus/9</loc></url></urlset>")).tagged());
    b4.s.rule(|p| (!p.contains('.')).then(|| Page::html(&page(p, &words(p)).replace("<a href='/'>Home</a>", ""))));
    let s4 = Site { start: vec![b4.s.url("/tram")], ..b4.site() };
    b4.read(&s4, false);
    assert_eq!(b4.kept(), ["/en/tram/"]);
    b4.read(&s4, true);
    assert_eq!(b4.kept(), ["/en/tram/", "/en/tram/9"]);
    // lists that go on about other things are not read to their end
    assert_eq!(b.asked().iter().filter(|p| p.starts_with("/map")).count(), 6);
    // unless the user asked for more
    let mut b2 = Bench::new();
    let base = b2.s.url("");
    b2.s.set("/sitemap.xml", Page::new("application/xml", format!("<urlset><url><loc>{base}/bus/1</loc></url></urlset>")));
    b2.s.rule(|p| (!p.contains('.')).then(|| Page::html(&page(p, &words(p)))));
    b2.read(&Site { start: vec![b2.s.url("/tram")], keep: vec!["/tram".into(), "/bus".into()], ..b2.site() }, false);
    assert_eq!(b2.kept(), ["/bus/1", "/tram"]);
}

#[test]
fn a_feed_as_a_start_brings_its_entries_newest_first() {
    let mut b = Bench::new();
    let base = b.s.url("");
    let feed = |days: &[(&str, u32)]| Page::new("application/rss+xml", format!("<rss><channel><link>{base}/</link>{}</channel></rss>", days.iter().map(|(p, d)| format!("<item><link>{base}{p}</link><pubDate>{d:02} May 2024 08:00:00 GMT</pubDate></item>")).collect::<String>()));
    b.s.set("/feed.xml", feed(&[("/one", 1), ("/three", 3), ("/two", 2)]));
    b.s.rule(|p| (!p.contains('.')).then(|| Page::html(&page(p, &(words(p) + &links(&["/beside"]))))));
    let site = Site { start: vec![b.s.url("/feed.xml")], at_once: 1, depth: 1, ..b.site() };
    b.read(&site, false);
    assert_eq!(b.kept(), ["/one", "/three", "/two"]);
    assert_eq!(b.asked().into_iter().filter(|p| !p.contains(".xml")).collect::<Vec<_>>(), ["/three", "/two", "/one"]);
    b.s.set("/feed.xml", feed(&[("/four", 4), ("/three", 3), ("/two", 2)]));
    b.s.clear();
    let r = b.read(&site, false);
    assert_eq!((r.new, b.s.times("/four"), b.s.times("/three")), (1, 1, 0));
}

#[test]
fn asks_only_whether_a_page_changed() {
    let mut b = Bench::new();
    b.s.set("/", Page::html(&page("Home", &links(&["/a"]))).tagged());
    b.s.set("/a", Page::html(&page("A", &words("a"))).tagged());
    b.read(&b.site(), false);
    let first = b.item("/a").version.clone();
    b.s.clear();
    // nothing is due yet
    assert_eq!(b.read(&b.site(), false).read, 0);
    let r = b.read(&b.site(), true);
    assert_eq!((r.read, r.same, r.bytes, b.tray.same.len()), (2, 2, 0, 2));
    assert!(b.s.log().iter().filter(|a| a.path == "/a").all(|a| a.head.contains_key("if-none-match")));
    b.s.set("/a", Page::html(&page("A", &words("another matter"))).tagged());
    let r = b.read(&b.site(), true);
    assert_eq!((r.changed, r.same), (1, 1));
    let f = b.item("/a");
    assert!(f.version != first && b.tray.text(&f.ext).contains("another matter") && f.modified.unwrap() > now() - 5000 && f.extra["changed_times"] == 1);
    let s = b.c.status("t").unwrap();
    assert_eq!((s.kept, s.changed.len(), s.changed[0].title.as_str()), (2, 1, "A"));
}

#[test]
fn only_a_change_of_what_there_is_to_read_counts() {
    let mut b = Bench::new();
    let with = |ad: &str, views: u32, ago: u32, price: &str| {
        format!(
            "<html><head><title>Kettle</title><meta name=csrf content={views}></head><body><div class='ad-box'><p>{ad}</p></div><script>var nonce={views}</script><main><h1>Kettle</h1><p>{views} views</p><p>Posted {ago} hours ago</p>{}<p>Price: {price}</p></main>
             <aside><p>Now read by {views} people who also like {ad} and other fine things.</p></aside><footer>Made at {views}</footer></body></html>",
            words("the kettle")
        )
    };
    b.s.html("/", &with("Shoes!", 10, 1, "12.00"));
    b.read(&b.site(), false);
    let v = b.item("/").version.clone();
    b.s.html("/", &with("Hats and gloves for the winter!", 2_345, 7, "12.00"));
    let r = b.read(&b.site(), true);
    assert_eq!((r.same, r.changed, &b.item("/").version), (1, 0, &v));
    b.s.html("/", &with("Shoes!", 10, 1, "14.00"));
    let r = b.read(&b.site(), true);
    assert!(r.changed == 1 && b.item("/").version != v);
}

/// A shop's page about a kettle, which says for programs to read what it costs.
fn kettle(price: &str, stock: &str, ratings: u32) -> String {
    let said = json!({"@context": "https://schema.org", "@type": "Product", "name": "Kettle", "offers": {"price": price, "priceCurrency": "EUR", "availability": format!("https://schema.org/{stock}")}, "aggregateRating": {"ratingValue": 4.5, "ratingCount": ratings}});
    page("Kettle", &words("the kettle")).replace("</head>", &format!("<script type='application/ld+json'>{said}</script></head>"))
}

#[test]
fn a_new_price_is_a_change_of_a_page_and_one_rating_more_is_none() {
    let mut b = Bench::new();
    b.s.html("/", &kettle("49.00", "InStock", 10));
    b.read(&b.site(), false);
    let facts = |b: &Bench| b.item("/").extra["facts"].clone();
    assert_eq!((facts(&b)["price"].clone(), facts(&b)["ratings"].clone(), b.item("/").details.len()), (json!(49), json!(10), 1));
    let first = b.item("/").modified;

    // one more has rated it: that is kept, and nobody is told of a change
    b.s.html("/", &kettle("49.00", "InStock", 11));
    let r = b.read(&b.site(), true);
    assert_eq!((r.same, r.changed, facts(&b)["ratings"].clone(), b.item("/").modified), (1, 0, json!(11), first));
    assert!(!b.item("/").extra.contains_key("changed_times"));

    for (n, (price, stock)) in [("39.00", "InStock"), ("39.00", "OutOfStock")].into_iter().enumerate() {
        b.s.html("/", &kettle(price, stock, 11));
        let r = b.read(&b.site(), true);
        assert_eq!((r.same, r.changed, b.item("/").extra["changed_times"].clone()), (0, 1, json!(n + 1)), "{price} {stock}");
    }
    assert_eq!((facts(&b)["price"].clone(), facts(&b)["stock"].clone()), (json!(39), json!("OutOfStock")));

    // and when it says nothing of the kind any more, nothing of it stays
    b.s.html("/", &page("Kettle", &words("the kettle")));
    b.read(&b.site(), true);
    assert!(b.item("/").details.is_empty() && !b.item("/").extra.contains_key("facts"));
}

#[test]
fn a_page_not_there_twice_is_gone() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &links(&["/a", "/never"])));
    b.s.html("/a", &page("A", &words("a")));
    let r = b.read(&b.site(), false);
    assert_eq!((r.failed, b.tray.warnings.len()), (1, 1));
    assert!(b.tray.warnings[0].contains("not there"));
    b.s.drop_page("/a");
    let r = b.read(&b.site(), true);
    assert_eq!((r.gone, b.kept().len()), (0, 2));
    let r = b.read(&b.site(), true);
    assert_eq!((r.gone, b.kept()), (1, vec!["/".to_string()]));
    assert!(b.tray.gone.contains(&b.s.url("/a")));
    // a fault in between starts the count again, and a page that is back is kept again
    b.s.html("/a", &page("A", &words("a")));
    b.s.html("/", &page("Home", &links(&["/a?x=1"])));
    b.s.html("/a?x=1", &page("A", &words("a")));
    b.read(&b.site(), true);
    // under one of its two addresses, whichever answers first
    assert_eq!((b.kept().len(), b.kept()[1].starts_with("/a")), (2, true), "{:?}", b.kept());
}

#[test]
fn one_page_under_several_addresses_is_kept_once() {
    let mut b = Bench::new();
    let right = b.s.url("/right");
    b.s.html("/", &page("Home", &links(&["/moved", "/print", "/copy", "/right?ref_src=x", "/wrong"])));
    b.s.set("/moved", Page::to("/right?utm_medium=mail"));
    b.s.html("/right", &page("Right", &words("right")));
    b.s.html("/print", &format!("<head><link rel=canonical href='{right}'></head>{}", page("Print", &words("print"))));
    b.s.html("/copy", &page("Right", &words("right")));
    // names a page that is not there as the right one
    b.s.html("/wrong", &format!("<head><link rel=canonical href='/nowhere'></head>{}", page("Wrong", &words("wrong"))));
    let r = b.read(&Site { at_once: 1, ..b.site() }, false);
    assert_eq!(b.kept(), ["/", "/right", "/wrong"]);
    assert_eq!((b.s.times("/right"), r.new), (1, 3));
    // the page moves on: its old address goes, the new one comes
    b.s.html("/new", &page("Right", &words("right")));
    b.s.set("/right", Page::to("/new"));
    b.read(&b.site(), true);
    assert!(b.kept().contains(&"/new".to_string()) && !b.kept().contains(&"/right".to_string()), "{:?}", b.kept());
}

#[test]
fn faults_keep_what_is_known() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &links(&["/slow", "/broken", "/fault", "/large"])));
    for p in ["/slow", "/broken", "/fault"] {
        b.s.html(p, &page(p, &words(p)));
    }
    b.s.html("/large", &page("Large", &"<p>much</p>".repeat(1_000_000)));
    let r = b.read(&b.site(), false);
    assert_eq!((r.new, r.failed), (4, 1), "{:?}", b.tray.warnings);
    assert!(b.tray.warnings[0].contains("larger than 10 MB"));
    b.s.set("/slow", Page { wait: Duration::from_secs(3), ..Page::html("late") });
    b.s.set("/broken", Page { broken: true, ..Page::html(&page("x", &words("x"))) });
    b.s.set("/fault", Page::status(500));
    let r = b.read(&b.site(), true);
    assert_eq!((r.failed, r.gone, b.kept().len()), (4, 0, 4));
    // each was tried twice
    assert_eq!((b.s.times("/fault"), b.s.times("/broken")), (3, 3));
    let s = b.c.status("t").unwrap();
    let why = |p: &str| s.failed.iter().find(|f| f.address.ends_with(p)).map(|f| (f.reason.clone(), f.kept)).unwrap();
    assert!(why("/slow").0.contains("too long") && why("/broken").0.contains("broke off") && why("/fault").0.contains("fault of its own") && why("/fault").1);
}

#[test]
fn a_damaged_memory_of_a_site_is_made_anew() {
    let mut b = Bench::new();
    let all: Vec<String> = (0..40).map(|i| format!("/p{i}")).collect();
    b.s.html("/", &page("Home", &links(&all.iter().map(String::as_str).collect::<Vec<_>>())));
    b.s.rule(numbered);
    let site = b.site();
    assert_eq!((b.read(&site, false).new, b.kept().len()), (41, 41));
    let f = b.dir.path().join("t.sqlite");
    let whole = std::fs::read(&f).unwrap();
    // its beginning, then all but its beginning
    for part in [0..200, 1100..whole.len()] {
        let mut bad = whole.clone();
        bad[part].fill(0xa5);
        crate::state::remove(&f).unwrap();
        std::fs::write(&f, bad).unwrap();
        // the reading that meets the damage may end with it; the next one is as good as the first
        _ = b.c.crawl(&site, &mut b.tray, true);
        let r = b.read(&site, true);
        assert_eq!((r.failed, r.gone, b.kept().len()), (0, 0, 41));
        assert_eq!(b.state().count(Stand::Kept).unwrap(), 41);
    }
}

#[test]
fn a_site_that_asks_for_a_pause_gets_it() {
    let mut b = Bench::new();
    let n = Arc::new(AtomicUsize::new(0));
    let m = n.clone();
    b.s.html("/", &page("Home", &links(&["/a"])));
    b.s.rule(move |p| (p == "/a").then(|| if m.fetch_add(1, Ordering::SeqCst) < 2 { Page::status(429) } else { Page::html(&page("A", &words("a"))) }));
    let r = b.read(&b.site(), false);
    assert_eq!((r.new, r.failed), (2, 0));
    let t: Vec<Instant> = b.s.log().iter().filter(|a| a.path == "/a").map(|a| a.at).collect();
    assert!(t.len() == 3 && t[1] - t[0] >= Duration::from_millis(45) && t[2] - t[1] >= Duration::from_millis(95), "each pause is longer: {:?}", t.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());

    // an hour is too long to wait for: the rest is for later, and nobody comes before
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &links(&["/a", "/b"])));
    b.s.set("/a", Page::status(503).with("retry-after", "3600"));
    b.s.html("/b", &page("B", &words("b")));
    let site = Site { at_once: 1, ..b.site() };
    let r = b.read(&site, false);
    assert!(r.wait_until.is_some_and(|t| (t - now() - 3_600_000).abs() < 5000) && r.waiting == 2 && b.s.times("/b") == 0, "{r:?}");
    assert!(b.c.due(&site).unwrap() > now() + 3_500_000);
    b.s.clear();
    assert_eq!((b.read(&site, false).read, b.s.log().len()), (0, 0));
    // not even when the user presses "read now", and that says so at once
    let began = Instant::now();
    let r = b.read(&site, true);
    assert!(began.elapsed() < Duration::from_secs(5) && r.wait_until.is_some() && b.s.log().is_empty(), "{r:?}");

    // a number without sense is a long pause, not a fault
    let mut b = Bench::new();
    b.s.set("/", Page::status(429).with("retry-after", "18446744073709551615"));
    let r = b.read(&b.site(), false);
    assert!(r.wait_until.is_some_and(|t| (t - now() - 30 * 86_400_000).abs() < 5000), "{r:?}");
}

#[test]
fn a_site_that_wants_a_day_between_pages_is_read_one_page_at_a_time() {
    let mut b = Bench::new();
    b.s.set("/robots.txt", Page::new("text/plain", "User-agent: *\nCrawl-delay: 86400\n"));
    b.s.html("/", &page("Home", &links(&["/a", "/b"])));
    b.s.html("/a", &page("A", &words("a")));
    let began = Instant::now();
    let r = b.read(&b.site(), false);
    assert!(began.elapsed() < Duration::from_secs(10) && r.waiting == 2 && b.kept() == ["/"], "{r:?}");
    assert!(r.wait_until.is_some_and(|t| (t - now() - 86_400_000).abs() < 10_000), "{r:?}");
}

struct Window {
    opened: Arc<AtomicUsize>,
    profiles: Arc<parking_lot::Mutex<Vec<String>>>,
    html: String,
}
impl Renderer for Window {
    fn render(&self, url: &Url, profile: &str, want_picture: bool) -> anyhow::Result<Rendered> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.profiles.lock().push(profile.into());
        Ok(Rendered { html: self.html.clone(), address: url.clone(), picture: want_picture.then(|| photo(5, 1280, 960)) })
    }
}
fn window(html: &str) -> (Tools, Arc<AtomicUsize>, Arc<parking_lot::Mutex<Vec<String>>>) {
    let (n, p) = (Arc::new(AtomicUsize::new(0)), Arc::new(parking_lot::Mutex::new(vec![])));
    (Tools { renderer: Some(Arc::new(Window { opened: n.clone(), profiles: p.clone(), html: html.into() })), ..quick() }, n, p)
}

#[test]
fn runs_a_pages_own_code_only_where_it_is_empty_without() {
    let shell = "<html><head><title>App</title><script src='/a.js'></script></head><body><div id='root'></div></body></html>";
    let full = page("App", &(words("what the code wrote") + &links(&["/plain"])));
    let (tools, opened, _) = window(&full);
    let mut b = Bench::with(tools);
    b.s.html("/", shell);
    b.s.html("/plain", &page("Plain", &words("plain")));
    let r = b.read(&b.site(), false);
    assert_eq!((b.kept(), opened.load(Ordering::SeqCst), r.need_code), (vec!["/".to_string(), "/plain".into()], 1, 0));
    assert!(b.tray.text(&b.s.url("/")).contains("what the code wrote"));
    // the frame is the same, yet it is opened again to see what is in it
    let r = b.read(&b.site(), true);
    assert_eq!((r.same, opened.load(Ordering::SeqCst)), (2, 2));

    let mut b = Bench::with(window(&full).0);
    b.s.html("/", shell);
    let r = b.read(&Site { javascript: "never".into(), ..b.site() }, false);
    assert_eq!((r.need_code, r.left_out), (0, 1));

    let (tools, opened, _) = window(&page("Plain", &words("plain")));
    let mut b = Bench::with(tools);
    b.s.html("/", &page("Plain", &words("plain")));
    b.read(&Site { javascript: "always".into(), ..b.site() }, false);
    assert_eq!(opened.load(Ordering::SeqCst), 1);

    // code that adds nothing is not run again, until the page is read in another way
    let short = "<html><head><title>App</title><script src='/a.js'></script></head><body><div id='root'></div><p>A few words.</p></body></html>";
    let (tools, opened, _) = window(short);
    let mut b = Bench::with(tools);
    b.s.html("/", short);
    let site = b.site();
    let mut times = |site: Site| {
        b.read(&site, true);
        (b.kept().len(), opened.load(Ordering::SeqCst))
    };
    assert_eq!([times(site.clone()), times(site.clone()), times(Site { depth: site.depth + 1, ..site })], [(1, 1), (1, 1), (1, 2)]);

    // with nothing to run it, that is said
    let mut b = Bench::new();
    b.s.html("/", shell);
    assert_eq!(b.read(&b.site(), false).need_code, 1);
}

#[test]
fn a_picture_of_the_page_as_seen() {
    let (tools, opened, _) = window(&page("Home", &words("home")));
    let mut b = Bench::with(tools);
    b.s.html("/", &page("Home", &words("home")));
    let site = Site { screenshots: true, ..b.site() };
    b.read(&site, false);
    let shots: Vec<_> = b.item("/").parts.iter().filter(|p| matches!(p, Part::Picture { page: true, words, .. } if words == "Home")).collect();
    assert_eq!((shots.len(), b.tray.kept.len(), opened.load(Ordering::SeqCst)), (1, 1, 1));
    // not again while nothing changed
    b.read(&site, true);
    assert_eq!(opened.load(Ordering::SeqCst), 1);
}

/// A window with moods: it cannot open pages (0), has no picture of them (1), or does all it should (2).
struct Moody(Arc<AtomicUsize>, String);
impl Renderer for Moody {
    fn render(&self, url: &Url, _: &str, want_picture: bool) -> anyhow::Result<Rendered> {
        let mood = self.0.load(Ordering::SeqCst);
        anyhow::ensure!(mood > 0, "It took too long.");
        Ok(Rendered { html: self.1.clone(), address: url.clone(), picture: (want_picture && mood > 1).then(|| photo(5, 1280, 960)) })
    }
}

#[test]
fn what_a_window_could_not_do_is_done_the_next_time() {
    let mood = Arc::new(AtomicUsize::new(0));
    let full = page("App", &words("what the code wrote"));
    let mut b = Bench::with(Tools { renderer: Some(Arc::new(Moody(mood.clone(), full))), ..quick() });
    b.s.html("/", "<html><head><title>App</title><script src='/a.js'></script></head><body><div id='root'></div></body></html>");
    let site = Site { screenshots: true, ..b.site() };
    let told = |b: &Bench| b.tray.text(&b.s.url("/")).contains("what the code wrote");
    // an empty frame is not kept in place of the page
    let r = b.read(&site, false);
    assert_eq!((b.kept().len(), r.failed, r.left_out), (0, 1, 0));
    mood.store(1, Ordering::SeqCst);
    b.read(&site, true);
    assert!(told(&b) && b.tray.kept.is_empty());
    mood.store(2, Ordering::SeqCst);
    b.read(&site, true);
    assert!(told(&b) && b.tray.kept.len() == 1);
    // and what is known of it stays
    mood.store(0, Ordering::SeqCst);
    let r = b.read(&site, true);
    assert!(told(&b) && b.tray.kept.len() == 1 && (r.failed, r.gone) == (1, 0), "{r:?}");
}

#[test]
fn a_picture_that_did_not_come_is_asked_for_again() {
    let mut b = Bench::new();
    b.s.set("/", Page::html(&page("Tiles", &(words("tiles") + "<img src='/wall.png' alt='Blue tiles'>"))).tagged());
    b.s.set("/wall.png", Page::status(503));
    b.read(&b.site(), false);
    assert!(b.kept() == ["/"] && b.tray.kept.is_empty());
    b.s.set("/wall.png", Page::new("image/png", photo(3, 900, 600)));
    b.read(&b.site(), true);
    assert!(b.tray.kept.len() == 1 && b.item("/").parts.iter().any(|p| matches!(p, Part::Picture { words, .. } if words.contains("Blue tiles"))));
    // now it is all there, and nothing is fetched twice
    b.s.clear();
    assert_eq!((b.read(&b.site(), true).same, b.s.times("/wall.png")), (1, 0));
}

#[test]
fn keeps_the_pictures_that_matter() {
    let mut b = Bench::new();
    let body = format!(
        "{}<h2>The wall</h2><figure><img src='/s/wall-300x200.png' srcset='/s/wall-300x200.png 300w, /s/wall.png 1500w' alt='Blue tiles'><figcaption>A wall in Lisbon</figcaption></figure>
         <p>And more words that go with it, so that this is a text.</p><img src='/s/dot.png' width=20 height=20><img src='/s/logo.png'><img src='/s/small.png'><img src='/s/x.svg'>
         <img src='data:image/gif;base64,R0lGODlhAQABAAAAACw=' data-src='/s/late.png' alt='Late'><img src='/s/wall.png'><img src='/s/missing.png'><img src='http://169.254.169.254/secret.png'>",
        words("tiles")
    );
    b.s.html("/", &format!("<head><meta property='og:image' content='/s/share.png'></head>{}", page("Tiles", &(body.clone() + &links(&["/two"])))));
    b.s.html("/two", &page("Two", &body));
    for (i, (p, w, h)) in [("wall", 1500, 1000), ("late", 640, 480), ("share", 1200, 630), ("small", 90, 90), ("logo", 400, 400), ("dot", 20, 20)].iter().enumerate() {
        b.s.set(&format!("/s/{p}.png"), Page::new("image/png", photo(3 + i as u32, *w, *h)));
    }
    let r = b.read(&b.site(), false);
    let f = b.item("/");
    let pictures: Vec<(&str, &str)> = f.parts.iter().filter_map(|p| if let Part::Picture { place, words, page: false, .. } = p { Some((place.as_str(), words.as_str())) } else { None }).collect();
    assert_eq!(pictures, [("", "Tiles"), ("The wall", "Blue tiles\nA wall in Lisbon\nThe wall"), ("The wall", "Late\nThe wall")]);
    assert!(b.tray.kept.keys().all(|k| k.starts_with("t/") && k.ends_with(".webp")) && b.tray.kept.len() == 3);
    let widest = b.tray.kept.values().map(|v| image::load_from_memory(v).unwrap().width()).max();
    assert_eq!((widest, r.pictures, b.s.times("/s/wall.png")), (Some(1280), 3, 1));
    assert_eq!(b.item("/two").parts.iter().filter(|p| matches!(p, Part::Picture { .. })).count(), 2);
    assert_eq!((b.s.times("/s/logo.png"), b.s.times("/s/dot.png"), b.s.times("/s/x.svg")), (0, 0, 0));
    // not fetched again, and the page counts as the same
    b.s.clear();
    let r = b.read(&b.site(), true);
    assert_eq!((r.same, b.s.log().iter().filter(|a| a.path.starts_with("/s/")).count()), (2, 0));
    // without pictures
    let r = b.read(&Site { pictures: false, ..b.site() }, false);
    assert!(r.changed == 2 && b.item("/").parts.iter().all(|p| matches!(p, Part::Text { .. })));
}

#[test]
fn places_without_end_are_left() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &links(&["/n/1", "/cal/2026/1", "/real/1"])));
    b.s.rule(|p| {
        let mut it = p.rsplit('/');
        let n: u32 = it.next()?.parse().ok()?;
        Some(Page::html(&match p {
            _ if p.starts_with("/n/") => page("List", &(format!("<p>Page {n} of the list. {}</p>", "Nothing new on this page, but there is a next one. ".repeat(5)) + &links(&[&format!("/n/{}", n + 1), &format!("/n/{}", n + 1000)]))),
            _ if p.starts_with("/cal/") => page("Calendar", &(format!("<p>Month {n}. {}</p>", "No events in this month. ".repeat(12)) + &links(&[&format!("/cal/{}/{}", 2026 + n / 12, n % 12 + 1)]))),
            _ => page(&format!("Real {n}"), &(words(&["red", "blue", "green", "black", "white", "old", "new", "small", "large", "cheap", "dear", "odd"][n as usize % 12].repeat(n as usize / 12 + 1)) + &if n < 40 { links(&[&format!("/real/{}", n + 1)]) } else { String::new() })),
        }))
    });
    let r = b.read(&Site { depth: 1000, pages: 2000, ..b.site() }, false);
    let count = |s: &str| b.asked().iter().filter(|p| p.starts_with(s)).count();
    assert!(count("/n/") <= 40, "{} of the endless list", count("/n/"));
    assert!(count("/cal/") <= 24, "{} of the calendar", count("/cal/"));
    assert_eq!((count("/real/"), r.stopped), (40, false));
}

#[test]
fn a_public_site_never_leads_to_this_computer() {
    let s = Server::new();
    let tools = Tools { pretend: [("public.test".to_string(), s.at)].into(), ..quick() };
    let dir = TempDir::new().unwrap();
    let mut b = Bench { c: Crawler::new(dir.path(), tools).unwrap(), dir, s, tray: Tray::new() };
    let port = b.s.at.port();
    b.s.html("/", &page("Home", &(words("home") + &links(&["/jump", "/name", "/ok"]) + &format!("<img src='http://127.0.0.1:{port}/secret.png' alt='x'><img src='http://localhost:{port}/secret.png' alt='x'>"))));
    b.s.set("/jump", Page::to(&format!("http://127.0.0.1:{port}/secret")));
    b.s.set("/name", Page::to(&format!("http://localhost:{port}/secret")));
    b.s.html("/ok", &page("Fine", &words("fine")));
    b.s.html("/secret", &page("Secret", &words("secret")));
    b.s.set("/secret.png", Page::new("image/png", photo(3, 500, 500)));
    let site = Site { start: vec![format!("http://public.test:{port}/")], keep: vec!["*".into()], ..b.site() };
    let r = b.read(&site, false);
    assert_eq!((r.new, r.failed), (2, 2), "{:?}", b.tray.warnings);
    assert!(b.tray.warnings.iter().filter(|w| w.contains("inside this computer")).count() == 2, "{:?}", b.tray.warnings);
    assert!(b.s.log().iter().all(|a| !a.path.contains("secret") && a.host.starts_with("public.test")));
    assert_eq!(b.c.read_page(&format!("http://public.test:{port}/jump"), "").unwrap_err().downcast::<Trouble>().unwrap(), Trouble::Local);
}

#[test]
fn a_host_that_moves_into_the_own_network_is_not_followed() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &words("home")));
    b.read(&b.site(), false);
    assert_eq!(b.kept(), ["/"]);
    // as if it had been public when the user named it
    b.state().set_kv("local:127.0.0.1", "0").unwrap();
    let r = b.read(&b.site(), true);
    assert_eq!((r.failed, r.same), (1, 0));
}

struct Jar(HashMap<String, String>);
impl Cookies for Jar {
    fn for_address(&self, profile: &str, _url: &Url) -> Result<Vec<(String, String)>> {
        Ok(self.0.get(profile).map(|v| vec![("session".to_string(), v.clone())]).unwrap_or_default())
    }
    fn agent(&self, _profile: &str) -> Result<String> {
        Ok("CrowlerWindow/1".into())
    }
}
/// Windows that at 1 do not answer at all, and at 2 only say which browser they are.
struct Mute(Arc<AtomicUsize>);
impl Cookies for Mute {
    fn for_address(&self, _profile: &str, _url: &Url) -> Result<Vec<(String, String)>> {
        if self.0.load(Ordering::Relaxed) == 0 { Ok(vec![("session".into(), "s3cret".into())]) } else { Err(anyhow::anyhow!("No answer.")) }
    }
    fn agent(&self, _profile: &str) -> Result<String> {
        if self.0.load(Ordering::Relaxed) == 1 { Err(anyhow::anyhow!("No answer.")) } else { Ok("CrowlerWindow/1".into()) }
    }
}

#[test]
fn while_its_sign_in_cannot_be_told_a_site_is_left_as_it_is() {
    let mute = Arc::new(AtomicUsize::new(0));
    let mut b = Bench::with(Tools { cookies: Some(Arc::new(Mute(mute.clone()))), ..quick() });
    b.s.html("/", &page("Inbox", &words("the inbox")));
    let site = Site { signed_in: "me".into(), ..b.site() };
    b.read(&site, false);
    let version = b.item("/").version.clone();
    // asked now, the site would show this
    b.s.html("/", &page("Welcome", &words("what strangers see")));
    b.s.clear();
    mute.store(1, Ordering::Relaxed);
    assert_eq!(b.c.crawl(&site, &mut b.tray, true).unwrap_err().to_string(), "No answer.");
    mute.store(2, Ordering::Relaxed);
    let r = b.read(&site, true);
    assert_eq!((r.failed, r.gone, r.signed_out), (1, 0, false));
    assert!(b.s.log().is_empty() && b.item("/").version == version, "{:?}", b.s.log().iter().map(|a| &a.path).collect::<Vec<_>>());
    mute.store(0, Ordering::Relaxed);
    assert_eq!(b.read(&site, true).changed, 1);
}

#[test]
fn reads_signed_in_and_changes_nothing() {
    let other = Server::new();
    other.set("/p.png", Page::new("image/png", photo(3, 500, 500)));
    let (mut tools, _, profiles) = window(&page("App", &words("the app")));
    tools.pretend.insert("cdn.test".into(), other.at);
    tools.cookies = Some(Arc::new(Jar([("me".to_string(), "s3cret".to_string())].into())));
    let mut b = Bench::with(tools);
    let mine = |body: &str| Page { cookie: Some("session=s3cret".into()), ..Page::html(body) };
    b.s.set("/", mine(&page("Inbox", &(words("inbox") + &links(&["/item/1", "/logout", "/item/1/delete", "/read?action=markread&id=1", "/app"]) + "<a href='/bye'>Sign out</a>" + &format!("<img src='http://cdn.test:{}/p.png' alt='x'>", other.at.port())))));
    b.s.set("/item/1", mine(&page("Item", &words("item"))));
    b.s.set("/app", mine("<html><head><title>App</title><script src='/a.js'></script></head><body><div id='root'></div></body></html>"));
    b.s.html("/login", "<html><body><form><input type=password></form></body></html>");
    let site = Site { signed_in: "me".into(), ..b.site() };
    let r = b.read(&site, false);
    assert_eq!((b.kept(), r.signed_out), (vec!["/".to_string(), "/app".into(), "/item/1".into()], false));
    for p in ["/logout", "/item/1/delete", "/read?action=markread&id=1", "/bye"] {
        assert_eq!(b.s.times(p), 0, "{p}");
    }
    assert!(b.s.log().iter().all(|a| a.head["user-agent"] == "CrowlerWindow/1"));
    assert_eq!(*profiles.lock(), ["me"]);
    // the sign-in goes nowhere else
    assert!(other.times("/p.png") == 1 && other.log().iter().all(|a| !a.head.contains_key("cookie")));
    assert_eq!(b.c.read_page(&b.s.url("/item/1"), "me").unwrap().title, "Item");
    assert!(b.c.read_page(&b.s.url("/item/1/delete"), "me").is_err() && b.s.times("/item/1/delete") == 0);

    // the sign-in ends: nothing is lost, and it is said once
    b.s.set("/", Page::to("/login"));
    b.s.set("/item/1", Page::to("/login"));
    let r = b.read(&site, true);
    assert!(r.signed_out && r.gone == 0 && b.kept().len() == 3 && b.tray.warnings.len() == 1 && b.tray.warnings[0].contains("signed out"), "{r:?} {:?}", b.tray.warnings);
    assert!(b.c.status("t").unwrap().signed_out);
}

#[test]
fn pages_that_change_are_looked_at_more_often() {
    let mut b = Bench::new();
    b.s.html("/", &page("Home", &(words("home") + &links(&["/busy", "/still"]))));
    b.s.html("/still", &page("Still", &words("still")));
    let hour = 3_600_000;
    let every = |b: &Bench, p: &str| b.state().get(&b.s.url(p)).unwrap().unwrap().every / hour;
    for i in 0..9 {
        b.s.html("/busy", &page("Busy", &words(["one", "two", "three", "four", "five", "six", "seven", "eight", "nine"][i])));
        b.read(&b.site(), true);
        if i == 0 {
            assert_eq!((every(&b, "/busy"), every(&b, "/still")), (24, 24));
            assert!((b.c.due(&b.site()).unwrap() - now() - 24 * hour).abs() < 10_000);
        }
    }
    assert_eq!(every(&b, "/busy"), 1);
    assert!(every(&b, "/still") > 24 * 15 && every(&b, "/still") <= 720, "{}", every(&b, "/still"));
    // the start is never later than the site's own rhythm, as new pages show there
    assert_eq!(every(&b, "/"), 24);
    // only what is due is asked for
    b.state().run("UPDATE pages SET due = 0 WHERE path LIKE '%/still'");
    b.s.clear();
    b.read(&b.site(), false);
    assert_eq!((b.s.times("/still"), b.s.times("/")), (1, 0));
}

#[test]
fn can_be_stopped_and_goes_on_where_it_was() {
    let mut b = Bench::new();
    let all: Vec<String> = (0..40).map(|i| format!("/p{i}")).collect();
    b.s.html("/", &page("Home", &links(&all.iter().map(String::as_str).collect::<Vec<_>>())));
    b.s.rule(numbered);
    b.tray.most = Some(10);
    let r = b.read(&b.site(), false);
    assert!(r.stopped && r.waiting >= 25 && b.kept().len() < 16, "{r:?}");
    assert!(b.c.due(&b.site()).unwrap() <= now());
    b.tray.most = None;
    let had: Vec<String> = b.kept();
    b.s.clear();
    let r = b.read(&b.site(), false);
    assert!(!r.stopped && b.kept().len() == 41 && had.iter().all(|p| b.s.times(p) == 0), "what was read is not read again");
    // an index made anew gets everything again
    b.tray = Tray::new();
    b.read(&b.site(), false);
    assert_eq!(b.kept().len(), 41);
    b.c.forget("t").unwrap();
    assert_eq!(b.c.status("t").unwrap(), Status::default());
}

struct Files;
impl Documents for Files {
    fn read(&self, bytes: &[u8], mime: &str, name: &str) -> anyhow::Result<Vec<Part>> {
        anyhow::ensure!(bytes.starts_with(b"%PDF"), "damaged");
        Ok(vec![Part::at(format!("{name} is {mime}"), "page 1")])
    }
}

#[test]
fn documents_are_read_where_there_is_a_reader() {
    let mut b = Bench::with(Tools { documents: Some(Arc::new(Files)), ..quick() });
    b.s.html("/", &page("Home", &links(&["/a%20plan.pdf", "/bad.pdf"])));
    b.s.set("/a%20plan.pdf", Page::new("application/pdf", "%PDF-1.7 made up").tagged());
    b.s.set("/bad.pdf", Page::new("application/pdf", "nothing"));
    let r = b.read(&b.site(), false);
    let f = b.item("/a%20plan.pdf");
    assert_eq!((f.kind, f.title.as_str(), r.failed), (Some(Kind::Document), "a plan.pdf", 1));
    assert_eq!(f.parts, [Part::at("a plan.pdf is application/pdf", "page 1")]);
}

#[test]
fn one_page_for_a_bookmark() {
    let mut b = Bench::new();
    b.s.set("/go", Page::to("/a"));
    b.s.html("/a", &page("A", &(words("a") + "<img src='/p.png' alt='A thing'>")));
    b.s.set("/p.png", Page::new("image/png", photo(3, 500, 400)));
    let f = b.c.read_page(&b.s.url("/go"), "").unwrap();
    assert_eq!((f.ext, f.title.as_str(), f.parts.len(), f.place.as_str()), (b.s.url("/a"), "A", 1, b.s.url("").trim_start_matches("http://")));
    let f = b.c.read_page_with(&b.s.url("/go"), "", &mut b.tray).unwrap();
    assert!(f.parts.len() == 2 && b.tray.kept.len() == 1 && b.tray.items.is_empty());
    let err = |a: &str| b.c.read_page(a, "").unwrap_err().to_string();
    assert!(err(&b.s.url("/none")).contains("not there") && err("two words").contains("not a web address"));
}

#[test]
fn many_single_pages_are_read_side_by_side() {
    let s = Server::new();
    for i in 0..12 {
        s.set(&format!("/p{i}"), Page { wait: Duration::from_millis(400), ..Page::html(&page(&spelled(i), &words(&spelled(i)))) });
    }
    // twelve pages of six websites, and one that is not there
    let hosts: Vec<String> = (0..6).map(|i| format!("{}.test", spelled(i))).collect();
    let dir = TempDir::new().unwrap();
    let quick = quick();
    let limits = Limits { whole: Duration::from_secs(4), quiet: Duration::from_secs(4), ..quick.limits.clone() };
    let c = Crawler::new(dir.path(), Tools { pretend: hosts.iter().map(|h| (h.clone(), s.at)).collect(), limits, ..quick }).unwrap();
    let mut urls: Vec<String> = (0..12).map(|i| format!("http://{}:{}/p{i}", hosts[i % 6], s.at.port())).collect();
    urls.push(format!("http://{}:{}/none", hosts[0], s.at.port()));
    let (mut tray, mut got, t) = (Tray::new(), vec![], Instant::now());
    c.read_pages(&urls, &mut tray, |_, u, r| {
        got.push((u.to_string(), r.map(|f| f.title).map_err(|e| e.downcast::<Trouble>().unwrap())));
        Ok(true)
    })
    .unwrap();
    // one after the other they would take 4800 ms
    assert!(t.elapsed() < Duration::from_millis(3600), "{:?}", t.elapsed());
    got.sort_by(|a, b| a.0.cmp(&b.0));
    urls.sort();
    assert_eq!(got.iter().map(|g| &g.0).collect::<Vec<_>>(), urls.iter().collect::<Vec<_>>());
    assert_eq!(got.iter().filter(|g| g.1 == Err(Trouble::Status(404))).count(), 1);
    assert!((0..12).all(|i| got.iter().any(|g| g.1 == Ok(spelled(i)))));

    // told to stop, it does
    let mut n = 0;
    c.read_pages(&urls, &mut tray, |_, _, _| {
        n += 1;
        Ok(false)
    })
    .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn wrong_settings_are_said_in_words() {
    let mut b = Bench::new();
    let err = b.c.crawl(&Site { start: vec!["two words".into()], ..b.site() }, &mut b.tray, false).unwrap_err().to_string();
    assert!(err.contains("no address to start from") && b.tray.warnings[0].contains("“two words” is not a web address"));
    assert!(b.c.crawl(&Site { signed_in: "me".into(), ..b.site() }, &mut b.tray, false).unwrap_err().to_string().contains("signed in"));
}


/// `cargo test --release -p crowler-crawl speed -- --ignored --nocapture`
#[test]
#[ignore]
fn speed() {
    let pages = 2000;
    let article = include_str!("../../../crowler-page/tests/pages/article.html").replace("<link rel=\"canonical\" href=\"https://tram.example/tiles\">", "");
    let filler: String = (0..60).map(|i| format!("<p>Paragraph {i} of a page as long as pages are, with a <a href='/x{i}.zip'>link</a> and some words around it, so that there is something to read and to weigh.</p>")).collect();
    for at_once in [4, 16] {
        let mut b = Bench::new();
        let (article, filler) = (article.clone(), filler.clone());
        b.s.rule(move |p| {
            let n: usize = if p == "/" { 0 } else { p.strip_prefix("/p")?.parse().ok()? };
            let next: String = (1..=10).map(|i| format!("<p>See also <a href='/p{}'>number {i}</a>, which goes on where this one ends.</p>", n * 10 + i)).filter(|_| n * 10 < pages).collect();
            Some(Page::html(&article.replace("</article>", &format!("<p>This is {}.</p>{filler}{next}</article>", "very ".repeat(n % 97) + &spelled(n)))).tagged())
        });
        let site = Site { pages: pages as u32, depth: 10, at_once, pictures: false, ..b.site() };
        let size = page_size(&b.s);
        let r = b.read(&site, false);
        println!("{at_once} at once: {} pages of {size} KB in {} ms, {:.0} a second", r.read, r.ms, r.read as f64 * 1000.0 / r.ms as f64);
        let r = b.read(&site, true);
        println!("{at_once} at once, not changed: {} pages in {} ms, {:.0} a second", r.read, r.ms, r.read as f64 * 1000.0 / r.ms as f64);
        assert_eq!((r.same, r.new), (pages as u64, 0));
    }
}

fn page_size(s: &Server) -> usize {
    use std::io::Read;
    let mut c = std::net::TcpStream::connect(s.at).unwrap();
    c.write_all(b"GET /p5 HTTP/1.1\r\nhost: x\r\n\r\n").unwrap();
    c.shutdown(std::net::Shutdown::Write).unwrap();
    let mut out = vec![];
    c.read_to_end(&mut out).unwrap();
    out.len() / 1024
}

#[test]
fn little_is_remembered_of_a_site() {
    let mut b = Bench::new();
    let pages = 300;
    // the longest addresses are those of pictures, and most links are to pages there is no room for
    b.s.rule(move |p| {
        if p.starts_with("/media/") {
            let n = p.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 100_000;
            return Some(Page::new("image/png", photo(n, 260, 210)));
        }
        if p.starts_with("/tags/") {
            return Some(Page::html(&page(&format!("Everything about {p}"), &words(p))).tagged());
        }
        let n: usize = if p == "/" { 0 } else { p.strip_prefix("/articles/a-page-with-a-name-as-long-as-names-are-")?.parse().ok()? };
        let next: Vec<String> = (1..=10).map(|i| format!("/articles/a-page-with-a-name-as-long-as-names-are-{}", n * 10 + i)).chain((0..10).map(|i| format!("/tags/something-worth-a-page-of-its-own/{n}-{i}"))).collect();
        let picture = format!("<img src='/media/2026/05/a-picture-of-something-worth-seeing-{n}-large.png' width=600 height=400 alt='Something worth seeing'>");
        Some(Page::html(&page(&format!("Page {} of a site as sites are", spelled(n)), &(words(&spelled(n)) + &picture + &links(&next.iter().map(String::as_str).collect::<Vec<_>>())))).tagged().with("last-modified", "Tue, 12 May 2026 08:30:00 GMT"))
    });
    let r = b.read(&Site { pages, depth: 10, at_once: 16, ..b.site() }, false);
    assert_eq!((r.new, r.failed), (pages as u64, 0), "{r:?}");
    let size: u64 = std::fs::read_dir(b.dir.path()).unwrap().flatten().map(|f| f.metadata().unwrap().len()).sum();
    let pictures: usize = b.tray.kept.values().map(Vec::len).sum();
    println!("{pages} pages: {} KB remembered, {} pictures of {} KB", size / 1024, b.tray.kept.len(), pictures / 1024);
    assert!(size < pages as u64 * 400, "{size} bytes");
}

/// Gives kept things names of its own, as the app does, and drops what no item shows any more.
#[derive(Default)]
struct Shelf {
    tray: Tray,
    files: std::collections::BTreeMap<String, Vec<u8>>,
}
impl Shelf {
    fn shown(&self) -> Vec<String> {
        self.tray.items.values().flat_map(|f| f.parts.iter()).filter_map(|p| if let Part::Picture { media: Media::Kept(n), .. } = p { Some(n.clone()) } else { None }).collect()
    }
    fn tidy(&mut self) {
        let shown = self.shown();
        self.files.retain(|n, _| shown.contains(n));
    }
}
impl Sink for Shelf {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.tray.version(ext)
    }
    fn put(&mut self, f: Found) -> anyhow::Result<()> {
        self.tray.put(f)
    }
    fn same(&mut self, ext: &str) {
        self.tray.same(ext)
    }
    fn gone(&mut self, ext: &str) {
        self.tray.gone(ext)
    }
    fn uses(&mut self, ext: &str, n: u32, last: Option<crowler_core::Millis>) {
        self.tray.uses(ext, n, last)
    }
    fn cursor(&self) -> String {
        self.tray.cursor()
    }
    fn set_cursor(&mut self, c: &str) {
        self.tray.set_cursor(c)
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> anyhow::Result<Media> {
        let mine = format!("1-{:x}.webp", crate::text::hash(name) as u64);
        self.files.insert(mine.clone(), bytes.to_vec());
        Ok(Media::Kept(mine))
    }
    fn stop(&self) -> bool {
        false
    }
    fn progress(&mut self, _: u64, _: u64) {}
    fn warn(&mut self, _: String) {}
}

#[test]
fn pictures_go_by_the_name_they_were_given_and_come_back_when_wanted_again() {
    let b = Bench::new();
    let mut shelf = Shelf::default();
    let with = |t: &str, n: &str| page("Home", &format!("{}<img src='/{n}.png' width=600 height=400 alt='A yard with tiles'>", words(t)));
    b.s.set("/one.png", Page::new("image/png", photo(3, 600, 400)));
    b.s.set("/two.png", Page::new("image/png", photo(4, 600, 400)));
    let site = Site { depth: 0, ..b.site() };
    let mut read = |b: &Bench, html: String| {
        b.s.html("/", &html);
        b.c.crawl(&site, &mut shelf, true).unwrap();
        shelf.tidy();
        assert!(shelf.shown().len() == 1 && shelf.files.contains_key(&shelf.shown()[0]), "{:?} of {:?}", shelf.shown(), shelf.files.keys());
        shelf.shown()[0].clone()
    };
    let first = read(&b, with("a", "one"));
    // other words: the picture is known and not fetched again
    assert_eq!((read(&b, with("b", "one")), b.s.times("/one.png")), (first.clone(), 1));
    // another picture; the first is no longer kept, so it is fetched when it is back
    assert_ne!(read(&b, with("b", "two")), first);
    assert_eq!((read(&b, with("c", "one")), b.s.times("/one.png")), (first, 2));
}

#[test]
fn a_full_site_forgets_most_of_what_it_has_no_room_for_and_finds_it_again() {
    let mut b = Bench::new();
    let many: Vec<String> = (0..400).map(|i| format!("/p{i}")).collect();
    b.s.set("/", Page::html(&page("Home", &links(&many.iter().map(String::as_str).collect::<Vec<_>>()))).tagged());
    b.s.rule(numbered);
    let small = Site { pages: 5, at_once: 16, ..b.site() };
    let r = b.read(&small, false);
    assert_eq!((r.new, r.waiting, b.state().count(Stand::Waiting).unwrap()), (5, 0, 100));
    // dropped links that come back are not a reason to look more often
    let r = b.read(&small, true);
    assert_eq!((r.same, r.new, b.state().count(Stand::Waiting).unwrap()), (5, 0, 100));
    let large = Site { pages: 300, ..small };
    assert!(b.c.due(&large).unwrap() <= now());
    let r = b.read(&large, false);
    assert_eq!((r.new, b.kept().len()), (295, 300), "{r:?}");
    assert!(b.c.due(&large).unwrap() > now());
}
