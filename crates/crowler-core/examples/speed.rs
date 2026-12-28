//! How long a search by meaning takes among very many vectors, how many of the nearest it finds, and how much work it is.
//! cargo run --release -p crowler-core --example speed -- ROWS [BITS] [SET_DIR]
//! The vectors are made up: points around subjects, as passages are. With a folder they are those of a real set, one
//! after the other as half floats: docs.f16 and queries.f16, with docs.ids and queries.ids (docs/bench/README.md says
//! where from). KEEP=folder keeps them there, and uses them again; NEWEST=n leaves so many unsorted; NEAR=1 only
//! looks near the question.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crowler_core::vectors::{Found, New, Only, Shape, Vectors};
use half::f16;
use rand::{Rng, SeedableRng, rngs::SmallRng};
use rayon::prelude::*;

const DIMS: usize = 768;

fn some(rng: &mut SmallRng) -> Vec<f32> {
    (0..DIMS).map(|_| rng.random::<f32>() + rng.random::<f32>() - 1.0).collect()
}
fn sum(parts: &[(f32, &[f32])]) -> Vec<f32> {
    (0..DIMS).map(|i| parts.iter().map(|(w, p)| w * p[i]).sum()).collect()
}

/// Passages share a common part (as real ones do), then a field, a subject, and what is their own.
struct MadeUp {
    common: Vec<f32>,
    fields: Vec<Vec<f32>>,
}
impl MadeUp {
    fn row(&self, seed: u64, subject: u64, own: f32) -> Vec<f32> {
        let of = |x: u64| some(&mut SmallRng::seed_from_u64(x));
        sum(&[(0.6, &self.common), (0.7, &self.fields[subject as usize % self.fields.len()]), (0.8, &of(subject << 20 | 1)), (own, &of(seed << 20 | 2))])
    }
}
struct Floats {
    all: memmap2::Mmap,
    dims: usize,
    rows: usize,
}
impl Floats {
    fn open(set: &str, name: &str) -> anyhow::Result<Floats> {
        let rows = std::fs::read_to_string(format!("{set}/{name}.ids"))?.lines().count();
        let all = unsafe { memmap2::Mmap::map(&std::fs::File::open(format!("{set}/{name}.f16"))?)? };
        Ok(Floats { dims: all.len() / 2 / rows, all, rows })
    }
    fn row(&self, i: usize) -> Vec<f32> {
        self.all[i * self.dims * 2..(i + 1) * self.dims * 2].chunks_exact(2).map(|x| f16::from_le_bytes([x[0], x[1]]).to_f32()).collect()
    }
}

