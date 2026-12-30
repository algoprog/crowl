//! DuckDuckGo's page with the results for simple browsers, which it also gives to Crowler itself.

use std::time::Duration;

use anyhow::Result;
use reqwest::{Client, StatusCode, Url};
use scraper::ElementRef;

use super::results::{Found, Marks, Shows, all, one, words};
use super::{Look, address};

/// So long it is waited for, before the app is asked to open the page.
const PATIENCE: Duration = Duration::from_secs(12);

pub static SHOWS: Shows = Shows { at, marks: Marks { there: "a.result__a", none: ".no-results", asks: "#challenge-form, .anomaly-modal__title", no: "" }, read };

fn at(look: &Look) -> Result<Url> {
    // tests have one of their own
    let own = std::env::var("CROWLER_DUCKDUCKGO").ok().filter(|u| u.starts_with("http://127.0.0.1:"));
    address(own.as_deref().unwrap_or("https://html.duckduckgo.com/html/"), &asking(look))
}
/// The page that a browser shows.
pub fn open(look: &Look) -> Result<Url> {
    address("https://duckduckgo.com/", &asking(look))
}
fn asking(look: &Look) -> [Option<(&'static str, String)>; 2] {
    [Some(("q", look.said("-"))), look.span("..").map(|d| ("df", d))]
}

/// The page as it is sent to Crowler, which says its own name. None when it is not, such as when it wants to see a person.
pub async fn plainly(web: &Client, at: &Url) -> Option<String> {
    let a = web.get(at.clone()).timeout(PATIENCE).send().await.ok().filter(|a| a.status() == StatusCode::OK)?;
    a.text().await.ok()
}

fn read(page: ElementRef) -> Vec<Found> {
    all(page, ".result:not(.result--ad)").into_iter().filter_map(|r| {
        let a = one(r, "a.result__a[href]")?;
        // the address stands in the link: "//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.sea.example%2Ftides&rut=…"
        let link = a.attr("href")?;
        let real = Url::parse("https://duckduckgo.com/").ok()?.join(link).ok()?.query_pairs().find(|(k, _)| k == "uddg").map(|(_, v)| v.into_owned());
        Some(Found { title: words(Some(a)), link: real.unwrap_or(link.into()), says: words(one(r, ".result__snippet")), ..Default::default() })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::super::results::tests::pages;
    use super::*;

    #[test]
    fn its_results_are_read_with_their_real_address() {
        let result = |of: &str, link: &str, title: &str, says: &str| {
            format!("<div class='result results_links {of}'><div class='links_main result__body'><h2 class=result__title><a rel=nofollow class=result__a href='{link}'>{title}</a></h2><div class=result__extras><a class=result__url href='{link}'>sea.example/tides</a></div><a class=result__snippet href='{link}'>{says}</a></div></div>")
        };
        let html = [
            "<html><body><form action='/html/' method=post></form>",
            &result("result--ad", "//duckduckgo.com/y.js?ad_domain=shop.example", "Buy a tide", "Now"),
            &result("web-result", "//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.sea.example%2Ftides%3Fa%3D1%26b%3D2&amp;rut=abc", "Why the tides come", "The <b>moon</b> pulls at the sea"),
            &result("web-result", "https://harbour.example/tables", "Tide tables", "Dec 3, 2026 — All tables."),
            "</body></html>",
        ]
        .concat();
        let p = pages(&SHOWS, "https://html.duckduckgo.com/html/?q=tides", &html).unwrap();
        assert_eq!((p.len(), p[0].url.as_str(), p[0].site.as_str(), &p[0].shown, p[0].text.as_str()), (2, "https://www.sea.example/tides?a=1&b=2", "sea.example", &None, "The moon pulls at the sea"));
        assert_eq!((p[1].url.as_str(), p[1].date.as_deref(), p[1].text.as_str()), ("https://harbour.example/tables", Some("2026-12-03"), "All tables."));
        // nothing was found, and it wants to see a person
        let of = |html: &str| pages(&SHOWS, "https://html.duckduckgo.com/html/?q=tides", html);
        assert_eq!(of("<div class='result web-result result--n'><div class='no-results__container result__title'><span class=no-results><div class=no-results__message><h1>No results found for <b>tidesss</b></h1></div></span></div></div>"), Some(vec![]));
        assert_eq!(of("<form id=challenge-form></form>"), None);
    }
}
