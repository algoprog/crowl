//! Plain text, whatever its encoding, and the formats close to it: Markdown, subtitles, notebooks.

use std::time::Instant;

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use crowler_core::{Part, md};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};
use serde_json::Value;

use crate::Res;
use crate::read::{Ctx, Read, Src};

/// Text as it comes in, as Markdown, cut where the document itself has a new place (a page, a heading), up to a limit.
pub(crate) struct Sections {
    parts: Vec<Part>,
    cur: String,
    /// The chapter or the page we are in.
    base: String,
    place: String,
    /// A page or a slide: headings on it do not change where it is.
    fixed: bool,
    left: usize,
    until: Instant,
    steps: u32,
    late: bool,
}

impl Sections {
    pub fn new(most: usize, until: Instant) -> Sections {
        Sections { parts: vec![], cur: String::new(), base: String::new(), place: String::new(), fixed: false, left: most, until, steps: 0, late: false }
    }

    /// From here on the text is at another place.
    pub fn at(&mut self, place: &str) {
        self.flush();
        self.base = crate::read::shortened(place, 120);
        (self.place, self.fixed) = (self.base.clone(), false);
    }

    /// The same for one that is always called so: a page, a slide.
    pub fn page(&mut self, place: &str) {
        self.at(place);
        self.fixed = true;
    }

    /// A heading begins a place of its own when enough was said at the one before.
    pub fn heading(&mut self, level: u8, words: &str) {
        let words = crate::read::shortened(words, 300);
        if words.is_empty() {
            return;
        }
        self.under(&words);
        self.gap();
        self.line(&md::heading(level, &words));
        self.gap();
    }

    fn under(&mut self, name: &str) {
        let said = self.cur.trim().len();
        if self.fixed || name.is_empty() || (1..md::ENOUGH).contains(&said) || said == 0 && self.place != self.base {
            return;
        }
        self.flush();
        let whole = if self.base.is_empty() || name.starts_with(&self.base) { name.to_string() } else if self.base.starts_with(name) { self.base.clone() } else { format!("{} › {name}", self.base) };
        self.place = crate::read::shortened(&whole, 120);
    }

    pub fn place(&self) -> &str {
        &self.place
    }

    /// Text that is Markdown already, and the headings above it.
    pub fn add(&mut self, place: &str, text: &str) {
        self.under(place);
        self.gap();
        self.line(text);
    }

    /// One of a list, so many levels down.
    pub fn item(&mut self, mark: &str, deep: usize, text: &str) {
        self.end_line();
        self.line(&format!("{}{mark} {}", "  ".repeat(deep.min(5)), text.trim()));
    }

    /// Rows of cells. A table of one column is a box around text.
    pub fn table(&mut self, rows: &[Vec<String>]) {
        self.gap();
        if rows.iter().all(|r| r.iter().filter(|c| !c.trim().is_empty()).count() < 2) {
            for c in rows.iter().flatten().filter(|c| !c.trim().is_empty()) {
                self.line(c.trim());
            }
        } else {
            let rows: Vec<Vec<String>> = rows.iter().flat_map(|r| lines_apart(r)).collect();
            self.push(&md::table(&rows));
        }
        self.gap();
    }

    /// An empty line, when there is none.
    pub fn gap(&mut self) {
        self.end_line();
        if !self.cur.is_empty() && !self.cur.ends_with("\n\n") {
            self.push("\n");
        }
    }

    pub fn push(&mut self, text: &str) {
        self.steps = self.steps.wrapping_add(1);
        if self.steps.is_multiple_of(4096) {
            self.late |= Instant::now() > self.until;
        }
        let mut n = text.len().min(self.left);
        while !text.is_char_boundary(n) {
            n -= 1;
        }
        self.cur.push_str(&text[..n]);
        self.left -= n;
        if n < text.len() {
            self.left = 0;
        }
    }

    pub fn line(&mut self, text: &str) {
        self.push(text);
        self.push("\n");
    }

    /// The end of a paragraph or a row: one line break, not many.
    pub fn end_line(&mut self) {
        if !self.cur.is_empty() && !self.cur.ends_with('\n') {
            self.push("\n");
        }
    }

    pub fn full(&self) -> bool {
        self.left == 0 || self.late
    }

    /// Text that may still be added.
    pub fn left(&self) -> usize {
        self.left
    }