/// How much the processor worked for this program, in millions of cycles (elsewhere than on a Mac in milliseconds):
/// unlike the time that passed, it hardly depends on what else runs.
fn worked() -> f64 {
    #[cfg(target_os = "macos")]
    unsafe {
        let mut r: libc::rusage_info_v4 = std::mem::zeroed();
        libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut r).cast());
        r.ri_cycles as f64 / 1e6
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    unsafe {
        let mut u: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut u);
        [u.ru_utime, u.ru_stime].iter().map(|t| t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3).sum()
    }
    #[cfg(not(unix))]
    0.0
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n = |i: usize, or: usize| a.get(i).and_then(|x| x.parse().ok()).unwrap_or(or);
    let var = |name: &str| std::env::var(name).ok();
    let (rows, bits) = (n(0, 1_000_000), n(1, 2));
    let set = a.get(2).map(|s| Ok::<_, anyhow::Error>((Floats::open(s, "docs")?, Floats::open(s, "queries")?))).transpose()?;
    let mut rng = SmallRng::seed_from_u64(1);
    let made = MadeUp { common: some(&mut rng), fields: (0..60).map(|_| some(&mut rng)).collect() };
    let row = |i: usize| set.as_ref().map_or_else(|| made.row(i as u64 + 1000, (i % (rows / 40 + 1)) as u64, 1.0), |(d, _)| d.row(i * (d.rows / rows)));
    let ask: Vec<Vec<f32>> = (0..200).into_par_iter().map(|i| set.as_ref().map_or_else(|| made.row(1 << 40 | i as u64, i as u64 * 7919 % (rows as u64 / 40 + 1), 1.4), |(_, q)| q.row(i * (q.rows / 200)))).collect();

    let shape = Shape::new(ask[0].len(), bits);
    let dir = var("KEEP").map_or_else(|| std::env::temp_dir().join(format!("crowler-speed-{}", std::process::id())), Into::into);
    let (v, _) = Vectors::open(&dir, "x", shape, &|_| (0, 0))?;
    let t = Instant::now();
    for from in (v.len()..rows).step_by(20_000) {
        let made: Vec<Vec<f32>> = (from..(from + 20_000).min(rows)).into_par_iter().map(row).collect();
        v.put(&made.iter().enumerate().map(|(i, x)| New { chunk: (from + i) as u64 + 1, item: (from + i) as u32, picture: false, src: (from + i) as u16 % 10, kind: 0, vector: x }).collect::<Vec<_>>())?;
    }
    v.flush()?;
    println!("{rows} vectors of {} numbers in {bits} bits: {:.0} MB, filled in {:.0} s", shape.dims, (rows * shape.bytes()) as f64 / 1e6, t.elapsed().as_secs_f32());
    let newest = var("NEWEST").and_then(|n| n.parse().ok()).unwrap_or(0);
    let (t, w) = (Instant::now(), worked());
    while v.sort(newest.max(rows / 8), true, &|| true)? {}
    if v.sorted().is_empty() || newest == 0 {
        while v.sort(0, true, &|| true)? {}
    }
    println!("sorted in {:.1} s, {:.0} thousand cycles of work for each · {:?} rows and lists", t.elapsed().as_secs_f32(), (worked() - w) / rows as f64 * 1e3, v.sorted());

    let tenth: Vec<bool> = (0..10).map(|s| s == 3).collect();
    let few = |i: u32| i.is_multiple_of(1000);
    let ways = [("all", Only::ALL), ("a tenth by source", Only { sources: Some(&tenth), ..Only::ALL }), ("one in a thousand", Only { item: Some(&few), ..Only::ALL })];
    for (name, only) in ways {
        let mut kept: Vec<Found> = vec![];
        for quick in [false, true].into_iter().skip(var("NEAR").is_some() as usize) {
            v.search(&ask[0], 300, quick, &only);
            let w = worked();
            let mut took: Vec<f32> = vec![];
            let mut found = vec![];
            for q in &ask {
                let t = Instant::now();
                found.push(v.search(q, 300, quick, &only));
                took.push(t.elapsed().as_secs_f32() * 1e3);
            }
            let work = (worked() - w) / ask.len() as f64;
            took.sort_by(f32::total_cmp);
            let same = |n: usize| {
                let both = || kept.iter().zip(&found).map(|(a, b)| (&a.texts[..n.min(a.texts.len())], &b.texts));
                both().map(|(a, b)| a.iter().filter(|h| b.contains(h)).count()).sum::<usize>() as f32 / both().map(|x| x.0.len()).sum::<usize>().max(1) as f32
            };
            println!("{name:<18} {} {:>6.2} ms ({:.2} the slowest twentieth), {work:>6.2} million cycles{}", if quick { "near ones" } else { "all rows " }, took[100], took[190], if quick { format!(" · finds of the nearest 10 {:.3}, 100 {:.3}, 300 {:.3}", same(10), same(100), same(300)) } else { String::new() });
            if !quick {
                kept = found;
            }
        }
    }
    for threads in [1, 16] {
        let (next, t) = (AtomicUsize::new(0), Instant::now());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while t.elapsed() < Duration::from_secs(2) {
                        v.search(&ask[next.fetch_add(1, Ordering::Relaxed) % ask.len()], 300, true, &Only::ALL);
                    }
                });
            }
        });
        println!("{threads} at once: {:.0} a second", next.load(Ordering::Relaxed) as f64 / t.elapsed().as_secs_f64());
    }
    // as if the machine had just been started: nothing of it is in memory
    #[cfg(target_os = "macos")]
    {
        let forget = || {
            for f in std::fs::read_dir(v.dir()).into_iter().flatten().flatten() {
                if let Ok(m) = std::fs::File::open(f.path()).and_then(|f| unsafe { memmap2::Mmap::map(&f) }) {
                    unsafe { libc::msync(m.as_ptr().cast_mut().cast(), m.len(), libc::MS_INVALIDATE) };
                }
            }
        };
        let mut took: Vec<f32> = ask.iter().take(40).map(|q| { forget(); let t = Instant::now(); v.search(q, 300, true, &Only::ALL); t.elapsed().as_secs_f32() * 1e3 }).collect();
        took.sort_by(f32::total_cmp);
        println!("read from the disk each time: {:.1} ms ({:.1} the slowest)", took[20], took[39]);
    }
    drop(v);
    if var("KEEP").is_none() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}
