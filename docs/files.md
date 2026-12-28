# Files

Crowler reads the folders you choose and finds what is in your files: their words, their pictures, the words in those
pictures, and the moments of your videos. Everything stays on this computer. Reading a file never changes it, and
nothing in a file is run.

## Which files are read

| Files | What is taken from them |
| --- | --- |
| Text, logs, LaTeX (`.txt`, `.log`, `.tex`…) | The text, in any common encoding. Of a very long file, the beginning and the end. |
| Markdown | The text by heading; the title, author and date it states. |
| Source code, settings, JSON, YAML, XML | The text and the language. |
| Jupyter notebooks | Notes, code, and what the code printed. |
| Web pages (`.html`, `.mht`) | The main text, without menus and notices, and title and author. |
| PDF | The text in the order one reads it, also from columns; notes and form fields, title, author, date. [Scans](#scans-and-the-words-in-pictures) are read from their picture, and so are the words in charts and screenshots. Pages with figures are also [looked at](#pages-as-pictures). |
| DjVu (`.djvu`, `.djv`) | The text that came with it, by page, or else [the words on its pages](#scans-and-the-words-in-pictures); title, author. |
| Word (`.docx`, `.doc`), RTF, OpenDocument text | The text, footnotes and comments, title, author, date; charts as their tables, and larger pictures, in `.docx` and `.odt`. |
| PowerPoint (`.pptx`, `.ppt`), OpenDocument slides | The text by slide, speaker notes; charts as their tables, and larger pictures, in `.pptx` and `.odp`. |
| Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`), OpenDocument sheets, CSV | Each row with the names of its columns, by sheet. |
| Pages, Numbers, Keynote | The picture of the first page that these apps keep in the file, and the words in it. |
| E-books (`.epub`) | The text by chapter, title, author, cover. |
| Mail (`.eml`, `.msg`, `.mbox`) | Who, when, the text, and the text of attached documents. |
| Calendars and contacts (`.ics`, `.vcf`) | Events with time, place and people; names, numbers and addresses. |
| Subtitles (`.srt`, `.vtt`) | What is said, by the minute. |
| Archives (`.zip`, `.tar`, `.tar.gz`) | The names of the files inside, not what is in them. |
| Pictures | The picture itself, the words in it, size, camera, date and place taken. On a Mac: everything Preview opens, also HEIC, AVIF and raw photos. On Windows and Linux: JPEG, PNG, GIF, WebP, BMP and TIFF. A letter or fax in one TIFF is a document with pages. |
| Drawings (`.svg`) | The words in them. |
| Sound (`.mp3`, `.m4a`, `.flac`, `.ogg`, `.wav`, `.aiff`…) | Title, artist, album, lyrics, length. What is said in them is not written down. |
| Video (`.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`, `.wmv`, `.mpg`…) | Its [key moments](#videos), and the words in them; title, length, size of the picture, date. |

The text of documents is kept as Markdown, with its headings, lists and tables. So a long document is cut where a part of
it begins, a row of a table keeps the names of its columns, and the preview shows both as they were. In a PDF, where
nothing says what is a heading or a table, Crowler sees it from where the letters stand and how large they are. Words split
at the end of a line are put together again, in scans too.

Pictures found inside documents and mails are kept in the index as small copies. Pictures that are files of their own,
PDF, DjVu and TIFF files and videos are looked at where they are, so only the tiny ones for lists are kept.

Every other file is found by its name, and so are folders and the apps on this computer.

A file with a wrong or missing ending is recognised by what is in it.

## Found by name only

- Files protected with a password, and files too damaged to read. Crowler says so in the list of problems.
- Files larger than the limit in the settings (200 MB at first). For sound and video there is no such limit.
- Files that are only in iCloud, OneDrive or another cloud. Crowler never downloads them.
- Private keys, such as the ones for servers.

## How much of one file

Reading stops at these limits, so that one file cannot hold up the rest. What was read up to there is found.

- 6 MB of text. Of a workbook, each sheet gets its share.
- A minute. Pages that are pictures have a minute each.
- 5,000 pages.
- 100 moments of a video.
- 5,000 names of an archive.

## Files that could do harm

Documents and pictures are opened in a small process apart from Crowler. A file that is damaged, or made to do harm,
costs no more than that process, and the next file is read by a new one. On a Mac the process also gives up all but
reading before it opens its first file: it has no network, changes no file and starts no program. If macOS does not
let it into a folder that Crowler itself may read, Crowler hands it the contents of the file. On Windows and Linux it
still has the rights of your account. There, pictures are opened by readers written in Rust, for which a damaged file
is no more than an error.

## Which folders

At first: Desktop, Documents, Downloads, Pictures and Movies (Videos on Windows and Linux). One click in the settings
adds your whole home folder. In the settings file (`files`):

- `folders`: the folders to read.
- `skip`: names and patterns left out, written as in a `.gitignore` file: `node_modules`, `*.tmp`, `/Old/`. What programs
  keep for themselves is there from the start, such as `~/Library` on a Mac.
- `gitignore`: also leave out what `.gitignore` files name, and what programs can make or fetch again: caches, and
  installed packages. A `.gitignore` in your home folder itself is not minded.
- `hidden`: also read hidden files.
- `most_mb`: the size above which a file is found by its name only.
- `kinds`: only these kinds, for example `document` and `image`. Empty: all.
- `apps`: also find the apps on this computer.

A [collection](collections.md) has folders of its own, and can have some of these settings otherwise.

Links to other folders are not followed. If a folder cannot be opened, for example because its disk is not
plugged in, what was found in it before stays.

## Room on your disk

While less than 1 GB is free on the disk, Crowler takes in nothing new. The settings say so beside what it was reading. What
it has is searched as always, and it goes on by itself once there is room again. In the settings file,
`indexing.keep_free_mb` is how much it leaves free, in megabytes.

## By words, and by what it is about

Everything is found by its words as soon as it was read. Crowler also learns what a thing is about, or what a
picture shows, so that you find it in other words. That takes far longer, so it is kept for what is worth it: documents,
mails, notes, web pages, pictures. Source code, logs and long tables of data are left to their words at first. You choose
in the settings, under Index and privacy, or in the file (`indexing.learn`).

Where there are very many files, most of them are code, packages and data, so only a small part has to be learned. Of
42,000 files with the source code of Rust packages, for example, it is one passage in 23.

## Pages as pictures

A scan or a chart says little as text, so Crowler can also look at pages as pictures. In the settings (`indexing`):

- `pages_as_pictures`: `auto` looks at scans, slides, and pages with a figure: a picture, a chart or a drawing that takes
  at least a fourteenth of the page. Tables, formulas, coloured boxes and a logo on every page do not count. `all` looks
  at every page; `none` at no page, and it also leaves out the pictures inside documents.
- `page_pictures`: the most pages (or pictures inside) of one document that are looked at.

## Scans and the words in pictures

Pages without text of their own, photos of pages, screenshots and charts are read by a small, fast model on your
computer. On a Mac that is the system's own. On Windows and Linux Crowler brings one along, of 6 MB, which knows the
languages of Europe that are written in Latin letters, and simplified Chinese. For other scripts it asks Windows' reader,
or [Tesseract](https://tesseract-ocr.github.io) where that is installed. Handwriting is read poorly.

Several pages are read at the same time, how many depends on the speed in the settings: five or six in a second on a Mac
with an M2 Pro, one or two with the model that Crowler brings along. A long scan is left until all other files are read.
It is found by its first pages early on, and what you save meanwhile goes before the rest of it.

The words in pictures that did not come from files are read too, a little later and behind the scenes: those in messages,
mails and notes, on websites, in the photo library, and those that [other programs](apps.md) hand in.

`indexing.read_pictures` switches it off, for everything or for one [collection](collections.md).

## Videos

Crowler looks through a video in a few seconds, however long it is, and keeps the moments that show what is in it: one of
each scene, none that looks like another, and every slide or screen. Each is found by what it shows, by the words in it,
and by the name and date of the video. A result says at what time it is, and the preview shows all of them.

- A film of an hour and a half gives 100 moments after about three seconds, a lecture of half an hour 74 after one, on a
  Mac with an M2 Pro. Reading the words in them, and learning what they show, goes on behind the scenes.
- `indexing.video_pictures` is the most moments of one video. Short ones get fewer. 0 leaves videos to their names.
- Your system opens the videos. What it does not know, and all of them on Linux, needs [ffmpeg](https://ffmpeg.org) on
  the computer. Without it they are found by their names and tags.
- What is said in a video is not written down. Subtitles in files of their own are read.

## Also noted

- How often and when last you opened a file or an app, as your system knows it, so that what you use comes first.
- Where a file was downloaded from, when the system noted it, without what follows a `?` in the address. Not for
  source code.
