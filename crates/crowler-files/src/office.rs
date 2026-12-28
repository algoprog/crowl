//! Documents that are ZIP files of XML: Word, PowerPoint, OpenDocument, e-books, and Apple's.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufReader, Read as _};

use anyhow::{Context, bail};
use crowler_core::md;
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
    if !seen.insert(crowler_core::hash64(&[&format!("{:?}", &b[..b.len().min(2048)]), &b.len().to_string()])) {
        return;
    }
    if let Some(b) = picture::worth_keeping(b) {
        r.picture(b, place, words, page);
    }
}

/// What a document of Office shows beside its text, as Markdown by the name its page knows it by: charts and drawings
/// made of words ("SmartArt").
fn shown(p: &mut Pack, on: &[(String, String, String)]) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for (id, kind, to) in on.iter().filter(|l| matches!(l.1.as_str(), "chart" | "chartEx" | "diagramData")).take(100) {
        let xml = p.maybe(to);
        let t = if kind == "diagramData" { drawing(&xml) } else { chart(&xml) };
        if !t.trim().is_empty() {
            m.insert(id.clone(), t);
        }
    }
    m
}

/// The words of a drawing, one to a line.
fn drawing(xml: &str) -> String {
    let (mut out, mut line, mut on) = (String::new(), String::new(), false);
    let _ = walk(xml, |x| {
        match x {
            Xml::Open("t", _) => on = true,
            Xml::Close("t") => on = false,
            Xml::Text(t) if on => line.push_str(t),
            Xml::Close("pt") => {
                let l = std::mem::take(&mut line);
                if !l.trim().is_empty() {
                    out.push_str(&format!("- {}\n", l.split_whitespace().collect::<Vec<_>>().join(" ")));
                }
            }
            Xml::Close("p") => line.push(' '),
            _ => {}
        }
        out.len() < 20_000
    });
    out
}

/// A chart as the table it was drawn from: what is counted, and each row of it.
fn chart(xml: &str) -> String {
    #[derive(Default)]
    struct Row {
        name: String,
        at: BTreeMap<u32, String>,
        of: BTreeMap<u32, String>,
    }
    let (mut title, mut names): (Option<String>, Vec<String>) = (None, vec![]);
    let mut all: Vec<Row> = vec![];
    // where in the chart we are: a title, or a part of a row
    let (mut place, mut n, mut on) = ("", 0u32, false);
    let mut words = String::new();
    let _ = walk(xml, |x| {
        match x {
            Xml::Open("title", _) => {
                place = "title";
                words.clear();
            }
            Xml::Close("title") => {
                let w = std::mem::take(&mut words);
                // the names of the axes come after the chart's own
                if all.is_empty() && title.is_none() { title = Some(w) } else { names.push(w) }
                place = "";
            }
            Xml::Open("plotArea", _) => title = title.take().or(Some(String::new())),
            Xml::Open("ser", _) => all.push(Row::default()),
            Xml::Open("tx", _) if place.is_empty() => place = "name",
            Xml::Open("cat" | "xVal", _) => place = "at",
            Xml::Open("val" | "yVal", _) => place = "of",
            Xml::Close("tx" | "cat" | "xVal" | "val" | "yVal") if place != "title" => place = "",
            Xml::Open("pt", e) => n = attr(e, "idx").and_then(|i| i.parse().ok()).unwrap_or(n + 1),
            Xml::Open("v" | "t", _) => on = true,
            Xml::Close("v" | "t") => on = false,
            Xml::Text(t) if on => match (place, all.last_mut()) {
                ("title", _) => words.push_str(t),
                ("name", Some(r)) => r.name.push_str(t),
                ("at", Some(r)) if n < 400 => r.at.entry(n).or_default().push_str(t),
                ("of", Some(r)) if n < 400 => r.of.entry(n).or_default().push_str(t),
                _ => {}
            },
            _ => {}
        }
        all.len() <= 60
    });
    let mut out = String::new();
    let names: Vec<String> = title.into_iter().chain(names).map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).collect();
    if !names.is_empty() {
        out.push_str(&format!("{}\n\n", names.join("; ")));
    }
    let at: BTreeSet<u32> = all.iter().flat_map(|r| r.at.keys().chain(r.of.keys())).copied().collect();
    let head: Vec<String> = std::iter::once(String::new()).chain(all.iter().map(|r| r.name.trim().to_string())).collect();
    // 0.30000000000000004 was meant to be 0.3
    let number = |s: &str| s.parse::<f64>().ok().filter(|_| s.len() > 8).map_or(s.to_string(), |f| ((f * 1e4).round() / 1e4).to_string());
    let rows = at.into_iter().map(|i| std::iter::once(all.iter().find_map(|r| r.at.get(&i)).cloned().unwrap_or_default()).chain(all.iter().map(|r| r.of.get(&i).map(|v| number(v)).unwrap_or_default())).collect());
    let table: Vec<Vec<String>> = std::iter::once(head).chain(rows).collect();
    if table.len() > 1 {
        out.push_str(&md::table(&table));
    }
    out
}

