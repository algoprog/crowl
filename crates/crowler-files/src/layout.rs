//! A page read as a person would: letters become lines, lines columns, and these become paragraphs, headings, lists and
//! tables. A PDF says of all that only where each letter stands and how large it is.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crowler_core::Part;

use crate::picture;
use crate::text::Sections;

/// Part of a page, from its top left corner as it is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Area {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Area {
    fn wide(&self) -> f32 {
        self.x1 - self.x0
    }
    fn high(&self) -> f32 {
        self.y1 - self.y0
    }
    fn mid(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
    pub fn with(self, o: Area) -> Area {
        Area { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
    fn holds(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x0 && x <= self.x1 && y >= self.y0 && y <= self.y1
    }
    fn all(of: impl IntoIterator<Item = Area>) -> Area {
        of.into_iter().reduce(Area::with).unwrap_or_default()
    }
}

/// A letter: where it begins and ends, the line it stands on, and the size of its font.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Letter {
    pub c: char,
    pub x0: f32,
    pub x1: f32,
    pub base: f32,
    pub size: f32,
    pub bold: bool,
}

#[derive(Clone, Debug)]
struct Word {
    x0: f32,
    x1: f32,
    text: String,
}

/// Words side by side, with no more than a space between them.
#[derive(Clone, Debug)]
pub(crate) struct Line {
    words: Vec<Word>,
    area: Area,
    base: f32,
    size: f32,
    letters: u32,
    bold: u32,
    /// Whether its last letter is bold.
    ends_bold: bool,
}

/// At the end of a line: its last word goes on in the next one.
const CUT: char = '\u{2}';

pub(crate) fn is_hyphen(c: char) -> bool {
    matches!(c, '-' | '\u{ad}' | '\u{2010}' | '¬')
}

/// Whether the last word of a line goes on in the next one, by its hyphen.
pub(crate) fn ends_cut(line: &str) -> bool {
    let mut back = line.chars().rev();
    back.next().is_some_and(is_hyphen) && back.next().is_some_and(char::is_alphabetic)
}

/// Puts a piece of text after another, with a space between: none after a cut word, and none between the signs of
/// Chinese and Japanese.
fn add(to: &mut String, piece: &str) {
    if !(to.is_empty() || to.ends_with(CUT) || to.ends_with(is_sign) && piece.starts_with(is_sign)) {
        to.push(' ');
    }
    to.push_str(piece);
}

impl Line {
    fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
    fn is_bold(&self) -> bool {
        // a bold word before a sentence does not make the line one
        self.bold * 100 >= self.letters * 93 && self.ends_bold
    }
    fn is_capitals(&self) -> bool {
        self.letters > 7 && self.words.iter().any(|w| w.text.contains(char::is_uppercase)) && !self.words.iter().any(|w| w.text.contains(char::is_lowercase))
    }
    /// Another one to the right of it.
    fn append(&mut self, mut o: Line) {
        let near = o.area.x0 - self.area.x1 < 0.14 * self.size.min(o.size);
        if near && let (Some(a), false) = (self.words.last_mut(), o.words.is_empty()) {
            let b = o.words.remove(0);
            a.text.push_str(&b.text);
            a.x1 = b.x1;
        }
        self.words.append(&mut o.words);
        if o.letters > self.letters {
            (self.size, self.base) = (o.size, o.base);
        }
        (self.letters, self.bold, self.ends_bold, self.area) = (self.letters + o.letters, self.bold + o.bold, o.ends_bold, self.area.with(o.area));
    }
}

/// Puts letters together to lines, in the order the file gives them.
#[derive(Default)]
pub(crate) struct Lines {
    all: Vec<Line>,
    cur: Vec<(Letter, bool)>,
    space: bool,
    /// Upright lines on the page: words on both sides of one are in two cells.
    walls: Vec<Area>,
}

/// Space after which a new piece of a line begins, and space over which two pieces are still one line when nothing
/// speaks against it: in parts of their size.
const WIDE: f32 = 0.6;
const WIDEST: f32 = 1.3;

impl Lines {
    pub fn new(rules: &[Area]) -> Lines {
        Lines { walls: rules.iter().filter(|r| r.high() > 2.0 * r.wide() && r.high() > 5.0).copied().collect(), ..Default::default() }
    }

    fn wall(&self, from: f32, to: f32, base: f32, size: f32) -> bool {
        to - from > 0.05 * size && self.walls.iter().any(|w| w.x0 >= from - 0.5 && w.x1 <= to + 0.5 && w.y0 < base - 0.3 * size && w.y1 > base - 0.4 * size)
    }

    pub fn space(&mut self) {
        self.space = true;
    }

    pub fn letter(&mut self, l: Letter) {
        let mut space = std::mem::take(&mut self.space);
        if let Some((p, _)) = self.cur.last() {
            let em = p.size.max(l.size);
            let gap = l.x0 - p.x1;
            let off = (l.base - p.base).abs();
            // a small one above or below its line, and back
            let small = off < 0.7 * em && gap < 0.4 * em && (l.size < p.size * 0.86 || p.size < l.size * 0.86 || self.cur.iter().rev().take(12).any(|(q, _)| (q.base - l.base).abs() < 0.1 * em && (q.size - l.size).abs() < 0.1 * em));
            if gap > -0.7 * em && gap < WIDE * em && (off < 0.18 * em || small) && !self.wall(p.x1, l.x0, l.base, em) {
                space |= gap > if is_right_to_left(l.c) { 0.45 } else { 0.33 } * em && !is_wide(l.c);
                self.cur.push((l, space));
                return;
            }
        }
        self.end(false);
        self.cur.push((l, false));
    }

    /// The end of a line, as the file tells it.
    pub fn end(&mut self, cut: bool) {
        self.space = false;
        let cur = std::mem::take(&mut self.cur);
        if cur.is_empty() {
            return;
        }
        // the size and the place of most of them
        let mut of: Vec<(f32, f32, u32)> = vec![];
        for (l, _) in &cur {
            match of.iter_mut().find(|o| (o.0 - l.size).abs() < 0.06 * l.size && (o.1 - l.base).abs() < 0.12 * l.size) {
                Some(o) => o.2 += 1,
                None => of.push((l.size, l.base, 1)),
            }
        }
        let (size, base, _) = of.into_iter().max_by_key(|o| o.2).unwrap_or_default();
        let mut words: Vec<Word> = vec![];
        let (mut letters, mut bold) = (0, 0);
        for (l, space) in &cur {
            if words.is_empty() || *space {
                words.push(Word { x0: l.x0, x1: l.x1, text: String::new() });
            }
            if let Some(w) = words.last_mut() {
                w.text.push(l.c);
                (w.x0, w.x1) = (w.x0.min(l.x0), w.x1.max(l.x1));
            }
            letters += 1;
            bold += l.bold as u32;
        }
        spaced(&mut words);
        if let (true, Some(w)) = (cut, words.last_mut()) {
            w.text.push(CUT);
        }
        let (x0, x1) = words.iter().fold((f32::MAX, f32::MIN), |a, w| (a.0.min(w.x0), a.1.max(w.x1)));
        self.all.push(Line { words, area: Area { x0, x1, y0: base - 0.78 * size, y1: base + 0.22 * size }, base, size, letters, bold, ends_bold: cur.last().is_some_and(|l| l.0.bold) });
    }

    /// Only the words of each line.
    pub fn texts(self) -> Vec<String> {
        self.done().iter().map(|l| l.text().replace(CUT, "-")).collect()
    }

    /// All lines, those that only came in pieces put together.
    pub fn done(mut self) -> Vec<Line> {
        self.end(false);
        let mut all = std::mem::take(&mut self.all);
        if all.len() > 6000 {
            // a map or a drawing made of letters
            return all;
        }
        // small numbers beside a word
        let small: Vec<usize> = (0..all.len()).filter(|&i| all[i].letters <= 4).collect();
        let mut gone = vec![false; all.len()];
        for i in small {
            let (a, size) = (all[i].area, all[i].size);
            let host = (0..all.len()).find(|&j| {
                let h = &all[j];
                j != i && !gone[j] && size < h.size * 0.8 && (all[i].base - h.base).abs() < 0.7 * h.size && a.x0 - h.area.x1 > -0.2 * h.size && a.x0 - h.area.x1 < 0.25 * h.size && (all[i].base - h.base).abs() > 0.1 * h.size
            });
            if let Some(j) = host {
                let l = all[i].clone();
                all[j].append(l);
                gone[i] = true;
            }
        }
        let mut left = gone.iter();
        all.retain(|_| !left.next().copied().unwrap_or(false));
        let mut out: Vec<Line> = vec![];
        let begins: Vec<(f32, f32)> = all.iter().map(|l| (l.area.x0, l.base)).collect();
        // where a column begins, others begin above and below
        let edge = |l: &Line| begins.iter().filter(|b| (b.0 - l.area.x0).abs() < 0.15 * l.size && (b.1 - l.base).abs() > 0.5 * l.size && (b.1 - l.base).abs() < 30.0 * l.size).count() >= 3;
        for row in rows(all) {
            let from = out.len();
            for l in row {
                match out[from..].last_mut() {
                    Some(p) if one_line(p, &l) && !self.wall(p.area.x1, l.area.x0, l.base, l.size) && (l.area.x0 - p.area.x1 < 0.4 * l.size || !edge(&l)) => p.append(l),
                    _ => out.push(l),
                }
            }
        }
        out.iter_mut().for_each(|l| {
            spaced(&mut l.words);
            without_leaders(l);
        });
        out.retain(|l| !l.words.is_empty());
        unspaced(&mut out);
        big_first_letters(&mut out);
        // not every hyphen at the end of a line is told as such, and in a picture none is
        for w in out.iter_mut().filter_map(|l| l.words.last_mut()).filter(|w| ends_cut(&w.text)) {
            w.text.pop();
            w.text.push(CUT);
        }
        out
    }
}

/// Takes away the dots that lead from a name to its number.
fn without_leaders(l: &mut Line) {
    let dots = |w: &Word| w.text.len() - w.text.trim_end_matches(['.', '…', '_']).len();
    if !l.words.iter().any(|w| dots(w) > 3) {
        return;
    }
    for w in &mut l.words {
        let n = dots(w);
        if n > 3 {
            // the letters that stay take the part of the width they had
            let all = w.text.chars().count() as f32;
            w.text.truncate(w.text.len() - n);
            w.x1 = w.x0 + (w.x1 - w.x0) * w.text.chars().count() as f32 / all;
        }
    }
    l.words.retain(|w| !w.text.chars().all(|c| matches!(c, '.' | '…' | '_')));
    (l.area.x0, l.area.x1) = l.words.iter().fold((f32::MAX, f32::MIN), |a, w| (a.0.min(w.x0), a.1.max(w.x1)));
}

/// Titles written with space between all their letters: the words are where there is more of it.
fn spaced(words: &mut Vec<Word>) {
    let single = words.iter().filter(|w| w.text.chars().count() == 1).count();
    if single < 4 || single * 10 < words.len() * 8 {
        return;
    }
    let mut gaps: Vec<f32> = words.windows(2).map(|w| w[1].x0 - w[0].x1).collect();
    gaps.sort_by(f32::total_cmp);
    let most = gaps[gaps.len() / 2].max(0.5) * 1.6;
    let mut out: Vec<Word> = vec![];
    for w in words.drain(..) {
        match out.last_mut() {
            Some(p) if w.x0 - p.x1 <= most => {
                p.text.push_str(&w.text);
                p.x1 = w.x1;
            }
            _ => out.push(w),
        }
    }
    *words = out;
}

/// Readers of scans put spaces between the signs of Chinese and Japanese, which have none. Few of them are meant.
fn unspaced(lines: &mut [Line]) {
    let signs = |a: &Word, b: &Word| a.text.ends_with(is_sign) && b.text.starts_with(is_sign);
    let gaps = lines.iter().flat_map(|l| l.words.windows(2)).filter(|w| signs(&w[0], &w[1])).count();
    if gaps * 12 <= lines.iter().flat_map(|l| &l.words).flat_map(|w| w.text.chars()).filter(|c| is_sign(*c)).count() {
        return;
    }
    for l in lines {
        for w in std::mem::take(&mut l.words) {
            match l.words.last_mut() {
                Some(p) if signs(p, &w) && w.x0 - p.x1 < 0.9 * l.size => {
                    p.text.push_str(&w.text);
                    p.x1 = w.x1;
                }
                _ => l.words.push(w),
            }
        }
    }
}

/// Whether two pieces on a level are near enough to be one line.
fn one_line(p: &Line, l: &Line) -> bool {
    let gap = l.area.x0 - p.area.x1;
    gap < WIDEST * p.size.max(l.size) && gap > -0.5 * p.size
}

/// Scripts written without spaces.
fn is_wide(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{0e00}'..='\u{0eff}')
}

/// Chinese and Japanese, whose words are not told apart by spaces.
fn is_sign(c: char) -> bool {
    is_wide(c) && c > '\u{2e7f}'
}

pub(crate) fn is_right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Signs that stand on or under the letter before them.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{591}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}')
}

