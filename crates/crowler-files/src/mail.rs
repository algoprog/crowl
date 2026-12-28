//! Mails kept as files: one (EML, Outlook's MSG), or many (MBOX).

use std::io::{Cursor, Read as _};

use anyhow::Context;
use cfb::CompoundFile;
use crowler_core::Part;
use mail_parser::mailbox::mbox::MessageIterator;
use mail_parser::{Message, MessageParser, MimeHeaders, PartType};

use crate::Res;
use crate::old::{filetime, u64_at, utf16};
use crate::read::{Ctx, Going, Read, Src, read_src};
use crate::text::Sections;

pub(crate) fn one(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let b = src.all(cx.tools.limits.unpacked)?;
    let mut b = &b[..];
    // Apple Mail puts the length on a line of its own first
    if cx.name.to_lowercase().ends_with(".emlx")
        && let Some(i) = b.iter().take(24).position(|c| *c == b'\n')
        && let Some(n) = std::str::from_utf8(&b[..i]).ok().and_then(|n| n.trim().parse::<usize>().ok())
    {
        b = &b[i + 1..(i + 1).saturating_add(n).min(b.len())];
    }
    let m = MessageParser::default().parse(b).context("not a mail")?;
    let mut out = cx.text();
    write(&m, cx, r, &mut out);
    r.parts = out.done();
    attached(&m, cx, r);
    Ok(())
}

/// Who, when and what about, then the text without what is quoted from before.
fn write(m: &Message, cx: &Ctx, r: &mut Read, out: &mut Sections) {
    r.title = m.subject().unwrap_or("").trim().into();
    r.created = m.date().map(|d| d.to_timestamp().saturating_mul(1000)).filter(|t| *t > 0);
    let name = |a: &mail_parser::Addr| a.name().filter(|n| !n.trim().is_empty()).or(a.address()).unwrap_or("").to_string();
    if let Some(f) = m.from().and_then(|f| f.first()) {
        r.author = name(f);
        r.person(&r.author.clone());
    }
    let mut to = vec![];
    for a in [m.to(), m.cc()].into_iter().flatten() {
        for b in a.iter().take(100) {
            let n = name(b);
            r.person(&n);
            to.push(n);
        }
    }
    if !r.title.is_empty() {
        out.line(&r.title);
    }
    if !r.author.is_empty() {
        out.line(&format!("From: {}", r.author));
    }
    if !to.is_empty() {
        out.line(&format!("To: {}", to.into_iter().take(20).collect::<Vec<_>>().join(", ")));
    }
    out.line("");
    for p in m.text_bodies().take(50) {
        match &p.body {
            // the parser makes text of HTML too, but runs the cells of tables together: ours does not
            PartType::Html(h) => drop(crate::html::text(h, out)),
            PartType::Text(t) => out.line(t),
            _ => {}
        }
    }
    if cx.depth == 0 {
        let names: Vec<&str> = m.attachments().filter_map(|a| a.attachment_name()).take(100).collect();
        if !names.is_empty() {
            out.line(&format!("\nAttached: {}", names.join(", ")));
            r.note("attached", names);
        }
    }
}

/// The documents attached to a mail, read as files of their own.
fn attached(m: &Message, cx: &Ctx, r: &mut Read) {
    if cx.depth + 1 >= cx.tools.limits.nested {
        return;
    }
    for a in m.attachments().take(50) {
        if cx.late() {
            break;
        }
        let name = a.attachment_name().unwrap_or("attachment").to_string();
        if let PartType::Message(m) = &a.body {
            let t: String = m.body_text(0).unwrap_or_default().chars().take(200_000).collect();
            r.parts.push(Part::at(format!("{}\n{t}", m.subject().unwrap_or("")), name));
            continue;
        }
        let mime = a.content_type().map(|t| format!("{}/{}", t.ctype(), t.subtype().unwrap_or(""))).unwrap_or_default();
        inner(a.contents(), &name, &mime, cx, r);
    }
}

/// The text of a file inside another, with its name as the place.
pub(crate) fn inner(bytes: &[u8], name: &str, mime: &str, cx: &Ctx, r: &mut Read) {
    // already apart from the app when it matters: no helper of a helper
    let head = &bytes[..bytes.len().min(8192)];
    let t = crate::kinds::settle(name, mime, head);
    if matches!(t.kind, crowler_core::Kind::Image | crowler_core::Kind::Audio | crowler_core::Kind::Video) || bytes.is_empty() {
        return;
    }
    if let Ok(x) = read_src(&Src::Bytes(bytes), name, mime, cx.tools, cx.ix, cx.depth + 1, &Going::default()) {
        for p in x.parts {
            if let Part::Text { text, place } = p {
                r.parts.push(Part::at(text, if place.is_empty() { name.to_string() } else { format!("{name}, {place}") }));
            }
        }
    }
}

