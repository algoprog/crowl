//! Fills an index with very many real passages and measures all that could grow slower with their number.
//! cargo run --release -p crowler-core --example scale -- fill SET_DIR INDEX_DIR ROWS
//! cargo run --release -p crowler-core --example scale -- tidy SET_DIR INDEX_DIR
//! cargo run --release -p crowler-core --example scale -- ask SET_DIR INDEX_DIR [QUESTIONS] [settings as JSON]
//! When ROWS are more than the set has, the others are put together from two of its passages each.
//! SET_DIR holds corpus.jsonl, queries.jsonl and qrels/test.tsv as BEIR has them, docs.ids and queries.ids, and the
//! vectors one after the other as half floats, docs.f16 and queries.f16 (docs/bench/README.md says where from).

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crowler_core::index::{Index, Request};
use crowler_core::model::hash64;
use crowler_core::{Config, Found, Group, Kind, Part, now};
use half::f16;
use rayon::prelude::*;
use serde_json::{Value, json};

struct Floats {
    all: memmap2::Mmap,
    dims: usize,
}
impl Floats {
    fn open(file: &str, rows: usize) -> anyhow::Result<Floats> {
        let all = unsafe { memmap2::Mmap::map(&std::fs::File::open(file)?)? };
        Ok(Floats { dims: all.len() / 2 / rows.max(1), all })
    }
    fn row(&self, i: usize) -> Vec<f32> {
        self.all[i * self.dims * 2..(i + 1) * self.dims * 2].chunks_exact(2).map(|x| f16::from_le_bytes([x[0], x[1]]).to_f32()).collect()
    }
}

/// The passages of a set, and beyond them as many as are wanted, each put together from two of the set.
struct Passages {
    all: memmap2::Mmap,
    /// Where each begins.
    at: Vec<usize>,
    vectors: Floats,
}
impl Passages {
    fn open(set: &str) -> anyhow::Result<Passages> {
        let all = unsafe { memmap2::Mmap::map(&std::fs::File::open(format!("{set}/corpus.jsonl"))?)? };
        let mut at = vec![0];
        at.extend(all.iter().enumerate().filter(|(_, b)| **b == b'\n').map(|(i, _)| i + 1).filter(|i| *i < all.len()));
        Ok(Passages { vectors: Floats::open(&format!("{set}/docs.f16"), at.len())?, all, at })
    }
    fn of(&self, i: usize) -> (usize, Option<usize>) {
        let n = self.at.len();
        (i % n, (i >= n).then(|| hash64(&["other", &i.to_string()]) as usize % n))
    }
    fn one(&self, i: usize) -> anyhow::Result<[String; 2]> {
        let d: Value = serde_json::Deserializer::from_slice(&self.all[self.at[i]..]).into_iter().next().unwrap_or(Ok(Value::Null))?;
        Ok(["title", "text"].map(|k| d[k].as_str().unwrap_or_default().to_string()))
    }
    fn title_and_text(&self, i: usize) -> anyhow::Result<[String; 2]> {
        let (a, b) = self.of(i);
        let [title, mut text] = self.one(a)?;
        if let Some(b) = b {
            let half = |t: &str| t[..t.len() / 2 + (t.len() / 2..t.len()).take_while(|i| !t.is_char_boundary(*i)).count()].rfind(' ').unwrap_or(0);
            text.truncate(half(&text));
            let other = self.one(b)?[1].clone();
            text += &other[half(&other)..];
        }
        Ok([title, text])
    }
    fn vector(&self, i: usize) -> Vec<f32> {
        let (a, b) = self.of(i);
        let mut v = self.vectors.row(a);
        if let Some(b) = b {
            v.iter_mut().zip(self.vectors.row(b)).for_each(|(x, y)| *x = 0.6 * *x + 0.4 * y);
        }
        v
    }
}

