//! PDFs: text by page, which pages are looked at, scans, and pages as pictures.

mod make;

use crowl_core::config::Indexing;
use crowl_core::{Kind, Media, Part};
use crowl_files::{look, looks_like_page, read_bytes, read_file, small};
use make::*;

fn places(r: &crowl_files::Read) -> Vec<&str> {
    r.parts.iter().filter_map(|p| if let Part::Picture { place, .. } = p { Some(place.as_str()) } else { None }).collect()
}

/// A report: a page of text, a chart, a photo, a table, a scan.
fn report() -> Option<(tempfile::TempDir, std::path::PathBuf)> {
    let scan = page_picture((595.0, 842.0), lines(12.0, 80.0, LETTER), 1700)?;
    let long: Vec<&str> = LETTER.iter().cycle().take(40).copied().collect();
    let text = lines(12.0, 60.0, &long);
    let mut chart = text[..22].to_vec();
    let curve: String = (0..80).map(|i| format!("{} {} l ", 60 + i * 6, 150.0 + 80.0 * (i as f32 / 9.0).sin())).collect();
    chart.push(Ink::Draw(format!("2 w 60 150 m {curve} S\n")));
    let mut pic = text[..18].to_vec();
    pic.push(Ink::Photo(jpeg(&photo(600, 400)), 600, 400, [60.0, 60.0, 460.0, 300.0]));
    let mut table = text[..14].to_vec();
    for i in 0..30 {
        table.push(Ink::Draw(format!("0.5 w 60 {0} m 520 {0} l S 0.9 g 60 {0} 460 12 re f 0 g\n", 60 + i * 14)));
    }
    let scan = vec![Ink::Photo(jpeg(&scan), scan.width(), scan.height(), [0.0, 0.0, 595.0, 842.0])];
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("report.pdf");
    std::fs::write(&f, pdf(&[text, chart, pic, table, scan, vec![]])).unwrap();
    Some((d, f))
}

#[test]
fn a_report() {
    let Some((d, f)) = report() else { return };
    let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
    assert_eq!((r.kind, r.title.as_str(), r.author.as_str(), r.created, r.extra["pages"].as_i64()), (Some(Kind::Document), "The harbour report", "Ann Example", Some(1_709_287_200_000), Some(6)));
    let t = text(&r);
    // lines of a paragraph are one
    assert!(t.contains("[page 1] ") && t.contains("the north wall. Our restorer has looked at them"), "{t}");
    // the chart, the photo and the scan; not the text, the table or the empty page
    assert_eq!(places(&r), ["page 2", "page 3", "page 5"]);
    let Some(Part::Picture { media, page, .. }) = r.parts.iter().find(|p| matches!(p, Part::Picture { .. })) else { panic!() };
    assert_eq!((media, *page), (&Media::PdfPage(f.to_string_lossy().into(), 2), true));
    // the words of the scan, read from its picture
    if cfg!(target_os = "macos") {
        let i = t.find("[page 5] ").expect("words of the scan");
        assert!(t[i..].contains("Harbourmaster") && t[i..].contains("4,250 euros"), "{}", &t[i..]);
    }
    let with = |how: &str, n: u32, words: bool| {
        let ix = Indexing { pages_as_pictures: how.into(), page_pictures: n, read_pictures: words, ..Default::default() };
        read_file(&f, &tools(), &ix).unwrap()
    };
    assert_eq!(places(&with("all", 40, false)), ["page 1", "page 2", "page 3", "page 4", "page 5"]);
    assert_eq!(places(&with("auto", 2, false)), ["page 2", "page 3"]);
    let none = with("none", 40, false);
    assert!(places(&none).is_empty() && !text(&none).contains("[page 5]"));
    // the pages as pictures
    let i = look(&Media::PdfPage(f.to_string_lossy().into(), 1), d.path(), 1000, &tools()).unwrap();
    assert_eq!((i.height(), i.width()), (1000, 707));
    assert!(looks_like_page(&i));
    assert!(i.pixels().any(|p| p.0 == [255, 255, 255]) && i.pixels().any(|p| p.0[0] < 60));
    let s = small(&Media::PdfPage(f.to_string_lossy().into(), 3), d.path(), 200, &tools()).unwrap();
    assert!(size_of_webp(&s).1 == 200 && s.len() < 20_000);
    assert!(look(&Media::PdfPage(f.to_string_lossy().into(), 99), d.path(), 100, &tools()).is_err());
}

