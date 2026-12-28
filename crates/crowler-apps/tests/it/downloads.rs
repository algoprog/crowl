//! Downloads of one's own data, made up in the form each service gives them: an older and a newer one of the same
//! account, packed and unpacked.

use std::collections::BTreeSet;
use std::io::{Cursor, Write};

use crowler_core::config::AppSource;
use crowler_core::source::Done;
use crowler_core::{Found, Kind};
use serde_json::{Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::kit::{Home, Shelf, T, pictures, words};

/// The files of a made-up download.
type Files = Vec<(String, Vec<u8>)>;

fn files<const N: usize>(all: [(&str, String); N]) -> Files {
    all.into_iter().map(|(p, s)| (p.to_string(), s.into_bytes())).collect()
}

fn pack_as(files: &Files, how: CompressionMethod) -> Vec<u8> {
    let mut z = ZipWriter::new(Cursor::new(vec![]));
    for (name, b) in files {
        z.start_file(name.as_str(), SimpleFileOptions::default().compression_method(how)).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn pack(files: &Files) -> Vec<u8> {
    pack_as(files, CompressionMethod::Deflated)
}

/// A picture small enough to write down, different for each `n`.
fn png(n: u8) -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    b.extend([n; 40]);
    b
}

fn how(folder: Value) -> AppSource {
    AppSource { with: json!({ "folder": folder }).as_object().unwrap().clone(), ..Default::default() }
}

fn titles<'a>(s: &Shelf, names: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    names.into_iter().map(|n| s.get(n).title.clone()).collect()
}

fn set(all: &[&str]) -> BTreeSet<String> {
    all.iter().map(|s| s.to_string()).collect()
}

/// Five rounds: the older download, again without a change, a newer one beside it, the older one taken away, and the
/// newer one unpacked. `new` are the titles that the newer one brings or changes, `lost` those only the older one had.
/// Gives back what was there after the first round, and after the third.
#[track_caller]
fn rounds(older: &Files, newer: &Files, new: &[&str], lost: &[&str]) -> (Shelf, Shelf) {
    let h = Home::new();
    let (r, how) = (h.reader("downloads"), how(json!("~/dl")));
    let read = |s: &mut Shelf| {
        let first = s.tray.items.is_empty();
        assert_eq!(s.read(&*r, &how) == Done::Whole, first);
        assert_eq!(s.tray.warnings, Vec::<String>::new());
    };
    h.write("dl/export-2026-03-02.zip", pack(older));
    let (mut s, mut first) = (Shelf::default(), Shelf::default());
    read(&mut first);
    read(&mut s);
    assert_eq!(s.names(), first.names());
    assert!(!s.names().is_empty(), "nothing was read");
    for f in s.tray.items.values() {
        assert!(!f.title.is_empty() && !f.place.is_empty() && f.open.contains(':'), "{f:?}");
    }
    s.quiet(&*r, &how);
    // the same files saved again: nothing is handed in a second time
    h.write("dl/export-2026-03-02 (1).zip", pack(older));
    read(&mut s);
    assert_eq!((titles(&s, &s.put), s.gone.len()), (set(&[]), 0), "a copy of the download changed something");
    std::fs::remove_file(h.path("dl/export-2026-03-02 (1).zip")).unwrap();

    h.write("dl/export-2026-04-02.zip", pack(newer));
    // copied from elsewhere, a file may have any time: what its name says counts
    let f = std::fs::File::options().write(true).open(h.path("dl/export-2026-04-02.zip")).unwrap();
    f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600)).unwrap();
    drop(f);
    read(&mut s);
    assert_eq!((titles(&s, &s.put), s.gone.len()), (set(new), 0), "beside the newer download");
    s.quiet(&*r, &how);
    let mut both = Shelf::default();
    read(&mut both);
    assert_eq!(both.names(), s.names());

    std::fs::remove_file(h.path("dl/export-2026-03-02.zip")).unwrap();
    read(&mut s);
    // a chat can lose a message and stay
    assert_eq!(s.gone.iter().map(|n| both.get(n).title.clone()).collect::<BTreeSet<_>>(), set(lost), "without the older download");

    let names: Vec<String> = s.names().into_iter().map(String::from).collect();
    std::fs::remove_file(h.path("dl/export-2026-04-02.zip")).unwrap();
    for (p, b) in newer {
        h.write(&format!("dl/unpacked/{p}"), b);
    }
    read(&mut s);
    assert_eq!(s.names(), names, "unpacked");
    let plain = |k: &String| pictures(s.get(k)).is_empty();
    // a picture is now a file of its own; a file on disk has a time an archive's has not
    assert!(s.put.iter().filter(|k| plain(k)).all(|k| s.get(k).place.starts_with("iCloud Notes")), "{:?}", s.put);
    s.quiet(&*r, &how);
    (first, both)
}

fn find<'a>(s: &'a Shelf, place: &str, title: &str) -> &'a Found {
    let all: Vec<&Found> = s.tray.items.values().filter(|f| f.title.starts_with(title) && f.place.starts_with(place)).collect();
    assert_eq!(all.len(), 1, "{place:?} {title:?} among {:?}", s.tray.items.values().map(|f| (&f.place, &f.title)).collect::<Vec<_>>());
    all[0]
}

#[test]
fn discord() {
    let of = |more: Option<(&str, &str)>| {
        let mut said = vec![json!({"ID": 1101, "Timestamp": "2026-03-01 12:00:00", "Contents": "hello <@900000000000000002> <:wave:77> 🎨", "Attachments": ""}), json!({"ID": 1102, "Timestamp": "2026-03-01 12:01:00", "Contents": "", "Attachments": "https://cdn.discordapp.com/attachments/1/2/sketch%20one.png?ex=1"})];
        said.extend(more.map(|(id, s)| json!({"ID": id.parse::<u64>().unwrap(), "Timestamp": "2026-03-02 12:00:00", "Contents": s, "Attachments": ""})));
        // the folders are named in the language of the account
        files([
            ("package/Nachrichten/index.json", json!({"100000000000000001": "sketchbook in Paper Observatory", "100000000000000002": "Direct Message with bo#0"}).to_string()),
            ("package/Nachrichten/c100000000000000001/channel.json", json!({"id": "100000000000000001", "type": "GUILD_TEXT", "name": "sketchbook", "guild": {"id": "555", "name": "Paper Observatory"}}).to_string()),
            ("package/Nachrichten/c100000000000000001/messages.json", json!(said).to_string()),
            ("package/Nachrichten/c100000000000000002/channel.json", json!({"id": "100000000000000002", "type": "DM", "recipients": ["900000000000000001", "900000000000000002"]}).to_string()),
            ("package/Nachrichten/c100000000000000002/messages.csv", "ID,Timestamp,Contents,Attachments\n1201,2026-03-01 12:00:00.000000+00:00,\"שלום, \"\"Bo\"\"\",\n".into()),
            ("package/Konto/user.json", json!({"id": "900000000000000001", "username": "ana", "relationships": [{"user": {"id": "900000000000000002", "username": "bo", "global_name": "Bo Chen"}}]}).to_string()),
        ])
    };
    let mut newer = of(Some(("1103", "a new page")));
    newer.push(("package/Nachrichten/c100000000000000003/channel.json".into(), json!({"id": "100000000000000003", "type": "GROUP_DM", "name": "Weekend"}).to_string().into()));
    newer.push(("package/Nachrichten/c100000000000000003/messages.json".into(), json!([{"ID": 1301, "Timestamp": "2026-03-02 12:00:00", "Contents": "who is in?", "Attachments": ""}]).to_string().into()));
    let mut older = of(None);
    older.push(("package/Nachrichten/c100000000000000004/channel.json".into(), json!({"id": "100000000000000004", "type": "GUILD_TEXT", "name": "old", "guild": {"id": "556", "name": "Left"}}).to_string().into()));
    older.push(("package/Nachrichten/c100000000000000004/messages.json".into(), json!([{"ID": 1401, "Timestamp": "2026-02-02 12:00:00", "Contents": "bye", "Attachments": ""}]).to_string().into()));
    let (s, both) = rounds(&older, &newer, &["#sketchbook", "Weekend"], &["#old"]);
    let f = s.titled("#sketchbook");
    assert_eq!((f.kind, f.place.as_str(), f.open.as_str(), f.created), (Some(Kind::Message), "Paper Observatory", "https://discord.com/channels/555/100000000000000001", Some(T)));
    assert_eq!(words(f), "Me: hello @Bo Chen :wave: 🎨\nMe: [sketch one.png]");
    let f = s.titled("bo");
    assert_eq!((words(f).as_str(), f.open.as_str(), f.people.as_slice(), f.created), ("Me: שלום, \"Bo\"", "https://discord.com/channels/@me/100000000000000002", &["bo".to_string()][..], Some(T)));
    // the added message came more than four hours later: only it is new
    assert_eq!(both.tray.items.values().filter(|f| f.title == "#sketchbook").count(), 2);
}

/// As Meta writes text: each byte of it as a character.
fn broken(s: &str) -> String {
    s.bytes().map(char::from).collect()
}

