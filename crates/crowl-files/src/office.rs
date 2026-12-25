//! Documents that are ZIP files of XML: Word, PowerPoint, OpenDocument, e-books, and Apple's.

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read as _};

use anyhow::{Context, bail};
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::Res;
use crate::cards::when;
use crate::picture;
use crate::read::{Ctx, Read, Src, locked, shortened};
use crate::text::{Sections, decode};

/// The largest single part read of a document, unpacked.
const PART: u64 = 96 << 20;

/// A ZIP file whose unpacked size is counted, whatever it says of itself.
pub(crate) struct Pack<'a> {
    zip: ZipArchive<BufReader<Box<dyn crate::read::Stream + 'a>>>,
    left: u64,
    /// Files in it.
    pub names: Vec<String>,
}

impl<'a> Pack<'a> {
    pub fn open(src: &'a Src, cx: &Ctx) -> Res<Pack<'a>> {
        let zip = ZipArchive::new(src.open()?)?;
        let names = zip.file_names().take(200_000).filter_map(|n| n.ok().map(|n| n.into_owned())).collect();
        Ok(Pack { zip, left: cx.tools.limits.unpacked, names })
    }
    pub fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }
    pub fn bytes(&mut self, name: &str) -> Res<Vec<u8>> {
        let f = match self.zip.by_name(name) {
            Ok(f) if f.encrypted() => return locked(),
            Ok(f) => f,
            Err(ZipError::InvalidPassword | ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED)) => return locked(),
            Err(e) => return Err(e.into()),
        };
        let most = self.left.min(PART);
        let mut v = Vec::with_capacity(f.size().min(most).min(8 << 20) as usize);
        let end = f.take(most).read_to_end(&mut v);
        self.left -= (v.len() as u64).min(self.left);
        if self.left == 0 {
            bail!("too much in it");
        }
        // a damaged part still gives what comes before the damage
        if v.is_empty() {
            end?;
        }
        Ok(v)
    }
    pub fn text(&mut self, name: &str) -> Res<String> {
        Ok(decode(&self.bytes(name)?))
    }
    /// Unpacks everything once to see how large it really is, for readers that do not count for themselves.
    pub fn weigh(&mut self) -> Res {
        let mut left = self.left;
        for i in 0..self.zip.len() {
            let f = self.zip.by_index(i)?;
            if f.size() > left {
                bail!("too much in it");
            }
            // DEFLATE packs a thousand times at best: what is small enough for that need not be tried
            let most = f.compressed_size().saturating_mul(1032);
            let n = if most <= 1 << 20 { most } else { std::io::copy(&mut f.take(left + 1), &mut std::io::sink())? };
            left = left.checked_sub(n).context("too much in it")?;
        }
        Ok(())
    }
    /// A part that need not be there.
    fn maybe(&mut self, name: &str) -> String {
        if self.has(name) { self.text(name).unwrap_or_default() } else { String::new() }
    }
}

