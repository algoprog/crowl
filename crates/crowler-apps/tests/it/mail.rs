use std::io::Write;

use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done};
use crowler_core::{Kind, Part};
use serde_json::json;

use crate::kit::*;

/// A picture large enough not to be a logo: the first bytes of a JPEG, then nothing of interest.
fn picture() -> Vec<u8> {
    [vec![0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F', 0], vec![7; 20_000]].concat()
}

fn base64(b: &[u8]) -> String {
    const L: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for (i, c) in b.chunks(3).enumerate() {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k > c.len() { '=' } else { L[(n >> (18 - 6 * k) & 63) as usize] as char });
        }
        if i % 19 == 18 {
            out.push_str("\r\n");
        }
    }
    out
}

fn simple(id: &str, subject: &str, body: &str) -> String {
    format!("From: Ana Li <ana@x.org>\r\nTo: me@x.org\r\nCc: \"bo@x.org\" <bo@x.org>\r\nSubject: {subject}\r\nDate: Sun, 1 Mar 2026 13:00:00 +0100\r\nMessage-ID: <{id}@x.org>\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n")
}

/// Text and HTML, a picture, a small logo and a document; the subject and the text in older encodings.
fn rich() -> String {
    format!(
        "From: =?utf-8?B?0JDQvdC90LA=?= <anna@x.org>\r\nTo: Me <me@x.org>\r\nSubject: =?iso-8859-1?Q?Gr=FC=DFe_aus_K=F6ln?=\r\nDate: Sun, 1 Mar 2026 12:00:00 +0000\r\nMessage-ID: <rich+1/2@x.org>\r\nList-Unsubscribe: <mailto:x@x.org>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"A\"\r\n\r\n\
         --A\r\nContent-Type: multipart/alternative; boundary=\"B\"\r\n\r\n--B\r\nContent-Type: text/plain; charset=iso-8859-1\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nshort\r\n--B\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><style>p{{}}</style><body><p>The cathedral &amp; the river, as promised, with a long line of words.</p><blockquote type=\"cite\">Send me pictures!</blockquote></body></html>\r\n--B--\r\n\
         --A\r\nContent-Type: image/jpeg; name=\"dom.jpg\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"dom.jpg\"\r\n\r\n{}\r\n\
         --A\r\nContent-Type: image/jpeg; name=\"logo.jpg\"\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <l>\r\n\r\n{}\r\n\
         --A\r\nContent-Type: application/pdf; name=\"ticket.pdf\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"ticket.pdf\"\r\n\r\nJVBERi0=\r\n--A--\r\n",
        base64(&picture()),
        base64(&picture()[..200])
    )
}

fn emlx(m: &str) -> String {
    format!("{}\n{m}<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>flags</key><integer>1</integer></dict></plist>\n", m.len())
}

