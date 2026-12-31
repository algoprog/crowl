# What changed

Each version of Crowler, newest first. A release takes its notes from the first part.

## 0.6.1 · 30 December 2026

The settings have a button in the search window.

- **A button for the settings.** The gear at the top right of the search window opens them, whatever the window shows. The keys for it are ⌘, (Ctrl+,), as before.
- **Mended:** with a larger text size, the window that opens as a single line is as high as that line, which was cut off at the bottom. In a small window, a long name in front of what you type is shortened and no longer runs into the buttons, and a page without results no longer lies over the line you type in. A private collection that you add right after entering your key no longer asks for that key again, as could happen on a busy computer.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.6.0 · 30 December 2026

The web can be searched with Google, Brave and DuckDuckGo as well, and a few rare faults are mended.

- **Google, Brave and DuckDuckGo.** Choose in Settings, under Web search, who looks on the web for you. Unless you do, it is Naget, as before. Crowler reads what the other three find from the page that each shows to a browser, so you need no account and no key. They want people there rather than programs, and may ask whether you are a person: then you see their page, answer that, and the search goes on by itself. [What to know about each](https://github.com/algoprog/crowler/blob/main/docs/services.md#the-web).
- **Mended:** a picture whose words could not be read, because memory was short, for example, is read again later. Until now it could count as a picture without words. What came in last is found at once, also when two things were written at the same moment. A thing that you use while a search is running keeps its place among the results of the next one. And quitting Crowler while it learns your things no longer leaves a crash report behind, which did no harm.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.5.1 · 30 December 2026

Mail, messages, documents and pictures are collections by themselves, web pages keep their stars and prices, and a collection can be the same on all your computers.

- **Collections that are there by themselves.** Emails, messages, documents, images, notes, web pages and more: each is a collection that nobody has to make, with a part for every account, mail folder, chat, folder, album and website. Press ⌘G (Ctrl+G) in the search window, choose one or several, and only they are searched. Those you have no use for can be switched off.
- **What web pages say about themselves.** Stars and reviews, prices, dates, opening hours, ingredients: what a website writes for search engines is kept with the page. The preview shows it on a card, the list shows the stars and the price, and all of it is found by a search.
- **Private collections.** The same collection on all your computers. It is encrypted on yours before it leaves, and only the code that you copy opens it elsewhere. In Settings, under Collections.
- **Web pages kept here.** Name a subject, and Crowler fetches up to 1,000 pages about it, after it has said how many there are and what they cost. ⌥↩ (Alt+Enter) finds them without asking anybody, also when there is no internet. In Settings, under Web search.
- **Only what answers you.** Out of what was found, the sentences that answer your question: in the results, for the answers of your language model, and for AI assistants. For this, passages of your things leave your computer. Those of mail and messages do so only if you allow that as well. In Settings, under Answers.
- **A service for these three.** Naget, which searches the web for Crowler, does them too, once you sign in there or enter a key. Each has a switch of its own, and all are off until you turn them on.
- **New colours:** warm black and gold in the dark, and paper in the light.
- **For AI assistants:** they can look in one kind of thing or one place alone, such as your notes or one album.
- **Ask about one thing in any words.** "Summarize this" or "What is this about?" is answered from the document, mail or picture you ask about, where Crowler used to say that it found nothing.
- **The first start on a Mac** opens Crowler's window at once. Until now macOS first asked about your Desktop, Documents and Downloads, and nothing else came until you answered. It asks now once you have chosen what to search.
- **Mended:** what an app writes at the very moment that Crowler reads it is found the next time. On Windows, folders on other computers and those written with / are found by their paths.
- After this update Crowler reads your websites once more, for what their pages say about themselves.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

## 0.5.0 · 30 December 2026

The same as 0.5.1, except for the first start on a Mac, which is why 0.5.1 followed on the same day.

## 0.4.0 · 28 December 2026

Crowl is called Crowler now. It has collections to search in, reads scans several times faster, finds lines in code sooner for you and your coding agents, and can search the web, too.

- **A new name.** To your system Crowler is another app than Crowl, so this once it does not update itself: quit Crowl, then [fetch Crowler](https://github.com/algoprog/crowler#get-it) and open it. The index, your settings, keys and connections come along, and you can take Crowl off your computer. On a Mac you allow Crowler once more to read your files. When it asks whether Crowler may use a key that Crowl kept, choose "Always Allow". Accounts and websites you signed in to in a window ask you to sign in again. AI assistants know it as `crowler` from now on, and may ask you once more whether they may use it.
- **Collections.** Put folders, apps, accounts and websites that belong together into a collection, with settings of its own, and search in it alone. One can be a part of another, and each of your folders is one by itself. A thing can be in several and is still kept and learned only once. If you choose none, Crowler searches everything, as before.
- **Scans are read about five times as fast** on a Mac, and somewhat faster on Windows and Linux. Of long scans all pages are read, no longer only the first 200. New are DjVu files, TIFFs with several pages, and the words in pictures that came with messages, notes and websites.
- **Find what is like any file,** not only a picture. Drop it on the search window, or give its path to `crowler similar`. It need not be a file that Crowler reads, and it is not kept.
- **Grep, but sooner.** `crowler grep` finds the same lines as ripgrep. From the second time on it opens only the files that can have them, which makes it several times faster in large folders. AI assistants have it as a tool, and it can stand in for `rg`.
- **The web, when you say so.** Press ⌥↩ (Alt+Enter) to look for what you typed on the web, with Naget. Answers and AI assistants can use it, too. Each of the three has a switch of its own, and all are off until you turn them on. Nothing goes out while you type.
- **A smaller index.** The same files take 10 to 14 % less room, and the results are as good as before.
- **For AI assistants:** they can look in one collection or folder alone, search the lines of code, and find what is like a file. If you allow it, they set up collections for you.
- After this update Crowler writes part of its index anew, which takes a little while in a large one. Nothing has to be learned again.

[Which file is for your computer](https://github.com/algoprog/crowler#get-it). The Mac app is signed, and Apple has checked it. The Windows installer is not signed, so Windows warns of it the first time: choose "More info", then "Run anyway".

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