    fn flush(&mut self) {
        let text = std::mem::take(&mut self.cur);
        if !text.trim().is_empty() {
            self.parts.push(Part::Text { text: text.trim_matches(['\n', '\r']).to_string(), place: self.place.clone() });
        }
    }

    pub fn done(mut self) -> Vec<Part> {
        self.flush();
        self.parts
    }
}

/// A row whose cells all have the same number of lines is as many rows, written in one.
fn lines_apart(row: &[String]) -> Vec<Vec<String>> {
    let lines: Vec<Vec<&str>> = row.iter().map(|c| c.trim().lines().collect()).collect();
    let mut many = lines.iter().map(Vec::len).filter(|n| *n > 0);
    let n = many.next().unwrap_or(0);
    let cells = many.clone().count();
    if n < 2 || cells == 0 || many.any(|m| m != n) {
        return vec![row.to_vec()];
    }
    (0..n).map(|i| lines.iter().map(|c| c.get(i).unwrap_or(&"").to_string()).collect()).collect()
}

/// Bytes that are not text in any encoding people use.
pub(crate) fn looks_binary(b: &[u8]) -> bool {
    let b = &b[..b.len().min(8192)];
    if b.is_empty() || Encoding::for_bom(b).is_some() || wide(b).is_some() {
        return false;
    }
    let odd = b.iter().filter(|&&c| c == 0 || (c < 32 && !matches!(c, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b | 0x08))).count();
    b.contains(&0) || odd * 20 > b.len()
}

/// UTF-16 without a mark: letters of most alphabets have the same high byte.
fn wide(b: &[u8]) -> Option<&'static Encoding> {
    let b = &b[..b.len().min(4096) & !1];
    if b.len() < 8 {
        return None;
    }
    let (mut even, mut odd) = (0, 0);
    for p in b.chunks_exact(2) {
        even += (p[0] == 0 && p[1] != 0) as usize;
        odd += (p[1] == 0 && p[0] != 0) as usize;
    }
    let pairs = b.len() / 2;
    match () {
        _ if odd * 10 > pairs * 7 && even * 20 < pairs => Some(UTF_16LE),
        _ if even * 10 > pairs * 7 && odd * 20 < pairs => Some(UTF_16BE),
        _ => None,
    }
}

/// Which encoding text is in.
fn encoding(b: &[u8]) -> &'static Encoding {
    if let Some((e, _)) = Encoding::for_bom(b) {
        return e;
    }
    if let Some(e) = wide(b) {
        return e;
    }
    match std::str::from_utf8(b) {
        Ok(_) => return UTF_8,
        // cut in the middle of a letter, or one bad byte in a long text
        Err(e) if e.error_len().is_none() || (e.valid_up_to() > 200 && b[..e.valid_up_to()].iter().any(|c| *c >= 0x80)) => return UTF_8,
        _ => {}
    }
    let mut d = EncodingDetector::new(Iso2022JpDetection::Allow);
    d.feed(&b[..b.len().min(256 << 10)], true);
    d.guess(None, Utf8Detection::Allow)
}

pub(crate) fn decode(b: &[u8]) -> String {
    encoding(b).decode(b).0.into_owned()
}

/// Text with both its ends, when it is too long to keep whole.
fn load(src: &Src, cx: &Ctx) -> Res<String> {
    let (a, z) = src.ends(cx.tools.limits.text)?;
    let e = encoding(&a);
    let mut s = e.decode(&a).0.into_owned();
    if !z.is_empty() {
        s.push_str("\n…\n");
        let tail = e.decode_without_bom_handling(&z).0;
        s.push_str(tail.split_once('\n').map_or(&*tail, |(_, rest)| rest));
    }
    if s.contains('\x1b') {
        s = without_colours(&s);
    }
    Ok(s)
}

/// Logs of terminals are full of codes for colours.
fn without_colours(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            out.push(c);
        } else if it.next_if_eq(&'[').is_some() {
            while it.next().is_some_and(|c| !('@'..='~').contains(&c)) {}
        } else {
            it.next();
        }
    }
    out
}

pub(crate) fn plain(src: &Src, lang: &str, cx: &Ctx, r: &mut Read) -> Res {
    let s = load(src, cx)?;
    // a private key is nobody's document
    if s.get(..s.len().min(4096)).unwrap_or(&s).contains("PRIVATE KEY-----") {
        return Ok(());
    }
    r.note("language", lang);
    let mut out = cx.text();
    out.push(&s);
    r.parts = out.done();
    Ok(())
}