/// Makes the letters of a line run from left to right as they are read: a page written from right to left is mirrored
/// (`mirror` is its width), and so are words that run against the rest, such as names and numbers in Arabic text.
pub(crate) fn straighten(line: &mut [&mut Letter], mirror: Option<f32>) {
    if let Some(wide) = mirror {
        line.iter_mut().for_each(|l| (l.x0, l.x1) = (wide - l.x1, wide - l.x0));
    }
    for line in line.chunk_by_mut(|a, b| (a.base - b.base).abs() < 0.5 * a.size) {
        turn_against(line, mirror.is_some());
    }
}

fn turn_against(line: &mut [&mut Letter], back: bool) {
    let against = |c: char| if back { c.is_alphanumeric() && !is_right_to_left(c) } else { is_right_to_left(c) };
    let mut v: Vec<usize> = (0..line.len()).filter(|i| !is_mark(line[*i].c)).collect();
    v.sort_by(|a, b| line[*a].x0.total_cmp(&line[*b].x0));
    let mut turned: Vec<Option<f32>> = vec![None; line.len()];
    let mut i = 0;
    while i < v.len() {
        let first = *line[v[i]];
        if !against(first.c) {
            i += 1;
            continue;
        }
        let (mut end, mut x1, mut words) = ((i, first.x1), first.x1, first.c.is_alphabetic());
        for (j, k) in v.iter().enumerate().skip(i + 1) {
            let l = *line[*k];
            // words go on over a space, numbers side by side are read one after the other
            let most = if words || l.c.is_alphabetic() { 1.1 } else { 0.25 };
            if l.c.is_alphanumeric() && !against(l.c) || l.x0 - x1 > most * l.size {
                break;
            }
            x1 = x1.max(l.x1);
            words |= l.c.is_alphabetic();
            if against(l.c) {
                end = (j, x1);
            }
        }
        for k in &v[i..=end.0] {
            turned[*k] = Some(first.x0 + end.1);
        }
        i = end.0 + 1;
    }
    let mut last = None;
    for (l, t) in line.iter_mut().zip(turned) {
        // a sign goes with its letter
        last = if is_mark(l.c) { last } else { t };
        if let Some(ends) = last {
            (l.x0, l.x1) = (ends - l.x1, ends - l.x0);
        }
    }
}

/// Lines that stand on the same level, each row from left to right.
fn rows(mut all: Vec<Line>) -> Vec<Vec<Line>> {
    all.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut out: Vec<Vec<Line>> = vec![];
    for l in all {
        match out.last_mut() {
            Some(r) if (l.base - r[0].base).abs() < 0.3 * l.size.min(r[0].size) => r.push(l),
            _ => out.push(vec![l]),
        }
    }
    out.iter_mut().for_each(|r| r.sort_by(|a, b| a.area.x0.total_cmp(&b.area.x0)));
    out
}

/// The letter as high as three lines that a chapter begins with belongs to the word beside it.
fn big_first_letters(all: &mut Vec<Line>) {
    let big: Vec<usize> = (0..all.len()).filter(|&i| all[i].letters <= 2 && all[i].size > 18.0 && all[i].words.iter().all(|w| w.text.chars().all(char::is_alphabetic))).collect();
    let mut gone = vec![];
    for i in big {
        let (a, size) = (all[i].area, all[i].size);
        let to = (0..all.len()).filter(|&j| j != i && all[j].size < size * 0.6 && all[j].area.x0 > a.x0 && all[j].area.x0 - a.x1 < 1.5 * all[j].size && all[j].base > a.y0 && all[j].base < a.y1).min_by(|a, b| all[*a].base.total_cmp(&all[*b].base));
        if let (Some(j), Some(w)) = (to, all[i].words.first().cloned()) {
            if let Some(f) = all[j].words.first_mut() {
                f.text.insert_str(0, &w.text);
            }
            gone.push(i);
        }
    }
    for i in gone.into_iter().rev() {
        all.remove(i);
    }
}

/// A place on the page once letters that run this way are made level: 0 from left to right, 1 upwards, 2 upside down,
/// 3 downwards.
pub(crate) fn levelled(way: u8, (w, h): (f32, f32), (x, y): (f32, f32)) -> (f32, f32) {
    match way {
        1 => (h - y, x),
        2 => (w - x, h - y),
        3 => (y, w - x),
        _ => (x, y),
    }
}

/// A page known only as a picture of this size, from the lines that were read in it.
pub(crate) fn from_picture(page: u32, lines: &[picture::Line], (w, h): (u32, u32)) -> Laid {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let letters = |l: &picture::Line| l.text.chars().filter(|c| !c.is_whitespace()).count() as u32;
    let quarter = |l: &picture::Line| (-(l.tilt / std::f32::consts::FRAC_PI_2).round() as i32).rem_euclid(4) as u8;
    let count = |way: u8| lines.iter().filter(|l| quarter(l) == way).map(letters).sum::<u32>();
    let way = (0..4).max_by_key(|w| (count(*w), 4 - w)).unwrap_or(0);
    let (wide, high) = if way % 2 == 1 { (h, w) } else { (w, h) };
    // a sheet put onto the glass a little askew
    let rest = |l: &picture::Line| l.tilt + quarter(l) as f32 * std::f32::consts::FRAC_PI_2;
    let mut tilts: Vec<(f32, f32)> = lines.iter().filter(|l| quarter(l) == way && letters(l) > 9).map(|l| (rest(l).sin().atan2(rest(l).cos()), letters(l) as f32)).collect();
    tilts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = tilts.iter().map(|t| t.1).sum::<f32>() / 2.0;
    let tilt = tilts.iter().scan(0.0, |sum, t| { *sum += t.1; Some((*sum, t.0)) }).find(|t| t.0 >= half).map_or(0.0, |t| t.1);
    // as large as a page of paper, whatever the picture is
    let scale = 842.0 / wide.max(high);
    // Arabic and Hebrew are read from the right: the page is mirrored
    let back = lines.iter().filter(|l| picture::rtl(&l.text)).count() * 2 > lines.len();
    struct Piece<'a> {
        l: &'a picture::Line,
        mid: (f32, f32),
        long: f32,
        tall: f32,
    }
    let pieces: Vec<Piece> = lines
        .iter()
        .filter(|l| quarter(l) == way && letters(l) > 0)
        .map(|l| {
            let mid = levelled(way, (w, h), ((l.x + l.w / 2.0) * w, (l.y + l.h / 2.0) * h));
            let (x, y) = (mid.0 - wide / 2.0, mid.1 - high / 2.0);
            let (x, y) = (x * tilt.cos() + y * tilt.sin() + wide / 2.0, y * tilt.cos() - x * tilt.sin() + high / 2.0);
            let (long, tall) = if way % 2 == 1 { (l.h * h, l.w * w) } else { (l.w * w, l.h * h) };
            Piece { l, mid: ((if back { wide - x } else { x }) * scale, y * scale), long: long * scale, tall: tall * scale }
        })
        .collect();
    // how high the box of a line is for the size of its letters differs between readers; how wide letters are does not
    let em = |l: &picture::Line| l.text.chars().map(|c| if is_wide(c) { 1.0 } else { 0.47 }).sum::<f32>();
    let mut parts: Vec<f32> = pieces.iter().filter(|p| letters(p.l) > 11).map(|p| p.long / em(p.l) / p.tall.max(0.1)).collect();
    parts.sort_by(f32::total_cmp);
    let part = parts.get(parts.len() / 2).map_or(0.85, |p| p.clamp(0.6, 1.2));
    let mut sizes: Vec<(f32, u32)> = pieces.iter().map(|p| (p.tall * part, letters(p.l))).collect();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = sizes.iter().map(|s| s.1).sum::<u32>() / 2;
    let usual = sizes.iter().scan(0, |sum, s| { *sum += s.1; Some((*sum, s.0)) }).find(|s| s.0 > half).map_or(10.0, |s| s.1);
    let of = |p: Piece| {
        let size = p.tall * part;
        // a line without a "p" or an "l" has a lower box
        let size = if (0.78..1.28).contains(&(size / usual)) { usual } else { size };
        let (x0, base) = (p.mid.0 - p.long / 2.0, p.mid.1 + 0.28 * size);
        let said: Vec<&str> = p.l.text.split_whitespace().collect();
        let known = p.l.words.len() == said.len();
        let all = p.l.text.chars().count().max(1) as f32;
        let mut at = 0;
        let words = said.iter().enumerate().map(|(i, s)| {
            let from = at;
            at += s.chars().count() + 1;
            let [a, b] = if known { p.l.words[i] } else { [from as f32 / all, (at - 1) as f32 / all] };
            let (a, b) = if back && known { (1.0 - b, 1.0 - a) } else { (a, b) };
            Word { x0: x0 + a * p.long, x1: x0 + b * p.long, text: s.to_string() }
        });
        let area = Area { x0, x1: x0 + p.long, y0: base - 0.78 * size, y1: base + 0.22 * size };
        Line { words: words.collect(), area, base, size, letters: letters(p.l), bold: 0, ends_bold: false }
    };
    let all = Lines { all: pieces.into_iter().map(of).collect(), ..Default::default() };
    let turned = lines.iter().filter(|l| quarter(l) != way).map(|l| l.text.clone()).collect();
    Laid { page, high: high * scale, blocks: blocks(Sheet { lines: all.done(), rules: vec![], turned }), ..Default::default() }
}

