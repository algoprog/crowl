use std::io::Write;

use crowler_core::config::AppSource;
use crowler_core::source::Done;
use crowler_core::{Kind, Media, Part};
use plist::{Dictionary, Uid, Value as Plist};
use serde_json::json;

use crate::kit::*;

// a message in the protobuf format, written field by field
fn varint(mut n: u64) -> Vec<u8> {
    let mut b = vec![];
    while n >= 0x80 {
        b.push(n as u8 | 0x80);
        n >>= 7;
    }
    b.push(n as u8);
    b
}
fn num(field: u64, n: u64) -> Vec<u8> {
    [varint(field << 3), varint(n)].concat()
}
fn msg(field: u64, parts: &[Vec<u8>]) -> Vec<u8> {
    let b = parts.concat();
    [varint(field << 3 | 2), varint(b.len() as u64), b].concat()
}
fn str(field: u64, s: &str) -> Vec<u8> {
    msg(field, &[s.as_bytes().to_vec()])
}
fn zip(b: &[u8]) -> Vec<u8> {
    let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    z.write_all(b).unwrap();
    z.finish().unwrap()
}

/// A run of characters: how many (as UTF-16), its paragraph style, and more.
fn run(words: &str, style: &[Vec<u8>], more: &[Vec<u8>]) -> Vec<u8> {
    let mut parts = vec![num(1, words.encode_utf16().count() as u64)];
    if !style.is_empty() {
        parts.push(msg(2, style));
    }
    parts.extend(more.iter().cloned());
    msg(5, &parts)
}
type Run<'a> = (&'a str, Vec<Vec<u8>>, Vec<Vec<u8>>);
fn note(runs: &[Run]) -> Vec<u8> {
    let words: String = runs.iter().map(|r| r.0).collect();
    let mut parts = vec![str(2, &words)];
    parts.extend(runs.iter().map(|(w, s, m)| run(w, s, m)));
    zip(&msg(2, &[num(2, 0), msg(3, &parts)]))
}
fn attached(id: &str, kind: &str) -> Vec<u8> {
    msg(12, &[str(1, id), str(2, kind)])
}

/// A table of two rows and two columns, as objects that point at each other.
fn table(cells: [[&str; 2]; 2]) -> Vec<u8> {
    let ids: Vec<Vec<u8>> = (0..8u8).map(|i| vec![i + 1; 16]).collect();
    let object = |i: u64| vec![num(6, i)];
    let mut objects: Vec<Vec<u8>> = vec![];
    // 0: the table; 1: rows; 2: columns; 3: cells; 4..12: what stands for each id; then a list for each column, and the cells
    let entry = |key: u64, to: u64| msg(3, &[num(1, key), msg(2, &object(to))]);
    objects.push(msg(3, &[msg(13, &[num(1, 0), entry(0, 1), entry(1, 2), entry(2, 3)])]));
    let order = |list: [usize; 2], maps: [(u64, u64); 2]| {
        let array = msg(1, &[msg(1, &[str(2, "")]), msg(2, &[num(1, 0), msg(2, &[ids[list[0]].clone()])]), msg(2, &[num(1, 1), msg(2, &[ids[list[1]].clone()])])]);
        let contents = msg(2, &maps.map(|(k, v)| msg(1, &[msg(1, &object(k)), msg(2, &object(v))])));
        msg(3, &[msg(16, &[msg(1, &[array, contents])])])
    };
    objects.push(order([0, 1], [(4, 6), (5, 7)]));
    objects.push(order([4, 5], [(8, 10), (9, 11)]));
    objects.push(msg(3, &[msg(6, &[msg(1, &[msg(1, &object(10)), msg(2, &object(12))]), msg(1, &[msg(1, &object(11)), msg(2, &object(13))])])]));
    for i in 0..8 {
        objects.push(msg(3, &[msg(13, &[num(1, 1), msg(3, &[num(1, 0), msg(2, &[num(2, i)])])])]));
    }
    for column in 0..2u64 {
        objects.push(msg(3, &[msg(6, &[0u64, 1].map(|row| msg(1, &[msg(1, &object(6 + row)), msg(2, &object(14 + column * 2 + row))])))]));
    }
    for column in 0..2 {
        for row in &cells {
            objects.push(msg(3, &[msg(10, &[str(2, row[column])])]));
        }
    }
    let keys = ["crRows", "crColumns", "cellColumns"].map(|k| str(4, k)).concat();
    let types = ["com.apple.notes.ICTable", "com.apple.CRDT.NSUUID"].map(|k| str(5, k)).concat();
    let all_ids: Vec<u8> = ids.iter().flat_map(|i| msg(6, std::slice::from_ref(i))).collect();
    zip(&msg(2, &[num(2, 0), msg(3, &[objects.concat(), keys, types, all_ids])]))
}

