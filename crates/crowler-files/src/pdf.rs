//! PDFs through pdfium: text by page, which pages are worth looking at, and pages as pictures.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

use anyhow::{Context, bail};
use crowler_core::{Media, Part};
use image::RgbImage;
use parking_lot::Mutex;
use pdfium_render::prelude::{Pdfium, PdfiumLibraryBindings, PdfiumLibraryBindingsAccessor};

use crate::Res;
use crate::cards::when;
use crate::figures::{Figures, Piece, What, without_repeated};
use crate::layout::{Area, Laid, Letter, Lines, Sheet, blocks, is_hyphen, is_right_to_left, levelled, straighten, written};
use crate::marks::{Letters, Wanted};
use crate::read::{Ctx, Read, Src, Trouble, locked, shortened};
use crate::signs::{accented, drawn_as_one, guessed, meant};
use crate::tools::Tools;

type Lib = &'static dyn PdfiumLibraryBindings;

/// pdfium does one thing at a time. (Documents are read side by side by helpers, each with a pdfium of its own.)
static ONE: Mutex<()> = Mutex::new(());

fn lib(tools: &Tools) -> Res<Lib> {
    static LIB: OnceLock<Pdfium> = OnceLock::new();
    static LOADING: Mutex<()> = Mutex::new(());
    let _one = LOADING.lock();
    if LIB.get().is_none() {
        let path = tools.pdfium.as_ref().filter(|p| p.is_file()).context(Trouble::NoPdf)?;
        let Ok(b) = Pdfium::bind_to_library(path) else { bail!(Trouble::NoPdf) };
        let _ = LIB.set(Pdfium::new(b));
    }
    Ok(LIB.get().context(Trouble::NoPdf)?.bindings())
}

// pdfium's own numbers
const TEXT: i32 = 1;
const PATH: i32 = 2;
const IMAGE: i32 = 3;
const SHADING: i32 = 4;
const FORM: i32 = 5;
const CURVE: i32 = 1;
const MOVE: i32 = 2;
const NEEDS_PASSWORD: u64 = 4;
const LINK: i32 = 2;
const WIDGET: i32 = 20;
const RGBX: i32 = 3;
const WITH_NOTES: i32 = 1;
const RED_FIRST: i32 = 0x10;

/// Ends what pdfium began, however the reading ends.
struct End<F: FnMut()>(F);
impl<F: FnMut()> Drop for End<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

macro_rules! document {
    ($l:expr, $src:expr, $doc:ident, $guard:ident, $bytes:ident) => {
        // a document in memory has to stay there while it is read
        let $bytes = match $src {
            Src::Path(p, _) if p.to_str().is_some() => None,
            s => Some(s.all(1 << 30)?),
        };
        let $doc = match ($src, &$bytes) {
            (Src::Path(p, _), None) => unsafe { $l.FPDF_LoadDocument(p.to_str().unwrap_or(""), None) },
            (_, b) => unsafe { $l.FPDF_LoadMemDocument64(b.as_deref().unwrap_or(&[]), None) },
        };
        if $doc.is_null() {
            if unsafe { $l.FPDF_GetLastError() } as u64 == NEEDS_PASSWORD {
                return locked();
            }
            bail!("not a PDF");
        }
        let $guard = End(|| unsafe { $l.FPDF_CloseDocument($doc) });
    };
}

/// One page of it, and its size as it is shown.
macro_rules! page {
    ($l:expr, $doc:expr, $n:expr, $page:ident, $guard:ident, $w:ident, $h:ident) => {
        if $n == 0 || $n > unsafe { $l.FPDF_GetPageCount($doc) }.max(0) as u32 {
            bail!("no such page");
        }
        let $page = unsafe { $l.FPDF_LoadPage($doc, $n as i32 - 1) };
        if $page.is_null() {
            bail!("the page cannot be opened");
        }
        let $guard = End(|| unsafe { $l.FPDF_ClosePage($page) });
        let ($w, $h) = unsafe { ($l.FPDF_GetPageWidthF($page), $l.FPDF_GetPageHeightF($page)) };
        if !($w > 0.5 && $h > 0.5 && $w.is_finite() && $h.is_finite()) {
            bail!("the page has no size");
        }
    };
}

