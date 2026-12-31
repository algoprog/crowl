<p align="center"><img src="docs/pictures/icon.png" width="112" alt="" /></p>

<h1 align="center">Crowler</h1>

<h3 align="center">Find anything on your computer and in your online accounts</h3>

<p align="center">
  Files, messages, mail, notes, web pages, pictures, videos, and what you talked about with AI assistants.<br />
  Press a key, type, and it is there.
</p>

<p align="center">
  <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-mac-arm64.dmg"><img src="https://img.shields.io/badge/Download_for_Mac-Apple_silicon-111?style=for-the-badge&logo=apple&logoColor=white" alt="Download for Mac (Apple silicon)" /></a>
  <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-mac-x64.dmg"><img src="https://img.shields.io/badge/Download_for_Mac-Intel-111?style=for-the-badge&logo=apple&logoColor=white" alt="Download for Mac (Intel)" /></a>
  <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-win-x64.exe"><img src="https://img.shields.io/badge/Download_for_Windows-x64-111?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCIgZmlsbD0ibm9uZSIgc3Ryb2tlPSJ3aGl0ZSIgc3Ryb2tlLXdpZHRoPSIyIiBzdHJva2UtbGluZWNhcD0icm91bmQiIHN0cm9rZS1saW5lam9pbj0icm91bmQiPjxyZWN0IHg9IjIiIHk9IjMiIHdpZHRoPSIyMCIgaGVpZ2h0PSIxNCIgcng9IjIiLz48cGF0aCBkPSJNOCAyMWg4TTEyIDE3djQiLz48L3N2Zz4=&logoColor=white" alt="Download for Windows (x64)" /></a>
</p>
<p align="center">
  <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-amd64.deb"><img src="https://img.shields.io/badge/Download_for_Linux-.deb-111?style=for-the-badge&logo=ubuntu&logoColor=white" alt="Download for Linux (.deb, for Ubuntu and Debian)" /></a>
  <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-x86_64.AppImage"><img src="https://img.shields.io/badge/Download_for_Linux-AppImage-111?style=for-the-badge&logo=linux&logoColor=white" alt="Download for Linux (AppImage)" /></a>
</p>
<p align="center">
  <sub>Linux on ARM: <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-arm64.deb">.deb</a> or <a href="https://github.com/algoprog/crowler/releases/latest/download/Crowler-linux-arm64.AppImage">AppImage</a> · <a href="#get-it">How to install it</a></sub>
</p>
<p align="center">
  <a href="https://github.com/algoprog/crowler/releases/latest"><img src="https://img.shields.io/github/v/release/algoprog/crowler?label=latest&color=0a7ea4" alt="Latest release" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-0a7ea4" alt="License: AGPL-3.0" /></a>
</p>

![Crowler over the desktop: "yellow tram" finds a chat about a photo, and the photo itself](docs/pictures/search.jpg)

