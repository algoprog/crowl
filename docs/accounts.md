# Your online accounts

Crowler reads what you have in your accounts, so that you can search it together with everything else. **Each account is off until you add it**, and you can take it out again at any time, with everything that was read.

- **Crowler only reads.** It never writes, sends, deletes, or marks anything as read.
- **What is read stays on your computer.** So do your sign-ins and keys: each is kept in a place of its own, and is sent only to the service it belongs to. Crowler never sees your password.
- **Slowly, with pauses.** Crowler stays below what a service allows. The first reading can take hours when there is much. The newest comes first, and you can search what is there already. Later only what changed is read.

**These readers are new.** They were written after what each service says about itself and tried on made-up answers, not yet on real accounts. When one misses something or stops, it says so beside the account.

There are two ways, and each service has one of them: you **sign in in a window** of Crowler, or you make **a key** for Crowler in the service's settings. Mail and calendars of other providers are connected with their address and an app password; the steps are shown when you choose them.

## Add an account

1. Open Settings, Accounts, and choose the service.
2. Sign in on the page that opens, as you do in your browser: the window closes by itself when that has worked. Or follow the steps shown to make a key: a button opens the right page, and you paste the key.
3. To leave something out, or read only a part, name channels, projects or folders in the settings of the account (a `*` stands for any letters: `Work*`). You can also set how far back to go.

When a sign-in or a key ends, Crowler says so beside the account. Sign in once more, or paste a new key, and it goes on where it was.

**At work, ask first.** Your employer may have rules for this, or not let Crowler in at all. In some services an admin has to allow keys.

## Services you sign in to in a window

**These services never promised that programs may read them this way.**

- **It can stop working** when a service changes its page. Crowler then says which service and which step, and what it has read stays.
- **Their terms may not allow it.** Those of ChatGPT, Claude and Reddit forbid reading by programs, as far as we can tell also when it is your own data; those of the others may do so too. What a service does when it notices is up to it: it could end the sign-in, or close the account. The safe way is to download your data, which ChatGPT, Claude, Reddit, Notion and Slack offer: see "Data you downloaded from a service" in [readers.md](readers.md). Use one of the two ways, or you find everything twice.

**"Sign in with Google" does not work here**: Google refuses it inside other apps. Use your mail address with a password or a code instead. Most services let you set a password with "Forgot password".

