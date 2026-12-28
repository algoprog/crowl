//! Films by what they show.

mod make;

use crowler_core::config::Indexing;
use crowler_core::{Kind, Media, Part};
use crowler_files::{Read, Tools, key_moments, look, read_file};
use image::{Rgb, RgbImage};
use make::*;

const SIZE: (f32, f32) = (640.0, 360.0);

fn slide(all: &[&str]) -> Option<RgbImage> {
    page_picture(SIZE, lines(20.0, 50.0, all), 640)
}

/// Sky over a field, with a little of a camera's noise.
fn field() -> RgbImage {
    RgbImage::from_fn(640, 360, |x, y| {
        let n = (noise((y as u64) << 32 | x as u64) % 16) as u8;
        if y < 150 { Rgb([90 + n, 150 + n, 220 + n]) } else { Rgb([60 + n, 140 + n + (x / 40 * 7 % 40) as u8, 40 + n]) }
    })
}

/// Its pictures with their seconds, and its texts with their places.
fn seen(r: &Read) -> (Vec<(f32, String)>, Vec<(String, String)>) {
    let (mut pictures, mut texts) = (vec![], vec![]);
    for p in &r.parts {
        match p {
            Part::Picture { media: Media::Moment(_, at), words, .. } => pictures.push((*at as f32 / 1000.0, words.clone())),
            Part::Text { text, place } => texts.push((place.clone(), text.clone())),
            Part::Picture { media, .. } => panic!("{media:?}"),
        }
    }
    (pictures, texts)
}

/// Drawn, and made with ffmpeg: a harbour, a field and a slide; and the first two as a phone held upright keeps them.
const HARBOUR: &[u8] = include_bytes!("films/harbour.mp4");
const UPRIGHT: &[u8] = include_bytes!("films/upright.mp4");

/// Whether films can be opened here at all.
fn plays() -> Option<Tools> {
    let mut tools = Tools::new(pdfium(), None);
    tools.ffmpeg = Tools::find(&[]).ffmpeg;
    // some editions of Windows have no player: the tests on GitHub say that theirs has
    let player = cfg!(target_os = "macos") || cfg!(windows) && std::env::var_os("CROWLER_PLAYER").is_some();
    (player || tools.ffmpeg.is_some()).then_some(tools)
}