pub(crate) fn many(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut out = cx.text();
    let mut n = 0u64;
    for m in MessageIterator::new(src.open()?) {
        let Ok(m) = m else { break };
        let Some(m) = MessageParser::default().parse(m.contents()) else { continue };
        n += 1;
        let day = m.date().map(|d| d.to_rfc3339().chars().take(10).collect::<String>()).unwrap_or_default();
        out.page(&format!("{} {day}", m.subject().unwrap_or("mail")));
        let mut one = Read::default();
        write(&m, cx, &mut one, &mut out);
        for p in one.people {
            r.person(&p);
        }
        if out.full() {
            break;
        }
    }
    r.note("mails", n);
    r.parts = out.done();
    if n == 0 {
        return crate::text::plain(src, "", cx, r);
    }
    Ok(())
}

/// Outlook's own file for one mail.
pub(crate) fn outlook(c: &mut CompoundFile<Cursor<Vec<u8>>>, cx: &Ctx, r: &mut Read) -> Res {
    let mut get = |dir: &str, id: &str| -> Option<String> {
        for (kind, wide) in [("001F", true), ("001E", false)] {
            let Ok(s) = c.open_stream(format!("{dir}__substg1.0_{id}{kind}")) else { continue };
            let mut v = vec![];
            s.take(32 << 20).read_to_end(&mut v).ok()?;
            return Some(if wide { utf16(&v) } else { crate::text::decode(&v) }.trim_end_matches('\0').to_string());
        }
        None
    };
    let subject = get("", "0037").unwrap_or_default();
    let from = get("", "0C1A").or_else(|| get("", "0042")).unwrap_or_default();
    let address = get("", "5D01").or_else(|| get("", "0C1F")).unwrap_or_default();
    let to = get("", "0E04").unwrap_or_default();
    let cc = get("", "0E03").unwrap_or_default();
    let body = get("", "1000").unwrap_or_default();
    let mut files = vec![];
    for i in 0..50 {
        let dir = format!("__attach_version1.0_#{i:08X}/");
        match get(&dir, "3707").or_else(|| get(&dir, "3704")) {
            Some(n) => files.push((dir, n)),
            None => break,
        }
    }
    let read = |c: &mut CompoundFile<Cursor<Vec<u8>>>, name: &str| -> Option<Vec<u8>> {
        let mut v = vec![];
        c.open_stream(name).ok()?.take(128 << 20).read_to_end(&mut v).ok()?;
        Some(v)
    };
    // properties of fixed size, 16 bytes each after 32 of header: sent, or received
    if let Some(p) = read(c, "__properties_version1.0") {
        for want in [0x0039_0040u32, 0x0E06_0040] {
            r.created = r.created.or_else(|| p.get(32..)?.chunks_exact(16).find(|e| e[..4] == want.to_le_bytes()).and_then(|e| filetime(u64_at(e, 8)?)));
        }
    }
    r.title = subject.trim().into();
    r.author = if from.trim().is_empty() { address } else { from };
    r.person(&r.author.clone());
    for n in to.split(';').chain(cc.split(';')) {
        r.person(n);
    }
    let mut out = cx.text();
    for (k, v) in [("", &subject), ("From: ", &r.author), ("To: ", &to), ("Cc: ", &cc)] {
        if !v.trim().is_empty() {
            out.line(&format!("{k}{}", v.trim()));
        }
    }
    out.line("");
    if body.trim().is_empty() {
        if let Some(h) = read(c, "__substg1.0_10130102") {
            crate::html::text(&crate::text::decode(&h), &mut out);
        }
    } else {
        out.line(&body);
    }
    if !files.is_empty() {
        let names: Vec<&str> = files.iter().map(|f| f.1.as_str()).collect();
        out.line(&format!("\nAttached: {}", names.join(", ")));
        r.note("attached", names);
    }
    r.parts = out.done();
    if cx.depth + 1 < cx.tools.limits.nested {
        for (dir, name) in files {
            if let Some(b) = read(c, &format!("{dir}__substg1.0_37010102")) {
                inner(&b, &name, "", cx, r);
            }
        }
    }
    Ok(())
}
