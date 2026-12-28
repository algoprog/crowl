//! Films and series: what was watched on Netflix, and Letterboxd's diary, ratings, reviews and lists.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use crowler_core::{Kind, Millis};

use super::csv::Table;
use super::{Desk, Set, dates, short, words};
use crate::text;

#[derive(Default)]
struct Watched {
    title: String,
    who: String,
    first: Millis,
    last: Millis,
    times: u32,
    listed: bool,
}

/// Seconds of "0:42:10".
fn length(s: &str) -> u32 {
    s.split(':').filter_map(|n| n.trim().parse::<u32>().ok()).fold(0, |all, n| all * 60 + n)
}

pub fn netflix(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "csv" && ["viewingactivity.csv", "mylist.csv"].contains(&e.name().to_lowercase().as_str()));
    // the list that the page "Viewing activity" gives has only titles and days
    let days = set.those(|e| e.ending() == "csv" && !e.name().eq_ignore_ascii_case("ViewingActivity.csv") && Table::open(e).is_ok_and(|t| t.head.as_slice() == ["title", "date"]));
    let all = [files.clone(), days.clone()].concat();
    let Some(mut items) = desk.part("watched", &all)? else { return Ok(()) };
    let mut films: BTreeMap<String, Watched> = BTreeMap::new();
    let mut seen: HashSet<(String, Millis)> = HashSet::new();
    let mut titles: HashSet<String> = HashSet::new();
    for e in &files {
        desk.file(e, |_| {
            let mut t = Table::open(e)?;
            let list = e.name().eq_ignore_ascii_case("MyList.csv");
            while let Some(r) = t.next()? {
                let (who, title) = (r.get("Profile Name"), r.get("Title|Title Name"));
                // trailers, and what starts by itself while one looks for something
                if title.is_empty() || !r.get("Supplemental Video Type").is_empty() || !list && length(r.get("Duration")) < 60 {
                    continue;
                }
                titles.insert(title.to_lowercase());
                let key = short(&[who, &title.to_lowercase()]);
                let f = films.entry(key.clone()).or_default();
                (f.title, f.who) = (title.into(), who.into());
                if list {
                    f.listed = true;
                } else if let Some(at) = dates::utc(r.get("Start Time")).filter(|at| seen.insert((key, *at))) {
                    (f.first, f.last, f.times) = (if f.first == 0 { at } else { f.first.min(at) }, f.last.max(at), f.times + 1);
                }
            }
            Ok(())
        })?;
    }
    for e in &days {
        desk.file(e, |_| {
            let mut t = Table::open(e)?;
            let mut rows = vec![];
            while let Some(r) = t.next()? {
                rows.push((r.at(0).to_string(), r.at(1).to_string()));
            }
            let month_first = dates::months_first(rows.iter().map(|(_, d)| d.as_str()));
            for (title, day) in rows.into_iter().filter(|(t, _)| !t.is_empty() && !titles.contains(&t.to_lowercase())) {
                let key = short(&["", &title.to_lowercase()]);
                let Some(at) = dates::day(&day, month_first).filter(|at| seen.insert((key.clone(), *at))) else { continue };
                let f = films.entry(key).or_default();
                (f.title, f.first, f.last, f.times) = (title, if f.first == 0 { at } else { f.first.min(at) }, f.last.max(at), f.times + 1);
            }
            Ok(())
        })?;
    }
    for (id, w) in films {
        let mut f = items.make(Kind::Video, &id, &w.title);
        // a household shares an account: whose it is stands with it
        f.place = if w.who.is_empty() { "Netflix".into() } else { format!("Netflix / {}", w.who) };
        f.open = format!("https://www.netflix.com/search?q={}", percent_encoding::utf8_percent_encode(w.title.split(": ").next().unwrap_or(&w.title), percent_encoding::NON_ALPHANUMERIC));
        f.uses = w.times;
        f.used = (w.last != 0).then_some(w.last);
        f.created = (w.first != 0).then_some(w.first);
        f.starred = w.listed;
        words(&mut f, &w.title);
        items.add(desk, f)?;
    }
    items.end(desk);
    Ok(())
}

#[derive(Default)]
struct Film {
    name: String,
    year: String,
    open: String,
    first: Option<Millis>,
    days: HashSet<Millis>,
    seen: bool,
    rating: String,
    liked: bool,
    wanted: bool,
    said: Vec<String>,
    tags: Vec<String>,
}