#[test]
fn a_film_is_known_by_its_scenes_and_the_words_on_its_slides() {
    let (Some(tools), Some(plan), Some(costs)) = (
        plays(),
        slide(&["The harbour plan", "", "1. Save the blue tiles on the north wall", "2. Mend the stairs before the winter storms", "3. Ask the ferrymen where they want to moor"]),
        slide(&["What it will cost", "", "Tiles and mortar: 4,250 euros", "Two masons for eleven days", "The council pays for half of the stairs"]),
    ) else {
        return;
    };
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("talk.mov");
    let black = RgbImage::new(640, 360);
    std::fs::write(&f, film(&[(photo(640, 360), 8), (plan.clone(), 10), (field(), 7), (costs, 10), (photo(640, 360), 5), (black, 4)])).unwrap();

    let ix = Indexing { speed: "fast".into(), ..Default::default() };
    let r = read_file(&f, &tools, &ix).unwrap();
    assert_eq!((r.kind, r.warning.as_deref()), (Some(Kind::Video), None));
    assert_eq!((r.extra["width"].as_u64(), r.extra["height"].as_u64(), r.extra["length"].as_str()), (Some(640), Some(360), Some("0:44")));
    let (pictures, texts) = seen(&r);
    // each scene once: the photo comes back at the end, and black is nothing to see
    assert_eq!(pictures.iter().map(|p| [0.0, 8.0, 18.0, 25.0, 35.0, 40.0].iter().filter(|s| **s <= p.0).count()).collect::<Vec<_>>(), [1, 2, 3, 4], "{pictures:?}");
    if cfg!(target_os = "macos") {
        assert!(pictures[1].1.contains("blue tiles") && pictures[3].1.contains("4,250 euros"), "{pictures:?}");
        assert!(texts.iter().any(|t| t.0 == format!("at 0:{:02}", pictures[1].0 as u32) && t.1.contains("ferrymen")), "{texts:?}");
    }

    // what it shows then, at any size
    let at = Media::Moment(f.to_string_lossy().into(), (pictures[1].0 * 1000.0).round() as u32);
    let img = look(&at, d.path(), 320, &tools).unwrap();
    assert_eq!(img.dimensions(), (320, 180));
    let same = image::imageops::thumbnail(&plan, 320, 180);
    let off = img.iter().zip(same.iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / img.len() as u64;
    assert!(off < 12, "{off}");

    // as many as wanted, the most different ones first; or none
    let few = |n: u32| seen(&read_file(&f, &tools, &Indexing { video_pictures: n, read_pictures: false, ..ix.clone() }).unwrap());
    assert_eq!(few(2).0.len(), 2);
    assert!(few(0).0.is_empty() && few(100).1.is_empty());
}

#[test]
fn one_picture_that_stays_is_one_moment() {
    let Some(tools) = plays() else { return };
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("still.mov");
    std::fs::write(&f, film(&[(field(), 90)])).unwrap();
    let r = read_file(&f, &tools, &Indexing { read_pictures: false, ..Default::default() }).unwrap();
    assert_eq!(seen(&r).0.len(), 1);
}

#[test]
fn a_film_that_cannot_be_opened_is_found_by_its_name() {
    let tools = plays().unwrap_or_default();
    let d = tempfile::tempdir().unwrap();
    let whole = film(&[(field(), 5), (photo(640, 360), 5)]);
    for (name, b) in [("cut.mov", &whole[..whole.len() / 2]), ("no.mp4", b"not a film at all"), ("empty.mkv", b""), ("phone.mp4", &mp4()), ("a.webm", &webm())] {
        let f = d.path().join(name);
        std::fs::write(&f, b).unwrap();
        let r = read_file(&f, &tools, &Indexing::default()).unwrap();
        assert!(r.kind == Some(Kind::Video) && seen(&r).0.is_empty(), "{name}: {:?}", r.parts);
        assert!(look(&Media::Moment(f.to_string_lossy().into(), 1000), d.path(), 320, &tools).is_err(), "{name}");
    }
}

#[test]
fn a_film_as_programs_and_phones_make_them() {
    let Some(tools) = plays() else { return };
    let d = tempfile::tempdir().unwrap();
    let ix = Indexing { read_pictures: false, ..Default::default() };
    // names that would mean something else in an address
    let f = d.path().join("100% harbour #2.mp4");
    std::fs::write(&f, HARBOUR).unwrap();
    let r = read_file(&f, &tools, &ix).unwrap();
    assert_eq!((r.extra["length"].as_str(), r.extra["width"].as_u64()), (Some("0:13"), Some(640)));
    let at: Vec<u32> = seen(&r).0.iter().map(|p| p.0 as u32 / 4).collect();
    assert_eq!(at, [0, 1, 2]);

    let f = d.path().join("upright.mp4");
    std::fs::write(&f, UPRIGHT).unwrap();
    let r = read_file(&f, &tools, &ix).unwrap();
    assert_eq!((r.extra["width"].as_u64(), r.extra["height"].as_u64()), (Some(200), Some(360)));
    let pictures = seen(&r).0;
    assert_eq!(pictures.len(), 2);
    for (p, below) in pictures.iter().zip([[35, 85, 130], [105, 150, 60]]) {
        let i = look(&Media::Moment(f.to_string_lossy().into(), (p.0 * 1000.0).round() as u32), d.path(), 360, &tools).unwrap();
        assert_eq!(i.dimensions(), (200, 360));
        // the sky is above, the sea and the field are below
        let near = |y: u32, c: [i32; 3]| (0..200).filter(|x| i.get_pixel(*x, y).0.iter().zip(c).all(|(a, b)| (*a as i32 - b).abs() < 60)).count();
        assert!(near(4, [180, 208, 233]) > 150 && near(355, below) > 80, "{} {}", near(4, [180, 208, 233]), near(355, below));
    }
}

#[test]
fn films_of_other_programs() {
    let tools = plays().unwrap_or_default();
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("IMG_0007.MP4");
    std::fs::write(&f, HARBOUR).unwrap();
    let ix = Indexing::default();
    assert_eq!(key_moments(&f, &tools, &ix).len(), if plays().is_some() { 3 } else { 0 });
    // no more is said of them than what they show, and nothing of what is no film
    assert!(key_moments(&f, &tools, &ix).iter().all(|p| matches!(p, Part::Picture { words, place, .. } if words.is_empty() && place.starts_with("at 0:"))));
    assert!(key_moments(&d.path().join("none.mp4"), &tools, &ix).is_empty());
    std::fs::copy(&f, d.path().join("film.txt")).unwrap();
    assert!(key_moments(&d.path().join("film.txt"), &tools, &ix).is_empty());
    assert!(key_moments(&f, &tools, &Indexing { video_pictures: 0, ..ix }).is_empty());
}
