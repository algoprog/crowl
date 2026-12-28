# What changed

Each version of Crowler, newest first. A release takes its notes from the first part.

## 0.3.0 · 28 December 2026

Crowler stays quick however much it has to look through, from a few thousand things to many millions.

- **A search hardly slows down when there is more to search.** A million passages are searched by words and by meaning in about 5 ms, where it took 40. Crowler reads only the parts of its index that can matter, so the index need not fit in memory.
- **It opens at once,** also with a million things in it, and then needs 40 MB of memory for them instead of 90.
- **Only from one person, in one place, of one kind or time:** such searches took longest and now take a few milliseconds.
- **A folder's name finds what is in the folder.** A file of the same name that lies elsewhere no longer comes along. Names of people and folders in a filter go by whole words, and the last may be the beginning of one.
- **What you use most comes up with its first letters,** also among very many other things that begin the same way.
- **Your own server for search by meaning** now gets several requests at the same time, so that a good one learns your things many times sooner. `at_once` under `meaning.api` in `settings.json` says how many.
- **Programs that search through Crowler** get more than twice as many answers a second from a large index.
- **Much less is written to your disk.** When a folder comes in it is less than a tenth of what it was, and nothing at all for files that did not change.
- **It leaves 1 GB of your disk free.** With less than that Crowler takes in nothing new, says so, and goes on by itself once there is room. An index on a disk that other programs fill to the last byte stays whole.
- After this update Crowler writes part of its index anew. For each million passages it takes less than a minute until all are found by their words again. Nothing has to be learned again.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.2.1 · 26 December 2026

Crowler reads websites and accounts more surely, and needs no extra download for it.

- **Websites that build themselves in the browser** are opened by Crowler alone, in its hidden window. The download of Obscura is gone from the settings: on real pages it was slower than that window and often came back without the text. If you had fetched it, Crowler removes it, which frees 70 MB.
- **Pages that build themselves in steps** are read to the end, also while your computer is busy.
- **Pages that only ask you to turn on JavaScript,** as in Apple's documentation, are now opened and read.
- **Pictures of web pages** no longer get lost while the computer is busy, and a picture that did not come is asked for again the next time.
- A page that could not be opened for once stays in Crowler with what is known of it.
- **Accounts and signed-in websites** are read right after Crowler starts. Until now the ones due at that moment failed and came 15 minutes later, and a website could be read as a stranger sees it. When the internet is not there yet, Crowler tries again after a minute.
- After this update Crowler reads your websites once more.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.2.0 · 26 December 2026

Crowler reads your documents far better, finds moments in your videos, and lets AI assistants search for you.

- **For AI assistants.** Connect Claude, Codex, Copilot and others with a click, under "AI assistants" in the settings. They can search, read and look at things, and change nothing. Mail and messages stay closed to them until you open them.
- **Videos by what they show.** Crowler looks through a video in seconds and keeps up to 100 key moments of it. A result says at what time it is. On Linux this needs ffmpeg.
- **Documents as one reads them.** PDFs, Word, PowerPoint, e-books and older formats keep their headings, lists, tables and columns, also in the preview. Words split at the end of a line are whole again, and Japanese and Chinese lose the false spaces that scans put into them.
- **Scans on every system.** On Windows and Linux Crowler now brings along what reads scanned pages and the words in pictures.
- **Pages with a figure,** a chart or a drawing are found by how they look, and the words in it are read.
- **Websites** become cleaner text, and pages that build themselves in the browser open in about half the time.
- **Room for far more files.** Crowler learns the meaning of documents, mail, notes, pages and pictures. Code, logs and long tables are found by their words, which costs next to nothing. You choose under Index and privacy, and one click adds your whole home folder.
- **Less memory.** The models on your computer leave the memory two minutes after they were last used.
- After this update Crowler reads your documents, web pages and videos once more.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.1.0 · 26 December 2026

The first Crowler: press a key, type, and find what is on your computer and in your online accounts.

- **Search by words, by meaning and by picture.** The beginning of a word is enough, and so is what a thing was about or what a photo shows. Results come while you type.
- **Your computer.** Folders with documents, PDFs, pictures, code and archives; mail, messages, notes, calendars and photos of the apps you use; browser history and bookmarks; and what you talked about with Claude Code, Codex, Hydor and other assistants.
- **Your online accounts.** More than 30 services, such as GitHub, Slack, Teams, Outlook and Notion, with a key or through a sign-in window inside Crowler. For Google and others that let no app in, Crowler reads the copy of your data that they give you to download.
- **Websites.** Name one, and Crowler reads its pages and pictures, also behind a sign-in, and notices what changes.
- **Ask.** With a language model of your choice, on your computer or online, Crowler answers from what you have and says where each part comes from. The model can also sort things and give them keywords.
- **Always there, always new.** Crowler starts when you log in, and updates itself while nobody uses it. You can switch off both.
- **Yours to change.** What is read, how results are ordered, the look and the keys are all in Settings.
- Everything stays on your computer, and nothing is read before you switch it on.
