//! Google, Brave and DuckDuckGo have no way in for a program like this one. So the page with the results that each shows to
//! a browser is read: one for each search, opened by the app in a window out of sight, with nobody's sign-in. Nothing is
//! got round for that. Where a service wants to know whether a person is asking, the user sees its page and answers it.

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use crowler_core::said;
use ego_tree::iter::Edge;
use jiff::civil::Date;
use jiff::{Timestamp, ToSpan, Zoned, tz::TimeZone};
use parking_lot::Mutex;
use reqwest::Url;
use scraper::{ElementRef, Html, Node, Selector};
use serde::Serialize;
use serde_json::json;

use super::{Look, Page, Service, duckduckgo, once, site};
use crate::engine::Engine;

/// Others than the user ask one after the other, with this long between two of them.
const PAUSE: Duration = Duration::from_secs(2);
/// So long they leave a service alone that wants to see a person, and Crowler does not ask by itself who has refused that.
const ALONE: Duration = Duration::from_secs(900);
/// So long the app may take to open a page, and so long when the user may have to answer something on it.
const OPENING: Duration = Duration::from_secs(40);
const ANSWERING: Duration = Duration::from_secs(400);

/// How a service shows what it finds.
pub struct Shows {
    /// Its page with the results.
    pub at: fn(&Look) -> Result<Url>,
    pub marks: Marks,
    /// The results on it, as they stand there.
    pub read: fn(ElementRef) -> Vec<Found>,
}
/// By what the app's window sees what stands in it: each a CSS selector, or empty where there is no such thing.
#[derive(Serialize)]
pub struct Marks {
    /// A result.
    pub there: &'static str,
    /// The words that there is none.
    pub none: &'static str,
    /// The question whether a person is asking.
    pub asks: &'static str,
    /// The button that says no to cookies, on a page that comes before the results.
    pub no: &'static str,
}
/// A result.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub title: String,
    pub link: String,
    /// Where the page is, as it stands there: "https://www.sea.example › tides". Empty when the link says it.
    pub place: String,
    /// What the site is called.
    pub site: String,
    pub says: String,
}
impl Found {
    fn page(self, base: &Url, now: &Zoned) -> Option<Page> {
        let (date, says) = dated(&self.says, now);
        let mut p = Page::found(Some(&self.title), base.join(&self.link).ok()?.as_str(), says, date)?;
        if !self.place.is_empty() || !self.site.is_empty() {
            // (forums have the number of answers there)
            let host = site(self.place.split('›').next().unwrap_or_default().trim());
            let at = self.place.split_once("://").map_or(self.place.as_str(), |x| x.1);
            p.shown = Some(if host.is_some() { at.strip_prefix("www.").unwrap_or(at) } else { &self.site }.into());
            p.site = host.unwrap_or(self.site);
        }
        Some(p)
    }
}

/// Who asks when.
#[derive(Default)]
pub struct Turns {
    /// Held by the one who asks, with when the one before was done.
    last: tokio::sync::Mutex<Option<Instant>>,
    /// Who wants to see a person, and since when.
    asks: Mutex<Option<(Service, Instant)>>,
    /// Since when DuckDuckGo gives no answer without a window.
    refused: Mutex<Option<Instant>>,
}

/// What the service finds. What is in the way is said for the user, with what to do. `person`: somebody sits at Crowler's own
/// window, and can answer a question of the service.
pub async fn ask(e: &Engine, service: Service, shows: &Shows, look: &Look, person: bool) -> Result<Vec<Page>> {
    let who = service.name();
    let unseen = || anyhow!("{who} wants to know whether a person is asking. Look for something on the web in Crowler’s own window, and answer it there.");
    let at = (shows.at)(look)?;
    let mut turn = None;
    // the user is not held up
    if !person {
        let t = e.turns.last.lock().await;
        if e.turns.asks.lock().is_some_and(|(s, since)| s == service && since.elapsed() < ALONE) {
            return Err(unseen());
        }
        if let Some(last) = *t {
            tokio::time::sleep(PAUSE.saturating_sub(last.elapsed())).await;
        }
        turn = Some(t);
    }
    let seen = async {
        // this one answers Crowler itself, too, and then needs no window
        if service == Service::DuckDuckGo && e.turns.refused.lock().is_none_or(|since| since.elapsed() > ALONE) {
            if let Some(html) = duckduckgo::plainly(&e.web, &at).await
                && let Some(pages) = read(shows, &html, &at)
            {
                return Ok(pages);
            }
            *e.turns.refused.lock() = Some(Instant::now());
        }
        let (host, call) = (e.host.clone(), json!({"do": "results", "url": at.as_str(), "service": who, "marks": shows.marks, "person": person}));
        let v = tokio::task::spawn_blocking(move || host.one(call, if person { ANSWERING } else { OPENING })).await?;
        let v = v.map_err(|err| anyhow!("{who} could not be read. {}", said(&err)))?;
        if v["asks"] == true {
            *e.turns.asks.lock() = Some((service, Instant::now()));
            return Err(if person { anyhow!("{who} wants to know whether a person is asking, and its page was closed before that was answered. Look again to answer it.") } else { unseen() });
        }
        *e.turns.asks.lock() = None;
        let base = v["url"].as_str().and_then(|u| Url::parse(u).ok()).unwrap_or(at.clone());
        match read(shows, v["html"].as_str().unwrap_or_default(), &base) {
            Some(pages) => Ok(pages),
            None => bail!("{who} answered with a page that Crowler cannot read. If that goes on, its pages have changed, and a newer version of Crowler may know them."),
        }
    }
    .await;
    if let Some(t) = &mut turn {
        **t = Some(Instant::now());
    }
    seen
}