#[test]
fn notes_with_lists_tables_tags_and_pictures() {
    let h = Home::new();
    let dir = "Library/Group Containers/group.com.apple.notes";
    let c = h.db(
        &format!("{dir}/NoteStore.sqlite"),
        &format!(
            "CREATE TABLE ZICNOTEDATA(Z_PK INTEGER PRIMARY KEY, ZNOTE INT, ZDATA BLOB);
             CREATE TABLE ZICCLOUDSYNCINGOBJECT(Z_PK INTEGER PRIMARY KEY, ZIDENTIFIER TEXT, ZTITLE TEXT, ZTITLE1 TEXT, ZTITLE2 TEXT, ZNAME TEXT, ZFOLDER INT, ZPARENT INT, ZOWNER INT, ZFOLDERTYPE INT, ZACCOUNT7 INT, ZCREATIONDATE1 REAL, ZCREATIONDATE3 REAL, ZMODIFICATIONDATE1 REAL,
                ZISPINNED INT, ZSNIPPET TEXT, ZMARKEDFORDELETION INT, ZISPASSWORDPROTECTED INT, ZTYPEUTI TEXT, ZNOTE INT, ZMEDIA INT, ZFILENAME TEXT, ZALTTEXT TEXT, ZURLSTRING TEXT, ZMERGEABLEDATA1 BLOB, ZOCRSUMMARY TEXT);
             INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZNAME) VALUES (1, 'iCloud');
             INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZTITLE2, ZPARENT, ZOWNER, ZFOLDERTYPE) VALUES (2, 'House', NULL, 1, 0), (3, 'Kitchen', 2, 1, 0), (4, 'Recently Deleted', NULL, 1, 1);
             INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZIDENTIFIER, ZTITLE1, ZFOLDER, ZACCOUNT7, ZCREATIONDATE3, ZMODIFICATIONDATE1, ZISPINNED, ZISPASSWORDPROTECTED) VALUES
                (10, 'NOTE-1', 'Groceries 🥕', 3, 1, {A}, {A} + 60, 1, 0), (11, 'NOTE-2', 'Secret', 3, 1, {A}, {A}, 0, 1), (12, 'NOTE-3', 'Old', 4, 1, {A}, {A}, 0, 0), (13, 'NOTE-4', '', 2, 1, {A}, {A}, 0, 0);
             INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZIDENTIFIER, ZTYPEUTI, ZNOTE, ZMEDIA, ZALTTEXT, ZOCRSUMMARY) VALUES (20, 'AAAAAAAA-0000-0000-0000-000000000001', 'public.jpeg', 10, 30, NULL, 'EXIT'), (21, 'AT-TABLE', 'com.apple.notes.table', 10, NULL, NULL, NULL), (22, 'AT-TAG', 'com.apple.notes.inlinetextattachment.hashtag', 10, NULL, '#food', NULL);
             INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZIDENTIFIER, ZFILENAME) VALUES (30, 'BBBBBBBB-0000-0000-0000-000000000002', 'fridge.jpg');"
        ),
    );
    h.write(&format!("{dir}/Accounts/ACC/Media/BBBBBBBB-0000-0000-0000-000000000002/1_GEN/fridge.jpg"), "x");
    let list = |n: u64| vec![num(1, n)];
    let ticked = |done: u64| vec![num(1, 103), msg(5, &[str(1, "u"), num(2, done)])];
    let body = |last: &str| {
        note(&[
            ("Groceries 🥕\n", vec![], vec![]),
            ("milk\n", ticked(1), vec![]),
            ("eggs\n", ticked(0), vec![]),
            ("first\n", list(102), vec![]),
            ("second\n", list(102), vec![]),
            ("deep\n", vec![num(1, 100), num(4, 1)], vec![]),
            ("\u{fffc}", vec![], vec![attached("AT-TABLE", "com.apple.notes.table")]),
            ("\nsee ", vec![], vec![]),
            ("this", vec![], vec![str(9, "https://x.org/a")]),
            (" ", vec![], vec![]),
            ("\u{fffc}", vec![], vec![attached("AT-TAG", "com.apple.notes.inlinetextattachment.hashtag")]),
            ("\n\u{fffc}", vec![], vec![attached("AAAAAAAA-0000-0000-0000-000000000001", "public.jpeg")]),
            (last, vec![], vec![]),
        ])
    };
    c.execute("INSERT INTO ZICNOTEDATA VALUES (1, 10, ?1), (2, 11, x'00'), (3, 12, ?1), (4, 13, ?2)", rusqlite::params![body("\nעברית"), note(&[("no title at all", vec![], vec![])])]).unwrap();
    c.execute("UPDATE ZICCLOUDSYNCINGOBJECT SET ZMERGEABLEDATA1 = ?1 WHERE Z_PK = 21", [table([["what", "how many"], ["leeks", "3"]])]).unwrap();

    let (r, how, mut s) = (h.reader("apple-notes"), AppSource::default(), Shelf::default());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!((s.names(), s.tray.warnings.len()), (vec!["NOTE-1", "NOTE-4"], 0));
    let f = s.get("NOTE-1");
    assert_eq!(words(f), "[x] milk\n[ ] eggs\n1. first\n2. second\n  - deep\n\nwhat | how many\nleeks | 3\n\nsee this (https://x.org/a) #food\n\nעברית");
    assert_eq!((f.place.as_str(), f.starred, f.created, f.modified, &f.extra["tags"], f.open.as_str()), ("iCloud / House / Kitchen", true, Some(T), Some(T + 60_000), &json!(["food"]), "notes://showNote?identifier=NOTE-1"));
    assert_eq!(pictures(f), ["fridge.jpg"]);
    assert!(f.parts.iter().any(|p| matches!(p, Part::Picture { words, .. } if words == "EXIT")));
    s.quiet(&*r, &how);
    c.execute_batch(&format!("UPDATE ZICCLOUDSYNCINGOBJECT SET ZFOLDER = 4 WHERE Z_PK = 13; UPDATE ZICCLOUDSYNCINGOBJECT SET ZMODIFICATIONDATE1 = {A} + 99 WHERE Z_PK = 10;")).unwrap();
    c.execute("UPDATE ZICNOTEDATA SET ZDATA = ?1 WHERE ZNOTE = 10", [body("\nmore")]).unwrap();
    s.read(&*r, &how);
    s.did(&["NOTE-1"], &["NOTE-4"]);
    assert!(words(s.get("NOTE-1")).ends_with("more"));
    c.execute_batch(&format!("INSERT INTO ZICCLOUDSYNCINGOBJECT(Z_PK, ZIDENTIFIER, ZTITLE1, ZFOLDER, ZACCOUNT7, ZCREATIONDATE3, ZMODIFICATIONDATE1) VALUES (14, 'NOTE-5', 'New', 2, 1, {A}, {A})")).unwrap();
    c.execute("INSERT INTO ZICNOTEDATA VALUES (5, 14, ?1)", [note(&[("New\nand short", vec![], vec![])])]).unwrap();
    s.read(&*r, &how);
    s.did(&["NOTE-5"], &[]);
    s.read(&*r, &AppSource { skip: vec!["Kitchen".into()], ..Default::default() });
    assert_eq!(s.names(), ["NOTE-5"], "the other one is in Kitchen");
}