pub fn letterboxd(set: &Set, desk: &mut Desk) -> Result<()> {
    let known = |e: &super::Entry| e.ending() == "csv" && !e.path.to_lowercase().split('/').any(|f| f == "deleted" || f == "orphaned");
    let files = set.those(|e| known(e) && !in_lists(e) && ["watched", "watchlist", "ratings", "diary", "reviews", "films"].contains(&e.stem().to_lowercase().as_str()));
    if let Some(mut items) = desk.part("films", &files)? {
        let mut films: BTreeMap<String, Film> = BTreeMap::new();
        // a newer download comes first: what an older one says of the same day is not taken again
        let mut told: HashMap<String, Millis> = HashMap::new();
        for e in &files {
            desk.file(e, |_| {
                let mut t = Table::open(e)?;
                let kind = e.stem().to_lowercase();
                while let Some(r) = t.next()? {
                    let (name, year) = (r.get("Name"), r.get("Year"));
                    if name.is_empty() {
                        continue;
                    }
                    let key = short(&[&name.to_lowercase(), year]);
                    let f = films.entry(key.clone()).or_default();
                    (f.name, f.year) = (name.into(), year.into());
                    // in the diary and in reviews the address is the entry's, elsewhere the film's
                    if f.open.is_empty() || kind != "diary" && kind != "reviews" {
                        f.open = r.get("Letterboxd URI").into();
                    }
                    let day = |c: &str| dates::day(r.get(c), true);
                    let date = day("Date");
                    f.first = [f.first, date].into_iter().flatten().min();
                    f.liked |= kind == "films";
                    f.wanted |= kind == "watchlist";
                    f.seen |= kind != "watchlist" && kind != "films";
                    f.days.extend(day("Watched Date"));
                    let rating = r.get("Rating");
                    if !rating.is_empty() && told.get(&key).is_none_or(|d| date.is_some_and(|n| n > *d)) {
                        f.rating = rating.into();
                        told.insert(key, date.unwrap_or(0));
                    }
                    let review = r.get("Review");
                    let review = if review.contains('<') { text::from_html(review) } else { review.to_string() };
                    if !review.is_empty() && !f.said.contains(&review) {
                        f.said.push(review);
                    }
                    for tag in r.get("Tags").split(',').map(str::trim).filter(|t| !t.is_empty()) {
                        if !f.tags.iter().any(|t| t == tag) {
                            f.tags.push(tag.into());
                        }
                    }
                }
                Ok(())
            })?;
        }
        for (id, w) in films {
            let title = if w.year.is_empty() { w.name.clone() } else { format!("{} ({})", w.name, w.year) };
            let mut f = items.make(Kind::Video, &id, &title);
            f.place = if w.wanted && !w.seen { "Letterboxd / Watchlist".into() } else { "Letterboxd".into() };
            f.open = w.open;
            f.created = w.first;
            f.uses = w.days.len() as u32;
            f.used = w.days.iter().max().copied();
            f.starred = w.liked;
            if let Ok(n) = w.rating.parse::<f64>() {
                f.extra.insert("rating".into(), n.into());
            }
            let mut lines = vec![title];
            if !w.rating.is_empty() {
                lines.push(format!("My rating: {} of 5", w.rating));
            }
            lines.extend(w.said);
            if !w.tags.is_empty() {
                lines.push(format!("Tags: {}", w.tags.join(", ")));
            }
            words(&mut f, &lines.join("\n"));
            items.add(desk, f)?;
        }
        items.end(desk);
    }

    let files = set.those(|e| known(e) && in_lists(e));
    let Some(mut items) = desk.part("lists", &files)? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| {
            // what the list is stands in a small table of its own above the films
            let mut t = Table::below(e, "Name")?;
            let about = t.next()?;
            let get = |c: &str| about.as_ref().map(|r| r.get(c).to_string()).unwrap_or_default();
            let (name, link, said, day) = (get("Name"), get("URL"), get("Description"), get("Date"));
            let mut films = vec![];
            while let Some(r) = t.next()? {
                // "Position,Name,Year,URL,Description", then a film a line
                if r.at(0).parse::<u32>().is_ok() {
                    films.push(format!("{}. {}{}{}", r.at(0), r.at(1), if r.at(2).is_empty() { String::new() } else { format!(" ({})", r.at(2)) }, if r.at(4).is_empty() { String::new() } else { format!(": {}", r.at(4)) }));
                }
            }
            let name = if name.is_empty() { e.stem().replace('-', " ") } else { name };
            let mut f = items.make(Kind::Page, &short(&[if link.is_empty() { &name } else { &link }]), &name);
            f.place = "Letterboxd / Lists".into();
            f.open = link;
            f.created = dates::day(&day, true);
            words(&mut f, &format!("{said}\n{}", films.join("\n")));
            items.add(desk, f)
        })?;
    }
    items.end(desk);
    Ok(())
}

fn in_lists(e: &super::Entry) -> bool {
    e.folder_name().eq_ignore_ascii_case("lists")
}
