//! "My Activity" and the history of YouTube, as JSON or as the page that Google gives when nobody asks for JSON:
//! what was searched for, the videos that were watched, and what Gemini was asked and answered.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;

use anyhow::Result;
use crowler_core::{Kind, Millis};
use serde_json::Value;

use super::{asked, video};
use crate::downloads::json::{each, list, text};
use crate::downloads::pack::Entry;
use crate::downloads::{Desk, Items, dates, words};
use crate::sessions::{self, About, Talk, Who};
use crate::{text as words_of, times};

/// Questions to Gemini that follow each other this closely are one conversation: the download does not say.
const TOGETHER: Millis = 30 * 60_000;

/// One thing that was done.
#[derive(Default)]
struct Act {
    header: String,
    title: String,
    link: String,
    /// The channel of a video.
    by: String,
    at: Millis,
    ad: bool,
    /// What Gemini answered.
    answer: String,
}

#[derive(Default)]
struct Video {
    title: String,
    by: String,
    times: HashSet<Millis>,
}

/// Reads all of it once for its three parts. The titles of videos, by their numbers, are for lists of videos, which
/// are `others`: they are gathered when one of those has changed too.
pub fn read(files: &[&Entry], others: &[&Entry], desk: &mut Desk) -> Result<HashMap<String, String>> {
    let searches = desk.part("searches", files)?;
    let watched = desk.part("watched videos", files)?;
    let gemini = desk.part("Gemini", files)?;
    let mut titles = HashMap::new();
    let nothing = searches.is_none() && watched.is_none() && gemini.is_none();
    if files.is_empty() || nothing && others.is_empty() {
        return Ok(titles);
    }
    let mut days: BTreeMap<(String, &'static str), BTreeMap<Millis, String>> = BTreeMap::new();
    let mut videos: BTreeMap<String, Video> = BTreeMap::new();
    let mut talks: BTreeMap<Millis, (String, String)> = BTreeMap::new();
    let mut take = |a: Act| {
        // the page has whole seconds, the JSON more
        let at = a.at / 1000 * 1000;
        if a.ad || at == 0 {
            return;
        }
        if a.header.contains("Gemini") || a.header == "Bard" {
            let q = a.title.strip_prefix("Prompted ").unwrap_or(&a.title).trim().to_string();
            if !q.is_empty() && a.link.is_empty() {
                talks.entry(at).or_insert((q, a.answer));
            }
        } else if let Some(v) = watched_video(&a.link) {
            let title = watched_title(&a.title);
            if !title.is_empty() && !title.starts_with("http") {
                let e = videos.entry(v).or_default();
                e.times.insert(at);
                if e.title.is_empty() {
                    (e.title, e.by) = (title, a.by);
                }
            }
        } else if let Some((site, q)) = searched(&a.link) {
            days.entry((day(at), site)).or_default().entry(at).or_insert(q);
        }
    };
    for e in files {
        desk.file(e, |_| if e.ending() == "json" { from_json(e, &mut take) } else { from_page(e, &mut take) })?;
    }

    if let Some(mut items) = searches {
        for ((day, site), all) in &days {
            let (Some(first), Some(last)) = (all.keys().next(), all.keys().last()) else { continue };
            let mut f = items.make(Kind::Page, &format!("{day} {site}"), &format!("Searches on {site}, {}", times::say(*first).split(',').next().unwrap_or(day)));
            f.place = format!("{site} searches");
            f.open = "https://myactivity.google.com/".into();
            f.created = Some(*first);
            f.modified = Some(*last);
            let mut lines: Vec<&String> = vec![];
            for q in all.values() {
                if !lines.contains(&q) {
                    lines.push(q);
                }
            }
            words(&mut f, &lines.into_iter().map(String::as_str).collect::<Vec<_>>().join("\n"));
            items.add(desk, f)?;
        }
        items.end(desk);
    }
    if let Some(mut items) = watched {
        for (number, v) in &videos {
            let mut f = items.make(Kind::Page, number, &v.title);
            f.place = "YouTube".into();
            f.author.clone_from(&v.by);
            f.open = video(number);
            f.created = v.times.iter().min().copied();
            f.used = v.times.iter().max().copied();
            f.uses = u32::try_from(v.times.len()).unwrap_or(u32::MAX);
            words(&mut f, &v.by);
            items.add(desk, f)?;
        }
        items.end(desk);
    }
    if let Some(mut items) = gemini {
        conversations(talks, &mut items, desk)?;
        items.end(desk);
    }
    titles.extend(videos.into_iter().map(|(k, v)| (k, v.title)));
    Ok(titles)
}

fn conversations(all: BTreeMap<Millis, (String, String)>, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let mut talks: Vec<Talk> = vec![];
    for (at, (q, a)) in all {
        if talks.last().is_none_or(|t| t.modified.is_none_or(|m| at - m >= TOGETHER)) {
            talks.push(Talk { id: items.name(&at.to_string()), ..Default::default() });
        }
        if let Some(t) = talks.last_mut() {
            t.say(Who::Me, &q, Some(at));
            t.say(Who::Assistant, &a, Some(at));
        }
    }
    let about = About { assistant: "Gemini".into(), open: "https://gemini.google.com/app".into(), place: "Gemini".into(), ..Default::default() };
    for t in talks {
        for f in sessions::of(desk.here, desk.how, &t, &about) {
            items.add(desk, f)?;
        }
    }
    Ok(())
}

fn day(at: Millis) -> String {
    jiff::Timestamp::from_millisecond(at).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).date().to_string()).unwrap_or_default()
}

