//! Google's page with the results. Its links lead over google.com/goto, which tells the place only to who opens one.

use anyhow::Result;
use reqwest::Url;
use scraper::ElementRef;

use super::results::{Found, Marks, Shows, all, one, words};
use super::{Look, address};

pub static SHOWS: Shows = Shows {
    at,
    marks: Marks {
        there: "#rso a h3",
        // the part with the results stands there also when it has none
        none: "#topstuff [role=heading], #rso:not(:has(a))",
        // who does not find the button that says no is shown that page, too
        asks: "#captcha-form, form[action*='//consent.google.']",
        no: "form:has([name=set_eom][value=true]) :is(button, [type=submit])",
    },
    read,
};

pub fn at(look: &Look) -> Result<Url> {
    address("https://www.google.com/search", &[Some(("q", look.said("-"))), look.google_days().map(|d| ("tbs", d))])
}

/// What is found stands as a link with a title and, under that, its place. Answers, questions, videos and posts of others
/// stand among it in boxes of their own, where a link has no such place.
fn read(page: ElementRef) -> Vec<Found> {
    all(page, "#rso a[href]").into_iter().filter_map(|a| {
        let (title, place, every) = (words(Some(one(a, "h3")?)), words(Some(one(a, "cite")?)), words(Some(a)));
        // the words stand beside the link, in the smallest box that has both. The next result has its own
        let boxes = a.ancestors().filter_map(ElementRef::wrap).take_while(|x| all(*x, "a h3").len() == 1).map(|x| all(x, "[data-sncf='1'], [data-sncf='2']"));
        let says: Vec<String> = boxes.into_iter().find(|b| !b.is_empty()).into_iter().flatten().map(|b| words(Some(b)).trim_start_matches(['·', ' ']).into()).filter(|s: &String| !s.is_empty()).collect();
        let site = every.strip_prefix(&title).and_then(|s| s.trim().strip_suffix(&place)).unwrap_or_default().trim().to_string();
        Some(Found { title, link: a.attr("href")?.into(), place, site, says: says.join("\n\n") })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::super::results::tests::pages;
    use super::*;

    const AT: &str = "https://www.google.com/search?q=tides&sei=abc";
    /// A result as it stands there, and what is around it.
    fn result(title: &str, site: &str, place: &str, says: &str) -> String {
        let head = |x: &str| format!("<div><span></span><div><div><span>{site}</span></div><div><cite>{place}</cite></div></div>{x}</div>");
        format!("<div><div><div data-snf=a><span><a href='/goto?url={}'><h3>{title}</h3><br>{}</a></span><div>{}</div></div>{says}</div></div>", title.len(), head(""), head("<div role=button aria-label='About this result'></div>"))
    }

    #[test]
    fn its_results_are_read_and_nothing_else_of_the_page() {
        let html = [
            "<html><body><div id=tads><a href='/aclk?x'><h3>Buy a tide</h3><cite>https://shop.example</cite></a></div><h3>AI Mode replied:</h3><div id=search><div id=rso>",
            &result("Why the tides come", "The Sea", "https://www.sea.example<span> › why › moon</span>", "<div data-sncf=1><div><span><span>Mar 3, 2026</span> — </span><span><em>The moon</em> pulls at the sea ...</span><a href='/goto?url=x'><span>Read more</span></a></div></div>"),
            "<div class=related-question-pair><span role=heading>People also ask</span><a href='/search?q=x'>Is it the wind?</a></div>",
            &result("High water in the harbour?", "Forum · r/sea", "40+ comments &nbsp;·&nbsp; 3 years ago", "<div data-sncf=1><div>I stood in it.</div></div><div data-sncf=2><div><a href='/goto?url=y'>12 answers</a><span> · </span><span>Top answer: </span><span>Twice a day.</span></div></div><div data-sncf=3><a href=z>More</a></div>"),
            "<div><a href='/goto?url=v'><div role=heading>A film of the tide</div></a></div>",
            &result("Tide tables", "Harbour", "https://harbour.example", ""),
            "</div></div></body></html>",
        ]
        .concat();
        let p = pages(&SHOWS, AT, &html).unwrap();
        assert_eq!(p.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Why the tides come", "High water in the harbour?", "Tide tables"]);
        assert_eq!((p[0].url.as_str(), p[0].site.as_str(), p[0].shown.as_deref(), p[0].text.as_str(), p[0].date.as_deref()), ("https://www.google.com/goto?url=18", "sea.example", Some("sea.example › why › moon"), "The moon pulls at the sea ...", Some("2026-03-03")));
        assert_eq!((p[1].site.as_str(), p[1].text.as_str(), &p[1].date), ("Forum · r/sea", "I stood in it.\n\nTop answer: Twice a day.", &None));
        assert_eq!((p[2].site.as_str(), p[2].text.as_str()), ("harbour.example", ""));
    }

    #[test]
    fn that_nothing_was_found_is_not_taken_for_a_page_it_does_not_know() {
        for none in ["<div id=topstuff><div><p role=heading aria-level=3>Your search - <em>tidesss</em> - did not match any documents.</p></div></div><div id=search></div>", "<div id=Odp5De><a href='/x'>An answer of a machine</a></div><div id=topstuff></div><div id=search><div id=rso><div class=x></div></div></div>"] {
            assert_eq!(pages(&SHOWS, AT, none), Some(vec![]), "{none}");
        }
        for other in ["<h1>Something new</h1><a href=/x>Results</a>", "<div id=rso><div><a href=/x>A result of a new kind</a></div></div>"] {
            assert_eq!(pages(&SHOWS, AT, other), None, "{other}");
        }
    }
}
