//! Writes web pages as Markdown, one file for each, to look at or to be scored, and beside it what each says for programs
//! to read, where it says something:
//! `cargo run --release -p crowler-page --example pages -- FOLDER OUT`

use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let a: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [from, to] = &a[..] else {
        eprintln!("Which folder, and where to?");
        std::process::exit(2);
    };
    std::fs::create_dir_all(to).expect("the second folder cannot be made");
    let mut files: Vec<PathBuf> = std::fs::read_dir(from).expect("the folder cannot be read").flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "html")).collect();
    files.sort();
    let (mut took, mut bytes) = (Duration::ZERO, 0);
    for f in &files {
        let html = String::from_utf8_lossy(&std::fs::read(f).expect("a page cannot be read")).into_owned();
        // the address a page came from may stand beside it
        let at = std::fs::read_to_string(f.with_extension("url")).ok().and_then(|u| u.trim().parse().ok()).unwrap_or_else(|| "https://example.com/".parse().expect("an address"));
        let t = Instant::now();
        let p = crowler_page::read(&html, &at);
        took += t.elapsed();
        bytes += html.len();
        let text: Vec<&str> = p.parts.iter().map(|(_, t)| t.as_str()).collect();
        std::fs::write(to.join(f.with_extension("md").file_name().expect("a name")), text.join("\n\n")).expect("the text cannot be written");
        if !p.details.things.is_empty() {
            let all = serde_json::json!({"facts": p.details.facts, "shown": crowler_page::shown_details(&p.details.things, &text.join("\n")), "things": p.details.things});
            std::fs::write(to.join(f.with_extension("json").file_name().expect("a name")), format!("{all:#}")).expect("what it says of itself cannot be written");
        }
    }
    println!("{} pages, {} MB, in {:.1} s: {:.2} ms each", files.len(), bytes >> 20, took.as_secs_f32(), took.as_secs_f64() * 1e3 / files.len().max(1) as f64);
}
