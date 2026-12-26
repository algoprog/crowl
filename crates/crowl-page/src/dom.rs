//! Small helpers around the tree of a page.

use ego_tree::{NodeRef, iter::Edge};
use scraper::{Node, node::Element};

pub(crate) fn el<'a>(n: &NodeRef<'a, Node>) -> Option<&'a Element> {
    n.value().as_element()
}
pub(crate) fn name<'a>(n: &NodeRef<'a, Node>) -> &'a str {
    el(n).map_or("", |e| e.name())
}
pub(crate) fn letters(s: &str) -> u32 {
    // letters of Chinese, Japanese and Korean say as much as half a word each
    s.chars().filter(|c| !c.is_whitespace()).map(|c| if ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c) { 3 } else { 1 }).sum()
}
pub(crate) fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub(crate) fn cut(s: &str, most: usize) -> String {
    s.chars().take(most).collect()
}

/// Class and id as single words: "mainNav top-bar" is main, nav, top, bar.
pub(crate) fn words_of(e: &Element) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for name in [e.attr("class"), e.attr("id")].into_iter().flatten().flat_map(str::split_whitespace).take(40) {
        // what sets only the looks ("lg:sticky"), as some tools write it
        if name.contains([':', '[', '(']) {
            continue;
        }
        let from = out.len();
        let mut low = false;
        out.push(String::new());
        for c in name.chars().take(200) {
            if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && low) {
                out.push(String::new());
            }
            low = c.is_ascii_lowercase();
            if c.is_ascii_alphanumeric()
                && let Some(w) = out.last_mut()
            {
                w.push(c.to_ascii_lowercase());
            }
        }
        // names of what is not in it or stands beside it ("not-footer", "has-sidebar"), and of boxes of programs that build pages, where everything is a widget
        if out[from..].iter().any(|w| matches!(w.as_str(), "has" | "no" | "not" | "non" | "with" | "without" | "hide" | "elementor" | "cos")) {
            out.truncate(from);
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

pub(crate) const BLOCKS: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "center", "dd", "details", "dialog", "div", "dl", "dt", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main",
    "ol", "p", "pre", "section", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul", "caption", "legend", "option",
];

/// Out of sight until something is clicked.
pub(crate) fn hidden(e: &Element) -> bool {
    e.attr("hidden").is_some()
        || e.attr("style").is_some_and(|s| {
            let s: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
            s.contains("display:none") || s.contains("visibility:hidden")
        })
}

/// All text under an element, as it stands.
pub(crate) fn flat_all(n: NodeRef<Node>) -> String {
    let mut out = String::new();
    let mut off = 0usize;
    for e in n.traverse() {
        match e {
            Edge::Open(c) => match c.value() {
                Node::Text(t) if off == 0 => out.push_str(t),
                Node::Element(e) => {
                    off += matches!(e.name(), "script" | "style" | "noscript" | "svg" | "template") as usize;
                    if e.name() == "br" || BLOCKS.contains(&e.name()) {
                        out.push(' ');
                    }
                }
                _ => {}
            },
            Edge::Close(c) => {
                off -= matches!(name(&c), "script" | "style" | "noscript" | "svg" | "template") as usize;
                if BLOCKS.contains(&name(&c)) {
                    out.push(' ');
                }
            }
        }
    }
    out
}

/// A heading's words without the marks that link to it.
pub(crate) fn heading(n: NodeRef<Node>) -> String {
    let mut out = String::new();
    let mut off = 0usize;
    let mark = |e: &Element| matches!(e.name(), "script" | "style" | "svg" | "button" | "noscript") || e.attr("class").is_some_and(|c| ["editsection", "headerlink", "anchor-link", "hash-link"].iter().any(|k| c.contains(k)));
    for e in n.traverse() {
        match e {
            Edge::Open(c) => match c.value() {
                Node::Text(t) if off == 0 => out.push_str(t),
                Node::Element(e) => {
                    off += mark(e) as usize;
                    if e.name() == "br" {
                        out.push(' ');
                    }
                }
                _ => {}
            },
            Edge::Close(c) => off -= el(&c).is_some_and(mark) as usize,
        }
    }
    cut(squeeze(&out).trim_start_matches(['§', '#', '¶', ' ']).trim_end_matches(['¶', '#', '§', '🔗', ' ']), 200)
}