#[test]
fn instagram() {
    let chat = |last: &str| {
        json!({"participants": [{"name": broken("Zoë 🎉")}, {"name": "Ana Li"}], "messages": [
            {"sender_name": "Ana Li", "timestamp_ms": T + 60_000, "content": broken(last)},
            {"sender_name": broken("Zoë 🎉"), "timestamp_ms": T + 30_000, "photos": [{"uri": "your_instagram_activity/messages/inbox/zoe_17890000001/photos/p.jpg", "creation_timestamp": T / 1000}]},
            {"sender_name": broken("Zoë 🎉"), "timestamp_ms": T, "content": broken("café?")}],
            "title": broken("Zoë 🎉"), "thread_path": "inbox/zoe_17890000001"})
        .to_string()
    };
    let post = |n: i64, title: &str| json!({"media": [{"uri": format!("media/posts/202603/{n}.jpg"), "creation_timestamp": T / 1000 + n, "title": broken(title)}, {"uri": format!("media/posts/202603/{n}b.mp4"), "creation_timestamp": T / 1000 + n, "title": ""}]});
    let comment = json!([{"media_list_data": [], "string_map_data": {"Comment": {"value": broken("schön!")}, "Media Owner": {"value": "bo.chen"}, "Time": {"timestamp": T / 1000}}}]);
    let saved = json!({"saved_saved_media": [{"title": "bo.chen", "string_map_data": {"Saved on": {"href": "https://www.instagram.com/p/AbC/", "timestamp": T / 1000}}}]});
    let common = |last: &str| {
        let mut f = files([
            ("personal_information/personal_information/personal_information.json", json!({"profile_user": [{"string_map_data": {"Username": {"value": "ana.li"}, "Name": {"value": "Ana Li"}}}]}).to_string()),
            ("your_instagram_activity/messages/inbox/zoe_17890000001/message_1.json", chat(last)),
            ("your_instagram_activity/comments/post_comments_1.json", comment.to_string()),
            ("your_instagram_activity/saved/saved_posts.json", saved.to_string()),
        ]);
        f.push(("your_instagram_activity/messages/inbox/zoe_17890000001/photos/p.jpg".into(), png(1)));
        f.push(("media/posts/202603/1.jpg".into(), png(2)));
        f
    };
    let (mut older, mut newer) = (common("at three"), common("at three"));
    older.push(("your_instagram_activity/media/posts_1.json".into(), json!([post(1, "Morning ☀"), post(2, "Deleted since")]).to_string().into()));
    newer.push(("your_instagram_activity/media/posts_1.json".into(), json!([post(1, "Morning ☀, changed"), post(3, "New")]).to_string().into()));
    let (s, _) = rounds(&older, &newer, &["Morning ☀, changed", "New"], &["Deleted since"]);
    let f = s.titled("Zoë 🎉");
    assert_eq!((words(f).as_str(), pictures(f).len(), f.people.as_slice(), f.created), ("Zoë 🎉: café?\nMe: at three", 1, &["Zoë 🎉".to_string()][..], Some(T)));
    let f = s.titled("Morning ☀");
    assert_eq!((f.kind, f.author.as_str(), f.created, pictures(f).len()), (Some(Kind::Post), "Ana Li", Some(T + 1000), 1));
    assert_eq!(words(f), "Morning ☀\n--\n[1b.mp4]");
    let f = s.titled("schön!");
    assert_eq!((f.open.as_str(), f.created, f.people.as_slice()), ("https://www.instagram.com/bo.chen/", Some(T), &["bo.chen".to_string()][..]));
    let f = s.titled("Saved post by bo.chen");
    assert_eq!((f.kind, f.open.as_str(), f.starred, f.created), (Some(Kind::Bookmark), "https://www.instagram.com/p/AbC/", true, Some(T)));
}

#[test]
fn facebook() {
    let chat = json!({"participants": [{"name": "Bo Chen"}, {"name": "Ana Li"}, {"name": "Cy"}], "messages": [{"sender_name": "Cy", "timestamp_ms": T, "content": broken("où?"), "is_unsent": false}, {"sender_name": "Bo Chen", "timestamp_ms": T + 1, "is_unsent": true}], "title": "Garden", "thread_path": "inbox/garden_123456"});
    let secret = json!({"participants": ["Ana Li", "Dee"], "threadName": "Dee_98765432", "messages": [{"isUnsent": false, "media": [], "reactions": [], "senderName": "Ana Li", "text": "only for you", "timestamp": T, "type": "text"}]});
    let post = |at: i64, s: &str| json!({"timestamp": at / 1000, "attachments": [{"data": [{"external_context": {"name": "A garden", "url": "https://example.org/garden"}}]}, {"data": [{"media": {"uri": "your_facebook_activity/posts/media/x.png", "description": broken(s)}}]}], "data": [{"post": broken(s)}], "title": "Ana Li shared a link."});
    let of = |posts: Value| {
        let mut f = files([
            ("personal_information/profile_information/profile_information.json", json!({"profile_v2": {"name": {"full_name": "Ana Li"}}}).to_string()),
            ("your_facebook_activity/messages/inbox/garden_123456/message_1.json", chat.to_string()),
            ("your_facebook_activity/posts/your_posts__check_ins__photos_and_videos_1.json", posts.to_string()),
            ("your_facebook_activity/comments_and_reactions/comments.json", json!({"comments_v2": [{"timestamp": T / 1000, "data": [{"comment": {"timestamp": T / 1000, "comment": "well done", "author": "Ana Li"}}], "title": "Ana Li commented on Bo Chen's post."}]}).to_string()),
            ("your_facebook_activity/saved_items_and_collections/your_saved_items.json", json!({"saves_v2": [{"timestamp": T / 1000, "attachments": [{"data": [{"external_context": {"name": "Bread", "source": "Bakery", "url": "https://example.org/bread"}}]}], "title": "Ana Li saved a link."}]}).to_string()),
            ("your_facebook_activity/posts/album/0.json", json!({"name": "Summer", "photos": [{"uri": "your_facebook_activity/posts/media/lake.png", "creation_timestamp": T / 1000, "description": "the lake"}]}).to_string()),
        ]);
        f.push(("your_facebook_activity/posts/media/x.png".into(), png(3)));
        f.push(("your_facebook_activity/posts/media/lake.png".into(), png(4)));
        f
    };
    let (s, _) = rounds(&of(json!([post(T, "Spring 🌷"), post(T + 9000, "gone")])), &of(json!([post(T, "Spring 🌷"), post(T + 7000, "added")])), &["added"], &["gone"]);
    let f = s.titled("Garden");
    assert_eq!((words(f).as_str(), f.people.len(), f.open.as_str()), ("Cy: où?", 2, "https://www.facebook.com/messages/t/123456"));
    let f = s.titled("Spring");
    assert_eq!((pictures(f).len(), f.created), (1, Some(T)));
    assert!(words(f).contains("https://example.org/garden"));
    assert!(words(s.titled("well done")).contains("Bo Chen's post"));
    assert_eq!((s.titled("Bread").open.as_str(), s.titled("Bread").starred), ("https://example.org/bread", true));
    assert_eq!((s.titled("the lake").kind, s.titled("the lake").place.as_str()), (Some(Kind::Image), "Facebook / Summer"));

    // the folder of the download itself is named, not the one it is in; other downloads call their folder
    // "your_activity_across_facebook", and say where a picture is from there
    let h = Home::new();
    let near = json!({"participants": [{"name": "Bo Chen"}, {"name": "Ana Li"}], "messages": [{"sender_name": "Bo Chen", "timestamp_ms": T, "photos": [{"uri": "messages/inbox/bo_1/photos/p.png"}]}], "title": "Bo Chen", "thread_path": "inbox/bo_1"});
    h.write("dl/your_activity_across_facebook/messages/inbox/bo_1/message_1.json", near.to_string());
    h.write("dl/your_activity_across_facebook/messages/inbox/bo_1/photos/p.png", png(17));
    let mut s = Shelf::default();
    s.read(&*h.reader("downloads"), &how(json!("~/dl")));
    assert_eq!((s.names().len(), pictures(s.titled("Bo Chen"))), (1, vec!["p.png".to_string()]));

    // the chats that are encrypted from end to end come on their own, a file each
    let h = Home::new();
    h.write("dl/messages.zip", pack(&files([("Dee_98765432.json", secret.to_string())])));
    let mut s = Shelf::default();
    s.read(&*h.reader("downloads"), &how(json!("~/dl")));
    let f = s.titled("Dee");
    assert_eq!((f.title.as_str(), words(f).contains("only for you"), f.created), ("Dee", true, Some(T)));
}

/// What was shared by others is in a download, too.
#[test]
fn a_link_in_a_download_names_no_program() {
    let h = Home::new();
    let saved = |name: &str, url: &str| json!({"timestamp": T / 1000, "attachments": [{"data": [{"external_context": {"name": name, "url": url}}]}], "title": "Ana Li saved a link."});
    let all = json!({"saves_v2": [saved("Bread", "https://example.org/bread"), saved("Cake", "/System/Applications/Calculator.app"), saved("Tart", "\\\\host\\share\\x.exe")]});
    h.write("dl/a.zip", pack(&files([("your_facebook_activity/saved_items_and_collections/your_saved_items.json", all.to_string())])));
    let mut s = Shelf::default();
    s.read(&*h.reader("downloads"), &how(json!("~/dl")));
    assert_eq!(["Bread", "Cake", "Tart"].map(|t| s.titled(t).open.as_str()), ["https://example.org/bread", "", ""]);
}

