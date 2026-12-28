use crowler_apps::{Browser, Os, browsers_in, read_browser};
use crowler_core::Kind;
use crowler_core::config::Browsers;
use crowler_core::source::{Access, Sink};
use plist::{Dictionary, Value as Plist};
use serde_json::json;

use crate::kit::*;

/// 1 January 1601 to 1970, in microseconds.
const W: i64 = 11_644_473_600_000_000;

fn on(id: &str) -> Browsers {
    Browsers { on: vec![id.into()], days: 0, ..Default::default() }
}
fn of(h: &Home, id: &str) -> Browser {
    browsers_in(&h.here()).into_iter().find(|b| b.id == id).unwrap()
}
fn read(s: &mut Shelf, b: &Browser, how: &Browsers) {
    s.round(|s| read_browser(b, how, s)).unwrap();
}
fn quiet(s: &mut Shelf, b: &Browser, how: &Browsers) {
    read(s, b, how);
    assert!(s.put.is_empty() && s.gone.is_empty() && s.tray.used.is_empty(), "put {:?}, lost {:?}, used {:?}", s.put, s.gone, s.tray.used);
}
fn titles(s: &Shelf) -> Vec<&str> {
    let mut t: Vec<&str> = s.tray.items.values().map(|f| f.title.as_str()).collect();
    t.sort();
    t
}

const CHROME: &str = "CREATE TABLE urls(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INT, typed_count INT, last_visit_time INT, hidden INT); CREATE TABLE visits(id INTEGER PRIMARY KEY, url INT, visit_time INT);";

fn visit(c: &rusqlite::Connection, id: i64, url: &str, title: &str, count: i64, at: i64) {
    c.execute("INSERT INTO urls VALUES (?1, ?2, ?3, ?4, 0, ?5, 0)", rusqlite::params![id, url, title, count, at * 1000 + W]).unwrap();
    c.execute("INSERT INTO visits(url, visit_time) VALUES (?1, ?2)", [id, at * 1000 + W]).unwrap();
}

