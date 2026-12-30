//! Pictures: opened upright and small enough, told apart (photo or page), and read for the words in them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, bail};
use crowler_core::{Media, Part};
use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;
use serde::{Deserialize, Serialize};

use crate::Res;
use crate::helper::NOW;
use crate::kinds::{Form, by_head};
use crate::read::{Ctx, Read, Src};
use crate::tools::Tools;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as here;
#[cfg(target_os = "macos")]
pub(crate) use mac::draw as drawn;

#[cfg(any(not(target_os = "macos"), test))]
mod other;
#[cfg(not(target_os = "macos"))]
use other as here;

mod own;
mod tiff;

use tiff::{From, Leaf};
pub(crate) use tiff::leaves;

/// Long side, in pixels, at which the words in a picture are read: an A4 page at 210 dots to the inch.
pub(crate) const FINE: u32 = 2400;

/// Decoded, no picture is larger than this many pixels before it is made smaller.
const HUGE: u64 = 400_000_000;

/// Whether pictures are opened in the helper: macOS opens them all, with readers of many ages written in C. Those used
/// elsewhere are in Rust, where a damaged file is no more than an error.
pub(crate) const APART: bool = cfg!(target_os = "macos");

/// A line of text in a picture. Positions are parts of its width and height, 0 to 1, from the top left.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// How sure the reader is, 0 to 1.
    pub sure: f32,
    /// How far it is turned from level, clockwise, in radians. On its side the box is as wide as the line is high.
    pub tilt: f32,
    /// Where each word begins and ends, as parts of the line, when the reader knows.
    pub words: Vec<[f32; 2]>,
}

/// Where the words are that are wanted.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Of {
    /// In a picture.
    Picture,
    /// On a page of a document, from 1.
    Page(u32),
    /// In what a film shows at this time, in milliseconds, made no larger than so many pixels.
    Moment(u32, u32),
}

/// What was read in a picture, or in a part of one: its lines, how large it was, and whether it is a page.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub lines: Vec<Line>,
    pub size: (u32, u32),
    pub page: bool,
    /// The reader failed: there may be more to read in it.
    pub failed: bool,
}

/// What a picture says of itself.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Facts {
    pub width: u32,
    pub height: u32,
    pub camera: String,
    pub taken: Option<i64>,
    pub place: Option<(f64, f64)>,
    pub about: String,
}

/// A picture, or a page of a PDF: upright, on white where it is see-through, its long side no larger than `most`.
pub fn look(media: &Media, kept_dir: &Path, most: u32, tools: &Tools) -> Res<RgbImage> {
    match media {
        Media::PdfPage(p, n) => crate::pages::page(&Src::file(p.as_ref())?, *n, most, NOW, tools),
        Media::Moment(p, at) => crate::video::frame(&Src::file(p.as_ref())?, *at, most, NOW, tools),
        Media::File(p) => open(&Src::file(p.as_ref())?, most, NOW, tools),
        Media::Kept(name) => open(&Src::file(&kept(kept_dir, name)?)?, most, NOW, tools),
    }
}

/// A picture, opened: in the helper when it has to be and there is one.
pub(crate) fn open(src: &Src, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
    if APART && tools.helper.is_some() { tools.pool.picture(src, most, pace, tools) } else { open_here(src, most) }
}

/// The same in this process, whatever happens.
pub(crate) fn open_here(src: &Src, most: u32) -> Res<RgbImage> {
    here::open(src, None, most)
}

/// One page of a TIFF with several.
pub(crate) fn open_page(src: &Src, page: Leaf, most: u32) -> Res<RgbImage> {
    here::open(src, Some(page), most)
}

/// How closely pictures that are kept follow the first one, 0 to 100: the index has to stay small, and small print
/// readable.
const QUALITY: f32 = 72.0;

/// The same as a WebP file, for lists.
pub fn small(media: &Media, kept_dir: &Path, most: u32, tools: &Tools) -> Res<Vec<u8>> {
    encoded(&look(media, kept_dir, most, tools)?)
}

