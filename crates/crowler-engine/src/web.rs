//! Searches the web with Naget (naget.com). What is looked for goes there, with the user's key if there is one, and
//! nothing else does: only when somebody asks for the web, and only once the user has switched it on.
//!
//! https://naget.com/developer/docs/api/create-context

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use crowler_core::config;
use crowler_core::query::{self, Filter};
use crowler_core::rank::in_one_line;
use crowler_core::Millis;
use jiff::{Timestamp, Zoned, civil::Date};
use parking_lot::Mutex;
use reqwest::{RequestBuilder, Response, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::batch::Unfit;
use crate::engine::Engine;
use crate::llm::plain;

const OFF: &str = "Web search is off. Switch it on in Settings, under Web search.";
const STRANGE: &str = "Naget's answer has a form Crowler does not know.";
/// So long an answer is waited for in all, and so long each time that is asked for it. Most take three to ten seconds.
const PATIENCE: Duration = Duration::from_secs(60);
const ROUND: Duration = Duration::from_secs(30);
/// So long the same question has the same pages, without asking again.
const FRESH: Duration = Duration::from_secs(600);
/// The longest question Naget takes, in bytes.
const LONGEST: usize = 2048;
/// Letters that are kept of what a page says.
const MOST: usize = 6000;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wanted {
    pub text: String,
    /// Pages to find. None: as many as the settings say.
    pub limit: Option<usize>,
    /// Only pages of these days.
    pub after: Option<Millis>,
    pub before: Option<Millis>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Page {
    pub title: String,
    pub url: String,
    /// "docs.example.com".
    pub site: String,
    /// What it says about what was looked for, or how it begins.
    pub text: String,
    /// The day it was published, where that is known: "2026-03-14".
    pub date: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Seen {
    pub pages: Vec<Page>,
    /// Milliseconds. 0: the same was asked just before.
    pub took: u64,
    /// What it cost, as Naget counts.
    pub credits: String,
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

pub async fn search(e: &Engine, w: &Wanted) -> Result<Seen> {
    let c = e.ix.config().web.clone();
    if !c.on {
        return Err(Unfit(OFF.into()).into());
    }
    let body = request(&c, w, &Zoned::now())?;
    let asked = format!("{} {body}", c.base_url);
    if let Some(pages) = e.lately.get(&asked) {
        return Ok(Seen { pages, took: 0, credits: String::new() });
    }
    let key = crate::keys::get(&c.key)?;
    let seen = ask(&e.web, c.base_url.trim_end_matches('/'), key.as_deref(), &body).await?;
    e.lately.keep(asked, seen.pages.clone());
    Ok(seen)
}

/// What Naget is asked. Sites and days that stand among the words ("site:rust-lang.org after:2026-03") are taken out of
/// them.
fn request(c: &config::Web, w: &Wanted, today: &Zoned) -> Result<Value> {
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
    let query = words.join(" ");
    if query.is_empty() {
        return Err(Unfit("Say what to look for on the web.".into()).into());
    }
    if query.len() > LONGEST {
        return Err(Unfit("This is too long for a search on the web. Say it in fewer words.".into()).into());
    }
    let mut b = json!({"query": query, "mode": "search", "depth": if c.depth == "fast" { "fast" } else { "balanced" }, "target_results": w.limit.unwrap_or(c.pages).clamp(1, 100)});
    for (k, mut sites) in [("include", only), ("exclude", not)] {
        sites.truncate(64);
        if !sites.is_empty() {
            b["domains"][k] = json!(sites);
        }
    }
    // it counts whole days, the last one among them
    let day = |t: Millis| Timestamp::from_millisecond(t).ok().map(|t| t.to_zoned(today.time_zone().clone()).date().to_string());
    for (k, t) in [("after", days.after), ("before", days.before.map(|t| t - 1))] {
        if let Some(d) = t.and_then(day) {
            b["freshness"][k] = json!(d);
        }
    }
    Ok(b)
}

/// The site in what was typed for one: "https://www.rust-lang.org/learn" is "rust-lang.org".
fn site(typed: &str) -> Option<String> {
    let s = typed.split_once("://").map_or(typed, |x| x.1).split(['/', '?', '#', ':']).next()?.trim_matches('.');
    let s = s.strip_prefix("www.").unwrap_or(s);
    (s.contains('.') && s.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')).then(|| s.into())
}

async fn ask(web: &reqwest::Client, base: &str, key: Option<&str>, body: &Value) -> Result<Seen> {
    let with = |r: RequestBuilder| if let Some(k) = key { r.bearer_auth(k) } else { r }.timeout(ROUND);
    let away = |e: reqwest::Error| anyhow!("Naget cannot be reached: {}.", plain(&e));
    let (begun, once) = (Instant::now(), crate::secret()?);
    let mut again = false;
    let mut a = loop {
        let a = with(web.post(format!("{base}/context"))).header("Idempotency-Key", &once).json(body).send().await;
        // asked once more under the same name, it looks only once
        if again || a.as_ref().is_ok_and(|a| !a.status().is_server_error()) {
            break a.map_err(away)?;
        }
        again = true;
        tokio::time::sleep(Duration::from_millis(700)).await;
    };
    loop {
        let pause = Duration::from_secs(wait(&a).unwrap_or(2).clamp(1, 10));
        if !a.status().is_success() {
            bail!(refused(a, key.is_some()).await);
        }
        let v: Value = a.json().await.map_err(|_| anyhow!(STRANGE))?;
        match v["status"].as_str() {
            Some("succeeded") => return Ok(Seen { pages: pages(&v["data"]), took: begun.elapsed().as_millis() as u64, credits: v["usage"]["credits"].as_str().unwrap_or_default().into() }),
            Some("failed" | "cancelled") => bail!("Naget could not look for this. Try it again, or say it another way."),
            _ => {}
        }
        // it is not ready yet
        let Some(id) = v["id"].as_str().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) else { bail!(STRANGE) };
        if begun.elapsed() + pause > PATIENCE {
            bail!("Naget took longer than a minute. Try it again.");
        }
        tokio::time::sleep(pause).await;
        a = with(web.get(format!("{base}/context/{id}"))).send().await.map_err(away)?;
    }
}

/// The seconds a server wants us to wait.
fn wait(a: &Response) -> Option<u64> {
    a.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()
}

/// Why it says no, and what to do.
async fn refused(a: Response, key: bool) -> String {
    let (code, wait) = (a.status().as_u16(), wait(&a).unwrap_or(60));
    let v: Value = a.json().await.unwrap_or_default();
    let why: String = v["error"]["message"].as_str().unwrap_or_default().chars().take(300).collect();
    match (code, key) {
        (401 | 403, true) => "Naget does not take your key. Look at it in Settings, under Web search.".into(),
        (401 | 403, false) => "Naget wants a key for this. There is one for you at naget.com, and it goes into Settings, under Web search.".into(),
        (402, true) => "Your credits at Naget do not reach for this search. There are more at naget.com.".into(),
        // without a key all in a network share what is free
        (402, false) => "The free searches of today are used up: everyone in your network shares them. With a key of your own from naget.com there are more. It goes into Settings, under Web search.".into(),
        (429, false) if wait > 600 => "The free searches of today are used up: everyone in your network shares them. With a key of your own from naget.com there are more. It goes into Settings, under Web search.".into(),
        (429, _) => format!("These were too many searches in a short time. Try it again in {}.", if wait < 90 { format!("{wait} seconds") } else { format!("{} minutes", wait.div_ceil(60)) }),
        (500.., _) => "Naget has a problem of its own just now. Try it again later.".into(),
        _ if why.is_empty() => format!("Naget did not take this search (error {code})."),
        _ => format!("Naget did not take this search: {why}"),
    }
}

/// The pages in an answer, each once.
fn pages(data: &Value) -> Vec<Page> {
    let mut out: Vec<Page> = vec![];
    for p in data.as_array().into_iter().flatten() {
        let said = |k: &str| p[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let Some(url) = said("url").and_then(|u| Url::parse(u).ok()).filter(|u| matches!(u.scheme(), "http" | "https")) else { continue };
        let host = url.host_str().unwrap_or_default();
        let site = host.strip_prefix("www.").unwrap_or(host).to_string();
        let title = said("title").map_or(site.clone(), |t| in_one_line(&clean(t, 300)));
        // when it was read or found says nothing of the page
        let date = said("date").filter(|_| p["date_source"] == "published").and_then(|d| d.get(..10)).filter(|d| d.parse::<Date>().is_ok()).map(String::from);
        if out.iter().any(|o| o.url == url.as_str()) {
            continue;
        }
        let mut text = clean(said("filtered_snippet").or(said("snippet")).unwrap_or_default(), MOST);
        // its own title need not stand over it once more
        if let Some((first, rest)) = text.split_once('\n') && first.starts_with('#') && first.trim_matches(['#', '*', ' ']).eq_ignore_ascii_case(&title) {
            text = rest.trim_start().into();
        }
        out.push(Page { title, site, text, date, url: url.into() });
    }
    out
}

/// A text from outside as it is shown and read here: words only, and no more than so many letters.
fn clean(s: &str, most: usize) -> String {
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

    fn asked(text: &str, w: Wanted) -> Value {
        let today: Zoned = "2026-12-28T10:00:00+01:00[Europe/Berlin]".parse().unwrap();
        request(&config::Web::default(), &Wanted { text: text.into(), ..w }, &today).unwrap()
    }

    #[test]
    fn sites_and_days_are_read_out_of_the_words() {
        assert_eq!(asked("  why is\nthe sky blue ", Wanted::default()), json!({"query": "why is the sky blue", "mode": "search", "depth": "balanced", "target_results": 10}));
        let b = asked("borrow checker site:https://www.Rust-lang.org/learn -site:old.example.com after:2026-03 before:2026-04-01", Wanted { limit: Some(500), ..Default::default() });
        assert_eq!((&b["query"], &b["target_results"]), (&json!("borrow checker"), &json!(100)));
        assert_eq!(b["domains"], json!({"include": ["rust-lang.org"], "exclude": ["old.example.com"]}));
        assert_eq!(b["freshness"], json!({"after": "2026-03-01", "before": "2026-03-31"}));
        // what is no site and no day stays a word
        assert_eq!(asked("site:here after:lunch menu", Wanted::default())["query"], "site:here after:lunch menu");
        // days that were picked, and those among the words: both must hold
        let picked = |day: &str| Some(format!("{day}T00:00:00+02:00[Europe/Berlin]").parse::<Zoned>().unwrap().timestamp().as_millisecond());
        assert_eq!(asked("tides after:2026-03", Wanted { after: picked("2026-05-04"), before: picked("2026-05-06"), ..Default::default() })["freshness"], json!({"after": "2026-05-04", "before": "2026-05-05"}));
    }

    #[test]
    fn what_cannot_be_looked_for_is_not_sent() {
        let no = |text: &str| request(&config::Web::default(), &Wanted { text: text.into(), ..Default::default() }, &Zoned::now()).unwrap_err().to_string();
        assert!(no(" \n").contains("Say what to look for") && no("site:example.com").contains("Say what to look for"));
        assert!(no(&"word ".repeat(600)).contains("fewer words"));
    }

    #[test]
    fn pages_are_taken_without_what_only_a_browser_needs() {
        let p = pages(&json!([
            {"title": "Tides\nexplained", "url": "https://www.example.com/tides", "snippet": "The opening.", "filtered_snippet": "![A map](https://example.com/map.png)The [moon](https://example.com/moon_(body)) pulls [12] the *sea* [see [below]](#below).", "date": "2026-03-14T08:00:00Z", "date_source": "published"},
            {"title": "", "url": "http://docs.example.org/a", "snippet": "# **Docs.example.org**\n\nHow it begins", "date": "2026-12-01", "date_source": "crawled"},
            {"title": "The same again", "url": "https://www.example.com/tides"},
            {"title": "No page", "url": "javascript:alert(1)"},
        ]));
        assert_eq!(p[0], Page { title: "Tides explained".into(), url: "https://www.example.com/tides".into(), site: "example.com".into(), text: "The moon pulls the *sea* see [below].".into(), date: Some("2026-03-14".into()) });
        assert_eq!((p.len(), p[1].title.as_str(), p[1].text.as_str(), &p[1].date), (2, "docs.example.org", "How it begins", &None));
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
