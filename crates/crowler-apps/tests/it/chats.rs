use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Sink};
use crowler_core::{Kind, Part};
use serde_json::json;

use crate::kit::*;

/// A styled text as Messages keeps it, the words after their length.
fn styled(words: &str) -> Vec<u8> {
    let mut b = b"\x04\x0bstreamtyped\x81\xe8\x03\x84\x01@\x84\x84\x84\x12NSAttributedString\x00\x84\x84\x08NSObject\x00\x85\x92\x84\x84\x84\x08NSString\x01\x94\x84\x01+".to_vec();
    match words.len() {
        n if n < 0x80 => b.push(n as u8),
        n => {
            b.push(0x81);
            b.extend((n as u16).to_le_bytes());
        }
    }
    b.extend(words.as_bytes());
    b.extend(b"\x86\x84\x02iI\x01\x05\x92\x84\x84\x84\x0cNSDictionary\x00\x94\x84\x01i\x01\x92\x84\x96\x96\x1d__kIMMessagePartAttributeName\x86");
    b
}

const NS: i64 = 1_000_000_000;

fn messages_home() -> (Home, rusqlite::Connection) {
    let h = Home::new();
    let c = h.db(
        "Library/Messages/chat.db",
        "CREATE TABLE handle(ROWID INTEGER PRIMARY KEY, id TEXT);
         CREATE TABLE chat(ROWID INTEGER PRIMARY KEY, guid TEXT, style INTEGER, chat_identifier TEXT, display_name TEXT);
         CREATE TABLE chat_handle_join(chat_id INTEGER, handle_id INTEGER); CREATE TABLE chat_message_join(chat_id INTEGER, message_id INTEGER);
         CREATE TABLE message(ROWID INTEGER PRIMARY KEY, guid TEXT, text TEXT, attributedBody BLOB, handle_id INTEGER, date INTEGER, is_from_me INTEGER, item_type INTEGER DEFAULT 0, associated_message_type INTEGER DEFAULT 0, date_edited INTEGER DEFAULT 0, date_retracted INTEGER DEFAULT 0);
         CREATE TABLE attachment(ROWID INTEGER PRIMARY KEY, filename TEXT, transfer_name TEXT, mime_type TEXT, is_sticker INTEGER DEFAULT 0); CREATE TABLE message_attachment_join(message_id INTEGER, attachment_id INTEGER);
         INSERT INTO handle VALUES (1, '+4915112345678'), (2, 'bo@x.org');
         INSERT INTO chat VALUES (1, 'iMessage;-;+4915112345678', 45, '+4915112345678', ''), (2, 'iMessage;+;chat99', 43, 'chat99', 'Weekend 🏕');
         INSERT INTO chat_handle_join VALUES (1, 1), (2, 1), (2, 2);",
    );
    h.db(
        "Library/Application Support/AddressBook/AddressBook-v22.abcddb",
        "CREATE TABLE ZABCDRECORD(Z_PK INTEGER PRIMARY KEY, ZFIRSTNAME TEXT, ZLASTNAME TEXT, ZORGANIZATION TEXT); CREATE TABLE ZABCDPHONENUMBER(ZOWNER INT, ZFULLNUMBER TEXT); CREATE TABLE ZABCDEMAILADDRESS(ZOWNER INT, ZADDRESS TEXT);
         INSERT INTO ZABCDRECORD VALUES (1, 'Ana', 'Li', NULL); INSERT INTO ZABCDPHONENUMBER VALUES (1, '0151 1234 5678');",
    );
    let say = |id: i64, chat: i64, text: Option<&str>, body: Option<Vec<u8>>, handle: i64, at: i64, me: i64, tap: i64| {
        c.execute("INSERT INTO message(ROWID, guid, text, attributedBody, handle_id, date, is_from_me, associated_message_type) VALUES (?1, 'g' || ?1, ?2, ?3, ?4, ?5, ?6, ?7)", rusqlite::params![id, text, body, handle, at, me, tap]).unwrap();
        c.execute("INSERT INTO chat_message_join VALUES (?1, ?2)", [chat, id]).unwrap();
    };
    let long = "é".repeat(200);
    say(1, 1, Some("Dinner?"), None, 1, A * NS, 0, 0);
    say(2, 1, None, Some(styled("Yes, at 7 😋 مرحبا")), 0, (A + 60) * NS, 1, 0);
    say(3, 1, Some("Loved “Yes, at 7”"), None, 1, (A + 61) * NS, 0, 2000);
    say(4, 1, None, Some(styled("\u{fffc}")), 1, (A + 90) * NS, 0, 0);
    say(5, 2, None, Some(styled(&long)), 2, (A + 10) * NS, 0, 0);
    h.write("Library/Messages/Attachments/a/pic.heic", "x");
    c.execute_batch("INSERT INTO attachment VALUES (1, '~/Library/Messages/Attachments/a/pic.heic', 'pic.heic', 'image/heic', 0), (2, '~/Library/Messages/Attachments/b/menu.pdf', 'menu.pdf', 'application/pdf', 0); INSERT INTO message_attachment_join VALUES (4, 1), (4, 2);").unwrap();
    (h, c)
}

