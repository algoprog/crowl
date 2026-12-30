# Services that Crowler can ask

Crowler finds your own things without anybody's help. For a few things more it can ask a service: one that runs a language model, or one that knows the web. Each part is off until you switch it on.

| What it does | In Settings, under | Which service | What goes there |
|---|---|---|---|
| Answers your questions, and labels your things if you like | Answers | The language model of your choice: Ollama, vLLM, OpenAI, OpenRouter, or any server that speaks OpenAI's language | Your question, and the passages that may answer it. For labels, the name of each thing and the beginning of its text. Pictures too, if the model can look at them |
| [Searches the web](#the-web) when you press ⌥↩ (Alt+Enter) | Web search | [Naget](https://naget.com), a search engine for the web, unless you choose Google, Brave or DuckDuckGo | What you look for there |
| [Keeps web pages about a subject](#web-pages-kept-here), to search them on this computer, also without the internet | Web search | Naget | The subject, when its pages are fetched |
| [Shows only what answers you](#only-what-answers-you) of what was found | Answers | Naget | What you asked, and the passages that may answer it |
| [Has the same collections on all your computers](#private-collections) | Collections | Naget | What is in them, encrypted so that Naget cannot read it |

[Your online accounts](accounts.md) and [the websites you name](crawler.md) are another matter: there Crowler only reads.

## An account

Naget searches the web a few times a day without one, and Google, Brave and DuckDuckGo need none at all. The rest of what Naget does needs an account there. Press **Sign in** beside its name, under Web search in Settings or wherever else it is needed: Naget's own page opens in a window, and there Crowler makes a key for itself. It keeps this key in your keychain, and nothing else of the sign-in. You can also make a key yourself at [naget.com/developer/keys](https://naget.com/developer/keys) and choose **Enter a key**. Keys are taken back on that page, too.

Under Web search you see what your account has left. Of December 2026: the context filter takes no credits, 100 web pages to keep take about 0.2 credits, and 1,000 credits are one US dollar. A search of the web takes credits as well, and some are free each day. These free ones do not count for pages to keep.

## The web

Type, then press ⌥↩ (Alt+Enter). What stands in the field goes to a search service only then, never while you type, and nothing from your files and accounts goes along. Answers and AI assistants can look on the web, too; each has a switch of its own.

Naget is asked unless you choose another service, in Settings under Web search:

| Service | How Crowler asks it | Pages for each search |
|---|---|---|
| Naget | As a program does, with your account if you have one. It says the most about each page | Up to 50 |
| Google | It reads the page that Google shows to a browser | Up to 10 |
| Brave | It reads the page that Brave Search shows to a browser | Up to 20 |
| DuckDuckGo | It reads DuckDuckGo's page for simple browsers | Up to 10 |

For the last three Crowler opens the page with the results out of sight, and takes from it the title, the place and the few lines about each. It opens one page for each search, and only when you search, or an assistant or a script that you let. It uses no account of yours. When such a page asks about cookies, Crowler says no. What it leaves behind is forgotten when Crowler ends.

Know this before you choose one of them:

- **They want people there, not programs.** Each asks programs in its `robots.txt` to leave these pages alone, and [Google's terms](https://policies.google.com/terms) forbid programs to read them in spite of that. Crowler's window looks like an ordinary browser to them; only DuckDuckGo is asked under Crowler's own name first. So Crowler reads them only if you choose such a service.
- **They may ask whether you are a person.** Then you see their page in a window of Crowler, answer there, and the search goes on by itself. Crowler never answers that for you. When an AI assistant or a script was asking, it hears that you have to do this, and none of them asks that service again for 15 minutes, or until you have answered.
- **Their pages change.** It may then take a newer version of Crowler to read them. Until you have it, one button shows the same search in your browser.
- **They can see which result you open.** Links of Google and Brave lead over their own site first. Crowler goes there for you when you open or copy one, and hands your browser the address of the page itself.

## Web pages kept here

In Settings, under Web search, name a subject, such as *how tides work*, and other words for it if you like. Crowler asks Naget which pages it has about it, and shows how many there are and what they cost. After your yes it fetches their text, up to 1,000 pages of a subject.

From then on ⌥↩ finds them without asking anybody. Where the web is searched as well, they stand first, and when the internet is away they are what there is. If you want, they are found with everything else, too. Each subject is also a part of the [collection](collections.md#those-that-are-there-by-themselves) Web pages.

Pages do not renew themselves. **Fetch them again** puts the pages there are now in the place of those you have, and shows first what that costs.

## Only what answers you

Naget's context filter reads the passages that Crowler found, and leaves the sentences that answer your question. It has three switches, in Settings under Answers:

- **In the results:** once you stop typing, the first 10 results show these sentences, and in the preview they are marked. One word names a thing and asks nothing, so nothing goes out for it.
- **For answers:** the language model gets twice as many passages, and of these only what answers.
- **For AI assistants:** they get these sentences instead of whole passages, and have less to read.

For this, passages of your things go to naget.com, where they can be read. [Naget's privacy page](https://naget.com/privacy) says what happens with them. Passages of mail and messages go there only if you switch that on as well, and [what is in a private collection](#private-collections) never does.

## Private collections

A private collection is the same on all your computers. Each finds what the others put into it, by words and by meaning, like its own things. You set them up in Settings, under Collections.

**On the first computer,** choose a collection and press **Keep it there**. It may be one of yours, one that is there by itself, such as Notes, or everything. Then copy its code.

**On the others,** sign in to the same account, and paste the code under **Add one of another computer**. The collection appears there under the same name. What you add to it on that computer comes back to the first one. AI assistants do not look in it until you let them.

- **It is encrypted before it leaves.** The key is made on your computer and stays in its keychain. It goes to another computer only in the code that you copy. Naget sees how large the collection is and when it changes. It sees neither what is in it nor what you call it: there it goes by a name made up by chance, such as `crowler-c65d97cd9faf`.
- **The code opens it.** Whoever has the code and your account can read all of it, so send it only in a way you would send a password. As long as one computer has the collection, you can copy the code there. When none has it any more, nobody can open what is at Naget.
- **Words go along, files do not.** Of each thing the others get its text, its name, where it is, people, dates, and what a web page says about itself. Files and pictures stay where they are: a result from another computer says which one it is on. What has an address, such as a web page, opens anywhere.
- **It keeps in step by itself,** every half hour at first. Only what changed is sent.
- **Taking it out** of Crowler on one computer leaves it to the others, with what that computer put in. **Delete it at Naget, too** takes it from all of them. Each keeps its own things, of course.
- **It may take up to 1 GB,** which is free at Naget, until you allow it more with `most_mb`. 1,500 short notes take about 5 MB.

The encrypting is done by a small program of Naget's, `naget-local`. It is not free software, so it does not come with Crowler: Crowler fetches it once from [npm](https://www.npmjs.com/package/@naget/local-darwin-arm64), makes sure that it is the very file it knows, and runs it beside itself. Crowler alone speaks to naget.com. To use another copy of the program, name it in the variable `NAGET_LOCAL_BIN`.

If you copy Crowler's whole folder to a second computer and use both, delete the file `private/computer` in one of them. It holds the name by which a computer knows its own things, and no two may have the same.

## In `settings.json`

```json
{
  "web": { "on": true, "with": "naget", "key": "naget" },
  "naget": {
    "filter": { "results": true, "answers": true, "assistants": false, "of": { "mail": false, "messages": false } },
    "topics": [{ "id": "tides", "name": "Tides", "about": ["how tides work", "tide tables"], "pages": 300 }],
    "topics_everywhere": false,
    "private": [{ "name": "crowler-c65d97cd9faf", "title": "Papers", "of": "papers", "every_minutes": 30, "most_mb": 1000 }]
  }
}
```

`with` is the service that searches the web: `naget`, `google`, `brave` or `duckduckgo`. `key` is the name of Naget's key in the keychain, not the key itself. A private collection is made in Settings or as below, since its own key has to be in the keychain too. `of` says what this computer puts into it: the id of a collection, such as `papers` or `@notes`, or a folder by its path. When it is empty, this computer only takes what others put there.

## For other programs

With the port and the secret word from [`engine.json`](scripts.md#over-http):

| Request | What it does |
|---|---|
| `PUT /v1/key/naget` with `{"key": "…"}` | Keeps your key in the keychain. `PATCH /v1/settings` with `{"web": {"key": "naget"}}` has it used |
| `GET /v1/naget` | The account: whether there is a `key`, and its `credits`, of which `free` end today. `error` says why Naget does not take the key |
| `POST /v1/web` | [Pages of the web](scripts.md#over-http), those kept here first |
| `POST /v1/topics/offer` with `{"about": ["how tides work"], "pages": 300}` | How many `pages` there are, and how many `credits` they take. Nothing is fetched |
| `POST /v1/topics` with `name`, `about`, `pages` and `credits` | Keeps the subject and fetches its pages, for at most so many credits |
| `POST /v1/topic/ID` with `{"credits": 0.2}` | Fetches its pages again. Without `credits` it goes on with a download that broke off |
| `DELETE /v1/topic/ID` | Takes the subject out, with its pages |
| `POST /v1/sift` with `{"text": "…", "items": [12, 15]}` | Of these results, the sentences that answer, each with the number (`ord`) of its passage. At most 20 results at a time, and only while the filter is on for results |
| `GET /v1/private` | The private collections: `name` at Naget, `title`, `of`, how many things are in it from here (`own`), its size at Naget (`bytes`), and when it was last the same here and there (`at`) |
| `POST /v1/private` with `{"of": "papers"}` or `{"code": "…"}` | Keeps a collection there, or adds one of another computer. `title` names it otherwise |
| `GET /v1/private/NAME/code` | Its code. It is as good as the key |
| `DELETE /v1/private/NAME` | Takes it out here; with `?everywhere=true` at Naget as well |
| `PATCH /v1/source/private:NAME` with `{"do": "read"}` | Brings it in step now |
