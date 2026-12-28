# Recipes: teaching Crowler to read another app

A recipe is a small text file that says where an app keeps its data and how to turn that data into things Crowler can find. If you know a little SQL, you can write one in half an hour. No code, and nothing to install.

The recipes that come with Crowler are in `recipes/apps`. Yours go in the `recipes` folder next to Crowler's settings, one file for each app, with the ending `.toml`. A file with the same `id` as one of Crowler's own replaces it, so you can also copy one of ours and change it.

Crowler only ever reads. It copies the app's database to a temporary folder, asks the copy, and deletes it. The app can stay open.

## One full example

An app called Pantry keeps its recipes in a SQLite database. Save this as `pantry.toml`:

```toml
id = "pantry"
name = "Pantry"
about = "Recipes, with their photos"
apps = ["Pantry.app"]

[files]
macos = ["~/Library/Application Support/Pantry/pantry-*.db"]
windows = ["%APPDATA%/Pantry/pantry-*.db"]
linux = ["~/.local/share/pantry/pantry-*.db"]

[[read]]
kind = "note"
dates = "unix"
text_is = "markdown"
open = "pantry://recipe/{ext}"
needs = ["recipes.body"]
optional = ["r.favourite"]
sql = """
SELECT r.uuid          AS ext,
       r.name          AS title,
       r.body          AS text,
       c.name          AS place,
       r.created_at    AS created,
       r.updated_at    AS modified,
       r.favourite     AS starred,
       r.photo_path    AS picture,
       r.servings      AS extra_servings
  FROM recipes r
  LEFT JOIN categories c ON c.id = r.category_id
 WHERE r.deleted = 0
"""
```

Start Crowler again. Pantry is now in the list of apps, switched off like all others. Switch it on, and its recipes come in.

## How to find out what to write

1. Find the database. On a Mac, most are in `~/Library/Application Support` or `~/Library/Group Containers`, with names that end in `.sqlite` or `.db`.
2. **Work on a copy.** Copy the file, and the ones beside it that end in `-wal` and `-shm`, to your desktop.
3. Look inside with `sqlite3 copy.sqlite ".schema"` in the terminal, or with a free program such as DB Browser for SQLite.
4. Write the `SELECT` there until it gives one row for each thing you want to find. Then name the columns as below.
5. Put it in a recipe. If something is wrong, Crowler shows the recipe by name in the list of apps, with what to correct. The other apps go on working.

## The top of the file

| Name | What it is |
|---|---|
| `id` | Short, in small letters, digits and dashes. Never change it later: the settings and all found items go by it. |
| `name` | The app's name, as people see it. |
| `about` | One line that says what is read. |
| `apps` | On a Mac, the app's file name in Applications (`"Things3.app"`). With it, Crowler can say "this app is here, but needs Full Disk Access" before it is allowed to look for the data. |

## `[files]`: where the data is

`macos`, `windows` and `linux` each hold a list of places. Leave out the systems the app does not run on.

- `~` is your home folder, `%APPDATA%` and `%LOCALAPPDATA%` are the folders Windows calls that. On a Mac both stand for `~/Library/Application Support`, and on Linux for `~/.config` and `~/.local/share`.
- `*` stands for any name, also in the middle of a path: `~/Library/Pantry/*/data.db`.
- `use = "newest"` (the default) takes the file that changed last. `use = "all"` reads every file found, for apps with one database for each account.
- Some apps keep a list of folders in a JSON file. Name that file as the place, and add `listed`: the path in it to the folders, such as `listed = "vaults.*.path"`. With `then = "metadata.db"` the file of that name in each folder is read.

If the data is in an unusual place on your computer, you do not need another recipe: set the folder in the settings of that app.

### A second database

Some apps keep one part in another file. Name it, and use the name in the SQL:

```toml
[also.marks]
macos = ["~/Library/Application Support/Pantry/marks.db"]
```

```sql
SELECT m.id AS ext, m.words AS text FROM marks.highlights m
```

When the second file is not there, only the parts that ask it are passed over.

## `[[read]]`: what to take

You can have several, one after the other: one for the books, one for the highlights in them. Each has:

| Name | What it is |
|---|---|
| `kind` | What the items are: `note`, `task`, `event`, `contact`, `message`, `mail`, `document`, `image`, `audio`, `video`, `bookmark`, `page`, `post`, `code`, `folder`, `session`, `file`. |
| `sql` | The question. Its columns become the fields of the item (next table). |
| `dates` | What the dates count from (see below). |
| `open` | The address that opens the item, with columns in braces: `"things:///show?id={ext}"`. What is put in is made safe for an address. Without it, the app itself is opened. A path below the data is given from the data's folder: `"storage/{ext}.pdf"`. |
| `text_is` | `plain` (the default), `html`, `markdown` or `rtf`. HTML and RTF are turned into plain text. |
| `needs` | Tables (`"notes"`) and columns (`"notes.body"`) without which this part is passed over in silence, for older versions of the app. |
| `optional` | Columns that some versions do not have, written exactly as in the SQL (`"r.favourite"`). Where they are missing, they count as empty. |

