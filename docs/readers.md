# What Crowler reads from your apps

Crowler can search what is in the apps, browsers and AI assistants on your computer. **Every one of them is off until you switch it on.** Crowler only reads: it never changes, sends or deletes anything of theirs, and nothing leaves your computer.

For each app you can set how far back to go, and name chats, folders or accounts to leave out (a `*` stands for any letters: `Work*`).

## Permission on a Mac

macOS keeps some apps' data from all other programs. Crowler marks these apps with "Full Disk Access". To allow it: open System Settings, Privacy & Security, Full Disk Access, switch on Crowler, and start Crowler again. You need to do this only once. Until then Crowler does not even look there. On Windows and Linux nothing has to be allowed.

## Chats

| App | What is read | Systems | Permission |
|---|---|---|---|
| Messages (`messages`) | Chats with names, pictures and names of files. Not: "Loved this" and other reactions, messages taken back | Mac | Full Disk Access |
| WhatsApp (`whatsapp`) | Chats and groups with names, captions, pictures and names of files. Not: status posts | Mac | Full Disk Access |

A chat comes in as conversations: a new one starts after four hours of silence, or when one gets long.

For Telegram, and for WhatsApp on Windows and Linux, save the chats in the app itself and name the folder: see the next part.

## Data you downloaded from a service

Many services give you a copy of your own data when you ask for it. Some of them do not let programs read your account, so this is the way in (Discord, LinkedIn, Instagram, Facebook, X); others are simply easier this way. All of them are one source, **Downloaded data** (`downloads`).

1. Ask the service for your data (below). Most send a link by e-mail after some minutes, some only after days.
2. Put what you get into a folder, as it is. Crowler looks into `.zip` files without unpacking them.
3. Name that folder in the settings of the source. You can name several folders or files, one to a line.

Crowler finds out by itself what each file is, whatever it is called and in most languages of the account. It needs no permission, and works on all systems.

