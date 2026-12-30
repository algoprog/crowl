//! Naget's search of the web. What else Naget does for Crowler is in `crate::naget`.
//!
//! https://naget.com/developer/docs/api/create-context

use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use jiff::civil::Date;
use reqwest::{Client, RequestBuilder};
use serde_json::{Value, json};

use super::{Look, Page, asked, field, once};
use crate::naget::{ROUND, STRANGE, refused, wait};

/// So long an answer is waited for in all. Most take three to ten seconds.
const PATIENCE: Duration = Duration::from_secs(60);

/// The pages, and what they cost, as Naget counts.
pub async fn ask(web: &Client, base: &str, key: Option<&str>, body: &Value) -> Result<(Vec<Page>, String)> {
    let with = |r: RequestBuilder| if let Some(k) = key { r.bearer_auth(k) } else { r }.timeout(ROUND);
    // asked once more under the same name, it looks only once
    let (begun, name) = (Instant::now(), crate::secret()?);
    let mut a = asked("Naget", || with(web.post(format!("{base}/context"))).header("Idempotency-Key", &name).json(body)).await?;
    loop {
        let pause = Duration::from_secs(wait(&a).unwrap_or(2).clamp(1, 10));
        if !a.status().is_success() {
            return Err(refused(a, key.is_some(), "this search").await.into());
        }
        let v: Value = a.json().await.map_err(|_| anyhow!(STRANGE))?;
        match v["status"].as_str() {
            Some("succeeded") => return Ok((pages(&v["data"]), v["usage"]["credits"].as_str().unwrap_or_default().into())),
            Some("failed" | "cancelled") => bail!("Naget could not look for this. Try it again, or say it another way."),
            _ => {}
        }
        // it is not ready yet
        let Some(id) = v["id"].as_str().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) else { bail!(STRANGE) };
        if begun.elapsed() + pause > PATIENCE {
            bail!("Naget took longer than a minute. Try it again.");
        }
        tokio::time::sleep(pause).await;
        a = with(web.get(format!("{base}/context/{id}"))).send().await.map_err(|e| anyhow!("Naget cannot be reached: {}.", crate::llm::plain(&e)))?;
    }
}

/// What it is asked.
pub fn asking(look: &Look, depth: &str) -> Value {
    let mut b = json!({"query": look.words, "mode": "search", "depth": if depth == "fast" { "fast" } else { "balanced" }, "target_results": look.pages});
    for (k, sites) in [("include", &look.only), ("exclude", &look.not)] {
        if !sites.is_empty() {
            b["domains"][k] = json!(&sites[..sites.len().min(64)]);
        }
    }
    for (k, day) in [("after", look.from), ("before", look.to)] {
        if let Some(d) = day {
            b["freshness"][k] = json!(d.to_string());
        }
    }
    b
}

fn pages(data: &Value) -> Vec<Page> {
    once(data.as_array().into_iter().flatten().filter_map(|p| {
        // when it was read or found says nothing of the page
        let date = field(p, "date").filter(|_| p["date_source"] == "published").and_then(|d| d.get(..10)).and_then(|d| d.parse::<Date>().ok());
        let mut page = Page::found(field(p, "title"), field(p, "url")?, field(p, "filtered_snippet").or(field(p, "snippet")).unwrap_or_default(), date)?;
        // its own title need not stand over it once more
        if let Some((first, rest)) = page.text.split_once('\n') && first.starts_with('#') && first.trim_matches(['#', '*', ' ']).eq_ignore_ascii_case(&page.title) {
            page.text = rest.trim_start().into();
        }
        Some(page)
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{Wanted, tests::looked};
    use super::*;

    #[test]
    fn it_is_asked_in_its_own_words() {
        let asked = |text: &str, w: Wanted| asking(&looked(text, w), "balanced");
        assert_eq!(asked("  why is\nthe sky blue ", Wanted::default()), json!({"query": "why is the sky blue", "mode": "search", "depth": "balanced", "target_results": 10}));
        let b = asked("borrow checker site:https://www.Rust-lang.org/learn -site:old.example.com after:2026-03 before:2026-04-01", Wanted { limit: Some(500), ..Default::default() });
        assert_eq!((&b["query"], &b["target_results"]), (&json!("borrow checker"), &json!(100)));
        assert_eq!(b["domains"], json!({"include": ["rust-lang.org"], "exclude": ["old.example.com"]}));
        assert_eq!(b["freshness"], json!({"after": "2026-03-01", "before": "2026-03-31"}));
        assert_eq!(asking(&looked("tides", Wanted::default()), "fast")["depth"], "fast");
    }

    #[test]
    fn pages_are_taken_without_what_only_a_browser_needs() {
        let p = pages(&json!([
            {"title": "Tides\nexplained", "url": "https://www.example.com/tides", "snippet": "The opening.", "filtered_snippet": "![A map](https://example.com/map.png)The [moon](https://example.com/moon_(body)) pulls [12] the *sea* [see [below]](#below).", "date": "2026-03-14T08:00:00Z", "date_source": "published"},
            {"title": "", "url": "http://docs.example.org/a", "snippet": "# **Docs.example.org**\n\nHow it begins", "date": "2026-12-01", "date_source": "crawled"},
            {"title": "The same again", "url": "https://www.example.com/tides"},
            {"title": "No page", "url": "javascript:alert(1)"},
        ]));
        assert_eq!(p[0], Page { title: "Tides explained".into(), url: "https://www.example.com/tides".into(), shown: None, site: "example.com".into(), text: "The moon pulls the *sea* see [below].".into(), date: Some("2026-03-14".into()), item: None });
        assert_eq!((p.len(), p[1].title.as_str(), p[1].text.as_str(), &p[1].date), (2, "docs.example.org", "How it begins", &None));
    }
}
