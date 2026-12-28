//! Reddit: posts, comments, messages, chats and what was saved, as tables.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use crowler_core::Kind;

use super::csv::{Row, Table};
use super::pack::Entry;
use super::{Desk, Set, dates, short, words};
use crate::chats::{Chat, ME, Message};
use crate::text;

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let me = owner(set);
    for (part, name) in [("posts", "posts"), ("comments", "comments")] {
        let files = tables(set, name);
        let Some(mut items) = desk.part(part, &files)? else { continue };
        for e in &files {
            desk.file(e, |desk| {
                let mut t = Table::open(e)?;
                while let Some(r) = t.next()? {
                    let (number, body, title) = (r.get("id"), gone(r.get("body")), gone(r.get("title")));
                    if number.is_empty() || body.is_empty() && title.is_empty() {
                        continue;
                    }
                    let link = r.get("permalink");
                    let mut f = items.make(Kind::Post, number, if title.is_empty() { body } else { title });
                    f.place = format!("Reddit / r/{}", r.get("subreddit").trim_start_matches("r/"));
                    f.author = me.clone();
                    f.open = address(link);
                    f.created = dates::utc(r.get("date"));
                    words(&mut f, body);
                    let url = r.get("url");
                    if !url.is_empty() && !url.contains(link) {
                        words(&mut f, url);
                    }
                    // the title of what was answered is in its address
                    if part == "comments" {
                        words(&mut f, &named_in(link).map(|n| format!("On: {n}")).unwrap_or_default());
                    }
                    items.add(desk, f)?;
                }
                Ok(())
            })?;
        }
        items.end(desk);
    }

    let files = [tables(set, "saved_posts"), tables(set, "saved_comments")].concat();
    if let Some(mut items) = desk.part("saved", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                let mut t = Table::open(e)?;
                while let Some(r) = t.next()? {
                    let link = r.get("permalink");
                    let Some(name) = named_in(link) else { continue };
                    let mut f = items.make(Kind::Bookmark, r.get("id"), &name);
                    let group = link.split("/r/").nth(1).and_then(|l| l.split('/').next()).unwrap_or("");
                    f.place = format!("Reddit saved / r/{group}");
                    f.open = address(link);
                    f.starred = true;
                    words(&mut f, &name);
                    items.add(desk, f)?;
                }
                Ok(())
            })?;
        }
        items.end(desk);
    }
    chats(set, &me, desk)
}

/// The tables of a name, and not those that repeat them without their text ("posts_headers.csv").
fn tables<'a>(set: &'a Set, name: &str) -> Vec<&'a Entry> {
    set.named(&[name], &["csv"])
}

/// What a deleted text says instead of itself.
fn gone(s: &str) -> &str {
    if ["[deleted]", "[removed]", "[deleted by user]"].contains(&s) { "" } else { s }
}

fn address(link: &str) -> String {
    // messages have it with one "/"
    let link = if link.starts_with("https:/") && !link.starts_with("https://") { link.replacen("https:/", "https://", 1) } else { link.into() };
    if link.starts_with('/') { format!("https://www.reddit.com{link}") } else { link }
}

