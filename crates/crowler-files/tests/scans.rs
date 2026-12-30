//! Pages that are pictures: scans in a PDF, a TIFF or a DjVu, few and many.

mod make;

use std::path::PathBuf;
use std::sync::Arc;

use crowler_core::config::{AppSource, Files, Indexing};
use crowler_core::source::{Done, Reader, Sink, Tray};
use crowler_core::{Found, Kind, Media, Millis, Part};
use crowler_files::{FilesReader, Read, Tools, has_pages, look, marks, read_file, words_of};
use image::RgbImage;
use make::*;

/// The number of this page, in words that no other has.
fn own(n: usize) -> String {
    const SHIPS: [&str; 8] = ["Alcyone", "Belle Poule", "Cormorant", "Dorada", "Esperance", "Fulmar", "Gannet", "Halcyon"];
    format!("The {} pays {} euros", SHIPS[n % 8], 1000 + n * 7)
}

fn sheet(n: usize) -> Option<RgbImage> {
    scanned(&["Harbour of Lisbon, dues of the year", &own(n), "to be paid before the last day of March."])
}

/// What it says and shows, in short: the pages in their order, with whether each says what it should.
fn pages(r: &Read) -> Vec<String> {
    r.parts
        .iter()
        .map(|p| match p {
            Part::Text { text, place } => {
                let n: usize = place.strip_prefix("page ").and_then(|n| n.parse().ok()).unwrap_or(0);
                format!("{n}{}", if n > 0 && text.contains(&own(n)) { "" } else { "?" })
            }
            Part::Picture { media: Media::PdfPage(_, n), page: true, .. } => format!("({n})"),
            Part::Picture { .. } => "picture".into(),
        })
        .collect()
}

fn on_disk(name: &str, b: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::Builder::new().prefix("crowler").tempdir().unwrap();
    let f = crowler_core::config::real(d.path()).unwrap().join(name);
    std::fs::write(&f, b).unwrap();
    (d, f)
}

#[test]
fn a_letter_in_one_tiff_is_a_document_with_pages() {
    let Some(all) = (1..=3).map(sheet).collect::<Option<Vec<_>>>().filter(|_| reads()) else { return };
    let grey: Vec<_> = all.iter().map(|p| image::DynamicImage::from(p.clone()).into_luma8()).collect();
    let b = tiff(&grey, true, |_| 2);
    let (d, f) = on_disk("letter.tif", &b);
    let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
    assert_eq!((r.kind, r.extra["pages"].as_u64()), (Some(Kind::Document), Some(3)));
    assert_eq!(pages(&r), ["1", "(1)", "2", "(2)", "3", "(3)"], "{}", text(&r));
    // each can be looked at, and its words are found on it
    assert!(has_pages("letter.TIF") && !has_pages("letter.txt") && !has_pages("tif"));
    let second = Media::PdfPage(f.to_string_lossy().into(), 2);
    let i = look(&second, d.path(), 800, &tools()).unwrap();
    assert_eq!(i.height(), 800);
    assert_eq!(marks(&second, d.path(), &["Cormorant".into()], &tools()).unwrap().len(), 1);
    assert!(marks(&second, d.path(), &["Belle".into()], &tools()).unwrap().is_empty());
    assert!(look(&Media::PdfPage(f.to_string_lossy().into(), 4), d.path(), 800, &tools()).is_err());
    // from a mail, where there is no file to come back to
    let r = read(&b, "letter.tif");
    assert_eq!((r.keep.len(), pictures(&r).len()), (3, 3));
    assert!(text(&r).contains(&own(3)));
    // one page is a picture like any other, and so are several photos
    let r = read(&tiff(&grey[..1], false, |_| 0), "letter.tif");
    assert!(r.kind == Some(Kind::Image) && text(&r).contains(&own(1)) && !r.extra.contains_key("pages"), "{}", text(&r));
    let grey: Vec<_> = (0..2).map(|_| image::DynamicImage::from(photo(400, 300)).into_luma8()).collect();
    let r = read(&tiff(&grey, true, |_| 0), "photos.tif");
    assert!(r.kind == Some(Kind::Image) && r.parts.len() == 1, "{}", text(&r));
    // without reading pictures it is one
    let r = read_file(&f, &tools(), &Indexing { read_pictures: false, ..Default::default() }).unwrap();
    assert!(r.kind == Some(Kind::Image) && r.parts.len() == 1, "{}", text(&r));
}

