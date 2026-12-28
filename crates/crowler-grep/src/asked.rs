//! What a grep is asked for, and the options of the command line that ask for it. They are those of ripgrep, as far as
//! people and programs use them, so that nobody has to learn others. A few that mean something else to grep, and nothing
//! that fits here to ripgrep, are taken as grep has them, unless it is called in the place of ripgrep.

use std::path::PathBuf;

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Case {
    #[default]
    Minded,
    Ignored,
    /// Minded only when a pattern has a capital letter.
    Smart,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    #[default]
    Lines,
    /// The files that have a match, or those that have none.
    Files,
    Without,
    /// How many lines match in each, or how many matches there are.
    Count,
    Matches,
    /// Nothing: only whether there is one.
    Nothing,
    /// All files that would be gone through.
    All,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Path,
    /// What was changed first comes first.
    Modified,
}

/// What becomes of files that are not text, such as programs and pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoText {
    /// They are left out: a file is gone through until it shows that it is none.
    #[default]
    Out,
    /// It is only said that something matches in them.
    Said,
    /// Their lines are shown as if they were text.
    Shown,
}

/// What decides which files are gone through.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Which {
    /// Only what fits one of these patterns, as in a .gitignore, and nothing that fits one with a "!" before it.
    pub globs: Vec<String>,
    /// The same, where capital letters count as small ones.
    pub any_case: Vec<String>,
    /// Kinds of files as ripgrep names them, such as "rust" and "ts", and those that are left out.
    pub types: Vec<String>,
    pub not_types: Vec<String>,
    /// Hidden files too, those that git ignores, and those behind links.
    pub hidden: bool,
    pub ignored: Ignored,
    pub follow: bool,
    /// So many folders deep at most.
    pub depth: Option<usize>,
}

/// Which files that say what to leave out are not minded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ignored {
    /// All are minded.
    #[default]
    No,
    /// Those of git are not.
    Git,
    All,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    pub patterns: Vec<String>,
    /// The patterns are words as they stand, not regular expressions.
    pub fixed: bool,
    pub case: Case,
    /// A match has to be a whole word, or a whole line.
    pub word: bool,
    pub line: bool,
    /// The lines that do not match.
    pub invert: bool,
    /// A match may go over several lines, and then "." may stand for the end of a line too.
    pub multiline: bool,
    pub dotall: bool,
    /// Where to look, as it was typed. Nothing: in the folder where it is asked.
    pub paths: Vec<PathBuf>,
    pub which: Which,
    pub no_text: NoText,
    /// Files with more bytes are left out.
    pub largest: Option<u64>,

    pub show: Show,
    pub sort: Sort,
    pub backwards: bool,
    /// Lines shown before and after each match, and so many matching lines of a file at most.
    pub before: usize,
    pub after: usize,
    pub most: Option<u64>,
    /// Said when it is known; otherwise as fits the place where it is shown.
    pub numbers: Option<bool>,
    pub names: Option<bool>,
    pub heading: Option<bool>,
    pub color: Option<bool>,
    pub column: bool,
    /// A line for each match.
    pub each: bool,
    pub only: bool,
    pub replace: Option<String>,
    pub trim: bool,
    /// Longer lines are left out, or cut.
    pub widest: Option<u64>,
    pub cut: bool,
    /// A zero instead of what stands behind a path.
    pub zeros: bool,
    /// Nothing is said of files that cannot be read.
    pub hush: bool,
}

/// What the options of a command line ask for.
#[derive(Debug, PartialEq)]
pub enum Said {
    Grep(Box<Asked>),
    Help,
    Version,
    /// Which kinds of files there are for -t.
    Kinds,
}

const PCRE: &str = "Patterns that look around or back (-P) are not among those that crowler grep knows. Use grep -P or rg -P for them.";

