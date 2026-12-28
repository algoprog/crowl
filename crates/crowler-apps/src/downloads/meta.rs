//! Instagram and Facebook, which come in the same form: messages, posts, comments and what was saved, as JSON.
//!
//! Two oddities. Texts are UTF-8 whose bytes were each written as a character ("â\u{80}\u{a6}" for "…"). And many names
//! of fields are in the language of the account, so fields are told by what is in them where that can be done.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use crowler_core::{Found, Kind, Media, Millis, Part};
use serde_json::Value;

use super::json::{each, list, text};
use super::pack::Entry;
use super::recognise::Service;
use super::{Desk, Items, Set, file_named, mark, short, words};
use crate::chats::{Chat, ME, Message};
use crate::{text as words_of, times};

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let me = owner(set);
    chats(set, &me, desk)?;
    if desk.service == Service::Instagram {
        instagram(set, &me, desk)
    } else {
        facebook(set, &me, desk)
    }
}

/// The text as it was written.
fn mend(s: &str) -> String {
    if s.is_ascii() {
        return s.into();
    }
    let bytes: Option<Vec<u8>> = s.chars().map(|c| u8::try_from(u32::from(c)).ok()).collect();
    match bytes.map(String::from_utf8) {
        Some(Ok(right)) => right,
        // cut off in the middle of a character; or it was right already
        Some(Err(e)) if e.as_bytes().len().saturating_sub(e.utf8_error().valid_up_to()) < 4 && e.utf8_error().valid_up_to() > 0 && e.utf8_error().error_len().is_none() => String::from_utf8_lossy(&e.as_bytes()[..e.utf8_error().valid_up_to()]).into_owned(),
        _ => s.into(),
    }
}

/// All texts of a value, mended.
fn mended(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(mend(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(mended).collect()),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (mend(&k), mended(v))).collect()),
        v => v,
    }
}

fn whole(e: &Entry) -> Option<Value> {
    serde_json::from_reader(e.lines().ok()?).ok().map(mended)
}

/// The user, as these files name them.
#[derive(Default)]
struct Owner {
    /// The name in chats.
    name: String,
    /// The name in addresses, on Instagram.
    handle: String,
}

fn owner(set: &Set) -> Owner {
    let mut o = Owner::default();
    for e in set.files().filter(|e| matches!(e.name(), "personal_information.json" | "profile_information.json")) {
        let Some(v) = whole(e) else { continue };
        for key in ["profile_v2", "profile"] {
            let n = text(&v[key], "/name/full_name");
            if o.name.is_empty() && !n.is_empty() {
                o.name = n.into();
            }
        }
        // Instagram: "Name", "Username" and others, as the language has them
        if let Some(all) = v.pointer("/profile_user/0/string_map_data").and_then(Value::as_object) {
            let value = |names: &[&str]| all.iter().find(|(k, _)| names.iter().any(|n| k.eq_ignore_ascii_case(n))).map(|(_, v)| text(v, "/value").to_string()).unwrap_or_default();
            if o.name.is_empty() {
                o.name = value(&["Name", "Nombre", "Nom", "Nome", "Naam", "Имя"]);
            }
            if o.handle.is_empty() {
                o.handle = value(&["Username", "Benutzername", "Nombre de usuario", "Nom d’utilisateur", "Nom d'utilisateur", "Nome utente", "Nome de usuário", "Gebruikersnaam"]);
            }
        }
    }
    if o.name.is_empty() {
        o.name = in_most_chats(set).unwrap_or_default();
    }
    o
}