fn encoded(img: &RgbImage) -> Res<Vec<u8>> {
    let b = webp(img, QUALITY);
    if b.is_empty() {
        bail!("the picture could not be made small");
    }
    Ok(b)
}

/// A picture as a lossy WebP file, `quality` from 0 to 100. Empty when there is no picture to speak of.
pub fn webp(img: &RgbImage, quality: f32) -> Vec<u8> {
    // the format goes no further
    const MOST: u32 = 16_383;
    if img.width().max(img.height()) > MOST {
        return webp(&image::DynamicImage::ImageRgb8(img.clone()).thumbnail(MOST, MOST).into_rgb8(), quality);
    }
    let Ok(mut how) = webp::WebPConfig::new() else { return vec![] };
    if img.width() == 0 || img.height() == 0 {
        return vec![];
    }
    how.quality = if quality.is_finite() { quality.clamp(0.0, 100.0) } else { QUALITY };
    how.method = EFFORT;
    webp::Encoder::from_rgb(img.as_raw(), img.width(), img.height()).encode_advanced(&how).map(|b| b.to_vec()).unwrap_or_default()
}

/// How hard the encoder looks for a smaller file, 0 to 6. The most: a picture is made once and kept for years, and
/// against the usual 4 it is 5% smaller for twice the time (14 instead of 7 ms at 360 pixels).
const EFFORT: i32 = 6;

/// The words in a picture, in reading order, read in the helper when there is one. No lines when there is no reader.
pub fn words_in(img: &RgbImage, tools: &Tools) -> Res<Vec<Line>> {
    Ok(in_order(lines_in(img, NOW, tools)?))
}

/// The same as they were found, at the speed set for reading.
pub(crate) fn lines_in(img: &RgbImage, pace: &str, tools: &Tools) -> Res<Vec<Line>> {
    if img.width() < 12 || img.height() < 12 {
        return Ok(vec![]);
    }
    if tools.helper.is_some() { tools.pool.words(img, pace, tools) } else { words_here(img, tools) }
}

/// What is said in a picture, a page or a film, or in these parts of it (left, top, right, bottom, 0 to 1), at the speed set
/// for reading. It is opened and read in the same place, the helper when there is one: a page is 17 MB of pixels.
pub(crate) fn said_in(src: &Src, of: Of, parts: &[[f32; 4]], pace: &str, tools: &Tools) -> Res<Vec<Seen>> {
    if tools.helper.is_some() {
        return tools.pool.said(src, of, parts, pace, tools);
    }
    let img = match of {
        Of::Picture => open_here(src, FINE)?,
        Of::Page(n) => crate::pages::draw(src, n, FINE, tools)?,
        Of::Moment(at, most) => crate::video::frame_here(src.path().context("no film")?, at, most)?,
    };
    said_here(&img, parts, tools)
}

pub(crate) fn said_here(img: &RgbImage, parts: &[[f32; 4]], tools: &Tools) -> Res<Vec<Seen>> {
    let read = |img: &RgbImage| {
        let lines = if img.width().min(img.height()) < 12 { Ok(vec![]) } else { words_here(img, tools) };
        Seen { failed: lines.is_err(), lines: lines.unwrap_or_default(), size: img.dimensions(), page: looks_like_page(img) }
    };
    if parts.is_empty() {
        return Ok(vec![read(img)]);
    }
    let part = |[x0, y0, x1, y1]: &[f32; 4]| {
        let ([x0, x1], [y0, y1]) = ([x0, x1].map(|x| (x * img.width() as f32) as u32), [y0, y1].map(|y| (y * img.height() as f32) as u32));
        read(&image::imageops::crop_imm(img, x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)).to_image())
    };
    Ok(parts.iter().map(part).collect())
}

/// So much is kept of what a picture says: a page full of small print.
const SAYS: usize = 4000;