pub(crate) enum Xml<'a> {
    Open(&'a str, &'a BytesStart<'a>),
    Close(&'a str),
    Text(&'a str),
}

/// Walks XML, names without their prefix, until `f` says no. Nothing outside the text is ever fetched, and
/// entities the text defines by itself are left out.
pub(crate) fn walk(s: &str, mut f: impl FnMut(Xml) -> bool) -> Res {
    let mut rd = quick_xml::Reader::from_str(s);
    let c = rd.config_mut();
    c.check_end_names = false;
    c.allow_unmatched_ends = true;
    c.allow_dangling_amp = true;
    loop {
        let go = match rd.read_event()? {
            Event::Start(e) => f(Xml::Open(e.local_name().as_ref(), &e)),
            Event::Empty(e) => f(Xml::Open(e.local_name().as_ref(), &e)) && f(Xml::Close(e.local_name().as_ref())),
            Event::End(e) => f(Xml::Close(e.local_name().as_ref())),
            Event::Text(t) => f(Xml::Text(&t.xml10_content())),
            Event::CData(t) => f(Xml::Text(&t.xml10_content())),
            Event::GeneralRef(r) => {
                let name = r.xml10_content();
                let mut b = [0; 4];
                match r.resolve_char_ref() {
                    Ok(Some(c)) => f(Xml::Text(c.encode_utf8(&mut b))),
                    _ => quick_xml::escape::resolve_predefined_entity(&name).or(if name == "nbsp" { Some("\u{a0}") } else { None }).is_none_or(|t| f(Xml::Text(t))),
                }
            }
            Event::Eof => return Ok(()),
            _ => true,
        };
        if !go {
            return Ok(());
        }
    }
}

/// An attribute by its name without a prefix.
pub(crate) fn attr(e: &BytesStart, name: &str) -> Option<String> {
    e.attributes().with_checks(false).flatten().find(|a| a.key.local_name().as_ref() == name).and_then(|a| a.normalized_value(quick_xml::XmlVersion::Explicit1_0).ok().map(|v| v.into_owned()))
}

/// The text of the first element of each name asked for.
fn fields(s: &str, names: &[&str]) -> HashMap<String, String> {
    let mut m: HashMap<String, String> = HashMap::new();
    let mut cur: Option<String> = None;
    let _ = walk(s, |x| {
        match x {
            Xml::Open(n, _) if names.contains(&n) => cur = (!m.contains_key(n)).then(|| n.to_string()),
            Xml::Close(_) => cur = None,
            Xml::Text(t) => {
                if let Some(c) = &cur {
                    m.entry(c.clone()).or_default().push_str(t);
                }
            }
            _ => {}
        }
        true
    });
    m
}

/// Which document a ZIP file with an unknown name is, as a name of that kind.
pub(crate) fn what_is(src: &Src, cx: &Ctx) -> Option<&'static str> {
    let mut p = Pack::open(src, cx).ok()?;
    let kind = p.maybe("mimetype");
    Some(match () {
        _ if p.has("word/document.xml") => "a.docx",
        _ if p.has("ppt/presentation.xml") => "a.pptx",
        _ if p.has("xl/workbook.xml") => "a.xlsx",
        _ if p.has("xl/workbook.bin") => "a.xlsb",
        _ if kind.starts_with("application/epub") => "a.epub",
        _ if kind.contains("opendocument.text") => "a.odt",
        _ if kind.contains("opendocument.presentation") => "a.odp",
        _ if kind.contains("opendocument.spreadsheet") => "a.ods",
        _ => return None,
    })
}

/// A locked Office file is not a ZIP but an old compound file around one.
fn pack<'a>(src: &'a Src, cx: &Ctx) -> Res<Pack<'a>> {
    if src.head(8)?.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return locked();
    }
    Pack::open(src, cx).context("not a document")
}

/// Title, author and date, as Office keeps them.
pub(crate) fn facts_of(p: &mut Pack, r: &mut Read) {
    let core = p.names.iter().find(|n| n.ends_with("core.xml") && n.contains("docProps")).cloned().unwrap_or("docProps/core.xml".into());
    let m = fields(&p.maybe(&core), &["title", "creator", "created", "keywords", "subject", "description"]);
    let get = |k: &str| m.get(k).map(|s| s.trim().to_string()).unwrap_or_default();
    r.title = get("title");
    r.author = get("creator");
    r.created = when(&get("created"));
    r.note("keywords", get("keywords"));
    r.note("subject", get("subject"));
    let app = fields(&p.maybe("docProps/app.xml"), &["Pages", "Slides"]);
    if let Some(n) = app.get("Pages").and_then(|n| n.parse::<u32>().ok()) {
        r.note("pages", n);
    }
}

/// Links from one part of a document to others: id, type, target.
fn links(p: &mut Pack, part: &str) -> Vec<(String, String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let mut v = vec![];
    let _ = walk(&p.maybe(&format!("{dir}/_rels/{file}.rels")), |x| {
        if let Xml::Open("Relationship", e) = x
            && attr(e, "TargetMode").as_deref() != Some("External")
        {
            let t = attr(e, "Target").unwrap_or_default();
            v.push((attr(e, "Id").unwrap_or_default(), attr(e, "Type").unwrap_or_default().rsplit('/').next().unwrap_or("").to_string(), join(dir, &t)));
        }
        v.len() < 20_000
    });
    v
}