#[test]
fn messages_with_styled_words_names_and_pictures() {
    let (h, c) = messages_home();
    let (r, how, mut s) = (h.reader("messages"), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready);
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!(s.tray.warnings, Vec::<String>::new());
    let f = s.get("iMessage;-;+4915112345678:g1");
    assert_eq!((f.kind, f.title.as_str(), words(f).as_str()), (Some(Kind::Message), "Ana Li", "Ana Li: Dinner?\nMe: Yes, at 7 😋 مرحبا\nAna Li: [menu.pdf]"));
    assert_eq!((f.created, f.modified, pictures(f), f.author.as_str(), f.open.as_str()), (Some(T), Some(T + 90_000), vec!["pic.heic".to_string()], "Ana Li", "imessage://+4915112345678"));
    let g = s.get("iMessage;+;chat99:g5");
    assert_eq!((g.title.as_str(), g.people.join(", "), words(g).chars().count()), ("Weekend 🏕", "Ana Li, bo@x.org".into(), 210));
    s.quiet(&*r, &how);

    // a new one: only that chat is looked at, and only its last window changes
    c.execute_batch(&format!("INSERT INTO message(ROWID, guid, text, handle_id, date, is_from_me) VALUES (6, 'g6', 'late', 1, {}, 0); INSERT INTO chat_message_join VALUES (1, 6)", (A + 86_400) * NS)).unwrap();
    assert_eq!(s.read(&*r, &how), Done::Part);
    s.did(&["iMessage;-;+4915112345678:g6"], &[]);
    // one edited, one taken back, a chat deleted
    c.execute("UPDATE message SET text = 'Supper?', date_edited = 7 WHERE ROWID = 1", []).unwrap();
    c.execute_batch("UPDATE message SET date_retracted = 5, text = NULL WHERE ROWID = 6; DELETE FROM chat_message_join WHERE chat_id = 2").unwrap();
    s.read(&*r, &how);
    s.did(&["iMessage;-;+4915112345678:g1"], &["iMessage;+;chat99:g5", "iMessage;-;+4915112345678:g6"]);
    // a chat left out by name
    s.read(&*r, &AppSource { skip: vec!["ana li".into()], ..Default::default() });
    assert!(s.names().is_empty());
}

#[test]
fn messages_stopped_half_way_go_on_the_next_time() {
    let (h, _c) = messages_home();
    let (r, mut s) = (h.reader("messages"), Shelf::default());
    s.tray.most = Some(1);
    assert_eq!(s.read(&*r, &AppSource::default()), Done::Part);
    assert_eq!(s.names().len(), 1);
    s.tray.most = None;
    s.read(&*r, &AppSource::default());
    assert_eq!((s.put.len(), s.names().len(), s.gone.len()), (1, 2, 0));
}

