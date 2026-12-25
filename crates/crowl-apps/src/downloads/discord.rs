//! Discord's data package: the messages the user wrote, in every channel and chat. What others wrote is not in it.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use serde_json::Value;

use super::csv::Table;
use super::json::{each, id, list, text};
use super::pack::Entry;
use super::recognise::is_channel;
use super::{Desk, Set, dates, file_named, mark};
use crate::chats::{Chat, ME, Message};

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let mut channels: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    for e in set.files().filter(|e| is_channel(e.folder_name())) {
        channels.entry(e.folder_name().trim_start_matches('c').to_string()).or_default().push(e);
    }
    let known = names(set);
    for (channel, files) in channels {
        desk.go_on()?;
        let key = format!("discord {channel}");
        let title = known.channels.get(&channel).cloned().unwrap_or_default();
        let mark = format!("{} {title}", mark(&files));
        if desk.ledger.same(&key, &mark) {
            continue;
        }
        // the newest download first
        let about: Value = files.iter().filter(|e| e.name() == "channel.json").find_map(|e| serde_json::from_reader(e.lines().ok()?).ok()).unwrap_or_default();
        let guild = text(&about, "/guild/name");
        let mut chat = Chat { id: key, place: if guild.is_empty() { "Discord".into() } else { guild.into() }, ..Default::default() };
        let name = text(&about, "/name");
        // "Direct Message with ana#0", "sketchbook in Paper Observatory"
        let with = title.strip_prefix("Direct Message with ").map(|n| n.trim_end_matches("#0").to_string());
        let people: Vec<String> = list(&about, "/recipients").iter().filter_map(|r| known.people.get(r.as_str()?).cloned()).collect();
        chat.group = with.is_none() && people.len() < 2 && (!guild.is_empty() || about["type"] == "GROUP_DM" || about["type"] == 3);
        chat.name = match (&with, name) {
            (Some(w), _) => w.clone(),
            (None, "") if !title.is_empty() => title.split(" in ").next().unwrap_or(&title).into(),
            (None, "") => people.first().cloned().unwrap_or_else(|| "Discord chat".into()),
            (None, n) if guild.is_empty() => n.into(),
            (None, n) => format!("#{n}"),
        };
        chat.people = with.map_or(people, |w| vec![w]);
        let server = id(&about, "/guild/id");
        chat.open = format!("https://discord.com/channels/{}/{channel}", if server.is_empty() { "@me" } else { &server });

        let mut messages = vec![];
        let mut broken = false;
        for e in files.iter().filter(|e| e.stem() == "messages") {
            let read = if e.ending() == "csv" { from_table(e, &known.people, &mut messages) } else { from_json(e, &known.people, &mut messages) };
            if let Err(why) = read {
                desk.unread(e, &why);
                broken = true;
            }
        }
        if broken && messages.is_empty() {
            desk.ledger.failed(&chat.id);
            continue;
        }
        desk.chat(&chat, if broken { "" } else { &mark }, messages)?;
    }
    Ok(())
}

struct Names {
    /// By channel, in words.
    channels: HashMap<String, String>,
    /// People of the friends list, by their ids.
    people: HashMap<String, String>,
}

fn names(set: &Set) -> Names {
    let mut n = Names { channels: HashMap::new(), people: HashMap::new() };
    for e in set.files().filter(|e| e.name() == "index.json") {
        let Some(Value::Object(all)) = e.lines().ok().and_then(|r| serde_json::from_reader(r).ok()) else { continue };
        for (k, v) in all.into_iter().filter(|(k, _)| is_channel(k)) {
            if let Value::String(s) = v {
                n.channels.entry(k).or_insert(s);
            }
        }
    }
    // in the folder of the account, whatever it is called in the user's language
    for e in set.files().filter(|e| e.name() == "user.json" && e.path.matches('/').count() == 1) {
        let Some(user) = e.lines().ok().and_then(|r| serde_json::from_reader::<_, Value>(r).ok()) else { continue };
        for r in list(&user, "/relationships") {
            let name = [text(r, "/user/global_name"), text(r, "/user/display_name"), text(r, "/user/username")].into_iter().find(|n| !n.is_empty()).unwrap_or("");
            if !name.is_empty() {
                n.people.entry(id(r, "/user/id")).or_insert_with(|| name.into());
            }
        }
    }
    n
}

fn from_json(e: &Entry, people: &HashMap<String, String>, all: &mut Vec<Message>) -> Result<()> {
    each(e.lines()?, &mut |_, m| {
        all.push(message(&id(&m, "/ID"), text(&m, "/Timestamp"), text(&m, "/Contents"), text(&m, "/Attachments"), people));
        Ok(())
    })
}

/// Packages from before 2024.
fn from_table(e: &Entry, people: &HashMap<String, String>, all: &mut Vec<Message>) -> Result<()> {
    let mut t = Table::open(e)?;
    while let Some(r) = t.next()? {
        all.push(message(r.get("ID"), r.get("Timestamp"), r.get("Contents"), r.get("Attachments"), people));
    }
    Ok(())
}

fn message(id: &str, at: &str, words: &str, attached: &str, people: &HashMap<String, String>) -> Message {
    let files: Vec<String> = attached.split_whitespace().map(file_named).filter(|f| !f.is_empty()).collect();
    let text = [plain(words, people), files.join(" ")].join("\n").trim().to_string();
    Message { id: id.into(), at: dates::utc(at).unwrap_or(0), who: ME.into(), text, ..Default::default() }
}

/// "<@123>" as "@ana", "<:wave:456>" as ":wave:".
fn plain(s: &str, people: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find('>').filter(|e| *e < 80) else { break };
        let inner = &rest[1..end];
        let word = if let Some(who) = inner.strip_prefix("@!").or(inner.strip_prefix('@')).filter(|w| w.bytes().all(|b| b.is_ascii_digit()) && !w.is_empty()) {
            Some(people.get(who).map_or("@someone".to_string(), |n| format!("@{n}")))
        } else {
            inner.strip_prefix("a:").or(inner.strip_prefix(':')).and_then(|n| n.split_once(':')).map(|(n, _)| format!(":{n}:"))
        };
        match word {
            Some(w) => {
                out.push_str(&w);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}