#[test]
fn chrome_and_its_profiles() {
    // last week: what is missing now was deleted, not forgotten
    let t = crowler_core::now() - 7 * 86_400_000;
    let h = Home::new();
    let dir = "Library/Application Support/Google/Chrome";
    let c = h.db(&format!("{dir}/Default/History"), CHROME);
    let work = h.db(&format!("{dir}/Profile 1/History"), CHROME);
    h.write(&format!("{dir}/Local State"), json!({"profile": {"info_cache": {"Default": {"name": "Home 🏠"}, "Profile 1": {"name": "Work"}}}}).to_string());
    let marks = |name: &str| {
        json!({"roots": {"bookmark_bar": {"type": "folder", "name": "Bookmarks bar", "children": [{"type": "folder", "name": "Recipes", "children": [
            {"type": "url", "name": name, "url": "https://bread.example/sourdough?utm_source=x", "date_added": (t * 1000 + W).to_string()}, {"type": "url", "name": "script", "url": "javascript:void(0)"}]}]},
            "other": {"children": [{"type": "url", "name": "", "url": "http://plain.example/", "date_added": "0"}]}, "synced": {"children": []}}})
        .to_string()
    };
    h.write(&format!("{dir}/Default/Bookmarks"), marks("Sourdough"));
    visit(&c, 1, "https://bread.example/sourdough", "Sourdough for beginners", 3, t);
    visit(&c, 2, "https://www.google.com/search?q=bread", "bread - Google Search", 9, t);
    visit(&c, 3, "https://news.example/a?fbclid=1#top", "(2) אתר חדשות", 1, t);
    visit(&c, 4, "https://news.example/b", "", 1, t);
    visit(&c, 5, "https://files.example/The%20plan.pdf", "", 1, t);
    visit(&c, 6, "https://www.bank.example/account", "My bank", 4, t);
    visit(&work, 1, "http://www.news.example/a/", "News in Hebrew", 2, t + 5000);

    let b = of(&h, "chrome");
    assert_eq!((b.access.clone(), b.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()), (Access::Ready, vec!["Home 🏠", "Work"]));
    let mut s = Shelf::default();
    read(&mut s, &b, &Browsers::default());
    assert!(s.names().is_empty(), "nothing is read before it is switched on");
    let how = Browsers { skip: vec!["bank.example".into()], ..on("chrome") };
    read(&mut s, &b, &how);
    assert_eq!(s.tray.warnings, Vec::<String>::new());
    assert_eq!(titles(&s), ["News in Hebrew", "Sourdough", "The plan.pdf", "plain.example"]);
    let f = s.titled("Sourdough");
    assert_eq!((f.kind, f.starred, f.uses, f.used, f.created, f.open.as_str(), f.place.as_str()), (Some(Kind::Bookmark), true, 3, Some(t), Some(t), "https://bread.example/sourdough", "bread.example · Bookmarks bar / Recipes"));
    assert_eq!(words(f), "Sourdough for beginners");
    let f = s.titled("News in Hebrew");
    assert_eq!((f.kind, f.uses, f.used, f.open.as_str(), &f.extra["profile"]), (Some(Kind::Page), 3, Some(t + 5000), "https://news.example/a", &json!("Home 🏠, Work")));
    quiet(&mut s, &b, &how);

    // visited again: only its visits change
    c.execute_batch(&format!("UPDATE urls SET visit_count = 4, last_visit_time = {} WHERE id = 1", (t + 9000) * 1000 + W)).unwrap();
    read(&mut s, &b, &how);
    assert_eq!((s.put.len(), s.gone.len(), s.tray.used.values().collect::<Vec<_>>()), (0, 0, vec![&(4, Some(t + 9000))]));
    // a new page, one deleted, a bookmark renamed
    visit(&c, 9, "https://new.example/", "New", 1, t + 10_000);
    c.execute_batch("DELETE FROM urls WHERE id = 5").unwrap();
    h.write(&format!("{dir}/Default/Bookmarks"), marks("Good bread"));
    read(&mut s, &b, &how);
    assert_eq!((s.put.len(), s.gone.len(), titles(&s)), (2, 1, vec!["Good bread", "New", "News in Hebrew", "plain.example"]));
    // without the bookmarks, the page is still a page
    read(&mut s, &b, &Browsers { bookmarks: false, ..how.clone() });
    assert_eq!((titles(&s), s.titled("Sourdough for").kind), (vec!["New", "News in Hebrew", "Sourdough for beginners"], Some(Kind::Page)));
    read(&mut s, &b, &Browsers { history: false, ..how.clone() });
    assert_eq!(titles(&s), ["Good bread", "plain.example"]);
}

#[test]
fn what_the_browser_forgets_stays_and_what_is_deleted_goes() {
    let h = Home::new();
    let day = 86_400_000;
    let now = crowler_core::now();
    let c = h.db("Library/Application Support/Arc/User Data/Default/History", CHROME);
    visit(&c, 1, "https://a.example/", "Long ago", 1, now - 89 * day);
    visit(&c, 2, "https://b.example/", "Last month", 1, now - 30 * day);
    visit(&c, 3, "https://c.example/", "Yesterday", 1, now - day);
    visit(&c, 4, "https://d.example/", "Two years ago", 1, now - 700 * day);
    let (b, how, mut s) = (of(&h, "arc"), Browsers { days: 365, ..on("arc") }, Shelf::default());
    read(&mut s, &b, &how);
    assert_eq!(titles(&s), ["Last month", "Long ago", "Yesterday"]);
    // Chrome drops what is older than 90 days
    c.execute_batch("DELETE FROM urls WHERE id IN (1, 4); DELETE FROM visits WHERE url IN (1, 4)").unwrap();
    read(&mut s, &b, &how);
    assert_eq!((titles(&s), s.gone.len()), (vec!["Last month", "Long ago", "Yesterday"], 0));
    // left out later: gone, although the browser no longer has it
    let mut other = Shelf { tray: std::mem::take(&mut s.tray), ..Default::default() };
    let cursor = other.cursor();
    read(&mut other, &b, &Browsers { skip: vec!["a.example".into()], ..how.clone() });
    assert_eq!(titles(&other), ["Last month", "Yesterday"]);
    s.tray = other.tray;
    s.tray.set_cursor(&cursor);
    // the user clears the history, then opens one page
    c.execute_batch("DELETE FROM urls; DELETE FROM visits").unwrap();
    visit(&c, 9, "https://e.example/", "After", 1, now);
    read(&mut s, &b, &how);
    assert_eq!(titles(&s), ["After"]);
}

