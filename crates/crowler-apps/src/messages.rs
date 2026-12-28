//! Messages on the Mac (iMessage and SMS): ~/Library/Messages/chat.db.
//!
//! Since macOS 13 the words of most messages are only in `attributedBody`, an archive of a styled text in Apple's old
//! "typedstream" form. Tapbacks are messages of their own that point at another one: they are left out.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use crowler_core::Media;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};

use crate::chats::{Chat, ME, Message, hand_in};
use crate::db::{Db, blob, number, text, whole, yes};
use crate::here::Here;
use crate::ledger::Ledger;
use crate::people::People;
use crate::recipe::is_picture;
use crate::times::Dates;

pub struct Messages {
    pub here: Here,
}

const STORE: &str = "~/Library/Messages/chat.db";

impl Reader for Messages {
    fn id(&self) -> &str {
        "messages"
    }
    fn name(&self) -> &str {
        "Messages"
    }
    fn about(&self) -> &str {
        "iMessage and SMS chats, with their pictures"
    }
    fn access(&self) -> Access {
        self.here.access(&[STORE.into()], &[])
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.here.path("~/Library/Messages")]
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let d = Db::open(&self.here.path(STORE))?;
        let people = People::of_this_mac(&self.here);
        let name = |handle: &str| people.name(handle).cloned().unwrap_or_else(|| handle.to_string());
        let mut ledger = Ledger::with(out, format!("{}|{}", crate::ledger::settings(how, 1), people.mark()));

        let handles: HashMap<i64, String> = d.prepare("SELECT ROWID, id FROM handle")?.query_map([], |r| Ok((whole(r, 0), text(r, 1))))?.flatten().collect();
        let mut members: HashMap<i64, Vec<String>> = HashMap::new();
        for (chat, handle) in d.prepare("SELECT chat_id, handle_id FROM chat_handle_join")?.query_map([], |r| Ok((whole(r, 0), whole(r, 1))))?.flatten() {
            if let Some(h) = handles.get(&handle) {
                members.entry(chat).or_default().push(name(h));
            }
        }

        // the same person can have a chat for iMessage and one for SMS: each stays a chat of its own
        let m = |c: &str| d.col("message", "m", &[c]);
        let chats: Vec<(i64, String, String, String, bool, String)> = d
            .prepare(&format!(
                "SELECT c.ROWID, c.guid, c.chat_identifier, {}, {} = 43,
                        count(*) || '.' || max(m.ROWID) || '.' || coalesce(max({}), 0) || '.' || coalesce(max({}), 0)
                   FROM chat c JOIN chat_message_join j ON j.chat_id = c.ROWID JOIN message m ON m.ROWID = j.message_id
                  GROUP BY c.ROWID ORDER BY max(m.ROWID) DESC",
                d.col("chat", "c", &["display_name"]),
                d.col("chat", "c", &["style"]),
                m("date_edited"),
                m("date_retracted"),
            ))?
            .query_map([], |r| Ok((whole(r, 0), text(r, 1), text(r, 2), text(r, 3), yes(r, 4), text(r, 5))))?
            .collect::<rusqlite::Result<_>>()?;

        let mut ask = d.prepare(&format!(
            "SELECT m.ROWID, m.guid, m.text, {}, m.date, m.is_from_me, m.handle_id, {}, {}, {}
               FROM chat_message_join j JOIN message m ON m.ROWID = j.message_id
              WHERE j.chat_id = ?1 ORDER BY m.date, m.ROWID",
            m("attributedBody"),
            m("associated_message_type"),
            m("item_type"),
            m("date_retracted"),
        ))?;
        let mut files = d.prepare(&format!(
            "SELECT j.message_id, a.filename, a.transfer_name, a.mime_type, {}
               FROM message_attachment_join j JOIN attachment a ON a.ROWID = j.attachment_id
               JOIN chat_message_join c ON c.message_id = j.message_id WHERE c.chat_id = ?1 ORDER BY a.ROWID",
            d.col("attachment", "a", &["is_sticker"])
        ))?;

