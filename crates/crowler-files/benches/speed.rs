//! How fast files are walked and read, on made-up ones. One part at a time, or several:
//! `cargo bench -p crowler-files --bench speed -- text pdf sheet photo keep words walk 500000`
//! or on a folder that is there: `... -- in <folder>`

#[path = "../tests/make/mod.rs"]
mod make;

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use crowler_core::config::{AppSource, Files, Indexing};
use crowler_core::source::{Reader, Sink};
use crowler_core::{Found, Media, Millis};
use crowler_files::{FilesReader, Tools, look, marks, read_file, small, to_keep, webp, words_in};
use make::*;
use rayon::prelude::*;

/// What an index would remember, and nothing more, so that the walk is measured and not the index.
#[derive(Default)]
struct Count {
    known: HashMap<Box<str>, Box<str>>,
    cursor: String,
    put: usize,
    same: usize,
    text: usize,
    warned: usize,
}

impl Sink for Count {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.known.get(ext).map(|v| v.to_string())
    }
    fn put(&mut self, f: Found) -> anyhow::Result<()> {
        self.put += 1;
        self.text += f.parts.iter().map(|p| if let crowler_core::Part::Text { text, .. } = p { text.len() } else { 0 }).sum::<usize>();
        self.known.insert(f.ext.into(), f.version.into());
        Ok(())
    }
    fn same(&mut self, _: &str) {
        self.same += 1;
    }
    fn gone(&mut self, ext: &str) {
        self.known.remove(ext);
    }
    fn uses(&mut self, _: &str, _: u32, _: Option<Millis>) {}
    fn cursor(&self) -> String {
        self.cursor.clone()
    }
    fn set_cursor(&mut self, c: &str) {
        self.cursor = c.into();
    }
    fn keep(&mut self, name: &str, _: &[u8]) -> anyhow::Result<Media> {
        Ok(Media::Kept(name.into()))
    }
    fn stop(&self) -> bool {
        false
    }
    fn progress(&mut self, _: u64, _: u64) {}
    fn warn(&mut self, _: String) {
        self.warned += 1;
    }
}

fn reader(root: &Path, speed: &str) -> FilesReader {
    let files = Files { folders: vec![root.to_string_lossy().into()], apps: false, ..Default::default() };
    let ix = Indexing { speed: speed.into(), ..Default::default() };
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/pdfium");
    FilesReader::new(files, ix, Tools::find(&[&dev]).into())
}

fn walk(root: &Path, speed: &str, what: &str) {
    let r = reader(root, speed);
    let mut c = Count::default();
    for pass in ["first pass", "nothing changed"] {
        (c.put, c.same) = (0, 0);
        let t = Instant::now();
        r.read(&AppSource::default(), &mut c).unwrap();
        let s = t.elapsed().as_secs_f64();
        let n = c.put + c.same;
        println!("{what}, {speed}, {pass}: {} new, {} the same, {} warnings in {s:.2} s = {:.0} a second", c.put, c.same, c.warned, n as f64 / s);
    }
}

/// The middle and the best of some runs, in milliseconds.
fn time(what: &str, runs: usize, mut f: impl FnMut()) {
    let mut v: Vec<f64> = (0..runs).map(|_| { let t = Instant::now(); f(); t.elapsed().as_secs_f64() * 1000.0 }).collect();
    v.sort_by(f64::total_cmp);
    println!("{what}: {:.1} ms (best {:.1})", v[runs / 2], v[0]);
}

fn grain(img: &mut image::RgbImage) {
    img.enumerate_pixels_mut().for_each(|(x, y, p)| {
        let g = (noise((y as u64) << 32 | x as u64) % 17) as i16 - 8;
        p.0 = p.0.map(|c| (c as i16 + g).clamp(0, 255) as u8);
    });
}

