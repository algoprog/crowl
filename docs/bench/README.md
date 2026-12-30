# Measurements

On a Mac with an M2 Pro (10 cores, 16 GB), 24 to 29 December 2026, while other programs kept many of its cores busy.

| File | What it shows |
| --- | --- |
| `hybrid.txt` | How good and how quick searching is: by words, by meaning, and by both |
| `bits-….txt` | What is lost when vectors are kept in fewer bits, or with fewer numbers |
| `embedding.txt`, `picture-budget.txt` | The model in 4 bits beside the original, and how finely it looks at pictures |
| `passages.txt` | How long the passages should be that long documents are cut into |
| `scale.txt` | How searching, memory and room grow from ten thousand to ten million things, what that rests on, and what a billion would take |
| `speed.txt` | One comparison with very many vectors |
| `room.txt` | How much room the index takes, and what was tried to make it smaller |
| `folder.txt` | A folder of text files, from the first look to the search |
| `like.txt` | How well things are found that are like another |
| `grep.txt` | How long it takes to find lines in files, beside ripgrep and grep |
| `idle.txt` | What Crowler uses while it waits |
| `words-only.txt` | What becomes of code and logs, which are only found by their words, beside what is learned |
| `films.txt` | How long it takes to find the key moments of films, and how finely these are looked at |
| `documents.txt` | How good the text is that Crowler makes of PDFs and scans, beside other programs, and which pages it looks at as pictures |
| `web-pages.txt` | The same for web pages, and how long those take that need a browser |
| `naget.txt` | How long Naget's context filter and private collections take, and what pages to keep cost |

`hybrid.txt` is older than a change in how long questions are compared by words. Through the whole engine, that change took
the nDCG@10 by words from 0.5311 to 0.8015 for meetings (QMSum) and from 0.6422 to 0.6509 for SciFact. For NFCorpus and
2WikiMultihopQA it changed nothing.

**The length of passages** (`indexing.passage`) stays at 1,400 letters. With 700, meetings were found less often. With 2,800,
meetings were found a little more often, but that may be chance, and books just as often. Longer passages also give an answer
twice as much to read. Both sets are long documents and were only asked for the right document, not for the right place in it.

## The test sets

- **SciFact** (5,183 articles, 300 questions) and **NFCorpus** (3,633 articles, 323 questions), both from
  [BEIR](https://github.com/beir-cellar/beir): `https://public.ukp.informatik.tu-darmstadt.de/thakur/BEIR/datasets/`, then
  `scifact.zip` or `nfcorpus.zip`.
- **Flickr**: [1,000 photos with captions](https://huggingface.co/datasets/nlphuji/flickr_1k_test_image_text_retrieval).
  Two captions of each photo are the questions. The set has to be written the way BEIR does it: each photo is a line of
  `corpus.jsonl` with an `_id` and a `picture` (its path), each caption a line of `queries.jsonl` with an `_id` and a
  `text`, and `qrels/test.tsv` says which belong together.
- **Meetings** (QMSum, 150 of its 197 documents) and **books and films** (NarrativeQA, 25 of its 355 documents) from
  [LongEmbed](https://huggingface.co/datasets/dwzhu/LongEmbed) at `10039a580487dacecf79db69166e17ace3ede392`: its folders
  `qmsum` and `narrativeqa`, each with `corpus.jsonl`, `queries.jsonl` and `qrels.jsonl`.
- **Wikipedia** (Natural Questions, also from BEIR): the first million of its passages and all 3,452 questions, with vectors of
  1,024 numbers that another model made, from
  [BEIR with vectors](https://huggingface.co/datasets/CohereLabs/beir-embed-english-v3) at
  `f018922a46a51388348a307ec2fef28019a33026`. `tools/bench/large_set.py` makes the set of the files in its folder `nq`.
- **Documents, scans, web pages and films** are named in `documents.txt`, `web-pages.txt` and `films.txt`.

## Measuring again

```sh
cargo run --release -p crowler-embed --example corpus -- MODEL.gguf SET VECTORS [VISION.gguf]   # first: a set's vectors
cargo run --release -p crowler-core --example hybrid -- SET VECTORS
cargo run --release -p crowler-core --example bits -- SET VECTORS
cargo run --release -p crowler-core --example like -- SET VECTORS 1000
cargo run --release -p crowler-core --example speed -- ROWS BITS
python3 tools/bench/large_set.py NQ SET 1000000                      # the million passages of Wikipedia, then:
cargo run --release -p crowler-core --example scale -- fill SET INDEX 1000000   # more than a million are put together from two each
cargo run --release -p crowler-core --example scale -- ask SET INDEX
cargo bench -p crowler-files --bench speed                  # reading files and pictures
cargo run --release -p crowler-files --example clean -- FOLDER OUT   # documents as Markdown; WORDS=system reads pictures too
cargo run --release -p crowler-page --example pages -- FOLDER OUT    # web pages as Markdown
cargo run --release -p crowler-files --example moments -- OUT FILM...  # the key moments of films
cargo run --release -p crowler-files --example worth -- FOLDER       # how much of a folder is learned
cargo run --release -p crowler-embed --example memory -- MODEL.gguf cpu 2048 32
# after: cargo build --release -p crowler-engine
node tools/bench/folder.mts 35000 SCIFACT/corpus.jsonl NFCORPUS/corpus.jsonl
RG=/path/to/rg GREP=1 node tools/bench/grep.mts FOLDER
DOCS=150 MODELS=FOLDER node tools/bench/passages.mts QMSUM 1400      # the folder with the three files of the model
```
