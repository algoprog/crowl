//! Apple Photos on the Mac: the library's own database, and the picture files beside it.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};
use crowler_core::{Found, Kind, Media, Part, hash64};
use plist::Value as Plist;
use serde_json::{Value, json};

use crate::db::{Db, blob, mark, number, text, whole, yes};
use crate::here::Here;
use crate::ledger::{Ledger, skipped};
use crate::recipe::is_picture;
use crate::times::{self, Dates};

pub struct Photos {
    pub here: Here,
}

const LIBRARY: &str = "~/Pictures/Photos Library.photoslibrary";

impl Photos {
    fn library(&self, how: &AppSource) -> PathBuf {
        self.here.path(how.with.get("folder").and_then(Value::as_str).filter(|f| !f.is_empty()).unwrap_or(LIBRARY))
    }
}

impl Reader for Photos {
    fn id(&self) -> &str {
        "apple-photos"
    }
    fn name(&self) -> &str {
        "Photos"
    }
    fn about(&self) -> &str {
        "Every picture with its date, albums, people, place and caption; hidden and deleted ones are left out"
    }
    fn access(&self) -> Access {
        self.here.access(&[format!("{LIBRARY}/database/Photos.sqlite")], &[])
    }
    fn watch(&self) -> Vec<PathBuf> {
        vec![self.here.path(&format!("{LIBRARY}/database"))]
    }

    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        let library = self.library(how);
        let file = library.join("database/Photos.sqlite");
        let mut ledger = Ledger::open(out, how, 1);
        let mark = mark(&file);
        if ledger.same("photos", &mark) {
            return Ok(ledger.close(out, true));
        }
        let d = Db::open(&file)?;
        // macOS 10.15 had another name for it
        let Some(assets) = ["ZASSET", "ZGENERICASSET"].into_iter().find(|t| d.has_table(t)) else { bail!("this version of Photos keeps its pictures in a way Crowler does not know yet") };
        const MORE: &str = "ZADDITIONALASSETATTRIBUTES";

