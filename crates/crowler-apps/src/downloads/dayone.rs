//! Day One: a JSON file for each journal, and folders with its photos.

use anyhow::Result;
use crowler_core::{Kind, Part};

use super::json::{each, id, list, text};
use super::notion::without_pictures;
use super::{Desk, Set, words};
use crate::times;

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "json");
    let photos = set.those(|e| ["photos", "pdfs"].contains(&e.folder_name()));
    let Some(mut items) = desk.part("entries", &if files.is_empty() { vec![] } else { [files, photos].concat() })? else { return Ok(()) };
    for r in &set.roots {
        for e in r.files.iter().filter(|e| e.ending() == "json") {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |key, v| {
                    let number = text(&v, "/uuid");
                    if key != "entries" || number.is_empty() || items.has(number) {
                        return Ok(());
                    }
                    let said = plain(&without_pictures(text(&v, "/text")));
                    let created = times::json(&v["creationDate"]);
                    let title = if said.trim().is_empty() { created.map(times::say).unwrap_or_default() } else { said.clone() };
                    let mut f = items.make(Kind::Note, number, &title);
                    f.place = format!("Day One / {}", e.stem());
                    f.open = format!("dayone://view?entryId={number}");
                    f.created = created;
                    f.modified = times::json(&v["modifiedDate"]);
                    f.starred = v["starred"] == true;
                    words(&mut f, &said);
                    let place: Vec<&str> = ["/location/placeName", "/location/localityName", "/location/country"].iter().map(|k| text(&v, k)).filter(|p| !p.is_empty()).collect();
                    let tags: Vec<&str> = list(&v, "/tags").iter().filter_map(|t| t.as_str()).collect();
                    let facts = [place.join(", "), if tags.is_empty() { String::new() } else { format!("Tags: {}", tags.join(", ")) }];
                    words(&mut f, &facts.join("\n"));
                    if !place.is_empty() {
                        f.extra.insert("where".into(), place.join(", ").into());
                    }
                    if !tags.is_empty() {
                        f.extra.insert("tags".into(), tags.into());
                    }
                    let folder = if e.folder().is_empty() { String::new() } else { format!("{}/", e.folder()) };
                    for p in list(&v, "/photos") {
                        let (md5, kind) = (id(p, "/md5"), text(p, "/type"));
                        // "jpeg" in the list is "jpeg" or "jpg" as a file
                        let file = [kind, "jpeg", "jpg", "png", "heic"].iter().find_map(|k| r.find(&format!("{folder}photos/{md5}.{k}")));
                        if let Some(media) = file.and_then(|p| desk.picture(p)) {
                            let title = f.title.clone();
                            f.parts.push(Part::Picture { media, place: String::new(), words: title, page: false });
                        }
                    }
                    items.add(desk, f)
                })
            })?;
        }
    }
    items.end(desk);
    Ok(())
}

/// Day One writes a "\" before each mark that could be Markdown: "Home\.".
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(n)) if n.is_ascii_punctuation() => {}
            ('\\', None) => {}
            _ => {
                out.push(c);
                continue;
            }
        }
        out.extend(chars.next());
    }
    out
}