        let (all, mut stopped) = (chats.len() as u64, false);
        for (n, (row, guid, identifier, display, group, mark)) in chats.into_iter().enumerate() {
            if out.stop() {
                stopped = true;
                break;
            }
            out.progress(n as u64, all);
            if ledger.same(&guid, &mark) {
                continue;
            }
            let people = members.remove(&row).unwrap_or_default();
            let chat = Chat {
                name: if !display.is_empty() {
                    display
                } else if group || people.len() > 1 {
                    crate::text::clip(&people.join(", "), 80)
                } else {
                    people.first().cloned().unwrap_or_else(|| name(&identifier))
                },
                group: group || people.len() > 1,
                // a group has no address of its own
                open: if group { "/System/Applications/Messages.app".into() } else { format!("imessage://{identifier}") },
                place: "Messages".into(),
                id: guid,
                people,
            };
            let mut sent: HashMap<i64, Vec<(String, String, String)>> = HashMap::new();
            for (m, a) in files.query_map([row], |r| Ok((whole(r, 0), (text(r, 1), text(r, 2), text(r, 3), yes(r, 4)))))?.flatten() {
                if !a.3 {
                    sent.entry(m).or_default().push((a.0, a.1, a.2));
                }
            }
            let mut messages = vec![];
            let mut rows = ask.query([row])?;
            while let Some(r) = rows.next()? {
                // 2000 to 4000: a tapback, put on or taken off; other item types: "Ana named the chat"
                if whole(r, 7) >= 2000 || whole(r, 8) != 0 || number(r, 9).is_some_and(|t| t > 0.0) {
                    continue;
                }
                let mut words = text(r, 2);
                if words.is_empty() {
                    words = styled(&blob(r, 3)).unwrap_or_default();
                }
                let mut m = Message { id: text(r, 1), at: number(r, 4).and_then(|n| Dates::AppleNs.number(n)).unwrap_or(0), ..Default::default() };
                m.who = if yes(r, 5) { ME.into() } else { handles.get(&whole(r, 6)).map(|h| name(h)).unwrap_or_else(|| chat.name.clone()) };
                // each attachment is a character of its own in the words
                m.text = words.replace(['\u{fffc}', '\u{fffd}'], "").trim().to_string();
                for (file, given, mime) in sent.remove(&whole(r, 0)).unwrap_or_default() {
                    let path = self.here.path(&file);
                    if (mime.starts_with("image/") || is_picture(&path)) && path.is_file() {
                        m.pictures.push((Media::File(path.to_string_lossy().into_owned()), String::new()));
                    } else if !given.is_empty() && !given.ends_with(".pluginPayloadAttachment") {
                        m.text = format!("{}\n[{given}]", m.text).trim().to_string();
                    }
                }
                messages.push(m);
            }
            hand_in(&chat, &mark, messages, how, &mut ledger, out)?;
        }
        Ok(ledger.close(out, !stopped))
    }
}

/// The words of a styled text in an archive of Apple's "typedstream" form.
///
/// The archive starts with its version and "streamtyped". The text is the first object of the class NSString (or
/// NSMutableString): after the name of its classes comes the type "+" (bytes with their length before them), then the
/// length (one byte, or 0x81 and two bytes, or 0x82 and four) and the words.
pub fn styled(b: &[u8]) -> Option<String> {
    if b.get(2..13)? != b"streamtyped" {
        return None;
    }
    let class = [&b"NSMutableString"[..], b"NSString"].iter().filter_map(|n| b.windows(n.len()).position(|w| w == *n).map(|i| i + n.len())).min()?;
    let plus = class + b.get(class..class + 64.min(b.len() - class))?.iter().position(|c| *c == b'+')? + 1;
    let (at, long) = match *b.get(plus)? {
        0x81 => (plus + 3, u16::from_le_bytes(b.get(plus + 1..plus + 3)?.try_into().ok()?) as usize),
        0x82 => (plus + 5, u32::from_le_bytes(b.get(plus + 1..plus + 5)?.try_into().ok()?) as usize),
        n if n < 0x80 => (plus + 1, n as usize),
        _ => return None,
    };
    Some(String::from_utf8_lossy(b.get(at..at.checked_add(long)?)?).into_owned())
}