#[test]
fn firefox_with_folders_and_tags() {
    let h = Home::of(Os::Linux);
    h.write(".mozilla/firefox/profiles.ini", "[Install1]\nDefault=x.default\n\n[Profile1]\nName=empty\nIsRelative=1\nPath=none\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=x.default\n");
    let c = h.db(
        ".mozilla/firefox/x.default/places.sqlite",
        &format!(
            "CREATE TABLE moz_places(id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INT, hidden INT, last_visit_date INT, description TEXT); CREATE TABLE moz_historyvisits(place_id INT, visit_date INT);
             CREATE TABLE moz_bookmarks(id INTEGER PRIMARY KEY, type INT, fk INT, parent INT, title TEXT, dateAdded INT, guid TEXT);
             INSERT INTO moz_places VALUES (1, 'https://a.example/', 'A page', 2, 0, {0}, 'All about a'), (2, 'https://b.example/', NULL, 0, 0, NULL, NULL), (3, 'https://c.example/', 'framed', 1, 1, {0}, NULL); INSERT INTO moz_historyvisits VALUES (1, {0} - 5000), (1, {0});
             INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, '', 0, 'root________'), (3, 2, NULL, 1, 'toolbar', 0, 'toolbar_____'), (4, 2, NULL, 1, 'tags', 0, 'tags________'), (5, 2, NULL, 3, 'Trips', 0, 'f1'), (6, 1, 2, 5, 'Bern', {0}, 'b1'), (7, 2, NULL, 4, 'summer', 0, 't1'), (8, 1, 2, 7, NULL, {0}, 'b2');",
            T * 1000
        ),
    );
    let (b, how, mut s) = (of(&h, "firefox"), on("firefox"), Shelf::default());
    assert_eq!(b.profiles.len(), 1);
    read(&mut s, &b, &how);
    assert_eq!(titles(&s), ["A page", "Bern"]);
    assert_eq!((words(s.titled("A page")).as_str(), s.titled("A page").created), ("All about a", Some(T - 5)));
    let f = s.titled("Bern");
    assert_eq!((f.place.as_str(), &f.extra["tags"], f.uses), ("b.example · Bookmarks toolbar / Trips", &json!(["summer"]), 0));
    quiet(&mut s, &b, &how);
    c.execute_batch(&format!(
        "DELETE FROM moz_bookmarks WHERE fk = 2; UPDATE moz_places SET title = 'A better page' WHERE id = 1;
         INSERT INTO moz_places VALUES (4, 'https://d.example/', 'New page', 1, 0, {0}, NULL); INSERT INTO moz_historyvisits VALUES (4, {0})",
        T * 1000
    ))
    .unwrap();
    read(&mut s, &b, &how);
    assert_eq!((s.put.len(), s.gone.len(), titles(&s)), (2, 1, vec!["A better page", "New page"]));
}