/// The words in pictures that are no files of the user's, such as those in messages, as many of them read at the same
/// time as fits this pace: nothing for one that has none. None: it could not be read. It may be another time, when what
/// it is on is there, all of it has come in, or the computer has more room.
pub fn words_of(all: &[&Media], kept_dir: &Path, pace: &str, tools: &Tools) -> Vec<Option<String>> {
    let one = |m: &&Media| -> Res<String> {
        let src = match m {
            Media::File(p) => Src::file(p.as_ref())?,
            Media::Kept(name) => Src::file(&kept(kept_dir, name)?)?,
            _ => return Ok(String::new()),
        };
        let seen = said_in(&src, Of::Picture, &[], pace, tools)?.pop().filter(|s| !s.failed).context("the words in the picture could not be read")?;
        let sheet = seen.page;
        let said = crowler_core::md::plain(&crate::read::text_of(seen, sheet, SAYS));
        // a letter or two are a sign on a wall, or none at all
        Ok(if said.chars().filter(|c| c.is_alphanumeric()).count() < 3 { String::new() } else { crate::read::shortened(&said, SAYS) })
    };
    crate::read::side_by_side(all, tools.pictures_at_once(pace), |m| catch_unwind(AssertUnwindSafe(|| one(m))).ok()?.ok())
}

/// Where Crowler's own reader of words is, when it is the one to use. It knows Latin letters and simplified Chinese ones.
pub(crate) fn own_reader(folders: &[&Path]) -> Option<PathBuf> {
    let folder = folders.iter().map(|f| f.join("letters")).find(|f| own::FILES.iter().all(|n| f.join(n).is_file()))?;
    (!here::other_letters()).then_some(folder)
}

/// With Crowler's own reader where it is set, else with that of macOS or Windows, or with Tesseract when it is installed.
pub(crate) fn words_here(img: &RgbImage, tools: &Tools) -> Res<Vec<Line>> {
    match &tools.letters {
        Some(folder) => own::words(folder, img, tools.limits.threads as usize),
        None => here::words(img),
    }
}

fn kept(dir: &Path, name: &str) -> Res<std::path::PathBuf> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(_)), None) => Ok(dir.join(name)),
        _ => bail!("no such picture"),
    }
}


/// For the way from the helper to the app only: quick, and fine enough to read the words in it.
fn passed_on(img: &RgbImage) -> Res<Vec<u8>> {
    let mut v = Vec::with_capacity(img.len() / 8);
    JpegEncoder::new_with_quality(&mut v, 88).encode_image(img)?;
    Ok(v)
}

/// Long side of a page and of any other picture that is kept: a little more than the models look at.
pub(crate) const PAGE: u32 = 1400;
const PHOTO: u32 = 1100;

/// A page as it is kept.
pub(crate) fn page_to_keep(src: &Src, n: u32, pace: &str, tools: &Tools) -> Res<Vec<u8>> {
    encoded(&crate::pages::page(src, n, PAGE, pace, tools)?)
}

/// A picture as it is kept. What is only in the index should take little room there; its words have been read
/// from the picture as it was.
pub(crate) fn as_kept(b: &[u8], page: bool, pace: &str, tools: &Tools) -> Res<Vec<u8>> {
    let img = open(&Src::Bytes(b), PAGE, pace, tools)?;
    if page || img.width().max(img.height()) <= PHOTO || looks_like_page(&img) {
        return encoded(&img);
    }
    encoded(&image::DynamicImage::ImageRgb8(img).thumbnail(PHOTO, PHOTO).into_rgb8())
}

