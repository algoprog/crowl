//! The walk: what is found, what is left out, what is read again, and what a watcher reports.

mod make;

use std::path::{Path, PathBuf};

use crowler_core::Kind;
use crowler_core::config::{AppSource, Collection, Config, Files, Indexing};
use crowler_core::source::{Access, Done, Reader, Tray};
use crowler_files::{FilesReader, Stands, Tools};
use make::*;

fn put(root: &Path, name: &str, b: impl AsRef<[u8]>) -> PathBuf {
    let f = root.join(name.replace('/', std::path::MAIN_SEPARATOR_STR));
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b).unwrap();
    f
}

fn cfg(root: &Path) -> Files {
    Files { folders: vec![root.to_string_lossy().into()], apps: false, ..Default::default() }
}

fn reader(c: Files) -> FilesReader {
    FilesReader::new(c, Indexing::default(), tools())
}

/// Names below the folder, in order.
fn names(t: &Tray, root: &Path) -> Vec<String> {
    let mut all: Vec<String> = t.items.keys().map(|k| k.strip_prefix(&*root.to_string_lossy()).unwrap_or(k).replace('\\', "/").trim_start_matches('/').to_string()).collect();
    all.sort();
    all
}

fn folder() -> (tempfile::TempDir, PathBuf) {
    // not hidden, as the usual ".tmp" would be
    let d = tempfile::Builder::new().prefix("crowler").tempdir().unwrap();
    let p = d.path().canonicalize().unwrap();
    // as Windows writes it everywhere else
    let p = p.to_str().unwrap().strip_prefix(r"\\?\").map_or(p.clone(), PathBuf::from);
    (d, p)
}

#[test]
fn what_is_found_and_what_is_left_out() {
    let (_d, root) = folder();
    for f in ["a.txt", "deep/er/b.md", "node_modules/x/index.js", ".hidden/c.txt", ".secret", "~$a.docx", "x.tmp", "work/keep.txt", "work/out/c.txt", "work/notes.log", "work/important.log", "🌊 sea.txt", "Photos.photoslibrary/original.jpg", "work/.git/config", "Old.pages/index.xml"] {
        put(&root, f, "words");
    }
    put(&root, "work/.gitignore", "out/\n*.log\n!important.log\n");
    put(&root, "big.txt", vec![b'x'; 3 << 20]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc", root.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(&root, root.join("deep/round")).unwrap();
    }
    let mut c = cfg(&root);
    c.most_mb = 2;
    let mut t = Tray::new();
    assert_eq!(t.read(&reader(c.clone()), &AppSource::default()).unwrap(), Done::Whole);
    assert_eq!(names(&t, &root), ["Old.pages", "a.txt", "big.txt", "deep", "deep/er", "deep/er/b.md", "work", "work/important.log", "work/keep.txt", "🌊 sea.txt"]);
    let get = |n: &str| &t.items[&*root.join(n.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy()];
    assert_eq!((get("deep").kind, get("deep").title.as_str()), (Some(Kind::Folder), "deep"));
    let b = get("deep/er/b.md");
    assert!(b.place.replace('\\', "/").ends_with("deep/er") && b.open == b.ext && b.size == 5 && b.modified.is_some() && b.created.is_some());
    // too large: by name
    assert!(get("big.txt").parts.is_empty() && get("big.txt").kind == Some(Kind::Document));
    // hidden files and those a .gitignore names, when asked for
    c.hidden = true;
    c.gitignore = false;
    c.kinds = vec!["document".into()];
    let mut t = Tray::new();
    t.read(&reader(c), &AppSource::default()).unwrap();
    assert_eq!(names(&t, &root), [".hidden/c.txt", "Old.pages", "a.txt", "big.txt", "deep/er/b.md", "work/important.log", "work/keep.txt", "work/notes.log", "work/out/c.txt", "🌊 sea.txt"]);
}

/// Reads for everything and for these collections. "@" in their folders stands for `root`.
fn collecting(root: &Path, files: Files, some: serde_json::Value) -> FilesReader {
    let mut collections: Vec<Collection> = serde_json::from_value(some).unwrap();
    let at = |f: &mut String| *f = f.replacen('@', &root.to_string_lossy(), 1).replace('/', std::path::MAIN_SEPARATOR_STR);
    collections.iter_mut().for_each(|c| c.folders.iter_mut().for_each(at));
    let c = Config { files, collections, ..Config::default() };
    c.check_collections().unwrap();
    FilesReader::of(c, tools())
}
/// Each name below the folder, with the collections it is in.
fn sorted(t: &Tray, root: &Path) -> Vec<String> {
    names(t, root).into_iter().map(|n| format!("{n}: {}", t.items[&*root.join(n.replace('/', std::path::MAIN_SEPARATOR_STR)).to_string_lossy()].collections.join(" "))).collect()
}

#[test]
fn one_walk_says_of_each_file_which_collections_it_is_in() {
    let (_d, root) = folder();
    let all = ["docs/a.txt", "docs/a.log", "docs/work/b.txt", "docs/work/b.log", "docs/work/.plan.txt", "docs/work/deep/c.md", "docs/node_modules/x/d.js", "docs/node_modules/y/d.js", "extra/e.txt", "extra/out/f.txt"].map(|f| put(&root, f, "words"));
    put(&root, "extra/.gitignore", "out/");
    let mut c = cfg(&root.join("docs"));
    c.skip.push("*.log".into());
    let some = serde_json::json!([
        // in a folder of everything, with rules of its own
        {"id": "work", "name": "Work", "folders": ["@/docs/work"], "settings": {"files": {"skip": [], "hidden": true}}},
        // only some files, in two folders
        {"id": "notes", "name": "Notes", "folders": ["@/docs", "@/extra"], "only": ["*.md", "/e.txt"]},
        // twice the same folder, and one in it, that nobody else reads
        {"id": "extra", "name": "Extra", "folders": ["@/extra", "@/extra/", "@/extra/out"], "settings": {"files": {"gitignore": false}}},
        // a folder that is left out for everybody else
        {"id": "x", "name": "X", "folders": ["@/docs/node_modules/x"]},
    ]);
    let r = collecting(&root, c.clone(), some.clone());
    let mut t = Tray::new();
    assert_eq!(t.read(&r, &AppSource::default()).unwrap(), Done::Whole);
    let found = [
        "docs/a.txt: ", "docs/node_modules/x/d.js: x", "docs/work: ", "docs/work/.plan.txt: work", "docs/work/b.log: work", "docs/work/b.txt: work", "docs/work/deep: work", "docs/work/deep/c.md: work notes", "extra/e.txt: notes extra", "extra/out: extra",
        "extra/out/f.txt: extra",
    ];
    assert_eq!(sorted(&t, &root), found);
    assert_eq!(r.watch(), [root.join("docs"), root.join("extra")]);
    // a watcher that names each of them, or the folders they are in, leads to the same
    let mut each = Tray::new();
    assert!(r.touch(&all, &mut each));
    assert_eq!(sorted(&each, &root), found.into_iter().filter(|f| f.contains('.')).collect::<Vec<_>>());
    let mut folders = Tray::new();
    r.touch(&["docs/work", "docs/node_modules", "extra/out", "docs/a.txt", "extra/e.txt"].map(|f| root.join(f)), &mut folders);
    assert_eq!(sorted(&folders, &root), found);
    for (p, heard) in [("docs/a.log", false), ("docs/work/b.log", true), ("docs/work/.plan.txt", true), ("docs/.plan.txt", false), ("docs/node_modules/x/d.js", true), ("docs/node_modules/y/d.js", false), ("extra/e.txt", true)] {
        assert_eq!(r.hears(&root.join(p)), heard, "{p}");
    }
    // (Windows may say only now that something was put into a folder)
    t.read(&r, &AppSource::default()).unwrap();
    t.same.clear();
    // other collections: nothing is read again, and each file is where it belongs now
    let mut some: Vec<serde_json::Value> = serde_json::from_value(some).unwrap();
    some[0]["folders"] = serde_json::json!(["@/docs/work/deep"]);
    some[1]["only"] = serde_json::json!([]);
    some.remove(2);
    assert_eq!(t.read(&collecting(&root, c, some.into()), &AppSource::default()).unwrap(), Done::Whole);
    // (the folder "work" is in "notes" too, now that it has more than files)
    assert_eq!(t.same.len(), 7);
    let now = sorted(&t, &root);
    for f in ["docs/a.txt: notes", "docs/work: notes", "docs/work/b.txt: notes", "docs/work/deep/c.md: work notes", "extra/e.txt: notes"] {
        assert!(now.contains(&f.into()), "{f} in {now:?}");
    }
}

#[test]
fn a_collection_that_is_a_part_of_another_takes_its_rules() {
    let (_d, root) = folder();
    for f in ["taxes/a.md", "taxes/a.txt", "taxes/private/b.md", "taxes/2025/c.md", "taxes/2025/c.txt", "taxes/2025/private/d.md", "taxes/2025/.e.md", "old/f.md", "old/private/g.md"] {
        put(&root, f, "words");
    }
    let some = serde_json::json!([
        // (in the list before the one it is a part of)
        {"id": "2025", "name": "2025", "part_of": "taxes", "folders": ["@/taxes/2025"], "only": ["*.txt"]},
        {"id": "taxes", "name": "Taxes", "folders": ["@/taxes"], "only": ["*.md"], "skip": ["private/"], "settings": {"files": {"hidden": true}}},
        {"id": "old", "name": "Old", "part_of": "taxes", "folders": ["@/old"]},
        // without folders of its own, it looks through those above, for what it says itself
        {"id": "c", "name": "C", "part_of": "2025", "only": ["c.*"]},
    ]);
    let r = collecting(&root, cfg(&root.join("nowhere")), some);
    let mut t = Tray::new();
    t.read(&r, &AppSource::default()).unwrap();
    // (each names only those that want it themselves: whoever looks in one above looks in its parts too)
    let found = sorted(&t, &root).into_iter().filter(|f| f.contains('.')).collect::<Vec<_>>();
    assert_eq!(found, ["old/f.md: old", "taxes/2025/.e.md: taxes", "taxes/2025/c.md: taxes c", "taxes/2025/c.txt: 2025 c", "taxes/a.md: taxes"]);
    // what somebody who reads a folder leaves out in it is known, before anybody asks for just that
    for (at, out) in [("taxes", false), ("taxes/2025", false), ("taxes/private", true), ("taxes/2025/private", true), ("old/private", true), ("old", false), ("elsewhere", false)] {
        assert_eq!(r.leaves_out(&root.join(at)), out, "{at}");
    }
    // for somebody who is kept from one, all that lies in it is closed, also what is left out there
    let stands = |at: &str, closed: &[&str]| r.stands(&root.join(at), &closed.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    for (at, all, some) in [("taxes", Stands::Open, Stands::Closed), ("taxes/2025", Stands::Open, Stands::Closed), ("taxes/private", Stands::Out, Stands::Closed), ("old", Stands::Open, Stands::Open), ("old/private", Stands::Out, Stands::Out), ("elsewhere", Stands::Out, Stands::Out)] {
        assert_eq!((stands(at, &[]), stands(at, &["taxes"])), (all, some), "{at}");
    }
    let open = |closed: &[String]| r.folders(closed).into_iter().map(|f| f.strip_prefix(&root).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!((open(&[]), open(&["taxes".into()])), (["nowhere", "old", "taxes"].map(String::from).into(), ["nowhere", "old"].map(String::from).into()));
}

#[test]
fn a_collection_reads_its_files_by_its_own_settings() {
    let (_d, root) = folder();
    let long = put(&root, "docs/long.txt", vec![b'x'; 3 << 20]).to_string_lossy().into_owned();
    let picture = put(&root, "docs/a.jpg", jpeg(&photo(64, 48))).to_string_lossy().into_owned();
    let some = |own: serde_json::Value| serde_json::json!([{"id": "docs", "name": "Docs", "folders": ["@/docs"], "settings": own}, {"id": "other", "name": "Other", "folders": ["@/docs"], "settings": {"files": {"most_mb": 9}}}]);
    let versions = |own| {
        let mut t = Tray::new();
        t.read(&collecting(&root, cfg(&root), some(own)), &AppSource::default()).unwrap();
        (t.items[&long].parts.len(), t.items[&picture].version.clone())
    };
    let (usual, read) = versions(serde_json::json!({}));
    let (none, not_read) = versions(serde_json::json!({"files": {"most_mb": 2}, "indexing": {"read_pictures": false}}));
    // (the first of them that says so decides)
    assert_eq!((usual > 0, none), (true, 0));
    assert_eq!((read.strip_suffix("-1").unwrap(), true), (not_read.strip_suffix("-0").unwrap(), true));
    // switched off is off, whoever wants the folders
    let mut t = Tray::new();
    assert_eq!(t.read(&collecting(&root, Files { on: false, ..cfg(&root) }, some(serde_json::json!({}))), &AppSource::default()).unwrap(), Done::Part);
    assert!(t.items.is_empty());
}

#[test]
fn caches_and_installed_packages_are_left_out() {
    let (_d, root) = folder();
    for f in ["a.txt", "py/pyvenv.cfg", "py/lib/b.txt", "tools/conda-meta/history", "tools/c.txt", "store/CACHEDIR.TAG", "store/deep/d.txt", "Library/e.txt"] {
        put(&root, f, "words");
    }
    let mut c = cfg(&root);
    let mut t = Tray::new();
    t.read(&reader(c.clone()), &AppSource::default()).unwrap();
    // the folders themselves are found
    assert_eq!(names(&t, &root), ["Library", "Library/e.txt", "a.txt", "py", "store", "tools"]);
    // something new in one of them, and a whole new one
    let more = [put(&root, "store/deep/f.txt", "words"), put(&root, "other/pyvenv.cfg", "words").parent().unwrap().to_path_buf()];
    assert!(reader(c.clone()).touch(&more, &mut t));
    assert_eq!(names(&t, &root), ["Library", "Library/e.txt", "a.txt", "other", "py", "store", "tools"]);
    // the user chose this very folder
    let mut t = Tray::new();
    t.read(&reader(cfg(&root.join("store"))), &AppSource::default()).unwrap();
    assert_eq!(names(&t, &root), ["store/CACHEDIR.TAG", "store/deep", "store/deep/d.txt", "store/deep/f.txt"]);
    // all of it is wanted
    c.gitignore = false;
    let mut t = Tray::new();
    t.read(&reader(c), &AppSource::default()).unwrap();
    assert!(names(&t, &root).contains(&"py/lib/b.txt".into()));
}

#[test]
fn of_what_changes_all_the_time_nothing_is_heard() {
    let (_d, root) = folder();
    let mut c = cfg(&root);
    let hears = |c: &Files, p: &str| reader(c.clone()).hears(&root.join(p.replace('/', std::path::MAIN_SEPARATOR_STR)));
    for p in ["a.txt", "work", "work/.gitignore", ".gitignore", "work/b.md", "Library of plants/c.txt"] {
        assert!(hears(&c, p), "{p}");
    }
    for p in [".cache/a", "work/.git/index", "web/node_modules/x/y.js", "web/node_modules", ".config/.gitignore", "x.tmp", "Caches/big/1", "Old.photoslibrary/database/a"] {
        assert!(!hears(&c, p), "{p}");
    }
    c.skip.push(root.join("Library").to_string_lossy().into());
    assert!(!hears(&c, "Library/Logs/a.log") && hears(&c, "work/Library/a.log"));
    c.hidden = true;
    let r = reader(c).with_apps(vec![root.join("Applications")]);
    assert!(r.hears(&root.join(".cache")) && r.hears(Path::new("/elsewhere/a.txt")) && r.hears(&root.join("Applications/Boat.app")) && !r.hears(&root.join("work/Boat.app")));
}

#[test]
fn only_what_changed_is_read_again() {
    let (_d, root) = folder();
    for i in 0..50 {
        put(&root, &format!("f{i}.txt"), format!("file {i}"));
    }
    let r = reader(cfg(&root));
    let mut t = Tray::new();
    t.read(&r, &AppSource::default()).unwrap();
    assert_eq!((t.items.len(), t.same.len()), (50, 0));
    put(&root, "f7.txt", "changed words");
    t.read(&r, &AppSource::default()).unwrap();
    assert_eq!(t.same.len(), 49);
    assert!(t.text(&root.join("f7.txt").to_string_lossy()).contains("changed"));
    // other limits, and what they touch is read again
    let mut c = cfg(&root);
    c.most_mb = 0;
    t.read(&reader(c), &AppSource::default()).unwrap();
    assert!(t.same.is_empty() && t.items.values().all(|f| f.parts.is_empty()));
}

#[test]
fn what_a_watcher_reports() {
    let (_d, root) = folder();
    put(&root, "a.txt", "one");
    put(&root, ".gitignore", "*.log");
    let r = reader(cfg(&root));
    let mut t = Tray::new();
    t.read(&r, &AppSource::default()).unwrap();
    let a = put(&root, "a.txt", "one and two");
    let new = put(&root, "new/folder/b.txt", "three");
    let log = put(&root, "new/x.log", "no");
    assert!(r.touch(&[a.clone(), root.join("new"), log.clone(), "/etc/hosts".into()], &mut t));
    assert!(t.text(&a.to_string_lossy()).contains("two") && t.text(&new.to_string_lossy()).contains("three"));
    assert!(!t.items.contains_key(&*log.to_string_lossy()) && t.items.keys().all(|k| k.starts_with(&*root.to_string_lossy())));
    // renamed: the old name is gone, the new one is there
    let c = root.join("c.txt");
    std::fs::rename(&a, &c).unwrap();
    assert!(r.touch(&[a.clone(), c.clone()], &mut t));
    assert!(t.gone.contains(&*a.to_string_lossy()) && t.text(&c.to_string_lossy()).contains("two"));
    // a folder that is gone takes along files nobody named
    std::fs::remove_dir_all(root.join("new")).unwrap();
    assert!(!r.touch(&[root.join("new")], &mut t));
    // nothing changed
    t.same.clear();
    r.touch(std::slice::from_ref(&c), &mut t);
    assert!(t.same.contains(&*c.to_string_lossy()));
    // what is left out may come and go as it likes, and a file that is gone took nothing along
    let m = put(&root, "node_modules/x/index.js", "no");
    assert!(r.touch(&[m.clone(), root.join("node_modules/x/gone")], &mut t) && !t.items.contains_key(&*m.to_string_lossy()));
    let plain = put(&root, "LICENSE", "words");
    r.touch(std::slice::from_ref(&plain), &mut t);
    std::fs::remove_file(&plain).unwrap();
    assert!(r.touch(std::slice::from_ref(&plain), &mut t) && t.gone.contains(&*plain.to_string_lossy()));
    // other rules: everything has to be looked over
    assert!(!r.touch(&[root.join(".gitignore")], &mut t));
}

#[test]
#[cfg(target_os = "macos")]
fn apps_come_and_go() {
    let (_d, root) = folder();
    let info = |id: &str| format!(r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string></dict></plist>"#);
    put(&root, "apps/Sketchy.app/Contents/Info.plist", info("org.example.sketchy"));
    put(&root, "files/a.txt", "x");
    let mut c = cfg(&root.join("files"));
    c.apps = true;
    let r = FilesReader::new(c, Indexing::default(), tools()).with_apps(vec![root.join("apps")]);
    let mut t = Tray::new();
    t.read(&r, &AppSource::default()).unwrap();
    let key = |n: &str| root.join("apps").join(n).to_string_lossy().into_owned();
    let a = &t.items[&key("Sketchy.app")];
    assert_eq!((a.kind, a.title.as_str(), a.extra["id"].as_str(), a.extra["category"].as_str()), (Some(Kind::App), "Sketchy", Some("org.example.sketchy"), Some("Graphics design")));
    // one more, in the folder of its maker; the other is thrown away
    let f = put(&root, "apps/Maker/Drawy.app/Contents/Info.plist", info("org.example.drawy"));
    std::fs::remove_dir_all(root.join("apps/Sketchy.app")).unwrap();
    assert!(r.touch(&[f, root.join("apps/Sketchy.app/Contents/Info.plist")], &mut t));
    assert!(t.items.contains_key(&key("Maker/Drawy.app")) && !t.items.contains_key(&key("Sketchy.app")) && t.items.len() == 2);
}

#[test]
#[cfg(target_os = "macos")]
fn the_apps_a_mac_comes_with() {
    let c = Files { folders: vec![], apps: true, ..Default::default() };
    let r = FilesReader::new(c, Indexing::default(), tools()).with_apps(vec!["/System/Applications".into()]);
    let mut t = Tray::new();
    t.read(&r, &AppSource::default()).unwrap();
    let a = &t.items["/System/Applications/Calculator.app"];
    assert_eq!((a.kind, a.extra["id"].as_str()), (Some(Kind::App), Some("com.apple.calculator")));
    // in the folder of a folder
    assert!(t.items.contains_key("/System/Applications/Utilities/Terminal.app"));
    println!("{} apps, for {} of them the system knows how often they were opened", t.items.len(), t.items.values().filter(|f| f.uses > 0).count());
}

#[test]
fn a_folder_that_is_not_there_loses_nothing() {
    let (_d, root) = folder();
    put(&root, "a.txt", "one");
    let mut c = cfg(&root);
    // (on Windows a disk that is not plugged in, as many write it by hand)
    let (typed, away) = if cfg!(windows) { ("Q:/nowhere/at/all", r"Q:\nowhere\at\all\") } else { ("/nowhere/at/all", "/nowhere/at/all/") };
    c.folders.push(typed.into());
    // twice the same, and one in the other
    c.folders.push(format!("{}/", root.to_string_lossy()));
    std::fs::create_dir(root.join("in")).unwrap();
    c.folders.push(root.join("in").to_string_lossy().into());
    let r = reader(c);
    let mut t = Tray::new();
    // the rest was seen as a whole: what is gone from there can go
    assert_eq!(t.read(&r, &AppSource::default()).unwrap(), Done::Whole);
    assert_eq!((t.items.len(), t.warnings.len(), t.stays), (2, 1, vec![away.to_string()]));
    assert_eq!((r.access(), r.watch()), (Access::Ready, vec![root.clone()]));

    // a link to a disk that is not plugged in now: what was there is known by its own path
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("disk/films"), root.join("films")).unwrap();
        let mut c = cfg(&root);
        c.folders = vec![root.join("films").to_string_lossy().into()];
        let mut t = Tray::new();
        assert_eq!(t.read(&reader(c), &AppSource::default()).unwrap(), Done::Whole);
        assert_eq!(t.stays, [root.join("disk/films/"), root.join("films/")].map(|p| p.to_string_lossy().into_owned()));
    }
}

#[test]
fn stops_when_told_and_does_nothing_when_off() {
    let (_d, root) = folder();
    for i in 0..500 {
        put(&root, &format!("f{i}.txt"), format!("file {i}"));
    }
    let r = reader(cfg(&root));
    let mut t = Tray { most: Some(20), ..Default::default() };
    assert_eq!(t.read(&r, &AppSource::default()).unwrap(), Done::Part);
    assert!(t.items.len() <= 21);
    let mut c = cfg(&root);
    c.on = false;
    let mut t = Tray::new();
    assert_eq!(t.read(&reader(c), &AppSource::default()).unwrap(), Done::Part);
    assert!(t.items.is_empty());
}

#[test]
fn titles_pictures_and_troubles_are_handed_in() {
    let (_d, root) = folder();
    let photo = jpeg(&photo(640, 480));
    let f = put(&root, "scan0001.docx", docx("The blue wall", &para("inside"), &[("word/media/a.jpg", &photo)]));
    put(&root, "locked.docx", compound(&[("EncryptedPackage", b"x")]));
    let mut t = Tray::new();
    t.read(&reader(cfg(&root)), &AppSource::default()).unwrap();
    let i = &t.items[&*f.to_string_lossy()];
    // people know the name of the file; the document's own title is found too
    assert_eq!((i.title.as_str(), i.author.as_str()), ("scan0001.docx", "Ann Example"));
    assert!(t.text(&f.to_string_lossy()).starts_with("The blue wall\n\ninside"));
    assert_eq!(t.kept.len(), 1);
    assert!(i.parts.iter().any(|p| matches!(p, crowler_core::Part::Picture { media: crowler_core::Media::Kept(n), .. } if t.kept.contains_key(n))));
    assert_eq!(t.warnings.len(), 1);
    assert!(t.warnings[0].ends_with("locked.docx: It is protected with a password, so it is found by its name only."), "{:?}", t.warnings);
    assert!(t.items.keys().any(|k| k.ends_with("locked.docx")));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = put(&root, "mine.txt", "words");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
        reader(cfg(&root)).touch(std::slice::from_ref(&f), &mut t);
        assert!(t.items[&*f.to_string_lossy()].parts.is_empty());
        assert!(t.warnings.last().unwrap().ends_with("mine.txt: Your account may not open it, so it is found by its name only."), "{:?}", t.warnings);
        // allowed later: read, though the file itself is as it was
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        reader(cfg(&root)).touch(std::slice::from_ref(&f), &mut t);
        assert_eq!(t.text(&f.to_string_lossy()), "words");
    }
}

#[test]
fn pdfs_wait_for_the_part_that_reads_them() {
    let (_d, root) = folder();
    for n in ["a.pdf", "b.pdf"] {
        put(&root, n, pdf(&[lines(12.0, 80.0, LETTER)]));
    }
    let mut t = Tray::new();
    t.read(&FilesReader::new(cfg(&root), Indexing::default(), Tools::default().into()), &AppSource::default()).unwrap();
    assert_eq!((t.items.len(), t.warnings.len()), (2, 1), "{:?}", t.warnings);
    if pdfium().is_some() {
        t.read(&reader(cfg(&root)), &AppSource::default()).unwrap();
        assert!(t.warnings.is_empty() && t.items.values().all(|f| !f.parts.is_empty()));
    }
}

#[test]
#[cfg(target_os = "macos")]
fn where_a_download_came_from() {
    let (_d, root) = folder();
    let f = put(&root, "a.txt", "x");
    let list = plist::Value::Array(vec!["https://files.example.org/a.txt?key=secret".into(), "https://example.org/tiles".into()]);
    let mut b = vec![];
    list.to_writer_binary(&mut b).unwrap();
    let p = std::ffi::CString::new(f.to_str().unwrap()).unwrap();
    let ok = unsafe { libc::setxattr(p.as_ptr(), c"com.apple.metadata:kMDItemWhereFroms".as_ptr(), b.as_ptr().cast(), b.len(), 0, 0) };
    assert_eq!(ok, 0);
    let mut t = Tray::new();
    t.read(&reader(cfg(&root)), &AppSource::default()).unwrap();
    assert_eq!(t.items.values().next().unwrap().extra["from"], "https://example.org/tiles");
}
