//! Looks at one file and writes down what is found in it, with the searcher and the printer of ripgrep, set up as
//! ripgrep does it. So what comes out is the same, to the letter.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result};
use grep_printer::{ColorSpecs, Standard, StandardBuilder, Summary, SummaryBuilder, SummaryKind};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, MmapChoice, Searcher, SearcherBuilder};
use termcolor::{Ansi, Buffer, NoColor, WriteColor};

use crate::asked::{Asked, Case, NoText, Show};
use crate::kept::Told;
use crate::list::{JUST_NOW, State, state};
use crate::marks::{Needs, Room, mark};

/// Larger files are gone through without holding them in memory, each time: no mark is made of them.
const LARGE: u64 = 64 << 20;
/// With a zero in so many bytes at the beginning the searcher takes a file for no text, and finds nothing in it.
const FIRST: usize = 1 << 16;

/// What is asked for, made ready.
pub struct Ready {
    matcher: RegexMatcher,
    searcher: SearcherBuilder,
    lines: StandardBuilder,
    sums: Option<SummaryBuilder>,
    color: bool,
    /// What a file has to have, and how far it is gone through: marks that tell of less are of no use.
    pub needs: Needs,
    pub far: Told,
}

/// What came of a file.
#[derive(Default)]
pub struct Seen {
    pub out: Vec<u8>,
    pub matched: bool,
    /// Its mark, made on the way, and the state it was read in.
    pub mark: Option<(State, Told, Vec<u8>)>,
    pub wrong: Option<String>,
}

/// What a thread needs again and again.
pub struct Desk {
    searcher: Searcher,
    text: Vec<u8>,
    room: Room,
}

impl Ready {
    pub fn new(a: &Asked) -> Result<Ready> {
        let mut m = RegexMatcherBuilder::new();
        m.multi_line(true).unicode(true).octal(false).fixed_strings(a.fixed).word(a.word).whole_line(a.line);
        match a.case {
            Case::Minded => m.case_insensitive(false),
            Case::Ignored => m.case_insensitive(true),
            Case::Smart => m.case_smart(true),
        };
        if a.multiline {
            m.dot_matches_new_line(a.dotall);
        } else {
            m.line_terminator(Some(b'\n')).dot_matches_new_line(false);
        }
        if a.no_text != NoText::Shown {
            m.ban_byte(Some(0));
        }
        let matcher = m.build_many(&a.patterns).map_err(|e| anyhow::anyhow!("{e}")).context("This is not a pattern that can be looked for")?;
        let mut s = SearcherBuilder::new();
        s.max_matches(a.most).invert_match(a.invert).line_number(a.numbers.unwrap_or(false)).multi_line(a.multiline).memory_map(MmapChoice::never());
        s.before_context(a.before).after_context(a.after).binary_detection(match a.no_text {
            NoText::Out => BinaryDetection::quit(0),
            NoText::Said => BinaryDetection::convert(0),
            NoText::Shown => BinaryDetection::none(),
        });
        let names = a.names.unwrap_or(true);
        let colors = if a.color == Some(true) { ColorSpecs::default_with_color() } else { ColorSpecs::default() };
        let mut lines = StandardBuilder::new();
        lines.color_specs(colors.clone()).column(a.column).heading(a.heading.unwrap_or(false)).max_columns(a.widest).max_columns_preview(a.cut).only_matching(a.only).path(names);
        lines.per_match_one_line(true).per_match(a.each).replacement(a.replace.clone().map(Into::into)).trim_ascii(a.trim).path_terminator(a.zeros.then_some(0));
        let kind = match a.show {
            Show::Files => Some(SummaryKind::PathWithMatch),
            Show::Without => Some(SummaryKind::PathWithoutMatch),
            Show::Count if a.only => Some(SummaryKind::CountMatches),
            Show::Count => Some(SummaryKind::Count),
            Show::Matches => Some(SummaryKind::CountMatches),
            Show::Nothing => Some(SummaryKind::QuietWithMatch),
            Show::Lines | Show::All => None,
        };
        let sums = kind.map(|k| {
            let mut s = SummaryBuilder::new();
            s.kind(k).color_specs(colors).path(names).exclude_zero(true).path_terminator(a.zeros.then_some(0));
            s
        });
        // a line that does not match may be anywhere
        let needs = if a.invert { Needs::any() } else { Needs::of(&if a.fixed { a.patterns.iter().map(|p| regex_syntax::escape(p)).collect() } else { a.patterns.clone() }) };
        Ok(Ready { matcher, searcher: s, lines, sums, color: a.color == Some(true), needs, far: if a.no_text != NoText::Out { Told::All } else if a.multiline { Told::Nothing } else { Told::ToZero } })
    }

    pub fn desk(&self) -> Desk {
        Desk { searcher: self.searcher.build(), text: vec![], room: Room::default() }
    }

    /// Looks through a file that was named itself: then it is gone through to its end, whatever is in it.
    pub fn file(&self, path: &Path, shown: &Path) -> Seen {
        self.seen(shown, |to| to.search_file(&mut self.to_the_end(), path))
    }
    /// The same for what is handed in. What is found is told as it comes, until nobody wants more. Says whether there was
    /// something, and what went wrong.
    pub fn handed(&self, from: impl Read, tell: &mut dyn FnMut(&[u8]) -> bool) -> (bool, Option<String>) {
        let tell = Tell(tell);
        let to: Box<dyn WriteColor + '_> = if self.color { Box::new(Ansi::new(tell)) } else { Box::new(NoColor::new(tell)) };
        let (_, matched, wrong) = self.with(Path::new("<stdin>"), to, |to| to.search(&mut self.to_the_end(), from));
        (matched, wrong)
    }
    fn to_the_end(&self) -> Searcher {
        let mut s = self.searcher.build();
        if s.binary_detection().quit_byte().is_some() {
            s.set_binary_detection(BinaryDetection::convert(0));
        }
        s
    }