/// A picture from anywhere the way Crowler keeps its own: upright, on white, a page 1400 pixels long and anything else
/// 1100, as a WebP file. None when the bytes should stay as they are: they are no picture, a damaged one, or one that
/// would not become at least a tenth smaller.
pub fn to_keep(bytes: &[u8], tools: &Tools) -> Option<Vec<u8>> {
    let head = &bytes[..bytes.len().min(8192)];
    // the system also opens things that are not pictures, such as PDFs
    let picture = by_head(head).map_or_else(|| crate::text::looks_binary(head), |t| t.form == Form::Picture);
    if !picture || cut_short(bytes) || already_small(bytes) {
        return None;
    }
    let b = catch_unwind(AssertUnwindSafe(|| as_kept(bytes, false, "normal", tools))).ok()?.ok()?;
    (b.len() * 10 <= bytes.len() * 9).then_some(b)
}

/// The end is missing. Decoders do not mind and make the rest grey.
fn cut_short(b: &[u8]) -> bool {
    let last = |mark: &[u8]| b.windows(mark.len()).rposition(|w| w == mark);
    match () {
        _ if b.starts_with(&[0xFF, 0xD8]) => last(&[0xFF, 0xD9]) < last(&[0xFF, 0xDA]),
        _ if b.starts_with(b"\x89PNG") => last(b"IEND").is_none(),
        _ if b.starts_with(b"RIFF") => b.get(4..8).is_none_or(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize + 8 > b.len()),
        _ => false,
    }
}

/// A lossy WebP no larger than a page is kept, with few bytes to a pixel: packing it again would only blur it.
fn already_small(b: &[u8]) -> bool {
    if !b.starts_with(b"RIFF") || b.get(8..16) != Some(b"WEBPVP8 ") || b.len() < 30 {
        return false;
    }
    let side = |i: usize| (u16::from_le_bytes([b[i], b[i + 1]]) & 0x3FFF) as usize;
    let (w, h) = (side(26), side(28));
    w.max(h) <= PAGE as usize && b.len() * 5 <= w * h
}

/// A picture found inside a document, when it is large enough to say something: as it is, or made smaller when
/// it is far larger than anything looks at.
pub(crate) fn worth_keeping(b: Vec<u8>) -> Option<Vec<u8>> {
    let f = here::facts(&Src::Bytes(&b)).ok()?;
    let (w, h) = (f.width.max(1), f.height.max(1));
    if w.min(h) < 160 || (w as u64 * h as u64) < 60_000 || w.max(h) / w.min(h) > 8 {
        return None;
    }
    let known = b.starts_with(&[0xFF, 0xD8]) || b.starts_with(b"\x89PNG");
    if known && b.len() < 3 << 20 {
        return Some(b);
    }
    open_here(&Src::Bytes(&b), FINE).and_then(|i| passed_on(&i)).ok()
}

pub(crate) fn read(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let f = here::facts(src)?;
    // whether they are pages of a letter shows when the first one is looked at
    let pages = leaves(src).len().min(cx.tools.limits.pages as usize) as u32;
    if pages > 1 && cx.depth == 0 {
        r.scans = (1..=pages).map(|n| (n, vec![])).collect();
    }
    r.created = f.taken;
    r.note("width", f.width);
    r.note("height", f.height);
    r.note("camera", f.camera);
    if let Some((lat, lon)) = f.place {
        r.note("lat", lat);
        r.note("lon", lon);
    }
    let about = f.about.trim();
    if about.len() > 2 && !about.starts_with("ASCII") {
        r.note("about", about);
    }
    // dots and icons are found by name
    if f.width.max(f.height) < 64 || f.width as u64 * f.height as u64 > HUGE {
        return Ok(());
    }
    match src {
        Src::Path(p, _) | Src::Held(p, _) => r.parts.push(Part::Picture { media: Media::File(p.to_string_lossy().into_owned()), place: String::new(), words: String::new(), page: false }),
        Src::Bytes(b) if cx.depth == 0 => {
            let b = if b.len() < 6 << 20 && (b.starts_with(&[0xFF, 0xD8]) || b.starts_with(b"\x89PNG")) { b.to_vec() } else { passed_on(&open_here(src, FINE)?)? };
            r.picture(b, "", "", false);
        }
        _ => {}
    }
    // what someone wrote about it, in the picture's own file
    if about.len() > 20 && !about.starts_with("ASCII") {
        r.parts.push(Part::at(about, "caption"));
    }
    Ok(())
}

