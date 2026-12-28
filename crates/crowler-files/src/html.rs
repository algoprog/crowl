//! Web pages kept as files, the pages in mails and e-books, and the words in SVG drawings.

use crowler_page::Page;

use crate::Res;
use crate::office::{Xml, attr, walk};
use crate::read::{Ctx, Read, Src};
use crate::text::{Sections, decode};

/// Read as one page. What is longer is no page but a long list (all messages of a chat, all bookmarks): it is read in
/// pieces, which needs less memory.
const LONG: usize = 4 << 20;

/// Adds all there is to read in a mail or a chapter.
pub(crate) fn text(s: &str, out: &mut Sections) -> Page {
    let mut first = None;
    let mut left = s;
    while !left.is_empty() && !out.full() {
        // between two tags
        let end = if left.len() <= LONG { left.len() } else { left[..left.floor_char_boundary(LONG)].rfind("\n<").or_else(|| left[..left.floor_char_boundary(LONG)].rfind("><")).map_or(left.floor_char_boundary(LONG), |i| i + 1) };
        let p = crowler_page::whole(&left[..end], None);
        add(&p, out);
        first.get_or_insert(p);
        left = &left[end..];
    }
    first.unwrap_or_default()
}

/// The same for a file of an e-book, with where its pictures are in the book and what is said of them.
pub(crate) fn chapter(s: &str, file: &str, out: &mut Sections) -> Vec<(String, String)> {
    let p = crowler_page::whole(s, Some(file));
    add(&p, out);
    let to = |f: &crowler_page::From| if let crowler_page::From::Web(u) = f { Some(crowler_page::decoded(u.path().trim_start_matches('/'))) } else { None };
    p.pictures.iter().filter_map(|i| to(&i.from).map(|to| (to, i.words.clone()))).collect()
}

fn add(p: &Page, out: &mut Sections) {
    for (place, text) in &p.parts {
        out.add(place, text);
    }
}

/// The encoding a page names, unless the bytes say another.
fn load(b: &[u8]) -> String {
    if std::str::from_utf8(b).is_err() && encoding_rs::Encoding::for_bom(b).is_none() {
        let head = String::from_utf8_lossy(&b[..b.len().min(2048)]).to_lowercase();
        if let Some(i) = head.find("charset=") {
            let label: String = head[i + 8..].trim_start_matches(['"', '\'']).chars().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
            if let Some(e) = encoding_rs::Encoding::for_label(label.as_bytes()).filter(|e| *e != encoding_rs::UTF_8) {
                return e.decode(b).0.into_owned();
            }
        }
    }
    decode(b)
}

/// A page somebody saved: its main part, as of a website.
pub(crate) fn file(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = load(&src.all(64 << 20)?);
    let mut out = cx.text();
    let p = if s.len() <= LONG {
        let p = crowler_page::saved(&s, src.path());
        add(&p, &mut out);
        p
    } else {
        text(&s, &mut out)
    };
    r.title = p.title;
    r.author = p.author;
    r.created = p.made;
    r.note("about", p.about);
    r.note("lang", p.lang);
    r.parts = out.done();
    Ok(())
}

/// Drawings: the words in them. They are not looked at as pictures.
pub(crate) fn svg(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = decode(&src.all(16 << 20)?);
    let mut out = cx.text();
    let mut on = 0u32;
    let said = |t: &str| matches!(t, "text" | "title" | "desc");
    let whole = walk(&s, |x| {
        match x {
            Xml::Open("svg", e) => {
                let n: Vec<f64> = attr(e, "viewBox").unwrap_or_default().split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
                if let [_, _, w, h] = n[..] {
                    r.note("width", w.round() as i64);
                    r.note("height", h.round() as i64);
                }
            }
            Xml::Open(t, _) if said(t) => on += 1,
            Xml::Close(t) if said(t) => {
                on = on.saturating_sub(1);
                out.end_line();
            }
            Xml::Text(t) if on > 0 => out.push(t.trim()),
            _ => {}
        }
        !out.full()
    });
    r.parts = out.done();
    whole
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_mail_or_a_chapter_is_kept_whole() {
        let mut out = Sections::new(100_000, Instant::now() + Duration::from_secs(9));
        let p = text(r#"<html lang="pt"><head><title>Tiles &amp; walls</title><meta name="author" content="Ana Reis"><style>p{color:red}</style></head>
            <body><script>if (a<b) { document.write("<p>no</p>") }</script><div style="display:none">no</div><h1>Blue <em>tiles</em></h1><p>They came&nbsp;by   sea&hellip; <b>slow</b>ly.</p><ul><li>one<li>two</ul>
            <table width="600"><tr><td><p>Dear Bo,</p><p>it is late.</p></td></tr></table><table><tr><td>a</td><td>b</td></tr><tr><td>1</td><td>2</td></tr></table><footer>Ana</footer></body></html>"#, &mut out);
        assert_eq!((p.title.as_str(), p.author.as_str(), p.lang.as_str()), ("Tiles & walls", "Ana Reis", "pt"));
        assert_eq!(out.done(), [crowler_core::Part::at("# Blue tiles\n\nThey came by sea… slowly.\n\n- one\n- two\n\nDear Bo,\n\nit is late.\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\nAna", "Blue tiles")]);
    }

    #[test]
    fn a_page_without_end_is_read_in_pieces() {
        let s = format!("<body>{}</body>", (0..60_000).map(|i| format!("<div class=message>Message number {i}, which says a little more than nothing at all.</div>\n")).collect::<String>());
        let mut out = Sections::new(100 << 20, Instant::now() + Duration::from_secs(60));
        text(&s, &mut out);
        let t: String = out.done().into_iter().map(|p| match p { crowler_core::Part::Text { text, .. } => text, _ => String::new() }).collect();
        assert!(s.len() > LONG && (0..60_000).step_by(997).all(|i| t.contains(&format!("Message number {i}, "))), "{} letters", t.len());
        assert_eq!(load(b"<meta charset=iso-8859-7><p>\xca\xe1\xeb\xe7").split("<p>").nth(1).unwrap(), "Καλη");
    }
}
