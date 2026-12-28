use std::fs;

use crowler_apps::{Os, readers_in, recipe::Recipe};
use crowler_core::Kind;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done};
use serde_json::json;

use crate::kit::*;

/// Reads the made-up data, then again, then after `change`; gives what is kept and what the change did.
fn rounds(home: &Home, id: &str, change: impl FnOnce()) -> Shelf {
    let (r, how, mut s) = (home.reader(id), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready, "{id}");
    assert!(!r.watch().is_empty());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!(s.tray.warnings, Vec::<String>::new());
    s.quiet(&*r, &how);
    change();
    assert_eq!(s.read(&*r, &how), Done::Part);
    assert_eq!(s.tray.warnings, Vec::<String>::new());
    s
}

#[test]
fn every_recipe_is_in_order_and_says_when_its_app_is_not_here() {
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        for r in readers_in(&Home::of(os).here(), None) {
            // an export is in a folder the user names, so there is nothing to look for
            let ready = if r.id().ends_with("-export") || r.id() == "downloads" { Access::Ready } else { Access::Absent };
            assert_eq!(r.access(), ready, "{} on {os:?}", r.id());
            assert!(!r.name().is_empty() && !r.about().is_empty());
        }
    }
}

#[test]
fn calendar() {
    let h = Home::new();
    let c = h.db(
        "Library/Group Containers/group.com.apple.calendar/Calendar.sqlitedb",
        &format!(
            "CREATE TABLE Calendar(ROWID INTEGER PRIMARY KEY, title TEXT);
             CREATE TABLE Location(ROWID INTEGER PRIMARY KEY, title TEXT, address TEXT);
             CREATE TABLE Identity(ROWID INTEGER PRIMARY KEY, display_name TEXT, address TEXT);
             CREATE TABLE Participant(ROWID INTEGER PRIMARY KEY, owner_id INTEGER, identity_id INTEGER, email TEXT);
             CREATE TABLE CalendarItem(ROWID INTEGER PRIMARY KEY, summary TEXT, location_id INTEGER, description TEXT, start_date REAL, end_date REAL, all_day INTEGER, calendar_id INTEGER, url TEXT, last_modified REAL, entity_type INTEGER, UUID TEXT);
             INSERT INTO Calendar VALUES (1, 'Home'), (2, 'Work');
             INSERT INTO Location VALUES (1, 'Café Nord', 'Main St 1');
             INSERT INTO Identity VALUES (1, 'Ana Li', 'mailto:ana@x.org');
             INSERT INTO Participant VALUES (1, 1, 1, 'ana@x.org'), (2, 1, 2, 'bo@x.org');
             INSERT INTO CalendarItem VALUES (1, 'Lunch 🍜', 1, 'bring the plan', {A}, {A} + 3600, 0, 2, NULL, {A} - 50, 2, 'U-1'),
                                             (2, 'Birthday', NULL, NULL, {A} + 86400, {A} + 172799, 1, 1, 'https://x.org', {A}, 2, 'U-2'),
                                             (3, 'Hidden task', NULL, NULL, {A}, {A}, 0, 1, NULL, {A}, 3, 'U-3');"
        ),
    );
    let s = rounds(&h, "apple-calendar", || c.execute_batch("UPDATE CalendarItem SET summary = 'Late lunch' WHERE ROWID = 1; DELETE FROM CalendarItem WHERE ROWID = 2; INSERT INTO CalendarItem(ROWID, summary, calendar_id, entity_type, start_date) VALUES (4, 'New', 1, 2, 5);").unwrap());
    s.did(&["1", "4"], &["2"]);
    let f = s.get("1");
    assert_eq!((f.kind, f.title.as_str(), f.place.as_str(), f.created), (Some(Kind::Event), "Late lunch", "Work", Some(T)));
    assert_eq!((f.people.join(", "), words(f)), ("Ana Li, bo@x.org".into(), "Café Nord\nMain St 1\nbring the plan".into()));
    assert_eq!((f.open.as_str(), f.extra["end"].as_i64()), ("ical://ekevent/U-1?method=show&options=more", Some(T + 3_600_000)));
}

#[test]
fn reminders_of_every_account() {
    let h = Home::new();
    let sql = |id: &str, title: &str| {
        format!(
            "CREATE TABLE ZREMCDBASELIST(Z_PK INTEGER PRIMARY KEY, ZNAME TEXT);
             CREATE TABLE ZREMCDREMINDER(Z_PK INTEGER PRIMARY KEY, ZCKIDENTIFIER TEXT, ZTITLE TEXT, ZNOTES TEXT, ZLIST INTEGER, ZCREATIONDATE REAL, ZLASTMODIFIEDDATE REAL, ZDUEDATE REAL, ZCOMPLETED INTEGER, ZFLAGGED INTEGER, ZMARKEDFORDELETION INTEGER);
             INSERT INTO ZREMCDBASELIST VALUES (1, 'Groceries');
             INSERT INTO ZREMCDREMINDER VALUES (1, '{id}', '{title}', 'the oat one', 1, {A}, {A}, {A} + 60, 0, 1, 0), (2, 'gone', 'x', NULL, 1, {A}, {A}, NULL, 0, 0, 1);"
        )
    };
    let dir = "Library/Group Containers/group.com.apple.reminders/Container_v1/Stores";
    let c = h.db(&format!("{dir}/Data-1.sqlite"), &sql("AAAA", "Milk"));
    let local = h.db(&format!("{dir}/Data-local.sqlite"), &sql("BBBB", "חלב"));
    let s = rounds(&h, "apple-reminders", || {
        c.execute_batch("UPDATE ZREMCDREMINDER SET ZCOMPLETED = 1 WHERE Z_PK = 1; INSERT INTO ZREMCDREMINDER VALUES (3, 'CCCC', 'Bread', NULL, 1, 1, 1, NULL, 0, 0, 0)").unwrap();
        local.execute_batch("UPDATE ZREMCDREMINDER SET ZMARKEDFORDELETION = 1").unwrap();
    });
    assert_eq!((s.names().len(), s.put.len(), s.gone.len()), (2, 2, 1));
    let f = s.titled("Milk");
    assert_eq!((f.place.as_str(), words(f).as_str(), f.starred, &f.extra["status"], &f.extra["due"]), ("Groceries", "the oat one", true, &json!("done"), &json!(T + 60_000)));
    assert_eq!(f.open, "x-apple-reminderkit://REMCDReminder/AAAA");
}

