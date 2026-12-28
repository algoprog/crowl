//! Contacts as files (.vcf), and the lines that contacts and calendars are both written in.

use std::io::BufRead;

use anyhow::Result;
use crowler_core::Kind;

use super::pack::Entry;
use super::{Desk, short, words};

/// "item1.EMAIL;TYPE=home:ana@example.org"
pub struct Line {
    /// In capital letters, without the group before it.
    pub name: String,
    params: Vec<String>,
    pub value: String,
}

impl Line {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find_map(|p| p.split_once('=').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v))
    }
    /// The value as text: "\n" and "\," mean a new line and a comma.
    pub fn text(&self) -> String {
        plain(&self.value).trim().to_string()
    }
    /// The parts of a value that has several, such as a name.
    fn parts(&self) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut chars = self.value.chars();
        while let Some(c) = chars.next() {
            match c {
                ';' => all.push(String::new()),
                c => {
                    if let Some(last) = all.last_mut() {
                        last.push(c);
                        if c == '\\' && let Some(n) = chars.next() {
                            last.push(n);
                        }
                    }
                }
            }
        }
        all.iter().map(|p| plain(p).trim().to_string()).collect()
    }
}

fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

/// Long lines are broken, and go on in the next after a space.
pub fn unfold(mut r: Box<dyn BufRead>, f: &mut dyn FnMut(Line) -> Result<()>) -> Result<()> {
    let mut now = String::new();
    let mut raw = vec![];
    loop {
        raw.clear();
        let n = r.read_until(b'\n', &mut raw)?;
        let line = String::from_utf8_lossy(&raw);
        let line = line.trim_end_matches(['\r', '\n']);
        // a picture is written into the card: megabytes that nobody searches
        let long = now.len() > 200_000;
        if n > 0 && line.starts_with([' ', '\t']) {
            if !long {
                now.push_str(&line[1..]);
            }
            continue;
        }
        // older cards end a broken line with "="
        if n > 0 && now.ends_with('=') && now.to_ascii_uppercase().contains("QUOTED-PRINTABLE") {
            now.pop();
            now.push_str(line);
            continue;
        }
        if let Some(l) = split(&now) {
            f(l)?;
        }
        if n == 0 {
            return Ok(());
        }
        now = line.trim_start_matches('\u{feff}').to_string();
    }
}

fn split(line: &str) -> Option<Line> {
    // a ":" within quotes belongs to what is quoted
    let mut quoted = false;
    let colon = line.char_indices().find(|(_, c)| {
        quoted ^= *c == '"';
        *c == ':' && !quoted
    })?.0;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut params = head.split(';').map(str::to_string);
    let name = params.next()?;
    let name = name.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
    let params: Vec<String> = params.collect();
    let printable = params.iter().any(|p| p.to_ascii_uppercase().contains("QUOTED-PRINTABLE"));
    Some(Line { name, params, value: if printable { unprintable(value) } else { value.to_string() } })
}

/// "Zo=C3=AB" as "Zoë".
fn unprintable(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'=', Some(c)) => {
                out.push(c);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `open` is what opens contacts where they come from.
pub fn read(files: &[&Entry], app: &str, open: &str, desk: &mut Desk) -> Result<()> {
    let Some(mut items) = desk.part("contacts", files)? else { return Ok(()) };
    for e in files {
        desk.file(e, |desk| {
            let mut lines: Vec<Line> = vec![];
            unfold(e.lines()?, &mut |l| {
                match (l.name.as_str(), l.value.to_ascii_uppercase().trim()) {
                    ("BEGIN", "VCARD") => lines.clear(),
                    ("END", "VCARD") => {
                        if let Some(f) = one(&lines, app, open, &items) {
                            items.add(desk, f)?;
                        }
                        lines.clear();
                    }
                    ("PHOTO" | "LOGO" | "SOUND" | "KEY", _) => {}
                    _ => lines.push(l),
                }
                Ok(())
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

fn one(lines: &[Line], app: &str, open: &str, items: &super::Items) -> Option<crowler_core::Found> {
    let all = |n: &str| lines.iter().filter(|l| l.name == n).map(Line::text).filter(|t| !t.is_empty()).collect::<Vec<_>>();
    let first = |n: &str| all(n).into_iter().next().unwrap_or_default();
    let company = lines.iter().find(|l| l.name == "ORG").map(|l| l.parts().into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut name = first("FN");
    if name.is_empty() && let Some(n) = lines.iter().find(|l| l.name == "N").map(Line::parts) {
        // family name; given name; more names; before; after
        name = [3, 1, 2, 0, 4].iter().filter_map(|i| n.get(*i)).filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" ");
    }
    let bare = |v: &str| v.trim_start_matches("tel:").trim_start_matches("mailto:").to_string();
    let (mails, phones): (Vec<String>, Vec<String>) = (all("EMAIL").iter().map(|m| bare(m)).collect(), all("TEL").iter().map(|t| bare(t)).collect());
    let person = !name.is_empty();
    let title = [&name, &company].into_iter().chain(mails.first()).chain(phones.first()).find(|n| !n.is_empty())?.clone();
    let mut f = items.make(Kind::Contact, &short(&[&title, mails.first().map_or("", String::as_str), phones.first().map_or("", String::as_str)]), &title);
    f.place = if company.is_empty() || !person { app.into() } else { company.clone() };
    f.people = vec![title];
    f.open = open.into();
    f.modified = lines.iter().find(|l| l.name == "REV").and_then(|l| super::dates::loose(&l.value));
    let homes: Vec<String> = lines.iter().filter(|l| l.name == "ADR").map(|l| l.parts().into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ")).collect();
    // 1604 is how Apple writes "no year"
    let born: Vec<String> = all("BDAY").iter().map(|b| format!("Born {}", b.trim_start_matches("1604-").trim_start_matches("--"))).collect();
    let company = if person { vec![company] } else { vec![] };
    let all = [all("NICKNAME"), all("TITLE"), company, mails.clone(), phones.clone(), homes, all("URL"), born, all("NOTE")].concat();
    words(&mut f, &all.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"));
    if let Some(m) = mails.first() {
        f.extra.insert("email".into(), m.clone().into());
    }
    if let Some(p) = phones.first() {
        f.extra.insert("phone".into(), p.clone().into());
    }
    Some(f)
}
