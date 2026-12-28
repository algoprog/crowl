//! Writes what Crowler makes of documents as text, one file for each, to look at or to be scored:
//! `cargo run --release -p crowler-files --example clean -- FOLDER OUT`

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crowler_core::Part;
use crowler_core::config::Indexing;
use crowler_files::{Tools, read_file};

fn main() {
    crowler_files::serve_if_asked();
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [from, to] = &a[..] else {
        eprintln!("Which folder, and where to?");
        std::process::exit(2);
    };
    std::fs::create_dir_all(to).expect("the second folder cannot be made");
    let mut files: Vec<PathBuf> = std::fs::read_dir(from).expect("the folder cannot be read").flatten().map(|f| f.path()).filter(|p| p.is_file()).collect();
    files.sort();
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/pdfium");
    let mut tools = Tools::find(&[&dev]);
    // WORDS=system or the folder of a reader: also the words in pictures
    let words = std::env::var("WORDS").ok();
    tools.letters = words.as_ref().filter(|w| *w != "system").map(PathBuf::from);
    let (next, start) = (AtomicUsize::new(0), Instant::now());
    let took: Vec<Duration> = std::thread::scope(|s| {
        let all: Vec<_> = (0..4)
            .map(|_| {
                s.spawn(|| {
                    let mut took = vec![];
                    while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let t = Instant::now();
                        let r = read_file(f, &tools, &Indexing { read_pictures: words.is_some(), speed: "fast".into(), ..Default::default() }).unwrap_or_default();
                        took.push(t.elapsed());
                        let texts: Vec<&str> = r.parts.iter().filter_map(|p| if let Part::Text { text, .. } = p { Some(text.trim_end()) } else { None }).collect();
                        let name = format!("{}.md", f.file_stem().unwrap_or_default().to_string_lossy());
                        std::fs::write(to.join(name), texts.join("\n\n")).expect("the text cannot be written");
                        if let Some(w) = r.warning {
                            eprintln!("{}: {w}", f.display());
                        }
                    }
                    took
                })
            })
            .collect();
        all.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    });
    println!("{} files in {:.1} s, {:.1} ms each", took.len(), start.elapsed().as_secs_f32(), took.iter().sum::<Duration>().as_secs_f64() * 1e3 / took.len().max(1) as f64);
}
