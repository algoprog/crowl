//! Films: the moments that show what is in them, and one frame at a time. Decoded by the system, which does it with
//! the graphics chip; what it does not know, and everything on Linux, by ffmpeg when that is installed.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crowler_core::config::Indexing;
use crowler_core::{Media, Part, md};
use image::RgbImage;
use serde::{Deserialize, Serialize};

use crate::kinds::{self, Form};
use crate::picture::{Of, Seen};
use crate::read::{Ctx, Going, Read, Src, shortened, side_by_side, text_of};
use crate::text::clock;
use crate::tools::Tools;
use crate::{Res, picture};

mod pick;

mod ffmpeg;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as here;
#[cfg(windows)]
mod win;
#[cfg(windows)]
use win as here;

pub(crate) use ffmpeg::find as find_ffmpeg;

/// Whether the system has a decoder of its own.
const OWN: bool = cfg!(any(target_os = "macos", windows));

/// Frames looked at to find the key moments, however long the film is, and their long side: enough to tell scenes and
/// slides apart.
const GLANCES: usize = 400;
const GLANCE: u32 = 256;

/// Long side of a frame when the words in it are read. Few films are sharper, and letters on a screen are large.
const WORDS: u32 = 1440;

/// A film, looked through.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Film {
    pub seconds: f64,
    /// As it is shown: upright.
    pub width: u32,
    pub height: u32,
    /// Its key moments: when, in milliseconds, and whether it is a slide or a screen.
    pub moments: Vec<(u32, bool)>,
}

/// What is shown from this millisecond on.
pub(crate) struct Frame {
    pub at: u32,
    pub img: RgbImage,
}

/// The times to look at in a film of this length: one a second in a short one.
fn glances(seconds: f64) -> Vec<f64> {
    if !(seconds.is_finite() && seconds > 0.0) {
        return vec![0.0];
    }
    let n = (seconds.ceil() as usize).clamp(3, GLANCES);
    (0..n).map(|i| (i as f64 + 0.5) * seconds / n as f64).collect()
}

/// Between two key frames there may be minutes, in a recording of a screen or a call. From this many seconds on, the
/// frames between are worth the longer way to them.
fn wide_apart(seconds: f64) -> f64 {
    (seconds / GLANCES as f64 * 3.0).max(15.0)
}

/// The key moments among some frames of it.
fn chosen(mut film: Film, mut frames: Vec<Frame>, most: usize) -> Film {
    frames.sort_by_key(|f| f.at);
    frames.dedup_by_key(|f| f.at);
    let looks: Vec<pick::Look> = frames.iter().map(|f| pick::look(&f.img)).collect();
    film.moments = pick::pick(&looks, pick::room(film.seconds, most)).into_iter().map(|i| (frames[i].at, looks[i].screen)).collect();
    film
}

/// With the system's decoder in this process, whatever happens.
pub(crate) fn film_here(path: &Path, most: usize, until: Instant) -> Res<Film> {
    #[cfg(any(target_os = "macos", windows))]
    {
        let (film, frames) = here::film(path, until)?;
        Ok(chosen(film, frames, most))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (path, most, until);
        bail!("no decoder")
    }
}

pub(crate) fn frame_here(path: &Path, at: u32, most: u32) -> Res<RgbImage> {
    #[cfg(any(target_os = "macos", windows))]
    return here::frame(path, at, most);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (path, at, most);
        bail!("no decoder")
    }
}

/// How long a film may be looked through: some of it is better than nothing.
pub(crate) fn enough(tools: &Tools) -> Instant {
    Instant::now() + tools.patience() * 2 / 3
}

/// Looks through a film for its key moments, at most `most` of them.
pub(crate) fn film(src: &Src, most: usize, pace: &str, tools: &Tools) -> Res<Film> {
    let path = src.path().context("not a file of its own")?;
    let own = match tools.helper {
        _ if !OWN => None,
        Some(_) => Some(tools.pool.film(src, most, pace, tools)),
        None => Some(film_here(path, most, enough(tools))),
    };
    match (own, &tools.ffmpeg) {
        (Some(Ok(f)), _) => Ok(f),
        (_, Some(program)) => {
            let (film, frames) = ffmpeg::film(program, path, tools.limits.threads, enough(tools))?;
            Ok(chosen(film, frames, most))
        }
        (Some(e), None) => e,
        (None, None) => bail!("no decoder"),
    }
}

/// What a film shows at a time, its long side no larger than `most`.
pub(crate) fn frame(src: &Src, at: u32, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
    let path = src.path().context("not a file of its own")?;
    let own = match tools.helper {
        _ if !OWN => None,
        Some(_) => Some(tools.pool.frame(src, at, most, pace, tools)),
        None => Some(frame_here(path, at, most)),
    };
    match (own, &tools.ffmpeg) {
        (Some(Ok(i)), _) => Ok(i),
        (_, Some(program)) => ffmpeg::frame(program, path, at, most, tools.limits.threads, Instant::now() + Duration::from_secs(20)),
        (Some(e), None) => e,
        (None, None) => bail!("no decoder"),
    }
}

