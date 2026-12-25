//! A workspace export of Slack: a folder for each channel, with a file for each day.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use serde_json::Value;

use super::json::{each, id, list, text};
use super::pack::Entry;
use super::recognise::is_day;
use super::{Desk, Set, mark};
use crate::chats::{Chat, Message};
use crate::{text as words_of, times};

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let mut spaces: BTreeMap<String, Vec<&super::Root>> = BTreeMap::new();
    for r in &set.roots {
        spaces.entry(team(r)).or_default().push(r);
    }
    for (number, roots) in spaces {
        // "Paper Observatory Slack export Mar 1 2026 - Apr 1 2026.zip"
        let name = roots.iter().find_map(|r| r.name.split_once(" Slack export")).map_or("", |(n, _)| n.trim());
        workspace(&number, name, &roots, desk)?;
    }
    Ok(())
}

/// The number of the workspace, which is with its people.
fn team(r: &super::Root) -> String {
    let mut team = String::new();
    if let Some(users) = r.find("users.json").or(r.find("org_users.json")) {
        let _ = users.lines().and_then(|l| {
            each(l, &mut |_, v| {
                team = text(&v, "/team_id").into();
                if team.is_empty() { Ok(()) } else { anyhow::bail!("enough") }
            })
        });
    }
    team
}

struct Channel {
    /// Its folder: its name, or its number for a chat between people.
    name: String,
    members: Vec<String>,
    kind: &'static str,
}

fn workspace(number: &str, space: &str, roots: &[&super::Root], desk: &mut Desk) -> Result<()> {
    let mut people: HashMap<String, String> = HashMap::new();
    let mut channels: BTreeMap<String, Channel> = BTreeMap::new();
    let mut about = vec![];
    for r in roots {
        for e in r.files.iter().filter(|e| !e.path.contains('/') && e.ending() == "json") {
            about.push(e);
            let kind = match e.name() {
                "users.json" | "org_users.json" => "people",
                "channels.json" => "channel",
                "groups.json" => "group",
                "dms.json" => "dm",
                "mpims.json" => "mpim",
                _ => continue,
            };
            let read = each(e.lines()?, &mut |_, v| {
                let number = id(&v, "/id");
                if kind == "people" {
                    let name = [text(&v, "/profile/display_name"), text(&v, "/profile/real_name"), text(&v, "/real_name"), text(&v, "/name")].into_iter().find(|n| !n.is_empty()).unwrap_or("");
                    people.entry(number).or_insert_with(|| name.into());
                } else {
                    let name = if kind == "dm" { number.clone() } else { text(&v, "/name").to_string() };
                    channels.entry(number).or_insert_with(|| Channel { name, members: list(&v, "/members").iter().filter_map(|m| m.as_str().map(str::to_string)).collect(), kind });
                }
                Ok(())
            });
            if let Err(why) = read {
                desk.unread(e, &why);
            }
        }
    }
    // days of a folder nobody lists: an export of one member has no lists
    let mut days: BTreeMap<String, Vec<&Entry>> = BTreeMap::new();
    for e in roots.iter().flat_map(|r| r.files.iter()).filter(|e| e.path.matches('/').count() == 1 && is_day(e.name())) {
        days.entry(e.folder().into()).or_default().push(e);
    }
    let lists = mark(&about);
    for (folder, files) in days {
        desk.go_on()?;
        let (id, channel) = channels.iter().find(|(_, c)| c.name == folder).map_or((folder.as_str(), None), |(n, c)| (n.as_str(), Some(c)));
        let key = format!("slack {number} {id}");
        let mark = format!("{} {lists}", mark(&files));
        if desk.ledger.same(&key, &mark) {
            continue;
        }
        let kind = channel.map_or("channel", |c| c.kind);
        let members: Vec<String> = channel.filter(|c| c.kind == "dm" || c.kind == "mpim").map(|c| c.members.iter().filter_map(|m| people.get(m).cloned()).collect()).unwrap_or_default();
        let (mut messages, mut team, mut broken) = (vec![], number.to_string(), false);
        for e in &files {
            let read = each(e.lines()?, &mut |_, m| {
                if team.is_empty() {
                    team = text(&m, "/team").into();
                }
                messages.extend(message(&m, &people, &channels));
                Ok(())
            });
            if let Err(why) = read {
                desk.unread(e, &why);
                broken = true;
            }
        }
        if broken && messages.is_empty() {
            desk.ledger.failed(&key);
            continue;
        }
        let private = matches!(kind, "dm" | "mpim");
        let chat = Chat {
            id: key,
            name: if private && !members.is_empty() { members.join(", ") } else { format!("#{folder}") },
            group: kind != "dm",
            people: members,
            open: if team.is_empty() { "slack://open".into() } else { format!("https://app.slack.com/client/{team}/{id}") },
            place: if space.is_empty() { "Slack".into() } else { format!("Slack / {space}") },
        };
        desk.chat(&chat, if broken { "" } else { &mark }, messages)?;
    }
    Ok(())
}

