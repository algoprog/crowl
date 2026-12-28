//! Each type of file, made up, read, and looked at; then the awkward ones.

mod make;

use crowler_core::config::Indexing;
use crowler_core::{Kind, Media, Part};
use crowler_files::{Limits, Tools, read_bytes};
use make::*;

const PASSWORD: &str = "It is protected with a password, so it is found by its name only.";
const DAY: i64 = 1_709_287_200_000;

#[test]
fn plain_text_and_code() {
    let r = read("Ένα γράμμα 🌊".as_bytes(), "γράμμα.txt");
    assert_eq!((r.kind, text(&r).as_str(), r.mime.as_str()), (Some(Kind::Document), "[] Ένα γράμμα 🌊\n", "text/plain"));
    let r = read(b"fn main() {}\n", "main.rs");
    assert_eq!((r.kind, r.extra["language"].as_str()), (Some(Kind::Code), Some("Rust")));
    let r = read(b"\x1b[31mERROR\x1b[0m disk full", "a.log");
    assert_eq!(text(&r), "[] ERROR disk full\n");
    let r = read(b"-----BEGIN RSA PRIVATE KEY-----\nabc\n", "server.key");
    assert!(r.parts.is_empty() && r.warning.is_none());
    let right_to_left = "שלום עולם — مرحبا بالعالم";
    assert_eq!(text(&read(right_to_left.as_bytes(), "שלום.txt")), format!("[] {right_to_left}\n"));
}

#[test]
fn a_long_log_keeps_both_ends() {
    let mut b = b"the very first line\n".to_vec();
    while b.len() < 9_000_000 {
        b.extend(b"nothing happened\n");
    }
    b.extend(b"the very last line\n");
    let t = text(&read(&b, "long.log"));
    assert!(t.contains("the very first line") && t.contains("the very last line") && t.len() < 6_100_000);
}

