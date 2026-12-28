//! Where the words that were looked for stand on a page or in a picture, for the window to mark them.

use std::path::Path;

use crowler_core::Media;
use crowler_core::words::{Words, fold, stemmed};

use crate::Res;
use crate::layout::{ends_cut, is_hyphen};
use crate::picture::{FINE, Line, look, rtl, words_in};
use crate::read::Src;
use crate::tools::Tools;

/// More marks than this on one page help nobody.
const MOST: usize = 200;

/// Boxes around the places where any of `words` stands, in reading order: left, top, width and height as parts of the
/// page as [`look`] shows it, 0 to 1. A word may be only the beginning of one, and several words in one entry are
/// a phrase. Marked words next to each other on a line share a box.
pub fn marks(media: &Media, kept_dir: &Path, words: &[String], tools: &Tools) -> Res<Vec<[f32; 4]>> {
    let wanted = Wanted::of(words);
    if wanted.0.is_empty() {
        return Ok(vec![]);
    }
    let mut own = vec![];
    if let Media::PdfPage(p, n) = media {
        let (v, enough) = crate::pages::marks(&Src::file(p.as_ref())?, *n, words, tools)?;
        if enough {
            return Ok(v);
        }
        own = v;
    }
    // as large as when its words were read for the index
    let img = look(media, kept_dir, FINE, tools)?;
    let read = in_lines(&words_in(&img, tools)?, (img.width() as f32, img.height() as f32), &wanted);
    Ok(if read.is_empty() { own } else { read })
}

/// A word of a text: folded, as the index has it, and where it stands (bytes).
struct Word {
    raw: String,
    stem: String,
    from: usize,
    to: usize,
}

/// The words of a text as the index cuts it, each followed by its parts ("getUserName", "get", "User", "Name").
fn words_of(text: &str) -> Vec<Word> {
    let mut v = vec![];
    let mut last = (usize::MAX, 0);
    for w in Words::of(text).iter() {
        // scripts without spaces come as single characters, which are enough here, and as pairs
        let pair = w.from == last.0 && w.to > last.1;
        last = (w.from, w.to);
        let raw = fold(&text[w.from..w.to]);
        if !pair && !raw.is_empty() {
            v.push(Word { stem: stemmed(&raw), raw, from: w.from, to: w.to });
        }
    }
    v
}

/// What is looked for: entries of one word or more.
pub(crate) struct Wanted(Vec<Vec<Word>>);

impl Wanted {
    pub fn of(words: &[String]) -> Wanted {
        let entry = |s: &String| {
            let mut end = 0;
            let mut v = words_of(s);
            // whole words only, without their parts
            v.retain(|w| {
                let whole = w.from >= end;
                end = end.max(w.to);
                whole
            });
            // a phrase of this length is found by its beginning
            v.truncate(40);
            v
        };
        Wanted(words.iter().map(entry).filter(|v| !v.is_empty()).collect())
    }

    /// Where they stand in a text (bytes): in order, none over another.
    fn within(&self, text: &str) -> Vec<(usize, usize)> {
        let v = words_of(text);
        let mut all = vec![];
        for i in 0..v.len() {
            for w in &self.0 {
                follow(&v, i, w, &mut all);
            }
        }
        all.sort_by_key(|&(from, to)| (from, std::cmp::Reverse(to)));
        let mut end = 0;
        all.retain_mut(|(from, to)| {
            *from = end.max(*from);
            end = end.max(*to);
            from < to
        });
        all
    }
}

/// Adds the words from the one at `i` on when they are the ones wanted: all but the last whole, the last at least by
/// its beginning.
fn follow(v: &[Word], i: usize, wanted: &[Word], out: &mut Vec<(usize, usize)>) -> bool {
    let (Some(here), Some((first, rest))) = (v.get(i), wanted.split_first()) else { return false };
    if here.stem != first.stem && !(rest.is_empty() && here.raw.starts_with(&first.raw)) {
        return false;
    }
    let before = out.len();
    out.push((here.from, here.to));
    if rest.is_empty() {
        return true;
    }
    // the next word, or the first of its parts
    let next = i + v[i..].iter().take_while(|w| w.from < here.to).count();
    let found = (next..v.len()).take_while(|j| v[*j].from == v[next].from).any(|j| follow(v, j, rest, out));
    if !found {
        out.truncate(before);
    }
    found
}

