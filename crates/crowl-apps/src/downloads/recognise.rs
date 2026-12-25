//! Which service a file comes from: by the files beside it and by what is in them, not by names that change with the
//! language of the account.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::pack::{Entry, Pack};
use super::{Root, Set, csv::Table, dates};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Service {
    Discord,
    Instagram,
    Facebook,
    LinkedIn,
    X,
    Google,
    ChatGpt,
    Claude,
    Reddit,
    Slack,
    Telegram,
    WhatsApp,
    Apple,
    Spotify,
    Netflix,
    Letterboxd,
    Goodreads,
    Pocket,
    Evernote,
    Notion,
    DayOne,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Discord => "Discord",
            Service::Instagram => "Instagram",
            Service::Facebook => "Facebook",
            Service::LinkedIn => "LinkedIn",
            Service::X => "X",
            Service::Google => "Google",
            Service::ChatGpt => "ChatGPT",
            Service::Claude => "Claude",
            Service::Reddit => "Reddit",
            Service::Slack => "Slack",
            Service::Telegram => "Telegram",
            Service::WhatsApp => "WhatsApp",
            Service::Apple => "Apple",
            Service::Spotify => "Spotify",
            Service::Netflix => "Netflix",
            Service::Letterboxd => "Letterboxd",
            Service::Goodreads => "Goodreads",
            Service::Pocket => "Pocket",
            Service::Evernote => "Evernote",
            Service::Notion => "Notion",
            Service::DayOne => "Day One",
        }
    }
    /// Before the names of its items. Never changed.
    pub fn key(self) -> &'static str {
        match self {
            Service::Discord => "discord",
            Service::Instagram => "instagram",
            Service::Facebook => "facebook",
            Service::LinkedIn => "linkedin",
            Service::X => "x",
            Service::Google => "google",
            Service::ChatGpt => "chatgpt",
            Service::Claude => "claude",
            Service::Reddit => "reddit",
            Service::Slack => "slack",
            Service::Telegram => "telegram",
            Service::WhatsApp => "whatsapp",
            Service::Apple => "apple",
            Service::Spotify => "spotify",
            Service::Netflix => "netflix",
            Service::Letterboxd => "letterboxd",
            Service::Goodreads => "goodreads",
            Service::Pocket => "pocket",
            Service::Evernote => "evernote",
            Service::Notion => "notion",
            Service::DayOne => "dayone",
        }
    }
}

/// Files whose name says nothing are looked into, but no more than this many in one place.
const LOOKS: usize = 4000;

/// The services found, each with all its downloads, the newest first.
pub fn sets(packs: Vec<Pack>) -> Vec<(Service, Set)> {
    let mut all: BTreeMap<Service, Set> = BTreeMap::new();
    for p in packs {
        for (service, root) in roots(&p) {
            let files: Vec<Entry> = p.files.iter().filter_map(|e| e.below(&root)).collect();
            let top = root.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(&p.name);
            // the date in a name is the service's own; the time of a file is when it was saved
            let saved = if p.archive { Some(p.at) } else { files.iter().filter_map(|e| e.at).max() };
            let at = dates::in_name(&p.name).or_else(|| root.split('/').find_map(dates::in_name)).or(saved).unwrap_or(p.at);
            let name = p.name.get(..p.name.len().saturating_sub(4)).filter(|_| p.archive).unwrap_or(top).to_string();
            all.entry(service).or_default().roots.push(Root::new(name, at, files));
        }
    }
    for s in all.values_mut() {
        s.roots.sort_by(|a, b| b.at.cmp(&a.at).then(b.name.cmp(&a.name)));
    }
    all.into_iter().collect()
}

