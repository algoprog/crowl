//! X, once Twitter: posts with their pictures, likes, bookmarks where they are there, and direct messages. Each file is
//! a script that sets a list ("window.YTD.tweets.part0 = […]").

use std::collections::HashMap;

use anyhow::Result;
use crowler_core::{Kind, Millis, Part};
use serde_json::Value;

use super::json::{after_equals, each, id, list, text};
use super::pack::Entry;
use super::{Desk, Set, dates, file_named, mark, words};
use crate::chats::{Chat, ME, Message};
use crate::{text as words_of, times};

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let me = owner(set);
    let mut tweets = set.named(&["tweets", "tweet", "community-tweet"], &["js"]);
    if tweets.is_empty() {
        // before 2018: a file for each month
        tweets = set.those(|e| e.ending() == "js" && e.folder().ends_with("js/tweets"));
    }
    posts(set, &tweets, &me, desk)?;

    for (part, name, kind) in [("likes", "like", "like"), ("bookmarks", "bookmark", "bookmark")] {
        let files = set.named(&[name], &["js"]);
        let Some(mut items) = desk.part(part, &files)? else { continue };
        for e in &files {
            desk.file(e, |desk| {
                each(after_equals(e.lines()?)?, &mut |_, v| {
                    let v = &v[kind];
                    let (tweet, said) = (id(v, "/tweetId"), words_of::entities(text(v, "/fullText")));
                    if tweet.is_empty() {
                        return Ok(());
                    }
                    let mut f = items.make(Kind::Bookmark, &tweet, if said.is_empty() { "Post on X" } else { &said });
                    f.place = format!("X {part}");
                    f.open = Some(text(v, "/expandedUrl")).filter(|u| !u.is_empty()).map_or(format!("https://x.com/i/web/status/{tweet}"), |u| u.replacen("https://twitter.com/", "https://x.com/", 1));
                    f.created = from_id(&tweet);
                    f.starred = true;
                    words(&mut f, &said);
                    items.add(desk, f)
                })
            })?;
        }
        items.end(desk);
    }
    chats(set, &tweets, &me, desk)
}

#[derive(Default)]
struct Owner {
    id: String,
    handle: String,
    name: String,
}

fn owner(set: &Set) -> Owner {
    let mut o = Owner::default();
    for e in set.named(&["account"], &["js"]) {
        let _ = e.lines().and_then(after_equals).and_then(|r| {
            each(r, &mut |_, v| {
                if o.id.is_empty() {
                    o = Owner { id: id(&v, "/account/accountId"), handle: text(&v, "/account/username").into(), name: text(&v, "/account/accountDisplayName").into() };
                }
                Ok(())
            })
        });
    }
    o
}

/// The time is in the number of a post, since the end of 2010.
fn from_id(id: &str) -> Option<Millis> {
    id.parse::<i64>().ok().filter(|n| *n > 30_000_000_000).map(|n| (n >> 22) + 1_288_834_974_657)
}

