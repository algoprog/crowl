# Collections

A collection is a part of what Crowler keeps: folders, apps, accounts and websites that belong together, such as your tax papers, the code of a project, or the handbook of a machine. You can search in it alone, and it can have settings of its own.

There is always one, **Everything**. It is what you search in when you choose nothing else.

## Nothing is kept twice

A file, a page or a mail may be in as many collections as you like. Crowler reads it once, keeps it once and learns it once, and only notes beside it which collections it is in. So a second collection with the same folder takes no more room and no more time, and a folder inside another is not read twice either.

- **What is in a collection** is said by its folders, by its sources (a whole app, browser, account or website), or by the program that [hands a thing in](scripts.md#hand-crowler-things-to-find).
- **Taking something out of a collection,** or removing the collection, changes that note. What nobody else has a use for is then taken out of Crowler: files in folders that you chose for this collection alone. Websites and accounts stay, under their own pages in Settings.
- **Your files are never touched.**

## Make one

In Settings, under **Collections**. As soon as there is one, the search window has a menu to choose where to look, and `⌘E` (`Ctrl+E`) goes from one to the next. In the search field, `in:tax-papers` does the same.

| What it has | What it means |
|---|---|
| Folders | Everything in them, in all folders below too. They need not be among those under Files |
| Only these files | Written as in a `.gitignore` file: `*.pdf`, `/reports/`. None: all of them |
| Left out | The same, for what does not belong to it. What is left out under Files is left out here too |
| Apps, browsers, accounts and websites | All that is in them |
| Found only when you look in it | Its things no longer show up in Everything |
| Open to AI assistants | When it is off, [assistants](agents.md) neither find what is in it nor hear that it is there |
| Read otherwise than the rest | Its own settings, see below |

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

Here code is also found by what it does, not only by its words. A thing that is in several collections is still read in one way: of each setting, the first collection in the list that has it says how.

The `id` never changes, also when you rename the collection. Without one, Crowler makes it from the name.

## From the command line

```sh
crowler collections                                     # all of them, and how much is in each
crowler collection "Tax papers" --folder ~/Taxes --only '*.pdf'
crowler collection tax-papers --website https://tax.example/guide --about "Letters and rules"
crowler collection tax-papers --set settings.indexing.read_pictures=true
crowler collection tax-papers --remove
crowler search "travel costs" --collection tax-papers
```

`crowler collection NAME` makes a collection when there is none of this name, and adds to it otherwise.

## For other programs

With the port and the secret word from [`engine.json`](scripts.md#over-http):

| Request | What it does |
|---|---|
| `GET /v1/collections` | All of them, each with how much is in it (`items`, `kinds`), whether some of it is being read (`reading`), and which of its folders are not there (`missing`) |
| `POST /v1/collections` | Makes one: `name`, and any of `id`, `about`, `folders`, `only`, `skip`, `sources`, `websites`, `apart`, `assistants`, `settings` |
| `GET`, `PATCH`, `DELETE /v1/collections/ID` | Shows, changes or removes one. Send only what should change; `null` puts a setting back. Lists take the place of those before, but for `websites`: these are addresses, which Crowler starts to read and adds to its `sources` |
| `POST /v1/search` with `"filter": {"collections": ["tax-papers", "ferry"]}` | Only what is in one of these. By id or by name. `"everything"` is a name too |

Each result says under `collections` which ones it is in. Of `everything` you can change `folders`, `skip` and `settings`: they are those of the settings themselves.

[AI assistants](agents.md#collections) have tools for the same.