        let mut albums: HashMap<i64, BTreeSet<String>> = HashMap::new();
        // the table that says which picture is in which album has numbers in its name and columns that change with each version
        for t in d.tables(|t| t.strip_prefix("z_").and_then(|r| r.strip_suffix("assets")).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))) {
            let columns = d.columns(&t);
            let (Some(album), Some(asset)) = (columns.iter().find(|c| c.ends_with("albums") && !c.contains("fok")), columns.iter().find(|c| c.ends_with("assets") && !c.contains("fok"))) else { continue };
            let sql = format!("SELECT x.{asset}, a.ZTITLE FROM {t} x JOIN ZGENERICALBUM a ON a.Z_PK = x.{album} WHERE a.ZKIND = 2 AND a.ZTITLE IS NOT NULL AND coalesce({}, 0) = 0", d.col("ZGENERICALBUM", "a", &["ZTRASHEDSTATE"]));
            for (asset, title) in d.prepare(&sql)?.query_map([], |r| Ok((whole(r, 0), text(r, 1))))?.flatten() {
                albums.entry(asset).or_default().insert(title);
            }
        }
        let mut people: HashMap<i64, BTreeSet<String>> = HashMap::new();
        if d.has_table("ZDETECTEDFACE") && d.has_table("ZPERSON") {
            let f = |names: &[&str]| d.col("ZDETECTEDFACE", "f", names);
            let sql = format!("SELECT {}, {} FROM ZDETECTEDFACE f JOIN ZPERSON p ON p.Z_PK = {}", f(&["ZASSETFORFACE", "ZASSET"]), d.any("ZPERSON", "p", &["ZFULLNAME", "ZDISPLAYNAME"]), f(&["ZPERSONFORFACE", "ZPERSON"]));
            for (asset, name) in d.prepare(&sql)?.query_map([], |r| Ok((whole(r, 0), text(r, 1))))?.flatten().filter(|(_, n)| !n.trim().is_empty()) {
                people.entry(asset).or_default().insert(name);
            }
        }

        let smaller = Smaller::of(&library);
        let (a, m) = (|c: &[&str]| d.col(assets, "a", c), |c: &[&str]| d.col(MORE, "m", c));
        let caption = if d.has("ZASSETDESCRIPTION", "ZASSETATTRIBUTES") { "(SELECT s.ZLONGDESCRIPTION FROM ZASSETDESCRIPTION s WHERE s.ZASSETATTRIBUTES = m.Z_PK LIMIT 1)" } else { "NULL" };
        let mut ask = d.prepare(&format!(
            "SELECT a.Z_PK, a.ZUUID, a.ZDIRECTORY, a.ZFILENAME, a.ZKIND, {}, a.ZDATECREATED, {}, {}, {}, {}, {}, {}, {}, {}, {caption}, {}, {}
               FROM {assets} a LEFT JOIN {MORE} m ON m.ZASSET = a.Z_PK
              WHERE coalesce({}, 0) = 0 AND coalesce({}, 0) = 0 AND coalesce({}, 0) = 0 AND coalesce({}, 0) = 0",
            a(&["ZKINDSUBTYPE"]),
            a(&["ZMODIFICATIONDATE"]),
            a(&["ZFAVORITE"]),
            a(&["ZWIDTH"]),
            a(&["ZHEIGHT"]),
            a(&["ZDURATION"]),
            m(&["ZORIGINALFILENAME"]),
            m(&["ZTITLE"]),
            m(&["ZREVERSELOCATIONDATA"]),
            a(&["ZLATITUDE"]),
            a(&["ZLONGITUDE"]),
            a(&["ZTRASHEDSTATE"]),
            a(&["ZHIDDEN"]),
            // pictures of a burst that were not picked, and what others shared in Messages
            a(&["ZVISIBILITYSTATE"]),
            a(&["ZBUNDLESCOPE"]),
        ))?;
        let since = times::since(how.days);
        let (mut names, mut n) = (vec![], 0);
        let mut rows = ask.query([])?;
        while let Some(r) = rows.next()? {
            if out.stop() {
                return Ok(ledger.close(out, false));
            }
            n += 1;
            out.progress(n, 0);
            let (pk, ext) = (whole(r, 0), text(r, 1));
            let created = number(r, 6).and_then(|n| Dates::Apple.number(n));
            let mine: Vec<String> = albums.remove(&pk).into_iter().flatten().collect();
            if ext.is_empty() || since.is_some_and(|s| created.is_some_and(|c| c < s)) || skipped(how, &mine.iter().map(String::as_str).collect::<Vec<_>>()) {
                continue;
            }
            let original = library.join("originals").join(text(r, 2)).join(text(r, 3));
            let video = whole(r, 4) == 1;
            let here = original.is_file();
            let picture = if here && !video && is_picture(&original) { Some(original.clone()) } else { smaller.largest(&ext) };
            let (given, title, caption) = (text(r, 12), text(r, 13), text(r, 15));
            let mut f = Found::new(if video { Kind::Video } else { Kind::Image }, &ext, if !title.is_empty() { &title } else if !caption.is_empty() { &caption } else { &given });
            f.title = crate::text::title(&f.title, 120);
            f.place = if mine.is_empty() { "Photos".into() } else { mine.join(", ") };
            f.people = people.remove(&pk).into_iter().flatten().collect();
            (f.created, f.modified) = (created, number(r, 7).and_then(|n| Dates::Apple.number(n)));
            f.starred = yes(r, 8);
            f.open = if here { original.to_string_lossy().into_owned() } else { picture.as_ref().map_or(String::new(), |p| p.to_string_lossy().into_owned()) };
            f.size = if here { fs::metadata(&original).map(|m| m.len()).unwrap_or(0) } else { 0 };
            // 10 is a screenshot, 103 a recording of the screen
            let screen = whole(r, 5) == 10;
            let place = place(&blob(r, 14));
            f.version = format!(
                "{:016x}",
                hash64(&[&f.title, &caption, &f.place, &f.people.join("\n"), &place, &format!("{:?} {:?} {} {here} {:?}", f.created, f.modified, f.starred, picture)])
            );
            names.push(ext.clone());
            if out.version(&ext).is_some_and(|v| v == f.version) {
                out.same(&ext);
                continue;
            }
            let with = if f.people.is_empty() { String::new() } else { format!("with {}", f.people.join(", ")) };
            let albums = if mine.is_empty() { String::new() } else { format!("album: {}", mine.join(", ")) };
            let words = [title, caption, with, place.clone(), albums, if screen { "screenshot".into() } else { String::new() }];
            let words = words.into_iter().filter(|w| !w.trim().is_empty()).collect::<Vec<_>>().join("\n");
            match picture {
                Some(p) => f.parts.push(Part::Picture { media: Media::File(p.to_string_lossy().into_owned()), place: String::new(), words, page: screen }),
                None if !words.is_empty() => f.parts.push(Part::text(words)),
                None => {}
            }
            for (name, v) in [("width", whole(r, 9)), ("height", whole(r, 10))] {
                if v > 0 {
                    f.extra.insert(name.into(), json!(v));
                }
            }
            if let Some(s) = number(r, 11).filter(|s| *s > 0.0) {
                f.extra.insert("duration".into(), json!(s));
            }
            if !place.is_empty() {
                f.extra.insert("where".into(), json!(place));
            }
            // where nothing is known, Photos writes -180
            if let (Some(lat), Some(lon)) = (number(r, 16), number(r, 17))
                && lat.abs() <= 90.0
                && (lat, lon) != (0.0, 0.0)
            {
                f.extra.insert("lat".into(), json!(lat));
                f.extra.insert("lon".into(), json!(lon));
            }
            if !given.is_empty() {
                f.extra.insert("file".into(), json!(given));
            }
            if !here {
                f.extra.insert("only_in_icloud".into(), json!(true));
            }
            out.put(f)?;
        }
        ledger.keep(out, "photos", mark, names, Value::Null);
        Ok(ledger.close(out, true))
    }
}

