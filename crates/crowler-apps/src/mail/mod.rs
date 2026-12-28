//! Mail as mail programs keep it on disk: what is common to all of them, from the bytes of a message to an item.

use anyhow::Result;
use crowler_core::source::Sink;
use crowler_core::{Found, Kind, Media, Millis, Part, hash64};
use mail_parser::{Address, Message, MessageParser, MessagePart, MimeHeaders, PartType};
use serde_json::json;

use crate::recipe::picture_type;
use crate::{text, times};

mod apple;
pub mod mbox;
mod outlook;
mod server;
mod thunderbird;

pub use apple::AppleMail;
pub use outlook::Outlook;
pub use server::Server;
pub use thunderbird::Thunderbird;

/// Raised when mail is read better, so that all is read again.
const VERSION: u32 = 2;
/// Smaller pictures are logos, icons and what tells the sender that a mail was opened.
const PICTURE: usize = 15_000;
const PICTURES: usize = 12;
/// Documents attached to one mail that are read, and how large they may be.
const DOCUMENTS: usize = 8;
const DOCUMENT: usize = 30_000_000;
/// Characters of one mail that are kept: longer ones are logs and lists.
const LONGEST: usize = 200_000;

/// What a mail program knows of a message beside the message itself.
#[derive(Clone, Debug, Default)]
pub struct Beside {
    /// Its name in the source.
    pub ext: String,
    /// The mailbox, for people: "Work / Inbox".
    pub place: String,
    pub starred: bool,
    pub unread: bool,
    pub labels: Vec<String>,
    /// Pictures and names of attachments that are kept beside the message.
    pub files: Vec<std::path::PathBuf>,
}

/// Reads a message and makes an item of it. `open` gets the message's own id.
pub fn found(raw: &[u8], beside: &Beside, open: impl Fn(&str) -> String, out: &mut dyn Sink) -> Result<Option<Found>> {
    let Some(m) = MessageParser::default().parse(raw) else { return Ok(None) };
    if m.from().is_none() && m.subject().is_none() && m.date().is_none() {
        return Ok(None);
    }
    let mut f = Found::new(Kind::Mail, beside.ext.clone(), text::title(m.subject().unwrap_or(""), 300));
    if f.title.is_empty() {
        f.title = "(no subject)".into();
    }
    f.open = m.message_id().map(&open).unwrap_or_default();
    f.place = beside.place.clone();
    f.starred = beside.starred;
    f.created = date(&m);
    f.people = [m.from(), m.to(), m.cc()].into_iter().flatten().flat_map(names).collect();
    f.author = m.from().and_then(|a| names(a).into_iter().next()).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    f.people.retain(|p| seen.insert(p.to_lowercase()));
    f.size = raw.len() as u64;

    let words = body(&m);
    if !words.is_empty() {
        f.parts.push(Part::text(words.chars().take(LONGEST).collect::<String>()));
    }
    let mut attached: Vec<String> = vec![];
    let (mut pictures, mut documents) = (0, 0);
    for p in m.parts.iter().filter(|p| matches!(p.body, PartType::Binary(_) | PartType::InlineBinary(_)) || p.attachment_name().is_some() && !p.is_multipart()) {
        let name = p.attachment_name().unwrap_or("").to_string();
        let bytes = p.contents();
        match picture_type(bytes) {
            Some(kind) if bytes.len() >= PICTURE => {
                if !name.is_empty() {
                    attached.push(name.clone());
                }
                if pictures < PICTURES {
                    pictures += 1;
                    let media = out.keep(&format!("{:016x}-{pictures}.{}", hash64(&[&beside.ext]), kind.rsplit('/').next().unwrap_or("jpeg")), bytes)?;
                    f.parts.push(Part::Picture { media, place: String::new(), words: if name.is_empty() { f.title.clone() } else { name }, page: false });
                }
            }
            Some(_) => {}
            None if !name.is_empty() => {
                if documents < DOCUMENTS && bytes.len() <= DOCUMENT {
                    documents += 1;
                    let mime = p.content_type().map(|t| t.subtype().map_or(t.ctype().to_string(), |s| format!("{}/{s}", t.ctype()))).unwrap_or_default();
                    f.parts.extend(attachment(&name, out.inside(&name, &mime, bytes)));
                }
                attached.push(name);
            }
            None => {}
        }
    }
    for p in &beside.files {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if crate::recipe::is_picture(p) && std::fs::metadata(p).is_ok_and(|m| m.len() >= PICTURE as u64) && pictures < PICTURES {
            pictures += 1;
            f.parts.push(Part::Picture { media: Media::File(p.to_string_lossy().into_owned()), place: String::new(), words: name.clone(), page: false });
        }
        if !attached.contains(&name) {
            attached.push(name);
        }
    }
    if !attached.is_empty() {
        f.parts.push(Part::text(format!("Attachments: {}", attached.join(", "))));
        f.extra.insert("attachments".into(), json!(attached));
    }
    if beside.unread {
        f.extra.insert("unread".into(), json!(true));
    }
    if !beside.labels.is_empty() {
        f.extra.insert("labels".into(), json!(beside.labels));
    }
    if m.header("List-Unsubscribe").is_some() || m.header("List-Id").is_some() {
        f.extra.insert("list".into(), json!(true));
    }
    Ok(Some(f))
}

