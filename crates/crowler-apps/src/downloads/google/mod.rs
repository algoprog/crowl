//! Google Takeout. Folders, files and columns are named in the language of the account, so what a file is, is told by
//! what is in it; the names inside JSON files are always English.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use crowler_core::Kind;
use serde_json::Value;

use super::csv::Table;
use super::json::{each, id, list, text};
use super::pack::Entry;
use super::{Desk, Items, Set, dates, file_named, mark, short, words};
use crate::chats::{Chat, ME, Message};
use crate::mail::mbox;
use crate::{address, times};

mod activity;
mod photos;

/// What a file is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Notes,
    Tasks,
    Chats,
    Places,
    Activity,
    Photos,
    Bookmarks,
    Lists,
    Playlists,
    Comments,
    Calendar,
    Contacts,
    Mail,
    Nothing,
}

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let mut all: Vec<(What, &Entry)> = vec![];
    for r in &set.roots {
        // in folders with thousands of files of one kind, a look at the first is enough
        let mut folders: HashMap<&str, What> = HashMap::new();
        let mut kinds = vec![];
        for e in &r.files {
            let kind = match e.ending().as_str() {
                "ics" => What::Calendar,
                "vcf" => What::Contacts,
                "mbox" => What::Mail,
                "json" => match folders.get(e.folder()) {
                    Some(w @ (What::Notes | What::Photos)) => *w,
                    _ => {
                        let w = json(e);
                        folders.insert(e.folder(), w);
                        w
                    }
                },
                // the page of a note, beside the note itself
                "html" if r.find(&format!("{}/{}.json", e.folder(), e.stem())).is_some() => What::Nothing,
                "html" if e.path.contains('/') => page(e),
                "csv" => table(e),
                _ => What::Nothing,
            };
            kinds.push((kind, e));
        }
        // the file about an album says nothing of pictures: its folder does
        all.extend(kinds.into_iter().map(|(k, e)| (if k == What::Nothing && e.ending() == "json" && folders.get(e.folder()) == Some(&What::Photos) { What::Photos } else { k }, e)).filter(|(k, _)| *k != What::Nothing));
    }
    let of = |w: What| all.iter().filter(|(k, _)| *k == w).map(|(_, e)| *e).collect::<Vec<_>>();

    notes(set, &of(What::Notes), desk)?;
    tasks(&of(What::Tasks), desk)?;
    chats(set, desk)?;
    let titles = activity::read(&of(What::Activity), &[of(What::Playlists), of(What::Comments)].concat(), desk)?;
    playlists(&of(What::Playlists), &titles, desk)?;
    comments(&of(What::Comments), &titles, desk)?;
    places(&of(What::Places), desk)?;
    lists(&of(What::Lists), desk)?;
    super::pages::bookmarks(&of(What::Bookmarks), "Chrome", desk)?;
    super::cards::read(&of(What::Contacts), "Google Contacts", "https://contacts.google.com/", desk)?;
    super::calendar::read(
        &of(What::Calendar),
        "Google Calendar",
        |at| at.and_then(|t| jiff::Timestamp::from_millisecond(t).ok()).map_or("https://calendar.google.com/".into(), |t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("https://calendar.google.com/calendar/r/day/%Y/%-m/%-d").to_string()),
        desk,
    )?;
    photos::read(set, &of(What::Photos), desk)?;
    mail(&of(What::Mail), "Gmail", desk)
}

fn json(e: &Entry) -> What {
    let s = e.start(4000);
    let has = |all: &[&str]| all.iter().all(|w| s.contains(w));
    match () {
        _ if has(&["tasks#taskLists"]) => What::Tasks,
        _ if has(&["\"photoTakenTime\""]) => What::Photos,
        _ if has(&["\"isTrashed\""]) || has(&["\"userEditedTimestampUsec\""]) => What::Notes,
        _ if matches!(e.name(), "messages.json" | "group_info.json" | "user_info.json") => What::Chats,
        _ if has(&["\"FeatureCollection\""]) => What::Places,
        _ if has(&["\"header\"", "\"title\"", "\"time\""]) => What::Activity,
        _ => What::Nothing,
    }
}

