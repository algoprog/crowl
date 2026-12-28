//! Notion: a file for each page, as Markdown or as a web page, and a table for each database.

use std::collections::HashSet;

use anyhow::Result;
use crowler_core::{Kind, Part};

use super::pack::Entry;
use super::recognise::notion_id;
use super::{Desk, Root, Set, dates, words};
use crate::recipe::pictures_in;
use crate::text;

/// Characters of a table that are kept.
const TABLE: usize = 200_000;

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let page = |e: &Entry| ["md", "html"].contains(&e.ending().as_str()) && notion_id(e.name()).is_some();
    let files = set.those(page);
    // an export with other pictures is another one: they are looked up when a page is read
    let pictures = set.those(|e| crate::recipe::is_picture(std::path::Path::new(e.name())));
    if let Some(mut items) = desk.part("pages", &if files.is_empty() { vec![] } else { [files, pictures].concat() })? {
        for r in &set.roots {
            for e in r.files.iter().filter(|e| page(e)) {
                let Some(id) = notion_id(e.name()).map(str::to_ascii_lowercase).filter(|id| !items.has(id)) else { continue };
                desk.file(e, |desk| {
                    let raw = e.text()?;
                    let html = e.ending() == "html";
                    let shown = if html { pictures_of_page(&raw) } else { pictures_in(&raw) };
                    let said = if html { text::from_html(&ticks(&raw)) } else { without_pictures(&raw) };
                    let title = clean(e.stem());
                    let first = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").trim_start_matches('#').trim();
                    // names of files are cut short, the heading is not
                    let title = if !html && raw.trim_start().starts_with("# ") && !first.is_empty() { first } else { &title };
                    let mut f = items.make(Kind::Note, &id, if title.is_empty() { "Untitled" } else { title });
                    f.place = place(e);
                    f.open = format!("https://www.notion.so/{id}");
                    // a page says when it was made only when its database has a column for that
                    for l in said.lines().take(40) {
                        let after = |names: &[&str]| names.iter().find_map(|n| l.trim().strip_prefix(n)).map(|r| r.trim_start_matches(':').trim());
                        f.created = f.created.or_else(|| after(&["Created time", "Created"]).and_then(dates::loose));
                        f.modified = f.modified.or_else(|| after(&["Last edited time", "Last Edited"]).and_then(dates::loose));
                    }
                    words(&mut f, &said);
                    for (path, caption) in shown {
                        let Some(media) = beside(r, set, e, &path).and_then(|p| desk.picture(p)) else { continue };
                        let words = if caption.is_empty() || caption == super::file_named(&path).trim_matches(['[', ']']) { f.title.clone() } else { caption };
                        f.parts.push(Part::Picture { media, place: String::new(), words, page: false });
                    }
                    items.add(desk, f)
                })?;
            }
        }
        items.end(desk);
    }

    // a database comes twice: as it is shown, and with all its lines
    let whole: HashSet<String> = set.files().filter(|e| e.ending() == "csv" && e.stem().ends_with("_all")).filter_map(|e| notion_id(e.name()).map(str::to_string)).collect();
    let files = set.those(|e| e.ending() == "csv" && notion_id(e.name()).is_some_and(|id| e.stem().ends_with("_all") || !whole.contains(id)));
    let Some(mut items) = desk.part("databases", &files)? else { return Ok(()) };
    for e in &files {
        let Some(id) = notion_id(e.name()).map(str::to_ascii_lowercase).filter(|id| !items.has(id)) else { continue };
        desk.file(e, |desk| {
            let title = clean(e.stem().trim_end_matches("_all"));
            let mut f = items.make(Kind::Sheet, &id, if title.is_empty() { "Untitled" } else { &title });
            f.place = place(e);
            f.open = format!("https://www.notion.so/{id}");
            words(&mut f, text::cut(&e.text()?, TABLE).trim_start_matches('\u{feff}'));
            items.add(desk, f)
        })?;
    }
    items.end(desk);
    Ok(())
}

/// A name without the id at its end.
fn clean(name: &str) -> String {
    match notion_id(name) {
        Some(id) => name.replace(id, "").trim().to_string(),
        None => name.trim().to_string(),
    }
}

/// The pages a page is under. The folder above them is only the name of the archive.
fn place(e: &Entry) -> String {
    let above = e.folder().split('/').filter(|f| !f.is_empty() && !f.starts_with("Export-") && *f != "Private & Shared").map(clean);
    std::iter::once("Notion".to_string()).chain(above).collect::<Vec<_>>().join(" / ")
}

/// A picture by its path from the page it is on. Parts of an export are archives of their own.
fn beside<'a>(r: &'a Root, set: &'a Set, page: &Entry, path: &str) -> Option<&'a Entry> {
    let path = if page.folder().is_empty() { path.to_string() } else { format!("{}/{path}", page.folder()) };
    r.find(&path).or_else(|| set.find(&path))
}

/// The boxes of a web page as words.
fn ticks(html: &str) -> String {
    html.replace("<div class=\"checkbox checkbox-on\"></div>", "[x] ").replace("<div class=\"checkbox checkbox-off\"></div>", "[ ] ")
}

/// The pictures of a page: where they are, and what stands below them.
fn pictures_of_page(html: &str) -> Vec<(String, String)> {
    let mut all = vec![];
    for tag in html.split("<img").skip(1) {
        let Some(address) = tag.split('>').next().and_then(|t| t.split("src=\"").nth(1)).and_then(|s| s.split('"').next()) else { continue };
        if !address.contains("://") && !address.starts_with("data:") {
            let caption = tag.split("<figcaption>").nth(1).filter(|_| !tag.split("<figcaption>").next().unwrap_or("").contains("</figure>")).and_then(|c| c.split("</figcaption>").next()).map(text::from_html).unwrap_or_default();
            all.push((percent_encoding::percent_decode_str(&text::entities(address)).decode_utf8_lossy().into_owned(), caption));
        }
    }
    all
}

/// Markdown without its pictures, which are handed in as such.
pub fn without_pictures(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("![") {
        let (before, tag) = rest.split_at(i);
        out.push_str(before);
        match tag.split_once("](").filter(|(c, _)| !c.contains('\n')).and_then(|(_, a)| a.split_once(')')) {
            Some((_, after)) => rest = after,
            None => {
                out.push_str("![");
                rest = &tag[2..];
            }
        }
    }
    out.push_str(rest);
    out
}
