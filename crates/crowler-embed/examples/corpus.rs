//! Embeds a BEIR-style test set (corpus.jsonl, queries.jsonl, qrels/test.tsv) for tools/bench.
//! cargo run --release -p crowler-embed --example corpus -- model.gguf SET_DIR OUT_DIR [vision.gguf]
//! A line of the corpus may name a "picture" (a path) in place of a text, with the words "before" (else
//! "Document: ") and "after" it. CROWLER_PICTURE_TOKENS sets how finely pictures are looked at (640 when unset). With
//! CROWLER_CPU set, the graphics chip is left alone.
//! Writes docs.f32 and queries.f32 (one unit vector after the other) with docs.ids and queries.ids.
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::time::Instant;

use crowler_embed::{Detail, Options, Weights};
use serde_json::Value;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, out) = (&a[1], &a[2]);
    std::fs::create_dir_all(out)?;
    let read = |f: &str| -> anyhow::Result<Vec<Value>> { Ok(std::fs::read_to_string(format!("{dir}/{f}"))?.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()) };
    let judged: HashSet<String> = std::fs::read_to_string(format!("{dir}/qrels/test.tsv"))?.lines().skip(1).filter_map(|l| l.split('\t').next().map(String::from)).collect();
    let mut o = Options::new(&a[0]);
    o.pass_texts = 32;
    o.gpu = std::env::var_os("CROWLER_CPU").is_none();
    if let Some(v) = a.get(3) {
        o = o.vision(v);
    }
    let mut e = Weights::load(o)?.embedder(false)?;
    let detail = std::env::var("CROWLER_PICTURE_TOKENS").ok().and_then(|n| n.parse().ok()).map_or(Detail::Photo, Detail::Tokens);
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let queries: Vec<(String, String)> = read("queries.jsonl")?.iter().filter(|q| judged.contains(&text(q, "_id"))).map(|q| (text(q, "_id"), format!("Query: {}", text(q, "text")))).collect();
    let corpus = read("corpus.jsonl")?;
    let pictures: HashMap<String, &Value> = corpus.iter().filter(|d| d["picture"].is_string()).map(|d| (text(d, "_id"), d)).collect();
    let docs: Vec<(String, String)> = corpus.iter().map(|d| (text(d, "_id"), format!("Document: {}\n{}", text(d, "title"), text(d, "text")))).collect();
    for (name, list) in [("queries", queries), ("docs", docs)] {
        let t = Instant::now();
        let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{out}/{name}.f32"))?);
        for (i, part) in list.chunks(256).enumerate() {
            let look = |x: &(String, String)| -> anyhow::Result<Vec<f32>> {
                let d = pictures[&x.0];
                e.picture(&image::open(text(d, "picture"))?.to_rgb8(), d["before"].as_str().unwrap_or("Document: "), d["after"].as_str().unwrap_or(""), detail)
            };
            let made = if name == "docs" && pictures.contains_key(&part[0].0) {
                part.iter().map(look).collect::<anyhow::Result<Vec<_>>>()?
            } else {
                e.texts(&part.iter().map(|x| x.1.as_str()).collect::<Vec<_>>())?
            };
            for v in made {
                for x in v {
                    f.write_all(&x.to_le_bytes())?;
                }
            }
            eprintln!("{name} {}/{}", (i * 256 + part.len()), list.len());
        }
        std::fs::write(format!("{out}/{name}.ids"), list.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join("\n"))?;
        eprintln!("{name}: {} in {:.0} s", list.len(), t.elapsed().as_secs_f32());
    }
    Ok(())
}
