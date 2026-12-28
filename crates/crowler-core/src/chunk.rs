//! Long texts cut into passages: small enough to say one thing, large enough to be understood alone.
//!
//! - Text is cut between paragraphs, then lines, sentences and words, whichever is found first near the full size.
//! - Markdown (all documents become that) is cut before headings, and a heading stays with what is under it. A passage
//!   from further down says in its place which heading it is under. Tables, lists and code are kept whole where they
//!   fit; a table that goes on takes the names of its columns along.
//! - Source code is cut between definitions and keeps its indentation; a passage from inside a long one begins
//!   with the lines it stands in (`impl Index {`, `fn search(`).
//! - The rows of a sheet that go on in the next passage take its first row along.
//! - A sentence that runs over the end of a page is repeated on the next.
//! - A long document gets one more passage, an overview: how it begins and what its parts are called.
//!
//! Where a passage ends depends on the words around the cut, not on how much text came before, so an edit in
//! the middle of a long document changes the passages it touches and leaves the others as they were (and
//! what did not change is not embedded again).

use unicode_segmentation::UnicodeSegmentation;

use crate::md;
use crate::model::{Kind, Media, Part, hash64};
use crate::worth::NOTEBOOK;

/// A piece ready to keep.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub place: String,
    pub media: Option<Media>,
    pub page: bool,
}

/// The place of the passage that says what a long document is about.
pub const OVERVIEW: &str = "overview";
/// A document of this many passages gets one.
const LONG: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    /// The longest a passage may be, in characters.
    pub most: usize,
    /// How much of the passage before is repeated, so that nothing is lost at a cut.
    pub overlap: usize,
    /// The most passages kept of one item (a book of thousands of pages stops here).
    pub pieces: usize,
    /// Minds how the text is built (code, tables, an overview), and not only its length.
    pub built: bool,
}

impl Default for Sizes {
    fn default() -> Self {
        Sizes { most: 1400, overlap: 160, pieces: 4000, built: true }
    }
}

/// How the text of an item is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Plain,
    Markdown,
    Code,
}

impl Form {
    pub fn of(kind: Kind, mime: &str) -> Form {
        match kind {
            Kind::Code if mime != NOTEBOOK => Form::Code,
            // rows of "name: value"
            Kind::Sheet => Form::Plain,
            // "# " begins a remark in many of them
            _ if mime == "text/plain" => Form::Plain,
            _ => Form::Markdown,
        }
    }
}

pub fn pieces(parts: Vec<Part>, form: Form, sizes: Sizes) -> Vec<Piece> {
    let form = if sizes.built { form } else { Form::Plain };
    let mut out: Vec<Piece> = vec![];
    // the page before, whose last sentence may go on on the next, and the heading it was under
    let (mut before, mut under) = (String::new(), String::new());
    let mut heads: Vec<String> = vec![];
    for p in parts {
        if out.len() >= sizes.pieces {
            break;
        }
        match p {
            Part::Text { text, place } => {
                let page = place.starts_with("page ");
                if !page {
                    under.clear();
                }
                let these: Vec<(String, String)> = match form {
                    Form::Plain => passages(&text, sizes).into_iter().map(|t| (t, String::new())).collect(),
                    Form::Code => code(&text, sizes).into_iter().map(|t| (t, String::new())).collect(),
                    Form::Markdown => markdown(&text, sizes, &mut under, &mut heads),
                };
                for (i, (mut t, under)) in these.into_iter().enumerate() {
                    if i == 0 && sizes.built && page && runs_on(&before, &t) {
                        t = format!("{} {t}", tail(&before, sizes.overlap));
                    }
                    before.clone_from(&t);
                    let place = match () {
                        _ if under.is_empty() || place.ends_with(&under) => place.clone(),
                        _ if place.is_empty() => under,
                        _ => format!("{place} › {under}"),
                    };
                    out.push(Piece { text: t, place, media: None, page: false });
                }
            }
            Part::Picture { media, place, words, page } => out.push(Piece { text: tidy(&words), place, media: Some(media), page }),
        }
    }
    out.truncate(sizes.pieces);
    if sizes.built && form != Form::Code && out.iter().filter(|p| p.media.is_none()).count() >= LONG {
        out.push(Piece { text: overview(&out, &heads, sizes.most), place: OVERVIEW.into(), media: None, page: false });
    }
    out
}