### The columns

Only `ext` is required. Give your columns these names with `AS`:

| Column | What it is |
|---|---|
| `ext` | What the app calls the item (its number or id). It must stay the same from one reading to the next. |
| `title` | Its name. Without one, the first line of the text is used. |
| `text` | The words in it. `html` is the same for a column that holds HTML when the others do not. |
| `place` | Where it is, for people: a list, a folder, a notebook. |
| `author`, `people` | Who wrote it, and everyone in it. Several people go one on each line: `group_concat(name, char(10))`. |
| `created`, `modified` | When it was made and last changed. For an event, `created` is when it starts. |
| `used`, `uses` | When it was last opened, and how often. |
| `starred` | 1 when it is a favourite, flagged or pinned. |
| `picture`, `caption` | A picture that belongs to it: a path (from the data's folder, or a full one) or the picture itself, and the words for it. |
| `at` | Where in the item a passage is, such as "page 12". |
| `open` | An address of its own, when `open` above cannot be made from the other columns: a page on the web, an address your SQL puts together (`'myapp://item/' \|\| id`), or a file below the data. Anything else is left out, since others may have written it, such as the author of a news feed. For a file elsewhere, give its path as `extra_path` and write `open = "{extra_path}"` above. |
| `kind` | A kind of its own, when one question gives several kinds. |
| `mime`, `size`, `version` | The type of file, its size in bytes, and a mark that changes when the item does. All can be left out. |
| `extra_...` | Anything else worth showing: `extra_due`, `extra_servings`. |

**Several rows for one item.** When rows that follow each other have the same `ext`, they become one item with a passage or a picture for each row. That is how a book gets all its highlights. Add `ORDER BY ext` so that they do follow each other.

### Dates

| `dates` | Counts | Typical for |
|---|---|---|
| `unix` | seconds since 1970 | most apps |
| `unix-ms` | thousandths of a second since 1970 | Electron apps |
| `unix-us` | millionths of a second since 1970 | Firefox |
| `apple` | seconds since 2001 | most Mac apps |
| `apple-ns` | billionths of a second since 2001 | Messages |
| `webkit` | millionths of a second since 1601 | Chrome |
| `ticks` | ten-millionths of a second since the year 1 | Windows apps |
| `text` | written out, "2026-03-14 09:05" | |

Not sure? Take a date from the database and compare: 1.77 billion is `unix`, 794 million is `apple`, and thirteen digits are `unix-ms`.

## Apps that do not use SQLite

**JSON.** `from = "json"` for one file, `from = "jsonl"` for a file with an object on each line. `items` is the path to the things in it, and `fields` says where each column is:

```toml
[[read]]
from = "json"
kind = "bookmark"
dates = "unix-ms"
items = "lists.*.links.*"
[read.fields]
ext = "id"
title = "name"
open = "url"
created = "addedAt"
```

In a path, names are divided by dots, `*` stands for every entry, and a number takes one entry of a list.

**A folder of notes.** `from = "files"` makes an item of each file, with its name as the title and its folder as the place:

```toml
[files]
macos = ["~/Notes"]

[[read]]
from = "files"
kind = "note"
match = ["*.md"]
skip = [".*", "Archive"]
text_is = "markdown"
open = "myapp://open?path={path}"
```

In Markdown, the title, the date and the tags at the top of a note are understood, and pictures in it come along. In `open` you can use `{path}`, `{title}` and `{folder}`.

## When a recipe does not work

| What you see | What it means |
|---|---|
| The recipe is in the list, "A correction in the recipe" | A name is wrong or missing. The line under it says which. Words Crowler does not know are refused, so that a typing mistake does not go unnoticed. |
| "no such column" | The app's database has no such column in your version. Correct it, or name it in `optional`. |
| "rows have the same `ext`" | Two different things have the same id, or rows of one item do not follow each other. Add `ORDER BY`. |
| "it is locked with a password, or is not a database" | The app encrypts its data. A recipe cannot read it. |

To see what a recipe gives, without any of your texts being shown, developers can run `cargo run -p crowler-apps --example try -- pantry --recipes FOLDER`, where `FOLDER` holds the recipe: it prints only counts, dates and warnings.
