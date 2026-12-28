//! Apple Notes on the Mac: NoteStore.sqlite, and the pictures beside it.
//!
//! A note is a compressed message: its text, and "runs" that say of so many characters which style they have and which
//! attachment stands there. Tables are messages of their own, with rows, columns and cells pointing at each other.

use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, Kind, Media, Part, hash64};
use serde_json::{Value, json};

use crate::db::{Db, blob, mark, number, text, whole, yes};
use crate::here::Here;
use crate::ledger::{Ledger, skipped};
use crate::proto;
use crate::recipe::is_picture;
use crate::times::{self, Dates};

pub struct Notes {
    pub here: Here,
}

const DIR: &str = "~/Library/Group Containers/group.com.apple.notes";
const TABLE: &str = "ZICCLOUDSYNCINGOBJECT";
/// The largest note or table that is unpacked.
const MOST: u64 = 32 << 20;

#[derive(Default)]
struct Attachment {
    id: String,
    kind: String,
    title: String,
    file: String,
    media: String,
    link: String,
    /// The words of a tag or a mention in the text.
    words: String,
    /// What Notes itself read in a picture or a scan.
    seen: String,
    pk: i64,
}

impl Reader for Notes {
    fn id(&self) -> &str {
        "apple-notes"
    }
    fn name(&self) -> &str {
        "Notes"
    }
    fn about(&self) -> &str {
        "Notes with their tables, checklists and pictures; locked ones are left out"
    }
    fn access(&self) -> Access {
        self.here.access(&[format!("{DIR}/NoteStore.sqlite")], &[])
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.here.path(DIR)]
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let dir = self.here.path(DIR);
        let file = dir.join("NoteStore.sqlite");
        let mut ledger = Ledger::open(out, how, 1);
        let mark = mark(&file);
        if ledger.same("notes", &mark) {
            return Ok(ledger.close(out, true));
        }
        let d = Db::open(&file)?;
        if !d.has_table(TABLE) || !d.has("ZICNOTEDATA", "ZDATA") {
            bail!("this version of Notes keeps its notes in a way Crowler does not know yet");
        }
        let numbered = |start: &str| {
            let all: Vec<String> = d.columns(TABLE).into_iter().filter(|c| c.strip_prefix(start).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))).map(|c| format!("n.{c}")).rev().collect();
            if all.is_empty() { "NULL".to_string() } else { format!("coalesce({}, NULL)", all.join(", ")) }
        };
        let c = |names: &[&str]| d.col(TABLE, "n", names);

        let accounts: HashMap<i64, String> = d.prepare(&format!("SELECT n.Z_PK, n.ZNAME FROM {TABLE} n WHERE n.ZNAME IS NOT NULL"))?.query_map([], |r| Ok((whole(r, 0), text(r, 1))))?.flatten().collect();
        // a folder: its title, the folder it is in, its account, and whether it is the bin
        let folders: HashMap<i64, (String, i64, i64, bool)> = d
            .prepare(&format!("SELECT n.Z_PK, n.ZTITLE2, {}, {}, {} FROM {TABLE} n WHERE n.ZTITLE2 IS NOT NULL", c(&["ZPARENT"]), c(&["ZOWNER"]), c(&["ZFOLDERTYPE"])))?
            .query_map([], |r| Ok((whole(r, 0), (text(r, 1), whole(r, 2), whole(r, 3), whole(r, 4) == 1))))?
            .flatten()
            .collect();
        let mut attachments: HashMap<i64, Vec<Attachment>> = HashMap::new();
        let on_note = if d.has(TABLE, "ZNOTE1") { "coalesce(n.ZNOTE, n.ZNOTE1)" } else { "n.ZNOTE" };
        let kind = if d.has(TABLE, "ZTYPEUTI1") { "coalesce(n.ZTYPEUTI, n.ZTYPEUTI1)" } else { "n.ZTYPEUTI" };
        let sql = format!(
            "SELECT {}, {on_note}, n.Z_PK, n.ZIDENTIFIER, {kind}, {}, {}, coalesce({}, '') || char(10) || coalesce({}, ''), m.ZFILENAME, m.ZIDENTIFIER
               FROM {TABLE} n LEFT JOIN {TABLE} m ON m.Z_PK = n.ZMEDIA WHERE {on_note} IS NOT NULL ORDER BY n.Z_PK",
            c(&["ZALTTEXT"]),
            c(&["ZTITLE"]),
            c(&["ZURLSTRING"]),
            c(&["ZOCRSUMMARY"]),
            c(&["ZHANDWRITINGSUMMARY"]),
        );
        for (note, a) in d
            .prepare(&sql)?
            .query_map([], |r| {
                Ok((whole(r, 1), Attachment { words: text(r, 0), pk: whole(r, 2), id: text(r, 3), kind: text(r, 4), title: text(r, 5), link: text(r, 6), seen: text(r, 7).trim().into(), file: text(r, 8), media: text(r, 9) }))
            })?
            .flatten()
        {
            attachments.entry(note).or_default().push(a);
        }

        let files = Files::of(&dir);
        let mut tables = d.prepare(&format!("SELECT {} FROM {TABLE} n WHERE n.Z_PK = ?1", c(&["ZMERGEABLEDATA1", "ZMERGEABLEDATA"])))?;
        let mut bodies = d.prepare("SELECT ZDATA FROM ZICNOTEDATA WHERE ZNOTE = ?1")?;
        let mut ask = d.prepare(&format!(
            "SELECT n.Z_PK, n.ZIDENTIFIER, n.ZTITLE1, {}, {}, n.ZFOLDER, {}, {}, {}
               FROM {TABLE} n WHERE n.Z_PK IN (SELECT ZNOTE FROM ZICNOTEDATA) AND coalesce({}, 0) = 0 AND coalesce({}, 0) = 0",
            numbered("zcreationdate"),
            numbered("zmodificationdate"),
            numbered("zaccount"),
            c(&["ZISPINNED"]),
            c(&["ZSNIPPET"]),
            c(&["ZMARKEDFORDELETION"]),
            c(&["ZISPASSWORDPROTECTED"]),
        ))?;
        let mut names = vec![];
        let since = times::since(how.days);
        let mut rows = ask.query([])?;
        while let Some(r) = rows.next()? {
            if out.stop() {
                return Ok(ledger.close(out, false));
            }
            let (pk, ext) = (whole(r, 0), text(r, 1));
            let (mut place, mut account, mut bin) = (vec![], whole(r, 6), false);
            let mut at = whole(r, 5);
            while let Some((title, parent, owner, is_bin)) = folders.get(&at).filter(|_| place.len() < 12) {
                place.insert(0, title.as_str());
                bin |= is_bin;
                if account == 0 {
                    account = *owner;
                }
                at = *parent;
            }
            if let Some(a) = accounts.get(&account) {
                place.insert(0, a);
            }
            let date = |i| number(r, i).and_then(|n| Dates::Apple.number(n));
            let (created, modified) = (date(3), date(4));
            if ext.is_empty() || bin || skipped(how, &place) || since.is_some_and(|s| modified.or(created).is_some_and(|t| t < s)) {
                continue;
            }
            let mine = attachments.remove(&pk).unwrap_or_default();
            let mut f = Found::new(Kind::Note, &ext, text(r, 2));
            f.place = place.join(" / ");
            f.starred = yes(r, 7);
            let about: Vec<String> = mine.iter().map(|a| format!("{}{}{}{}", a.id, a.title, a.seen, files.of_attachment(a).is_some())).collect();
            f.version = format!("{:016x}", hash64(&[&format!("{created:?} {modified:?} {}", f.starred), &f.title, &f.place, &about.join("\n")]));
            names.push(ext.clone());
            if out.version(&ext).is_some_and(|v| v == f.version) {
                out.same(&ext);
                continue;
            }
            (f.created, f.modified) = (created, modified);
            f.open = format!("notes://showNote?identifier={ext}");
            let body = bodies.query_row([pk], |r| Ok(blob(r, 0))).ok().and_then(|b| unzip(&b));
            let mut table = |a: &Attachment| tables.query_row([a.pk], |r| Ok(blob(r, 0))).ok().and_then(|b| unzip(&b)).map(|b| read_table(&b)).unwrap_or_default();
            let mut tags = vec![];
            match body.as_deref().and_then(|b| proto::bytes(b, &[2, 3])) {
                Some(note) => {
                    let words = written(note, &mine, &mut table, &mut tags);
                    let words = words.strip_prefix(f.title.as_str()).filter(|_| !f.title.is_empty()).map_or(words.as_str(), |w| w.trim_start_matches('\n'));
                    if !words.trim().is_empty() {
                        f.parts.push(Part::text(words));
                    }
                }
                // the first words are kept beside the note too
                None if !text(r, 8).is_empty() => f.parts.push(Part::text(text(r, 8))),
                None => out.warn("Notes: a note is in a form Crowler does not know".into()),
            }
            for a in &mine {
                if let Some(p) = files.of_attachment(a) {
                    let page = a.kind.contains("scan") || a.kind.contains("paper");
                    let words = [a.title.as_str(), a.seen.as_str()].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join("\n");
                    f.parts.push(Part::Picture { media: Media::File(p.to_string_lossy().into_owned()), place: String::new(), words, page });
                }
            }
            if !tags.is_empty() {
                f.extra.insert("tags".into(), json!(tags));
            }
            out.put(f)?;
        }
        ledger.keep(out, "notes", mark, names, Value::Null);
        Ok(ledger.close(out, true))
    }
}

