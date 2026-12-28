"""Writes the large set that docs/bench/README.md names, for the example "scale" of crates/crowler-core: passages with
their vectors, and the questions all of whose answers are among them.
usage: large_set.py FOLDER_WITH_PARQUET_FILES SET_DIR ROWS      (needs numpy and pyarrow)
The first folder holds corpus/*.parquet, queries/test.parquet and qrels/test.parquet."""
import json, sys
from pathlib import Path
import numpy as np, pyarrow.parquet as pq

source, out, rows = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3])
(out / "qrels").mkdir(parents=True, exist_ok=True)

def vectors(column, n):
    return column.flatten().to_numpy(zero_copy_only=False).astype("<f2").reshape(n, -1)

def line(**fields):
    return json.dumps(fields, ensure_ascii=False) + "\n"

there = set()
with open(out / "corpus.jsonl", "w") as corpus, open(out / "docs.f16", "wb") as numbers, open(out / "docs.ids", "w") as ids:
    for file in sorted((source / "corpus").glob("*.parquet")):
        for some in pq.ParquetFile(file).iter_batches(batch_size=20_000):
            some = some.slice(0, rows - len(there))
            if not len(some):
                break
            vectors(some.column("emb"), len(some)).tofile(numbers)
            for i, title, text in zip(*(some.column(c).to_pylist() for c in ("_id", "title", "text"))):
                corpus.write(line(_id=i, title=title, text=text))
                ids.write(i + "\n")
                there.add(i)

answers = {}
for a in pq.read_table(source / "qrels/test.parquet").to_pylist():
    answers.setdefault(a["query_id"], []).append(a)
questions = pq.read_table(source / "queries/test.parquet")
names, texts = (questions.column(c).to_pylist() for c in ("_id", "text"))
kept = [n for n, q in enumerate(names) if q in answers and all(a["corpus_id"] in there for a in answers[q])]
vectors(questions.column("emb").combine_chunks(), len(names))[kept].tofile(out / "queries.f16")
(out / "queries.ids").write_text("".join(names[n] + "\n" for n in kept))
(out / "queries.jsonl").write_text("".join(line(_id=names[n], text=texts[n]) for n in kept))
(out / "qrels/test.tsv").write_text("query-id\tcorpus-id\tscore\n" + "".join(f"{names[n]}\t{a['corpus_id']}\t{a['score']}\n" for n in kept for a in answers[names[n]]))
print(len(there), "passages,", len(kept), "of", len(names), "questions")
