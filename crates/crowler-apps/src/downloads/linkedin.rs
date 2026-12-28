//! LinkedIn: messages, connections, posts, comments and saved items, as tables.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use crowler_core::Kind;

use super::csv::{Row, Table};
use super::pack::Entry;
use super::{Desk, Items, Set, dates, file_named, short, words};
use crate::chats::{Chat, ME, Message};
use crate::text;

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let me = owner(set);
    chats(set, &me, desk)?;
    connections(set, desk)?;

    let files = set.named(&["shares"], &["csv"]);
    each(set, "posts", &files, desk, |r, items| {
        let (link, said) = (r.get("ShareLink"), broken_lines(r.get("ShareCommentary")));
        let shared = r.get("SharedUrl");
        if link.is_empty() || said.is_empty() && shared.is_empty() {
            return None;
        }
        let mut f = items.make(Kind::Post, &short(&[link]), if said.is_empty() { shared } else { &said });
        f.author = me.clone();
        f.open = link.into();
        words(&mut f, &format!("{said}\n{shared}"));
        words(&mut f, &file_named(r.get("MediaUrl")));
        Some(f)
    })?;

    let files = set.named(&["comments"], &["csv"]);
    each(set, "comments", &files, desk, |r, items| {
        let (link, said) = (r.get("Link"), r.get("Message"));
        if said.is_empty() {
            return None;
        }
        let mut f = items.make(Kind::Post, &short(&[link, r.get("Date")]), said);
        f.place = "LinkedIn comments".into();
        f.author = me.clone();
        f.open = link.into();
        words(&mut f, said);
        Some(f)
    })?;

    let files = set.those(|e| e.ending() == "csv" && e.stem().to_lowercase().replace(' ', "_").starts_with("saved_"));
    each(set, "saved", &files, desk, |r, items| {
        let link = r.cells.iter().map(|c| c.trim()).find(|c| c.starts_with("http"))?;
        let name = [r.get("Job Title"), r.get("Title"), r.get("Name")].into_iter().find(|t| !t.is_empty()).unwrap_or("");
        let mut f = items.make(Kind::Bookmark, &short(&[link]), if name.is_empty() { "Saved on LinkedIn" } else { name });
        f.place = "LinkedIn saved".into();
        f.open = link.into();
        f.starred = true;
        words(&mut f, &format!("{name}\n{}\n{link}", r.get("Company Name")));
        Some(f)
    })
}