#[test]
fn a_pdf_from_a_mail_keeps_its_pages() {
    let Some((_d, f)) = report() else { return };
    let ix = Indexing { read_pictures: false, ..Default::default() };
    let r = read_bytes(&std::fs::read(f).unwrap(), "report.pdf", "application/pdf", &tools(), &ix).unwrap();
    assert_eq!(r.keep.len(), 3);
    assert!(r.keep.iter().all(|k| k.0.ends_with(".webp") && size_of_webp(&k.1).1 == 1400));
    assert!(pictures(&r).iter().all(|m| matches!(m, Media::Kept(n) if r.keep.iter().any(|k| k.0 == *n))));
}

#[test]
fn slides_saved_as_pdf_are_looked_at() {
    if pdfium().is_none() {
        return;
    }
    let mut a = lines(40.0, 120.0, &["The harbour in 2030", "Three steps for the wall"]);
    a.push(Ink::Draw("0.2 0.4 0.8 rg 700 40 200 100 re f 0 g\n".into()));
    let r = read(&pdf_of((960.0, 540.0), "", "", &[a]), "talk.pdf");
    assert_eq!(pictures(&r).len(), 1);
}

#[test]
fn three_hundred_pages() {
    if pdfium().is_none() {
        return;
    }
    let long: Vec<&str> = LETTER.iter().cycle().take(45).copied().collect();
    let pages: Vec<Vec<Ink>> = (1..=300).map(|n| [lines(11.0, 50.0, &long), vec![Ink::Words(9.0, 290.0, 820.0, format!("folio {n}"))]].concat()).collect();
    let b = pdf(&pages);
    let t = std::time::Instant::now();
    let r = read(&b, "long.pdf");
    let took = t.elapsed();
    assert_eq!(r.parts.len(), 300);
    assert!(text(&r).contains("folio 300") && r.warning.is_none());
    println!("300 pages of {} letters in {took:.2?}: {:.0} pages a second", text(&r).len() / 300, 300.0 / took.as_secs_f64());
}

#[test]
fn a_pdf_cut_short_still_gives_something_or_a_sentence() {
    if pdfium().is_none() {
        return;
    }
    let b = pdf(&[lines(12.0, 80.0, LETTER), lines(12.0, 80.0, LETTER)]);
    let r = read(&b[..b.len() * 9 / 10], "a.pdf");
    assert!(!r.parts.is_empty() || r.warning.is_some());
    let r = read(b"%PDF-1.7\nnothing", "a.pdf");
    assert_eq!(r.warning.as_deref(), Some("It could not be read and may be damaged, so it is found by its name only."));
}

#[test]
#[cfg(target_os = "macos")]
fn other_scripts() {
    if pdfium().is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.txt");
    std::fs::write(&f, "Καλημέρα κόσμε\nשלום עולם\nمرحبا بالعالم\nПривет, мир\n").unwrap();
    let o = std::process::Command::new("/usr/sbin/cupsfilter").args(["-m", "application/pdf"]).arg(&f).output().unwrap();
    if !o.stdout.starts_with(b"%PDF") {
        eprintln!("the Mac's own PDF writer is not here: left out");
        return;
    }
    let t = text(&read(&o.stdout, "a.pdf"));
    for w in ["Καλημέρα κόσμε", "Привет, мир", "שלום", "עולם"] {
        assert!(t.contains(w), "{w}: {t}");
    }
}