#[test]
fn contacts() {
    let h = Home::new();
    let c = h.db(
        "Library/Application Support/AddressBook/Sources/S1/AddressBook-v22.abcddb",
        &format!(
            "CREATE TABLE ZABCDRECORD(Z_PK INTEGER PRIMARY KEY, ZUNIQUEID TEXT, ZFIRSTNAME TEXT, ZLASTNAME TEXT, ZORGANIZATION TEXT, ZJOBTITLE TEXT, ZNICKNAME TEXT, ZCREATIONDATE REAL, ZMODIFICATIONDATE REAL);
             CREATE TABLE ZABCDEMAILADDRESS(ZOWNER INTEGER, ZADDRESS TEXT); CREATE TABLE ZABCDPHONENUMBER(ZOWNER INTEGER, ZFULLNUMBER TEXT);
             CREATE TABLE ZABCDPOSTALADDRESS(ZOWNER INTEGER, ZSTREET TEXT, ZZIPCODE TEXT, ZCITY TEXT, ZCOUNTRYNAME TEXT); CREATE TABLE ZABCDNOTE(ZCONTACT INTEGER, ZTEXT TEXT);
             INSERT INTO ZABCDRECORD VALUES (1, 'U1:ABPerson', 'Zoë', 'Köhler', 'Acme', 'Baker', NULL, {A}, {A}), (2, 'U2:ABPerson', NULL, NULL, 'Dentist', NULL, NULL, {A}, {A}), (3, 'U3:ABGroup', 'x', 'y', NULL, NULL, NULL, 0, 0);
             INSERT INTO ZABCDEMAILADDRESS VALUES (1, 'zoe@x.org'); INSERT INTO ZABCDPHONENUMBER VALUES (1, '+49 30 1234567'), (2, '555-1');
             INSERT INTO ZABCDPOSTALADDRESS VALUES (1, 'Weg 2', '10115', 'Berlin', 'Germany'); INSERT INTO ZABCDNOTE VALUES (1, 'met in Rome');"
        ),
    );
    let s = rounds(&h, "apple-contacts", || c.execute_batch("UPDATE ZABCDRECORD SET ZORGANIZATION = 'Baker & Co' WHERE Z_PK = 1; DELETE FROM ZABCDRECORD WHERE Z_PK = 2; INSERT INTO ZABCDRECORD VALUES (4, 'U4:ABPerson', 'Li', NULL, NULL, NULL, NULL, 1, 1)").unwrap());
    assert_eq!((s.put.len(), s.gone.len(), s.names().len()), (2, 1, 2));
    let f = s.titled("Zoë Köhler");
    assert_eq!(words(f), "Baker\nBaker & Co\nzoe@x.org\n+49 30 1234567\nWeg 2, 10115 Berlin, Germany\nmet in Rome");
    assert_eq!((f.kind, f.open.as_str(), f.people.len()), (Some(Kind::Contact), "addressbook://U1:ABPerson", 1));
}