/// Whoever is in more chats than anyone else.
fn in_most_chats(set: &Set) -> Option<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut threads = std::collections::HashSet::new();
    for e in set.files().filter(|e| is_chat(e)) {
        if !threads.insert(e.folder().to_string()) || threads.len() > 400 {
            continue;
        }
        let mut people = vec![];
        // the people come first in the file: no need to read on
        let _ = each(e.lines().ok()?, &mut |k, v| {
            if k == "participants" {
                people.push(person(&v));
            } else if !people.is_empty() {
                anyhow::bail!("enough");
            }
            Ok(())
        });
        for p in people {
            *count.entry(p).or_default() += 1;
        }
    }
    let best = count.iter().max_by_key(|(_, n)| **n).map(|(p, n)| (p.clone(), *n))?;
    // with one chat, or two people in as many, nobody can tell
    (count.values().filter(|n| **n == best.1).count() == 1).then_some(best.0)
}

fn person(v: &Value) -> String {
    mend(v.as_str().unwrap_or(text(v, "/name")))
}

/// A part of a chat. Chats that are encrypted end to end come in a download of their own, a file each in one folder.
fn is_chat(e: &Entry) -> bool {
    if e.ending() != "json" {
        return false;
    }
    let p = format!("/{}", e.path);
    if e.name().starts_with("message_") && p.contains("/messages/") {
        return !p.contains("/filtered_threads/");
    }
    p.matches('/').count() == 1 || p.starts_with("/messages/") && p.matches('/').count() == 2
}

/// The number at the end of "anali_10158888888", which stays when a person takes another name.
fn number(thread: &str) -> &str {
    thread.rsplit_once('_').map(|(_, n)| n).filter(|n| n.len() > 4 && n.bytes().all(|b| b.is_ascii_digit())).unwrap_or(thread)
}

fn chats(set: &Set, me: &Owner, desk: &mut Desk) -> Result<()> {
    let mut threads: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    for e in set.files().filter(|e| is_chat(e)) {
        let name = if e.name().starts_with("message_") { number(e.folder_name()).to_string() } else { format!("encrypted {}", number(e.stem())) };
        threads.entry(name).or_default().push(e);
    }
    let app = desk.service.name();
    for (thread, files) in threads {
        desk.go_on()?;
        let key = format!("{} {thread}", desk.service.key());
        let mark = format!("{} {}", mark(&files), me.name);
        if desk.ledger.same(&key, &mark) {
            continue;
        }
        let (mut title, mut people, mut messages, mut broken, mut told) = (String::new(), vec![], vec![], false, false);
        for e in &files {
            let mut all: Vec<Value> = vec![];
            let read = each(e.lines()?, &mut |k, v| {
                match k {
                    "participants" => {
                        let p = person(&v);
                        if !p.is_empty() && !people.contains(&p) {
                            people.push(p);
                        }
                    }
                    "title" | "threadName" if title.is_empty() => {
                        let t = mend(v.as_str().unwrap_or(""));
                        title = if k == "threadName" { t.strip_suffix(&format!("_{}", number(&t))).map_or(t.clone(), str::to_string) } else { t };
                    }
                    "messages" => all.push(mended(v)),
                    _ => {}
                }
                Ok(())
            });
            for m in &all {
                messages.extend(message(m, e, set, &me.name, desk));
            }
            // files beside the chats that are something else are not in this form at all
            if let Err(why) = read && e.name().starts_with("message_") {
                desk.unread(e, &why);
                broken = true;
            }
            told |= !all.is_empty();
        }
        if broken && !told {
            desk.ledger.failed(&key);
            continue;
        }
        let group = people.len() > 2;
        people.retain(|p| *p != me.name);
        let open = if desk.service == Service::Instagram { "https://www.instagram.com/direct/inbox/".into() } else { format!("https://www.facebook.com/messages/t/{}", thread.trim_start_matches("encrypted ")) };
        let name = if title.is_empty() { people.join(", ") } else { title };
        let chat = Chat { id: key, name: if name.is_empty() { format!("{app} chat") } else { name }, group, people, open, place: app.into() };
        desk.chat(&chat, if broken { "" } else { &mark }, messages)?;
    }
    Ok(())
}