fn posts(set: &Set, files: &[&Entry], me: &Owner, desk: &mut Desk) -> Result<()> {
    let notes = set.named(&["note-tweet"], &["js"]);
    let all: Vec<&Entry> = files.iter().chain(&notes).copied().collect();
    let Some(mut items) = desk.part("posts", if files.is_empty() { &[] } else { &all })? else { return Ok(()) };
    // long posts: only their beginning is with the others
    let mut long: HashMap<String, String> = HashMap::new();
    for e in &notes {
        desk.file(e, |_| {
            each(after_equals(e.lines()?)?, &mut |_, v| {
                let said = words_of::entities(text(&v, "/noteTweet/core/text"));
                long.insert(beginning(&said), said);
                Ok(())
            })
        })?;
    }
    for e in files {
        desk.file(e, |desk| {
            each(after_equals(e.lines()?)?, &mut |_, v| {
                let t = if v["tweet"].is_object() { &v["tweet"] } else { &v };
                let tweet = [id(t, "/id_str"), id(t, "/id")].into_iter().find(|i| !i.is_empty()).unwrap_or_default();
                if tweet.is_empty() || items.has(&tweet) {
                    return Ok(());
                }
                let mut said = text(t, "/full_text").to_string();
                if said.is_empty() {
                    said = text(t, "/text").into();
                }
                for at in ["/entities/urls", "/entities/media", "/extended_entities/media"] {
                    for u in list(t, at) {
                        // the address of a picture says nothing: the picture is there
                        let full = if at == "/entities/urls" { text(u, "/expanded_url") } else { "" };
                        said = said.replace(text(u, "/url"), full);
                    }
                }
                said = words_of::entities(&said);
                if let Some(all) = long.get(&beginning(&said)) {
                    said.clone_from(all);
                }
                let again = said.strip_prefix("RT @").and_then(|r| r.split_once(": ")).map(|(who, _)| format!("@{who}"));
                let mut f = items.make(Kind::Post, &tweet, if said.trim().is_empty() { "Post on X" } else { &said });
                f.place = "X".into();
                f.author = again.clone().unwrap_or_else(|| if me.name.is_empty() { me.handle.clone() } else { me.name.clone() });
                f.open = format!("https://x.com/{}/status/{tweet}", if me.handle.is_empty() { "i/web" } else { &me.handle });
                f.created = dates::posted(text(t, "/created_at")).or_else(|| from_id(&tweet));
                f.people = list(t, "/entities/user_mentions").iter().map(|u| text(u, "/name").to_string()).filter(|n| !n.is_empty()).collect();
                words(&mut f, &said);
                let to = text(t, "/in_reply_to_screen_name");
                if !to.is_empty() {
                    f.extra.insert("reply_to".into(), format!("@{to}").into());
                }
                let media = if list(t, "/extended_entities/media").is_empty() { "/entities/media" } else { "/extended_entities/media" };
                for m in list(t, media) {
                    let name = text(m, "/media_url_https").rsplit('/').next().unwrap_or("");
                    let file = ["tweets_media", "tweet_media", "community_tweet_media"].iter().find_map(|d| set.find(&format!("data/{d}/{tweet}-{name}")));
                    let words_with = text(m, "/ext_alt_text").to_string();
                    match file.filter(|_| text(m, "/type") == "photo" || text(m, "/type").is_empty()).and_then(|e| desk.picture(e)) {
                        Some(media) => f.parts.push(Part::Picture { media, place: String::new(), words: words_with, page: false }),
                        None if text(m, "/type") != "photo" => words(&mut f, "[video]"),
                        None => {}
                    }
                }
                items.add(desk, f)
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

/// Enough of a post to know it by, without addresses, which are written differently in the two files.
fn beginning(s: &str) -> String {
    s.split("http").next().unwrap_or("").chars().filter(|c| !c.is_whitespace()).take(80).collect()
}

/// Names by account number, from everyone the user mentioned or answered: messages have only numbers.
fn names(tweets: &[&Entry], desk: &mut Desk) -> Result<HashMap<String, String>> {
    let mut all = HashMap::new();
    for e in tweets {
        desk.file(e, |_| {
            each(after_equals(e.lines()?)?, &mut |_, v| {
                let t = if v["tweet"].is_object() { &v["tweet"] } else { &v };
                for u in list(t, "/entities/user_mentions") {
                    all.entry(id(u, "/id_str")).or_insert_with(|| text(u, "/name").to_string());
                }
                let (who, handle) = (id(t, "/in_reply_to_user_id_str"), text(t, "/in_reply_to_screen_name"));
                if !who.is_empty() && !handle.is_empty() {
                    all.entry(who).or_insert_with(|| format!("@{handle}"));
                }
                Ok(())
            })
        })?;
    }
    all.retain(|k, v| !k.is_empty() && !v.is_empty());
    Ok(all)
}

fn chats(set: &Set, tweets: &[&Entry], me: &Owner, desk: &mut Desk) -> Result<()> {
    let files = set.named(&["direct-messages", "direct-message", "direct-messages-group", "direct-message-group"], &["js"]);
    if files.is_empty() {
        return Ok(());
    }
    // the chats of all downloads together, each known by the same number
    let mut talks: HashMap<String, Vec<Value>> = HashMap::new();
    let mut broken = false;
    for e in &files {
        desk.go_on()?;
        let read = e.lines().and_then(after_equals).and_then(|r| {
            each(r, &mut |_, mut v| {
                let c = v["dmConversation"].take();
                let name = id(&c, "/conversationId");
                if let Value::Array(m) = c["messages"].clone() {
                    talks.entry(name).or_default().extend(m);
                }
                Ok(())
            })
        });
        if let Err(why) = read {
            desk.unread(e, &why);
            broken = true;
        }
    }
    if broken {
        return Err(super::Ended::Told.into());
    }
    let names = names(tweets, desk)?;
    let about = mark(&tweets.iter().chain(&files).copied().collect::<Vec<_>>());
    let mut talks: Vec<(String, Vec<Value>)> = talks.into_iter().collect();
    talks.sort_by(|a, b| a.0.cmp(&b.0));
    for (number, all) in talks {
        desk.go_on()?;
        let key = format!("x {number}");
        // a chat that is as it was is told apart by its items; the mark only saves a look when no file changed
        if desk.ledger.same(&key, &about) {
            continue;
        }
        let (mut people, mut title, mut messages): (Vec<String>, String, Vec<Message>) = (vec![], String::new(), vec![]);
        let mut someone = |who: &str| -> String {
            if who == me.id {
                return ME.into();
            }
            let name = names.get(who).cloned().unwrap_or_else(|| "Someone".into());
            if !people.contains(&name) {
                people.push(name.clone());
            }
            name
        };
        for m in &all {
            let new = text(m, "/conversationNameUpdate/name");
            if !new.is_empty() {
                title = words_of::entities(new);
            }
            let m = &m["messageCreate"];
            if !m.is_object() {
                continue;
            }
            let mut said = text(m, "/text").to_string();
            for u in list(m, "/urls") {
                said = said.replace(text(u, "/url"), text(u, "/expanded"));
            }
            let number = id(m, "/id");
            let mut got = Message { id: number.clone(), at: times::json(&m["createdAt"]).unwrap_or(0), who: someone(&id(m, "/senderId")), text: words_of::entities(&said), ..Default::default() };
            if !id(m, "/recipientId").is_empty() {
                someone(&id(m, "/recipientId"));
            }
            for address in list(m, "/mediaUrls").iter().filter_map(Value::as_str) {
                let name = address.rsplit('/').next().unwrap_or("");
                let file = ["direct_messages_media", "direct_message_media", "direct_messages_group_media", "direct_message_group_media"].iter().find_map(|d| set.find(&format!("data/{d}/{number}-{name}")));
                match file.and_then(|e| desk.picture(e)) {
                    Some(p) => got.pictures.push((p, std::mem::take(&mut got.text))),
                    None => got.text = format!("{}\n{}", got.text, file_named(address)).trim().into(),
                }
            }
            messages.push(got);
        }
        let group = !number.contains('-');
        let name = if title.is_empty() { people.join(", ") } else { title };
        let chat = Chat { id: key, name: if name.is_empty() { "Chat on X".into() } else { words_of::clip(&name, 120) }, group, people, open: format!("https://x.com/messages/{number}"), place: "X".into() };
        desk.chat(&chat, &about, messages)?;
    }
    Ok(())
}
