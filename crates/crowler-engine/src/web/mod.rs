//! Searches the web with the service of the user's choice: Naget, unless they chose Google, Brave or DuckDuckGo. What is
//! looked for goes there, and nothing else does: only when somebody asks for the web, and only once the user has switched
//! it on. The pages that are kept on this computer (`offline`) come first, and are found without that.

mod brave;
mod duckduckgo;
mod google;
mod naget;
mod results;

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use crowler_core::config;
use crowler_core::query::{self, Filter};
use crowler_core::rank::in_one_line;
use crowler_core::{Millis, said};
use jiff::civil::{Date, date};
use jiff::{Timestamp, Zoned};
use parking_lot::Mutex;
use reqwest::{RequestBuilder, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::batch::Unfit;
use crate::engine::Engine;
use crate::llm::plain;
use crate::naget::PAGE;
use crate::offline;
pub use results::Turns;

const OFF: &str = "Web search is off. Switch it on in Settings, under Web search.";
const TOO_LONG: &str = "This is too long for a search on the web. Say it in fewer words.";
/// So long the same question has the same pages, without asking again.
const FRESH: Duration = Duration::from_secs(600);
/// The longest question that is looked for, in bytes.
const LONGEST: usize = 2048;
/// Letters that are kept of what a page says.
pub const MOST: usize = 6000;
/// Of the pages kept on this computer, so many come before those that are found on the web.
const FIRST: usize = 3;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wanted {
    pub text: String,
    /// Pages to find. None: as many as the settings say.
    pub limit: Option<usize>,
    /// Only pages of these days.
    pub after: Option<Millis>,
    pub before: Option<Millis>,
    /// Somebody sits at Crowler's own window. When a service wants to know whether a person is asking, they are shown its
    /// page, to answer that.
    pub person: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Page {
    pub title: String,
    /// What opens it.
    pub url: String,
    /// Where it is, as the service shows it, when `url` leads there over the service's own site: "sea.example › tides".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<String>,
    /// "docs.example.com". What the site is called, when that is all that is known.
    pub site: String,
    /// What it says about what was looked for, or how it begins.
    pub text: String,
    /// The day it was published, where that is known: "2026-03-14".
    pub date: Option<String>,
    /// It is kept on this computer, under this number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
}
impl Page {
    /// One that a service found, in words that can be shown. None when its address is none of a page.
    fn found(title: Option<&str>, url: &str, says: &str, date: Option<Date>) -> Option<Page> {
        let url = Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
        let site = site_of(&url);
        Some(Page { title: title.map_or(site.clone(), |t| in_one_line(&clean(t, 300))), text: clean(says, MOST), site, date: date.map(|d| d.to_string()), url: url.into(), shown: None, item: None })
    }
    /// Whether it is the page at this address, as far as one can see.
    fn is(&self, url: &str) -> bool {
        let bare = url.split_once("://").map_or(url, |x| x.1).trim_end_matches('/');
        self.url == url || self.shown.as_ref().is_some_and(|s| s.replace(" › ", "/") == bare.strip_prefix("www.").unwrap_or(bare))
    }
}
/// Each page once.
fn once(all: impl Iterator<Item = Page>) -> Vec<Page> {
    let mut seen = HashSet::new();
    all.filter(|p| seen.insert(p.url.clone())).collect()
}
/// What stands in a field of an answer, if anything does.
fn field<'a>(v: &'a Value, name: &str) -> Option<&'a str> {
    v[name].as_str().map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Default, Serialize)]
pub struct Seen {
    pub pages: Vec<Page>,
    /// Milliseconds. 0: the same was asked just before.
    pub took: u64,
    /// What it cost, as Naget counts.
    pub credits: String,
    /// Why the web could not be searched, when these are only pages kept here, or none.
    pub note: String,
    /// Where a browser shows what the service finds, when Crowler could not read it there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
}

/// The last answers, so that going back to one, or a question about it, asks nobody. Only in memory.
#[derive(Default)]
pub struct Lately(Mutex<VecDeque<(String, Instant, Vec<Page>)>>);
impl Lately {
    /// With another key the answers may be others.
    pub fn forget(&self) {
        self.0.lock().clear();
    }
    fn get(&self, asked: &str) -> Option<Vec<Page>> {
        self.0.lock().iter().find(|x| x.0 == asked && x.1.elapsed() < FRESH).map(|x| x.2.clone())
    }
    fn keep(&self, asked: String, pages: Vec<Page>) {
        let mut all = self.0.lock();
        all.retain(|x| x.0 != asked && x.1.elapsed() < FRESH);
        all.push_back((asked, Instant::now(), pages));
        if all.len() > 20 {
            all.pop_front();
        }
    }
}

