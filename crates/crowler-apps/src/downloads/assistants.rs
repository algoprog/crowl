//! ChatGPT and Claude: conversations as sessions, like those of the assistants on this computer.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use crowler_core::{Kind, Millis, Part};
use serde_json::Value;

use super::json::{each, id, list, text};
use super::pack::Entry;
use super::{Desk, Items, Set, words};
use crate::sessions::{self, About, Talk, Who};
use crate::{text as words_of, times};

/// Characters of a pasted text or of a document the assistant wrote that are kept.
const LONG: usize = 20_000;

/// Hands in a conversation, unless a newer download had it.
fn give(t: &Talk, about: &About, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let found = sessions::of(desk.here, desk.how, t, about);
    for f in found {
        items.add(desk, f)?;
    }
    Ok(())
}

pub fn chatgpt(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "json" && e.name().to_lowercase().starts_with("conversations"));
    let pictures = Pictures::of(set);
    // pictures come in archives of their own: a new one can bring what was missing
    let about: Vec<&Entry> = files.iter().copied().chain(pictures.by_id.values().copied()).collect::<Vec<_>>();
    let mut about: Vec<&Entry> = about.into_iter().chain(set.those(|e| e.name() == "library_files.json")).collect();
    about.sort_by(|a, b| a.path.cmp(&b.path));
    let Some(mut items) = desk.part("chats", if files.is_empty() { &[] } else { &about })? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| {
            each(e.lines()?, &mut |_, c| {
                let number = [id(&c, "/conversation_id"), id(&c, "/id")].into_iter().find(|i| !i.is_empty()).unwrap_or_default();
                if number.is_empty() || items.has(&number) {
                    return Ok(());
                }
                let mut t = Talk { id: items.name(&number), ..Default::default() };
                t.titled(1, text(&c, "/title"));
                for m in branch(&c) {
                    turn(m, &number, &pictures, &mut t, desk);
                }
                t.created = times::json(&c["create_time"]).or(t.created);
                t.modified = times::json(&c["update_time"]).or(t.modified);
                let about = About { assistant: "ChatGPT".into(), open: format!("https://chatgpt.com/c/{number}"), place: "ChatGPT".into(), starred: c["is_starred"] == true, ..Default::default() };
                give(&t, &about, &mut items, desk)
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

/// The messages on screen: a conversation is a tree, because a question can be asked again in other words.
fn branch(c: &Value) -> Vec<&Value> {
    let Some(all) = c["mapping"].as_object() else { return vec![] };
    let time = |v: &Value| v["message"]["create_time"].as_f64().unwrap_or(0.0);
    let mut at = text(c, "/current_node").to_string();
    if !all.contains_key(&at) {
        // the branch that ends last
        at = all.iter().filter(|(_, v)| list(v, "/children").is_empty()).max_by(|a, b| time(a.1).total_cmp(&time(b.1))).map(|(k, _)| k.clone()).unwrap_or_default();
    }
    let (mut path, mut seen) = (vec![], HashSet::new());
    while let Some(n) = all.get(&at) {
        if !seen.insert(at.clone()) {
            break;
        }
        if n["message"].is_object() {
            path.push(&n["message"]);
        }
        at = text(n, "/parent").to_string();
    }
    path.reverse();
    path
}

fn turn(m: &Value, conversation: &str, pictures: &Pictures, t: &mut Talk, desk: &mut Desk) {
    let (role, content, about) = (text(m, "/author/role"), &m["content"], &m["metadata"]);
    let at = times::json(&m["create_time"]);
    let kind = text(content, "/content_type");
    if about["is_visually_hidden_from_conversation"] == true || role == "system" || !["text", "multimodal_text", ""].contains(&kind) && kind != "code" {
        return;
    }
    let to = [text(m, "/recipient"), "all"].into_iter().find(|r| !r.is_empty()).unwrap_or("all");
    let who = if role == "user" { Who::Me } else { Who::Assistant };
    let mut said: Vec<String> = vec![];
    let mut shown: Vec<(String, String)> = vec![];
    for p in list(content, "/parts") {
        match p {
            Value::String(s) => said.push(s.clone()),
            p => {
                let words = [text(p, "/metadata/dalle/prompt"), text(p, "/metadata/generation/prompt")].into_iter().find(|w| !w.is_empty()).unwrap_or("");
                match text(p, "/content_type") {
                    "image_asset_pointer" => shown.push((text(p, "/asset_pointer").into(), words.into())),
                    "audio_transcription" | "text" => said.push(text(p, "/text").into()),
                    _ => {}
                }
            }
        }
    }
    let said = said.join("\n");
    match () {
        // a document beside the chat ("canvas") is written with a tool, and is an answer all the same
        _ if role == "assistant" && to.starts_with("canmore.create") => {
            if let Ok(d) = serde_json::from_str::<Value>(&said) {
                t.say(who, &words_of::cut(&format!("{}\n{}", text(&d, "/name"), text(&d, "/content")), LONG), at);
            }
        }
        // what goes to a tool, or comes from one, is not said to anyone
        _ if role == "tool" || to != "all" || kind == "code" => {}
        _ => {
            let interactive = text(about, "/model_dil_v2/fallbackMarkdown");
            t.say(who, &without_marks(if interactive.is_empty() { &said } else { interactive }), at);
        }
    }
    for a in list(about, "/attachments") {
        let (number, name) = (text(a, "/id"), text(a, "/name"));
        if shown.iter().any(|(p, _)| p.contains(number) && !number.is_empty()) {
            continue;
        }
        if pictures.find(number).is_some() && (text(a, "/mime_type").starts_with("image/") || crate::recipe::is_picture(Path::new(name))) {
            shown.push((number.into(), name.into()));
        } else if !name.is_empty() {
            t.say(who, &format!("[{name}]"), at);
        }
    }
    // since the middle of 2026 pictures that ChatGPT made are often only in a list beside the chats
    let made = pictures.made.get(&(conversation.to_string(), text(m, "/id").to_string())).into_iter().flatten().map(|n| (n.clone(), String::new()));
    let made: Vec<(String, String)> = made.filter(|(n, _)| !shown.iter().any(|(p, _)| p.contains(n.as_str()))).collect();
    for (number, words) in shown.into_iter().chain(made) {
        if let Some(media) = pictures.find(&number).and_then(|e| desk.picture(e)) {
            t.show(media, &words, at);
        }
    }
}

/// Marks for sources, in letters that are in no alphabet: "\u{e200}cite\u{e202}turn0search1\u{e201}".
fn without_marks(s: &str) -> String {
    if !s.contains(['\u{e200}', '\u{e201}', '\u{e202}', '【']) {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(['\u{e200}', '【']) {
        out.push_str(&rest[..i]);
        let mark = &rest[i..];
        let Some(end) = mark.find(['\u{e201}', '】']) else {
            rest = "";
            break;
        };
        // "【12†source】" is a mark, "【重要】" is a word
        if mark.starts_with('【') && !mark[..end].contains('†') {
            out.push_str(&mark[..end + '】'.len_utf8()]);
        }
        rest = &mark[end + 3..];
    }
    out.push_str(rest);
    out.replace(['\u{e200}', '\u{e201}', '\u{e202}'], "")
}

/// The files of an export of ChatGPT by the numbers messages know them by.
struct Pictures<'a> {
    by_id: HashMap<String, &'a Entry>,
    /// What was made in a message, by conversation and message.
    made: HashMap<(String, String), Vec<String>>,
}

impl<'a> Pictures<'a> {
    fn of(set: &'a Set) -> Pictures<'a> {
        let mut all = Pictures { by_id: HashMap::new(), made: HashMap::new() };
        for e in set.files() {
            if let Some(n) = file_number(e.name()) {
                all.by_id.entry(n.into()).or_insert(e);
            }
        }
        for e in set.files().filter(|e| e.name() == "library_files.json") {
            let _ = e.lines().and_then(|r| {
                each(r, &mut |_, f| {
                    let number = text(&f, "/file_id");
                    if !number.is_empty() && text(&f, "/mime_type").starts_with("image/") {
                        all.made.entry((text(&f, "/origination_thread_id").into(), text(&f, "/origination_message_id").into())).or_default().push(number.into());
                    }
                    Ok(())
                })
            });
        }
        all
    }
    /// "sediment://file_0000…", "file-service://file-AbC", or the number alone.
    fn find(&self, pointer: &str) -> Option<&'a Entry> {
        self.by_id.get(file_number(pointer.rsplit('/').next()?)?).copied()
    }
}

/// "file-AbC123" of "file-AbC123-holiday.png", "file_0a1b" of "file_0a1b.dat".
fn file_number(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("file-").or(name.strip_prefix("file_"))?;
    let n = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    (n > 5).then(|| &name[..5 + n])
}

pub fn claude(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "json" && e.name().to_lowercase().starts_with("conversations"));
    if let Some(mut items) = desk.part("chats", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                each(e.lines()?, &mut |_, c| {
                    let number = text(&c, "/uuid");
                    if number.is_empty() || items.has(number) {
                        return Ok(());
                    }
                    let mut t = Talk { id: items.name(number), ..Default::default() };
                    t.titled(1, text(&c, "/name"));
                    for m in line(&c) {
                        answer(m, &mut t);
                    }
                    t.created = times::json(&c["created_at"]).or(t.created);
                    t.modified = times::json(&c["updated_at"]).or(t.modified);
                    let about = About { assistant: "Claude".into(), open: format!("https://claude.ai/chat/{number}"), place: "Claude".into(), starred: c["is_starred"] == true, ..Default::default() };
                    give(&t, &about, &mut items, desk)
                })
            })?;
        }
        items.end(desk);
    }

    let files = set.those(|e| e.ending() == "json" && (e.name() == "projects.json" || e.folder().rsplit('/').next() == Some("projects")));
    if let Some(mut items) = desk.part("projects", &files)? {
        for e in &files {
            desk.file(e, |desk| {
                // one project a file since the middle of 2026, a list of them before
                let all: Value = serde_json::from_reader(e.lines()?)?;
                for p in all.as_array().map_or(std::slice::from_ref(&all), Vec::as_slice) {
                    let (number, name) = (text(p, "/uuid"), text(p, "/name"));
                    if number.is_empty() || name.is_empty() || p["is_starter_project"] == true {
                        continue;
                    }
                    let mut f = items.make(Kind::Note, number, name);
                    f.place = "Claude projects".into();
                    f.open = format!("https://claude.ai/project/{number}");
                    f.created = times::json(&p["created_at"]);
                    f.modified = times::json(&p["updated_at"]);
                    words(&mut f, &format!("{}\n{}", text(p, "/description"), text(p, "/prompt_template")));
                    for d in list(p, "/docs") {
                        let said = words_of::cut(text(d, "/content"), LONG);
                        if !said.trim().is_empty() {
                            f.parts.push(Part::at(said, text(d, "/filename")));
                        }
                    }
                    items.add(desk, f)?;
                }
                Ok(())
            })?;
        }
        items.end(desk);
    }
    Ok(())
}