pub(crate) fn read(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let l = lib(cx.tools)?;
    let _one = ONE.lock();
    document!(l, src, doc, _doc, _bytes);
    let fact = |tag: &str| -> String {
        let n = unsafe { l.FPDF_GetMetaText(doc, tag, std::ptr::null_mut(), 0) } as usize;
        if !(3..1 << 20).contains(&n) {
            return String::new();
        }
        let mut b = vec![0u8; n];
        unsafe { l.FPDF_GetMetaText(doc, tag, b.as_mut_ptr() as *mut c_void, n as _) };
        crate::old::utf16(&b).trim_end_matches('\0').trim().to_string()
    };
    r.title = fact("Title");
    r.author = fact("Author");
    r.created = when(&fact("CreationDate"));
    r.note("subject", fact("Subject"));
    r.note("keywords", fact("Keywords"));
    let pages = unsafe { l.FPDF_GetPageCount(doc) }.max(0) as u32;
    r.note("pages", pages);
    if pages == 0 {
        bail!("no pages in it");
    }
    let path = src.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let want = cx.ix.pages_as_pictures.as_str();
    let mut laid: Vec<Laid> = vec![];
    let mut figures: Vec<Figures> = vec![];
    let (mut bad, mut letters_left) = (0, cx.tools.limits.text);
    for n in 1..=pages.min(cx.tools.limits.pages) {
        if letters_left == 0 || cx.late() {
            break;
        }
        let page = unsafe { l.FPDF_LoadPage(doc, n as i32 - 1) };
        if page.is_null() {
            bad += 1;
            continue;
        }
        let _page = End(|| unsafe { l.FPDF_ClosePage(page) });
        let size = unsafe { (l.FPDF_GetPageWidthF(page), l.FPDF_GetPageHeightF(page)) };
        let (mut sheet, on) = laid_out(l, page as _, size);
        sheet.page = n;
        sheet.notes = notes(l, page as _);
        letters_left = letters_left.saturating_sub(sheet.letters());
        laid.push(sheet);
        figures.push(on);
    }
    without_repeated(&mut figures);
    let mut looks = vec![];
    for (p, f) in laid.iter().zip(&figures) {
        let letters = p.letters();
        if letters < FEW && f.shows() {
            r.scans.push((p.page, vec![]));
        } else if let parts @ [_, ..] = &f.to_read()[..] {
            r.scans.push((p.page, parts.to_vec()));
        }
        let look = match want {
            "none" => false,
            "all" => f.shows() || letters > 0,
            _ => f.worth_a_look(letters),
        };
        if look {
            // where there are too many, those with the largest figures
            looks.push((-(f.share() * 10.0).round() as i32, p.page));
        }
    }
    looks.sort_unstable();
    looks.truncate(cx.ix.page_pictures as usize);
    let mut looks: Vec<u32> = looks.into_iter().map(|l| l.1).collect();
    looks.sort_unstable();
    let mut looks = looks.into_iter().peekable();
    let picture = |n: u32, words: &str| Part::Picture { media: Media::PdfPage(path.clone(), n), place: format!("page {n}"), words: shortened(words, 400), page: true };
    for p in written(laid, cx.tools.limits.text) {
        let (n, words) = match &p {
            Part::Text { place, text, .. } => (place.strip_prefix("page ").and_then(|n| n.parse().ok()).unwrap_or(0), text.clone()),
            _ => (0, String::new()),
        };
        while let Some(before) = looks.next_if(|l| *l < n) {
            r.parts.push(picture(before, ""));
        }
        r.parts.push(p);
        if looks.next_if(|l| *l == n).is_some() {
            r.parts.push(picture(n, &words));
        }
    }
    r.parts.extend(looks.map(|n| picture(n, "")));
    if bad == pages {
        bail!("no page could be opened");
    }
    if bad > 0 {
        r.warning = Some(format!("{bad} of its {pages} pages could not be read. It may be damaged."));
    }
    Ok(())
}

/// Fewer letters than this on a page are a page number or a stamp, not its text.
const FEW: usize = 40;

/// From a place in the file to where it is seen on the page: from its top left corner, in points.
struct Seen {
    at: (f32, f32),
    x: (f32, f32),
    y: (f32, f32),
}

impl Seen {
    /// The page is turned and cut by pdfium itself, onto a sheet so large that its whole numbers are fine enough.
    fn on(l: Lib, page: *mut c_void, (w, h): (f32, f32)) -> Option<Seen> {
        let scale = 4e6 / w.max(h);
        let (sw, sh) = (((w * scale) as i32).max(1), ((h * scale) as i32).max(1));
        let at = |x: f64, y: f64| {
            let (mut a, mut b) = (0, 0);
            let ok = unsafe { l.FPDF_PageToDevice(page as _, 0, 0, sw, sh, 0, x, y, &mut a, &mut b) } != 0;
            ok.then_some((a as f32 / scale, b as f32 / scale))
        };
        let (o, x, y) = (at(0.0, 0.0)?, at(1000.0, 0.0)?, at(0.0, 1000.0)?);
        let step = |p: (f32, f32)| ((p.0 - o.0) / 1000.0, (p.1 - o.1) / 1000.0);
        Some(Seen { at: o, x: step(x), y: step(y) })
    }
    fn way(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x.0 * x + self.y.0 * y, self.x.1 * x + self.y.1 * y)
    }
    fn point(&self, x: f32, y: f32) -> (f32, f32) {
        let (a, b) = self.way(x, y);
        (self.at.0 + a, self.at.1 + b)
    }
    /// What is drawn in a form of its own on the page.
    fn within(&self, m: &Matrix) -> Seen {
        Seen { at: self.point(m.e, m.f), x: self.way(m.a, m.b), y: self.way(m.c, m.d) }
    }
}

