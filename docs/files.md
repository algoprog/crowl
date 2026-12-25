# Files

Crowl reads the folders you choose and finds what is in your files: their words, their pictures, and the words in
those pictures. Everything stays on this computer. Reading a file never changes it, and nothing in a file is run.

## Which files are read

| Files | What is taken from them |
| --- | --- |
| Text, logs, LaTeX (`.txt`, `.log`, `.tex`…) | The text, in any common encoding. Of a very long file, the beginning and the end. |
| Markdown | The text by heading; the title, author and date it states. |
| Source code, settings, JSON, YAML, XML | The text and the language. |
| Jupyter notebooks | Notes, code, and what the code printed. |
| Web pages (`.html`, `.mht`) | The text by heading, title, author. |
| PDF | The text by page, notes and form fields, title, author, date. Pages that are scans are read from their picture. |
| Word (`.docx`, `.doc`), RTF, OpenDocument text | The text by heading, footnotes and comments, title, author, date; larger pictures in `.docx` and `.odt`. |
| PowerPoint (`.pptx`, `.ppt`), OpenDocument slides | The text by slide, speaker notes; larger pictures in `.pptx` and `.odp`. |
| Excel (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`), OpenDocument sheets, CSV | Each row with the names of its columns, by sheet. |
| Pages, Numbers, Keynote | The picture of the first page that these apps keep in the file, and the words in it. |
| E-books (`.epub`) | The text by chapter, title, author, cover. |
| Mail (`.eml`, `.msg`, `.mbox`) | Who, when, the text, and the text of attached documents. |
| Calendars and contacts (`.ics`, `.vcf`) | Events with time, place and people; names, numbers and addresses. |
| Subtitles (`.srt`, `.vtt`) | What is said, by the minute. |
| Archives (`.zip`, `.tar`, `.tar.gz`) | The names of the files inside, not what is in them. |
| Pictures | The picture itself, the words in it, size, camera, date and place taken. On a Mac: everything Preview opens, also HEIC, AVIF and raw photos. On Windows and Linux: JPEG, PNG, GIF, WebP, BMP and TIFF. |
| Drawings (`.svg`) | The words in them. |
| Sound (`.mp3`, `.m4a`, `.flac`, `.ogg`, `.wav`, `.aiff`…) | Title, artist, album, lyrics, length. What is said in them is not written down. |
| Video (`.mp4`, `.mov`, `.mkv`, `.webm`, `.avi`) | Title, length, size of the picture, date. |

Pictures found inside documents and mails are kept in the index as small copies. Pictures that are files of their own,
and PDF files, are looked at where they are, so only the tiny ones for lists are kept.

Every other file is found by its name (also older video such as `.wmv` and `.mpg`), and so are folders and the apps on this
computer.

A file with a wrong or missing ending is recognised by what is in it.

## Found by name only

- Files protected with a password, and files too damaged to read. Crowl says so in the list of problems.
- Files larger than the limit in the settings (200 MB at first). Of sound and video only the tags are read, so
  their size does not matter.
- Files that are only in iCloud, OneDrive or another cloud. Crowl never downloads them.
- Private keys, such as the ones for servers.

## How much of one file

Reading stops at these limits, so that one file cannot hold up the rest. What was read up to there is found.

- 6 MB of text. Of a workbook, each sheet gets its share.
- A minute.
- 5,000 pages of a PDF. Of a scanned one, the words of the first 200 pages.
- 5,000 names of an archive.

## Files that could do harm

Documents and pictures are opened in a small process apart from Crowl. A file that is damaged, or made to do harm,
costs no more than that process, and the next file is read by a new one. On a Mac the process also gives up all but
reading before it opens its first file: it has no network, changes no file and starts no program. If macOS does not
let it into a folder that Crowl itself may read, Crowl hands it the contents of the file. On Windows and Linux it
still has the rights of your account. There, pictures are opened by readers written in Rust, for which a damaged file
is no more than an error.

## Which folders

At first: Desktop, Documents, Downloads and Pictures. In the settings (`files`):

- `folders`: the folders to read.
- `skip`: names and patterns left out, written as in a `.gitignore` file: `node_modules`, `*.tmp`, `/Old/`.
- `gitignore`: also leave out what `.gitignore` files name. One in your home folder itself is not minded.
- `hidden`: also read hidden files.
- `most_mb`: the size above which a file is found by its name only.
- `kinds`: only these kinds, for example `document` and `image`. Empty: all.
- `apps`: also find the apps on this computer.

Links to other folders are not followed. If a folder cannot be opened, for example because its disk is not
plugged in, what was found in it before stays.

## Pages as pictures

A scan or a chart says little as text, so Crowl can also look at pages as pictures. In the settings (`indexing`):

- `pages_as_pictures`: `auto` looks at pages with little or no text, pages where pictures or drawings cover at
  least about a seventh, and slides saved as PDF; `all` looks at every page; `none` at no page, and it also
  leaves out the pictures inside documents.
- `page_pictures`: the most pages (or pictures inside) of one document that are looked at.
- `read_pictures`: read the words in pictures and scanned pages. On a Mac and on Windows the system does this. On
  Linux it needs the program Tesseract.

## Also noted

- How often and when last you opened a file or an app, as your system knows it, so that what you use comes first.
- Where a file was downloaded from, when the system noted it, without what follows a `?` in the address. Not for
  source code.
