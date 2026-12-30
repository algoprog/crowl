//! One file, read: what it is, who made it, its text by place, its pictures.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufReader, Cursor, Read as _, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context, bail};
use crowler_core::config::Indexing;
use crowler_core::source::Sink;
use crowler_core::{Kind, Media, Millis, Part, md};
use serde_json::{Map, Value};

use crate::kinds::{self, Form};
use crate::picture::{Of, Seen};
use crate::tools::{Limits, Tools};
use crate::{Res, layout, picture};

/// A file, read.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub kind: Option<Kind>,
    pub mime: String,
    /// The document's own title, when it has a real one. Empty otherwise: people know a file by its name.
    pub title: String,
    pub author: String,
    /// Everyone in it (mails, events, contacts).
    pub people: Vec<String>,
    /// When it says it was made: a photo taken, a mail sent, a document begun.
    pub created: Option<Millis>,
    /// Pictures from inside the file are `Media::Kept` with a name of `keep`: call [`Read::settle`] before handing them in.
    pub parts: Vec<Part>,
    pub extra: Map<String, Value>,
    /// Pictures that have no file of their own, by name, as WebP.
    pub keep: Vec<(String, Vec<u8>)>,
    /// One sentence when it could not be read, or not all of it.
    pub warning: Option<String>,

    /// Pages to be read from their picture: whole when they have no words of their own, else these parts of them.
    pub(crate) scans: Vec<(u32, Vec<[f32; 4]>)>,
    /// Some are still to be read; so many are.
    pub(crate) more: Option<u32>,
    /// It is a picture that could not be opened, or the words in it could not be read.
    pub(crate) unread: bool,
}

/// How a file is read when others wait too.
#[derive(Clone, Copy)]
pub(crate) struct Going<'a> {
    /// The reading is to end, and nobody asks for what comes of it.
    pub stop: &'a (dyn Fn() -> bool + Sync),
    /// Where there are more than a few scanned pages, they are left for later: what else is in the file comes at once.
    pub later: bool,
    /// Is given what is read so far of a long scan, so that it is found before its last page is read.
    pub so_far: Option<&'a dyn Fn(Read)>,
}

impl Default for Going<'_> {
    fn default() -> Self {
        Going { stop: &|| false, later: false, so_far: None }
    }
}

/// Scanned pages that are read at once.
const SOON: usize = 4;
/// What is read of a long scan is given after so many pages, and then after four times as many each time.
const SO_FAR: usize = 32;

impl Read {
    /// Hands the pictures of `keep` to the sink, and says in `parts` where they are now.
    pub fn settle(&mut self, out: &mut dyn Sink) -> Res {
        for (name, bytes) in std::mem::take(&mut self.keep) {
            let kept = out.keep_read(&name, &bytes)?;
            for p in &mut self.parts {
                if let Part::Picture { media, .. } = p
                    && *media == Media::Kept(name.clone())
                {
                    *media = kept.clone();
                }
            }
        }
        Ok(())
    }

    pub(crate) fn note(&mut self, key: &str, v: impl Into<Value>) {
        let v = v.into();
        if !v.is_null() && v.as_str() != Some("") {
            self.extra.insert(key.into(), v);
        }
    }

    pub(crate) fn person(&mut self, who: &str) {
        let who = who.trim().trim_matches('"').trim();
        if !who.is_empty() && self.people.len() < 200 && !self.people.iter().any(|p| p == who) {
            self.people.push(who.chars().take(200).collect());
        }
    }

    /// Keeps a picture found inside the file.
    pub(crate) fn picture(&mut self, bytes: Vec<u8>, place: &str, words: &str, page: bool) {
        // which it becomes in `keep_small`
        let name = format!("{}.webp", self.keep.len());
        self.parts.push(Part::Picture { media: Media::Kept(name.clone()), place: place.into(), words: words.into(), page });
        self.keep.push((name, bytes));
    }
}