/// A sentence that was cut by the end of a page: no stop before, a small letter after.
fn runs_on(before: &str, after: &str) -> bool {
    before.chars().next_back().is_some_and(|c| c.is_alphanumeric() || matches!(c, ',' | ';' | '-' | '–')) && after.chars().next().is_some_and(char::is_lowercase)
}

/// How a long document begins, and the names of its parts; where they have none, how some of them begin.
fn overview(all: &[Piece], heads: &[String], most: usize) -> String {
    fn start(s: &str, most: usize) -> &str {
        let s = &s[..s.floor_char_boundary(most)];
        // to the end of a sentence where there is one, else of a word
        let end = s.rfind(['.', '!', '?', '。']).map(|i| s.ceil_char_boundary(i + 1)).filter(|i| *i > most / 3).or_else(|| s.rfind(char::is_whitespace));
        s[..end.unwrap_or(s.len())].trim()
    }
    let texts: Vec<&Piece> = all.iter().filter(|p| p.media.is_none() && !p.text.is_empty()).collect();
    let first = texts.first().map_or("", |p| start(&p.text, most / 3));
    let mut names: Vec<&str> = vec![];
    // "page 12" names nothing
    let places = texts.iter().map(|p| p.place.as_str()).filter(|p| p.split_once(' ').map_or(p.chars().any(char::is_alphabetic), |(_, rest)| rest.chars().any(char::is_alphabetic)));
    for n in if heads.len() < 3 { places.collect::<Vec<_>>() } else { heads.iter().map(String::as_str).collect() } {
        if !names.contains(&n) && names.len() < 2000 {
            names.push(n);
        }
    }
    if names.len() < 3 {
        names = texts.iter().skip(1).map(|p| start(&p.text, 110)).collect();
    }
    // when there are too many, some from all over the document
    let room = most - first.len().min(most / 2);
    let size: usize = names.iter().map(|n| n.len() + 2).sum();
    let every = size.div_ceil(room).max(1);
    let names: Vec<&str> = names.into_iter().step_by(every).collect();
    format!("{first}\n{}", names.join("; "))
}

/// White space made plain: no runs of spaces, at most one empty line, no control characters.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut lines, mut space) = (0, false);
    for c in s.chars() {
        match c {
            '\n' | '\u{2028}' | '\u{2029}' | '\u{c}' => {
                lines += 1;
                space = false;
            }
            '\u{ad}' | '\u{200b}' | '\u{feff}' | '\u{fffd}' | '\u{0}' => {}
            c if c.is_whitespace() || c.is_control() => space = true,
            c => {
                if lines > 0 {
                    if !out.is_empty() {
                        out.push_str(if lines > 1 { "\n\n" } else { "\n" });
                    }
                } else if space && !out.is_empty() {
                    out.push(' ');
                }
                (lines, space) = (0, false);
                out.push(c);
            }
        }
    }
    out
}

/// The passages of one text.
pub fn passages(text: &str, sizes: Sizes) -> Vec<String> {
    let text = tidy(text);
    let most = sizes.most.max(200);
    if text.is_empty() {
        return vec![];
    }
    if text.len() <= most {
        return vec![text];
    }
    let bits = bits(&text, most);
    let least = most * 2 / 5;
    let mut out = vec![];
    let (mut from, mut len) = (0usize, 0usize);
    for (i, b) in bits.iter().enumerate() {
        len += b.len();
        let next = bits.get(i + 1).map_or(0, |n| n.len());
        // close here when the next bit would not fit, or when the words at the cut say so
        let here = len >= least && b.trim_end().len() > 12 && hash64(&[b.trim()]).is_multiple_of(4);
        if i + 1 == bits.len() || len + next > most || here {
            let mut t = String::new();
            if let Some(names) = table(&bits, from).filter(|_| sizes.built) {
                t.push_str(names);
            } else if from > 0 && sizes.overlap > 0 {
                t.push_str(tail(bits[from - 1], sizes.overlap));
            }
            bits[from..=i].iter().for_each(|b| t.push_str(b));
            let t = t.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
            (from, len) = (i + 1, 0);
        }
        if out.len() >= sizes.pieces {
            break;
        }
    }
    // a few words left over at the end belong to the passage before
    if out.len() > 1 && out[out.len() - 1].len() < 80 {
        let last = out.pop().unwrap_or_default();
        if let Some(p) = out.last_mut() {
            let new = &last[last.char_indices().find(|(i, _)| p.ends_with(last[..*i].trim_end()) && *i > 0).map_or(0, |(i, _)| i)..];
            p.push('\n');
            p.push_str(new.trim());
        }
    }
    out
}

