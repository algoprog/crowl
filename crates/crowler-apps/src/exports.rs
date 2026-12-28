//! The forms in which Telegram ("Export Telegram data", as JSON) and WhatsApp ("Export chat", as text) save chats.

use std::path::Path;

use crowler_core::{Media, Millis};
use jiff::civil;
use jiff::tz::TimeZone;
use serde_json::Value;

use crate::chats::{Chat, ME, Message};
use crate::times;

/// What the user's own messages are marked with.
pub fn telegram_me(about: &Value) -> Option<String> {
    about["user_id"].as_i64().map(|n| format!("user{n}"))
}

/// What is said about a chat before its messages. None for what is not a chat.
pub fn telegram_chat(c: &Value) -> Option<Chat> {
    let id = c["id"].as_i64()?;
    let kind = c["type"].as_str().unwrap_or("");
    let mut chat = Chat { id: format!("telegram {id}"), name: c["name"].as_str().unwrap_or(if kind == "saved_messages" { "Saved Messages" } else { "Telegram chat" }).into(), group: kind.contains("group") || kind.contains("channel"), place: "Telegram".into(), open: "tg://".into(), ..Default::default() };
    if kind == "personal_chat" || kind == "bot_chat" {
        chat.people = vec![chat.name.clone()];
        chat.open = format!("tg://user?id={id}");
    }
    Some(chat)
}

/// `picture` finds a picture by its path in the export.
pub fn telegram_message(m: &Value, saved: bool, me: Option<&str>, picture: &mut dyn FnMut(&str) -> Option<Media>) -> Option<Message> {
    if m["type"] != "message" {
        return None;
    }
    let mut words = said(&m["text"]);
    let mut got = Message { id: m["id"].to_string(), at: m["date_unixtime"].as_str().and_then(|s| s.parse::<f64>().ok()).and_then(times::unix).or_else(|| times::json(&m["date"])).unwrap_or(0), ..Default::default() };
    got.who = if saved || me.is_some() && me == m["from_id"].as_str() { ME.into() } else { m["from"].as_str().unwrap_or("Someone").into() };
    if let Some(p) = m["photo"].as_str().and_then(picture) {
        got.pictures.push((p, std::mem::take(&mut words)));
    } else if let Some(f) = m["file_name"].as_str().or(m["file"].as_str()).filter(|_| m["media_type"] != "sticker") {
        words = format!("{words}\n[{}]", Path::new(f).file_name().unwrap_or_default().to_string_lossy()).trim().into();
    }
    got.text = words;
    Some(got)
}

/// Telegram's words are a string, or a list of strings and styled pieces.
fn said(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(|p| p.as_str().or(p["text"].as_str()).unwrap_or("")).collect(),
        _ => String::new(),
    }
}

/// "Ana" of "WhatsApp Chat with Ana" and "WhatsApp Chat - Ana", and of what the phone calls it in other languages.
fn whatsapp_name(n: &str) -> Option<String> {
    const WITH: [&str; 11] = ["with ", "mit ", "con ", "avec ", "com ", "met ", "med ", "z ", "с ", "- ", "-"];
    let i = n.find("WhatsApp")?;
    let (before, after) = (n[..i].trim(), n[i + "WhatsApp".len()..].trim_start_matches([' ', '-']));
    let after = ["Chat", "chat"].iter().find_map(|c| after.strip_prefix(c)).unwrap_or(after).trim();
    let name = WITH.iter().find_map(|w| after.strip_prefix(w)).unwrap_or(after).trim();
    let before = if ["Chat de", "Chat", "Discussion", "Conversa do", "Conversación de", "Чат"].contains(&before) { "" } else { before };
    Some(if name.is_empty() { before } else { name }.to_string()).filter(|n| !n.is_empty())
}