/// What is on a page.
#[derive(Debug, Default)]
pub(crate) struct Sheet {
    pub lines: Vec<Line>,
    /// Drawn lines, level or upright.
    pub rules: Vec<Area>,
    /// What stands on its side at the edge of the page.
    pub turned: Vec<String>,
}

/// A paragraph, one of a list, or a table.
#[derive(Clone, Debug, Default)]
pub(crate) struct Block {
    text: String,
    table: Vec<Vec<String>>,
    area: Area,
    size: f32,
    bold: bool,
    lines: u32,
    letters: u32,
    /// What stands before one of a list, and where its words begin.
    mark: Option<String>,
    /// Something else stands on the same level.
    beside: bool,
    /// Space above, in lines.
    above: f32,
}

/// The size most letters have.
fn usual_size<'a>(lines: impl Iterator<Item = &'a Line>) -> f32 {
    let mut of: HashMap<i32, u32> = HashMap::new();
    for l in lines {
        *of.entry((l.size * 4.0).round() as i32).or_default() += l.letters;
    }
    of.into_iter().max_by_key(|o| (o.1, o.0)).map_or(0.0, |o| o.0 as f32 / 4.0)
}

/// A line or a table, to be put in the order of reading.
#[derive(Clone, Debug)]
enum Item {
    Line(Line),
    /// Where it is, its rows, and the size of its letters.
    Table(Area, Vec<Vec<String>>, f32),
}

impl Item {
    fn area(&self) -> Area {
        match self {
            Item::Line(l) => l.area,
            Item::Table(a, ..) => *a,
        }
    }
}

/// The paragraphs, lists and tables of a page in the order of reading.
pub(crate) fn blocks(s: Sheet) -> Vec<Block> {
    let mut lines = s.lines;
    let mut items: Vec<Item> = vec![];
    if lines.len() < 6000 {
        for g in grids(&s.rules) {
            if let Some((rows, rest)) = g.table(&lines) {
                items.push(Item::Table(g.area, rows, usual_size(lines.iter().filter(|l| g.area.holds(l.area.mid())))));
                lines = rest;
            }
        }
        for (area, bands) in ruled(&s.rules, &lines) {
            if let Some((area, rows, rest)) = between_rules(area, &bands, &lines) {
                items.push(Item::Table(area, rows, usual_size(lines.iter().filter(|l| area.holds(l.area.mid())))));
                lines = rest;
            }
        }
        lines = with_marks(lines);
    }
    items.extend(lines.into_iter().map(Item::Line));
    let mut regions = vec![];
    arrange(items, 0, &mut regions);
    let mut out = vec![];
    for r in regions {
        paragraphs(r, &mut out);
    }
    for t in s.turned {
        out.push(Block { letters: t.chars().count() as u32, text: t, lines: 1, ..Default::default() });
    }
    out
}

// ---- Tables drawn with lines

/// A table drawn with lines: where its columns and rows end, and which lines between its cells are there.
struct Grid {
    area: Area,
    xs: Vec<f32>,
    ys: Vec<f32>,
    upright: Vec<Area>,
    level: Vec<Area>,
}

/// Lines nearer than this are one.
const NEAR: f32 = 3.0;

/// Pieces of one line put together, `level` ones or upright ones.
fn whole_rules(rules: &[Area], level: bool) -> Vec<Area> {
    let turn = |a: &Area| if level { *a } else { Area { x0: a.y0, y0: a.x0, x1: a.y1, y1: a.x1 } };
    let mut v: Vec<Area> = rules.iter().map(turn).filter(|a| a.wide() > 2.0 * a.high()).collect();
    v.sort_by(|a, b| a.mid().1.total_cmp(&b.mid().1).then(a.x0.total_cmp(&b.x0)));
    let mut out: Vec<Area> = vec![];
    for a in v {
        let same = out.iter_mut().rev().take(60).find(|o| (o.mid().1 - a.mid().1).abs() < 1.6 && a.x0 <= o.x1 + NEAR && a.x1 >= o.x0 - NEAR);
        match same {
            Some(o) => *o = o.with(a),
            None => out.push(a),
        }
    }
    out.iter().filter(|a| a.wide() > 6.0).map(turn).collect()
}

/// Places near each other taken for one.
fn places(mut v: Vec<f32>) -> Vec<f32> {
    v.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = vec![];
    for x in v {
        if out.last().is_none_or(|l| x - l > NEAR) {
            out.push(x);
        }
    }
    out
}

fn grids(rules: &[Area]) -> Vec<Grid> {
    let (level, upright) = (whole_rules(rules, true), whole_rules(rules, false));
    if level.len() > 1500 || upright.len() > 1500 || upright.is_empty() || level.is_empty() {
        return vec![];
    }
    // lines that touch belong together
    let n = level.len();
    let mut of: Vec<usize> = (0..n + upright.len()).collect();
    fn root(of: &mut [usize], mut i: usize) -> usize {
        while of[i] != i {
            of[i] = of[of[i]];
            i = of[i];
        }
        i
    }
    for (i, h) in level.iter().enumerate() {
        for (j, v) in upright.iter().enumerate() {
            if v.mid().0 >= h.x0 - NEAR && v.mid().0 <= h.x1 + NEAR && h.mid().1 >= v.y0 - NEAR && h.mid().1 <= v.y1 + NEAR {
                let (a, b) = (root(&mut of, i), root(&mut of, n + j));
                of[a] = b;
            }
        }
    }
    let mut sets: HashMap<usize, (Vec<Area>, Vec<Area>)> = HashMap::new();
    for i in 0..of.len() {
        let r = root(&mut of, i);
        let s = sets.entry(r).or_default();
        if i < n { s.0.push(level[i]) } else { s.1.push(upright[i - n]) }
    }
    let mut out: Vec<Grid> = vec![];
    for (level, upright) in sets.into_values() {
        if level.is_empty() || upright.is_empty() {
            continue;
        }
        let area = Area::all(level.iter().chain(&upright).copied());
        let mut xs = places(upright.iter().map(|v| v.mid().0).collect());
        let mut ys = places(level.iter().map(|h| h.mid().1).collect());
        // tables that are open at their sides
        if area.x0 < xs[0] - 8.0 {
            xs.insert(0, area.x0);
        }
        if area.x1 > xs[xs.len() - 1] + 8.0 {
            xs.push(area.x1);
        }
        if area.y0 < ys[0] - 8.0 {
            ys.insert(0, area.y0);
        }
        if area.y1 > ys[ys.len() - 1] + 8.0 {
            ys.push(area.y1);
        }
        if xs.len() > 2 && ys.len() > 1 && xs.len() * ys.len() > 5 && xs.len() < 80 {
            out.push(Grid { area, xs, ys, upright, level });
        }
    }
    out.sort_by(|a, b| a.area.y0.total_cmp(&b.area.y0));
    out
}

impl Grid {
    /// Its rows of cells and the lines that are not in it, when it is a table and not a drawing.
    fn table(&self, lines: &[Line]) -> Option<(Vec<Vec<String>>, Vec<Line>)> {
        let (cols, bands) = (self.xs.len() - 1, self.ys.len() - 1);
        let (inside, rest): (Vec<&Line>, Vec<&Line>) = lines.iter().partition(|l| self.area.holds(l.area.mid()));
        if inside.is_empty() {
            return None;
        }
        // cells without a line between them are one
        let mut of: Vec<usize> = (0..cols * bands).collect();
        fn root(of: &[usize], mut i: usize) -> usize {
            while of[i] != i {
                i = of[i];
            }
            i
        }
        for y in 0..bands {
            for x in 0..cols {
                let (cx, cy) = ((self.xs[x] + self.xs[x + 1]) / 2.0, (self.ys[y] + self.ys[y + 1]) / 2.0);
                let i = y * cols + x;
                if x + 1 < cols && !self.upright.iter().any(|v| (v.mid().0 - self.xs[x + 1]).abs() <= NEAR && v.y0 <= cy && v.y1 >= cy) {
                    let (a, b) = (root(&of, i), root(&of, i + 1));
                    of[a.max(b)] = a.min(b);
                }
                if y + 1 < bands && !self.level.iter().any(|h| (h.mid().1 - self.ys[y + 1]).abs() <= NEAR && h.x0 <= cx && h.x1 >= cx) {
                    let (a, b) = (root(&of, i), root(&of, i + cols));
                    of[a.max(b)] = a.min(b);
                }
            }
        }
        let mut cells: Vec<Vec<&Line>> = vec![vec![]; cols * bands];
        for l in &inside {
            let (x, y) = l.area.mid();
            let at = |v: &[f32], p: f32| v.iter().rposition(|e| *e <= p + 0.5).unwrap_or(0).min(v.len() - 2);
            // a line belongs to the cell it begins in, when it reaches over several
            let col = if l.area.x1 > self.xs[at(&self.xs, l.area.x0 + 1.0) + 1] + 2.0 { at(&self.xs, l.area.x0 + 1.0) } else { at(&self.xs, x) };
            cells[root(&of, at(&self.ys, y) * cols + col)].push(l);
        }
        let own = (0..cols * bands).filter(|i| root(&of, *i) == *i).count();
        let full = cells.iter().filter(|c| !c.is_empty()).count();
        // axes and grids of charts hold no words
        if own < 3 || full < 3 || full * 10 < own * 3 {
            return None;
        }
        let mut rows: Vec<Vec<String>> = vec![];
        for y in 0..bands {
            let band: Vec<(usize, &Vec<&Line>)> = (0..cols).map(|x| (x, &cells[y * cols + x])).collect();
            rows.extend(band_rows(cols, &band));
        }
        let wide = (0..cols).filter(|c| rows.iter().any(|r| !r[*c].is_empty())).count();
        if wide < 2 || rows.len() < 2 && wide < 3 {
            return None;
        }
        Some((rows, rest.into_iter().cloned().collect()))
    }
}

