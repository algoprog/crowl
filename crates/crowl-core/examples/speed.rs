//! How long a comparison with many vectors takes, and whether the quick first look still finds the same.
//! cargo run --release -p crowl-core --example speed -- [ROWS] [BITS]
//! The vectors are made up: points around subjects, as passages are.
use std::time::Instant;

use crowl_core::vectors::{New, Shape, Vectors};
use rand::{Rng, SeedableRng, rngs::SmallRng};
use rayon::prelude::*;

const DIMS: usize = 768;

fn some(rng: &mut SmallRng) -> Vec<f32> {
    (0..DIMS).map(|_| rng.random::<f32>() + rng.random::<f32>() - 1.0).collect()
}

fn main() -> anyhow::Result<()> {
    let a: Vec<usize> = std::env::args().skip(1).filter_map(|x| x.parse().ok()).collect();
    let (rows, bits) = (a.first().copied().unwrap_or(1_000_000), a.get(1).copied().unwrap_or(4));
    let shape = Shape::new(DIMS, bits);
    let tmp = std::env::temp_dir().join(format!("crowl-speed-{}", std::process::id()));
    let (v, _) = Vectors::open(&tmp, "x", shape)?;
    let mut rng = SmallRng::seed_from_u64(1);
    // passages share a common part (as real ones do), then a field, a subject, and what is their own
    let common = some(&mut rng);
    let fields: Vec<Vec<f32>> = (0..60).map(|_| some(&mut rng)).collect();
    let subjects: Vec<(usize, Vec<f32>)> = (0..rows / 40 + 1).map(|i| (i % 60, some(&mut rng))).collect();
    let make = |seed: u64, subject: usize, own: f32| -> Vec<f32> {
        let (f, s) = &subjects[subject % subjects.len()];
        let own_part = some(&mut SmallRng::seed_from_u64(seed));
        (0..DIMS).map(|i| 0.6 * common[i] + 0.7 * fields[*f][i] + 0.8 * s[i] + own * own_part[i]).collect()
    };
    let t = Instant::now();
    for part in 0..rows.div_ceil(20_000) {
        let from = part * 20_000;
        let made: Vec<Vec<f32>> = (from..(from + 20_000).min(rows)).into_par_iter().map(|i| make(i as u64 + 10, i, 1.0)).collect();
        v.put(&made.iter().enumerate().map(|(i, x)| New { chunk: (from + i) as u64 + 1, item: (from + i) as u32, picture: false, vector: x }).collect::<Vec<_>>())?;
    }
    v.flush()?;
    println!("{rows} vectors of {DIMS} numbers in {bits} bits: {:.0} MB, filled in {:.0} s", (rows * shape.bytes()) as f64 / 1e6, t.elapsed().as_secs_f32());
    let ask: Vec<Vec<f32>> = (0..40).map(|i| make(1 << 40 | i as u64, i * 7919, 1.4)).collect();
    let mut kept: Vec<Vec<u32>> = vec![];
    for quick in [false, true] {
        v.search(&ask[0], 300, quick, &|_| true);
        let mut took: Vec<f32> = vec![];
        let (mut same10, mut same100) = (0, 0);
        for (i, q) in ask.iter().enumerate() {
            let t = Instant::now();
            let f = v.search(q, 300, quick, &|_| true);
            took.push(t.elapsed().as_secs_f32() * 1e3);
            let got: Vec<u32> = f.texts.iter().map(|h| h.item).collect();
            if quick {
                same10 += got[..10].iter().filter(|x| kept[i][..10].contains(x)).count();
                same100 += got[..100].iter().filter(|x| kept[i][..100].contains(x)).count();
            } else {
                kept.push(got);
            }
        }
        took.sort_by(f32::total_cmp);
        println!("{}: {:.1} ms (median), {:.1} ms (slowest){}", if quick { "quick first look" } else { "all bits of all " }, took[20], took[39], if quick { format!("; same first 10: {:.3}, same first 100: {:.3}", same10 as f32 / 400.0, same100 as f32 / 4000.0) } else { String::new() });
    }
    // with a filter that lets one in ten through
    let t = Instant::now();
    for q in &ask {
        v.search(q, 300, true, &|i| i % 10 == 0);
    }
    println!("quick, a tenth let through: {:.1} ms", t.elapsed().as_secs_f32() * 1e3 / 40.0);
    drop(v);
    std::fs::remove_dir_all(&tmp)?;
    Ok(())
}
