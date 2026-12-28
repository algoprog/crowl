//! Chats as conversations: the messages of a chat in windows short enough to say one thing, one item each.
//!
//! A new window starts after a long silence, or when one is full. Where windows start depends only on what came
//! before, and each is named after its first message, so when messages arrive only the last window changes.

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::Sink;
use crowler_core::{Found, Kind, Media, Millis, Part, hash64};
use serde_json::{Value, json};

use crate::ledger::{Ledger, skipped};
use crate::times;

/// Hours without a message after which the next one starts something new.
const SILENCE: Millis = 4 * 3_600_000;
/// A window fits in one passage of the default length.
const CHARS: usize = 1350;
const MESSAGES: usize = 40;

/// The user, in the lines of a chat.
pub const ME: &str = "Me";

#[derive(Clone, Debug, Default)]
pub struct Chat {
    /// The same each time, in its app.
    pub id: String,
    pub name: String,
    pub group: bool,
    /// Everyone in it but the user.
    pub people: Vec<String>,
    /// What opens it.
    pub open: String,
    /// Where it is: the app, or the account.
    pub place: String,
}

#[derive(Clone, Debug, Default)]
pub struct Message {
    pub id: String,
    pub at: Millis,
    /// `ME` for the user.
    pub who: String,
    pub text: String,
    /// Pictures that came with it, and their captions.
    pub pictures: Vec<(Media, String)>,
    pub starred: bool,
}

/// Hands in a chat whose mark changed. `messages` are in order of time.
pub fn hand_in(chat: &Chat, mark: &str, messages: Vec<Message>, how: &AppSource, ledger: &mut Ledger, out: &mut dyn Sink) -> Result<()> {
    let mut names = vec![];
    if !skipped(how, &[&chat.name, &chat.id]) {
        let since = times::since(how.days);
        for w in windows(messages) {
            // cut off by whole windows, so that the others stay as they are while time goes by
            if since.is_some_and(|s| w.last().is_some_and(|m| m.at < s)) {
                continue;
            }
            let item = window(chat, &w);
            names.push(item.ext.clone());
            if out.version(&item.ext).is_some_and(|v| v == item.version) {
                out.same(&item.ext);
            } else {
                out.put(item)?;
            }
        }
    }
    ledger.keep(out, &chat.id, mark, names, Value::Null);
    Ok(())
}

fn length(m: &Message) -> usize {
    m.who.chars().count() + m.text.chars().count() + 3
}

fn windows(messages: Vec<Message>) -> Vec<Vec<Message>> {
    let mut all: Vec<Vec<Message>> = vec![];
    let (mut chars, mut last) = (0, 0);
    for m in messages.into_iter().filter(|m| !m.text.trim().is_empty() || !m.pictures.is_empty()) {
        let n = length(&m);
        match all.last_mut() {
            Some(w) if m.at - last < SILENCE && w.len() < MESSAGES && chars + n <= CHARS => {
                chars += n;
                last = m.at;
                w.push(m);
            }
            _ => {
                (chars, last) = (n, m.at);
                all.push(vec![m]);
            }
        }
    }
    all
}

fn window(chat: &Chat, w: &[Message]) -> Found {
    let (first, last) = (&w[0], &w[w.len() - 1]);
    let mut f = Found::new(Kind::Message, format!("{}:{}", chat.id, first.id), &chat.name);
    f.open = chat.open.clone();
    f.place = chat.place.clone();
    f.created = (first.at != 0).then_some(first.at);
    f.modified = (last.at != 0).then_some(last.at);
    f.starred = w.iter().any(|m| m.starred);
    f.people = chat.people.clone();
    for m in w {
        if m.who != ME && !m.who.is_empty() && !f.people.contains(&m.who) {
            f.people.push(m.who.clone());
        }
    }
    f.author = w.iter().map(|m| &m.who).find(|n| *n != ME && !n.is_empty()).or(chat.people.first().filter(|_| !chat.group)).cloned().unwrap_or_else(|| ME.into());
    let (mut lines, mut from) = (String::new(), first.at);
    let mut end = |lines: &mut String, from: Millis| {
        if !lines.is_empty() {
            f.parts.push(Part::at(std::mem::take(lines), times::say(from)));
        }
    };
    let mut pictures = vec![];
    for m in w {
        if !m.text.trim().is_empty() {
            if lines.is_empty() {
                from = m.at;
            } else {
                lines.push('\n');
            }
            if !m.who.is_empty() {
                lines.push_str(&m.who);
                lines.push_str(": ");
            }
            lines.push_str(m.text.trim());
        }
        for (media, words) in &m.pictures {
            let words = if words.is_empty() { format!("{} sent a picture", m.who) } else { format!("{}: {words}", m.who) };
            pictures.push(Part::Picture { media: media.clone(), place: times::say(m.at), words, page: false });
        }
    }
    end(&mut lines, from);
    f.parts.append(&mut pictures);
    f.extra.insert("messages".into(), json!(w.len()));
    if chat.group {
        f.extra.insert("group".into(), json!(true));
    }
    f.version = version(&f);
    f
}

