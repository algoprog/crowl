//! Pictures: opened upright, small, on white; told apart; read for their words and facts.

mod make;

use crowler_core::config::Indexing;
use crowler_core::{Kind, Media, Part};
use crowler_files::{Tools, look, looks_like_page, read_bytes, read_file, small, to_keep, webp, words_in};
use image::RgbImage;
use make::*;

fn at(d: &std::path::Path, name: &str, b: &[u8]) -> Media {
    let f = d.join(name);
    std::fs::write(&f, b).unwrap();
    Media::File(f.to_string_lossy().into())
}

/// Red above, blue below.
fn flag(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |_, y| image::Rgb(if y < h / 2 { [230, 20, 20] } else { [20, 20, 230] }))
}

#[test]
fn upright_small_and_on_white() {
    let d = tempfile::tempdir().unwrap();
    let j = jpeg(&flag(800, 600));
    let i = look(&at(d.path(), "a.jpg", &j), d.path(), 200, &tools()).unwrap();
    assert_eq!(i.dimensions(), (200, 150));
    assert!(i.get_pixel(100, 20).0[0] > 200 && i.get_pixel(100, 130).0[2] > 200);
    // never larger than it is
    assert_eq!(look(&at(d.path(), "a.jpg", &j), d.path(), 4000, &tools()).unwrap().dimensions(), (800, 600));
    // turned by a quarter: what was above is now on the right
    let i = look(&at(d.path(), "b.jpg", &with_exif(&j, 6)), d.path(), 200, &tools()).unwrap();
    assert_eq!(i.dimensions(), (150, 200));
    assert!(i.get_pixel(130, 100).0[0] > 200 && i.get_pixel(20, 100).0[2] > 200);
    let mut glass = image::RgbaImage::new(100, 60);
    glass.put_pixel(50, 30, image::Rgba([255, 0, 0, 255]));
    let mut v = std::io::Cursor::new(vec![]);
    glass.write_to(&mut v, image::ImageFormat::Png).unwrap();
    let i = look(&at(d.path(), "c.png", v.get_ref()), d.path(), 100, &tools()).unwrap();
    assert_eq!((i.get_pixel(0, 0).0, i.get_pixel(50, 30).0[0]), ([255; 3], 255));
    assert!(i.get_pixel(50, 30).0[1] < 60);
    let s = small(&at(d.path(), "a.jpg", &j), d.path(), 64, &tools()).unwrap();
    assert_eq!(size_of_webp(&s), (64, 48));
    // and it can be looked at again, as a kept one
    std::fs::write(d.path().join("s.webp"), &s).unwrap();
    let i = look(&Media::Kept("s.webp".into()), d.path(), 64, &tools()).unwrap();
    assert!(i.dimensions() == (64, 48) && i.get_pixel(30, 5).0[0] > 200 && i.get_pixel(30, 40).0[2] > 200);
    // a kept picture is looked for in the folder of kept pictures, and only there
    std::fs::write(d.path().join("k.jpg"), &j).unwrap();
    assert!(look(&Media::Kept("k.jpg".into()), d.path(), 50, &tools()).is_ok());
    assert!(look(&Media::Kept("../k.jpg".into()), d.path(), 50, &tools()).is_err());
    assert!(look(&Media::File("/nowhere/x.jpg".into()), d.path(), 50, &tools()).is_err());
    assert!(look(&at(d.path(), "bad.jpg", b"\xff\xd8\xffnot really"), d.path(), 50, &tools()).is_err());
}

#[test]
fn webp_of_any_picture() {
    let p = photo(640, 480);
    let (low, high) = (webp(&p, 40.0), webp(&p, 90.0));
    assert!(size_of_webp(&low) == (640, 480) && low.len() < high.len());
    // the colours are those of the picture
    let back = image::load_from_memory(&high).unwrap().into_rgb8();
    let off: u64 = p.iter().zip(back.iter()).map(|(a, b)| a.abs_diff(*b) as u64).sum();
    assert!(off / (p.len() as u64) < 6, "{}", off / p.len() as u64);
    assert_eq!(size_of_webp(&webp(&RgbImage::new(1, 1), 72.0)), (1, 1));
    // larger than the format allows
    assert_eq!(size_of_webp(&webp(&RgbImage::new(20_000, 40), 72.0)).0, 16_383);
    assert!(webp(&RgbImage::new(0, 0), 72.0).is_empty() && webp(&p, f32::NAN) == webp(&p, 72.0));
}

