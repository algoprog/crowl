//! Text cut into search words, the same way when indexing, when asking and when marking matches.
//!
//! Case, accents and apostrophes do not count ("Ångström" is "angstrom", "driver's" is "driver"), a plain English
//! plural is its singular, names glued together are found whole and by their parts ("getUserName", "IMG_2041"),
//! and Chinese, Japanese and Korean go in as pairs of characters.

use std::collections::HashMap;

use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Longer runs of letters and digits are keys, hashes and encoded data: nobody types them, and they would fill the index.
const LONGEST: usize = 48;
/// The index only says of a word whether it is in a passage once or more often. How often tells hardly more, and to write
/// it down took a tenth of the room for all words.
const TOLD: u8 = 2;

/// What a plain sign is in a word. 0: it is in none.
const IS: [u8; 256] = {
    let (mut is, mut i) = ([0; 256], 0);
    while i < 128 {
        let c = i as u8;
        is[i] = if c.is_ascii_lowercase() { SMALL } else if c.is_ascii_uppercase() { CAPITAL } else if c.is_ascii_digit() { DIGIT } else { 0 };
        i += 1;
    }
    is
};
const SMALL: u8 = 1;
const CAPITAL: u8 = 2;
const DIGIT: u8 = 4;

/// Words found in a text, kept in one buffer: the text in small letters, where most words stand as they are searched,
/// and behind it all others.
#[derive(Default, Clone)]
pub struct Words {
    buf: String,
    at: Vec<At>,
}

#[derive(Clone, Copy, Debug)]
struct At {
    start: u32,
    end: u32,
    from: u32,
    to: u32,
    pos: u32,
}

/// One word: as searched, where it stands in the text (bytes) and its place in the order of words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word<'a> {
    pub text: &'a str,
    pub from: usize,
    pub to: usize,
    pub pos: u32,
}