/// The messages on screen, from the last one back to the first. Before 2026 they were only a list.
fn line(c: &Value) -> Vec<&Value> {
    let all = list(c, "/chat_messages");
    if !all.iter().any(|m| m["parent_message_uuid"].is_string()) {
        return all.iter().collect();
    }
    let by: HashMap<&str, &Value> = all.iter().map(|m| (text(m, "/uuid"), m)).collect();
    let mut at = text(c, "/current_leaf_message_uuid");
    if !by.contains_key(at) {
        at = all.last().map_or("", |m| text(m, "/uuid"));
    }
    let (mut path, mut seen) = (vec![], HashSet::new());
    while let Some(m) = by.get(at) {
        if !seen.insert(at) {
            break;
        }
        path.push(*m);
        at = text(m, "/parent_message_uuid");
    }
    path.reverse();
    path
}

fn answer(m: &Value, t: &mut Talk) {
    let who = if ["human", "user"].contains(&text(m, "/sender")) { Who::Me } else { Who::Assistant };
    let at: Option<Millis> = times::json(&m["created_at"]);
    let mut named: Vec<&str> = vec![];
    for a in list(m, "/attachments") {
        let (name, inside) = (text(a, "/file_name"), text(a, "/extracted_content").trim());
        named.push(name);
        let name = if name.is_empty() { "pasted text" } else { name };
        t.say(who, &format!("[{name}]\n{}", words_of::cut(inside, LONG)), at);
    }
    for f in ["/files", "/files_v2"].iter().flat_map(|k| list(m, k)) {
        let name = text(f, "/file_name");
        if !name.is_empty() && !named.contains(&name) {
            named.push(name);
            t.say(who, &format!("[{name}]"), at);
        }
    }
    let mut said = false;
    for b in list(m, "/content") {
        match text(b, "/type") {
            "text" | "voice_note" => {
                said |= !text(b, "/text").trim().is_empty();
                t.say(who, text(b, "/text"), at);
            }
            // a document beside the chat: an answer, written with a tool
            "tool_use" => {
                let i = &b["input"];
                let content = [text(i, "/content"), text(i, "/file_text")].into_iter().find(|c| !c.is_empty()).unwrap_or("");
                let name = [text(i, "/title"), text(i, "/path"), text(i, "/file_path")].into_iter().find(|c| !c.is_empty()).unwrap_or("");
                if !content.is_empty() {
                    t.say(who, &words_of::cut(&format!("{name}\n{content}"), LONG), at);
                }
            }
            _ => {}
        }
    }
    if !said {
        t.say(who, text(m, "/text"), at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_for_sources_go_and_words_stay() {
        assert_eq!(without_marks("Water it.\u{e200}cite\u{e202}turn0search1\u{e201} Then wait."), "Water it. Then wait.");
        assert_eq!(without_marks("See 【12†source】 and 【重要】."), "See  and 【重要】.");
        assert_eq!(without_marks("cut \u{e200}cite"), "cut ");
    }

    #[test]
    fn files_go_by_their_numbers() {
        assert_eq!(file_number("file-AbC123xyz-holiday.png"), Some("file-AbC123xyz"));
        assert_eq!(file_number("file_00000a1b2c.dat"), Some("file_00000a1b2c"));
        assert_eq!(file_number("file-a.png"), None);
        assert_eq!(file_number("filer-AbC123xyz"), None);
    }
}