#[test]
fn things() {
    let h = Home::new();
    let due = (2026 << 16) | (3 << 12) | (9 << 7);
    let c = h.db(
        "Library/Group Containers/JLMPQHK86H.com.culturedcode.ThingsMac/ThingsData-AB/Things Database.thingsdatabase/main.sqlite",
        &format!(
            "CREATE TABLE TMArea(uuid TEXT, title TEXT); CREATE TABLE TMTag(uuid TEXT, title TEXT); CREATE TABLE TMTaskTag(tasks TEXT, tags TEXT);
             CREATE TABLE TMChecklistItem(uuid TEXT, title TEXT, status INTEGER, \"index\" INTEGER, task TEXT);
             CREATE TABLE TMTask(uuid TEXT, title TEXT, notes TEXT, type INTEGER, status INTEGER, trashed INTEGER, creationDate REAL, userModificationDate REAL, project TEXT, area TEXT, deadline INTEGER, rt1_recurrenceRule BLOB);
             INSERT INTO TMArea VALUES ('a1', 'Home'); INSERT INTO TMTag VALUES ('g1', 'errand'); INSERT INTO TMTaskTag VALUES ('t1', 'g1');
             INSERT INTO TMChecklistItem VALUES ('c2', 'brush', 0, 2, 't1'), ('c1', 'paint', 3, 1, 't1');
             INSERT INTO TMTask VALUES ('p1', 'Kitchen', NULL, 1, 0, 0, 1772366400.5, 1772366400, NULL, 'a1', NULL, NULL), ('t1', 'Paint the wall 🎨', 'the blue', 0, 0, 0, 1772366400, 1772366400, 'p1', NULL, {due}, NULL),
                                       ('t2', 'In the bin', '', 0, 0, 1, 1, 1, NULL, NULL, NULL, NULL), ('t3', '', '', 0, 3, 0, 1, 1, NULL, NULL, NULL, NULL);"
        ),
    );
    let s = rounds(&h, "things", || c.execute_batch("UPDATE TMTask SET status = 3 WHERE uuid = 't1'; UPDATE TMTask SET trashed = 1 WHERE uuid = 'p1'; INSERT INTO TMTask VALUES ('t4', 'Sweep', '', 0, 0, 0, 1, 1, NULL, 'a1', NULL, NULL)").unwrap());
    s.did(&["t1", "t4"], &["p1"]);
    let f = s.get("t1");
    assert_eq!((f.place.as_str(), words(f).as_str()), ("Home / Kitchen", "the blue\n[x] paint\n[ ] brush"));
    assert_eq!((&f.extra["status"], &f.extra["due"], &f.extra["tags"], f.open.as_str()), (&json!("done"), &json!("2026-03-09"), &json!("errand"), "things:///show?id=t1"));
}

#[test]
fn bear_with_pictures() {
    let h = Home::new();
    let dir = "Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data";
    h.write(&format!("{dir}/Local Files/Note Images/F1/cat.png"), "x");
    let c = h.db(
        &format!("{dir}/database.sqlite"),
        &format!(
            "CREATE TABLE ZSFNOTE(Z_PK INTEGER PRIMARY KEY, ZUNIQUEIDENTIFIER TEXT, ZTITLE TEXT, ZTEXT TEXT, ZCREATIONDATE REAL, ZMODIFICATIONDATE REAL, ZTRASHED INTEGER, ZENCRYPTED INTEGER, ZPINNED INTEGER);
             CREATE TABLE ZSFNOTEFILE(Z_PK INTEGER PRIMARY KEY, ZNOTE INTEGER, ZFILENAME TEXT, ZUNIQUEIDENTIFIER TEXT);
             INSERT INTO ZSFNOTE VALUES (1, 'N1', 'Cats', '# Cats\nthey purr', {A}, {A}, 0, 0, 1), (2, 'N2', 'Locked', 'zzz', {A}, {A}, 0, 1, 0), (3, 'N3', '', 'no title here', {A}, {A}, 0, 0, 0);
             INSERT INTO ZSFNOTEFILE VALUES (1, 1, 'cat.png', 'F1'), (2, 1, 'missing.png', 'F2');"
        ),
    );
    let s = rounds(&h, "bear", || c.execute_batch("UPDATE ZSFNOTE SET ZTRASHED = 1 WHERE Z_PK = 3; UPDATE ZSFNOTE SET ZTEXT = '# Cats\nthey meow' WHERE Z_PK = 1; INSERT INTO ZSFNOTE VALUES (4, 'N4', 'Dogs', '# Dogs', 1, 1, 0, 0, 0)").unwrap());
    s.did(&["N1", "N4"], &["N3"]);
    let f = s.get("N1");
    assert_eq!((words(f).as_str(), pictures(f), f.starred, f.modified), ("# Cats\nthey meow", vec!["cat.png".to_string()], true, Some(T)));
}

#[test]
fn day_one_and_omnifocus() {
    let h = Home::new();
    let c = h.db(
        "Library/Group Containers/5U8NS4GX82.dayoneapp2/Data/Documents/DayOne.sqlite",
        &format!(
            "CREATE TABLE ZJOURNAL(Z_PK INTEGER PRIMARY KEY, ZNAME TEXT); CREATE TABLE ZLOCATION(Z_PK INTEGER PRIMARY KEY, ZPLACENAME TEXT, ZCOUNTRY TEXT);
             CREATE TABLE ZENTRY(Z_PK INTEGER PRIMARY KEY, ZUUID TEXT, ZMARKDOWNTEXT TEXT, ZCREATIONDATE REAL, ZMODIFIEDDATE REAL, ZSTARRED INTEGER, ZJOURNAL INTEGER, ZLOCATION INTEGER);
             INSERT INTO ZJOURNAL VALUES (1, 'Travel'); INSERT INTO ZLOCATION VALUES (1, 'Louvre', 'France');
             INSERT INTO ZENTRY VALUES (1, 'E1', '# Paris\nrain all day', {A}, {A}, 1, 1, 1), (2, 'E2', NULL, {A}, {A}, 0, 1, NULL), (4, 'E4', 'Oslo', {A}, {A}, 0, 1, NULL);"
        ),
    );
    let s = rounds(&h, "day-one", || c.execute_batch("INSERT INTO ZENTRY VALUES (3, 'E3', 'Rome', 1, 1, 0, 1, NULL); UPDATE ZENTRY SET ZMARKDOWNTEXT = '# Paris\nsun at last' WHERE Z_PK = 1; DELETE FROM ZENTRY WHERE Z_PK = 4").unwrap());
    s.did(&["E1", "E3"], &["E4"]);
    let f = s.get("E1");
    assert!(words(f).ends_with("sun at last"));
    assert_eq!((f.title.as_str(), f.place.as_str(), &f.extra["where"], f.open.as_str(), s.names().len()), ("Paris", "Travel", &json!("Louvre, France"), "dayone://view?entryId=E1", 2));

    let c = h.db(
        "Library/Group Containers/34YW5XSRB7.com.omnigroup.OmniFocus/com.omnigroup.OmniFocus4/com.omnigroup.OmniFocusModel/OmniFocusDatabase.db",
        &format!(
            "CREATE TABLE Task(persistentIdentifier TEXT, name TEXT, plainTextNote TEXT, dateAdded REAL, dateModified REAL, dateCompleted REAL, flagged INTEGER, containingProjectInfo TEXT);
             CREATE TABLE ProjectInfo(pk TEXT, task TEXT); INSERT INTO ProjectInfo VALUES ('i1', 'p1');
             INSERT INTO Task VALUES ('p1', 'Tax', NULL, {A}, {A}, NULL, 0, 'i1'), ('t1', 'Find receipts', 'in the box', {A}, {A}, NULL, 1, 'i1');"
        ),
    );
    let s = rounds(&h, "omnifocus", || c.execute_batch("DELETE FROM Task WHERE persistentIdentifier = 'p1'; INSERT INTO Task VALUES ('t2', 'Send it', NULL, 1, 1, NULL, 0, NULL)").unwrap());
    // the first one has lost its project
    s.did(&["t1", "t2"], &["p1"]);
    assert_eq!((s.get("t1").starred, words(s.get("t1")).as_str()), (true, "in the box"));
}

#[test]
fn zotero_papers_notes_and_highlights() {
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let h = Home::of(os);
        let c = h.db(
            "Zotero/zotero.sqlite",
            "CREATE TABLE items(itemID INTEGER PRIMARY KEY, itemTypeID INT, dateAdded TEXT, dateModified TEXT, libraryID INT, key TEXT);
             CREATE TABLE itemTypes(itemTypeID INT, typeName TEXT); CREATE TABLE fields(fieldID INT, fieldName TEXT);
             CREATE TABLE itemData(itemID INT, fieldID INT, valueID INT); CREATE TABLE itemDataValues(valueID INT, value);
             CREATE TABLE creators(creatorID INT, firstName TEXT, lastName TEXT); CREATE TABLE itemCreators(itemID INT, creatorID INT, orderIndex INT);
             CREATE TABLE deletedItems(itemID INT); CREATE TABLE collections(collectionID INT, collectionName TEXT); CREATE TABLE collectionItems(collectionID INT, itemID INT); CREATE TABLE groups(groupID INT, libraryID INT);
             CREATE TABLE itemNotes(itemID INT, parentItemID INT, note TEXT, title TEXT); CREATE TABLE itemAttachments(itemID INT, parentItemID INT);
             CREATE TABLE itemAnnotations(itemID INT, parentItemID INT, text TEXT, comment TEXT, pageLabel TEXT, sortIndex TEXT);
             INSERT INTO itemTypes VALUES (1, 'journalArticle'), (2, 'note'), (3, 'attachment'), (4, 'annotation');
             INSERT INTO fields VALUES (1, 'title'), (2, 'abstractNote'), (3, 'date'), (4, 'DOI');
             INSERT INTO items VALUES (1, 1, '2026-03-01 12:00:00', '2026-03-01 12:00:00', 1, 'KEY1'), (2, 2, '2026-03-01 12:00:00', '2026-03-01 12:00:00', 1, 'KEY2'), (3, 3, '2026-03-01 12:00:00', '2026-03-01 12:00:00', 1, 'KEY3'), (4, 4, '', '', 1, 'KEY4'), (5, 4, '', '', 1, 'KEY5'), (6, 1, '', '', 2, 'KEY6');
             INSERT INTO itemDataValues VALUES (1, 'On Tides'), (2, 'Why the sea moves.'), (3, '1899-00-00 1899'), (4, '10.1/x'), (5, 'Shared paper');
             INSERT INTO itemData VALUES (1, 1, 1), (1, 2, 2), (1, 3, 3), (1, 4, 4), (6, 1, 5);
             INSERT INTO creators VALUES (1, 'George', 'Darwin'), (2, NULL, 'IPCC'); INSERT INTO itemCreators VALUES (1, 2, 1), (1, 1, 0);
             INSERT INTO collections VALUES (1, 'Sea'); INSERT INTO collectionItems VALUES (1, 1); INSERT INTO groups VALUES (77, 2);
             INSERT INTO itemNotes VALUES (2, 1, '<div><p>Read <b>again</b></p></div>', 'Read again'); INSERT INTO itemAttachments VALUES (3, 1);
             INSERT INTO itemAnnotations VALUES (5, 3, 'second mark', NULL, '9', '2'), (4, 3, 'the moon', 'yes!', '4', '1');",
        );
        let s = rounds(&h, "zotero", || c.execute_batch("INSERT INTO deletedItems VALUES (2); UPDATE itemAnnotations SET comment = 'no!' WHERE itemID = 4; INSERT INTO items VALUES (7, 1, '', '', 1, 'KEY7'); INSERT INTO itemDataValues VALUES (6, 'On Storms'); INSERT INTO itemData VALUES (7, 1, 6)").unwrap());
        s.did(&["marks 1/KEY3", "1/KEY7"], &["note 1/KEY2"]);
        let f = s.get("1/KEY1");
        assert_eq!((f.title.as_str(), f.author.as_str(), f.people.join(", "), f.place.as_str(), f.created), ("On Tides", "George Darwin", "George Darwin, IPCC".into(), "Sea", Some(T)));
        assert_eq!((&f.extra["year"], f.open.as_str(), s.get("2/KEY6").open.as_str()), (&json!("1899"), "zotero://select/library/items/KEY1", "zotero://select/groups/77/items/KEY6"));
        let m = s.get("marks 1/KEY3");
        assert_eq!((m.title.as_str(), words(m).as_str()), ("Highlights in On Tides", "the moon\nno!\n--\nsecond mark"));
        assert!(matches!(&m.parts[0], crowler_core::Part::Text { place, .. } if place == "page 4"));
    }
}

