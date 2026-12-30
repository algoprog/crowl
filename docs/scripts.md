# Crowler in your own scripts

While Crowler runs, other programs on your computer can search it, ask it, and hand it things to find. Nothing outside your computer can reach it.

You are making an app that needs a search of its own? [It can use Crowler](apps.md) without seeing your things. You want an AI assistant to find things for you? [Connect it](agents.md) with a click.

## The command line

The engine inside the app is also a command. Give it a short name once:

```sh
# macOS
alias crowler="/Applications/Crowler.app/Contents/Resources/engine/crowler-engine"
# Linux, installed from the .deb
alias crowler="/opt/Crowler/resources/engine/crowler-engine"
```

On Windows it is `resources\engine\crowler-engine.exe` in the folder Crowler is installed in.

```sh
crowler search kitchen tiles
crowler search invoice --kind mail,document --limit 5
crowler search 'in:slack from:anna after:monday "push messages"'
crowler search tides --collection papers   # only in a collection of yours
crowler search tides --collection .        # only in the folder you are in
crowler search tides --collection emails   # only in emails; `crowler collections emails` lists its parts
crowler ask "when do my tiles arrive?"
crowler web borrow checker site:rust-lang.org   # pages of the web, once web search is switched on
crowler show 12                    # the text of result number 12
crowler similar offer.pdf          # what is most like this file, wherever it lies, or like a result by its number
crowler grep -n 'fn \w+_poll' src   # lines in files, as ripgrep finds them, but sooner. The app need not run for it
crowler status
crowler set look.theme dark        # any setting, by its name in settings.json
crowler pause 60                   # no reading for an hour
crowler connect claude-code        # let an AI assistant search with Crowler
```

`--json` prints everything Crowler knows about each result, for other programs. `crowler help` lists the rest.

## Over HTTP

Crowler listens on your computer only, at a port that changes with each start. The port and the secret word every request needs are in `engine.json`, next to `settings.json`. Only you can read that file.

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/Crowler` |
| Windows | `%APPDATA%\Crowler` |
| Linux | `~/.config/Crowler` |

```python
import json, pathlib, urllib.request

at = json.loads((pathlib.Path.home() / "Library/Application Support/Crowler/engine.json").read_text())