/// What a piece of Markdown is.
#[derive(Clone, Copy, PartialEq)]
enum Is {
    Heading,
    Row,
    Code,
    Item,
    Text,
}

/// A piece of Markdown that is not cut.
struct Bit<'a> {
    text: &'a str,
    is: Is,
    /// The length of the block it begins (a paragraph, a table, code); 0 for one that goes on.
    whole: usize,
    /// In a block that is longer than a passage.
    long: bool,
    /// What is said again where the block goes on in another passage: the names of the columns, the fence of the code.
    head: &'a str,
}

/// The passages of a text that is Markdown, each with the heading it is under when it does not begin with one. `under`
/// is that at the end of the text before, and all headings go to `heads`.
fn markdown(text: &str, sizes: Sizes, under: &mut String, heads: &mut Vec<String>) -> Vec<(String, String)> {
    let text = tidy_markdown(text);
    let most = sizes.most.max(200);
    let bits = bits_of_markdown(&text, most);
    let least = most * 2 / 5;
    let mut left: usize = bits.iter().map(|b| b.text.len()).sum();
    let mut out = vec![];
    let (mut from, mut at, mut len) = (0, 0, 0);
    while at < bits.len() && out.len() < sizes.pieces {
        let b = &bits[at];
        len += b.text.len();
        left -= b.text.len();
        at += 1;
        if let Some(next) = bits.get(at) {
            let wide = len >= least;
            let close = match () {
                // a few words left over stay with the passage they follow
                _ if left < 80 => false,
                _ if len + next.text.len() > most => true,
                _ if !wide => false,
                _ if next.is == Is::Heading => true,
                // a table or a piece of code is better kept whole, in the next one
                _ if next.whole <= most && len + next.whole > most => true,
                // the words at the cut say so
                _ => (next.whole > 0 || next.long) && b.text.trim_end().len() > 12 && hash64(&[b.text.trim()]).is_multiple_of(4),
            };
            if !close {
                continue;
            }
            // a heading belongs to what comes after it
            while at - from > 1 && bits[at - 1].is == Is::Heading {
                at -= 1;
                left += bits[at].text.len();
            }
        }
        let these = &bits[from..at];
        let mut t = String::with_capacity(len + sizes.overlap);
        if these[0].whole == 0 && !these[0].head.is_empty() {
            t.push_str(these[0].head);
        } else if from > 0 && these[0].is == Is::Text && bits[from - 1].is == Is::Text && sizes.overlap > 0 {
            t.push_str(tail(bits[from - 1].text, sizes.overlap));
        }
        let above = if these[0].is == Is::Heading { String::new() } else { under.clone() };
        for b in these {
            t.push_str(b.text);
            if b.is == Is::Heading
                && let Some((_, words)) = md::heading_of(b.text.trim_end())
            {
                *under = shortened(words, 90);
                if heads.last() != Some(under) {
                    heads.push(under.clone());
                }
            }
        }
        // code that goes on in the next passage ends here for this one
        if these[these.len() - 1].is == Is::Code && bits.get(at).is_some_and(|n| n.is == Is::Code && n.whole == 0) {
            t.push_str(md::fence(these[these.len() - 1].head).unwrap_or("```"));
        }
        let t = t.trim_matches('\n').trim_end();
        if t.chars().any(char::is_alphanumeric) {
            out.push((t.to_string(), above));
        }
        (from, len) = (at, 0);
    }
    out
}

/// Whole words, up to a length.
fn shortened(s: &str, most: usize) -> String {
    if s.len() <= most {
        return s.into();
    }
    let s = &s[..s.floor_char_boundary(most)];
    s.rfind(char::is_whitespace).map_or(s, |i| &s[..i]).trim_end().into()
}

