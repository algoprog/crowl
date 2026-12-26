//! What is worth learning by what it means. Everything is found by its words, which costs next to nothing. Learning a
//! passage keeps the model busy for a thirtieth of a second, and a picture for a quarter: half a day for a million of
//! them. So that is done for what people write and look at. Code, logs and data are many, say little that way, and are
//! looked for by their words anyway.

use std::collections::{BTreeMap, HashMap};

use crate::chunk::OVERVIEW;
use crate::model::Kind;

/// What logs, lists and long tables go by among the kinds in the settings.
const DATA: &str = "data";
/// Code with notes between it.
pub(crate) const NOTEBOOK: &str = "application/x-ipynb+json";
/// Goes up when the rule here says something else than before, so that what is kept is gone over again.
const RULE: u32 = 1;

/// By kind, whether it is learned. What is not named is.
pub type Learn = BTreeMap<String, bool>;

/// A passage, as the rule sees it.
#[derive(Clone, Copy)]
pub struct Passage<'a> {
    pub text: &'a str,
    pub place: &'a str,
    pub picture: bool,
}

/// The name of a rule: what was gone over by it need not be again.
pub fn rule(learn: &Learn) -> String {
    format!("{RULE} {learn:?}")
}

/// Which passages of an item are learned.
pub fn learned(kind: Kind, name: &str, mime: &str, all: &[Passage], learn: &Learn) -> Vec<bool> {
    let on = |id: &str| learn.get(id).copied().unwrap_or(true);
    if !on(kind.id()) {
        return all.iter().map(|p| mime == NOTEBOOK && !p.picture && words(p.text) >= MOSTLY).collect();
    }
    if on(DATA) {
        return vec![true; all.len()];
    }
    let data = is_data(kind, name, mime, all);
    let (mut first, mut of_place, mut rows) = (true, HashMap::<&str, u32>::new(), 0);
    // the names of the columns and some rows say what a table is about, not a thousand more rows
    let mut goes_on = |place| {
        let n = of_place.entry(place).or_default();
        (*n, rows) = (*n + 1, rows + (*n < ROWS) as u32);
        *n > ROWS || rows > SHEETS
    };
    all.iter()
        .map(|p| {
            if p.picture {
                return true;
            }
            if data || p.text.chars().filter(|c| c.is_alphabetic()).take(LETTERS).count() < LETTERS {
                return false;
            }
            if p.place != OVERVIEW && kind == Kind::Sheet && goes_on(p.place) {
                return false;
            }
            // how it begins says what it is, also when that is mostly numbers
            std::mem::take(&mut first) || p.place == OVERVIEW || words(p.text) >= SOME
        })
        .collect()
}

/// "ok" and "42" mean nothing by themselves.
const LETTERS: usize = 4;
/// Passages learned of one table, and of all tables of an item.
const ROWS: u32 = 2;
const SHEETS: u32 = 12;
/// The least part of a passage that has to be words: less is numbers, addresses and signs.
const SOME: f32 = 0.25;
/// The same for a whole text file, and where text is not to be expected: in a file whose name does not say that it is
/// text, and between code.
const MOST: f32 = 0.35;
const MOSTLY: f32 = 0.6;
/// A text file of fewer passages takes no time to learn, whatever it is.
const LONG: usize = 4;

/// Logs, lists and tables kept as text; and licences, which come with every program and say the same each time.
fn is_data(kind: Kind, name: &str, mime: &str, all: &[Passage]) -> bool {
    if !matches!(kind, Kind::Document | Kind::File) || !(mime.is_empty() || mime.starts_with("text/")) {
        return false;
    }
    let low = name.to_lowercase();
    let stem = low.split(['.', '-', '_']).next().unwrap_or("");
    if [".log", ".out", ".err"].iter().any(|e| low.ends_with(e)) || low.contains(".log.") || matches!(stem, "license" | "licence" | "copying" | "unlicense") || name.starts_with("NOTICE") {
        return true;
    }
    if kind == Kind::Document && mime != "text/plain" {
        return false;
    }
    let texts: Vec<&str> = all.iter().filter(|p| !p.picture && p.place != OVERVIEW).map(|p| p.text).collect();
    if texts.len() < LONG {
        return false;
    }
    let mut of: Vec<f32> = texts.iter().map(|t| words(t)).collect();
    of.sort_by(f32::total_cmp);
    if of[of.len() / 2] < if kind == Kind::File { MOSTLY } else { MOST } {
        return true;
    }
    let lines: Vec<&str> = texts.iter().flat_map(|t| t.lines()).map(str::trim).filter(|l| !l.is_empty()).take(600).collect();
    // a word a line, hundreds of them: made for a program
    lines.len() >= 200 && lines.iter().filter(|l| l.is_ascii() && !l.contains(' ')).count() * 10 > lines.len() * 9 || written_by_a_program(&lines)
}

