//! PDFs through pdfium: text by page, which pages are worth looking at, and pages as pictures.

use std::ffi::c_void;
use std::sync::OnceLock;

use anyhow::{Context, bail};
use crowl_core::{Media, Part};
use image::RgbImage;
use parking_lot::Mutex;
use pdfium_render::prelude::{Pdfium, PdfiumLibraryBindings, PdfiumLibraryBindingsAccessor};

use crate::Res;
use crate::cards::when;
use crate::marks::{Letters, Wanted};
use crate::read::{Ctx, Read, Src, Trouble, locked, shortened};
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
const NEEDS_PASSWORD: u64 = 4;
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
    let mut pictures = 0;
    let mut left = cx.tools.limits.text;
    let mut bad = 0;
    for n in 1..=pages.min(cx.tools.limits.pages) {
        if left == 0 || cx.late() {
            break;
        }
        let page = unsafe { l.FPDF_LoadPage(doc, n as i32 - 1) };
        if page.is_null() {
            bad += 1;
            continue;
        }
        let _page = End(|| unsafe { l.FPDF_ClosePage(page) });
        let mut text = {
            let t = unsafe { l.FPDFText_LoadPage(page) };
            if t.is_null() {
                String::new()
            } else {
                let _t = End(|| unsafe { l.FPDFText_ClosePage(t) });
                let n = unsafe { l.FPDFText_CountChars(t) }.clamp(0, 2_000_000);
                let mut b = vec![0u16; n as usize + 1];
                let got = unsafe { l.FPDFText_GetText(t, 0, n, b.as_mut_ptr()) }.clamp(0, n + 1) as usize;
                paragraphs(&String::from_utf16_lossy(&b[..got]))
            }
        };
        // some PDFs do not say which letters their shapes are: what comes out is noise
        if nonsense(&text) {
            text.clear();
        }
        let (w, h, turned) = unsafe { (l.FPDF_GetPageWidthF(page), l.FPDF_GetPageHeightF(page), l.FPDFPage_GetRotation(page) % 2 == 1) };
        let shape = shape(l, page as _, if turned { (h, w) } else { (w, h) });
        let letters = text.chars().filter(|c| !c.is_whitespace()).count();
        for note in notes(l, page as _) {
            text.push('\n');
            text.push_str(&note);
        }
        text.truncate(text.floor_char_boundary(left));
        left -= text.len();
        let place = format!("page {n}");
        if letters < FEW && shape.shows {
            r.scans.push(n);
        }
        let words = shortened(&text, 400);
        if !text.trim().is_empty() {
            r.parts.push(Part::at(text, place.clone()));
        }
        let look = match want {
            "none" => false,
            "all" => shape.shows || letters > 0,
            _ => shape.worth_a_look(letters, w, h),
        };
        if look && pictures < cx.ix.page_pictures {
            pictures += 1;
            r.parts.push(Part::Picture { media: Media::PdfPage(path.clone(), n), place, words, page: true });
        }
    }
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

/// What is on a page beside text.
#[derive(Debug, Default)]
struct Shape {
    /// Anything at all.
    shows: bool,
    /// The part of the page covered by pictures, and by drawings (charts, plans), 0 to 1.
    pictures: f32,
    drawings: f32,
}

impl Shape {
    /// "auto": pages with little or no text (scans), pages with pictures or drawings over a good part, slides.
    fn worth_a_look(&self, letters: usize, w: f32, h: f32) -> bool {
        self.shows && (letters < 120 || self.pictures >= 0.15 || self.drawings >= 0.15 || (w > h * 1.2 && letters < 900 && (self.pictures > 0.02 || self.drawings > 0.02)))
    }
}

/// Squares a page is divided in to see how much of it is covered.
const GRID: usize = 32;