/// The rows in a band between two lines: one, unless most of its cells have lines on the same levels, side by side.
fn band_rows(cols: usize, band: &[(usize, &Vec<&Line>)]) -> Vec<Vec<String>> {
    let text = |ls: &[&Line]| {
        let mut v: Vec<&Line> = ls.to_vec();
        v.sort_by(|a, b| a.base.total_cmp(&b.base).then(a.area.x0.total_cmp(&b.area.x0)));
        joined(v.iter().map(|l| l.text()))
    };
    let full: Vec<Vec<f32>> = band.iter().filter(|c| !c.1.is_empty()).map(|(_, c)| places(c.iter().map(|l| l.base).collect())).collect();
    let size = band.iter().flat_map(|b| b.1.iter()).map(|l| l.size).fold(0.0, f32::max);
    let agree = |f: &[f32], g: &[f32]| f.len() == g.len() && f.iter().zip(g).all(|(a, b)| (a - b).abs() < 0.35 * size);
    let of = |f: &[f32]| full.iter().filter(|g| agree(f, g)).count();
    let Some(levels) = full.iter().filter(|f| f.len() > 1).max_by_key(|f| (of(f), f.len())) else {
        return vec![(0..cols).map(|x| band.iter().find(|b| b.0 == x).map_or_else(String::new, |b| text(b.1))).collect()];
    };
    // words that go on in the next line also stand on the same levels, side by side: but near each other, and what goes
    // on seldom begins with a capital or a number
    let apart = levels.windows(2).map(|w| w[1] - w[0]).fold(f32::MAX, f32::min) > 1.5 * size;
    let on: Vec<&&Line> = band.iter().flat_map(|b| b.1.iter()).filter(|l| levels[1..].iter().any(|y| (y - l.base).abs() < 0.35 * size)).collect();
    let low = on.iter().filter(|l| l.words[0].text.starts_with(char::is_lowercase)).count();
    if levels.len() > 1 && of(levels) >= 2 && of(levels) * 2 >= full.len() && (apart || levels.len() > 3) && low * 7 <= on.len() {
        let mut rows = vec![vec![vec![]; cols]; levels.len()];
        for (x, c) in band {
            for l in c.iter() {
                let far = |i: &usize| ((levels[*i] - l.base).abs() * 4.0 / size).round() as i32;
                rows[(0..levels.len()).min_by_key(far).unwrap_or(0)][*x].push(*l);
            }
        }
        return rows.iter().map(|r| r.iter().map(|c| text(c)).collect()).collect();
    }
    let mut row = vec![String::new(); cols];
    for (x, c) in band {
        row[*x] = text(c);
    }
    vec![row]
}

/// Lines of text put together, words that were cut at their ends made whole.
fn joined(lines: impl Iterator<Item = String>) -> String {
    let mut out = String::new();
    lines.for_each(|l| add(&mut out, &l));
    out
}

/// Level lines of the same width under each other, with nothing upright between: the area, and where the lines are.
fn ruled(rules: &[Area], lines: &[Line]) -> Vec<(Area, Vec<f32>)> {
    // text between two tables, not in one
    let apart = |a: &Area, y0: f32, y1: f32| {
        lines.iter().filter(|l| l.area.mid().1 > y0 && l.area.mid().1 < y1 && l.area.x0 < a.x1 && l.area.x1 > a.x0).any(|l| is_caption(&l.text()) && l.words.len() > 3 || l.area.x1 - l.area.x0 > 0.7 * a.wide() && l.words.len() > 9 && phrases(std::slice::from_ref(l)).len() < 3)
    };
    let mut out: Vec<(Area, Vec<f32>)> = vec![];
    for h in whole_rules(rules, true).into_iter().filter(|h| h.wide() > 60.0) {
        match out.iter_mut().rev().find(|o| (o.0.x0 - h.x0).abs() < 6.0 && (o.0.x1 - h.x1).abs() < 6.0) {
            Some(o) if apart(&o.0, o.1[o.1.len() - 1], h.mid().1) => out.push((h, vec![h.mid().1])),
            Some(o) if h.mid().1 - o.1[o.1.len() - 1] > 4.0 => {
                o.1.push(h.mid().1);
                o.0 = o.0.with(h);
            }
            Some(_) => {}
            None => out.push((h, vec![h.mid().1])),
        }
    }
    out.retain(|o| o.1.len() > 1);
    out
}

fn between_rules(area: Area, at: &[f32], lines: &[Line]) -> Option<(Area, Vec<Vec<String>>, Vec<Line>)> {
    let inside: Vec<&Line> = lines.iter().filter(|l| area.holds(l.area.mid())).collect();
    if inside.len() < 4 {
        return None;
    }
    let t = tabled(&inside, Some(at))?;
    let rest = lines.iter().filter(|l| !area.holds(l.area.mid())).cloned().collect();
    Some((area, t.rows, rest))
}

// ---- Tables without lines

/// A table without upright lines, from where to where it goes, and where its columns end.
struct Tabled {
    rows: Vec<Vec<String>>,
    y0: f32,
    y1: f32,
    seps: Vec<f32>,
}

/// Words of a row with no more than a space between them.
struct Phrase<'a> {
    x0: f32,
    x1: f32,
    words: Vec<&'a Word>,
}

impl Phrase<'_> {
    fn text(&self) -> String {
        self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }
}

fn phrases(row: &[Line]) -> Vec<Phrase<'_>> {
    let mut out: Vec<Phrase> = vec![];
    for l in row {
        for w in &l.words {
            match out.last_mut() {
                Some(p) if w.x0 - p.x1 < 0.45 * l.size => {
                    p.words.push(w);
                    p.x1 = p.x1.max(w.x1);
                }
                _ => out.push(Phrase { x0: w.x0, x1: w.x1, words: vec![w] }),
            }
        }
    }
    out
}

/// "1,234.5", "12 %", "52K", "xii": what one row says of a column, never the end of the row above.
fn is_number(s: &str) -> bool {
    let bare = s.trim_start_matches(['+', '-', '−', '–', '~', '<', '>', '$', '€', '£', '(', '*', '±', '≤', '≥', ' ']);
    bare.starts_with(|c: char| c.is_ascii_digit()) && s.chars().filter(|c| c.is_alphabetic()).count() < 3 && s.chars().count() < 16
        || !s.is_empty() && s.len() < 6 && s.bytes().all(|b| matches!(b, b'i' | b'v' | b'x' | b'l' | b'c'))
}

/// The line that says what a table or a picture shows.
fn is_caption(s: &str) -> bool {
    let low = s.trim_start().to_lowercase();
    ["figure", "fig.", "table", "chart", "diagram", "exhibit", "source", "note", "abbildung", "abb.", "tabelle", "quelle", "tableau", "graphique", "tabla", "gráfico", "fuente", "πίνακας", "σχήμα", "πηγή"].iter().any(|n| low.starts_with(n))
        && low.contains(|c: char| c.is_ascii_digit() || c == ':')
}