struct Matrix {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

fn matrix_of(l: Lib, object: *mut c_void) -> Option<Matrix> {
    // SAFETY: six numbers, for which nothing but zeros is a value too
    let mut m = unsafe { std::mem::zeroed() };
    (unsafe { l.FPDFPageObj_GetMatrix(object as _, &mut m) } != 0).then_some(Matrix { a: m.a, b: m.b, c: m.c, d: m.d, e: m.e, f: m.f })
}

fn between(a: (f32, f32), b: (f32, f32)) -> Area {
    Area { x0: a.0.min(b.0), y0: a.1.min(b.1), x1: a.0.max(b.0), y1: a.1.max(b.1) }
}

/// Thin enough for a drawn line. Some programs draw them in short pieces.
fn thin(a: &Area) -> bool {
    let (w, h) = (a.x1 - a.x0, a.y1 - a.y0);
    w.min(h) < 2.5 && w.max(h) > 3.0
}

/// `page` is pdfium's own; its type has no name outside the library that binds it.
fn objects(l: Lib, page: *mut c_void) -> impl Iterator<Item = *mut c_void> {
    let n = unsafe { l.FPDFPage_CountObjects(page as _) }.clamp(0, 20_000);
    (0..n).map(move |i| unsafe { l.FPDFPage_GetObject(page as _, i) } as *mut c_void).filter(|o| !o.is_null())
}

/// What is on a page beside text, where it is seen.
#[derive(Default)]
struct Drawn {
    /// Level and upright lines: those of tables, and those between columns.
    rules: Vec<Area>,
    pieces: Vec<Piece>,
}

impl Drawn {
    fn on(l: Lib, page: *mut c_void, seen: &Seen, size: (f32, f32)) -> Drawn {
        let mut d = Drawn::default();
        objects(l, page).for_each(|o| d.add(l, o, seen, size, 0));
        d
    }

    fn add(&mut self, l: Lib, object: *mut c_void, seen: &Seen, size: (f32, f32), deep: u8) {
        if self.rules.len().max(self.pieces.len()) > 20_000 {
            return;
        }
        match unsafe { l.FPDFPageObj_GetType(object as _) } {
            FORM if deep < 4 => {
                let within = matrix_of(l, object).map(|m| seen.within(&m));
                for i in 0..unsafe { l.FPDFFormObj_CountObjects(object as _) }.clamp(0, 20_000) {
                    let o = unsafe { l.FPDFFormObj_GetObject(object as _, i as _) };
                    if !o.is_null() {
                        self.add(l, o as _, within.as_ref().unwrap_or(seen), size, deep + 1);
                    }
                }
            }
            IMAGE => {
                let (mut across, mut down) = (0, 0);
                let bytes = unsafe {
                    l.FPDFImageObj_GetImagePixelSize(object as _, &mut across, &mut down);
                    l.FPDFImageObj_GetImageDataRaw(object as _, std::ptr::null_mut(), 0)
                };
                self.piece(bounds(l, object, seen), What::Picture(((across as u64) << 44) ^ ((down as u64) << 24) ^ bytes as u64), size);
            }
            SHADING => self.piece(bounds(l, object, seen), What::Drawn(10), size),
            PATH => self.path(l, object, seen, size),
            _ => {}
        }
    }

    fn piece(&mut self, a: Option<Area>, what: What, (w, h): (f32, f32)) {
        let Some(a) = a else { return };
        let area = Area { x0: a.x0.max(0.0), y0: a.y0.max(0.0), x1: a.x1.min(w), y1: a.y1.min(h) };
        let (wide, high) = (area.x1 - area.x0, area.y1 - area.y0);
        // the colour of a whole page is not a drawing
        if wide > 0.0 && high > 0.0 && (matches!(what, What::Picture(_)) || wide * high < 0.9 * w * h) {
            self.pieces.push(Piece { area, what });
        }
    }

    fn path(&mut self, l: Lib, object: *mut c_void, seen: &Seen, size: (f32, f32)) {
        let (mut fill, mut stroke) = (0, 0);
        if unsafe { l.FPDFPath_GetDrawMode(object as _, &mut fill, &mut stroke) } == 0 || (fill == 0 && stroke == 0) {
            return;
        }
        let steps = unsafe { l.FPDFPath_CountSegments(object as _) };
        if steps > 4000 {
            return self.piece(bounds(l, object, seen), What::Drawn(steps as u32), size);
        }
        let own = matrix_of(l, object).map(|m| seen.within(&m));
        let own = own.as_ref().unwrap_or(seen);
        let coloured = fill != 0 && !is_white(l, object);
        // what is neither a line nor a box, all together
        let (mut other, mut n): (Option<Area>, u32) = (None, 0);
        let mut close = |shape: &mut Vec<(f32, f32)>, straight: bool| {
            if let (Some(first), true) = (shape.first().copied(), shape.len() > 1) {
                let all = shape.iter().fold(between(first, first), |a, p| a.with(between(*p, *p)));
                let edges = || shape.windows(2).map(|p| between(p[0], p[1]));
                let level = straight && edges().all(|e| e.x1 - e.x0 < 0.5 || e.y1 - e.y0 < 0.5);
                if thin(&all) {
                    self.rules.push(all);
                } else if stroke != 0 && straight {
                    self.rules.extend(edges().filter(thin));
                }
                // borders of tables may have slanted ends
                if !level && !thin(&all) {
                    (other, n) = (Some(other.map_or(all, |o| o.with(all))), n + shape.len() as u32);
                } else if level && coloured && (all.x1 - all.x0).min(all.y1 - all.y0) > 2.5 {
                    self.piece(Some(all), What::Filled, size);
                }
            }
            shape.clear();
        };
        let mut shape: Vec<(f32, f32)> = vec![];
        let mut straight = true;
        for i in 0..steps {
            let s = unsafe { l.FPDFPath_GetPathSegment(object as _, i) };
            let (mut x, mut y) = (0f32, 0f32);
            if s.is_null() || unsafe { l.FPDFPathSegment_GetPoint(s, &mut x, &mut y) } == 0 {
                continue;
            }
            let kind = unsafe { l.FPDFPathSegment_GetType(s) };
            if kind == MOVE {
                close(&mut shape, straight);
                straight = true;
            }
            straight &= kind != CURVE;
            shape.push(own.point(x, y));
            if let (true, Some(first)) = (unsafe { l.FPDFPathSegment_GetClose(s) } != 0, shape.first().copied()) {
                shape.push(first);
            }
        }
        close(&mut shape, straight);
        self.piece(other, What::Drawn(n), size);
    }