// ---- the order of lines

fn mid(l: &Line) -> f32 {
    l.y + l.h / 2.0
}

/// Lines as a person reads them: columns of text one after the other, the cells of a table row by row.
pub(crate) fn in_order(mut lines: Vec<Line>) -> Vec<Line> {
    lines.retain(|l| !l.text.trim().is_empty());
    let mut out = Vec::with_capacity(lines.len());
    order(lines, 0, &mut out);
    out
}

fn order(mut v: Vec<Line>, depth: u32, out: &mut Vec<Line>) {
    if v.len() > 3 && depth < 24 {
        // an empty strip from top to bottom, with text on both sides that fills its side
        if let Some(x) = strip(&v) {
            let (mut a, mut b): (Vec<Line>, Vec<Line>) = v.into_iter().partition(|l| l.x + l.w / 2.0 < x);
            // Arabic and Hebrew begin on the right
            if a.iter().chain(&b).filter(|l| rtl(&l.text)).count() * 2 > a.len() + b.len() {
                std::mem::swap(&mut a, &mut b);
            }
            order(a, depth + 1, out);
            return order(b, depth + 1, out);
        }
        // else the widest empty strip from side to side
        v.sort_by(|a, b| a.y.total_cmp(&b.y));
        let (mut end, mut best) = (v[0].y + v[0].h, (0.0, 0));
        for (i, l) in v.iter().enumerate().skip(1) {
            if l.y - end > best.0 {
                best = (l.y - end, i);
            }
            end = end.max(l.y + l.h);
        }
        if best.1 > 0 && columns_below(&v) {
            let b = v.split_off(best.1);
            order(v, depth + 1, out);
            return order(b, depth + 1, out);
        }
    }
    // rows, each from left to right
    v.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
    let mut row: Vec<Line> = vec![];
    let mut flush = |row: &mut Vec<Line>| {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        if row.iter().filter(|l| rtl(&l.text)).count() * 2 > row.len() {
            row.reverse();
        }
        out.append(row);
    };
    for l in v {
        if row.last().is_some_and(|p| mid(&l) - mid(p) > 0.5 * p.h.min(l.h)) {
            flush(&mut row);
        }
        row.push(l);
    }
    flush(&mut row);
}

/// Cutting from side to side only helps when there are columns further down.
fn columns_below(v: &[Line]) -> bool {
    (1..v.len().saturating_sub(3)).any(|i| strip(&v[i..]).is_some()) || (4..v.len()).any(|i| strip(&v[..i]).is_some())
}

/// Where the empty strip between two columns of text is.
fn strip(v: &[Line]) -> Option<f32> {
    if v.len() < 6 {
        return None;
    }
    let mut s: Vec<(f32, f32)> = v.iter().map(|l| (l.x, l.x + l.w)).collect();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = s[0].1;
    let mut best: Option<(f32, f32)> = None;
    for (a, b) in s {
        if a - end > best.map_or(0.008, |b| b.0) {
            best = Some((a - end, (a + end) / 2.0));
        }
        end = end.max(b);
    }
    let x = best?.1;
    let prose = |left: bool| {
        let side: Vec<&Line> = v.iter().filter(|l| (l.x + l.w / 2.0 < x) == left).collect();
        let (a, b) = side.iter().fold((1.0f32, 0.0f32), |(a, b), l| (a.min(l.x), b.max(l.x + l.w)));
        let full = side.iter().filter(|l| l.w > 0.55 * (b - a) && l.text.chars().count() >= 14).count();
        side.len() >= 3 && full * 2 >= side.len()
    };
    (prose(true) && prose(false)).then_some(x)
}

pub(crate) fn rtl(s: &str) -> bool {
    s.chars().filter(|c| ('\u{590}'..='\u{8ff}').contains(c)).count() * 2 > s.chars().filter(|c| c.is_alphabetic()).count().max(1)
}