/// The table that these lines are, when they are one. `rules` are the level lines in it.
fn tabled(lines: &[&Line], rules: Option<&[f32]>) -> Option<Tabled> {
    let rows = rows(lines.iter().map(|l| (*l).clone()).collect());
    if rows.len() < 2 {
        return None;
    }
    let parts: Vec<Vec<Phrase>> = rows.iter().map(|r| phrases(r)).collect();
    let mut seps = columns(&rows, &parts);
    let at = |seps: &[f32], x: f32| seps.iter().filter(|s| **s < x).count();
    // a space between two words that happens to be over a space below it does not keep columns apart: these have
    // something of their own in at least one row
    while let Some(i) = (0..seps.len()).find(|&i| {
        let of = |r: &Vec<Phrase>, c: usize| r.iter().any(|p| at(&seps, p.x0 + 0.5) == c && at(&seps, p.x1 - 0.5) == c);
        parts.iter().flatten().any(|p| p.x0 < seps[i] && p.x1 > seps[i]) && !parts.iter().any(|r| of(r, i) && of(r, i + 1))
    }) {
        seps.remove(i);
    }
    if seps.is_empty() {
        return None;
    }
    let cols = seps.len() + 1;
    // each row as cells
    let mut all: Vec<(f32, f32, Vec<String>)> = vec![];
    for (r, parts) in rows.iter().zip(&parts) {
        let mut cells = vec![String::new(); cols];
        for p in parts {
            let (a, b) = (at(&seps, p.x0 + 0.5), at(&seps, p.x1 - 0.5));
            let mid = at(&seps, (p.x0 + p.x1) / 2.0);
            let most = p.x1.min(seps.get(mid).copied().unwrap_or(f32::MAX)) - p.x0.max(if mid == 0 { f32::MIN } else { seps[mid - 1] });
            if a == b || most > 0.75 * (p.x1 - p.x0) {
                add(&mut cells[mid], &p.text());
            } else if p.words.iter().any(|w| at(&seps, (w.x0 + w.x1) / 2.0) > a && is_number(&w.text)) {
                // a name with its number right after it
                p.words.iter().for_each(|w| add(&mut cells[at(&seps, (w.x0 + w.x1) / 2.0)], &w.text));
            } else {
                add(&mut cells[a], &p.text());
            }
        }
        all.push((r[0].base, r.iter().map(|l| l.size).fold(0.0, f32::max), cells));
    }
    let count = |r: &[String]| r.iter().filter(|c| !c.is_empty()).count();
    if rules.is_none() {
        // what says "Table 3" or "Source" is between two things: the larger one counts
        let ends: Vec<usize> = (0..all.len()).filter(|&i| count(&all[i].2) == 1 && all[i].2.iter().any(|c| is_caption(c))).chain([all.len()]).collect();
        let mut best = (0, 0, 0);
        let mut from = 0;
        for e in ends {
            let many = all[from..e].iter().filter(|r| count(&r.2) > 1).count();
            if many > best.2 {
                best = (from, e, many);
            }
            from = e + 1;
        }
        all.truncate(best.1);
        all.drain(..best.0);
        // what is above its first row and below its last is not of it
        let from = all.iter().position(|r| count(&r.2) > 1)?;
        let mut to = all.iter().rposition(|r| count(&r.2) > 1)? + 1;
        // the end of the last row, where that goes on over more lines
        while to < all.len() && all[to].0 - all[to - 1].0 < 1.35 * all[to].1 && all[to].2[0].is_empty() {
            to += 1;
        }
        all.truncate(to);
        all.drain(..from);
    }
    let (y0, y1) = (all.first()?.0 - all.first()?.1, all.last()?.0 + 0.3 * all.last()?.1);
    let many = all.iter().filter(|r| count(&r.2) > 1).count();
    // the words around a chart stand far and wide
    let full: usize = all.iter().map(|r| count(&r.2)).sum();
    if full * 5 < all.len() * cols * 2 {
        return None;
    }
    // columns of running text: long lines that fill them
    let area = Area::all(lines.iter().map(|l| l.area));
    let mut text = 0;
    for c in 0..cols {
        let (from, to) = (if c == 0 { area.x0 } else { seps[c - 1] }, if c == cols - 1 { area.x1 } else { seps[c] });
        let here: Vec<&&Line> = lines.iter().filter(|l| l.area.mid().0 > from && l.area.mid().0 < to).collect();
        let edge = here.iter().map(|l| l.area.x1).fold(from, f32::max);
        let full = here.iter().filter(|l| l.letters >= 22 && l.area.x1 > edge - 0.12 * (edge - from)).count();
        text += (here.len() > 3 && full * 2 > here.len()) as usize;
    }
    // and most of what is in them goes on from the line above
    let long: Vec<&String> = all.iter().flat_map(|r| &r.2).filter(|c| c.chars().count() > 11).collect();
    if rules.is_none() && long.len() > 3 && long.iter().filter(|c| c.starts_with(char::is_lowercase)).count() * 2 > long.len() {
        return None;
    }
    let need = if rules.is_some() { 2 } else { 3 };
    // a column of names beside one of explanations is a table, two columns of text are none
    let names = cols == 2 && text == 1 && all.iter().filter(|r| !r.2[0].is_empty()).count() * 2 < all.len() + 2 && all.iter().all(|r| r.2[0].chars().count() < 40);
    if many < need || (text * 2 >= cols && rules.is_none() && !names) || text == cols {
        return None;
    }
    // neither are cards: large words, smaller ones under them, and a text
    let sizes = all.iter().fold((f32::MAX, 0.0f32), |a, r| (a.0.min(r.1), a.1.max(r.1)));
    if rules.is_none() && sizes.1 > 1.45 * sizes.0 {
        return None;
    }
    // lines that belong to the row above: by the lines drawn, by the space between, or since their first cell is empty
    let gaps: Vec<f32> = all.windows(2).map(|w| w[1].0 - w[0].0).collect();
    let mut sorted = gaps.clone();
    sorted.sort_by(f32::total_cmp);
    let small = sorted[sorted.len() / 4];
    let inner = rules.map_or(0, |r| r.iter().filter(|y| **y > all[0].0 + 1.0 && **y < all[all.len() - 1].0 - 1.0).count());
    let by_rules = inner >= 3 && inner * 2 >= all.len();
    let apart = gaps.iter().filter(|g| **g > small * 1.35).count();
    let by_space = !by_rules && apart * 6 > gaps.len() && gaps.iter().any(|g| *g <= small * 1.15) && sorted[sorted.len() * 3 / 4] > small * 1.35;
    let mut out: Vec<Vec<String>> = vec![];
    for (i, (base, size, cells)) in all.iter().enumerate() {
        // two rows with something in each column, or numbers under each other
        let counts = i > 0 && (cols > 2 && count(cells) == cols && count(&all[i - 1].2) == cols || cells.iter().zip(&all[i - 1].2).skip(1).any(|(a, b)| is_number(a) && is_number(b)));
        let goes_on = i > 0 && !counts && match () {
            _ if by_rules => !rules.unwrap_or(&[]).iter().any(|y| *y > all[i - 1].0 && *y < *base),
            _ if by_space => gaps[i - 1] <= small * 1.35,
            _ => cells[0].is_empty() && count(cells) * 2 <= cols && gaps[i - 1] < 1.5 * size && out.len() > 1,
        };
        match out.last_mut().filter(|_| goes_on) {
            Some(p) => {
                for (a, b) in p.iter_mut().zip(cells) {
                    if !b.is_empty() {
                        add(a, b);
                    }
                }
            }
            None => out.push(cells.clone()),
        }
    }
    let full: usize = out.iter().map(|r| count(r)).sum();
    let first = out.iter().filter(|r| !r[0].is_empty()).count();
    // the numbers on the bars of a chart and the names under them
    let part = match rules {
        Some(_) => 40,
        None if out.len() < 5 => 70,
        None => 50,
    };
    let sparse = full * 100 < out.len() * cols * part || first * if rules.is_some() { 3 } else { 2 } < out.len();
    if out.len() < need || out.iter().filter(|r| count(r) > 1).count() * 2 < out.len() || sparse {
        return None;
    }
    Some(Tabled { rows: out, y0, y1, seps })
}

/// Where the columns of these rows are kept apart: places over which hardly any row writes.
fn columns(rows: &[Vec<Line>], parts: &[Vec<Phrase>]) -> Vec<f32> {
    let area = Area::all(rows.iter().flatten().map(|l| l.area));
    let n = (area.wide().ceil() as usize + 2).min(4000);
    let at = |x: f32| ((x - area.x0).max(0.0) as usize).min(n - 1);
    let mut over = vec![0u32; n];
    for r in parts {
        let mut here = vec![false; n];
        r.iter().for_each(|p| here[at(p.x0)..=at(p.x1)].fill(true));
        over.iter_mut().zip(here).for_each(|(o, h)| *o += h as u32);
    }
    let em = usual_size(rows.iter().flatten()).max(4.0);
    let few = (rows.len() / 6) as u32;
    let mut out = vec![];
    let mut from: Option<usize> = None;
    for i in 0..=n {
        let free = i < n && over[i] <= few;
        match (free, from) {
            (true, None) => from = Some(i),
            (false, Some(f)) => {
                // not before the first column or after the last
                if f > 0 && i < n && (i - f) as f32 >= 0.6 * em {
                    // where the fewest cross, in the middle
                    let least = over[f..i].iter().min().copied().unwrap_or(0);
                    let best: Vec<usize> = (f..i).filter(|k| over[*k] == least).collect();
                    out.push(area.x0 + best[best.len() / 2] as f32 + 0.5);
                }
                from = None;
            }
            _ => {}
        }
    }
    out
}

/// The names of the columns, when they stand so near each other that they were taken for a line of text above the
/// table: each column gets at least one of its words.
fn names_of(t: &Tabled, above: &mut Vec<Item>) -> Option<Vec<String>> {
    if t.rows[0].iter().filter(|c| is_number(c)).count() * 2 < t.rows[0].len() {
        return None;
    }
    let i = (0..above.len()).max_by(|a, b| above[*a].area().y1.total_cmp(&above[*b].area().y1))?;
    let Item::Line(l) = &above[i] else { return None };
    if t.y0 - l.area.y1 > 1.2 * l.size || l.words.len() > 5 * t.rows[0].len() || is_caption(&l.text()) || l.text().ends_with(['.', ':']) {
        return None;
    }
    let mut row = vec![String::new(); t.rows[0].len()];
    for w in &l.words {
        add(&mut row[t.seps.iter().filter(|s| **s < (w.x0 + w.x1) / 2.0).count()], &w.text);
    }
    if row.iter().any(String::is_empty) {
        return None;
    }
    above.remove(i);
    Some(row)
}

// ---- The order of reading

/// What a list puts before each of its lines.
fn mark_of(s: &str) -> Option<&'static str> {
    let mut it = s.chars();
    let c = it.next()?;
    let one = it.next().is_none();
    if one && matches!(c, '•' | '◦' | '▪' | '‣' | '●' | '○' | '■' | '□' | '–' | '-' | '*' | '·' | '∙' | '✓' | '✔' | '➢' | '►' | '▶' | '❖' | '◆' | '♦' | '⮚' | '➤' | '⁃' | '∗' | '⦁' | '◾' | '▸' | 'o' | '§') {
        return Some("-");
    }
    let bare = s.strip_prefix('(').unwrap_or(s);
    let (inner, end) = bare.split_at(bare.len() - bare.chars().next_back().map_or(0, char::len_utf8));
    let number = !inner.is_empty() && inner.len() < 4 && inner.bytes().all(|b| b.is_ascii_digit());
    let letter = inner.len() == 1 && inner.bytes().all(|b| b.is_ascii_alphabetic());
    let roman = inner.len() < 6 && !inner.is_empty() && inner.bytes().all(|b| matches!(b, b'i' | b'v' | b'x'));
    (matches!(end, "." | ")") && (number || letter || roman)).then_some("1")
}

/// The dot or number of a list put to the words after it, however far they stand.
fn with_marks(lines: Vec<Line>) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    for row in rows(lines) {
        let from = out.len();
        for l in row {
            match out[from..].last_mut() {
                Some(p) if p.words.len() == 1 && mark_of(&p.words[0].text).is_some() && l.area.x0 - p.area.x1 < 5.0 * l.size => p.append(l),
                _ => out.push(l),
            }
        }
    }
    out
}

/// A strip without anything in it that keeps two columns apart, from one height to another.
struct Gap {
    x: f32,
    y0: f32,
    y1: f32,
}

fn corridor(items: &[Item]) -> Option<Gap> {
    let mut areas: Vec<Area> = items.iter().map(Item::area).collect();
    areas.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut high: Vec<f32> = areas.iter().map(Area::high).collect();
    high.sort_by(f32::total_cmp);
    let line = high[high.len() / 2].max(4.0);
    let need = (0.75 * line).max(5.0);
    let mut at: Vec<f32> = areas.iter().map(|a| a.x1 + 0.2).collect();
    // of ends near each other the last: all of them are to be left of the strip
    at.sort_by(|a, b| b.total_cmp(a));
    at.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    if at.len() > 500 {
        at = at.into_iter().step_by(3).collect();
    }
    let whole = Area::all(areas.iter().copied());
    let mut best: Option<(f32, Gap)> = None;
    for x in at {
        if x + need >= whole.x1 {
            continue;
        }
        let (mut from, mut left, mut right, mut l_to, mut r_from) = (whole.y0 - 1.0, 0.0f32, 0.0f32, f32::MIN, f32::MAX);
        let (mut l_y, mut r_y) = (f32::MIN, f32::MIN);
        let mut close = |from: f32, to: f32, left: f32, right: f32, wide: f32| {
            let score = left.min(right) + wide.min(4.0 * line) * 0.2;
            if left.min(right) >= 2.4 * line && best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, Gap { x: x + need / 2.0, y0: from, y1: to }));
            }
        };
        for a in &areas {
            if a.x0 < x + need && a.x1 > x {
                close(from, a.y0, left, right, r_from - l_to);
                from = from.max(a.y1);
                (left, right, l_to, r_from, l_y, r_y) = (0.0, 0.0, f32::MIN, f32::MAX, f32::MIN, f32::MIN);
            } else if a.mid().1 >= from {
                // how high the text is on each side, lines beside each other counted once
                if a.x1 <= x {
                    left += (a.y1 - l_y.max(a.y0)).max(0.0);
                    (l_y, l_to) = (l_y.max(a.y1), l_to.max(a.x1));
                } else {
                    right += (a.y1 - r_y.max(a.y0)).max(0.0);
                    (r_y, r_from) = (r_y.max(a.y1), r_from.min(a.x0));
                }
            }
        }
        close(from, whole.y1 + 1.0, left, right, r_from - l_to);
    }
    best.map(|b| b.1)
}