fn message(m: &Value, e: &Entry, set: &Set, me: &str, desk: &mut Desk) -> Option<Message> {
    if m["is_unsent"] == true || m["isUnsent"] == true {
        return None;
    }
    let who = [text(m, "/sender_name"), text(m, "/senderName")].concat();
    let at = times::json(&m["timestamp_ms"]).or_else(|| times::json(&m["timestamp"])).unwrap_or(0);
    let said = [text(m, "/content"), text(m, "/text")].concat();
    // what the app itself writes about a heart
    if said == "Liked a message" || said.starts_with("Reacted ") && said.ends_with(" to your message") {
        return None;
    }
    let mut lines = vec![said.clone()];
    let mut got = Message { at, who: if who == me && !me.is_empty() { ME.into() } else { who.clone() }, ..Default::default() };
    let mut first = String::new();
    for key in ["photos", "gifs", "videos", "audio_files", "files", "media"] {
        for f in list(m, &format!("/{key}")) {
            let uri = text(f, "/uri");
            if first.is_empty() {
                first = uri.into();
            }
            match media(uri, e, set, desk) {
                Some(p) => got.pictures.push((p, String::new())),
                None => lines.push(file_named(uri)),
            }
        }
    }
    for at in ["/share/share_text", "/share/link"] {
        let s = text(m, at);
        if !said.contains(s) {
            lines.push(s.into());
        }
    }
    // the words go with the picture they came with
    lines.retain(|l| !l.trim().is_empty());
    got.text = lines.join("\n");
    if got.pictures.len() == 1 {
        got.pictures[0].1 = std::mem::take(&mut got.text);
    }
    got.id = short(&[&at.to_string(), &who, &said, &first]);
    Some(got)
}

/// A picture by the address it has in the download: from its top, or from the file that names it.
fn media(uri: &str, e: &Entry, set: &Set, desk: &mut Desk) -> Option<Media> {
    if uri.is_empty() || uri.starts_with("http") {
        return None;
    }
    let uri = uri.trim_start_matches("./");
    // from the top of the download, or from one of the folders the file is in
    let mut folder = e.folder();
    let mut f = set.find(uri);
    while f.is_none() && !folder.is_empty() {
        f = set.find(&format!("{folder}/{uri}"));
        folder = folder.rsplit_once('/').map_or("", |(above, _)| above);
    }
    desk.picture(f?)
}

/// Pictures and names of videos of a post.
fn show(f: &mut Found, m: &Value, e: &Entry, set: &Set, desk: &mut Desk) {
    let uri = text(m, "/uri");
    let caption = [text(m, "/title"), text(m, "/description")].into_iter().find(|s| !s.is_empty()).unwrap_or("");
    match media(uri, e, set, desk) {
        Some(media) => f.parts.push(Part::Picture { media, place: String::new(), words: caption.into(), page: false }),
        None => words(f, &format!("{caption}\n{}", file_named(uri))),
    }
}

