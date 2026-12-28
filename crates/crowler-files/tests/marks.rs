//! Where words stand on a page. The words that should be marked are drawn in red, so the marks can be held against
//! the page as it looks: all the red in them, and no black.

mod make;

use std::path::Path;

use crowler_core::Media;
use crowler_files::{look, marks};
use image::RgbImage;
use make::*;

/// A line of text; what stands between stars is red. `turn` is how the line runs, as a PDF says it.
fn turned(size: f32, turn: &str, x: f32, y: f32, text: &str) -> Ink {
    let mut s = format!("BT /F1 {size} Tf {turn} {x} {y} Tm ");
    for (i, t) in text.split('*').enumerate() {
        s.push_str(&format!("{} rg ({t}) Tj ", if i % 2 == 1 { "1 0 0" } else { "0 0 0" }));
    }
    Ink::Draw(s + "ET\n")
}
fn say(x: f32, y: f32, text: &str) -> Ink {
    turned(14.0, "1 0 0 1", x, y, text)
}
fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|w| w.to_string()).collect()
}
fn on(d: &Path, pages: &[Vec<Ink>]) -> String {
    let f = d.join("a.pdf");
    std::fs::write(&f, pdf(pages)).unwrap();
    f.to_string_lossy().into()
}

/// How much of the red is marked, and of the black, 0 to 1; and the most room (in pixels) a mark leaves beside the red.
fn held_against(img: &RgbImage, marks: &[[f32; 4]]) -> (f32, f32, f32) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let edge = |m: &[f32; 4]| [m[0] * w, m[1] * h, (m[0] + m[2]) * w, (m[1] + m[3]) * h];
    let mut n = [[0f32; 2]; 2];
    let mut red: Vec<[f32; 4]> = marks.iter().map(|_| [f32::MAX, f32::MAX, 0.0, 0.0]).collect();
    for (x, y, p) in img.enumerate_pixels() {
        let (x, y, is_red) = (x as f32 + 0.5, y as f32 + 0.5, p[0] > 150 && p[1] < 110);
        if !is_red && p[0] > 90 {
            continue;
        }
        let inside = marks.iter().position(|m| { let e = edge(m); x > e[0] && x < e[2] && y > e[1] && y < e[3] });
        n[is_red as usize][inside.is_some() as usize] += 1.0;
        if let Some(r) = inside.filter(|_| is_red).map(|i| &mut red[i]) {
            *r = [r[0].min(x), r[1].min(y), r[2].max(x), r[3].max(y)];
        }
    }
    let room = marks.iter().zip(&red).flat_map(|(m, r)| { let e = edge(m); [r[0] - e[0], r[1] - e[1], e[2] - r[2], e[3] - r[3]] }).fold(0f32, f32::max);
    let part = |v: [f32; 2]| v[1] / (v[0] + v[1]).max(1.0);
    (part(n[1]), part(n[0]), room)
}

/// The marks of a page, which have to be `n` and just where the red is.
fn exact(file: &str, page: u32, w: &[&str], n: usize) -> Vec<[f32; 4]> {
    let m = Media::PdfPage(file.into(), page);
    let v = marks(&m, Path::new(""), &words(w), &tools()).unwrap();
    assert_eq!(v.len(), n, "page {page}, {w:?}: {v:?}");
    let (red, black, room) = held_against(&look(&m, Path::new(""), 1400, &tools()).unwrap(), &v);
    // a line of 14 points is 23 pixels here
    assert!(red > 0.99 && black < 0.01 && room < 14.0, "page {page}, {w:?}: {red} of the red, {black} of the black, {room} too large: {v:?}");
    v
}

#[test]
fn words_on_a_page() {
    if pdfium().is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let f = on(d.path(), &[
        vec![say(60.0, 700.0, "Die *Rechnung* f\u{fc}r das Caf\u{e9} am Hafen"), say(60.0, 660.0, "Zwei *Rechnungen* und eine Abrechnung")],
        vec![say(60.0, 700.0, "He painted the *blue wall* of the harbour"), say(60.0, 660.0, "The *wall* was *Blue*, the boat was red.")],
        vec![say(60.0, 700.0, "The blue boat, a wall, and the *blue wall* of old."), say(60.0, 660.0, "Again: *blue*"), say(60.0, 640.0, "*walls* here")],
        vec![Ink::Draw("1 0 0 rg BT /F2 14 Tf 60 700 Td (\\001nal) Tj 0 g ( words in the ) Tj 1 0 0 rg (of\\001ce) Tj ET\n".into())],
    ]);
    let v = exact(&f, 1, &["rechn"], 2);
    // from the top left: 60 points in, 142 down
    assert!((v[0][0] - 86.0 / 595.0).abs() < 0.02 && (v[0][1] + v[0][3] / 2.0 - 138.0 / 842.0).abs() < 0.01, "{v:?}");
    // neighbours share a mark
    exact(&f, 2, &["blue", "wall"], 3);
    // a phrase, also over the end of a line
    exact(&f, 3, &["blue wall"], 3);
    // letters drawn as one
    exact(&f, 4, &["fina", "office"], 2);
    let none = |w: &[&str]| marks(&Media::PdfPage(f.clone(), 1), d.path(), &words(w), &tools()).unwrap().is_empty();
    assert!(none(&[]) && none(&["", " "]) && none(&["schiff"]));
}