/// Who searches the web.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Service {
    Naget,
    Google,
    Brave,
    DuckDuckGo,
}
impl Service {
    /// The one the user chose.
    fn of(c: &config::Web) -> Result<Service> {
        Ok(match c.with.as_str() {
            "naget" => Service::Naget,
            "google" => Service::Google,
            "brave" => Service::Brave,
            "duckduckgo" => Service::DuckDuckGo,
            other => return Err(Unfit(format!("Crowler knows no search service “{other}”. Choose one {PAGE}.")).into()),
        })
    }
    fn name(self) -> &'static str {
        match self {
            Service::Naget => "Naget",
            Service::Google => "Google",
            Service::Brave => "Brave",
            Service::DuckDuckGo => "DuckDuckGo",
        }
    }
    /// Where what is looked for goes.
    fn host(self) -> &'static str {
        match self {
            Service::Naget => "naget.com",
            Service::Google => "google.com",
            Service::Brave => "brave.com",
            Service::DuckDuckGo => "duckduckgo.com",
        }
    }
    /// How its page with the results is read, and where a browser shows it. Naget is asked, and needs no such page.
    fn shows(self) -> Option<(&'static results::Shows, fn(&Look) -> Result<Url>)> {
        match self {
            Service::Naget => None,
            Service::Google => Some((&google::SHOWS, google::at)),
            Service::Brave => Some((&brave::SHOWS, brave::at)),
            Service::DuckDuckGo => Some((&duckduckgo::SHOWS, duckduckgo::open)),
        }
    }
}

/// Who hears what is looked for on the web, as things stand. Nobody while that is off.
pub fn hears(c: &config::Web) -> Option<&'static str> {
    Service::of(c).ok().filter(|_| c.on).map(Service::host)
}

/// What is looked for. Sites and days that stood among the words ("site:rust-lang.org after:2026-03") are taken out of
/// them, and each service gets them in its own way.
#[derive(Debug)]
struct Look {
    words: String,
    /// Only pages of these sites, and none of those.
    only: Vec<String>,
    not: Vec<String>,
    /// The first day and the last one, both among them.
    from: Option<Date>,
    to: Option<Date>,
    today: Date,
    /// Pages to find.
    pages: usize,
}
impl Look {
    fn of(w: &Wanted, usual: usize, today: &Zoned) -> Result<Look> {
        let (mut words, mut only, mut not) = (vec![], vec![], vec![]);
        let mut days = Filter { after: w.after, before: w.before, ..Default::default() };
        for t in w.text.split_whitespace() {
            let low = t.to_lowercase();
            if let Some(s) = low.strip_prefix("site:").and_then(site) {
                only.push(s);
            } else if let Some(s) = low.strip_prefix("-site:").and_then(site) {
                not.push(s);
            } else if low.starts_with("after:") || low.starts_with("before:") {
                let f = query::read(&low, &Default::default(), false, today).filter;
                if f.is_empty() {
                    words.push(t);
                }
                days = days.and(&f);
            } else {
                words.push(t);
            }
        }
        let words = words.join(" ");
        if words.is_empty() {
            return Err(Unfit("Say what to look for on the web.".into()).into());
        }
        if words.len() > LONGEST {
            return Err(Unfit(TOO_LONG.into()).into());
        }
        let day = |t: Millis| Timestamp::from_millisecond(t).ok().map(|t| t.to_zoned(today.time_zone().clone()).date());
        Ok(Look { words, only, not, from: days.after.and_then(day), to: days.before.and_then(|t| day(t - 1)), today: today.date(), pages: w.limit.unwrap_or(usual).clamp(1, 100) })
    }
    /// The words with the sites among them again, as most search engines take them. `without`: what they write before a
    /// site to leave it out.
    fn said(&self, without: &str) -> String {
        let only = self.only.iter().map(|s| format!("site:{s}")).collect::<Vec<_>>().join(" OR ");
        let not = self.not.iter().map(|s| format!("{without}site:{s}"));
        [self.words.clone(), only].into_iter().filter(|s| !s.is_empty()).chain(not).collect::<Vec<_>>().join(" ")
    }
    /// The days, for those that want both ends: "2026-03-01..2026-03-31".
    fn span(&self, between: &str) -> Option<String> {
        (self.from.or(self.to).is_some()).then(|| format!("{}{between}{}", self.from.unwrap_or(date(1990, 1, 1)), self.to.unwrap_or(self.today)))
    }
    /// The days as Google has them in an address.
    fn google_days(&self) -> Option<String> {
        let day = |d: Option<Date>| d.map_or(String::new(), |d| format!("{}/{}/{}", d.month(), d.day(), d.year()));
        (self.from.or(self.to).is_some()).then(|| format!("cdr:1,cd_min:{},cd_max:{}", day(self.from), day(self.to)))
    }
}

