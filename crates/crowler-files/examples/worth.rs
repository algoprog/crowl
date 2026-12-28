//! What Crowler would learn by meaning of a folder, and what it leaves to its words: `worth FOLDER… [--each]`.

use std::collections::BTreeMap;
use std::time::Instant;

use crowler_core::chunk::{self, Sizes};
use crowler_core::config::{AppSource, Config, Files};
use crowler_core::source::Tray;
use crowler_core::worth::{self, Passage};
use crowler_core::{Kind, Part};
use crowler_files::{FilesReader, Tools};

fn main() {
    let (flags, folders): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let (c, t) = (Config::default(), Instant::now());
    let mut all = Tray::new();
    let files = FilesReader::new(Files { folders, apps: false, ..Files::default() }, c.indexing.clone(), Tools::find(&[]).into());
    all.read(&files, &AppSource::default()).expect("the folder could not be read");
    let took = t.elapsed();
    // by kind: items, passages, those learned
    let mut by: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for f in all.items.values() {
        let kind = f.kind.unwrap_or(Kind::File);
        let pieces = chunk::pieces(f.parts.clone(), chunk::Form::of(kind, &f.mime), Sizes { most: c.indexing.passage, overlap: c.indexing.overlap, ..Sizes::default() });
        let of: Vec<Passage> = pieces.iter().map(|p| Passage { text: &p.text, place: &p.place, picture: p.media.is_some() }).collect();
        let n = worth::learned(kind, &f.title, &f.mime, &of, &c.indexing.learn).iter().filter(|l| **l).count();
        for k in [kind.id(), "all"] {
            let s = by.entry(k).or_default();
            *s = [s[0] + 1, s[1] + of.len(), s[2] + n];
        }
        if flags.iter().any(|f| f == "--each") && !of.is_empty() {
            println!("{n:5} of {:5}  {}", of.len(), f.ext);
        }
    }
    println!("{:10} {:>8} {:>9} {:>8}", "", "items", "passages", "learned");
    for (k, [items, passages, learned]) in by {
        println!("{k:10} {items:8} {passages:9} {learned:8}");
    }
    println!("read in {:.1} s; {} MB of text", took.as_secs_f32(), all.items.values().flat_map(|f| &f.parts).map(|p| match p { Part::Text { text, .. } => text.len(), Part::Picture { words, .. } => words.len() }).sum::<usize>() >> 20);
}
