//! Reading in the helper process. This test is a program of its own, since the helper is this same program.

mod make;

use std::sync::Arc;
use std::time::Instant;

use crowler_core::Media;
use crowler_core::config::Indexing;
use crowler_files::{Limits, Tools, look, marks, read_bytes, read_file, serve_if_asked, shut_in, to_keep, webp};
#[cfg(target_os = "macos")]
use image::RgbImage;
use make::*;

/// What a hostile file would try, in a process that has given up its rights: says which of it still works.
fn tries(port: &str, folder: &str) {
    let own = std::path::Path::new(folder);
    let shut = shut_in();
    let works = [
        ("reads", std::fs::read(own.join("there.txt")).is_ok()),
        ("writes", std::fs::write(own.join("new.txt"), "x").is_ok()),
        ("changes", std::fs::OpenOptions::new().append(true).open(own.join("there.txt")).is_ok()),
        ("removes", std::fs::remove_file(own.join("there.txt")).is_ok()),
        ("calls", std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_ok()),
        ("listens", std::net::TcpListener::bind("127.0.0.1:0").is_ok()),
        ("starts", std::process::Command::new("/usr/bin/true").status().is_ok()),
        ("opens", std::process::Command::new("/usr/bin/open").arg(own).status().is_ok()),
    ];
    println!("{shut} {}", works.iter().filter(|w| w.1).map(|w| w.0).collect::<Vec<_>>().join(" "));
}