#[test]
fn messages_of_an_older_macos() {
    let h = Home::new();
    // seconds instead of nanoseconds, and none of the newer columns
    h.db(
        "Library/Messages/chat.db",
        &format!(
            "CREATE TABLE handle(ROWID INTEGER PRIMARY KEY, id TEXT); CREATE TABLE chat(ROWID INTEGER PRIMARY KEY, guid TEXT, chat_identifier TEXT); CREATE TABLE chat_handle_join(chat_id INT, handle_id INT); CREATE TABLE chat_message_join(chat_id INT, message_id INT);
             CREATE TABLE message(ROWID INTEGER PRIMARY KEY, guid TEXT, text TEXT, handle_id INT, date INT, is_from_me INT); CREATE TABLE attachment(ROWID INTEGER PRIMARY KEY, filename TEXT, transfer_name TEXT, mime_type TEXT); CREATE TABLE message_attachment_join(message_id INT, attachment_id INT);
             INSERT INTO handle VALUES (1, 'cy@x.org'); INSERT INTO chat VALUES (1, 'c1', 'cy@x.org'); INSERT INTO chat_handle_join VALUES (1, 1); INSERT INTO chat_message_join VALUES (1, 1); INSERT INTO message VALUES (1, 'g1', 'hi', 1, {A}, 0);"
        ),
    );
    let mut s = Shelf::default();
    s.read(&*h.reader("messages"), &AppSource::default());
    assert_eq!((s.get("c1:g1").title.as_str(), s.get("c1:g1").created), ("cy@x.org", Some(T)));
}

#[test]
fn whatsapp() {
    let h = Home::new();
    let dir = "Library/Group Containers/group.net.whatsapp.WhatsApp.shared";
    let c = h.db(
        &format!("{dir}/ChatStorage.sqlite"),
        &format!(
            "CREATE TABLE ZWACHATSESSION(Z_PK INTEGER PRIMARY KEY, ZCONTACTJID TEXT, ZPARTNERNAME TEXT, ZSESSIONTYPE INT);
             CREATE TABLE ZWAGROUPMEMBER(Z_PK INTEGER PRIMARY KEY, ZCHATSESSION INT, ZMEMBERJID TEXT, ZCONTACTNAME TEXT);
             CREATE TABLE ZWAMEDIAITEM(Z_PK INTEGER PRIMARY KEY, ZMEDIALOCALPATH TEXT, ZTITLE TEXT, ZVCARDNAME TEXT);
             CREATE TABLE ZWAMESSAGE(Z_PK INTEGER PRIMARY KEY, ZSTANZAID TEXT, ZCHATSESSION INT, ZISFROMME INT, ZGROUPMEMBER INT, ZMESSAGEDATE REAL, ZTEXT TEXT, ZMESSAGETYPE INT, ZSTARRED INT, ZMEDIAITEM INT);
             INSERT INTO ZWACHATSESSION VALUES (1, '4915112345678@s.whatsapp.net', '+49 151 12345678', 0), (2, '123-456@g.us', 'Flat 12', 1), (3, 'status@broadcast', '', 3), (4, '77@s.whatsapp.net', 'Plumber', 0);
             INSERT INTO ZWAGROUPMEMBER VALUES (1, 2, '4915112345678@s.whatsapp.net', NULL), (2, 2, '555001@lid', 'Bo'), (3, 2, '900@lid', NULL);
             INSERT INTO ZWAMEDIAITEM VALUES (1, 'Media/a/b/pic.jpg', 'the leak', NULL), (2, 'Media/a/b/gone.jpg', NULL, NULL), (3, NULL, 'lease.pdf', NULL);
             INSERT INTO ZWAMESSAGE VALUES (1, 's1', 2, 0, 1, {A}, 'The sink leaks 💧', 0, 0, NULL), (2, 's2', 2, 0, 2, {A} + 5, NULL, 1, 1, 1), (3, 's3', 2, 1, NULL, {A} + 9, 'coming', 0, 0, NULL),
                                            (4, 's4', 2, 0, 3, {A} + 10, NULL, 1, 0, 2), (5, 's5', 2, 0, 3, {A} + 11, 'x', 6, 0, NULL), (6, 's6', 2, 0, 3, {A} + 12, NULL, 8, 0, 3),
                                            (7, 's7', 1, 1, NULL, {A}, 'hello', 0, 0, NULL), (8, 's8', 3, 0, NULL, {A}, 'my status', 0, 0, NULL), (9, 's9', 4, 0, NULL, {A}, NULL, 14, 0, NULL);"
        ),
    );
    h.db(&format!("{dir}/ContactsV2.sqlite"), "CREATE TABLE ZWAADDRESSBOOKCONTACT(ZWHATSAPPID TEXT, ZFULLNAME TEXT); INSERT INTO ZWAADDRESSBOOKCONTACT VALUES ('4915112345678@s.whatsapp.net', 'Ana Li')");
    h.db(&format!("{dir}/LID.sqlite"), "CREATE TABLE ZWAPHONENUMBERLIDPAIR(ZLID TEXT, ZPHONENUMBER TEXT); INSERT INTO ZWAPHONENUMBERLIDPAIR VALUES ('900', '4915112345678')");
    h.write(&format!("{dir}/Message/Media/a/b/pic.jpg"), "x");
    let (r, how, mut s) = (h.reader("whatsapp"), AppSource::default(), Shelf::default());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!(s.names(), ["123-456@g.us:s1", "4915112345678@s.whatsapp.net:s7"]);
    let f = s.get("123-456@g.us:s1");
    assert_eq!((f.title.as_str(), f.starred, f.people.join(", "), pictures(f)), ("Flat 12", true, "Ana Li, Bo".into(), vec!["pic.jpg".to_string()]));
    assert_eq!(words(f), "Ana Li: The sink leaks 💧\nMe: coming\nAna Li: [picture]\nAna Li: [file: lease.pdf]");
    assert!(f.parts.iter().any(|p| matches!(p, Part::Picture { words, .. } if words == "Bo: the leak")));
    let p = s.get("4915112345678@s.whatsapp.net:s7");
    assert_eq!((p.title.as_str(), p.author.as_str(), p.open.as_str()), ("Ana Li", "Ana Li", "whatsapp://send?phone=4915112345678"));
    s.quiet(&*r, &how);
    // one more, after a night
    c.execute_batch(&format!("INSERT INTO ZWAMESSAGE VALUES (10, 's10', 1, 0, NULL, {A} + 86400, 'good morning', 0, 0, NULL)")).unwrap();
    s.read(&*r, &how);
    s.did(&["4915112345678@s.whatsapp.net:s10"], &[]);
    c.execute_batch("DELETE FROM ZWAMESSAGE WHERE Z_PK = 10").unwrap();
    s.read(&*r, &how);
    s.did(&[], &["4915112345678@s.whatsapp.net:s10"]);
    // an edit keeps the number of messages; a chat can go
    c.execute_batch("UPDATE ZWAMESSAGE SET ZTEXT = 'The sink leaks again' WHERE Z_PK = 1; DELETE FROM ZWAMESSAGE WHERE Z_PK = 7").unwrap();
    s.read(&*r, &how);
    s.did(&["123-456@g.us:s1"], &["4915112345678@s.whatsapp.net:s7"]);
}

