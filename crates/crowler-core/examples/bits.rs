//! What is lost when vectors are kept in fewer bits, or with fewer numbers, measured on public test sets.
//! cargo run --release -p crowler-core --example bits -- SET_DIR VEC_DIR
//! SET_DIR has qrels/test.tsv; VEC_DIR has docs.f32, docs.ids, queries.f32, queries.ids (crowler-embed's example "corpus").
use std::collections::HashMap;

use crowler_core::vectors::{New, Only, Shape, Vectors};
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let floats = |f: &str| -> anyhow::Result<Vec<f32>> { Ok(std::fs::read(format!("{}/{f}", a[1]))?.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()) };
    let ids = |f: &str| -> anyhow::Result<Vec<String>> { Ok(std::fs::read_to_string(format!("{}/{f}", a[1]))?.lines().map(String::from).collect()) };
    let (docs, dids, queries, qids) = (floats("docs.f32")?, ids("docs.ids")?, floats("queries.f32")?, ids("queries.ids")?);
    let full = docs.len() / dids.len();
    let mut good: HashMap<String, HashMap<String, f32>> = HashMap::new();
    for l in std::fs::read_to_string(format!("{}/qrels/test.tsv", a[0]))?.lines().skip(1) {
        let f: Vec<&str> = l.split('\t').collect();
        good.entry(f[0].into()).or_default().insert(f[1].into(), f[2].parse()?);
    }
    // the truth: every vector whole, compared one by one
    let exact = |dims: usize| -> Vec<Vec<usize>> {
        let cut = |v: &[f32]| { let n = v[..dims].iter().map(|x| x * x).sum::<f32>().sqrt(); v[..dims].iter().map(|x| x / n).collect::<Vec<f32>>() };
        let d: Vec<Vec<f32>> = docs.chunks_exact(full).map(cut).collect();
        queries.par_chunks_exact(full).map(|q| {
            let q = cut(q);
            let mut s: Vec<(f32, usize)> = d.iter().enumerate().map(|(i, d)| (d.iter().zip(&q).map(|(a, b)| a * b).sum(), i)).collect();
            s.sort_by(|a, b| b.0.total_cmp(&a.0));
            s[..100].iter().map(|x| x.1).collect()
        }).collect()
    };
    let ndcg = |found: &[Vec<usize>]| -> f32 {
        found.iter().zip(&qids).map(|(f, q)| {
            let g = &good[q];
            let dcg: f32 = f.iter().take(10).enumerate().map(|(i, d)| g.get(&dids[*d]).copied().unwrap_or(0.0) / (i as f32 + 2.0).log2()).sum();
            let mut best: Vec<f32> = g.values().copied().collect();
            best.sort_by(|a, b| b.total_cmp(a));
            dcg / best.iter().take(10).enumerate().map(|(i, r)| r / (i as f32 + 2.0).log2()).sum::<f32>()
        }).sum::<f32>() / found.len() as f32
    };
    let truth = exact(full);
    let same = |found: &[Vec<usize>], n: usize| found.iter().zip(&truth).map(|(f, t)| t[..n].iter().filter(|d| f[..n].contains(d)).count()).sum::<usize>() as f32 / (n * found.len()) as f32;
    println!("{} passages, {} questions", dids.len(), qids.len());
    println!("{:28} {:>7} {:>9} {:>8} {:>8}", "kept as", "bytes", "nDCG@10", "same 10", "same 100");
    println!("{:28} {:>7} {:>9.4} {:>8.4} {:>8.4}", format!("{full} numbers, whole"), full * 4, ndcg(&truth), 1.0, 1.0);
    let tmp = std::env::temp_dir().join(format!("crowler-bits-{}", std::process::id()));
    for dims in [768, 512, 384, 256, 128] {
        if dims > full { continue }
        if dims < full {
            let f = exact(dims);
            println!("{:28} {:>7} {:>9.4} {:>8.4} {:>8.4}", format!("{dims} numbers, whole"), dims * 4, ndcg(&f), same(&f, 10), same(&f, 100));
        }
        for (bits, turned, quick) in [(8, true, false), (4, true, false), (4, true, true), (4, false, false), (3, true, false), (2, true, false), (2, true, true), (2, false, false), (1, true, false), (1, false, false)] {
            if (bits == 8 || bits == 3 || !turned) && dims != 768 { continue }
            let shape = Shape { dims, bits, turned };
            let (v, _) = Vectors::open(&tmp, "x", shape, &|_| (0, 0))?;
            v.put(&docs.chunks_exact(full).enumerate().map(|(i, x)| New { chunk: i as u64 + 1, item: i as u32, picture: false, src: 0, kind: 0, vector: x }).collect::<Vec<_>>())?;
            let f: Vec<Vec<usize>> = queries.chunks_exact(full).map(|q| v.search(q, 100, quick, &Only::ALL).texts.iter().map(|h| h.item as usize).collect()).collect();
            println!("{:28} {:>7} {:>9.4} {:>8.4} {:>8.4}", format!("{dims} x {bits} bits{}{}", if turned { "" } else { ", not turned" }, if quick { ", quick" } else { "" }), shape.bytes(), ndcg(&f), same(&f, 10), same(&f, 100));
            drop(v);
        }
    }
    std::fs::remove_dir_all(&tmp)?;
    Ok(())
}