/// Goes through the tables of a part, a row for an item.
fn each(_: &Set, part: &str, files: &[&Entry], desk: &mut Desk, make: impl Fn(&Row, &Items) -> Option<crowler_core::Found>) -> Result<()> {
    let Some(mut items) = desk.part(part, files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            // quotes and line breaks are written in their own way in one of the files
            let mut t = if part == "comments" { Table::with_backslashes(e)? } else { Table::open(e)? };
            while let Some(r) = t.next()? {
                if let Some(mut f) = make(&r, &items) {
                    f.created = dates::utc(r.get("Date|CreatedTime|Created Time|Saved Date|savedAt"));
                    items.add(desk, f)?;
                }
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}

/// A post of several lines has a quote at both ends of each.
fn broken_lines(s: &str) -> String {
    if !s.contains("\"\n") {
        return s.into();
    }
    s.lines().map(|l| l.trim().trim_matches('"')).collect::<Vec<_>>().join("\n")
}

/// The user's own name.
fn owner(set: &Set) -> String {
    for e in set.files().filter(|e| e.name().eq_ignore_ascii_case("profile.csv")) {
        if let Ok(Some(r)) = Table::open(e).and_then(|mut t| t.next()) {
            let name = format!("{} {}", r.get("First Name"), r.get("Last Name")).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    String::new()
}

struct Line {
    message: Message,
    from: String,
    to: Vec<String>,
}

fn chats(set: &Set, me: &str, desk: &mut Desk) -> Result<()> {
    desk.go_on()?;
    let files = set.named(&["messages"], &["csv"]);
    let mut talks: BTreeMap<String, (String, Vec<Line>)> = BTreeMap::new();
    let mut broken = false;
    for e in &files {
        let mut read = || -> Result<()> {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let id = r.get("CONVERSATION ID");
                if id.is_empty() || r.get("IS MESSAGE DRAFT").eq_ignore_ascii_case("yes") || r.get("FOLDER").eq_ignore_ascii_case("spam") {
                    continue;
                }
                let (from, date) = (r.get("FROM"), r.get("DATE"));
                let mut said = r.get("CONTENT").to_string();
                if said.contains("</") || said.contains("<br") {
                    said = text::from_html(&said);
                }
                let files: Vec<String> = r.get("ATTACHMENTS").split_whitespace().map(file_named).filter(|f| !f.is_empty()).collect();
                let whole = [r.get("SUBJECT"), said.as_str(), &files.join(" ")].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n");
                let message = Message { id: short(&[date, from, &said]), at: dates::utc(date).unwrap_or(0), who: from.into(), text: whole, ..Default::default() };
                let talk = talks.entry(id.into()).or_insert_with(|| (r.get("CONVERSATION TITLE").into(), vec![]));
                talk.1.push(Line { message, from: from.into(), to: r.get("TO").split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect() });
            }
            Ok(())
        };
        if let Err(why) = read() {
            desk.unread(e, &why);
            broken = true;
        }
    }
    let me = if me.is_empty() { in_most(&talks) } else { me.into() };
    if broken {
        // the chats it held are not known: they stay
        return Err(super::Ended::Told.into());
    }
    for (id, (title, lines)) in talks {
        desk.go_on()?;
        let key = format!("linkedin {id}");
        let mut mark: Vec<&str> = lines.iter().map(|l| l.message.id.as_str()).collect();
        mark.sort_unstable();
        mark.dedup();
        let mark = short(&[&me, &title, &mark.join(" ")]);
        if desk.ledger.same(&key, &mark) {
            continue;
        }
        let mut people: Vec<String> = vec![];
        for p in lines.iter().flat_map(|l| std::iter::once(&l.from).chain(&l.to)) {
            if *p != me && !p.is_empty() && !people.contains(p) {
                people.push(p.clone());
            }
        }
        let name = if title.is_empty() { people.join(", ") } else { title };
        let chat = Chat { id: key, name: if name.is_empty() { "LinkedIn message".into() } else { text::clip(&name, 120) }, group: people.len() > 1, people, open: format!("https://www.linkedin.com/messaging/thread/{id}/"), place: "LinkedIn".into() };
        let messages = lines
            .into_iter()
            .map(|l| {
                let mut m = l.message;
                if l.from == me {
                    m.who = ME.into();
                }
                m
            })
            .collect();
        desk.chat(&chat, &mark, messages)?;
    }
    Ok(())
}

/// Whoever is in more conversations than anyone else.
fn in_most(talks: &BTreeMap<String, (String, Vec<Line>)>) -> String {
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (_, lines) in talks.values() {
        let mut people: Vec<&str> = lines.iter().flat_map(|l| std::iter::once(l.from.as_str()).chain(l.to.iter().map(String::as_str))).collect();
        people.sort_unstable();
        people.dedup();
        for p in people {
            *count.entry(p).or_default() += 1;
        }
    }
    let most = count.values().max().copied().unwrap_or(0);
    let mut best = count.iter().filter(|(_, n)| **n == most).map(|(p, _)| *p);
    match (best.next(), best.next()) {
        (Some(one), None) => one.into(),
        _ => String::new(),
    }
}

/// People the user is connected with. From 20 December 2026 on, LinkedIn leaves out where they work and their e-mail
/// address: what an older download still says of them is kept.
fn connections(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.named(&["connections"], &["csv"]);
    let Some(mut items) = desk.part("connections", &files)? else { return Ok(()) };
    #[derive(Default)]
    struct Person {
        name: String,
        facts: [String; 5],
    }
    let mut all: BTreeMap<String, Person> = BTreeMap::new();
    for e in &files {
        desk.file(e, |_| {
            let mut t = Table::below(e, "Connected On")?;
            while let Some(r) = t.next()? {
                let name = format!("{} {}", r.get("First Name"), r.get("Last Name")).trim().to_string();
                let url = r.get("URL");
                if name.is_empty() {
                    continue;
                }
                let p = all.entry(if url.is_empty() { name.clone() } else { url.into() }).or_default();
                if p.name.is_empty() {
                    p.name = name;
                }
                for (have, new) in p.facts.iter_mut().zip([r.get("Position"), r.get("Company"), r.get("Email Address"), r.get("Connected On"), url]) {
                    if have.is_empty() {
                        *have = new.into();
                    }
                }
            }
            Ok(())
        })?;
    }
    for (id, p) in all {
        let [position, company, email, since, url] = p.facts;
        let mut f = items.make(Kind::Contact, &short(&[&id]), &p.name);
        f.place = if company.is_empty() { "LinkedIn".into() } else { company.clone() };
        f.people = vec![p.name];
        f.open = url;
        f.created = dates::loose(&since);
        words(&mut f, &[position.as_str(), &company, &email].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"));
        if !email.is_empty() {
            f.extra.insert("email".into(), email.into());
        }
        items.add(desk, f)?;
    }
    items.end(desk);
    Ok(())
}
