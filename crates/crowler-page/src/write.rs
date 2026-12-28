//! Writes a part of a page as Markdown: its headings, paragraphs, lists, tables and code, without menus and buttons.

use std::collections::HashSet;

use crowler_core::md;
use ego_tree::{NodeId, NodeRef, iter::Edge};
use scraper::Node;

use crate::Shown;
use crate::dom::{BLOCKS, el, flat_all, heading, name, squeeze, words_of};
use crate::main_part::Reading;

/// How deep elements are followed one in another. Real pages stay under 60; the rest is a trap for programs.
const DEEP: usize = 200;
/// From this length on a line is written once in a page.
const LONG: usize = 60;

/// Lines that are buttons in disguise.
const SAYS_NOTHING: &[&str] = &[
    "expand description", "share", "tweet", "print", "save", "copy", "copied!", "copy link", "advertisement", "skip to content", "skip to main content", "read more", "loading", "loading...", "loading…", "follow", "subscribe", "sign in", "log in", "menu", "close",
    "edit", "[edit]", "back to top", "show more", "see more", "next", "previous", "prev", "anzeige", "teilen", "publicité", "publicidad", "related articles", "related posts", "related", "|", "·", "•", "-", "×",
];

pub(crate) struct Written {
    pub parts: Vec<(String, String)>,
    pub pictures: Vec<Shown>,
}

pub(crate) struct Writer<'r> {
    pub r: &'r Reading,
    /// Lists of links too.
    all: bool,
    /// Boxes of one kind that are the page's main part: what is in them is no menu, though a card may be links only.
    cards: Option<NodeId>,
    parts: Vec<(String, String)>,
    pub pictures: Vec<Shown>,
    /// Pictures written already.
    pub seen: HashSet<String>,
    lines: HashSet<String>,
    line: String,
    /// Put before the next line: a dash, a number.
    mark: String,
    /// Quotes we are in.
    quoted: usize,
    /// Headings we are under, with their levels.
    heads: Vec<(u8, String)>,
}

impl<'r> Writer<'r> {
    pub fn new(r: &'r Reading, all: bool, cards: Option<NodeId>) -> Self {
        Writer { r, all, cards, parts: vec![(String::new(), String::new())], pictures: vec![], seen: HashSet::new(), lines: HashSet::new(), line: String::new(), mark: String::new(), quoted: 0, heads: vec![] }
    }

    pub fn write(mut self, n: NodeRef<Node>) -> Written {
        self.block(n, 0);
        let parts = self.parts.into_iter().map(|(h, t)| (h, t.trim().to_string())).filter(|(_, t)| !t.is_empty()).collect();
        Written { parts, pictures: self.pictures }
    }

