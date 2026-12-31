# Building Crowler, and how it works

## Build it

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 24 or newer, CMake, Clang, and a C++ compiler (Xcode's command line tools, Visual Studio's Build Tools, or `build-essential`).

```sh
cd app
npm install
npx install-electron
npm run pack     # the app, in app/release
npm run dist     # the same, as something to install
```

The first time takes a while. On a Mac, an app you built yourself runs on that Mac only. To give it to others it has to be signed with an Apple Developer certificate: `app/electron-builder.config.mjs` says how.

## Work on it

In the project's folder:

```sh
cargo build -p crowler-engine   # the engine, which the next commands use
node app/parts.ts               # once: what reads PDFs and the words in pictures, for the tests
cargo test --workspace          # the engine and everything that reads
```

And in `app`:

```sh
npm run dev                     # the app, as you change it
npm test                        # the online services, on made-up answers
npm run build && npm run test:windows   # the windows, which stay hidden
```

How the code is written is in [style.md](style.md), and how a version is made in [releasing.md](releasing.md).

## How it is made

A small program in Rust, the engine, reads, keeps and searches. An Electron app shows the windows, signs in to services, and starts and ends the engine. They talk over a local connection that needs a secret token.

| Folder | What is in it |
|---|---|
| `crates/crowler-core` | The index: texts, words, vectors, and how results are ordered |
| `crates/crowler-embed` | The model that compares by meaning, for texts and pictures |
| `crates/crowler-files` | Reads files: documents, PDFs, pictures, code, archives ([more](files.md)) |
| `crates/crowler-page` | Makes clean text of web pages, and takes from them [what they say about themselves](crawler.md#what-is-kept) |
| `crates/crowler-apps` | Reads apps, browsers, AI sessions and downloaded data ([more](readers.md)) |
| `crates/crowler-crawl` | Reads websites and notices what changed ([more](crawler.md)) |
| `crates/crowler-grep` | Finds lines in files as ripgrep does, but opens only those that can have them ([more](agents.md#grep-for-coding-agents)) |
| `crates/crowler-engine` | Puts these together: what is read when, search, answers, labels |
| `app` | The windows, and the readers of online accounts ([more](accounts.md)) |
| `recipes` | Small files that tell Crowler how to read one more app, without code ([more](recipes.md)) |

## How it searches

Each question goes two ways at once:

- **By words:** BM25, with the beginning of the last word.
- **By meaning:** [jina-embeddings-v5.1-omni-nano](https://huggingface.co/jinaai/jina-embeddings-v5.1-omni-nano) in 4 bits, for texts and pictures alike.

Both results are put together with where a thing is from, how new it is, how often you use it, and what you picked before. Long documents are cut into passages along their headings, tables and pages.

Everything is found by its words. Its meaning is learned only where that is worth it: documents, mail, notes, web pages and pictures, but not code, logs and long tables, unless you want that.

## How quick and how small it is

Vectors are kept in 2 bits a number, and texts are packed with a dictionary learned from your own. A search reads only the parts of the index that can matter, so the index need not fit in memory.

On a Mac with an M2 Pro:

| What | How much |
|---|---|
| A search through 5,000 articles | about 3 ms. Their index takes 6 MB, less than the articles themselves |
| A search by words and by meaning among a million passages | about 5 ms |
| The same among ten million | about 13 ms |
| Memory for Crowler itself while it searches | 40 to 60 MB, up to ten million passages |
| A folder of 35,000 text files, until all are found by words | less than half a minute |
| Learning by meaning, behind the scenes | about 26 passages a second |
| While it waits to be called | less than 1 % of one processor core, and about 170 MB of memory. The model leaves the memory two minutes after it was last needed |

It is made to go on to a billion passages, which is [worked out and not tried](bench/scale.txt). How all of this was measured is in [Measurements](bench/README.md).