#[test]
fn calibre_in_the_folder_it_names() {
    let h = Home::of(Os::Linux);
    let library = h.path("Books/metadata.db").parent().unwrap().to_path_buf();
    h.write(".config/calibre/global.py.json", json!({ "library_path": library }).to_string());
    h.write("Books/Jane/Emma (1)/cover.jpg", "x");
    let c = h.db(
        "Books/metadata.db",
        "CREATE TABLE books(id INTEGER PRIMARY KEY, title TEXT, timestamp TEXT, pubdate TEXT, series_index REAL, path TEXT, has_cover BOOL, last_modified TEXT);
         CREATE TABLE authors(id INT, name TEXT); CREATE TABLE books_authors_link(id INTEGER PRIMARY KEY, book INT, author INT); CREATE TABLE tags(id INT, name TEXT); CREATE TABLE books_tags_link(book INT, tag INT);
         CREATE TABLE series(id INT, name TEXT); CREATE TABLE books_series_link(book INT, series INT); CREATE TABLE comments(book INT, text TEXT); CREATE TABLE data(book INT, format TEXT, name TEXT);
         INSERT INTO books VALUES (1, 'Emma', '2026-03-01 12:00:00+00:00', '1815-12-23 00:00:00+00:00', 1.0, 'Jane/Emma (1)', 1, '2026-03-01 12:00:00.5+00:00'), (3, 'Sanditon', '', '', 1, 's', 0, '');
         INSERT INTO authors VALUES (1, 'Jane Austen'); INSERT INTO books_authors_link(book, author) VALUES (1, 1); INSERT INTO comments VALUES (1, '<p>Handsome</p>'); INSERT INTO data VALUES (1, 'PDF', 'Emma - Jane'), (1, 'EPUB', 'Emma - Jane');",
    );
    let s = rounds(&h, "calibre", || c.execute_batch("INSERT INTO books VALUES (2, 'Persuasion', '', '', 1, 'p', 0, ''); UPDATE comments SET text = '<p>Handsome, clever &amp; rich</p>'; DELETE FROM books WHERE id = 3").unwrap());
    s.did(&["1", "2"], &["3"]);
    let f = s.get("1");
    assert_eq!((f.author.as_str(), words(f).as_str(), pictures(f), f.created), ("Jane Austen", "Handsome, clever & rich", vec!["cover.jpg".to_string()], Some(T)));
    assert_eq!(f.open, library.join("Jane/Emma (1)/Emma - Jane.epub").to_string_lossy());
}

