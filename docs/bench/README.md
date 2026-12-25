# Measurements

On a Mac with an M2 Pro (10 cores, 16 GB), 24 and 25 December 2026, while other programs kept many of its cores busy.

| File | What it shows |
| --- | --- |
| `hybrid.txt` | How good and how quick searching is: by words, by meaning, and by both |
| `bits-….txt` | What is lost when vectors are kept in fewer bits, or with fewer numbers |
| `embedding.txt`, `picture-budget.txt` | The model in 4 bits beside the original, and how finely it looks at pictures |
| `speed.txt` | One comparison with very many vectors |
| `folder.txt` | A folder of text files, from the first look to the search |
| `idle.txt` | What Crowl uses while it waits |

How long passages of a long document should be (`indexing.passage`) has not been measured yet.

## The test sets

- **SciFact** (5,183 articles, 300 questions) and **NFCorpus** (3,633 articles, 323 questions), both from
  [BEIR](https://github.com/beir-cellar/beir): `https://public.ukp.informatik.tu-darmstadt.de/thakur/BEIR/datasets/`, then
  `scifact.zip` or `nfcorpus.zip`.
- **Flickr**: [1,000 photos with captions](https://huggingface.co/datasets/nlphuji/flickr_1k_test_image_text_retrieval).
  Two captions of each photo are the questions. The set has to be written the way BEIR does it: each photo is a line of
  `corpus.jsonl` with an `_id` and a `picture` (its path), each caption a line of `queries.jsonl` with an `_id` and a
  `text`, and `qrels/test.tsv` says which belong together.

## Measuring again

```sh
cargo run --release -p crowl-embed --example corpus -- MODEL.gguf SET VECTORS [VISION.gguf]   # first: a set's vectors
cargo run --release -p crowl-core --example hybrid -- SET VECTORS
cargo run --release -p crowl-core --example bits -- SET VECTORS
cargo run --release -p crowl-core --example speed -- ROWS BITS
cargo bench -p crowl-files --bench speed                    # reading files and pictures
node tools/bench/folder.mts 35000 SCIFACT/corpus.jsonl NFCORPUS/corpus.jsonl   # after: cargo build --release -p crowl-engine
```