/// Markdown taken apart: headings, rows, items, and paragraphs or pieces of them.
fn bits_of_markdown(text: &str, most: usize) -> Vec<Bit<'_>> {
    let mut out: Vec<Bit> = vec![];
    // to the end of a line, and over the empty one after it
    let line = |at: usize| text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    let over = |at: usize| if text[at..].starts_with('\n') { at + 1 } else { at };
    let kind = |l: &str| match () {
        _ if md::heading_of(l.trim_end()).is_some() => Is::Heading,
        _ if md::fence(l).is_some() => Is::Code,
        _ if md::is_row(l) => Is::Row,
        _ if md::item(l).is_some() => Is::Item,
        _ => Is::Text,
    };
    let mut at = 0;
    while at < text.len() {
        let first = line(at);
        let is = kind(&text[at..first]);
        let mut end = first;
        match is {
            Is::Heading => {}
            Is::Code => {
                let fence = md::fence(&text[at..first]).unwrap_or("```");
                while end < text.len() {
                    let l = &text[end..line(end)];
                    end = line(end);
                    if l.trim_start().starts_with(fence) && md::fence(l).is_some() {
                        break;
                    }
                }
            }
            _ => {
                while end < text.len() && !text[end..].starts_with('\n') {
                    let next = kind(&text[end..line(end)]);
                    if next != is && next != Is::Text || is == Is::Item && next == Is::Item || is == Is::Row && next == Is::Text {
                        break;
                    }
                    end = line(end);
                }
            }
        }
        end = over(end);
        let block = &text[at..end];
        let (whole, long) = (block.len(), block.len() > most);
        let start = out.len();
        let mut add = |text, head| out.push(Bit { text, is, whole: 0, long, head });
        match is {
            Is::Row => {
                // the names of the columns stay with the first row under them
                let rule = line(first).min(end);
                let head = if md::is_rule(&text[first.min(rule)..rule]) { &text[at..rule] } else { "" };
                let mut i = at;
                while i < end {
                    let to = line(if i == at && !head.is_empty() { rule } else { i });
                    let to = over(to).min(end);
                    let mut some = vec![];
                    cut(&text[i..to], most, 1, &mut some);
                    some.into_iter().for_each(|t| add(t, if head.len() < 600 { head } else { "" }));
                    i = to;
                }
            }
            Is::Code if whole > most * 3 / 4 => {
                let head = &text[at..first];
                let (mut some, mut i) = (vec![], at);
                while i < end {
                    let to = over(line(i)).min(end);
                    cut(&text[i..to], most, 2, &mut some);
                    i = to;
                }
                some.into_iter().for_each(|t| add(t, head));
            }
            Is::Heading | Is::Code => add(block, ""),
            Is::Item | Is::Text => {
                let mut some = vec![];
                cut(block, most, 1, &mut some);
                some.into_iter().for_each(|t| add(t, ""));
            }
        }
        if let Some(b) = out.get_mut(start) {
            b.whole = whole;
        }
        at = end.max(at + 1);
    }
    out
}

/// White space made plain as in [`tidy`], but for what it says in Markdown: how deep one of a list is, and code.
fn tidy_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 1);
    let mut fence: Option<String> = None;
    let mut empty = false;
    for l in s.split(['\n', '\u{2028}', '\u{2029}', '\u{c}']) {
        if l.trim().is_empty() {
            empty = !out.is_empty();
            continue;
        }
        if std::mem::take(&mut empty) {
            out.push('\n');
        }
        if let Some(f) = &fence {
            let l = l.trim_end();
            out.extend(l.chars().filter(|c| !c.is_control() || *c == '\t'));
            if l.trim_start().starts_with(f.as_str()) && md::fence(l).is_some() {
                fence = None;
            }
        } else {
            if md::item(l).is_some() {
                out.push_str(&" ".repeat((l.len() - l.trim_start().len()).min(12)));
            }
            out.push_str(&tidy(l));
            fence = md::fence(l).map(String::from);
        }
        out.push('\n');
    }
    out
}