/// `page` is pdfium's own; its type has no name outside the library that binds it.
fn shape(l: Lib, page: *mut c_void, (w, h): (f32, f32)) -> Shape {
    let mut s = Shape::default();
    let n = unsafe { l.FPDFPage_CountObjects(page as _) }.clamp(0, 20_000);
    let (mut pics, mut draws) = ([false; GRID * GRID], [false; GRID * GRID]);
    let (mut curves, mut steps) = (0u32, 0u64);
    for i in 0..n {
        let o = unsafe { l.FPDFPage_GetObject(page as _, i) };
        if o.is_null() {
            continue;
        }
        let kind = unsafe { l.FPDFPageObj_GetType(o) };
        s.shows = true;
        if kind == TEXT {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (0f32, 0f32, 0f32, 0f32);
        if unsafe { l.FPDFPageObj_GetBounds(o, &mut x0, &mut y0, &mut x1, &mut y1) } == 0 || !(x0 + y0 + x1 + y1).is_finite() {
            continue;
        }
        let (bw, bh) = (x1.min(w) - x0.max(0.0), y1.min(h) - y0.max(0.0));
        if bw < 3.0 || bh < 3.0 {
            continue;
        }
        let whole = bw * bh > 0.92 * w * h;
        let grid = match kind {
            IMAGE => &mut pics,
            // frames, lines and the colour behind a table are not a drawing
            PATH => {
                let k = unsafe { l.FPDFPath_CountSegments(o) };
                if k <= 5 || whole {
                    continue;
                }
                curves += 1;
                steps += k as u64;
                &mut draws
            }
            SHADING if !whole => &mut draws,
            FORM if !whole => {
                curves += 8;
                &mut draws
            }
            FORM => {
                // a page packed as a whole into one object: what is in it counts
                let k = unsafe { l.FPDFFormObj_CountObjects(o) }.clamp(0, 5000);
                let image = (0..k).any(|j| unsafe { l.FPDFPageObj_GetType(l.FPDFFormObj_GetObject(o, j as _)) } == IMAGE);
                if !image {
                    continue;
                }
                &mut pics
            }
            _ => continue,
        };
        let cell = |v: f32, of: f32| ((v / of * GRID as f32) as isize).clamp(0, GRID as isize - 1) as usize;
        for y in cell(y0, h)..=cell(y1 - 0.01, h) {
            for x in cell(x0, w)..=cell(x1 - 0.01, w) {
                grid[y * GRID + x] = true;
            }
        }
    }
    let part = |g: &[bool]| g.iter().filter(|c| **c).count() as f32 / (GRID * GRID) as f32;
    s.pictures = part(&pics);
    // one rounded box or a logo is not a chart
    if curves >= 8 || steps >= 60 {
        s.drawings = part(&draws);
    }
    s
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
        let key = if unsafe { l.FPDFAnnot_GetSubtype(a) } == WIDGET { "V" } else { "Contents" };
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
        odd += (c == '\u{fffd}' || c.is_control() || ('\u{e000}'..='\u{f8ff}').contains(&c)) as usize;
    }
    all > 0 && odd * 4 > all
}

/// A PDF knows lines, not paragraphs: lines that fill the column go on in the next one.
fn paragraphs(s: &str) -> String {
    // a word cut at the end of a line
    let s = s.replace("\u{2}\r\n", "").replace("\u{fffe}\r\n", "").replace(['\u{2}', '\u{fffe}'], "").replace('\0', "");
    let lines: Vec<&str> = s.lines().map(str::trim_end).collect();
    let mut long: Vec<usize> = lines.iter().map(|l| l.chars().count()).filter(|n| *n > 0).collect();
    long.sort_unstable();
    let full = long.get(long.len() * 9 / 10).copied().unwrap_or(0).max(30) * 7 / 10;
    let mut out = String::with_capacity(s.len());
    for (i, l) in lines.iter().enumerate() {
        out.push_str(l);
        let Some(next) = lines.get(i + 1) else { break };
        let starts = next.trim_start().chars().next();
        let list = starts.is_none_or(|c| matches!(c, '•' | '-' | '–' | '*' | '▪' | '◦' | '·' | '\u{f0b7}')) || next.trim_start().split_once(['.', ')']).is_some_and(|(n, _)| !n.is_empty() && n.len() < 3 && n.bytes().all(|c| c.is_ascii_digit()));
        let goes_on = l.chars().count() >= full && !list;
        out.push(if goes_on { ' ' } else { '\n' });
    }
    out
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
    for i in 0..unsafe { l.FPDFText_CountChars(t) }.clamp(0, 2_000_000) {
        let c = char::from_u32(unsafe { l.FPDFText_GetUnicode(t, i) }).unwrap_or('\u{fffd}');
        // a word cut at the end of a line goes on in the next one, often without a sign of the new line
        line += matches!(c, '\n' | '\u{2}' | '\u{fffe}') as u32;
        match c {
            '\u{2}' | '\u{fffe}' => cut = true,
            '\r' | '\n' if cut => {}
            '\0' => {}
            _ => {
                cut = false;
                letters.push(c, line, i as usize);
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
        let turned = unsafe { l.FPDFPage_GetRotation(page) } % 2 == 1;
        let s = shape(l, page as _, if turned { (h, w) } else { (w, h) });
        // a title or a page number, or a scan with a stamp on it
        s.pictures + s.drawings == 0.0 || (!v.is_empty() && s.pictures < 0.15)
    };
    Ok((v, enough))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_become_paragraphs() {
        let s = "A short title\r\nThis line is long enough to fill the whole column of the pa\u{2}per, and so it goes on in\r\nthe line after it, which is also rather long and fills it nearly to the very end of it\r\nas well.\r\n• one\r\n• two";
        assert_eq!(paragraphs(s), "A short title\nThis line is long enough to fill the whole column of the paper, and so it goes on in the line after it, which is also rather long and fills it nearly to the very end of it as well.\n• one\n• two");
        assert!(nonsense("\u{e001}\u{e002}\u{e003}a") && !nonsense("plain") && !nonsense(""));
    }
}