| Service | What is read | What is not |
|---|---|---|
| **Slack** (`slack`) | Channels, private chats and threads you are in, with pictures and files | |
| **Microsoft Teams**, work or school (`teams`) | Chats, meeting chats, notes to yourself, and the channels of your teams with their answers, with pictures and the names of files | What is in the files (they are in SharePoint). Teams of other organisations you are a guest in. Recordings |
| **Microsoft Teams**, personal (`teams-personal`) | Chats, also those that came from Skype, with pictures | |
| **Outlook**, work or school (`outlook`) | Mail of all folders with attachments, and your calendars. Quoted mail is left out of answers | Deleted mail, junk, drafts. Shared mailboxes. Pictures that a mail loads from elsewhere: the sender would learn that it was opened |
| **Outlook.com**, Hotmail, Live (`outlook-personal`) | The same | The same |
| **Notion, without a key** (`notion-window`) | For those who may not make a key: pages and databases of all your workspaces, with comments, pictures and files. If you can, use the key instead: see [below](#notes-documents-and-tables) | What Notion works out itself (formulas, rollups) |
| **ChatGPT** (`chatgpt`) | Your conversations with both sides, pictures, canvases, and the names of files, projects and GPTs. Archived ones too | What ChatGPT thought, searched and ran on the way. Temporary chats. What is in the files |
| **Claude** (`claude`) | Your conversations with both sides, pictures, pasted texts, artifacts, and what your projects are for with the names of their documents | What Claude thought, searched and ran on the way. What is in the files |
| **Perplexity** (`perplexity`) | Your questions with the answers, pictures and names of files and projects | What Perplexity searched on the way, and the pages it names as sources |
| **Reddit** (`reddit`) | Posts and comments you saved, upvoted or wrote, with pictures and links | The comments below a post, chats and messages |

Of an answer that you had written anew, or a question you changed, ChatGPT and Claude keep all versions. Crowler reads the one they show.

## Services you connect with a key

**Give the key as few rights as you can.** Where a service lets you choose, the steps name the rights Crowler needs, and they only allow reading. Some services make only keys that may do nearly everything you can do yourself; these are marked with **full key** below. Crowler only reads with them too, but keep such a key as safe as your password.

**To end it,** take the account out of Crowler and delete the key on the page where you made it.

### Code

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **GitHub** (`github`) | Your repositories with their README, issues, pull requests and discussions with comments, gists, and stars. Not: the code | Settings, Developer settings, Personal access tokens. The page Crowler opens has the right boxes ticked. **Full key** for your repositories: GitHub's box `repo` also allows writing, and there is no smaller one that shows private ones | An organisation with single sign-on has to approve the key: "Configure SSO" beside it |
| **GitLab** (`gitlab`), also your own server | The projects you belong to with README, issues, merge requests, wikis and snippets; what you wrote, or were given to do or review, elsewhere; stars. Not: the code, epics, pictures inside wiki pages | Your picture, Edit profile, Access, Personal access tokens. Tick only `read_api` | The first 100 comments of each |
| **Gitea and Forgejo** (`gitea`), also Codeberg | Your repositories with README, issues, pull requests and wikis; your issues elsewhere; stars. Not: the code, releases, pictures inside wiki pages | Settings, Applications, Generate new token. Set issue, repository and user to "Read" | Wikis are looked at once a day, stars once a week |

### Tasks and projects

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **Linear** (`linear`) | Issues with comments and pictures, projects, documents, initiatives | Settings, Security & access, Personal API keys. Choose only "Read" | The first 25 comments and 10 links of each |
| **Jira and Confluence** (`atlassian`) | Issues, pages and blog posts with comments, pictures and documents | id.atlassian.com, Security, API tokens. Give also your mail address and the address of your site. **Full key** | The key works for a year at most. Only sites at atlassian.net, not a server of your own |
| **Todoist** (`todoist`) | Tasks, also done ones, with comments and files, and projects | Settings, Integrations, Developer, Copy API token. **Full key** | |
| **Trello** (`trello`) | Boards and cards with their lists to tick off, comments, pictures and files | trello.com/apps/admin. You need a key and a token. Take it as a **full key**: Trello's page shows what it may do before you press "Allow" | This takes a few more steps than elsewhere |
| **Asana** (`asana`) | Tasks and subtasks with comments, fields and files, and projects with their description and status | app.asana.com/0/my-apps, Personal access tokens. **Full key** | In a workspace with more than 50 projects, only those you belong to. A subtask changed by itself is noticed within a week |
| **ClickUp** (`clickup`) | Tasks and subtasks, also closed ones, with fields, lists to tick off, comments and files, and documents. Not: chat, goals, time spent, comments on a whole list | Settings, Apps, API Token. **Full key** | 100 comments of each task. New comments may be noticed only with the next change of the task |

### Notes, documents and tables

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **Notion** (`notion`) | Pages, databases and their rows with all columns, comments, pictures and files. Not: comments that are resolved or on a whole paragraph | notion.so/developers/tokens, New token. Choose the workspace, only the capability "Notion API", and 1 year. **Full key** | One key for each workspace: add the account once more for another. The key ends after a year at most. Not everyone may make one: see [Notion](#good-to-know) |
| **Airtable** (`airtable`) | The rows of your tables with files and comments, and what each table is for | airtable.com/create/tokens. Add the three rights to read that Crowler names, and choose the bases | The free plan allows 1,000 questions a month for all programs together, so Crowler looks once a day. With many tables that can still be too much: then choose fewer bases |
| **Coda** (`coda`) | Pages, the rows of tables, and comments. Not: files in tables, pictures in pages | coda.io/account, API settings, Generate API token, without a restriction. **Full key** | Only documents you have opened at least once. The first 100 comments of each page |
| **Outline** (`outline`), also your own server | Documents and your drafts with pictures, files and comments. Not: archived documents | Settings, API & Apps, New API key, with the scope `read` | The first 100 comments of each document |
| **Figma** (`figma`) | The files of your teams: names, texts, comments, and up to 24 pictures of their frames | Settings, Security, Personal access tokens. Give also the address of each team, folder or file, with spaces between | Figma does not say which teams you have, so you name them. With a View or Collab seat it lets about 20 files a month be read. Crowler first takes all names, small pictures and comments, then the contents bit by bit |

### Read later and bookmarks

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **Readwise and Reader** (`readwise`) | Highlights with your notes, and what you saved in Reader with its full text. Not: the feed | readwise.io/access_token. **Full key** | Reader allows few questions a minute, so the first reading is slow. What you delete in Reader goes from Crowler within a week |
| **Raindrop.io** (`raindrop`) | Bookmarks with notes, highlights, tags, covers and files you uploaded. Not: the permanent copies of the Pro plan | Settings, Integrations, Create new app, Create test token. **Full key** | |
| **Karakeep** (`karakeep`), your own server | Saved pages with text, notes, pictures, PDFs, tags and highlights. Not: which list something is in, videos | Settings, API keys. **Full key** | Changes and deletions are noticed once a day |
| **Linkding** (`linkding`), your own server | Bookmarks with description, notes, tags and preview picture, also archived ones. Not: saved copies of pages | Settings, Integrations, REST API. **Full key** | |
| **Miniflux** (`miniflux`), your own server | The articles you read or starred, with their text. Not: articles you have not opened, pictures | Settings, API Keys. **Full key** | What Miniflux clears away after a while also goes from Crowler. Star what you want to keep |

### Chats and posts

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **Mattermost** (`mattermost`), your own server | The channels you are in, threads and direct messages, with files and pictures | Profile, Security, Personal Access Tokens. **Full key** | The people who run the server have to allow these tokens. A message that was changed or deleted is noticed for 14 days, later ones once a month. Needs Mattermost 6.1 or newer |
| **Zulip** (`zulip`) | Channels by topic and direct messages, with files and pictures | Settings, Account & privacy, API key. Give also your mail address. **Full key** | Only messages you received yourself. The free plan of Zulip Cloud hides old ones |
| **Mastodon** (`mastodon`) | Your posts, bookmarks and favourites, and posts that mention you, with pictures. Not: your home timeline | Preferences, Development, New application. Tick only `read` | Posts that were changed or deleted are noticed within a week |
| **Bluesky** (`bluesky`) | Your posts, saved posts and likes, and posts that answer, quote or mention you, with pictures. Not: direct messages, your timeline | Settings, App passwords. Give also your handle. **Full key**, but it cannot delete the account or, if you leave that out, see direct messages | Crowler takes only an app password, never the password of your account |

### Your own server

| Service | What is read | How to connect | Limits |
|---|---|---|---|
| **Paperless-ngx** (`paperless`) | Your documents with correspondent, type, tags, fields and notes | My Profile, API Auth Token. **Full key** | Crowler gets each document once, so the first reading moves much data. A tag you rename is noticed within a week |
| **Immich** (`immich`) | Photos and videos with who is in them, place, camera, tags and what was written to them, and albums. Of a video only its preview picture. Not: the bin, hidden and locked photos | Account settings, API keys, with the four rights Crowler names | A person you name later is noticed within a week |
| **BookStack** (`bookstack`) | Pages with pictures, attached documents, tags and comments, books and chapters. Not: drafts, templates | My Account, Access & Security, API Tokens. **Full key** | Your role needs the right "Access system API" |
| **Nextcloud** (`nextcloud`) | Notes with their pictures, and the cards of your Deck boards with comments and files. Not: your other files, mail, calendar | Personal settings, Security, Create new app password. Give also your user name. **Full key** | Needs the apps Notes or Deck. A new comment alone is noticed within a week |

## Good to know

**Your own server.** Give the address as you open it, with its folder when it has one, such as `example.org/cloud`. Outside your home or office network Crowler always uses `https://`, so that nobody on the way can read the key.

**What is deleted there goes here too.** Where a service tells what was deleted, Crowler follows at the next reading. Many do not, so once a week Crowler goes through the whole list again and takes out what is no longer there. If a part could not be read that time, nothing is taken out.

**Pictures and files.** They often lie on another server than the service itself. Crowler fetches them from there without your key.

**The key page looks different?** Services move these pages now and then. Search the settings for "API", "token" or "developer".

**Teams, and whether you seem available.** Teams shows you as available while its app is open. So Crowler never opens the app out of sight: it only asks for the messages. While you sign in, the page is open in front of you as in a browser, and others may see you as available for these few minutes.

**Teams, changes.** A message that was changed or taken back is noticed for seven days. After that it stays as it was.

**Outlook.** Crowler uses a way that Microsoft has described publicly but no longer looks after. Microsoft may close it at any time; Crowler then says so. If you use the older Outlook for Mac, Apple Mail or Thunderbird, Crowler can read the mail they keep on your computer instead.

**Notion, with a key or without.** Take the key if you can: Notion makes it for programs like Crowler, and it sees what you see. In a free workspace only the owners can make one, on the Plus plan every member. On Business and Enterprise the owners decide, so ask them. Guests cannot make one: for them there is "Notion, without a key". Use one of the two for a workspace, or you find everything twice.

**Notion, what can be missing.** Notion has no list of all pages. Crowler finds them through the search, the rows of each database, and from page to page. A page that nobody has changed for long, and that nothing leads to, can be missed. With a key, Crowler goes through everything once a day, and Notion mostly gives only a number for the person who wrote a page: the name is there when a column, a comment or another page has told it. A new comment alone is noticed within a day where the page changed in the last two weeks, else with the next change of the page. Without a key, always with the next change.

**ChatGPT.** After some hundred conversations ChatGPT wants a pause. Crowler keeps to it and goes on later: with thousands of conversations the first reading can take a day. If you have a workspace beside your own account, only the one that is chosen in the window is read. Add the account a second time for the other.

**Reddit.** Reddit only shows the last thousand of each list. Crowler keeps the older ones it has read before.

**"… first wants to see that a person is there."** Some services check now and then that no program is at work. Crowler does not try to get around that. Sign in once more: that shows the page with the check.

## Not read this way

**Google** (Gmail, Drive, Calendar, Chat) lets nobody sign in inside another app. **Discord, LinkedIn, Instagram, Facebook and X** forbid it and lock accounts for it. For all of these, download your data: see [readers.md](readers.md).
