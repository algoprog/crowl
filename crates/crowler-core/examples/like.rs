//! How well things are found that are like another: of a test set in the way of BEIR, two texts that answer the same
//! question are taken to be alike.
//! cargo run --release -p crowler-core --example like -- SET_DIR VECTORS_DIR [so many texts]
//! VECTORS_DIR is made by `corpus` of crowler-embed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Instant;

use anyhow::Context;
use crowler_core::index::{Index, SAYS};
use crowler_core::query::Filter;
use crowler_core::{Config, Found, Kind, Part};
use serde_json::{Value, json};

/// Questions with more answers than this do not count.
const FEW: usize = 15;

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
    let most: usize = a.get(2).map_or(Ok(600), |n| n.parse())?;
    let dir = std::env::temp_dir().join(format!("crowler-like-{}", std::process::id()));
    let ix = Index::open(&dir, Config::default().patched(&json!({"indexing": {"passage": 100_000}, "ranking": {"variety": 0}}))?)?;
    ix.set_model("test", 768)?;
    let src = ix.source("files", "Files")?;
    let mut texts: HashMap<String, (String, String)> = HashMap::new();
    for d in lines(format!("{set}/corpus.jsonl"))?.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
        let mut f = Found::new(Kind::Document, s("_id"), s("title"));
        f.parts = vec![Part::text(s("text"))];
        ix.put(src, 1, f)?;
        texts.insert(s("_id"), (s("title"), s("text")));
    }
    while ix.write_words(5000)? > 0 {}
    let vectors: HashMap<String, Vec<f32>> = lines(format!("{vec}/docs.ids"))?.into_iter().zip(floats(&format!("{vec}/docs.f32"))?).collect();
    loop {
        let todo = ix.to_embed(2000, None)?;
        if todo.is_empty() {
            break;
        }
        ix.embedded(ix.turn(), &todo.iter().map(|t| (t.chunk.id, t.item.id, false, vectors.get(&t.item.ext).cloned())).collect::<Vec<_>>())?;
    }
    ix.tidy(&|| true)?;

    // what answers the same question, by question and by text
    let (mut answers, mut asked): (HashMap<String, BTreeSet<String>>, BTreeMap<String, BTreeSet<String>>) = Default::default();
    for part in ["test", "dev", "train"] {
        for l in lines(format!("{set}/qrels/{part}.tsv")).unwrap_or_default().iter().skip(1) {
            let c: Vec<&str> = l.split('\t').collect();
            if c[2] != "0" && texts.contains_key(c[1]) {
                answers.entry(c[0].into()).or_default().insert(c[1].into());
                asked.entry(c[1].into()).or_default().insert(c[0].into());
            }
        }
    }
    // what many texts answer says little of how alike they are
    answers.retain(|_, a| a.len() <= FEW);
    asked.values_mut().for_each(|qs| qs.retain(|q| answers.contains_key(q)));
    let of: Vec<(&String, BTreeSet<&String>)> = asked.iter().map(|(d, qs)| (d, qs.iter().flat_map(|q| &answers[q]).filter(|o| *o != d).collect())).filter(|(_, o): &(_, BTreeSet<_>)| !o.is_empty()).collect();
    let step = (of.len() / most).max(1);
    println!("{} texts, {} of them asked about, of which each has {:.0} others like it", texts.len(), of.len().div_ceil(step), of.iter().map(|o| o.1.len()).sum::<usize>() as f32 / of.len() as f32);
    let ids: HashMap<String, u32> = (1..).map_while(|i| ix.store.item(i).ok().flatten()).map(|i| (i.ext, i.id)).collect();
    let all = ix.vectors().context("there are no vectors")?;
    println!("{:<24}{:>9}{:>13}{:>12}{:>9}", "", "nDCG@10", "first right", "of 10 found", "ms");
    for by in ["words and meaning", "meaning alone", "words alone"] {
        let (mut ndcg, mut first, mut n, mut found, mut took) = (0.0, 0.0, 0.0f32, 0, vec![]);
        for (d, like) in of.iter().step_by(step) {
            let (id, t) = (ids[*d], Instant::now());
            let hits = match by {
                "words and meaning" => ix.similar(id, &Filter::default(), 10)?,
                _ => {
                    let chunks = ix.store.chunks_of(id, 0, SAYS as u32)?;
                    let known: Vec<Vec<f32>> = chunks.iter().filter_map(|c| all.vector(c.id)).collect();
                    let words: Vec<String> = chunks.into_iter().map(|c| c.text).collect();
                    let (title, words, known) = if by == "words alone" { (texts[*d].0.as_str(), words, vec![]) } else { ("", vec![], known) };
                    ix.like(title, &words, &known, Some(id), &Filter::default(), 10)?
                }
            };
            took.push(t.elapsed().as_secs_f32() * 1e3);
            let gain = |r: usize| 1.0 / (r as f32 + 2.0).log2();
            let best: f32 = (0..like.len().min(10)).map(gain).sum();
            ndcg += hits.iter().enumerate().filter(|(_, h)| like.contains(&h.item.ext)).map(|(r, _)| gain(r)).sum::<f32>() / best;
            found += hits.len();
            first += hits.first().is_some_and(|h| like.contains(&h.item.ext)) as u8 as f32;
            n += 1.0;
        }
        took.sort_by(f32::total_cmp);
        println!("{by:<24}{:>9.4}{:>11.1} %{:>12.1}{:>9.1}", ndcg / n, 100.0 * first / n, found as f32 / n, took[took.len() / 2]);
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