#[test]
fn pictures_of_messages_and_notes_say_what_is_in_them() {
    let Some(one) = sheet(5).filter(|_| reads()) else { return };
    let (d, f) = on_disk("photo of the notice.png", &png(&one));
    std::fs::write(d.path().join("3-of-a-chat.jpg"), jpeg(&sheet(6).unwrap())).unwrap();
    std::fs::write(d.path().join("3-a-view.jpg"), jpeg(&photo(400, 300))).unwrap();
    let all = [Media::File(f.to_string_lossy().into()), Media::Kept("3-of-a-chat.jpg".into()), Media::Kept("3-a-view.jpg".into()), Media::Kept("3-gone.jpg".into()), Media::Kept("../../etc/passwd".into())];
    let all: Vec<&Media> = all.iter().collect();
    let said = words_of(&all, d.path(), "fast", &tools());
    let has = |i: usize, n: usize| said[i].as_ref().is_some_and(|s| s.contains(&own(n)));
    assert!(said.len() == 5 && has(0, 5) && has(1, 6), "{said:?}");
    // one without words is another thing than one that could not be read
    assert_eq!(said[2..], [Some(String::new()), None, None]);
    // as when the program that reads them cannot be started, or ends at once
    for program in ["/nowhere/at/all", "/usr/bin/false"] {
        let broken = Tools::new(pdfium(), Some(vec![program.into()]));
        assert_eq!(words_of(&all[..3], d.path(), "fast", &broken), [None, None, None], "{program}");
    }
}

#[test]
fn a_picture_that_could_not_be_read_gets_a_second_time() {
    let Some(one) = sheet(5).filter(|_| reads()) else { return };
    let (d, f) = on_disk("notice.png", &png(&one));
    let c = Files { folders: vec![d.path().to_string_lossy().into()], apps: false, ..Default::default() };
    let whole = FilesReader::new(c.clone(), Indexing::default(), tools());
    // as when the program that reads them cannot be started
    let broken = FilesReader::new(c, Indexing::default(), Arc::new(Tools::new(pdfium(), Some(vec!["/nowhere/at/all".into()]))));
    let mut t = Tray::new();
    // whether it was read, and says what is in it from then on
    let mut look_over = |by: &FilesReader| {
        assert_eq!(t.read(by, &AppSource::default()).unwrap(), Done::Whole);
        let ext = t.items.keys().find(|k| k.ends_with("notice.png")).unwrap();
        (!t.same.contains(ext), t.text(ext).contains("dues of the year"))
    };
    assert_eq!([look_over(&broken), look_over(&whole), look_over(&whole)], [(true, false), (true, true), (false, true)]);
    // one that never can be read is not tried each time
    std::fs::write(&f, png(&sheet(6).unwrap())).unwrap();
    assert_eq!([look_over(&broken), look_over(&broken), look_over(&broken)], [(true, false), (true, false), (false, false)]);
}

#[test]
fn a_djvu_says_what_came_with_it_and_else_what_its_pages_show() {
    let Some(all) = (1..=3).map(sheet).collect::<Option<Vec<_>>>() else { return };
    let [a, b, c] = <[RgbImage; 3]>::try_from(all).unwrap();
    let said = ["Harbour of Lisbon, dues of the year", &own(2), "to be paid before the last day of", "March, or the ship stays where it is."];
    let r = read(&djvu(&[(b.clone(), &said)], "Dues of the harbour"), "dues.djvu");
    assert_eq!((r.kind, r.title.as_str(), r.author.as_str(), r.parts.len()), (Some(Kind::Document), "Dues of the harbour", "Ann Example", 1));
    assert!(text(&r).contains("[page 1]") && text(&r).contains(&own(2)), "{}", text(&r));
    let (d, f) = on_disk("dues.djvu", &djvu(&[(a, &[]), (b, &said), (c, &[])], ""));
    let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
    assert_eq!((r.kind, r.extra["pages"].as_u64()), (Some(Kind::Document), Some(3)));
    assert!(text(&r).contains("to be paid before the last day of March, or the ship stays"), "{}", text(&r));
    if reads() {
        assert_eq!(pages(&r), ["1", "(1)", "2", "3", "(3)"], "{}", text(&r));
    }
    // what is only a picture is left when these are not read
    let r = read_file(&f, &tools(), &Indexing { read_pictures: false, ..Default::default() }).unwrap();
    assert_eq!(pages(&r), ["(1)", "2", "(3)"], "{}", text(&r));
    let i = look(&Media::PdfPage(f.to_string_lossy().into(), 3), d.path(), 700, &tools()).unwrap();
    assert!(i.height() == 700 && i.pixels().any(|p| p.0[0] < 60) && i.get_pixel(5, 5).0 == [255; 3]);
    assert!(look(&Media::PdfPage(f.to_string_lossy().into(), 4), d.path(), 700, &tools()).is_err());
}