impl Words {
    pub fn of(text: &str) -> Words {
        let mut w = Words::default();
        w.read(text);
        w
    }
    pub fn len(&self) -> usize {
        self.at.len()
    }
    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }
    pub fn get(&self, i: usize) -> Word<'_> {
        let a = self.at[i];
        Word { text: &self.buf[a.start as usize..a.end as usize], from: a.from as usize, to: a.to as usize, pos: a.pos }
    }
    pub fn iter(&self) -> impl Iterator<Item = Word<'_>> {
        (0..self.at.len()).map(|i| self.get(i))
    }

    fn push(&mut self, start: usize, from: usize, to: usize, pos: u32) {
        let end = self.buf.len();
        if end > start {
            self.at.push(At { start: start as u32, end: end as u32, from: from as u32, to: to as u32, pos });
        }
    }

    /// Reads another text, in the room of the last one.
    pub fn read(&mut self, text: &str) {
        self.buf.clear();
        self.buf.push_str(text);
        self.buf.make_ascii_lowercase();
        self.at.clear();
        self.at.reserve(text.len() / 5);
        let b = text.as_bytes();
        let (mut pos, mut at) = (0u32, 0);
        while at < b.len() {
            if b[at].is_ascii() {
                let first = IS[b[at] as usize];
                if first == 0 {
                    at += 1;
                    continue;
                }
                // most words are plain ones, and quickly read
                let (from, mut more) = (at, 0);
                at += 1;
                while at < b.len() && IS[b[at] as usize] != 0 {
                    more |= IS[b[at] as usize];
                    at += 1;
                }
                if at == b.len() || (b[at].is_ascii() && b[at] != b'\'') {
                    // all of one sort, or small letters after a capital: no parts
                    let whole = more & !first == 0 || (first, more) == (CAPITAL, SMALL);
                    pos = if whole { self.plain(from, at, pos) } else { self.run(text, from, at, pos) };
                    continue;
                }
                at = from;
            }
            (at, pos) = self.other(text, at, pos);
        }
    }
    /// A run without parts, of plain letters or of digits: its word is there already.
    fn plain(&mut self, from: usize, to: usize, pos: u32) -> u32 {
        if to - from <= LONGEST {
            let (len, y) = if self.buf.as_bytes()[to - 1] == b's' { stem(&self.buf[from..to]) } else { (to - from, false) };
            if y {
                self.buf.replace_range(from + len..=from + len, "y");
            }
            self.at.push(At { start: from as u32, end: (from + len + y as usize) as u32, from: from as u32, to: to as u32, pos });
        }
        pos + 1
    }
    /// Any other run, or what stands between runs. Gives where to go on.
    fn other(&mut self, text: &str, at: usize, pos: u32) -> (usize, u32) {
        let mut it = text[at..].char_indices().map(|(i, c)| (at + i, c)).peekable();
        let Some(&(from, c)) = it.peek() else { return (text.len(), pos) };
        if is_pair(c) {
            return self.pairs(text, from, pos);
        }
        if !c.is_alphanumeric() {
            return (from + c.len_utf8(), pos);
        }
        // a run of letters and digits; apostrophes inside it belong to it
        let mut to = from;
        for (i, c) in it {
            let inside = (c.is_alphanumeric() && !is_pair(c)) || is_combining_mark(c) || c == '\u{ad}' || c == '\u{200d}';
            if !inside && !(is_apostrophe(c) && text[i + c.len_utf8()..].chars().next().is_some_and(|n| n.is_alphabetic())) {
                break;
            }
            to = i + c.len_utf8();
        }
        (to, self.run(text, from, to, pos))
    }

    /// Adds a run whole, and by its parts when it has any.
    fn run(&mut self, text: &str, from: usize, to: usize, pos: u32) -> u32 {
        let run = &text[from..to];
        if run.len() > LONGEST * 2 {
            return pos + 1;
        }
        let start = self.buf.len();
        fold_into(run, &mut self.buf);
        if self.buf.len() - start > LONGEST {
            self.buf.truncate(start);
            return pos + 1;
        }
        let len = stem(&self.buf[start..]);
        rewrite(&mut self.buf, start, len);
        self.push(start, from, to, pos);
        let (mut n, mut at) = (0, 0);
        for cut in seams(run) {
            let part = &run[at..cut];
            // the last part ends where the run does, so a run without seams has just one, itself
            if !(at == 0 && cut == run.len()) {
                if part.chars().count() > 1 {
                    let start = self.buf.len();
                    fold_into(part, &mut self.buf);
                    let len = stem(&self.buf[start..]);
                    rewrite(&mut self.buf, start, len);
                    self.push(start, from + at, from + cut, pos + n);
                }
                n += 1;
            }
            at = cut;
        }
        pos + n.max(1)
    }

    /// A stretch of a script written without spaces: each character and each pair of neighbours.
    fn pairs(&mut self, text: &str, from: usize, mut pos: u32) -> (usize, u32) {
        let (mut last, mut end): (Option<usize>, _) = (None, from);
        for (i, c) in text[from..].char_indices().map(|(i, c)| (from + i, c)).take_while(|x| is_pair(x.1)) {
            let to = i + c.len_utf8();
            if let Some(l) = last {
                let start = self.buf.len();
                self.buf.extend(text[l..to].nfkc());
                self.push(start, l, to, pos - 1);
            }
            let start = self.buf.len();
            self.buf.extend(text[i..to].nfkc());
            self.push(start, i, to, pos);
            pos += 1;
            last = Some(i);
            end = to;
        }
        (end, pos)
    }
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{2bc}')
}

/// Scripts written without spaces between words.
fn is_pair(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x3ffff | 0xff66..=0xff9f | 0x0e00..=0x0e7f)
}

/// Lower case, without accents and apostrophes, added to `out`.
pub fn fold_into(s: &str, out: &mut String) {
    if s.is_ascii() {
        out.extend(s.bytes().filter(|b| *b != b'\'').map(|b| b.to_ascii_lowercase() as char));
        return;
    }
    for c in s.chars() {
        if c.is_ascii() {
            if c != '\'' {
                out.push(c.to_ascii_lowercase());
            }
            continue;
        }
        for c in std::iter::once(c).nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase) {
            match c {
                'ß' => out.push_str("ss"),
                'æ' => out.push_str("ae"),
                'œ' => out.push_str("oe"),
                'ø' => out.push('o'),
                'đ' | 'ð' => out.push('d'),
                'ł' => out.push('l'),
                'ı' => out.push('i'),
                'þ' => out.push_str("th"),
                'ς' => out.push('σ'),
                c if is_apostrophe(c) || c == '\u{ad}' || c == '\u{200d}' || is_combining_mark(c) => {}
                c => out.push(c),
            }
        }
    }
}

pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// What is left of a folded word once a plain English plural or possessive is taken off: its first `.0` bytes, and `y` when `.1`.
fn stem(w: &str) -> (usize, bool) {
    let (b, n) = (w.as_bytes(), w.len());
    if n < 4 || b[n - 1] != b's' || !w.is_ascii() || b[..n - 1].iter().any(|c| c.is_ascii_digit()) {
        return (n, false);
    }
    if n > 4 && w.ends_with("ies") {
        return (n - 3, true);
    }
    if ["sses", "shes", "ches", "xes", "zes"].iter().any(|e| w.ends_with(e)) && n > 4 {
        return (n - 2, false);
    }
    if matches!(b[n - 2], b's' | b'u' | b'i') || matches!(w, "news" | "always" | "perhaps" | "windows" | "canvas" | "atlas" | "christmas" | "alias" | "pancreas") {
        return (n, false);
    }
    (n - 1, false)
}

fn rewrite(buf: &mut String, start: usize, (len, y): (usize, bool)) {
    buf.truncate(start + len);
    if y {
        buf.push('y');
    }
}

/// The word as kept in the index, from a folded one.
pub fn stemmed(folded: &str) -> String {
    let (n, y) = stem(folded);
    let mut s = folded[..n].to_string();
    if y {
        s.push('y');
    }
    s
}

/// Where a run of letters and digits changes: small to capital, letters to digits. Ends with the run's own end.
fn seams(run: &str) -> impl Iterator<Item = usize> + '_ {
    let mut chars = run.char_indices().peekable();
    let mut before: Option<char> = None;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        while let Some((i, c)) = chars.next() {
            let next = chars.peek().map(|x| x.1);
            let cut = before.is_some_and(|b| {
                (b.is_lowercase() && c.is_uppercase())
                    || (b.is_uppercase() && c.is_uppercase() && next.is_some_and(char::is_lowercase))
                    || (b.is_numeric() != c.is_numeric() && !is_apostrophe(b) && !is_apostrophe(c) && !is_combining_mark(c))
            });
            before = Some(c);
            if cut && i > 0 {
                return Some(i);
            }
        }
        done = true;
        Some(run.len())
    })
}

/// Words so common that a question can do without them.
pub fn is_common(w: &str) -> bool {
    const COMMON: &[&str] = &[
        "a", "about", "all", "an", "and", "any", "are", "as", "at", "be", "been", "but", "by", "can", "could", "did", "do", "doe", "does", "find", "for", "from", "get", "had", "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "me", "much", "my", "of", "on", "or", "our", "out", "please", "show", "so", "some", "that", "the", "their", "them", "then", "there", "these", "they", "thi", "this", "to", "up", "us", "was", "we", "were", "what", "when", "where", "which", "who", "why", "will", "with", "would", "you", "your", // English
        "der", "die", "das", "und", "ist", "ein", "eine", "mit", "von", "zu", "den", "dem", "im", "für", "fur", "auf", // German
        "le", "la", "les", "de", "des", "du", "un", "une", "et", "est", "dans", "pour", "sur", "avec", // French
        "el", "los", "las", "y", "que", "en", "con", "por", "para", "una", "del", // Spanish
        "il", "lo", "gli", "di", "che", "per", "della", "o", "os", "um", "uma", "da", "dos", "em", "com", "no", "na", // Italian, Portuguese
        "και", "το", "τα", "η", "οι", "του", "τησ", "των", "να", "με", "για", "σε", "απο", "που", "ο", "στο", "στη", "στην", "ειναι", // Greek
    ];
    COMMON.contains(&w)
}

/// The same words for the text index, each at most twice.
#[derive(Clone, Default)]
pub struct CrowlerTokenizer {
    words: Words,
    token: Token,
    /// How often each came up to now.
    came: HashMap<u64, u8>,
}

pub struct CrowlerStream<'a> {
    words: &'a Words,
    token: &'a mut Token,
    came: &'a mut HashMap<u64, u8>,
    next: usize,
}

impl Tokenizer for CrowlerTokenizer {
    type TokenStream<'a> = CrowlerStream<'a>;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> CrowlerStream<'a> {
        self.words.read(text);
        self.token.reset();
        self.came.clear();
        CrowlerStream { words: &self.words, token: &mut self.token, came: &mut self.came, next: 0 }
    }
}