/// The first row of the table that goes on at this bit.
fn table<'a>(bits: &[&'a str], at: usize) -> Option<&'a str> {
    let row = |b: &str| b.trim_start().starts_with('|') || b.matches(" | ").count() > 1 || b.trim_end().matches('\t').count() > 1;
    if at == 0 || !row(bits.get(at)?) || !row(bits[at - 1]) {
        return None;
    }
    let first = bits[..at].iter().rposition(|b| !row(b) || b.ends_with("\n\n")).map_or(0, |i| i + 1);
    bits.get(first).copied().filter(|b| first < at && b.len() < 400 && b.ends_with('\n'))
}

/// The passages of a source file, with its indentation.
pub fn code(text: &str, sizes: Sizes) -> Vec<String> {
    let most = sizes.most.max(200);
    // lines without trailing space, never two empty ones in a row; lines nobody wrote by hand are cut
    let mut lines: Vec<&str> = vec![];
    for l in text.lines() {
        let mut l = l.trim_end();
        if l.is_empty() && lines.last().is_none_or(|b| b.is_empty()) {
            continue;
        }
        while l.len() > most / 2 {
            let at = l.floor_char_boundary(most / 2);
            lines.push(&l[..at]);
            l = &l[at..];
        }
        lines.push(l);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let deep = |l: &str| l.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
    // how good it is to begin a passage with this line: 3 a definition of its own, 2 after an empty line, 1 any
    let good = |i: usize| -> u8 {
        let l = lines[i];
        if l.is_empty() || l.trim_start().starts_with(['}', ')', ']']) || l.trim_start().starts_with("end") {
            0
        } else if lines[i - 1].is_empty() {
            if deep(l) == 0 { 3 } else { 2 }
        } else {
            1
        }
    };
    let mut out = vec![];
    let mut from = 0;
    while from < lines.len() && out.len() < sizes.pieces {
        let (mut to, mut len) = (from, 0);
        // the best place to end so far, and how good it is
        let mut best: Option<(usize, u8)> = None;
        while to < lines.len() && (to == from || len + lines[to].len() < most) {
            if to > from && len >= most * 2 / 5 {
                let g = good(to);
                if best.is_none_or(|b| g >= b.1) {
                    best = Some((to, g));
                }
                // between definitions the words there decide, so that an edit elsewhere does not move the cut
                if g == 3 && (hash64(&[lines[to]]).is_multiple_of(2) || len > most * 3 / 4) {
                    break;
                }
            }
            len += lines[to].len() + 1;
            to += 1;
        }
        let end = if to == lines.len() { to } else { best.filter(|b| b.1 > 0).map_or(to, |b| b.0) };
        // a few lines left over stay with the passage they follow
        let end = if lines[end..].iter().map(|l| l.len() + 1).sum::<usize>() < 80 { lines.len() } else { end };
        let mut t = String::new();
        for l in around(&lines, from, deep) {
            t.push_str(&l[..l.floor_char_boundary(120)]);
            t.push('\n');
        }
        t.push_str(&lines[from..end].join("\n"));
        let t = t.trim_matches('\n');
        if t.chars().any(char::is_alphanumeric) {
            out.push(t.to_string());
        }
        from = end;
    }
    out
}

/// The lines this one stands in: what opened each level of indentation around it, the outermost first.
fn around<'a>(lines: &[&'a str], at: usize, deep: impl Fn(&str) -> usize) -> Vec<&'a str> {
    let mut out = vec![];
    let mut level = deep(lines[at]);
    for l in lines[..at].iter().rev() {
        if level == 0 || out.len() == 3 {
            break;
        }
        if deep(l) < level && l.chars().any(char::is_alphanumeric) {
            level = deep(l);
            out.push(*l);
        }
    }
    out.reverse();
    out
}

/// The end of a bit, whole words, for the start of the next passage.
fn tail(s: &str, most: usize) -> &str {
    if s.len() <= most {
        return s;
    }
    let from = s.char_indices().map(|(i, _)| i).find(|i| s.len() - i <= most).unwrap_or(0);
    let from = s[from..].find(char::is_whitespace).map_or(from, |i| from + i + 1);
    &s[from..]
}