#[test]
fn apple_mail() {
    let h = Home::new();
    let v = "Library/Mail/V10";
    let acc = "0A1B2C3D-0000-0000-0000-000000000001";
    let inbox = format!("{v}/{acc}/INBOX.mbox/9F/Data/1/Messages");
    let gmail = format!("{v}/{acc}/[Gmail].mbox/All Mail.mbox/9F/Data/Messages");
    h.write("Library/Mail/V9/old/INBOX.mbox/1/Data/Messages/1.emlx", emlx(&simple("old", "left behind", "x")));
    h.write(&format!("{inbox}/1001.emlx"), emlx(&simple("a", "Tuesday 🗓", "Yes, Tuesday.\r\n\r\nOn 1 Mar 2026, Me wrote:\r\n> Which day?")));
    h.write(&format!("{inbox}/1002.emlx"), emlx(&rich()));
    h.write(&format!("{inbox}/1003.partial.emlx"), emlx(&simple("c", "", "see the photo")));
    h.write(&format!("{v}/{acc}/INBOX.mbox/9F/Data/1/Attachments/1003/2/garden.jpg"), picture());
    h.write(&format!("{gmail}/1004.emlx"), emlx(&simple("d", "Labelled", "שלום")));
    h.write(&format!("{inbox}/1005.emlx"), emlx(&simple("e", "Deleted", "x")));
    h.write(&format!("{v}/{acc}/Junk.mbox/9F/Data/Messages/1006.emlx"), emlx(&simple("f", "Junk", "x")));
    let c = h.db(
        &format!("{v}/MailData/Envelope Index"),
        &format!(
            "CREATE TABLE messages(ROWID INTEGER PRIMARY KEY, mailbox INT, read INT, flagged INT, deleted INT, date_received INT); CREATE TABLE mailboxes(ROWID INTEGER PRIMARY KEY, url TEXT); CREATE TABLE labels(message_id INT, mailbox_id INT);
             INSERT INTO mailboxes VALUES (1, 'imap://{acc}/INBOX'), (2, 'imap://{acc}/%5BGmail%5D/All%20Mail'), (3, 'imap://{acc}/Reisen%20%26%20mehr'); INSERT INTO labels VALUES (1004, 3);
             INSERT INTO messages VALUES (1001, 1, 1, 1, 0, {0}), (1002, 1, 0, 0, 0, {0}), (1004, 2, 1, 0, 0, {0}), (1005, 1, 1, 0, 1, {0});",
            T / 1000
        ),
    );
    h.db("Library/Accounts/Accounts4.sqlite", &format!("CREATE TABLE ZACCOUNT(Z_PK INTEGER PRIMARY KEY, ZIDENTIFIER TEXT, ZACCOUNTDESCRIPTION TEXT, ZUSERNAME TEXT, ZPARENTACCOUNT INT); INSERT INTO ZACCOUNT VALUES (1, 'P', 'Home', 'x', NULL), (2, '{acc}', NULL, 'me@x.org', 1)"));
    let (r, how, mut s) = (h.reader("apple-mail"), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready);
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!((s.names(), s.tray.warnings.clone()), (vec!["1001", "1002", "1003", "1004"], vec![]));
    let f = s.get("1001");
    assert_eq!((f.kind, f.title.as_str(), words(f).as_str(), f.starred, f.author.as_str(), f.people.join("|")), (Some(Kind::Mail), "Tuesday 🗓", "Yes, Tuesday.", true, "Ana Li", "Ana Li|me@x.org|bo@x.org".into()));
    assert_eq!((f.place.as_str(), f.open.as_str(), f.created), ("Home / Inbox", "message://%3Ca@x.org%3E", Some(T)));
    let f = s.get("1002");
    assert_eq!((f.title.as_str(), f.author.as_str(), words(f).as_str()), ("Grüße aus Köln", "Анна", "The cathedral & the river, as promised, with a long line of words.\n--\ninside ticket.pdf: application/pdf, 5 bytes\n--\nAttachments: dom.jpg, ticket.pdf"));
    assert_eq!((pictures(f).len(), &f.extra["unread"], &f.extra["list"], f.open.as_str()), (1, &json!(true), &json!(true), "message://%3Crich%2B1%2F2@x.org%3E"));
    assert_eq!(s.tray.kept.values().map(Vec::len).collect::<Vec<_>>(), [20_011]);
    let f = s.get("1003");
    assert_eq!((f.title.as_str(), pictures(f)), ("(no subject)", vec!["garden.jpg".to_string()]));
    assert_eq!((s.get("1004").place.as_str(), &s.get("1004").extra["labels"]), ("Home / Reisen & mehr", &json!(["Reisen & mehr"])));
    s.quiet(&*r, &how);

    // read, one new, one deleted
    c.execute_batch(&format!("UPDATE messages SET read = 1 WHERE ROWID = 1002; UPDATE messages SET deleted = 1 WHERE ROWID = 1001; INSERT INTO messages VALUES (1007, 1, 1, 0, 0, {})", T / 1000)).unwrap();
    h.write(&format!("{inbox}/1007.emlx"), emlx(&simple("g", "New", "x")));
    s.read(&*r, &how);
    s.did(&["1002", "1007"], &["1001"]);
    // half a message is told, and does not end the reading
    h.write(&format!("{inbox}/1008.emlx"), "nonsense");
    s.read(&*r, &AppSource { skip: vec!["Home / Inbox".into()], ..Default::default() });
    assert_eq!((s.names(), s.tray.warnings.len()), (vec!["1004"], 0));
    s.read(&*r, &how);
    assert_eq!((s.names().len(), s.tray.warnings.len()), (4, 1));
    // only what is recent
    s.read(&*r, &AppSource { days: 3, ..Default::default() });
    assert!(s.names().is_empty());
}

