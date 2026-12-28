//! How fast and how well scans are read. Pages of ordinary PDFs become scans, so that what they say is known:
//! `cargo run --release -p crowler-files --example scans -- make FOLDER OUT.pdf PAGES` (`make-poor`: as a cheap scanner
//! leaves them), then `read OUT.pdf`. `many OUT.pdf 1 2 4` reads so many pages at the same time, `sizes OUT.pdf 1800 2400`
//! pages of so many pixels, `tongues FOLDER 2400` PDFs in many languages, and `photos FOLDER` pictures. With
//! WORDS=.dev/letters Crowler's own reader is asked, else that of the system.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crowler_core::config::Indexing;
use crowler_core::{Media, Part};
use crowler_files::{Tools, look, read_file, words_in};
use image::codecs::jpeg::JpegEncoder;

/// The long side of a page as the scanner sees it: A4 at 300 dots to the inch.
const SCAN: u32 = 3508;

fn main() {
    crowler_files::serve_if_asked();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev");
    let mut tools = Tools::find(&[&dev.join("pdfium")]);
    // WORDS: the folder of a reader, else that of the system
    tools.letters = std::env::var("WORDS").ok().map(PathBuf::from);
    match &a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["make", from, to, n] => make(Path::new(from), Path::new(to), n.parse().unwrap(), false, &tools),
        ["make-poor", from, to, n] => make(Path::new(from), Path::new(to), n.parse().unwrap(), true, &tools),
        ["read", file] => read(Path::new(file), &tools),
        ["many", file, k @ ..] => k.iter().for_each(|k| many(Path::new(file), k.parse().unwrap(), &tools)),
        ["sizes", file, most @ ..] => most.iter().for_each(|m| sizes(Path::new(file), m.parse().unwrap(), &tools)),
        ["tongues", folder, most] => tongues(Path::new(folder), most.parse().unwrap(), &tools),
        ["photos", folder] => photos(Path::new(folder), &tools),
        _ => eprintln!("make or make-poor FOLDER OUT.pdf PAGES, read FILE, many FILE K…, sizes FILE PIXELS…, tongues FOLDER PIXELS, photos FOLDER"),
    }
}

fn reading(pictures: bool) -> Indexing {
    Indexing { read_pictures: pictures, speed: "fast".into(), ..Default::default() }
}
fn text_of(parts: &[Part]) -> String {
    parts.iter().filter_map(|p| if let Part::Text { text, .. } = p { Some(text.as_str()) } else { None }).collect::<Vec<_>>().join("\n\n")
}