fn instagram(set: &Set, me: &Owner, desk: &mut Desk) -> Result<()> {
    let author = if me.name.is_empty() { &me.handle } else { &me.name };
    let page = if me.handle.is_empty() { "https://www.instagram.com/".to_string() } else { format!("https://www.instagram.com/{}/", me.handle) };

    let files = set.named(&["posts", "stories", "reels", "igtv_videos", "archived_posts", "profile_photos", "other_content"], &["json"]);
    if let Some(mut items) = desk.part("posts", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let v = mended(v);
                    let one = [v.clone()];
                    let media = if v["media"].is_array() { list(&v, "/media") } else { &one };
                    let Some(first) = media.first().filter(|m| !text(m, "/uri").is_empty()) else { return Ok(()) };
                    let at = times::json(&v["creation_timestamp"]).or_else(|| times::json(&first["creation_timestamp"]));
                    let said = [text(&v, "/title"), text(first, "/title")].into_iter().find(|s| !s.is_empty()).unwrap_or("");
                    let name = text(first, "/uri").rsplit('/').next().unwrap_or("");
                    let mut f = items.make(Kind::Post, &short(&[&at.unwrap_or(0).to_string(), name]), if said.is_empty() { "Instagram post" } else { said });
                    f.place = "Instagram".into();
                    f.author = author.clone();
                    f.open = page.clone();
                    f.created = at;
                    words(&mut f, said);
                    for m in media {
                        // the caption is in the text already
                        let mut m = m.clone();
                        if media.len() == 1 || text(&m, "/title") == said {
                            m["title"] = Value::Null;
                        }
                        show(&mut f, &m, e, set, desk);
                    }
                    items.add(desk, f)
                })
            })?;
        }
        items.end(desk);
    }

    let files = set.those(|e| e.ending() == "json" && (e.stem().starts_with("post_comments") || e.stem().starts_with("reels_comments") || e.stem() == "hype" || e.name() == "comments.json"));
    if let Some(mut items) = desk.part("comments", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let facts = facts(&mended(v));
                    // what was said, and whose picture it is about
                    let (owner, said): (Vec<&Fact>, Vec<&Fact>) = facts.iter().filter(|f| !f.value.is_empty()).partition(|f| f.name.to_lowercase().contains("owner"));
                    let mut said: Vec<&str> = said.iter().map(|f| f.value.as_str()).collect();
                    said.sort_by_key(|s| std::cmp::Reverse((!is_handle(s), s.len())));
                    let owner = owner.first().map(|f| f.value.as_str()).or(said.get(1).copied().filter(|s| is_handle(s))).unwrap_or("");
                    let Some(said) = said.first() else { return Ok(()) };
                    let at = facts.iter().find_map(|f| f.at);
                    let mut f = items.make(Kind::Post, &short(&[&at.unwrap_or(0).to_string(), said]), said);
                    f.place = "Instagram comments".into();
                    f.author = author.clone();
                    f.created = at;
                    f.open = if owner.is_empty() { page.clone() } else { format!("https://www.instagram.com/{owner}/") };
                    if !owner.is_empty() {
                        f.people.push(owner.into());
                    }
                    words(&mut f, said);
                    items.add(desk, f)
                })
            })?;
        }
        items.end(desk);
    }

    let files = set.named(&["saved_posts", "saved_collections"], &["json"]);
    if let Some(mut items) = desk.part("saved", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let v = mended(v);
                    let facts = facts(&v);
                    let Some(link) = facts.iter().find(|f| f.link.starts_with("http")) else { return Ok(()) };
                    let who = [text(&v, "/title").to_string()].into_iter().chain(facts.iter().map(|f| f.value.clone())).find(|s| is_handle(s)).unwrap_or_default();
                    let said = facts.iter().map(|f| f.value.as_str()).filter(|s| !is_handle(s) && !s.starts_with("http")).max_by_key(|s| s.len()).unwrap_or("");
                    let title = match (who.as_str(), said) {
                        ("", "") => "Saved on Instagram".to_string(),
                        (w, "") => format!("Saved post by {w}"),
                        (_, s) => s.to_string(),
                    };
                    let mut f = items.make(Kind::Bookmark, link.link.trim_end_matches('/').rsplit('/').next().unwrap_or(""), &title);
                    f.place = "Instagram saved".into();
                    f.open = link.link.clone();
                    f.created = facts.iter().find_map(|f| f.at);
                    f.starred = true;
                    f.author = who.clone();
                    if !who.is_empty() {
                        f.people.push(who);
                    }
                    words(&mut f, said);
                    items.add(desk, f)
                })
            })?;
        }
        items.end(desk);
    }
    Ok(())
}

fn is_handle(s: &str) -> bool {
    !s.is_empty() && s.len() <= 30 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
}

/// One thing Instagram says: a name in the user's language, and a text, an address or a time.
struct Fact {
    name: String,
    value: String,
    link: String,
    at: Option<Millis>,
}