/// The site in what was typed for one: "https://www.rust-lang.org/learn" is "rust-lang.org".
fn site(typed: &str) -> Option<String> {
    let s = typed.split_once("://").map_or(typed, |x| x.1).split(['/', '?', '#', ':']).next()?.trim_matches('.');
    let s = s.strip_prefix("www.").unwrap_or(s);
    (s.contains('.') && s.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')).then(|| s.into())
}

pub async fn search(e: &Engine, w: &Wanted) -> Result<Seen> {
    let c = e.ix.config();
    let kept = offline::any(&c);
    let mut here = if kept { tokio::task::block_in_place(|| offline::here(e, w, w.limit.unwrap_or(c.web.pages).clamp(1, 50)))? } else { vec![] };
    if !c.web.on {
        return if kept { Ok(Seen { pages: here, ..Default::default() }) } else { Err(Unfit(OFF.into()).into()) };
    }
    match there(e, &c.web, w).await {
        Ok(seen) if seen.open.is_some() => Ok(Seen { pages: here, ..seen }),
        Ok(mut seen) => {
            here.truncate(FIRST);
            here.retain(|h| !seen.pages.iter().any(|p| p.is(&h.url)));
            seen.pages.splice(..0, here);
            Ok(seen)
        }
        Err(err) if here.is_empty() || err.is::<Unfit>() => Err(err),
        Err(err) => Ok(Seen { pages: here, note: said(&err), ..Default::default() }),
    }
}
/// What the service finds.
async fn there(e: &Engine, c: &config::Web, w: &Wanted) -> Result<Seen> {
    let (service, look) = (Service::of(c)?, Look::of(w, c.pages, &Zoned::now())?);
    let base = c.base_url.trim_end_matches('/');
    let same = format!("{service:?} {base} {} {look:?}", c.depth);
    if let Some(pages) = e.lately.get(&same) {
        return Ok(Seen { pages, ..Default::default() });
    }
    let begun = Instant::now();
    let (pages, credits) = match service.shows() {
        None => naget::ask(&e.web, base, crate::keys::get(&c.key)?.as_deref(), &naget::asking(&look, &c.depth)).await?,
        Some((shows, open)) => match results::ask(e, service, shows, &look, w.person).await {
            Ok(mut pages) => {
                pages.truncate(look.pages);
                (pages, String::new())
            }
            Err(err) => return Ok(Seen { note: said(&err), open: open(&look).ok().map(String::from), ..Default::default() }),
        },
    };
    e.lately.keep(same, pages.clone());
    // (0 would say that the same was asked just before)
    Ok(Seen { pages, took: (begun.elapsed().as_millis() as u64).max(1), credits, ..Default::default() })
}

/// Asks, and once more when nothing came back or the server has a problem of its own.
async fn asked(who: &str, make: impl Fn() -> RequestBuilder) -> Result<Response> {
    let mut a = make().send().await;
    if !a.as_ref().is_ok_and(|a| !a.status().is_server_error()) {
        tokio::time::sleep(Duration::from_millis(700)).await;
        a = make().send().await;
    }
    a.map_err(|e| anyhow!("{who} cannot be reached: {}.", plain(&e)))
}
/// An address with what is asked for in it.
fn address(at: &str, with: &[Option<(&str, String)>]) -> Result<Url> {
    Ok(Url::parse_with_params(at, with.iter().flatten())?)
}

/// "docs.example.com"
pub fn site_of(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    host.strip_prefix("www.").unwrap_or(host).into()
}

/// A text from outside as it is shown and read here: words only, and no more than so many letters.
pub fn clean(s: &str, most: usize) -> String {
    let s: String = s.chars().filter(|c| !c.is_control() || *c == '\n' || *c == '\t').take(most * 3).collect();
    let s = unlinked(&s);
    let s = s.trim();
    match s.char_indices().nth(most) {
        // cut between two words
        Some((end, _)) => format!("{} …", s[..end].rsplit_once(char::is_whitespace).map_or(&s[..end], |x| x.0).trim_end()),
        None => s.into(),
    }
}

/// A text in Markdown without its pictures, the addresses behind its words and the numbers of its notes ("[12]"), which
/// would be taken for those of our sources.
fn unlinked(s: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(at) = rest.find('[') {
        let (before, from) = rest.split_at(at);
        let words = closing(from, '[', ']').map(|end| (&from[1..end], &from[end + 1..]));
        match words.map(|(w, after)| (w, after, after.starts_with('(').then(|| closing(after, '(', ')')).flatten())) {
            Some((w, after, Some(end))) => {
                if let Some(b) = before.strip_suffix('!') {
                    out.push_str(b);
                } else {
                    out.push_str(before);
                    out.push_str(&unlinked(w));
                }
                rest = &after[end + 1..];
            }
            Some((w, after, None)) if !w.is_empty() && w.len() < 4 && w.bytes().all(|b| b.is_ascii_digit()) => {
                out.push_str(before.trim_end_matches(' '));
                rest = after;
            }
            // a bracket like any other
            _ => {
                out.push_str(&rest[..=at]);
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}
/// Where the bracket ends that a text begins with.
fn closing(s: &str, open: char, close: char) -> Option<usize> {
    let mut deep = 0;
    for (i, c) in s.char_indices().take(3000) {
        if c == open {
            deep += 1;
        } else if c == close {
            deep -= 1;
            if deep == 0 {
                return Some(i);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is looked for, on a day in December 2026.
    pub fn looked(text: &str, w: Wanted) -> Look {
        looking(text, w).unwrap()
    }
    fn looking(text: &str, w: Wanted) -> Result<Look> {
        Look::of(&Wanted { text: text.into(), ..w }, 10, &"2026-12-28T10:00:00+01:00[Europe/Berlin]".parse().unwrap())
    }

    #[test]
    fn sites_and_days_are_read_out_of_the_words() {
        let l = looked("borrow checker site:https://www.Rust-lang.org/learn -site:old.example.com site:example.org after:2026-03 before:2026-04-01", Wanted::default());
        assert_eq!((l.words.as_str(), l.only.join(" "), l.not.join(" "), l.from.unwrap().to_string(), l.to.unwrap().to_string()), ("borrow checker", "rust-lang.org example.org".into(), "old.example.com".into(), "2026-03-01".into(), "2026-03-31".into()));
        assert_eq!(l.said("-"), "borrow checker site:rust-lang.org OR site:example.org -site:old.example.com");
        // what is no site and no day stays a word
        let l = looked("site:here after:lunch menu", Wanted::default());
        assert_eq!((l.words.as_str(), l.span(".."), l.google_days()), ("site:here after:lunch menu", None, None));
        // days that were picked, and those among the words: both must hold
        let picked = |day: &str| Some(format!("{day}T00:00:00+02:00[Europe/Berlin]").parse::<Zoned>().unwrap().timestamp().as_millisecond());
        assert_eq!(looked("tides after:2026-03", Wanted { after: picked("2026-05-04"), before: picked("2026-05-06"), ..Default::default() }).span("..").unwrap(), "2026-05-04..2026-05-05");
    }

    #[test]
    fn what_cannot_be_looked_for_is_not_sent() {
        let no = |text: &str| looking(text, Wanted::default()).unwrap_err().to_string();
        assert!(no(" \n").contains("Say what to look for") && no("site:example.com").contains("Say what to look for"));
        assert!(no(&"word ".repeat(600)).contains("fewer words"));
        assert!(Service::of(&config::Web { with: "other".into(), ..Default::default() }).unwrap_err().to_string().contains("no search service “other”"));
    }

    #[test]
    fn a_browser_opens_the_same_search() {
        let l = looked("high & low water site:sea.example -site:old.example after:2026-03 before:2026-04-01", Wanted::default());
        let open = |s: Service, l: &Look| s.shows().map(|x| String::from(x.1(l).unwrap()));
        assert_eq!(open(Service::Google, &l).unwrap(), "https://www.google.com/search?q=high+%26+low+water+site%3Asea.example+-site%3Aold.example&tbs=cdr%3A1%2Ccd_min%3A3%2F1%2F2026%2Ccd_max%3A3%2F31%2F2026");
        assert_eq!(open(Service::Brave, &l).unwrap(), "https://search.brave.com/search?q=high+%26+low+water+site%3Asea.example+NOT+site%3Aold.example&tf=2026-03-01to2026-03-31");
        assert_eq!(open(Service::DuckDuckGo, &l).unwrap(), "https://duckduckgo.com/?q=high+%26+low+water+site%3Asea.example+-site%3Aold.example&df=2026-03-01..2026-03-31");
        assert_eq!((open(Service::DuckDuckGo, &looked("tides", Wanted::default())).unwrap(), open(Service::Naget, &l)), ("https://duckduckgo.com/?q=tides".into(), None));
    }

    #[test]
    fn a_long_text_ends_between_two_words() {
        assert_eq!(clean("one two three", 9), "one two …");
        assert_eq!(clean("one two", 7), "one two");
        // brackets without an end are only signs
        assert_eq!(unlinked("a [b (c] d [e](f"), "a [b (c] d [e](f");
        assert_eq!(unlinked(&"[".repeat(5000)).len(), 5000);
    }
}