#[test]
fn telegram_export() {
    let h = Home::new();
    let export = |last: &str| {
        // who the user is comes first in the file, before any chat
        format!("{{\"personal_information\": {{\"user_id\": 7}}, \"chats\": {}}}", json!({"list": [
            {"name": "Ana", "type": "personal_chat", "id": 11, "messages": [
                {"id": 1, "type": "message", "date": "2026-03-01T12:00:00", "date_unixtime": "1772366400", "from": "Ana", "from_id": "user11", "text": ["see ", {"type": "link", "text": "https://x.org"}]},
                {"id": 2, "type": "message", "date_unixtime": "1772366410", "from": "Robin", "from_id": "user7", "text": last},
                {"id": 3, "type": "service", "date_unixtime": "1772366411", "action": "phone_call"},
                {"id": 4, "type": "message", "date_unixtime": "1772366412", "from": "Ana", "from_id": "user11", "photo": "photos/p.jpg", "text": "us"}]},
            {"type": "saved_messages", "id": 7, "messages": [{"id": 9, "type": "message", "date_unixtime": "1772366400", "from": "Robin", "from_id": "user7", "text": "note to self"}]}]}))
    };
    h.write("exports/tg/result.json", export("ok"));
    h.write("exports/tg/photos/p.jpg", "x");
    let (r, mut s) = (h.reader("downloads"), Shelf::default());
    let e = s.round(|s| r.read(&AppSource::default(), s)).unwrap_err().to_string();
    assert!(e.contains("Choose the folder"), "{e}");
    let how = AppSource { with: json!({"folder": "~/exports"}).as_object().unwrap().clone(), ..Default::default() };
    s.read(&*r, &how);
    assert_eq!(s.names(), ["telegram 11:1", "telegram 7:9"]);
    let f = s.get("telegram 11:1");
    assert_eq!((words(f).as_str(), pictures(f).len(), f.created), ("Ana: see https://x.org\nMe: ok", 1, Some(T)));
    assert_eq!((s.get("telegram 7:9").title.as_str(), words(s.get("telegram 7:9")).as_str()), ("Saved Messages", "Me: note to self"));
    s.quiet(&*r, &how);
    h.write("exports/tg/result.json", export("fine"));
    s.read(&*r, &how);
    s.did(&["telegram 11:1"], &[]);
    // another export of the same account, with a new chat: what is in both comes in once
    h.write("exports/tg2/result.json", json!({"name": "Bo", "type": "personal_chat", "id": 12, "messages": [{"id": 1, "type": "message", "date_unixtime": "1772366400", "from": "Bo", "from_id": "user12", "text": "hey"}]}).to_string());
    s.read(&*r, &how);
    s.did(&["telegram 12:1"], &[]);
    std::fs::remove_file(h.path("exports/tg2/result.json")).unwrap();
    s.read(&*r, &how);
    s.did(&[], &["telegram 12:1"]);
    // a file cut short takes nothing away
    h.write("exports/tg/result.json", "{\"chats\": ");
    s.read(&*r, &how);
    assert_eq!((s.names().len(), s.tray.warnings.len()), (2, 1));
}