fn mbox(id: &str, subject: &str, body: &str, status: &str) -> String {
    format!("From - Sun Mar 01 12:00:00 2026\r\nX-Mozilla-Status: {status}\r\nX-Mozilla-Status2: 00000000\r\n{}\r\n", simple(id, subject, body))
}

#[test]
fn thunderbird_reads_on_from_where_it_was() {
    let h = Home::new();
    let p = "Library/Thunderbird/Profiles/x.default";
    h.write(&format!("{p}/prefs.js"), "user_pref(\"mail.server.server1.directory-rel\", \"[ProfD]ImapMail/imap.x.org\");\nuser_pref(\"mail.server.server1.name\", \"me@x.org\");\n");
    let inbox = format!("{p}/ImapMail/imap.x.org/INBOX");
    h.write(&format!("{inbox}.msf"), "");
    h.write(&inbox, [mbox("a", "First", "one\r\n>From here on it is mine", "0001"), mbox("b", "Second", "two", "0005"), mbox("c", "Gone", "x", "0009")].concat());
    h.write(&format!("{p}/ImapMail/imap.x.org/INBOX.sbd/Work"), mbox("d", "At work", "x", "0000"));
    h.write(&format!("{p}/ImapMail/imap.x.org/Trash"), mbox("e", "Thrown away", "x", "0001"));
    h.write(&format!("{p}/ImapMail/imap.x.org/msgFilterRules.dat"), "From x");
    // a name on Windows has no ":"
    let sign = if cfg!(windows) { ';' } else { ':' };
    h.write(&format!("{p}/Mail/Local Folders/Notes/cur/1772366400.a{sign}2,FS"), simple("f", "In a file of its own", "x"));
    h.write(&format!("{p}/Mail/Local Folders/Notes/cur/1772366400.b{sign}2,ST"), simple("g", "Deleted there", "x"));
    h.db(&format!("{p}/abook.sqlite"), "CREATE TABLE properties(card TEXT, name TEXT, value TEXT); INSERT INTO properties VALUES ('1', 'PrimaryEmail', 'Bo@x.org'), ('1', 'DisplayName', 'Bo Berg')");
    let (r, how, mut s) = (h.reader("thunderbird"), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready);
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!((s.names().len(), s.tray.warnings.clone()), (4, vec![]));
    let f = s.titled("First");
    assert_eq!((words(f).as_str(), f.place.as_str(), f.open.as_str(), f.people.join("|")), ("one\nFrom here on it is mine", "me@x.org / Inbox", "mid:a@x.org", "Ana Li|me@x.org|Bo Berg".into()));
    assert!(s.titled("Second").starred && s.titled("In a file").starred);
    assert_eq!((s.titled("At work").place.as_str(), &s.titled("At work").extra["unread"]), ("me@x.org / Inbox / Work", &json!(true)));
    s.quiet(&*r, &how);

    // one more at the end: the others are not even looked at
    std::fs::OpenOptions::new().append(true).open(h.path(&inbox)).unwrap().write_all(mbox("h", "Third", "three", "0001").as_bytes()).unwrap();
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.same.len(), s.gone.len(), s.names().len()), (1, 0, 0, 5));
    // cleaned up by Thunderbird: read from the start, and only what is new is handed in
    h.write(&inbox, [mbox("b", "Second", "two", "0001"), mbox("h", "Third", "three", "0001")].concat());
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.same.len(), s.gone.len(), s.titled("Second").starred), (1, 1, 1, false));
    s.read(&*r, &AppSource { skip: vec!["me@x.org".into()], ..Default::default() });
    assert_eq!(s.names().len(), 1);
}

