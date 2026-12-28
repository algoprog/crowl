# Let your app search with Crowler

Any app on the computer can use Crowler as its search engine. It hands Crowler its things and gets them back as the user types: by words, by the beginning of a word, and by meaning, for texts and pictures. It needs no model, no index and no server of its own.

Each app has an index to itself. It cannot see the user's files and messages, nor what other apps handed in, and its things do not show up in the user's own results. The user sees each app in Settings, under What is searched, and can shut it out there.

To hand something in so that the user finds it in Crowler itself, see [Crowler in your own scripts](scripts.md).

## In short

```python
import json, os, pathlib, sys, urllib.request

home = pathlib.Path.home()
folder = {"darwin": home / "Library/Application Support/Crowler", "win32": pathlib.Path(os.environ.get("APPDATA", home)) / "Crowler"}.get(sys.platform, home / ".config/Crowler")

def crowler(path, body, key=None):
    at = json.loads((folder / "connect.json").read_text())
    r = urllib.request.Request(f"http://127.0.0.1:{at['port']}{path}", json.dumps(body).encode(),
        {"Authorization": f"Bearer {key or at['word']}", "Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r, timeout=30))

# once: keep the key as you would keep a password
key = crowler("/v1/apps/connect", {"id": "garden-diary", "name": "Garden diary"})["key"]

# whenever something changes
crowler("/v1/ingest/entries", {"items": [
    {"id": "7", "title": "Quince", "text": "Pruned it in March, before the buds opened."},
    {"id": "8", "title": "Medlar", "text": "Planted by the wall, where it gets the morning sun."},
], "done": "whole"}, key)

# as often as you like
for hit in crowler("/v1/search", {"text": "quince", "as_is": True, "limit": 5}, key)["results"]:
    print(hit["item"]["ext"], "".join(hit["title"]))
```

## Connect