    pub fn put(&mut self, s: &str) {
        for w in s.split_inclusive(char::is_whitespace) {
            let t = w.trim_end();
            if t.contains(['\u{200b}', '\u{200c}', '\u{34f}', '\u{feff}', '\u{ad}']) {
                self.line.extend(t.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{34f}' | '\u{feff}' | '\u{ad}')));
            } else {
                self.line.push_str(t);
            }
            if t.len() < w.len() && !self.line.is_empty() && !self.line.ends_with(' ') {
                self.line.push(' ');
            }
        }
    }

    /// Ends a line; `gap` leaves an empty one after it.
    fn end(&mut self, gap: bool) {
        let line = std::mem::take(&mut self.line);
        let line = line.trim();
        if !line.is_empty() {
            let mark = std::mem::take(&mut self.mark);
            if self.r.everything || !SAYS_NOTHING.contains(&line.to_lowercase().as_str()) {
                self.push(&format!("{}{mark}{line}", "> ".repeat(self.quoted.min(3))));
            }
        }
        if gap {
            self.gap();
        }
    }

    fn gap(&mut self) {
        if let Some((_, t)) = self.parts.last_mut().filter(|(_, t)| !t.is_empty() && !t.ends_with("\n\n")) {
            t.push('\n');
        }
    }

    fn push(&mut self, line: &str) {
        // a long line written before: a page made for two sizes of screen, or pictures that go round
        if !self.r.everything && line.len() >= LONG && !line.contains('\n') && !self.lines.insert(line.trim_start_matches([' ', '-', '>']).to_string()) {
            return;
        }
        if let Some((_, t)) = self.parts.last_mut()
            && (self.r.everything || t.trim_end().rsplit('\n').next() != Some(line))
        {
            t.push_str(line);
            t.push('\n');
        }
    }

    /// The headings above, from the top.
    pub fn place(&self) -> String {
        let names: Vec<&str> = self.heads.iter().map(|(_, h)| h.as_str()).filter(|h| *h != self.r.title).collect();
        names[names.len().saturating_sub(3)..].join(" › ")
    }

    fn head(&mut self, level: u8, words: String) {
        self.end(true);
        self.heads.retain(|(l, _)| *l < level);
        self.heads.push((level, words.clone()));
        let place = self.place();
        match self.parts.last_mut() {
            Some((p, t)) if t.trim().is_empty() => *p = place,
            Some((_, t)) if t.len() < md::ENOUGH => {}
            _ => self.parts.push((place, String::new())),
        }
        if words != self.r.title {
            self.push(&md::heading(level, &words));
            self.gap();
        }
    }

    fn block(&mut self, n: NodeRef<Node>, deep: usize) {
        for c in n.children() {
            self.node(c, deep + 1);
        }
        self.end(true);
    }

    fn node(&mut self, n: NodeRef<Node>, deep: usize) {
        let e = match n.value() {
            Node::Text(t) => return self.put(t),
            Node::Element(e) => e,
            _ => return,
        };
        let tag = e.name();
        if deep > DEEP {
            return self.put(&flat_all(n));
        }
        match tag {
            "img" | "picture" => return self.picture(n),
            "noscript" => return self.lazy(n),
            "br" => return self.end(false),
            "math" => return self.put(e.attr("alttext").unwrap_or("")),
            _ => {}
        }
        if self.r.left_out(&n) {
            return;
        }
        let block = BLOCKS.contains(&tag);
        if self.cards == Some(n.id()) {
            self.cards = None;
            let all = std::mem::replace(&mut self.all, true);
            self.block(n, deep);
            self.all = all;
            return;
        }
        if block && !self.all && !matches!(tag, "p" | "td" | "tr" | "pre" | "tbody" | "li") && self.r.menu(&n) {
            return;
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let words = heading(n);
                n.descendants().filter(|d| name(d) == "img").for_each(|d| self.picture(d));
                if !words.is_empty() {
                    self.head(tag.as_bytes()[1] - b'0', words);
                }
            }
            "pre" => {
                self.end(true);
                let code = self.code(n);
                if !code.trim().is_empty() {
                    self.push(&md::code(&code, language(n)));
                }
                self.gap();
            }
            "table" if self.is_data(n) => {
                self.end(true);
                self.table(n);
                self.gap();
            }
            // few words side by side in a table that only places things
            "tr" if self.side_by_side(n) => {
                self.end(false);
                n.descendants().filter(|d| name(d) == "img").for_each(|d| self.picture(d));
                for c in n.children() {
                    let said = self.cell(c);
                    self.put(&said);
                    self.put(" ");
                }
                self.end(false);
            }
            "blockquote" => {
                self.end(true);
                self.quoted += 1;
                self.block(n, deep);
                self.quoted -= 1;
            }
            "li" => {
                self.end(false);
                let nth = n.parent().filter(|p| name(p) == "ol").map(|_| n.prev_siblings().filter(|s| name(s) == "li").count() + 1);
                // under the words of the item around it
                let inside: usize = n.ancestors().filter(|a| matches!(name(a), "ul" | "ol")).skip(1).take(4).map(|a| if name(&a) == "ol" { 3 } else { 2 }).sum();
                self.mark = format!("{}{}", " ".repeat(inside), nth.map_or("- ".into(), |i| format!("{i}. ")));
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                self.end(false);
                self.mark.clear();
            }
            _ if block => {
                let gap = matches!(tag, "p" | "ul" | "ol" | "dl" | "table" | "section" | "article") && !n.ancestors().any(|a| name(&a) == "li");
                self.end(gap);
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                self.end(gap);
            }
            _ => {
                // small marks set beside a word without a space between them
                let mark = matches!(tag, "span" | "a" | "label") && words_of(e).iter().any(|w| matches!(w.as_str(), "badge" | "tag" | "stab" | "label" | "pill" | "chip"));
                if mark {
                    self.put(" ");
                }
                for c in n.children() {
                    self.node(c, deep + 1);
                }
                if mark {
                    self.put(" ");
                }
            }
        }
    }

    /// Code as it is written, line by line, without line numbers.
    fn code(&self, n: NodeRef<Node>) -> String {
        let mut out = String::new();
        let mut off = 0usize;
        let skip = |c: &NodeRef<Node>| el(c).is_some_and(|e| matches!(e.name(), "button" | "script" | "style" | "svg") || words_of(e).iter().any(|w| matches!(w.as_str(), "gutter" | "lineno" | "linenos" | "linenumber" | "copy")));
        for e in n.traverse() {
            match e {
                Edge::Open(c) => match c.value() {
                    Node::Text(t) if off == 0 => out.push_str(t),
                    Node::Element(e) => {
                        off += skip(&c) as usize;
                        if off == 0 && (e.name() == "br" || (matches!(e.name(), "div" | "tr" | "li" | "p") && !out.is_empty() && !out.ends_with('\n'))) {
                            out.push('\n');
                        }
                    }
                    _ => {}
                },
                Edge::Close(c) => off -= skip(&c) as usize,
            }
        }
        out.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
    }