#[test]
fn linkedin() {
    let of = |connections: &str, posts: &str| {
        files([
            ("Profile.csv", "First Name,Last Name,Maiden Name,Address,Birth Date,Headline\nAna,Li,,,,Gardener\n".into()),
            ("messages.csv", "CONVERSATION ID,CONVERSATION TITLE,FROM,SENDER PROFILE URL,TO,RECIPIENT PROFILE URLS,DATE,SUBJECT,CONTENT,FOLDER,ATTACHMENTS,IS MESSAGE DRAFT\n2-abc==,,Bo Chen,https://www.linkedin.com/in/bo,Ana Li,https://www.linkedin.com/in/ana,2026-03-01 12:00:00 UTC,,\"<p>Hello, Ana</p>\",INBOX,,No\n2-abc==,,Ana Li,https://www.linkedin.com/in/ana,Bo Chen,https://www.linkedin.com/in/bo,2026-03-01 12:05:00 UTC,,\"Hi \"\"Bo\"\" 👋\",INBOX,,No\n".into()),
            ("Connections.csv", format!("Notes:\n\"When exporting your connection data, you may notice that some are missing\"\n\nFirst Name,Last Name,URL,Email Address,Company,Position,Connected On\n{connections}")),
            ("Shares.csv", format!("Date,ShareLink,ShareCommentary,SharedUrl,MediaUrl,Visibility\n{posts}")),
            ("Comments.csv", "Date,Link,Message\n2026-03-01 12:00:00,https://www.linkedin.com/feed/update/1,\"I said \\\"yes\\\", twice\"\n".into()),
            ("Saved Jobs.csv", "Saved Date,Job Url,Job Title,Company Name\n\"3/1/26, 12:00 PM\",https://www.linkedin.com/jobs/view/5,Head Gardener,Kew\n".into()),
        ])
    };
    let post = |n: i32, s: &str| format!("2026-03-01 12:00:00,https://www.linkedin.com/feed/update/s{n},\"{s}\",,,MEMBER_NETWORK\n");
    let older = of("Bo,Chen,https://www.linkedin.com/in/bo,bo@example.org,Kew,Botanist,01 Mar 2026\nCy,Old,https://www.linkedin.com/in/cy,,,,01 Mar 2025\n", &(post(1, "First\"\"\n\"\"line two") + &post(2, "Taken down")));
    // since the end of 2026 the company and the address are left out: what is known of them stays
    let newer = of("Bo,Chen,https://www.linkedin.com/in/bo,,,,01 Mar 2026\nשרה,כהן,https://www.linkedin.com/in/sara,,,,02 Mar 2026\n", &(post(1, "First\"\"\n\"\"line two") + &post(3, "New")));
    let (s, both) = rounds(&older, &newer, &["שרה כהן", "New"], &["Cy Old", "Taken down"]);
    let f = find(&s, "LinkedIn", "Bo Chen");
    assert_eq!((words(f).as_str(), f.created, f.kind), ("Bo Chen: Hello, Ana\nMe: Hi \"Bo\" 👋", Some(T), Some(Kind::Message)));
    let f = find(&both, "Kew", "Bo Chen");
    assert_eq!((f.kind, words(f).as_str(), f.extra["email"].as_str()), (Some(Kind::Contact), "Botanist\nKew\nbo@example.org", Some("bo@example.org")));
    assert_eq!((words(s.titled("First")).as_str(), s.titled("First").author.as_str()), ("First\nline two", "Ana Li"));
    assert_eq!(words(s.titled("I said")), "I said \"yes\", twice");
    assert_eq!((s.titled("Head Gardener").place.as_str(), s.titled("Head Gardener").starred), ("LinkedIn saved", true));
}

#[test]
fn x() {
    let script = |name: &str, v: Value| format!("window.YTD.{name}.part0 = {v}");
    let tweet = |id: &str, s: &str| json!({"tweet": {"id_str": id, "id": id, "created_at": "Sun Mar 01 12:00:00 +0000 2026", "full_text": s, "entities": {"urls": [{"url": "https://t.co/a", "expanded_url": "https://example.org/a"}], "user_mentions": [{"id_str": "22", "name": "Bo Chen", "screen_name": "bo"}], "media": [{"url": "https://t.co/p"}]}, "extended_entities": {"media": [{"url": "https://t.co/p", "type": "photo", "media_url_https": "https://pbs.twimg.com/media/Pic.png", "ext_alt_text": "a fern"}]}}});
    let of = |tweets: Value, last: &str| {
        let mut f = files([
            ("data/manifest.js", "window.__THAR_CONFIG = {}".into()),
            ("data/account.js", script("account", json!([{"account": {"accountId": "11", "username": "ana", "accountDisplayName": "Ana 🌿"}}]))),
            ("data/tweets.js", script("tweets", tweets)),
            ("data/note-tweet.js", script("note_tweet", json!([{"noteTweet": {"noteTweetId": "1", "core": {"text": "A long story, which goes on and on, past the garden and the lake and the hills behind, until at last it comes to an end after many more words than fit"}}}]))),
            ("data/like.js", script("like", json!([{"like": {"tweetId": "1900000000000000001", "fullText": "good &amp; true", "expandedUrl": "https://twitter.com/i/web/status/1900000000000000001"}}]))),
            ("data/direct-messages.js", script("direct_messages", json!([{"dmConversation": {"conversationId": "11-22", "messages": [{"messageCreate": {"recipientId": "11", "senderId": "22", "id": "501", "text": "lunch?", "mediaUrls": [], "createdAt": "2026-03-01T12:00:00.000Z"}}, {"messageCreate": {"recipientId": "22", "senderId": "11", "id": "502", "text": last, "mediaUrls": [], "createdAt": "2026-03-01T12:01:00.000Z"}}]}}]))),
        ]);
        f.push(("data/tweets_media/1901-Pic.png".into(), png(5)));
        f
    };
    let long = tweet("1902", "A long story, which goes on and on, past the garden and the lake and the hills behind, until at last it comes to an end after many…");
    let older = of(json!([tweet("1901", "Look @bo https://t.co/a https://t.co/p"), long, tweet("1903", "deleted")]), "yes");
    let newer = of(json!([tweet("1901", "Look @bo https://t.co/a https://t.co/p"), long, tweet("1904", "عربي")]), "yes");
    let (s, _) = rounds(&older, &newer, &["عربي"], &["deleted"]);
    let f = s.titled("Look");
    assert_eq!((words(f).trim(), pictures(f).len(), f.author.as_str(), f.open.as_str(), f.created), ("Look @bo https://example.org/a", 1, "Ana 🌿", "https://x.com/ana/status/1901", Some(T)));
    assert!(words(s.titled("A long story")).ends_with("than fit"));
    assert_eq!((words(s.titled("good & true")).as_str(), s.titled("good & true").open.as_str()), ("good & true", "https://x.com/i/web/status/1900000000000000001"));
    assert_eq!((words(s.titled("Bo Chen")).as_str(), s.titled("Bo Chen").created), ("Bo Chen: lunch?\nMe: yes", Some(T)));
}

