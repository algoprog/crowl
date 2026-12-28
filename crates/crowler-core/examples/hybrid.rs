//! Puts a BEIR-style test set through the whole index and scores what comes back: by words, by meaning, and both.
//! cargo run --release -p crowler-core --example hybrid -- SET_DIR VECTORS_DIR [settings as JSON]...
//! VECTORS_DIR is made by `corpus` of crowler-embed. Each further argument is one more way to rank, tried after the usual three.
//! With LEFT=0.5, half of the texts are left to their words, and what was asked for among these is also scored by itself.

use std::collections::HashMap;
use std::time::Instant;

use crowler_core::index::{Index, Request};
use crowler_core::{Config, Found, Kind, Part};
use serde_json::{Value, json};

fn floats(f: &str) -> anyhow::Result<Vec<Vec<f32>>> {
    let b = std::fs::read(f)?;
    let all: Vec<f32> = b.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect();
    Ok(all.chunks_exact(768).map(<[f32]>::to_vec).collect())
}
fn lines(f: String) -> anyhow::Result<Vec<String>> {
    Ok(std::fs::read_to_string(f)?.lines().map(String::from).collect())
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (set, vec) = (&a[0], &a[1]);
    let read = |f: &str| -> anyhow::Result<Vec<Value>> { Ok(lines(format!("{set}/{f}"))?.iter().filter_map(|l| serde_json::from_str(l).ok()).collect()) };
    let dir = std::env::temp_dir().join(format!("crowler-hybrid-{}", std::process::id()));
    // each text whole, as its vector was made
    let plain = Config::default().patched(&json!({"indexing": {"passage": 100_000}, "ranking": {"variety": 0}}))?;
    let ix = Index::open(&dir, plain.clone())?;
    ix.set_model("test", 768)?;
    let src = ix.source("files", "Files")?;
    let part: f32 = std::env::var("LEFT").ok().and_then(|p| p.parse().ok()).unwrap_or(0.0);
    let left = |id: &str| (crowler_core::model::hash64(&[id]) % 1000) as f32 / 1000.0 < part;
    let t = Instant::now();
    for d in read("corpus.jsonl")? {
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        let mut f = Found::new(Kind::Document, s("_id"), s("title"));
        f.parts = vec![Part::text(s("text"))];
        f.words_only = left(&f.ext);
        ix.put(src, 1, f)?;
    }
    let kept = t.elapsed();
    while ix.write_words(5000)? > 0 {}
    ix.rest()?;
    let worded = t.elapsed() - kept;
    let vectors: HashMap<String, Vec<f32>> = lines(format!("{vec}/docs.ids"))?.into_iter().zip(floats(&format!("{vec}/docs.f32"))?).collect();
    loop {
        let todo = ix.to_embed(2000, None)?;
        if todo.is_empty() {
            break;
        }
        ix.embedded(ix.turn(), &todo.iter().map(|t| (t.chunk.id, t.item.id, false, vectors.get(&t.item.ext).cloned())).collect::<Vec<_>>())?;
    }
    let t = Instant::now();
    ix.tidy(&|| true)?;
    let size = ix.size();
    println!("{} items · kept in {:.1} s, words in {:.1} s, tidied in {:.1} s · on the disk: texts {} KB, words {} KB, vectors {} KB", ix.items(), kept.as_secs_f32(), worded.as_secs_f32(), t.elapsed().as_secs_f32(), size[0] / 1024, size[1] / 1024, size[2] / 1024);

    let mut right: HashMap<String, HashMap<String, f32>> = HashMap::new();
    for l in lines(format!("{set}/qrels/test.tsv"))?.iter().skip(1) {
        let x: Vec<&str> = l.split('\t').collect();
        right.entry(x[0].into()).or_default().insert(x[1].into(), x[2].parse()?);
    }
    let texts: HashMap<String, String> = read("queries.jsonl")?.iter().map(|q| (q["_id"].as_str().unwrap_or_default().to_string(), q["text"].as_str().unwrap_or_default().to_string())).collect();
    let asked: Vec<(String, Vec<f32>)> = lines(format!("{vec}/queries.ids"))?.into_iter().zip(floats(&format!("{vec}/queries.f32"))?).collect();

    let mut ways = vec![("words".to_string(), json!({"ranking": {"meaning": 0}})), ("meaning".into(), json!({"ranking": {"words": 0}})), ("both".into(), json!({}))];
    for w in &a[2..] {
        ways.push((w.clone(), serde_json::from_str(w)?));
    }
    for (name, patch) in ways {
        ix.set_config(plain.patched(&patch)?)?;
        let (mut ndcg, mut first, mut in_ten, mut took, mut steps) = (0.0, 0.0, 0.0, vec![], [0f32; 3]);
        let mut of_left = vec![];
        for (id, v) in &asked {
            let want = &right[id];
            let t = Instant::now();
            let r = ix.search(&Request { text: texts[id].clone(), limit: 10, ..Default::default() }, Some(v))?;
            took.push(t.elapsed().as_secs_f32() * 1e3);
            steps.iter_mut().zip(r.took).for_each(|(s, t)| *s += t / asked.len() as f32);
            let gain = |rel: f32, at: usize| (2f32.powf(rel) - 1.0) / (at as f32 + 2.0).log2();
            let got: f32 = r.results.iter().enumerate().map(|(i, h)| gain(want.get(&h.item.ext).copied().unwrap_or(0.0), i)).sum();
            let mut best: Vec<f32> = want.values().copied().collect();
            best.sort_by(|a, b| b.total_cmp(a));
            let ideal: f32 = best.iter().take(10).enumerate().map(|(i, r)| gain(*r, i)).sum();
            ndcg += got / ideal;
            if want.keys().all(|k| left(k)) {
                of_left.push(got / ideal);
            }
            let good = |h: &crowler_core::index::Hit| want.get(&h.item.ext).is_some_and(|r| *r > 0.0);
            first += r.results.first().is_some_and(good) as u32 as f32;
            in_ten += r.results.iter().filter(|h| good(h)).count() as f32 / want.values().filter(|r| **r > 0.0).count().min(10) as f32;
        }
        took.sort_by(f32::total_cmp);
        let n = asked.len() as f32;
        println!("{name:<10} nDCG@10 {:.4} · right first {:.1}% · recall@10 {:.1}% · {:.1} ms (slowest twentieth {:.1}; words {:.1}, meaning {:.1}, ordering {:.1})", ndcg / n, first / n * 100.0, in_ten / n * 100.0, took[took.len() / 2], took[took.len() * 95 / 100], steps[0], steps[1], steps[2]);
        if !of_left.is_empty() {
            println!("{:<10} nDCG@10 {:.4} of the {} questions for texts left to their words, {:.4} of the others", "", of_left.iter().sum::<f32>() / of_left.len() as f32, of_left.len(), (ndcg - of_left.iter().sum::<f32>()) / (n - of_left.len() as f32).max(1.0));
        }
    }
    drop(ix);
    if std::env::var_os("KEEP").is_some() {
        println!("kept in {}", dir.display());
    } else {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}
