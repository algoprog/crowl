//! Sound and video: what their tags say. Nothing is played or written down.

use std::io::{Read as _, Seek, SeekFrom};
use std::time::Duration;

use anyhow::bail;
use lofty::config::{ParseOptions, ParsingMode};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey};

use crate::Res;
use crate::cards::when;
use crate::kinds::Form;
use crate::read::{Ctx, Read, Src};
use crate::text::clock;

#[derive(Default, Debug)]
struct Film {
    seconds: f64,
    width: u32,
    height: u32,
    created: Option<i64>,
    title: String,
}

pub(crate) fn tags(src: &Src, form: Form, cx: &Ctx, r: &mut Read) -> Res {
    let mut lines: Vec<(&str, String)> = vec![];
    let mut film = Film::default();
    if form == Form::Video {
        film = film_of(src).unwrap_or_default();
    }
    let options = ParseOptions::new().read_cover_art(false).parsing_mode(ParsingMode::Relaxed).read_properties(form == Form::Sound);
    let tagged = Probe::new(src.open()?).options(options).guess_file_type().ok().and_then(|p| p.read().ok());
    if let Some(t) = &tagged {
        if form == Form::Sound {
            let p = t.properties();
            film.seconds = p.duration().as_secs_f64();
            if let Some(b) = p.audio_bitrate().or(p.overall_bitrate()) {
                r.note("kbps", b);
            }
        }
        // the first tag that says something: files carry up to three
        for tag in t.primary_tag().into_iter().chain(t.tags()) {
            let mut add = |k: &'static str, v: Option<String>| {
                if let Some(v) = v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && !lines.iter().any(|l| l.0 == k)) {
                    lines.push((k, v));
                }
            };
            add("Title", tag.title().map(Into::into));
            add("Artist", tag.artist().map(Into::into));
            add("Album", tag.album().map(Into::into));
            add("Genre", tag.genre().map(Into::into));
            add("Year", tag.get_string(ItemKey::Year).or(tag.get_string(ItemKey::RecordingDate)).map(|y| y.chars().take(10).collect()));
            add("Composer", tag.get_string(ItemKey::Composer).map(Into::into));
            add("Comment", tag.comment().map(|c| c.chars().take(2000).collect()));
            add("Words", tag.get_string(ItemKey::Lyrics).or(tag.get_string(ItemKey::UnsyncLyrics)).map(|c| c.chars().take(20_000).collect()));
        }
    }
    if form == Form::Sound && tagged.is_none() {
        bail!("no sound in it");
    }
    let get = |k: &str| lines.iter().find(|l| l.0 == k).map(|l| l.1.clone()).unwrap_or_default();
    r.title = if get("Title").is_empty() { film.title.clone() } else { get("Title") };
    r.author = get("Artist");
    r.person(&get("Artist"));
    r.note("album", get("Album"));
    r.note("year", get("Year"));
    r.created = film.created.or_else(|| (form == Form::Video).then(|| when(&get("Year"))).flatten());
    if film.seconds > 0.0 && film.seconds < 1e7 {
        r.note("seconds", (film.seconds * 10.0).round() / 10.0);
        r.note("length", clock(film.seconds));
    }
    if film.width > 0 {
        r.note("width", film.width);
        r.note("height", film.height);
    }
    if lines.is_empty() && !film.title.is_empty() {
        lines.push(("Title", film.title));
    }
    let mut out = cx.text();
    for (k, v) in lines {
        out.line(&format!("{k}: {v}"));
    }
    r.parts = out.done();
    Ok(())
}