/// A table while it is read. One may stand in a cell of another.
#[derive(Default)]
pub(crate) struct Grid {
    pub rows: Vec<Vec<String>>,
    cell: String,
    /// Columns the cell takes, and whether it goes on from the row above.
    wide: usize,
    on: bool,
}

impl Grid {
    /// One whose first row has begun.
    pub fn begun() -> Grid {
        Grid { rows: vec![vec![]], ..Default::default() }
    }
    fn open_cell(&mut self) {
        (self.cell, self.wide, self.on) = (String::new(), 1, false);
    }
    pub fn close_cell(&mut self) {
        let said = std::mem::take(&mut self.cell);
        let above = || self.rows.len().checked_sub(2).and_then(|i| self.rows[i].get(self.rows[i + 1].len())).cloned();
        let said = if self.on && said.trim().is_empty() { above().unwrap_or_default() } else { said };
        if let Some(r) = self.rows.last_mut().filter(|r| r.len() < 200) {
            r.push(said);
            r.extend((1..self.wide.min(60)).map(|_| String::new()));
        }
    }
    /// Another line in the cell.
    pub fn say(&mut self, line: &str) {
        if !line.trim().is_empty() {
            if !self.cell.is_empty() {
                self.cell.push('\n');
            }
            self.cell.push_str(line.trim());
        }
    }
    /// The end of a table: into the cell around it, or the text.
    pub fn close(all: &mut Vec<Grid>, out: &mut Sections) {
        let Some(g) = all.pop() else { return };
        match all.last_mut() {
            Some(around) => g.rows.iter().for_each(|r| around.say(&r.join(" "))),
            None => out.table(&g.rows),
        }
    }
}

/// A picture on its way through a document: what it is called, where it stands, and the words that go with it.
#[derive(Default)]
struct Seen {
    id: String,
    place: String,
    words: String,
}

/// The words under a picture, as people begin them.
fn is_caption(s: &str) -> bool {
    let first = s.split([' ', '\u{a0}', '.', ':']).next().unwrap_or("").to_lowercase();
    matches!(first.as_str(), "figure" | "fig" | "abbildung" | "abb" | "bild" | "figura" | "image" | "photo" | "chart" | "graph" | "diagram" | "illustration" | "exhibit" | "schéma" | "εικόνα" | "σχήμα" | "рис" | "рисунок" | "図" | "图")
}

/// What Word calls the styles of its headings, and the marks of its lists.
#[derive(Default)]
struct Styles {
    heads: HashMap<String, u8>,
    captions: HashSet<String>,
    /// For a list and a level in it, whether it is numbered.
    numbered: HashSet<(String, usize)>,
    /// The lists that styles are in.
    lists: HashMap<String, (String, usize)>,
}