#[test]
fn a_long_mbox_goes_on_after_a_stop() {
    let h = Home::new();
    h.write("Library/Thunderbird/Profiles/x/Mail/Local Folders/Big", (0..50).map(|i| mbox(&format!("m{i}"), &format!("Mail {i}"), "x", "0001")).collect::<String>());
    let (r, how, mut s) = (h.reader("thunderbird"), AppSource::default(), Shelf::default());
    s.tray.most = Some(20);
    s.read(&*r, &how);
    assert_eq!(s.names().len(), 20);
    s.tray.most = None;
    s.read(&*r, &how);
    assert_eq!((s.names().len(), s.put.len()), (50, 30));
    s.quiet(&*r, &how);
}

#[test]
fn the_older_outlook_and_the_new_one() {
    let h = Home::new();
    let r = h.reader("outlook");
    assert_eq!(r.access(), Access::Absent);
    h.path("Applications/Microsoft Outlook.app/x");
    let Access::Needs { what, .. } = r.access() else { panic!() };
    assert_eq!(what, "Sign in to Outlook inside Crowler");
    let d = "Library/Group Containers/UBF8T346G9.Office/Outlook/Outlook 15 Profiles/Main Profile/Data";
    let file = |m: &str| [b"\xd0\x0d\x00\x00\x10\x00\x00\x00crSM\x00\x01\x02\x00\x00\x00".to_vec(), m.as_bytes().to_vec()].concat();
    h.write(&format!("{d}/Message Sources/1/AA.olk15MsgSource"), file(&simple("a", "Budget", "The numbers")));
    h.write(&format!("{d}/Message Sources/2/BB.olk15MsgSource"), file(&simple("b", "Old", "x")));
    let c = h.db(
        &format!("{d}/Outlook.sqlite"),
        "CREATE TABLE Mail(Record_RecordID INTEGER PRIMARY KEY, Record_FolderID INT, Message_MessageID TEXT, Message_ReadFlag INT, Record_FlagStatus INT); CREATE TABLE Folders(Record_RecordID INTEGER PRIMARY KEY, Folder_Name TEXT); INSERT INTO Folders VALUES (1, 'Finance'), (2, 'Deleted Items'); INSERT INTO Mail VALUES (1, 1, '<a@x.org>', 1, 2), (2, 1, '<b@x.org>', 1, 0)",
    );
    assert_eq!(r.access(), Access::Ready);
    let (how, mut s) = (AppSource::default(), Shelf::default());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    let f = s.get("AA");
    assert_eq!((f.title.as_str(), f.place.as_str(), f.starred, words(f).as_str()), ("Budget", "Finance", true, "The numbers"));
    assert!(matches!(&f.parts[0], Part::Text { .. }));
    s.quiet(&*r, &how);
    // one is thrown away, one loses its flag, one is new
    c.execute_batch("UPDATE Mail SET Record_FolderID = 2 WHERE Record_RecordID = 2; UPDATE Mail SET Record_FlagStatus = 0 WHERE Record_RecordID = 1; INSERT INTO Mail VALUES (3, 1, '<c@x.org>', 0, 0)").unwrap();
    h.write(&format!("{d}/Message Sources/1/CC.olk15MsgSource"), file(&simple("c", "New", "y")));
    s.read(&*r, &how);
    s.did(&["AA", "CC"], &["BB"]);
    assert!(!s.get("AA").starred);
}

/// A mail server with made-up mail. It answers what Crowler may ask, and notes everything it was asked.
struct Post {
    folders: Vec<Folder>,
    asked: Vec<String>,
    gmail: bool,
}
#[derive(Clone)]
struct Folder {
    raw: &'static str,
    marks: &'static str,
    valid: u32,
    next: u32,
    /// Number, marks, labels, message.
    mails: Vec<(u32, &'static str, &'static str, String)>,
}
type Shared = std::sync::Arc<std::sync::Mutex<Post>>;

fn serve(post: Shared) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let post = post.clone();
            std::thread::spawn(move || talk(s, post));
        }
    });
    at
}