    /// A table of facts rather than one used to place things.
    fn is_data(&self, n: NodeRef<Node>) -> bool {
        if el(&n).and_then(|e| e.attr("role")).is_some_and(|r| r == "presentation" || r == "none") {
            return false;
        }
        let (mut rows, mut full, mut named) = (0, 0, false);
        for d in n.descendants().skip(1) {
            match name(&d) {
                "table" => return false,
                "tr" => {
                    rows += 1;
                    full += (d.children().filter(|c| matches!(name(c), "td" | "th") && self.r.raw(c).letters > 0).count() >= 2) as usize;
                }
                "th" => named = true,
                "td" if self.r.raw(&d).letters > 600 => return false,
                _ => {}
            }
        }
        // one that only places things has mostly empty cells
        full >= 1 && (named || full * 2 > rows) && (named || rows > 1)
    }

    fn side_by_side(&self, n: NodeRef<Node>) -> bool {
        let letters: Vec<u32> = n.children().filter(|c| matches!(name(c), "td" | "th")).map(|c| self.r.raw(&c).letters).filter(|l| *l > 0).collect();
        letters.len() > 1 && letters.iter().all(|l| *l <= 40) && !n.descendants().any(|d| matches!(name(&d), "pre" | "table" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4"))
    }

    fn table(&mut self, n: NodeRef<Node>) {
        let mut rows: Vec<Vec<String>> = vec![];
        // for each column, how many more rows the cell above reaches down, and what it says
        let mut down: Vec<(usize, String)> = vec![];
        let from_above = |row: &mut Vec<String>, down: &mut Vec<(usize, String)>| {
            while let Some((left, said)) = down.get_mut(row.len()).filter(|(left, _)| *left > 0) {
                *left -= 1;
                row.push(said.clone());
            }
        };
        for tr in n.descendants().filter(|d| matches!(name(d), "tr" | "caption")) {
            tr.descendants().filter(|d| name(d) == "img").for_each(|d| self.picture(d));
            if name(&tr) == "caption" {
                self.put(&flat_all(tr));
                self.end(true);
                continue;
            }
            let mut row = vec![];
            for c in tr.children().filter(|c| matches!(name(c), "td" | "th")) {
                from_above(&mut row, &mut down);
                let span = |k: &str| el(&c).and_then(|e| e.attr(k)).and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 60);
                let (said, high) = (self.cell(c), span("rowspan"));
                for i in 0..span("colspan") {
                    let said = if i == 0 { said.clone() } else { String::new() };
                    if high > 1 {
                        down.resize(down.len().max(row.len() + 1), (0, String::new()));
                        down[row.len()] = (high - 1, said.clone());
                    }
                    row.push(said);
                }
            }
            from_above(&mut row, &mut down);
            rows.push(row);
        }
        let t = md::table(&rows);
        if !t.is_empty() {
            self.push(t.trim_end());
        }
    }

    fn cell(&self, n: NodeRef<Node>) -> String {
        let mut out = String::new();
        let mut off = 0usize;
        for e in n.traverse() {
            match e {
                Edge::Open(c) => match c.value() {
                    Node::Text(t) if off == 0 => out.push_str(t),
                    Node::Element(e) => {
                        off += self.r.left_out(&c) as usize;
                        if e.name() == "br" || BLOCKS.contains(&e.name()) {
                            out.push(' ');
                        }
                    }
                    _ => {}
                },
                Edge::Close(c) => off -= (el(&c).is_some() && self.r.left_out(&c)) as usize,
            }
        }
        squeeze(&out)
    }
}

/// The language code is in, as the programs that colour it write it.
fn language<'a>(n: NodeRef<'a, Node>) -> &'a str {
    let of = |n: NodeRef<'a, Node>| {
        let e = el(&n)?;
        let named = |s: &str| e.attr("class")?.split_whitespace().find_map(|c| c.strip_prefix(s));
        // Sphinx, which most manuals of Python are made with, says it beside "notranslate"
        let sphinx = || named("highlight-").filter(|_| named("notranslate").is_some());
        e.attr("data-lang").or(e.attr("data-language")).or_else(|| named("language-")).or_else(|| named("lang-")).or_else(|| named("highlight-source-")).or_else(sphinx)
    };
    n.descendants().take(3).chain(n.ancestors().take(8)).find_map(of).filter(|l| !matches!(*l, "none" | "text" | "plaintext" | "default")).unwrap_or("")
}
