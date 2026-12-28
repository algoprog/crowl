//! Embeds what a JSON file lists and writes the vectors, for tools/bench to compare with other runtimes.
//! cargo run --release -p crowler-embed --example dump -- model.gguf vision.gguf in.json out.json
//! in: {"texts": {"name": "text"}, "pictures": {"name": "path"}}
//! CROWLER_PICTURE_TOKENS sets how finely pictures are looked at (640 when unset). CROWLER_BEFORE is put before each.
use std::time::Instant;

use crowler_embed::{Detail, Options, Weights};
use serde_json::{Map, Value, json};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let input: Value = serde_json::from_str(&std::fs::read_to_string(&a[2])?)?;
    let t = Instant::now();
    let weights = Weights::load(Options::new(&a[0]).vision(&a[1]))?;
    let mut e = weights.embedder(true)?;
    e.text("Query: warm up")?;
    eprintln!("loaded in {:.1} s", t.elapsed().as_secs_f32());

    let (mut out, empty) = (Map::new(), Map::new());
    let texts = input["texts"].as_object().unwrap_or(&empty);
    let all: Vec<&str> = texts.values().filter_map(Value::as_str).collect();
    let t = Instant::now();
    for (k, v) in texts.keys().zip(e.texts(&all)?) {
        out.insert(k.clone(), json!(v));
    }
    let batch = t.elapsed().as_secs_f32() * 1e3 / all.len().max(1) as f32;
    let mut one: Vec<f32> = vec![];
    for q in all.iter().filter(|q| q.starts_with("Query: ")) {
        let t = Instant::now();
        e.text(q)?;
        one.push(t.elapsed().as_secs_f32() * 1e3);
    }
    one.sort_by(f32::total_cmp);

    let detail = std::env::var("CROWLER_PICTURE_TOKENS").ok().and_then(|n| n.parse().ok()).map_or(Detail::Photo, Detail::Tokens);
    let mut took = vec![];
    for (k, v) in input["pictures"].as_object().unwrap_or(&empty) {
        let img = image::open(v.as_str().unwrap_or_default())?.to_rgb8();
        let t = Instant::now();
        out.insert(k.clone(), json!(e.picture(&img, &std::env::var("CROWLER_BEFORE").unwrap_or_default(), "", detail)?));
        took.push(t.elapsed().as_secs_f32() * 1e3);
    }
    let long = "The quick brown fox jumps over the lazy dog while the band plays on. ".repeat(26);
    let many: Vec<String> = (0..48).map(|i| format!("Document: {i} {long}")).collect();
    let n = e.count_tokens(&many[0]);
    let t = Instant::now();
    e.texts(&many)?;
    let per_s = many.len() as f32 / t.elapsed().as_secs_f32();
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    eprintln!("one query {:.1} ms · short texts in passes {batch:.1} ms each · picture {:.0} ms · {n}-token passages {per_s:.1}/s", one.get(one.len() / 2).copied().unwrap_or(0.0), mean(&took));
    std::fs::write(&a[3], serde_json::to_string(&out)?)?;
    Ok(())
}