fn talk(mut s: std::net::TcpStream, post: Shared) {
    use std::io::{BufRead, BufReader};
    let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
    s.write_all(b"* OK ready\r\n").unwrap();
    let mut open: Option<usize> = None;
    while let Some(Ok(l)) = lines.next() {
        let (tag, what) = l.split_once(' ').unwrap();
        let mut p = post.lock().unwrap();
        p.asked.push(what.into());
        let mut a: Vec<u8> = vec![];
        let mut end = "OK done";
        let within = |set: &str, n: u32| set.split(',').any(|r| r.split_once(':').map_or(r.parse() == Ok(n), |(x, y)| (x.parse().unwrap()..=y.parse().unwrap()).contains(&n)));
        if what.starts_with("LOGIN ") {
            if what != "LOGIN \"me@x.org\" \"let me in\"" {
                end = "NO no";
            }
        } else if what == "CAPABILITY" {
            a.extend(format!("* CAPABILITY IMAP4rev1{}\r\n", if p.gmail { " X-GM-EXT-1" } else { "" }).bytes());
        } else if what.starts_with("LIST ") {
            for f in &p.folders {
                a.extend(format!("* LIST ({}) \"/\" \"{}\"\r\n", f.marks, f.raw).bytes());
            }
        } else if let Some(n) = what.strip_prefix("EXAMINE ") {
            open = p.folders.iter().position(|f| f.raw == n.trim_matches('"'));
            let f = &p.folders[open.unwrap()];
            a.extend(format!("* {} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {}] x\r\n* OK [UIDNEXT {}] x\r\n", f.mails.len(), f.valid, f.next).bytes());
        } else if let Some(q) = what.strip_prefix("UID SEARCH ") {
            let f = &p.folders[open.unwrap()];
            let hits: Vec<String> = f.mails.iter().filter(|m| q != "FLAGGED" || m.1.contains("Flagged")).map(|m| m.0.to_string()).collect();
            a.extend(format!("* SEARCH {}\r\n", hits.join(" ")).bytes());
        } else if let Some(q) = what.strip_prefix("UID FETCH ") {
            let (set, fields) = q.split_once(' ').unwrap();
            for (i, m) in p.folders[open.unwrap()].mails.iter().enumerate().filter(|(_, m)| within(set, m.0)) {
                if fields.contains("RFC822.SIZE") {
                    a.extend(format!("* {} FETCH (UID {} RFC822.SIZE {})\r\n", i + 1, m.0, m.3.len()).bytes());
                } else {
                    let labels = if fields.contains("X-GM-LABELS") { format!("X-GM-LABELS ({}) ", m.2) } else { String::new() };
                    a.extend(format!("* {} FETCH ({labels}UID {} FLAGS ({}) BODY[] {{{}}}\r\n{})\r\n", i + 1, m.0, m.1, m.3.len(), m.3).bytes());
                }
            }
        }
        drop(p);
        a.extend(format!("{tag} {end}\r\n").bytes());
        s.write_all(&a).unwrap();
    }
}

