//! Google Photos: a small JSON file beside each picture, with its date, place, people and description.

use std::collections::HashMap;

use anyhow::Result;
use crowler_core::{Kind, Part};

use super::whole;
use crate::downloads::json::{list, text};
use crate::downloads::pack::Entry;
use crate::downloads::{Desk, Set, short, words};
use crate::times;

const VIDEOS: [&str; 9] = ["mp4", "mov", "m4v", "avi", "3gp", "mkv", "webm", "mpg", "mts"];

struct Photo<'a> {
    file: &'a Entry,
    about: &'a Entry,
    albums: Vec<String>,
}

pub fn read(set: &Set, files: &[&Entry], desk: &mut Desk) -> Result<()> {
    // the pictures of all archives by their folders: a picture and what is said of it can be in two
    let mut folders: HashMap<&str, Vec<&Entry>> = HashMap::new();
    let about: std::collections::HashSet<&str> = files.iter().map(|e| e.folder()).collect();
    for e in set.files().filter(|e| about.contains(e.folder()) && e.ending() != "json" && e.ending() != "html") {
        folders.entry(e.folder()).or_default().push(e);
    }
    for all in folders.values_mut() {
        all.sort_by(|a, b| a.name().cmp(b.name()));
    }
    let all: Vec<&Entry> = files.iter().copied().chain(folders.values().flatten().copied()).collect();
    let mut order = all;
    order.sort_by(|a, b| a.path.cmp(&b.path));
    let Some(mut items) = desk.part("photos", if files.is_empty() { &[] } else { &order })? else { return Ok(()) };

    // an album has a file about itself
    let albums: HashMap<&str, String> = files.iter().filter(|e| !e.name().contains(".supp")).filter_map(|e| whole(e).ok().filter(|v| v["photoTakenTime"].is_null()).map(|v| (e.folder(), text(&v, "/title").to_string()))).filter(|(_, t)| !t.is_empty()).collect();
    let mut photos: Vec<Photo> = vec![];
    let mut by: HashMap<String, usize> = HashMap::new();
    for e in files {
        desk.go_on()?;
        let Some(file) = folders.get(e.folder()).and_then(|all| beside(e, all)) else { continue };
        // the same picture is in the folder of its year and in each album
        let key = format!("{} {:x}", file.name(), file.mark);
        let album = albums.get(e.folder()).cloned().filter(|_| !a_year(e.folder_name()));
        let n = *by.entry(key).or_insert_with(|| {
            photos.push(Photo { file, about: e, albums: vec![] });
            photos.len() - 1
        });
        if let Some(a) = album && !photos[n].albums.contains(&a) {
            photos[n].albums.push(a);
        }
    }
    for p in &mut photos {
        p.albums.sort();
        desk.file(p.about, |desk| {
            let v = whole(p.about)?;
            if v["trashed"] == true || v["photoTakenTime"].is_null() {
                return Ok(());
            }
            let video = VIDEOS.contains(&p.file.ending().as_str());
            let said = text(&v, "/description");
            let link = text(&v, "/url");
            let name = text(&v, "/title");
            let taken = times::json(&v["photoTakenTime"]["timestamp"]).or_else(|| text(&v, "/photoTakenTime/timestamp").parse::<f64>().ok().and_then(times::unix));
            let id = if link.is_empty() { short(&[name, &taken.unwrap_or(0).to_string()]) } else { short(&[link]) };
            let mut f = items.make(if video { Kind::Video } else { Kind::Image }, &id, if said.is_empty() { name } else { said });
            f.place = p.albums.first().map_or("Google Photos".into(), |a| format!("Google Photos / {a}"));
            f.open = if link.is_empty() { "https://photos.google.com/".into() } else { link.into() };
            f.created = taken;
            f.starred = v["favorited"] == true;
            f.people = list(&v, "/people").iter().map(|p| text(p, "/name").to_string()).filter(|n| !n.is_empty()).collect();
            let more: Vec<&str> = [said].into_iter().chain(p.albums.iter().map(String::as_str)).filter(|s| !s.is_empty()).collect();
            match desk.picture(p.file).filter(|_| !video) {
                Some(media) => f.parts.push(Part::Picture { media, place: String::new(), words: more.join("\n"), page: false }),
                None => words(&mut f, &more.join("\n")),
            }
            if let (Some(lat), Some(lon)) = (v["geoData"]["latitude"].as_f64(), v["geoData"]["longitude"].as_f64()) && (lat, lon) != (0.0, 0.0) {
                f.extra.insert("lat".into(), lat.into());
                f.extra.insert("lon".into(), lon.into());
            }
            items.add(desk, f)
        })?;
    }
    items.end(desk);
    Ok(())
}

/// "Photos from 2026", in any language.
fn a_year(folder: &str) -> bool {
    folder.split_whitespace().last().is_some_and(|w| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()))
}

/// The picture a file is about. "IMG_1.jpg.supplemental-metadata.json" is beside "IMG_1.jpg"; long names are cut in
/// both, at different places; and the number of a second "IMG_1.jpg" stands at the end of the one and before the
/// ending of the other: "IMG_1.jpg.supplemental-metadata(2).json", "IMG_1(2).jpg".
fn beside<'a>(about: &Entry, all: &[&'a Entry]) -> Option<&'a Entry> {
    let stem = about.stem();
    let (stem, number) = match stem.strip_suffix(')').and_then(|s| s.rsplit_once('(')).filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        Some((s, n)) => (s, format!("({n})")),
        None => (stem, String::new()),
    };
    let fits = |e: &Entry| -> Option<usize> {
        let (name, ending) = e.name().rsplit_once('.').unwrap_or((e.name(), ""));
        let name = name.strip_suffix(number.as_str())?;
        if number.is_empty() && name.ends_with(')') && !stem.contains(name) {
            return None;
        }
        let whole = format!("{name}.{ending}");
        let is = stem == whole || stem.strip_prefix(&whole).is_some_and(|r| r.starts_with('.') && ".supplemental-metadata".starts_with(r)) || stem == name || stem.len() > 40 && (whole.starts_with(stem) || name.len() > 40 && stem.starts_with(name));
        is.then_some(name.len())
    };
    all.iter().filter_map(|e| fits(e).map(|n| (n, *e))).max_by_key(|(n, _)| *n).map(|(_, e)| e)
}