/// Why a file could not be read, where people should be told more than "damaged".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    Password,
    Slow,
    Crashed,
    NoPdf,
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Trouble::Password => "It is protected with a password, so it is found by its name only.",
            Trouble::Slow => "It took too long to read, so it is found by its name only.",
            Trouble::Crashed => "It could not be read and may be damaged, so it is found by its name only.",
            Trouble::NoPdf => "PDF files cannot be read because Crowler's PDF part is missing. Install Crowler again to read them.",
        })
    }
}
impl std::error::Error for Trouble {}

/// Where the bytes of a file are.
pub(crate) enum Src<'a> {
    Path(PathBuf, u64),
    /// Of a file on the disk, but handed over: this process may not open it.
    Held(PathBuf, &'a [u8]),
    Bytes(&'a [u8]),
}

pub(crate) trait Stream: std::io::Read + Seek {}
impl<T: std::io::Read + Seek> Stream for T {}

impl<'a> Src<'a> {
    pub fn file(path: &Path) -> Res<Src<'static>> {
        let m = std::fs::metadata(path).context("The file is not there any more, or may not be opened.")?;
        Ok(Src::Path(path.into(), m.len()))
    }
    pub fn len(&self) -> u64 {
        match self { Src::Path(_, n) => *n, Src::Held(_, b) | Src::Bytes(b) => b.len() as u64 }
    }
    /// Where the file is, when it is one of its own.
    pub fn path(&self) -> Option<&Path> {
        match self { Src::Path(p, _) | Src::Held(p, _) => Some(p), Src::Bytes(_) => None }
    }
    pub fn open(&self) -> Res<BufReader<Box<dyn Stream + '_>>> {
        Ok(BufReader::with_capacity(32 << 10, match self {
            Src::Path(p, _) => Box::new(File::open(p)?),
            Src::Held(_, b) | Src::Bytes(b) => Box::new(Cursor::new(*b)),
        }))
    }
    pub fn head(&self, n: usize) -> Res<Vec<u8>> {
        let mut v = Vec::with_capacity(n.min(self.len() as usize));
        match self {
            Src::Path(p, _) => { File::open(p).context("The file may not be opened.")?.take(n as u64).read_to_end(&mut v)?; }
            Src::Held(_, b) | Src::Bytes(b) => v.extend_from_slice(&b[..n.min(b.len())]),
        }
        Ok(v)
    }
    /// All of it, up to `most` bytes.
    pub fn all(&self, most: u64) -> Res<Cow<'_, [u8]>> {
        Ok(match self {
            Src::Held(_, b) | Src::Bytes(b) => Cow::Borrowed(&b[..b.len().min(most as usize)]),
            Src::Path(p, n) => {
                let mut v = Vec::with_capacity((*n).min(most) as usize);
                File::open(p)?.take(most).read_to_end(&mut v)?;
                Cow::Owned(v)
            }
        })
    }
    /// The beginning and the end of a text too long to keep whole: the end of a log is what people look for.
    pub fn ends(&self, most: usize) -> Res<(Vec<u8>, Vec<u8>)> {
        if self.len() <= most as u64 {
            return Ok((self.all(most as u64)?.into_owned(), vec![]));
        }
        let (a, b) = (most / 3 * 2, most / 3);
        let mut tail = Vec::with_capacity(b);
        let mut f = self.open()?;
        // an even place, for text of two bytes a letter
        f.seek(SeekFrom::Start((self.len() - b as u64) & !1))?;
        f.take(b as u64 + 1).read_to_end(&mut tail)?;
        Ok((self.head(a & !1)?, tail))
    }
}

/// What a parser is given beside the bytes.
pub(crate) struct Ctx<'a> {
    pub name: &'a str,
    pub ix: &'a Indexing,
    pub tools: &'a Tools,
    pub until: Instant,
    /// How many files this one is inside of.
    pub depth: u32,
}

impl Ctx<'_> {
    pub fn late(&self) -> bool {
        Instant::now() > self.until
    }
    pub fn text(&self) -> crate::text::Sections {
        crate::text::Sections::new(self.tools.limits.text, self.until)
    }
    /// How many pictures of a document are kept.
    pub fn pictures(&self) -> usize {
        if self.ix.pages_as_pictures == "none" { 0 } else { self.ix.page_pictures as usize }
    }
}