def ask(path, body):
    r = urllib.request.Request(f"http://127.0.0.1:{at['port']}{path}", json.dumps(body).encode(),
        {"Authorization": f"Bearer {at['token']}", "Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r))

for hit in ask("/v1/search", {"text": "kitchen tiles", "limit": 5, "filter": {"kinds": ["mail"]}})["results"]:
    print(hit["item"]["title"], hit["item"]["open"])
```

| Request | What it does |
|---|---|
| `POST /v1/search` | `text`, `limit`, and a `filter` with any of `sources`, `collections`, `kinds`, `groups`, `exts`, `people`, `places`, `categories`, `after`, `before` (milliseconds), `pinned`, `looks`, and `without`: groups that are left out, such as `["mail"]` |
| `POST /v1/ask` | `question`, and if you like a `filter` as in a search, and `web`: `true` looks on the web as well, `false` does not. For a question that follows another, `before` has the pairs of questions and answers so far, and `typed` the questions as they were typed: the web learns nothing but these. The answer comes in pieces, each a line that begins with `data:`. The first has the `sources`: an `item` of yours or a page of the `web` each. If the web could not be searched, a `note` there says why |
| `POST /v1/web` | Pages of the web, found with [the service you chose](services.md#the-web), which is Naget at first: `text`, and if you like `limit` (at most 100, though Google and DuckDuckGo give 10 and Brave 20), `after` and `before` (milliseconds). In the text, `site:rust-lang.org`, `-site:example.com`, `after:2026-03` and `before:` hold, too. Each page has its `title`, `url`, `site`, `date`, and in `text` what it says about what you looked for. Where `url` leads over the service's own site, `shown` says where the page is. If a page of Google, Brave or DuckDuckGo could not be read, `note` says why, and `open` is where a browser shows the same search. The text goes to that service, so this answers only once `web.on` is set |
| `GET /v1/item/12` | One item with its text. For a page of a website, `details` has [what it says about itself](crawler.md#what-is-kept): for each thing on it the `type`, the `name`, `facts` such as `rating`, `ratings`, `price` and `currency`, `rows` with the rest, `reviews` and `questions`. With `?data=true` it is also given as the page has it, under `data`. In results, `extra.facts` has the facts |
| `POST /v1/grep` | Lines in files of any folder, as [`crowler grep`](agents.md#grep-for-coding-agents) finds them: `pattern` and `path` (a whole path), and if you like `glob` and `type` (one or a list), `ignore_case`, `literal`, `word`, `multiline`, `hidden`, `ignored`, `before`, `after`, `output` (`lines`, `files` or `count`), `limit` (100, at most 10,000) and `skip` |
| `GET /v1/sources` | What is read, and how far it is |
| `POST /v1/similar` | Things most like one, by what it is about and by the words that tell it apart: `id`, or the `path` of any file, or a `file` you hand over (its `name`, and its `data` in Base64), or a `text`. A `filter` and `limit` go with it as in a search. The file is read for this as far as is needed, and not kept |
| `GET`, `POST /v1/collections` | [Collections](collections.md#for-other-programs): parts of all this, with places and settings of their own. `GET /v1/automatic` lists those that are there by themselves, and `GET /v1/folders` folders, which can be searched in the same way |
| `GET /v1/naget`, `POST /v1/topics`, `/v1/sift`, `/v1/private` | [What services do for Crowler](services.md#for-other-programs): the account, web pages kept here, the sentences that answer, and private collections |
| `GET`, `PATCH /v1/settings` | The settings. Send only what should change; `null` puts a setting back |

`people`, `places` and `categories` go by whole words that stand side by side, and only the last may be the beginning of one: `anna ro` finds Anna Rossi, `Documents/Work` what lies in that folder or below it. `exts` have to be whole.

## Hand Crowler things to find

`POST /v1/ingest/NAME` puts things into the index under a name of your own, such as `plants`:

```python
ask("/v1/ingest/plants", {
    "items": [{
        "id": "7",                          # yours; the same id again replaces it
        "kind": "note",
        "title": "Fern in the hall",
        "text": "Water it twice a week, more in summer.",
        "url": "https://plants.example/7",  # opened when it is picked
        "place": "Hall",
        "author": "Ana",
        "modified": 1798000000000,          # milliseconds
        "version": "3",
    }],
    "done": "whole",
})
```

- **`kind`** is one of `note`, `task`, `event`, `contact`, `message`, `mail`, `post`, `page`, `bookmark`, `document`, `sheet`, `slides`, `code`, `image`, `video`, `audio`, `session`, `file`.
- **`done`**: `"whole"` says these are all there are, and takes out what you handed in before and did not name now. `"part"` leaves the others as they are.
- **Long things** go in `parts` instead of `text`: a list of `{"text", "place"}`, where the place is a page or a heading.
- **Pictures and documents** go in `keep`: `[{"name": "fern.jpg", "data": "…"}]`, in Base64. A part names its picture with `"picture": "fern.jpg"`, an item its document with `"file": "care.pdf"`. Crowler reads the document as it reads files, and a little later the words in the pictures.
- **Only what changed**: `POST /v1/known` with `{"source": "plants", "ids": ["7"]}` gives back the `version` kept of each. List the ids that did not change under `same`.
- **Which [collections](collections.md) it is in**: `"collections": ["garden"]`, by id or name, beside the other fields of an item. Say it each time you hand it in.
- **Things that need no learning**: with `"learn": false` an item is found by its words alone. Say it for what comes in thousands and says little, such as lines of a log.
- **To take things out**, name them under `gone`, or take out all of it in Settings, under What is searched.

If an app keeps its data in a file or a database on your computer, a [recipe](recipes.md) needs no script at all.