/// Where in a pack the files of which service start: "" or a folder with "/" at its end.
fn roots(p: &Pack) -> Vec<(Service, String)> {
    let mut found: BTreeSet<(Service, String)> = BTreeSet::new();
    // chats of Instagram and Facebook in the older form, which look the same
    let mut chats: BTreeSet<String> = BTreeSet::new();
    let mut days: BTreeSet<String> = BTreeSet::new();
    let archive = p.name.to_lowercase();
    for e in &p.files {
        let low = e.path.to_lowercase();
        let parts: Vec<&str> = low.split('/').collect();
        let last = parts.len() - 1;
        // the path as it is written, up to the n-th folder
        let upto = |n: usize| e.path.split('/').take(n).map(|s| format!("{s}/")).collect::<String>();
        let name = parts[last];
        if let Some(i) = parts[..last].iter().position(|s| is_takeout(s)) {
            found.insert((Service::Google, upto(i + 1)));
            continue;
        }
        if name == "channel.json" && last >= 2 && is_channel(parts[last - 1]) {
            found.insert((Service::Discord, upto(last - 2)));
        } else if let Some(i) = parts[..last].iter().position(|s| *s == "your_instagram_activity") {
            found.insert((Service::Instagram, upto(i)));
        } else if let Some(i) = parts[..last].iter().position(|s| ["your_facebook_activity", "your_activity_across_facebook"].contains(s)) {
            found.insert((Service::Facebook, upto(i)));
        } else if last >= 3 && parts[last - 3] == "messages" && name.starts_with("message_") && name.ends_with(".json") {
            chats.insert(upto(last - 3));
        } else if let Some(i) = parts[..last].windows(2).position(|w| w[0] == "media" && ["posts", "stories", "reels", "archived_posts"].contains(&w[1])) {
            // an archive of Instagram with nothing but pictures
            found.insert((Service::Instagram, upto(i)));
        } else if last >= 1 && parts[last - 1] == "data" && ["manifest.js", "account.js", "tweets.js", "tweet.js"].contains(&name) {
            found.insert((Service::X, upto(last - 1)));
        } else if last >= 3 && parts[last - 3..last] == ["data", "js", "tweets"] {
            found.insert((Service::X, upto(last - 3)));
        } else if name.starts_with("streaminghistory") || name.starts_with("streaming_history_") || name.starts_with("endsong_") || name == "yourlibrary.json" {
            found.insert((Service::Spotify, upto(last)));
        } else if name.ends_with(".enex") {
            found.insert((Service::Evernote, String::new()));
        } else if parts.iter().any(|s| notion_id(s).is_some()) {
            found.insert((Service::Notion, String::new()));
        } else if name == "ril_export.html" {
            found.insert((Service::Pocket, upto(last)));
        } else if name.ends_with(".txt") && (name == "_chat.txt" || name.contains("whatsapp")) {
            // the folder it is in has the name of the chat
            found.insert((Service::WhatsApp, String::new()));
        } else if name.starts_with("file-") && name.len() > 20 || name.starts_with("file_0") && name.ends_with(".dat") {
            // an archive of ChatGPT with nothing but files
            found.insert((Service::ChatGpt, upto(last)));
        } else if last >= 1 && is_day(name) {
            days.insert(upto(last - 1));
        }
        if let Some(i) = parts[..last].iter().position(|s| is_apple(s)) {
            found.insert((Service::Apple, upto(i)));
        } else if is_apple(archive.trim_end_matches(".zip")) {
            found.insert((Service::Apple, String::new()));
        }
    }
    for root in days {
        let there = |n: &str| p.files.iter().any(|e| e.path.len() == root.len() + n.len() && e.path.starts_with(&root) && e.path.ends_with(n));
        if ["channels.json", "dms.json", "groups.json", "mpims.json"].iter().any(|n| there(n)) || there("users.json") {
            found.insert((Service::Slack, root));
        }
    }
    for root in chats {
        let beside = |names: &[&str]| p.files.iter().any(|e| e.path.strip_prefix(&root).is_some_and(|r| names.iter().any(|n| r.to_lowercase().starts_with(n))));
        let facebook = beside(&["posts/", "friends", "profile_information", "comments/", "about_you", "groups/", "your_posts"]) || archive.contains("facebook");
        let instagram = beside(&["content/", "media/", "followers_and_following", "likes/", "comments.json", "ads_and_"]) || archive.contains("instagram");
        found.insert((if instagram && !facebook { Service::Instagram } else { Service::Facebook }, root));
    }
    look_into(p, &mut found);
    // a download inside another one's folder belongs to it: what Google Drive holds is not read here
    let google: Vec<String> = found.iter().filter(|(s, _)| *s == Service::Google).map(|(_, r)| r.clone()).collect();
    found.retain(|(s, r)| *s == Service::Google || google.iter().all(|g| g.is_empty() || !r.starts_with(g.as_str())));
    found.into_iter().collect()
}

/// Files that no name gave away, by how they start.
fn look_into(p: &Pack, found: &mut BTreeSet<(Service, String)>) {
    let known: Vec<String> = found.iter().filter(|(s, _)| !matches!(s, Service::Evernote | Service::Notion | Service::WhatsApp)).map(|(_, r)| r.clone()).collect();
    let mut looks = 0;
    // folders with many files of one kind: one look is enough
    let mut seen: HashSet<(String, Service)> = HashSet::new();
    for e in &p.files {
        let ending = e.ending();
        if !["json", "csv", "html", "xml"].contains(&ending.as_str()) || e.size < 3 || notion_id(e.name()).is_some() {
            continue;
        }
        let name = e.name().to_lowercase();
        let special = name.starts_with("conversations") || ending == "csv" || name == "result.json";
        // what lies at the top of a folder may lie beside other downloads; an archive is one download
        if !special && known.iter().any(|k| e.path.starts_with(k.as_str()) && (p.archive || !k.is_empty())) {
            continue;
        }
        let folder = if e.folder().is_empty() { String::new() } else { format!("{}/", e.folder()) };
        if seen.iter().any(|(f, s)| *f == folder && *s == Service::Google) {
            continue;
        }
        looks += 1;
        if looks > LOOKS {
            break;
        }
        let got = if ending == "csv" { table(e, &folder) } else { start(&e.start(3000), &folder, &name) };
        if let Some((s, root)) = got {
            seen.insert((folder, s));
            found.insert((s, root));
        }
    }
}