/// What another reader hands in is kept like the pictures of this one.
#[test]
fn pictures_of_other_readers_are_kept_the_same_way() {
    let p = photo(3000, 2000);
    let j = jpeg(&p);
    let small = to_keep(&j, &tools()).unwrap();
    assert!(size_of_webp(&small) == (1100, 733) && small.len() * 10 <= j.len() * 9);
    assert_eq!(small, read(&j, "from a mail.jpg").keep[0].1);
    // taken with the camera on its side
    assert_eq!(size_of_webp(&to_keep(&with_exif(&j, 6), &tools()).unwrap()), (733, 1100));
    // other formats
    let little = image::DynamicImage::ImageRgb8(photo(600, 400));
    for f in [image::ImageFormat::Bmp, image::ImageFormat::Tiff, image::ImageFormat::Png, image::ImageFormat::Gif] {
        let mut b = std::io::Cursor::new(vec![]);
        little.write_to(&mut b, f).unwrap();
        assert_eq!(size_of_webp(&to_keep(b.get_ref(), &tools()).unwrap_or_else(|| panic!("{f:?}"))), (600, 400), "{f:?}");
    }
    // what is small stays as it is, page or photo
    let mut all = vec![small];
    if let Some(i) = screenshot(false) {
        let page = to_keep(&png(&i), &tools()).unwrap();
        assert_eq!(size_of_webp(&page), (1400, 875));
        all.push(page);
        // a page of small print
        let print = page_picture((595.0, 842.0), lines(7.0, 30.0, &LETTER.iter().cycle().take(80).copied().collect::<Vec<_>>()), 1400).unwrap();
        all.push(webp(&print, 72.0));
        // a large one of the best quality does not
        assert_eq!(size_of_webp(&to_keep(&webp(&i, 99.0), &tools()).unwrap()), (1400, 875));
    }
    for b in &all {
        println!("{:?}: {} bytes, {:.3} to a pixel", size_of_webp(b), b.len(), b.len() as f32 / (size_of_webp(b).0 * size_of_webp(b).1) as f32);
        assert!(to_keep(b, &tools()).is_none());
    }
}

#[test]
fn what_is_no_picture_is_not_kept_as_one() {
    let (j, p) = (jpeg(&photo(1600, 1200)), png(&photo(900, 600)));
    let w = webp(&photo(1600, 1200), 95.0);
    let noise: Vec<u8> = (0..50_000).map(|i| noise(i) as u8).collect();
    let mut all: Vec<(&str, Vec<u8>)> = vec![("nothing", vec![]), ("text", LETTER.join("\n").into_bytes()), ("html", b"<!doctype html><p>Sign in".to_vec()), ("svg", b"<svg xmlns='http://www.w3.org/2000/svg'><rect width='900' height='900'/></svg>".to_vec()), ("noise", noise), ("pdf", pdf(&[lines(12.0, 80.0, LETTER)])), ("docx", docx("", &para("x"), &[]))];
    for (name, b) in [("jpeg", &j), ("png", &p), ("webp", &w)] {
        assert!(to_keep(b, &tools()).is_some(), "{name}");
        all.extend([(name, b[..b.len() / 2].to_vec()), (name, b[..b.len() - 40].to_vec()), (name, b[..20].to_vec())]);
    }
    // says it is 60,000 by 60,000
    let mut vast = p.clone();
    vast[16..24].copy_from_slice(&[0, 0, 0xEA, 0x60, 0, 0, 0xEA, 0x60]);
    all.push(("vast", vast));
    for (name, b) in &all {
        let t = std::time::Instant::now();
        assert!(to_keep(b, &tools()).is_none(), "{name}, {} bytes", b.len());
        assert!(t.elapsed().as_secs() < 5, "{name}");
    }
}

#[test]
fn pictures_from_mails_are_kept_small_and_their_words_read_first() {
    let r = read(&jpeg(&photo(3000, 2000)), "from a mail.jpg");
    assert!(r.keep.len() == 1 && r.keep[0].0.ends_with(".webp"));
    assert_eq!(size_of_webp(&r.keep[0].1), (1100, 733));
    let Some(i) = screenshot(false) else { return };
    let r = read(&png(&i), "screenshot.png");
    assert_eq!(size_of_webp(&r.keep[0].1), (1400, 875));
    if reads() {
        assert!(text(&r).contains("Harbourmaster"), "{}", text(&r));
        // and what is kept can still be read
        let kept = image::load_from_memory(&r.keep[0].1).unwrap().into_rgb8();
        assert!(words_in(&kept, &tools()).unwrap().iter().any(|l| l.text.contains("Harbourmaster")));
    }
}