#[test]
fn anki_of_every_profile() {
    let h = Home::of(Os::Windows);
    let sql = "CREATE TABLE notes(id INTEGER PRIMARY KEY, mod INT, tags TEXT, flds TEXT, sfld); CREATE TABLE cards(id INT, nid INT, did INT); CREATE TABLE decks(id INT, name TEXT);
               INSERT INTO notes VALUES (1772366400000, 1772366400, ' bio ', '<b>What</b> is a cell?' || char(31) || 'The unit of life', 'What is a cell?'), (2, 1, '', 'x' || char(31) || '7', 7);
               INSERT INTO cards VALUES (1, 1772366400000, 5); INSERT INTO decks VALUES (5, 'School' || char(31) || 'Biology');";
    let c = h.db("AppData/Roaming/Anki2/User 1/collection.anki2", sql);
    let second = h.db("AppData/Roaming/Anki2/User 2/collection.anki2", sql);
    let s = rounds(&h, "anki", || {
        c.execute_batch("DELETE FROM notes WHERE id = 2; INSERT INTO notes VALUES (3, 1, '', 'new' || char(31) || 'card', 'new')").unwrap();
        second.execute_batch("UPDATE notes SET flds = 'x' || char(31) || '8' WHERE id = 2").unwrap();
    });
    assert_eq!((s.names().len(), s.put.len(), s.gone.len()), (4, 2, 1));
    let f = s.tray.items.values().find(|f| f.title == "What is a cell?").unwrap();
    assert_eq!((words(f).as_str(), f.place.as_str(), f.created, &f.extra["tags"]), ("What is a cell?\nThe unit of life", "School / Biology", Some(T), &json!("bio")));
}

#[test]
fn books_with_and_without_highlights() {
    let h = Home::new();
    let docs = "Library/Containers/com.apple.iBooksX/Data/Documents";
    let c = h.db(
        &format!("{docs}/BKLibrary/BKLibrary-1-091020131601.sqlite"),
        &format!("CREATE TABLE ZBKLIBRARYASSET(ZASSETID TEXT, ZTITLE TEXT, ZAUTHOR TEXT, ZGENRE TEXT, ZCREATIONDATE REAL, ZLASTOPENDATE REAL); INSERT INTO ZBKLIBRARYASSET VALUES ('B1', 'Dune', 'F. Herbert', 'Fiction', {A}, {A});"),
    );
    let (r, how, mut s) = (h.reader("apple-books"), AppSource::default(), Shelf::default());
    s.read(&*r, &how);
    assert_eq!(s.names(), ["B1"]);
    let marks = h.db(
        &format!("{docs}/AEAnnotation/AEAnnotation_v1.sqlite"),
        &format!(
            "CREATE TABLE ZAEANNOTATION(Z_PK INTEGER PRIMARY KEY, ZANNOTATIONASSETID TEXT, ZANNOTATIONSELECTEDTEXT TEXT, ZANNOTATIONNOTE TEXT, ZANNOTATIONCREATIONDATE REAL, ZANNOTATIONDELETED INT, ZPLLOCATIONRANGESTART INT, ZFUTUREPROOFING5 TEXT);
             INSERT INTO ZAEANNOTATION VALUES (1, 'B1', 'the spice', 'melange', {A}, 0, 9, 'Two'), (2, 'B1', 'fear is the mind-killer', NULL, {A}, 0, 3, 'One'), (3, 'B1', 'x', NULL, {A}, 1, 1, NULL), (4, 'B1', NULL, NULL, {A}, 0, 1, NULL);"
        ),
    );
    s.read(&*r, &how);
    s.did(&["marks B1"], &[]);
    let f = s.get("marks B1");
    assert_eq!((f.title.as_str(), words(f).as_str(), f.open.as_str()), ("Highlights in Dune", "fear is the mind-killer\n--\nthe spice\nmelange", "ibooks://assetid/B1"));
    s.quiet(&*r, &how);
    c.execute_batch("INSERT INTO ZBKLIBRARYASSET VALUES ('B2', 'Emma', 'J. Austen', NULL, 1, 1)").unwrap();
    marks.execute_batch("UPDATE ZAEANNOTATION SET ZANNOTATIONNOTE = 'must flow' WHERE Z_PK = 1").unwrap();
    s.read(&*r, &how);
    s.did(&["B2", "marks B1"], &[]);
    c.execute_batch("DELETE FROM ZBKLIBRARYASSET WHERE ZASSETID = 'B2'").unwrap();
    s.read(&*r, &how);
    s.did(&[], &["B2"]);
}