/// A strip between columns also reaches through the lines at the head and the foot of a page, which are no columns: it
/// ends where there is much space above or below all of what is beside it.
fn without_ends(items: &[Item], mut g: Gap) -> Gap {
    let mut areas: Vec<Area> = items.iter().map(Item::area).filter(|a| a.mid().1 >= g.y0 && a.mid().1 <= g.y1).collect();
    areas.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let mut high: Vec<f32> = areas.iter().map(Area::high).collect();
    high.sort_by(f32::total_cmp);
    let line = high.get(high.len() / 2).copied().unwrap_or(10.0).max(4.0);
    // the parts of it that are far from each other
    let mut parts: Vec<(f32, f32, f32, f32)> = vec![];
    for a in &areas {
        let (l, r) = if a.mid().0 < g.x { (a.high(), 0.0) } else { (0.0, a.high()) };
        match parts.last_mut() {
            Some(p) if a.y0 < p.1 + 2.2 * line => *p = (p.0, p.1.max(a.y1), p.2 + l, p.3 + r),
            _ => parts.push((a.y0, a.y1, l, r)),
        }
    }
    let strong = |p: &(f32, f32, f32, f32)| p.2.min(p.3) > 1.6 * line;
    if let (Some(a), Some(b)) = (parts.iter().position(strong), parts.iter().rposition(strong)) {
        if a > 0 {
            g.y0 = (parts[a - 1].1 + parts[a].0) / 2.0;
        }
        if b + 1 < parts.len() {
            g.y1 = (parts[b].1 + parts[b + 1].0) / 2.0;
        }
    }
    g
}

/// Cuts a page into parts of one column each, in the order they are read.
fn arrange(items: Vec<Item>, deep: u8, out: &mut Vec<Vec<Item>>) {
    if items.is_empty() {
        return;
    }
    let gap = if items.len() > 3 && items.len() < 4000 && deep < 24 { corridor(&items) } else { None };
    let Some(g) = gap else {
        out.push(items);
        return;
    };
    let g = without_ends(&items, g);
    let (mut above, rest): (Vec<Item>, Vec<Item>) = items.into_iter().partition(|i| i.area().mid().1 < g.y0);
    let (band, below): (Vec<Item>, Vec<Item>) = rest.into_iter().partition(|i| i.area().mid().1 <= g.y1);
    let lines: Vec<&Line> = band.iter().filter_map(|i| if let Item::Line(l) = i { Some(l) } else { None }).collect();
    let mut table = tabled(&lines, None).filter(|_| lines.len() == band.len());
    if let Some(t) = &mut table
        && let Some(names) = names_of(t, &mut above)
    {
        t.rows.insert(0, names);
    }
    arrange(above, deep + 1, out);
    match table {
        Some(t) => {
            let (area, size) = (Area::all(lines.iter().map(|l| l.area)), usual_size(lines.iter().copied()));
            let (before, rest): (Vec<Item>, Vec<Item>) = band.into_iter().partition(|i| i.area().mid().1 < t.y0);
            let (_, after): (Vec<Item>, Vec<Item>) = rest.into_iter().partition(|i| i.area().mid().1 <= t.y1);
            arrange(before, deep + 1, out);
            out.push(vec![Item::Table(Area { y0: t.y0.max(area.y0), y1: t.y1.min(area.y1), ..area }, t.rows, size)]);
            arrange(after, deep + 1, out);
        }
        None => {
            let (left, right): (Vec<Item>, Vec<Item>) = band.into_iter().partition(|i| i.area().mid().0 < g.x);
            arrange(left, deep + 1, out);
            arrange(right, deep + 1, out);
        }
    }
    arrange(below, deep + 1, out);
}

// ---- Paragraphs

fn paragraphs(mut items: Vec<Item>, out: &mut Vec<Block>) {
    items.sort_by(|a, b| a.area().y0.total_cmp(&b.area().y0));
    let mut lines: Vec<Line> = vec![];
    for i in items {
        match i {
            Item::Line(l) => lines.push(l),
            Item::Table(area, rows, size) => {
                text_blocks(std::mem::take(&mut lines), out);
                let letters = rows.iter().flatten().map(|c| c.chars().count()).sum::<usize>() as u32;
                out.push(Block { table: rows, area, letters, size, ..Default::default() });
            }
        }
    }
    text_blocks(lines, out);
}

fn text_blocks(lines: Vec<Line>, out: &mut Vec<Block>) {
    if lines.is_empty() {
        return;
    }
    let area = Area::all(lines.iter().map(|l| l.area));
    // what stands on one level is read as one line
    let mut all: Vec<(Line, bool)> = vec![];
    for row in rows(lines) {
        // the number of a heading stands a little before it
        let beside = row.windows(2).any(|p| p[1].area.x0 - p[0].area.x1 > if p[0].letters < 7 { 6.0 } else { 2.0 } * p[0].size);
        let mut it = row.into_iter();
        if let Some(mut l) = it.next() {
            it.for_each(|o| l.append(o));
            all.push((l, beside));
        }
    }
    let mut steps: Vec<f32> = all.windows(2).filter(|w| (w[0].0.size - w[1].0.size).abs() < 0.5).map(|w| (w[1].0.base - w[0].0.base) / w[0].0.size).filter(|s| *s > 0.8 && *s < 2.5).collect();
    steps.sort_by(f32::total_cmp);
    let step = steps.get(steps.len() / 3).copied().unwrap_or(1.2).clamp(1.0, 2.0);
    let from = out.len();
    let mut last: Option<Line> = None;
    for i in 0..all.len() {
        let (l, beside) = &all[i];
        let mark = l.words.first().filter(|_| l.words.len() > 1).and_then(|w| mark_of(&w.text));
        let goes_on = last.as_ref().filter(|_| out.len() > from).is_some_and(|p| {
            let gap = (l.base - p.base) / p.size.max(l.size);
            let alike = (l.size - p.size).abs() < 0.08 * p.size.max(l.size) && l.is_bold() == p.is_bold() && (p.is_capitals() == l.is_capitals() || l.letters < 8);
            // the first word would not have fitted into the line above
            let first = l.words.first().map_or(0.0, |w| w.x1 - w.x0);
            let full = p.area.x1 + first + 0.25 * l.size > area.x1 - 0.5 * l.size;
            let next = all.get(i + 1).map(|n| n.0.area.x0);
            let moved = l.area.x0 - p.area.x0;
            // the first line of a paragraph stands in, or all but the first do
            let begins = moved > 0.8 * l.size && !(full && next.is_some_and(|n| (n - l.area.x0).abs() < 0.3 * l.size)) && out.last().is_some_and(|b| b.mark.is_none());
            let back = moved < -0.8 * l.size && out.last().is_some_and(|b| b.lines > 1) && !p.text().ends_with(CUT);
            let ended = !full && p.text().ends_with(['.', '!', '?', ':', '。']);
            alike && gap > 0.0 && gap < step * 1.32 && mark.is_none() && !begins && !back && !ended
        });
        let text = l.text();
        match out.last_mut().filter(|_| goes_on) {
            Some(b) => {
                let p = last.as_ref();
                let full = p.is_some_and(|p| p.area.x1 + l.words.first().map_or(0.0, |w| w.x1 - w.x0) + 0.25 * l.size > area.x1 - 0.12 * area.wide()) || b.bold || b.size > 13.0;
                if full || b.text.ends_with(CUT) {
                    add(&mut b.text, &text);
                } else {
                    b.text.push('\n');
                    b.text.push_str(&text);
                }
                (b.area, b.lines, b.letters, b.beside) = (b.area.with(l.area), b.lines + 1, b.letters + l.letters, b.beside | beside);
            }
            None => {
                let above = last.as_ref().map_or(9.0, |p| (l.base - p.base) / (step * p.size.max(1.0)));
                let mark = mark.map(|_| l.words[0].text.clone());
                out.push(Block { text, area: l.area, size: l.size, bold: l.is_bold(), lines: 1, letters: l.letters, mark, beside: *beside, above, ..Default::default() });
            }
        }
        last = Some(l.clone());
    }
}

// ---- The document

/// A page after it was read: its number, its size and what is on it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Laid {
    pub page: u32,
    pub high: f32,
    pub blocks: Vec<Block>,
    /// What people wrote onto it.
    pub notes: Vec<String>,
}

impl Laid {
    pub fn letters(&self) -> usize {
        self.blocks.iter().map(|b| b.letters as usize).sum()
    }
    /// Where its tables are.
    pub fn tables(&self) -> impl Iterator<Item = Area> {
        self.blocks.iter().filter(|b| !b.table.is_empty()).map(|b| b.area)
    }
}

/// The size most of the text is written in.
fn body_size(pages: &[Laid]) -> f32 {
    let mut of: HashMap<i32, u64> = HashMap::new();
    for b in pages.iter().flat_map(|p| &p.blocks).filter(|b| b.size > 0.0) {
        *of.entry((b.size * 2.0).round() as i32).or_default() += b.letters as u64;
    }
    of.into_iter().max_by_key(|o| (o.1, o.0)).map_or(10.0, |o| o.0 as f32 / 2.0)
}

/// Puts the lines of long headings together: they stand further apart than those of the text, and often in the middle.
fn whole_headings(p: &mut Laid, body: f32) {
    let mut out: Vec<Block> = Vec::with_capacity(p.blocks.len());
    for b in std::mem::take(&mut p.blocks) {
        let stands_out = |b: &Block| b.table.is_empty() && (b.size >= body * 1.16 || b.bold) && !b.beside;
        match out.last_mut() {
            Some(a) if stands_out(a) && stands_out(&b) && b.mark.is_none() && (a.size - b.size).abs() < 0.05 * a.size && a.bold == b.bold && a.lines + b.lines < 5 && a.letters + b.letters < 200
                && b.area.y0 - a.area.y1 < 0.75 * a.size && b.area.y0 > a.area.y0 && b.area.x0 < a.area.x1 && a.area.x0 < b.area.x1
                // a line that had room for more was the end of it, but where all stand in the middle
                && ((a.area.mid().0 - b.area.mid().0).abs() < 0.6 * a.size || a.area.x1 - a.area.x0 > 0.8 * (b.area.x1 - b.area.x0)) && !a.text.ends_with(['.', '!', '?', ':']) =>
            {
                add(&mut a.text, &b.text);
                (a.area, a.lines, a.letters) = (a.area.with(b.area), a.lines + b.lines, a.letters + b.letters);
            }
            // the number of a chapter above its name
            Some(a) if b.table.is_empty() && a.table.is_empty() && a.lines == 1 && a.size >= body * 1.3 && b.size >= body * 1.3 && a.text.len() < 6 && a.text.chars().all(|c| c.is_ascii_digit() || matches!(c, 'I' | 'V' | 'X' | '.')) && b.area.y0 - a.area.y1 < 2.0 * a.size && b.area.y0 > a.area.y0 => {
                a.text.push(' ');
                a.text.push_str(&b.text);
                (a.area, a.lines, a.letters, a.bold) = (a.area.with(b.area), a.lines + b.lines, a.letters + b.letters, a.bold || b.bold);
            }
            _ => out.push(b),
        }
    }
    p.blocks = out;
}