/// "ppt/slides" and "../media/a.png" make "ppt/media/a.png".
fn join(dir: &str, to: &str) -> String {
    if let Some(root) = to.strip_prefix('/') {
        return root.into();
    }
    let mut v: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for s in to.split('/') {
        match s {
            ".." => {
                v.pop();
            }
            "." | "" => {}
            s => v.push(s),
        }
    }
    v.join("/")
}

/// Keeps a picture of a document when it is large enough to say something and was not kept before.
fn keep(p: &mut Pack, name: &str, place: &str, words: &str, page: bool, seen: &mut HashSet<u64>, r: &mut Read) {
    let low = name.to_lowercase();
    if ![".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".tif", ".tiff"].iter().any(|e| low.ends_with(e)) {
        return;
    }
    let Ok(b) = p.bytes(name) else { return };
    if !seen.insert(crowl_core::hash64(&[&format!("{:?}", &b[..b.len().min(2048)]), &b.len().to_string()])) {
        return;
    }
    if let Some(b) = picture::worth_keeping(b) {
        r.picture(b, place, words, page);
    }
}

pub(crate) fn docx(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    facts_of(&mut p, r);
    // the names of heading styles differ by language ("berschrift1"), what they are called inside does not
    let mut heads: HashSet<String> = ["Title".to_string()].into();
    let mut id = String::new();
    let _ = walk(&p.maybe("word/styles.xml"), |x| {
        if let Xml::Open(n, e) = x {
            match n {
                "style" => id = attr(e, "styleId").unwrap_or_default(),
                "name" if attr(e, "val").is_some_and(|v| v.to_lowercase().starts_with("heading ") || v == "Title") => {
                    heads.insert(id.clone());
                }
                _ => {}
            }
        }
        true
    });
    let main = p.names.iter().find(|n| n.starts_with("word/document") && n.ends_with(".xml")).cloned().unwrap_or("word/document.xml".into());
    let body = p.text(&main)?;
    let mut out = cx.text();
    let whole = word_text(&body, &heads, &mut out);
    for (part, place) in [("word/footnotes.xml", "footnotes"), ("word/endnotes.xml", "endnotes"), ("word/comments.xml", "comments")] {
        if p.has(part) && !out.full() {
            out.at(place);
            let _ = word_text(&p.maybe(part), &heads, &mut out);
        }
    }
    r.parts = out.done();
    let mut seen = HashSet::new();
    for (_, kind, to) in links(&mut p, &main) {
        if r.keep.len() >= cx.pictures() || cx.late() {
            break;
        }
        if kind == "image" {
            keep(&mut p, &to, "", "", false, &mut seen, r);
        }
    }
    whole
}

fn word_text(s: &str, heads: &HashSet<String>, out: &mut Sections) -> Res {
    let (mut on, mut old) = (false, 0u32);
    let mut para = String::new();
    let mut head = false;
    walk(s, |x| {
        match x {
            // the same text again, for older programs
            Xml::Open("Fallback", _) => old += 1,
            Xml::Close("Fallback") => old = old.saturating_sub(1),
            _ if old > 0 => {}
            Xml::Open("t", _) => on = true,
            Xml::Close("t") => on = false,
            Xml::Text(t) if on => para.push_str(t),
            Xml::Open("tab", _) => para.push('\t'),
            Xml::Open("br" | "cr", _) => para.push('\n'),
            Xml::Open("noBreakHyphen", _) => para.push('-'),
            Xml::Open("pStyle", e) => head = attr(e, "val").is_some_and(|v| heads.contains(&v)),
            Xml::Close("p") => {
                if head {
                    out.heading(&para);
                } else {
                    out.line(&para);
                }
                para.clear();
                head = false;
            }
            _ => {}
        }
        !out.full()
    })?;
    out.line(&para);
    Ok(())
}

