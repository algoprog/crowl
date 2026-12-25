//! The formats from before: RTF, and the compound files of Word, PowerPoint, Excel and Outlook up to 2003.

use std::io::{Cursor, Read as _};

use anyhow::{Context, bail};
use cfb::CompoundFile;
use crowl_core::Millis;
use encoding_rs::{Encoding, WINDOWS_1252};

use crate::Res;
use crate::kinds::Form;
use crate::read::{Ctx, Read, Src, locked};
use crate::text::Sections;

fn page(code: u32) -> &'static Encoding {
    let label = match code {
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        874 => "windows-874".into(),
        10000 => "macintosh".into(),
        65001 => "utf-8".into(),
        n => format!("windows-{n}"),
    };
    Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252)
}

// ---- RTF

/// Parts of an RTF file that hold no text for reading.
const ASIDE: &[&str] = &["fonttbl", "colortbl", "stylesheet", "listtable", "listoverridetable", "info", "pict", "object", "themedata", "colorschememapping", "latentstyles", "datastore", "generator", "rsidtbl", "xmlnstbl", "header", "footer", "headerl", "headerr", "footerl", "footerr", "headerf", "footerf", "fldinst", "filetbl", "revtbl", "nonshppict", "bkmkstart", "bkmkend", "mmathPr", "wgrffmtfilter", "pgdsctbl", "expandedcolortbl"];

#[derive(Clone)]
struct Group {
    quiet: bool,
    /// Bytes to leave out after a letter given by its number.
    after: usize,
    /// "title" or "author" of the document.
    fact: u8,
    enc: &'static Encoding,
}

pub(crate) fn rtf(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let b = src.all(128 << 20)?;
    if !b.starts_with(b"{\\rtf") {
        return crate::text::plain(src, "", cx, r);
    }
    let mut out = cx.text();
    let (mut title, mut author) = (String::new(), String::new());
    rtf_text(&b, &mut out, &mut title, &mut author);
    (r.title, r.author) = (title.trim().into(), author.trim().into());
    r.parts = out.done();
    Ok(())
}