/// "how to repot a fern" of "…/r/plants/comments/1abc/how_to_repot_a_fern/".
fn named_in(link: &str) -> Option<String> {
    let name = link.split("/comments/").nth(1)?.split('/').nth(1)?.replace('_', " ");
    let name = percent_encoding::percent_decode_str(&name).decode_utf8_lossy().trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The name of the account is in a table of facts about it.
fn owner(set: &Set) -> String {
    for e in tables(set, "statistics") {
        let Ok(mut t) = Table::open(e) else { continue };
        while let Ok(Some(r)) = t.next() {
            if r.at(0).eq_ignore_ascii_case("account name") {
                return r.at(1).trim_start_matches("u/").into();
            }
        }
    }
    String::new()
}

fn who(name: &str) -> &str {
    name.trim_start_matches('/').trim_start_matches("u/")
}

struct Talk {
    name: String,
    group: bool,
    open: String,
    messages: Vec<Message>,
}

fn chats(set: &Set, me: &str, desk: &mut Desk) -> Result<()> {
    let mut talks: BTreeMap<String, Talk> = BTreeMap::new();
    let mail = [tables(set, "messages"), tables(set, "messages_archive")].concat();
    let chat = tables(set, "chat_history");
    let mut me = me.to_string();
    let mut broken = false;
    let mut add = |id: String, name: &str, group: bool, open: String, m: Message| {
        let t = talks.entry(id).or_insert_with(|| Talk { name: String::new(), group, open, messages: vec![] });
        if t.name.is_empty() {
            t.name = name.into();
        }
        t.messages.push(m);
    };
    let mut seen = HashSet::new();
    for e in &mail {
        broken |= rows(e, desk, &mut |r| {
            let body = gone(r.get("body"));
            let (from, date) = (who(r.get("from")), r.get("date"));
            // the archive repeats messages, not always with all that is known of them
            if body.is_empty() || r.get("id").is_empty() || !seen.insert(r.get("id").to_string()) {
                return;
            }
            let thread = [r.get("thread_id"), r.get("id")].into_iter().find(|t| !t.is_empty()).unwrap_or("");
            let m = Message { id: r.get("id").into(), at: dates::utc(date).unwrap_or(0), who: from.into(), text: body.into(), ..Default::default() };
            add(format!("reddit message {thread}"), r.get("subject"), false, "https://www.reddit.com/message/inbox/".into(), m);
        });
    }
    for e in &chat {
        broken |= rows(e, desk, &mut |r| {
            let said = gone(r.get("message"));
            if said.is_empty() || r.get("channel_url").is_empty() {
                return;
            }
            let m = Message { id: r.get("message_id").into(), at: dates::utc(r.get("created_at")).unwrap_or(0), who: who(r.get("username")).into(), text: said.into(), ..Default::default() };
            let one = ["direct", "dm"].iter().any(|k| r.get("conversation_type").to_lowercase().contains(k));
            add(format!("reddit chat {}", short(&[r.get("channel_url")])), r.get("channel_name"), !one, "https://chat.reddit.com/".into(), m);
        });
    }
    if broken {
        return Err(super::Ended::Told.into());
    }
    if me.is_empty() {
        // the one who writes in every chat
        let mut left: Option<Vec<String>> = None;
        for t in talks.values() {
            let people: Vec<String> = t.messages.iter().map(|m| m.who.clone()).collect();
            left = Some(match left {
                Some(l) => l.into_iter().filter(|p| people.contains(p)).collect(),
                None => people,
            });
        }
        let mut left = left.unwrap_or_default();
        left.sort();
        left.dedup();
        if left.len() == 1 && talks.len() > 1 {
            me = left.remove(0);
        }
    }
    for (key, mut t) in talks {
        let mut people: Vec<String> = vec![];
        for m in &mut t.messages {
            // the name of the account is written in one way here and in another there
            if !me.is_empty() && m.who.eq_ignore_ascii_case(&me) {
                m.who = ME.into();
            } else if !m.who.is_empty() && !people.contains(&m.who) {
                people.push(m.who.clone());
            }
        }
        let name = if t.name.is_empty() { people.join(", ") } else { t.name };
        let chat = Chat { id: key, name: if name.is_empty() { "Reddit chat".into() } else { text::clip(&name, 120) }, group: t.group, people, open: t.open, place: "Reddit".into() };
        desk.whole_chat(&chat, t.messages)?;
    }
    Ok(())
}

/// True when the table could not be read to its end.
fn rows(e: &Entry, desk: &mut Desk, f: &mut dyn FnMut(&Row)) -> bool {
    let read = Table::open(e).and_then(|mut t| {
        while let Some(r) = t.next()? {
            f(&r);
        }
        Ok(())
    });
    match read {
        Ok(()) => false,
        Err(why) => {
            desk.unread(e, &why);
            true
        }
    }
}