#[test]
fn safari_with_its_reading_list() {
    let h = Home::new();
    let c = h.db(
        "Library/Safari/History.db",
        &format!(
            "CREATE TABLE history_items(id INTEGER PRIMARY KEY, url TEXT, visit_count INT); CREATE TABLE history_visits(id INTEGER PRIMARY KEY, history_item INT, visit_time REAL, title TEXT);
             INSERT INTO history_items VALUES (1, 'https://a.example/x', 2); INSERT INTO history_visits(history_item, visit_time, title) VALUES (1, {A}, 'Old title'), (1, {A} + 60, 'New title'), (1, {A} + 30, 'Middle');"
        ),
    );
    let dict = |pairs: Vec<(&str, Plist)>| Plist::Dictionary(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Dictionary>());
    let page = |url: &str, title: &str, more: Vec<(&str, Plist)>| dict([vec![("URLString", url.into()), ("URIDictionary", dict(vec![("title", title.into())]))], more].concat());
    let read_later = dict(vec![("DateAdded", Plist::Date(plist::Date::from(std::time::UNIX_EPOCH + std::time::Duration::from_millis(T as u64)))), ("PreviewText", "How to prune".into())]);
    let keep = |bar: Vec<Plist>| {
        let later = page("https://roses.example/", "Roses", vec![("ReadingList", read_later.clone())]);
        let all = dict(vec![(
            "Children",
            Plist::Array(vec![
                dict(vec![("Title", "BookmarksBar".into()), ("Children", Plist::Array(bar))]),
                dict(vec![("Title", "com.apple.ReadingList".into()), ("Children", Plist::Array(vec![later]))]),
            ]),
        )]);
        all.to_file_binary(h.path("Library/Safari/Bookmarks.plist")).unwrap();
    };
    keep(vec![page("https://b.example/", "Bee", vec![])]);
    h.db(
        "Library/Containers/com.apple.Safari/Data/Library/Safari/Profiles/AB-1/History.db",
        &format!("CREATE TABLE history_items(id INTEGER PRIMARY KEY, url TEXT, visit_count INT); CREATE TABLE history_visits(id INTEGER PRIMARY KEY, history_item INT, visit_time REAL, title TEXT); INSERT INTO history_items VALUES (1, 'https://w.example/', 1); INSERT INTO history_visits VALUES (1, 1, {A}, 'At work');"),
    );
    h.db("Library/Containers/com.apple.Safari/Data/Library/Safari/SafariTabs.db", "CREATE TABLE bookmarks(external_uuid TEXT, title TEXT, subtype INT); INSERT INTO bookmarks VALUES ('ab-1', 'Work', 2)");
    let (b, how, mut s) = (of(&h, "safari"), on("safari"), Shelf::default());
    assert_eq!(b.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Personal", "Work"]);
    read(&mut s, &b, &how);
    assert_eq!((s.tray.warnings.len(), titles(&s)), (0, vec!["At work", "Bee", "New title", "Roses"]));
    let f = s.titled("New title");
    assert_eq!((f.uses, f.used, f.created), (2, Some(T + 60_000), Some(T)));
    let f = s.titled("Roses");
    assert_eq!((f.place.as_str(), f.created, words(f).as_str()), ("roses.example · Reading list", Some(T), "How to prune"));
    quiet(&mut s, &b, &how);
    // a new page, another title at the next visit, a bookmark taken away
    c.execute_batch(&format!(
        "INSERT INTO history_items VALUES (2, 'https://n.example/', 1); INSERT INTO history_visits(history_item, visit_time, title) VALUES (2, {A}, 'Newest'), (1, {A} + 90, 'Better title');
         UPDATE history_items SET visit_count = 3 WHERE id = 1"
    ))
    .unwrap();
    keep(vec![]);
    read(&mut s, &b, &how);
    assert_eq!((s.put.len(), s.gone.len(), titles(&s)), (2, 1, vec!["At work", "Better title", "Newest", "Roses"]));
    // a file that is not in order takes nothing away
    c.execute_batch("ALTER TABLE history_visits RENAME TO other").unwrap();
    read(&mut s, &b, &how);
    assert_eq!((s.gone.len(), s.tray.warnings.len(), s.names().len()), (0, 1, 4));
}

#[test]
fn a_thousand_pages_a_second_at_least() {
    let h = Home::of(Os::Windows);
    let mut c = h.db("AppData/Local/Microsoft/Edge/User Data/Default/History", CHROME);
    let t = c.transaction().unwrap();
    for i in 0..20_000 {
        visit(&t, i, &format!("https://site{}.example/page/{i}", i % 300), &format!("Page {i}"), 1, T + i);
    }
    t.commit().unwrap();
    let (b, how) = (of(&h, "edge"), on("edge"));
    // the best of three: a busy computer can make one of them slow
    let fast = (0..3).any(|_| {
        let (mut s, start) = (Shelf::default(), std::time::Instant::now());
        read(&mut s, &b, &how);
        assert_eq!(s.names().len(), 20_000);
        start.elapsed().as_secs() < 20
    });
    assert!(fast, "reading 20,000 pages took more than 20 seconds, three times");
}