pub(crate) fn pptx(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    facts_of(&mut p, r);
    let main = "ppt/presentation.xml";
    let to: HashMap<String, String> = links(&mut p, main).into_iter().map(|(id, _, to)| (id, to)).collect();
    let mut slides = vec![];
    let _ = walk(&p.maybe(main), |x| {
        if let Xml::Open("sldId", e) = x {
            // two attributes are called "id": the one with a prefix names the slide's part
            let id = e.attributes().with_checks(false).flatten().find(|a| a.key.as_ref().contains(':') && a.key.local_name().as_ref() == "id").map(|a| a.value.to_string());
            slides.extend(id.and_then(|i| to.get(&i).cloned()));
        }
        true
    });
    if slides.is_empty() {
        slides = p.names.iter().filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml")).cloned().collect();
        slides.sort_by_key(|n| n.bytes().filter(u8::is_ascii_digit).fold(0u64, |a, d| a.wrapping_mul(10).wrapping_add((d - b'0') as u64)));
    }
    r.note("slides", slides.len());
    let mut seen = HashSet::new();
    let mut left = cx.tools.limits.text;
    let mut bad = None;
    for (i, slide) in slides.iter().enumerate() {
        if left == 0 || cx.late() {
            break;
        }
        let place = format!("slide {}", i + 1);
        let xml = match p.text(slide) {
            Ok(x) => x,
            Err(e) => {
                bad.get_or_insert(e);
                continue;
            }
        };
        let mut out = Sections::new(left, cx.until);
        out.at(&place);
        if let Err(e) = slide_text(&xml, &mut out) {
            bad.get_or_insert(e);
        }
        let on = links(&mut p, slide);
        if let Some((.., notes)) = on.iter().find(|l| l.1 == "notesSlide") {
            let notes = p.maybe(notes);
            let mut n = Sections::new(200_000, cx.until);
            let _ = slide_text(&notes, &mut n);
            if let Some(crowl_core::Part::Text { text, .. }) = n.done().into_iter().next() {
                out.line(&format!("\nNotes: {text}"));
            }
        }
        left = out.left();
        let text = out.done();
        let words = text.iter().map(|p| match p { crowl_core::Part::Text { text, .. } => shortened(text, 400), _ => String::new() }).collect::<String>();
        r.parts.extend(text);
        for (_, kind, to) in &on {
            if kind == "image" && r.keep.len() < cx.pictures() {
                keep(&mut p, to, &place, &words, false, &mut seen, r);
            }
        }
    }
    if crate::read::real_title(&r.title, "").is_empty()
        && let Some(crowl_core::Part::Text { text, .. }) = r.parts.first()
    {
        r.title = text.lines().next().unwrap_or("").into();
    }
    bad.map_or(Ok(()), Err)
}

/// The text of a slide or its notes, without what is on every page (numbers, dates, footers).
fn slide_text(s: &str, out: &mut Sections) -> Res {
    let (mut on, mut skip, mut old, mut cell) = (false, false, 0u32, false);
    walk(s, |x| {
        match x {
            Xml::Open("Fallback", _) => old += 1,
            Xml::Close("Fallback") => old = old.saturating_sub(1),
            _ if old > 0 => {}
            Xml::Open("sp", _) => skip = false,
            Xml::Close("sp") => skip = false,
            Xml::Open("ph", e) => skip = attr(e, "type").is_some_and(|t| matches!(t.as_str(), "sldNum" | "dt" | "ftr" | "hdr")),
            // the words someone wrote for a picture ("alt text"), not the names programs give
            Xml::Open("cNvPr", e) => {
                if let Some(d) = attr(e, "descr").filter(|d| d.len() > 3 && !d.contains(".png") && !d.contains(".jp")) {
                    out.line(&d);
                }
            }
            Xml::Open("t", _) => on = !skip,
            Xml::Close("t") => on = false,
            Xml::Text(t) if on => out.push(t),
            Xml::Open("br", _) => out.end_line(),
            Xml::Open("tc", _) => cell = true,
            Xml::Close("tc") => {
                cell = false;
                out.push("  ");
            }
            Xml::Close("p") if !cell => out.end_line(),
            Xml::Close("tr") => out.end_line(),
            _ => {}
        }
        !out.full()
    })
}

/// Title, author and date of an OpenDocument file, and whether it is locked.
pub(crate) fn open_facts(p: &mut Pack, r: &mut Read) -> Res {
    if p.maybe("META-INF/manifest.xml").contains("encryption-data") {
        return locked();
    }
    let m = fields(&p.maybe("meta.xml"), &["title", "initial-creator", "creator", "creation-date", "subject", "keyword"]);
    let get = |k: &str| m.get(k).map(|s| s.trim().to_string()).unwrap_or_default();
    r.title = get("title");
    r.author = if get("initial-creator").is_empty() { get("creator") } else { get("initial-creator") };
    r.created = when(&get("creation-date"));
    r.note("subject", get("subject"));
    r.note("keywords", get("keyword"));
    Ok(())
}