/// Reads one file. An error means it could not be opened at all; a file that is damaged or locked comes back
/// with what could be read and a `warning`.
pub fn read_file(path: &Path, tools: &Tools, ix: &Indexing) -> Res<Read> {
    read_going(path, tools, ix, &Going::default())
}

/// The beginning of a file that is only to be compared with others: the first pages say what it is about, and somebody
/// waits.
pub fn read_beginning(path: &Path, tools: &Tools, ix: &Indexing) -> Res<Read> {
    let few = Limits { seconds: 20, text: 200_000, pages: 40, scans: SOON as u32, ..tools.limits.clone() };
    let ix = Indexing { speed: "fast".into(), page_pictures: ix.page_pictures.min(3), ..ix.clone() };
    read_file(path, &tools.clone().limited(few), &ix)
}

pub(crate) fn read_going(path: &Path, tools: &Tools, ix: &Indexing, going: &Going) -> Res<Read> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if path.is_dir() {
        return bundle(path, &name, tools, ix);
    }
    let src = Src::file(path)?;
    // the names of kept pictures are the same each time the file is read, and no other file has them
    let own = format!("file-{:016x}-", crowler_core::hash64(&[&path.to_string_lossy()]));
    let so_far = |r: Read| if let Some(tell) = going.so_far { tell(called(r, &own)) };
    read_src(&src, &name, "", tools, ix, 0, &Going { so_far: going.so_far.is_some().then_some(&so_far), ..*going }).map(|r| called(r, &own))
}

/// With `own` before the names of its kept pictures.
fn called(mut r: Read, own: &str) -> Read {
    for (name, _) in &mut r.keep {
        name.insert_str(0, own);
    }
    for p in &mut r.parts {
        if let Part::Picture { media: Media::Kept(name), .. } = p {
            name.insert_str(0, own);
        }
    }
    r
}

/// The same from memory, for attachments and downloads: `name` as it was given, `mime` when there is one.
pub fn read_bytes(bytes: &[u8], name: &str, mime: &str, tools: &Tools, ix: &Indexing) -> Res<Read> {
    let own = format!("part-{:016x}-", crowler_core::hash64(&[name, &bytes.len().to_string(), &format!("{:?}", &bytes[..bytes.len().min(4096)])]));
    read_src(&Src::Bytes(bytes), name, mime, tools, ix, 0, &Going::default()).map(|r| called(r, &own))
}

/// A folder that people see as one document (older Pages and Keynote files, RTF with pictures).
fn bundle(path: &Path, name: &str, tools: &Tools, ix: &Indexing) -> Res<Read> {
    let t = kinds::by_name(name).unwrap_or(kinds::UNKNOWN);
    for inner in ["QuickLook/Preview.pdf", "preview.jpg", "QuickLook/Thumbnail.jpg", "TXT.rtf"] {
        let p = path.join(inner);
        if p.is_file() {
            let mut r = read_file(&p, tools, ix)?;
            (r.kind, r.mime) = (Some(t.kind), t.mime.into());
            return Ok(r);
        }
    }
    Ok(Read { kind: Some(t.kind), mime: t.mime.into(), ..Default::default() })
}

pub(crate) fn read_src(src: &Src, name: &str, mime: &str, tools: &Tools, ix: &Indexing, depth: u32, going: &Going) -> Res<Read> {
    let head = src.head(8192)?;
    let t = kinds::settle(name, mime, &head);
    let cx = Ctx { name, ix, tools, until: Instant::now() + tools.patience(), depth };
    let mut r = if t.form.apart() && tools.helper.is_some() {
        let mut r = tools.pool.read(src, name, mime, tools, ix, depth);
        if r.kind.is_none() {
            (r.kind, r.mime) = (Some(t.kind), t.mime.into());
        }
        r
    } else {
        inside(src, t, &head, &cx)
    };
    r.title = real_title(&r.title, name);
    if depth == 0 {
        if t.form == Form::Video {
            crate::video::moments(src, &mut r, &cx, going);
        }
        if going.later && ix.read_pictures && r.scans.iter().filter(|s| s.1.is_empty()).count() > SOON {
            r.scans.clear();
            r.more = Some(0);
        } else {
            words_of_pictures(src, &mut r, &cx, going);
        }
        keep_small(&mut r, &ix.speed, tools);
        keep_pages(src, &mut r, &cx);
    }
    Ok(r)
}