/// What stands on the page. None when that is neither results nor the words that there are none.
fn read(shows: &Shows, html: &str, base: &Url) -> Option<Vec<Page>> {
    let (page, now) = (Html::parse_document(html), Zoned::now());
    let pages = once((shows.read)(page.root_element()).into_iter().filter_map(|f| f.page(base, &now)));
    (!pages.is_empty() || one(page.root_element(), shows.marks.none).is_some()).then_some(pages)
}

// ---- for reading a page

/// Everything within an element that a CSS selector names.
pub fn all<'a>(within: ElementRef<'a>, css: &str) -> Vec<ElementRef<'a>> {
    Selector::parse(css).map(|s| within.select(&s).collect()).unwrap_or_default()
}
pub fn one<'a>(within: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    all(within, css).into_iter().next()
}
/// The words in an element, without those of the links in it.
pub fn words(e: Option<ElementRef>) -> String {
    let (mut out, mut off) = (String::new(), 0);
    let Some(e) = e else { return out };
    let left_out = |n: &ego_tree::NodeRef<Node>| (n.id() != e.id() && n.value().as_element().is_some_and(|x| matches!(x.name(), "a" | "script" | "style" | "svg"))) as i32;
    for step in e.traverse() {
        match step {
            Edge::Open(n) => {
                off += left_out(&n);
                if let Node::Text(t) = n.value()
                    && off == 0
                {
                    out.push_str(t);
                }
            }
            Edge::Close(n) => off -= left_out(&n),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The day that stands before what a page says, and the rest: "Aug 31, 2025 — Blue light is…", "3 days ago — …".
fn dated<'a>(says: &'a str, now: &Zoned) -> (Option<Date>, &'a str) {
    let line = says.char_indices().take(40).find(|&(i, c)| matches!(c, '—' | '–' | '-' | '·') && says[..i].ends_with(' '));
    line.and_then(|(i, c)| Some((Some(day(says[..i].trim(), now)?), says[i + c.len_utf8()..].trim_start()))).unwrap_or((None, says))
}
/// "Mar 3, 2026", "3 days ago". Weeks, months and years ago name no day.
fn day(said: &str, now: &Zoned) -> Option<Date> {
    // (a year alone is one of the words)
    if let Some(t) = Some(said).filter(|s| s.len() > 7).and_then(crowler_page::read_date) {
        return Some(Timestamp::from_millisecond(t).ok()?.to_zoned(TimeZone::UTC).date());
    }
    let (n, of) = said.strip_suffix(" ago")?.split_once(' ')?;
    let n: i64 = n.parse::<u16>().ok()?.into();
    let since = match of.trim_end_matches('s') {
        "minute" | "min" => n.minutes(),
        "hour" => n.hours(),
        "day" => n.days(),
        _ => return None,
    };
    now.checked_sub(since).ok().map(|t| t.date())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// What is read from a page of a service that stands at `at`.
    pub fn pages(shows: &Shows, at: &str, html: &str) -> Option<Vec<Page>> {
        read(shows, html, &at.parse().unwrap())
    }

    #[test]
    fn the_day_before_the_words_is_taken_from_them() {
        let now: Zoned = "2026-12-28T10:00:00+01:00[Europe/Berlin]".parse().unwrap();
        let of = |s: &str| { let (d, rest) = dated(s, &now); (d.map(|d| d.to_string()).unwrap_or_default(), rest.to_string()) };
        for (says, day) in [("Mar 3, 2026 — High water", "2026-03-03"), ("November 27, 2026 - High water", "2026-11-27"), ("03.03.2026 — High water", "2026-03-03"), ("3 days ago — High water", "2026-12-25"), ("1 day ago · High water", "2026-12-27"), ("11 hours ago — High water", "2026-12-27"), ("5 mins ago — High water", "2026-12-28")] {
            assert_eq!(of(says), (day.into(), "High water".into()), "{says}");
        }
        for says in ["9 months ago — High water", "1 week ago — High water", "High water - and low", "2024 - the year of the flood", "99999999999 days ago — High water", "twenty-one feet", "— a", ""] {
            assert_eq!(of(says), (String::new(), says.into()), "{says}");
        }
    }

    #[test]
    fn a_result_says_where_it_leads_also_when_its_link_does_not() {
        let (base, now) = ("https://find.example/search?q=tides".parse().unwrap(), Zoned::now());
        let of = |place: &str, site: &str, link: &str| Found { title: "Tides".into(), link: link.into(), place: place.into(), site: site.into(), says: String::new() }.page(&base, &now);
        let p = of("https://www.sea.example › tides › moon", "The Sea", "/goto?url=abc").unwrap();
        assert_eq!((p.url.as_str(), p.site.as_str(), p.shown.as_deref()), ("https://find.example/goto?url=abc", "sea.example", Some("sea.example › tides › moon")));
        assert!(p.is("https://www.sea.example/tides/moon/") && !p.is("https://sea.example/tides"));
        // a forum has something else there
        let p = of("160+ comments · 3 years ago", "Forum · r/sea", "/goto?url=abc").unwrap();
        assert_eq!((p.site.as_str(), p.shown.as_deref()), ("Forum · r/sea", Some("Forum · r/sea")));
        // and here the link itself says it
        let p = of("", "", "https://www.sea.example/tides").unwrap();
        assert_eq!((p.site.as_str(), p.shown.as_deref()), ("sea.example", None));
        assert!(p.is("https://www.sea.example/tides") && of("sea.example", "", "javascript:alert(1)").is_none());
    }
}