/// The picture files beside the notes, by the name of the media or the attachment they belong to.
struct Files {
    of: HashMap<String, PathBuf>,
}

impl Files {
    fn of(dir: &Path) -> Files {
        let mut of: HashMap<String, PathBuf> = HashMap::new();
        let accounts = fs::read_dir(dir.join("Accounts")).into_iter().flatten().flatten().map(|e| e.path()).chain([dir.to_path_buf()]);
        for (account, folder) in accounts.flat_map(|a| ["Media", "FallbackImages", "Previews"].map(|f| (a.clone(), f))) {
            let start = account.join(folder);
            for e in walkdir::WalkDir::new(&start).max_depth(4).into_iter().flatten().filter(|e| e.file_type().is_file() && is_picture(e.path())) {
                // Media/<name>/.../photo.jpg, FallbackImages/<name>.png, Previews/<name>-1-768x768-0.png
                let Some(first) = e.path().strip_prefix(&start).ok().and_then(|p| p.components().next()).map(|c| c.as_os_str().to_string_lossy().into_owned()) else { continue };
                let Some(name) = first.get(..36) else { continue };
                let size = |p: &Path| fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                match of.get(name) {
                    Some(have) if folder != "Previews" || size(have) >= size(e.path()) => {}
                    _ => {
                        of.insert(name.to_string(), e.path().to_path_buf());
                    }
                }
            }
        }
        Files { of }
    }