#[test]
fn google() {
    let usec = T * 1000;
    let note = |n: i64, title: &str, more: Value| {
        let mut v = json!({"color": "DEFAULT", "isTrashed": false, "isPinned": true, "isArchived": false, "title": title, "userEditedTimestampUsec": usec + n, "createdTimestampUsec": usec + n * 1_000_000});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v.to_string()
    };
    let act = |header: &str, title: &str, url: &str, at: &str| json!({"header": header, "title": title, "titleUrl": url, "time": at, "products": [header]});
    let of = |third: (&str, i64, &str), search: &str| {
        let mut f = files([
            // Keep is "Notizen" in German: the files say what they are
            ("Takeout/Notizen/Bread.json", note(1, "Bread 🍞", json!({"listContent": [{"text": "flour", "isChecked": true}, {"text": "salt", "isChecked": false}], "labels": [{"name": "kitchen"}], "attachments": [{"filePath": "a1.jpeg", "mimetype": "image/jpeg"}]}))),
            ("Takeout/Notizen/Bread.html", "<html><title>Bread</title></html>".into()),
            ("Takeout/Aufgaben/Tasks.json", json!({"kind": "tasks#taskLists", "items": [{"kind": "tasks#tasks", "title": "Home", "items": [{"id": "t1", "title": "Water the fern", "status": "completed", "due": "2026-03-01T00:00:00Z", "updated": "2026-03-01T12:00:00Z", "task_type": "personal_task"}]}]}).to_string()),
            ("Takeout/Google Chat/Users/User 123/user_info.json", json!({"user": {"name": "Ana Li", "email": "ana@example.org", "user_type": "Human"}, "membership_info": []}).to_string()),
            ("Takeout/Google Chat/Groups/DM Ab12/group_info.json", json!({"members": [{"name": "Ana Li", "email": "ana@example.org"}, {"name": "Bo Chen", "email": "bo@example.org"}]}).to_string()),
            ("Takeout/Google Chat/Groups/DM Ab12/messages.json", json!({"messages": [{"creator": {"name": "Bo Chen", "email": "bo@example.org", "user_type": "Human"}, "created_date": "Sunday, March 1, 2026 at 12:00:00\u{202f}PM UTC", "text": "the plan", "topic_id": "x", "message_id": "Ab12/x/x"}, {"creator": {"name": "Ana Li", "email": "ana@example.org"}, "created_date": "Sunday, March 1, 2026 at 12:01:00\u{202f}PM UTC", "text": "thanks", "message_id": "Ab12/x/y"}]}).to_string()),
            ("Takeout/YouTube und YouTube Music/Verlauf/Wiedergabeverlauf.json", json!([act("YouTube", "Watched How to repot", "https://www.youtube.com/watch?v=abcdefghijk", "2026-03-01T12:00:00.123Z"), act("YouTube", "Watched How to repot", "https://www.youtube.com/watch?v=abcdefghijk", "2026-02-01T12:00:00Z")]).to_string()),
            ("Takeout/YouTube und YouTube Music/Playlists/Later-videos.csv", "Video-ID,Zeitstempel der Playlist-Videoerstellung\nabcdefghijk,2026-03-01T12:00:00+00:00\n".into()),
            ("Takeout/Meine Aktivitäten/Google Suche/MeineAktivitäten.json", json!([act("Search", "Searched for fern care", "https://www.google.com/search?q=fern+care", "2026-03-01T12:00:00Z"), act("Search", "Searched for", &format!("https://www.google.com/search?q={search}"), "2026-03-01T12:05:00Z")]).to_string()),
            ("Takeout/Maps (Meine Orte)/Gespeicherte Orte.json", json!({"type": "FeatureCollection", "features": [{"geometry": {"coordinates": [13.4, 52.5], "type": "Point"}, "properties": {"date": "2026-03-01T12:00:00Z", "google_maps_url": "http://maps.google.com/?cid=1", "location": {"address": "Main St 1", "name": "Café Nord"}}, "type": "Feature"}]}).to_string()),
            ("Takeout/Gespeichert/Want to go.csv", "Titel,Notiz,URL,Tags,Kommentar\nThe lake,swim,https://www.google.com/maps/place/lake,,\n".into()),
            ("Takeout/Chrome/Lesezeichen.html", format!("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<TITLE>Bookmarks</TITLE><H1>Bookmarks</H1><DL><p><DT><H3>Garden</H3><DL><p><DT><A HREF=\"https://example.org/ferns\" ADD_DATE=\"{}\">Ferns &amp; moss</A></DL><p></DL>", T / 1000)),
            ("Takeout/Kontakte/Alle/Alle.vcf", "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Zoë Berg\r\nN:Berg;Zoë;;;\r\nitem1.EMAIL;TYPE=INTERNET:zoe@example.org\r\nTEL;TYPE=CELL:+49 30 1\r\nORG:Kew;Ferns\r\nNOTE:met at the\r\n  lake\\, in May\r\nEND:VCARD\r\n".into()),
            ("Takeout/Kalender/Work.ics", "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nDTSTART:20260301T120000Z\r\nDTEND:20260301T130000Z\r\nUID:e1@google.com\r\nSUMMARY:Lunch\\, late\r\nLOCATION:Café Nord\r\nATTENDEE;CN=Bo Chen:mailto:bo@example.org\r\nBEGIN:VALARM\r\nDESCRIPTION:no\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260301\r\nUID:e2\r\nSUMMARY:Holiday\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n".into()),
            ("Takeout/E-Mail/All mail Including Spam and Trash.mbox", "From 1@xxx Sun Mar 01 12:00:00 +0000 2026\r\nX-Gmail-Labels: Inbox,Garden\r\nMessage-ID: <m1@example.org>\r\nFrom: Bo Chen <bo@example.org>\r\nTo: ana@example.org\r\nSubject: Seeds\r\nDate: Sun, 1 Mar 2026 12:00:00 +0000\r\n\r\nThey came.\r\n>From the shop.\r\n\r\nFrom 2@xxx Sun Mar 01 12:00:00 +0000 2026\r\nX-Gmail-Labels: Spam\r\nMessage-ID: <m2@example.org>\r\nFrom: x@example.org\r\nSubject: Win\r\nDate: Sun, 1 Mar 2026 12:00:00 +0000\r\n\r\nnow\r\n".into()),
            ("Takeout/Google Fotos/Photos from 2026/IMG_1.jpg.supplemental-metadata.json", json!({"title": "IMG_1.jpg", "description": "the summit", "photoTakenTime": {"timestamp": (T / 1000).to_string()}, "geoData": {"latitude": 1.5, "longitude": 2.5}, "people": [{"name": "Bo"}], "url": "https://photos.google.com/photo/P1"}).to_string()),
            ("Takeout/Google Fotos/Trip/Metadaten.json", json!({"title": "Trip to the hills"}).to_string()),
            ("Takeout/Google Fotos/Trip/IMG_1.jpg.supplemental-metadata.json", json!({"title": "IMG_1.jpg", "description": "the summit", "photoTakenTime": {"timestamp": (T / 1000).to_string()}, "url": "https://photos.google.com/photo/P1"}).to_string()),
        ]);
        f.push((format!("Takeout/Notizen/{}.json", third.0), note(third.1, third.0, json!({"textContent": third.2})).into()));
        for (p, n) in [("Takeout/Notizen/a1.jpg", 6), ("Takeout/Google Fotos/Photos from 2026/IMG_1.jpg", 7), ("Takeout/Google Fotos/Trip/IMG_1.jpg", 7)] {
            f.push((p.into(), png(n)));
        }
        f
    };
    let (s, both) = rounds(&of(("Gone", 50, "old"), "moss"), &of(("Newer", 60, "שיר"), "lichen"), &["Newer", "Searches on Google, 1 Mar 2026"], &["Gone"]);
    let f = s.titled("Bread 🍞");
    assert_eq!((words(f).as_str(), pictures(f).len(), f.created, f.starred, f.place.as_str()), ("[x] flour\n[ ] salt", 1, Some(T + 1000), true, "Google Keep"));
    let f = s.titled("Water the fern");
    assert_eq!((f.kind, f.extra["status"].as_str(), f.place.as_str()), (Some(Kind::Task), Some("done"), "Google Tasks / Home"));
    let f = s.titled("Bo Chen");
    assert_eq!((words(f).as_str(), f.created, f.open.as_str()), ("Bo Chen: the plan\nMe: thanks", Some(T), "https://chat.google.com/dm/Ab12"));
    let f = s.titled("How to repot");
    assert_eq!((f.uses, f.used, f.open.as_str()), (2, Some(T), "https://www.youtube.com/watch?v=abcdefghijk"));
    assert_eq!(words(s.titled("Later")), "How to repot");
    assert_eq!(words(both.titled("Searches on Google")), "fern care\nlichen\nmoss".split('\n').collect::<Vec<_>>()[..2].join("\n"));
    assert_eq!((s.titled("Café Nord").open.as_str(), words(s.titled("Café Nord")).as_str()), ("http://maps.google.com/?cid=1", "Main St 1"));
    assert_eq!(s.titled("The lake").place, "Google saved / Want to go");
    assert_eq!((s.titled("Ferns & moss").place.as_str(), s.titled("Ferns & moss").created), ("Chrome / Garden", Some(T)));
    let f = s.titled("Zoë Berg");
    assert_eq!((f.place.as_str(), f.extra["phone"].as_str()), ("Kew, Ferns", Some("+49 30 1")));
    assert!(words(f).contains("met at the lake, in May"));
    let f = s.titled("Lunch, late");
    assert_eq!((f.kind, f.created, f.extra["end"].as_i64(), f.people.as_slice(), f.place.as_str()), (Some(Kind::Event), Some(T), Some(T + 3_600_000), &["Bo Chen".to_string()][..], "Google Calendar / Work"));
    assert_eq!(s.titled("Holiday").extra["all_day"], 1);
    let f = s.titled("Seeds");
    assert_eq!((f.kind, f.created), (Some(Kind::Mail), Some(T)));
    assert!(words(f).contains("They came.\nFrom the shop."), "{}", words(f));
    let f = s.titled("the summit");
    assert_eq!((f.kind, pictures(f).len(), f.created, f.place.as_str(), f.people.as_slice()), (Some(Kind::Image), 1, Some(T), "Google Photos / Trip to the hills", &["Bo".to_string()][..]));
    assert!(!s.tray.items.values().any(|f| f.title == "Win"));
}

#[test]
fn chatgpt_and_its_pictures() {
    let node = |id: &str, parent: &str, role: &str, at: i64, content: Value, meta: Value| (id.to_string(), json!({"id": id, "parent": parent, "children": [], "message": {"id": id, "author": {"role": role}, "create_time": at as f64 / 1000.0, "recipient": "all", "content": content, "metadata": meta}}));
    let said = |s: &str| json!({"content_type": "text", "parts": [s]});
    let talk = |id: &str, title: &str, answer: &str| {
        let mapping: serde_json::Map<String, Value> = [
            ("root".to_string(), json!({"id": "root", "parent": null, "children": ["s"], "message": null})),
            node("s", "root", "system", T, said("You are"), json!({"is_visually_hidden_from_conversation": true})),
            node("q", "s", "user", T, json!({"content_type": "multimodal_text", "parts": [{"content_type": "image_asset_pointer", "asset_pointer": "sediment://file_0000aaaa1111", "metadata": {}}, "What fern is this?"]}), json!({"attachments": [{"id": "file-Doc123456", "name": "notes.pdf", "mime_type": "application/pdf"}]})),
            node("old", "q", "assistant", T + 500, said("A first answer nobody kept"), json!({})),
            node("think", "q", "assistant", T + 600, json!({"content_type": "thoughts", "thoughts": []}), json!({})),
            node("a", "think", "assistant", T + 1000, said(answer), json!({})),
        ]
        .into_iter()
        .collect();
        json!({"conversation_id": id, "title": title, "create_time": T as f64 / 1000.0, "update_time": (T + 1000) as f64 / 1000.0, "current_node": "a", "is_starred": true, "mapping": mapping})
    };
    let of = |talks: Value| {
        let mut f = files([("conversations.json", talks.to_string()), ("user.json", json!({"id": "u"}).to_string())]);
        f.push(("file_0000aaaa1111.dat".into(), png(8)));
        f
    };
    let older = of(json!([talk("c1", "Fern 🌿", "A maidenhair\u{e200}cite\u{e202}turn0\u{e201}."), talk("c2", "Deleted since", "ok")]));
    let newer = of(json!([talk("c1", "Fern 🌿", "A maidenhair. It wants shade."), talk("c3", "", "sí")]));
    let (s, _) = rounds(&older, &newer, &["Fern 🌿", "What fern is this?"], &["Deleted since"]);
    let f = s.titled("Fern 🌿");
    assert_eq!((f.kind, f.author.as_str(), f.place.as_str(), f.open.as_str(), f.starred, f.created), (Some(Kind::Session), "ChatGPT", "ChatGPT", "https://chatgpt.com/c/c1", true, Some(T)));
    assert_eq!(words(f), "Me: What fern is this?\n[notes.pdf]\nChatGPT: A maidenhair.");
    assert_eq!(pictures(f).len(), 1);
}