fn rtf_text(b: &[u8], out: &mut Sections, title: &mut String, author: &mut String) {
    let mut cur = Group { quiet: false, after: 1, fact: 0, enc: WINDOWS_1252 };
    let mut stack: Vec<Group> = vec![];
    let mut fonts: std::collections::HashMap<i64, &'static Encoding> = Default::default();
    let (mut in_fonts, mut font) = (0usize, 0i64);
    // letters given as bytes wait for the next one: some are two bytes
    let mut bytes: Vec<u8> = vec![];
    let mut wide: Vec<u16> = vec![];
    let (mut i, mut skip) = (0, 0usize);
    let mut star = false;

    fn say(s: &str, g: &Group, out: &mut Sections, title: &mut String, author: &mut String) {
        match g.fact {
            1 => title.push_str(s),
            2 => author.push_str(s),
            _ if !g.quiet => out.push(s),
            _ => {}
        }
    }
    macro_rules! flush {
        () => {
            if !bytes.is_empty() {
                let s = cur.enc.decode_without_bom_handling(&bytes).0.into_owned();
                bytes.clear();
                say(&s, &cur, out, title, author);
            }
            if !wide.is_empty() {
                let s = String::from_utf16_lossy(&wide);
                wide.clear();
                say(&s, &cur, out, title, author);
            }
        };
    }
    while i < b.len() && !out.full() {
        let c = b[i];
        i += 1;
        match c {
            b'{' => {
                flush!();
                if stack.len() < 5000 {
                    stack.push(cur.clone());
                }
                skip = 0;
            }
            b'}' => {
                flush!();
                if let Some(g) = stack.pop() {
                    cur = g;
                }
                if stack.len() < in_fonts {
                    in_fonts = 0;
                }
                skip = 0;
            }
            b'\\' => {
                let Some(&n) = b.get(i) else { break };
                if n == b'\'' {
                    let h = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                    i += 3;
                    if skip > 0 {
                        skip -= 1;
                    } else if let Some(h) = h {
                        if !wide.is_empty() {
                            flush!();
                        }
                        bytes.push(h);
                    }
                    continue;
                }
                if !n.is_ascii_alphabetic() {
                    i += 1;
                    match n {
                        b'*' => star = true,
                        b'\\' | b'{' | b'}' => {
                            if skip > 0 { skip -= 1 } else { bytes.push(n) }
                        }
                        b'~' => {
                            flush!();
                            say("\u{a0}", &cur, out, title, author);
                        }
                        b'_' => bytes.push(b'-'),
                        b'\n' | b'\r' => {
                            flush!();
                            say("\n", &cur, out, title, author);
                        }
                        _ => {}
                    }
                    continue;
                }
                let a = i;
                while i < b.len() && b[i].is_ascii_alphabetic() && i - a < 40 {
                    i += 1;
                }
                let word = std::str::from_utf8(&b[a..i]).unwrap_or("");
                let d = i;
                if b.get(i) == Some(&b'-') {
                    i += 1;
                }
                while i < b.len() && b[i].is_ascii_digit() && i - d < 12 {
                    i += 1;
                }
                let num: Option<i64> = std::str::from_utf8(&b[d..i]).ok().and_then(|n| n.parse().ok());
                if b.get(i) == Some(&b' ') {
                    i += 1;
                }
                let starred = std::mem::take(&mut star);
                if word == "u" {
                    if !bytes.is_empty() {
                        flush!();
                    }
                    wide.push(num.unwrap_or(0) as u16);
                    skip = cur.after;
                    continue;
                }
                flush!();
                match word {
                    "bin" => i = i.saturating_add(num.unwrap_or(0).max(0) as usize),
                    "uc" => cur.after = num.unwrap_or(1).clamp(0, 100) as usize,
                    "ansicpg" => cur.enc = page(num.unwrap_or(1252) as u32),
                    "mac" => cur.enc = encoding_rs::MACINTOSH,
                    "fonttbl" => {
                        in_fonts = stack.len();
                        cur.quiet = true;
                    }
                    "f" => {
                        font = num.unwrap_or(0);
                        if in_fonts == 0
                            && let Some(e) = fonts.get(&font)
                        {
                            cur.enc = e;
                        }
                    }
                    "fcharset" if in_fonts > 0 => {
                        let e = match num.unwrap_or(0) {
                            128 => 932, 129 => 949, 134 => 936, 136 => 950, 161 => 1253, 162 => 1254, 163 => 1258,
                            177 => 1255, 178 => 1256, 186 => 1257, 204 => 1251, 222 => 874, 238 => 1250, 77 => 10000, _ => 0,
                        };
                        if e > 0 {
                            fonts.insert(font, page(e));
                        }
                    }
                    "title" => cur.fact = 1,
                    "author" => cur.fact = 2,
                    w if ASIDE.contains(&w) => cur.quiet = true,
                    "par" | "line" | "row" | "sect" | "page" => say("\n", &cur, out, title, author),
                    "tab" | "cell" => say("\t", &cur, out, title, author),
                    "emdash" => say("—", &cur, out, title, author),
                    "endash" => say("–", &cur, out, title, author),
                    "lquote" => say("‘", &cur, out, title, author),
                    "rquote" => say("’", &cur, out, title, author),
                    "ldblquote" => say("“", &cur, out, title, author),
                    "rdblquote" => say("”", &cur, out, title, author),
                    "bullet" => say("•", &cur, out, title, author),
                    // a kind of part this reader does not know, marked as safe to leave out
                    _ if starred => cur.quiet = true,
                    _ => {}
                }
            }
            b'\r' | b'\n' => {}
            _ => {
                if skip > 0 {
                    skip -= 1;
                } else {
                    if !wide.is_empty() {
                        flush!();
                    }
                    bytes.push(c);
                }
            }
        }
    }
    flush!();
}

// ---- Compound files

type Comp = CompoundFile<Cursor<Vec<u8>>>;

fn open(src: &Src) -> Res<Comp> {
    Ok(CompoundFile::open(Cursor::new(src.all(256 << 20)?.into_owned()))?)
}

fn stream(c: &mut Comp, name: &str) -> Res<Vec<u8>> {
    let mut v = vec![];
    c.open_stream(name)?.take(256 << 20).read_to_end(&mut v)?;
    Ok(v)
}