#[test]
fn facts_of_a_photo() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("IMG_1.jpg");
    std::fs::write(&f, with_exif(&jpeg(&photo(800, 600)), 6)).unwrap();
    let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
    assert_eq!((r.kind, r.created, r.mime.as_str()), (Some(Kind::Image), Some(1_709_287_200_000), "image/jpeg"));
    assert_eq!((r.extra["width"].as_i64(), r.extra["height"].as_i64(), r.extra["camera"].as_str()), (Some(600), Some(800), Some("Example Cam 5")));
    let (lat, lon) = (r.extra["lat"].as_f64().unwrap(), r.extra["lon"].as_f64().unwrap());
    assert!((lat - 38.71385).abs() < 1e-4 && (lon + 9.13941).abs() < 1e-4, "{lat} {lon}");
    assert!(matches!(&r.parts[..], [Part::Picture { media: Media::File(p), page: false, .. }] if *p == f.to_string_lossy()), "{:?}", r.parts);
    // a dot is found by name only
    std::fs::write(&f, png(&RgbImage::new(16, 16))).unwrap();
    assert!(read_file(&f, &tools(), &Indexing::default()).unwrap().parts.is_empty());
}

/// A window with a bar at the side, as a screenshot has it.
fn screenshot(dark: bool) -> Option<RgbImage> {
    let (bg, fg) = if dark { ("0.11 0.12 0.14 rg", "0.86 0.87 0.9 rg") } else { ("1 1 1 rg", "0.1 0.1 0.12 rg") };
    let mut v = vec![Ink::Draw(format!("{bg} 0 0 1200 750 re f 0.25 0.3 0.4 rg 0 0 220 750 re f {fg}\n"))];
    for (i, l) in LETTER.iter().cycle().take(26).enumerate() {
        v.push(Ink::Words(13.0, 260.0, 60.0 + i as f32 * 25.0, l.to_string()));
    }
    page_picture((1200.0, 750.0), v, 2400)
}

#[test]
fn pages_and_photos_are_told_apart() {
    let Some(page) = page_picture((595.0, 842.0), lines(12.0, 80.0, &LETTER.repeat(3)[..34]), 1600) else { return };
    // photographed: grey paper, a shadow, the grain of the camera, a table around it
    let shot = RgbImage::from_fn(1500, 2000, |x, y| {
        let grain = (noise((y as u64) << 32 | x as u64) % 13) as i32 - 6;
        let inside = (120..1380).contains(&x) && (120..1880).contains(&y);
        let v = if inside { page.get_pixel((x - 120).min(page.width() - 1) * (page.width() - 1) / 1260, (y - 120) * (page.height() - 1) / 1760).0[0] as i32 } else { 90 };
        let light = 205 - (x as i32 + y as i32) / 45;
        let c = (v * light / 255 + 12 + grain).clamp(0, 255) as u8;
        image::Rgb([c, c.saturating_sub(4), c.saturating_sub(14)])
    });
    let small = |i: &RgbImage| image::imageops::thumbnail(i, i.width() / 2, i.height() / 2);
    for (name, i) in [("page", page.clone()), ("light screenshot", screenshot(false).unwrap()), ("dark screenshot", screenshot(true).unwrap()), ("photographed page", shot)] {
        assert!(looks_like_page(&i), "{name}");
        // the same after a JPEG
        assert!(looks_like_page(&image::load_from_memory(&jpeg(&i)).unwrap().into_rgb8()), "{name}, as JPEG");
        assert!(looks_like_page(&small(&i)), "{name}, half its size");
    }
    assert!(!looks_like_page(&photo(1600, 1200)));
    assert!(!looks_like_page(&flag(1600, 1200)));
    assert!(!looks_like_page(&RgbImage::from_pixel(900, 900, image::Rgb([200, 200, 210]))));
    // free photos: tiles with fine patterns are the hard ones
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../images");
    let mut wrong = vec![];
    let mut n = 0;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "jpg") {
            n += 1;
            let i = look(&Media::File(p.to_string_lossy().into()), std::path::Path::new("."), 2400, &tools()).unwrap();
            if looks_like_page(&i) || looks_like_page(&small(&i)) {
                wrong.push(e.file_name());
            }
        }
    }
    println!("{n} photos, taken for a page: {wrong:?}");
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn words_of_a_screenshot() {
    if reads() {
        words_with(&tools());
    }
}