/// The number of the video that an address opens.
fn watched_video(link: &str) -> Option<String> {
    let u = url::Url::parse(link).ok()?;
    let host = u.host_str()?;
    let number = match () {
        _ if host.ends_with("youtube.com") && u.path() == "/watch" => asked(link, "v")?,
        _ if host.ends_with("youtube.com") => u.path().strip_prefix("/shorts/")?.to_string(),
        _ if host == "youtu.be" => u.path().trim_start_matches('/').to_string(),
        _ => return None,
    };
    (!number.is_empty()).then_some(number)
}

fn searched(link: &str) -> Option<(&'static str, String)> {
    let u = url::Url::parse(link).ok()?;
    let host = u.host_str()?;
    if host.ends_with("youtube.com") {
        return Some(("YouTube", asked(link, "search_query").or_else(|| asked(link, "q"))?));
    }
    // google.com, google.co.uk, google.de
    (host.starts_with("www.google.") || host.starts_with("google.")).then_some(())?;
    // "/url?q=" is a page that was opened, and not a search
    match u.path() {
        "/search" => Some(("Google", asked(link, "q")?)),
        p if p.starts_with("/maps/search/") => {
            let q = p.trim_start_matches("/maps/search/").split('/').next()?.replace('+', " ");
            Some(("Google Maps", percent_encoding::percent_decode_str(&q).decode_utf8_lossy().trim().to_string())).filter(|(_, q)| !q.is_empty())
        }
        p if p.starts_with("/maps") => Some(("Google Maps", asked(link, "q")?)),
        _ => None,
    }
}

/// "Watched How to repot a fern" without what Google writes before or after it.
fn watched_title(s: &str) -> String {
    const BEFORE: [&str; 10] = ["Watched ", "Has visto ", "Vous avez regardé ", "Hai guardato ", "Você assistiu a ", "Je hebt gekeken naar ", "Viste ", "Du har tittat på ", "Obejrzano: ", "Вы посмотрели "];
    const AFTER: [&str; 3] = [" angesehen", " bekeken", " を視聴しました"];
    let s = s.trim();
    let s = BEFORE.iter().find_map(|b| s.strip_prefix(b)).unwrap_or(s);
    AFTER.iter().find_map(|b| s.strip_suffix(b)).unwrap_or(s).trim().into()
}

fn from_json(e: &Entry, take: &mut impl FnMut(Act)) -> Result<()> {
    each(e.lines()?, &mut |_, v| {
        let answer: Vec<String> = list(&v, "/safeHtmlItem").iter().map(|h| words_of::from_html(text(h, "/html"))).collect();
        take(Act {
            header: text(&v, "/header").into(),
            title: text(&v, "/title").into(),
            link: text(&v, "/titleUrl").into(),
            by: list(&v, "/subtitles").first().map(|s| text(s, "/name").to_string()).unwrap_or_default(),
            at: times::json(&v["time"]).unwrap_or(0),
            // "From Google Ads", in every language
            ad: list(&v, "/details").iter().any(|d: &Value| text(d, "/name").contains("Google Ads")),
            answer: answer.join("\n"),
        });
        Ok(())
    })
}