pub(crate) fn compound(src: &Src, form: Form, head: &[u8], cx: &Ctx, r: &mut Read) -> Res {
    if !head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        // a DOC that is really RTF, a web page or plain text
        return match () {
            _ if head.starts_with(b"{\\rtf") => rtf(src, cx, r),
            _ if head.starts_with(b"PK") => crate::office::docx(src, cx, r),
            _ if crate::text::looks_binary(head) => bail!("not a document"),
            _ if String::from_utf8_lossy(head).to_lowercase().contains("<html") => crate::html::file(src, cx, r),
            _ => crate::text::plain(src, "", cx, r),
        };
    }
    let mut c = open(src)?;
    if c.is_stream("EncryptedPackage") || c.is_stream("EncryptionInfo") {
        return locked();
    }
    summary_of(&mut c, r);
    // the name may be wrong, what is in it is not
    match form {
        _ if c.is_stream("WordDocument") => word(&mut c, cx, r),
        _ if c.is_stream("PowerPoint Document") => slides(&mut c, cx, r),
        _ if c.is_stream("Workbook") || c.is_stream("Book") => {
            r.kind = Some(crowl_core::Kind::Sheet);
            crate::sheet::book(src, Form::Xls, cx, r)
        }
        _ if c.is_stream("__properties_version1.0") => crate::mail::outlook(&mut c, cx, r),
        Form::Name => Ok(()),
        _ => bail!("nothing known in it"),
    }
}

pub(crate) fn summary(src: &Src, r: &mut Read) {
    if let Ok(mut c) = open(src) {
        summary_of(&mut c, r);
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}
pub(crate) fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i.checked_add(8)?)?.try_into().ok()?))
}

/// Hundreds of nanoseconds since 1601.
pub(crate) fn filetime(t: u64) -> Option<Millis> {
    (t > 116_444_736_000_000_000).then(|| ((t - 116_444_736_000_000_000) / 10_000) as Millis)
}

/// Title, author and date, as old Office keeps them.
fn summary_of(c: &mut Comp, r: &mut Read) {
    let Ok(b) = stream(c, "\u{5}SummaryInformation") else { return };
    let _ = (|| -> Option<()> {
        let at = u32_at(&b, 44)? as usize;
        let n = u32_at(&b, at + 4)?.min(100) as usize;
        let mut enc = WINDOWS_1252;
        for i in 0..n {
            let (id, p) = (u32_at(&b, at + 8 + i * 8)?, at.checked_add(u32_at(&b, at + 12 + i * 8)? as usize)?);
            let kind = u32_at(&b, p)?;
            let words = |enc: &'static Encoding| -> Option<String> {
                let n = u32_at(&b, p + 4)? as usize;
                let raw = b.get(p + 8..(p + 8).checked_add(n)?.min(b.len()))?;
                Some(if kind == 31 { utf16(raw) } else { enc.decode_without_bom_handling(raw).0.into_owned() }.trim_end_matches('\0').trim().to_string())
            };
            match (id, kind) {
                (1, 2) => enc = page(u16_at(&b, p + 4)? as u32),
                (2, 30 | 31) => r.title = words(enc)?,
                (4, 30 | 31) => r.author = words(enc)?,
                (12, 64) => r.created = filetime(u64_at(&b, p + 4)?),
                (14, 3) => r.note("pages", u32_at(&b, p + 4)?),
                _ => {}
            }
        }
        Some(())
    })();
}

pub(crate) fn utf16(b: &[u8]) -> String {
    char::decode_utf16(b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]))).map(|c| c.unwrap_or('\u{fffd}')).collect()
}

/// Word 97 to 2003: the text lies in pieces, one or two bytes a letter, and a table says where.
fn word(c: &mut Comp, cx: &Ctx, r: &mut Read) -> Res {
    let d = stream(c, "WordDocument")?;
    let flags = u16_at(&d, 0x0A).context("too short")?;
    if flags & 0x0100 != 0 {
        return locked();
    }
    let t = stream(c, if flags & 0x0200 != 0 { "1Table" } else { "0Table" })?;
    let (at, len) = (u32_at(&d, 0x01A2).context("too short")? as usize, u32_at(&d, 0x01A6).context("too short")? as usize);
    let clx = t.get(at..at.saturating_add(len).min(t.len())).context("no text in it")?;
    let mut i = 0;
    while clx.get(i) == Some(&1) {
        i += 3 + u16_at(clx, i + 1).context("damaged")? as usize;
    }
    if clx.get(i) != Some(&2) {
        bail!("damaged");
    }
    let n = (u32_at(clx, i + 1).context("damaged")? as usize).saturating_sub(4) / 12;
    let p = &clx[i + 5..];
    let mut s = String::new();
    for k in 0..n {
        let (Some(a), Some(z), Some(fc)) = (u32_at(p, k * 4), u32_at(p, k * 4 + 4), u32_at(p, (n + 1) * 4 + k * 8 + 2)) else { break };
        let count = z.saturating_sub(a) as usize;
        let narrow = fc & 0x4000_0000 != 0;
        let from = if narrow { (fc & 0x3FFF_FFFF) as usize / 2 } else { fc as usize };
        let bytes = count.saturating_mul(if narrow { 1 } else { 2 });
        let Some(raw) = d.get(from..from.saturating_add(bytes).min(d.len())) else { continue };
        if narrow { s.push_str(&WINDOWS_1252.decode_without_bom_handling(raw).0) } else { s.push_str(&utf16(raw)) }
        if s.len() > cx.tools.limits.text {
            break;
        }
    }
    let mut out = cx.text();
    // fields: what is asked for (a link, a page number) is left out, what it shows is kept
    let mut asked: Vec<bool> = vec![];
    let mut line = String::new();
    for ch in s.chars() {
        match ch {
            '\u{13}' => asked.push(true),
            '\u{14}' => {
                if let Some(a) = asked.last_mut() {
                    *a = false;
                }
            }
            '\u{15}' => {
                asked.pop();
            }
            _ if asked.contains(&true) => {}
            '\r' | '\u{b}' | '\u{c}' => {
                out.line(&line);
                line.clear();
            }
            '\u{7}' => line.push('\t'),
            '\u{1e}' => line.push('-'),
            '\t' => line.push('\t'),
            c if c < ' ' || c == '\u{1f}' => {}
            c => line.push(c),
        }
    }
    out.line(&line);
    r.parts = out.done();
    Ok(())
}