While Crowler runs, there is a file `connect.json` in its folder. Only the user's own programs can read it.

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/Crowler` |
| Windows | `%APPDATA%\Crowler` |
| Linux | `~/.config/Crowler`, or `$XDG_CONFIG_HOME/Crowler` where that is set |

```json
{ "port": 50123, "word": "…", "pid": 4321, "version": "0.1.0" }
```

With the `word` an app can do one thing: `POST /v1/apps/connect` with its `id` (small letters, digits, `-`, `_`, `.`) and its `name`, as the user knows it. The answer is `{"key": "…"}`. Every other request carries this key: `Authorization: Bearer KEY`.

Read the port anew when nobody answers there: it changes each time Crowler starts. The key stays. If the computer went off without warning, an old `connect.json` may be left behind: when no process with its `pid` runs, take it as not there.

**Be ready to search without Crowler.** It may not be running, not be installed, or not be for you:

| What happens | What it means | What to do |
|---|---|---|
| No `connect.json`, or nobody answers | Crowler is not running | Search by yourself. Look again now and then |
| `401` | Crowler does not know the key, or no longer has what you handed in | Connect again, and hand in everything |
| `403` when connecting | The user has shut your app out in Settings | Search by yourself, and do not ask again before your next start |

**If your texts must not leave the computer**, say `"local": true` when you connect. The user may have Crowler use a server for search by meaning. Your things are then found by their words alone, no text of yours goes to that server, and the status says `"meaning": "off"`.

Connecting again always begins with nothing, for safety: whoever comes without the key of before may be somebody else. Crowler forgets an app that has not come for 90 days.

A web page cannot connect, only a program on the computer.

## Hand in

`POST /v1/ingest/NAME` takes things into a source. The name is yours: use one per sort of thing, such as `entries` and `plants`.

```json
{
  "items": [{ "id": "7", "title": "Quince", "text": "Pruned it in March.", "version": "3", "extra": { "bed": "south" } }],
  "gone": ["5"],
  "done": "part"
}
```

An item needs an `id`, and a `title` or a `text`. All the rest is up to you: `kind`, `url`, `place`, `author`, `people`, `created`, `modified`, long things in `parts`, pictures and documents in `keep`. They are the same as [in scripts](scripts.md#hand-crowler-things-to-find). Five things are worth knowing:

- **`extra`** holds anything you want to have back or to filter by.
- **`collections`** is a list of names of your own: `["2026", "shared with Ben"]`. An item can be in as many as you like, is kept only once, and a search can look in some of them alone. What an item is in goes with it each time you hand it in. With a `/` in it a name is a part of another: a search in `garden` finds what is in `garden/south bed`, too.
- **`"learn": false`** leaves an item to its words. Learning what a text means takes far longer than reading it, so say it for what comes in great numbers and says little, such as lines of a log. Of everything else an app hands in, Crowler learns the meaning, code too.
- **`done`**: `"whole"` says these are all there are in this source, and takes out the others. `"part"` leaves the others.
- **Only what changed**: `POST /v1/known` with `{"source": "entries", "ids": ["7", "8"]}` gives back the `version` of each that is there. Hand in the others, and name the unchanged ones under `same` if you say `"whole"`.

The answer is `{"taken": 1, "warnings": []}`. From then on the item is found by its words. Its meaning is learned in the background, some twenty passages a second. An item that Crowler cannot take gets a `400`, and `error` says what is wrong with it.

Send very many in pieces of a few hundred items. `DELETE /v1/source/NAME` takes out all of a source.

## Search

`POST /v1/search`:

| Field | What it does |
|---|---|
| `text` | What the user typed. Without it you get the newest things |
| `typing` | `true` while the user is still typing: the last word may be the beginning of one, and the answer comes at once |
| `as_is` | `true`: quotes, a minus and `from:` have no special meaning. Best for a search field that does not explain them |
| `limit` | How many, 40 if you do not say |
| `filter` | Any of `sources` (the names you handed things in under), `collections`, `kinds`, `people`, `places`, `after` and `before` (milliseconds), `pinned`, and `extra`: `{"extra": {"bed": ["south", "west"]}}` finds what has one of these there |

**`people` and `places`** go by whole words that stand side by side, and only the last may be the beginning of one: `anna` and `anna ro` find Anna Rossi, `nna` does not. `south bed` finds the place `Garden / South bed`. What is under **`extra`** has to be the same in full. Of several in one list one is enough, and everything the filter names has to hold.

```json
{ "results": [{
    "item": { "id": 12, "ext": "7", "source": "entries", "title": "Quince", "open": "", "extra": { "bed": "south" } },
    "title": ["", "Quince", ""],
    "text": ["Pruned it in March."],
    "score": 0.93
}] }
```

- **`item.ext`** is your id, and `item.open` the `url` you gave. `item.id` is Crowler's number for it.
- **`title` and `text`** come in pieces. Every second piece is a match: show it bold.
- **`score`** says how well a result fits, compared with the others of the same answer.

Results come in the order of how well they fit. If newer things should come first, or those that are opened often, say so when you connect: `"ranking": {"fresh": 1}`. The names are those under `ranking` in `settings.json`. To change this later, your name or `local`, connect once more with your key and say all three.

More to ask:

| Request | What it does |
|---|---|
| `GET /v1/complete?text=qui` | Ends the word that is being typed |
| `GET /v1/item/12` | One item with all its text |
| `GET /v1/item/12/similar` | Others like it |
| `POST /v1/similar` with `{"file": {"name": "plan.pdf", "data": "…"}}` | What is most like a file you hand over, its `data` in Base64. Or like a `text`. Neither is kept |
| `GET /v1/item/12/picture?most=360` | Its picture, in this size at most |
| `POST /v1/item/12/opened` with `{"words": "qui"}` | The user picked it for these words. The next time it comes first |
| `POST /v1/look` with the bytes of a picture | Gives back `{"picture": "…"}`. Put that in a search, and it finds what looks like it |
| `POST /v1/wake` | Gets search by meaning ready. Send it when your search field is opened |
| `GET /v1/status` | How many items there are, how many passages are still to be learned, whether search by meaning is `ready`, comes `soon` or is `off`, and whether texts [stay on this computer](#what-keeps-things-apart-and-what-does-not) for it |
| `DELETE /v1/apps/YOUR-ID` | Leave. Crowler forgets you and all you handed in |

## Only the vectors

If your app has an index of its own and only needs vectors, Crowler makes them. Nothing of the texts is kept. The request is the one OpenAI made common, so most libraries can send it: set their address to `http://127.0.0.1:PORT/v1` and their key to yours.