/// Reads in this process, whatever happens.
pub(crate) fn inside(src: &Src, mut t: kinds::Type, head: &[u8], cx: &Ctx) -> Read {
    let mut r = Read { kind: Some(t.kind), mime: t.mime.into(), ..Default::default() };
    if src.len() == 0 {
        return r;
    }
    // what a ZIP or an old Office file holds may differ from its name
    if matches!(t.form, Form::Zip) && kinds::by_name(cx.name).is_none_or(|n| n.form != Form::Zip)
        && let Some(e) = crate::office::what_is(src, cx)
        && let Some(n) = kinds::by_name(e)
    {
        t = n;
        (r.kind, r.mime) = (Some(t.kind), t.mime.into());
    }
    let done = catch_unwind(AssertUnwindSafe(|| dispatch(src, t.form, head, cx, &mut r)));
    let trouble = match done {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e.downcast_ref::<Trouble>().copied()),
        Err(_) => Some(Some(Trouble::Crashed)),
    };
    if let Some(why) = trouble {
        r.warning = Some(match why {
            Some(t) if t != Trouble::Crashed => t.to_string(),
            _ if r.parts.iter().any(|p| matches!(p, Part::Text { text, .. } if !text.trim().is_empty())) => "Only a part of it could be read. It may be damaged.".into(),
            _ => Trouble::Crashed.to_string(),
        });
    }
    r
}

fn dispatch(src: &Src, form: Form, head: &[u8], cx: &Ctx, r: &mut Read) -> Res {
    match form {
        Form::Text(lang) => crate::text::plain(src, lang, cx, r),
        Form::Markdown => crate::text::markdown(src, cx, r),
        Form::Csv => crate::sheet::csv(src, cx, r),
        Form::Subtitles => crate::text::subtitles(src, cx, r),
        Form::Notebook => crate::text::notebook(src, cx, r),
        Form::Html => crate::html::file(src, cx, r),
        Form::Svg => crate::html::svg(src, cx, r),
        Form::Calendar => crate::cards::calendar(src, cx, r),
        Form::Contacts => crate::cards::contacts(src, cx, r),
        Form::Rtf => crate::old::rtf(src, cx, r),
        Form::Pdf => crate::pdf::read(src, cx, r),
        Form::Djvu => crate::djvu::read(src, cx, r),
        Form::Docx => crate::office::docx(src, cx, r),
        Form::Pptx => crate::office::pptx(src, cx, r),
        Form::Odt | Form::Odp => crate::office::open(src, cx, r),
        Form::Epub => crate::office::epub(src, cx, r),
        Form::Iwork => crate::office::iwork(src, cx, r),
        Form::Xlsx | Form::Xlsb | Form::Xls | Form::Ods => crate::sheet::book(src, form, cx, r),
        Form::Doc | Form::Ppt | Form::OutlookMail => crate::old::compound(src, form, head, cx, r),
        Form::Mail => crate::mail::one(src, cx, r),
        Form::Mailbox => crate::mail::many(src, cx, r),
        Form::Zip => crate::archive::zip(src, cx, r),
        Form::Tar => crate::archive::tar(src, false, cx, r),
        Form::TarGz => crate::archive::tar(src, true, cx, r),
        Form::Sound | Form::Video => crate::media::tags(src, form, cx, r),
        Form::Picture => picture::read(src, cx, r),
        Form::Name => Ok(()),
    }
}

/// How much of a page's words go along with its picture.
const BESIDE: usize = 400;