    /// Looks through a file on the way, and marks it, unless its mark in the state it has is `known`.
    pub fn found(&self, path: &Path, shown: &Path, known: impl Fn(State) -> bool, desk: &mut Desk) -> Seen {
        let asked = SystemTime::now();
        let mut read = || -> io::Result<Option<(State, Option<usize>)>> {
            let mut f = File::open(path)?;
            let m = f.metadata()?;
            desk.text.clear();
            if m.len() > LARGE {
                return Ok(None);
            }
            // one byte more, so that the end shows without another round
            desk.text.reserve(m.len() as usize + 1);
            let mut zero = None;
            loop {
                let from = desk.text.len();
                let n = (&mut f).take(if from == 0 { FIRST as u64 } else { LARGE }).read_to_end(&mut desk.text)?;
                zero = zero.or(memchr::memchr(0, &desk.text[from..]).map(|i| from + i));
                if n == 0 || zero.is_some_and(|z| told(&desk.text, z) <= self.far) && !wide(&desk.text) || desk.text.len() as u64 > LARGE {
                    break;
                }
            }
            Ok(Some((state(&m, asked), zero)))
        };
        match read() {
            Err(e) => Seen { wrong: Some(format!("{}: {e}", shown.display())), ..Seen::default() },
            Ok(None) => self.seen(shown, |to| to.search_file(&mut desk.searcher, path)),
            Ok(Some((state, zero))) => {
                let mut seen = self.seen(shown, |to| to.search(&mut desk.searcher, &desk.text[..]));
                if state != JUST_NOW && !wide(&desk.text) && !known(state) {
                    let told = zero.map_or(Told::All, |z| told(&desk.text, z));
                    let bits = if told == Told::Nothing { vec![] } else { mark(&desk.text[..zero.unwrap_or(desk.text.len())], &mut desk.room) };
                    seen.mark = Some((state, told, bits));
                }
                seen
            }
        }
    }

    /// What is said of a file that holds nothing of what is looked for, without a look.
    pub fn nothing(&self, shown: &Path, desk: &mut Desk) -> Seen {
        self.seen(shown, |to| to.search(&mut desk.searcher, &b""[..]))
    }

    fn seen(&self, shown: &Path, look: impl FnOnce(&mut Printer<Buffer>) -> io::Result<()>) -> Seen {
        let (out, matched, wrong) = self.with(shown, if self.color { Buffer::ansi() } else { Buffer::no_color() }, look);
        Seen { out: out.into_inner(), matched, mark: None, wrong }
    }
    fn with<W: WriteColor>(&self, shown: &Path, to: W, look: impl FnOnce(&mut Printer<W>) -> io::Result<()>) -> (W, bool, Option<String>) {
        let mut p = Printer { matcher: &self.matcher, shown, matched: false, to: match &self.sums {
            Some(s) => To::Sums(s.build(to)),
            None => To::Lines(self.lines.build(to)),
        } };
        let wrong = look(&mut p).err().map(|e| format!("{}: {e}", shown.display()));
        let matched = p.matched;
        let out = match p.to {
            To::Lines(p) => p.into_inner(),
            To::Sums(p) => p.into_inner(),
        };
        (out, matched, wrong)
    }
}
/// Hands on what is written.
struct Tell<'a>(&'a mut dyn FnMut(&[u8]) -> bool);
impl Write for Tell<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if (self.0)(b) { Ok(b.len()) } else { Err(ErrorKind::BrokenPipe.into()) }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Text of two bytes a letter. It is turned into other text before it is looked at.
fn wide(text: &[u8]) -> bool {
    text.starts_with(&[0xFF, 0xFE]) || text.starts_with(&[0xFE, 0xFF])
}
/// What is told of a file with its first zero there. (The searcher takes the first three letters by themselves, to see how
/// the text is written, and a line that ends in them is gone through before the zero shows.)
fn told(text: &[u8], zero: usize) -> Told {
    if zero < FIRST && !text[..zero.min(3)].contains(&b'\n') { Told::Nothing } else { Told::ToZero }
}

enum To<W: WriteColor> {
    Lines(Standard<W>),
    Sums(Summary<W>),
}
struct Printer<'a, W: WriteColor> {
    matcher: &'a RegexMatcher,
    shown: &'a Path,
    matched: bool,
    to: To<W>,
}
impl<W: WriteColor> Printer<'_, W> {
    fn search_file(&mut self, s: &mut Searcher, path: &Path) -> io::Result<()> {
        self.matched = match &mut self.to {
            To::Lines(p) => {
                let mut sink = p.sink_with_path(self.matcher, self.shown);
                s.search_path(self.matcher, path, &mut sink)?;
                sink.has_match()
            }
            To::Sums(p) => {
                let mut sink = p.sink_with_path(self.matcher, self.shown);
                s.search_path(self.matcher, path, &mut sink)?;
                sink.has_match()
            }
        };
        Ok(())
    }
    fn search(&mut self, s: &mut Searcher, text: impl Read) -> io::Result<()> {
        self.matched = match &mut self.to {
            To::Lines(p) => {
                let mut sink = p.sink_with_path(self.matcher, self.shown);
                s.search_reader(self.matcher, text, &mut sink)?;
                sink.has_match()
            }
            To::Sums(p) => {
                let mut sink = p.sink_with_path(self.matcher, self.shown);
                s.search_reader(self.matcher, text, &mut sink)?;
                sink.has_match()
            }
        };
        Ok(())
    }
}