/// The text of an OpenDocument text or presentation: `slide` gets the number of each new slide.
fn open_text(s: &str, out: &mut Sections, mut slide: impl FnMut(u32, &mut Sections), mut image: impl FnMut(u32, String)) -> Res {
    let (mut depth, mut head, mut n): (u32, Option<String>, u32) = (0, None, 0);
    let mut skip = 0u32;
    walk(s, |x| {
        match x {
            // what was deleted while changes were tracked
            Xml::Open("tracked-changes", _) => skip += 1,
            Xml::Close("tracked-changes") => skip = skip.saturating_sub(1),
            _ if skip > 0 => {}
            Xml::Open("page", _) => {
                n += 1;
                slide(n, out);
            }
            Xml::Open("notes", _) => out.line("\nNotes:"),
            Xml::Open("p", _) => depth += 1,
            Xml::Open("h", _) => head = Some(String::new()),
            Xml::Close("h") => {
                out.end_line();
                out.heading(&head.take().unwrap_or_default());
            }
            Xml::Close("p") => {
                depth = depth.saturating_sub(1);
                out.end_line();
            }
            Xml::Open("s", e) => out.push(&" ".repeat(attr(e, "c").and_then(|c| c.parse().ok()).unwrap_or(1).min(40))),
            Xml::Open("tab", _) => out.push("\t"),
            Xml::Open("line-break", _) => out.push("\n"),
            Xml::Close("table-cell") => out.push("  "),
            Xml::Open("image", e) => image(n, attr(e, "href").unwrap_or_default()),
            Xml::Text(t) => match &mut head {
                Some(h) => h.push_str(t),
                None if depth > 0 => out.push(t),
                None => {}
            },
            _ => {}
        }
        !out.full()
    })
}

pub(crate) fn odt(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    open_facts(&mut p, r)?;
    let mut out = cx.text();
    let mut images = vec![];
    let whole = open_text(&p.text("content.xml")?, &mut out, |_, _| {}, |_, i| images.push(i));
    r.parts = out.done();
    let mut seen = HashSet::new();
    for i in images {
        if r.keep.len() < cx.pictures() && !cx.late() {
            keep(&mut p, &i, "", "", false, &mut seen, r);
        }
    }
    whole
}

pub(crate) fn odp(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    open_facts(&mut p, r)?;
    let mut out = cx.text();
    let mut images = vec![];
    let mut slides = 0;
    let whole = open_text(
        &p.text("content.xml")?,
        &mut out,
        |n, out| {
            slides = n;
            out.at(&format!("slide {n}"));
        },
        |n, i| images.push((n, i)),
    );
    r.parts = out.done();
    r.note("slides", slides);
    let mut seen = HashSet::new();
    for (n, i) in images {
        if r.keep.len() < cx.pictures() && !cx.late() {
            keep(&mut p, &i, &format!("slide {n}"), "", false, &mut seen, r);
        }
    }
    whole
}

