# Websites in Crowler

Crowler can read the websites you name, keep their text and pictures in your own index, and come back to see what changed. All of it stays on your computer.

## Adding a website

Give it an address to start from. That is enough: Crowler reads the start page, follows the links on the same website, and uses the website's own list of pages (its sitemap) and its news feeds where there are any. The address of a feed works as a start, too.

Start at the home page for the whole website. Start further in, as with `https://docs.example.com/guide`, for one part of it: of the website's own lists, Crowler then takes only what lies beneath that address, and it reads that part first. Links may still lead further; `keep` draws a firm line.

| Setting | What it does | At first |
| --- | --- | --- |
| `start` | One or more addresses to start from. They are always read. | |
| `keep` | Only pages that fit one of these patterns. Empty: the websites of the start addresses. | empty |
| `skip` | Pages and pictures that are left out. It wins over `keep`. | empty |
| `depth` | How many links away from the start. 0 reads only the start addresses. Pages from a sitemap or a feed count as one link away. | 4 |
| `pages` | The most pages kept. If you raise it later, the website is read once more to find the others. | 500 |
| `every_hours` | How often to look again. Pages that change are looked at sooner, others later, the start pages never later than this. | 24 |
| `at_once` | Pages asked for at the same time. | 4 |
| `pause_ms` | The least time between two pages, in thousandths of a second. | 250 |
| `robots` | Mind what the website asks of programs. Switch it off only for a website of your own. | on |
| `javascript` | `auto`: run a page's own code only where the page is empty without it. `always`, `never`. | `auto` |
| `pictures` | Keep the pictures in pages. | on |
| `screenshots` | Keep a picture of each page as you would see it. This opens every new or changed page a second time and is much slower. | off |
| `signed_in` | Read the website as you, with the sign-in of a Crowler window. | empty |

**Patterns.** `*` stands for anything: `https://docs.example.com/guide/*`, `*.pdf`, `/blog/*`. Without a `*`, a pattern means that page and all beneath it. A single word, such as `archive`, fits every address with that word in it.

## What is kept

The main text of each page as clean Markdown: without menus, footers, cookie notices and adverts, with its headings, lists, code and tables. Its title, author and dates. And up to 12 pictures of about 200 × 200 or larger, with their captions. PDF and Office files that a page links to are read as well.

**What a page says about itself for programs.** Shops, recipes, events, cafés, films, jobs and many other pages tell search engines in a fixed form what they show, in the words of [schema.org](https://schema.org): how it is rated and by how many, what it costs and whether it is in stock, reviews, opening hours, ingredients and steps, dates and places, questions with their answers. Crowler keeps all of it, whether it stands in a script (JSON-LD), in marks on the page (microdata, RDFa) or in its head (Open Graph).

- In the list of results you see the stars and the price, or when an event begins.
- The preview shows a card with everything: ratings, prices and offers, reviews, and whatever else the page says.
- All of it is found by a search, and [answers](../README.md) and [AI assistants](agents.md) read it as well.
- Other programs get it with [`GET /v1/item/12`](scripts.md#over-http).

This goes for all pages that Crowler reads: those of websites you name, and those of bookmarks and pages you visit often, if you have it read these.

The same page under several addresses is kept once.

Little room is needed: pictures are made at most 1280 dots wide or high and packed as WebP, mostly 50 to 250 KB each, and what Crowler remembers about a website, to see what changed, is about 300 bytes a page. The most room goes to pictures: leave `screenshots` off, and switch `pictures` off too, for websites where the text is what counts.

## When a page changes

Crowler asks the website only whether something changed since the last time. If so, it reads the page again and compares what there is to read. New adverts, view counters, one more rating and “updated 3 hours ago” are not a change; a new price is. The number of ratings is brought up to date all the same.

After a change Crowler comes back in half the time, down to one hour. When nothing changed it waits half as long again, up to 30 days. A page that is not there twice in a row, or once and also missing from the website's own list, is taken out of the index. If it cannot be reached for another reason, what is known of it stays. A picture that did not come is asked for again the next time.

## Being a good guest

Crowler says who it is, minds `robots.txt`, `noindex` and `nofollow`, keeps the pause a website asks for, and backs off when a website says it is busy. If that means waiting longer than a minute, it stops, tells you until when, and goes on later. It does not disguise itself or get round blocks. A website that does not want to be read is left alone, and its status says so. (This is about the websites you name. [Looking for something with Google, Brave or DuckDuckGo](services.md#the-web) opens their page as your browser would.)

A public website can never lead Crowler to addresses inside your own computer or network. Such an address is read only if you typed it yourself.

## Websites you are signed in to

Sign in once in a Crowler window, then choose that window's profile. Crowler only opens pages to read them. It never follows links that log out, delete, unsubscribe, mark as read or otherwise change something; when in doubt it leaves the page out. If the sign-in ends, Crowler stops, keeps what it has and tells you. The sign-in is in the app: while only the engine runs (`crowler serve`), such a website is left as it is.

Many websites mark their signed-in pages “not to be indexed”. Crowler honours that. If the website is yours or your team's, switch `robots` off to read them.

## Pages that need JavaScript

Some pages are empty until their own code has run. Crowler notices that, opens such a page in a hidden window of its own, and reads what is there once nothing has come for a moment and its code has nothing left to do. That takes a few seconds a page, and two are opened at a time. The window is a visitor nobody knows, and what a page leaves behind in it is forgotten when Crowler ends; only for a website you are signed in to does it have your sign-in. If a page cannot be opened, what is known of it stays, and Crowler tries again later.

All other pages are read without a window, which is much faster.

## When something is missing

The website's status lists the pages that failed and why, when they are tried again, and how many were left out for which reason.

- *Few pages:* raise `depth` or `pages`, or look whether `keep` is too narrow.
- *Empty pages:* the website needs JavaScript; set “Pages that build themselves” to “Always”.
- *“The website asks programs not to read it”:* that is its owner's choice.
- *Calendars, filters and sorted lists:* Crowler leaves these after a few pages on purpose, because they never end.