impl Asked {
    /// `as_rg`: it is called in the place of ripgrep, so everything means what it means there.
    pub fn read(args: impl IntoIterator<Item = String>, as_rg: bool) -> Result<Said> {
        let mut a = Asked::default();
        let mut args = args.into_iter();
        let (mut rest, mut found, mut any_pattern, mut bare) = (vec![], false, false, 0);
        while let Some(arg) = args.next() {
            if arg == "--" {
                rest.extend(args);
                break;
            }
            if let Some(long) = arg.strip_prefix("--") {
                let (name, mut with) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v.to_string())));
                let mut value = || with.take().or_else(|| args.next()).with_context(|| format!("--{name} needs a value."));
                match name {
                    "help" => return Ok(Said::Help),
                    "version" => return Ok(Said::Version),
                    "type-list" => return Ok(Said::Kinds),
                    "no-messages" => a.hush = true,
                    "replace" => a.replace = Some(value()?),
                    "follow" => a.which.follow = true,
                    "binary" => a.no_text = NoText::Said,
                    "include" => a.which.globs.push(value()?),
                    "exclude" => a.which.globs.push(format!("!{}", value()?)),
                    "exclude-dir" => a.which.globs.push(format!("!{}/", value()?.trim_end_matches('/'))),
                    "iglob" => a.which.any_case.push(value()?),
                    "files" => (a.show, found) = (Show::All, true),
                    "files-without-match" => a.show = Show::Without,
                    "count-matches" => a.show = Show::Matches,
                    "multiline-dotall" => a.dotall = true,
                    "max-columns-preview" => a.cut = true,
                    "trim" => a.trim = true,
                    "column" => (a.column, a.numbers) = (true, a.numbers.or(Some(true))),
                    "vimgrep" => (a.each, a.column, a.numbers, a.names) = (true, true, Some(true), Some(true)),
                    "heading" => a.heading = Some(true),
                    "no-heading" => a.heading = Some(false),
                    "color" | "colour" => {
                        a.color = match value()?.as_str() {
                            "always" | "ansi" => Some(true),
                            "never" => Some(false),
                            _ => None,
                        }
                    }
                    "sort" | "sortr" => {
                        a.backwards = name == "sortr";
                        a.sort = match value()?.as_str() {
                            "path" | "none" => Sort::Path,
                            "modified" => Sort::Modified,
                            other => bail!("--{name} {other}: crowler grep puts files in order by path or by modified."),
                        }
                    }
                    "max-filesize" => a.largest = Some(size(&value()?)?),
                    "no-ignore" => a.which.ignored = Ignored::All,
                    "no-ignore-vcs" => a.which.ignored = if a.which.ignored == Ignored::All { Ignored::All } else { Ignored::Git },
                    "threads" => _ = value()?,
                    // it goes through folders anyway, never through a file in memory, and has no settings of its own
                    "recursive" | "dereference-recursive" | "extended-regexp" | "no-config" | "no-mmap" | "mmap" | "line-buffered" | "block-buffered" | "no-pcre2" | "no-hidden" | "no-fixed-strings" | "no-column" | "no-follow" => {}
                    "pcre2" | "perl-regexp" | "auto-hybrid-regex" => bail!(PCRE),
                    _ => {
                        let short = SHORT.iter().find(|(_, l)| *l == name).map(|s| s.0).with_context(|| format!("crowler grep does not know --{name}. It takes the options of ripgrep that are used most: see crowler grep --help."))?;
                        if takes(short, as_rg) { a.with(short, value()?, &mut any_pattern)? } else { a.on(short, &mut bare)? }
                    }
                }
                ensure!(with.is_none(), "--{name} takes no value.");
                continue;
            }
            if arg.len() < 2 || !arg.starts_with('-') {
                rest.push(arg);
                continue;
            }
            // several in one, the last of them maybe with its value
            for (i, c) in arg[1..].char_indices() {
                match c {
                    'h' if as_rg => return Ok(Said::Help),
                    'V' => return Ok(Said::Version),
                    'r' if as_rg => {}
                    's' if !as_rg => {
                        a.hush = true;
                        continue;
                    }
                    'r' | 'R' | 'E' | 'G' | 'I' if !as_rg => continue,
                    'h' => {
                        a.names = Some(false);
                        continue;
                    }
                    'L' => {
                        if as_rg { a.which.follow = true } else { a.show = Show::Without }
                        continue;
                    }
                    'P' => bail!(PCRE),
                    _ => {}
                }
                ensure!(SHORT.iter().any(|s| s.0 == c) || as_rg && c == 'r', "crowler grep does not know -{c}. It takes the options of ripgrep that are used most: see crowler grep --help.");
                if !takes(c, as_rg) {
                    a.on(c, &mut bare)?;
                    continue;
                }
                let behind = &arg[1 + i + c.len_utf8()..];
                let value = if behind.is_empty() { args.next().with_context(|| format!("-{c} needs a value."))? } else { behind.strip_prefix('=').unwrap_or(behind).to_string() };
                a.with(c, value, &mut any_pattern)?;
                break;
            }
        }
        let mut rest = rest.into_iter();
        if !any_pattern && !found {
            a.patterns.push(rest.next().context("Say what to look for: crowler grep PATTERN [FOLDER]")?);
        }
        a.paths = rest.map(PathBuf::from).collect();
        if a.line {
            a.word = false;
        }
        Ok(Said::Grep(Box::new(a)))
    }

    fn on(&mut self, c: char, bare: &mut u8) -> Result<()> {
        match c {
            'F' => self.fixed = true,
            'i' => self.case = Case::Ignored,
            's' => self.case = Case::Minded,
            'S' => self.case = Case::Smart,
            'w' => self.word = true,
            'x' => self.line = true,
            'v' => self.invert = true,
            'U' => self.multiline = true,
            'a' => self.no_text = NoText::Shown,
            '.' => self.which.hidden = true,
            'c' => self.show = Show::Count,
            'l' => self.show = Show::Files,
            'q' => self.show = Show::Nothing,
            'n' => self.numbers = Some(true),
            'N' => self.numbers = Some(false),
            'H' => self.names = Some(true),
            'I' => self.names = Some(false),
            'o' => self.only = true,
            '0' => self.zeros = true,
            'p' => (self.color, self.heading, self.numbers) = (Some(true), Some(true), Some(true)),
            'u' => {
                *bare += 1;
                match bare {
                    1 => self.which.ignored = Ignored::All,
                    2 => self.which.hidden = true,
                    _ => self.no_text = NoText::Said,
                }
            }
            _ => bail!("crowler grep does not know -{c}."),
        }
        Ok(())
    }
    fn with(&mut self, c: char, v: String, any_pattern: &mut bool) -> Result<()> {
        let number = || v.parse::<usize>().with_context(|| format!("-{c} needs a number, not “{v}”."));
        match c {
            'e' => {
                *any_pattern = true;
                self.patterns.push(v);
            }
            'f' => {
                *any_pattern = true;
                let all = std::fs::read_to_string(&v).with_context(|| format!("The patterns in {v} cannot be read."))?;
                self.patterns.extend(all.lines().map(String::from));
            }
            'A' => self.after = number()?,
            'B' => self.before = number()?,
            'C' => (self.before, self.after) = (number()?, number()?),
            'm' => self.most = Some(number()? as u64),
            'd' => self.which.depth = Some(number()?),
            'M' => self.widest = Some(number()? as u64).filter(|n| *n > 0),
            'g' => self.which.globs.push(v),
            't' => self.which.types.push(v),
            'T' => self.which.not_types.push(v),
            'r' => self.replace = Some(v),
            'j' => {}
            'E' => ensure!(matches!(v.as_str(), "auto" | "utf-8" | "utf8" | "none"), "crowler grep reads UTF-8 and UTF-16, not {v}."),
            _ => bail!("crowler grep does not know -{c}."),
        }
        Ok(())
    }

    /// What was meant, when nothing was found and a pattern looks as if it was written for grep.
    pub fn hint(&self) -> Option<&'static str> {
        let or = |p: &String| p.contains("\\|") && !p.contains("\\|\\|");
        (!self.fixed && self.patterns.iter().any(or)).then_some("Nothing matches. Here “\\|” means the sign | itself: to look for one thing or another, write one|other.")
    }
}