#[test]
fn markdown_and_notebooks() {
    let body = "words ".repeat(150);
    let r = read(format!("---\ntitle: \"Tile notes\"\nauthor: Ann\ndate: 2024-03-01\n---\n# Walls\n{body}\n```\n# not a heading\n```\n## Colours\nblue").as_bytes(), "n.md");
    assert_eq!((r.title.as_str(), r.author.as_str()), ("Tile notes", "Ann"));
    let t = text(&r);
    assert!(t.contains("[Walls] # Walls\n\nwords") && t.contains("[Colours] ## Colours\n\nblue") && t.contains("```\n# not a heading\n```"), "{t}");
    let r = read(br##"{"cells":[{"cell_type":"markdown","source":["# Tides\n","How high"]},{"cell_type":"code","source":"print(1)","outputs":[{"text":["42 cm\n"]},{"data":{"image/png":"AAAA"}}]}],"metadata":{"language_info":{"name":"python"}}}"##, "t.ipynb");
    assert_eq!((r.kind, r.title.as_str(), r.extra["language"].as_str()), (Some(Kind::Code), "Tides", Some("python")));
    assert_eq!(text(&r), "[Tides] # Tides\n\nHow high\n\n```python\nprint(1)\n```\n42 cm\n");
}

#[test]
fn web_pages_and_drawings() {
    let r = read(b"<html><head><title>Tide table</title></head><body><h1>Tides</h1><p>High at <b>six</b>.</p><script>x()</script></body></html>", "t.html");
    assert_eq!((r.kind, r.title.as_str(), text(&r).as_str()), (Some(Kind::Document), "Tide table", "[Tides] # Tides\n\nHigh at six.\n"));
    let r = read(br#"<svg viewBox="0 0 120 80"><title>Plan</title><style>x</style><g><text x="1">Kitchen</text></g></svg>"#, "p.svg");
    assert_eq!((r.kind, text(&r).as_str(), r.extra["width"].as_i64()), (Some(Kind::Image), "[] Plan\nKitchen\n", Some(120)));
}

#[test]
fn tables() {
    let r = read("Name;City;Paid\n\"Ann; the first\";Rome;12,50\nBo;\"Par\"\"is\";3\n".as_bytes(), "g.csv");
    assert_eq!(r.kind, Some(Kind::Sheet));
    assert_eq!(text(&r), "[] Name | City | Paid\nName: Ann; the first; City: Rome; Paid: 12,50\nName: Bo; City: Par\"is; Paid: 3\n");
    let rows = |v: &[&[&str]]| v.iter().map(|r| r.iter().map(|s| s.to_string()).collect()).collect::<Vec<Vec<String>>>();
    let b = xlsx(&[("Budget", rows(&[&["Household 2026"], &["Month", "Rent & heat", "Paid on"], &["March", "950.5", "date:45352"], &["April", "", "date:45383"]])), ("Notes", rows(&[&["1", "2"], &["3", "4"]]))]);
    let r = read(&b, "house.xlsx");
    assert_eq!((r.warning.as_deref(), r.title.as_str()), (None, "Household numbers"));
    assert_eq!(text(&r), "[Budget] Household 2026\nMonth | Rent & heat | Paid on\nMonth: March; Rent & heat: 950.5; Paid on: 2024-03-01\nMonth: April; Paid on: 2024-04-01\n[Notes] 1 | 2\n3 | 4\n");
    let r = read(&xls(&[&["Item", "Count"], &["Tiles", "40"], &["Grout", "2.5"]], false), "stock.xls");
    assert_eq!((r.kind, text(&r).as_str()), (Some(Kind::Sheet), "[Stock] Item | Count\nItem: Tiles; Count: 40\nItem: Grout; Count: 2.5\n"));
    let cell = |s: &str| format!("<table:table-cell><text:p>{s}</text:p></table:table-cell>");
    let c = format!(
        r#"<table:table table:name="Guests"><table:table-row>{}{}{}</table:table-row><table:table-row>{}<table:table-cell table:number-columns-repeated="1"/><table:table-cell office:date-value="2024-03-01"><text:p>01/03/24</text:p></table:table-cell></table:table-row><table:table-row table:number-rows-repeated="1048000"><table:table-cell table:number-columns-repeated="16384"/></table:table-row></table:table>"#,
        cell("Name"), cell("City"), cell("Arrives"), cell("Ann")
    );
    let r = read(&open_document("spreadsheet", &c, &[]), "guests.ods");
    assert_eq!((r.author.as_str(), text(&r).as_str()), ("Bo Example", "[Guests] Name | City | Arrives\nName: Ann; Arrives: 2024-03-01\n"));
}

#[test]
fn word() {
    let long = "plain words ".repeat(80);
    let body = [
        r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:t>The north wall</w:t></w:r></w:p>"#.to_string(),
        para(&long),
        r#"<w:p><w:pPr><w:pStyle w:val="berschrift1"/></w:pPr><w:r><w:t>Costs</w:t></w:r></w:p>"#.into(),
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Tiles</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>4&#x20AC; &amp; up</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#.into(),
        r#"<w:p><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:r><mc:AlternateContent><mc:Choice><w:t>box</w:t></mc:Choice><mc:Fallback><w:t>box</w:t></mc:Fallback></mc:AlternateContent></w:r></w:p>"#.into(),
    ]
    .concat();
    let photo = jpeg(&photo(640, 480));
    let icon = png(&image::RgbImage::new(32, 32));
    let r = read(&docx("Restoring the wall", &body, &[("word/media/a.jpg", &photo), ("word/media/b.png", &icon), ("word/media/c.jpg", &photo)]), "wall.docx");
    let t = text(&r);
    assert_eq!((r.title.as_str(), r.author.as_str(), r.created, r.warning.as_deref()), ("Restoring the wall", "Ann Example", Some(DAY), None));
    assert!(t.contains("[The north wall] # The north wall\n\nplain words") && t.contains("[Costs] # Costs\n\n| Tiles | 4€ & up |\n| --- | --- |\n\nbox") && t.contains("[footnotes] A note at the foot"), "{t}");
    assert!(!t.contains("gone") && t.matches("box").count() == 1);
    // the photo once, not the icon
    assert_eq!(r.keep.len(), 1);
    assert!(matches!(pictures(&r)[..], [Media::Kept(n)] if *n == r.keep[0].0 && n.ends_with(".webp")));
    assert_eq!(size_of_webp(&r.keep[0].1), (640, 480));
    assert!(r.keep[0].1.len() * 2 < photo.len());
    // no pictures when the person does not want them
    let ix = Indexing { pages_as_pictures: "none".into(), ..Default::default() };
    assert!(read_bytes(&docx("", &para("x"), &[("word/media/a.jpg", &photo)]), "a.docx", "", &tools(), &ix).unwrap().keep.is_empty());
}

#[test]
fn lists_charts_and_captions_in_word() {
    let item = |list: u8, deep: u8, s: &str| format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{deep}"/><w:numId w:val="{list}"/></w:numPr></w:pPr><w:r><w:t>{s}</w:t></w:r></w:p>"#);
    let cell = |more: &str, s: &str| format!("<w:tc><w:tcPr>{more}</w:tcPr>{}</w:tc>", para(s));
    let body = [
        r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>What we need</w:t></w:r></w:p>"#.to_string(),
        item(1, 0, "Tiles"),
        item(1, 1, "blue"),
        item(2, 0, "Clean"),
        item(2, 0, "Glue"),
        r#"<w:p><w:r><w:drawing><wp:docPr name="Picture 1" descr="A wall of blue tiles"/><a:blip r:embed="r0"/></w:drawing></w:r></w:p>"#.into(),
        para("Figure 1: The north wall"),
        format!("<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr></w:tbl>", cell(r#"<w:vMerge w:val="restart"/>"#, "North"), cell("", "40"), cell("<w:vMerge/>", ""), cell("", "50")),
        r#"<w:p><w:r><w:drawing><c:chart r:id="r1"/></w:drawing></w:r></w:p><w:p><w:r><w:drawing><dgm:relIds r:dm="r2" r:lo="r9"/></w:drawing></w:r></w:p>"#.into(),
    ]
    .concat();
    let points = |v: &[&str]| v.iter().enumerate().map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)).collect::<String>();
    let chart = format!("<c:chart><c:title><c:tx><a:t>Paid</a:t></c:tx></c:title><c:plotArea><c:ser><c:tx>{}</c:tx><c:cat>{}</c:cat><c:val>{}</c:val></c:ser></c:plotArea></c:chart>", points(&["2026"]), points(&["March", "April"]), points(&["0.30000000000000004", "12"]));
    let drawn = "<d:pt><a:p><a:t>Survey</a:t></a:p></d:pt><d:pt><a:p><a:t> </a:t></a:p></d:pt><d:pt><a:p><a:t>Repair</a:t></a:p></d:pt>";
    let numbers = r#"<w:abstractNum w:abstractNumId="7"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="8"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="8"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="7"/></w:num>"#;
    let r = read(&docx("", &body, &[("word/media/a.jpg", &jpeg(&photo(640, 480))), ("word/charts/c.xml", chart.as_bytes()), ("word/diagrams/d.xml", drawn.as_bytes()), ("word/numbering.xml", format!("<w:numbering>{numbers}</w:numbering>").as_bytes())]), "a.docx");
    let whole = "#### What we need\n\n- Tiles\n  - blue\n1. Clean\n2. Glue\n\nFigure 1: The north wall\n\n| North | 40 |\n| --- | --- |\n| North | 50 |\n\nPaid\n\n|  | 2026 |\n| --- | --- |\n| March | 0.3 |\n| April | 12 |\n\n- Survey\n- Repair";
    assert!(matches!(&r.parts[0], Part::Text { text, .. } if text == whole), "{}", text(&r));
    assert!(r.parts.iter().any(|p| matches!(p, Part::Picture { place, words, .. } if place == "What we need" && words == "Figure 1: The north wall\nA wall of blue tiles")), "{}", text(&r));
}

#[test]
fn slides() {
    let r = read(&pptx(&[("Harbour plan", "Three steps", "Say hello first"), ("Costs", "4,250 euros", "")], &png(&photo(640, 360))), "plan.pptx");
    assert_eq!((r.kind, r.title.as_str(), r.extra["slides"].as_i64()), (Some(Kind::Slides), "Harbour plan", Some(2)));
    let t = text(&r);
    assert!(t.contains("[slide 1] ## Harbour plan\n\nThree steps\n\nNotes: Say hello first") && t.contains("[slide 2] ## Costs\n\n4,250 euros") && !t.contains("77") && !t.contains("78"), "{t}");
    assert!(matches!(&r.parts[1], Part::Picture { place, words, .. } if place == "slide 1" && words.starts_with("Harbour plan Three steps")));
    let r = read(&open_document("presentation", r#"<draw:page draw:name="p1"><draw:frame><draw:text-box><text:p>Welcome <text:span>all</text:span></text:p></draw:text-box></draw:frame></draw:page><draw:page><text:p>Bye</text:p></draw:page>"#, &[]), "a.odp");
    assert_eq!(text(&r), "[slide 1] Welcome all\n[slide 2] Bye\n");
    let r = read(&ppt(), "old.ppt");
    assert_eq!((r.kind, text(&r).as_str()), (Some(Kind::Slides), "[slide 1] The harbour wall\nPlan für April\n[slide 2] What it costs\nFour thousand\n"));
}

#[test]
fn open_text_and_books() {
    let r = read(&open_document("text", r#"<text:h text:outline-level="1">Blue <text:span>tiles</text:span></text:h><text:p>One<text:s text:c="2"/>two<text:line-break/>three</text:p><text:tracked-changes><text:p>gone</text:p></text:tracked-changes>"#, &[]), "a.odt");
    assert_eq!((r.title.as_str(), r.author.as_str(), r.created, text(&r).as_str()), ("The open plan", "Bo Example", Some(DAY), "[Blue tiles] # Blue tiles\n\nOne  two\nthree\n"));
    let r = read(&epub(), "book.epub");
    assert_eq!((r.title.as_str(), r.author.as_str(), r.warning.as_deref()), ("The Lighthouse Year", "Mira Example", None));
    assert_eq!(text(&r), "[The storm] Waves broke over the gallery.\n[The calm] In the morning the sea was glass.\n<The calm> The lamp room at dawn\n");
}

#[test]
fn apples_documents_by_their_preview() {
    let b = zip(&[("Index/Document.iwa", b"\0"), ("preview.jpg", &jpeg(&photo(300, 400)))]);
    for (name, kind, place) in [("a.pages", Kind::Document, "page 1"), ("a.key", Kind::Slides, "slide 1"), ("a.numbers", Kind::Sheet, "page 1")] {
        let r = read(&b, name);
        assert_eq!((r.kind, r.keep.len()), (Some(kind), 1));
        size_of_webp(&r.keep[0].1);
        assert!(matches!(&r.parts[0], Part::Picture { place: p, page: true, .. } if p == place));
    }
}

#[test]
fn mails() {
    let eml = b"From: Ann Example <ann@example.org>\r\nTo: Bo <bo@example.org>, cy@example.org\r\nSubject: =?utf-8?B?zprOsc67zrfOvM6tz4HOsQ==?=\r\nDate: Fri, 1 Mar 2024 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>The tiles <b>came</b>.</p><table><tr><td>40</td><td>boxes</td></tr></table>\r\n--b\r\nContent-Type: text/csv; name=\"list.csv\"\r\nContent-Disposition: attachment; filename=\"list.csv\"\r\n\r\nBox,Colour\r\n1,cobalt\r\n--b--\r\n";
    let r = read(eml, "m.eml");
    assert_eq!((r.kind, r.title.as_str(), r.author.as_str(), r.created), (Some(Kind::Mail), "Καλημέρα", "Ann Example", Some(DAY)));
    assert_eq!(r.people, ["Ann Example", "Bo", "cy@example.org"]);
    let t = text(&r);
    assert!(t.contains("The tiles came.") && t.contains("40 boxes") && t.contains("Attached: list.csv") && t.contains("[list.csv] ") && t.contains("cobalt"), "{t}");
    let r = read(&msg(), "m.msg");
    assert_eq!((r.kind, r.title.as_str(), r.author.as_str(), r.created), (Some(Kind::Mail), "The tiles arrived", "Ann Example", Some(DAY)));
    assert!(text(&r).contains("two of them broken. Καλημέρα.") && text(&r).contains("[boxes.txt] box one: cobalt border"));
    let r = read(b"From ann@example.org Fri Mar  1 10:00:00 2024\nFrom: ann@example.org\nSubject: One\nDate: Fri, 1 Mar 2024 10:00:00 +0000\n\nfirst\n\nFrom bo@example.org Sat Mar  2 10:00:00 2024\nFrom: bo@example.org\nSubject: Two\n\nsecond\n", "old.mbox");
    let t = text(&r);
    assert!(r.extra["mails"] == 2 && t.contains("[One 2024-03-01]") && t.contains("[Two]") && t.contains("second"), "{t}");
}

#[test]
fn calendars_and_contacts() {
    let ev = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:Tiles\\, the\r\n  second visit\r\nDTSTART:20240301T100000Z\r\nDTEND:20240301T110000Z\r\nLOCATION:Harbour\r\nORGANIZER;CN=\"Ann: Example\":mailto:ann@example.org\r\nATTENDEE;CN=Bo:mailto:bo@example.org\r\nDESCRIPTION:Bring\\nphotos\r\nBEGIN:VALARM\r\nDESCRIPTION:gone\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let r = read(ev.as_bytes(), "e.ics");
    assert_eq!((r.kind, r.title.as_str(), r.created, r.author.as_str()), (Some(Kind::Event), "Tiles, the second visit", Some(DAY), "Ann: Example"));
    let t = text(&r);
    assert!(t.contains("Where: Harbour") && t.contains("With: Ann: Example, Bo") && t.contains("Bring\nphotos") && !t.contains("gone"), "{t}");
    let r = read(b"BEGIN:VCARD\nVERSION:2.1\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Example;Zo=C3=AB;;;\nTEL;CELL:+30 210 000\nitem1.EMAIL;TYPE=work:zoe@example.org\nORG:Harbour;Office\nPHOTO;ENCODING=b:AAAA\nEND:VCARD\n", "c.vcf");
    assert_eq!((r.kind, r.title.as_str()), (Some(Kind::Contact), "Zoë Example"));
    assert_eq!(text(&r), "[Zoë Example] Zoë Example\nPhone: +30 210 000\nEmail: zoe@example.org\nWorks at: Harbour, Office\n");
}

#[test]
fn subtitles_by_the_minute() {
    let r = read(b"1\n00:00:01,000 --> 00:00:03,000\nThe <i>sea</i> is\n\n2\n00:00:03,500 --> 00:00:05,000\ncalm.\n\n3\n01:02:03,000 --> 01:02:04,000\nLand!\n", "f.srt");
    assert_eq!(text(&r), "[0:01] The sea is\ncalm.\n[1:02:03] Land!\n");
    let r = read(b"WEBVTT\n\nNOTE x\n\n00:05.000 --> 00:06.000 align:start\n<v Anna>Hello &amp; welcome\n", "f.vtt");
    assert_eq!(text(&r), "[0:05] Anna: Hello & welcome\n");
}

#[test]
fn archives_by_the_names_inside() {
    let r = read(&zip(&[("tiles/plan.txt", b"x"), ("tiles/ναός.jpg", b"y"), ("__MACOSX/a", b"")]), "a.zip");
    assert_eq!((r.kind, text(&r).as_str()), (Some(Kind::File), "[] tiles/plan.txt\ntiles/ναός.jpg\n"));
    let mut t = tar::Builder::new(vec![]);
    let mut h = tar::Header::new_gnu();
    h.set_size(3);
    h.set_cksum();
    t.append_data(&mut h, "deep/letter.txt", &b"abc"[..]).unwrap();
    let t = t.into_inner().unwrap();
    assert_eq!(text(&read(&t, "a.tar")), "[] deep/letter.txt\n");
    let mut g = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    std::io::Write::write_all(&mut g, &t).unwrap();
    assert_eq!(text(&read(&g.finish().unwrap(), "a.tar.gz")), "[] deep/letter.txt\n");
}

#[test]
fn sound_and_film() {
    let r = read(&mp3("Tide song", "Mira Example", "Sea"), "a.mp3");
    assert_eq!((r.kind, r.title.as_str(), r.author.as_str(), r.extra["album"].as_str()), (Some(Kind::Audio), "Tide song", "Mira Example", Some("Sea")));
    assert!(text(&r).contains("Artist: Mira Example") && r.extra["seconds"].as_f64().unwrap() > 0.5, "{:?}", r.extra);
    assert_eq!(read(&wav(3), "a.wav").extra["length"], "0:03");
    let r = read(&mp4(), "v.mp4");
    assert_eq!((r.kind, r.created), (Some(Kind::Video), Some(DAY)));
    assert_eq!((r.extra["length"].as_str(), r.extra["width"].as_i64(), r.extra["height"].as_i64()), (Some("1:30"), Some(1080), Some(1920)));
    let r = read(&webm(), "v.webm");
    assert_eq!((r.title.as_str(), r.extra["seconds"].as_f64(), r.extra["width"].as_i64()), ("Boats at dusk", Some(12.5), Some(640)));
}

#[test]
fn locked_files_are_found_by_name() {
    let office = compound(&[("EncryptedPackage", b"xxxx"), ("EncryptionInfo", b"xx")]);
    let open = open_document("text", "", &[("META-INF/manifest.xml", b"<m><encryption-data/></m>")]);
    for (b, name) in [(&office, "a.docx"), (&office, "a.xlsx"), (&office, "a.pptx"), (&xls(&[&["a", "b"]], true), "a.xls"), (&open, "a.odt")] {
        let r = read(b, name);
        assert_eq!((r.warning.as_deref(), r.parts.len()), (Some(PASSWORD), 0), "{name}");
    }
    if pdfium().is_some() {
        let lock = format!("/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{0}>/U<{0}>>>/ID[<00112233445566778899aabbccddeeff><00112233445566778899aabbccddeeff>]", "ab".repeat(32));
        let r = read(&pdf_of((595.0, 842.0), "", &lock, &[lines(12.0, 80.0, LETTER)]), "a.pdf");
        assert_eq!((r.warning.as_deref(), r.parts.len()), (Some(PASSWORD), 0));
    }
}

#[test]
fn awkward_names_and_contents() {
    // nothing in it
    for n in ["a.txt", "a.pdf", "a.docx", "a.jpg", "a.mp3", "a.eml", "a.zip", "a.xls", "a", "🌊.md"] {
        let r = read(b"", n);
        assert!(r.parts.is_empty() && r.warning.is_none(), "{n}: {:?}", r.warning);
    }
    // a wrong extension
    let r = read(&docx("T", &para("inside"), &[]), "download");
    assert!(r.kind == Some(Kind::Document) && text(&r).contains("inside"));
    assert!(text(&read(&docx("T", &para("inside"), &[]), "letter.doc")).contains("inside"));
    assert!(text(&read(b"{\\rtf1 Hello}", "letter.doc")).contains("Hello"));
    assert!(text(&read(b"<html><table><tr><td>40</td></tr></table></html>", "export.xls")).contains("40"));
    assert!(text(&read(b"a\tb\n1\t2\n", "export.xls")).contains("a | b"));
    assert_eq!(read(&jpeg(&photo(200, 200)), "notes.txt").kind, Some(Kind::Image));
    // garbage by the name of something
    let noise: Vec<u8> = (0..5000).map(|i| noise(i) as u8).collect();
    for n in ["a.pdf", "a.docx", "a.xlsx", "a.jpg", "a.txt", "a.mp3", "a.eml", "a.epub", "a.zip", "a.doc", "a.mp4", "a.mkv", "a.ods", "a.key", "a.tif", "a.djvu"] {
        read(&noise, n);
    }
}

#[test]
fn bombs_and_traps() {
    // a gigabyte of nothing in a megabyte
    let big = vec![b' '; 300 << 20];
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for n in ["word/document.xml", "word/footnotes.xml", "xl/workbook.xml", "xl/worksheets/sheet1.xml", "content.xml"] {
        z.start_file(n, o).unwrap();
        std::io::Write::write_all(&mut z, &big).unwrap();
    }
    let bomb = z.finish().unwrap().into_inner();
    drop(big);
    assert!(bomb.len() < 3 << 20);
    let t = std::time::Instant::now();
    for n in ["a.docx", "a.xlsx", "a.odt", "a.ods", "a.zip"] {
        let r = read(&bomb, n);
        assert!(r.parts.iter().all(|p| matches!(p, Part::Text { text, .. } if text.len() < 7_000_000)), "{n}");
    }
    assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    // XML that asks for a file of this computer
    let x = r#"<!DOCTYPE d [<!ENTITY s SYSTEM "file:///etc/passwd">]><w:document xmlns:w="w"><w:p><w:r><w:t>a&s;b</w:t></w:r></w:p></w:document>"#;
    assert_eq!(text(&read(&zip(&[("word/document.xml", x.as_bytes())]), "x.docx")), "[] ab\n");
    // tags in tags without end
    let deep = format!("<w:document>{}", "<w:p>".repeat(1_000_000));
    read(&zip(&[("word/document.xml", deep.as_bytes())]), "x.docx");
}

#[test]
fn a_sheet_of_two_hundred_thousand_rows() {
    let mut rows = vec![vec!["Order".to_string(), "Customer".into(), "Total".into()]];
    rows.extend((0..200_000).map(|i| vec![i.to_string(), format!("Customer {}", i % 5000), format!("{}.5", i % 900)]));
    let b = xlsx(&[("Orders", rows), ("After", vec![vec!["the last sheet".into()]])]);
    let t = std::time::Instant::now();
    let r = read(&b, "orders.xlsx");
    let s = text(&r);
    println!("200,000 rows in {:.2?}, {} bytes of text", t.elapsed(), s.len());
    assert!(s.contains("Order: 0; Customer: Customer 0; Total: 0.5") && s.contains("the last sheet") && s.len() < 6_100_000);
    assert!(r.extra["rows"].as_u64().unwrap() >= 200_001);
}

/// Every kind of file, cut short and with bytes changed: nothing may fail in a way that is not a sentence.
#[test]
fn damaged_files_do_no_harm() {
    let photo = jpeg(&photo(200, 150));
    let mut all: Vec<(&str, Vec<u8>)> = vec![
        ("a.docx", docx("T", &para("inside"), &[("word/media/a.jpg", &photo)])),
        ("a.pptx", pptx(&[("a", "b", "c")], &photo)),
        ("a.xlsx", xlsx(&[("s", vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]])])),
        ("a.xls", xls(&[&["a", "b"], &["1", "2"]], false)),
        ("a.ppt", ppt()),
        ("a.msg", msg()),
        ("a.epub", epub()),
        ("a.odt", open_document("text", "<text:p>x</text:p>", &[])),
        ("a.mp3", mp3("a", "b", "c")),
        ("a.wav", wav(1)),
        ("a.mp4", mp4()),
        ("a.webm", webm()),
        ("a.jpg", with_exif(&photo, 6)),
        ("a.png", png(&image::RgbImage::new(100, 100))),
        ("a.tif", tiff(&[image::GrayImage::from_pixel(60, 80, image::Luma([90])), image::GrayImage::from_pixel(60, 80, image::Luma([200]))], true, |_| 2)),
        ("a.djvu", djvu(&[(make::photo(120, 160), &["a line of it", "and one more"]), (make::photo(120, 160), &[])], "T")),
    ];
    if pdfium().is_some() {
        all.push(("a.pdf", pdf(&[lines(12.0, 80.0, LETTER), vec![Ink::Photo(photo.clone(), 200, 150, [0.0, 0.0, 595.0, 842.0])]])));
    }
    let tools = Tools::new(pdfium(), None).limited(Limits { seconds: 10, ..Default::default() });
    let ix = Indexing { read_pictures: false, ..Default::default() };
    // for its first PDF pdfium looks at every font of the computer, and a busy one takes its time over that
    if let Some((name, b)) = all.iter().find(|f| f.0 == "a.pdf") {
        read_bytes(b, name, "", &tools, &ix).unwrap();
    }
    let mut n = 0;
    for (name, b) in &all {
        let mut cases: Vec<Vec<u8>> = (1..8).map(|k| b[..b.len() * k / 8].to_vec()).collect();
        for k in 0..24u64 {
            let mut c = b.clone();
            for j in 0..=k {
                let at = make::noise(k << 32 | j) as usize % c.len();
                c[at] = make::noise(j << 32 | k << 8) as u8;
            }
            cases.push(c);
        }
        for c in cases {
            let t = std::time::Instant::now();
            read_bytes(&c, name, "", &tools, &ix).unwrap();
            assert!(t.elapsed().as_secs() < 12, "{name}");
            n += 1;
        }
    }
    println!("{n} damaged files read");
}

#[test]
#[cfg(target_os = "macos")]
fn files_written_by_the_macs_own_tools() {
    use crowler_files::read_file;
    let d = tempfile::tempdir().unwrap();
    let html = d.path().join("letter.html");
    std::fs::write(&html, "<html><head><meta charset=utf-8><title>The harbour letter</title></head><body><h1>Harbour</h1><p>Größe, Καλημέρα and “quotes”.</p><table><tr><td>Tiles</td><td>40</td></tr></table></body></html>").unwrap();
    for to in ["doc", "docx", "rtf", "odt"] {
        let f = d.path().join(format!("letter.{to}"));
        let ok = std::process::Command::new("/usr/bin/textutil").args(["-convert", to, "-output"]).args([&f, &html]).status().unwrap();
        assert!(ok.success());
        let r = read_file(&f, &tools(), &Indexing::default()).unwrap();
        let t = text(&r);
        assert!(r.warning.is_none() && t.contains("Größe, Καλημέρα and “quotes”.") && t.contains("Tiles") && t.contains("40"), "{to}: {t} {:?}", r.warning);
        assert_eq!(r.kind, Some(Kind::Document));
    }
    // sound with tags, by the system's own encoder
    let (w, m) = (d.path().join("a.wav"), d.path().join("a.m4a"));
    std::fs::write(&w, wav(2)).unwrap();
    if std::process::Command::new("/usr/bin/afconvert").args(["-f", "m4af", "-d", "aac"]).args([&w, &m]).status().is_ok_and(|s| s.success()) {
        let r = read_file(&m, &tools(), &Indexing::default()).unwrap();
        assert_eq!((r.kind, r.extra["length"].as_str()), (Some(Kind::Audio), Some("0:02")));
    }
}
