//! Apple's "Data and Privacy" download: an archive for each app, with contacts, calendars, bookmarks, notes, photos and
//! what Apple Music played.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use crowler_core::{Kind, Part};

use super::csv::Table;
use super::pack::Entry;
use super::spotify::Plays;
use super::{Desk, Set, calendar, cards, dates, google, pages, short, words};
use crate::recipe::is_picture;

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let ending = |x: &'static str| set.those(move |e| e.ending() == x);
    cards::read(&ending("vcf"), "iCloud", "addressbook://", desk)?;
    calendar::read(&ending("ics"), "iCloud", |_| "ical://".into(), desk)?;
    pages::bookmarks(&set.those(|e| e.ending() == "html" && e.start(400).to_uppercase().contains("NETSCAPE-BOOKMARK")), "iCloud", desk)?;
    google::mail(&ending("mbox"), "iCloud Mail", desk)?;
    notes(set, desk)?;
    photos(set, desk)?;
    music(set, desk)
}

/// A folder for each note, with its text and what is attached to it.
fn notes(set: &Set, desk: &mut Desk) -> Result<()> {
    let mut files: Vec<(&Entry, Vec<&Entry>)> = vec![];
    for r in &set.roots {
        let here = |e: &&Entry| format!("{}/{}", r.name, e.path).to_lowercase().split('/').any(|f| f.starts_with("icloud notes"));
        for e in r.files.iter().filter(here).filter(|e| e.ending() == "txt") {
            let beside: Vec<&Entry> = r.files.iter().filter(|f| f.folder() == e.folder()).collect();
            // several texts in one folder: whose the pictures are is not said
            let alone = beside.iter().filter(|f| f.ending() == "txt").count() == 1;
            files.push((e, if alone { beside.into_iter().filter(|f| f.ending() != "txt").collect() } else { vec![] }));
        }
    }
    let all: Vec<&Entry> = files.iter().flat_map(|(e, more)| std::iter::once(*e).chain(more.iter().copied())).collect();
    let Some(mut items) = desk.part("notes", &all)? else { return Ok(()) };
    for (e, more) in files {
        desk.file(e, |desk| {
            let said = e.text()?;
            // "Notes / Recipes / Bread / Bread.txt": the last folder is the note itself
            let above: Vec<&str> = e.folder().split('/').filter(|f| !f.is_empty() && !f.to_lowercase().starts_with("icloud notes") && *f != "Notes").collect();
            let folders = above.split_last().filter(|(last, _)| **last == e.stem()).map_or(above.as_slice(), |(_, f)| f);
            let mut f = items.make(Kind::Note, &short(&[&folders.join("/"), e.stem()]), e.stem());
            f.place = std::iter::once("iCloud Notes").chain(folders.iter().copied()).collect::<Vec<_>>().join(" / ");
            f.open = "notes://".into();
            f.modified = e.at;
            words(&mut f, &said);
            for a in more {
                match desk.picture(a) {
                    Some(media) => f.parts.push(Part::Picture { media, place: a.name().into(), words: e.stem().into(), page: false }),
                    None => words(&mut f, &format!("[{}]", a.name())),
                }
            }
            items.add(desk, f)
        })?;
    }
    items.end(desk);
    Ok(())
}

/// Photos, and tables that say when each was taken and which albums it is in.
fn photos(set: &Set, desk: &mut Desk) -> Result<()> {
    let about = set.those(|e| e.ending() == "csv" && e.name().starts_with("Photo Details"));
    let lists = set.those(|e| e.ending() == "csv" && e.folder_name() == "Albums");
    let pictures = set.those(|e| e.ending() != "csv" && ["Photos", "Recently Deleted"].contains(&e.folder_name()));
    let Some(mut items) = desk.part("photos", &if about.is_empty() { vec![] } else { [about.clone(), lists.clone(), pictures.clone()].concat() })? else { return Ok(()) };
    let mut albums: HashMap<String, Vec<String>> = HashMap::new();
    for e in &lists {
        desk.file(e, |_| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let name = if r.get("imgName").is_empty() { r.at(0) } else { r.get("imgName") };
                let all = albums.entry(name.into()).or_default();
                if !all.iter().any(|a| a == e.stem()) {
                    all.push(e.stem().into());
                }
            }
            Ok(())
        })?;
    }
    let files: HashMap<&str, &Entry> = pictures.iter().filter(|e| e.folder_name() == "Photos").rev().map(|e| (e.name(), *e)).collect();
    let mut seen = HashSet::new();
    for e in &about {
        desk.file(e, |desk| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let name = r.get("imgName");
                let yes = |c: &str| r.get(c).eq_ignore_ascii_case("yes");
                // what the user hid stays hidden
                let Some(file) = files.get(name).filter(|_| !yes("deleted") && !yes("hidden")) else { continue };
                let id = if r.get("fileChecksum").is_empty() { short(&[name]) } else { short(&[r.get("fileChecksum")]) };
                if !seen.insert(id.clone()) {
                    continue;
                }
                let photo = is_picture(std::path::Path::new(name));
                let mut f = items.make(if photo { Kind::Image } else { Kind::Video }, &id, name);
                let albums = albums.get(name).cloned().unwrap_or_default();
                f.place = albums.first().map_or("iCloud Photos".into(), |a| format!("iCloud Photos / {a}"));
                f.open = file.path_on_disk().map_or("https://www.icloud.com/photos/".into(), |p| p.to_string_lossy().into_owned());
                f.created = dates::loose(r.get("originalCreationDate"));
                f.starred = yes("favorite");
                match desk.picture(file) {
                    Some(media) => f.parts.push(Part::Picture { media, place: String::new(), words: albums.join("\n"), page: false }),
                    None => words(&mut f, &albums.join("\n")),
                }
                items.add(desk, f)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

fn music(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "csv" && e.name().contains("Play History Daily Tracks"));
    let Some(mut items) = desk.part("music", &files)? else { return Ok(()) };
    let mut plays = Plays::default();
    for e in &files {
        desk.file(e, |_| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                // "Artist - Title"
                let what = r.get("Track Description");
                let (by, title) = what.split_once(" - ").unwrap_or(("", what));
                let long = r.get("Play Duration Milliseconds").parse::<f64>().unwrap_or(0.0) >= 30_000.0;
                if let Some(day) = dates::day(r.get("Date Played"), true).filter(|_| long && !title.is_empty()) {
                    plays.day(title, by, day, r.get("Play Count").parse().unwrap_or(1).max(1));
                }
            }
            Ok(())
        })?;
    }
    plays.give("Apple Music", "https://music.apple.com/search?term=", &mut items, desk)?;
    items.end(desk);
    Ok(())
}
