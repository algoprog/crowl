//! Mailboxes in one long file, as downloads of one's own data have them ("All mail Including Spam and Trash.mbox").

use std::io::{BufRead, Read};

use anyhow::Result;
use crowler_core::source::Sink;
use crowler_core::{Found, Millis};
use mail_parser::MessageParser;

use super::{Beside, VERSION, found, unwanted};

/// The end of a longer message is attachments: it is not kept in memory.
const LARGEST: usize = 60_000_000;

/// Goes through the messages of a mailbox. `f` gets the line before each, which can hold its number.
pub fn each(mut r: Box<dyn BufRead>, f: &mut dyn FnMut(&str, &[u8]) -> Result<()>) -> Result<()> {
    let (mut line, mut raw, mut from) = (vec![], vec![], None::<String>);
    let mut empty_before = true;
    loop {
        line.clear();
        // a line without an end is an attachment that was not broken into lines
        let n = r.by_ref().take(LARGEST as u64).read_until(b'\n', &mut line)?;
        let next = empty_before && separates(&line);
        if (n == 0 || next) && let Some(from) = from.take() {
            f(&from, &raw)?;
            raw.clear();
        }
        if n == 0 {
            return Ok(());
        }
        if next {
            from = Some(String::from_utf8_lossy(line.trim_ascii()).into_owned());
        } else if from.is_some() && raw.len() < LARGEST {
            // ">From " stands for a line of the message that starts with "From ", and ">>From " for ">From "
            let quoted = line.first() == Some(&b'>') && line.trim_ascii_start().iter().find(|b| **b != b'>') == Some(&b'F') && line.iter().skip_while(|b| **b == b'>').take(5).eq(b"From ");
            raw.extend_from_slice(if quoted { &line[1..] } else { &line });
        }
        empty_before = line.trim_ascii().is_empty();
    }
}

/// "From 1610964845928120745@xxx Fri Sep 07 15:56:38 +0000 2018": words of a mail that start with "From" have no time.
fn separates(line: &[u8]) -> bool {
    line.starts_with(b"From ") && line.len() < 400 && line.windows(6).any(|w| w[0].is_ascii_digit() && w[1].is_ascii_digit() && w[2] == b':' && w[3].is_ascii_digit() && w[4].is_ascii_digit() && w[5] == b':')
}

/// One message of a mailbox, and what is known of it before it is read.
pub struct One {
    pub ext: String,
    pub version: String,
    place: String,
    labels: Vec<String>,
    starred: bool,
    unread: bool,
    pub at: Option<Millis>,
}

const STARRED: [&str; 8] = ["starred", "markiert", "destacados", "suivis", "speciali", "com estrela", "met ster", "stjärnmärkt"];
const UNREAD: [&str; 8] = ["unread", "ungelesen", "no leídos", "non lus", "da leggere", "não lidas", "ongelezen", "oläst"];
/// Labels that say only what a mail program does with a mail.
const PLAIN: [&str; 7] = ["opened", "archived", "category updates", "category promotions", "category social", "category personal", "category forums"];

/// None for what is not a mail, and for spam and what was thrown away.
pub fn one(key: &str, mailbox: &str, from: &str, raw: &[u8]) -> Option<One> {
    let head = MessageParser::default().parse_headers(raw)?;
    let labels: Vec<String> = head.header("X-Gmail-Labels").and_then(|h| h.as_text()).map(|l| l.split(',').map(|l| l.trim().trim_matches('"').to_string()).filter(|l| !l.is_empty()).collect()).unwrap_or_default();
    if labels.iter().any(|l| unwanted(l)) || labels.is_empty() && unwanted(mailbox) {
        return None;
    }
    let is = |names: &[&str]| labels.iter().any(|l| names.contains(&l.to_lowercase().as_str()));
    // Google puts its own number of the mail before the "@"
    let number = from.strip_prefix("From ").and_then(|f| f.split('@').next()).filter(|n| n.len() > 14 && n.bytes().all(|b| b.is_ascii_digit()));
    let id = number.map(str::to_string).or_else(|| head.message_id().map(str::to_string)).unwrap_or_else(|| format!("{:?}{:?}{:?}", head.date(), head.subject(), head.from()));
    let mut sum = flate2::Crc::new();
    sum.update(raw);
    Some(One {
        ext: format!("{key}:{:016x}", crowler_core::hash64(&[&id])),
        version: format!("{VERSION}.{:x}.{}", sum.sum(), raw.len()),
        place: mailbox.into(),
        starred: is(&STARRED),
        unread: is(&UNREAD),
        at: super::date(&head),
        labels: labels.into_iter().filter(|l| !PLAIN.contains(&l.to_lowercase().as_str()) && !STARRED.contains(&l.to_lowercase().as_str()) && !UNREAD.contains(&l.to_lowercase().as_str())).collect(),
    })
}

impl One {
    /// Reads the message itself.
    pub fn read(self, from: &str, raw: &[u8], out: &mut dyn Sink) -> Result<Option<Found>> {
        let number = from.strip_prefix("From ").and_then(|f| f.split('@').next()).and_then(|n| n.parse::<u64>().ok()).filter(|n| *n > 100_000_000_000_000);
        let beside = Beside { ext: self.ext, place: self.place, starred: self.starred, unread: self.unread, labels: self.labels, files: vec![] };
        let item = found(raw, &beside, |id| number.map_or_else(|| format!("mid:{}", super::in_address(id)), |n| format!("https://mail.google.com/mail/#all/{n:x}")), out)?;
        Ok(item.map(|mut f| {
            f.version = self.version;
            f
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_starts_with_from_is_not_always_a_new_mail() {
        let all = "From 1610964845928120745@xxx Sun Mar 01 12:00:00 +0000 2026\r\nSubject: One\r\n\r\nHello\r\n\r\nFrom here on it is easy.\r\n>From me\r\n\r\nFrom 1610964845928120746@xxx Sun Mar 01 12:00:00 +0000 2026\r\nSubject: Two\r\n\r\nBye\r\n";
        let mut got = vec![];
        each(Box::new(all.as_bytes()), &mut |from, raw| {
            got.push((from.split('@').next().unwrap_or("").to_string(), String::from_utf8_lossy(raw).into_owned()));
            Ok(())
        })
        .unwrap();
        assert_eq!(got.len(), 2);
        assert!(got[0].1.contains("From here on it is easy.\r\nFrom me") && got[1].1.starts_with("Subject: Two"));
        assert_eq!(got[1].0, "From 1610964845928120746");
    }
}