#[test]
fn turned_and_cut_pages() {
    if pdfium().is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    // the second line stands outside the part of the page that shows
    let page = |facts: &'static str| vec![Ink::Page(facts), say(120.0, 500.0, "The *harbour* wall of the old town"), say(120.0, 40.0, "The *harbour* below the edge")];
    let all = ["", "/Rotate 90", "/Rotate 180", "/Rotate 270", "/CropBox[100 200 400 700]", "/CropBox[100 200 400 700]/Rotate 90", "/CropBox[100 200 400 700]/Rotate 270"];
    let f = on(d.path(), &all.map(page));
    for (i, facts) in all.iter().enumerate() {
        exact(&f, i as u32 + 1, &["harb"], if facts.contains("Crop") { 1 } else { 2 });
    }
    // text that runs up and down the page
    let f = on(d.path(), &[vec![turned(14.0, "0 1 -1 0", 200.0, 200.0, "Up the *harbour wall* to the lamp"), turned(14.0, "0 -1 1 0", 300.0, 700.0, "Down the *harbour wall* again")]]);
    exact(&f, 1, &["wall", "harbour"], 2);
}

#[test]
fn two_columns() {
    if pdfium().is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let left = ["The harbour office sends", "one *invoice* each spring", "and asks for the *pay*-", "*ment* within a month, so", "please look at the *blue*"];
    let right = ["*wall* before the summer,", "when the *invoice* is paid", "and the boats are out at", "sea again until autumn", "*blue* paint is in store"];
    let col = |x: f32, l: &[&str]| l.iter().enumerate().map(|(i, t)| say(x, 700.0 - 18.0 * i as f32, t)).collect::<Vec<_>>();
    let mut page = col(60.0, &left);
    page.extend(col(300.0, &right));
    // the same, written line by line across both columns
    let across = (0..5).flat_map(|i| [say(60.0, 700.0 - 18.0 * i as f32, left[i]), say(300.0, 700.0 - 18.0 * i as f32, right[i])]).collect();
    let f = on(d.path(), &[page, across]);
    let v = exact(&f, 1, &["invoice", "payment", "blue", "wall"], 7);
    // down the left column, then down the right one
    let order: Vec<(bool, i32)> = v.iter().map(|m| (m[0] > 0.5, (((m[1] + m[3] / 2.0) * 842.0 - 128.0) / 18.0) as i32)).collect();
    assert_eq!(order, [(false, 1), (false, 2), (false, 3), (false, 4), (true, 0), (true, 1), (true, 4)], "{v:?}");
    let v = marks(&Media::PdfPage(f, 2), d.path(), &words(&["invoice", "blue"]), &tools()).unwrap();
    // "blue" at the end of the left column and at the beginning of the right one are not one mark
    assert!(v.len() == 4 && v.iter().all(|m| m[2] < 0.12), "{v:?}");
}

#[test]
fn scans_and_pictures() {
    let text = ["The *Harbourmaster* signed it", "with the *blue wall* in sight", "of the old lighthouse, and the", "invoice of March was *paid*"];
    let ink = || text.iter().enumerate().map(|(i, t)| turned(22.0, "1 0 0 1", 80.0, 700.0 - 60.0 * i as f32, t)).collect::<Vec<_>>();
    let Some(scan) = page_picture((595.0, 842.0), ink(), 1700) else { return };
    let d = tempfile::tempdir().unwrap();
    let photo = Ink::Photo(jpeg(&scan), scan.width(), scan.height(), [0.0, 0.0, 595.0, 842.0]);
    let stamped = vec![Ink::Photo(jpeg(&scan), scan.width(), scan.height(), [0.0, 0.0, 595.0, 842.0]), say(80.0, 60.0, "*paid* 12 March")];
    let f = on(d.path(), &[vec![photo], stamped]);
    std::fs::write(d.path().join("a.png"), png(&scan)).unwrap();
    let file = d.path().join("a.png").to_string_lossy().into_owned();
    for m in [Media::PdfPage(f.clone(), 1), Media::PdfPage(f, 2), Media::File(file), Media::Kept("a.png".into())] {
        let v = marks(&m, d.path(), &words(&["harbourm", "blue", "wall", "paid"]), &tools()).unwrap();
        if cfg!(not(target_os = "macos")) && v.is_empty() {
            // no reader of pictures here
            continue;
        }
        let stamp = matches!(m, Media::PdfPage(_, 2)) as usize;
        assert_eq!(v.len(), 3 + stamp, "{m:?}: {v:?}");
        let (red, black, room) = held_against(&look(&m, d.path(), 1400, &tools()).unwrap(), &v);
        println!("{m:?}: {red} of the red, {black} of the black, {room} pixels of room");
        assert!(red > 0.93 && black < 0.04 && room < 30.0, "{m:?}: {red} of the red, {black} of the black, {room} too large: {v:?}");
    }
    assert!(marks(&Media::Kept("../a.png".into()), d.path(), &words(&["a"]), &tools()).is_err());
    assert!(marks(&Media::File("/no/such.png".into()), d.path(), &words(&["a"]), &tools()).is_err());
}

#[test]
fn many_words_and_missing_pages() {
    if pdfium().is_none() {
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let line = ["harbour of"; 8].join(" ");
    let f = on(d.path(), &[(0..50).map(|i| turned(9.0, "1 0 0 1", 40.0, 800.0 - 15.0 * i as f32, &line)).collect()]);
    let v = marks(&Media::PdfPage(f.clone(), 1), d.path(), &words(&["harbour"]), &tools()).unwrap();
    assert!(v.len() == 200 && v.iter().all(|m| m.iter().all(|x| (0.0..=1.0).contains(x)) && m[2] > 0.0 && m[3] > 0.0));
    for n in [0, 2, u32::MAX] {
        assert!(marks(&Media::PdfPage(f.clone(), n), d.path(), &words(&["harbour"]), &tools()).is_err());
    }
    std::fs::write(d.path().join("b.pdf"), b"%PDF-1.4 and nothing more").unwrap();
    assert!(marks(&Media::PdfPage(d.path().join("b.pdf").to_string_lossy().into(), 1), d.path(), &words(&["harbour"]), &tools()).is_err());
}
