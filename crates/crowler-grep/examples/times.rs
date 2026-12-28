//! How long greps take in a folder, with and without what was learned, beside another program such as ripgrep:
//!
//!     cargo run --release -p crowler-grep --example times -- FOLDER [-- rg]
//!
//! It only reads the folder. What is asked for stands below, one grep a line.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crowler_grep::{Asked, Greps, Said};

const ASKED: &[&[&str]] = &[
    &["-n", "PhantomData"],
    &["-n", "unsafe impl"],
    &["-l", "fn poll_next"],
    &["-n", "zstd_compress_block"],
    &["-n", "no_such_word_anywhere"],
    &["-n", "-i", "TODO: remove"],
    &["-n", "-w", "Waker"],
    &["-n", "fn (new|with)_capacity\\("],
    &["-n", "impl.*Iterator for"],
    &["-n", "-trust", "struct [A-Z]\\w+Error"],
    &["-n", "-g", "*.toml", "proc-macro = true"],
    &["-c", "[0-9]{4}-[0-9]{2}-[0-9]{2}"],
    &["-l", "."],
];

fn median(mut all: Vec<Duration>) -> f64 {
    all.sort();
    all[all.len() / 2].as_secs_f64() * 1000.0
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let folder = PathBuf::from(args.next().expect("a folder"));
    let other: Vec<String> = args.skip_while(|a| a == "--").collect();
    let times: usize = 5;
    let kept = tempfile::tempdir()?;
    let file = kept.path().join("grep.db");
    let ask = |a: &[&str]| match Asked::read(a.iter().map(|s| s.to_string()), true) {
        Ok(Said::Grep(a)) => *a,
        _ => panic!("{a:?}"),
    };
    let run = |g: &Greps, a: &Asked, here: &Path| {
        let (start, mut lines, mut first) = (Instant::now(), 0, None);
        let done = g.grep(a, here, None, &mut |p| {
            first.get_or_insert(start.elapsed());
            lines += p.text.iter().filter(|c| **c == b'\n').count();
            true
        });
        (start.elapsed(), lines, done.unwrap(), first)
    };

    let g = Greps::new(Some(&file), 1 << 30);
    let (t, _, done, _) = run(&g, &ask(ASKED[4]), &folder);
    println!("{} files. The first grep, which reads all: {:.0} ms; {:.1} MB of marks in memory, {:.1} MB on the disk", done.files, t.as_secs_f64() * 1000.0, g.room() as f64 / 1e6, std::fs::metadata(&file)?.len() as f64 / 1e6);
    let (t, ..) = run(&g, &ask(ASKED[4]), &folder);
    println!("the second: {:.0} ms", t.as_secs_f64() * 1000.0);
    drop(g);
    let g = Greps::new(Some(&file), 1 << 30);
    let (t, ..) = run(&g, &ask(ASKED[4]), &folder);
    println!("the first after a start: {:.0} ms", t.as_secs_f64() * 1000.0);

    println!("{:<44}{:>8}{:>9}{:>9}{:>9}{:>9}", "", "lines", "looked", "ms", "first", if other.is_empty() { "" } else { "other" });
    for args in ASKED {
        let a = ask(args);
        let (mut took, mut firsts, mut said) = (vec![], vec![], None);
        for _ in 0..times {
            let (t, lines, done, first) = run(&g, &a, &folder);
            took.push(t);
            firsts.push(first.unwrap_or(t));
            said = Some((lines, done));
        }
        let (lines, done) = said.unwrap();
        let theirs = (!other.is_empty()).then(|| {
            let all = (0..times.min(3)).map(|_| {
                let start = Instant::now();
                let o = Command::new(&other[0]).args(&other[1..]).args(*args).arg(".").current_dir(&folder).stdin(std::process::Stdio::null()).output().unwrap();
                let theirs = o.stdout.iter().filter(|c| **c == b'\n').count();
                if theirs != lines {
                    println!("  (the other found {theirs} lines)");
                }
                start.elapsed()
            });
            median(all.collect())
        });
        println!("{:<44}{lines:>8}{:>9}{:>9.1}{:>9.1}{:>9}", args.join(" "), done.looked_at, median(took), median(firsts), theirs.map_or(String::new(), |t| format!("{t:.0}")));
    }
    Ok(())
}
