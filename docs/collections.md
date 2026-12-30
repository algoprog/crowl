# Collections

A collection is a part of what Crowler keeps: folders, apps, accounts and websites that belong together, such as your tax papers, the code of a project, or the handbook of a machine. You can search in it alone, and it can have settings of its own.

There is always one, **Everything**. It is what you search in when you choose nothing else. For [each sort of thing](#those-that-are-there-by-themselves), such as emails, messages, documents and images, there is one by itself, and so there is for [each of your folders](#each-folder-is-one). Those you make can be [a part of another](#one-in-another), and be [the same on all your computers](services.md#private-collections).

## Those that are there by themselves

Emails, Messages, Documents, Images, Videos, Audio, Notes, Calendar, Tasks, Contacts, Web pages, Bookmarks, Posts, AI sessions and Code are collections that nobody has to make. You see those that have something in them. Each has parts by where its things come from, and these have parts again:

| In | you find |
|---|---|
| Emails | Accounts and mail apps, and the mail folders in each |
| Messages | Apps and accounts, and their channels and chats |
| Documents | PDFs, Word documents, spreadsheets, presentations and text files; also accounts and folders |
| Images | Folders, albums, and the chats and accounts they came with |
| Web pages | Websites and the parts of each, and [subjects whose pages are kept here](services.md#web-pages-kept-here) |

- **In the search window,** press `⌘G` (`Ctrl+G`), or click the menu that says where to look. They stand under “By kind”, below your own collections. The sign before a name unfolds its parts. Type to find any part by its name: a mail folder, a chat, an album, a website. A click with `⌘` (`Ctrl`) chooses several at once, and you search in all of them together.
- **In the search field,** `in:emails` or `in:images`. If a collection of yours has the same name, yours is meant.
- **What says nothing is skipped.** With a single mail account you see its folders at once.

They take no room and no time: Crowler knows of each thing what it is and where it comes from anyway. Those you have no use for are switched off in Settings, under Collections, or with `automatic_off` under `look` in `settings.json`. With `automatic` off, none is offered.

For [the command line](#from-the-command-line) and other programs each has an id that begins with `@`: `@emails`, `@emails:outlook-work`, `@emails:outlook-work/Inbox / Harbour`, `@images:~/Photos/2025`, `@web:https://docs.example.com/guide/`. `crowler collections emails` lists the parts of one with their ids.

## Nothing is kept twice

A file, a page or a mail may be in as many collections as you like. Crowler reads it once, keeps it once and learns it once, and only notes beside it which collections it is in. So a second collection with the same folder takes no more room and no more time, and a folder inside another is not read twice either.

- **What is in a collection** is said by its folders, by its sources (a whole app, browser, account or website), or by the program that [hands a thing in](scripts.md#hand-crowler-things-to-find).
- **Taking something out of a collection,** or removing the collection, changes that note. What nobody else has a use for is then taken out of Crowler: files in folders that you chose for this collection alone. Websites and accounts stay, under their own pages in Settings.
- **Your files are never touched.**

## Make one

In Settings, under **Collections**. The search window has a menu to choose where to look, and `⌘E` (`Ctrl+E`) goes from one collection to the next. In the search field, `in:tax-papers` does the same.

| What it has | What it means |
|---|---|
| A part of | The collection that this one [lies in](#one-in-another) |
| Folders | Everything in them, in all folders below too. They need not be among those under Files |
| Only these files | Written as in a `.gitignore` file: `*.pdf`, `/reports/`. None: all of them |
| Left out | The same, for what does not belong to it. What is left out under Files is left out here too |
| Apps, browsers, accounts and websites | All that is in them |
| Found only when you look in it | Its things no longer show up in Everything |
| Open to AI assistants | When it is off, [assistants](agents.md) neither find what is in it nor hear its name |
| Read otherwise than the rest | Its own settings, see below |

## One in another

A collection can have parts, and these can have parts again: Tax papers, and in it 2024 and 2025. Choose “A part of” in its settings, or make it with the way to it: `Tax papers/2025`.

- **Who looks in one looks in its parts too.** A search in Tax papers finds what is in 2024 and 2025. A search in 2025 finds that alone.
- **What a part does not say itself, it takes from the one it is in:** its settings, and which files alone it wants. What is left out there is left out in the part, too. A part without folders of its own looks through those above it: 2025 may be nothing but the files `*2025*` in the folders of Tax papers.
- **Removing one keeps its parts.** They go a level up.

## Each folder is one

You need not make a collection to search in one folder. Each folder that Crowler reads can be looked in like one, with all that is in the folders below it, by words and by meaning as always. So can each part of a website that Crowler reads, by the beginning of its address.

- **In the search window** the menu lists the folders with at least 25 things in them, below your collections. The sign before a name unfolds the folders in it. With `⌘⇧E` (`Ctrl+Shift+E`) on something you found, you look in its folder, however little is there.
- **In the search field** and for programs, a folder goes by its path: `in:~/Code/ferry`.

How many things a folder needs to be offered is set in Settings, under Collections, or as `folders_from` under `look`. With 0 none is.

Folders take next to no room and no time: Crowler notes beside each thing which folders it is in, and keeps a list for each.

## Settings of its own

A collection can have any of these set otherwise than the rest. In `settings.json` they stand under its `settings`, in the same groups and with the same names as for everything:

- `files`: `skip`, `gitignore`, `hidden`, `most_mb`, `kinds`
- `indexing`: `passages`, `passage`, `overlap`, `read_pictures`, `attachments`, `pages_as_pictures`, `page_pictures`, `video_pictures`, `learn`
- `ranking`: all of it, when you search in this collection alone

```json
{
  "collections": [{
    "id": "ferry",
    "name": "The ferry app",
    "about": "Source code and manuals of the timetable app",
    "folders": ["~/Code/ferry"],
    "sources": ["web:docs-example-com"],
    "settings": {
      "indexing": { "learn": { "code": true } },
      "files": { "gitignore": false }
    }
  }]
}
```

Here code is also found by what it does, not only by its words. A part names the one it lies in by its `id`: `"part_of": "ferry"`. A thing that is in several collections is still read in one way: of each setting, the first collection in the list that has it says how, and a part comes before the one it is in.

The `id` never changes, also when you rename the collection. Without one, Crowler makes it from the name.

## From the command line

```sh
crowler collections                                     # all of them, and how much is in each
crowler collections emails                              # the parts of one that is there by itself
crowler folders                                         # folders with much in them; with a folder: those in it
crowler collection "Tax papers" --folder ~/Taxes --only '*.pdf'
crowler collection tax-papers --website https://tax.example/guide --about "Letters and rules"
crowler collection tax-papers --set settings.indexing.read_pictures=true
crowler collection "Tax papers/2025" --folder ~/Taxes/2025   # a part of Tax papers
crowler collection letters --part-of tax-papers
crowler collection tax-papers --remove
crowler search "travel costs" --collection tax-papers
crowler search "travel costs" --collection emails,documents
crowler search "where the tide is worked out" --collection .   # in the folder you are in
```

`crowler collection NAME` makes a collection when there is none of this name, and adds to it otherwise.

## For other programs

With the port and the secret word from [`engine.json`](scripts.md#over-http):

| Request | What it does |
|---|---|
| `GET /v1/collections` | All of them, the parts of one after it, each with how much is in it and its parts (`items`, `kinds`), the names on the way to it (`path`), whether some of it is being read (`reading`), and which of its folders are not there (`missing`) |
| `POST /v1/collections` | Makes one: `name`, and any of `id`, `about`, `part_of`, `folders`, `only`, `skip`, `sources`, `websites`, `apart`, `assistants`, `settings` |
| `GET`, `PATCH`, `DELETE /v1/collections/ID` | Shows, changes or removes one. Send only what should change; `null` puts a setting back. Lists take the place of those before, but for `websites`: these are addresses, which Crowler starts to read and adds to its `sources` |
| `GET /v1/automatic` | Those that are there by themselves, or with `?in=@emails` the parts of one: `id`, `name`, `items`, whether it has parts itself (`more`), and `what` it is: a `sort`, a `source`, a `place` in one, or a `folder`. `find` looks for parts by their name, `all` gives those too that are switched off, `most` says how many |
| `GET /v1/folders` | The outermost folders with much in them, or with `?in=PATH` those in that one: `path`, `items`, and whether there are `more` in it. `least` says from how many things on, `most` how many folders |
| `POST /v1/search` with `"filter": {"collections": ["tax-papers", "~/Code/ferry"]}` | Only what is in one of these. By id (`"@emails"` too), by name, by the names on the way (`"Tax papers/2025"`), or a folder by its path. `"everything"` is a name too. `not_in` leaves some out |

Each result says under `collections` which ones it is in, those above them too. Of `everything` you can change `folders`, `skip` and `settings`: they are those of the settings themselves.

[AI assistants](agents.md#collections) have tools for the same.