/// Lines that all begin with a time or a number, and go on with little that is words. In a chat or a diary the times
/// are followed by what somebody wrote.
fn written_by_a_program(lines: &[&str]) -> bool {
    let mut like: HashMap<String, Vec<&str>> = HashMap::new();
    for l in lines {
        let s = beginning(l);
        if s.matches('0').count() > 1 {
            like.entry(s).or_default().push(l);
        }
    }
    let Some(most) = like.into_values().max_by_key(Vec::len).filter(|m| m.len() * 5 > lines.len() * 2) else { return false };
    let rest: String = most.iter().map(|l| {
        let parts: Vec<&str> = l.split_whitespace().collect();
        let from = parts.iter().take(5).rposition(|p| p.bytes().any(|b| b.is_ascii_digit())).map_or(0, |i| i + 1);
        parts[from..].join(" ") + " "
    }).collect();
    words(&rest) < 0.8
}

/// How a line begins, all letters and all digits taken for the same: "a 0 0:0:" for "Jun 14 15:16:01".
fn beginning(line: &str) -> String {
    let mut s = String::new();
    for c in line.chars() {
        let c = match c {
            c if c.is_ascii_digit() => '0',
            c if c.is_alphabetic() => 'a',
            c if c.is_whitespace() => ' ',
            c => c,
        };
        if !matches!(c, '0' | 'a' | ' ') || !s.ends_with(c) {
            s.push(c);
        }
        if s.len() >= 8 {
            break;
        }
    }
    s
}