/// Pages with much to say, as pictures with the grain of paper, and beside them what they say. Poor ones are as a cheap
/// scanner or a fax leaves them: half as fine, twice as grainy, and packed too tightly.
fn make(from: &Path, to: &Path, n: usize, poor: bool, tools: &Tools) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(from).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")).collect();
    files.sort();
    let (mut pages, mut said, mut seed) = (vec![], vec![], 7u32);
    for f in files {
        let text = text_of(&read_file(&f, tools, &reading(false)).unwrap().parts);
        if text.len() < 1500 || pages.len() == n {
            continue;
        }
        let Ok(mut img) = look(&Media::PdfPage(f.to_string_lossy().into(), 1), Path::new(""), if poor { SCAN / 2 } else { SCAN }, tools) else { continue };
        for p in img.pixels_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((seed >> 24) as i32 / 10 + (seed >> 12 & 0xFF) as i32 / 10 - 25) * if poor { 3 } else { 1 };
            p.0 = p.0.map(|c| (c as i32 * 225 / 255 + 14 + grain).clamp(0, 255) as u8);
        }
        let mut jpg = vec![];
        JpegEncoder::new_with_quality(&mut jpg, if poor { 25 } else { 60 }).encode_image(&image::DynamicImage::ImageRgb8(img.clone()).to_luma8()).unwrap();
        pages.push((img.width(), img.height(), jpg));
        said.push(text);
    }
    let size = pages.iter().map(|p| p.2.len()).sum::<usize>();
    std::fs::write(to, pdf(&pages)).unwrap();
    std::fs::write(to.with_extension("json"), serde_json::to_vec(&said).unwrap()).unwrap();
    println!("{} pages, {:.0} KB each", pages.len(), size as f64 / 1e3 / pages.len() as f64);
}
/// A PDF of pictures alone.
fn pdf(pages: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut at) = (b"%PDF-1.4\n".to_vec(), vec![]);
    let mut put = |out: &mut Vec<u8>, head: String, body: Option<&[u8]>| {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n{head}\n", at.len()).bytes());
        if let Some(b) = body {
            out.extend(b"stream\n");
            out.extend(b);
            out.extend(b"\nendstream\n");
        }
        out.extend(b"endobj\n");
    };
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    put(&mut out, "<</Type/Catalog/Pages 2 0 R>>".into(), None);
    put(&mut out, format!("<</Type/Pages/Count {}/Kids[{}]>>", pages.len(), kids.join(" ")), None);
    for (i, (w, h, jpg)) in pages.iter().enumerate() {
        let (pw, ph) = (*w as f32 * 842.0 / *h.max(w) as f32, *h as f32 * 842.0 / *h.max(w) as f32);
        put(&mut out, format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {pw} {ph}]/Resources<</XObject<</I {} 0 R>>>>/Contents {} 0 R>>", 5 + i * 3, 4 + i * 3), None);
        let draw = format!("q {pw} 0 0 {ph} 0 0 cm /I Do Q");
        put(&mut out, format!("<</Length {}>>", draw.len()), Some(draw.as_bytes()));
        put(&mut out, format!("<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceGray/BitsPerComponent 8/Filter/DCTDecode/Length {}>>", jpg.len()), Some(jpg));
    }
    let (start, n) = (out.len(), at.len() + 1);
    out.extend(format!("xref\n0 {n}\n0000000000 65535 f \n").bytes());
    at.iter().for_each(|a| out.extend(format!("{a:010} 00000 n \n").bytes()));
    out.extend(format!("trailer\n<</Size {n}/Root 1 0 R>>\nstartxref\n{start}\n%%EOF").bytes());
    out
}

/// Of the words that are there the share that was found, and of those found the share that is there.
fn right(said: &str, read: &str) -> (f64, f64) {
    let count = |s: &str| {
        let mut n: HashMap<String, usize> = HashMap::new();
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).for_each(|w| *n.entry(w.to_lowercase()).or_default() += 1);
        n
    };
    let (a, b) = (count(said), count(read));
    let both: usize = a.iter().map(|(w, n)| (*n).min(b.get(w).copied().unwrap_or(0))).sum();
    (both as f64 / a.values().sum::<usize>().max(1) as f64, both as f64 / b.values().sum::<usize>().max(1) as f64)
}
fn read(file: &Path, tools: &Tools) {
    let t = Instant::now();
    let r = read_file(file, tools, &reading(true)).unwrap();
    let took = t.elapsed();
    let said: Vec<String> = serde_json::from_slice(&std::fs::read(file.with_extension("json")).unwrap()).unwrap();
    let pages: std::collections::HashSet<&str> = r.parts.iter().filter_map(|p| if let Part::Text { place, .. } = p { place.split(" › ").next() } else { None }).collect();
    let (found, sure) = right(&said.join("\n"), &text_of(&r.parts));
    println!("{} pages in {:.1} s, {:.2} a second, {} with words; {:.2}% of the words found, {:.2}% of those found are there {}", said.len(), took.as_secs_f64(), said.len() as f64 / took.as_secs_f64(), pages.len(), found * 1e2, sure * 1e2, r.warning.unwrap_or_default());
}