fn main() {
    serve_if_asked();
    let args: Vec<String> = std::env::args().collect();
    if let [_, what, port, folder] = &args[..]
        && what == "--tries"
    {
        return tries(port, folder);
    }
    if std::env::args().any(|a| a == "--list") {
        return;
    }
    let me = std::env::current_exe().unwrap().into_os_string();
    let helper = Some(vec![me.clone(), "--crowler-reads-files".into()]);
    let apart = Arc::new(Tools::new(pdfium(), helper.clone()));
    let ix = Indexing { read_pictures: false, ..Default::default() };
    let mut n = 0;
    let mut ok = |name: &str| {
        n += 1;
        println!("ok   {name}");
    };

    // the same as in this process
    let photo = jpeg(&photo(640, 480));
    let doc = docx("The blue wall", &para("inside"), &[("word/media/a.jpg", &photo)]);
    let mut all = vec![("a.docx", doc), ("m.msg", msg()), ("s.ppt", ppt()), ("b.epub", epub())];
    if pdfium().is_some() {
        all.push(("p.pdf", pdf(&[lines(12.0, 80.0, LETTER), vec![Ink::Photo(photo.clone(), 640, 480, [0.0, 0.0, 595.0, 842.0])]])));
    }
    let grey = |v: u8| image::GrayImage::from_pixel(300, 400, image::Luma([v]));
    all.push(("t.tif", tiff(&[grey(90), grey(160), grey(230)], true, |_| 2)));
    all.push(("d.djvu", djvu(&[(make::photo(300, 400), &LETTER[..4]), (make::photo(300, 400), &[])], "The blue wall")));
    for (name, b) in &all {
        let (x, y) = (read_bytes(b, name, "", &apart, &ix).unwrap(), read_bytes(b, name, "", &tools(), &ix).unwrap());
        assert_eq!((&x.kind, &x.title, &x.author, &x.people, x.created, &x.extra, &x.parts, &x.keep), (&y.kind, &y.title, &y.author, &y.people, y.created, &y.extra, &y.parts, &y.keep), "{name}");
        assert!(x.warning.is_none() && !x.parts.is_empty());
    }
    ok("documents read apart are the same");

    // the words in pictures: of pages, of parts of one, and of what is inside a document
    if reads() && let Some(page) = scanned(&LETTER[..6]) {
        let mut apart = Tools::new(pdfium(), helper.clone());
        apart.letters = tools().letters.clone();
        let scan = scans(&[page.clone(), page.clone(), page.clone()]);
        let beside = pdf(&[[lines(12.0, 60.0, &LETTER.repeat(2)[..20]), vec![Ink::Photo(jpeg(&page), page.width(), page.height(), [80.0, 400.0, 300.0, 400.0])]].concat()]);
        for (name, b) in [("s.pdf", scan), ("p.pdf", beside), ("s.png", png(&page)), ("s.docx", docx("T", &para("inside"), &[("word/media/a.png", &png(&page))]))] {
            let ix = Indexing { speed: "fast".into(), ..Default::default() };
            let (x, y) = (read_bytes(&b, name, "", &apart, &ix).unwrap(), read_bytes(&b, name, "", &tools(), &ix).unwrap());
            assert!((&x.kind, &x.title, &x.extra, &x.parts, &x.keep) == (&y.kind, &y.title, &y.extra, &y.parts, &y.keep) && make::text(&x).contains("looked at them"), "{name}: {} and {}", make::text(&x), make::text(&y));
        }
        ok("words in pictures read apart are the same");
    }

    let d = tempfile::tempdir().unwrap();
    if pdfium().is_some() {
        let f = d.path().join("a.pdf");
        std::fs::write(&f, pdf(&[lines(12.0, 80.0, LETTER)])).unwrap();
        let m = Media::PdfPage(f.to_string_lossy().into(), 1);
        assert_eq!(look(&m, d.path(), 700, &apart).unwrap(), look(&m, d.path(), 700, &tools()).unwrap());
        assert!(look(&Media::PdfPage(f.to_string_lossy().into(), 7), d.path(), 700, &apart).is_err());
        ok("a page drawn apart is the same");
        let w = ["wall".to_string(), "harbourm".into()];
        let v = marks(&m, d.path(), &w, &apart).unwrap();
        assert!(!v.is_empty() && v == marks(&m, d.path(), &w, &tools()).unwrap());
        assert!(marks(&Media::PdfPage(f.to_string_lossy().into(), 7), d.path(), &w, &apart).is_err());
        ok("words marked apart are the same");
        // side by side
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| (0..20).for_each(|_| assert!(!read_file(&f, &apart, &ix).unwrap().parts.is_empty())));
            }
        });
        ok("four at once");
    }

    // pictures, which on a Mac go the same way
    let kinds = [("a.jpg", photo.clone()), ("b.png", png(&make::photo(900, 600))), ("c.webp", webp(&make::photo(700, 500), 80.0))];
    for (name, b) in &kinds {
        let f = d.path().join(name);
        std::fs::write(&f, b).unwrap();
        let m = Media::File(f.to_string_lossy().into());
        assert_eq!(look(&m, d.path(), 360, &apart).unwrap(), look(&m, d.path(), 360, &tools()).unwrap(), "{name}");
        let (x, y) = (read_file(&f, &apart, &ix).unwrap(), read_file(&f, &tools(), &ix).unwrap());
        assert!(x.kind == y.kind && x.extra == y.extra && x.parts == y.parts && !x.parts.is_empty(), "{name}");
        assert_eq!(to_keep(b, &apart), to_keep(b, &tools()), "{name}");
    }
    std::fs::write(d.path().join("no.png"), "only a name").unwrap();
    assert!(look(&Media::File(d.path().join("no.png").to_string_lossy().into()), d.path(), 360, &apart).is_err());
    ok("pictures opened apart are the same");
    // a wall of them, all at the same moment
    let one = Media::File(d.path().join("a.jpg").to_string_lossy().into());
    std::thread::scope(|s| (0..40).for_each(|_| _ = s.spawn(|| assert!(look(&one, d.path(), 360, &apart).is_ok()))));
    ok("forty pictures at once");

    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn sandbox_check(pid: i32, what: *const std::ffi::c_char, kind: i32, ...) -> i32;
        }
        let helpers = || -> Vec<i32> {
            let o = std::process::Command::new("pgrep").args(["-P", &std::process::id().to_string(), "-f", "crowler-reads-files"]).output().unwrap();
            String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.parse().ok()).collect()
        };
        let running = helpers();
        assert!((1..=8).contains(&running.len()), "{} helpers", running.len());
        assert!(running.iter().all(|p| unsafe { sandbox_check(*p, std::ptr::null(), 0) } == 1));
        ok("every helper has given up its rights");

        // the system opens them with readers of its own, which could need what was given up
        for kind in ["heic", "tiff", "jp2", "psd", "gif", "bmp"] {
            let f = d.path().join(format!("s.{kind}"));
            assert!(std::process::Command::new("/usr/bin/sips").args(["-s", "format", kind]).arg(d.path().join("a.jpg")).arg("--out").arg(&f).output().unwrap().status.success());
            let m = Media::File(f.to_string_lossy().into());
            assert_eq!(look(&m, d.path(), 360, &apart).unwrap(), look(&m, d.path(), 360, &tools()).unwrap(), "{kind}");
        }
        ok("every kind of picture opens in one");

        // the system decodes films in yet another process, which has to be reached
        let scenes = film(&[(make::photo(640, 360), 6), (RgbImage::from_fn(640, 360, |x, y| image::Rgb(if (x / 40 + y / 40) % 2 == 0 { [200, 180, 40] } else { [30, 60, 120] })), 6)]);
        let f = d.path().join("a.mov");
        std::fs::write(&f, &scenes).unwrap();
        let (x, y) = (read_file(&f, &apart, &ix).unwrap(), read_file(&f, &tools(), &ix).unwrap());
        assert!(x.kind == y.kind && x.extra == y.extra && x.parts == y.parts && pictures(&x).len() == 2, "{:?}", x.parts);
        for m in pictures(&x) {
            assert_eq!(look(m, d.path(), 360, &apart).unwrap(), look(m, d.path(), 360, &tools()).unwrap());
        }
        ok("films are looked through in one");

        let (t, before) = (Tools::new(None, helper.clone()), helpers());
        read_file(&d.path().join("a.jpg"), &t, &Indexing { speed: "gentle".into(), ..ix.clone() }).unwrap();
        (0..3).for_each(|_| assert!(look(&one, d.path(), 360, &t).is_ok()));
        assert_eq!(helpers().iter().filter(|p| !before.contains(p)).count(), 2);
        ok("one that has stepped back for other programs shows no pictures");

        // a folder the system lets this process into, but not the helper
        let guarded = d.path().canonicalize().unwrap().join("guarded");
        std::fs::create_dir(&guarded).unwrap();
        let out: Vec<std::ffi::OsString> = ["/usr/bin/sandbox-exec", "-p", &format!("(version 1)(allow default)(deny file-read-data (subpath {guarded:?}))")].map(Into::into).into();
        let kept_out = Tools::new(pdfium(), helper.clone().map(|h| [out.clone(), h].concat()));
        for (name, b) in all.iter().chain(&kinds) {
            let f = guarded.join(name);
            std::fs::write(&f, b).unwrap();
            assert!(!std::process::Command::new(&out[0]).args(&out[1..]).arg("/bin/cat").arg(&f).output().unwrap().status.success());
            let (x, y) = (read_file(&f, &kept_out, &ix).unwrap(), read_file(&f, &tools(), &ix).unwrap());
            assert!(x.warning.is_none() && !x.parts.is_empty(), "{name}: {:?}", x.warning);
            assert_eq!((&x.kind, &x.title, &x.author, &x.people, x.created, &x.extra, &x.parts, &x.keep), (&y.kind, &y.title, &y.author, &y.people, y.created, &y.extra, &y.parts, &y.keep), "{name}");
            for p in &x.parts {
                if let crowler_core::Part::Picture { media: m @ (Media::File(_) | Media::PdfPage(..)), .. } = p {
                    assert_eq!(look(m, d.path(), 360, &kept_out).unwrap(), look(m, d.path(), 360, &tools()).unwrap(), "{name}");
                }
            }
        }
        if pdfium().is_some() {
            let (m, w) = (Media::PdfPage(guarded.join("p.pdf").to_string_lossy().into(), 1), ["wall".to_string()]);
            let v = marks(&m, d.path(), &w, &kept_out).unwrap();
            assert!(!v.is_empty() && v == marks(&m, d.path(), &w, &tools()).unwrap());
        }
        ok("one that may not open a file gets its contents");

        // a film can be too large for that
        let f = guarded.join("a.mov");
        std::fs::write(&f, &scenes).unwrap();
        assert!(pictures(&read_file(&f, &kept_out, &ix).unwrap()).is_empty());
        let but = format!("case $3 in open) exec \"$1\" \"$2\" open;; *) exec /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny file-read-data (subpath {guarded:?}))' \"$1\" \"$2\";; esac");
        let but_one = Tools::new(None, helper.clone().map(|h| [["/bin/sh", "-c", &but, "sh"].map(std::ffi::OsString::from).to_vec(), h].concat()));
        let r = read_file(&f, &but_one, &ix).unwrap();
        assert!(pictures(&r).len() == 2 && r.extra["length"] == "0:12", "{r:?}");
        assert!(look(pictures(&r)[1], d.path(), 360, &but_one).is_ok());
        ok("a film it may not open is opened by one that has kept its rights");

        std::fs::write(d.path().join("there.txt"), "here").unwrap();
        let door = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let o = std::process::Command::new(&me).args(["--tries", &door.local_addr().unwrap().port().to_string()]).arg(d.path()).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "true reads");
        assert!(d.path().join("there.txt").exists() && !d.path().join("new.txt").exists());
        ok("one that has can read, and nothing else");
    }

    // a program that ends, and one that never answers
    let program = |on_windows: &[&str], elsewhere: &[&str]| Some(if cfg!(windows) { on_windows } else { elsewhere }.iter().map(std::ffi::OsString::from).collect());
    let dead = Tools::new(None, program(&["cmd.exe", "/c", "exit", "1"], &["/usr/bin/false"]));
    let r = read_bytes(&all[0].1, "a.docx", "", &dead, &ix).unwrap();
    assert!(r.parts.is_empty() && r.kind.is_some() && r.warning.as_deref() == Some("It could not be read and may be damaged, so it is found by its name only."), "{:?}", r.warning);
    if cfg!(target_os = "macos") {
        let r = read_file(&d.path().join("a.jpg"), &dead, &ix).unwrap();
        assert!(r.parts.is_empty() && r.kind == Some(crowler_core::Kind::Image) && r.warning.is_some());
        assert!(look(&one, d.path(), 360, &dead).is_err() && to_keep(&kinds[0].1, &dead).is_none());
    }
    ok("a helper that dies costs the file, not the app");
    let slow = Tools::new(None, program(&["ping.exe", "-n", "60", "127.0.0.1"], &["/bin/sleep", "60"])).limited(Limits { seconds: 1, ..Default::default() });
    let t = Instant::now();
    let r = read_bytes(&all[0].1, "a.docx", "", &slow, &ix).unwrap();
    assert!(t.elapsed().as_secs() < 10 && r.warning.as_deref() == Some("It took too long to read, so it is found by its name only."), "{:?}", r.warning);
    ok("a helper that hangs is ended");
    if cfg!(unix) {
        // twelve empty bytes are a message, but not one of ours
        let odd = Tools::new(None, program(&[], &["/bin/sh", "-c", "head -c 12 /dev/zero; exec sleep 60"])).limited(Limits { seconds: 30, ..Default::default() });
        let t = Instant::now();
        let r = read_bytes(&all[0].1, "a.docx", "", &odd, &ix).unwrap();
        assert!(t.elapsed().as_secs() < 15 && r.parts.is_empty() && r.warning.is_some(), "{:?} after {:?}", r.warning, t.elapsed());
        ok("a helper that talks nonsense is ended");
    }

    // a workbook with one cell at each far end: its reader makes room for all between
    let far = {
        let rec = |id: u16, b: &[u8]| [&id.to_le_bytes()[..], &(b.len() as u16).to_le_bytes(), b].concat();
        let bof = |kind: u16| rec(0x809, &[&0x600u16.to_le_bytes()[..], &kind.to_le_bytes(), &[0; 12]].concat());
        let sheet = |at: u32| rec(0x85, &[&at.to_le_bytes()[..], &[0, 0, 1, 0], b"S"].concat());
        let mut g = bof(5);
        let at = g.len() + sheet(0).len() + 4;
        g.extend(sheet(at as u32));
        g.extend(rec(0x0A, &[]));
        g.extend(bof(0x10));
        for (y, x) in [(0u16, 0u16), (65535, 65535)] {
            g.extend(rec(0x203, &[&y.to_le_bytes()[..], &x.to_le_bytes(), &[0, 0], &1f64.to_le_bytes()].concat()));
        }
        g.extend(rec(0x0A, &[]));
        compound(&[("Workbook", &g)])
    };
    let small = Tools::new(None, helper).limited(Limits { seconds: 20, memory_mb: 400, ..Default::default() });
    let t = Instant::now();
    let r = read_bytes(&far, "far.xls", "", &small, &ix).unwrap();
    println!("     (a cell at each far end: {:?} in {:.1?})", r.warning, t.elapsed());
    assert!(t.elapsed().as_secs() < 26);
    // and the next file is read as if nothing had happened
    assert!(!read_bytes(&all[0].1, "a.docx", "", &small, &ix).unwrap().parts.is_empty());
    ok("a file that takes all the memory costs that file only");
    println!("{n} checks passed");
}