fn page(e: &Entry) -> What {
    let s = e.start(3000);
    if s.contains("NETSCAPE-Bookmark-file") {
        return What::Bookmarks;
    }
    // the page starts with a hundred thousand letters about how it looks
    if s.contains("<title>My Activity") || s.contains("mdl-") || e.size > 20_000 && s.contains("<style") && e.start(600_000).contains("outer-cell") { What::Activity } else { What::Nothing }
}

fn table(e: &Entry) -> What {
    let Ok(t) = Table::open(e) else { return What::Nothing };
    let head: Vec<&str> = t.head.iter().map(String::as_str).collect();
    let youtube = e.path.to_lowercase().contains("youtube");
    match head.first() {
        Some(_) if !youtube && head.len() >= 3 && head[1..].contains(&"url") => What::Lists,
        Some(first) if youtube && head.len() == 2 && first.contains("video") => What::Playlists,
        Some(_) if youtube && head.len() >= 6 && e.start(6000).contains("{\"\"text\"\":") => What::Comments,
        _ => What::Nothing,
    }
}

fn whole(e: &Entry) -> Result<Value> {
    serde_json::from_reader(e.lines()?).map_err(|_| anyhow::anyhow!("it is damaged, or not in the form expected"))
}

fn notes(set: &Set, files: &[&Entry], desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("notes", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            let n = whole(e)?;
            if n["isTrashed"] == true || !n.is_object() {
                return Ok(());
            }
            let edited = n["userEditedTimestampUsec"].as_f64().and_then(times::unix);
            let created = n["createdTimestampUsec"].as_f64().and_then(times::unix);
            let mut said = text(&n, "/textContent").to_string();
            for l in list(&n, "/listContent") {
                said.push_str(&format!("\n{} {}", if l["isChecked"] == true { "[x]" } else { "[ ]" }, text(l, "/text")));
            }
            let title = [text(&n, "/title"), said.trim()].into_iter().find(|t| !t.is_empty()).unwrap_or("Note");
            // the time a note was made is the only thing about it that never changes
            let name = created.map_or_else(|| short(&[e.stem()]), |c| id(&n, "/createdTimestampUsec") + if c == 0 { "-" } else { "" });
            let mut f = items.make(Kind::Note, &name, title);
            f.place = "Google Keep".into();
            f.open = "https://keep.google.com/".into();
            f.created = created.or(edited);
            f.modified = edited;
            f.starred = n["isPinned"] == true;
            f.people = list(&n, "/sharees").iter().map(|s| text(s, "/email").to_string()).filter(|s| !s.is_empty()).collect();
            words(&mut f, &said);
            for a in list(&n, "/annotations") {
                words(&mut f, &[text(a, "/title"), text(a, "/description"), text(a, "/url")].join("\n"));
            }
            for a in list(&n, "/attachments") {
                let path = text(a, "/filePath");
                let near = |p: &str| set.find(&format!("{}/{p}", e.folder()));
                // the note may say "jpeg" where the file is "jpg"
                let file = near(path).or_else(|| path.rsplit_once('.').and_then(|(s, _)| ["jpg", "jpeg", "png", "gif", "webp"].iter().find_map(|x| near(&format!("{s}.{x}")))));
                match file.and_then(|p| desk.picture(p)) {
                    Some(media) => f.parts.push(crowler_core::Part::Picture { media, place: String::new(), words: String::new(), page: false }),
                    None => words(&mut f, &file_named(path)),
                }
            }
            let labels: Vec<&str> = list(&n, "/labels").iter().map(|l| text(l, "/name")).filter(|l| !l.is_empty()).collect();
            if !labels.is_empty() {
                f.extra.insert("tags".into(), labels.into());
            }
            items.add(desk, f)
        })?;
    }
    items.end(desk);
    Ok(())
}