#[test]
fn claude() {
    let m = |id: &str, parent: &str, sender: &str, s: &str| json!({"uuid": id, "parent_message_uuid": parent, "sender": sender, "text": s, "content": [{"type": "text", "text": s}], "created_at": "2026-03-01T12:00:00.000000Z", "attachments": [], "files": []});
    let talk = |id: &str, name: &str, last: &str| {
        let mut asked = m("m1", "00000000-0000-4000-8000-000000000000", "human", "Plan a bed");
        asked["attachments"] = json!([{"file_name": "bed.txt", "extracted_content": "3 by 4\nmetres"}]);
        let mut answer = m("m3", "m1", "assistant", last);
        answer["content"].as_array_mut().unwrap().push(json!({"type": "tool_use", "name": "artifacts", "input": {"title": "Plan", "content": "Row 1: ferns\nRow 2: moss"}}));
        json!({"uuid": id, "name": name, "created_at": "2026-03-01T12:00:00.000000Z", "updated_at": "2026-03-01T12:10:00.000000Z", "current_leaf_message_uuid": "m3", "chat_messages": [asked, m("m2", "m1", "assistant", "another try"), answer]})
    };
    let of = |talks: Value, words: &str| files([("conversations.json", talks.to_string()), ("projects.json", json!([{"uuid": "p1", "name": "Garden", "description": "All about it", "prompt_template": words, "is_starter_project": false, "created_at": "2026-03-01T12:00:00Z", "docs": [{"filename": "soil.md", "content": "Loam"}]}]).to_string())]);
    let (s, _) = rounds(&of(json!([talk("c1", "Beds", "Here"), talk("c2", "Old", "x")]), "Be brief"), &of(json!([talk("c1", "Beds", "Here it is"), talk("c3", "נסיון", "x")]), "Be brief"), &["Beds", "נסיון"], &["Old"]);
    let f = s.titled("Beds");
    assert_eq!((f.author.as_str(), f.open.as_str(), f.created), ("Claude", "https://claude.ai/chat/c1", Some(T)));
    assert_eq!(words(f), "Me: [bed.txt]\n3 by 4\nmetres\nPlan a bed\nClaude: Here\nPlan\nRow 1: ferns\nRow 2: moss");
    let f = s.titled("Garden");
    assert_eq!((f.kind, words(f).as_str()), (Some(Kind::Note), "All about it\nBe brief\n--\nLoam"));
}

#[test]
fn reddit() {
    let of = |posts: &str, chat: &str| {
        files([
            ("posts.csv", format!("id,permalink,date,ip,subreddit,gildings,title,url,body\n{posts}")),
            ("post_headers.csv", "id,permalink,date,ip,subreddit,gildings,url\np1,x,2026-03-01 12:00:00 UTC,,plants,0,\n".into()),
            ("comments.csv", "id,permalink,date,ip,subreddit,gildings,link,parent,body,media\nc1,https://www.reddit.com/r/plants/comments/1a/how_to_repot/c1/,2026-03-01 12:00:00 UTC,,plants,0,https://www.reddit.com/r/plants/comments/1a/how_to_repot/,,\"Use bark, not soil\",\n".into()),
            ("saved_posts.csv", "id,permalink\ns1,https://www.reddit.com/r/moss/comments/2b/a_carpet_of_moss/\n".into()),
            ("statistics.csv", "statistic,value\naccount name,Ana_Grows\n".into()),
            ("chat_history.csv", format!("message_id,created_at,updated_at,username,message,thread_parent_message_id,channel_url,subreddit,channel_name,conversation_type\nh1,2026-03-01 12:00:00 UTC,,bo_c,hello,,https://x/room1,,,direct\nh2,2026-03-01 12:01:00 UTC,,ana_grows,{chat},,https://x/room1,,,direct\n")),
        ])
    };
    let post = |id: &str, title: &str| format!("{id},https://www.reddit.com/r/plants/comments/{id}/t/,2026-03-01 12:00:00 UTC,,plants,0,{title},,\"Look, \"\"green\"\"\"\n");
    let (s, _) = rounds(&of(&(post("p1", "My fern 🌿") + &post("p2", "Gone")), "hi"), &of(&(post("p1", "My fern 🌿") + &post("p3", "صورة")), "hi"), &["صورة"], &["Gone"]);
    let f = s.titled("My fern 🌿");
    assert_eq!((words(f).as_str(), f.author.as_str(), f.place.as_str(), f.created), ("Look, \"green\"", "Ana_Grows", "Reddit / r/plants", Some(T)));
    assert!(words(s.titled("Use bark")).contains("On: how to repot"));
    assert_eq!((s.titled("a carpet of moss").kind, s.titled("a carpet of moss").place.as_str()), (Some(Kind::Bookmark), "Reddit saved / r/moss"));
    assert_eq!((words(s.titled("bo_c")).as_str(), s.titled("bo_c").created), ("bo_c: hello\nMe: hi", Some(T)));
}

#[test]
fn slack() {
    let m = |ts: &str, who: &str, s: &str| json!({"type": "message", "user": who, "ts": ts, "text": s, "team": "T1"});
    let of = |more: Option<Value>| {
        let mut day = vec![m("1772366400.000100", "U1", "Hello <@U2>, see <https://example.org|the page> &amp; <#C2|moss>"), json!({"type": "message", "subtype": "channel_join", "user": "U2", "ts": "1772366401.000100", "text": "joined"}), json!({"type": "message", "user": "U2", "ts": "1772366402.000100", "text": "", "files": [{"name": "plan.pdf"}]})];
        day.extend(more);
        files([
            ("users.json", json!([{"id": "U1", "team_id": "T1", "real_name": "Ana Li", "profile": {"display_name": "ana"}}, {"id": "U2", "real_name": "Bo Chen", "profile": {"display_name": "", "real_name": "Bo Chen"}}]).to_string()),
            ("channels.json", json!([{"id": "C1", "name": "ferns", "members": ["U1", "U2"]}]).to_string()),
            ("dms.json", json!([{"id": "D1", "members": ["U1", "U2"]}]).to_string()),
            ("ferns/2026-03-01.json", json!(day).to_string()),
            ("D1/2026-03-01.json", json!([m("1772366400.000200", "U2", "psst")]).to_string()),
        ])
    };
    let mut older = of(None);
    older.push(("closed/2026-02-01.json".into(), json!([m("1769947200.000100", "U1", "the last one")]).to_string().into()));
    let (s, both) = rounds(&older, &of(Some(m("1772366405.000100", "U1", "תודה"))), &["#ferns"], &["#closed"]);
    let f = s.titled("#ferns");
    assert_eq!((words(f).as_str(), f.created, f.open.as_str()), ("ana: Hello @Bo Chen, see the page (https://example.org) & #moss\nBo Chen: [plan.pdf]", Some(T), "https://app.slack.com/client/T1/C1"));
    assert!(words(both.titled("#ferns")).ends_with("ana: תודה"));
    assert_eq!(words(s.titled("ana, Bo Chen")), "Bo Chen: psst");
}

#[test]
fn telegram_and_whatsapp() {
    let chat = |id: i64, name: &str, last: &str| json!({"name": name, "type": "personal_chat", "id": id, "messages": [{"id": 1, "type": "message", "date_unixtime": "1772366400", "from": name, "from_id": format!("user{id}"), "text": ["see ", {"type": "link", "text": "https://x.org"}]}, {"id": 2, "type": "message", "date_unixtime": "1772366410", "from": "Ana", "from_id": "user7", "text": last}]});
    // who the user is comes before the chats
    let of = |list: Value| files([("ChatExport/result.json", format!("{{\"about\": \"x\", \"personal_information\": {{\"user_id\": 7}}, \"chats\": {{\"about\": \"x\", \"list\": {list}}}}}"))]);
    let (s, _) = rounds(&of(json!([chat(11, "Bo", "ok"), chat(12, "Cy", "ok")])), &of(json!([chat(11, "Bo", "ok"), chat(13, "أمي", "ok")])), &["أمي"], &["Cy"]);
    assert_eq!((words(s.titled("Bo")).as_str(), s.titled("Bo").created), ("Bo: see https://x.org\nMe: ok", Some(T)));

    let of = |more: &str| {
        let mut f = files([("WhatsApp Chat - Bo/_chat.txt", format!("\u{200e}[14.03.26, 09:05:01] Bo: hello\nand more\n[14.03.26, 09:06:00] Ana Li: \u{200e}<attached: 0001-PHOTO.png>\n{more}"))]);
        f.push(("WhatsApp Chat - Bo/0001-PHOTO.png".into(), png(9)));
        f
    };
    let (s, both) = rounds(&of(""), &of("[14.03.26, 09:07:00] Bo: ok\n[14.03.26, 09:07:00] Bo: ok\n"), &["Bo"], &[]);
    assert_eq!((words(s.titled("Bo")).as_str(), pictures(s.titled("Bo")).len()), ("Bo: hello\nand more", 1));
    assert_eq!(words(both.titled("Bo")), "Bo: hello\nand more\nBo: ok\nBo: ok");
}