/// Whether a block names what comes after it, and how far it stands out.
fn is_heading(b: &Block, next: Option<&Block>, body: f32) -> bool {
    if !b.table.is_empty() || b.lines > 4 || b.letters < 3 || b.letters > 220 || b.text.contains('\n') && b.lines > 3 {
        return false;
    }
    let t = b.text.trim();
    let alphabetic = t.chars().filter(|c| c.is_alphabetic()).count();
    if alphabetic < 3 || alphabetic * 2 < t.chars().filter(|c| !c.is_whitespace()).count() || t.ends_with(['.', ',', ';']) && b.size < body * 1.3 {
        return false;
    }
    if is_caption(t) && b.size < body * 1.3 {
        return false;
    }
    let capitals = t.chars().all(|c| !c.is_lowercase()) && alphabetic > 3;
    let alone = !b.beside;
    let after = next.is_some_and(|n| !n.bold || n.size < b.size * 0.95 || !n.table.is_empty());
    match () {
        _ if b.mark.as_deref().and_then(mark_of) == Some("-") => false,
        _ if b.size >= body * 1.16 => true,
        _ if b.bold && b.size >= body * 0.95 => alone && after && b.lines < 4,
        _ if capitals && b.size >= body * 0.88 => alone && b.above > 1.2 && b.lines < 3,
        _ => false,
    }
}

