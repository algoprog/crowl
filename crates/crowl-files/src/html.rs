//! Web pages (files, chapters of e-books, mails) as text, and the words in SVG drawings.

use html5gum::emitters::callback::{CallbackEmitter, CallbackEvent};
use html5gum::{Span, Tokenizer};

use crate::Res;
use crate::read::{Ctx, Read, Src};
use crate::text::{Sections, decode};

/// What a page says about itself.
#[derive(Default, Debug)]
pub(crate) struct Head {
    pub title: String,
    pub author: String,
    pub about: String,
    pub lang: String,
    /// The first heading in the text.
    pub first: String,
}

enum Ev<'a> {
    Open(&'a str),
    Attr(&'a str, &'a str),
    /// The start tag is complete.
    Opened,
    Close(&'a str),
    Text(&'a str),
}

fn walk(s: &str, mut f: impl FnMut(Ev) -> bool) {
    let mut key = String::new();
    let mut go = true;
    let mut e = CallbackEmitter::new(|e: CallbackEvent<'_>, _: Span<()>| -> Option<()> {
        let t = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        match e {
            _ if !go => {}
            CallbackEvent::OpenStartTag { name } => go = f(Ev::Open(&t(name))),
            CallbackEvent::AttributeName { name } => key = t(name),
            CallbackEvent::AttributeValue { value } => go = f(Ev::Attr(&key, &t(value))),
            CallbackEvent::CloseStartTag { .. } => go = f(Ev::Opened),
            CallbackEvent::EndTag { name } => go = f(Ev::Close(&t(name))),
            CallbackEvent::String { value } => go = f(Ev::Text(std::str::from_utf8(value).unwrap_or_default())),
            _ => {}
        }
        // anything returned ends the walk below
        (!go).then_some(())
    });
    // what is inside <script>, <style> and <title> is not tags
    e.naively_switch_states(true);
    let mut tokens = Tokenizer::new_with_emitter(s, e);
    tokens.set_state(html5gum::State::Data);
    if let Some(Ok(())) = tokens.next() {}
}

/// Tags whose text is not for reading.
fn silent(tag: &str) -> bool {
    matches!(tag, "script" | "style" | "noscript" | "template" | "iframe" | "object" | "svg" | "math" | "select" | "textarea" | "canvas")
}

fn block(tag: &str) -> bool {
    matches!(tag, "p" | "div" | "br" | "li" | "ul" | "ol" | "dl" | "dt" | "dd" | "tr" | "table" | "section" | "article" | "header" | "footer" | "nav" | "aside" | "main" | "blockquote" | "pre" | "hr" | "figure" | "figcaption" | "form" | "fieldset" | "address" | "details" | "summary" | "caption" | "option" | "body")
}

/// Adds the text of a page to `out`, with its headings as places.
pub(crate) fn text(s: &str, out: &mut Sections) -> Head {
    let mut h = Head::default();
    let mut skip: Option<(String, u32)> = None;
    let mut tag = String::new();
    let (mut meta, mut content) = (String::new(), String::new());
    let (mut in_title, mut heading): (bool, Option<String>) = (false, None);
    let (mut pre, mut space) = (0u32, true);
    walk(s, |e| {
        match e {
            Ev::Open(name) => {
                tag = name.into();
                meta.clear();
                content.clear();
            }
            Ev::Attr(k, v) => match (tag.as_str(), k) {
                ("meta", "name" | "property") => meta = v.to_lowercase(),
                ("meta", "content") => content = v.into(),
                ("html", "lang") => h.lang = v.into(),
                ("img", "alt") if skip.is_none() && v.trim().len() > 2 => {
                    out.push(" ");
                    out.push(v.trim());
                    out.push(" ");
                }
                _ => {}
            },
            Ev::Opened => {
                if let Some((t, n)) = &mut skip {
                    *n += (*t == tag) as u32;
                    return true;
                }
                match tag.as_str() {
                    "meta" => match meta.as_str() {
                        "author" | "article:author" | "dc.creator" if h.author.is_empty() => h.author = content.trim().into(),
                        "description" | "og:description" if h.about.is_empty() => h.about = content.trim().into(),
                        "og:title" if h.title.is_empty() => h.title = content.trim().into(),
                        _ => {}
                    },
                    "title" => in_title = h.title.is_empty(),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => heading = Some(String::new()),
                    "td" | "th" => out.push("  "),
                    t if silent(t) => skip = Some((tag.clone(), 1)),
                    t if block(t) => {
                        pre += (t == "pre") as u32;
                        match &mut heading {
                            Some(h) => h.push(' '),
                            None => out.end_line(),
                        }
                        space = true;
                    }
                    _ => {}
                }
            }
            Ev::Close(name) => {
                if let Some((t, n)) = &mut skip {
                    if t == name {
                        *n -= 1;
                        if *n == 0 {
                            skip = None;
                        }
                    }
                    return true;
                }
                match name {
                    "title" => in_title = false,
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        if let Some(t) = heading.take() {
                            let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
                            if h.first.is_empty() {
                                h.first = t.clone();
                            }
                            out.end_line();
                            out.heading(&t);
                            space = true;
                        }
                    }
                    t if block(t) => {
                        pre = pre.saturating_sub((t == "pre") as u32);
                        if heading.is_none() {
                            out.end_line();
                        }
                        space = true;
                    }
                    _ => {}
                }
            }
            Ev::Text(t) => {
                if skip.is_some() {
                    return true;
                }
                if in_title {
                    h.title.push_str(t.trim());
                    return true;
                }
                if let Some(x) = &mut heading {
                    x.push_str(t);
                    return true;
                }
                if pre > 0 {
                    out.push(t);
                    return !out.full();
                }
                // white space as a browser shows it
                let mut line = String::with_capacity(t.len());
                for c in t.chars() {
                    if c.is_whitespace() && c != '\u{a0}' {
                        if !space {
                            line.push(' ');
                        }
                        space = true;
                    } else if !matches!(c, '\u{200b}' | '\u{feff}' | '\u{ad}' | '\u{200c}' | '\u{34f}') {
                        line.push(c);
                        space = false;
                    }
                }
                out.push(&line);
            }
        }
        !out.full()
    });
    if let Some(t) = heading {
        out.heading(&t);
    }
    h
}