/// A chat as its text file has it; None when no message is in it. `stem` is the name of the file and `folder` the one
/// it lies in, which is where the name of the chat is. `picture` finds a picture beside it.
pub fn whatsapp_chat(words: &str, stem: &str, folder: &str, picture: &mut dyn FnMut(&str) -> Option<Media>) -> Option<(Chat, Vec<Message>)> {
    let lines = lines(words);
    if lines.is_empty() {
        return None;
    }
    let name = whatsapp_name(stem).or_else(|| whatsapp_name(folder)).unwrap_or(if stem == "_chat" { folder } else { stem }.to_string());
    let mut people: Vec<String> = vec![];
    for (_, who, _) in &lines {
        if !people.contains(who) {
            people.push(who.clone());
        }
    }
    // the export does not say who the user is; in a chat of two it is the one the chat is not named after
    let me = (people.len() == 2 && people.contains(&name)).then(|| people.iter().find(|p| **p != name).cloned()).flatten();
    people.retain(|p| Some(p) != me.as_ref());
    let chat = Chat { name, group: people.len() > 1, people, place: "WhatsApp".into(), ..Default::default() };
    let mut messages = vec![];
    for (n, (at, who, said)) in lines.into_iter().enumerate() {
        let mut m = Message { id: n.to_string(), at, who: if Some(&who) == me.as_ref() { ME.into() } else { who }, ..Default::default() };
        // "<attached: 0001-PHOTO.jpg>" on iPhone, "IMG-1.jpg (file attached)" on Android
        let sent = said.split_once("<attached: ").and_then(|(_, r)| r.split_once('>')).map(|(f, _)| f.trim().to_string()).or_else(|| said.lines().next().and_then(|l| l.strip_suffix(" (file attached)")).map(|f| f.trim_start_matches('\u{200e}').to_string()));
        m.text = said.replace('\u{200e}', "");
        if let Some(p) = sent.and_then(|f| picture(&f)) {
            let words = m.text.lines().filter(|l| !l.contains("<attached: ") && !l.ends_with(" (file attached)")).collect::<Vec<_>>().join("\n");
            m.pictures.push((p, words));
            m.text = String::new();
        }
        messages.push(m);
    }
    Some((chat, messages))
}

/// The day and the clock as they are written, and the name and the text when someone said something.
type Line = ([i16; 3], [i8; 3], Option<(String, String)>);

/// The messages of an exported chat: "[14.03.26, 09:05:01] Ana: hello" or "3/14/26, 9:05 AM - Ana: hello", with more
/// lines below when a message has them. Lines without a name ("Ana joined") are the app's own.
fn lines(all: &str) -> Vec<(Millis, String, String)> {
    let mut found: Vec<Line> = vec![];
    for l in all.lines() {
        match head(l) {
            Some((day, clock, rest)) => found.push((day, clock, rest.split_once(": ").map(|(w, t)| (w.trim_matches(['\u{200e}', '\u{202a}', '\u{202c}', ' ']).to_string(), t.to_string())))),
            None => {
                if let Some((_, _, Some((_, t)))) = found.last_mut() {
                    t.push('\n');
                    t.push_str(l);
                }
            }
        }
    }
    // day or month first depends on the phone: a number over 12 anywhere tells
    let month_first = found.iter().any(|(d, _, _)| d[1] > 12) && !found.iter().any(|(d, _, _)| d[0] > 12);
    found
        .into_iter()
        .filter_map(|([a, b, c], [h, m, s], said)| {
            let (who, words) = said?;
            let (y, mo, d) = if a > 31 { (a, b, c) } else if month_first { (c, a, b) } else { (c, b, a) };
            let y = if y < 100 { y + 2000 } else { y };
            let at = civil::DateTime::new(y, mo as i8, d as i8, h, m, s, 0).ok()?.to_zoned(TimeZone::system()).ok()?;
            Some((at.timestamp().as_millisecond(), who, words))
        })
        .collect()
}

/// The date, the time, and what comes after them.
fn head(l: &str) -> Option<([i16; 3], [i8; 3], &str)> {
    let l = l.trim_start_matches(['\u{200e}', '\u{feff}']);
    let (when, rest) = match l.strip_prefix('[') {
        Some(r) => r.split_once("] ")?,
        None => l.split_once(" - ")?,
    };
    if when.len() > 40 || !when.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (day, clock) = when.split_once([',', ' '])?;
    let numbers = |s: &str| -> Vec<i16> { s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).filter_map(|n| n.parse().ok()).collect() };
    let day: [i16; 3] = numbers(day).try_into().ok()?;
    let c = numbers(clock);
    let (mut h, m) = (*c.first()?, *c.get(1)?);
    let letters: String = clock.chars().filter(|c| c.is_alphabetic()).collect::<String>().to_lowercase();
    if letters == "pm" && h < 12 {
        h += 12;
    } else if letters == "am" && h == 12 {
        h = 0;
    }
    Some((day, [h as i8, m as i8, c.get(2).copied().unwrap_or(0) as i8], rest))
}