fn main() {
    crowler_files::serve_if_asked();
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let on = |s: &str| args.is_empty() || args.iter().any(|a| a == s);
    if let Some(f) = args.iter().position(|a| a == "in").and_then(|i| args.get(i + 1)) {
        ["fast", "normal", "gentle"].iter().for_each(|s| walk(Path::new(f), s, "this folder"));
        return;
    }
    let d = tempfile::Builder::new().prefix("crowler-speed").tempdir().unwrap();
    let d = d.path();
    let media = |p: &Path| Media::File(p.to_string_lossy().into());
    if on("text") {
        let root = d.join("text");
        let t = Instant::now();
        let body = LETTER.join("\n").repeat(3);
        (0..5_000usize).into_par_iter().for_each(|i| {
            let f = root.join(format!("{}/{}", i / 400, i / 20 % 20));
            std::fs::create_dir_all(&f).unwrap();
            std::fs::write(f.join(format!("note {i}.txt")), format!("Note {i}\n{body}")).unwrap();
        });
        println!("(made in {:.1?})", t.elapsed());
        for speed in ["fast", "normal", "gentle"] {
            walk(&root, speed, &format!("5,000 text files of {} bytes", body.len()));
        }
    }
    if on("pdf") {
        let f = d.join("a.pdf");
        std::fs::write(&f, pdf(&(0..300).map(|_| lines(11.0, 80.0, &LETTER.repeat(4)[..40])).collect::<Vec<_>>())).unwrap();
        let ix = Indexing::default();
        let t = tools();
        time("a PDF of 300 pages, 40 lines each, in this process", 5, || drop(read_file(&f, &t, &ix).unwrap()));
        time("a page of it drawn, 1024 on its long side", 9, || drop(look(&Media::PdfPage(f.to_string_lossy().into(), 7), d, 1024, &t).unwrap()));
        let m = Media::PdfPage(f.to_string_lossy().into(), 7);
        let w = ["harbour".to_string(), "wall".into(), "eur".into()];
        println!("({} marks on that page)", marks(&m, d, &w, &t).unwrap().len());
        time("words marked on it, in this process", 9, || drop(marks(&m, d, &w, &t).unwrap()));
        let new = || Tools::find(&[&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/pdfium")]);
        let apart = new();
        time("the same, in a helper", 9, || drop(marks(&m, d, &w, &apart).unwrap()));
        time("the same, in a helper that has to be started", 5, || drop(marks(&m, d, &w, &new()).unwrap()));
        read_file(&f, &apart, &Indexing { speed: "gentle".into(), ..Default::default() }).unwrap();
        time("the same, after reading at the gentle speed", 9, || drop(marks(&m, d, &w, &apart).unwrap()));
        let img = look(&m, d, 2400, &t).unwrap();
        let scan = d.join("scan.pdf");
        std::fs::write(&scan, pdf(&[vec![Ink::Photo(jpeg(&img), img.width(), img.height(), [0.0, 0.0, 595.0, 842.0])]])).unwrap();
        let m = Media::PdfPage(scan.to_string_lossy().into(), 1);
        println!("({} marks on it as a scan)", marks(&m, d, &w, &t).unwrap().len());
        time("words marked on it as a scan", 5, || drop(marks(&m, d, &w, &t).unwrap()));
        let root = d.join("pdfs");
        std::fs::create_dir_all(&root).unwrap();
        (0..24).for_each(|i| { std::fs::copy(&f, root.join(format!("{i}.pdf"))).unwrap(); });
        walk(&root, "normal", "24 such PDFs (7,200 pages), read apart");
    }
    if on("sheet") {
        let rows = (0..200_000).map(|i| vec![format!("{i}"), format!("Customer {}", i % 977), format!("{}", noise(i) % 10_000), "open".to_string()]).collect();
        let f = d.join("a.xlsx");
        std::fs::write(&f, xlsx(&[("Orders", rows)])).unwrap();
        let (t, ix) = (tools(), Indexing::default());
        time("a sheet of 200,000 rows", 3, || drop(read_file(&f, &t, &ix).unwrap()));
    }
    if on("photo") {
        // grain as a camera has it, so that decoding has as much to do
        let mut img = photo(4032, 3024);
        grain(&mut img);
        let j = d.join("a.jpg");
        std::fs::write(&j, with_exif(&jpeg(&img), 6)).unwrap();
        let mut all = vec![("JPEG", j.clone())];
        let h = d.join("a.heic");
        if std::process::Command::new("/usr/bin/sips").args(["-s", "format", "heic"]).arg(&j).arg("--out").arg(&h).output().is_ok_and(|o| o.status.success()) {
            all.push(("HEIC", h));
        }
        let apart = Tools::find(&[]);
        for (name, f) in &all {
            let mb = std::fs::metadata(f).unwrap().len() as f64 / 1e6;
            for most in [336, 800, 1600] {
                time(&format!("a 12-megapixel {name} ({mb:.1} MB) at {most}"), 15, || drop(look(&media(f), d, most, &tools()).unwrap()));
                time("the same, in a helper", 15, || drop(look(&media(f), d, most, &apart).unwrap()));
            }
            time("a wall of forty at 336, in helpers", 5, || (0..40).into_par_iter().for_each(|_| drop(look(&media(f), d, 336, &apart).unwrap())));
        }
        time("the first one, in a helper that has to be started", 9, || drop(look(&media(&j), d, 336, &Tools::find(&[])).unwrap()));
        if args.iter().any(|a| a == "only") {
            return;
        }
        // sizes say something only of real photos: the free ones of the project
        let mut real: Vec<_> = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../images")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect();
        real.sort();
        // some of them as large as a phone takes them, with the grain of a camera
        let mut large = [("JPEG", vec![]), ("HEIC", vec![])];
        for (i, p) in real.iter().step_by(5).enumerate() {
            let mut img = look(&media(p), d, 4096, &tools()).map(|i| image::DynamicImage::ImageRgb8(i).resize_to_fill(4032, 3024, image::imageops::FilterType::Triangle).into_rgb8()).unwrap();
            grain(&mut img);
            let (j, h) = (d.join(format!("{i}.jpg")), d.join(format!("{i}.heic")));
            std::fs::write(&j, jpeg(&img)).unwrap();
            if std::process::Command::new("/usr/bin/sips").args(["-s", "format", "heic"]).arg(&j).arg("--out").arg(&h).output().is_ok_and(|o| o.status.success()) {
                large[1].1.push(h);
            }
            large[0].1.push(j);
        }
        for (name, all) in large.iter().filter(|l| !l.1.is_empty()) {
            let n = all.len() as f64;
            let kb = all.iter().map(|f| small(&media(f), d, 360, &tools()).unwrap().len()).sum::<usize>() as f64 / 1000.0 / n;
            let mut v: Vec<f64> = (0..5).flat_map(|_| all).map(|f| { let t = Instant::now(); drop(small(&media(f), d, 360, &tools()).unwrap()); t.elapsed().as_secs_f64() * 1000.0 }).collect();
            v.sort_by(f64::total_cmp);
            println!("{n} photos of 12 megapixels ({name}), each as a small WebP of 360: {kb:.1} KB, {:.1} ms (best {:.1})", v[v.len() / 2], v[0]);
        }
        for most in [360, 1100] {
            let all: Vec<_> = real.iter().filter_map(|p| look(&media(p), d, most, &tools()).ok()).filter(|i| i.width().max(i.height()) >= most.min(1000)).collect();
            if all.is_empty() {
                continue;
            }
            let mean = |f: &dyn Fn(&image::RgbImage) -> usize| all.iter().map(f).sum::<usize>() as f64 / 1000.0 / all.len() as f64;
            let quality = |q: u8| move |i: &image::RgbImage| { let mut v = vec![]; image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, q).encode_image(i).unwrap(); v.len() };
            println!("{} real photos at {most}: {:.1} KB each as WebP at 72, {:.1} KB as JPEG at 80", all.len(), mean(&|i| webp(i, 72.0).len()), mean(&quality(80)));
        }
    }
    if on("keep") {
        let t = tools();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../images");
        let real: Vec<Vec<u8>> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).map(|p| std::fs::read(p).unwrap()).collect();
        let kept: Vec<Vec<u8>> = real.iter().filter_map(|b| to_keep(b, &t)).collect();
        let mb = |v: &[Vec<u8>]| v.iter().map(Vec::len).sum::<usize>() as f64 / 1e6;
        let again = kept.iter().filter(|b| to_keep(b, &t).is_some()).count();
        println!("{} of {} real photos kept smaller, {:.1} MB of {:.1}; {again} of them would change a second time", kept.len(), real.len(), mb(&kept), mb(&real));
        let dense = kept.iter().map(|b| { let (w, h) = size_of_webp(b); b.len() as f64 / (w * h) as f64 }).fold(0.0, f64::max);
        println!("(at most {dense:.3} bytes to a pixel)");
        let mut img = photo(4032, 3024);
        grain(&mut img);
        let j = jpeg(&img);
        time("a 12-megapixel JPEG made ready to be kept", 9, || drop(to_keep(&j, &t)));
        if let Some(b) = kept.first() {
            time("one that is small already", 9, || drop(to_keep(b, &t)));
        }
    }
    if on("words") {
        let mut ink = vec![Ink::Draw("1 1 1 rg 0 0 1440 900 re f 0.1 0.1 0.12 rg\n".into())];
        for (i, l) in LETTER.iter().cycle().take(76).enumerate() {
            let (col, row) = (i / 38, i % 38);
            ink.push(Ink::Words(12.0, 40.0 + col as f32 * 700.0, 40.0 + row as f32 * 22.0, l.to_string()));
        }
        if let Some(img) = page_picture((1440.0, 900.0), ink, 2880) {
            let n: usize = words_in(&img, &tools()).unwrap().iter().map(|l| l.text.split_whitespace().count()).sum();
            time(&format!("the words of a full screenshot, {} by {}, {n} words", img.width(), img.height()), 5, || drop(words_in(&img, &tools()).unwrap()));
        }
    }
    if let Some(n) = args.iter().position(|a| a == "walk").map(|i| args.get(i + 1).and_then(|n| n.parse().ok()).unwrap_or(100_000usize)) {
        let root = d.join("tree");
        let t = Instant::now();
        (0..n / 20).into_par_iter().for_each(|k| {
            let f = root.join(format!("{}/{}/{}", k / 900, k / 30 % 30, k % 30));
            std::fs::create_dir_all(&f).unwrap();
            (0..20).for_each(|i| drop(std::fs::File::create(f.join(format!("file {k} {i}.dat"))).unwrap()));
        });
        println!("(made {n} empty files in {:.0?})", t.elapsed());
        std::thread::sleep(Duration::from_secs(1));
        walk(&root, "normal", &format!("{n} files found by name"));
    }
}
