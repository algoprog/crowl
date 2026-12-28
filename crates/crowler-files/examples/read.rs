//! Shows what is read from a file, or from each file of a folder:
//! `cargo run --release -p crowler-files --example read -- <file or folder>`

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use crowler_core::Part;
use crowler_core::config::{AppSource, Files, Indexing};
use crowler_core::source::Tray;
use crowler_files::{FilesReader, Read, Tools, read_file};

fn main() {
    // the same program reads the documents, apart from this one
    crowler_files::serve_if_asked();
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("Which file or folder?");
        std::process::exit(2);
    };
    let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/pdfium");
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let tools = Arc::new(Tools::find(&[&beside, &dev]));
    if tools.pdfium.is_none() {
        eprintln!("(no pdfium: PDFs are found by name only)");
    }
    if path.is_file() {
        let t = Instant::now();
        match read_file(&path, &tools, &Indexing::default()) {
            Ok(r) => show(&r, t),
            Err(e) => eprintln!("{e:#}"),
        }
        return;
    }
    let cfg = Files { folders: vec![path.to_string_lossy().into_owned()], apps: false, ..Default::default() };
    let reader = FilesReader::new(cfg, Indexing::default(), tools);
    let mut tray = Tray::new();
    let t = Instant::now();
    let done = tray.read(&reader, &AppSource::default());
    let first = t.elapsed();
    for (path, f) in &tray.items {
        let chars: usize = f.parts.iter().map(|p| if let Part::Text { text, .. } = p { text.len() } else { 0 }).sum();
        let pics = f.parts.iter().filter(|p| matches!(p, Part::Picture { .. })).count();
        println!("{:<9} {:>9} B of text {:>3} pictures  {path}", f.kind.map_or("", |k| k.id()), chars, pics);
    }
    for w in &tray.warnings {
        println!("! {w}");
    }
    let t = Instant::now();
    let _ = tray.read(&reader, &AppSource::default());
    println!("{} things in {first:.2?} ({done:?}); again, {} of them the same, in {:.2?}", tray.items.len(), tray.same.len(), t.elapsed());
}

fn show(r: &Read, t: Instant) {
    println!("{} ({}) in {:.1?}", r.kind.map_or("nothing", |k| k.label()), r.mime, t.elapsed());
    for (k, v) in [("title", &r.title), ("author", &r.author)] {
        if !v.is_empty() {
            println!("{k}: {v}");
        }
    }
    if !r.people.is_empty() {
        println!("people: {}", r.people.join(", "));
    }
    if let Some(c) = r.created {
        println!("made: {c} ms");
    }
    for (k, v) in &r.extra {
        println!("{k}: {v}");
    }
    for p in &r.parts {
        match p {
            Part::Text { text, place } => println!("- [{place}] {} characters: {}", text.chars().count(), text.split_whitespace().take(14).collect::<Vec<_>>().join(" ")),
            Part::Picture { media, place, words, page } => println!("- [{place}] picture{} {}: {}", if *page { " (a page)" } else { "" }, media.code(), words.split_whitespace().take(14).collect::<Vec<_>>().join(" ")),
        }
    }
    if let Some(w) = &r.warning {
        println!("! {w}");
    }
}