```json
POST /v1/embeddings
{ "input": ["Pruned it in March.", "Planted by the wall."], "encoding_format": "base64" }
```

- **`input_type`: `"query"`** for what the user searches for. Leave it out for what is to be found. The two are made differently, and results are better for it.
- **`model` in the answer** names the space the vectors are in. Keep it with them: only vectors with the same name can be compared. When it changes, make yours anew. `GET /v1/status` has it too, under `vectors`.
- **`dimensions`** gives shorter vectors, up to the length they have.
- **`503`** means not now: Crowler is still getting ready, or the user has paused it. Questions are answered during a pause too.

## In JavaScript

This one connects when it has to, and says `null` when the app should search by itself.

```js
import { readFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join } from 'node:path'

const { platform, env } = process
const folder = join(platform === 'win32' ? env.APPDATA : join(homedir(), platform === 'darwin' ? 'Library/Application Support' : '.config'), 'Crowler')

export class Crowler {
  /** `key` is the one you kept, `keep` keeps a new one, `everything` gives all there is to find: [{ id, title, text }]. */
  constructor({ id, name, key, keep, everything }) { Object.assign(this, { id, name, key, keep, everything, out: false }) }

  async send(path, body, key) {
    const { port, word } = JSON.parse(await readFile(join(folder, 'connect.json'), 'utf8'))
    return fetch(`http://127.0.0.1:${port}${path}`, { method: 'POST', headers: { authorization: `Bearer ${key || word}`, 'content-type': 'application/json' }, body: JSON.stringify(body) })
  }
  async connect() {
    const r = await this.send('/v1/apps/connect', { id: this.id, name: this.name })
    this.out = r.status === 403
    if (!r.ok) return false
    this.key = (await r.json()).key
    await this.keep(this.key)
    return (await this.send('/v1/ingest/all', { items: await this.everything(), done: 'whole' }, this.key)).ok
  }
  async ask(path, body) {
    if (this.out) return null
    try {
      if (!this.key && !await this.connect()) return null
      let r = await this.send(path, body, this.key)
      if (r.status === 401) r = await this.connect() ? await this.send(path, body, this.key) : null
      return r?.ok ? await r.json() : null
    } catch { return null }
  }
  changed(items, gone = []) { return this.ask('/v1/ingest/all', { items, gone, done: 'part' }) }
  search(text, typing = false) { return this.ask('/v1/search', { text, typing, as_is: true, limit: 20 }).then(a => a && a.results) }
}
```

## What keeps things apart, and what does not

- Crowler answers only on this computer, and only who has a key.
- With its key an app gets at its own things and nothing else: not at the user's, not at the settings, not at other apps' things.
- The keys keep honest apps apart. They are no wall against a harmful program that runs as the user. Such a program can read the user's files by itself, Crowler's folder among them.
- What an app hands in is a copy on this computer, in Crowler's folder. It is deleted when the user shuts the app out, when the app leaves, and after 90 days without a visit.
- Crowler learns the meaning of texts on this computer, unless the user has it use a server for that. Then your texts go to that server too, if you did not ask for `"local": true` when you [connected](#connect). `GET /v1/status` tells you which it is: `vectors.local` is `true` when the texts stay on the computer, `false` when they go to a server.
- The model behind search by meaning is for non-commercial use. This is so for your app's searches and vectors as well: see [Licence](../README.md#licence).
