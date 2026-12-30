//! The page with the results of Brave Search. Its links lead over search.brave.com/go, and further on only in the browser
//! that found them.

use anyhow::Result;
use reqwest::Url;
use scraper::ElementRef;

use super::results::{Found, Marks, Shows, all, one, words};
use super::{Look, address};

pub static SHOWS: Shows = Shows {
    at,
    marks: Marks {
        there: "[data-type=web] a[href]",
        // it numbers all that it finds
        none: "#search-page:not(:has([data-pos], [data-type]))",
        asks: ".captcha-wrapper, [class*=captcha]",
        no: "",
    },
    read,
};

pub fn at(look: &Look) -> Result<Url> {
    address("https://search.brave.com/search", &[Some(("q", look.said("NOT "))), look.span("to").map(|d| ("tf", d))])
}

fn read(page: ElementRef) -> Vec<Found> {
    // (its videos, news and answers are of other types)
    all(page, "[data-type=web]").into_iter().filter_map(|r| {
        let a = one(r, "a[href]")?;
        Some(Found { title: words(one(a, ".title")), link: a.attr("href")?.into(), place: words(one(a, "cite")), site: String::new(), says: words(one(r, ".generic-snippet .content, .snippet-description, .description")) })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::super::results::tests::pages;
    use super::*;

    #[test]
    fn its_results_are_read_and_nothing_else_of_the_page() {
        let result = |link: &str, place: &str, title: &str, day: &str, says: &str| {
            format!("<div class='snippet x1' data-pos=0 data-type=web><div class=result-body><a href='{link}' class='x1 l1'><div class=site-name-wrapper><div class=site-name-content><div>The Sea</div><div class=url-wrapper><cite class='snippet-url x1'><!--[-->https://<!--]-->{place}</cite></div></div></div><div class='title search-snippet-title x1' title='{title}'>{title}</div></a><div class='generic-snippet x1'><div class='content x1'>{day} <span>{says}</span></div></div></div></div>")
        };
        let html = [
            "<html><body><div class=snippet id=llm-snippet><p>An answer of a machine</p><a href='/ask?q=x'>More</a></div>",
            &result("/go/v1#AQ1", "sea.example <span>› why  › moon</span>", "Why the tides &amp; boats come", "<span>November 27, 2026 -</span>", "The <strong>moon</strong> pulls <!----> at the sea"),
            "<div class=snippet data-type=cluster><a href='/go/v1#AQ2'><div class=title>A film of the tide</div></a></div>",
            &result("/go/v1#AQ3", "harbour.example", "Tide tables", "", "All tables."),
            "</body></html>",
        ]
        .concat();
        let p = pages(&SHOWS, "https://search.brave.com/search?q=tides", &html).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].title.as_str(), p[0].url.as_str(), p[0].site.as_str(), p[0].shown.as_deref()), ("Why the tides & boats come", "https://search.brave.com/go/v1#AQ1", "sea.example", Some("sea.example › why › moon")));
        assert_eq!((p[0].text.as_str(), p[0].date.as_deref(), p[1].text.as_str(), &p[1].date), ("The moon pulls at the sea", Some("2026-11-27"), "All tables.", &None));
        // nothing was found; it wants to see a person; and what is not known
        let of = |html: &str| pages(&SHOWS, "https://search.brave.com/search?q=tides", html);
        assert_eq!(of("<main id=search-page><section id=mixed-main><div class=snippet id=search-elsewhere><a href='/x'>Elsewhere</a></div></section></main>"), Some(vec![]));
        assert_eq!((of("<div class=captcha-wrapper>Quick check</div>"), of("<main id=search-page><div class=snippet data-pos=0 data-type=new><a href='/x'>A result of a new kind</a></div></main>"), of("<h1>Something new</h1>")), (None, None, None));
    }
}