/// The page is one long line with a box for each thing: it is cut at the boxes while it is read.
fn from_page(e: &Entry, take: &mut impl FnMut(Act)) -> Result<()> {
    const BOX: &[u8] = b"<div class=\"outer-cell";
    let mut r = e.open()?;
    let mut have: Vec<u8> = vec![];
    let mut chunk = vec![0; 1 << 18];
    let mut looked = 0;
    let mut inside = false;
    loop {
        let n = r.read(&mut chunk)?;
        have.extend_from_slice(&chunk[..n]);
        let mut from = 0;
        while let Some(i) = have[looked.max(from)..].windows(BOX.len()).position(|w| w == BOX).map(|i| i + looked.max(from)) {
            if inside {
                take(boxed(&String::from_utf8_lossy(&have[from..i])));
            }
            inside = true;
            from = i;
            looked = i + BOX.len();
        }
        if inside {
            have.drain(..from);
        }
        if n == 0 {
            if inside {
                take(boxed(&String::from_utf8_lossy(&have)));
            }
            return Ok(());
        }
        looked = have.len().saturating_sub(BOX.len()).max(if inside { BOX.len() } else { 0 });
        // what comes before the first box says how the page looks
        if !inside {
            have.drain(..looked);
            looked = 0;
        }
    }
}

fn boxed(html: &str) -> Act {
    let mut a = Act { header: between(html, "mdl-typography--title\">", "</p>").map(words_of::from_html).unwrap_or_default().trim().into(), ..Default::default() };
    a.ad = html.contains("Google Ads");
    let Some(said) = between(html, "mdl-typography--body-1\">", "<div class=\"content-cell") else { return a };
    let lines: Vec<&str> = said.split("<br>").collect();
    let plain = |l: &str| words_of::from_html(l).replace('\u{a0}', " ").trim().to_string();
    let first = lines.first().copied().unwrap_or("");
    a.link = between(first, "href=\"", "\"").map(words_of::entities).unwrap_or_default();
    // the text of the link is the title alone, without "Watched"
    a.title = match between(first, "href=\"", "</a>").and_then(|l| l.split_once('>')) {
        Some((_, name)) => plain(name),
        None => plain(first),
    };
    for (i, l) in lines.iter().enumerate().skip(1) {
        let l = plain(l);
        if let Some(at) = dates::loose(&l) {
            a.at = at;
            a.answer = words_of::from_html(lines[i + 1..].join("<br>").trim_end_matches("</div>"));
            break;
        }
        if a.by.is_empty() {
            a.by = l;
        }
    }
    a
}

fn between<'s>(s: &'s str, from: &str, to: &str) -> Option<&'s str> {
    let s = &s[s.find(from)? + from.len()..];
    Some(&s[..s.find(to).unwrap_or(s.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<div class=\"outer-cell mdl-cell mdl-cell--12-col mdl-shadow--2dp\"><div class=\"mdl-grid\"><div class=\"header-cell mdl-cell mdl-cell--12-col\"><p class=\"mdl-typography--title\">YouTube<br></p></div><div class=\"content-cell mdl-cell mdl-cell--6-col mdl-typography--body-1\">Watched\u{a0}<a href=\"https://www.youtube.com/watch?v=abcdefghijk\">Ferns &amp; pots</a><br><a href=\"https://www.youtube.com/channel/UCx\">Plant Talk</a><br>Mar 1, 2026, 12:00:00\u{202f}PM UTC</div><div class=\"content-cell mdl-cell mdl-cell--6-col mdl-typography--body-1 mdl-typography--text-right\"></div><div class=\"content-cell mdl-cell mdl-cell--12-col mdl-typography--caption\"><b>Products:</b><br>&emsp;YouTube<br></div></div></div>";

    #[test]
    fn a_box_of_the_page() {
        let a = boxed(PAGE);
        assert_eq!((a.header.as_str(), a.title.as_str(), a.by.as_str(), a.at, a.ad), ("YouTube", "Ferns & pots", "Plant Talk", 1_772_366_400_000, false));
        assert_eq!(watched_video(&a.link).as_deref(), Some("abcdefghijk"));
    }

    #[test]
    fn what_was_searched_for() {
        assert_eq!(searched("https://www.google.com/search?q=repot+a+fern&hl=en"), Some(("Google", "repot a fern".into())));
        assert_eq!(searched("https://www.google.de/search?q=%D7%A9%D7%9C%D7%95%D7%9D"), Some(("Google", "שלום".into())));
        assert_eq!(searched("https://www.youtube.com/results?search_query=ferns"), Some(("YouTube", "ferns".into())));
        assert_eq!(searched("https://www.google.com/maps/search/plant+shop/@1,2,3z"), Some(("Google Maps", "plant shop".into())));
        assert_eq!(searched("https://www.google.com/url?q=https://example.org/&usg=x"), None);
        assert_eq!(searched("https://www.google.example.org/search"), None);
        assert_eq!(watched_title("Ferns & pots angesehen"), "Ferns & pots");
    }
}