    /// `read`: the middle of each letter of the page, and its tables; nothing where its letters have no meaning.
    fn figures(self, l: Lib, page: *mut c_void, size: (f32, f32), read: Option<(&mut [(f32, f32)], &[Area])>) -> Figures {
        let unread = read.is_none() && objects(l, page).any(|o| matches!(unsafe { l.FPDFPageObj_GetType(o as _) }, TEXT | FORM));
        let (letters, tables) = read.unwrap_or((&mut [], &[]));
        Figures::new(self.pieces, letters, tables, size, unread)
    }
}

fn bounds(l: Lib, object: *mut c_void, seen: &Seen) -> Option<Area> {
    let (mut x0, mut y0, mut x1, mut y1) = (0f32, 0f32, 0f32, 0f32);
    let ok = unsafe { l.FPDFPageObj_GetBounds(object as _, &mut x0, &mut y0, &mut x1, &mut y1) } != 0 && (x0 + y0 + x1 + y1).is_finite();
    ok.then(|| between(seen.point(x0, y0), seen.point(x1, y1)))
}

fn is_white(l: Lib, object: *mut c_void) -> bool {
    let (mut r, mut g, mut b, mut a) = (0, 0, 0, 255);
    unsafe { l.FPDFPageObj_GetFillColor(object as _, &mut r, &mut g, &mut b, &mut a) != 0 && (a < 8 || r.min(g).min(b) > 250) }
}

/// Which way letters run: 0 from left to right, 1 upwards, 2 upside down, 3 downwards, 4 slanted.
fn way((x, y): (f32, f32)) -> u8 {
    match () {
        _ if y.abs() < 0.2 * x.abs() => 2 * (x < 0.0) as u8,
        _ if x.abs() < 0.2 * y.abs() => 1 + 2 * (y > 0.0) as u8,
        _ => 4,
    }
}

/// What a font is like. Many files do not say so but in its name.
#[derive(Clone, Copy, Default)]
struct Font {
    bold: bool,
    /// Its letters are signs: Greek ones, arrows.
    symbols: bool,
    /// It is not in the file, and others stand in for its letters.
    absent: bool,
}

fn font_of(l: Lib, object: *mut c_void, fonts: &mut HashMap<usize, Font>) -> (usize, Font) {
    let font = if object.is_null() { std::ptr::null_mut() } else { unsafe { l.FPDFTextObj_GetFont(object as _) } };
    if font.is_null() {
        return Default::default();
    }
    let of = *fonts.entry(font as usize).or_insert_with(|| {
        let mut b = vec![0u8; 256];
        let n = unsafe { l.FPDFFont_GetBaseFontName(font, b.as_mut_ptr() as _, b.len() as _) } as usize;
        b.truncate(n.clamp(1, 256) - 1);
        let name = String::from_utf8_lossy(&b).to_lowercase();
        let (weight, flags) = unsafe { (l.FPDFFont_GetWeight(font), l.FPDFFont_GetFlags(font)) };
        let bold = ["bold", "black", "heavy", "demi", "-medi", "cmbx", "sfbx", "bx10", "bx12"].iter().any(|n| name.contains(n)) || (600..=1000).contains(&weight) || (flags > 0 && flags & 1 << 18 != 0);
        Font { bold, symbols: name.contains("symbol"), absent: unsafe { l.FPDFFont_GetIsEmbedded(font) } == 0 }
    });
    (font as usize, of)
}

/// What pdfium says one after the other.
enum Step {
    /// A letter, and which way it runs.
    Letter(u8, Letter),
    Space,
    /// The end of a line, and whether its last word goes on in the next.
    End(bool),
}

/// Stand for letters without a name until the whole page tells what they are.
const NAMELESS: u32 = 0xf0000;

fn is_nameless(c: char) -> bool {
    (NAMELESS..NAMELESS + 0xfffe).contains(&(c as u32))
}

/// Puts names to letters without one, and accents to the letters they belong to.
fn named(steps: Vec<Step>) -> Vec<Step> {
    let has = |f: &dyn Fn(char) -> bool| steps.iter().any(|s| matches!(s, Step::Letter(_, l) if f(l.c)));
    let known = if has(&is_nameless) {
        let mut words = vec![String::new()];
        for s in &steps {
            match (s, words.last_mut()) {
                (Step::Letter(_, l), Some(w)) if l.c.is_alphabetic() || is_nameless(l.c) => w.push(l.c),
                _ => words.push(String::new()),
            }
        }
        words.retain(|w| w.contains(is_nameless));
        guessed(&words, is_nameless)
    } else {
        HashMap::new()
    };
    let mut out: Vec<Step> = Vec::with_capacity(steps.len());
    for s in steps {
        let Step::Letter(way, l) = s else {
            out.push(s);
            continue;
        };
        let last = out.iter().rposition(|s| matches!(s, Step::Letter(..))).filter(|i| out.len() - i < 3);
        let before = last.and_then(|i| if let Step::Letter(w, p) = &mut out[i] { Some((i, *w, *p)) } else { None }).filter(|(_, w, p)| *w == way && (p.base - l.base).abs() < 0.5 * l.size);
        // one that nobody can name still holds its place
        let one = if is_nameless(l.c) { Some(known.get(&l.c).copied().unwrap_or("\u{1}")) } else { drawn_as_one(before.map(|b| b.2.c), l.c) };
        if let Some(two) = one {
            let part = (l.x1 - l.x0) / two.len().max(1) as f32;
            out.extend(two.chars().enumerate().map(|(i, c)| Step::Letter(way, Letter { c, x0: l.x0 + part * i as f32, x1: l.x0 + part * (i + 1) as f32, ..l })));
            continue;
        }
        // an accent stands over its letter, whichever of the two comes first
        if let Some((i, _, p)) = before {
            let over = |a: &Letter, b: &Letter| a.x1.min(b.x1) - a.x0.max(b.x0) > 0.6 * (a.x1 - a.x0);
            let whole = if over(&l, &p) { accented(p.c, l.c).map(|c| Letter { c, ..p }) } else if over(&p, &l) { accented(l.c, p.c).map(|c| Letter { c, ..l }) } else { None };
            if let Some(w) = whole {
                out[i] = Step::Letter(way, w);
                continue;
            }
        }
        out.push(Step::Letter(way, l));
    }
    out
}

/// The text of a page in the order it is read, with its paragraphs, headings, lists and tables, and what is on it
/// beside text.
fn laid_out(l: Lib, page: *mut c_void, (w, h): (f32, f32)) -> (Laid, Figures) {
    let empty = Laid { high: h, ..Default::default() };
    let Some(seen) = Seen::on(l, page, (w, h)) else { return (empty, Figures::default()) };
    let on = Drawn::on(l, page, &seen, (w, h));
    let t = unsafe { l.FPDFText_LoadPage(page as _) };
    if t.is_null() {
        return (empty, on.figures(l, page, (w, h), None));
    }
    let _t = End(|| unsafe { l.FPDFText_ClosePage(t) });
    let mut steps = vec![];
    let mut ways = [0usize; 5];
    let mut plain = String::new();
    // the middle of each letter, as it is seen
    let mut mids: Vec<(f32, f32)> = vec![];
    let (mut fonts, mut nameless) = (HashMap::new(), vec![]);
    // letters of one piece of text have the same size and font
    let mut last = (std::ptr::null_mut(), 0, 10.0, (0, Font::default()));
    // letters of fonts that do not say how large they are, by font: which they are, and how high
    let mut sizeless: HashMap<usize, Vec<(usize, f32)>> = HashMap::new();
    let mut half = 0;
    for i in 0..unsafe { l.FPDFText_CountChars(t) }.clamp(0, 2_000_000) {
        let c = unsafe { l.FPDFText_GetUnicode(t, i) };
        // letters beyond the first 65,536 come in two halves
        if (0xd800..0xdc00).contains(&c) {
            half = c;
            continue;
        }
        let c = match c {
            0xdc00..0xe000 if half > 0 => 0x10000 + ((half - 0xd800) << 10) + (c - 0xdc00),
            c => c,
        };
        half = 0;
        let c = char::from_u32(c).unwrap_or('\u{fffd}');
        match c {
            // where a font does not name its letters these are not what they seem
            '\u{2}' | '\u{fffe}' => steps.push(Step::End(true)),
            '\0' | '\u{ad}' | '\u{200b}' | '\u{feff}' => {}
            '\r' | '\n' if unsafe { l.FPDFText_IsGenerated(t, i) } == 1 => steps.push(Step::End(false)),
            _ if c.is_whitespace() && !c.is_control() => steps.push(Step::Space),
            _ => {
                let (mut x0, mut x1, mut y0, mut y1, mut ox, mut oy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
                let known = unsafe { l.FPDFText_GetCharBox(t, i, &mut x0, &mut x1, &mut y0, &mut y1) != 0 && l.FPDFText_GetCharOrigin(t, i, &mut ox, &mut oy) != 0 };
                if c.is_control() && !(known && x1 - x0 > 0.5 && y1 - y0 > 0.5) {
                    // a line or a tab that the file has in its text
                    match c {
                        '\r' | '\n' => steps.push(Step::End(false)),
                        _ if c.is_whitespace() => steps.push(Step::Space),
                        _ => {}
                    }
                    continue;
                }
                if !known {
                    continue;
                }
                let object = unsafe { l.FPDFText_GetTextObject(t, i) } as *mut c_void;
                if object.is_null() || object != last.0 {
                    // SAFETY: six numbers, for which nothing but zeros is a value too
                    let mut m = unsafe { std::mem::zeroed() };
                    let size = unsafe { l.FPDFText_GetFontSize(t, i) } as f32;
                    let (along, up) = match unsafe { l.FPDFText_GetMatrix(t, i, &mut m) } {
                        0 => ((1.0, 0.0), 1.0),
                        _ => (seen.way(m.a, m.b), {
                            let u = seen.way(m.c, m.d);
                            u.0.hypot(u.1)
                        }),
                    };
                    last = (object, way(along), size.abs() * up, font_of(l, object, &mut fonts));
                }
                let (a, b) = (seen.point(x0 as f32, y0 as f32), seen.point(x1 as f32, y1 as f32));
                let area = between(a, b);
                // what is beside the page is not seen
                if area.x1 < 0.0 || area.y1 < 0.0 || area.x0 > w || area.y0 > h {
                    continue;
                }
                let (_, way, size, (font, of)) = last;
                let (a, b) = (levelled(way, (w, h), a), levelled(way, (w, h), b));
                let base = levelled(way, (w, h), seen.point(ox as f32, oy as f32)).1;
                if !(1.5..1000.0).contains(&size) {
                    sizeless.entry(font).or_default().push((steps.len(), area.y1 - area.y0));
                }
                ways[way as usize] += 1;
                mids.push(((area.x0 + area.x1) / 2.0, (area.y0 + area.y1) / 2.0));
                let c = if c.is_control() {
                    let k = nameless.iter().position(|n| *n == (font, c)).unwrap_or_else(|| {
                        nameless.push((font, c));
                        nameless.len() - 1
                    });
                    char::from_u32(NAMELESS + k as u32).unwrap_or(c)
                } else {
                    meant(c, of.symbols)
                };
                if plain.len() < 16_000 {
                    plain.push(c);
                }
                let (mut x0, mut x1) = (a.0.min(b.0), a.0.max(b.0));
                // SAFETY: four numbers, for which nothing but zeros is a value too
                let mut r = unsafe { std::mem::zeroed() };
                if of.absent && way < 4 && unsafe { l.FPDFText_GetLooseCharBox(t, i, &mut r) } != 0 {
                    // how wide the letters are that stand in for them depends on what was drawn before: what the file
                    // says of their width holds, less the little room that each has on both sides
                    let (a, b) = (levelled(way, (w, h), seen.point(r.left, r.bottom)).0, levelled(way, (w, h), seen.point(r.right, r.top)).0);
                    let (a, b) = (a.min(b) + 0.05 * size, a.max(b) - 0.05 * size);
                    if a < b && b - a < 2.0 * size {
                        (x0, x1) = (a, b);
                    }
                }
                steps.push(Step::Letter(way, Letter { c, x0, x1, base, size, bold: of.bold }));
            }
        }
    }
    // some PDFs do not say which letters their shapes are: what comes out is noise
    if nonsense(&plain) {
        return (empty, on.figures(l, page, (w, h), None));
    }
    for all in sizeless.values_mut() {
        // as high as its capitals, which are about seven tenths of a letter's size
        all.sort_by(|a, b| a.1.total_cmp(&b.1));
        let size = (all[(all.len() * 9 / 10).min(all.len() - 1)].1 * 1.4).max(4.0);
        for (i, _) in all {
            if let Step::Letter(_, l) = &mut steps[*i] {
                l.size = size;
            }
        }
    }
    let mut steps = named(steps);
    let most = (0..4u8).max_by_key(|i| (ways[*i as usize], 4 - i)).filter(|i| ways[*i as usize] * 10 > mids.len() * 6).unwrap_or(0);
    let turn = |a: &Area| between(levelled(most, (w, h), (a.x0, a.y0)), levelled(most, (w, h), (a.x1, a.y1)));
    let mut drawn: Vec<Area> = on.rules.iter().map(turn).collect();
    let (wide, high) = if most % 2 == 1 { (h, w) } else { (w, h) };
    let back = steps.iter().filter(|s| matches!(s, Step::Letter(_, l) if is_right_to_left(l.c))).count();
    let mirror = (back * 2 > mids.len()).then_some(wide);
    if back > 0 {
        for line in steps.split_mut(|s| matches!(s, Step::End(_))) {
            let mut line: Vec<&mut Letter> = line.iter_mut().filter_map(|s| if let Step::Letter(way, l) = s && *way == most { Some(l) } else { None }).collect();
            straighten(&mut line, mirror);
        }
        if mirror.is_some() {
            drawn.iter_mut().for_each(|a| (a.x0, a.x1) = (wide - a.x1, wide - a.x0));
        }
    }
    let (mut lines, mut aside) = (Lines::new(&drawn), Lines::default());
    let mut own = true;
    for s in steps {
        match s {
            Step::Letter(way, l) => {
                if (way == most) != own {
                    (if own { &mut lines } else { &mut aside }).end(false);
                    own = way == most;
                }
                (if own { &mut lines } else { &mut aside }).letter(l);
            }
            Step::Space => (if own { &mut lines } else { &mut aside }).space(),
            Step::End(cut) => (if own { &mut lines } else { &mut aside }).end(cut),
        }
    }
    let blocks = blocks(Sheet { lines: lines.done(), rules: drawn, turned: aside.texts() });
    let laid = Laid { high, blocks, ..Default::default() };
    // where they are seen, whichever way the page was turned to read it
    let tables: Vec<Area> = laid
        .tables()
        .map(|a| if mirror.is_some() { Area { x0: wide - a.x1, x1: wide - a.x0, ..a } } else { a })
        .map(|a| between(levelled((4 - most) % 4, (wide, high), (a.x0, a.y0)), levelled((4 - most) % 4, (wide, high), (a.x1, a.y1))))
        .collect();
    let figures = on.figures(l, page, (w, h), (!mids.is_empty()).then_some((&mut mids, &tables)));
    (laid, figures)
}

/// What people wrote on a page (notes, marks) and into its form.
fn notes(l: Lib, page: *mut c_void) -> Vec<String> {
    let mut v = vec![];
    for i in 0..unsafe { l.FPDFPage_GetAnnotCount(page as _) }.clamp(0, 2000) {
        let a = unsafe { l.FPDFPage_GetAnnot(page as _, i) };
        if a.is_null() {
            continue;
        }
        let _a = End(|| unsafe { l.FPDFPage_CloseAnnot(a) });
        let key = match unsafe { l.FPDFAnnot_GetSubtype(a) } {
            WIDGET => "V",
            // what a link says is on the page already
            LINK => continue,
            _ => "Contents",
        };
        let n = unsafe { l.FPDFAnnot_GetStringValue(a, key, std::ptr::null_mut(), 0) } as usize;
        if !(4..1 << 18).contains(&n) {
            continue;
        }
        let mut b = vec![0u16; n / 2];
        unsafe { l.FPDFAnnot_GetStringValue(a, key, b.as_mut_ptr(), n as _) };
        let s = String::from_utf16_lossy(&b).trim_end_matches('\0').trim().to_string();
        if s.chars().any(char::is_alphanumeric) && s != "Off" && !v.contains(&s) {
            v.push(s);
        }
    }
    v
}

/// Letters no reader knows, because the file does not say which they are.
fn nonsense(s: &str) -> bool {
    let (mut all, mut odd) = (0, 0);
    for c in s.chars().filter(|c| !c.is_whitespace()).take(4000) {
        all += 1;
        odd += (c == '\u{fffd}' || c.is_control() || is_nameless(c) || ('\u{e000}'..='\u{f8ff}').contains(&c)) as usize;
    }
    all > 0 && odd * 4 > all
}

/// One page as a picture, in the helper when there is one.
pub(crate) fn page(src: &Src, n: u32, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
    if tools.helper.is_some() { tools.pool.page(src, n, most, pace, tools) } else { draw(src, n, most, tools) }
}

pub(crate) fn draw(src: &Src, n: u32, most: u32, tools: &Tools) -> Res<RgbImage> {
    let l = lib(tools)?;
    let _one = ONE.lock();
    document!(l, src, doc, _doc, _bytes);
    page!(l, doc, n, page, _page, w, h);
    // a visiting card is not blown up to a poster
    let scale = (most.clamp(16, 8192) as f32 / w.max(h)).min(400.0 / 72.0);
    let (pw, ph) = (((w * scale).round() as i32).max(1), ((h * scale).round() as i32).max(1));
    let b = unsafe { l.FPDFBitmap_CreateEx(pw, ph, RGBX, std::ptr::null_mut(), 0) };
    if b.is_null() {
        bail!("no room for the page");
    }
    let _b = End(|| unsafe { l.FPDFBitmap_Destroy(b) });
    unsafe {
        l.FPDFBitmap_FillRect(b, 0, 0, pw, ph, 0xFFFF_FFFF);
        l.FPDF_RenderPageBitmap(b, page, 0, 0, pw, ph, 0, WITH_NOTES | RED_FIRST);
    }
    let (at, row) = unsafe { (l.FPDFBitmap_GetBuffer(b) as *const u8, l.FPDFBitmap_GetStride(b)) };
    if at.is_null() || row < pw * 4 {
        bail!("no picture of the page");
    }
    let mut out = Vec::with_capacity((pw * ph * 3) as usize);
    for y in 0..ph as usize {
        // SAFETY: pdfium's picture is `ph` rows of `row` bytes, of which `pw * 4` are looked at
        let line = unsafe { std::slice::from_raw_parts(at.add(y * row as usize), pw as usize * 4) };
        for p in line.chunks_exact(4) {
            out.extend_from_slice(&p[..3]);
        }
    }
    RgbImage::from_raw(pw as u32, ph as u32, out).context("no picture of the page")
}

/// Where the words stand on a page, in the helper when there is one. `false`: the page has little text of its own, so
/// its picture has to be read.
pub(crate) fn marks(src: &Src, n: u32, words: &[String], tools: &Tools) -> Res<(Vec<[f32; 4]>, bool)> {
    if tools.helper.is_some() { tools.pool.marks(src, n, words, tools) } else { find(src, n, words, tools) }
}

pub(crate) fn find(src: &Src, n: u32, words: &[String], tools: &Tools) -> Res<(Vec<[f32; 4]>, bool)> {
    let l = lib(tools)?;
    let _one = ONE.lock();
    document!(l, src, doc, _doc, _bytes);
    page!(l, doc, n, page, _page, w, h);
    let t = unsafe { l.FPDFText_LoadPage(page) };
    if t.is_null() {
        return Ok((vec![], false));
    }
    let _t = End(|| unsafe { l.FPDFText_ClosePage(t) });
    let mut letters = Letters::default();
    let (mut line, mut cut) = (0, false);
    let all: Vec<char> = (0..unsafe { l.FPDFText_CountChars(t) }.clamp(0, 2_000_000)).map(|i| char::from_u32(unsafe { l.FPDFText_GetUnicode(t, i) }).unwrap_or('\u{fffd}')).collect();
    // a hyphen at the end of a line that is not told as such goes too, with the ends of lines around it: alone in its
    // piece of text it may even be told to stand on a line of its own
    let mut gone = vec![false; all.len()];
    let new_line = |c: &char| matches!(c, '\r' | '\n');
    let touch = |a: usize, b: usize| {
        let (mut x0, mut x1, mut y0, mut y1, mut p, mut q) = (0.0, 0.0, 0.0, 0.0, (0.0, 0.0), (0.0, 0.0));
        let known = unsafe { l.FPDFText_GetCharBox(t, a as i32, &mut x0, &mut x1, &mut y0, &mut y1) != 0 && l.FPDFText_GetCharOrigin(t, a as i32, &mut p.0, &mut p.1) != 0 && l.FPDFText_GetCharOrigin(t, b as i32, &mut q.0, &mut q.1) != 0 };
        known && f64::hypot(p.0 - q.0, p.1 - q.1) < 1.3 * f64::max(x1 - x0, y1 - y0)
    };
    for i in (1..all.len()).filter(|i| is_hyphen(all[*i])) {
        let on = i + 1 + all[i + 1..].iter().take_while(|c| new_line(c)).count();
        let from = all[..i].iter().rposition(|c| !new_line(c)).filter(|f| all[*f].is_alphabetic() && (f + 1 == i || touch(*f, i)));
        if let Some(from) = from.filter(|_| on > i + 1 && all.get(on).is_some_and(|c| c.is_alphanumeric())) {
            gone[from + 1..on].fill(true);
        }
    }
    for (i, &c) in all.iter().enumerate() {
        // a word cut at the end of a line goes on in the next one, often without a sign of the new line
        line += matches!(c, '\n' | '\u{2}' | '\u{fffe}') as u32;
        match c {
            _ if gone[i] => {}
            '\u{2}' | '\u{fffe}' => cut = true,
            '\r' | '\n' if cut => {}
            '\0' => {}
            _ => {
                cut = false;
                letters.push(c, line, i);
            }
        }
    }
    if nonsense(&letters.text) {
        return Ok((vec![], false));
    }
    // the page is turned and cut by pdfium itself, onto a sheet so large that its whole numbers are fine enough
    let scale = 4e6 / w.max(h);
    let (sw, sh) = (((w * scale) as i32).max(1), ((h * scale) as i32).max(1));
    let on_sheet = |x: f64, y: f64| {
        let (mut a, mut b) = (0, 0);
        let ok = unsafe { l.FPDF_PageToDevice(page, 0, 0, sw, sh, 0, x, y, &mut a, &mut b) } != 0;
        ok.then_some((a as f32, b as f32))
    };
    let place = |i: usize| {
        let (mut x0, mut x1, mut y0, mut y1) = (0.0, 0.0, 0.0, 0.0);
        let shape = unsafe { l.FPDFText_GetCharBox(t, i as i32, &mut x0, &mut x1, &mut y0, &mut y1) } != 0;
        // as high as its line, unless the font says something odd about that
        // SAFETY: four numbers, for which nothing but zeros is a value too
        let mut r = unsafe { std::mem::zeroed() };
        if unsafe { l.FPDFText_GetLooseCharBox(t, i as i32, &mut r) } != 0 {
            let (a, b, c, d) = (r.left.min(r.right) as f64, r.left.max(r.right) as f64, r.bottom.min(r.top) as f64, r.bottom.max(r.top) as f64);
            if a < b && c < d && !(shape && (b - a).max(d - c) > 4.0 * (x1 - x0).max(y1 - y0)) {
                (x0, x1, y0, y1) = (a, b, c, d);
            }
        }
        let ((ax, ay), (bx, by)) = (on_sheet(x0, y0)?, on_sheet(x1, y1)?);
        Some([ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)])
    };
    let v = letters.marks(&Wanted::of(words), (sw as f32, sh as f32), place);
    let enough = letters.text.chars().filter(|c| !c.is_whitespace()).count() >= FEW || {
        let some = (!letters.text.trim().is_empty()).then_some((&mut [][..], &[][..]));
        let on = Seen::on(l, page as _, (w, h)).map(|seen| Drawn::on(l, page as _, &seen, (w, h)).figures(l, page as _, (w, h), some)).unwrap_or_default();
        // a title or a page number, or a scan with a stamp on it
        !on.shows() || (!v.is_empty() && on.share() < 0.15)
    };
    Ok((v, enough))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_without_a_meaning() {
        assert!(nonsense("\u{e001}\u{e002}\u{e003}a") && !nonsense("plain") && !nonsense(""));
    }
}