pub(crate) fn shortened(s: &str, most: usize) -> String {
    let mut out = String::with_capacity(most.min(s.len()));
    for w in s.split_whitespace() {
        if out.len() + w.len() + 1 > most {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Does this with each of them, so many at the same time, and gives what comes of it in their order.
pub(crate) fn side_by_side<T: Sync, R: Send>(all: &[T], at_once: u32, what: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if at_once < 2 || all.len() < 2 {
        return all.iter().map(what).collect();
    }
    let next = AtomicUsize::new(0);
    let one = || {
        let mut done = vec![];
        while let Some((i, x)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| Some((i, all.get(i)?))) {
            done.push((i, what(x)));
        }
        done
    };
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let some: Vec<_> = (1..all.len().min(at_once as usize)).map(|_| s.spawn(one)).collect();
        let mut done = one();
        some.into_iter().for_each(|t| done.extend(t.join().unwrap_or_default()));
        done
    });
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

/// What a picture says. A sheet of paper has columns and tables, a photo only a few words here and there.
pub(crate) fn text_of(s: Seen, sheet: bool, most: usize) -> String {
    if sheet { layout::text_of(layout::from_picture(1, &s.lines, s.size), most) } else { picture::as_text(&picture::in_order(s.lines)) }
}

/// Reads the words in pictures: scanned pages, photos of documents, screenshots, slides that are one picture.
fn words_of_pictures(src: &Src, r: &mut Read, cx: &Ctx, going: &Going) {
    let at_once = cx.tools.pictures_at_once(&cx.ix.speed);
    // each picture has its own time: a long scan is worth the wait, one page that hangs is not
    let seen = |src: &Src, of: Of, parts: &[[f32; 4]]| -> Option<Vec<Seen>> {
        if (going.stop)() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| picture::said_in(src, of, parts, &cx.ix.speed, cx.tools))).ok()?.ok()
    };
    if r.kind == Some(Kind::Image) {
        if !matches!(r.parts.first(), Some(Part::Picture { .. })) {
            r.unread = r.warning.is_some();
            return;
        }
        let read = if cx.ix.read_pictures { seen(src, Of::Picture, &[]).and_then(|mut s| s.pop()) } else { None };
        r.unread = cx.ix.read_pictures && read.as_ref().is_none_or(|s| s.failed);
        // one whose words cannot be read is still looked at
        let read = read.or_else(|| picture::open(src, picture::FINE, &cx.ix.speed, cx.tools).ok().map(|i| Seen { page: picture::looks_like_page(&i), ..Default::default() }));
        let Some(read) = read else {
            // it has a size and a date, but no program here can show it
            r.parts.clear();
            r.keep.clear();
            r.warning.get_or_insert_with(|| "This picture could not be opened. It may be damaged, so it is found by its name only.".into());
            return;
        };
        let sheet = read.page;
        if !sheet || r.scans.is_empty() || !cx.ix.read_pictures {
            let text = text_of(read, sheet, cx.tools.limits.text);
            if let Some(Part::Picture { words, page, .. }) = r.parts.first_mut() {
                *words = beside(&text);
                *page = sheet;
            }
            // a few letters on a sign belong to the picture; more is worth finding by itself
            if text.len() >= 40 {
                r.parts.push(Part::at(text, "in the picture"));
            }
            return;
        }
        // a letter from a scanner, in one file with all its pages
        r.kind = Some(Kind::Document);
        r.parts.remove(0);
        r.keep.clear();
        r.note("pages", r.scans.len());
        crate::pages::hand_in(src, vec![], r.scans.iter().map(|s| s.0).take(cx.pictures()).collect(), cx, r);
    }
    if !cx.ix.read_pictures {
        r.scans.clear();
        return;
    }
    // pictures of slides and the previews of Pages files say what no text in the file does
    let of_part = |r: &Read, name: &str| r.parts.iter().position(|p| matches!(p, Part::Picture { media: Media::Kept(n), .. } if n == name));
    let kept: Vec<(&str, &[u8])> = r.keep.iter().filter(|k| of_part(r, &k.0).is_some()).map(|k| (&*k.0, &*k.1)).collect();
    let texts = side_by_side(&kept, at_once, |k| seen(&Src::Bytes(k.1), Of::Picture, &[]).and_then(|mut s| s.pop()).map(|s| (k.0.to_string(), text_of(s, true, cx.tools.limits.text))));
    for (name, text) in texts.into_iter().flatten() {
        let Some(at) = of_part(r, &name) else { continue };
        if let Part::Picture { words, place, .. } = &mut r.parts[at] {
            if words.is_empty() {
                *words = beside(&text);
            }
            if text.len() >= 40 {
                let p = Part::at(text, place.clone());
                r.parts.insert(at + 1, p);
            }
        }
    }
    // pages that have nothing but their picture come first
    let mut scans = std::mem::take(&mut r.scans);
    scans.sort_by_key(|s| !s.1.is_empty());
    scans.truncate(cx.tools.limits.scans as usize);
    let (mut pages, mut others, mut letters) = (vec![], vec![], 0);
    let (mut done, mut next) = (0, SO_FAR);
    while done < scans.len() && letters < cx.tools.limits.text && !(going.stop)() {
        let some = &scans[done..scans.len().min(next)];
        for (one, (n, parts)) in side_by_side(some, at_once, |(n, parts)| seen(src, Of::Page(*n), parts)).into_iter().zip(some) {
            for s in one.unwrap_or_default() {
                if parts.is_empty() {
                    let page = layout::from_picture(*n, &s.lines, s.size);
                    letters += page.letters();
                    pages.push(page);
                    continue;
                }
                // a chart or a table that is a picture, on a page with text
                let text = text_of(s, true, cx.tools.limits.text);
                if text.chars().filter(|c| c.is_alphanumeric()).count() >= 12 {
                    // large letters in a chart are no headings of the document
                    others.push((*n, text.lines().map(|l| md::heading_of(l).map_or(l, |h| h.1)).collect::<Vec<_>>().join("\n")));
                }
            }
        }
        (done, next) = (done + some.len(), next * 4);
        if let Some(tell) = going.so_far.filter(|_| done < scans.len()) {
            let mut early = r.clone();
            early.more = Some(done as u32);
            put_in(&mut early, pages.clone(), others.clone(), cx);
            tell(early);
        }
    }
    put_in(r, pages, others, cx);
}

