//! What was typed, understood: words, exact phrases, filters ("type:pdf from:dana after:march"), and what plain
//! words say about time and kind ("photos from last summer"). Filters are strict. What is read out of plain words
//! only lifts what fits, because it may also be just words.

use jiff::civil::{Date, Weekday, date};
use jiff::{ToSpan, Zoned};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::automatic::Automatic;
use crate::collections::{PART, is_folder};
use crate::model::{Group, Kind, Millis};
use crate::words::{Words, fold, is_common, stemmed};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub typed: String,
    /// What is searched for, without the filters: what the meaning model is given.
    pub plain: String,
    pub words: Vec<QWord>,
    pub phrases: Vec<Vec<String>>,
    pub without: Vec<String>,
    pub filter: Filter,
    pub hints: Vec<Hint>,
    /// It reads like a question or a description rather than a name.
    pub asks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QWord {
    /// Folded, as typed.
    pub raw: String,
    /// As in the index.
    pub stem: String,
    /// Its parts, for names glued together.
    pub parts: Vec<String>,
    /// Still being typed: it may be only the start of a word.
    pub open: bool,
    pub common: bool,
    /// The hint it is part of.
    pub hint: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    /// The words it was read from.
    pub said: String,
    pub what: HintKind,
}
#[derive(Clone, Debug, PartialEq)]
pub enum HintKind {
    Time(Millis, Millis),
    Kinds(Vec<Kind>, Option<&'static str>),
    Source(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub groups: Vec<Group>,
    pub kinds: Vec<Kind>,
    /// Collections, by id: what is in one of them. None: all but what a collection keeps apart, as in "everything".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<String>,
    /// Source ids.
    pub sources: Vec<String>,
    /// File name endings.
    pub exts: Vec<String>,
    pub people: Vec<String>,
    pub places: Vec<String>,
    pub categories: Vec<String>,
    pub after: Option<Millis>,
    pub before: Option<Millis>,
    pub pinned: bool,
    /// Only what there is a picture of: photos, and documents and web pages that were looked at.
    pub looks: bool,
    /// None of these, whatever else is asked for.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub without: Vec<Group>,
    /// Nor what is in one of these collections.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_in: Vec<String>,
    /// By what an item was handed in with under `extra`: the value it must have there, or a list of which one will do.
    /// Where the item has a list, one of its entries has to fit.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

impl Filter {
    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }
    /// Both must hold.
    pub fn and(mut self, o: &Filter) -> Filter {
        for (a, b) in [(&mut self.collections, &o.collections), (&mut self.not_in, &o.not_in), (&mut self.sources, &o.sources), (&mut self.exts, &o.exts), (&mut self.people, &o.people), (&mut self.places, &o.places), (&mut self.categories, &o.categories)] {
            a.extend(b.iter().cloned());
        }
        self.groups.extend(&o.groups);
        self.kinds.extend(&o.kinds);
        self.without.extend(&o.without);
        self.after = self.after.max(o.after);
        self.before = match (self.before, o.before) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        self.pinned |= o.pinned;
        self.looks |= o.looks;
        self.extra.extend(o.extra.clone());
        self
    }
}

/// What sources and collections are called: the id of each and its name, for collections with the names of those that it
/// is a part of before it ("Taxes/2025").
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub sources: Vec<(String, String)>,
    pub collections: Vec<(String, String)>,
    /// Those that are there by themselves, under each name that they have.
    pub automatic: Vec<(String, String)>,
}

/// Reads what was typed. `open`: the last word may still be growing.
pub fn read(typed: &str, known: &Known, open: bool, today: &Zoned) -> Query {
    understood(typed, tokens(typed), known, open, today)
}
/// Takes a text as it is: quotes, a minus or a "from:" in it are not meant for the search.
pub fn as_is(text: &str, open: bool, today: &Zoned) -> Query {
    understood(text, vec![Token::Plain(text.trim().to_string())], &Known::default(), open, today)
}

fn understood(typed: &str, tokens: Vec<Token>, known: &Known, open: bool, today: &Zoned) -> Query {
    let mut q = Query { typed: typed.to_string(), ..Default::default() };
    let mut plain: Vec<String> = vec![];
    let mut last_open = false;
    for t in tokens {
        match t {
            Token::Phrase(p) => {
                let w: Vec<String> = whole_words(&p).into_iter().map(|w| w.stem).collect();
                if w.len() > 1 {
                    q.phrases.push(w);
                }
                plain.push(p);
                last_open = false;
            }
            Token::Not(w) => {
                q.without.extend(whole_words(&w).into_iter().map(|w| w.stem));
                last_open = false;
            }
            Token::Filter(k, v) => {
                last_open = false;
                if !set_filter(&mut q.filter, &k, &v, known, today) {
                    plain.push(format!("{k}:{v}"));
                }
            }
            Token::Plain(w) => {
                plain.push(w);
                last_open = open && !typed.ends_with(char::is_whitespace);
            }
        }
    }
    q.plain = plain.join(" ");
    q.words = whole_words(&q.plain);
    // the same word twice says it once
    let mut seen = std::collections::HashSet::new();
    let n = q.words.len();
    let mut i = 0;
    q.words.retain(|w| {
        i += 1;
        seen.insert(w.stem.clone()) || (i == n && last_open)
    });
    if last_open && let Some(w) = q.words.last_mut() {
        w.open = true;
    }
    // common words count only when there is nothing else
    if q.words.iter().all(|w| w.common) {
        q.words.iter_mut().for_each(|w| w.common = false);
    }
    read_hints(&mut q, &known.sources, today);
    let first = q.words.first().map_or("", |w| w.raw.as_str());
    q.asks = typed.trim_end().ends_with('?')
        || q.words.len() >= 6
        || (q.words.len() >= 3 && matches!(first, "what" | "who" | "when" | "where" | "which" | "why" | "how" | "whats" | "wheres" | "whos" | "did" | "does" | "is" | "are" | "can" | "should" | "tell" | "explain" | "summarize" | "summarise"));
    q
}

enum Token {
    Plain(String),
    Phrase(String),
    Not(String),
    Filter(String, String),
}

fn tokens(s: &str) -> Vec<Token> {
    let c: Vec<char> = s.chars().collect();
    let quote = |x: char| matches!(x, '"' | '“' | '”' | '„');
    let (mut out, mut i) = (vec![], 0);
    let quoted = |i: &mut usize| {
        *i += 1;
        let from = *i;
        while *i < c.len() && !quote(c[*i]) {
            *i += 1;
        }
        let t: String = c[from..*i].iter().collect();
        *i += 1;
        t
    };
    while i < c.len() {
        if c[i].is_whitespace() {
            i += 1;
        } else if quote(c[i]) {
            let p = quoted(&mut i);
            if !p.trim().is_empty() {
                out.push(Token::Phrase(p));
            }
        } else {
            let from = i;
            while i < c.len() && !c[i].is_whitespace() && !quote(c[i]) {
                i += 1;
            }
            let mut w: String = c[from..i].iter().collect();
            if let Some((k, v)) = w.split_once(':')
                && !k.is_empty()
                && k.chars().all(|x| x.is_ascii_alphabetic())
                && !v.starts_with("//")
            {
                let (k, mut v) = (k.to_lowercase(), v.to_string());
                if v.is_empty() && i < c.len() && quote(c[i]) {
                    v = quoted(&mut i);
                }
                if !v.is_empty() {
                    out.push(Token::Filter(k, v));
                    continue;
                }
                // "type:" with nothing after it yet: the user is about to say what
                if KEYS.contains(&k.as_str()) {
                    continue;
                }
            }
            if w.len() > 1 && w.starts_with('-') && w[1..].starts_with(char::is_alphanumeric) {
                out.push(Token::Not(w.split_off(1)));
            } else {
                out.push(Token::Plain(w));
            }
        }
    }
    out
}

const KEYS: &[&str] = &["type", "kind", "is", "in", "source", "app", "from", "by", "with", "to", "after", "since", "before", "until", "on", "date", "ext", "tag", "category", "site", "folder", "collection"];

fn whole_words(s: &str) -> Vec<QWord> {
    let words = Words::of(s);
    let mut out: Vec<QWord> = vec![];
    let mut until = 0;
    for (i, w) in words.iter().enumerate() {
        let cjk = !w.text.is_ascii() && s[w.from..w.to].chars().next().is_some_and(|c| c as u32 >= 0x0e00 && !c.is_lowercase() && !c.is_uppercase());
        if cjk {
            // pairs say more than single characters, which count only when they stand alone
            let single = s[w.from..w.to].chars().count() == 1;
            let paired = single && (0..words.len()).any(|j| j != i && words.get(j).from <= w.from && words.get(j).to >= w.to);
            if !paired {
                out.push(QWord { raw: w.text.into(), stem: w.text.into(), parts: vec![], open: false, common: false, hint: None });
            }
            continue;
        }
        if w.from < until {
            if let Some(l) = out.last_mut() {
                l.parts.push(w.text.to_string());
            }
            continue;
        }
        until = w.to;
        let raw = fold(&s[w.from..w.to]);
        out.push(QWord { common: is_common(&raw), stem: stemmed(&raw), raw, parts: vec![], open: false, hint: None });
    }
    out
}

/// Kinds by the words people use for them; the ending says more when there is one.
fn kinds_called(w: &str) -> Option<(Vec<Kind>, Option<&'static str>)> {
    use Kind::*;
    Some(match w {
        "photo" | "picture" | "image" | "pic" | "screenshot" | "wallpaper" => (vec![Image], None),
        "video" | "movie" | "clip" | "recording" => (vec![Video, Audio], None),
        "song" | "audio" | "podcast" => (vec![Audio], None),
        "pdf" => (vec![Document], Some("pdf")),
        "document" | "doc" | "docx" | "paper" | "letter" | "contract" => (vec![Document], None),
        "spreadsheet" | "excel" | "sheet" | "xlsx" | "csv" => (vec![Sheet], None),
        "slide" | "deck" | "presentation" | "powerpoint" | "keynote" | "pptx" => (vec![Slides], None),
        "email" | "mail" | "newsletter" => (vec![Mail], None),
        "message" | "chat" | "dm" | "text" | "conversation" => (vec![Message], None),
        "note" => (vec![Note], None),
        "meeting" | "event" | "appointment" | "calendar" => (vec![Event], None),
        "task" | "todo" | "reminder" => (vec![Task], None),
        "website" | "page" | "site" | "article" | "link" | "tab" => (vec![Page, Bookmark], None),
        "bookmark" => (vec![Bookmark], None),
        "contact" => (vec![Contact], None),
        "app" | "application" | "program" => (vec![App], None),
        "folder" | "directory" => (vec![Folder], None),
        "code" | "script" | "function" | "repo" => (vec![Code, Post], None),
        "issue" | "ticket" | "pr" => (vec![Post], None),
        "session" => (vec![Session], None),
        _ => return None,
    })
}

/// Whether a source is the one named or belongs to it: "slack" is every workspace there, "outlook" also
/// "outlook-personal:ben".
pub fn is_of(id: &str, named: &str) -> bool {
    id.strip_prefix(named).is_some_and(|r| r.is_empty() || r.starts_with(':') || r.starts_with('-') && r.contains(':'))
}

fn set_filter(f: &mut Filter, key: &str, value: &str, known: &Known, today: &Zoned) -> bool {
    let v = fold(value.trim());
    if v.is_empty() {
        return KEYS.contains(&key);
    }
    match key {
        "type" | "kind" | "is" => {
            let one = stemmed(&v);
            if key == "is" && matches!(v.as_str(), "pinned" | "starred") {
                f.pinned = true;
            } else if let Some(g) = Group::from_id(&v).or_else(|| Group::from_id(&format!("{one}s"))).filter(|g| Kind::from_id(&one).is_none_or(|k| k.group() == *g)) {
                f.groups.push(g);
            } else if let Some(k) = Kind::from_id(&v).or(Kind::from_id(&one)) {
                f.kinds.push(k);
            } else if let Some((kinds, ext)) = kinds_called(&one) {
                match ext {
                    Some(e) => f.exts.push(e.into()),
                    None => f.kinds.extend(kinds),
                }
            } else if v.len() <= 5 && v.chars().all(|c| c.is_ascii_alphanumeric()) {
                f.exts.push(v);
            } else {
                return false;
            }
        }
        "ext" => f.exts.push(v.trim_start_matches('.').to_string()),
        "in" | "source" | "app" | "site" | "folder" | "collection" => {
            // "Slack, Harbour Transport" goes by each of its words
            let called = |name: &str| { let n = fold(name); n.starts_with(&v) || n.split([' ', ',', '(']).any(|w| w.starts_with(&v)) };
            let of = |all: &[(String, String)], is: &dyn Fn(&str, &str) -> bool| all.iter().filter(|(id, name)| is(id, name)).map(|k| k.0.clone()).collect::<Vec<String>>();
            // the collection of that name goes before a source or a place, one that only begins so after the sources
            let last = |path: &str| path.rsplit(PART).next().unwrap_or_default().to_string();
            let whole = |id: &str, path: &str| id == v || fold(path) == v || fold(&last(path)) == v;
            let begun = |id: &str, name: &str| called(name) || id.starts_with(&v);
            let begun_part = |id: &str, path: &str| begun(id, &last(path)) || v.contains(PART) && fold(path).starts_with(&v);
            let exact = if matches!(key, "in" | "collection") { of(&known.collections, &whole) } else { vec![] };
            let sources = if exact.is_empty() && matches!(key, "in" | "source" | "app") { of(&known.sources, &begun) } else { vec![] };
            let mut some = if exact.is_empty() && sources.is_empty() && matches!(key, "in" | "collection") { of(&known.collections, &begun_part) } else { exact };
            if let Some(a) = Automatic::read(value).filter(|_| matches!(key, "in" | "collection")) {
                some = vec![a.to_string()];
            } else if some.is_empty() && sources.is_empty() && matches!(key, "in" | "collection") {
                // then those that nobody made: by a whole name, or by the beginning of one
                let named = |is: &dyn Fn(&str) -> bool| known.automatic.iter().find(|k| is(&fold(&k.1))).map(|k| k.0.clone());
                some = named(&|name| name == v).or_else(|| named(&|name| v.chars().count() > 2 && name.starts_with(&v))).into_iter().collect();
            }
            match () {
                () if !sources.is_empty() => f.sources.extend(sources),
                () if !some.is_empty() => f.collections.extend(some),
                // a folder, or the beginning of an address
                () if is_folder(value.trim()) => f.places.push(value.trim().to_string()),
                // there is none: nothing is found, and what is shown of the search says why
                () if key == "collection" => f.collections.push(v),
                () => f.places.push(value.trim().trim_start_matches(['~', '#']).to_string()),
            }
        }
        "from" | "by" | "with" | "to" => f.people.push(value.trim().trim_start_matches('@').to_string()),
        "tag" | "category" => f.categories.push(value.trim().to_string()),
        "after" | "since" | "before" | "until" | "on" | "date" => {
            let Some((from, to)) = span(&v, today) else { return false };
            match key {
                "after" => f.after = Some(if v.contains("ago") || v.ends_with(['d', 'w', 'm', 'y']) || from == to { from } else { from.max(f.after.unwrap_or(from)) }),
                "since" => f.after = Some(from),
                "before" => f.before = Some(from),
                "until" => f.before = Some(to),
                _ => (f.after, f.before) = (Some(from), Some(to)),
            }
        }
        _ => return false,
    }
    true
}

fn read_hints(q: &mut Query, sources: &[(String, String)], today: &Zoned) {
    // a lone word is what is looked for, not a remark about it
    if q.words.len() < 2 {
        return;
    }
    let raw: Vec<String> = q.words.iter().map(|w| w.raw.clone()).collect();
    let words: Vec<&str> = raw.iter().map(String::as_str).collect();
    let mut i = 0;
    while i < words.len() {
        if let Some((n, from, to)) = time_at(&words[i..], today) {
            add_hint(q, i, n, HintKind::Time(from, to));
            i += n;
            continue;
        }
        let w = &q.words[i];
        if !w.open || w.raw.len() > 3 {
            if let Some((kinds, ext)) = kinds_called(&w.stem) {
                add_hint(q, i, 1, HintKind::Kinds(kinds, ext));
            } else if sources.iter().any(|(id, _)| is_of(id, &w.raw)) && w.raw != "web" {
                let named = w.raw.clone();
                add_hint(q, i, 1, HintKind::Source(named));
            } else if let Some((id, _)) = sources.iter().find(|(_, name)| fold(name) == w.raw) {
                let id = id.clone();
                add_hint(q, i, 1, HintKind::Source(id));
            }
        }
        i += 1;
    }
    // all of it remarks and nothing to look for: then they are the words
    if q.words.iter().all(|w| w.hint.is_some() || w.common) && q.hints.len() == 1 {
        q.words.iter_mut().for_each(|w| w.hint = None);
    }
}

fn add_hint(q: &mut Query, at: usize, n: usize, what: HintKind) {
    let said = q.words[at..at + n].iter().map(|w| w.raw.as_str()).collect::<Vec<_>>().join(" ");
    let id = q.hints.len();
    q.words[at..at + n].iter_mut().for_each(|w| w.hint = Some(id));
    q.hints.push(Hint { said, what });
}

// ---- time in words

fn millis(d: Date, today: &Zoned) -> Millis {
    d.to_zoned(today.time_zone().clone()).map_or(0, |z| z.timestamp().as_millisecond())
}

fn month(w: &str) -> Option<i8> {
    const M: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    M.iter().position(|m| *m == w || (w.len() >= 3 && w != "mar" && w != "may" && *m != "may" && m.starts_with(w) && (w.len() == 3 || w == "sept"))).map(|i| i as i8 + 1).or((w == "mar").then_some(3))
}
fn weekday(w: &str) -> Option<Weekday> {
    use Weekday::*;
    [("monday", Monday), ("tuesday", Tuesday), ("wednesday", Wednesday), ("thursday", Thursday), ("friday", Friday), ("saturday", Saturday), ("sunday", Sunday)].into_iter().find(|(n, _)| *n == w).map(|x| x.1)
}
fn number(w: &str) -> Option<i32> {
    const N: [&str; 13] = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    w.parse().ok().or_else(|| N.iter().position(|n| *n == w).map(|n| n as i32)).or(matches!(w, "a" | "an").then_some(1)).or((w == "couple" || w == "few").then_some(3))
}
fn year(w: &str, today: Date) -> Option<i16> {
    (w.len() == 4).then(|| w.parse::<i16>().ok()).flatten().filter(|y| (1970..=today.year() + 2).contains(y))
}
fn day(w: &str) -> Option<i8> {
    let n = w.trim_end_matches(|c: char| c.is_alphabetic());
    (w.len() - n.len() <= 2).then(|| n.parse::<i8>().ok()).flatten().filter(|d| (1..=31).contains(d))
}
/// A month, the latest one that has begun when no year is said.
fn month_span(m: i8, y: Option<i16>, today: Date) -> (Date, Date) {
    let y = y.unwrap_or(if m > today.month() { today.year() - 1 } else { today.year() });
    let from = date(y, m, 1);
    (from, from.saturating_add(1.month()))
}
fn back(today: Date, n: i32, unit: &str) -> Option<Date> {
    Some(match unit.trim_end_matches('s') {
        "day" | "d" => today.saturating_sub(n.days()),
        "week" | "w" => today.saturating_sub(n.weeks()),
        "month" | "m" => today.saturating_sub(n.months()),
        "year" | "y" => today.saturating_sub(n.years()),
        _ => return None,
    })
}

/// A time said at the start of these words: how many of them, and from when to when.
fn time_at(w: &[&str], now: &Zoned) -> Option<(usize, Millis, Millis)> {
    let today = now.date();
    let at = |i: usize| w.get(i).copied().unwrap_or("");
    let got = |n: usize, a: Date, b: Date| Some((n, millis(a, now), millis(b, now)));
    let tomorrow = today.saturating_add(1.day());
    let monday = today.saturating_sub((today.weekday().to_monday_zero_offset() as i32).days());
    match at(0) {
        "today" => return got(1, today, tomorrow),
        "yesterday" => return got(1, today.saturating_sub(1.day()), today),
        "tomorrow" => return got(1, tomorrow, tomorrow.saturating_add(1.day())),
        "recent" | "recently" | "latest" => return got(1, today.saturating_sub(14.days()), tomorrow),
        "this" | "last" | "past" | "previous" | "next" => {
            let this = at(0) == "this";
            let (one, ahead) = (|n: usize, a: Date, b: Date| got(n, a, b), at(0) == "next");
            match at(1) {
                "week" if this => return one(2, monday, monday.saturating_add(1.week())),
                "week" if ahead => return one(2, monday.saturating_add(1.week()), monday.saturating_add(2.weeks())),
                "week" => return one(2, monday.saturating_sub(1.week()), monday),
                "weekend" => {
                    let sat = if this { monday.saturating_add(5.days()) } else { monday.saturating_sub(2.days()) };
                    return one(2, sat, sat.saturating_add(2.days()));
                }
                "month" => {
                    let m = today.first_of_month().saturating_add(if this { 0 } else if ahead { 1 } else { -1 }.months());
                    return one(2, m, m.saturating_add(1.month()));
                }
                "year" => {
                    let y = today.year() + if this { 0 } else if ahead { 1 } else { -1 };
                    return one(2, date(y, 1, 1), date(y + 1, 1, 1));
                }
                "night" | "evening" if !ahead => return one(2, today.saturating_sub(1.day()), tomorrow),
                "morning" | "afternoon" if this => return one(2, today, tomorrow),
                "spring" | "summer" | "autumn" | "fall" | "winter" if !ahead => {
                    let m = match at(1) { "spring" => 3, "summer" => 6, "winter" => 12, _ => 9 };
                    let y = if m > today.month() || (!this && m + 2 >= today.month()) { today.year() - 1 } else { today.year() };
                    let from = date(y, m, 1);
                    return one(2, from, from.saturating_add(3.months()));
                }
                _ => {}
            }
            if let Some(m) = month(at(1)) {
                let (mut a, mut b) = month_span(m, year(at(2), today), today);
                if !this && !ahead && a == today.first_of_month() {
                    (a, b) = (a.saturating_sub(1.year()), b.saturating_sub(1.year()));
                }
                return got(if year(at(2), today).is_some() { 3 } else { 2 }, a, b);
            }
            if let Some(d) = weekday(at(1)) {
                let mut x = today.saturating_sub(1.day());
                while x.weekday() != d {
                    x = x.saturating_sub(1.day());
                }
                return got(2, x, x.saturating_add(1.day()));
            }
            if !this && !ahead && let Some(n) = number(at(1)) && let Some(from) = back(today, n, at(2)) {
                return got(3, from, tomorrow);
            }
        }
        _ => {}
    }
    // "3 weeks ago", "a couple of months ago"
    if let Some(n) = number(at(0)) {
        let skip = if at(1) == "of" { 2 } else { 1 };
        if at(skip + 1) == "ago" && let Some(x) = back(today, n, at(skip)) {
            let give = match at(skip).trim_end_matches('s') { "day" => 1, "week" => 5, "month" => 20, _ => 200 };
            return got(skip + 2, x.saturating_sub(if n > 0 && give > 1 { give } else { 0 }.days()), x.saturating_add(give.days()));
        }
    }
    // "in march 2025", "12 november", "november 12 2026", "november"
    let lead = usize::from(matches!(at(0), "in" | "on" | "from" | "since" | "during"));
    let (a, b) = (at(lead), at(lead + 1));
    if let (Some(d), Some(m)) = (day(a), month(b)) {
        let y = year(at(lead + 2), today);
        let (from, _) = month_span(m, y, today);
        if let Ok(x) = Date::new(from.year(), m, d) {
            return got(lead + if y.is_some() { 3 } else { 2 }, x, x.saturating_add(1.day()));
        }
    }
    if let Some(m) = month(a) {
        if let Some(d) = day(b).filter(|_| year(b, today).is_none()) {
            let y = year(at(lead + 2), today);
            if let Ok(x) = Date::new(month_span(m, y, today).0.year(), m, d) {
                return got(lead + if y.is_some() { 3 } else { 2 }, x, x.saturating_add(1.day()));
            }
        }
        let y = year(b, today);
        // "may", "march" and "august" alone are too often other words
        if y.is_some() || lead == 1 || !matches!(a, "may" | "march" | "august") {
            let (x, z) = month_span(m, y, today);
            return got(lead + if y.is_some() { 2 } else { 1 }, x, z);
        }
    }
    if let Some(y) = year(a, today) {
        // 2026 11 12, as the words of 2026-11-12
        if let (Ok(m), Ok(d)) = (b.parse::<i8>(), at(lead + 2).parse::<i8>())
            && let Ok(x) = Date::new(y, m, d)
        {
            return got(lead + 3, x, x.saturating_add(1.day()));
        }
        return got(lead + 1, date(y, 1, 1), date(y + 1, 1, 1));
    }
    if lead == 1 && let Some(d) = weekday(a) {
        let mut x = today;
        while x.weekday() != d {
            x = x.saturating_sub(1.day());
        }
        return got(2, x, x.saturating_add(1.day()));
    }
    None
}

/// A time given to a filter: "2026-11-12", "2026-11", "3w", "last week", "march".
fn span(v: &str, now: &Zoned) -> Option<(Millis, Millis)> {
    let today = now.date();
    if let Some(unit) = v.chars().last().filter(|c| matches!(c, 'd' | 'w' | 'm' | 'y'))
        && let Ok(n) = v[..v.len() - 1].parse::<i32>()
    {
        let x = back(today, n, &unit.to_string())?;
        return Some((millis(x, now), millis(today.saturating_add(1.day()), now)));
    }
    let p: Vec<&str> = v.split(['-', '/', '.']).collect();
    if let [y, m] = p[..]
        && let (Some(y), Ok(m @ 1..=12)) = (year(y, today), m.parse::<i8>())
    {
        let (a, b) = month_span(m, Some(y), today);
        return Some((millis(a, now), millis(b, now)));
    }
    let words: Vec<&str> = v.split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()).collect();
    // one word given to a filter is meant as a time, whatever else it could be
    if let [one] = words[..] {
        if let Some(m) = month(one) {
            let (a, b) = month_span(m, None, today);
            return Some((millis(a, now), millis(b, now)));
        }
        if weekday(one).is_some() {
            return time_at(&["on", one], now).map(|(_, a, b)| (a, b));
        }
    }
    time_at(&words, now).filter(|(n, ..)| *n == words.len()).map(|(_, a, b)| (a, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thursday 12 November 2026, noon.
    fn today() -> Zoned {
        date(2026, 11, 12).at(12, 0, 0, 0).in_tz("Europe/Lisbon").unwrap()
    }
    fn known() -> Known {
        let of = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
        Known { sources: of(&[("files", "Files"), ("slack", "Slack"), ("chrome", "Chrome"), ("whatsapp", "WhatsApp")]), collections: of(&[("tax-papers", "Tax papers"), ("y25", "Tax papers/2025"), ("chrome-2", "Chrome"), ("code", "Code")]), ..Known::default() }
    }
    fn ask(s: &str) -> Query {
        read(s, &known(), true, &today())
    }
    fn days(a: Millis, b: Millis) -> (String, String) {
        let d = |m: Millis| jiff::Timestamp::from_millisecond(m).unwrap().in_tz("Europe/Lisbon").unwrap().date().to_string();
        (d(a), d(b))
    }
    fn time(s: &str) -> (String, String) {
        match ask(s).hints.iter().find_map(|h| if let HintKind::Time(a, b) = h.what { Some(days(a, b)) } else { None }) {
            Some(x) => x,
            None => panic!("no time read in {s:?}"),
        }
    }

    #[test]
    fn words_phrases_and_leaving_out() {
        let q = ask("tile \"hand painted\" Invoices -draft qu");
        assert_eq!(q.words.iter().map(|w| w.stem.as_str()).collect::<Vec<_>>(), ["tile", "hand", "painted", "invoice", "qu"]);
        assert_eq!((q.phrases, q.without), (vec![vec!["hand".to_string(), "painted".into()]], vec!["draft".to_string()]));
        assert!(q.words[4].open && !q.words[3].open);
        assert!(!ask("tile ").words[0].open);
        assert_eq!(q.plain, "tile hand painted Invoices qu");
        // a dash inside a word is not a "without"
        assert_eq!(ask("e-mail 2026-11").without.len(), 0);
    }

    #[test]
    fn filters() {
        let f = ask("lease type:pdf in:slack from:\"Dana Reyes\" after:2026-03 before:2026-11-01").filter;
        assert_eq!((f.exts, f.sources, f.people), (vec!["pdf".to_string()], vec!["slack".to_string()], vec!["Dana Reyes".to_string()]));
        assert_eq!(days(f.after.unwrap(), f.before.unwrap()), ("2026-03-01".into(), "2026-11-01".into()));
        assert_eq!(ask("type:mail x").filter.groups, [Group::Mail]);
        assert_eq!(ask("type:photos x").filter.kinds, [Kind::Image]);
        assert_eq!(ask("type:pictures x").filter.groups, [Group::Pictures]);
        assert_eq!(ask("in:#design x").filter.places, ["design"]);
        assert_eq!(days(ask("after:3w x").filter.after.unwrap(), 0).0, "2026-10-22");
        assert_eq!(days(ask("since:yesterday x").filter.after.unwrap(), 0).0, "2026-11-11");
        assert!(ask("is:pinned").filter.pinned);
        // a collection by its name, also where a source is called the same; what only begins so may be one or the other
        assert_eq!(ask("collection:code x").filter.collections, ["code"]);
        assert_eq!((ask("in:\"tax papers\" x").filter.collections, ask("in:tax x").filter.collections), (vec!["tax-papers".to_string()], vec!["tax-papers".to_string()]));
        assert_eq!((ask("in:chrome x").filter.collections, ask("in:chro x").filter.sources, ask("source:chrome x").filter.sources), (vec!["chrome-2".to_string()], vec!["chrome".to_string()], vec!["chrome".to_string()]));
        let none = ask("collection:boats lease").filter;
        assert!(none.collections == ["boats"] && none.places.is_empty() && ask("folder:code x").filter.places == ["code"]);
        // a part by its own name, by the way to it, or by how that begins; and a folder by its path, as it was typed
        assert_eq!(["in:2025 x", "in:papers/2025 x", "in:\"tax papers/2025\" x", "in:\"tax papers/2\" x"].map(|t| ask(t).filter.collections), [vec!["y25".to_string()], vec![], vec!["y25".into()], vec!["y25".into()]]);
        assert_eq!((ask("in:~/Code/ferry x").filter.places, ask("in:https://x.org/a x").filter.places, ask("in:papers/2025 x").filter.places), (vec!["~/Code/ferry".to_string()], vec!["https://x.org/a".to_string()], vec!["papers/2025".to_string()]));
        // not a filter: stays part of the words; and an address is one
        assert_eq!(ask("ratio:16 http://x.org/a").words.len(), 6);
        // about to say which type
        assert!(ask("lease type:").filter.is_empty() && ask("lease type:").words.len() == 1);
    }

    #[test]
    fn times_in_words() {
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(time("photos from yesterday"), t("2026-11-11", "2026-11-12"));
        assert_eq!(time("notes last week"), t("2026-11-02", "2026-11-09"));
        assert_eq!(time("trip last summer"), t("2026-06-01", "2026-09-01"));
        assert_eq!(time("trip last november"), t("2025-11-01", "2025-12-01"));
        assert_eq!(time("invoice in march"), t("2026-03-01", "2026-04-01"));
        assert_eq!(time("invoice december"), t("2025-12-01", "2026-01-01"));
        assert_eq!(time("lease march 2024"), t("2024-03-01", "2024-04-01"));
        assert_eq!(time("call 3 november"), t("2026-11-03", "2026-11-04"));
        assert_eq!(time("call november 3rd 2025"), t("2025-11-03", "2025-11-04"));
        assert_eq!(time("tiles 2 weeks ago"), t("2026-10-24", "2026-11-03"));
        assert_eq!(time("mail last 10 days"), t("2026-11-02", "2026-11-13"));
        assert_eq!(time("mail 2026-11-02"), t("2026-11-02", "2026-11-03"));
        assert_eq!(time("tax return 2024"), t("2024-01-01", "2025-01-01"));
        assert_eq!(time("standup last friday"), t("2026-11-06", "2026-11-07"));
        // words that only look like it
        for s in ["may contain nuts", "march of the penguins", "room 1200 plan", "the last one"] {
            assert!(!ask(s).hints.iter().any(|h| matches!(h.what, HintKind::Time(..))), "{s}");
        }
    }

    #[test]
    fn kinds_and_sources_in_words() {
        let q = ask("photos of the blue tiles on whatsapp ");
        assert_eq!(q.hints.len(), 2);
        assert_eq!(q.hints[0].what, HintKind::Kinds(vec![Kind::Image], None));
        assert_eq!(q.hints[1].what, HintKind::Source("whatsapp".into()));
        assert_eq!(q.words.iter().filter(|w| w.hint.is_none() && !w.common).map(|w| w.stem.as_str()).collect::<Vec<_>>(), ["blue", "tile"]);
        // every account of a service goes by its name
        let known = Known { sources: [("slack:harbour", "Slack, Harbour Transport"), ("outlook-personal:ben", "Outlook, ben@example.org"), ("claude-code", "Claude Code"), ("web:docs", "Docs")].map(|(a, b)| (a.to_string(), b.to_string())).into(), ..Default::default() };
        let named = |s: &str| read(s, &known, false, &Zoned::now()).hints.into_iter().map(|h| h.what).collect::<Vec<_>>();
        assert_eq!(named("ferry timetable slack"), [HintKind::Source("slack".into())]);
        assert_eq!(named("invoice outlook"), [HintKind::Source("outlook".into())]);
        assert!(named("web design").is_empty() && named("claude monet").is_empty());
        assert!(is_of("outlook-personal:ben", "outlook") && is_of("slack:harbour", "slack") && !is_of("claude-code", "claude") && !is_of("slack:harbour", "sla"));
        assert_eq!(read("ferry in:harbour", &known, false, &Zoned::now()).filter.sources, ["slack:harbour"]);
        // a lone word is what is looked for
        assert!(ask("slack").hints.is_empty());
        assert!(ask("last week").words.iter().all(|w| w.hint.is_none()));
    }

    #[test]
    fn questions() {
        assert!(ask("when can I move out of my flat").asks && ask("rent?").asks);
        assert!(!ask("tile quote").asks);
    }

    #[test]
    fn glued_names_and_other_scripts() {
        let q = ask("getUserName 東京都");
        assert_eq!((q.words[0].stem.as_str(), q.words[0].parts.len()), ("getusername", 3));
        assert_eq!(q.words[1..].iter().map(|w| w.stem.as_str()).collect::<Vec<_>>(), ["東京", "京都"]);
        assert_eq!(ask("Σαμαρίνας").words[0].stem, "σαμαρινασ");
    }
}
