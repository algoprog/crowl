//! Saved pages: the bookmark file that browsers and many services write, and Pocket's last export.

use anyhow::Result;
use crowler_core::Kind;

use super::csv::Table;
use super::pack::Entry;
use super::{Desk, Items, Set, short, words};
use crate::{address, text, times};

/// One link of a page of links.
struct Link {
    url: String,
    title: String,
    /// The headings it is under.
    under: Vec<String>,
    added: String,
    tags: String,
    about: String,
}

/// The links of a bookmark file, with the folders they are in.
fn links(html: &str) -> Vec<Link> {
    let mut all: Vec<Link> = vec![];
    let (mut folders, mut next): (Vec<String>, String) = (vec![], String::new());
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else { break };
        let (tag, after) = (&rest[..end], &rest[end + 1..]);
        let name = tag.split(|c: char| c.is_whitespace()).next().unwrap_or("").to_ascii_lowercase();
        let inner = || text::entities(after.split('<').next().unwrap_or("").trim());
        match name.as_str() {
            "h3" | "h1" => next = inner(),
            "dl" | "ul" => folders.push(std::mem::take(&mut next)),
            "/dl" | "/ul" => {
                folders.pop();
            }
            "a" => {
                let get = |n: &str| attribute(tag, n);
                all.push(Link { url: get("href"), title: inner(), under: folders.iter().filter(|f| !f.is_empty()).cloned().collect(), added: [get("add_date"), get("time_added")].concat(), tags: get("tags"), about: String::new() });
            }
            "dd" => {
                if let Some(l) = all.last_mut() {
                    l.about = inner();
                }
            }
            _ => {}
        }
        rest = after;
    }
    all
}

fn attribute(tag: &str, name: &str) -> String {
    let low = tag.to_ascii_lowercase();
    low.find(&format!("{name}=\"")).and_then(|i| tag[i + name.len() + 2..].split('"').next()).map(text::entities).unwrap_or_default()
}

fn add(l: Link, place: String, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let Some(a) = address::clean(&l.url) else { return Ok(()) };
    let mut f = items.make(Kind::Bookmark, &short(&[&a.key]), if l.title.is_empty() { &a.address } else { &l.title });
    f.place = place;
    f.open = a.address;
    f.created = l.added.parse::<f64>().ok().and_then(times::unix);
    f.starred = true;
    let tags: Vec<&str> = l.tags.split(['|', ',']).map(str::trim).filter(|t| !t.is_empty()).collect();
    words(&mut f, &format!("{}\n{}", l.about, if tags.is_empty() { String::new() } else { format!("Tags: {}", tags.join(", ")) }));
    if !tags.is_empty() {
        f.extra.insert("tags".into(), tags.into());
    }
    items.add(desk, f)
}

/// Bookmark files of a download.
pub fn bookmarks(files: &[&Entry], app: &str, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("bookmarks", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            for l in links(&e.text()?) {
                // the first heading only says what the file is
                let folders: Vec<&str> = l.under.iter().map(String::as_str).filter(|f| !f.eq_ignore_ascii_case("bookmarks")).collect();
                let place = std::iter::once(app).chain(folders).collect::<Vec<_>>().join(" / ");
                add(l, place, &mut items, desk)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

pub fn pocket(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.name() == "ril_export.html" || e.ending() == "csv" && Table::open(e).is_ok_and(|t| t.head.iter().any(|h| h == "time_added")));
    let Some(mut items) = desk.part("saved", &files)? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| {
            if e.ending() == "html" {
                for l in links(&e.text()?) {
                    let read = l.under.iter().any(|h| h.contains("Archive"));
                    add(l, if read { "Pocket / Archive".into() } else { "Pocket".into() }, &mut items, desk)?;
                }
                return Ok(());
            }
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let l = Link { url: r.get("url").into(), title: r.get("title").into(), under: vec![], added: r.get("time_added").into(), tags: r.get("tags").into(), about: String::new() };
                add(l, if r.get("status") == "archive" { "Pocket / Archive".into() } else { "Pocket".into() }, &mut items, desk)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}
