//! The formats from before: RTF, and the compound files of Word, PowerPoint, Excel and Outlook up to 2003.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read as _};

use anyhow::{Context, bail};
use cfb::CompoundFile;
use crowler_core::Millis;
use encoding_rs::{Encoding, WINDOWS_1252};

use crate::Res;
use crate::kinds::Form;
use crate::office::{Grid, Para, write_para};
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
const ASIDE: &[&str] = &["fonttbl", "colortbl", "listtable", "listoverridetable", "info", "pict", "object", "themedata", "colorschememapping", "latentstyles", "datastore", "generator", "rsidtbl", "xmlnstbl", "header", "footer", "headerl", "headerr", "footerl", "footerr", "headerf", "footerf", "fldinst", "filetbl", "revtbl", "nonshppict", "bkmkstart", "bkmkend", "mmathPr", "wgrffmtfilter", "pgdsctbl", "expandedcolortbl"];

/// Where the words of a group go.
#[derive(Clone, Copy, PartialEq)]
enum To {
    Text,
    Title,
    Author,
    /// The name of a style.
    Style,
    /// The dot or the number before one of a list.
    Mark,
}

/// What holds for a group, and is as before at its end.
#[derive(Clone)]
struct Group {
    quiet: bool,
    /// Bytes to leave out after a letter given by its number.
    after: usize,
    to: To,
    enc: &'static Encoding,
    bold: bool,
    /// Of the paragraph: a heading of a level, in a table, so deep in a list.
    level: Option<u8>,
    table: bool,
    deep: usize,
}

struct Rtf<'a> {
    out: &'a mut Sections,
    cur: Group,
    title: String,
    author: String,
    /// The style that is read, its name, and the styles that are headings.
    style: i64,
    name: String,
    heads: HashMap<i64, u8>,
    mark: String,
    para: Para,
    grids: Vec<Grid>,
}

impl Rtf<'_> {
    fn say(&mut self, s: &str) {
        match self.cur.to {
            To::Title => self.title.push_str(s),
            To::Author => self.author.push_str(s),
            To::Style => self.name.push_str(s),
            To::Mark => self.mark.push_str(s),
            To::Text if !self.cur.quiet => self.para.say(s, self.cur.bold),
            To::Text => {}
        }
    }

    /// The end of a paragraph.
    fn end(&mut self) {
        if self.cur.quiet || self.cur.to != To::Text {
            return;
        }
        let (p, mark) = (std::mem::take(&mut self.para), std::mem::take(&mut self.mark));
        if self.cur.table {
            self.grid().say(&p.text);
            return;
        }
        Grid::close(&mut self.grids, self.out);
        let mark = mark.trim();
        let mark = (!mark.is_empty()).then(|| if mark.starts_with(|c: char| c.is_ascii_digit()) { mark.to_string() } else { "-".into() });
        write_para(&p, self.cur.level, mark.map(|m| (m, self.cur.deep)), self.out);
    }

    fn grid(&mut self) -> &mut Grid {
        if self.grids.is_empty() {
            self.grids.push(Grid::begun());
        }
        &mut self.grids[0]
    }

    fn cell(&mut self) {
        if !self.cur.quiet {
            let p = std::mem::take(&mut self.para);
            self.mark.clear();
            let g = self.grid();
            g.say(&p.text);
            g.close_cell();
        }
    }
}

pub(crate) fn rtf(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let b = src.all(128 << 20)?;
    if !b.starts_with(b"{\\rtf") {
        return crate::text::plain(src, "", cx, r);
    }
    let mut out = cx.text();
    let (title, author) = rtf_text(&b, &mut out);
    (r.title, r.author) = (title.trim().into(), author.trim().into());
    r.parts = out.done();
    Ok(())
}

