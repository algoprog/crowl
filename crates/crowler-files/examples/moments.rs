//! The key moments Crowler finds in films, side by side in one picture for each, and how long that took:
//! `cargo run --release -p crowler-files --example moments -- OUT FILM...` (WORDS=1 also reads the words in them)

use std::path::{Path, PathBuf};
use std::time::Instant;

use crowler_core::config::Indexing;
use crowler_core::{Media, Part};
use crowler_files::{Tools, look, read_file};
use image::{RgbImage, imageops};

fn main() {
    crowler_files::serve_if_asked();
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [out, films @ ..] = &a[..] else {
        eprintln!("Where to, and which films?");
        std::process::exit(2);
    };
    let tools = Tools::find(&[]);
    let words = std::env::var("WORDS").is_ok();
    for f in films {
        let t = Instant::now();
        let ix = Indexing { read_pictures: words, speed: "fast".into(), ..Default::default() };
        let r = read_file(f, &tools, &ix).expect("the film cannot be opened");
        let read = t.elapsed();
        let moments: Vec<(&Media, &str, &str)> = r.parts.iter().filter_map(|p| if let Part::Picture { media, place, words, .. } = p { Some((media, place.as_str(), words.as_str())) } else { None }).collect();
        let t = Instant::now();
        let small: Vec<RgbImage> = moments.iter().filter_map(|m| look(m.0, Path::new("."), 320, &tools).ok()).collect();
        let each = t.elapsed() / moments.len().max(1) as u32;
        println!("{}: {} {:?}x{:?}, {} moments in {read:.2?}, {} shown, {each:.1?} each", f.display(), r.extra.get("length").map(|l| l.to_string()).unwrap_or_default(), r.extra.get("width"), r.extra.get("height"), moments.len(), small.len());
        if words {
            moments.iter().filter(|m| !m.2.is_empty()).for_each(|m| println!("  {}: {}", m.1, m.2));
        }
        let Some((w, h)) = small.first().map(RgbImage::dimensions) else { continue };
        let wide = 8;
        let mut sheet = RgbImage::new(wide * (w + 4), (small.len() as u32).div_ceil(wide) * (h + 4));
        for (i, p) in small.iter().enumerate() {
            let i = i as u32;
            imageops::overlay(&mut sheet, p, ((i % wide) * (w + 4)) as i64, ((i / wide) * (h + 4)) as i64);
        }
        sheet.save(out.join(f.file_name().unwrap_or_default()).with_extension("png")).expect("the picture cannot be written");
    }
}