pub(crate) fn markdown(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = load(src, cx)?;
    let mut body = s.as_str();
    // what is said about the document before it begins
    if let Some(rest) = s.strip_prefix("---\n").or_else(|| s.strip_prefix("---\r\n"))
        && let Some(end) = rest.find("\n---")
    {
        for l in rest[..end].lines() {
            let Some((k, v)) = l.split_once(':') else { continue };
            let v = v.trim().trim_matches(['"', '\'']);
            match k.trim() {
                "title" => r.title = v.into(),
                "author" => r.author = v.into(),
                "date" => r.created = crate::cards::when(v),
                _ => {}
            }
        }
        body = &rest[end + 4..];
    }
    let mut out = cx.text();
    let mut fence = false;
    for l in body.lines() {
        fence ^= md::fence(l).is_some();
        match md::heading_of(l).filter(|_| !fence) {
            Some((level, words)) => {
                if level == 1 && r.title.is_empty() {
                    r.title = words.into();
                }
                out.heading(level, words);
            }
            None => out.line(l),
        }
        if out.full() {
            break;
        }
    }
    r.parts = out.done();
    Ok(())
}

/// Subtitles, a minute at a time, each with where it is in the film.
pub(crate) fn subtitles(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = load(src, cx)?;
    let mut out = cx.text();
    let (mut minute, mut last) = (None, String::new());
    let lines: Vec<&str> = s.lines().map(str::trim).collect();
    for (i, l) in lines.iter().enumerate() {
        if let Some((a, _)) = l.split_once("-->") {
            if let Some(sec) = seconds(a)
                && minute != Some(sec / 60)
            {
                minute = Some(sec / 60);
                out.page(&clock(sec as f64));
            }
            continue;
        }
        let number = !l.is_empty() && l.bytes().all(|c| c.is_ascii_digit()) && lines.get(i + 1).is_some_and(|n| n.contains("-->"));
        if l.is_empty() || number || minute.is_none() {
            continue;
        }
        let mut words = crowler_page::line(l);
        // "<v Anna>" says who speaks
        if let Some(who) = l.strip_prefix("<v ").and_then(|x| x.split_once('>')) {
            words = format!("{}: {words}", who.0);
        }
        // films repeat a line while more words come in
        if words != last {
            out.line(&words);
            last = words;
        }
        if out.full() {
            break;
        }
    }
    r.parts = out.done();
    if r.parts.is_empty() {
        return plain(src, "", cx, r);
    }
    Ok(())
}

fn seconds(t: &str) -> Option<u64> {
    let t = t.trim().split([',', '.']).next()?;
    t.split(':').try_fold(0u64, |n, p| n.checked_mul(60)?.checked_add(p.trim().parse().ok()?))
}