fn many(file: &Path, k: usize, tools: &Tools) {
    let n = serde_json::from_slice::<Vec<String>>(&std::fs::read(file.with_extension("json")).unwrap()).unwrap().len();
    let page = |i: usize| look(&Media::PdfPage(file.to_string_lossy().into(), i as u32 + 1), Path::new(""), 2400, tools).unwrap();
    // each helper is up before the time runs
    std::thread::scope(|s| (0..k).for_each(|_| _ = s.spawn(|| words_in(&page(0), tools).unwrap())));
    let (next, start) = (AtomicUsize::new(0), Instant::now());
    let took: Vec<(Duration, Duration)> = std::thread::scope(|s| {
        let all: Vec<_> = (0..k)
            .map(|_| {
                s.spawn(|| {
                    let mut took = vec![];
                    while let Some(i) = Some(next.fetch_add(1, Ordering::Relaxed)).filter(|i| *i < n) {
                        let t = Instant::now();
                        let img = page(i);
                        let drawn = t.elapsed();
                        words_in(&img, tools).unwrap();
                        took.push((drawn, t.elapsed() - drawn));
                    }
                    took
                })
            })
            .collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    let of = |f: fn(&(Duration, Duration)) -> Duration| took.iter().map(f).sum::<Duration>().as_secs_f64() * 1e3 / n as f64;
    println!("{k} at once: {:.2} pages a second; drawn in {:.0} ms, read in {:.0} ms", n as f64 / start.elapsed().as_secs_f64(), of(|t| t.0), of(|t| t.1));
}

/// Pages in many languages, by pairs of letters: not all of them have spaces between words.
fn tongues(folder: &Path, most: u32, tools: &Tools) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")).collect();
    files.sort();
    let pairs = |s: &str| {
        let c: Vec<char> = s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
        let mut n: HashMap<[char; 2], usize> = HashMap::new();
        c.windows(2).for_each(|w| *n.entry([w[0], w[1]]).or_default() += 1);
        n
    };
    for f in files {
        let said = text_of(&read_file(&f, tools, &reading(false)).unwrap().parts);
        let mut img = look(&Media::PdfPage(f.to_string_lossy().into(), 1), Path::new(""), most, tools).unwrap();
        let mut seed = 7u32;
        for p in img.pixels_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let grain = ((seed >> 24) as i32 / 10 + (seed >> 12 & 0xFF) as i32 / 10 - 25) * 2;
            p.0 = p.0.map(|c| (c as i32 * 225 / 255 + 14 + grain).clamp(0, 255) as u8);
        }
        let t = Instant::now();
        let read: String = words_in(&img, tools).unwrap().iter().map(|l| l.text.clone() + "\n").collect();
        let took = t.elapsed();
        let (a, b) = (pairs(&said), pairs(&read));
        let both: usize = a.iter().map(|(w, n)| (*n).min(b.get(w).copied().unwrap_or(0))).sum();
        println!("{:<16} {:>5.1}% of the letters, {:.0} ms", f.file_stem().unwrap().to_string_lossy(), both as f64 * 1e2 / a.values().sum::<usize>().max(1) as f64, took.as_secs_f64() * 1e3);
    }
}

/// Pages read one after the other from pictures of this size.
fn sizes(file: &Path, most: u32, tools: &Tools) {
    let said: Vec<String> = serde_json::from_slice(&std::fs::read(file.with_extension("json")).unwrap()).unwrap();
    let (mut took, mut all) = (Duration::ZERO, String::new());
    for i in 0..said.len() {
        let img = look(&Media::PdfPage(file.to_string_lossy().into(), i as u32 + 1), Path::new(""), most, tools).unwrap();
        if i == 0 {
            words_in(&img, tools).unwrap();
        }
        let t = Instant::now();
        let lines = words_in(&img, tools).unwrap();
        took += t.elapsed();
        lines.iter().for_each(|l| { all.push_str(&l.text); all.push(' ') });
    }
    let (found, sure) = right(&said.join("\n"), &all);
    println!("{most} pixels: {:.0} ms a page; {:.2}% of the words found, {:.2}% of those found are there", took.as_secs_f64() * 1e3 / said.len() as f64, found * 1e2, sure * 1e2);
}

fn photos(folder: &Path, tools: &Tools) {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).unwrap().flatten().map(|f| f.path()).filter(|p| p.is_file()).collect();
    files.sort();
    let time = |with: bool| {
        let t = Instant::now();
        let n: usize = files.iter().map(|f| text_of(&read_file(f, tools, &reading(with)).unwrap_or_default().parts).split_whitespace().count()).sum();
        (t.elapsed().as_secs_f64() * 1e3 / files.len().max(1) as f64, n)
    };
    time(true);
    println!("{} pictures: {:.0} ms each without their words, {:.0} ms with them ({} words)", files.len(), time(false).0, time(true).0, time(true).1);
}