/// The words that go along with a picture.
fn beside(text: &str) -> String {
    shortened(&md::plain(text), BESIDE)
}

/// Puts what was read from the pictures of pages where it belongs: whole pages, and what is said in parts of others.
fn put_in(r: &mut Read, pages: Vec<layout::Laid>, others: Vec<(u32, String)>, cx: &Ctx) {
    for (n, text) in others {
        let at = r.parts.iter().position(|p| page_of(p) > n).unwrap_or(r.parts.len());
        r.parts.insert(at, Part::at(text, format!("page {n}")));
    }
    for p in layout::written(pages, cx.tools.limits.text) {
        let Part::Text { text, place } = &p else { continue };
        let here = r.parts.iter().position(|p| matches!(p, Part::Picture { place: at, .. } if at == place));
        if let Some(Part::Picture { words, .. }) = here.map(|i| &mut r.parts[i]) {
            *words = beside(text);
        }
        // in the order of the pages
        let n = page_of(&p);
        let at = here.unwrap_or_else(|| r.parts.iter().position(|p| page_of(p) > n).unwrap_or(r.parts.len()));
        r.parts.insert(at, p);
    }
}

/// Once their words are read, the pictures found inside become small files. One that does not open is left out.
fn keep_small(r: &mut Read, pace: &str, tools: &Tools) {
    let pages: Vec<String> = r.parts.iter().filter_map(|p| if let Part::Picture { media: Media::Kept(n), page: true, .. } = p { Some(n.clone()) } else { None }).collect();
    r.keep.retain_mut(|(name, b)| {
        let small = catch_unwind(AssertUnwindSafe(|| picture::as_kept(b, pages.contains(name), pace, tools)));
        let Ok(Ok(small)) = small else { return false };
        *b = small;
        true
    });
    let keep = &r.keep;
    r.parts.retain(|p| !matches!(p, Part::Picture { media: Media::Kept(n), .. } if !keep.iter().any(|k| k.0 == *n)));
}