#[test]
fn podcasts_and_voice_memos() {
    let h = Home::new();
    let c = h.db(
        "Library/Group Containers/243LU875E5.groups.com.apple.podcasts/Documents/MTLibrary.sqlite",
        &format!(
            "CREATE TABLE ZMTPODCAST(Z_PK INTEGER PRIMARY KEY, ZUUID TEXT, ZTITLE TEXT, ZAUTHOR TEXT, ZSUBSCRIBED INT, ZADDEDDATE REAL, ZSTORECOLLECTIONID INT, ZITEMDESCRIPTION TEXT);
             CREATE TABLE ZMTEPISODE(Z_PK INTEGER PRIMARY KEY, ZUUID TEXT, ZTITLE TEXT, ZPODCAST INT, ZPUBDATE REAL, ZPLAYCOUNT INT, ZLASTDATEPLAYED REAL, ZSTORETRACKID INT, ZITEMDESCRIPTION TEXT);
             INSERT INTO ZMTPODCAST VALUES (1, 'P1', 'Deep Sea', 'Radio X', 1, {A}, 42, 'All about squid'), (2, 'P2', 'Other', 'Y', 0, {A}, 43, NULL);
             INSERT INTO ZMTEPISODE VALUES (1, 'E1', 'Giant squid', 1, {A}, 2, {A}, 7, 'Ink'), (2, 'E2', 'Never played', 1, {A}, 0, NULL, 8, NULL), (3, 'E3', 'Whales', 1, {A}, 1, {A}, 9, NULL);"
        ),
    );
    let s = rounds(&h, "apple-podcasts", || c.execute_batch("UPDATE ZMTEPISODE SET ZPLAYCOUNT = 1 WHERE Z_PK = 2; UPDATE ZMTEPISODE SET ZITEMDESCRIPTION = '<p>Ink &amp; arms</p>' WHERE Z_PK = 1; DELETE FROM ZMTEPISODE WHERE Z_PK = 3").unwrap());
    s.did(&["episode E1", "episode E2"], &["episode E3"]);
    let f = s.get("episode E1");
    assert_eq!((words(f).as_str(), f.uses, f.used, f.open.as_str()), ("Ink & arms", 2, Some(T), "podcasts://podcasts.apple.com/podcast/id42?i=7"));

    let c = h.db(
        "Library/Group Containers/group.com.apple.VoiceMemos.shared/Recordings/CloudRecordings.db",
        &format!(
            "CREATE TABLE ZCLOUDRECORDING(ZUNIQUEID TEXT, ZPATH TEXT, ZCUSTOMLABEL TEXT, ZENCRYPTEDTITLE TEXT, ZDATE REAL, ZDURATION REAL, ZEVICTIONDATE REAL);
             INSERT INTO ZCLOUDRECORDING VALUES ('V1', '20260301 120000-AB.m4a', '2026-03-01T12:00:00Z', 'New recording', {A}, 61.5, NULL), ('V2', 'x.m4a', 'Old', NULL, {A}, 1, NULL);"
        ),
    );
    let s = rounds(&h, "apple-voice-memos", || c.execute_batch("UPDATE ZCLOUDRECORDING SET ZEVICTIONDATE = 5 WHERE ZUNIQUEID = 'V2'; UPDATE ZCLOUDRECORDING SET ZENCRYPTEDTITLE = 'Song idea' WHERE ZUNIQUEID = 'V1'; INSERT INTO ZCLOUDRECORDING VALUES ('V3', 'y.m4a', 'Lecture', NULL, 1, 1, NULL)").unwrap());
    s.did(&["V1", "V3"], &["V2"]);
    assert_eq!((s.get("V1").title.as_str(), &s.get("V1").extra["duration"]), ("Song idea", &json!(61.5)));
    assert!(slashes(&s.get("V1").open).ends_with("Recordings/20260301 120000-AB.m4a"));
}

#[test]
fn stickies() {
    let h = Home::new();
    let dir = "Library/Containers/com.apple.Stickies/Data/Library/Stickies";
    h.write(&format!("{dir}/A1.rtfd/TXT.rtf"), br"{\rtf1\ansi\f0 Call mum}");
    let old = h.write(&format!("{dir}/C3.rtfd/TXT.rtf"), br"{\rtf1 Old}");
    let s = rounds(&h, "apple-stickies", || {
        h.write(&format!("{dir}/A1.rtfd/TXT.rtf"), br"{\rtf1\ansi\f0 Call mum\par on Sunday}");
        h.write(&format!("{dir}/B2.rtfd/TXT.rtf"), br"{\rtf1 Wifi code}");
        fs::remove_file(&old).unwrap();
    });
    assert_eq!((s.put.len(), s.gone.len(), words(s.titled("Call mum")).as_str()), (2, 1, "Call mum\non Sunday"));
}

#[test]
fn joplin() {
    let h = Home::of(Os::Linux);
    h.write(".config/joplin-desktop/resources/r1.png", "x");
    let c = h.db(
        ".config/joplin-desktop/database.sqlite",
        &format!(
            "CREATE TABLE folders(id TEXT, title TEXT); CREATE TABLE resources(id TEXT, title TEXT, mime TEXT, file_extension TEXT); CREATE TABLE note_resources(note_id TEXT, resource_id TEXT, is_associated INT);
             CREATE TABLE notes(id TEXT, parent_id TEXT, title TEXT, body TEXT, user_created_time INT, user_updated_time INT, is_todo INT, todo_completed INT, source_url TEXT, author TEXT, is_conflict INT, markup_language INT);
             INSERT INTO folders VALUES ('f1', 'Recipes'); INSERT INTO resources VALUES ('r1', 'pie.png', 'image/png', 'png'); INSERT INTO note_resources VALUES ('n1', 'r1', 1);
             INSERT INTO notes VALUES ('n1', 'f1', 'Apple pie', '6 apples', {T}, {T}, 0, 0, 'https://pie.org', '', 0, 1), ('n2', 'f1', 'Buy apples', '<p>red</p>', {T}, {T}, 1, 5, '', '', 0, 2), ('n3', 'f1', 'Copy', 'x', 1, 1, 0, 0, '', '', 1, 1);"
        ),
    );
    let s = rounds(&h, "joplin", || c.execute_batch("DELETE FROM notes WHERE id = 'n2'; UPDATE notes SET body = '7 apples' WHERE id = 'n1'; INSERT INTO notes VALUES ('n4', 'f1', 'Plum pie', 'plums', 1, 1, 0, 0, '', '', 0, 1)").unwrap());
    s.did(&["n1", "n4"], &["n2"]);
    let f = s.get("n1");
    assert_eq!((f.place.as_str(), words(f).as_str(), pictures(f), &f.extra["link"], f.open.as_str()), ("Recipes", "7 apples", vec!["r1.png".to_string()], &json!("https://pie.org"), "joplin://x-callback-url/openNote?id=n1"));
}