/// Writes the text, and gives the document's title and author.
fn rtf_text(b: &[u8], out: &mut Sections) -> (String, String) {
    let cur = Group { quiet: false, after: 1, to: To::Text, enc: WINDOWS_1252, bold: false, level: None, table: false, deep: 0 };
    let mut d = Rtf { out, cur, title: String::new(), author: String::new(), style: 0, name: String::new(), heads: HashMap::new(), mark: String::new(), para: Para::default(), grids: vec![] };
    let mut stack: Vec<Group> = vec![];
    let mut fonts: HashMap<i64, &'static Encoding> = HashMap::new();
    let (mut in_fonts, mut font) = (0usize, 0i64);
    // letters given as bytes wait for the next one: some are two bytes
    let mut bytes: Vec<u8> = vec![];
    let mut wide: Vec<u16> = vec![];
    let (mut i, mut skip) = (0, 0usize);
    let mut star = false;

    macro_rules! flush {
        () => {
            if !bytes.is_empty() {
                let s = d.cur.enc.decode_without_bom_handling(&bytes).0.into_owned();
                bytes.clear();
                d.say(&s);
            }
            if !wide.is_empty() {
                let s = String::from_utf16_lossy(&wide);
                wide.clear();
                d.say(&s);
            }
        };
    }
    while i < b.len() && !d.out.full() {
        let c = b[i];
        i += 1;
        match c {
            b'{' => {
                flush!();
                if stack.len() < 5000 {
                    stack.push(d.cur.clone());
                }
                skip = 0;
            }
            b'}' => {
                flush!();
                if d.cur.to == To::Style {
                    let name = std::mem::take(&mut d.name).trim().trim_end_matches(';').to_lowercase();
                    let level = if name == "title" { Some(1) } else { name.strip_prefix("heading ").and_then(|l| l.parse().ok()) };
                    if let Some(l) = level {
                        d.heads.insert(d.style, l);
                    }
                }
                if let Some(g) = stack.pop() {
                    d.cur = g;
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
                            d.say("\u{a0}");
                        }
                        b'_' => bytes.push(b'-'),
                        b'\n' | b'\r' => {
                            flush!();
                            d.end();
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
                let from = i;
                if b.get(i) == Some(&b'-') {
                    i += 1;
                }
                while i < b.len() && b[i].is_ascii_digit() && i - from < 12 {
                    i += 1;
                }
                let num: Option<i64> = std::str::from_utf8(&b[from..i]).ok().and_then(|n| n.parse().ok());
                if b.get(i) == Some(&b' ') {
                    i += 1;
                }
                let starred = std::mem::take(&mut star);
                if word == "u" {
                    if !bytes.is_empty() {
                        flush!();
                    }
                    wide.push(num.unwrap_or(0) as u16);
                    skip = d.cur.after;
                    continue;
                }
                flush!();
                let level = |n: i64| u8::try_from(n).ok();
                match word {
                    "bin" => i = i.saturating_add(num.unwrap_or(0).max(0) as usize),
                    "uc" => d.cur.after = num.unwrap_or(1).clamp(0, 100) as usize,
                    "ansicpg" => d.cur.enc = page(num.unwrap_or(1252) as u32),
                    "mac" => d.cur.enc = encoding_rs::MACINTOSH,
                    "fonttbl" => {
                        in_fonts = stack.len();
                        d.cur.quiet = true;
                    }
                    "f" => {
                        font = num.unwrap_or(0);
                        if in_fonts == 0
                            && let Some(e) = fonts.get(&font)
                        {
                            d.cur.enc = e;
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
                    "title" => d.cur.to = To::Title,
                    "author" => d.cur.to = To::Author,
                    "stylesheet" => d.cur.to = To::Style,
                    "listtext" | "pntext" => d.cur.to = To::Mark,
                    w if ASIDE.contains(&w) => d.cur.quiet = true,
                    "s" if d.cur.to == To::Style => d.style = num.unwrap_or(0),
                    "s" => d.cur.level = d.heads.get(&num.unwrap_or(0)).copied(),
                    "outlinelevel" => d.cur.level = num.and_then(level).filter(|l| *l < 9).map(|l| l + 1),
                    "ilvl" => d.cur.deep = num.and_then(level).unwrap_or(0) as usize,
                    "intbl" => d.cur.table = true,
                    "pard" => (d.cur.level, d.cur.table, d.cur.deep) = (None, false, 0),
                    "b" => d.cur.bold = num != Some(0),
                    "plain" => d.cur.bold = false,
                    "par" | "sect" | "page" => d.end(),
                    "cell" => d.cell(),
                    "row" if !d.cur.quiet => d.grid().rows.push(vec![]),
                    // a table in a cell: its rows are lines there
                    "nestrow" => d.para.text.push('\n'),
                    "line" => d.say("\n"),
                    "tab" | "nestcell" => d.say("\t"),
                    "emdash" => d.say("—"),
                    "endash" => d.say("–"),
                    "lquote" => d.say("‘"),
                    "rquote" => d.say("’"),
                    "ldblquote" => d.say("“"),
                    "rdblquote" => d.say("”"),
                    "bullet" => d.say("•"),
                    // a kind of part this reader does not know, marked as safe to leave out
                    _ if starred => d.cur.quiet = true,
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
    (d.cur.quiet, d.cur.table, d.cur.to) = (false, false, To::Text);
    d.end();
    (d.title, d.author)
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
            r.kind = Some(crowler_core::Kind::Sheet);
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

/// What Word keeps of a paragraph beside its text.
#[derive(Clone, Copy, Default)]
struct Of {
    level: Option<u8>,
    list: bool,
    deep: usize,
    table: bool,
    /// The mark at the end of a row.
    row: bool,
}

/// Where paragraphs end in the file, and what they are. Pages of 512 bytes hold them.
fn paragraphs(d: &[u8], t: &[u8]) -> Vec<(u32, Of)> {
    let mut all = vec![];
    let (Some(at), Some(len)) = (u32_at(d, 0x0102), u32_at(d, 0x0106)) else { return all };
    let Some(p) = t.get(at as usize..(at as usize).saturating_add(len as usize)) else { return all };
    let n = p.len().saturating_sub(4) / 8;
    for k in 0..n {
        let Some(f) = u32_at(p, (n + 1 + k) * 4).map(|x| (x & 0x3F_FFFF) as usize * 512).and_then(|x| d.get(x..x + 512)) else { continue };
        let runs = f[511] as usize;
        for j in 0..runs {
            let (Some(end), Some(lies)) = (u32_at(f, (j + 1) * 4), f.get((runs + 1) * 4 + j * 13)) else { break };
            let lies = *lies as usize * 2;
            let size = f[lies] as usize;
            let g = if size == 0 { f.get(lies + 2..(lies + 2 + f[(lies + 1).min(511)] as usize * 2).min(511)) } else { f.get(lies + 1..(lies + size * 2).min(511)) };
            all.push((end, if lies == 0 { Of::default() } else { of(g.unwrap_or(&[])) }));
        }
    }
    all.sort_by_key(|a| a.0);
    all
}

/// The number of a paragraph's style, and what it has of its own.
fn of(g: &[u8]) -> Of {
    let mut o = Of { level: u16_at(g, 0).filter(|s| (1..10).contains(s)).map(|s| s as u8), ..Default::default() };
    let mut i = 2;
    while let Some(what) = u16_at(g, i) {
        i += 2;
        let one = g.get(i).copied().unwrap_or(0);
        match what {
            0x2416 => o.table = one != 0,
            0x2417 => o.row = one != 0,
            0x2640 => o.level = (one < 9).then_some(one + 1),
            0x260A => o.deep = one as usize,
            0x460B => o.list = u16_at(g, i) != Some(0),
            _ => {}
        }
        i += match what >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ if what == 0xD608 => 1 + u16_at(g, i).unwrap_or(0) as usize,
            _ => 1 + one as usize,
        };
    }
    o
}

/// Word 97 to 2003: the text lies in pieces, one or two bytes a letter, and a table says where.
fn word(c: &mut Comp, cx: &Ctx, r: &mut Read) -> Res {
    let d = stream(c, "WordDocument")?;
    let flags = u16_at(&d, 0x0A).context("too short")?;
    if flags & 0x0100 != 0 {
        return locked();
    }
    // Word 6 and 95 write the text in one piece, a byte a letter
    if u16_at(&d, 2).is_some_and(|n| n < 193) {
        let (from, n) = (u32_at(&d, 0x18).context("too short")? as usize, u32_at(&d, 0x34).context("too short")? as usize);
        let raw = d.get(from..from.saturating_add(n).min(d.len())).context("no text in it")?;
        if flags & 4 != 0 {
            bail!("in pieces");
        }
        let mut out = cx.text();
        for l in WINDOWS_1252.decode_without_bom_handling(raw).0.split(['\r', '\u{c}']) {
            let mut p = Para::default();
            p.say(&l.replace('\u{7}', "\t").replace(|c: char| c < ' ' && c != '\t', " "), false);
            write_para(&p, None, None, &mut out);
        }
        r.parts = out.done();
        return Ok(());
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
    let kinds = paragraphs(&d, &t);
    // the text comes first, then notes, then what stands at the head and foot of every page
    let long = |at| u32_at(&d, at).unwrap_or(0);
    let heads = long(0x4C).saturating_add(long(0x50));
    let heads = heads..heads.saturating_add(long(0x54));
    let mut out = cx.text();
    let mut grids: Vec<Grid> = vec![];
    let mut para = Para::default();
    // fields: what is asked for (a link, a page number) is left out, what it shows is kept
    let mut asked: Vec<bool> = vec![];
    for k in 0..n {
        let (Some(a), Some(z), Some(fc)) = (u32_at(p, k * 4), u32_at(p, k * 4 + 4), u32_at(p, (n + 1) * 4 + k * 8 + 2)) else { break };
        let narrow = fc & 0x4000_0000 != 0;
        let (from, step) = if narrow { ((fc & 0x3FFF_FFFF) as usize / 2, 1) } else { (fc as usize, 2) };
        let Some(raw) = d.get(from..from.saturating_add((z.saturating_sub(a) as usize).saturating_mul(step)).min(d.len())) else { continue };
        let text = if narrow { WINDOWS_1252.decode_without_bom_handling(raw).0.into_owned() } else { utf16(raw) };
        let mut at = 0;
        for ch in text.chars() {
            let lies = from + at * step;
            let cp = a.saturating_add(at as u32);
            at += if narrow { 1 } else { ch.len_utf16() };
            if heads.contains(&cp) {
                continue;
            }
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
                '\r' | '\u{c}' | '\u{7}' => {
                    let said = std::mem::take(&mut para);
                    let o = kinds.get(kinds.partition_point(|k| k.0 as usize <= lies)).map(|k| k.1).unwrap_or_default();
                    if o.table || o.row {
                        if grids.is_empty() {
                            grids.push(Grid::begun());
                        }
                        let g = &mut grids[0];
                        g.say(&said.text);
                        match ch {
                            _ if o.row => g.rows.push(vec![]),
                            '\u{7}' => g.close_cell(),
                            _ => {}
                        }
                        continue;
                    }
                    Grid::close(&mut grids, &mut out);
                    write_para(&said, o.level, o.list.then(|| ("-".into(), o.deep)), &mut out);
                }
                '\u{b}' => para.say("\n", false),
                '\u{1e}' => para.say("-", false),
                '\t' => para.say("\t", false),
                c if c < ' ' || c == '\u{1f}' => {}
                c => para.text.push(c),
            }
        }
        if out.full() {
            break;
        }
    }
    Grid::close(&mut grids, &mut out);
    write_para(&para, None, None, &mut out);
    r.parts = out.done();
    Ok(())
}

/// Goes through records in records: `f` gets where each lies, its kind and number, and what is in it, or nothing for
/// one of records, and says whether to go into that.
fn records<'a>(b: &'a [u8], mut f: impl FnMut(usize, u16, u16, Option<&'a [u8]>) -> bool) {
    let mut i = 0usize;
    while let (Some(head), Some(kind), Some(len)) = (u16_at(b, i), u16_at(b, i + 2), u32_at(b, i + 4)) {
        let (at, end) = (i, (i + 8).saturating_add(len as usize));
        i += 8;
        if head & 0xF == 0xF {
            if !f(at, kind, head >> 4, None) {
                i = end;
            }
        } else {
            let Some(raw) = b.get(i..end.min(b.len())) else { break };
            f(at, kind, head >> 4, Some(raw));
            i = end;
        }
    }
}

/// PowerPoint 97 to 2003: the texts of all slides are listed once, in order; what stands in boxes of its own is with
/// each slide, and notes are apart.
fn slides(c: &mut Comp, cx: &Ctx, r: &mut Read) -> Res {
    const LIST: u16 = 4080;
    const DOCUMENT: u16 = 1000;
    const SLIDE: u16 = 1006;
    const NOTES: u16 = 1008;
    if c.is_stream("EncryptedSummary") {
        return locked();
    }
    let b = stream(c, "PowerPoint Document")?;
    // where each part lies, by its number. Older copies stay in the file when it is saved in a hurry.
    let mut lies: HashMap<u32, usize> = HashMap::new();
    records(&b, |_, kind, _, raw| {
        if let (6002, Some(raw)) = (kind, raw) {
            let mut i = 0;
            while let Some(head) = u32_at(raw, i) {
                for k in 0..head >> 20 {
                    i += 4;
                    if let Some(at) = u32_at(raw, i) {
                        lies.insert((head & 0xF_FFFF) + k, at as usize);
                    }
                }
                i += 4;
            }
        }
        false
    });
    let now: HashSet<usize> = lies.values().copied().collect();
    let old = |at: usize, kind: u16| matches!(kind, DOCUMENT | SLIDE | NOTES) && !now.is_empty() && !now.contains(&at);
    // the slides in their order, by their number and by their name
    let (mut order, mut names): (Vec<u32>, HashMap<u32, usize>) = Default::default();
    records(&b, |at, kind, no, raw| {
        match (kind, raw) {
            (LIST, None) => return no == 0,
            (1011, Some(raw)) => {
                order.push(u32_at(raw, 0).unwrap_or(0));
                names.insert(u32_at(raw, 12).unwrap_or(0), order.len());
            }
            (_, None) => return !old(at, kind),
            _ => {}
        }
        true
    });
    let places: HashMap<usize, usize> = order.iter().enumerate().filter_map(|(i, id)| Some((*lies.get(id)?, i + 1))).collect();
    // what is on each slide, with the kind of place it stands in, and its notes
    let mut said: BTreeMap<usize, Vec<(u32, String)>> = BTreeMap::new();
    let (mut now, mut listed, mut passed, mut place, mut notes) = (0usize, 0usize, 0usize, 4u32, false);
    let mut left = cx.tools.limits.text;
    records(&b, |at, kind, no, raw| {
        match (kind, raw) {
            (LIST, None) => return no == 0,
            (_, None) if old(at, kind) => return false,
            // the slides all others are made from
            (1016 | 1035, None) => return false,
            (SLIDE, None) => {
                passed += 1;
                (now, notes) = (places.get(&at).copied().unwrap_or(if places.is_empty() { passed } else { 0 }), false);
            }
            (NOTES, None) => (now, notes) = (0, true),
            (1009, Some(raw)) if notes => now = u32_at(raw, 0).and_then(|id| names.get(&id)).copied().unwrap_or(0),
            (1011, Some(_)) => {
                listed += 1;
                (now, notes) = (listed, false);
            }
            (3999, Some(raw)) => place = u32_at(raw, 0).unwrap_or(4),
            (4000 | 4008, Some(raw)) if now > 0 && left > 0 && (!notes || place == 2) => {
                let text = if kind == 4000 { utf16(raw) } else { WINDOWS_1252.decode_without_bom_handling(raw).0.into_owned() };
                let text = text.trim().to_string();
                let all = said.entry(now).or_default();
                if text.chars().count() > 1 && !all.iter().any(|(_, t)| *t == text) {
                    left = left.saturating_sub(text.len());
                    all.push((if notes { 2 } else { place }, text));
                }
            }
            _ => {}
        }
        true
    });
    let mut out = cx.text();
    for (n, mut all) in said {
        out.page(&format!("slide {n}"));
        // the title first, notes last
        all.sort_by_key(|(place, _)| match place {
            0 | 6 => 0,
            2 => 2,
            _ => 1,
        });
        for (place, text) in all {
            let lines: Vec<String> = text.split('\r').map(|l| l.split(['\u{b}', '\n']).map(str::trim).collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect();
            match place {
                0 | 6 => out.heading(2, &lines.join(" ")),
                2 => {
                    out.gap();
                    out.line(&format!("Notes: {}", lines.join("\n")));
                }
                1 | 5 | 7 | 8 if lines.len() > 1 => lines.iter().for_each(|l| out.item("-", 0, l)),
                _ => {
                    out.end_line();
                    lines.iter().for_each(|l| out.line(l));
                }
            }
        }
    }
    if !order.is_empty() {
        r.note("slides", order.len());
    }
    r.parts = out.done();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::Part;
    use std::time::{Duration, Instant};

    fn text(b: &[u8]) -> (String, String, String) {
        let mut out = Sections::new(100_000, Instant::now() + Duration::from_secs(9));
        let (t, a) = rtf_text(b, &mut out);
        (out.done().into_iter().map(|p| match p { Part::Text { text, .. } => text, _ => String::new() }).collect(), t, a)
    }

    #[test]
    fn rtf_by_hand() {
        let b = br"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0 Helvetica;}{\f1\fcharset161 Arial;}}{\info{\title The plan}{\author Ann}}{\*\unknown gone}{\header gone}\f0 Caf\'e9 \u8364? 5\par \f1\'ca\'e1\'eb\'e7\f0\par\pard {\field{\*\fldinst HYPERLINK gone}{\fldrslt a link}}\~\{x\}}";
        let (t, title, author) = text(b);
        assert_eq!((title.as_str(), author.as_str()), ("The plan", "Ann"));
        assert_eq!(t, "Café € 5\n\nΚαλη\n\na link\u{a0}{x}");
    }

    #[test]
    fn rtf_with_headings_lists_and_tables() {
        let b = br"{\rtf1{\stylesheet{Normal;}{\s3 heading 2;}}{\pard\s3 Costs\par}\pard{\listtext\'b7\tab}Tiles\par{\pard\ilvl1{\listtext 1.\tab}Blue\par}\pard\b Total\b0\par
            \trowd\cellx1\cellx2\pard\intbl Tiles\cell 40\par boxes\cell\row\trowd\intbl Grout\cell\cell\row\pard After.\par}";
        assert_eq!(text(b).0, "## Costs\n\n- Tiles\n  1. Blue\n\n#### Total\n\n| Tiles | 40 boxes |\n| --- | --- |\n| Grout |  |\n\nAfter.");
    }

    #[test]
    fn what_word_keeps_of_a_paragraph() {
        // a style, then: in a table (1 byte), a list (2 bytes), four bytes and a long one to pass over, its level
        let o = of(&[2, 0, 0x16, 0x24, 1, 0x0B, 0x46, 7, 0, 0x49, 0x66, 1, 0, 0, 0, 0x15, 0xC6, 2, 9, 9, 0x0A, 0x26, 3]);
        assert_eq!((o.level, o.table, o.list, o.deep, o.row), (Some(2), true, true, 3, false));
        assert!(of(&[]).level.is_none() && of(&[0, 0, 0x40, 0x26, 0]).level == Some(1));
        assert!(paragraphs(&[0xFF; 700], &[0xFF; 700]).is_empty());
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
