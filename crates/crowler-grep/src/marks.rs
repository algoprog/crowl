//! A mark tells of a file in a few bytes which groups of three letters are in it, so that most files that cannot hold
//! what is looked for need not be opened. It never says that something is there, only that it cannot be.
//!
//! Each group sets one bit, and the mark is as long as three bits for each that is there. Then about a quarter of all
//! bits are set, and a file that has none of the groups of a word passes for one of them in four, for two in sixteen,
//! and so on. Capital letters count as small ones, on both sides.

use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Class, Hir, HirKind};

/// Bits for each group.
const BITS: usize = 3;

/// Which groups were met in the text that is being read: a bit for each there can be, once there was one.
#[derive(Default)]
pub struct Room {
    met: Vec<u64>,
    all: Vec<u32>,
}

/// Where the bit of a group is, as a share of the whole.
fn spread(group: u32) -> u32 {
    let x = group.wrapping_mul(0x9E37_79B1);
    (x ^ x >> 15).wrapping_mul(0x85EB_CA77)
}
fn at(spread: u32, mark: usize) -> (usize, u8) {
    let bit = ((spread as u64 * (mark as u64 * 8)) >> 32) as usize;
    (bit / 8, 1 << (bit % 8))
}
/// Lines end between groups: hardly anything is looked for across them.
fn ends_line(c: u8) -> bool {
    c == b'\n' || c == b'\r'
}

/// Goes through a text as its letters are compared: small, and two signs that count as small letters elsewhere too.
fn folded(text: &[u8], mut each: impl FnMut(u8)) {
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c < 0x80 {
            each(c.to_ascii_lowercase());
        } else if c == 0xE2 && text[i..].starts_with("\u{212A}".as_bytes()) {
            each(b'k');
            i += 2;
        } else if c == 0xC5 && text[i..].starts_with("\u{17F}".as_bytes()) {
            each(b's');
            i += 1;
        } else {
            each(c);
        }
        i += 1;
    }
}

pub fn mark(text: &[u8], room: &mut Room) -> Vec<u8> {
    room.met.resize(1 << 18, 0);
    let (mut group, mut letters) = (0u32, 0);
    folded(text, |c| {
        if ends_line(c) {
            letters = 0;
            return;
        }
        group = (group << 8 | c as u32) & 0xff_ffff;
        letters += 1;
        if letters > 2 {
            let (word, bit) = ((group >> 6) as usize, 1 << (group & 63));
            if room.met[word] & bit == 0 {
                room.met[word] |= bit;
                room.all.push(group);
            }
        }
    });
    let mut mark = vec![0; (room.all.len() * BITS).div_ceil(8).max(1)];
    for group in room.all.drain(..) {
        room.met[(group >> 6) as usize] = 0;
        let (byte, bit) = at(spread(group), mark.len());
        mark[byte] |= bit;
    }
    mark
}

/// What a text has to have for a pattern to be found in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Needs {
    /// This group, as `spread` has it.
    Group(u32),
    /// All of these. When there are none, any text will do.
    All(Vec<Needs>),
    One(Vec<Needs>),
}

/// The words a part of a pattern stands for, when they are few.
type Few = Vec<Vec<u8>>;
/// So many ways to write a word are followed at most.
const WAYS: usize = 64;
/// A sign that may be one of more than so many is any.
const SIGNS: usize = 8;

impl Needs {
    /// What each match of one of these patterns needs. Those that cannot be read need nothing: whoever looks for them says
    /// what is wrong with them.
    pub fn of(patterns: &[String]) -> Needs {
        // letters are compared small, so each is read as if its case did not matter
        let read = |p: &String| ParserBuilder::new().case_insensitive(true).multi_line(true).utf8(false).build().parse(p).map_or(Needs::any(), |h| of(&h));
        one(patterns.iter().map(read).collect())
    }
    pub fn any() -> Needs {
        Needs::All(vec![])
    }
    pub fn is_any(&self) -> bool {
        matches!(self, Needs::All(a) if a.is_empty())
    }
    /// Whether a text with this mark may hold it.
    pub fn may(&self, mark: &[u8]) -> bool {
        match self {
            Needs::Group(g) => {
                let (byte, bit) = at(*g, mark.len());
                mark.get(byte).is_none_or(|b| b & bit != 0)
            }
            Needs::All(all) => all.iter().all(|n| n.may(mark)),
            Needs::One(some) => some.iter().any(|n| n.may(mark)),
        }
    }
}
fn one(mut some: Vec<Needs>) -> Needs {
    if some.iter().any(Needs::is_any) {
        return Needs::any();
    }
    if some.len() == 1 { some.remove(0) } else { Needs::One(some) }
}

fn of(h: &Hir) -> Needs {
    let mut r = Reading { before: vec![vec![]], all: vec![] };
    r.read(h);
    Needs::All(r.all)
}

/// Goes through a pattern from the left, and keeps what may stand just before: the last two letters of each way to get
/// there, as far as they are known.
struct Reading {
    before: Few,
    all: Vec<Needs>,
}