/// How much of a text is words, 0 to 1.
fn words(text: &str) -> f32 {
    let (mut some, mut all) = (0usize, 0usize);
    for w in text.split_whitespace() {
        if w.is_ascii() {
            // the marks of Markdown
            if w.bytes().all(|b| matches!(b, b'|' | b'-' | b'#' | b'>' | b'`')) {
                continue;
            }
            all += w.len();
            let bare = w.trim_matches(|c: char| c.is_ascii_punctuation());
            if !bare.is_empty() && bare.len() <= 40 && bare.bytes().all(|b| b.is_ascii_alphabetic() || matches!(b, b'\'' | b'-')) {
                some += w.len();
            }
        } else {
            // many scripts put no space between words
            for c in w.chars() {
                all += 1;
                some += c.is_alphabetic() as usize;
            }
        }
    }
    some as f32 / all.max(1) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Learn {
        crate::Config::default().indexing.learn
    }
    fn of(kind: Kind, name: &str, mime: &str, texts: &[&str], learn: &Learn) -> Vec<bool> {
        learned(kind, name, mime, &texts.iter().map(|t| Passage { text: t, place: "", picture: false }).collect::<Vec<_>>(), learn)
    }
    fn text(name: &str, texts: &[&str]) -> Vec<bool> {
        of(Kind::Document, name, "text/plain", texts, &plain())
    }
    /// Lines, some to a passage.
    fn cut(lines: Vec<String>) -> Vec<String> {
        lines.chunks(12).map(|c| c.join("\n")).collect()
    }
    fn whole(name: &str, lines: Vec<String>) -> bool {
        let cut = cut(lines);
        let got = text(name, &cut.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(got.iter().all(|g| *g == got[0]), "{name}: {got:?}");
        got[0]
    }

    #[test]
    fn what_people_write_is_learned_and_code_is_not() {
        let said = ["The boat to the island leaves at nine from the old harbour.", "It is back before dark."];
        for k in [Kind::Document, Kind::Mail, Kind::Message, Kind::Note, Kind::Page, Kind::Session, Kind::Slides] {
            assert_eq!(of(k, "ferry", "", &said, &plain()), [true, true], "{k:?}");
        }
        assert_eq!(of(Kind::Code, "ferry.rs", "text/x-source", &said, &plain()), [false, false]);
        // but the notes in a notebook are
        assert_eq!(of(Kind::Code, "ferry.ipynb", NOTEBOOK, &[said[0], "t = [(9, 15), (10, 45)]; ax.plot(t[0][1:], c='#0af')"], &plain()), [true, false]);
        // as the user says
        assert_eq!(of(Kind::Code, "ferry.rs", "text/x-source", &["let x = (1, 2);"], &Learn::new()), [true]);
        let no_mail = Learn::from([("mail".into(), false)]);
        assert_eq!(of(Kind::Mail, "Ferry", "", &said, &no_mail), [false, false]);
        assert_eq!(of(Kind::Note, "Ferry", "", &said, &no_mail), [true, true]);
        // pictures always, words that say nothing never
        let p = [Passage { text: "", place: "", picture: true }, Passage { text: "42 ok", place: "", picture: false }, Passage { text: "", place: "", picture: false }];
        assert_eq!(learned(Kind::Image, "a.jpg", "image/jpeg", &p, &plain()), [true, false, false]);
    }

    #[test]
    fn numbers_and_addresses_inside_a_document_are_left_out() {
        let links = "https://plants.example/shop/7123?ref=a81 https://plants.example/shop/7124?ref=a82 https://plants.example/shop/7125?ref=a83";
        let packed = "aGVsbG8gd29ybGQhIFRoaXMgaXMgbm90IGEgdGV4dA8/+Zz09 iVBORw0KGgoAAAANSUhEUgAA/9j/4AAQSkZJRg11AA8";
        let bill = "Invoice 2026-118 of 14 November 2026\nAzulejos Prata, Rua da Prata 120, Lisboa\n80 tiles, blue 12.50 1,000.00\nDelivery 1 45.00 45.00\nTotal 1,045.00";
        assert_eq!(of(Kind::Mail, "Order", "", &["Dear Maria, the tiles are on their way.", links, packed, bill], &plain()), [true, false, false, true]);
        // the beginning says what it is
        assert_eq!(of(Kind::Document, "account.pdf", "application/pdf", &["Account 4711 0042 31.10.2026 1,220.00 EUR", "01.10. 12.00 1,232.00 02.10. 7.50 1,224.50 03.10. 4.50 1,220.00"], &plain()), [true, false]);
    }

    #[test]
    fn logs_are_told_by_their_name_or_their_lines() {
        assert!(!whole("build.log", vec!["all is well".into(); 60]) && !whole("system.log.1", vec!["all is well".into(); 60]));
        let log = |i: usize| format!("2026-03-{:02} 14:{:02}:07,{} INFO pump[{}]: valve 0x{:x} opened in {} ms (queue={})", i % 28 + 1, i % 60, i % 999, 400 + i, i * 7919, i % 90, i % 5);
        assert!(!whole("pump.txt", (0..60).map(log).collect()));
        let syslog = |i: usize| format!("Jun {} 15:16:{:02} combo sshd(pam_unix)[{}]: authentication failure; logname= uid=0 euid=0 rhost=10.0.0.{}", i % 28 + 1, i % 60, 19939 + i, i % 250);
        assert!(!whole("messages", (0..60).map(syslog).collect()));
        let table = |i: usize| format!("{i}\t0.0{}\t{}", i * 37 % 991, 13000 + i);
        assert!(!whole("run.txt", (0..80).map(table).collect()));
        assert!(!whole("words.txt", (0..300).map(|i| format!("{}ord", ["w", "c", "l", "f"][i % 4].repeat(i % 5 + 1))).collect()));
        assert!(!whole("LICENSE-MIT", vec!["Permission is hereby granted, free of charge".into(); 60]));
    }

    #[test]
    fn a_chat_a_diary_and_a_short_list_are_no_logs() {
        let chat = |i: usize| format!("[{:02}/03/2026, 14:02:{:02}] {}: {}", i % 28 + 1, i % 60, ["Maria", "Anna"][i % 2], ["are you coming to the harbour tonight?", "yes, after dinner, and I bring the lamp"][i % 2]);
        assert!(whole("chat.txt", (0..60).map(chat).collect()));
        let diary = |i: usize| format!("2026-03-{:02} Went along the river with the dog. It rained, and we were home late.", i % 28 + 1);
        assert!(whole("diary.txt", (0..60).map(diary).collect()));
        assert!(whole("times.txt", (0..12).map(|i| format!("{:02}:15 {:02}:40 {:02}:05 Lisboa {:02}:55 Cascais", i + 6, i + 6, i + 7, i + 7)).collect()));
    }

    #[test]
    fn all_scripts_are_words() {
        for t in ["Все люди рождаются свободными и равными в своем достоинстве и правах.", "人人生而自由，在尊严和权利上一律平等。他们赋有理性和良心，1948年。", "すべての人間は、生まれながらにして自由であり", "يولد جميع الناس أحراراً متساوين في الكرامة والحقوق", "የሰው፡ልጅ፡ሁሉ፡ሲወለድ፡ነጻና፡በክብርና፡በመብትም፡እኩልነት፡ያለው፡ነው።", "มนุษย์ทั้งหลายเกิดมามีอิสระและเสมอภาคกัน", "Όλοι οι άνθρωποι γεννιούνται ελεύθεροι και ίσοι"] {
            assert!(words(t) > 0.7, "{} {t}", words(t));
        }
        assert!(words("fn here(self: &Arc<Self>, n: u32) -> Result<()> { self.n.lock()[3] += n; Ok(()) }") < 0.4);
    }

    #[test]
    fn of_a_long_table_the_beginning_is_learned() {
        let rows: Vec<String> = (0..40).map(|i| format!("Plant: Fern {i}; Bed: south; Watered: twice a week")).collect();
        let mut p: Vec<Passage> = rows[..30].iter().map(|t| Passage { text: t, place: "Garden", picture: false }).collect();
        p.extend(rows[30..].iter().map(|t| Passage { text: t, place: "Balcony", picture: false }));
        p.push(Passage { text: "Garden; Balcony", place: OVERVIEW, picture: false });
        let got = learned(Kind::Sheet, "plants.xlsx", "", &p, &plain());
        let which: Vec<usize> = got.iter().enumerate().filter(|g| *g.1).map(|g| g.0).collect();
        assert_eq!(which, [0, 1, 30, 31, 40]);
        assert!(learned(Kind::Sheet, "plants.xlsx", "", &p, &Learn::from([("code".into(), false)])).iter().all(|g| *g));
    }
}