/// A PDF without a file has no page to come back to: its pages are kept as pictures.
fn keep_pages(src: &Src, r: &mut Read, cx: &Ctx) {
    if src.path().is_some() {
        return;
    }
    for p in &mut r.parts {
        if let Part::Picture { media, .. } = p
            && let Media::PdfPage(_, n) = *media
            && let Ok(b) = picture::page_to_keep(src, n, &cx.ix.speed, cx.tools)
        {
            let name = format!("{}.webp", r.keep.len());
            *media = Media::Kept(name.clone());
            r.keep.push((name, b));
        }
    }
    r.parts.retain(|p| !matches!(p, Part::Picture { media: Media::PdfPage(..), .. }));
}

fn page_of(p: &Part) -> u32 {
    let (Part::Text { place, .. } | Part::Picture { place, .. }) = p;
    place.strip_prefix("page ").and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Titles that programs fill in by themselves say nothing.
pub(crate) fn real_title(title: &str, file: &str) -> String {
    let t = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let low = t.to_lowercase();
    let stem = |s: &str| s.rsplit_once('.').map_or(s, |(a, e)| if e.len() <= 5 && !e.contains(' ') { a } else { s }).to_lowercase();
    const EMPTY: &[&str] = &["untitled", "document", "doc", "presentation", "powerpoint presentation", "powerpoint-präsentation", "présentation powerpoint", "presentación de powerpoint", "slide 1", "title", "titel", "titre", "blank", "template", "none", "null", "unknown", "test", "layout 1", "scan", "scanned document", "workbook", "book1", "sheet1", "print", "about:blank", "home", "index"];
    let made_up = low.chars().count() < 3
        || EMPTY.contains(&low.trim_end_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '-'))
        || EMPTY.contains(&low.as_str())
        || ["microsoft word -", "microsoft powerpoint -", "microsoft excel -", "untitled", "file://", "http://", "https://", "unbenannt", "sans titre", "\\\\"].iter().any(|p| low.starts_with(p))
        || [".doc", ".docx", ".rtf", ".odt", ".pdf", ".indd", ".qxd", ".qxp", ".dvi", ".tex", ".ppt", ".pptx", ".xls", ".xlsx", ".txt", ".ps", ".fm", ".pages", ".cdr", ".ai", ".tif", ".jpg", ".tmp"].iter().any(|e| low.ends_with(e))
        || !low.chars().any(char::is_alphabetic)
        || low.contains('\u{fffd}')
        || (!low.contains(' ') && low.len() > 24 && low.chars().filter(char::is_ascii_digit).count() * 3 > low.len());
    if made_up || stem(&t) == stem(file) { String::new() } else { t.chars().take(300).collect() }
}

/// For parsers: an error when a file is locked.
pub(crate) fn locked<T>() -> Res<T> {
    bail!(Trouble::Password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_done_side_by_side_comes_back_in_order() {
        let all: Vec<u64> = (0..40).collect();
        let slow = |n: &u64| { std::thread::sleep(std::time::Duration::from_millis(n * 7 % 5)); n * 2 };
        for at_once in [0, 1, 3, 100] {
            assert_eq!(side_by_side(&all, at_once, slow), all.iter().map(|n| n * 2).collect::<Vec<_>>());
        }
        assert!(side_by_side(&all[..0], 4, slow).is_empty());
    }

    #[test]
    fn titles_programs_make_up_are_left_out() {
        for t in ["Microsoft Word - untitled", "Untitled", "Document1", "report-final.docx", "", "12", "PowerPoint Presentation", "2024-03-01", "My file", "http://x.example/a"] {
            assert_eq!(real_title(t, "My file.pdf"), "", "{t}");
        }
        assert_eq!(real_title("  The Art\nof  Tiles ", "scan0001.pdf"), "The Art of Tiles");
        assert_eq!(real_title("Ο χάρτης", "x.pdf"), "Ο χάρτης");
    }
}