fn tasks(files: &[&Entry], desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("tasks", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            for l in list(&whole(e)?, "/items") {
                for t in list(l, "/items") {
                    let title = text(t, "/title");
                    if t["deleted"] == true || title.is_empty() && text(t, "/notes").is_empty() {
                        continue;
                    }
                    let mut f = items.make(Kind::Task, &id(t, "/id"), if title.is_empty() { "Task" } else { title });
                    f.place = format!("Google Tasks / {}", text(l, "/title"));
                    f.open = "https://tasks.google.com/".into();
                    f.created = times::json(&t["created"]).or_else(|| times::json(&t["updated"]));
                    f.modified = times::json(&t["updated"]);
                    f.starred = t["starred"] == true;
                    words(&mut f, text(t, "/notes"));
                    f.extra.insert("status".into(), if text(t, "/status") == "completed" { "done" } else { "open" }.into());
                    // the day is written as midnight in UTC, whatever the user's clock says
                    let due = text(t, "/due").get(..10).and_then(times::written).or_else(|| times::json(&t["scheduled_time"][0]["start"]));
                    if let Some(due) = due {
                        f.extra.insert("due".into(), due.into());
                    }
                    items.add(desk, f)?;
                }
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

fn chats(set: &Set, desk: &mut Desk) -> Result<()> {
    let mut groups: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    let mut me: Vec<String> = vec![];
    for e in set.files() {
        match e.name() {
            "messages.json" => groups.entry(e.folder_name().into()).or_default().insert(0, e),
            "group_info.json" => groups.entry(e.folder_name().into()).or_default().push(e),
            // the only person with a file is the one whose data it is
            "user_info.json" => {
                if let Ok(v) = whole(e) {
                    me.extend([text(&v, "/user/email"), text(&v, "/user/name")].into_iter().filter(|s| !s.is_empty()).map(str::to_string));
                }
            }
            _ => {}
        }
    }
    groups.retain(|_, files| files.iter().any(|e| e.name() == "messages.json" && e.start(4000).contains("\"messages\"")));
    for (folder, files) in groups {
        desk.go_on()?;
        let key = format!("google chat {folder}");
        let mark = format!("{} {}", mark(&files), me.first().map_or("", String::as_str));
        if desk.ledger.same(&key, &mark) {
            continue;
        }
        let mine = |who: &Value| me.iter().any(|m| m == text(who, "/email") || text(who, "/email").is_empty() && m == text(who, "/name"));
        let (mut people, mut name): (Vec<String>, String) = (vec![], String::new());
        for e in files.iter().filter(|e| e.name() == "group_info.json") {
            let Ok(v) = whole(e) else { continue };
            if name.is_empty() {
                name = text(&v, "/name").into();
            }
            for p in list(&v, "/members").iter().filter(|p| !mine(p)) {
                let n = [text(p, "/name"), text(p, "/email")].into_iter().find(|n| !n.is_empty()).unwrap_or("").to_string();
                if !n.is_empty() && !people.contains(&n) {
                    people.push(n);
                }
            }
        }
        let (mut messages, mut broken) = (vec![], false);
        for e in files.iter().filter(|e| e.name() == "messages.json") {
            let mut all = vec![];
            let read = each(e.lines()?, &mut |k, m| {
                if k == "messages" {
                    all.push(m);
                }
                Ok(())
            });
            for m in &all {
                if text(m, "/message_state") == "DELETED" {
                    continue;
                }
                let who = &m["creator"];
                let from = [text(who, "/name"), text(who, "/email")].into_iter().find(|n| !n.is_empty()).unwrap_or("Someone");
                let date = text(m, "/created_date");
                let mut got = Message { at: dates::loose(date).unwrap_or(0), who: if mine(who) { ME.into() } else { from.into() }, text: text(m, "/text").into(), ..Default::default() };
                got.id = [text(m, "/message_id").to_string(), short(&[date, from, &got.text])].into_iter().find(|i| !i.is_empty()).unwrap_or_default();
                for a in list(m, "/attached_files") {
                    let name = text(a, "/export_name");
                    let on_disk = name.replace(['?', ':', '*', '"', '<', '>', '|', '&', '=', '%'], "_");
                    let file = [name, &on_disk].into_iter().find_map(|n| set.find(&format!("{}/{n}", e.folder())));
                    match file.and_then(|f| desk.picture(f)) {
                        Some(p) => got.pictures.push((p, std::mem::take(&mut got.text))),
                        None => got.text = format!("{}\n[{}]", got.text, [text(a, "/original_name"), name].into_iter().find(|n| !n.is_empty()).unwrap_or("file")).trim().into(),
                    }
                }
                messages.push(got);
            }
            if let Err(why) = read {
                desk.unread(e, &why);
                broken = true;
            }
        }
        if broken && messages.is_empty() {
            desk.ledger.failed(&key);
            continue;
        }
        let (space, number) = folder.split_once(' ').unwrap_or(("", &folder));
        let one = space == "DM" || people.len() == 1 && name.is_empty();
        let name = if name.is_empty() { people.join(", ") } else { name };
        let open = format!("https://chat.google.com/{}/{number}", if space == "DM" { "dm" } else { "room" });
        let chat = Chat { id: key, name: if name.is_empty() { "Google Chat".into() } else { name }, group: !one, people, open, place: "Google Chat".into() };
        desk.chat(&chat, if broken { "" } else { &mark }, messages)?;
    }
    Ok(())
}

fn video(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// A list of videos has only their numbers: titles come from the history of what was watched.
fn playlists(files: &[&Entry], titles: &HashMap<String, String>, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("playlists", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            let name = e.stem().trim_end_matches("-videos").trim().to_string();
            let mut f = items.make(Kind::Page, &short(&[&name]), &name);
            let mut t = Table::open(e)?;
            let (mut lines, mut count) = (vec![], 0);
            while let Some(r) = t.next()? {
                count += 1;
                let at = times::written(r.at(1));
                f.created = [f.created, at].into_iter().flatten().min();
                f.modified = f.modified.max(at);
                if let Some(t) = titles.get(r.at(0)) {
                    lines.push(t.clone());
                }
                if count == 1 {
                    f.open = video(r.at(0));
                }
            }
            f.place = "YouTube playlists".into();
            f.starred = true;
            words(&mut f, &lines.join("\n"));
            f.extra.insert("videos".into(), count.into());
            if count > 0 { items.add(desk, f) } else { Ok(()) }
        })?;
    }
    items.end(desk);
    Ok(())
}

/// Comments and what was written in live chats. The columns are in the user's language, their order is not.
fn comments(files: &[&Entry], titles: &HashMap<String, String>, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("comments", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let said = r.cells.iter().find(|c| c.trim_start().starts_with("{\"text\"") || c.contains("takeoutSegments")).map(|c| segments(c)).unwrap_or_default();
                if said.trim().is_empty() {
                    continue;
                }
                let mut f = items.make(Kind::Post, r.at(0), &said);
                f.place = "YouTube comments".into();
                f.author = "Me".into();
                f.created = r.cells.iter().find_map(|c| times::written(c).filter(|_| c.len() > 15));
                // "Video ID" is a cell with eleven letters
                if let Some(v) = r.cells.iter().skip(1).map(|c| c.trim()).find(|c| c.len() == 11 && !c.contains([' ', '.', ':'])) {
                    f.open = if r.at(0).len() > 15 && !r.at(0).contains(' ') { format!("{}&lc={}", video(v), r.at(0)) } else { video(v) };
                    if let Some(t) = titles.get(v) {
                        words(&mut f, &format!("On: {t}"));
                    }
                }
                f.parts.insert(0, crowler_core::Part::text(said));
                items.add(desk, f)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

/// `{"text":"Look at "},{"text":"0:42","videoLink":…}`, one after the other and without a list around them.
fn segments(s: &str) -> String {
    let s = s.replace('\n', "\\n");
    let of = |v: &Value| text(v, "/text").to_string();
    serde_json::from_str::<Vec<Value>>(&format!("[{s}]"))
        .map(|all| all.iter().map(|v| if v["takeoutSegments"].is_array() { list(v, "/takeoutSegments").iter().map(of).collect() } else { of(v) }).collect())
        .unwrap_or_default()
}

/// Places in Maps that were saved with a star, and reviews.
fn places(files: &[&Entry], desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("places", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            each(e.lines()?, &mut |k, v| {
                if k != "features" {
                    return Ok(());
                }
                let p = &v["properties"];
                // the names of the fields changed in 2023
                let get = |all: &[&str]| all.iter().map(|a| text(p, a)).find(|s| !s.is_empty()).unwrap_or("").to_string();
                let link = get(&["/google_maps_url", "/Google Maps URL"]);
                let name = get(&["/location/name", "/Title", "/Location/Business Name", "/name"]);
                let where_ = get(&["/location/address", "/Location/Address", "/address"]);
                let review = get(&["/review_text_published", "/Review Comment"]);
                let named = [&name, &where_].into_iter().find(|n| !n.is_empty()).cloned().or_else(|| asked(&link, "q"));
                let Some(title) = named else { return Ok(()) };
                let mut f = items.make(Kind::Bookmark, &short(&[if link.is_empty() { &title } else { &link }]), &title);
                f.place = "Google Maps".into();
                f.open = link;
                f.created = times::json(&p["date"]).or_else(|| times::json(&p["Published"]));
                f.starred = review.is_empty();
                words(&mut f, &format!("{where_}\n{review}"));
                if let Some(stars) = p.get("five_star_rating_published").or(p.get("Star Rating")).filter(|s| s.is_number()) {
                    f.extra.insert("rating".into(), stars.clone());
                }
                let at = (&v["geometry"]["coordinates"][1], &v["geometry"]["coordinates"][0]);
                if let (Some(lat), Some(lon)) = (at.0.as_f64(), at.1.as_f64()) && (lat, lon) != (0.0, 0.0) {
                    f.extra.insert("lat".into(), lat.into());
                    f.extra.insert("lon".into(), lon.into());
                }
                items.add(desk, f)
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

/// What an address asks for: "fern" of "…/search?q=fern".
fn asked(address: &str, what: &str) -> Option<String> {
    url::Url::parse(address).ok()?.query_pairs().find(|(k, _)| k == what).map(|(_, v)| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Lists of saved places and links: a table each, named as the list is.
fn lists(files: &[&Entry], desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("saved", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                // the title and the note come first, in every language
                let (title, note, link) = (r.at(0), r.at(1), r.get("URL"));
                let Some(a) = address::clean(link) else { continue };
                let mut f = items.make(Kind::Bookmark, &short(&[e.stem(), &a.key]), if title.is_empty() { &a.address } else { title });
                f.place = format!("Google saved / {}", e.stem());
                f.open = a.address;
                f.starred = true;
                words(&mut f, &format!("{note}\n{}", r.get("Comment|Kommentar|Comentario|Commentaire")));
                items.add(desk, f)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

/// Mailboxes, message by message: a mail that did not change costs only a look at its bytes.
pub fn mail(files: &[&Entry], app: &str, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("mail", files)? else { return Ok(()) };
    for e in files {
        // "All mail Including Spam and Trash" is not a folder anyone made
        let mailbox = if e.stem().len() > 30 || e.stem().eq_ignore_ascii_case("mbox") { app.to_string() } else { format!("{app} / {}", e.stem()) };
        desk.file(e, |desk| {
            let key = items.key.clone();
            mbox::each(e.lines()?, &mut |from, raw| {
                desk.go_on()?;
                if let Some(one) = mbox::one(&key, &mailbox, from, raw) {
                    items.mail(desk, one, from, raw)?;
                }
                Ok(())
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

impl Items {
    fn mail(&mut self, desk: &mut Desk, one: mbox::One, from: &str, raw: &[u8]) -> Result<()> {
        if self.since.is_some_and(|s| one.at.is_some_and(|a| a < s)) || !self.seen.insert(one.ext.clone()) {
            return Ok(());
        }
        let ext = one.ext.clone();
        if crowler_core::source::Sink::version(&mut desk.out, &ext).is_some_and(|v| v == one.version) {
            crowler_core::source::Sink::same(&mut desk.out, &ext);
        } else if let Some(f) = one.read(from, raw, &mut desk.out)? {
            crowler_core::source::Sink::put(&mut desk.out, f)?;
        } else {
            return Ok(());
        }
        self.names.push(ext);
        Ok(())
    }
}