/// Options with a letter, and their long names.
const SHORT: &[(char, &str)] = &[
    ('e', "regexp"),
    ('f', "file"),
    ('F', "fixed-strings"),
    ('i', "ignore-case"),
    ('s', "case-sensitive"),
    ('S', "smart-case"),
    ('w', "word-regexp"),
    ('x', "line-regexp"),
    ('v', "invert-match"),
    ('U', "multiline"),
    ('a', "text"),
    ('.', "hidden"),
    ('c', "count"),
    ('l', "files-with-matches"),
    ('q', "quiet"),
    ('q', "silent"),
    ('n', "line-number"),
    ('N', "no-line-number"),
    ('H', "with-filename"),
    ('I', "no-filename"),
    ('o', "only-matching"),
    ('0', "null"),
    ('p', "pretty"),
    ('u', "unrestricted"),
    ('A', "after-context"),
    ('B', "before-context"),
    ('C', "context"),
    ('m', "max-count"),
    ('d', "max-depth"),
    ('d', "maxdepth"),
    ('M', "max-columns"),
    ('g', "glob"),
    ('t', "type"),
    ('T', "type-not"),
    ('j', "threads"),
    ('E', "encoding"),
];
fn takes(c: char, as_rg: bool) -> bool {
    "efABCmdMgtTjE".contains(c) || as_rg && c == 'r'
}

/// "10M" in bytes.
fn size(s: &str) -> Result<u64> {
    let (n, by) = match s.char_indices().next_back() {
        Some((i, 'K' | 'k')) => (&s[..i], 1 << 10),
        Some((i, 'M' | 'm')) => (&s[..i], 1 << 20),
        Some((i, 'G' | 'g')) => (&s[..i], 1 << 30),
        _ => (s, 1),
    };
    n.parse::<u64>().ok().and_then(|n| n.checked_mul(by)).with_context(|| format!("“{s}” is not a size. Write it as 500K or 10M."))
}

pub const HELP: &str = "Finds lines in files, as ripgrep does. From the second time on in a folder it is much quicker.

  crowler grep PATTERN [PATH...]    in the folder you are in, or in these