#[test]
fn mail_on_a_server() {
    let post = Shared::new(std::sync::Mutex::new(Post {
        folders: vec![
            Folder { raw: "INBOX", marks: "\\HasNoChildren", valid: 7, next: 13, mails: vec![(10, "\\Seen", "", simple("a", "Tuesday", "Yes, Tuesday.")), (12, "\\Flagged", "", rich())] },
            Folder { raw: "Work/Entw&APw-rfe", marks: "\\HasNoChildren", valid: 8, next: 4, mails: vec![(3, "", "", simple("b", "A draft", "The first page of it."))] },
            Folder { raw: "Work", marks: "\\Noselect", valid: 1, next: 1, mails: vec![] },
            Folder { raw: "Gone", marks: "\\Trash", valid: 9, next: 2, mails: vec![(1, "", "", simple("c", "Thrown away", "No."))] },
        ],
        asked: vec![],
        gmail: false,
    }));
    let at = serve(post.clone());
    let a = crowler_core::config::Account { days: 0, ..Default::default() };
    let server = crowler_apps::MailServer { address: "me@x.org", password: "let me in", server: &at };

    let wrong = crowler_apps::MailServer { password: "guess", ..server };
    assert!(wrong.check().unwrap_err().to_string().contains("does not accept"));
    server.check().unwrap();

    let mut s = Shelf::default();
    assert_eq!(server.read(&a, &mut s).unwrap(), Done::Part);
    assert_eq!(s.tray.items.len(), 3, "{:?}", s.names());
    let r = s.titled("Grüße aus Köln");
    assert!(r.starred && r.place == "me@x.org / Inbox" && r.author == "Анна" && r.kind == Some(Kind::Mail));
    assert!(words(r).contains("The cathedral & the river") && words(r).contains("inside ticket.pdf: application/pdf, 5 bytes") && words(r).contains("Attachments: dom.jpg, ticket.pdf"));
    assert!(r.parts.iter().any(|p| matches!(p, Part::Text { place, .. } if place == "ticket.pdf, page 1")));
    assert_eq!(pictures(r).len(), 1);
    assert_eq!(s.titled("A draft").place, "me@x.org / Work / Entwürfe");
    assert!(s.titled("Tuesday").open.ends_with("a@x.org%3E") || s.titled("Tuesday").open == "mid:a@x.org");

    // nothing new: nothing is fetched
    let next = |s: &mut Shelf| {
        post.lock().unwrap().asked.clear();
        s.put.clear();
        s.gone.clear();
        server.read(&a, s).unwrap();
        post.lock().unwrap().asked.iter().filter(|q| q.contains("BODY")).count()
    };
    assert_eq!(next(&mut s), 0);
    assert!(s.put.is_empty() && s.gone.is_empty());

    // one more, one deleted, one starred
    {
        let mut p = post.lock().unwrap();
        let f = &mut p.folders[0];
        f.mails.remove(0);
        f.mails.push((13, "", "", simple("d", "New one", "Hello again.")));
        f.next = 14;
        let f = &mut p.folders[1];
        f.mails[0].1 = "\\Flagged";
        f.next = 5;
    }
    assert_eq!(next(&mut s), 2);
    assert_eq!((s.put.len(), s.gone.len(), s.tray.items.len()), (2, 1, 3));
    assert!(s.titled("A draft").starred);

    // a folder whose numbers start anew, and one that is gone
    {
        let mut p = post.lock().unwrap();
        p.folders[0].valid = 70;
        p.folders.remove(1);
    }
    next(&mut s);
    assert_eq!((s.put.len(), s.gone.len(), s.tray.items.len()), (2, 3, 2));
    let p = post.lock().unwrap();
    assert!(p.asked.iter().all(|q| ["LOGIN", "CAPABILITY", "LIST", "EXAMINE", "UID SEARCH", "UID FETCH", "LOGOUT"].iter().any(|k| q.starts_with(k)) && !q.contains("BODY[")), "{:?}", p.asked);
}

#[test]
fn mail_at_gmail() {
    let inbox = Folder { raw: "INBOX", marks: "\\HasNoChildren", valid: 1, next: 3, mails: vec![(2, "", "", simple("a", "Tuesday", "Yes, Tuesday."))] };
    let all = Folder { raw: "[Gmail]/All Mail", marks: "\\All \\HasNoChildren", valid: 2, next: 9, mails: vec![(4, "", "\"\\\\Inbox\"", simple("a", "Tuesday", "Yes, Tuesday.")), (6, "", "\"\\\\Important\" \"Reis&AOk-\"", simple("b", "Tickets", "Two seats.")), (8, "", "Noise", simple("c", "Sale", "Buy."))] };
    let post = Shared::new(std::sync::Mutex::new(Post { folders: vec![inbox, all], asked: vec![], gmail: true }));
    let at = serve(post.clone());
    let server = crowler_apps::MailServer { address: "me@x.org", password: "let me in", server: &at };
    let mut s = Shelf::default();
    server.read(&crowler_core::config::Account { days: 0, skip: vec!["noise".into()], ..Default::default() }, &mut s).unwrap();
    assert_eq!(s.tray.items.len(), 2, "{:?}", s.names());
    assert_eq!((s.titled("Tuesday").place.as_str(), s.titled("Tickets").place.as_str()), ("me@x.org / Inbox", "me@x.org / Reisé"));
    assert_eq!(s.titled("Tickets").extra["labels"], json!(["Reisé"]));
    assert_eq!(s.titled("Tickets").open, "https://mail.google.com/mail/?authuser=me@x.org#search/rfc822msgid%3Ab@x.org");
}