#[test]
fn apple_with_archives_in_the_archive() {
    let ics = "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:r1\r\nSUMMARY:Call Bo\r\nSTATUS:NEEDS-ACTION\r\nDUE:20260301T120000Z\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let of = |note: &str| {
        let mut notes = files([("iCloud Notes/Notes/Garden/Beds/Beds.txt", "Three beds 🌱".into())]);
        notes.push(("iCloud Notes/Notes/Garden/Beds/plan.png".into(), png(10)));
        notes.push((format!("iCloud Notes/Notes/{note}/{note}.txt"), b"words".to_vec()));
        let mut photos = files([
            ("iCloud Photos/Photos/Photo Details.csv", "imgName,fileChecksum,favorite,hidden,deleted,originalCreationDate,viewCount,importDate\nIMG_1.png,abc,yes,no,no,\"Sunday March 1,2026 12:00 PM GMT\",3,\"Sunday March 1,2026 12:00 PM GMT\"\nIMG_2.png,abd,no,yes,no,\"Sunday March 1,2026 12:00 PM GMT\",3,\n".into()),
            ("iCloud Photos/Albums/Hills.csv", "imgName\nIMG_1.png\n".into()),
        ]);
        photos.push(("iCloud Photos/Photos/IMG_1.png".into(), png(11)));
        photos.push(("iCloud Photos/Photos/IMG_2.png".into(), png(12)));
        vec![
            ("iCloud Notes.zip".to_string(), pack(&notes)),
            // put in as it is, not packed a second time
            ("iCloud Photos.zip".to_string(), pack_as(&photos, CompressionMethod::Stored)),
            ("iCloud Contacts.zip".to_string(), pack(&files([("iCloud Contacts/Bo Chen.vcf", "BEGIN:VCARD\nVERSION:3.0\nN:Chen;Bo;;;\nBDAY:1604-05-06\nEND:VCARD\n".into())]))),
            ("iCloud Calendars and Reminders.zip".to_string(), pack(&files([("iCloud Calendars and Reminders/Reminders/Home.ics", ics.into())]))),
            ("iCloud Bookmarks.zip".to_string(), pack(&files([("iCloud Bookmarks/Bookmarks.html", "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><DT><A HREF=\"https://example.org/x\">X</A></DL>".into())]))),
            ("Apple_Media_Services.zip".to_string(), pack(&files([("Apple_Media_Services/Apple Music Activity/Apple Music - Play History Daily Tracks.csv", "Country,Track Identifier,Media type,Date Played,Hours,Play Duration Milliseconds,End Reason Type,Source Type,Play Count,Skip Count,Ignore For Recommendations,Track Reference,Track Description\nUS,1,AUDIO,20260301,\"12, 13\",200000,X,Y,2,0,,1,Moss Trio - Rain\n".into())]))),
        ]
    };
    let (s, _) = rounds(&of("Older"), &of("Newer"), &["Newer"], &["Older"]);
    let f = s.titled("Beds");
    assert_eq!((words(f).as_str(), pictures(f).len(), f.place.as_str()), ("Three beds 🌱", 1, "iCloud Notes / Garden"));
    let f = s.titled("IMG_1.png");
    assert_eq!((f.place.as_str(), f.starred, f.created, pictures(f).len()), ("iCloud Photos / Hills", true, Some(T), 1));
    assert!(!s.tray.items.values().any(|f| f.title == "IMG_2.png"), "hidden");
    assert_eq!(words(s.titled("Bo Chen")), "Born 05-06");
    let f = s.titled("Call Bo");
    assert_eq!((f.kind, f.extra["due"].as_i64(), f.extra["status"].as_str()), (Some(Kind::Task), Some(T), Some("open")));
    assert_eq!(s.titled("X").open, "https://example.org/x");
    assert_eq!((s.titled("Rain").author.as_str(), s.titled("Rain").uses), ("Moss Trio", 2));
}

#[test]
fn spotify_counts_a_play_once() {
    let short = |title: &str, at: &str, ms: i64| json!({"endTime": at, "artistName": "Moss Trio", "trackName": title, "msPlayed": ms});
    let long = |title: &str, at: &str| json!({"ts": at, "ms_played": 200_000, "master_metadata_track_name": title, "master_metadata_album_artist_name": "Moss Trio", "master_metadata_album_album_name": "Ferns", "spotify_track_uri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC", "episode_name": null});
    let of = |extra: Value, songs: Value| {
        files([
            ("Spotify Account Data/StreamingHistory_music_0.json", json!([short("Rain", "2026-03-01 12:00", 200_000), short("Rain", "2026-02-01 12:00", 200_000), short("Skipped", "2026-02-01 12:10", 4000), extra]).to_string()),
            ("Spotify Account Data/StreamingHistory_podcast_0.json", json!([{"endTime": "2026-03-01 12:00", "podcastName": "Soil", "episodeName": "Loam", "msPlayed": 900_000}]).to_string()),
            ("Spotify Account Data/YourLibrary.json", json!({"tracks": [{"artist": "Moss Trio", "album": "Ferns", "track": "Rain", "uri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC"}], "albums": [], "shows": []}).to_string()),
            ("Spotify Account Data/Playlist1.json", json!({"playlists": [{"name": "Slow 🌧", "lastModifiedDate": "2026-03-01", "items": songs}]}).to_string()),
            ("Spotify Extended Streaming History/Streaming_History_Audio_2025-2026_0.json", json!([long("Rain", "2026-03-01T12:00:41Z"), long("Rain", "2025-03-01T12:00:41Z")]).to_string()),
        ])
    };
    let song = json!({"track": {"trackName": "Rain", "artistName": "Moss Trio", "albumName": "Ferns", "trackUri": "spotify:track:4uLU6hMCjMI75M1A2tKUQC"}, "episode": null, "localTrack": null, "addedDate": "2026-03-01"});
    let two = json!([song, {"track": {"trackName": "Fog", "artistName": "Moss Trio"}, "addedDate": "2026-03-01"}]);
    let (s, _) = rounds(&of(short("Old", "2026-02-02 12:10", 60_000), json!([song])), &of(short("New", "2026-03-02 12:10", 60_000), two), &["New", "Slow 🌧"], &["Old"]);
    let f = s.titled("Rain");
    assert_eq!((f.kind, f.uses, f.author.as_str(), f.starred, f.open.as_str()), (Some(Kind::Audio), 3, "Moss Trio", true, "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"));
    assert_eq!((words(s.titled("Slow 🌧")).as_str(), s.titled("Loam").place.as_str()), ("Moss Trio – Rain", "Spotify / Podcasts"));
    assert!(!s.tray.items.values().any(|f| f.title == "Skipped"));
}

#[test]
fn netflix() {
    let of = |more: &str| {
        files([
            ("CONTENT_INTERACTION/ViewingActivity.csv", format!("Profile Name,Start Time,Duration,Attributes,Title,Supplemental Video Type,Device Type,Bookmark,Latest Bookmark,Country\nAna,2026-03-01 12:00:00,00:42:10,,Mosses: Season 1: Rain (Episode 1),,TV,00:42:10,Not latest view,DE\nAna,2026-02-01 12:00:00,00:40:10,,Mosses: Season 1: Rain (Episode 1),,TV,00:42:10,Not latest view,DE\nAna,2026-03-01 12:00:00,00:00:10,,Ferns,,TV,,,DE\nAna,2026-03-01 11:00:00,00:01:30,,Ferns: Trailer,TRAILER,TV,,,DE\n{more}")),
            ("CONTENT_INTERACTION/MyList.csv", "Profile Name,Title Name,Country,Utc Title Add Date\nAna,Lichen 🍄,DE,2026-03-01\n".into()),
        ])
    };
    let (s, _) = rounds(&of("Bo,2026-02-01 12:00:00,01:30:00,,Old,,TV,,,DE\n"), &of("Bo,2026-03-02 12:00:00,01:30:00,,Newer,,TV,,,DE\n"), &["Newer"], &["Old"]);
    let f = s.titled("Mosses");
    assert_eq!((f.kind, f.uses, f.used, f.place.as_str(), f.open.as_str()), (Some(Kind::Video), 2, Some(T), "Netflix / Ana", "https://www.netflix.com/search?q=Mosses"));
    assert!(s.titled("Lichen 🍄").starred && !s.tray.items.values().any(|f| f.title.starts_with("Ferns")));
    // the list from the page "Viewing activity": the days say that the month is in the middle
    let (s, _) = rounds(&files([("NetflixViewingHistory.csv", "Title,Date\n\"Rain, again\",01/03/26\nFog,14/02/26\n".into())]), &files([("NetflixViewingHistory.csv", "Title,Date\nשלג,15/03/26\n\"Rain, again\",01/03/26\n".into())]), &["שלג"], &["Fog"]);
    let day = jiff::Timestamp::from_millisecond(s.titled("Rain, again").used.unwrap()).unwrap().to_zoned(jiff::tz::TimeZone::system());
    assert_eq!((day.month(), day.day()), (3, 1));
}