/// The lines as text: a line each, the cells of a row on one.
pub(crate) fn as_text(v: &[Line]) -> String {
    let mut out = String::new();
    for (i, l) in v.iter().enumerate() {
        if let Some(p) = i.checked_sub(1).map(|i| &v[i]) {
            out.push_str(if (mid(l) - mid(p)).abs() < 0.5 * p.h.min(l.h) { "  " } else { "\n" });
        }
        out.push_str(l.text.trim());
    }
    out
}

// ---- photo or page

/// Whether this is a page (a screenshot, a scan, a photographed document) where small print matters, and not a
/// photo. By what pages have and photos have not: rows of small marks, all darker than their ground or all lighter,
/// and one ground for all of them.
pub fn looks_like_page(img: &RgbImage) -> bool {
    let m = measure(img);
    let one_paper = m.one_way > 0.78 && m.uneven < 0.17;
    // drawn by a computer; or scanned or photographed, with the noise and the shadows of that
    (m.exact > 0.75 && m.print > 0.004) || (one_paper && ((m.exact > 0.6 && m.print > 0.01) || (m.flat > 0.55 && m.print > 0.03) || m.flat + m.print > 0.8))
}

#[derive(Debug, Default, Clone, Copy)]
struct Measure {
    /// Squares of one colour, within the noise of a scan, a camera or a JPEG.
    flat: f32,
    /// Squares with small marks on an even ground.
    print: f32,
    /// Neighbours that are exactly the same colour, as only drawn pictures have.
    exact: f32,
    /// Of the squares with print, those where the marks are darker than the ground, or lighter, whichever are more.
    one_way: f32,
    /// How much the ground under the print differs across the picture: paper is paper, a photo has no one ground.
    uneven: f32,
}

fn measure(img: &RgbImage) -> Measure {
    const SQ: usize = 16;
    const ALL: usize = SQ * SQ;
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < SQ * 4 || h < SQ * 4 {
        return Measure::default();
    }
    let px = img.as_raw();
    let light = |x: usize, y: usize| {
        let i = (y * w + x) * 3;
        (px[i] as u32 * 77 + px[i + 1] as u32 * 150 + px[i + 2] as u32 * 29) >> 8
    };
    let (mut flat, mut all, mut same, mut pairs, mut dark) = (0u32, 0u32, 0u32, 0u32, 0u32);
    let mut grounds: Vec<u32> = vec![];
    // enough squares to know, whatever the size
    let step = ((w * h / ALL) as f32 / 6000.0).sqrt().max(1.0) as usize;
    for by in (0..h / SQ).step_by(step) {
        for bx in (0..w / SQ).step_by(step) {
            let mut v = [0u32; ALL];
            let mut hist = [0u32; 256];
            for y in 0..SQ {
                for x in 0..SQ {
                    let c = light(bx * SQ + x, by * SQ + y);
                    v[y * SQ + x] = c;
                    hist[c as usize] += 1;
                    if x > 0 {
                        pairs += 1;
                        same += (c == v[y * SQ + x - 1]) as u32;
                    }
                }
            }
            all += 1;
            // without the few that stand out most: a speck of grain is not a mark
            let mut few = ALL as u32 / 50;
            let lo = (0..256).find(|i| { let n = hist[*i]; let over = n > few; few = few.saturating_sub(n); over }).unwrap_or(0);
            let mut few = ALL as u32 / 50;
            let hi = (0..256).rev().find(|i| { let n = hist[*i]; let over = n > few; few = few.saturating_sub(n); over }).unwrap_or(0);
            if hi.saturating_sub(lo) <= 20 {
                flat += 1;
                continue;
            }
            if hi - lo < 60 {
                continue;
            }
            // the ground: the most common lightness, and how much of the square is close to it
            let near = |i: usize| hist[i.saturating_sub(12)..(i + 13).min(256)].iter().sum::<u32>();
            let top = (0..256).max_by_key(|i| near(*i)).unwrap_or(0);
            let far = |c: u32| c.abs_diff(top as u32) >= 40;
            // marks are thin: many steps between ground and mark in a row
            let turns = v.chunks_exact(SQ).flat_map(|r| r.windows(2)).filter(|p| far(p[0]) != far(p[1])).count();
            if (0.42..0.97).contains(&(near(top) as f32 / ALL as f32)) && turns >= 14 {
                grounds.push(top as u32);
                dark += (top - lo > hi.saturating_sub(top)) as u32;
            }
        }
    }
    let print = grounds.len();
    grounds.sort_unstable();
    let at = |part: usize| grounds.get(print * part / 10).copied().unwrap_or(0) as f32;
    let part = |n: u32, of: u32| n as f32 / of.max(1) as f32;
    Measure { flat: part(flat, all), print: part(print as u32, all), exact: part(same, pairs), one_way: part(dark.max(print as u32 - dark), print as u32), uneven: (at(8) - at(2)) / 255.0 }
}