impl TokenStream for CrowlerStream<'_> {
    fn advance(&mut self) -> bool {
        let w = loop {
            if self.next >= self.words.len() {
                return false;
            }
            let w = self.words.get(self.next);
            let came = self.came.entry(xxhash_rust::xxh3::xxh3_64(w.text.as_bytes())).or_default();
            if *came < TOLD {
                *came += 1;
                break w;
            }
            self.next += 1;
        };
        self.token.text.clear();
        self.token.text.push_str(w.text);
        self.token.offset_from = w.from;
        self.token.offset_to = w.to;
        self.token.position = w.pos as usize;
        self.token.position_length = 1;
        self.next += 1;
        true
    }
    fn token(&self) -> &Token {
        self.token
    }
    fn token_mut(&mut self) -> &mut Token {
        self.token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &str) -> Vec<String> {
        Words::of(s).iter().map(|w| format!("{}@{}", w.text, w.pos)).collect()
    }

    #[test]
    fn folds_case_accents_and_plurals() {
        assert_eq!(all("Ångström's Invoices, naïve CAFÉS"), ["angstrom@0", "invoice@1", "naive@2", "cafe@3"]);
        assert_eq!(all("parties boxes status classes news"), ["party@0", "box@1", "status@2", "class@3", "news@4"]);
        assert_eq!(all("Straße Σαμαρίνας"), ["strasse@0", "σαμαρινασ@1"]);
        assert_eq!(all("don’t can't"), ["dont@0", "cant@1"]);
    }

    #[test]
    fn finds_glued_names_whole_and_by_parts() {
        assert_eq!(all("getUserName(x)"), ["getusername@0", "get@0", "user@1", "name@2", "x@3"]);
        assert_eq!(all("HTMLParser IMG_2041.HEIC"), ["htmlparser@0", "html@0", "parser@1", "img@2", "2041@3", "heic@4"]);
        assert_eq!(all("iPhone15 A4"), ["iphone15@0", "phone@1", "15@2", "a4@3"]);
    }

    #[test]
    fn pairs_scripts_without_spaces() {
        assert_eq!(all("東京都 tram"), ["東@0", "東京@0", "京@1", "京都@1", "都@2", "tram@3"]);
    }

    #[test]
    fn offsets_point_into_the_text() {
        let s = "Größe: “Naïveté” 12kg";
        for w in Words::of(s).iter() {
            assert!(s.is_char_boundary(w.from) && s.is_char_boundary(w.to) && w.from < w.to);
        }
        let w = Words::of(s);
        assert_eq!(&s[w.get(1).from..w.get(1).to], "Naïveté");
    }

    #[test]
    fn the_index_is_told_of_a_word_twice_at_most() {
        let (mut t, mut told) = (CrowlerTokenizer::default(), vec![]);
        for text in ["Tide tables: tides, tide by tide, by Tideman", "tide"] {
            t.token_stream(text).process(&mut |t| told.push(format!("{}@{}", t.text, t.position)));
        }
        assert_eq!(told, ["tide@0", "table@1", "tide@2", "by@4", "by@6", "tideman@7", "tide@0"]);
    }

    #[test]
    fn plain_words_are_read_as_all_others() {
        // the same runs, once each alone and once beside a letter that takes the long way
        for w in ["a", "Lease", "leases", "PARTIES", "Parties", "ties", "x2", "2041", "getUserName", "CitiesOld", "oldCities", "iPhone15", "don't", "O'Neil's", "ABCs", "aB", "status", &"z".repeat(48), &"9".repeat(49), &"Ab".repeat(30)] {
            let alone = all(w);
            for (s, skip) in [(format!("{w} é"), 0), (format!("é {w}é"), usize::MAX), (format!("({w}) "), 0), (format!("- {w}\u{a0}"), 0), (format!("{w}, ok"), 0)] {
                if skip == 0 {
                    assert_eq!(all(&s)[..alone.len()], alone[..], "{s}");
                } else {
                    assert_eq!(all(&s)[0], "e@0", "{s}");
                }
            }
        }
    }

    #[test]
    fn a_changed_word_leaves_its_neighbours_alone() {
        assert_eq!(all("Cities,parties;ladies ends"), ["city@0", "party@1", "lady@2", "end@3"]);
        assert_eq!(all("CitiesOld'S OldCities é cities"), ["citiesold@0", "city@0", "old@1", "oldcity@2", "old@2", "city@3", "e@4", "city@5"]);
        // the room of a longer text holds nothing of it
        let mut w = Words::of("Parties of the old cities");
        w.read("Ties");
        assert_eq!(w.iter().map(|w| (w.text, w.from, w.to, w.pos)).collect::<Vec<_>>(), [("tie", 0, 4, 0)]);
    }

    #[test]
    fn leaves_out_keys_and_encoded_data() {
        let long = "x".repeat(200);
        assert_eq!(all(&format!("a {long} b")), ["a@0", "b@2"]);
    }
}
