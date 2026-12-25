//! Long texts cut into passages: small enough to say one thing, large enough to be understood alone.
//!
//! - Text is cut between paragraphs, then lines, sentences and words, whichever is found first near the full size.
//! - Source code is cut between definitions and keeps its indentation; a passage from inside a long one begins
//!   with the lines it stands in (`impl Index {`, `fn search(`).
//! - A table that goes on in the next passage takes its first row along.
//! - A sentence that runs over the end of a page is repeated on the next.
//! - A long document gets one more passage, an overview: how it begins and what its parts are called.
//!
//! Where a passage ends depends on the words around the cut, not on how much text came before, so an edit in
//! the middle of a long document changes the passages it touches and leaves the others as they were (and
//! what did not change is not embedded again).

use unicode_segmentation::UnicodeSegmentation;

use crate::model::{Kind, Media, Part, hash64};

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

pub fn pieces(parts: Vec<Part>, kind: Kind, sizes: Sizes) -> Vec<Piece> {
    let mut out: Vec<Piece> = vec![];
    // the page before, whose last sentence may go on on the next
    let mut before = String::new();
    for p in parts {
        if out.len() >= sizes.pieces {
            break;
        }
        match p {
            Part::Text { text, place } => {
                let these = if kind == Kind::Code && sizes.built { code(&text, sizes) } else { passages(&text, sizes) };
                for (i, mut t) in these.into_iter().enumerate() {
                    if i == 0 && sizes.built && place.starts_with("page ") && runs_on(&before, &t) {
                        t = format!("{} {t}", tail(&before, sizes.overlap));
                    }
                    before.clone_from(&t);
                    out.push(Piece { text: t, place: place.clone(), media: None, page: false });
                }
            }
            Part::Picture { media, place, words, page } => out.push(Piece { text: tidy(&words), place, media: Some(media), page }),
        }
    }
    out.truncate(sizes.pieces);
    if sizes.built && kind != Kind::Code && out.iter().filter(|p| p.media.is_none()).count() >= LONG {
        out.push(Piece { text: overview(&out, sizes.most), place: OVERVIEW.into(), media: None, page: false });
    }
    out
}

/// A sentence that was cut by the end of a page: no stop before, a small letter after.
fn runs_on(before: &str, after: &str) -> bool {
    before.chars().next_back().is_some_and(|c| c.is_alphanumeric() || matches!(c, ',' | ';' | '-' | '–')) && after.chars().next().is_some_and(char::is_lowercase)
}

/// How a long document begins, and the names of its parts; where they have none, how some of them begin.
fn overview(all: &[Piece], most: usize) -> String {
    fn start(s: &str, most: usize) -> &str {
        let s = &s[..s.floor_char_boundary(most)];
        // to the end of a sentence where there is one, else of a word
        let end = s.rfind(['.', '!', '?', '。']).map(|i| s.ceil_char_boundary(i + 1)).filter(|i| *i > most / 3).or_else(|| s.rfind(char::is_whitespace));
        s[..end.unwrap_or(s.len())].trim()
    }
    let texts: Vec<&Piece> = all.iter().filter(|p| p.media.is_none() && !p.text.is_empty()).collect();
    let first = texts.first().map_or("", |p| start(&p.text, most / 3));
    let mut names: Vec<&str> = vec![];
    for p in &texts {
        // "page 12" names nothing
        let named = p.place.split_once(' ').map_or(p.place.chars().any(char::is_alphabetic), |(_, rest)| rest.chars().any(char::is_alphabetic));
        if named && !names.contains(&p.place.as_str()) {
            names.push(&p.place);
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
    fn cut<'a>(s: &'a str, most: usize, how: u8, out: &mut Vec<&'a str>) {
        if s.len() <= most / 2 || how > 3 {
            // too long and no good place left to cut: cut anyway, between characters
            let mut s = s;
            while s.len() > most {
                let at = (0..=most).rev().find(|i| s.is_char_boundary(*i)).unwrap_or(s.len()).max(1);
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
    let mut out = vec![];
    cut(text, most, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_sentence_over_two_pages_is_whole_on_the_second() {
        let p = pieces(vec![Part::at("The ferry to the island leaves", "page 1"), Part::at("at nine from the old harbour.", "page 2"), Part::at("Tickets are sold on board.", "page 3")], Kind::Document, Sizes::default());
        assert_eq!(p[1].text, "The ferry to the island leaves at nine from the old harbour.");
        assert_eq!(p[2].text, "Tickets are sold on board.");
    }

    #[test]
    fn a_long_document_gets_an_overview() {
        let part = |i: usize| Part::at(book(30), ["Costs", "Timetable", "Tickets", "Crew", "Weather"][i % 5]);
        let p = pieces((0..5).map(part).collect(), Kind::Document, Sizes::default());
        let last = p.last().unwrap();
        assert_eq!(last.place, OVERVIEW);
        assert!(last.text.starts_with("Paragraph 0 is about ferries") && last.text.ends_with("Costs; Timetable; Tickets; Crew; Weather"), "{}", last.text);
        assert!(p.iter().filter(|x| x.place == OVERVIEW).count() == 1 && last.text.len() < 1500);
        // pages have no names: how some of them begin
        let p = pieces((0..30).map(|i| Part::at(book(12), format!("page {i}"))).collect(), Kind::Document, Sizes::default());
        assert!(!p.last().unwrap().text.contains("page 3") && p.last().unwrap().text.len() < 1600);
        assert!(pieces(vec![Part::text("short")], Kind::Document, Sizes::default()).len() == 1);
        assert!(pieces((0..30).map(|i| Part::at(book(12), format!("page {i}"))).collect(), Kind::Document, Sizes { built: false, ..Sizes::default() }).iter().all(|x| x.place != OVERVIEW));
    }

    #[test]
    fn tidies_white_space() {
        assert_eq!(tidy("  a  b\t c \r\n\r\n\r\n d\u{ad}e \n f "), "a b c\n\nde\nf");
    }
}