#[test]
fn whatsapp_export_of_both_phones() {
    let h = Home::new();
    h.write("wa/WhatsApp Chat - Ana/_chat.txt", "\u{200e}[14.03.26, 09:05:01] Ana: \u{200e}Messages and calls are end-to-end encrypted.\n[14.03.26, 09:05:09] Ana: hello\nand more\n[14.03.26, 09:06:00] Me Myself: \u{200e}<attached: 0001-PHOTO.jpg>\n");
    h.write("wa/WhatsApp Chat - Ana/0001-PHOTO.jpg", "x");
    h.write("wa/WhatsApp Chat with Book club.txt", "3/14/26, 9:05 PM - Bo created group\n3/14/26, 9:06 PM - Bo: Chapter 2: done\n3/14/26, 9:07 PM - Cy: 👍\n3/14/26, 9:08 PM - Di: same\n");
    let how = AppSource { with: json!({"folder": "~/wa"}).as_object().unwrap().clone(), ..Default::default() };
    let (r, mut s) = (h.reader("downloads"), Shelf::default());
    s.read(&*r, &how);
    let (a, b) = (s.titled("Ana"), s.titled("Book club"));
    assert_eq!((words(a).as_str(), pictures(a).len(), a.people.join(",")), ("Ana: Messages and calls are end-to-end encrypted.\nAna: hello\nand more", 1, "Ana".into()));
    assert_eq!((words(b).as_str(), b.people.len()), ("Bo: Chapter 2: done\nCy: 👍\nDi: same", 3));
    let hour = |ms: i64| jiff::Timestamp::from_millisecond(ms).unwrap().to_zoned(jiff::tz::TimeZone::system()).strftime("%d.%m.%Y %H:%M").to_string();
    assert_eq!((hour(a.created.unwrap()), hour(b.created.unwrap())), ("14.03.2026 09:05".into(), "14.03.2026 21:06".into()));
    s.quiet(&*r, &how);
    // saved again with more in it, a new one, and one deleted
    h.write("wa/WhatsApp Chat with Book club.txt", "3/14/26, 9:05 PM - Bo created group\n3/14/26, 9:06 PM - Bo: Chapter 2: done\n3/14/26, 9:07 PM - Cy: 👍\n3/14/26, 9:08 PM - Di: same\n3/16/26, 9:08 PM - Di: Chapter 3?\n");
    h.write("wa/WhatsApp Chat with أمي.txt", "14/03/2026, 21:05 - أمي: تصبح على خير\n");
    std::fs::remove_file(h.path("wa/WhatsApp Chat - Ana/_chat.txt")).unwrap();
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.gone.len(), s.names().len()), (2, 1, 3));
    assert_eq!(words(s.titled("أمي")), "أمي: تصبح على خير");
}

#[test]
fn only_what_is_recent() {
    let (h, _c) = messages_home();
    let mut s = Shelf::default();
    // the chats are from March 2026: with a day to look back, they are too old
    s.read(&*h.reader("messages"), &AppSource { days: 1, ..Default::default() });
    assert!(s.names().is_empty() && !s.cursor().is_empty());
}