    fn of_attachment(&self, a: &Attachment) -> Option<&PathBuf> {
        // a table or a web link has a preview too, but says more in words
        if a.kind == "com.apple.notes.table" || a.kind == "public.url" || a.kind.contains("inlinetext") {
            return None;
        }
        self.of.get(&a.media).or_else(|| self.of.get(&a.id))
    }
}

pub fn unzip(b: &[u8]) -> Option<Vec<u8>> {
    let mut all = vec![];
    match b {
        [0x1f, 0x8b, ..] => flate2::read::GzDecoder::new(b).take(MOST).read_to_end(&mut all).ok()?,
        _ => flate2::read::ZlibDecoder::new(b).take(MOST).read_to_end(&mut all).ok()?,
    };
    Some(all)
}

/// The words of a note, a line for each paragraph, with "[x]" before what is ticked.
fn written(note: &[u8], attachments: &[Attachment], table: &mut dyn FnMut(&Attachment) -> String, tags: &mut Vec<String>) -> String {
    let words: Vec<u16> = proto::string(note, 2).unwrap_or_default().encode_utf16().collect();
    let (mut out, mut at, mut fresh) = (String::new(), 0usize, true);
    let mut counts: HashMap<u64, u32> = HashMap::new();
    for run in proto::each(note, 5) {
        let long = proto::number(run, 1).unwrap_or(0) as usize;
        let end = (at + long).min(words.len());
        let style = proto::bytes(run, &[2]).unwrap_or_default();
        let indent = proto::number(style, 4).unwrap_or(0).min(8);
        let attached = proto::bytes(run, &[12]).map(|a| (proto::string(a, 1).unwrap_or_default(), proto::string(a, 2).unwrap_or_default()));
        for line in String::from_utf16_lossy(&words[at..end]).split_inclusive(['\n', '\u{2028}']) {
            if fresh && !line.trim().is_empty() {
                let kind = proto::number(style, 1);
                let start = match kind {
                    Some(100 | 101) => "- ".to_string(),
                    Some(102) => {
                        counts.retain(|i, _| *i <= indent);
                        let n = counts.entry(indent).or_insert(0);
                        *n += 1;
                        format!("{n}. ")
                    }
                    Some(103) => if proto::bytes(style, &[5]).and_then(|c| proto::number(c, 2)) == Some(1) { "[x] " } else { "[ ] " }.to_string(),
                    _ => String::new(),
                };
                if kind != Some(102) {
                    counts.clear();
                }
                if !start.is_empty() {
                    out.push_str(&"  ".repeat(indent as usize));
                    out.push_str(&start);
                }
            }
            if let (true, Some((id, kind))) = (line.contains('\u{fffc}'), &attached) {
                let a = attachments.iter().find(|a| a.id == *id);
                let says = match (a, kind.as_str()) {
                    (Some(a), "com.apple.notes.table") => format!("\n{}\n", table(a)),
                    (Some(a), k) if k.contains("inlinetextattachment") => {
                        if k.ends_with("hashtag") {
                            tags.push(a.words.trim_start_matches('#').to_string());
                        }
                        a.words.clone()
                    }
                    (Some(a), "public.url") => format!("{} {}", a.title, a.link).trim().to_string(),
                    (Some(a), _) if a.title.is_empty() && !a.file.is_empty() && !is_picture(Path::new(&a.file)) => format!("[{}]", a.file),
                    (Some(a), _) if !a.title.is_empty() => format!("[{}]", a.title),
                    _ => String::new(),
                };
                out.push_str(&line.replacen('\u{fffc}', &says, 1).replace('\u{fffc}', ""));
            } else {
                out.push_str(&line.replace('\u{fffc}', ""));
            }
            fresh = line.ends_with(['\n', '\u{2028}']);
        }
        if let Some(link) = proto::string(run, 9).filter(|l| l.starts_with("http") && !out.trim_end().ends_with(l.trim_end_matches('/'))) {
            // an address behind other words
            let gap = out.len() - out.trim_end().len();
            let to = out.len() - gap;
            out.insert_str(to, &format!(" ({link})"));
        }
        at = end;
    }
    // what no run speaks of
    out.push_str(&String::from_utf16_lossy(&words[at..]).replace('\u{fffc}', ""));
    crate::text::tidy(&out)
}