fn film_of(src: &Src) -> Option<Film> {
    let head = src.head(16).ok()?;
    match () {
        _ if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) => matroska(src),
        _ if head.starts_with(b"RIFF") => avi(&src.head(4096).ok()?),
        _ => mp4(src),
    }
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn be64(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

/// MP4 and MOV: boxes in boxes. The one with the facts ("moov") may be at either end.
fn mp4(src: &Src) -> Option<Film> {
    let mut f = src.open().ok()?;
    let mut at = 0u64;
    for _ in 0..1000 {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = be32(&h, 0)? as u64;
        let mut skip = 8;
        if size == 1 {
            f.read_exact(&mut h[8..]).ok()?;
            size = be64(&h, 8)?;
            skip = 16;
        }
        if &h[4..8] == b"moov" {
            let mut b = vec![];
            f.take(size.saturating_sub(skip).min(64 << 20)).read_to_end(&mut b).ok()?;
            let mut film = Film::default();
            moov(&b, 0, &mut film);
            return Some(film);
        }
        if size < 8 {
            return None;
        }
        at = at.checked_add(size)?;
    }
    None
}

fn moov(b: &[u8], depth: u32, film: &mut Film) -> Option<()> {
    let mut i = 0;
    while let (Some(size), Some(kind)) = (be32(b, i), b.get(i + 4..i + 8)) {
        let size = if size == 0 { b.len() - i } else { size as usize };
        if size < 8 {
            return None;
        }
        let body = b.get(i + 8..i.saturating_add(size).min(b.len()))?;
        match kind {
            b"trak" | b"mdia" if depth < 6 => {
                moov(body, depth + 1, film);
            }
            b"mvhd" => {
                let new = body.first() == Some(&1);
                let (made, scale, length) = if new { (be64(body, 4)?, be32(body, 20)?, be64(body, 24)?) } else { (be32(body, 4)? as u64, be32(body, 12)?, be32(body, 16)? as u64) };
                film.seconds = length as f64 / scale.max(1) as f64;
                // seconds since 1904
                film.created = (made > 2_082_844_800).then(|| (made - 2_082_844_800) as i64 * 1000).filter(|t| *t < 4_102_444_800_000);
            }
            b"tkhd" => {
                let m = if body.first() == Some(&1) { 52 } else { 40 };
                let (w, h) = (be32(body, m + 36)? >> 16, be32(body, m + 40)? >> 16);
                // filmed with the phone on its side
                let turned = be32(body, m)? == 0 && be32(body, m + 4)? != 0;
                let (w, h) = if turned { (h, w) } else { (w, h) };
                if w as u64 * h as u64 > film.width as u64 * film.height as u64 && w < 65_536 {
                    (film.width, film.height) = (w, h);
                }
            }
            _ => {}
        }
        i = i.saturating_add(size);
    }
    Some(())
}

fn avi(b: &[u8]) -> Option<Film> {
    let i = b.windows(4).position(|w| w == b"avih")? + 8;
    let le = |k: usize| Some(u32::from_le_bytes(b.get(i + k..i + k + 4)?.try_into().ok()?));
    Some(Film { seconds: le(0)? as f64 * le(16)? as f64 / 1e6, width: le(32)?, height: le(36)?, ..Default::default() })
}

/// Matroska and WebM: elements in elements, each with a number and a length of its own size.
fn matroska(src: &Src) -> Option<Film> {
    // the facts stand before the film itself
    let b = src.head(2 << 20).ok()?;
    let mut film = Film::default();
    let mut scale = 1_000_000.0;
    let mut length = 0.0;
    ebml(&b, 0, &mut |id, v| match id {
        0x2AD7B1 => scale = uint(v) as f64,
        0x4489 => length = float(v),
        0x7BA9 => film.title = String::from_utf8_lossy(v).trim_end_matches('\0').into(),
        // nanoseconds since 2001
        0x4461 => film.created = Some(978_307_200_000 + (uint(v) as i64) / 1_000_000).filter(|t| (0..4_102_444_800_000).contains(t)),
        0xB0 if film.width == 0 => film.width = uint(v) as u32,
        0xBA if film.height == 0 => film.height = uint(v) as u32,
        _ => {}
    });
    film.seconds = Duration::try_from_secs_f64(length * scale / 1e9).ok()?.as_secs_f64();
    Some(film)
}

fn uint(v: &[u8]) -> u64 {
    v.iter().take(8).fold(0, |a, b| a << 8 | *b as u64)
}
fn float(v: &[u8]) -> f64 {
    match v.len() {
        4 => f32::from_bits(uint(v) as u32) as f64,
        8 => f64::from_bits(uint(v)),
        _ => 0.0,
    }
}

fn ebml(b: &[u8], depth: u32, f: &mut impl FnMut(u32, &[u8])) {
    let mut i = 0;
    while let Some(&first) = b.get(i) {
        let n = first.leading_zeros() as usize + 1;
        if n > 4 || i + n >= b.len() {
            return;
        }
        let id = uint(&b[i..i + n]) as u32;
        i += n;
        let m = b[i].leading_zeros() as usize + 1;
        if m > 8 || i + m > b.len() {
            return;
        }
        let raw = uint(&b[i..i + m]);
        let size = raw & !(1u64.checked_shl(7 * m as u32).unwrap_or(0));
        // all ones: as long as it goes on
        let open = size == (1u64 << (7 * m)) - 1;
        i += m;
        let end = if open { b.len() } else { i.saturating_add(size as usize).min(b.len()) };
        match id {
            // the pictures and sounds themselves
            0x1F43B675 => return,
            // segment, info, tracks, one track, its video
            0x18538067 | 0x1549A966 | 0x1654AE6B | 0xAE | 0xE0 if depth < 6 => ebml(&b[i..end], depth + 1, f),
            _ => f(id, &b[i..end]),
        }
        i = end;
    }
}