/// Paragraphs; the long ones by lines, then sentences, then words, until each is well under `most`.
fn bits(text: &str, most: usize) -> Vec<&str> {
    let mut out = vec![];
    cut(text, most, 0, &mut out);
    out
}

fn cut<'a>(s: &'a str, most: usize, how: u8, out: &mut Vec<&'a str>) {
    if s.len() <= most / 2 || how > 3 {
        // too long and no good place left to cut: cut anyway, between characters
        let mut s = s;
        while s.len() > most {
            let at = s.floor_char_boundary(most).max(1);
            out.push(&s[..at]);
            s = &s[at..];
        }
        if !s.is_empty() {
            out.push(s);
        }
        return;
    }
    match how {
        0 => s.split_inclusive("\n\n").for_each(|p| cut(p, most, 1, out)),
        1 => s.split_inclusive('\n').for_each(|p| cut(p, most, 2, out)),
        2 => s.split_sentence_bounds().for_each(|p| cut(p, most, 3, out)),
        _ => {
            let mut at = 0;
            for (i, c) in s.char_indices() {
                if c.is_whitespace() && i - at > most / 4 {
                    cut(&s[at..i + c.len_utf8()], most, 4, out);
                    at = i + c.len_utf8();
                }
            }
            cut(&s[at..], most, 4, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn book(n: usize) -> String {
        (0..n).map(|i| format!("Paragraph {i} is about {} and says a little more on it. It has a second sentence, number {}.\n\n", ["ferries", "tiles", "tax", "cats", "maps"][i % 5], i * 7)).collect()
    }

    #[test]
    fn keeps_every_word_and_the_limits() {
        let text = book(200);
        let s = Sizes::default();
        let p = passages(&text, s);
        assert!(p.len() > 10);
        for t in &p {
            assert!(t.len() <= s.most + s.overlap + 80, "{} characters", t.len());
        }
        let all = p.join("\n");
        for i in 0..200 {
            assert!(all.contains(&format!("Paragraph {i} is")), "paragraph {i} is lost");
        }
    }

    #[test]
    fn an_edit_leaves_the_other_passages_alone() {
        let text = book(200);
        let edited = text.replacen("Paragraph 60 is", "Paragraph 60, which was changed to say a good deal more than it did, is", 1);
        let (a, b) = (passages(&text, Sizes::default()), passages(&edited, Sizes::default()));
        let same = b.iter().filter(|p| a.contains(p)).count();
        assert!(b.len() - same <= 4, "{} of {} passages changed", b.len() - same, b.len());
    }

    #[test]
    fn cuts_text_without_spaces_or_sentences() {
        for t in ["x".repeat(9000), "字".repeat(5000), "word ".repeat(3000)] {
            let p = passages(&t, Sizes::default());
            assert!(p.len() > 3 && p.iter().all(|x| x.len() <= 1700));
        }
        assert!(passages(" \n\n ", Sizes::default()).is_empty());
        assert_eq!(passages("short", Sizes::default()), ["short"]);
    }

    #[test]
    fn code_is_cut_between_definitions() {
        let one = |i: usize| format!("/// Number {i}.\nfn job_{i}(a: u32) -> u32 {{\n    let b = a + {i};\n\n    if b > 3 {{\n        return b;\n    }}\n    b * 2\n}}\n\n");
        let text: String = (0..60).map(one).collect();
        let p = code(&text, Sizes::default());
        assert!(p.len() > 4);
        for t in &p {
            assert!(t.starts_with("/// Number") && t.ends_with('}') && t.len() <= 1500, "{t}");
        }
        assert!(p[0].contains("\n        return b;"), "indentation is kept");
        // an edit in one place leaves most passages as they were
        let q = code(&text.replacen("b * 2", "b * 2 + 7 + 11 + 13", 1), Sizes::default());
        assert!(q.iter().filter(|x| !p.contains(x)).count() <= 2);
    }

    #[test]
    fn a_passage_from_inside_a_long_definition_says_where_it_stands() {
        let body: String = (0..120).map(|i| format!("        self.step({i}, \"a line that is long enough\");\n")).collect();
        let p = code(&format!("impl Engine {{\n    fn run(&mut self) {{\n{body}    }}\n}}\n"), Sizes::default());
        assert!(p.len() > 2);
        for t in &p[1..] {
            assert!(t.starts_with("impl Engine {\n    fn run(&mut self) {\n"), "{}", &t[..80]);
        }
        assert!(p[p.len() - 1].contains("self.step(119"));
        // one endless line
        assert!(code(&"var a=1;".repeat(2000), Sizes::default()).iter().all(|t| t.len() <= 1500));
    }

    #[test]
    fn a_table_takes_its_first_row_along() {
        let rows: String = (0..200).map(|i| format!("| item {i} | {} | {} |\n", i * 3, i * 7)).collect();
        let p = passages(&format!("Prices this year:\n\n| Thing | Price | Tax |\n{rows}"), Sizes::default());
        assert!(p.len() > 2);
        assert!(p[1..].iter().all(|t| t.starts_with("| Thing | Price | Tax |\n| item")), "{}", &p[1][..90]);
    }

    fn of(parts: Vec<Part>) -> Vec<Piece> {
        pieces(parts, Form::Markdown, Sizes::default())
    }

    #[test]
    fn markdown_is_cut_at_its_headings() {
        let some = |n: usize| book(n);
        let text = format!("# Harbour\n\n{}## Costs\n\n{}### Tiles\n\n{}## Crew\n\nBo.\n\n## Boats\n\nTwo.", some(7), some(16), some(2));
        let p = of(vec![Part::at(&*text, "page 3")]);
        let shown: Vec<(&str, &str)> = p.iter().map(|p| (p.place.as_str(), p.text.lines().next().unwrap())).collect();
        assert_eq!((shown[0], shown[1]), (("page 3", "# Harbour"), ("page 3", "## Costs")), "{shown:?}");
        assert!(shown[2].0 == "page 3 › Costs" && !shown[2].1.starts_with('#'), "{shown:?}");
        for t in &p {
            let last = t.text.lines().last().unwrap();
            assert!(md::heading_of(last).is_none() && t.text.len() <= 1700, "a heading alone at the end: {last}");
        }
        for h in ["### Tiles", "## Crew\n\nBo.", "## Boats\n\nTwo."] {
            assert_eq!(p.iter().filter(|p| p.text.contains(h)).count(), 1, "{h}");
        }
        // what goes on on the next page is still under the same heading, but not what is on another slide
        let p = of(vec![Part::at("## Costs\n\nMuch.", "page 1"), Part::at("And more.", "page 2"), Part::at("Other.", "slide 3")]);
        assert_eq!(p.iter().map(|p| p.place.as_str()).collect::<Vec<_>>(), ["page 1", "page 2 › Costs", "slide 3"]);
        assert_eq!(of(vec![Part::at("## Costs\n\nMuch.", "Costs"), Part::at(book(20), "Costs")]).iter().map(|p| p.place.as_str()).collect::<HashSet<_>>(), HashSet::from(["Costs"]));
    }

    #[test]
    fn tables_lists_and_code_in_markdown() {
        let rows = |n: usize| (0..n).map(|i| format!("| item {i} | {} | a few words more |\n", i * 3)).collect::<String>();
        // one that fits is kept whole
        let p = of(vec![Part::text(format!("{}| Thing | Price | |\n| --- | --- | --- |\n{}\nAfter it.", book(8), rows(20)))]);
        assert!(p.iter().any(|p| p.text.contains("| item 0 |") && p.text.contains("| item 19 |")), "{p:?}");
        // the names of the columns go along
        let p = of(vec![Part::text(format!("| Thing | Price | |\n| --- | --- | --- |\n{}", rows(200)))]);
        assert!(p.len() > 4 && p.iter().filter(|p| p.place != OVERVIEW).all(|p| p.text.starts_with("| Thing | Price | |\n| --- | --- | --- |\n| item")), "{}", p[1].text);
        // code keeps its form and is always between fences
        let code: String = (0..90).map(|i| format!("    let b{i} = a + {i};\n\n")).collect();
        let p = of(vec![Part::text(format!("Do this:\n\n```rust\nfn x() {{\n{code}}}\n```\nDone."))]);
        assert!(p.len() > 2);
        for t in p.iter().filter(|p| p.place != OVERVIEW) {
            assert!(t.text.matches("```").count() == 2 && t.text.contains("\n    let b"), "{}", t.text);
        }
        assert!(p[1].text.starts_with("```rust\n    let b"), "{}", p[1].text);
        // how deep one of a list is
        assert_eq!(of(vec![Part::text("Bring:\n- tiles\n   -  blue   ones\n\n\n1. and glue")])[0].text, "Bring:\n- tiles\n   - blue ones\n\n1. and glue");
    }

    #[test]
    fn an_edit_in_markdown_leaves_the_other_passages_alone() {
        let text: String = (0..40).map(|i| format!("## Part {i}\n\n{}", book(i % 7 + 1).replace("Paragraph", &format!("In {i}, paragraph")))).collect();
        let (a, b) = (of(vec![Part::text(&*text)]), of(vec![Part::text(text.replacen("In 20, paragraph 3 is", "In 20, paragraph 3, which was changed to say a good deal more than it did, is", 1))]));
        let same = b.iter().filter(|p| a.contains(p)).count();
        assert!(b.len() - same <= 3, "{} of {} passages changed", b.len() - same, b.len());
        for i in 0..40 {
            assert!(a.iter().any(|p| p.text.contains(&format!("## Part {i}\n\nIn {i}, paragraph 0"))), "part {i}");
        }
    }

    #[test]
    fn markdown_of_any_sort_ends() {
        for t in ["", "\n\n", "#", "# ", "```", "```\n", "| a |", "| a |\n| --- |", "- ", "\n# A\n# B\n# C", "~~~\n```\n~~~", "| a |\n| --- |\n\n\n| b |", "x\n| a |\nx"] {
            of(vec![Part::text(t)]);
        }
        for t in ["x".repeat(9000), "字".repeat(5000), format!("```\n{}", "y".repeat(9000)), format!("| {} |\n| --- |\n| b |", "z".repeat(9000)), "# h\n".repeat(3000), "- word\n".repeat(3000)] {
            let p = of(vec![Part::text(&*t)]);
            assert!(p.len() > 3 && p.iter().all(|x| x.text.len() <= 2300), "{} {:?}", p.len(), p.iter().map(|p| p.text.len()).max());
        }
    }

    #[test]
    fn a_sentence_over_two_pages_is_whole_on_the_second() {
        let p = pieces(vec![Part::at("The ferry to the island leaves", "page 1"), Part::at("at nine from the old harbour.", "page 2"), Part::at("Tickets are sold on board.", "page 3")], Form::Markdown, Sizes::default());
        assert_eq!(p[1].text, "The ferry to the island leaves at nine from the old harbour.");
        assert_eq!(p[2].text, "Tickets are sold on board.");
    }

    #[test]
    fn a_long_document_gets_an_overview() {
        let part = |i: usize| Part::at(book(30), ["Costs", "Timetable", "Tickets", "Crew", "Weather"][i % 5]);
        let p = pieces((0..5).map(part).collect(), Form::Markdown, Sizes::default());
        let last = p.last().unwrap();
        assert_eq!(last.place, OVERVIEW);
        assert!(last.text.starts_with("Paragraph 0 is about ferries") && last.text.ends_with("Costs; Timetable; Tickets; Crew; Weather"), "{}", last.text);
        assert!(p.iter().filter(|x| x.place == OVERVIEW).count() == 1 && last.text.len() < 1500);
        // pages have no names: how some of them begin
        let p = pieces((0..30).map(|i| Part::at(book(12), format!("page {i}"))).collect(), Form::Markdown, Sizes::default());
        assert!(!p.last().unwrap().text.contains("page 3") && p.last().unwrap().text.len() < 1600);
        assert!(pieces(vec![Part::text("short")], Form::Markdown, Sizes::default()).len() == 1);
        assert!(pieces((0..30).map(|i| Part::at(book(12), format!("page {i}"))).collect(), Form::Markdown, Sizes { built: false, ..Sizes::default() }).iter().all(|x| x.place != OVERVIEW));
    }

    #[test]
    fn tidies_white_space() {
        assert_eq!(tidy("  a  b\t c \r\n\r\n\r\n d\u{ad}e \n f "), "a b c\n\nde\nf");
    }
}