#[test]
fn obsidian_vaults() {
    let h = Home::new();
    let vault = h.write("Notes/My Vault/Projects/Garden.md", "---\ntags: [green, spring]\ncreated: 2026-03-01T12:00:00Z\n---\n# Beds\n![[plan.png|300]] and ![the shed](img/shed%20one.jpg)\n");
    let vault = vault.parent().unwrap().parent().unwrap().to_path_buf();
    h.write("Notes/My Vault/files/plan.png", "x");
    h.write("Notes/My Vault/Projects/img/shed one.jpg", "x");
    h.write("Notes/My Vault/.trash/old.md", "gone");
    let empty = h.write("Notes/My Vault/ריק.md", "");
    h.write("Library/Application Support/obsidian/obsidian.json", json!({"vaults": {"a1": {"path": vault, "ts": 1}, "b2": {"path": "/no/longer/there"}}}).to_string());
    h.write("Notes/My Vault/Projects/Shed.md", "a door");
    let s = rounds(&h, "obsidian", || {
        fs::remove_file(&empty).unwrap();
        h.write("Notes/My Vault/Projects/Shed.md", "a door and two windows");
        h.write("Notes/My Vault/Projects/Fence.md", "20 posts");
    });
    assert_eq!((s.put.len(), s.gone.len(), words(s.titled("Shed")).as_str()), (2, 1, "a door and two windows"));
    let f = s.titled("Garden");
    assert_eq!((f.place.as_str(), f.created, &f.extra["tags"], pictures(f)), ("My Vault / Projects", Some(T), &json!(["green", "spring"]), vec!["plan.png".to_string(), "shed one.jpg".into()]));
    assert!(words(f).starts_with("# Beds") && f.open.starts_with(if cfg!(windows) { "obsidian://open?path=C%3A" } else { "obsidian://open?path=%2F" }) && f.open.replace("%5C", "%2F").ends_with("My%20Vault%2FProjects%2FGarden.md"));
    // a vault, or a folder in it, left out
    let (r, mut s) = (h.reader("obsidian"), s);
    s.read(&*r, &AppSource { skip: vec!["projects".into()], ..Default::default() });
    assert!(s.names().is_empty());
    // or another folder altogether
    s.read(&*r, &AppSource { with: json!({"folder": vault.join("Projects")}).as_object().unwrap().clone(), ..Default::default() });
    assert_eq!(s.names().len(), 3);
}

#[test]
fn articles_and_sticky_notes_and_kobo() {
    let h = Home::new();
    let c = h.db(
        "Library/Containers/com.ranchero.NetNewsWire-Evergreen/Data/Library/Application Support/NetNewsWire/Accounts/OnMyMac/DB.sqlite3",
        "CREATE TABLE articles(articleID TEXT, title TEXT, contentHTML TEXT, contentText TEXT, url TEXT, externalURL TEXT, summary TEXT, datePublished REAL, dateModified REAL);
         CREATE TABLE statuses(articleID TEXT, read INT, starred INT, dateArrived REAL);
         INSERT INTO articles VALUES ('a1', 'Bees', '<p>They sleep</p>', NULL, 'https://x.org/bees', NULL, NULL, 1772366400, NULL), ('a2', 'Unread', NULL, 'x', '/System/Applications/Calculator.app', NULL, NULL, 1, NULL), ('a3', 'Wasps', NULL, 'x', NULL, NULL, NULL, 1, NULL),
           ('a4', 'Moths', NULL, 'x', 'vscode://some.extension/run', NULL, NULL, 1, NULL), ('a5', 'Flies', NULL, 'x', '../../../../x.command', NULL, NULL, 1, NULL);
         INSERT INTO statuses VALUES ('a1', 1, 0, 1), ('a2', 0, 0, 1), ('a3', 1, 0, 1), ('a4', 1, 1, 1), ('a5', 1, 1, 1);",
    );
    let s = rounds(&h, "netnewswire", || c.execute_batch("UPDATE statuses SET starred = 1 WHERE articleID = 'a2'; UPDATE articles SET contentHTML = '<p>They <i>dance</i></p>' WHERE articleID = 'a1'; DELETE FROM articles WHERE articleID = 'a3'").unwrap());
    assert_eq!((s.put.len(), s.gone.len(), words(s.titled("Bees")).as_str(), s.titled("Unread").starred), (2, 1, "They dance", true));
    assert_eq!(["Bees", "Unread", "Moths", "Flies"].map(|t| s.titled(t).open.as_str()), ["https://x.org/bees", "", "", ""], "the author of a feed names no programs");

    let h = Home::of(Os::Windows);
    let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let c = h.db(
        "AppData/Local/Packages/Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe/LocalState/plum.sqlite",
        &format!("CREATE TABLE Note(Id TEXT, Text TEXT, CreatedAt INT, UpdatedAt INT, DeletedAt INT); INSERT INTO Note VALUES ('s1', '\\id={id} Buy tea' || char(10) || '\\id={id} and cake', 639079632000000000, 639079632000000000, NULL), ('s2', '', 1, 1, NULL), ('s3', 'old', 1, 1, NULL), ('s4', 'one', 1, 1, NULL);"),
    );
    let s = rounds(&h, "windows-sticky-notes", || c.execute_batch("UPDATE Note SET Text = 'plain' WHERE Id = 's2'; UPDATE Note SET Text = 'two' WHERE Id = 's4'; UPDATE Note SET DeletedAt = 5 WHERE Id = 's3'").unwrap());
    s.did(&["s2", "s4"], &["s3"]);
    assert_eq!((s.get("s1").title.as_str(), words(s.get("s1")).as_str(), s.get("s1").created), ("Buy tea", "Buy tea\nand cake", Some(T)));

    let c = h.db(
        "AppData/Local/Kobo/Kobo Desktop Edition/Kobo.sqlite",
        "CREATE TABLE Bookmark(VolumeID TEXT, Text TEXT, Annotation TEXT, DateCreated TEXT); CREATE TABLE content(ContentID TEXT, Title TEXT, Attribution TEXT);
         INSERT INTO content VALUES ('v1', 'Emma', 'Jane Austen'), ('v2', 'Dune', 'F. Herbert'), ('v3', 'Momo', 'M. Ende'); INSERT INTO Bookmark VALUES ('v1', 'rich', NULL, '2026-03-01T12:00:00.000'), ('v1', NULL, NULL, ''), ('v2', 'spice', NULL, '');",
    );
    let s = rounds(&h, "kobo", || c.execute_batch("INSERT INTO Bookmark VALUES ('v1', 'clever', 'ha', '2026-03-02T12:00:00.000'), ('v3', 'time', NULL, ''); DELETE FROM Bookmark WHERE VolumeID = 'v2'").unwrap());
    s.did(&["marks v1", "marks v3"], &["marks v2"]);
    assert_eq!(words(s.get("marks v1")), "rich\n--\nclever\nha");
}

