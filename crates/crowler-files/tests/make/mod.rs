//! Files made up for the tests: nothing here comes from a real person's computer.
#![allow(dead_code, unused_imports)]

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crowler_core::config::Indexing;
use crowler_core::{Media, Part};
use crowler_files::{Read, Tools, read_bytes};
use image::RgbImage;

mod tiff;
pub use tiff::tiff;

pub fn pdfium() -> Option<PathBuf> {
    let name = if cfg!(windows) { "bin/pdfium.dll" } else if cfg!(target_os = "macos") { "lib/libpdfium.dylib" } else { "lib/libpdfium.so" };
    let p = std::env::var_os("CROWLER_PDFIUM").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/pdfium").join(name));
    let p = p.canonicalize().ok();
    if p.is_none() {
        eprintln!("pdfium is not here: tests of PDFs are left out");
    }
    p
}

/// The folder of Crowler's own reader of words in pictures. `node app/parts.ts` brings it here, and pdfium too.
pub fn letters() -> Option<PathBuf> {
    let p = std::env::var_os("CROWLER_LETTERS").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.dev/letters"));
    let p = p.canonicalize().ok();
    if p.is_none() {
        eprintln!("Crowler's own reader of words in pictures is not here: its tests are left out");
    }
    p
}

/// Whether words in pictures are read here: a Mac has a reader of its own.
pub fn reads() -> bool {
    cfg!(target_os = "macos") || letters().is_some()
}

/// With what Crowler brings along on this system. On a Mac CROWLER_OWN=1 reads pictures as on the other two.
pub fn tools() -> Arc<Tools> {
    let mut t = Tools::new(pdfium(), None);
    if cfg!(not(target_os = "macos")) || std::env::var_os("CROWLER_OWN").is_some() {
        t.letters = letters();
    }
    Arc::new(t)
}

pub fn read(bytes: &[u8], name: &str) -> Read {
    read_bytes(bytes, name, "", &tools(), &Indexing::default()).unwrap()
}

/// All text, with places: "[page 1] words".
pub fn text(r: &Read) -> String {
    r.parts
        .iter()
        .map(|p| match p {
            Part::Text { text, place } => format!("[{place}] {text}\n"),
            Part::Picture { place, words, page, .. } => format!("<{place}{}> {words}\n", if *page { ", page" } else { "" }),
        })
        .collect()
}

pub fn pictures(r: &Read) -> Vec<&Media> {
    r.parts.iter().filter_map(|p| if let Part::Picture { media, .. } = p { Some(media) } else { None }).collect()
}