/// The text of a page, and for each letter where it begins in the text, its line and its number on the page.
#[derive(Default)]
pub(crate) struct Letters {
    pub text: String,
    at: Vec<(usize, u32, usize)>,
}

impl Letters {
    pub fn push(&mut self, c: char, line: u32, n: usize) {
        self.at.push((self.text.len(), line, n));
        self.text.push(c);
    }

    /// Boxes around the wanted words on a page of this size. `place` says where a letter stands (left, top, right,
    /// bottom), or nothing when it does not show.
    pub fn marks(&self, wanted: &Wanted, (w, h): (f32, f32), place: impl Fn(usize) -> Option<[f32; 4]>) -> Vec<[f32; 4]> {
        let mut v: Vec<(u32, [f32; 4])> = vec![];
        let mut end = None;
        for (from, to) in wanted.within(&self.text) {
            let next = end.is_some_and(|e| !self.text[e..from].contains(char::is_alphanumeric));
            let mut begun = false;
            for (_, line, n) in self.at[self.at.partition_point(|a| a.0 < from)..].iter().take_while(|a| a.0 < to) {
                let Some(b) = place(*n).filter(|b| b[0] < w && b[1] < h && b[2] > 0.0 && b[3] > 0.0 && b[0] < b[2] && b[1] < b[3]) else { continue };
                match v.last_mut() {
                    Some((on, a)) if on == line && (begun || (next && close(a, &b))) => *a = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
                    _ => v.push((*line, b)),
                }
                begun = true;
            }
            end = Some(to);
            if v.len() > MOST {
                break;
            }
        }
        v.truncate(MOST);
        v.into_iter()
            .map(|(_, b)| {
                let (l, t) = ((b[0] / w).max(0.0), (b[1] / h).max(0.0));
                [l, t, (b[2] / w).min(1.0) - l, (b[3] / h).min(1.0) - t]
            })
            .collect()
    }
}

/// Two boxes of one line with no more than a space between them; the line may run across or down the page.
fn close(a: &[f32; 4], b: &[f32; 4]) -> bool {
    let gap = |i: usize| a[i].max(b[i]) - a[i + 2].min(b[i + 2]);
    let size = |i: usize| (a[i + 2] - a[i]).max(b[i + 2] - b[i]);
    (gap(1) < 0.0 && gap(0) < size(1)) || (gap(0) < 0.0 && gap(1) < size(0))
}

/// In lines read from a picture, which say where they stand as a whole: a word's place in its line is worked out from
/// the usual widths of its letters.
fn in_lines(lines: &[Line], (w, h): (f32, f32), wanted: &Wanted) -> Vec<[f32; 4]> {
    let mut letters = Letters::default();
    let mut places = vec![];
    for (i, l) in lines.iter().enumerate() {
        let (x, y, lw, lh) = (l.x * w, l.y * h, l.w * w, l.h * h);
        let all: f32 = l.text.chars().map(width).sum();
        // turned on its side: which end is its beginning is not known
        let turned = lh > 1.5 * lw && l.text.chars().count() > 2;
        // a word cut at the end of the line goes on in the next one
        let cut = ends_cut(&l.text) && lines.get(i + 1).is_some_and(|n| n.text.starts_with(char::is_alphanumeric));
        let mut at = 0.0;
        for c in l.text.strip_suffix(|c| cut && is_hyphen(c)).unwrap_or(&l.text).chars() {
            let (from, to) = (at / all, (at + width(c)) / all);
            at += width(c);
            let (from, to) = if turned { (0.0, 1.0) } else if rtl(&l.text) { (1.0 - to, 1.0 - from) } else { (from, to) };
            letters.push(c, i as u32, places.len());
            places.push([x + from * lw, y, x + to * lw, y + lh]);
        }
        if !cut {
            letters.push('\n', i as u32, places.len());
            places.push([0.0; 4]);
        }
    }
    letters.marks(wanted, (w, h), |n| places.get(n).copied())
}