#[test]
fn letterboxd() {
    let of = |more: &str, review: &str| {
        files([
            ("watched.csv", format!("Date,Name,Year,Letterboxd URI\n2026-03-01,Rain,1999,https://boxd.it/a\n{more}")),
            ("ratings.csv", "Date,Name,Year,Letterboxd URI,Rating\n2026-03-01,Rain,1999,https://boxd.it/a,4.5\n".into()),
            ("diary.csv", "Date,Name,Year,Letterboxd URI,Rating,Rewatch,Tags,Watched Date\n2026-03-01,Rain,1999,https://boxd.it/d1,4.5,,\"home, winter\",2026-02-28\n2025-03-01,Rain,1999,https://boxd.it/d2,3,,,2025-02-28\n".into()),
            ("reviews.csv", format!("Date,Name,Year,Letterboxd URI,Rating,Rewatch,Review,Tags,Watched Date\n2026-03-01,Rain,1999,https://boxd.it/d1,4.5,,\"{review}\",,2026-02-28\n")),
            ("watchlist.csv", "Date,Name,Year,Letterboxd URI\n2026-03-01,Fog 🌫,2001,https://boxd.it/f\n".into()),
            ("likes/films.csv", "Date,Name,Year,Letterboxd URI\n2026-03-01,Rain,1999,https://boxd.it/a\n".into()),
            ("lists/wet-films.csv", "Letterboxd list export v7\nDate,Name,Tags,URL,Description\n2026-03-01,Wet films,,https://boxd.it/l,\"All, wet\"\n\nPosition,Name,Year,URL,Description\n1,Rain,1999,https://boxd.it/a,the best\n2,Fog,2001,https://boxd.it/f,\n".into()),
            ("deleted/diary.csv", "Date,Name,Year,Letterboxd URI,Rating,Rewatch,Tags,Watched Date\n2026-03-01,Deleted,1999,https://boxd.it/x,,,,\n".into()),
        ])
    };
    let (s, _) = rounds(&of("2026-01-01,Old,1950,https://boxd.it/o\n", "So <b>wet</b>"), &of("2026-03-05,雨,1951,https://boxd.it/n\n", "So <b>wet</b>"), &["雨 (1951)"], &["Old (1950)"]);
    let f = s.titled("Rain (1999)");
    assert_eq!((f.kind, f.uses, f.starred, f.open.as_str(), f.extra["rating"].as_f64()), (Some(Kind::Video), 2, true, "https://boxd.it/a", Some(4.5)));
    assert_eq!(words(f), "Rain (1999)\nMy rating: 4.5 of 5\nSo wet\nTags: home, winter");
    assert_eq!(s.titled("Fog 🌫").place, "Letterboxd / Watchlist");
    assert_eq!((words(s.titled("Wet films")).as_str(), s.titled("Wet films").open.as_str()), ("All, wet\n1. Rain (1999): the best\n2. Fog (2001)", "https://boxd.it/l"));
    assert!(!s.tray.items.values().any(|f| f.title.starts_with("Deleted")));
}

#[test]
fn goodreads_and_pocket() {
    let of = |more: &str| files([("goodreads_library_export.csv", format!("Book Id,Title,Author,Author l-f,Additional Authors,ISBN,ISBN13,My Rating,Average Rating,Publisher,Binding,Number of Pages,Year Published,Original Publication Year,Date Read,Date Added,Bookshelves,Bookshelves with positions,Exclusive Shelf,My Review,Spoiler,Private Notes,Read Count,Owned Copies\n42,\"Moss, a life\",Bo  Chen,\"Chen, Bo\",Cy Day,\"=\"\"0123456789\"\"\",\"=\"\"9780123456786\"\"\",5,4.1,Kew,Paperback,200,2020,2019,2026/03/01,2026/02/01,nature,nature (#1),read,\"Lovely<br/>green\",,,1,0\n{more}"))]);
    let (s, _) = rounds(&of("43,Old,X Y,,,,,0,,,,,,,,2026/02/01,to-read,,to-read,,,,0,0\n"), &of("44,شجرة,X Y,,,,,0,,,,,,,,2026/02/01,to-read,,to-read,,,,0,0\n"), &["شجرة"], &["Old"]);
    let f = s.titled("Moss, a life");
    assert_eq!((f.kind, f.author.as_str(), f.place.as_str(), f.open.as_str(), f.uses, f.people.len()), (Some(Kind::Document), "Bo Chen", "Goodreads / read", "https://www.goodreads.com/book/show/42", 1, 2));
    assert_eq!(words(f), "Moss, a life\nBo Chen, Cy Day\nMy rating: 5 of 5\nLovely\ngreen\nShelves: nature\nKew, 2020\nISBN 9780123456786");

    let of = |more: &str| files([("part_000000.csv", format!("title,url,time_added,tags,status\n\"Ferns, again\",https://example.org/f?utm_source=pocket,{},green|slow,archive\n{more}", T / 1000))]);
    let (s, _) = rounds(&of("Old,https://example.org/o,1772366400,,unread\n"), &of("חדש,https://example.org/n,1772366400,,unread\n"), &["חדש"], &["Old"]);
    let f = s.titled("Ferns, again");
    assert_eq!((f.kind, f.place.as_str(), f.created, words(f).as_str()), (Some(Kind::Bookmark), "Pocket / Archive", Some(T), "Tags: green, slow"));
    assert!(!f.open.contains("utm_source"));
    let old = files([("ril_export.html", format!("<!DOCTYPE html><html><head><title>Pocket Export</title></head><body><h1>Unread</h1><ul><li><a href=\"https://example.org/f\" time_added=\"{}\" tags=\"green\">Ferns</a></li></ul><h1>Read Archive</h1><ul><li><a href=\"https://example.org/m\" time_added=\"1\" tags=\"\">Moss</a></li></ul></body></html>", T / 1000))]);
    let h = Home::new();
    h.write("dl/p.zip", pack(&old));
    let mut s = Shelf::default();
    s.read(&*h.reader("downloads"), &how(json!("~/dl")));
    assert_eq!((s.titled("Ferns").place.as_str(), s.titled("Ferns").created, s.titled("Moss").place.as_str()), ("Pocket", Some(T), "Pocket / Archive"));
}

#[test]
fn evernote() {
    use base64::Engine;
    let picture = base64::engine::general_purpose::STANDARD.encode(png(13));
    let note = |title: &str, at: &str, body: &str, more: &str| format!("<note><title>{title}</title><created>{at}</created><updated>20260301T130000Z</updated><tag>garden</tag><note-attributes><source-url>https://example.org/s</source-url><author>\n  Ana\n</author></note-attributes><content><![CDATA[<?xml version=\"1.0\"?><!DOCTYPE en-note SYSTEM \"x\"><en-note>{body}</en-note>]]></content>{more}</note>");
    let of = |more: &str, last: &str| {
        let first = note("Ferns &amp; moss 🌿", "20260301T120000Z", "<div>To buy</div><ul><li><div>sand</div></li></ul><div><en-todo checked=\"true\"/>bark</div><div><en-todo checked=\"false\"/>pots</div><ul style=\"--en-todo:true;\"><li style=\"--en-checked:true;\"><div>seeds</div></li><li style=\"--en-checked:false;\"><div>a spade</div></li></ul><en-crypt cipher=\"AES\">c2VjcmV0</en-crypt><en-media hash=\"x\" type=\"image/png\"/>", &format!("<task><title>Water them</title><taskStatus>completed</taskStatus></task><task><title>Buy a pot</title><taskStatus>open</taskStatus></task><resource><data encoding=\"base64\">\n{}\n{}\n</data><mime>image/png</mime><resource-attributes><file-name>fern.png</file-name></resource-attributes></resource><resource><data encoding=\"base64\">JVBERi0x</data><mime>application/pdf</mime><resource-attributes><file-name>care.pdf</file-name></resource-attributes></resource>", &picture[..20], &picture[20..]));
        files([("Garden.enex", format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE en-export SYSTEM \"http://xml.evernote.com/pub/evernote-export4.dtd\">\n<en-export export-date=\"20260302T120000Z\" application=\"Evernote\" version=\"10\">{first}{}{}</en-export>", note("Changing", "20260301T120100Z", last, ""), more))])
    };
    let (s, _) = rounds(&of(&note("Old", "20260201T120000Z", "x", ""), "before"), &of(&note("", "20260302T120000Z", "חדש", ""), "after"), &["Changing", "Untitled"], &["Old"]);
    let f = s.titled("Ferns & moss 🌿");
    assert_eq!((f.kind, f.place.as_str(), f.created, f.author.as_str(), pictures(f).len()), (Some(Kind::Note), "Evernote / Garden", Some(T), "Ana", 1));
    assert_eq!(words(f), "To buy\n\n- sand\n\n[x] bark\n[ ] pots\n\n- [x] seeds\n- [ ] a spade\n--\n- [x] Water them\n- [ ] Buy a pot\n--\nTags: garden\n--\n[care.pdf]\n--\ninside care.pdf: application/pdf, 6 bytes");
}

#[test]
fn notion() {
    let (a, b, c, d) = ("0f3a0f3a0f3a0f3a0f3a0f3a0f3a0f3a", "1f3a0f3a0f3a0f3a0f3a0f3a0f3a0f3a", "2f3a0f3a0f3a0f3a0f3a0f3a0f3a0f3a", "3f3a0f3a0f3a0f3a0f3a0f3a0f3a0f3a");
    let of = |id: &str, name: &str, page: &str| {
        let mut f = vec![(format!("Garden {a}.md"), "# Garden 🌿\n\nCreated time: March 1, 2026 12:00 PM\n\nAll beds.\n\n![the fern](Garden/big%20fern.png)\n".as_bytes().to_vec())];
        f.push(("Garden/big fern.png".into(), png(14)));
        f.push((format!("Garden/Beds {b}.md"), page.as_bytes().to_vec()));
        f.push((format!("Garden/Plants {c}.csv"), b"Name,Water\nFern,often\n".to_vec()));
        f.push((format!("Garden/Plants {c}_all.csv"), "\u{feff}Name,Water\nFern,often\nCactus,never\n".as_bytes().to_vec()));
        f.push((format!("{name} {id}.html"), format!("<html><head><title>{name}</title></head><body><h1>{name}</h1><ul class=\"to-do-list\"><li><div class=\"checkbox checkbox-on\"></div> <span>Sow</span></li></ul><p>On the web</p></body></html>").into_bytes()));
        // Notion packs the parts of an export into an archive around them
        vec![("Export-0f3a-Part-1.zip".to_string(), pack(&f))]
    };
    let (s, _) = rounds(&of(d, "Old", "# Beds\n\nthree\n"), &of("4f3a0f3a0f3a0f3a0f3a0f3a0f3a0f3a", "חדש", "# Beds\n\nfour\n"), &["Beds", "חדש"], &["Old"]);
    let f = s.titled("Garden 🌿");
    assert_eq!((f.kind, f.place.as_str(), f.open.as_str(), pictures(f).len()), (Some(Kind::Note), "Notion", format!("https://www.notion.so/{a}").as_str(), 1));
    assert!(f.created.is_some() && words(f).contains("All beds.") && !words(f).contains("fern.png"));
    assert_eq!((words(s.titled("Beds")).as_str(), s.titled("Beds").place.as_str()), ("# Beds\n\nthree", "Notion / Garden"));
    assert_eq!((s.titled("Plants").kind, words(s.titled("Plants")).as_str()), (Some(Kind::Sheet), "Name,Water\nFern,often\nCactus,never"));
    assert!(words(s.titled("Old")).contains("- [x] Sow\n\nOn the web"));
}