impl Styles {
    fn read(p: &mut Pack) -> Styles {
        let mut s = Styles::default();
        // the names of heading styles differ by language ("berschrift1"), what they are called inside does not
        s.heads.insert("Title".into(), 1);
        let (mut id, mut on): (String, HashMap<String, String>) = Default::default();
        let mut list = (String::new(), 0);
        let _ = walk(&p.maybe("word/styles.xml"), |x| {
            match x {
                Xml::Open("style", e) => (id, list) = (attr(e, "styleId").unwrap_or_default(), (String::new(), 0)),
                Xml::Close("style") if !list.0.is_empty() => {
                    s.lists.insert(id.clone(), std::mem::take(&mut list));
                }
                Xml::Open(n, e) => {
                    let val = attr(e, "val").unwrap_or_default();
                    match n {
                        "name" if val == "Title" => drop(s.heads.insert(id.clone(), 1)),
                        "name" if val == "caption" => drop(s.captions.insert(id.clone())),
                        "name" => {
                            if let Some(l) = val.to_lowercase().strip_prefix("heading ").and_then(|l| l.trim().parse().ok()) {
                                s.heads.insert(id.clone(), l);
                            }
                        }
                        "basedOn" => drop(on.insert(id.clone(), val)),
                        "outlineLvl" => {
                            if let Some(l) = val.parse::<u8>().ok().filter(|l| *l < 9) {
                                s.heads.entry(id.clone()).or_insert(l + 1);
                            }
                        }
                        "numId" => list.0 = val,
                        "ilvl" => list.1 = val.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                _ => {}
            }
            true
        });
        // a style made from one of them is one, too
        for id in on.keys() {
            let mut at = id;
            for _ in 0..10 {
                let Some(up) = on.get(at) else { break };
                if let Some(l) = s.heads.get(up).copied() {
                    s.heads.entry(id.clone()).or_insert(l);
                    break;
                }
                at = up;
            }
        }
        let (mut kinds, mut kind, mut level): (HashSet<(String, usize)>, String, usize) = Default::default();
        let (mut num, mut of): (String, Vec<(String, String)>) = Default::default();
        let _ = walk(&p.maybe("word/numbering.xml"), |x| {
            if let Xml::Open(n, e) = x {
                let get = |k| attr(e, k).unwrap_or_default();
                match n {
                    "abstractNum" => kind = get("abstractNumId"),
                    "lvl" => level = get("ilvl").parse().unwrap_or(0),
                    "numFmt" if !matches!(get("val").as_str(), "bullet" | "none") => drop(kinds.insert((kind.clone(), level))),
                    "num" => num = get("numId"),
                    "abstractNumId" => of.push((num.clone(), get("val"))),
                    _ => {}
                }
            }
            true
        });
        s.numbered = of.iter().flat_map(|(num, kind)| kinds.iter().filter(move |(k, _)| k == kind).map(move |(_, l)| (num.clone(), *l))).collect();
        s
    }

    /// What stands before a paragraph of a list, and how deep in it. `counts` are the numbers given so far.
    fn mark(&self, p: &Para, counts: &mut HashMap<(String, usize), u32>) -> Option<(String, usize)> {
        let (id, deep) = p.list.clone().or_else(|| self.lists.get(&p.style).cloned()).filter(|l| !l.0.is_empty() && l.0 != "0" && !p.text.trim().is_empty())?;
        // a level begins again under the next one above
        counts.retain(|(i, d), _| *i != id || *d <= deep);
        let n = counts.entry((id.clone(), deep)).or_default();
        *n += 1;
        Some((if self.numbered.contains(&(id, deep)) { format!("{n}.") } else { "-".into() }, deep))
    }
}

pub(crate) fn docx(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    facts_of(&mut p, r);
    let styles = Styles::read(&mut p);
    let main = p.names.iter().find(|n| n.starts_with("word/document") && n.ends_with(".xml")).cloned().unwrap_or("word/document.xml".into());
    let body = p.text(&main)?;
    let on = links(&mut p, &main);
    let shown = shown(&mut p, &on);
    let mut out = cx.text();
    let mut images = vec![];
    let whole = word_text(&body, &styles, &shown, &mut out, &mut images);
    for (part, place) in [("word/footnotes.xml", "footnotes"), ("word/endnotes.xml", "endnotes"), ("word/comments.xml", "comments")] {
        if p.has(part) && !out.full() {
            out.page(place);
            let _ = word_text(&p.maybe(part), &styles, &HashMap::new(), &mut out, &mut vec![]);
        }
    }
    r.parts = out.done();
    let mut seen = HashSet::new();
    let to: HashMap<&str, &str> = on.iter().filter(|l| l.1 == "image").map(|(id, _, to)| (id.as_str(), to.as_str())).collect();
    // first those the text shows, where it does; then others, of a header or behind the text
    let others = on.iter().filter(|l| l.1 == "image" && !images.iter().any(|i: &Seen| i.id == l.0)).map(|l| Seen { id: l.0.clone(), ..Default::default() }).collect::<Vec<_>>();
    for i in images.iter().chain(&others) {
        if r.keep.len() >= cx.pictures() || cx.late() {
            break;
        }
        if let Some(to) = to.get(i.id.as_str()) {
            keep(&mut p, to, &i.place, &i.words, false, &mut seen, r);
        }
    }
    whole
}

/// A paragraph on its way.
#[derive(Default)]
pub(crate) struct Para {
    pub text: String,
    style: String,
    head: Option<u8>,
    list: Option<(String, usize)>,
    /// Letters, and how many of them are bold.
    letters: usize,
    bold: usize,
    /// Charts and drawings in it.
    shown: String,
}

impl Para {
    pub fn say(&mut self, words: &str, bold: bool) {
        let n = words.chars().filter(|c| c.is_alphanumeric()).count();
        (self.letters, self.bold) = (self.letters + n, self.bold + if bold { n } else { 0 });
        self.text.push_str(words);
    }
}

fn word_text(s: &str, styles: &Styles, shown: &HashMap<String, String>, out: &mut Sections, images: &mut Vec<Seen>) -> Res {
    let (mut on, mut old, mut bold, mut run) = (false, 0u32, false, false);
    let mut p = Para::default();
    // paragraphs around a box with text of its own
    let mut around: Vec<Para> = vec![];
    let mut grids: Vec<Grid> = vec![];
    let mut counts: HashMap<(String, usize), u32> = HashMap::new();
    // pictures that wait for the words under them
    let mut waits = 0;
    let mut before = String::new();
    let whole = walk(s, |x| {
        match x {
            // the same text again, for older programs
            Xml::Open("Fallback", _) => old += 1,
            Xml::Close("Fallback") => old = old.saturating_sub(1),
            _ if old > 0 => {}
            Xml::Open("txbxContent", _) => around.push(std::mem::take(&mut p)),
            Xml::Close("txbxContent") => p = around.pop().unwrap_or_default(),
            Xml::Open("tbl", _) => grids.push(Grid::default()),
            Xml::Close("tbl") => Grid::close(&mut grids, out),
            Xml::Open("tr", _) => grids.iter_mut().next_back().into_iter().for_each(|g| g.rows.push(vec![])),
            Xml::Open("tc", _) => grids.iter_mut().next_back().into_iter().for_each(Grid::open_cell),
            Xml::Close("tc") => grids.iter_mut().next_back().into_iter().for_each(Grid::close_cell),
            Xml::Open("gridSpan", e) => grids.iter_mut().next_back().into_iter().for_each(|g| g.wide = attr(e, "val").and_then(|n| n.parse().ok()).unwrap_or(1)),
            Xml::Open("vMerge", e) => grids.iter_mut().next_back().into_iter().for_each(|g| g.on = attr(e, "val").is_none_or(|v| v != "restart")),
            Xml::Open("r", _) => (run, bold) = (true, false),
            Xml::Close("r") => run = false,
            Xml::Open("b", e) if run => bold = !attr(e, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false")),
            Xml::Open("t", _) => on = true,
            Xml::Close("t") => on = false,
            Xml::Text(t) if on => p.say(t, bold),
            Xml::Open("tab", _) if run => p.text.push('\t'),
            Xml::Open("br" | "cr", _) => p.text.push('\n'),
            Xml::Open("noBreakHyphen", _) => p.text.push('-'),
            Xml::Open("pStyle", e) => p.style = attr(e, "val").unwrap_or_default(),
            Xml::Open("outlineLvl", e) => p.head = attr(e, "val").and_then(|v| v.parse::<u8>().ok()).filter(|l| *l < 9).map(|l| l + 1),
            Xml::Open("numId", e) => p.list.get_or_insert_default().0 = attr(e, "val").unwrap_or_default(),
            Xml::Open("ilvl", e) => p.list.get_or_insert_default().1 = attr(e, "val").and_then(|v| v.parse().ok()).unwrap_or(0),
            // the words someone wrote for a picture
            Xml::Open("docPr", e) => before = attr(e, "descr").and_then(|d| told(&d)).unwrap_or_default(),
            Xml::Open("blip" | "imagedata", e) => {
                if let Some(id) = attr(e, "embed").or(attr(e, "id")) {
                    images.push(Seen { id, place: String::new(), words: std::mem::take(&mut before) });
                    waits += 1;
                }
            }
            Xml::Open("chart", e) => p.shown.push_str(attr(e, "id").and_then(|i| shown.get(&i)).map_or("", String::as_str)),
            Xml::Open("relIds", e) => p.shown.push_str(attr(e, "dm").and_then(|i| shown.get(&i)).map_or("", String::as_str)),
            Xml::Close("p") => {
                let p = std::mem::take(&mut p);
                let said = p.text.trim();
                let from = images.len() - waits;
                if let Some(g) = grids.last_mut() {
                    g.say(said);
                    g.say(&p.shown);
                } else {
                    let mark = styles.mark(&p, &mut counts);
                    write_para(&p, p.head.or_else(|| styles.heads.get(&p.style).copied()), mark, out);
                }
                if !said.is_empty() && waits > 0 {
                    // what stands under a picture, or else around it
                    let caption = styles.captions.contains(&p.style) || is_caption(said);
                    for i in &mut images[from..] {
                        i.place = out.place().to_string();
                        i.words = if caption { format!("{}\n{}", shortened(said, 400), i.words) } else { format!("{}\n{}", i.words, shortened(said, 200)) }.trim().to_string();
                    }
                    waits = 0;
                }
            }
            _ => {}
        }
        !out.full()
    });
    while !grids.is_empty() {
        Grid::close(&mut grids, out);
    }
    write_para(&p, None, None, out);
    whole
}

/// The words people wrote for a picture, not the name a program gave it.
fn told(s: &str) -> Option<String> {
    let low = s.to_lowercase();
    // Office adds this to what it guessed itself
    let s = s.split("Description automatically generated").next().and_then(|s| s.split("Description generated with").next()).unwrap_or("").trim();
    (s.len() > 3 && ![".png", ".jpg", ".jpeg", ".gif", ".emf", ".wmf"].iter().any(|e| low.contains(e))).then(|| s.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Writes a paragraph: as a heading of a level, or one of a list with its mark and so deep in it, or as it is.
pub(crate) fn write_para(p: &Para, head: Option<u8>, mark: Option<(String, usize)>, out: &mut Sections) {
    let said = p.text.trim();
    // a short line all in bold is a heading by hand
    let by_hand = p.letters >= 3 && p.bold == p.letters && said.len() <= 90 && !said.contains('\n') && !said.ends_with(['.', ',', ';', ':', '!']) && mark.is_none();
    if let Some(level) = head.or(by_hand.then_some(4)) {
        out.heading(level, said);
    } else if let Some((mark, deep)) = mark.filter(|_| !said.is_empty()) {
        out.item(&mark, deep, said);
    } else if !said.is_empty() {
        out.gap();
        out.line(said);
        out.gap();
    }
    if !p.shown.is_empty() {
        out.gap();
        out.line(&p.shown);
        out.gap();
    }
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
        out.page(&place);
        let on = links(&mut p, slide);
        let shown = shown(&mut p, &on);
        let mut images = vec![];
        if let Err(e) = slide_text(&xml, &shown, &mut out, &mut images) {
            bad.get_or_insert(e);
        }
        if let Some((.., notes)) = on.iter().find(|l| l.1 == "notesSlide") {
            let notes = p.maybe(notes);
            let mut n = Sections::new(200_000, cx.until);
            let _ = slide_text(&notes, &HashMap::new(), &mut n, &mut vec![]);
            if let Some(crowler_core::Part::Text { text, .. }) = n.done().into_iter().next() {
                out.gap();
                out.line(&format!("Notes: {}", text.replace("\n\n", "\n")));
            }
        }
        left = out.left();
        let text = out.done();
        let words = text.iter().map(|p| match p { crowler_core::Part::Text { text, .. } => shortened(&md::plain(text), 400), _ => String::new() }).collect::<String>();
        r.parts.extend(text);
        for (id, kind, to) in &on {
            if kind == "image" && r.keep.len() < cx.pictures() {
                let own = images.iter().find(|i: &&Seen| i.id == *id).map_or("", |i| i.words.as_str());
                keep(&mut p, to, &place, format!("{own}\n{words}").trim(), false, &mut seen, r);
            }
        }
    }
    if crate::read::real_title(&r.title, "").is_empty()
        && let Some(crowler_core::Part::Text { text, .. }) = r.parts.first()
    {
        r.title = text.lines().next().unwrap_or("").trim_start_matches(['#', '-', ' ']).into();
    }
    bad.map_or(Ok(()), Err)
}

/// Which box of a slide is its title when none is marked as such, as in slides of other programs: one line at the top
/// in larger letters than all others.
fn title_box(s: &str) -> Option<usize> {
    // of each box: the size of its letters, its lines and its letters
    let mut all: Vec<(u32, usize, usize)> = vec![];
    let (mut on, mut marked) = (false, false);
    let _ = walk(s, |x| {
        match x {
            Xml::Open("ph", e) => marked |= matches!(attr(e, "type").as_deref(), Some("title" | "ctrTitle")),
            Xml::Open("sp", _) => all.push((0, 0, 0)),
            Xml::Open("t", _) => on = true,
            Xml::Close("t") => on = false,
            Xml::Open("rPr", e) => {
                let size = attr(e, "sz").and_then(|s| s.parse().ok()).unwrap_or(1800);
                all.last_mut().into_iter().for_each(|b| b.0 = b.0.max(size));
            }
            Xml::Text(t) if on => all.last_mut().into_iter().for_each(|b| b.2 += t.trim().chars().count()),
            Xml::Close("p") => all.last_mut().into_iter().for_each(|b| b.1 += (b.2 > 0) as usize),
            _ => {}
        }
        !marked
    });
    let largest = all.iter().filter(|b| b.2 > 0).map(|b| b.0).max()?;
    let first = all.iter().position(|b| b.2 > 0)?;
    (!marked && all.len() > 1 && all[first].0 == largest && all[first].1 == 1 && (3..=90).contains(&all[first].2) && all.iter().filter(|b| b.2 > 0 && b.0 == largest).count() == 1).then_some(first)
}

/// The text of a slide or its notes, without what is on every page (numbers, dates, footers).
fn slide_text(s: &str, shown: &HashMap<String, String>, out: &mut Sections, images: &mut Vec<Seen>) -> Res {
    #[derive(Default, PartialEq)]
    enum Is {
        #[default]
        Text,
        Title,
        /// The place for the main points: they have dots before them, though the slide does not say so.
        Points,
        Nothing,
    }
    #[derive(Default)]
    struct Line {
        text: String,
        deep: usize,
        dot: Option<bool>,
    }
    let (mut on, mut old, mut is) = (false, 0u32, Is::Text);
    let (mut lines, mut line): (Vec<Line>, Line) = Default::default();
    let mut grids: Vec<Grid> = vec![];
    let mut alt = String::new();
    let (title, mut boxes) = (title_box(s), 0usize);
    walk(s, |x| {
        if let Xml::Open("sp", _) = x {
            is = if title == Some(boxes) { Is::Title } else { Is::Text };
            boxes += 1;
        }
        match x {
            Xml::Open("Fallback", _) => old += 1,
            Xml::Close("Fallback") => old = old.saturating_sub(1),
            _ if old > 0 => {}
            Xml::Open("ph", e) => {
                is = match attr(e, "type").as_deref() {
                    Some("sldNum" | "dt" | "ftr" | "hdr") => Is::Nothing,
                    Some("title" | "ctrTitle") => Is::Title,
                    None | Some("body" | "obj") => Is::Points,
                    _ => Is::Text,
                }
            }
            // the words someone wrote for a picture ("alt text"), not the names programs give
            Xml::Open("cNvPr", e) => {
                alt = attr(e, "descr").and_then(|d| told(&d)).unwrap_or_default();
                if !alt.is_empty() {
                    out.end_line();
                    out.line(&alt);
                }
            }
            Xml::Open("blip", e) => images.extend(attr(e, "embed").map(|id| Seen { id, place: String::new(), words: std::mem::take(&mut alt) })),
            Xml::Open("chart", e) => out.add("", attr(e, "id").and_then(|i| shown.get(&i)).map_or("", String::as_str)),
            Xml::Open("relIds", e) => out.add("", attr(e, "dm").and_then(|i| shown.get(&i)).map_or("", String::as_str)),
            Xml::Open("tbl", _) => grids.push(Grid::default()),
            Xml::Close("tbl") => Grid::close(&mut grids, out),
            Xml::Open("tr", _) => grids.iter_mut().next_back().into_iter().for_each(|g| g.rows.push(vec![])),
            Xml::Open("tc", e) => grids.iter_mut().next_back().into_iter().for_each(|g| {
                g.open_cell();
                g.on = attr(e, "vMerge").is_some_and(|v| v == "1" || v == "true");
            }),
            Xml::Close("tc") => grids.iter_mut().next_back().into_iter().for_each(Grid::close_cell),
            Xml::Open("t", _) => on = is != Is::Nothing,
            Xml::Close("t") => on = false,
            Xml::Text(t) if on => line.text.push_str(t),
            Xml::Open("br", _) => line.text.push(if is == Is::Title { ' ' } else { '\n' }),
            Xml::Open("pPr", e) => line.deep = attr(e, "lvl").and_then(|l| l.parse().ok()).unwrap_or(0),
            Xml::Open("buNone", _) => line.dot = Some(false),
            Xml::Open("buChar" | "buAutoNum" | "buBlip", _) => line.dot = Some(true),
            Xml::Close("p") => {
                let l = std::mem::take(&mut line);
                match grids.last_mut() {
                    Some(g) => g.say(&l.text),
                    None if !l.text.trim().is_empty() => lines.push(l),
                    None => {}
                }
            }
            Xml::Close("sp") => {
                let points = is == Is::Points && lines.len() > 1;
                if is == Is::Title {
                    out.heading(2, &lines.drain(..).map(|l| l.text).collect::<Vec<_>>().join(" "));
                }
                for l in lines.drain(..) {
                    if l.dot.unwrap_or(points) {
                        out.item("-", l.deep, &l.text);
                    } else {
                        out.end_line();
                        out.line(l.text.trim());
                    }
                }
                is = Is::Text;
            }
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

/// The text of an OpenDocument text or presentation, and how many slides it has.
fn open_text(s: &str, out: &mut Sections, images: &mut Vec<Seen>) -> Res<u32> {
    let mut slides = 0;
    // paragraphs, one in another where there is a box of text in one; the last is the one being read
    let mut paras: Vec<String> = vec![];
    let mut grids: Vec<Grid> = vec![];
    let (mut level, mut title, mut skip) = (1u8, false, 0u32);
    // how deep in lists, and whether the next paragraph is the first of its item
    let (mut deep, mut dot) = (0usize, false);
    let (mut alt, mut waits): (Option<String>, usize) = (None, 0);
    let mut repeated = 1usize;
    walk(s, |x| {
        match x {
            // what was deleted while changes were tracked
            Xml::Open("tracked-changes", _) => skip += 1,
            Xml::Close("tracked-changes") => skip = skip.saturating_sub(1),
            _ if skip > 0 => {}
            Xml::Open("page", _) => {
                slides += 1;
                out.page(&format!("slide {slides}"));
            }
            Xml::Open("notes", _) => {
                out.gap();
                out.line("Notes:");
            }
            Xml::Open("frame", e) => title = attr(e, "class").is_some_and(|c| c == "title"),
            Xml::Close("frame") => title = false,
            // what someone wrote for a picture
            Xml::Open("desc", _) => alt = Some(String::new()),
            Xml::Close("desc") => {
                let said = alt.take().and_then(|a| told(&a)).unwrap_or_default();
                if let Some(i) = images.last_mut().filter(|i| i.words.is_empty()) {
                    i.words = said;
                }
            }
            Xml::Open("image", e) => {
                images.push(Seen { id: attr(e, "href").unwrap_or_default(), place: out.place().to_string(), words: String::new() });
                waits += 1;
            }
            Xml::Open("list", _) => deep += 1,
            Xml::Close("list") => deep = deep.saturating_sub(1),
            Xml::Open("list-item", _) => dot = true,
            Xml::Close("list-item") => dot = false,
            Xml::Open("table", _) => grids.push(Grid::default()),
            Xml::Close("table") => Grid::close(&mut grids, out),
            Xml::Open("table-row", _) => grids.iter_mut().next_back().into_iter().for_each(|g| g.rows.push(vec![])),
            Xml::Open("table-cell" | "covered-table-cell", e) => {
                repeated = attr(e, "number-columns-repeated").and_then(|n| n.parse().ok()).unwrap_or(1).clamp(1, 60);
                grids.iter_mut().next_back().into_iter().for_each(|g| {
                    g.open_cell();
                    g.wide = repeated;
                });
            }
            Xml::Close("table-cell" | "covered-table-cell") => grids.iter_mut().next_back().into_iter().for_each(Grid::close_cell),
            Xml::Open("p", _) => paras.push(String::new()),
            Xml::Open("h", e) => {
                level = attr(e, "outline-level").and_then(|l| l.parse().ok()).unwrap_or(1);
                paras.push(String::new());
            }
            Xml::Close(tag @ ("p" | "h")) => {
                let p = paras.pop().unwrap_or_default();
                let said = p.trim();
                match grids.last_mut() {
                    Some(g) => g.say(said),
                    None if said.is_empty() => {}
                    None if tag == "h" => out.heading(level, said),
                    None if title => out.heading(2, said),
                    None if deep > 0 && std::mem::take(&mut dot) => out.item("-", deep - 1, said),
                    None if slides > 0 || deep > 0 => {
                        out.end_line();
                        out.line(said);
                    }
                    None => {
                        out.gap();
                        out.line(said);
                        out.gap();
                    }
                }
                if !said.is_empty() && waits > 0 {
                    let from = images.len() - waits.min(images.len());
                    images[from..].iter_mut().for_each(|i| i.words = format!("{}\n{}", i.words, shortened(said, 300)).trim().to_string());
                    waits = 0;
                }
            }
            Xml::Open("s", e) => paras.iter_mut().next_back().into_iter().for_each(|p| p.push_str(&" ".repeat(attr(e, "c").and_then(|c| c.parse().ok()).unwrap_or(1).min(40)))),
            Xml::Open("tab", _) => paras.iter_mut().next_back().into_iter().for_each(|p| p.push('\t')),
            Xml::Open("line-break", _) => paras.iter_mut().next_back().into_iter().for_each(|p| p.push('\n')),
            Xml::Text(t) => match (&mut alt, paras.last_mut()) {
                (Some(a), _) => a.push_str(t),
                (_, Some(p)) => p.push_str(t),
                _ => {}
            },
            _ => {}
        }
        !out.full()
    })?;
    Ok(slides)
}

pub(crate) fn open(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = pack(src, cx)?;
    open_facts(&mut p, r)?;
    let mut out = cx.text();
    let mut images = vec![];
    let whole = open_text(&p.text("content.xml")?, &mut out, &mut images);
    r.parts = out.done();
    if let Ok(n @ 1..) = whole {
        r.note("slides", n);
    }
    let mut seen = HashSet::new();
    for i in images {
        if r.keep.len() < cx.pictures() && !cx.late() {
            keep(&mut p, &i.id, &i.place, &i.words, false, &mut seen, r);
        }
    }
    whole.map(drop)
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
    let (mut bad, mut seen, before) = (None, HashSet::new(), r.parts.len());
    for (i, id) in order.iter().enumerate() {
        let Some(file) = items.get(id) else { continue };
        if out.full() {
            break;
        }
        match p.text(file) {
            Ok(s) => {
                let chapter = chapters.get(file).cloned().unwrap_or(format!("chapter {}", i + 1));
                out.at(&chapter);
                for (to, words) in crate::html::chapter(&s, file, &mut out) {
                    if r.keep.len() < cx.pictures() && !cx.late() {
                        keep(&mut p, &to, &chapter, &words, false, &mut seen, r);
                    }
                }
            }
            Err(e) => {
                bad.get_or_insert(e);
            }
        }
    }
    let pictures = r.parts.split_off(before);
    r.parts.extend(out.done().into_iter().chain(pictures));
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
            let place = if r.kind == Some(crowler_core::Kind::Slides) { "slide 1" } else { "page 1" };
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

    fn written(f: impl FnOnce(&mut Sections, &mut Vec<Seen>)) -> (String, Vec<Seen>) {
        let mut out = Sections::new(100_000, std::time::Instant::now() + std::time::Duration::from_secs(9));
        let mut seen = vec![];
        f(&mut out, &mut seen);
        (out.done().into_iter().map(|p| if let crowler_core::Part::Text { text, place } = p { format!("[{place}] {text}\n") } else { String::new() }).collect(), seen)
    }

    #[test]
    fn a_slide_with_all_there_can_be() {
        let line = |more: &str, s: &str| format!("<a:p><a:pPr{more}</a:pPr><a:r><a:t>{s}</a:t></a:r></a:p>");
        let xml = format!(
            r#"<p:sld><p:sp><p:ph type="title"/><a:p><a:r><a:t>What it</a:t></a:r><a:br/><a:r><a:t>costs</a:t></a:r></a:p></p:sp><p:sp><p:ph idx="1"/>{}{}{}</p:sp><p:sp>{}</p:sp>
            <p:pic><p:cNvPr id="3" name="Picture 2" descr="A quay at dusk. Description automatically generated"/><a:blip r:embed="r7"/></p:pic>
            <a:tbl><a:tr><a:tc gridSpan="1"><a:p><a:r><a:t>Tiles</a:t></a:r></a:p></a:tc><a:tc><a:p><a:r><a:t>40</a:t></a:r></a:p></a:tc></a:tr></a:tbl><c:chart r:id="r8"/></p:sld>"#,
            line(">", "Tiles"), line(r#" lvl="1">"#, "blue"), line("><a:buNone/>", "All in euros"), line(">", "a box")
        );
        let shown = HashMap::from([("r8".to_string(), "| a | b |".to_string())]);
        let (t, seen) = written(|out, seen| slide_text(&xml, &shown, out, seen).unwrap());
        assert_eq!(t, "[What it costs] ## What it costs\n\n- Tiles\n  - blue\nAll in euros\na box\nA quay at dusk.\n\n| Tiles | 40 |\n| --- | --- |\n\n| a | b |\n");
        assert_eq!((seen[0].id.as_str(), seen[0].words.as_str()), ("r7", "A quay at dusk."));
        // from a program that marks no titles
        let box_of = |size: u32, s: &str| format!(r#"<p:sp><a:p><a:r><a:rPr sz="{size}"/><a:t>{s}</a:t></a:r></a:p></p:sp>"#);
        assert_eq!(title_box(&[box_of(4000, "The plan"), box_of(2400, "Three steps")].concat()), Some(0));
        assert_eq!(title_box(&[box_of(2400, "Three steps"), box_of(4000, "The plan")].concat()), None);
    }

    #[test]
    fn open_documents_with_lists_tables_and_pictures() {
        let xml = r#"<text:h text:outline-level="2">Walls</text:h><text:list><text:list-item><text:p>north</text:p><text:list><text:list-item><text:p>tiles</text:p></text:list-item></text:list></text:list-item></text:list>
            <text:p><draw:frame><draw:image xlink:href="Pictures/1.png"/><svg:desc>Blue tiles</svg:desc></draw:frame></text:p><text:p>The north wall</text:p>
            <table:table><table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>Paid</text:p></table:table-cell><table:covered-table-cell/></table:table-row><table:table-row><table:table-cell><text:p>March</text:p></table:table-cell><table:table-cell><text:p>40</text:p></table:table-cell></table:table-row></table:table>"#;
        let (t, seen) = written(|out, seen| assert_eq!(open_text(xml, out, seen).unwrap(), 0));
        assert_eq!(t, "[Walls] ## Walls\n\n- north\n  - tiles\n\nThe north wall\n\n| Paid |  |\n| --- | --- |\n| March | 40 |\n");
        assert_eq!((seen[0].id.as_str(), seen[0].place.as_str(), seen[0].words.as_str()), ("Pictures/1.png", "Walls", "Blue tiles\nThe north wall"));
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