- **By a word, by its beginning, by what it was about, or by what it looks like.** "The place by the sea" finds the booking. "A cat on a red sofa" finds the photo, "a squirrel with a nut" the moment in the film. Paste or drop a file on Crowler, and it finds what is like it: the other offers for the same job, the photos of the same place.
- **What is in your documents.** PDFs, Word, PowerPoint, Excel, e-books and more are [read as text](docs/files.md), columns and tables in order. Scans are read from their picture, and pages with a figure are also found by how they look.
- **One place for all of it.** Folders, [the apps on your computer](docs/readers.md), browser history and bookmarks, [more than 30 online services](docs/accounts.md), [websites you name](docs/crawler.md), and data you downloaded from a service.
- **Collections.** Mail, messages, documents, pictures and web pages are each a [collection](docs/collections.md) by themselves, with a part for every account, folder and website, so that you can search in one of them alone. Make your own as well: folders, apps and websites that belong together, with settings of their own. A thing may be in several and is still kept only once.
- **What a page says about itself.** Stars and reviews, prices, dates, opening hours, how long a recipe takes: [what websites tell search engines](docs/crawler.md#what-is-kept) is kept with the page, shown beside it, and found.
- **It keeps up by itself.** New and changed things come in within seconds or minutes, while your computer has nothing better to do. Crowler starts when you log in, and updates itself.
- **Ask it.** With a language model of your choice (Ollama, vLLM, OpenAI, OpenRouter, or any server that speaks OpenAI's language) Crowler answers questions from what you have, says where each part comes from, and sorts and labels things. This is off until you set it up.
- **The web, too, when you say so.** Press ⌥↩ (Alt+Enter), and what you typed is looked for on the web, in the same window: with Naget, or with Google, Brave or DuckDuckGo if you [choose one of these](docs/services.md#the-web). An answer can draw on your things and on the web at once. Web pages about a subject of yours can be [kept on your computer](docs/services.md#web-pages-kept-here), and are then found without the internet. This is off until you switch it on, and nothing goes out while you type.
- **On all your computers.** A [private collection](docs/services.md#private-collections) is the same on each of them. It is encrypted before it leaves, so that only they can read it.
- **Services only where you want them.** A language model of your choice answers. [Naget](https://naget.com) searches the web and, with an account there, keeps your private collections and picks out of each result the sentences that answer you. [What each of them gets](docs/services.md) is listed in one place.
- **For your AI assistants, too.** Claude, Codex, Copilot and others can [find your things with Crowler](docs/agents.md). A click connects them. They change none of your things, and your mail and messages stay closed to them until you open them.
- **Yours to change.** The keys, the look, the order of results, what is read and what never is: all of it is in Settings, and in one file, `settings.json`. Your own scripts can [search it and hand it things](docs/scripts.md).
- **A search engine for other apps, too.** An app on your computer can [have Crowler search its things](docs/apps.md). It gets an index to itself, and does not see yours.

| Ask, and see where the answer comes from | All pictures, found by what they show |
|---|---|
| ![A question and a follow-up, each answer with the number of its source](docs/pictures/ask.jpg) | ![The picture wall, searched for "blue tiles"](docs/pictures/pictures.jpg) |

Everything in these pictures is made up. The photos are [by others](docs/pictures/credits.md).

## Your data

Everything is read and kept on your computer. Nothing is read before you switch it on. Crowler only reads: it never changes, sends or deletes anything of yours. It talks to the services you connect, to the websites you name, and to the language model you set, if any. If you switch on web search, what you look for on the web goes to the service that searches it, naget.com unless you choose another, and nothing from your things goes along. Two more things of Naget's, each with a switch of its own, do send something: its context filter gets passages of what was found, and [a private collection](docs/services.md#private-collections) goes there encrypted, so that Naget cannot read it. If you connect an AI assistant, what it finds goes to whoever runs its model. What its search by meaning needs is downloaded once, about 360 MB from huggingface.co, and that says nothing about you. Every few hours Crowler looks on github.com whether there is a new version, which you can switch off. Crowler needs no account, and nobody is told what you do with it.

## Get it

Download the app for Mac, Windows or Linux with the buttons above, or from the [releases page](https://github.com/algoprog/crowler/releases), which has every version.

Crowler starts when you log in and waits until you call it with ⌥Space (Alt+Space). The gear in its window opens the settings. It finds new versions by itself, and puts them in place while nobody uses it. You can switch off both in the settings.

- **On a Mac,** open the file and drag Crowler to your applications. The app is signed, and Apple has checked it.
- **On Windows,** the installer is not signed, so Windows warns of it the first time. Choose "More info", then "Run anyway". New versions come without that.
- **On Linux,** take the `.deb` where you can. It lets Crowler keep the pages it opens away from the rest of the system, and it tells the desktop who Crowler is: under Wayland, only then can its keys work in every app, and the desktop may ask you once whether they should. If the keys do nothing, choose some for the command `crowler` in the settings of your desktop: it opens the search window. Your system asks for your password before it installs a new version; an AppImage updates itself without. To look into videos Crowler needs ffmpeg there, which comes with the `.deb`.

Crowler is made for macOS 13 and newer, Windows 10 and 11, and Linux. Its windows, keys and files were tried on macOS 15, on Windows Server 2022 and 2025 (the server versions of Windows 10's and 11's desktop), and on Ubuntu 24.04. What reads other apps and online accounts has only met made-up data so far. The first real account may well show something to mend. When it does, please [say so](https://github.com/algoprog/crowler/issues), and leave out what is private.

## Build it

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 24 or newer, CMake, Clang, and a C++ compiler (Xcode's command line tools, Visual Studio's Build Tools, or `build-essential`).

```sh
cd app
npm install
npx install-electron
npm run pack     # the app, in app/release
npm run dist     # the same, as something to install
```

The first time takes a while. On a Mac, an app you built yourself runs on that Mac only; to give it to others it has to be signed with an Apple Developer certificate (`app/electron-builder.config.mjs` says how).

To work on it:

```sh
cargo build -p crowler-engine && cd app && npm run dev
cargo test --workspace        # the engine and everything that reads
cd app && npm test            # the online services, on made-up answers
cd app && npm run test:windows
```

## How it is made

A small program in Rust, the engine, reads, keeps and searches. An Electron app shows the windows, signs in to services, and starts and ends the engine. They talk over a local connection that needs a secret token.

| Folder | What is in it |
|---|---|
| `crates/crowler-core` | The index: texts, words, vectors, and how results are ordered |
| `crates/crowler-embed` | The model that compares by meaning, for texts and pictures |
| `crates/crowler-files` | Reads files: documents, PDFs, pictures, code, archives ([more](docs/files.md)) |
| `crates/crowler-apps` | Reads apps, browsers, AI sessions and downloaded data ([more](docs/readers.md)) |
| `crates/crowler-crawl` | Reads websites and notices what changed ([more](docs/crawler.md)) |
| `crates/crowler-grep` | Finds lines in files as ripgrep does, but opens only those that can have them ([more](docs/agents.md#grep-for-coding-agents)) |
| `crates/crowler-engine` | Puts these together: what is read when, search, answers, labels |
| `app` | The windows, and the readers of online accounts ([more](docs/accounts.md)) |
| `recipes` | Small files that tell Crowler how to read one more app, without code ([more](docs/recipes.md)) |

**Search.** Each question goes two ways at once: by words (BM25, with the beginning of the last word) and by meaning ([jina-embeddings-v5.1-omni-nano](https://huggingface.co/jinaai/jina-embeddings-v5.1-omni-nano) in 4 bits, for texts and pictures alike). Both results are put together with where a thing is from, how new it is, how often you use it, and what you picked before. Long documents are cut into passages along their headings, tables and pages. Everything is found by its words. Its meaning is learned only where that is worth it: documents, mail, notes, web pages and pictures, but not code, logs and long tables, unless you want that.

**Small and quick.** Vectors are kept in 2 bits a number, texts are packed with a dictionary learned from your own. On a Mac with an M2 Pro, a search through 5,000 articles takes about 3 ms, and their index 6 MB, less than the articles themselves. A search by words and by meaning takes about 5 ms among a million passages, and 13 ms among ten million: it reads only the parts of the index that can matter, so the index need not fit in memory, and Crowler itself needs 40 to 60 MB for it. It is made to go on to a billion, which is [worked out and not tried](docs/bench/scale.txt). A folder of 35,000 text files is found by words within half a minute after you choose it; learning it by meaning goes on behind the scenes, about 26 passages a second. While it waits to be called, Crowler uses less than 1 % of one processor core and about 170 MB of memory: its model leaves the memory two minutes after it was last needed. The measurements are in `docs/bench`.

How the code is written is in [docs/style.md](docs/style.md), and how a version is made in [docs/releasing.md](docs/releasing.md).

## Licence

Crowler is free software under the [GNU AGPL, version 3](LICENSE), with the additional terms in [NOTICE](NOTICE). It is also available under other terms, such as a commercial licence.

The model behind the search by meaning is not part of Crowler: Crowler downloads it by itself when it first starts, from [an unchanged copy](https://huggingface.co/algoprog/jina-embeddings-v5.1-omni-nano-retrieval-Q4-GGUF). It is by [Jina AI](https://huggingface.co/jinaai/jina-embeddings-v5.1-omni-nano-retrieval) and for non-commercial use ([CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/)). For business use, ask Jina AI for a licence, or name another model under `meaning` in `settings.json`.

The program that encrypts [private collections](docs/services.md#private-collections) is Naget's and not free software. It is not part of Crowler either: Crowler downloads it when you first keep or add such a collection.