/// The facts of an item in any of the forms Instagram has used: `string_map_data`, `string_list_data`, `label_values`.
fn facts(v: &Value) -> Vec<Fact> {
    fn within(name: &str, v: &Value, all: &mut Vec<Fact>) {
        match v {
            Value::Array(a) => a.iter().for_each(|v| within(name, v, all)),
            Value::Object(o) => {
                let name = o.get("label").or(o.get("title")).and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(name);
                let get = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                let at = o.get("timestamp").or(o.get("timestamp_value")).and_then(times::json);
                let fact = Fact { name: name.into(), value: get("value"), link: get("href"), at };
                if !fact.value.is_empty() || !fact.link.is_empty() || at.is_some() {
                    all.push(fact);
                }
                o.iter().filter(|(_, v)| v.is_object() || v.is_array()).for_each(|(k, v)| within(k, v, all));
            }
            _ => {}
        }
    }
    let mut all = vec![];
    within("", v, &mut all);
    all
}

fn facebook(set: &Set, me: &Owner, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| {
        let n = e.stem();
        e.ending() == "json" && (n.starts_with("your_posts") || n == "group_posts_and_comments" || n.starts_with("your_uncategorized_photos") || n == "your_videos" || n == "your_photos" || e.folder().ends_with("posts/album") || e.folder().ends_with("photos_and_videos/album"))
    });
    if let Some(mut items) = desk.part("posts", &files)? {
        for e in &files {
            // an album says its name beside its pictures
            let album = if e.folder().ends_with("/album") { whole(e).map(|v| text(&v, "/name").to_string()).unwrap_or_default() } else { String::new() };
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let v = mended(v);
                    match () {
                        _ if v["uri"].is_string() => photo(&v, &album, e, set, me, &mut items, desk),
                        _ if v["timestamp"].is_number() => post(&v, e, set, me, &mut items, desk),
                        _ => Ok(()),
                    }
                })
            })?;
        }
        items.end(desk);
    }

    let files = set.those(|e| e.ending() == "json" && matches!(e.stem(), "comments" | "your_comments_in_groups"));
    if let Some(mut items) = desk.part("comments", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let v = mended(v);
                    let Some(c) = list(&v, "/data").iter().map(|d| &d["comment"]).find(|c| !text(c, "/comment").is_empty()) else { return Ok(()) };
                    let said = text(c, "/comment");
                    let at = times::json(&c["timestamp"]).or_else(|| times::json(&v["timestamp"]));
                    let mut f = items.make(Kind::Post, &short(&[&at.unwrap_or(0).to_string(), said]), said);
                    let group = text(c, "/group");
                    f.place = if group.is_empty() { "Facebook comments".into() } else { group.into() };
                    f.author = me.name.clone();
                    f.open = "https://www.facebook.com/me/allactivity".into();
                    f.created = at;
                    words(&mut f, said);
                    // "Ana Li commented on Bo Chen's post."
                    words(&mut f, text(&v, "/title"));
                    items.add(desk, f)
                })
            })?;
        }
        items.end(desk);
    }

    let files = set.named(&["your_saved_items", "saved_items", "collections"], &["json"]);
    if let Some(mut items) = desk.part("saved", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, v| {
                    let v = mended(v);
                    let at = times::json(&v["timestamp"]);
                    for d in list(&v, "/attachments").iter().flat_map(|a| list(a, "/data")) {
                        let link = &d["external_context"];
                        let (name, url) = (text(link, "/name"), text(link, "/url"));
                        let name = [name, text(d, "/media/title"), text(d, "/media/description"), text(d, "/name")].into_iter().find(|n| !n.is_empty()).unwrap_or(url);
                        if name.is_empty() {
                            continue;
                        }
                        let mut f = items.make(Kind::Bookmark, &short(&[if url.is_empty() { name } else { url }]), name);
                        f.place = "Facebook saved".into();
                        f.open = if url.is_empty() { "https://www.facebook.com/saved".into() } else { url.into() };
                        f.author = text(link, "/source").into();
                        f.created = at;
                        f.starred = true;
                        words(&mut f, &[name, text(link, "/source"), text(d, "/media/description")].join("\n"));
                        items.add(desk, f)?;
                    }
                    Ok(())
                })
            })?;
        }
        items.end(desk);
    }
    Ok(())
}