/// A change mark made of everything an item says, for apps that keep none.
pub fn version(f: &Found) -> String {
    let parts: Vec<String> = f
        .parts
        .iter()
        .map(|p| match p {
            Part::Text { text, place } => format!("{place}\n{text}"),
            Part::Picture { media, place, words, page } => format!("{}\n{place}\n{words}\n{page}", media.code()),
        })
        .collect();
    let facts = [
        f.kind.map_or("", |k| k.id()).to_string(),
        f.people.join("\n"),
        format!("{:?} {:?} {} {} {}", f.created, f.modified, f.starred, f.size, f.mime),
        serde_json::to_string(&f.extra).unwrap_or_default(),
    ];
    let mut all: Vec<&str> = vec![&f.title, &f.open, &f.place, &f.author];
    all.extend(facts.iter().map(String::as_str));
    all.extend(parts.iter().map(String::as_str));
    format!("{:016x}", hash64(&all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::source::Tray;

    const MIN: Millis = 60_000;

    fn chat() -> Chat {
        Chat { id: "c1".into(), name: "Hiking 🏔".into(), group: true, people: vec!["Ana".into()], ..Default::default() }
    }
    fn say(n: i64, at: Millis, who: &str, text: &str) -> Message {
        Message { id: n.to_string(), at, who: who.into(), text: text.into(), ..Default::default() }
    }
    fn read(t: &mut Tray, m: &[Message], how: &AppSource) {
        (t.same, t.gone) = Default::default();
        let mut l = Ledger::open(t, how, 1);
        hand_in(&chat(), &format!("{}", m.len()), m.to_vec(), how, &mut l, t).unwrap();
        l.close(t, true);
    }

    #[test]
    fn only_the_last_window_changes_when_messages_arrive() {
        let t0 = 1_772_366_400_000;
        let mut m: Vec<Message> = (0..100).map(|i| say(i, t0 + i * MIN, if i % 2 == 0 { "Ana" } else { ME }, &format!("message number {i}"))).collect();
        let (mut t, how) = (Tray::new(), AppSource::default());
        read(&mut t, &m, &how);
        assert_eq!(t.items.keys().collect::<Vec<_>>(), ["c1:0", "c1:40", "c1:80"]);
        assert!(t.text("c1:0").starts_with("Ana: message number 0\nMe: message number 1\n"));
        m.push(say(100, t0 + 100 * MIN, "Bob", "שלום לכולם"));
        read(&mut t, &m, &how);
        assert_eq!((t.same.len(), t.items.len()), (2, 3));
        let last = &t.items["c1:80"];
        assert!(t.text("c1:80").ends_with("Bob: שלום לכולם"));
        assert_eq!((last.people.clone(), last.modified), (vec!["Ana".to_string(), "Bob".into()], Some(t0 + 100 * MIN)));
        // a silence, then something new
        m.push(say(101, t0 + 100 * MIN + SILENCE, "Ana", "morning"));
        read(&mut t, &m, &how);
        assert_eq!((t.same.len(), t.items.len()), (3, 4));
        // one deleted in the last conversation, then the chat left out
        m.pop();
        read(&mut t, &m, &how);
        assert_eq!(t.gone.iter().collect::<Vec<_>>(), ["c1:101"]);
        read(&mut t, &m, &AppSource { skip: vec!["hiking 🏔".into()], ..Default::default() });
        assert!(t.items.is_empty());
    }

    #[test]
    fn a_full_window_starts_the_next_and_empty_messages_are_left_out() {
        let long = "word ".repeat(150);
        let w = windows(vec![say(1, 0, "A", &long), say(2, 1, "B", " "), say(3, 2, "B", &long), say(4, 3, "A", "ok"), say(5, 4, "A", &"x".repeat(9000))]);
        assert_eq!(w.iter().map(|w| w[0].id.as_str()).collect::<Vec<_>>(), ["1", "3", "5"]);
    }

    #[test]
    fn pictures_come_after_the_words_with_who_sent_them() {
        let mut a = say(1, 1_772_366_400_000, "Ana", "");
        a.pictures = vec![(Media::File("/x.jpg".into()), "the summit".into())];
        let f = window(&chat(), &[a]);
        assert!(matches!(&f.parts[..], [Part::Picture { words, .. }] if words == "Ana: the summit"));
    }
}