#[test]
fn dayone() {
    let entry = |id: &str, s: &str| json!({"uuid": id, "creationDate": "2026-03-01T12:00:00Z", "modifiedDate": "2026-03-01T13:00:00Z", "text": s, "tags": ["garden"], "starred": true, "location": {"placeName": "Kew", "localityName": "London", "country": "UK"}, "photos": [{"identifier": "P1", "md5": "aa11", "type": "jpeg"}]});
    let of = |all: Value| {
        let mut f = files([("Journal.json", json!({"metadata": {"version": "1.0"}, "entries": all}).to_string())]);
        f.push(("photos/aa11.jpeg".into(), png(15)));
        f
    };
    let (s, _) = rounds(&of(json!([entry("E1", "# Ferns 🌿\n\nGreen\\. Very\\!\n![](dayone-moment://P1)"), entry("E2", "Old")])), &of(json!([entry("E1", "# Ferns 🌿\n\nGreen\\. Very\\!\n![](dayone-moment://P1)"), entry("E3", "יום")])), &["יום"], &["Old"]);
    let f = s.titled("Ferns 🌿");
    assert_eq!((f.kind, f.place.as_str(), f.created, f.starred, pictures(f).len(), f.open.as_str()), (Some(Kind::Note), "Day One / Journal", Some(T), true, 1, "dayone://view?entryId=E1"));
    assert_eq!(words(f), "# Ferns 🌿\n\nGreen. Very!\n--\nKew, London, UK\nTags: garden");
}

/// The page Google gives when nobody asks for JSON.
#[test]
fn google_activity_as_a_page() {
    let of = |s: &str| {
        let style = format!("<style>.mdl-x{{}}{}</style>", " ".repeat(30_000));
        files([("Takeout/My Activity/Search/MyActivity.html", format!("<html><head><title>My Activity History</title>{style}</head><body><div class=\"mdl-grid\"><div class=\"outer-cell mdl-cell mdl-cell--12-col mdl-shadow--2dp\"><div class=\"mdl-grid\"><div class=\"header-cell mdl-cell mdl-cell--12-col\"><p class=\"mdl-typography--title\">Search<br></p></div><div class=\"content-cell mdl-cell mdl-cell--6-col mdl-typography--body-1\">Searched for&nbsp;<a href=\"https://www.google.com/search?q={s}\">{s}</a><br>Mar 1, 2026, 12:00:00\u{202f}PM UTC<br></div></div></div></div></body></html>"))])
    };
    let (s, _) = rounds(&of("fern"), &of("moss"), &["Searches on Google, 1 Mar 2026"], &[]);
    assert_eq!((words(s.titled("Searches")).as_str(), s.titled("Searches").created), ("fern", Some(T)));
}

#[test]
fn what_the_user_names_and_what_goes_wrong() {
    let h = Home::new();
    let r = h.reader("downloads");
    let mut s = Shelf::default();
    let e = s.round(|s| r.read(&AppSource::default(), s)).unwrap_err().to_string();
    assert!(e.starts_with("Choose the folder"), "{e}");
    let e = s.round(|s| r.read(&how(json!("~/nowhere")), s)).unwrap_err().to_string();
    assert!(e.contains("not there") && !e.contains("nowhere"), "{e}");

    let journal = |id: &str, s: &str| pack(&files([("J.json", json!({"metadata": {}, "entries": [{"uuid": id, "creationDate": "2026-03-01T12:00:00Z", "text": s}]}).to_string())]));
    let talks = |s: &str| pack(&files([("conversations.json", json!([{"uuid": "c1", "name": s, "created_at": "2026-03-01T12:00:00Z", "chat_messages": [{"uuid": "m", "sender": "human", "text": "hi", "content": []}]}]).to_string())]));
    h.write("a/j.zip", journal("E1", "One"));
    h.write("drive/c.zip", talks("Two"));
    h.write("a/holiday.zip", pack(&files([("notes.txt", "nothing Crowler knows".into())])));
    // a list of places, one of them a single archive; one inside another is not read twice
    let list = how(json!(["~/a", "~/a/j.zip", "~/drive/c.zip"]));
    assert_eq!(s.read(&*r, &list), Done::Whole);
    assert_eq!((s.names(), s.tray.warnings.len()), (vec!["claude chats:c1", "dayone entries:E1"], 0));
    s.quiet(&*r, &list);

    // a drive that is not plugged in: what came from it stays
    std::fs::rename(h.path("drive/c.zip"), h.path("away.zip")).unwrap();
    s.read(&*r, &list);
    assert_eq!((s.names().len(), s.gone.len(), s.tray.warnings.len()), (2, 0, 1));
    std::fs::rename(h.path("away.zip"), h.path("drive/c.zip")).unwrap();
    s.quiet(&*r, &list);

    // an archive cut short, as a stopped download leaves it
    let whole = journal("E1", "One");
    h.write("a/j.zip", &whole[..whole.len() / 2]);
    s.read(&*r, &list);
    assert_eq!((s.names().len(), s.tray.warnings.len()), (2, 1));
    assert!(s.tray.warnings[0].starts_with("j.zip could not be opened: "), "{:?}", s.tray.warnings);
    // a file in it that is damaged: what was read before stays, and the rest is read
    h.write("a/j.zip", pack(&files([("J.json", format!("{{\"metadata\": {{}}, \"entries\": [{}, {{\"uuid\":", json!({"uuid": "E2", "creationDate": "2026-03-01T12:00:00Z", "text": "New"})))])));
    s.read(&*r, &list);
    assert_eq!((s.names(), s.tray.warnings.len()), (vec!["claude chats:c1", "dayone entries:E1", "dayone entries:E2"], 1));
    h.write("a/j.zip", journal("E2", "New"));
    s.read(&*r, &list);
    s.did(&[], &["dayone entries:E1"]);

    // left out by name
    s.read(&*r, &AppSource { skip: vec!["claude".into()], ..list.clone() });
    s.did(&[], &["claude chats:c1"]);
    // a folder with nothing in it that Crowler knows says so
    h.write("other/list.txt", "x");
    let mut s = Shelf::default();
    s.read(&*r, &how(json!("~/other")));
    assert!(s.names().is_empty() && s.tray.warnings.len() == 1);
}

/// A download split over several archives, as Google and Instagram do with large ones: the picture is in another one
/// than what is said about it.
#[test]
fn parts_of_one_download_belong_together() {
    let h = Home::new();
    h.write("dl/takeout-20260301T120000Z-001.zip", pack(&files([("Takeout/Google Photos/Hills/IMG_1.jpg.supplemental-metadata.json", json!({"title": "IMG_1.jpg", "description": "the summit", "photoTakenTime": {"timestamp": "1772366400"}, "url": "https://photos.google.com/photo/P1"}).to_string())])));
    h.write("dl/takeout-20260301T120000Z-002.zip", pack(&vec![("Takeout/Google Photos/Hills/IMG_1.jpg".to_string(), png(16))]));
    let mut s = Shelf::default();
    s.read(&*h.reader("downloads"), &how(json!("~/dl")));
    assert_eq!((s.tray.items.len(), pictures(s.titled("the summit")).len()), (1, 1));
}

/// A film in an archive is named and never opened, and a long list is read as a stream.
#[test]
fn large_archives() {
    let h = Home::new();
    let many: Vec<Value> = (0..30_000).map(|n| json!({"uuid": format!("E{n:05}"), "creationDate": "2026-03-01T12:00:00Z", "text": format!("Entry number {n} {}", "word ".repeat(30))})).collect();
    let mut all = files([
        ("Takeout/Google Photos/Hills/film.mp4.supplemental-metadata.json", json!({"title": "film.mp4", "description": "", "photoTakenTime": {"timestamp": "1772366400"}, "url": "https://photos.google.com/photo/V1"}).to_string()),
    ]);
    all.push(("Takeout/Google Photos/Hills/film.mp4".into(), vec![7; 80 << 20]));
    h.write("dl/takeout.zip", pack_as(&all, CompressionMethod::Stored));
    h.write("dl/journal.zip", pack(&files([("J.json", json!({"metadata": {}, "entries": many}).to_string())])));
    let (r, how, mut s) = (h.reader("downloads"), how(json!("~/dl")), Shelf::default());
    let start = std::time::Instant::now();
    s.read(&*r, &how);
    assert_eq!((s.tray.items.len(), s.titled("film.mp4").kind), (30_001, Some(Kind::Video)));
    assert!(pictures(s.titled("film.mp4")).is_empty());
    // without a change, only the list of files is looked at
    let again = std::time::Instant::now();
    s.quiet(&*r, &how);
    eprintln!("first {:?}, again {:?}", again - start, again.elapsed());
}