/// Writes all pages, headings by how much they stand out in the whole document, without what is at the head and foot of
/// page after page.
fn write(mut pages: Vec<Laid>, out: &mut Sections) {
    let body = body_size(&pages);
    running(&mut pages);
    pages.iter_mut().for_each(|p| whole_headings(p, body));
    let mut words: HashMap<String, u32> = HashMap::new();
    let cut = |b: &Block| b.text.contains(CUT) || b.table.iter().flatten().any(|c| c.contains(CUT));
    if pages.iter().flat_map(|p| &p.blocks).any(cut) {
        for w in pages.iter().flat_map(|p| &p.blocks).flat_map(|b| b.text.split(|c: char| !c.is_alphanumeric())).filter(|w| w.len() > 2) {
            *words.entry(w.to_lowercase()).or_default() += 1;
        }
    }
    let whole = |s: &str| if s.contains(CUT) { mended(s, &words) } else { s.to_string() };
    let mut sizes: Vec<i32> = vec![];
    for p in &pages {
        for (i, b) in p.blocks.iter().enumerate() {
            if is_heading(b, p.blocks.get(i + 1), body) {
                sizes.push((b.size * 2.0).round() as i32);
            }
        }
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    sizes.dedup_by(|a, b| (*b - *a) * 12 < *b);
    for p in &pages {
        if out.full() {
            break;
        }
        out.page(&format!("page {}", p.page));
        for (i, b) in p.blocks.iter().enumerate() {
            if !b.table.is_empty() {
                let rows: Vec<Vec<String>> = b.table.iter().map(|r| r.iter().map(|c| whole(c)).collect()).collect();
                if is_contents(&rows) || is_numbered(&rows) {
                    let own = !is_contents(&rows);
                    out.gap();
                    for r in &rows {
                        out.line(&r.iter().filter(|c| !c.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" "));
                        if own {
                            out.gap();
                        }
                    }
                    out.gap();
                } else {
                    out.table(&rows);
                }
            } else if is_heading(b, p.blocks.get(i + 1), body) {
                let size = (b.size * 2.0).round() as i32;
                let level = sizes.iter().filter(|s| (**s - size) * 12 >= **s).count() as u8 + 1;
                out.heading(level.min(6), &whole(&b.text));
            } else if let Some(m) = &b.mark {
                let said = b.text[m.len()..].trim_start();
                out.item(if mark_of(m) == Some("-") { "-" } else { m }, 0, &whole(said));
            } else {
                out.gap();
                out.line(&whole(&b.text));
                out.gap();
            }
        }
        for n in &p.notes {
            out.gap();
            out.line(n);
        }
    }
}

/// Pages as parts of a document, each with its number, in no more than `most` bytes.
pub(crate) fn written(pages: Vec<Laid>, most: usize) -> Vec<Part> {
    // what was read in time is also written when the time is over
    let mut out = Sections::new(most, Instant::now() + Duration::from_secs(20));
    write(pages, &mut out);
    out.done()
}

/// What one page says.
pub(crate) fn text_of(page: Laid, most: usize) -> String {
    let text = |p| if let Part::Text { text, .. } = p { text } else { String::new() };
    written(vec![page], most).into_iter().map(text).collect::<Vec<_>>().join("\n\n")
}

/// The list of what is in a book, each with its page: lines, not a table.
fn is_contents(rows: &[Vec<String>]) -> bool {
    let mut before = 0;
    let (mut pages, mut down) = (0, 0);
    for r in rows {
        let Some(last) = r.last().map(|c| c.trim_matches(|c: char| c == '.' || c == '…' || c.is_whitespace())).filter(|c| !c.is_empty()) else { continue };
        if let Ok(n) = last.parse::<u32>() {
            down += (n < before) as usize;
            before = n;
        } else if last.len() > 7 || !last.bytes().all(|b| matches!(b.to_ascii_lowercase(), b'i' | b'v' | b'x' | b'l' | b'c')) {
            return false;
        }
        pages += 1;
    }
    pages >= 3 && pages * 2 >= rows.len() && down * 6 <= pages && rows.first().is_some_and(|r| r.len() < 5) && rows.iter().filter(|r| r[..r.len() - 1].iter().any(|c| c.chars().filter(|c| c.is_alphabetic()).count() > 2)).count() * 4 >= rows.len() * 3
}

/// Notes with their numbers before them, or formulas with theirs after them: paragraphs, not a table.
fn is_numbered(rows: &[Vec<String>]) -> bool {
    let short = |c: &str| c.len() < 9 && (is_number(c) || mark_of(c).is_some() || c.starts_with('(') && c.ends_with(')'));
    let all = |i: usize| rows.iter().map(|r| r[i].as_str()).filter(|c| !c.is_empty()).all(short);
    let long = |i: usize| rows.iter().map(|r| r[i].chars().count()).sum::<usize>() > 14 * rows.len();
    rows[0].len() == 2 && (all(0) && long(1) || rows.iter().map(|r| r[1].as_str()).filter(|c| !c.is_empty()).all(|c| c.starts_with('(') && c.ends_with(')') && c.len() < 9) && long(0))
}

/// "before- and afterwards" is two words, each with a part they share.
const AND: &[&str] = &["and", "or", "und", "oder", "bzw", "et", "ou", "och", "og", "eller", "y", "e", "o", "i", "oraz", "lub", "nebo", "és"];

/// Words cut at the end of a line, made whole: with their hyphen where it is theirs. `words` says how often each word
/// is in the document.
fn mended(s: &str, words: &HashMap<String, u32>) -> String {
    let seen = |w: &str| words.get(w).copied().unwrap_or(0);
    let mut out = String::with_capacity(s.len());
    let mut parts = s.split(CUT).peekable();
    while let Some(p) = parts.next() {
        out.push_str(p);
        let Some(n) = parts.peek() else { break };
        let a: String = p.chars().rev().take_while(|c| c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
        let b: String = n.chars().take_while(|c| c.is_alphanumeric()).collect();
        let (low, next) = (a.to_lowercase(), b.to_lowercase());
        let whole = seen(&format!("{low}{next}")) > 0;
        let address = p.split_whitespace().next_back().is_some_and(|w| w.contains("://") || w.starts_with("www.") || w.contains('@'));
        out.push_str(match () {
            _ if AND.contains(&next.as_str()) && !whole => "- ",
            // nothing goes on, "X-ray", "south-West", "COVID-19"
            _ if b.is_empty() || b.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) || a.ends_with(char::is_uppercase) || address => "-",
            // both are words here, and the whole is not
            _ if low.len() > 2 && next.len() > 2 && seen(&low) > 1 && seen(&next) > 1 && !whole => "-",
            _ => "",
        });
    }
    out
}

/// Takes away what is said again at the head or the foot of the pages around, but for the first time, and the numbers
/// of the pages.
fn running(pages: &mut [Laid]) {
    if pages.len() < 3 {
        return;
    }
    // what a line says, and the same without the number of its page: the first or the last one in it. Other numbers
    // count, since only they may tell one bill from the next.
    let keys = |b: &Block, p: &Laid| {
        let (y, edge) = (b.area.mid().1, p.high * 0.12);
        if !b.table.is_empty() || b.lines > 3 || b.letters > 159 || y >= edge && y <= p.high - edge {
            return vec![];
        }
        let said: String = std::iter::once(if y < edge { '^' } else { '_' }).chain(b.text.to_lowercase().chars().filter(|c| !c.is_whitespace())).collect();
        let far = if said.contains(char::is_alphabetic) { 60 } else { 1000 };
        let digits = |c: char| c.is_ascii_digit();
        let first = said.find(digits).map(|i| (i, said[i..].find(|c| !digits(c)).map_or(said.len(), |n| i + n)));
        let last = said.rfind(digits).map(|i| (said[..i].rfind(|c| !digits(c)).map_or(0, |n| n + said[n..].chars().next().map_or(1, char::len_utf8)), i + 1));
        let mut v = vec![];
        for (from, to) in [first, last].into_iter().flatten() {
            if let Some(off) = said[from..to].parse::<i64>().ok().map(|n| n - p.page as i64).filter(|o| o.abs() < far) {
                v.push(format!("{}#{off}#{}", &said[..from], &said[to..]));
            }
        }
        v.push(said);
        v
    };
    let mut at: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, p) in pages.iter().enumerate() {
        for k in p.blocks.iter().flat_map(|b| keys(b, p)) {
            let on = at.entry(k).or_default();
            if on.last() != Some(&i) {
                on.push(i);
            }
        }
    }
    for (i, p) in pages.iter_mut().enumerate() {
        let again = |b: &Block| {
            keys(b, p).iter().filter_map(|k| at.get(k)).any(|on| {
                let near = on.iter().filter(|j| j.abs_diff(i) <= 6 && **j != i).count();
                near >= 2 && (on.first() != Some(&i) || b.letters < 6)
            })
        };
        let gone: Vec<bool> = p.blocks.iter().map(again).collect();
        // a page with nothing else keeps it
        if gone.contains(&false) {
            let mut gone = gone.into_iter();
            p.blocks.retain(|_| !gone.next().unwrap_or(false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where words begin, their level, their size, and what they say: a letter is half as wide as high.
    type Words<'a> = (f32, f32, f32, &'a str);

    fn laid(page: u32, of: &[Words], rules: &[Area]) -> Laid {
        let mut l = Lines::new(rules);
        for (x, base, size, s) in of {
            let mut x = *x;
            let (bold, s) = s.strip_prefix('*').map_or((false, *s), |s| (true, s));
            for c in s.chars() {
                match c {
                    ' ' => l.space(),
                    CUT => {}
                    _ => l.letter(Letter { c, x0: x, x1: x + size * 0.45, base: *base, size: *size, bold }),
                }
                x += size * 0.5;
            }
            l.end(s.ends_with(CUT));
        }
        Laid { page, high: 800.0, blocks: blocks(Sheet { lines: l.done(), rules: rules.to_vec(), turned: vec![] }), ..Default::default() }
    }

    fn page(of: &[Words], rules: &[Area]) -> String {
        text_of(laid(1, of, rules), 100_000)
    }

    /// Lines of text one under the other.
    fn text<'a>(x: f32, y: f32, of: &[&'a str]) -> Vec<Words<'a>> {
        of.iter().enumerate().map(|(i, s)| (x, y + 12.0 * i as f32, 10.0, *s)).collect()
    }

    const LEFT: [&str; 5] = ["The ferry leaves the old", "harbour at nine and is", "back before it is dark.", "Tickets are sold on the", "boat by the crew only."];
    const RIGHT: [&str; 5] = ["In winter there is one", "boat a week, on Friday.", "It takes the mail along", "and brings the bread to", "all houses of the isle."];

    #[test]
    fn two_columns_under_a_title() {
        let mut all = vec![(100.0, 60.0, 20.0, "A day on the island and on the water")];
        for (l, r) in text(50.0, 100.0, &LEFT).into_iter().zip(text(320.0, 100.0, &RIGHT)) {
            all.extend([l, r]);
        }
        assert_eq!(page(&all, &[]), format!("# A day on the island and on the water\n\n{}\n\n{}", LEFT.join(" "), RIGHT.join(" ")));
    }

    #[test]
    fn a_heading_over_two_lines_and_a_list() {
        let long = ["Everyone is on board half an hour before the time", "that stands on the board at the ticket office, and", "nobody goes home before the boat is tied up again."];
        let mut all = vec![(50.0, 60.0, 16.0, "*What the crew has to do before"), (50.0, 80.0, 16.0, "*the first boat leaves")];
        all.extend(text(50.0, 110.0, &long));
        all.extend([(50.0, 160.0, 10.0, "• Look at the ropes"), (50.0, 174.0, 10.0, "• Fill the tank and write down in the book of the"), (60.0, 186.0, 10.0, "boat how much went in"), (50.0, 200.0, 10.0, "• Ring the bell")]);
        assert_eq!(page(&all, &[]), format!("# What the crew has to do before the first boat leaves\n\n{}\n\n- Look at the ropes\n- Fill the tank and write down in the book of the boat how much went in\n- Ring the bell", long.join(" ")));
    }

    #[test]
    fn tables_with_lines_and_without() {
        let rows = [["Boat", "Seats", "Built"], ["Heron", "42", "1987"], ["Grey Seal", "118", "2004"], ["Tern", "12", "2019"]];
        let mut all = vec![];
        for (i, r) in rows.iter().enumerate() {
            for (j, c) in r.iter().enumerate() {
                all.push((60.0 + 120.0 * j as f32, 100.0 + 20.0 * i as f32, 10.0, *c));
            }
        }
        let table = "| Boat | Seats | Built |\n| --- | --- | --- |\n| Heron | 42 | 1987 |\n| Grey Seal | 118 | 2004 |\n| Tern | 12 | 2019 |";
        assert_eq!(page(&all, &[]), table);
        // the same between drawn lines, with a cell in two lines
        all.push((60.0, 171.0, 10.0, "(new)"));
        let level = (0..5).map(|i| 86.0 + 20.0 * i as f32 + if i == 4 { 12.0 } else { 0.0 }).map(|y| Area { x0: 50.0, x1: 400.0, y0: y, y1: y + 0.5 });
        let upright = [50.0, 170.0, 290.0, 400.0].map(|x| Area { x0: x, x1: x + 0.5, y0: 86.0, y1: 178.5 });
        assert_eq!(page(&all, &level.chain(upright).collect::<Vec<_>>()), table.replace("Tern", "Tern (new)"));
    }

    #[test]
    fn dots_that_lead_to_a_number() {
        let rows = [("Heron ............", "42", "7"), ("Grey Seal ........", "118", "31"), ("Tern .............", "9", "12")];
        let all: Vec<Words> = rows.iter().enumerate().flat_map(|(i, r)| {
            let y = 100.0 + 14.0 * i as f32;
            [(60.0, y, 10.0, r.0), (200.0, y, 10.0, r.1), (280.0, y, 10.0, r.2)]
        }).collect();
        assert_eq!(page(&all, &[]), "| Heron | 42 | 7 |\n| --- | --- | --- |\n| Grey Seal | 118 | 31 |\n| Tern | 9 | 12 |");
    }

    #[test]
    fn signs_have_no_spaces_between() {
        let scan = text(50.0, 100.0, &["現 象理解 の 重要性 を求 めて", "流体力学 を 教 育する Crowler の", "苦労は昔 から ある"]);
        assert_eq!(page(&scan, &[]), "現象理解の重要性を求めて流体力学を教育する Crowler の苦労は昔からある");
        // here it tells two things apart
        assert_eq!(page(&text(50.0, 100.0, &["営業本部の照明技術相談 東京", "受付時間は朝から夕方まで、", "毎月の最後の金曜日は休み"]), &[]), "営業本部の照明技術相談 東京受付時間は朝から夕方まで、毎月の最後の金曜日は休み");
    }

    #[test]
    fn hyphens_that_are_not_told_as_such() {
        let all = text(50.0, 100.0, &["The harbour master says that the har-", "bour is closed for boats with an X-", "ray on board, before- and after-", "wards, see https://example.org/on-", "land. Mend the stairs and the pre-", "and post-war walls by March, or -", "says the council - pay the COVID-", "19 bill of the long-term park-"]);
        assert_eq!(
            page(&all, &[]),
            "The harbour master says that the harbour is closed for boats with an X-ray on board, before- and afterwards, see https://example.org/on-land. Mend the stairs and the pre- and post-war walls by March, or - says the council - pay the COVID-19 bill of the long-term park-"
        );
        // "et" is a word of its own in other languages
        assert_eq!(page(&text(50.0, 100.0, &["One ticket is for one boat. No tick-", "et is given back on board of a boat."]), &[]), "One ticket is for one boat. No ticket is given back on board of a boat.");
    }

    #[test]
    fn words_cut_at_the_end_of_a_line() {
        let all = text(50.0, 100.0, &["The harbour master says that the har\u{2}", "bour is closed, and the long-term park\u{2}", "ing in it is as well, by order of the port"]);
        assert_eq!(page(&all, &[]), "The harbour master says that the harbour is closed, and the long-term parking in it is as well, by order of the port");
    }

    #[test]
    fn what_a_book_holds_is_no_table() {
        let all = [(60.0, 100.0, 10.0, "The first boats"), (400.0, 100.0, 10.0, "7"), (60.0, 114.0, 10.0, "The wall is built"), (400.0, 114.0, 10.0, "23"), (60.0, 128.0, 10.0, "After the storm"), (400.0, 128.0, 10.0, "61"), (60.0, 142.0, 10.0, "The harbour today"), (400.0, 142.0, 10.0, "88")];
        assert_eq!(page(&all, &[]), "The first boats 7\nThe wall is built 23\nAfter the storm 61\nThe harbour today 88");
    }

    #[test]
    fn what_is_said_on_every_page_is_said_once() {
        let heads: Vec<String> = (1..=6).map(|n| format!("Bill {} of the harbour office", 1000 + n)).collect();
        let feet: Vec<String> = (1..=6).map(|n| format!("Quay West, page {n} of 6")).collect();
        let own = ["Ropes and nets", "Two new sails", "Paint for the hull", "A box of candles", "Oil for the lamp", ""];
        let pages = (1..=6).map(|n| {
            let mut all = vec![(50.0, 30.0, 9.0, heads[n - 1].as_str()), (50.0, 780.0, 9.0, feet[n - 1].as_str()), (50.0, 70.0, 9.0, "The office is open from nine")];
            if n < 6 {
                all.push((50.0, 300.0, 10.0, own[n - 1]));
            }
            laid(n as u32, &all, &[])
        });
        let all = |pages: Vec<Laid>| format!("{:?}", written(pages, 100_000));
        let s = all(pages.collect());
        // the number of a bill is not the number of a page
        assert!(heads.iter().all(|h| s.contains(h.as_str())), "{s}");
        assert!(own.iter().all(|o| s.contains(o)));
        assert_eq!((s.matches("The office is open").count(), s.matches("Quay West").count()), (1, 1));
        // a page keeps what it has when there is nothing else
        let bare = all((1..=4).map(|n| laid(n, &[(50.0, 780.0, 9.0, feet[n as usize - 1].as_str())], &[])).collect());
        assert_eq!(bare.matches("Quay West").count(), 4);
    }

    #[test]
    fn a_page_written_from_right_to_left() {
        // from its right side: two words, a name of two words, a word, two numbers and a word
        let mut all: Vec<Letter> = vec![];
        let mut x = 500.0;
        for w in ["לוח", "הרציף", "Quay West", "היום", "25", "30", "סירות"] {
            let from = x - 5.0 * w.chars().count() as f32;
            for (i, c) in w.chars().enumerate().filter(|(_, c)| *c != ' ') {
                let at = if is_right_to_left(c) { x - 5.0 * (i + 1) as f32 } else { from + 5.0 * i as f32 };
                all.push(Letter { c, x0: at, x1: at + 4.5, base: 100.0, size: 10.0, bold: false });
            }
            x = from - 3.0;
        }
        straighten(&mut all.iter_mut().collect::<Vec<_>>(), Some(600.0));
        let mut l = Lines::default();
        for (i, a) in all.iter().enumerate() {
            if i > 0 && a.x0 - all[i - 1].x1 > 1.0 {
                l.space();
            }
            l.letter(*a);
        }
        assert_eq!(l.texts(), ["לוח הרציף Quay West היום 25 30 סירות"]);
    }
}