fn message(m: &Value, people: &HashMap<String, String>, channels: &BTreeMap<String, Channel>) -> Option<Message> {
    // who came and went, and what a program changed
    let kind = text(m, "/subtype");
    if text(m, "/type") != "message" || kind.starts_with("channel_") || kind.starts_with("group_") || ["tombstone", "bot_add", "bot_remove", "pinned_item", "reminder_add"].contains(&kind) {
        return None;
    }
    let who = [text(m, "/user_profile/display_name"), people.get(text(m, "/user")).map_or("", String::as_str), text(m, "/user_profile/real_name"), text(m, "/username"), text(m, "/bot_profile/name")].into_iter().find(|n| !n.is_empty()).unwrap_or(if m["bot_id"].is_string() { "A bot" } else { "Someone" });
    let mut lines = vec![plain(text(m, "/text"), people, channels)];
    for a in list(m, "/attachments") {
        for part in ["/pretext", "/title", "/text", "/fallback"] {
            let s = plain(text(a, part), people, channels);
            // the last one only repeats the others
            if !s.is_empty() && (part != "/fallback" || lines.iter().all(|l| l.is_empty())) && !lines.contains(&s) {
                lines.push(s);
            }
        }
    }
    lines.extend(list(m, "/files").iter().map(|f| [text(f, "/title"), text(f, "/name")].into_iter().find(|n| !n.is_empty()).map_or(String::new(), |n| format!("[{n}]"))));
    lines.retain(|l| !l.trim().is_empty());
    let ts = text(m, "/ts");
    Some(Message { id: ts.into(), at: ts.parse::<f64>().ok().and_then(times::unix)?, who: who.into(), text: lines.join("\n"), starred: m["is_starred"] == true, ..Default::default() })
}

/// "<@U012>" as "@ana", "<#C012|plants>" as "#plants", "<https://x.org|the site>" as "the site (https://x.org)".
fn plain(s: &str, people: &HashMap<String, String>, channels: &BTreeMap<String, Channel>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let Some(end) = rest.find('>') else {
            out.push('<');
            break;
        };
        let (what, name) = rest[..end].split_once('|').map_or((&rest[..end], ""), |(w, n)| (w, n));
        match what.chars().next() {
            Some('@') => out.push_str(&format!("@{}", people.get(&what[1..]).map_or(if name.is_empty() { "someone" } else { name }, String::as_str))),
            Some('#') => out.push_str(&format!("#{}", if name.is_empty() { channels.get(&what[1..]).map_or("channel", |c| c.name.as_str()) } else { name })),
            Some('!') => out.push_str(&format!("@{}", if name.is_empty() { &what[1..] } else { name.trim_start_matches('@') })),
            _ if name.is_empty() || what.ends_with(name) => out.push_str(what.trim_start_matches("mailto:")),
            _ => out.push_str(&format!("{name} ({what})")),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    words_of::entities(&out)
}