fn above(folder: &str) -> String {
    folder.trim_end_matches('/').rsplit_once('/').map_or(String::new(), |(a, _)| format!("{a}/"))
}

fn start(s: &str, folder: &str, name: &str) -> Option<(Service, String)> {
    let has = |all: &[&str]| all.iter().all(|w| s.contains(w));
    let here = folder.to_string();
    // where Google's own folders start, when there is no "Takeout" above them
    let google = || Some((Service::Google, above(folder)));
    let first = s.trim_start_matches(['[', '{', ' ', '\n', '\r', '\t', '\u{feff}']);
    if name.starts_with("conversations") && s.trim_start().starts_with('[') {
        return Some((if first.starts_with("\"uuid\"") || has(&["\"chat_messages\""]) { Service::Claude } else { Service::ChatGpt }, here));
    }
    match () {
        // chats that are encrypted end to end; the others are known by their folders
        _ if has(&["\"participants\"", "\"threadName\""]) => Some((Service::Facebook, here)),
        _ if name == "result.json" && (has(&["\"personal_information\""]) || has(&["\"chats\""]) || has(&["\"type\"", "\"messages\""])) => Some((Service::Telegram, here)),
        _ if has(&["\"isTrashed\""]) || has(&["\"userEditedTimestampUsec\""]) || has(&["\"photoTakenTime\""]) || has(&["tasks#taskLists"]) => google(),
        _ if has(&["\"header\"", "\"title\"", "\"time\""]) || has(&["<title>My Activity History</title>"]) => google(),
        _ if (name == "messages.json" && has(&["\"creator\"", "\"created_date\""])) || (name == "group_info.json" && has(&["\"members\""])) => Some((Service::Google, above(&above(&above(folder))))),
        _ if has(&["\"metadata\"", "\"entries\""]) || has(&["\"entries\"", "\"creationDate\""]) => Some((Service::DayOne, here)),
        _ => None,
    }
}

/// Tables, by the names of their columns.
fn table(e: &Entry, folder: &str) -> Option<(Service, String)> {
    let t = Table::open(e).ok()?;
    let has = |all: &[&str]| all.iter().all(|c| t.head.iter().any(|h| h == c));
    let here = folder.to_string();
    let parent = e.folder_name().to_lowercase();
    match () {
        _ if has(&["conversation id", "from", "content"]) => Some((Service::LinkedIn, if parent == "messages" { above(folder) } else { here })),
        _ if has(&["sharelink"]) || has(&["first name", "last name", "headline"]) || has(&["first name", "last name", "connected on"]) => Some((Service::LinkedIn, here)),
        // some lines about the file come first
        _ if e.name().eq_ignore_ascii_case("connections.csv") && Table::below(e, "Connected On").is_ok() => Some((Service::LinkedIn, here)),
        _ if has(&["id", "permalink"]) || has(&["message_id", "channel_url"]) => Some((Service::Reddit, here)),
        _ if has(&["letterboxd uri"]) => Some((Service::Letterboxd, if ["likes", "deleted", "orphaned", "lists"].contains(&parent.as_str()) { above(folder) } else { here })),
        _ if has(&["profile name", "start time", "title"]) || has(&["profile name", "title name"]) || t.head.as_slice() == ["title", "date"] && e.name().to_lowercase().contains("netflix") => Some((Service::Netflix, here)),
        _ if has(&["book id", "title", "author"]) => Some((Service::Goodreads, here)),
        _ if has(&["title", "url", "time_added"]) => Some((Service::Pocket, here)),
        _ => None,
    }
}

/// "Takeout", also "Takeout 2" and "Takeout-3", as they are called when several parts are unpacked beside each other.
fn is_takeout(s: &str) -> bool {
    s.strip_prefix("takeout").is_some_and(|r| r.chars().all(|c| c.is_ascii_digit() || [' ', '-', '(', ')'].contains(&c)))
}

/// "c1234567890123456", and without the "c" in older packages.
pub fn is_channel(s: &str) -> bool {
    let d = s.strip_prefix('c').unwrap_or(s);
    d.len() >= 15 && d.len() < 25 && d.bytes().all(|b| b.is_ascii_digit())
}

/// "2026-03-01.json"
pub fn is_day(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|d| d.len() == 10 && d.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() }))
}

fn is_apple(s: &str) -> bool {
    ["icloud notes", "icloud contacts", "icloud calendars", "icloud bookmarks", "icloud photos", "icloud reminders", "apple_media_services", "apple media services", "apple music", "apple id account and device", "apple account and device"].iter().any(|n| s.starts_with(n))
}

/// The id at the end of a name in a Notion export: "Meeting notes 0f3a…(32 letters and digits).md".
pub fn notion_id(name: &str) -> Option<&str> {
    let stem = match name.rsplit_once('.') {
        Some((s, e)) if e.len() <= 4 => s,
        _ => name,
    };
    let stem = stem.strip_suffix("_all").unwrap_or(stem);
    let id = stem.get(stem.len().checked_sub(32)?..)?;
    let before = stem[..stem.len() - 32].chars().last();
    (id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b.is_ascii_digit()) && before == Some(' ')).then_some(id)
}