pub fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (n, b) in parts {
        z.start_file(*n, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

const CORE: &str = r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d" xmlns:dcterms="t"><dc:title>TITLE</dc:title><dc:creator>Ann Example</dc:creator><dcterms:created>2024-03-01T10:00:00Z</dcterms:created></cp:coreProperties>"#;

pub fn docx(title: &str, body: &str, media: &[(&str, &[u8])]) -> Vec<u8> {
    let doc = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="w"><w:body>{body}</w:body></w:document>"#);
    let kind = |n: &str| if n.contains("charts/") { "chart" } else if n.contains("diagrams/") { "diagramData" } else { "image" };
    let rels: String = media.iter().enumerate().map(|(i, m)| format!(r#"<Relationship Id="r{i}" Type="http://x/{}" Target="{}"/>"#, kind(m.0), m.0.trim_start_matches("word/"))).collect();
    let rels = format!("<Relationships>{rels}</Relationships>");
    let core = CORE.replace("TITLE", title);
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", b"<Types/>"),
        ("docProps/core.xml", core.as_bytes()),
        ("word/document.xml", doc.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/styles.xml", br#"<w:styles><w:style w:styleId="berschrift1"><w:name w:val="heading 1"/></w:style></w:styles>"#),
        ("word/footnotes.xml", br#"<w:footnotes><w:footnote><w:p><w:r><w:t>A note at the foot</w:t></w:r></w:p></w:footnote></w:footnotes>"#),
    ];
    parts.extend_from_slice(media);
    zip(&parts)
}

pub fn para(s: &str) -> String {
    format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", s.replace('&', "&amp;").replace('<', "&lt;"))
}

pub fn pptx(slides: &[(&str, &str, &str)], media: &[u8]) -> Vec<u8> {
    let ids: String = (0..slides.len()).map(|i| format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 256 + i, 90 - i)).collect();
    let rels: String = (0..slides.len()).map(|i| format!(r#"<Relationship Id="rId{}" Type="x/slide" Target="slides/slide{}.xml"/>"#, 90 - i, slides.len() - i)).collect();
    let mut own: Vec<(String, Vec<u8>)> = vec![
        ("ppt/presentation.xml".into(), format!(r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"#).into_bytes()),
        ("ppt/_rels/presentation.xml.rels".into(), format!("<Relationships>{rels}</Relationships>").into_bytes()),
        ("docProps/core.xml".into(), CORE.replace("TITLE", "PowerPoint Presentation").into_bytes()),
        ("ppt/media/image1.png".into(), media.to_vec()),
    ];
    for (i, (title, body, notes)) in slides.iter().enumerate() {
        // stored in another order than shown
        let n = slides.len() - i;
        let sp = |kind: &str, t: &str| format!(r#"<p:sp><p:nvSpPr><p:nvPr><p:ph type="{kind}"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{t}</a:t></a:r></a:p></p:txBody></p:sp>"#);
        own.push((format!("ppt/slides/slide{n}.xml"), format!(r#"<p:sld xmlns:p="p" xmlns:a="a">{}{}{}</p:sld>"#, sp("title", title), sp("body", body), sp("sldNum", "77")).into_bytes()));
        own.push((format!("ppt/slides/_rels/slide{n}.xml.rels"), format!(r#"<Relationships><Relationship Id="r1" Type="x/notesSlide" Target="../notesSlides/n{n}.xml"/>{}</Relationships>"#, if i == 0 { r#"<Relationship Id="r2" Type="x/image" Target="../media/image1.png"/>"# } else { "" }).into_bytes()));
        own.push((format!("ppt/notesSlides/n{n}.xml"), format!(r#"<p:notes xmlns:p="p" xmlns:a="a">{}{}</p:notes>"#, sp("body", notes), sp("sldNum", "78")).into_bytes()));
    }
    zip(&own.iter().map(|(n, b)| (n.as_str(), &b[..])).collect::<Vec<_>>())
}

/// A workbook: sheets of rows, text or numbers. Text goes in the shared list, as Excel writes it.
pub fn xlsx(sheets: &[(&str, Vec<Vec<String>>)]) -> Vec<u8> {
    let mut shared = String::new();
    let mut n = 0;
    let mut own: Vec<(String, Vec<u8>)> = vec![];
    let col = |mut i: usize| {
        let mut s = String::new();
        loop {
            s.insert(0, (b'A' + (i % 26) as u8) as char);
            if i < 26 {
                break s;
            }
            i = i / 26 - 1;
        }
    };
    for (i, (_, rows)) in sheets.iter().enumerate() {
        let mut x = String::from("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1:");
        x.push_str(&format!("{}{}\"/><sheetData>", col(rows.first().map_or(1, |r| r.len()).max(1) - 1), rows.len().max(1)));
        for (y, row) in rows.iter().enumerate() {
            x.push_str(&format!("<row r=\"{}\">", y + 1));
            for (c, v) in row.iter().enumerate() {
                let at = format!("{}{}", col(c), y + 1);
                if v.is_empty() {
                    continue;
                }
                if let Some(d) = v.strip_prefix("date:") {
                    x.push_str(&format!("<c r=\"{at}\" s=\"1\"><v>{d}</v></c>"));
                } else if v.parse::<f64>().is_ok() {
                    x.push_str(&format!("<c r=\"{at}\"><v>{v}</v></c>"));
                } else {
                    x.push_str(&format!("<c r=\"{at}\" t=\"s\"><v>{n}</v></c>"));
                    shared.push_str(&format!("<si><t>{}</t></si>", v.replace('&', "&amp;")));
                    n += 1;
                }
            }
            x.push_str("</row>");
        }
        x.push_str("</sheetData></worksheet>");
        own.push((format!("xl/worksheets/sheet{}.xml", i + 1), x.into_bytes()));
    }
    let names: String = sheets.iter().enumerate().map(|(i, s)| format!("<sheet name=\"{}\" sheetId=\"{}\" r:id=\"rId{}\"/>", s.0, i + 1, i + 1)).collect();
    let rels: String = (1..=sheets.len()).map(|i| format!("<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>")).collect();
    let ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    own.push(("xl/workbook.xml".into(), format!("<workbook xmlns=\"{ns}\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{names}</sheets></workbook>").into_bytes()));
    own.push(("xl/_rels/workbook.xml.rels".into(), format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}<Relationship Id=\"rId98\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/><Relationship Id=\"rId99\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>").into_bytes()));
    own.push(("xl/sharedStrings.xml".into(), format!("<sst xmlns=\"{ns}\">{shared}</sst>").into_bytes()));
    own.push(("xl/styles.xml".into(), format!("<styleSheet xmlns=\"{ns}\"><cellXfs count=\"2\"><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/></cellXfs></styleSheet>").into_bytes()));
    own.push(("[Content_Types].xml".into(), b"<Types/>".to_vec()));
    own.push(("_rels/.rels".into(), br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.to_vec()));
    own.push(("docProps/core.xml".into(), CORE.replace("TITLE", "Household numbers").into_bytes()));
    zip(&own.iter().map(|(n, b)| (n.as_str(), &b[..])).collect::<Vec<_>>())
}

pub fn open_document(kind: &str, content: &str, more: &[(&str, &[u8])]) -> Vec<u8> {
    let mime = format!("application/vnd.oasis.opendocument.{kind}");
    let c = format!(r#"<office:document-content xmlns:office="o" xmlns:text="t" xmlns:table="b" xmlns:draw="d" xmlns:xlink="x">{content}</office:document-content>"#);
    let mut p: Vec<(&str, &[u8])> = vec![
        ("mimetype", mime.as_bytes()),
        ("content.xml", c.as_bytes()),
        ("meta.xml", br#"<office:document-meta xmlns:dc="d" xmlns:meta="m"><dc:title>The open plan</dc:title><meta:initial-creator>Bo Example</meta:initial-creator><meta:creation-date>2024-03-01T10:00:00Z</meta:creation-date></office:document-meta>"#),
        ("META-INF/manifest.xml", b"<manifest/>"),
    ];
    for m in more {
        p.retain(|x| x.0 != m.0);
        p.push(*m);
    }
    zip(&p)
}

pub fn epub() -> Vec<u8> {
    zip(&[
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/book.opf"/></rootfiles></container>"#),
        ("OEBPS/book.opf", br#"<package xmlns:dc="d"><metadata><dc:title>The Lighthouse Year</dc:title><dc:creator>Mira Example</dc:creator><dc:language>en</dc:language><dc:date>2019-05-01</dc:date></metadata><manifest><item id="c1" href="one%20a.xhtml"/><item id="c2" href="two.xhtml"/><item id="toc" href="toc.ncx" media-type="application/x-dtbncx+xml"/></manifest><spine><itemref idref="c1"/><itemref idref="c2"/></spine></package>"#),
        ("OEBPS/toc.ncx", br#"<ncx><navMap><navPoint><navLabel><text>The storm</text></navLabel><content src="one%20a.xhtml"/></navPoint><navPoint><navLabel><text>The calm</text></navLabel><content src="two.xhtml#x"/></navPoint></navMap></ncx>"#),
        ("OEBPS/one a.xhtml", b"<html><head><title>x</title></head><body><p>Waves broke over the gallery.</p></body></html>"),
        ("OEBPS/two.xhtml", b"<html><body><p>In the morning the sea was glass.</p><img src=\"img/lamp.jpg\" alt=\"The lamp room at dawn\"></body></html>"),
        ("OEBPS/img/lamp.jpg", &jpeg(&photo(400, 300))),
    ])
}

// ---- PDF

/// What to draw on a page of a made-up PDF.
#[derive(Clone)]
pub enum Ink {
    /// Size, x, y from the top, words.
    Words(f32, f32, f32, String),
    /// A picture (JPEG, with its size) in a frame: x, y from the bottom, width, height.
    Photo(Vec<u8>, u32, u32, [f32; 4]),
    /// Raw drawing.
    Draw(String),
    /// Added to the page's own facts: how it is turned and cut.
    Page(&'static str),
}

pub fn lines(size: f32, from: f32, all: &[&str]) -> Vec<Ink> {
    all.iter().enumerate().map(|(i, l)| Ink::Words(size, 56.0, from + i as f32 * size * 1.35, l.to_string())).collect()
}

pub fn pdf_of(size: (f32, f32), info: &str, more: &str, pages: &[Vec<Ink>]) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = vec![vec![], vec![], b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_vec(), format!("<<{info}>>").into_bytes()];
    let mut kids = String::new();
    for p in pages {
        let (mut s, mut x, mut facts) = (String::new(), String::new(), "");
        for i in p {
            match i {
                Ink::Words(z, l, t, w) => s.push_str(&format!("BT /F1 {z} Tf {l} {} Td ({}) Tj ET\n", size.1 - t, w.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)"))),
                Ink::Draw(d) => s.push_str(d),
                Ink::Page(f) => facts = f,
                Ink::Photo(b, w, h, [l, y, pw, ph]) => {
                    let mut o = format!("<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>stream\n", b.len()).into_bytes();
                    o.extend_from_slice(b);
                    o.extend_from_slice(b"\nendstream");
                    objects.push(o);
                    x.push_str(&format!("/I{} {} 0 R", objects.len(), objects.len()));
                    s.push_str(&format!("q {pw} 0 0 {ph} {l} {y} cm /I{} Do Q\n", objects.len()));
                }
            }
        }
        let latin: Vec<u8> = s.chars().map(|c| if (c as u32) < 256 { c as u8 } else { b'?' }).collect();
        let mut o = format!("<</Length {}>>stream\n", latin.len()).into_bytes();
        o.extend(latin);
        o.extend_from_slice(b"\nendstream");
        objects.push(o);
        let c = objects.len();
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {} {}]{facts}/Contents {c} 0 R/Resources<</Font<</F1 3 0 R/F2<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding<</Differences[1/fi]>>>>>>/XObject<<{x}>>>>>>", size.0, size.1).into_bytes());
        kids.push_str(&format!("{} 0 R ", objects.len()));
    }
    objects[0] = b"<</Type/Catalog/Pages 2 0 R>>".to_vec();
    objects[1] = format!("<</Type/Pages/Kids[{kids}]/Count {}>>", pages.len()).into_bytes();
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut at = vec![];
    for (i, o) in objects.iter().enumerate() {
        at.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let x = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).into_bytes());
    for a in &at {
        out.extend(format!("{a:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer<</Size {}/Root 1 0 R/Info 4 0 R{more}>>\nstartxref\n{x}\n%%EOF", at.len() + 1).into_bytes());
    out
}

pub fn pdf(pages: &[Vec<Ink>]) -> Vec<u8> {
    pdf_of((595.0, 842.0), "/Title(The harbour report)/Author(Ann Example)/CreationDate(D:20240301100000Z)", "", pages)
}

pub const LETTER: &[&str] = &[
    "Lisbon harbour office, first of March",
    "",
    "Dear Mrs Example,",
    "",
    "Thank you for your letter about the blue tiles on the north wall. Our",
    "restorer has looked at them and says that most of them can be saved.",
    "The work begins in April and will cost 4,250 euros. Please send us",
    "the photographs you took before the storm, so that the missing",
    "pieces can be painted again after the old pattern.",
    "",
    "With kind regards,",
    "Tomas Harbourmaster",
];

/// Words as a picture, drawn by pdfium: a page as a scanner or a screenshot would give it.
pub fn page_picture(size: (f32, f32), ink: Vec<Ink>, most: u32) -> Option<RgbImage> {
    pdfium()?;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("a.pdf");
    std::fs::write(&f, pdf_of(size, "", "", &[ink])).unwrap();
    Some(crowler_files::look(&Media::PdfPage(f.to_string_lossy().into(), 1), dir.path(), most, &tools()).unwrap())
}

/// A page as a scanner gives it, with these lines on it.
pub fn scanned(all: &[&str]) -> Option<RgbImage> {
    page_picture((595.0, 842.0), lines(16.0, 90.0, all), 1600)
}

/// A PDF of scanned pages.
pub fn scans(pages: &[RgbImage]) -> Vec<u8> {
    pdf(&pages.iter().map(|p| vec![Ink::Photo(jpeg(p), p.width(), p.height(), [0.0, 0.0, 595.0, 842.0])]).collect::<Vec<_>>())
}

/// A DjVu of these pages, with the words of those that have any noted where they stand: all lines of a page alike.
pub fn djvu(pages: &[(RgbImage, &[&str])], title: &str) -> Vec<u8> {
    use djvu_rs::djvu_encode::PageEncoder;
    use djvu_rs::metadata::DjVuMetadata;
    use djvu_rs::text::{Rect, TextLayer, TextZone, TextZoneKind};
    let one = |(img, said): &(RgbImage, &[&str])| {
        let (w, h) = img.dimensions();
        let mut bits = djvu_rs::Bitmap::new(w, h);
        img.enumerate_pixels().filter(|p| p.2.0[0] < 128).for_each(|p| bits.set_black(p.0, p.1));
        let line = |(i, l): (usize, &&str)| TextZone { kind: TextZoneKind::Line, rect: Rect { x: w / 8, y: h / 10 + i as u32 * h / 40, width: (l.len() as u32 * w / 90).max(1), height: h / 60 }, text: l.to_string(), children: vec![] };
        let of = PageEncoder::from_bitmap(&bits).with_metadata(DjVuMetadata { title: Some(title.into()), author: Some("Ann Example".into()), ..Default::default() });
        let text = said.join("\n");
        let whole = TextZone { kind: TextZoneKind::Page, rect: Rect { x: 0, y: 0, width: w, height: h }, text: text.clone(), children: said.iter().enumerate().map(line).collect() };
        if said.is_empty() { of } else { of.with_text_layer(TextLayer { text, zones: vec![whole] }) }.encode().unwrap()
    };
    let all: Vec<Vec<u8>> = pages.iter().map(one).collect();
    // (one of several pages keeps no title that way)
    if let [one] = &all[..] { one.clone() } else { djvu_rs::djvm::merge(&all.iter().map(Vec::as_slice).collect::<Vec<_>>()).unwrap() }
}

// ---- pictures

/// A quick made-up number, the same each time.
pub fn noise(mut n: u64) -> u32 {
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    (n ^ (n >> 31)) as u32
}

/// Something like a photo: soft light, a few shapes, the noise of a camera.
pub fn photo(w: u32, h: u32) -> RgbImage {
    RgbImage::from_fn(w, h, |x, y| {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let sun = (1.0 - ((u - 0.7).powi(2) + (v - 0.3).powi(2)).sqrt() * 1.4).max(0.0);
        let hill = if v > 0.6 + 0.1 * (u * 9.0).sin() { 0.35 } else { 1.0 };
        let grain = (noise((y as u64) << 32 | x as u64) % 25) as f32 - 12.0;
        let c = |k: f32| ((60.0 + 150.0 * sun * k + 40.0 * v) * hill + grain + 12.0 * ((u * 80.0).sin() * (v * 60.0).cos())).clamp(0.0, 255.0) as u8;
        image::Rgb([c(1.0), c(0.8), c(0.55)])
    })
}

pub fn jpeg(i: &RgbImage) -> Vec<u8> {
    let mut v = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 90).encode_image(i).unwrap();
    v
}

/// Its size, once it is sure to be a WebP that opens.
pub fn size_of_webp(b: &[u8]) -> (u32, u32) {
    assert!(b.starts_with(b"RIFF") && &b[8..16] == b"WEBPVP8 ", "not a lossy WebP: {:?}", &b[..b.len().min(16)]);
    image::load_from_memory_with_format(b, image::ImageFormat::WebP).unwrap().into_rgb8().dimensions()
}

pub fn png(i: &RgbImage) -> Vec<u8> {
    let mut v = Cursor::new(vec![]);
    i.write_to(&mut v, image::ImageFormat::Png).unwrap();
    v.into_inner()
}

/// Puts what a camera writes into a JPEG: turned by `turn`, taken on 1 March 2024 at 10:00 in Lisbon.
pub fn with_exif(jpeg: &[u8], turn: u16) -> Vec<u8> {
    // a TIFF file, small end first: lists of (tag, type, count, value or where it is)
    let mut data: Vec<u8> = vec![];
    let (main, sub, gps) = (8usize, 8 + 2 + 5 * 12 + 4, 8 + 2 + 5 * 12 + 4 + 2 + 2 * 12 + 4);
    let at = gps + 2 + 4 * 12 + 4;
    let mut put = |b: &[u8]| {
        let p = at + data.len();
        data.extend_from_slice(b);
        p as u32
    };
    let (make, model) = (put(b"Example\0"), put(b"Example Cam 5\0"));
    let (day, zone) = (put(b"2024:03:01 10:00:00\0"), put(b"+00:00\0\0"));
    let deg = |a: u32, b: u32, c: u32| [a, 1, b, 1, c, 100].iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    let (lat, lon) = (put(&deg(38, 42, 4986)), put(&deg(9, 8, 2189)));
    let entry = |t: u16, k: u16, n: u32, v: [u8; 4]| [&t.to_le_bytes()[..], &k.to_le_bytes(), &n.to_le_bytes(), &v].concat();
    let list = |v: Vec<Vec<u8>>| [&(v.len() as u16).to_le_bytes()[..], &v.concat(), &[0; 4]].concat();
    let mut t = b"II*\0\x08\0\0\0".to_vec();
    assert_eq!(t.len(), main);
    t.extend(list(vec![entry(0x10F, 2, 8, make.to_le_bytes()), entry(0x110, 2, 14, model.to_le_bytes()), entry(0x112, 3, 1, (turn as u32).to_le_bytes()), entry(0x8769, 4, 1, (sub as u32).to_le_bytes()), entry(0x8825, 4, 1, (gps as u32).to_le_bytes())]));
    t.extend(list(vec![entry(0x9003, 2, 20, day.to_le_bytes()), entry(0x9011, 2, 7, zone.to_le_bytes())]));
    t.extend(list(vec![entry(1, 2, 2, *b"N\0\0\0"), entry(2, 5, 3, lat.to_le_bytes()), entry(3, 2, 2, *b"W\0\0\0"), entry(4, 5, 3, lon.to_le_bytes())]));
    t.extend(data);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend(((t.len() + 8) as u16).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(t);
    out.extend(&jpeg[2..]);
    out
}

// ---- compound files

pub fn compound(streams: &[(&str, &[u8])]) -> Vec<u8> {
    let mut c = cfb::CompoundFile::create(Cursor::new(vec![])).unwrap();
    for (n, b) in streams {
        if let Some((d, _)) = n.rsplit_once('/') {
            let _ = c.create_storage_all(d);
        }
        c.create_stream(n).unwrap().write_all(b).unwrap();
    }
    c.flush().unwrap();
    c.into_inner().into_inner()
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// A mail as Outlook saves it, with a text file attached.
pub fn msg() -> Vec<u8> {
    let mut props = vec![0u8; 32];
    props.extend(0x0039_0040u32.to_le_bytes());
    props.extend(0u32.to_le_bytes());
    // 1 March 2024, 10:00
    props.extend(((1_709_287_200u64 + 11_644_473_600) * 10_000_000).to_le_bytes());
    compound(&[
        ("__properties_version1.0", &props),
        ("__substg1.0_0037001F", &wide("The tiles arrived")),
        ("__substg1.0_0C1A001F", &wide("Ann Example")),
        ("__substg1.0_0E04001F", &wide("Bo Example; Cy Example")),
        ("__substg1.0_1000001F", &wide("Forty boxes, two of them broken. Καλημέρα.")),
        ("__attach_version1.0_#00000000/__substg1.0_3707001F", &wide("boxes.txt")),
        ("__attach_version1.0_#00000000/__substg1.0_37010102", b"box one: cobalt border"),
    ])
}

/// A workbook of Excel 97: one sheet, one text table.
pub fn xls(rows: &[&[&str]], locked: bool) -> Vec<u8> {
    let rec = |id: u16, b: &[u8]| [&id.to_le_bytes()[..], &(b.len() as u16).to_le_bytes(), b].concat();
    let bof = |kind: u16| rec(0x809, &[&0x600u16.to_le_bytes()[..], &kind.to_le_bytes(), &[0; 12]].concat());
    let mut globals = bof(5);
    if locked {
        globals.extend(rec(0x2F, &[1, 0, 1, 0, 1, 0].iter().chain(&[7u8; 48]).copied().collect::<Vec<u8>>()));
    }
    let name = b"Stock";
    let sheet_rec = |at: u32| rec(0x85, &[&at.to_le_bytes()[..], &[0, 0, name.len() as u8, 0], name].concat());
    let at = globals.len() + sheet_rec(0).len() + 4;
    globals.extend(sheet_rec(at as u32));
    globals.extend(rec(0x0A, &[]));
    let mut s = bof(0x10);
    for (y, row) in rows.iter().enumerate() {
        for (x, v) in row.iter().enumerate() {
            let pos = [(y as u16).to_le_bytes(), (x as u16).to_le_bytes(), [0, 0]].concat();
            match v.parse::<f64>() {
                Ok(n) => s.extend(rec(0x203, &[&pos[..], &n.to_le_bytes()].concat())),
                Err(_) => s.extend(rec(0x204, &[&pos[..], &(v.len() as u16).to_le_bytes(), &[0], v.as_bytes()].concat())),
            }
        }
    }
    s.extend(rec(0x0A, &[]));
    globals.extend(s);
    compound(&[("Workbook", &globals)])
}

/// Slides of PowerPoint 97.
pub fn ppt() -> Vec<u8> {
    let rec = |ver: u16, kind: u16, b: &[u8]| [&ver.to_le_bytes()[..], &kind.to_le_bytes(), &(b.len() as u32).to_le_bytes(), b].concat();
    let list = [rec(0, 1011, &[0; 20]), rec(0, 4008, b"The harbour wall"), rec(0, 4000, &wide("Plan für April")), rec(0, 1011, &[0; 20]), rec(0, 4008, b"What it costs\rFour thousand")].concat();
    compound(&[("PowerPoint Document", &rec(0xF, 1000, &rec(0xF, 4080, &list))), ("Current User", &[0; 20])])
}

// ---- sound and film

/// A second of nothing, with a tag.
pub fn mp3(title: &str, artist: &str, album: &str) -> Vec<u8> {
    let frame = |id: &[u8; 4], s: &str| {
        let mut b = vec![3];
        b.extend(s.as_bytes());
        [&id[..], &(b.len() as u32).to_be_bytes(), &[0, 0], &b].concat()
    };
    let body = [frame(b"TIT2", title), frame(b"TPE1", artist), frame(b"TALB", album)].concat();
    let n = body.len() as u32;
    let mut out = b"ID3\x04\0\0".to_vec();
    out.extend([(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
    // ID3v2.4 counts in sevens too, which is the same for short ones
    out.extend(body);
    for _ in 0..39 {
        out.extend([0xFF, 0xFB, 0x90, 0x00]);
        out.extend([0; 413]);
    }
    out
}

pub fn wav(seconds: u32) -> Vec<u8> {
    let n = 8000 * seconds * 2;
    let mut o = b"RIFF".to_vec();
    o.extend((36 + n).to_le_bytes());
    o.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    o.extend(8000u32.to_le_bytes());
    o.extend(16000u32.to_le_bytes());
    o.extend([2, 0, 16, 0]);
    o.extend(b"data");
    o.extend(n.to_le_bytes());
    o.extend(vec![0; n as usize]);
    o
}

/// A film of 90 seconds, taken with a phone held upright, without the film itself.
pub fn mp4() -> Vec<u8> {
    let b = |k: &[u8; 4], v: &[u8]| [&(v.len() as u32 + 8).to_be_bytes()[..], k, v].concat();
    let mut mvhd = vec![0; 100];
    mvhd[4..8].copy_from_slice(&(1_709_287_200u32 + 2_082_844_800).to_be_bytes());
    mvhd[12..16].copy_from_slice(&600u32.to_be_bytes());
    mvhd[16..20].copy_from_slice(&54_000u32.to_be_bytes());
    let mut tkhd = vec![0; 84];
    tkhd[44..48].copy_from_slice(&0x10000u32.to_be_bytes());
    tkhd[76..80].copy_from_slice(&(1920u32 << 16).to_be_bytes());
    tkhd[80..84].copy_from_slice(&(1080u32 << 16).to_be_bytes());
    [b(b"ftyp", b"isom\0\0\0\0isom"), b(b"mdat", &[0; 5000]), b(b"moov", &[b(b"mvhd", &mvhd), b(b"trak", &b(b"tkhd", &tkhd))].concat())].concat()
}

/// A WebM film of 12.5 seconds, 640 by 360.
pub fn webm() -> Vec<u8> {
    let e = |id: &[u8], v: &[u8]| [id, &(0x1000_0000u32 | v.len() as u32).to_be_bytes(), v].concat();
    let info = e(&[0x15, 0x49, 0xA9, 0x66], &[e(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()), e(&[0x44, 0x89], &12_500f64.to_be_bytes()), e(&[0x7B, 0xA9], b"Boats at dusk")].concat());
    let video = e(&[0xE0], &[e(&[0xB0], &640u16.to_be_bytes()), e(&[0xBA], &360u16.to_be_bytes())].concat());
    let tracks = e(&[0x16, 0x54, 0xAE, 0x6B], &e(&[0xAE], &video));
    [e(&[0x1A, 0x45, 0xDF, 0xA3], &e(&[0x42, 0x82], b"webm")), e(&[0x18, 0x53, 0x80, 0x67], &[info, tracks].concat())].concat()
}

/// A film in the oldest way of QuickTime, where each picture is a JPEG: every scene is shown for so many seconds, as
/// one picture a second.
pub fn film(scenes: &[(RgbImage, u32)]) -> Vec<u8> {
    let part = |kind: &str, b: &[&[u8]]| {
        let b = b.concat();
        [&(b.len() as u32 + 8).to_be_bytes()[..], kind.as_bytes(), &b].concat()
    };
    let n = |v: &[u32]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let (w, h) = scenes[0].0.dimensions();
    let level = n(&[0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000]);
    let head = part("ftyp", &[b"qt  ", &n(&[0]), b"qt  "]);
    let (mut data, mut sizes, mut places) = (vec![], vec![], vec![]);
    for (i, seconds) in scenes {
        let b = jpeg(i);
        // each second of a scene is the same picture in the file
        sizes.extend(vec![b.len() as u32; *seconds as usize]);
        places.extend(vec![(head.len() + 8 + data.len()) as u32; *seconds as usize]);
        data.extend(b);
    }
    let long = sizes.len() as u32;
    let how = part("jpeg", &[&[0; 6], &[0, 1], &n(&[0, 0, 0, 512]), &(w as u16).to_be_bytes(), &(h as u16).to_be_bytes(), &n(&[0x48_0000, 0x48_0000, 0]), &[0, 1], &[0; 32], &[0, 24, 255, 255]]);
    let table = part(
        "stbl",
        &[
            &part("stsd", &[&n(&[0, 1]), &how]),
            &part("stts", &[&n(&[0, 1, long, 600])]),
            &part("stsc", &[&n(&[0, 1, 1, 1, 1])]),
            &part("stsz", &[&n(&[0, 0, long]), &n(&sizes)]),
            &part("stco", &[&n(&[0, long]), &n(&places)]),
        ],
    );
    let there = part("dinf", &[&part("dref", &[&n(&[0, 1]), &part("url ", &[&n(&[1])])])]);
    let media = part(
        "mdia",
        &[
            &part("mdhd", &[&n(&[0, 0, 0, 600, long * 600, 0])]),
            &part("hdlr", &[&n(&[0]), b"mhlrvide", &[0; 13]]),
            &part("minf", &[&part("vmhd", &[&n(&[1, 0, 0])]), &there, &table]),
        ],
    );
    let track = part("trak", &[&part("tkhd", &[&n(&[15, 0, 0, 1, 0, long * 600, 0, 0, 0, 0]), &level, &n(&[w << 16, h << 16])]), &media]);
    let about = part("mvhd", &[&n(&[0, 0, 0, 600, long * 600, 0x10000, 0x100_0000, 0, 0]), &level, &[0; 24], &n(&[2])]);
    [head, part("mdat", &[&data]), part("moov", &[&about, &track])].concat()
}