impl Reading {
    fn read(&mut self, h: &Hir) {
        if let Some(few) = few(h) {
            return self.then(&few);
        }
        match h.kind() {
            HirKind::Capture(c) => self.read(&c.sub),
            HirKind::Concat(all) => all.iter().for_each(|h| self.read(h)),
            HirKind::Alternation(some) => {
                let needs = one(some.iter().map(of).collect());
                self.need(needs);
                self.anything();
            }
            HirKind::Repetition(r) if r.min > 0 => {
                // it is there at least once, behind what was before
                self.read(&r.sub);
                self.anything();
            }
            _ => self.anything(),
        }
    }
    /// Then comes something that is not known.
    fn anything(&mut self) {
        self.before = vec![vec![]];
    }
    fn need(&mut self, n: Needs) {
        if !n.is_any() && !self.all.contains(&n) {
            self.all.push(n);
        }
    }
    /// Then comes one of these.
    fn then(&mut self, few: &Few) {
        if self.before.len() * few.len() > WAYS {
            self.anything();
        }
        let ways: Few = self.before.iter().flat_map(|b| few.iter().map(move |f| [&b[..], f].concat())).collect();
        self.need(one(ways.iter().map(|w| groups(w)).collect()));
        let mut before: Few = ways.into_iter().map(|w| w[w.len().saturating_sub(2)..].to_vec()).collect();
        before.sort();
        before.dedup();
        self.before = before;
    }
}
fn groups(word: &[u8]) -> Needs {
    let mut all: Vec<Needs> = word.windows(3).filter(|g| !g.iter().any(|c| ends_line(*c))).map(|g| Needs::Group(spread(u32::from_be_bytes([0, g[0], g[1], g[2]])))).collect();
    all.dedup();
    if all.len() == 1 { all.remove(0) } else { Needs::All(all) }
}

/// The words that this part of a pattern stands for. None: too many, or any.
fn few(h: &Hir) -> Option<Few> {
    let mut all: Few = match h.kind() {
        HirKind::Empty | HirKind::Look(_) => vec![vec![]],
        // (what is not text may end in the middle of a sign that counts as a letter)
        HirKind::Literal(l) => vec![word(std::str::from_utf8(&l.0).ok()?)],
        HirKind::Class(Class::Unicode(c)) => {
            let n: usize = c.iter().map(|r| r.len()).sum();
            // each letter is there small and as a capital
            if n > SIGNS * 3 {
                return None;
            }
            c.iter().flat_map(|r| r.start()..=r.end()).map(|c| word(c.encode_utf8(&mut [0; 4]))).collect()
        }
        HirKind::Class(Class::Bytes(c)) => {
            if c.iter().map(|r| r.len()).sum::<usize>() > SIGNS * 3 || c.iter().any(|r| r.end() >= 0x80) {
                return None;
            }
            c.iter().flat_map(|r| r.start()..=r.end()).map(|c| vec![c.to_ascii_lowercase()]).collect()
        }
        HirKind::Capture(c) => few(&c.sub)?,
        HirKind::Repetition(r) if r.min == 0 && r.max == Some(1) => [few(&r.sub)?, vec![vec![]]].concat(),
        HirKind::Alternation(some) => some.iter().map(few).collect::<Option<Vec<_>>>()?.concat(),
        HirKind::Concat(all) => {
            let mut ways: Few = vec![vec![]];
            for h in all {
                let next = few(h)?;
                if ways.len() * next.len() > SIGNS {
                    return None;
                }
                ways = ways.iter().flat_map(|w| next.iter().map(move |n| [&w[..], n].concat())).collect();
            }
            ways
        }
        _ => return None,
    };
    all.sort();
    all.dedup();
    (all.len() <= SIGNS).then_some(all)
}
fn word(s: &str) -> Vec<u8> {
    let mut w = Vec::with_capacity(s.len());
    folded(s.as_bytes(), |c| w.push(c));
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn may(text: &str, pattern: &str) -> bool {
        Needs::of(&[pattern.into()]).may(&mark(text.as_bytes(), &mut Room::default()))
    }

    #[test]
    fn a_mark_never_says_no_to_what_is_there() {
        let text = "pub fn Straße_of(x: usize) {\r\n\tlet \u{212A}elvin = \"ſharp\"; // it's naïve\n}\n日本語";
        for p in ["straße", "Stra.e_of", "(?i)STRASSE|kelvin", "Kelvin", "\u{212A}ELVIN", "(?i)sharp", "nai|naï", "日本", "本語$", "x: (u|i)size", "[pq]ub", r"fn\s+\w+_of", r"\{\s+let", "(let ){1,3}", "l?et", "(?s)fn.*ïve", "", ".", "\\bit's\\b", "[^a]ub"] {
            let there = regex::RegexBuilder::new(p).case_insensitive(true).build().unwrap().is_match(text);
            assert!(may(text, p), "{p} (there: {there})");
        }
    }

    #[test]
    fn a_mark_says_no_to_nearly_all_that_is_not_there() {
        // (as chance has it, one in a few hundred passes)
        let text = "The quick brown fox jumps over the lazy dog, and then it goes home to sleep.\n".repeat(3);
        let absent = ["elephant", "crocodile", "(zebra|giraffe)", "hippo.*potamus", r"parrot\w+", "[Tt]iger", "(?:lion )+cub", "wombat?s", "^kangaroo", "penguin{2}", "mark_the_bear", "x{3,}yz_owl"];
        let passed: Vec<_> = absent.iter().filter(|p| may(&text, p)).collect();
        assert!(passed.len() < 2, "{passed:?}");
        // three bits for each group, however often it comes
        assert_eq!(mark(text.as_bytes(), &mut Room::default()).len(), mark(&text.as_bytes()[..text.len() / 3], &mut Room::default()).len());
    }

    #[test]
    fn what_says_nothing_of_a_file_needs_none() {
        for p in ["", "ab", ".*", r"\w+", "a|elephant", "[a-z]+", "(elephant)?", "elephant|", r"^\s*$", "("] {
            assert!(Needs::of(&[p.into()]).is_any(), "{p}");
        }
        assert!(!Needs::of(&["elephant".into(), "tiger".into()]).is_any() && Needs::of(&["elephant".into(), "x".into()]).is_any());
        assert!(!Needs::of(&["el[eé]phant".into()]).is_any() && !Needs::of(&["(?:foo|bar)baz".into()]).is_any());
    }
}
