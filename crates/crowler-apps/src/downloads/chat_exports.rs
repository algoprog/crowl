//! The chats Telegram and WhatsApp save to files, put together from all the exports there are.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use crowler_core::Media;
use serde_json::{Map, Value};

use super::json::each_in;
use super::recognise::Service;
use super::{Desk, Ended, Set, short};
use crate::chats::{Chat, Message};
use crate::exports::{telegram_chat, telegram_me, telegram_message, whatsapp_chat};

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    desk.broken = false;
    let mut chats: BTreeMap<String, (Chat, Vec<Message>)> = BTreeMap::new();
    if desk.service == Service::Telegram { telegram(set, &mut chats, desk)? } else { whatsapp(set, &mut chats, desk)? }
    for (chat, messages) in chats.into_values() {
        desk.whole_chat(&chat, messages)?;
    }
    Ok(())
}

/// The newest export comes first, and says what a chat is called.
fn add(chats: &mut BTreeMap<String, (Chat, Vec<Message>)>, chat: Chat, mut messages: Vec<Message>) {
    match chats.get_mut(&chat.id) {
        Some((_, all)) => all.append(&mut messages),
        None => {
            chats.insert(chat.id.clone(), (chat, messages));
        }
    }
}

fn telegram(set: &Set, chats: &mut BTreeMap<String, (Chat, Vec<Message>)>, desk: &mut Desk) -> Result<()> {
    for r in &set.roots {
        for e in r.files.iter().filter(|e| e.name() == "result.json") {
            let picture = |p: &str, desk: &mut Desk| -> Option<Media> { r.find(&if e.folder().is_empty() { p.to_string() } else { format!("{}/{p}", e.folder()) }).and_then(|f| desk.picture(f)) };
            let mut me = None;
            // an export of a single chat has its messages at the top, and before them what it is
            let (mut one, mut said) = (Map::new(), vec![]);
            desk.file(e, |desk| {
                each_in(e.lines()?, &["chats", "left_chats"], &mut |key, v| {
                    match key {
                        "personal_information" => me = telegram_me(&v),
                        "chats/list" | "left_chats/list" => {
                            if let Some(chat) = telegram_chat(&v) {
                                let messages = super::json::list(&v, "/messages").iter().filter_map(|m| telegram_message(m, v["type"] == "saved_messages", me.as_deref(), &mut |p| picture(p, desk))).collect();
                                add(chats, chat, messages);
                            }
                        }
                        "messages" => said.extend(telegram_message(&v, one.get("type").is_some_and(|t| t == "saved_messages"), None, &mut |p| picture(p, desk))),
                        _ => {
                            one.insert(key.into(), v);
                        }
                    }
                    Ok(())
                })
            })?;
            if let Some(chat) = telegram_chat(&Value::Object(one)).filter(|_| !said.is_empty()) {
                add(chats, chat, said);
            }
        }
    }
    if desk.broken {
        return Err(Ended::Told.into());
    }
    Ok(())
}

fn whatsapp(set: &Set, chats: &mut BTreeMap<String, (Chat, Vec<Message>)>, desk: &mut Desk) -> Result<()> {
    for r in &set.roots {
        for e in r.files.iter().filter(|e| e.ending() == "txt" && (e.name() == "_chat.txt" || e.name().contains("WhatsApp"))) {
            desk.go_on()?;
            let words = match e.text() {
                Ok(w) => w,
                Err(why) => {
                    desk.unread(e, &why);
                    return Err(Ended::Told.into());
                }
            };
            let folder = if e.folder().is_empty() { r.name.as_str() } else { e.folder_name() };
            let mut picture = |f: &str| r.find(&if e.folder().is_empty() { f.to_string() } else { format!("{}/{f}", e.folder()) }).and_then(|f| desk.picture(f));
            // other texts may have such a name: they have no messages
            let Some((mut chat, mut messages)) = whatsapp_chat(&words, e.stem(), folder, &mut picture) else { continue };
            chat.id = format!("whatsapp {}", chat.name);
            chat.open = "whatsapp://".into();
            // messages have no names of their own; the same words in the same minute are told apart by their order
            let mut again: HashMap<String, usize> = HashMap::new();
            for m in &mut messages {
                let id = short(&[&m.at.to_string(), &m.who, &m.text, m.pictures.first().map_or("", |(_, w)| w.as_str())]);
                let n = again.entry(id.clone()).or_default();
                m.id = format!("{id}.{n}");
                *n += 1;
            }
            add(chats, chat, messages);
        }
    }
    Ok(())
}