pub(crate) fn epub(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    let mut opf = String::new();
    let _ = walk(&p.maybe("META-INF/container.xml"), |x| {
        if let Xml::Open("rootfile", e) = x {
            opf = attr(e, "full-path").unwrap_or_default();
        }
        opf.is_empty()
    });
    if opf.is_empty() {
        opf = p.names.iter().find(|n| n.ends_with(".opf")).cloned().context("no book in it")?;
    }
    let dir = opf.rsplit_once('/').map_or("", |d| d.0).to_string();
    let book = p.text(&opf)?;
    let m = fields(&book, &["title", "creator", "date", "language", "publisher", "description"]);
    let get = |k: &str| m.get(k).map(|s| s.trim().to_string()).unwrap_or_default();
    r.title = get("title");
    r.author = get("creator");
    r.created = when(&get("date"));
    r.note("lang", get("language"));
    r.note("publisher", get("publisher"));
    // what is locked by a shop cannot be read
    let locks = p.maybe("META-INF/encryption.xml");
    if locks.contains("html\"") || locks.contains(".xml\"") {
        return locked();
    }
    let mut items: HashMap<String, String> = HashMap::new();
    let (mut order, mut cover, mut contents) = (vec![], String::new(), vec![]);
    let _ = walk(&book, |x| {
        if let Xml::Open(n, e) = x {
            let get = |k| attr(e, k).unwrap_or_default();
            match n {
                "item" => {
                    let to = join(&dir, &percent(&get("href")));
                    if get("properties").contains("cover-image") {
                        cover = to.clone();
                    }
                    if get("properties").contains("nav") || get("media-type").contains("ncx") {
                        contents.push(to.clone());
                    }
                    items.insert(get("id"), to);
                }
                "itemref" => order.push(get("idref")),
                "meta" if get("name") == "cover" => cover = get("content"),
                _ => {}
            }
        }
        true
    });
    if let Some(c) = items.get(&cover) {
        cover = c.clone();
    }
    // the names of chapters, from the table of contents
    let mut chapters: HashMap<String, String> = HashMap::new();
    for c in contents {
        let base = c.rsplit_once('/').map_or("", |d| d.0).to_string();
        let (mut to, mut label) = (String::new(), String::new());
        let _ = walk(&p.maybe(&c), |x| {
            match x {
                Xml::Open("a", e) => {
                    to = attr(e, "href").unwrap_or_default();
                    label.clear();
                }
                Xml::Open("navPoint", _) => label.clear(),
                Xml::Open("content", e) => to = attr(e, "src").unwrap_or_default(),
                Xml::Text(t) => label.push_str(t),
                _ => {}
            }
            if let Xml::Close("a" | "content") = x {
                let file = join(&base, &percent(to.split('#').next().unwrap_or("")));
                let name = shortened(&label, 100);
                if !name.is_empty() {
                    chapters.entry(file).or_insert(name);
                }
            }
            true
        });
    }
    if !cover.is_empty() && cx.pictures() > 0 {
        keep(&mut p, &cover, "cover", &format!("{} {}", r.title, r.author), false, &mut HashSet::new(), r);
    }
    let mut out = cx.text();
    let mut bad = None;
    for (i, id) in order.iter().enumerate() {
        let Some(file) = items.get(id) else { continue };
        if out.full() {
            break;
        }
        match p.text(file) {
            Ok(s) => {
                out.at(chapters.get(file).map_or(&format!("chapter {}", i + 1), |c| c));
                crate::html::text(&s, &mut out);
            }
            Err(e) => {
                bad.get_or_insert(e);
            }
        }
    }
    r.parts.extend(out.done());
    r.note("chapters", chapters.len());
    bad.map_or(Ok(()), Err)
}

/// "a%20b" as "a b".
pub(crate) fn percent(s: &str) -> String {
    if !s.contains('%') {
        return s.into();
    }
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => {
                out.push(c);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Pages, Numbers and Keynote keep their text in a form of their own; the picture of the first page is there for all.
pub(crate) fn iwork(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    if p.names.iter().any(|n| n.ends_with(".iwph")) {
        return locked();
    }
    if cx.pictures() == 0 && !cx.ix.read_pictures {
        return Ok(());
    }
    for n in ["preview.jpg", "QuickLook/Thumbnail.jpg", "preview-web.jpg"] {
        if p.has(n) {
            let b = p.bytes(n)?;
            let place = if r.kind == Some(crowl_core::Kind::Slides) { "slide 1" } else { "page 1" };
            r.picture(b, place, "", true);
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_percents() {
        assert_eq!(join("ppt/slides", "../media/a.png"), "ppt/media/a.png");
        assert_eq!(join("x", "/word/a.xml"), "word/a.xml");
        assert_eq!(join("a", "../../../b"), "b");
        assert_eq!(percent("a%20b%zz%C3%A9"), "a b%zzé");
    }

    #[test]
    fn xml_never_grows() {
        let bomb = r#"<!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;"><!ENTITY f SYSTEM "file:///etc/hosts">]><x>&b;&f;ok &amp; &#65;</x>"#;
        let mut s = String::new();
        walk(bomb, |x| {
            if let Xml::Text(t) = x {
                s.push_str(t);
            }
            true
        })
        .unwrap();
        assert_eq!(s, "ok & A");
    }
}