fn archived_place(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut address = Dictionary::new();
    let mut objects = vec![Plist::String("$null".into()), Plist::Dictionary(Dictionary::new())];
    for (k, v) in parts {
        address.insert(k.to_string(), Plist::Uid(Uid::new(objects.len() as u64)));
        objects.push(Plist::String(v.to_string()));
    }
    objects.push(Plist::Dictionary(address));
    let mut all = Dictionary::new();
    all.insert("$objects".into(), Plist::Array(objects));
    let mut b = vec![];
    Plist::Dictionary(all).to_writer_binary(&mut b).unwrap();
    b
}

#[test]
fn photos_with_albums_people_and_places() {
    let h = Home::new();
    let lib = "Pictures/Photos Library.photoslibrary";
    let c = h.db(
        &format!("{lib}/database/Photos.sqlite"),
        &format!(
            "CREATE TABLE ZASSET(Z_PK INTEGER PRIMARY KEY, ZUUID TEXT, ZDIRECTORY TEXT, ZFILENAME TEXT, ZKIND INT, ZKINDSUBTYPE INT, ZDATECREATED REAL, ZMODIFICATIONDATE REAL, ZFAVORITE INT, ZWIDTH INT, ZHEIGHT INT, ZDURATION REAL, ZTRASHEDSTATE INT, ZHIDDEN INT, ZLATITUDE REAL, ZLONGITUDE REAL);
             CREATE TABLE ZADDITIONALASSETATTRIBUTES(Z_PK INTEGER PRIMARY KEY, ZASSET INT, ZTITLE TEXT, ZORIGINALFILENAME TEXT, ZREVERSELOCATIONDATA BLOB); CREATE TABLE ZASSETDESCRIPTION(ZASSETATTRIBUTES INT, ZLONGDESCRIPTION TEXT);
             CREATE TABLE ZGENERICALBUM(Z_PK INTEGER PRIMARY KEY, ZTITLE TEXT, ZKIND INT, ZTRASHEDSTATE INT); CREATE TABLE Z_30ASSETS(Z_30ALBUMS INT, Z_3ASSETS INT, Z_FOK_3ASSETS INT);
             CREATE TABLE ZPERSON(Z_PK INTEGER PRIMARY KEY, ZFULLNAME TEXT, ZDISPLAYNAME TEXT); CREATE TABLE ZDETECTEDFACE(ZASSETFORFACE INT, ZPERSONFORFACE INT);
             INSERT INTO ZASSET VALUES (1, 'P1', 'A', 'P1.heic', 0, 0, {A}, {A}, 1, 4032, 3024, 0, 0, 0, 41.9, 12.5), (2, 'P2', 'B', 'P2.jpeg', 0, 10, {A}, {A}, 0, 100, 200, 0, 0, 0, -180, -180), (3, 'P3', 'C', 'P3.jpeg', 0, 0, {A}, {A}, 0, 1, 1, 0, 0, 1, 0, 0),
                                      (4, 'P4', 'D', 'P4.jpeg', 0, 0, {A}, {A}, 0, 1, 1, 0, 1, 0, 0, 0), (5, 'P5', 'E', 'P5.mov', 1, 0, {A}, {A}, 0, 1, 1, 12.5, 0, 0, 0, 0);
             INSERT INTO ZADDITIONALASSETATTRIBUTES(Z_PK, ZASSET, ZTITLE, ZORIGINALFILENAME) VALUES (1, 1, NULL, 'IMG_1.HEIC'), (2, 2, NULL, 'Screenshot.png'), (5, 5, 'Waves', 'IMG_5.MOV');
             INSERT INTO ZASSETDESCRIPTION VALUES (1, 'Ice cream by the river'); INSERT INTO ZGENERICALBUM VALUES (1, 'Italy 🇮🇹', 2, 0), (2, 'smart', 1505, 0), (3, 'thrown away', 2, 1); INSERT INTO Z_30ASSETS VALUES (1, 1, 5), (2, 1, 5), (3, 1, 5);
             INSERT INTO ZPERSON VALUES (1, 'Ana Li', 'Ana'), (2, '', ''); INSERT INTO ZDETECTEDFACE VALUES (1, 1), (1, 2);"
        ),
    );
    c.execute("UPDATE ZADDITIONALASSETATTRIBUTES SET ZREVERSELOCATIONDATA = ?1 WHERE Z_PK = 1", [archived_place(&[("_city", "Rome"), ("_state", "Lazio"), ("_country", "Italy"), ("_ISOCountryCode", "IT")])]).unwrap();
    // the first is only in iCloud, with two smaller copies here
    h.write(&format!("{lib}/resources/derivatives/A/P1_1_105_c.jpeg"), "larger");
    h.write(&format!("{lib}/resources/derivatives/masters/A/P1_4_5005_c.jpeg"), "tiny");
    h.write(&format!("{lib}/originals/B/P2.jpeg"), "x");
    h.write(&format!("{lib}/originals/E/P5.mov"), "x");
    let (r, how, mut s) = (h.reader("apple-photos"), AppSource::default(), Shelf::default());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!(s.names(), ["P1", "P2", "P5"]);
    let f = s.get("P1");
    assert_eq!((f.kind, f.title.as_str(), f.place.as_str(), f.people.join(","), f.created, f.starred), (Some(Kind::Image), "Ice cream by the river", "Italy 🇮🇹", "Ana Li".into(), Some(T), true));
    let Part::Picture { media: Media::File(p), words, page: false, .. } = &f.parts[0] else { panic!("{:?}", f.parts) };
    assert!(p.ends_with("P1_1_105_c.jpeg"));
    assert_eq!(words, "Ice cream by the river\nwith Ana Li\nRome, Lazio, Italy\nalbum: Italy 🇮🇹");
    assert_eq!((&f.extra["where"], &f.extra["only_in_icloud"], &f.extra["lat"]), (&json!("Rome, Lazio, Italy"), &json!(true), &json!(41.9)));
    let f = s.get("P2");
    assert!(matches!(&f.parts[0], Part::Picture { media: Media::File(p), page: true, .. } if slashes(p).ends_with("originals/B/P2.jpeg")));
    assert!(!f.extra.contains_key("lat"));
    let v = s.get("P5");
    assert_eq!((v.kind, v.title.as_str(), &v.extra["duration"], words_of(v)), (Some(Kind::Video), "Waves", &json!(12.5), "Waves".to_string()));
    s.quiet(&*r, &how);
    c.execute_batch("UPDATE ZASSET SET ZTRASHEDSTATE = 1 WHERE Z_PK = 2; UPDATE ZASSETDESCRIPTION SET ZLONGDESCRIPTION = 'Gelato'").unwrap();
    s.read(&*r, &how);
    s.did(&["P1"], &["P2"]);
    c.execute_batch(&format!("INSERT INTO ZASSET VALUES (6, 'P6', 'F', 'P6.jpeg', 0, 0, {A}, {A}, 0, 1, 1, 0, 0, 0, 0, 0)")).unwrap();
    h.write(&format!("{lib}/originals/F/P6.jpeg"), "x");
    s.read(&*r, &how);
    s.did(&["P6"], &[]);
}

fn words_of(f: &crowler_core::Found) -> String {
    words(f)
}

#[test]
fn photos_of_an_older_macos() {
    let h = Home::new();
    h.db(
        "Pictures/Photos Library.photoslibrary/database/Photos.sqlite",
        &format!("CREATE TABLE ZGENERICASSET(Z_PK INTEGER PRIMARY KEY, ZUUID TEXT, ZDIRECTORY TEXT, ZFILENAME TEXT, ZKIND INT, ZDATECREATED REAL); CREATE TABLE ZADDITIONALASSETATTRIBUTES(Z_PK INTEGER PRIMARY KEY, ZASSET INT); INSERT INTO ZGENERICASSET VALUES (1, 'P1', 'A', 'P1.jpeg', 0, {A});"),
    );
    h.write("Pictures/Photos Library.photoslibrary/originals/A/P1.jpeg", "x");
    let mut s = Shelf::default();
    s.read(&*h.reader("apple-photos"), &AppSource::default());
    assert_eq!(pictures(s.get("P1")), ["P1.jpeg"]);
}