/// "Apple" and "iPhone 15" are "Apple iPhone 15", "Canon" and "Canon EOS R6" are not "Canon Canon EOS R6".
pub(crate) fn camera(make: &str, model: &str) -> String {
    let first = make.split_whitespace().next().unwrap_or("");
    if model.to_lowercase().starts_with(&first.to_lowercase()) { model.into() } else { format!("{first} {model}").trim().into() }
}

/// A place on Earth, to about a metre. Cameras write 0, 0 when they do not know.
pub(crate) fn place(lat: f64, lon: f64) -> Option<(f64, f64)> {
    let ok = lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat != 0.0 || lon != 0.0);
    ok.then(|| ((lat * 1e5).round() / 1e5, (lon * 1e5).round() / 1e5))
}

/// Bytes and size put together, for the readers of each system.
pub(crate) fn from_raw(w: u32, h: u32, v: Vec<u8>) -> Res<RgbImage> {
    RgbImage::from_raw(w, h, v).context("the picture is cut short")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f32, y: f32, w: f32) -> Line {
        Line { text: text.into(), x, y, w, h: 0.02, sure: 1.0, ..Default::default() }
    }

    #[test]
    fn columns_are_read_one_after_the_other() {
        let mut v = vec![line("A title over both of the columns", 0.1, 0.05, 0.8)];
        for i in 0..5 {
            v.push(line(&format!("the left column, line {i}"), 0.1, 0.2 + i as f32 * 0.03, 0.36));
            v.push(line(&format!("the right column, line {i}"), 0.54, 0.2 + i as f32 * 0.03, 0.36));
        }
        v.reverse();
        let t = as_text(&in_order(v));
        let at = |s: &str| t.find(s).unwrap();
        assert!(t.starts_with("A title") && at("left column, line 4") < at("right column, line 0"), "{t}");
    }

    #[test]
    fn a_receipt_is_read_row_by_row() {
        let mut v = vec![];
        for (i, (a, b)) in [("Coffee", "2.50"), ("Bread", "3.10"), ("Milk", "1.20"), ("Total", "6.80")].iter().enumerate() {
            v.push(line(b, 0.8, 0.2 + i as f32 * 0.05, 0.1));
            v.push(line(a, 0.1, 0.203 + i as f32 * 0.05, 0.15));
        }
        assert_eq!(as_text(&in_order(v)), "Coffee  2.50\nBread  3.10\nMilk  1.20\nTotal  6.80");
    }

    #[test]
    fn names_of_kept_pictures_stay_in_their_folder() {
        let d = Path::new("/kept");
        assert!(kept(d, "a.jpg").is_ok());
        for bad in ["../a.jpg", "/etc/passwd", "a/../../b", "", "a/b"] {
            assert!(kept(d, bad).is_err(), "{bad}");
        }
    }
}