#[test]
fn own_recipes_and_what_is_wrong_with_them() {
    let h = Home::new();
    let own = h.path("recipes/x").parent().unwrap().to_path_buf();
    h.write("recipes/mine.toml", "id = 'mine'\nname = 'Mine'\nabout = 'x'\n[files]\nmacos = ['~/mine/*.json']\nuse = 'all'\n[[read]]\nfrom = 'json'\nkind = 'note'\ndates = 'unix-ms'\nitems = 'notes.*'\nopen = 'mine://{ext}'\n[read.fields]\next = '$key'\ntitle = 'meta.name'\ntext = 'lines'\ncreated = 'meta.at'\n");
    h.write("recipes/things.toml", "id = 'things'\nname = 'My Things'\nabout = 'x'\n[files]\n[[read]]\nkind = 'task'\nsql = 'SELECT 1 AS ext'\n");
    h.write("recipes/typo.toml", "id = 'typo'\nname = 'Typo'\nabout = 'x'\n[files]\n[[read]]\nkind = 'tasks'\nsql = 'SELECT 1'\n");
    h.write("recipes/broken.toml", "id = 'broken\n");
    h.write("recipes/column.toml", "id = 'column'\nname = 'Column'\nabout = 'x'\n[files]\nmacos = ['~/c.db']\n[[read]]\nkind = 'note'\nsql = 'SELECT n.a AS ext, n.b AS titel FROM n'\n");
    h.write("mine/a.json", json!({"notes": {"k/1": {"meta": {"name": "One", "at": T}, "lines": ["a", "b"]}, "k2": {"meta": {}, "lines": []}}}).to_string());
    h.db("c.db", "CREATE TABLE n(a, b); INSERT INTO n VALUES (1, 2)");
    let all = readers_in(&h.here(), Some(&own));
    let find = |id: &str| all.iter().find(|r| r.id() == id).unwrap();
    assert_eq!((find("things").name(), all.iter().filter(|r| r.id() == "things").count()), ("My Things", 1));
    for (id, says) in [("typo", "\"tasks\", but it must be one of: file, document"), ("broken", "broken.toml: ")] {
        assert!(matches!(find(id).access(), Access::Needs { how, .. } if how.contains(says)), "{id}: {:?}", find(id).access());
    }
    let mut s = Shelf::default();
    s.read(&**find("mine"), &AppSource::default());
    let f = s.titled("One");
    assert_eq!((words(f).as_str(), f.open.as_str(), f.created, s.names().len()), ("a\nb", "mine://k%2F1", Some(T), 1));
    let mut s = Shelf::default();
    s.read(&**find("column"), &AppSource::default());
    assert!(s.tray.warnings[0].contains("does not know the column \"titel\""), "{:?}", s.tray.warnings);
    assert!(Recipe::parse("id = 'x'\nname = 'X'\nabout = ''\nread = []\n[files]").is_err());
}

#[test]
fn a_column_an_older_version_lacks() {
    let h = Home::new();
    let path = "Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data/database.sqlite";
    // Bear without pins or locks, then one without the text itself
    let c = h.db(path, "CREATE TABLE ZSFNOTE(Z_PK INTEGER PRIMARY KEY, ZUNIQUEIDENTIFIER TEXT, ZTITLE TEXT, ZTEXT TEXT, ZCREATIONDATE REAL, ZMODIFICATIONDATE REAL, ZTRASHED INTEGER); CREATE TABLE ZSFNOTEFILE(Z_PK INTEGER, ZNOTE INTEGER, ZFILENAME TEXT, ZUNIQUEIDENTIFIER TEXT); INSERT INTO ZSFNOTE VALUES (1, 'N1', 'a', 'b', 1, 1, 0);");
    let (r, mut s) = (h.reader("bear"), Shelf::default());
    s.read(&*r, &AppSource::default());
    assert_eq!((s.names(), s.tray.warnings.len()), (vec!["N1"], 0));
    c.execute_batch("ALTER TABLE ZSFNOTE RENAME COLUMN ZTITLE TO ZHEADING").unwrap();
    s.read(&*r, &AppSource::default());
    assert!(s.tray.warnings[0].contains("has no n.ZTITLE"), "{:?}", s.tray.warnings);
    assert_eq!(s.names(), ["N1"], "what was known stays when it cannot be read");
}

#[test]
fn the_example_in_the_guide_works() {
    let guide = include_str!("../../../../docs/recipes.md");
    let toml = guide.split("```toml\n").nth(1).unwrap().split("```").next().unwrap();
    let h = Home::new();
    h.write("mine/pantry.toml", toml);
    // an older version of the app, without favourites
    h.db(
        "Library/Application Support/Pantry/pantry-1.db",
        "CREATE TABLE categories(id INT, name TEXT); CREATE TABLE recipes(uuid TEXT, name TEXT, body TEXT, category_id INT, created_at INT, updated_at INT, photo_path TEXT, servings INT, deleted INT);
         INSERT INTO categories VALUES (1, 'Soups'); INSERT INTO recipes VALUES ('r 1', 'Leek soup', 'Cut the leeks.', 1, 1772366400, 1772366400, 'photos/leek.jpg', 4, 0), ('r2', 'Gone', '', 1, 0, 0, NULL, 1, 1);",
    );
    h.write("Library/Application Support/Pantry/photos/leek.jpg", "x");
    let all = readers_in(&h.here(), Some(&h.here().home.join("mine")));
    let r = all.iter().find(|r| r.id() == "pantry").unwrap();
    assert_eq!(r.access(), Access::Ready);
    let mut s = Shelf::default();
    s.read(&**r, &AppSource::default());
    assert_eq!((s.names(), s.tray.warnings.clone()), (vec!["r 1"], vec![]));
    let f = s.get("r 1");
    assert_eq!((f.title.as_str(), f.place.as_str(), f.open.as_str(), f.created, pictures(f).len(), &f.extra["servings"]), ("Leek soup", "Soups", "pantry://recipe/r%201", Some(T), 1, &json!(4)));
}

#[test]
fn no_two_readers_have_the_same_id_and_the_guide_names_them_all() {
    let guide = include_str!("../../../../docs/readers.md");
    let h = Home::new();
    let mut ids: Vec<String> = readers_in(&h.here(), None).iter().map(|r| r.id().to_string()).chain(crowler_apps::browsers_in(&h.here()).into_iter().map(|b| b.id)).collect();
    ids.sort();
    let all = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), all);
    let missing: Vec<&String> = ids.iter().filter(|i| !guide.contains(&format!("(`{i}`)"))).collect();
    assert!(missing.is_empty(), "docs/readers.md does not name {missing:?}");
}