fn post(v: &Value, e: &Entry, set: &Set, me: &Owner, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let at = times::json(&v["timestamp"]);
    let said: Vec<&str> = list(v, "/data").iter().flat_map(|d| [text(d, "/post"), text(d, "/comment/comment")]).filter(|s| !s.is_empty()).collect();
    let said = said.join("\n");
    let attached: Vec<&Value> = list(v, "/attachments").iter().flat_map(|a| list(a, "/data")).collect();
    let first = attached.iter().map(|d| [text(d, "/media/uri"), text(d, "/external_context/url"), text(d, "/place/name")].concat()).find(|s| !s.is_empty()).unwrap_or_default();
    // "Ana Li updated her status."
    let happened = text(v, "/title");
    if said.is_empty() && attached.is_empty() {
        return Ok(());
    }
    let place = attached.iter().map(|d| text(d, "/place/name")).find(|p| !p.is_empty()).unwrap_or("");
    let link = attached.iter().map(|d| text(d, "/external_context/name")).find(|p| !p.is_empty()).unwrap_or("");
    let title = [said.as_str(), link, place, happened].into_iter().find(|s| !s.is_empty()).unwrap_or("Facebook post");
    let mut f = items.make(Kind::Post, &short(&[&at.unwrap_or(0).to_string(), happened, &first]), title);
    f.place = "Facebook".into();
    f.author = me.name.clone();
    f.open = "https://www.facebook.com/me".into();
    f.created = at;
    f.people = list(v, "/tags").iter().map(|t| t.as_str().unwrap_or(text(t, "/name")).to_string()).filter(|n| !n.is_empty()).collect();
    words(&mut f, &said);
    for d in attached {
        for at in ["/external_context/name", "/external_context/url", "/place/name", "/place/address", "/text"] {
            words(&mut f, text(d, at));
        }
        if d["media"].is_object() {
            let mut m = d["media"].clone();
            // the picture says again what the post says
            if said.contains(text(&m, "/description")) {
                m["description"] = Value::Null;
            }
            show(&mut f, &m, e, set, desk);
        }
    }
    if f.parts.is_empty() {
        words(&mut f, happened);
    }
    items.add(desk, f)
}

fn photo(v: &Value, album: &str, e: &Entry, set: &Set, me: &Owner, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let uri = text(v, "/uri");
    let name = uri.rsplit('/').next().unwrap_or(uri);
    let said = text(v, "/description");
    let title = [said, album, text(v, "/title")].into_iter().find(|s| !s.is_empty()).unwrap_or("Facebook picture");
    let video = [".mp4", ".mov", ".webm"].iter().any(|x| name.to_lowercase().ends_with(x));
    let mut f = items.make(if video { Kind::Video } else { Kind::Image }, &short(&[name]), &words_of::title(title, 120));
    f.place = if album.is_empty() { "Facebook".into() } else { format!("Facebook / {album}") };
    f.author = me.name.clone();
    f.open = "https://www.facebook.com/me/photos".into();
    f.created = times::json(&v["creation_timestamp"]);
    words(&mut f, said);
    let mut m = v.clone();
    m["description"] = Value::Null;
    m["title"] = Value::Null;
    show(&mut f, &m, e, set, desk);
    items.add(desk, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_mended_and_right_ones_left_alone() {
        let broken = |s: &str| s.bytes().map(char::from).collect::<String>();
        for s in ["plain", "Zoë 🎉", "שלום", "naïve café"] {
            assert_eq!(mend(&broken(s)), s);
            assert_eq!(mend(s), s, "right already");
        }
        let cut = broken("fine 🎉");
        let cut: String = cut.chars().take(cut.chars().count() - 1).collect();
        assert_eq!(mend(&cut), "fine ");
    }
}