| Service | What is read | How to ask for it |
|---|---|---|
| Discord | Your own messages with their channels. What others wrote is not in the download | Settings, Data & Privacy, "Request all of my data". Up to 30 days |
| Instagram | Messages, posts, stories, comments, saved | Accounts Center, Your information and permissions, Export your information: choose **JSON** and "All time" |
| Facebook, Messenger | Messages, posts, photos, comments, saved | The same place. Encrypted Messenger chats come apart: in Messenger, Settings, End-to-end encrypted chats, Message storage, Download secure storage data |
| LinkedIn | Messages, connections, posts, comments, saved | Settings, Data privacy, Get a copy of your data: choose the larger archive |
| X | Posts, messages, likes, and bookmarks when they are in it | Settings, Your account, Download an archive of your data |
| Google | Keep, Tasks, Chat, searches, YouTube (history, playlists, comments), Gemini, places, saved lists, Chrome bookmarks, contacts, calendar, mail, photos. Not: files in Drive, the pages you visited in Chrome | [takeout.google.com](https://takeout.google.com). For "My Activity" and YouTube's history choose JSON; the pages it gives otherwise are read too |
| ChatGPT | Chats with their pictures | Settings, Data controls, Export data. The link works for 24 hours |
| Claude | Chats and projects. Files you added are only named: they are not in the download | Settings, Privacy, Export data. The link works for 24 hours, perhaps only once |
| Reddit | Posts, comments, messages, chats, saved | [reddit.com/settings/data-request](https://www.reddit.com/settings/data-request) |
| Slack | Channels, and private chats if they are in it. It does not say who you are, so your messages carry your name | Only an admin can: workspace settings, Import/Export Data, Export |
| Telegram, WhatsApp | Chats with their pictures | Telegram Desktop: Settings, Advanced, Export Telegram data (choose JSON). WhatsApp on the phone: a chat's menu, Export chat |
| Apple | iCloud Notes, contacts, calendars, reminders, bookmarks, mail, photos; what Apple Music played | [privacy.apple.com](https://privacy.apple.com), Request a copy of your data |
| Spotify | Songs and podcasts you played with how often, library, playlists | [spotify.com/account/privacy](https://www.spotify.com/account/privacy). "Account data" has the last year, "Extended streaming history" has everything |
| Netflix | What was watched on each profile, My List | [netflix.com/account/getmyinfo](https://www.netflix.com/account/getmyinfo), or "Download all" below the viewing activity |
| Letterboxd | Films with rating, review, tags, watchlist, lists | Settings, Data, Export your data |
| Goodreads | Books with rating, review, shelves | My Books, Import and export, Export library |
| Pocket | Saved pages | Pocket has closed: only a file you exported before then |
| Evernote | Notes with tasks, pictures and documents. Passages you locked with a password stay out | Select a notebook, Export, ENEX format |
| Notion | Pages with pictures, databases | Settings, Export all workspace content: Markdown & CSV, or HTML |
| Day One | Entries with photos | File, Export, JSON |

**A newer download.** Put it beside the older one. What is in both comes in once, the way the newer one has it. What you deleted at the service in the meantime stays in Crowler until you take the older file away, because many newer downloads hold only a part. If the folder is on a drive that is not plugged in, nothing is lost.

**Leaving something out.** Name a service (`Netflix`), a part of one (`Google mail`, `X likes`) or a chat in the settings of the source.

**Large downloads.** Films and sounds are named, not read. An archive inside another one is read only up to 64 MB, unless it was put in without packing; Crowler tells you when to unpack the outer one.

## Mail

| App | What is read | Systems | Permission |
|---|---|---|---|
| Apple Mail (`apple-mail`) | All accounts: words, people, pictures and names of attachments, flags, Gmail labels | Mac | Full Disk Access |
| Thunderbird (`thunderbird`) | All accounts whose mail is kept on this computer | all | none |
| Outlook (`outlook`) | Only the older Outlook ("legacy Outlook"). For the new one, sign in to your account inside Crowler | Mac | Full Disk Access |

Answers come without the mail they quote. Trash and junk are left out.

## Notes, tasks, calendar, people

| App | What is read | Systems | Permission |
|---|---|---|---|
| Apple Notes (`apple-notes`) | Notes with lists, tables, tags and pictures. Not: locked notes | Mac | Full Disk Access |
| Stickies (`apple-stickies`), Sticky Notes (`windows-sticky-notes`) | The notes on your desktop | Mac, Windows | Full Disk Access on a Mac |
| Bear (`bear`), Day One (`day-one`) | Notes and journal entries | Mac | Full Disk Access |
| Obsidian (`obsidian`) | Notes of all vaults, with their pictures | all | none |
| Logseq (`logseq`) | Pages and journals of graphs kept as files | all | none |
| Joplin (`joplin`) | Notes and to-dos, with their pictures | all | none |
| Reminders (`apple-reminders`), Things (`things`), OmniFocus (`omnifocus`) | Tasks with notes, dates, lists and tags | Mac | Full Disk Access |
| Calendar (`apple-calendar`) | Events with place, notes and guests | Mac | Full Disk Access |
| Contacts (`apple-contacts`) | People with numbers, addresses and notes | Mac | Full Disk Access |

## Pictures, books, reading

| App | What is read | Systems | Permission |
|---|---|---|---|
| Apple Photos (`apple-photos`) | Every picture and video with its date, albums, people, place, caption. A picture that is only in iCloud is looked at in the smaller copy on your Mac. Not: hidden or deleted ones | Mac | Full Disk Access |
| Voice Memos (`apple-voice-memos`) | Recordings by title and date | Mac | Full Disk Access |
| Books (`apple-books`) | Your library, highlights and notes | Mac | Full Disk Access |
| Podcasts (`apple-podcasts`) | Shows you follow, episodes you played or saved | Mac | Full Disk Access |
| NetNewsWire (`netnewswire`) | Articles you read or starred | Mac | Full Disk Access |
| Kobo (`kobo`) | Books and highlights, from Kobo's app or a reader plugged in | all | none |
| calibre (`calibre`) | Books with descriptions and covers | all | none |
| Zotero (`zotero`) | Papers and books with abstracts, notes and highlights | all | none |
| Anki (`anki`) | Cards, by deck | all | none |

An app that is not here can be added with a small file and no code: see [recipes.md](recipes.md).

## Browsers

| Browser | Systems | Permission |
|---|---|---|
| Chrome (`chrome`), Edge (`edge`), Brave (`brave`), Vivaldi (`vivaldi`), Opera (`opera`), Chromium (`chromium`) | all | none |
| Arc (`arc`), Comet (`comet`) | Mac, Windows | none |
| Dia (`dia`) | Mac | none |
| Firefox (`firefox`), Zen (`zen`), LibreWolf (`librewolf`) | all | none |
| Safari (`safari`), with its reading list | Mac | Full Disk Access |

Read are the pages you visited (title, address, how often and when last) and your bookmarks with their folders, from all profiles. Private windows are never read: browsers do not store them. You can switch off history or bookmarks, set how far back to go (one year, if you change nothing), and name sites that are never kept: `bank.example` also covers `www.bank.example`.

**What is on the pages.** Crowler also reads the text and the pictures of the pages you bookmarked, as a visitor who is not signed in sees them. This begins seconds after a bookmark comes in, with the pages you use most. Each is looked at again after a month, and one that could not be reached the next day. In Settings, under Browsers, you can add the pages you visit often (five times or more), or switch this off: then only their titles are found.

**Pages left out.** A page you visited is not kept when it is

- not on the web: a file, a page of the browser itself, a server on your own computer,
- a list of search results,
- a step of signing in or out, or when its address holds a password, a key or a token,
- only a hop to somewhere else, like the short links in posts and newsletters,
- without a title, or titled "Page not found", "Loading" and the like,
- longer than 1000 characters in its address.

Bookmarks are always kept, unless they are not on the web or on a site you left out. Parts of an address that only follow you around (`utm_source` and others) are cut off, so the same page comes in once.

**When you delete history.** What you delete in the browser goes from Crowler too, the next time it reads. Chrome and its family also forget pages by themselves 90 days after your last visit; Crowler keeps those as long as you set.

## AI assistants

| App | What is read | Systems |
|---|---|---|
| Claude Code (`claude-code`) | All sessions | all |
| Codex (`codex`) | All sessions, archived ones too | all |
| Hydor (`hydor`) | Sessions kept in Hydor's own folder. Those that use your own Claude Code or Codex account come in through these two, so nothing comes in twice | all |
| Cursor (`cursor`) | Chats of all projects | all |
| Copilot Chat (`copilot-chat`) | Chats in VS Code, its Insiders version and VSCodium | all |
| Gemini CLI (`gemini-cli`), OpenCode (`opencode`), Zed (`zed`), Continue (`continue`), LM Studio (`lm-studio`) | All sessions | all |
| Aider (`aider`) | The chat history in your project folders. Crowler looks in your home folder and in `code`, `src`, `dev`, `projects`, `repos`, `git`, `work` and `workspace`; name another folder in the settings | all |

None of them needs a permission.

Kept are what you asked, what was answered, and a short line for each command that was run or file that was changed. Left out are what tools put out, the assistant's thinking, text that programs put into the talk, and anything that looks like a key or a password. A very long session comes in as several parts. For tools in the terminal, Crowler keeps the command that goes on with the session, such as `claude --resume …`.

If you use Hydor only and switched Claude Code and Codex off, set `all = true` in Hydor's settings: then it brings in every session it lists. If Hydor does not run at its usual port, set `port`.

## Code

| App | What is read | Systems |
|---|---|---|
| VS Code projects (`vscode-projects`) | Folders opened lately in VS Code, VSCodium, Cursor, Windsurf, Kiro and Trae, also on other computers | all |
| JetBrains projects (`jetbrains-projects`) | Projects opened lately in IntelliJ IDEA, PyCharm, WebStorm and the others, and in Android Studio | all |
| Terminal commands (`shell-history`) | Commands from zsh, bash, fish, PowerShell and Nushell, each once, with how often and when last | all |

None needs a permission. A command with anything in it that looks like a password, a token or a key is left out as a whole, and so are commands of one word and ones like `cd` and `ls`. This catches the usual forms, but no such rule catches everything.

## What Crowler does not read from this computer, and why

| App | Why | Instead |
|---|---|---|
| Slack, Microsoft Teams | On your computer they keep only a changing part of your chats, in a form that can break any day | Sign in to them inside Crowler, or for Slack [name an export](#data-you-downloaded-from-a-service) |
| Discord, LinkedIn, Instagram, Facebook, X | They do not let programs read your account | [Ask them for your data](#data-you-downloaded-from-a-service) |
| The new Outlook | Its mail is in a closed form no other app can read | Sign in to your account inside Crowler |
| Telegram | Its chats are encrypted on your computer | [Save them in Telegram Desktop](#data-you-downloaded-from-a-service) |
| Signal | Encrypted, and its desktop app has no export | Nothing yet |
| ChatGPT and Claude desktop apps | They keep their chats encrypted, or only on their servers | [Ask them for your data](#data-you-downloaded-from-a-service) |
| Windsurf's chats | Encrypted | Nothing yet; its projects are read |
| Outlook on Windows (`.pst`, `.ost`) | There is no library yet that Crowler may use and that reads them well | Sign in to your account inside Crowler |
| Craft, Agenda, Drafts, Raycast notes | Encrypted, or how they are stored is not documented well enough to be sure | Nothing yet. If you know the format, [write a recipe](recipes.md) |
| Notion, Google Docs and other web apps | They are kept on the web | Add them under Accounts, where they are offered ([accounts.md](accounts.md)), or for Notion [name an export](#data-you-downloaded-from-a-service) |

## For developers

`cargo run -p crowler-apps --example try -- list` shows which of these are on your computer. `… --example try -- <id>` reads one and prints only counts, kinds, dates, times and warnings, never a title or a text. With `--fixture DIR` it reads a made-up home folder instead of yours. With `--recipes DIR` it knows your own recipes too.