What git ignores, hidden files and files that are not text are left out. The options are those of ripgrep:
  -i, -S               capital letters do not count, or only when the pattern has one
  -w, -x               only whole words, or whole lines
  -F                   the pattern is a text as it stands, not a regular expression
  -e PATTERN, -f FILE  one of several patterns, or those in a file
  -v                   the lines that do not match
  -U                   a match may go over several lines (with --multiline-dotall “.” does too)
  -g '*.ts', -g '!x/'  only files like this, or none like this; -t rust, -T js by kind; -d N folders deep at most
  -., --no-ignore, -u  hidden files too, what git ignores too; -uu both; --follow links too; -a files that are no text
  -l, --files-without-match, -c, --count-matches, -q, --files
                       show files, counts, nothing, or the files that would be gone through, instead of lines
  -n, -N, -H, -h       with or without the numbers of lines and the names of files
  -A N, -B N, -C N     so many lines after, before or around each match; -m N matches in each file at most
  -o, --replace TEXT   only what matches, or that instead of it
  -M N, --trim, --column, --vimgrep, --heading, --color WHEN, --sort path|modified, -0, --max-filesize 1M, --type-list
As in grep, -r, -E and -I may be there and change nothing, -L shows the files without a match, -s says nothing of files that
cannot be read, and --include, --exclude and --exclude-dir say which files. Called by the name rg, all of these mean what they
do to ripgrep, and so does -h.

It ends with 0 when something was found, 1 when nothing was, and 2 when something went wrong.";

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &str, as_rg: bool) -> Asked {
        match Asked::read(s.split_whitespace().map(String::from), as_rg) {
            Ok(Said::Grep(a)) => *a,
            other => panic!("{s}: {other:?}"),
        }
    }
    fn wrong(s: &str) -> String {
        Asked::read(s.split_whitespace().map(String::from), false).unwrap_err().to_string()
    }
    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_are_those_of_ripgrep() {
        let a = read("-nC3 -i -g *.ts --glob=!dist/ -t rust foo src lib", false);
        assert_eq!((a.patterns, a.paths), (strings(&["foo"]), vec!["src".into(), "lib".into()]));
        assert_eq!((a.numbers, a.before, a.after, a.case), (Some(true), 3, 3, Case::Ignored));
        assert_eq!((a.which.globs, a.which.types), (strings(&["*.ts", "!dist/"]), strings(&["rust"])));
        let a = read("--hidden --max-columns 500 -U --multiline-dotall -l -e a -eb -- -c", true);
        assert_eq!((a.patterns, a.paths, a.show), (strings(&["a", "b"]), vec!["-c".into()], Show::Files));
        assert_eq!((a.which.hidden, a.widest, a.multiline, a.dotall), (true, Some(500), true, true));
        assert_eq!(read("-uu x", true).which, Which { hidden: true, ignored: Ignored::All, ..Which::default() });
        assert_eq!((read("--files -g *.md", true).show, read("--sortr modified x", true).backwards), (Show::All, true));
        assert_eq!((read("--max-filesize 2M x", true).largest, read("-m1 x", true).most), (Some(2 << 20), Some(1)));
    }

    #[test]
    fn what_people_type_for_grep_works_too() {
        let a = read("-rnE foo|bar --include=*.py --exclude-dir=node_modules/ .", false);
        assert_eq!((a.patterns, a.replace, a.numbers), (strings(&["foo|bar"]), None, Some(true)));
        assert_eq!(a.which.globs, strings(&["*.py", "!node_modules/"]));
        assert_eq!((read("-rL x", false).show, read("-L x", true).which.follow), (Show::Without, true));
        assert_eq!((read("-rh x", false).names, read("-rX x", true).replace), (Some(false), Some("X".into())));
        assert_eq!((Asked::read(strings(&["-h"]), true).unwrap(), Asked::read(strings(&["-nV"]), true).unwrap(), Asked::read(strings(&["--type-list"]), false).unwrap()), (Said::Help, Said::Version, Said::Kinds));
        assert_eq!((read("-rs x", false).hush, read("--no-messages x", true).hush, read("-s x", true).hush), (true, true, false));
        assert!(read(r"foo\|bar", false).hint().is_some() && read(r"a\|\|b", false).hint().is_none() && read(r"-F foo\|bar", false).hint().is_none());
    }

    #[test]
    fn it_says_what_it_does_not_know() {
        for (said, about) in [("-P x", "look around"), ("--json x", "--json"), ("-Z x", "-Z"), ("", "Say what to look for"), ("-A", "needs a value"), ("-A x y", "number"), ("--max-filesize big x", "size"), ("--trim=yes x", "no value")] {
            assert!(wrong(said).contains(about), "{said}: {}", wrong(said));
        }
    }
}
