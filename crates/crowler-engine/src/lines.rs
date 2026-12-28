//! Lines in files, for AI assistants and for programs on this computer: what `crowler grep` finds, as data, and so many at a
//! time.

use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use crowler_core::config::real;
use crowler_grep::{Asked, Case, Ignored, May, Show, Which};
use serde::{Deserialize, Serialize};

use crate::assistants::{names, number};
use crate::batch::Unfit;
use crate::engine::Engine;
use crate::open::{placed, short};

/// So many lines or files when it is not said, and at most.
const SOME: usize = 100;
const MOST: usize = 10_000;
/// Lines around each that matches.
const AROUND: u32 = 50;

#[derive(Clone, Copy, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Lines,
    Files,
    Count,
}

/// What is asked for.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Want {
    /// A regular expression, or a text as it stands.
    pub pattern: String,
    pub literal: bool,
    pub ignore_case: bool,
    pub word: bool,
    /// A match may go over several lines.
    pub multiline: bool,
    /// A folder or a file.
    pub path: String,
    #[serde(deserialize_with = "names")]
    pub glob: Vec<String>,
    #[serde(rename = "type", deserialize_with = "names")]
    pub kind: Vec<String>,
    /// Hidden files too, and those that git ignores.
    pub hidden: bool,
    pub ignored: bool,
    pub output: Output,
    #[serde(deserialize_with = "number")]
    pub before: Option<u32>,
    #[serde(deserialize_with = "number")]
    pub after: Option<u32>,
    #[serde(deserialize_with = "number")]
    pub limit: Option<u32>,
    #[serde(deserialize_with = "number")]
    pub skip: Option<u32>,
}

#[derive(Default, Serialize)]
pub struct Found {
    pub files: Vec<InFile>,
    /// There is more than was asked for.
    pub more: bool,
    /// So many files were gone through, and so many not, since they are only in the cloud.
    pub looked_through: usize,
    pub in_cloud: usize,
    /// What could not be read, and why.
    pub wrong: Vec<String>,
}
#[derive(Serialize)]
pub struct InFile {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Line>,
    /// How many lines match.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
}
#[derive(Debug, PartialEq, Serialize)]
pub struct Line {
    pub line: u64,
    pub text: String,
    /// It matches. Others stand around one that does.
    pub matches: bool,
}

/// What there is room for in an answer.
struct Left {
    skip: usize,
    some: usize,
    room: usize,
    /// There was something it had no room for.
    more: bool,
}
impl Left {
    /// One line more, or one file: does it belong into the answer?
    fn next(&mut self, long: usize) -> bool {
        if self.skip > 0 {
            self.skip -= 1;
            return false;
        }
        self.more = self.some == 0 || self.room == 0;
        if !self.more {
            (self.some, self.room) = (self.some - 1, self.room.saturating_sub(long));
        }
        !self.more
    }
}

/// `12:text` for a line that matches, `12-text` for one around it. Between those that do not lie together stands "--".
fn line(printed: &str) -> Option<Line> {
    let n = printed.find(|c: char| !c.is_ascii_digit())?;
    Some(Line { line: printed[..n].parse().ok()?, text: printed[n + 1..].trim_end_matches('\r').into(), matches: printed[n..].starts_with(':') })
}

impl Want {
    /// Looks for it. `may`: only in these files. `widest`: longer lines are cut there. `room`: so many letters at most.
    pub fn find(&self, e: &Engine, at: &Path, may: Option<May>, widest: Option<u64>, room: usize) -> Result<Found> {
        ensure!(!self.pattern.is_empty(), Unfit("Say in `pattern` what to look for.".into()));
        let show = match self.output {
            Output::Lines => Show::Lines,
            Output::Files => Show::Files,
            Output::Count => Show::Count,
        };
        let around = |n: Option<u32>| n.unwrap_or(0).min(AROUND) as usize;
        let a = Asked {
            patterns: vec![self.pattern.clone()],
            fixed: self.literal,
            case: if self.ignore_case { Case::Ignored } else { Case::Minded },
            word: self.word,
            multiline: self.multiline,
            dotall: self.multiline,
            paths: vec![at.into()],
            which: Which { globs: self.glob.clone(), types: self.kind.clone(), hidden: self.hidden, ignored: if self.ignored { Ignored::All } else { Ignored::No }, ..Default::default() },
            show,
            before: around(self.before),
            after: around(self.after),
            numbers: Some(true),
            names: Some(false),
            heading: Some(false),
            color: Some(false),
            widest,
            cut: true,
            ..Default::default()
        };
        let mut left = Left { skip: self.skip.unwrap_or(0) as usize, some: self.limit.map_or(SOME, |n| (n as usize).clamp(1, MOST)), room, more: false };
        let mut files = vec![];
        let mut tell = |p: crowler_grep::Piece| {
            let (path, text) = (p.file.to_path_buf(), String::from_utf8_lossy(p.text));
            if show == Show::Lines {
                let lines: Vec<Line> = text.lines().filter_map(line).filter(|l| left.next(l.text.len() + 8)).collect();
                if !lines.is_empty() {
                    files.push(InFile { path, lines, count: None });
                }
            } else if left.next(path.as_os_str().len()) {
                files.push(InFile { path, lines: vec![], count: text.trim().parse().ok().filter(|_| show == Show::Count) });
            }
            !left.more
        };
        // patterns for files are read from the folder that is gone through
        let from = if at.is_dir() { at } else { at.parent().unwrap_or(at) };
        let done = e.greps().grep(&a, from, may, &mut tell).map_err(|e| Unfit(format!("{e:#}")))?;
        let mut found = Found { files, more: left.more, looked_through: done.files, in_cloud: done.away, wrong: done.wrong };
        if let Some(h) = a.hint().filter(|_| found.files.is_empty()) {
            found.wrong.push(h.into());
        }
        Ok(found)
    }
}

/// For the user's own scripts: in any folder.
pub fn find(e: &Engine, w: &Want) -> Result<Found> {
    let at = placed(&w.path, None).ok_or_else(|| Unfit("Say in `path` which folder to look in, by its whole path or one that begins with ~.".into()))?;
    let at = real(&at).ok_or_else(|| Unfit(format!("There is no file or folder {}.", short(&at))))?;
    w.find(e, &at, None, None, usize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printed_lines_are_told_apart() {
        let l = |line, text: &str, matches| Some(Line { line, text: text.into(), matches });
        assert_eq!((line("12:let a = 3-1;"), line("13-  b: 4\r"), line("7:")), (l(12, "let a = 3-1;", true), l(13, "  b: 4", false), l(7, "", true)));
        assert_eq!((line("--"), line("")), (None, None));
    }
}
