# Crowl

Crowl finds things on your computer and in your online accounts: files, messages, mail, notes, web pages, pictures, and what you talked about with AI assistants. Press a key, type, and it is there.

![Crowl over the desktop: "yellow tram" finds a chat about a photo, and the photo itself](docs/pictures/search.jpg)

- **By a word, by its beginning, by what it was about, or by what it looks like.** "The place by the sea" finds the booking. "A cat on a red sofa" finds the photo. A picture you paste finds others like it.
- **One place for all of it.** Folders, [the apps on your computer](docs/readers.md), browser history and bookmarks, [more than 30 online services](docs/accounts.md), [websites you name](docs/crawler.md), and data you downloaded from a service.
- **It keeps up by itself.** New and changed things come in within seconds or minutes, while your computer has nothing better to do. Crowl starts when you log in, and updates itself.
- **Ask it.** With a language model of your choice (Ollama, vLLM, OpenAI, OpenRouter, or any server that speaks OpenAI's language) Crowl answers questions from what you have, says where each part comes from, and sorts and labels things. This is off until you set it up.
- **Yours to change.** The keys, the look, the order of results, what is read and what never is: all of it is in Settings, and in one file, `settings.json`. Your own scripts can [search it and hand it things](docs/scripts.md).
- **A search engine for other apps, too.** An app on your computer can [have Crowl search its things](docs/apps.md). It gets an index to itself, and does not see yours.

| Ask, and see where the answer comes from | All pictures, found by what they show |
|---|---|
| ![A question and a follow-up, each answer with the number of its source](docs/pictures/ask.jpg) | ![The picture wall, searched for "blue tiles"](docs/pictures/pictures.jpg) |

Everything in these pictures is made up. The photos are [by others](docs/pictures/credits.md).

## Your data

Everything is read and kept on your computer. Nothing is read before you switch it on. Crowl only reads: it never changes, sends or deletes anything of yours. It talks to the services you connect, to the websites you name, and to the language model you set, if any. What its search by meaning needs is downloaded once, about 360 MB from huggingface.co, and that says nothing about you. Every few hours Crowl looks on github.com whether there is a new version, which you can switch off. There is no account and no tracking.

## Get it

| Your computer | Download |
|---|---|
| Mac with an Apple chip | [Crowl-mac-arm64.dmg](https://github.com/algoprog/crowl/releases/latest/download/Crowl-mac-arm64.dmg) |
| Mac with an Intel chip | [Crowl-mac-x64.dmg](https://github.com/algoprog/crowl/releases/latest/download/Crowl-mac-x64.dmg) |
| Windows | [Crowl-win-x64.exe](https://github.com/algoprog/crowl/releases/latest/download/Crowl-win-x64.exe) |
| Linux on Intel or AMD | [Crowl-linux-amd64.deb](https://github.com/algoprog/crowl/releases/latest/download/Crowl-linux-amd64.deb) or [Crowl-linux-x86_64.AppImage](https://github.com/algoprog/crowl/releases/latest/download/Crowl-linux-x86_64.AppImage) |
| Linux on ARM | [Crowl-linux-arm64.deb](https://github.com/algoprog/crowl/releases/latest/download/Crowl-linux-arm64.deb) or [Crowl-linux-arm64.AppImage](https://github.com/algoprog/crowl/releases/latest/download/Crowl-linux-arm64.AppImage) |

Crowl starts when you log in and waits until you call it. It finds new versions by itself, and puts them in place while nobody uses it. You can switch off both in Settings. Every version is on the [releases page](https://github.com/algoprog/crowl/releases).

This repository is private for now: the links work for people who may see it, once they are signed in to GitHub. For the same reason, Crowl finds new versions only with a key: [make one on GitHub](https://github.com/settings/personal-access-tokens/new?name=Crowl+updates&description=Lets+Crowl+look+for+new+versions&target_name=algoprog&expires_in=365&contents=read), choose this repository under "Only select repositories", and paste it in Settings, under About and updates.

- **On a Mac,** open the file and drag Crowl to your applications. The app is signed, and Apple has checked it.
- **On Windows,** the installer is not signed, so Windows warns of it the first time. Choose "More info", then "Run anyway". New versions come without that.
- **On Linux,** take the `.deb` where you can. It lets Crowl keep the pages it opens away from the rest of the system, and it tells the desktop who Crowl is: under Wayland, only then can its keys work in every app, and the desktop may ask you once whether they should. If the keys do nothing, choose some for the command `crowl` in the settings of your desktop: it opens the search window. Your system asks for your password before it installs a new version; an AppImage updates itself without.

Crowl is made for macOS 13 and newer, Windows 10 and 11, and Linux. Its windows, keys and files were tried on macOS 15, on Windows Server 2022 and 2025 (the server versions of Windows 10's and 11's desktop), and on Ubuntu 24.04. What reads other apps and online accounts has only met made-up data so far. The first real account may well show something to mend.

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
cargo build -p crowl-engine && cd app && npm run dev
cargo test --workspace        # the engine and everything that reads
cd app && npm test            # the online services, on made-up answers
cd app && npm run test:windows
```

## How it is made

A small program in Rust, the engine, reads, keeps and searches. An Electron app shows the windows, signs in to services, and starts and ends the engine. They talk over a local connection that needs a secret token.

| Folder | What is in it |
|---|---|
| `crates/crowl-core` | The index: texts, words, vectors, and how results are ordered |
| `crates/crowl-embed` | The model that compares by meaning, for texts and pictures |
| `crates/crowl-files` | Reads files: documents, PDFs, pictures, code, archives ([more](docs/files.md)) |
| `crates/crowl-apps` | Reads apps, browsers, AI sessions and downloaded data ([more](docs/readers.md)) |
| `crates/crowl-crawl` | Reads websites and notices what changed ([more](docs/crawler.md)) |
| `crates/crowl-engine` | Puts these together: what is read when, search, answers, labels |
| `app` | The windows, and the readers of online accounts ([more](docs/accounts.md)) |
| `recipes` | Small files that tell Crowl how to read one more app, without code ([more](docs/recipes.md)) |

**Search.** Each question goes two ways at once: by words (BM25, with the beginning of the last word) and by meaning ([jina-embeddings-v5.1-omni-nano](https://huggingface.co/jinaai/jina-embeddings-v5.1-omni-nano) in 4 bits, for texts and pictures alike). Both results are put together with where a thing is from, how new it is, how often you use it, and what you picked before. Long documents are cut into passages along their headings, tables and pages.

**Small and quick.** Vectors are kept in 2 bits a number, texts are packed with a dictionary learned from your own. On a Mac with an M2 Pro, a search through 5,000 articles takes about 3 ms, and their index 6 MB, less than the articles themselves. Comparing a question with a million passages takes about 6 ms. A folder of 35,000 text files is found by words 24 seconds after you choose it; learning it by meaning goes on behind the scenes, about 26 passages a second. While it waits to be called, Crowl uses less than 1 % of one processor core and about 150 MB of memory. The measurements are in `docs/bench`.

How the code is written is in [docs/style.md](docs/style.md), and how a version is made in [docs/releasing.md](docs/releasing.md).

## Licence

Crowl is free software under the [GNU AGPL, version 3](LICENSE), with the additional terms in [NOTICE](NOTICE). It is also available under other terms, such as a commercial licence.

The model behind the search by meaning is not part of Crowl: Crowl downloads it by itself when it first starts, from [an unchanged copy](https://huggingface.co/algoprog/jina-embeddings-v5.1-omni-nano-retrieval-Q4-GGUF). It is by [Jina AI](https://huggingface.co/jinaai/jina-embeddings-v5.1-omni-nano-retrieval) and for non-commercial use ([CC BY-NC 4.0](https://creativecommons.org/licenses/by-nc/4.0/)). For business use, ask Jina AI for a licence, or name another model under `meaning` in `settings.json`.