/// On a Mac too, where Crowler reads with the system's own.
#[test]
fn words_with_crowlers_own_reader() {
    let (Some(folder), Some(i)) = (letters(), screenshot(true)) else { return };
    let mut t = Tools::new(pdfium(), None);
    t.letters = Some(folder);
    words_with(&t);
    // light on dark, and upside down
    for i in [&i, &image::imageops::rotate180(&i)] {
        let l = words_in(i, &t).unwrap();
        let all = l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        assert!(all.contains("Dear Mrs Example,") && all.contains("4,250 euros") && all.contains("Tomas Harbourmaster"), "{all}");
    }
    // as many words as it says, one after the other
    for l in words_in(&i, &t).unwrap() {
        assert_eq!(l.words.len(), l.text.split_whitespace().count(), "{l:?}");
        assert!(l.words.windows(2).all(|w| w[0][1] <= w[1][0] + 0.01) && l.words.iter().all(|w| 0.0 <= w[0] && w[0] < w[1] && w[1] <= 1.0), "{l:?}");
    }
    // a page on its side in a file, as a phone or a scanner leaves it
    let page = page_picture((595.0, 842.0), lines(12.0, 80.0, LETTER), 1600).unwrap();
    let r = read_bytes(&png(&image::imageops::rotate90(&page)), "scan.png", "", &t, &Indexing::default()).unwrap();
    assert!(text(&r).contains("restorer has looked at them and says that most of them can be saved."), "{}", text(&r));
}

fn words_with(t: &Tools) {
    let Some(i) = screenshot(false) else { return };
    let l = words_in(&i, t).unwrap();
    let all = l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    assert!(all.contains("Lisbon harbour office") && all.contains("4,250 euros"), "{all}");
    let first = &l[0];
    assert!(first.text.starts_with("Lisbon") && first.sure > 0.3, "{first:?}");
    assert!((first.x - 260.0 / 1200.0).abs() < 0.02 && (first.y - 50.0 / 750.0).abs() < 0.03, "{first:?}");
    assert!(l.windows(2).all(|w| w[1].y >= w[0].y - 0.01));
    assert!(words_in(&photo(800, 600), t).unwrap().len() < 3);
    assert!(words_in(&RgbImage::new(4, 4), t).unwrap().is_empty());
}

#[test]
fn a_screenshot_as_a_file() {
    let (true, Some(i)) = (reads(), screenshot(true)) else { return };
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("Screenshot 2024-03-01.png");
    std::fs::write(&f, png(&i)).unwrap();
    let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
    assert!(matches!(&r.parts[..], [Part::Picture { page: true, words, .. }, Part::Text { text, place }] if words.contains("Lisbon") && words.len() <= 400 && text.contains("Harbourmaster") && place == "in the picture"), "{:?}", r.parts);
    let r = read_file(&f, &tools(), &Indexing { read_pictures: false, ..Default::default() }).unwrap();
    assert!(matches!(&r.parts[..], [Part::Picture { words, .. }] if words.is_empty()));
}

#[test]
#[cfg(target_os = "macos")]
fn heic_as_a_phone_takes_it() {
    let d = tempfile::tempdir().unwrap();
    let (j, h) = (d.path().join("a.jpg"), d.path().join("a.heic"));
    std::fs::write(&j, with_exif(&jpeg(&photo(1200, 900)), 6)).unwrap();
    assert!(std::process::Command::new("/usr/bin/sips").args(["-s", "format", "heic"]).arg(&j).arg("--out").arg(&h).output().unwrap().status.success());
    let r = read_file(&h, &tools(), &Indexing::default()).unwrap();
    assert_eq!((r.kind, r.mime.as_str(), r.created), (Some(Kind::Image), "image/heic", Some(1_709_287_200_000)));
    assert_eq!((r.extra["width"].as_i64(), r.extra["height"].as_i64()), (Some(900), Some(1200)));
    assert_eq!(look(&Media::File(h.to_string_lossy().into()), d.path(), 400, &tools()).unwrap().dimensions(), (300, 400));
}

/// The languages of a picture are not known before it is read.
#[test]
#[cfg(target_os = "macos")]
fn words_in_other_languages() {
    if pdfium().is_none() {
        return;
    }
    let (d, t) = (tempfile::tempdir().unwrap(), Tools::new(pdfium(), None));
    for (s, want) in [
        ("Der Schlüssel für das Büro\n\nliegt über der Straße.", "Schlüssel für das Büro"),
        ("Привет, мир! Это записка\n\nо старой гавани.", "старой гавани"),
        ("港の古い壁についての\n\nメモです。", "古い壁"),
        ("这是关于旧港口墙壁的\n\n一张便条。", "旧港口"),
        ("هذه ملاحظة عن\n\nالميناء القديم", "الميناء"),
    ] {
        let f = d.path().join("a.txt");
        std::fs::write(&f, s).unwrap();
        let o = std::process::Command::new("/usr/sbin/cupsfilter").args(["-m", "application/pdf", "-o", "cpi=6", "-o", "lpi=3"]).arg(&f).output().unwrap();
        let p = d.path().join("a.pdf");
        std::fs::write(&p, &o.stdout).unwrap();
        let Ok(i) = look(&Media::PdfPage(p.to_string_lossy().into(), 1), d.path(), 2000, &t) else { return };
        let got = words_in(&i, &t).unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
        println!("{want}: {got:?}");
        assert!(got.contains(want), "{want}: {got}");
    }
}