/// What is in an attachment, with its name as the place: "invoice.pdf, page 2".
fn attachment(name: &str, parts: Vec<Part>) -> impl Iterator<Item = Part> {
    let at = move |place: String| if place.is_empty() { name.to_string() } else { format!("{name}, {place}") };
    parts.into_iter().map(move |p| match p {
        Part::Text { text, place } => Part::Text { text, place: at(place) },
        Part::Picture { media, place, words, page } => Part::Picture { media, place: at(place), words, page },
    })
}

/// When it was sent; a mail without a date, or with one far in the future, has the time it arrived.
fn date(m: &Message) -> Option<Millis> {
    let arrived = m.received().and_then(|r| r.date).map(|d| d.to_timestamp() * 1000);
    let sent = m.date().map(|d| d.to_timestamp() * 1000).filter(|d| *d > 0 && *d < crowler_core::now() + 86_400_000);
    sent.or(arrived)
}

fn names(a: &Address) -> Vec<String> {
    a.iter()
        .filter_map(|a| {
            let address = a.address.as_deref().unwrap_or("").trim();
            // some put the address where the name goes, in quotes
            let name = a.name.as_deref().map(|n| n.trim().trim_matches(['\'', '"'])).filter(|n| !n.is_empty()).unwrap_or(address);
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// The words of a mail: its text, else its HTML as text, without what it quotes.
fn body(m: &Message) -> String {
    let attachment = |p: &MessagePart| p.content_disposition().is_some_and(|d| d.is_attachment());
    let texts: Vec<&str> = m.text_bodies().filter(|p| !attachment(p)).filter_map(|p| if let PartType::Text(t) = &p.body { Some(t.as_ref()) } else { None }).collect();
    let plain = texts.join("\n");
    let own = without_quotes(&plain);
    // "Your mail program cannot show this message": the words are in the HTML
    if own.chars().count() > 40 || m.html_bodies().all(|p| !matches!(p.body, PartType::Html(_))) {
        return own;
    }
    let html: Vec<String> = m.html_bodies().filter_map(|p| if let PartType::Html(h) = &p.body { Some(text::from_html(&without_quoted_html(h))) } else { None }).collect();
    let html = without_quotes(&html.join("\n"));
    if html.chars().count() > own.chars().count() { html } else { own }
}

/// Leaves out the lines a reply repeats from the mail before it. When nothing else is there, they are what was sent.
fn without_quotes(s: &str) -> String {
    let lines: Vec<&str> = s.lines().map(str::trim_end).collect();
    let quoted = |l: &str| l.trim_start().starts_with('>');
    let mut kept: Vec<&str> = vec![];
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        if quoted(l) {
            // the line above says who wrote it: "On Monday, Ana wrote:" (it can be broken into two)
            while kept.last().is_some_and(|k| k.trim().is_empty()) {
                kept.pop();
            }
            if kept.last().is_some_and(|k| k.trim_end().ends_with(':')) {
                let broken = kept.len() > 1 && !kept[kept.len() - 1].contains(char::is_numeric) && kept[kept.len() - 2].contains(char::is_numeric);
                kept.truncate(kept.len() - if broken { 2 } else { 1 });
            }
            while i < lines.len() && (quoted(lines[i]) || lines[i].trim().is_empty() && lines.get(i + 1).is_some_and(|n| quoted(n))) {
                i += 1;
            }
            continue;
        }
        // Outlook puts the whole mail before under a line of its own
        if l.starts_with("-----Original Message-----") || l.starts_with("-----Ursprüngliche Nachricht-----") || l.starts_with("-----Message d'origine-----") || l.starts_with("________________________________") && headers_follow(&lines[i + 1..]) || headers_follow(&lines[i..]) {
            break;
        }
        // the usual mark before a signature
        if lines[i] == "--" && lines.len() - i < 12 {
            break;
        }
        kept.push(lines[i]);
        i += 1;
    }
    let own = text::tidy(&kept.join("\n"));
    if own.trim().is_empty() { text::tidy(s) } else { own }
}

/// "From: … / Sent: … / To: …", as Outlook writes them above the mail it answers, in some languages.
fn headers_follow(lines: &[&str]) -> bool {
    let first: Vec<&str> = lines.iter().map(|l| l.trim().trim_matches('*')).filter(|l| !l.is_empty()).take(3).collect();
    let starts = |i: usize, names: &[&str]| first.get(i).is_some_and(|l| names.iter().any(|n| l.starts_with(n)));
    starts(0, &["From:", "Von:", "De :", "De:", "Da:", "Van:"]) && starts(1, &["Sent:", "Date:", "Gesendet:", "Envoyé :", "Enviado:", "Inviato:", "Verzonden:"]) && starts(2, &["To:", "An:", "À :", "Para:", "A:", "Aan:"])
}

/// Cuts out what mail programs mark as quoted.
fn without_quoted_html(h: &str) -> String {
    let low = h.to_ascii_lowercase();
    // from here on it is the mail before
    let mut end = h.len();
    for mark in ["id=\"divrplyfwdmsg\"", "id=\"appendonsend\"", "id=\"mail-editor-reference-message-container\"", "class=\"gmail_quote\"", "class=\"gmail_quote gmail_quote_container\"", "class=\"yahoo_quoted\"", "class=\"protonmail_quote\""] {
        if let Some(i) = low.find(mark).and_then(|i| low[..i].rfind('<')) {
            // a mail that is passed on is marked in the same way, and is all there is
            let after = &low[i..low.len().min(i + 1500)];
            let forwarded = after.char_indices().count() > 0 && ["forwarded message", "weitergeleitete nachricht", "message transféré"].iter().any(|f| after.contains(f));
            if !forwarded {
                end = end.min(i);
            }
        }
    }
    let mut out = h[..end].to_string();
    while let Some(from) = find_quote(&out) {
        let low = out.to_ascii_lowercase();
        let (mut depth, mut at) = (0, from);
        let to = loop {
            let (open, close) = (low[at..].find("<blockquote"), low[at..].find("</blockquote>"));
            match (open, close) {
                (Some(o), Some(c)) if o < c => {
                    depth += 1;
                    at += o + 11;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    at += c + 13;
                    if depth <= 0 {
                        break at;
                    }
                }
                _ => break out.len(),
            }
        };
        out.replace_range(from..to, "");
    }
    // nothing of the sender's own: keep it all
    if text::from_html(&out).trim().is_empty() { h.into() } else { out }
}

fn find_quote(h: &str) -> Option<usize> {
    let low = h.to_ascii_lowercase();
    low.match_indices("<blockquote").map(|(i, _)| i).find(|i| low[*i..].split('>').next().is_some_and(|tag| tag.contains("cite")))
}

/// Sets the change mark: everything about it but its size.
fn marked(mut f: Found) -> Found {
    f.version = format!("{:x}", hash64(&[&format!("{VERSION}{:?}{:?}{:?}{:?}{}{:?}{}", f.title, f.place, f.people, f.created, f.starred, f.parts, json!(f.extra))]));
    f
}

/// Mailboxes that are left out unless the user names nothing else: what was thrown away, and what was never wanted.
fn unwanted(folder: &str) -> bool {
    const NAMES: [&str; 16] = ["trash", "deleted messages", "deleted items", "bin", "junk", "junk e-mail", "junk email", "spam", "bulk mail", "papierkorb", "gelöschte elemente", "corbeille", "papelera", "cestino", "prullenbak", "unsent messages"];
    folder.split(" / ").any(|p| NAMES.contains(&p.to_lowercase().as_str()))
}

fn too_old(days: u32, at: Option<Millis>) -> bool {
    times::since(days).is_some_and(|s| at.is_some_and(|a| a < s))
}

/// The id as it stands in an address.
fn in_address(id: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    const KEPT: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~').remove(b'@');
    utf8_percent_encode(id.trim_matches(['<', '>']), KEPT).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_keeps_only_its_own_words() {
        assert_eq!(without_quotes("Yes, Tuesday.\n\nOn 1 Mar 2026, Ana wrote:\n> Which day?\n>\n> Ana\n"), "Yes, Tuesday.");
        assert_eq!(without_quotes("Yes.\n\nOn Sun, 1 Mar 2026 at 12:00, Ana Li\n<ana@x.org> wrote:\n\n> Which day?"), "Yes.");
        assert_eq!(without_quotes("> Which day?\nTuesday\n> And where?\nHere\n"), "Tuesday\nHere");
        assert_eq!(without_quotes("Fine.\n\nFrom: Ana\nSent: Monday\nTo: Bo\nSubject: x\n\nWhich day?"), "Fine.");
        assert_eq!(without_quotes("> only this\n> was sent"), "> only this\n> was sent");
        assert_eq!(without_quotes("Dear all,\nFrom: here to there.\nBye"), "Dear all,\nFrom: here to there.\nBye");
    }

    #[test]
    fn quotes_in_html_go_too() {
        let of = |h: &str| text::from_html(&without_quoted_html(h));
        assert_eq!(of("<p>Yes</p><blockquote type=\"cite\"><p>No?</p><blockquote type=\"cite\">older</blockquote></blockquote><p>Bye</p>"), "Yes\n\nBye");
        assert_eq!(of("<div>Yes</div><div class=\"gmail_quote\">On Monday<br>No?</div>"), "Yes");
        assert!(of("<div>See</div><div class=\"gmail_quote\">---------- Forwarded message ---------<br>News</div>").contains("News"));
        assert_eq!(of("<blockquote>a quotation</blockquote>"), "a quotation");
    }
}