fn lines(f: String) -> anyhow::Result<Vec<String>> {
    Ok(std::fs::read_to_string(f)?.lines().map(String::from).collect())
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}
/// Megabytes that are this program's own, and with the files it has open in memory.
fn memory() -> String {
    #[cfg(target_os = "macos")]
    unsafe {
        let mut r: libc::rusage_info_v4 = std::mem::zeroed();
        libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut r).cast());
        format!("{:.0} MB of its own, {:.0} MB with the files it reads", r.ri_phys_footprint as f64 / 1e6, r.ri_resident_size as f64 / 1e6)
    }
    #[cfg(not(target_os = "macos"))]
    std::fs::read_to_string("/proc/self/status").unwrap_or_default().lines().filter(|l| l.starts_with("RssAnon") || l.starts_with("VmRSS")).collect::<Vec<_>>().join(", ")
}
/// What this program did so far: megabytes it read from the disk and wrote there, and how much the processor worked for
/// it, in millions of instructions and of cycles (elsewhere than on a Mac in milliseconds). Unlike the time that passed,
/// the instructions hardly depend on what else runs.
#[derive(Clone, Copy, Default)]
struct Done {
    read: f64,
    written: f64,
    worked: [f64; 2],
}
impl Done {
    fn now() -> Done {
        #[cfg(target_os = "macos")]
        unsafe {
            let mut r: libc::rusage_info_v4 = std::mem::zeroed();
            libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut r).cast());
            Done { read: r.ri_diskio_bytesread as f64 / 1e6, written: r.ri_diskio_byteswritten as f64 / 1e6, worked: [r.ri_instructions, r.ri_cycles].map(|n| n as f64 / 1e6) }
        }
        #[cfg(target_os = "linux")]
        unsafe {
            let mut u: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_SELF, &mut u);
            let io = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
            let [read, written] = ["read_bytes: ", "write_bytes: "].map(|what| io.lines().find_map(|l| l.strip_prefix(what)?.parse::<f64>().ok()).unwrap_or(0.0) / 1e6);
            Done { read, written, worked: [[u.ru_utime, u.ru_stime].iter().map(|t| t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3).sum(), 0.0] }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        Done::default()
    }
    /// Since then, for each of `n`.
    fn each(self, n: f64) -> Done {
        let now = Done::now();
        Done { read: (now.read - self.read) / n, written: (now.written - self.written) / n, worked: [0, 1].map(|i| (now.worked[i] - self.worked[i]) / n) }
    }
    fn work(&self) -> String {
        let [a, b] = self.worked;
        if cfg!(target_os = "macos") { format!("{a:.1} million instructions, {b:.1} million cycles") } else { format!("{a:.1} ms of the processor") }
    }
    /// The same with what was written.
    fn all(&self) -> String {
        format!("{}, {:.1} KB written", self.work(), self.written * 1e3)
    }
}
/// Lets the system forget what it holds of these files in memory.
fn forget(dir: &Path) -> anyhow::Result<()> {
    for f in std::fs::read_dir(dir)? {
        let p = f?.path();
        if p.is_dir() {
            forget(&p)?;
            continue;
        }
        #[cfg(target_os = "macos")]
        {
            let map = unsafe { memmap2::Mmap::map(&std::fs::File::open(&p)?) };
            if let Ok(map) = map && !map.is_empty() {
                unsafe { libc::msync(map.as_ptr().cast_mut().cast(), map.len(), libc::MS_INVALIDATE) };
            }
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            unsafe { libc::posix_fadvise(std::fs::File::open(&p)?.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        }
    }
    Ok(())
}
/// A made-up name, the same each time.
fn name(of: u64) -> String {
    const A: [&str; 16] = ["zor", "qua", "vex", "blen", "krip", "mool", "drax", "plin", "gurn", "swib", "trov", "yelk", "frun", "chos", "wamp", "jib"];
    let mut s: String = (0..3).map(|i| A[(of >> (i * 4)) as usize % 16]).collect();
    s[..1].make_ascii_uppercase();
    s
}

/// Items that are kept together, about as many as Crowler's readers hand in at once.
const LOT: usize = 200;

fn fill(set: &str, dir: &Path, rows: usize) -> anyhow::Result<()> {
    let ix = Index::open(dir, Config::default())?;
    let docs = Passages::open(set)?;
    ix.set_model("test", docs.vectors.dims)?;
    let sources = [ix.source("files", "Files")?, ix.source("mail", "Mail")?, ix.source("notes", "Notes")?];
    let (t, start, w, had) = (Instant::now(), now(), Done::now(), ix.items());
    let one = |i: usize| -> anyhow::Result<(usize, Found)> {
        let [title, text] = docs.title_and_text(i)?;
        let h = hash64(&[&i.to_string()]);
        let (kind, src) = [(Kind::Document, 0), (Kind::Document, 0), (Kind::Document, 0), (Kind::Mail, 1), (Kind::Note, 2)][(h % 5) as usize];
        let mut f = Found::new(kind, i.to_string(), title);
        f.place = name(h >> 8 & 0x7ff);
        f.author = format!("{} {}", name(h >> 20 & 0x3f), name(h >> 26 & 0x1f));
        f.people = vec![f.author.clone()];
        // over ten years, more of the last ones
        f.modified = Some(start - (((h >> 32) as f64 / u32::MAX as f64).powi(2) * 3650.0 * 86_400_000.0) as i64);
        f.parts = vec![Part::text(text)];
        Ok((src, f))
    };
    // some were kept of the last lot when this was cut off
    for from in (had / LOT * LOT..rows).step_by(LOT) {
        let mut lots = [vec![], vec![], vec![]];
        for (src, f) in (from..(from + LOT).min(rows)).into_par_iter().map(one).collect::<anyhow::Result<Vec<_>>>()? {
            lots[src].push(f);
        }
        for (src, lot) in sources.iter().zip(lots) {
            ix.put_all(*src, 1, lot)?;
        }
        if from % 100_000 == 0 && from > had {
            println!("{from} kept, {:.0} s", t.elapsed().as_secs_f32());
        }
    }
    let kept = t.elapsed();
    let each = w.each(rows.saturating_sub(had).max(1) as f64);
    println!("kept in {:.0} s, for each {} · {}", kept.as_secs_f32(), each.all(), memory());
    let w = Done::now();
    let mut words = 0;
    loop {
        let n = ix.write_words(2000)?;
        words += n;
        if n == 0 {
            break;
        }
    }
    ix.rest()?;
    let worded = t.elapsed() - kept;
    println!("{words} worded in {:.0} s, for each {} · {}", worded.as_secs_f32(), w.each(words.max(1) as f64).all(), memory());
    let w = Done::now();
    let mut learned = 0;
    loop {
        let todo = ix.to_embed(4000, Some(false))?;
        if todo.is_empty() {
            break;
        }
        learned += todo.len();
        ix.embedded(ix.turn(), &todo.par_iter().map(|t| (t.chunk.id, t.item.id, false, t.item.ext.parse().ok().map(|i| docs.vector(i)))).collect::<Vec<_>>())?;
    }
    println!("{learned} learned in {:.0} s, for each {} · {}", (t.elapsed() - worded - kept).as_secs_f32(), w.each(learned.max(1) as f64).all(), memory());
    let (t, w) = (Instant::now(), Done::now());
    ix.tidy(&|| true)?;
    println!("tidied in {:.0} s, for each {} · {}", t.elapsed().as_secs_f32(), w.each(rows as f64).all(), memory());
    Ok(())
}

fn half(v: &mut [f64]) -> String {
    v.sort_by(f64::total_cmp);
    if v.is_empty() { "-".into() } else { format!("{:.1} ms ({:.1})", v[v.len() / 2], v[v.len() * 95 / 100]) }
}

fn ask(set: &str, dir: &Path, most: usize, patch: &Value) -> anyhow::Result<()> {
    // before anything else has warmed up
    let begun = memory();
    let t = Instant::now();
    let config = Config::default().patched(patch)?;
    let ix = Index::open(dir, config.clone())?;
    let opened = ms(t);
    let asked = lines(format!("{set}/queries.ids"))?;
    let vectors = Floats::open(&format!("{set}/queries.f16"), asked.len())?;
    ix.set_model("test", vectors.dims)?;
    println!("opened in {opened:.0} ms, its vectors in {:.0} ms · before: {begun} · now: {}", ms(t) - opened, memory());
    let time = |what: &str, f: &dyn Fn() -> String| {
        let t = Instant::now();
        let said = f();
        let first = ms(t);
        let w = Done::now();
        let mut all: Vec<f64> = (0..5).map(|_| { let t = Instant::now(); f(); ms(t) }).collect();
        println!("  {what:<28} {} · {} · at first {first:.1} ms{}", half(&mut all), w.each(5.0).work(), if said.is_empty() { String::new() } else { format!(" · {said}") });
    };
    println!("what the window asks for all the time, middle time (slowest twentieth):");
    time("how many items", &|| ix.items().to_string());
    time("how many of each kind", &|| format!("{} rows", ix.store.counts().map_or(0, |c| c.len())));
    time("what waits", &|| format!("{:?}", ix.store.waiting().unwrap_or_default()));
    time("room on the disk", &|| format!("{:?} MB", ix.size().map(|s| s / 1_000_000)));
    time("what to label next", &|| format!("{} items", ix.store.to_label(64).map_or(0, |c| c.len())));
    time("lifts worked out again", &|| { ix.refresh_lifts(); String::new() });

    let texts: HashMap<String, String> = lines(format!("{set}/queries.jsonl"))?.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|q| (q["_id"].as_str().unwrap_or_default().to_string(), q["text"].as_str().unwrap_or_default().to_string())).collect();
    let questions: Vec<(&str, Vec<f32>)> = asked.iter().enumerate().take(most).map(|(i, q)| (texts[q].as_str(), vectors.row(i))).collect();
    let plain = |q: &str| Request { text: q.to_string(), limit: 40, ..Default::default() };
    let typing = |text: String| Request { text, typing: true, limit: 40, ..Default::default() };
    let longest = |q: &str| q.split(' ').max_by_key(|w| w.len()).unwrap_or(q).chars().collect::<Vec<char>>();
    const MANY: usize = 200;
    const FEW: usize = 20;
    /// What is asked for with the question of that number.
    type Asked<'a> = &'a (dyn Fn(&str, usize) -> Request + Sync);
    // how many questions, whether by meaning too, and whether also with nothing of the index in memory
    let ways: [(&str, usize, bool, bool, Asked); 12] = [
        ("words", MANY, false, true, &|q, _| plain(q)),
        ("words and meaning", MANY, true, true, &|q, _| plain(q)),
        ("the first three letters", MANY, false, false, &|q, _| typing(longest(q).iter().take(3).collect())),
        ("one letter", FEW, false, false, &|q, _| typing(q.chars().take(1).collect())),
        ("the last word still typed", MANY, false, false, &|q, _| typing(q.chars().take(q.chars().count() * 3 / 4).collect())),
        ("a slip", MANY, false, false, &|q, _| { let mut w = longest(q); let m = w.len() / 2; if m > 0 { w.swap(m - 1, m); } plain(&w.iter().collect::<String>()) }),
        ("only mail", FEW, true, true, &|q, _| { let mut r = plain(q); r.filter.groups = vec![Group::Mail]; r }),
        ("only of last week", FEW, true, true, &|q, _| { let mut r = plain(q); r.filter.after = Some(now() - 7 * 86_400_000); r }),
        ("only of one of 2000 people", FEW, true, true, &|q, i| { let mut r = plain(q); r.filter.people = vec![format!("{} {}", name(i as u64 & 0x3f), name(i as u64 >> 1 & 0x1f))]; r }),
        ("only of one place", FEW, true, true, &|q, i| { let mut r = plain(q); r.filter.places = vec![name(i as u64)]; r }),
        ("nothing typed", FEW, false, false, &|_, _| plain("")),
        ("nothing typed, only mail", FEW, false, false, &|_, _| { let mut r = plain(""); r.filter.groups = vec![Group::Mail]; r }),
    ];
    println!("one search after the other, asked twice and the second time counted: middle time (slowest twentieth)");
    for (what, n, by_meaning, _, make) in &ways {
        for second in [false, true] {
            let (mut all, mut words, mut near, mut found, w) = (vec![], vec![], vec![], 0, Done::now());
            for (i, (q, v)) in questions.iter().enumerate().take(*n) {
                let t = Instant::now();
                let a = ix.search(&make(q, i), by_meaning.then_some(v.as_slice()))?;
                all.push(ms(t));
                words.push(a.took[0] as f64);
                near.push(a.took[1] as f64);
                found += a.results.len();
            }
            if second {
                let n = all.len() as f64;
                let w = w.each(n);
                println!("  {what:<28} {:<20} words {:<18} meaning {:<18} {}, {:.0} results, {:.1} MB read", half(&mut all), half(&mut words), half(&mut near), w.work(), found as f64 / n, w.read);
            }
        }
    }
    for second in [false, true] {
        let (mut all, w) = (vec![], Done::now());
        for i in 0..FEW as u32 {
            let t = Instant::now();
            ix.similar(i * 97 + 1, &Default::default(), 20)?;
            all.push(ms(t));
        }
        if second {
            println!("  {:<28} {:<20} {}", "more like one", half(&mut all), w.each(FEW as f64).work());
        }
    }

    // many at once: how many get done
    for (what, by_meaning) in [("words and meaning", true), ("words", false)] {
        let ask = |i: usize| {
            let (q, v) = &questions[i % MANY.min(questions.len())];
            ix.search(&plain(q), by_meaning.then_some(v.as_slice())).ok();
        };
        (0..MANY).for_each(ask);
        let (next, t) = (AtomicUsize::new(0), Instant::now());
        std::thread::scope(|s| {
            for _ in 0..16 {
                s.spawn(|| {
                    while t.elapsed() < Duration::from_secs(4) {
                        ask(next.fetch_add(1, Ordering::Relaxed));
                    }
                });
            }
        });
        println!("sixteen at once, {what}: {:.0} a second", next.load(Ordering::Relaxed) as f64 / t.elapsed().as_secs_f64());
    }

    println!("with nothing of the index in memory:");
    for (what, n, by_meaning, _, make) in ways.iter().filter(|w| w.3) {
        let (mut all, w) = (vec![], Done::now());
        for (i, (q, v)) in questions.iter().enumerate().take((*n).min(2 * FEW)) {
            forget(dir)?;
            let t = Instant::now();
            ix.search(&make(q, i), by_meaning.then_some(v.as_slice()))?;
            all.push(ms(t));
        }
        println!("  {what:<28} {:<20} {:.1} MB read", half(&mut all), w.each(all.len() as f64).read);
    }
    println!("memory: {}", memory());

    // how good it is: use, age and place left out, which the set knows nothing of
    let number: HashMap<String, usize> = BufReader::new(std::fs::File::open(format!("{set}/docs.ids"))?).lines().enumerate().filter_map(|(i, l)| Some((l.ok()?, i))).collect();
    let mut right: HashMap<String, Vec<String>> = HashMap::new();
    for l in lines(format!("{set}/qrels/test.tsv"))?.iter().skip(1) {
        let x: Vec<&str> = l.split('\t').collect();
        right.entry(x[0].into()).or_default().push(number.get(x[1]).map_or(String::new(), |n| n.to_string()));
    }
    for (what, more) in [("words", json!({"meaning": 0})), ("meaning", json!({"words": 0})), ("both", json!({}))] {
        let mut r = json!({"ranking": {"used": 0, "fresh": 0, "variety": 0}});
        r["ranking"].as_object_mut().into_iter().for_each(|o| o.extend(more.as_object().cloned().unwrap_or_default()));
        ix.set_config(config.patched(&r)?)?;
        let t = Instant::now();
        let next = AtomicUsize::new(0);
        let scores = parking_lot::Mutex::new(vec![]);
        let some = || {
            while let Some((id, (q, v))) = { let i = next.fetch_add(1, Ordering::Relaxed); asked.get(i).zip(questions.get(i)) } {
                let want = &right[id];
                let a = ix.search(&Request { text: q.to_string(), limit: 10, ..Default::default() }, Some(v)).map(|a| a.results).unwrap_or_default();
                let gain = |at: usize| 1.0 / (at as f64 + 2.0).log2();
                let hits: Vec<usize> = a.iter().enumerate().filter(|(_, h)| want.contains(&h.item.ext)).map(|x| x.0).collect();
                scores.lock().push((hits.iter().map(|i| gain(*i)).sum::<f64>() / (0..want.len().min(10)).map(gain).sum::<f64>(), hits.len() as f64 / want.len().min(10) as f64));
            }
        };
        std::thread::scope(|s| (0..8).for_each(|_| _ = s.spawn(some)));
        let scores: Vec<(f64, f64)> = scores.into_inner();
        let n = scores.len() as f64;
        println!("{what:<8} nDCG@10 {:.4} · recall@10 {:.1}% · {} questions in {:.1} s", scores.iter().map(|s| s.0).sum::<f64>() / n, scores.iter().map(|s| s.1).sum::<f64>() / n * 100.0, scores.len(), t.elapsed().as_secs_f32());
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize, or: usize| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(or);
    match a.first().map(String::as_str) {
        Some("fill") => fill(&a[1], Path::new(&a[2]), n(3, 1_000_000)),
        Some("tidy") => {
            let ix = Index::open(Path::new(&a[2]), Config::default())?;
            ix.set_model("test", Floats::open(&format!("{}/queries.f16", a[1]), lines(format!("{}/queries.ids", a[1]))?.len())?.dims)?;
            let (t, w) = (Instant::now(), Done::now());
            ix.tidy(&|| true)?;
            println!("tidied in {:.0} s, {} · {}", t.elapsed().as_secs_f32(), w.each(1.0).work(), memory());
            Ok(())
        }
        _ => ask(&a[1], Path::new(&a[2]), n(3, 1000), &a.get(4).map_or(Ok(json!({})), |p| serde_json::from_str(p))?),
    }
}