/// "1:02:03", "4:05"
pub(crate) fn clock(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub(crate) fn notebook(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let b = src.all(64 << 20)?;
    let Ok(v) = serde_json::from_slice::<Value>(&b) else { return plain(src, "JSON", cx, r) };
    r.note("language", v.pointer("/metadata/language_info/name").or(v.pointer("/metadata/kernelspec/language")).and_then(Value::as_str).unwrap_or("Python"));
    let words = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    };
    let mut out = cx.text();
    let old = v.pointer("/worksheets/0/cells");
    for (i, c) in v["cells"].as_array().or(old.and_then(Value::as_array)).into_iter().flatten().enumerate() {
        let s = words(if c["source"].is_null() { &c["input"] } else { &c["source"] });
        if c["cell_type"] == "markdown" {
            for l in s.lines() {
                match md::heading_of(l) {
                    Some((level, words)) => {
                        if r.title.is_empty() {
                            r.title = words.into();
                        }
                        out.heading(level, words);
                    }
                    None => out.line(l),
                }
            }
            continue;
        }
        if i == 0 {
            out.at("cell 1");
        }
        out.gap();
        out.line(&md::code(&s, r.extra.get("language").and_then(Value::as_str).unwrap_or("")));
        // what the code printed, not its pictures and not pages of numbers
        for o in c["outputs"].as_array().into_iter().flatten().take(20) {
            let t = words(if o["text"].is_null() { &o["data"]["text/plain"] } else { &o["text"] });
            out.line(&t.chars().take(1500).collect::<String>());
            if let Some(e) = o["evalue"].as_str() {
                out.line(e);
            }
        }
        if out.full() {
            break;
        }
    }
    r.parts = out.done();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings() {
        let greek = "Καλημέρα κόσμε, αυτό είναι ένα μικρό κείμενο για δοκιμή.";
        assert_eq!(decode(greek.as_bytes()), greek);
        assert_eq!(decode(&encoding_rs::WINDOWS_1253.encode(greek).0), greek);
        let german = "Größe und Straße: Müller fährt über die Brücke nach Köln.";
        assert_eq!(decode(&encoding_rs::WINDOWS_1252.encode(german).0), german);
        let russian = "Съешь ещё этих мягких французских булок да выпей чаю";
        assert_eq!(decode(&encoding_rs::WINDOWS_1251.encode(russian).0), russian);
        let japanese = "これは日本語の文章です。文字コードを正しく判定します。";
        assert_eq!(decode(&encoding_rs::SHIFT_JIS.encode(japanese).0), japanese);
        for (mark, le) in [(true, true), (true, false), (false, true), (false, false)] {
            let s = "Plain words, two bytes each";
            let mut b: Vec<u8> = if mark { if le { vec![0xFF, 0xFE] } else { vec![0xFE, 0xFF] } } else { vec![] };
            b.extend(s.encode_utf16().flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() }));
            assert!(!looks_binary(&b));
            assert_eq!(decode(&b), s, "mark {mark}, little end first {le}");
        }
        // cut in the middle of a letter
        assert!(decode(&greek.as_bytes()[..greek.len() - 25]).starts_with("Καλημέρα"));
        assert!(looks_binary(&[0, 1, 2, 3, 200, 0, 0]) && !looks_binary(b"\tplain\r\n"));
    }

    #[test]
    fn times() {
        assert_eq!((seconds("01:02:03,500"), seconds(" 04:05.1 "), seconds("x")), (Some(3723), Some(245), None));
        assert_eq!((clock(3723.0), clock(59.9)), ("1:02:03".into(), "0:59".into()));
    }

    #[test]
    fn short_sections_stay_together() {
        let new = |most| Sections::new(most, Instant::now() + std::time::Duration::from_secs(9));
        let mut s = new(10_000);
        s.heading(1, "One");
        s.line("a few words");
        s.heading(2, "Two");
        s.line(&"more words ".repeat(80));
        s.heading(2, "Three");
        s.line("the end");
        let p = s.done();
        assert_eq!(p.len(), 2);
        assert!(matches!(&p[0], Part::Text { place, text } if place == "One" && text.starts_with("# One\n\na few words\n\n## Two\n\nmore")), "{p:?}");
        assert!(matches!(&p[1], Part::Text { place, .. } if place == "Three"));
        let mut s = new(5);
        s.push("αβγδ");
        assert!(s.full());
        assert_eq!(s.done(), [Part::text("αβ")]);
        // a chapter names what is in it, a page is only where it is
        let mut s = new(10_000);
        for (name, page) in [("The storm", false), ("page 3", true)] {
            if page { s.page(name) } else { s.at(name) }
            s.heading(1, "The storm");
            s.line(&"more words ".repeat(80));
            s.heading(2, "Rain");
            s.line("wet");
        }
        let places: Vec<String> = s.done().into_iter().map(|p| match p { Part::Text { place, .. } | Part::Picture { place, .. } => place }).collect();
        assert_eq!(places, ["The storm", "The storm › Rain", "page 3"]);
    }

    #[test]
    fn lists_and_tables() {
        let mut s = Sections::new(10_000, Instant::now() + std::time::Duration::from_secs(9));
        s.push("Bring:");
        s.item("-", 0, "tiles");
        s.item("1.", 1, "blue ones");
        s.table(&[vec!["Tiles".into(), "40".into()], vec!["Grout".into()]]);
        s.table(&[vec!["A note\nin a box".into()], vec!["".into()]]);
        assert_eq!(s.done(), [Part::text("Bring:\n- tiles\n  1. blue ones\n\n| Tiles | 40 |\n| --- | --- |\n| Grout |  |\n\nA note\nin a box")]);
        let row = |c: [&str; 3]| c.map(String::from).to_vec();
        assert_eq!(lines_apart(&row(["Income\nTax", "", "900\n40"])), [row(["Income", "", "900"]), row(["Tax", "", "40"])]);
        assert_eq!((lines_apart(&row(["Income\nTax", "", "900"])).len(), lines_apart(&row(["a\nb", "", ""])).len()), (1, 1));
    }
}