/// One line of a page as plain words.
pub(crate) fn to_line(s: &str) -> String {
    if !s.contains(['<', '&']) {
        return s.into();
    }
    let mut out = String::new();
    walk(s, |e| {
        if let Ev::Text(t) = e {
            out.push_str(t);
        }
        true
    });
    out.trim().into()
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

pub(crate) fn file(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = load(&src.all(64 << 20)?);
    let mut out = cx.text();
    let h = text(&s, &mut out);
    r.title = h.title;
    r.author = h.author;
    r.note("about", h.about);
    r.note("lang", h.lang);
    r.parts = out.done();
    Ok(())
}

/// Drawings: the words in them. They are not looked at as pictures.
pub(crate) fn svg(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let s = decode(&src.all(16 << 20)?);
    let mut out = cx.text();
    let (mut tag, mut on) = (String::new(), 0u32);
    walk(&s, |e| {
        match e {
            Ev::Open(t) => tag = t.into(),
            Ev::Opened => on += matches!(tag.as_str(), "text" | "title" | "desc") as u32,
            Ev::Close(t) => {
                if matches!(t, "text" | "title" | "desc") {
                    on = on.saturating_sub(1);
                    out.end_line();
                }
            }
            Ev::Text(t) if on > 0 => out.push(t.trim()),
            Ev::Attr("viewbox", v) if tag == "svg" => {
                let n: Vec<f64> = v.split([' ', ',']).filter_map(|x| x.parse().ok()).collect();
                if let [_, _, w, h] = n[..] {
                    r.note("width", w.round() as i64);
                    r.note("height", h.round() as i64);
                }
            }
            _ => {}
        }
        !out.full()
    });
    r.parts = out.done();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowl_core::Part;
    use std::time::{Duration, Instant};

    fn read(s: &str) -> (Head, Vec<Part>) {
        let mut out = Sections::new(100_000, Instant::now() + Duration::from_secs(9));
        let h = text(s, &mut out);
        (h, out.done())
    }

    #[test]
    fn a_page() {
        let (h, p) = read(r#"<!doctype html><html lang="pt"><head><title>Tiles &amp; walls</title><meta name="author" content="Ana Reis"><meta content="All about tiles" name="description"><style>p{color:red}</style></head>
            <body><script>if (a<b) { document.write("<p>no</p>") }</script><h1>Blue <em>tiles</em></h1><p>They came&nbsp;by   sea&hellip; <b>slow</b>ly.</p><ul><li>one<li>two</ul><noscript>no</noscript><table><tr><td>a</td><td>b</td></tr></table></body>"#);
        assert_eq!((h.title.as_str(), h.author.as_str(), h.about.as_str(), h.lang.as_str(), h.first.as_str()), ("Tiles & walls", "Ana Reis", "All about tiles", "pt", "Blue tiles"));
        let Part::Text { text, place } = &p[0] else { panic!() };
        assert_eq!(place, "Blue tiles");
        assert!(text.contains("They came\u{a0}by sea… slowly.\none\ntwo\n  a  b"), "{text:?}");
        assert!(!text.contains("no") && !text.contains("color"));
    }

    #[test]
    fn broken_pages_do_no_harm() {
        read(&"<div>".repeat(200_000));
        read(&format!("<p>{}", "&".repeat(100_000)));
        read("<svg><svg><p>in</svg>");
        assert_eq!(to_line("<i>Hello</i> &lt;you&gt;"), "Hello <you>");
        assert_eq!(load(b"<meta charset=iso-8859-7><p>\xca\xe1\xeb\xe7").split("<p>").nth(1).unwrap(), "Καλη");
    }
}