/// How wide a letter usually is, beside an "a".
fn width(c: char) -> f32 {
    match c {
        'i' | 'j' | 'l' => 0.4,
        't' | 'f' | 'r' | 'I' | ' ' => 0.5,
        'm' | 'w' | 'M' | 'W' => 1.5,
        _ if c.is_ascii_punctuation() => 0.6,
        _ if c.is_uppercase() => 1.25,
        // Chinese, Japanese and Korean
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}' | '\u{20000}'..='\u{3ffff}' => 1.8,
        _ => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn within(text: &str, words: &[&str]) -> Vec<String> {
        Wanted::of(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>()).within(text).into_iter().map(|(a, b)| text[a..b].to_string()).collect()
    }

    #[test]
    fn words_by_their_beginning_and_phrases() {
        let t = "Die Rechnung für Café Ångström: 3 Rechnungen, eine Abrechnung.";
        assert_eq!(within(t, &["rechn"]), ["Rechnung", "Rechnungen"]);
        assert_eq!(within(t, &["cafe", "angstr", "CAFÉ"]), ["Café", "Ångström"]);
        assert_eq!(within(t, &["cafe ang"]), ["Café", "Ångström"]);
        // all but the last word of a phrase are whole
        assert!(within(t, &["caf angstrom", "fur angstrom", "", " - "]).is_empty());
        // one or many
        assert_eq!(within("The stories of a story, an Invoice", &["story", "invoices"]), ["stories", "story", "Invoice"]);
        assert_eq!(within("blue walls painted", &["blue wall paint"]), ["blue", "walls", "painted"]);
        // glued names, and numbers with marks in them
        assert_eq!(within("getUserName(4,250) the oﬃce", &["user", "name 4,250", "office"]), ["User", "Name", "4", "250", "oﬃce"]);
        assert_eq!(within("getUserName", &["getuser", "name"]), ["getUserName"]);
        // scripts without spaces
        assert_eq!(within("東京都の天気がいい", &["京都", "天気が"]), ["京", "都", "天", "気", "が"]);
    }

    fn line(text: &str, x: f32, y: f32, w: f32, h: f32) -> Line {
        Line { text: text.into(), x, y, w, h, sure: 1.0, ..Default::default() }
    }

    #[test]
    fn a_word_in_a_line_of_a_picture() {
        let find = |l: &[Line], w: &str| in_lines(l, (1000.0, 500.0), &Wanted::of(&[w.to_string()]));
        let l = [line("aaaa bbbb cccc", 0.1, 0.2, 0.65, 0.1), line("bbbb", 0.1, 0.5, 0.2, 0.1)];
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        let v = find(&l, "bbbb");
        assert!(v.len() == 2 && near(v[0], [0.325, 0.2, 0.2, 0.1]) && near(v[1], [0.1, 0.5, 0.2, 0.1]), "{v:?}");
        let v = find(&l, "bbbb cc");
        assert!(v.len() == 1 && near(v[0], [0.325, 0.2, 0.425, 0.1]), "{v:?}");
        // from right to left, and on its side
        let v = find(&[line("שלום עולם", 0.0, 0.0, 0.85, 0.1)], "שלום");
        assert!(v.len() == 1 && near(v[0], [0.45, 0.0, 0.4, 0.1]), "{v:?}");
        let v = find(&[line("aaaa bbbb", 0.9, 0.1, 0.02, 0.8)], "bbbb");
        assert!(v.len() == 1 && near(v[0], [0.9, 0.1, 0.02, 0.8]), "{v:?}");
        // over the end of a line, but not two words with a dash between
        let cut = [line("aaaa bb-", 0.0, 0.0, 0.8, 0.1), line("bb cc-", 0.0, 0.2, 0.6, 0.1), line("- dd", 0.0, 0.4, 0.4, 0.1)];
        assert!(find(&cut, "bbbb").len() == 2 && find(&cut, "cc").len() == 1 && find(&cut, "ccdd").is_empty(), "{:?}", find(&cut, "bbbb"));
        // enough is enough
        let many: Vec<Line> = (0..300).map(|i| line("bbbb", 0.1, i as f32 / 300.0, 0.2, 0.003)).collect();
        assert_eq!(find(&many, "b").len(), MOST);
    }
}