/// Notes what is handed in, one after the other: the end of its name, where it got to, and how much it says.
#[derive(Default)]
struct Notes {
    tray: Tray,
    all: Vec<(String, String, usize)>,
    /// Ends the reading once something with this in its version came in.
    until: Option<&'static str>,
}

impl Sink for Notes {
    fn version(&mut self, ext: &str) -> Option<String> {
        self.tray.version(ext)
    }
    fn put(&mut self, item: Found) -> anyhow::Result<()> {
        let far = item.version.split_once("-pages-").map_or("all", |v| v.1).to_string();
        let says = item.parts.iter().filter(|p| matches!(p, Part::Text { place, .. } if place.starts_with("page "))).count();
        self.all.push((item.title.clone(), far, says));
        self.tray.put(item)
    }
    fn same(&mut self, ext: &str) {
        self.tray.same(ext)
    }
    fn gone(&mut self, ext: &str) {
        self.tray.gone(ext)
    }
    fn uses(&mut self, ext: &str, uses: u32, used: Option<Millis>) {
        self.tray.uses(ext, uses, used)
    }
    fn cursor(&self) -> String {
        self.tray.cursor()
    }
    fn set_cursor(&mut self, cursor: &str) {
        self.tray.set_cursor(cursor)
    }
    fn keep(&mut self, name: &str, bytes: &[u8]) -> anyhow::Result<Media> {
        self.tray.keep(name, bytes)
    }
    fn stop(&self) -> bool {
        self.until.is_some_and(|u| self.tray.items.values().any(|i| i.version.ends_with(u)))
    }
    fn progress(&mut self, _done: u64, _all: u64) {}
    fn warn(&mut self, what: String) {
        self.tray.warn(what)
    }
}

/// Nothing else waits for the words of a long scan, and its first pages do not wait for its last one.
#[test]
fn a_long_scan_waits_for_the_others_and_is_found_early() {
    // (small ones, which are read quickly)
    let small = |n| page_picture((300.0, 200.0), lines(14.0, 60.0, &[&own(n), "to be paid in March."]), 700);
    let Some(all) = (1..=34).map(small).collect::<Option<Vec<_>>>().filter(|_| reads()) else { return };
    let (_d, f) = on_disk("years.pdf", &scans(&all));
    for (n, days) in [("before.txt", 20u64), ("after.txt", 0)] {
        let other = f.with_file_name(n);
        std::fs::write(&other, "words").unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400)).unwrap();
    }
    let c = Files { folders: vec![f.parent().unwrap().to_string_lossy().into()], apps: false, ..Default::default() };
    let reader = FilesReader::new(c, Indexing { speed: "fast".into(), page_pictures: 2, ..Default::default() }, tools());
    let how = AppSource::default();
    let name = |n: &str, far: &str, says: usize| (n.to_string(), far.to_string(), says);

    let mut t = Notes::default();
    assert_eq!(reader.read(&how, &mut t).unwrap(), Done::Whole);
    let scan: Vec<_> = t.all.iter().filter(|a| a.0 == "years.pdf").cloned().collect();
    assert_eq!(scan, [name("years.pdf", "0", 0), name("years.pdf", "32", 32), name("years.pdf", "all", 34)]);
    // both files came before its words did, though one is older
    let at = |n: &str, far: &str| t.all.iter().position(|a| a.0 == n && a.1 == far).unwrap();
    assert!(at("before.txt", "all").max(at("after.txt", "all")) < at("years.pdf", "32"), "{:?}", t.all);
    let i = &t.tray.items[&*f.to_string_lossy()];
    assert!(i.parts.iter().filter_map(|p| if let Part::Text { place, .. } = p { place.strip_prefix("page ")?.parse::<u32>().ok() } else { None }).eq(1..=34));
    // it stays as it is
    t.all.clear();
    reader.read(&how, &mut t).unwrap();
    assert!(t.all.is_empty() && t.tray.same.len() == 3);

    // ended on the way, it is found by what is there, and read again to its end
    let mut t = Notes { until: Some("-pages-32"), ..Default::default() };
    assert_eq!(reader.read(&how, &mut t).unwrap(), Done::Part);
    assert_eq!(t.tray.items[&*f.to_string_lossy()].parts.iter().filter(|p| matches!(p, Part::Text { .. })).count(), 32);
    (t.until, t.all) = (None, vec![]);
    reader.read(&how, &mut t).unwrap();
    assert_eq!(t.all, [name("years.pdf", "all", 34)]);

    // one that has changed keeps its old words until the new ones are all read
    std::fs::write(&f, scans(&all[2..8])).unwrap();
    t.all.clear();
    assert!(reader.touch(std::slice::from_ref(&f), &mut t));
    assert_eq!(t.all, [name("years.pdf", "all", 6)]);
}