/// A table, a line for each row with " | " between cells.
fn read_table(b: &[u8]) -> String {
    let Some(data) = proto::bytes(b, &[2, 3]) else { return String::new() };
    let objects = proto::each(data, 3);
    let keys: Vec<String> = proto::each(data, 4).iter().map(|k| String::from_utf8_lossy(k).into_owned()).collect();
    let types: Vec<String> = proto::each(data, 5).iter().map(|k| String::from_utf8_lossy(k).into_owned()).collect();
    let ids = proto::each(data, 6);
    let object = |id: &[u8]| proto::number(id, 6).and_then(|i| objects.get(i as usize)).copied();
    // an object that stands for a row or a column holds its number in the list of ids
    let target = |id: &[u8]| object(id).and_then(|o| proto::bytes(o, &[13, 3, 2])).and_then(|v| proto::number(v, 2));
    // which place each id has, for rows and for columns
    let order = |set: &[u8]| {
        let mut at: HashMap<u64, usize> = HashMap::new();
        for (n, a) in proto::bytes(set, &[16, 1, 1]).map(|a| proto::each(a, 2)).unwrap_or_default().iter().enumerate() {
            if let Some(i) = proto::bytes(a, &[2]).and_then(|u| ids.iter().position(|i| *i == u)) {
                at.insert(i as u64, n);
            }
        }
        for e in proto::bytes(set, &[16, 1, 2]).map(|c| proto::each(c, 1)).unwrap_or_default() {
            if let (Some(k), Some(v)) = (proto::bytes(e, &[1]).and_then(target), proto::bytes(e, &[2]).and_then(target))
                && let Some(n) = at.get(&k).copied()
            {
                at.insert(v, n);
            }
        }
        at
    };
    let Some(map) = objects.iter().filter_map(|o| proto::bytes(o, &[13])).find(|m| proto::number(m, 1).and_then(|t| types.get(t as usize)).is_some_and(|t| t == "com.apple.notes.ICTable")) else { return String::new() };
    let part = |name: &str| {
        proto::each(map, 3).into_iter().find(|e| proto::number(e, 1).and_then(|k| keys.get(k as usize)).is_some_and(|k| k == name)).and_then(|e| proto::bytes(e, &[2])).and_then(object)
    };
    let (Some(rows), Some(columns), Some(cells)) = (part("crRows").map(order), part("crColumns").map(order), part("cellColumns")) else { return String::new() };
    let count = |m: &HashMap<u64, usize>| m.values().max().map_or(0, |n| n + 1);
    let mut grid = vec![vec![String::new(); count(&columns)]; count(&rows)];
    for column in proto::bytes(cells, &[6]).map(|d| proto::each(d, 1)).unwrap_or_default() {
        let (Some(x), Some(below)) = (proto::bytes(column, &[1]).and_then(target).and_then(|c| columns.get(&c)), proto::bytes(column, &[2]).and_then(object)) else { continue };
        for cell in proto::bytes(below, &[6]).map(|d| proto::each(d, 1)).unwrap_or_default() {
            if let (Some(y), Some(c)) = (proto::bytes(cell, &[1]).and_then(target).and_then(|r| rows.get(&r)), proto::bytes(cell, &[2]).and_then(object)) {
                grid[*y][*x] = proto::bytes(c, &[10]).and_then(|n| proto::string(n, 2)).unwrap_or_default().replace('\n', " ").trim().to_string();
            }
        }
    }
    grid.iter().map(|r| r.join(" | ")).collect::<Vec<_>>().join("\n")
}