/// The smaller copies Photos keeps of each picture: "<name>_1_105_c.jpeg" and others, by name with their size.
struct Smaller(HashMap<String, (u64, PathBuf)>);

impl Smaller {
    fn of(library: &Path) -> Smaller {
        let mut all: HashMap<String, (u64, PathBuf)> = HashMap::new();
        for e in walkdir::WalkDir::new(library.join("resources/derivatives")).max_depth(3).into_iter().flatten().filter(|e| e.file_type().is_file() && is_picture(e.path())) {
            let Some(name) = e.file_name().to_str().and_then(|n| n.split_once('_')).map(|(n, _)| n.to_string()) else { continue };
            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
            if all.get(&name).is_none_or(|(s, _)| *s < size) {
                all.insert(name, (size, e.path().to_path_buf()));
            }
        }
        Smaller(all)
    }

    fn largest(&self, name: &str) -> Option<PathBuf> {
        self.0.get(name).map(|(_, p)| p.clone())
    }
}

/// "Rome, Lazio, Italy" from the archived object in which Photos keeps the place of a picture.
fn place(b: &[u8]) -> String {
    let Some(all) = (!b.is_empty()).then(|| Plist::from_reader(std::io::Cursor::new(b)).ok()).flatten() else { return String::new() };
    let Some(objects) = all.as_dictionary().and_then(|d| d.get("$objects")).and_then(Plist::as_array) else { return String::new() };
    let follow = |v: &Plist| v.as_uid().and_then(|u| objects.get(u.get() as usize));
    // the address has its parts under these names
    let address = objects.iter().filter_map(Plist::as_dictionary).find(|d| d.contains_key("_city") || d.contains_key("_country"));
    let parts: Vec<String> = address.map_or(vec![], |a| ["_subLocality", "_city", "_state", "_country"].iter().filter_map(|k| a.get(k).and_then(follow)).filter_map(Plist::as_string).filter(|s| !s.is_empty() && *s != "$null").map(str::to_string).collect());
    let mut known: Vec<String> = vec![];
    for p in parts {
        if !known.contains(&p) {
            known.push(p);
        }
    }
    known.join(", ")
}