/// The key moments of a film that another program keeps, without the words in them. None when it is no film, or cannot
/// be opened.
pub fn key_moments(path: &Path, tools: &Tools, ix: &Indexing) -> Vec<Part> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(src) = kinds::by_name(&name).filter(|t| t.form == Form::Video).and_then(|_| Src::file(path).ok()) else { return vec![] };
    let mut r = Read::default();
    let ix = Indexing { read_pictures: false, ..ix.clone() };
    moments(&src, &mut r, &Ctx { name: &name, ix: &ix, tools, until: Instant::now() + tools.patience(), depth: 0 }, &Going::default());
    r.parts
}

/// Adds the key moments of a film to what its tags say, with the words that are to be read in them.
pub(crate) fn moments(src: &Src, r: &mut Read, cx: &Ctx, going: &Going) {
    let most = cx.ix.video_pictures as usize;
    let Some(path) = src.path().map(|p| p.to_string_lossy().into_owned()) else { return };
    if most == 0 {
        return;
    }
    let Ok(film) = film(src, most, &cx.ix.speed, cx.tools) else { return };
    if film.seconds > 0.0 && !r.extra.contains_key("seconds") {
        r.note("seconds", (film.seconds * 10.0).round() / 10.0);
        r.note("length", clock(film.seconds));
    }
    if film.width > 0 && !r.extra.contains_key("width") {
        r.note("width", film.width);
        r.note("height", film.height);
    }
    // what does not open a second time is not asked for a hundred times
    let read = AtomicBool::new(cx.ix.read_pictures);
    let texts = side_by_side(&film.moments, cx.tools.pictures_at_once(&cx.ix.speed), |(at, screen)| {
        let text = if read.load(Ordering::Relaxed) && !(going.stop)() { words(src, *at, *screen, cx) } else { Some(String::new()) };
        read.fetch_and(text.is_some(), Ordering::Relaxed);
        text.unwrap_or_default()
    });
    let mut said = Said::default();
    for ((at, _), text) in film.moments.into_iter().zip(texts) {
        let place = format!("at {}", clock(at as f64 / 1000.0));
        let text = said.first(&text);
        r.parts.push(Part::Picture { media: Media::Moment(path.clone(), at), place: place.clone(), words: shortened(&md::plain(&text), 400), page: false });
        // a title belongs to its picture; a slide full of text is worth finding by itself
        if text.len() >= 120 {
            r.parts.push(Part::at(text, place));
        }
    }
}

/// The words a film shows at a time. None when that cannot be opened.
fn words(src: &Src, at: u32, screen: bool, cx: &Ctx) -> Option<String> {
    let own = if OWN { picture::said_in(src, Of::Moment(at, WORDS), &[], &cx.ix.speed, cx.tools).ok().and_then(|mut s| s.pop()) } else { None };
    let mut seen = match own {
        Some(s) => s,
        // ffmpeg opens it, and hands it over
        None => {
            let img = frame(src, at, WORDS, &cx.ix.speed, cx.tools).ok()?;
            Seen { lines: picture::lines_in(&img, &cx.ix.speed, cx.tools).unwrap_or_default(), size: img.dimensions(), ..Default::default() }
        }
    };
    // leaves and shadows are taken for letters now and then
    seen.lines.retain(|l| l.sure >= 0.4 && l.text.chars().filter(|c| c.is_alphanumeric()).count() > 1);
    Some(text_of(seen, screen, cx.tools.limits.text))
}

/// What was to be read so far: a slide stays for minutes, and says the same each time.
#[derive(Default)]
struct Said(std::collections::HashSet<u64>);

impl Said {
    /// The text, or nothing when most of its words were there before.
    fn first(&mut self, text: &str) -> String {
        let words: Vec<u64> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(|w| crowler_core::hash64(&[&w.to_lowercase()])).collect();
        let fresh = words.iter().filter(|w| !self.0.contains(w)).count();
        let out = if fresh * 4 >= words.len().max(1) { text.to_string() } else { String::new() };
        self.0.extend(words);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_that_stays_is_read_once() {
        let mut s = Said::default();
        let one = "Counting operations is independent of the computer";
        assert_eq!(s.first(one), one);
        assert_eq!(s.first("Counting operations is indepandent of the computer"), "");
        let more = "Orders of growth: linear, quadratic and logarithmic programs";
        assert_eq!(s.first(more), more);
        assert_eq!(s.first(""), "");
    }

    #[test]
    fn times_to_look_at() {
        assert_eq!(glances(0.0), [0.0]);
        assert_eq!(glances(f64::NAN), [0.0]);
        assert_eq!(glances(1.5).len(), 3);
        let day = glances(86_400.0);
        assert!(day.len() == GLANCES && day[0] == 108.0 && day[399] < 86_400.0);
    }
}