/// PowerPoint 97 to 2003: records in records; two kinds hold text.
fn slides(c: &mut Comp, cx: &Ctx, r: &mut Read) -> Res {
    if c.is_stream("EncryptedSummary") {
        return locked();
    }
    let b = stream(c, "PowerPoint Document")?;
    let mut out = cx.text();
    let (mut i, mut n) = (0, 0u32);
    // the texts of all slides are listed once, in order ("SlideListWithText"), before the slides themselves
    let mut last = String::new();
    while let (Some(head), Some(kind), Some(len)) = (u16_at(&b, i), u16_at(&b, i + 2), u32_at(&b, i + 4)) {
        i += 8;
        let len = len as usize;
        if head & 0xF == 0xF {
            // a record of records: go in, but not into notes and master slides, which repeat
            if matches!(kind, 1016 | 1035) {
                i = i.saturating_add(len);
            }
            continue;
        }
        let Some(raw) = b.get(i..i.saturating_add(len).min(b.len())) else { break };
        let text = match kind {
            // a new slide in the list
            1011 => {
                n += 1;
                out.at(&format!("slide {n}"));
                String::new()
            }
            4000 => utf16(raw),
            4008 => WINDOWS_1252.decode_without_bom_handling(raw).0.into_owned(),
            _ => String::new(),
        };
        let text = text.replace(['\r', '\u{b}'], "\n");
        if text.trim().len() > 1 && text != last && text.trim() != "*" {
            out.line(&text);
            last = text;
        }
        if out.full() {
            break;
        }
        i = i.saturating_add(len);
    }
    if n > 0 {
        r.note("slides", n);
    }
    r.parts = out.done();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowl_core::Part;
    use std::time::{Duration, Instant};

    fn text(b: &[u8]) -> (String, String, String) {
        let mut out = Sections::new(100_000, Instant::now() + Duration::from_secs(9));
        let (mut t, mut a) = (String::new(), String::new());
        rtf_text(b, &mut out, &mut t, &mut a);
        (out.done().into_iter().map(|p| match p { Part::Text { text, .. } => text, _ => String::new() }).collect(), t, a)
    }

    #[test]
    fn rtf_by_hand() {
        let b = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Helvetica;}{\f1\fcharset161 Arial;}}{\info{\title The plan}{\author Ann}}{\*\unknown gone}{\header gone}\f0 Caf\'e9 \u8364? 5\par \f1\'ca\'e1\'eb\'e7\f0\par\pard {\field{\*\fldinst HYPERLINK gone}{\fldrslt a link}}\~\{x\}}";
        let (t, title, author) = text(b);
        assert_eq!((title.as_str(), author.as_str()), ("The plan", "Ann"));
        assert_eq!(t, "Café € 5\nΚαλη\na link\u{a0}{x}");
    }

    #[test]
    fn rtf_that_is_broken() {
        text(b"{\\rtf1 \\bin99999999999 x");
        text(&b"{".repeat(100_000));
        text(b"{\\rtf1 \\'");
        text(b"{\\rtf1 \\u");
        text(b"\\");
    }
}
