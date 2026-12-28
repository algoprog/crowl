//! Tables: spreadsheets and CSV, each row with the names of its columns, so that a passage is understood alone.

use std::io::{BufRead, Cursor};

use anyhow::anyhow;
use calamine::{Data, DataRef, ExcelDateTime, Reader, Xls, XlsError, Xlsb, Xlsx, XlsxError};

use crate::Res;
use crate::kinds::Form;
use crate::office::{Pack, Xml, attr, open_facts, walk};
use crate::read::{Ctx, Read, Src, Trouble, locked, shortened};
use crate::text::{Sections, decode};

/// Cells of one row that are read.
const WIDE: usize = 300;

/// Turns rows into lines: "Name: Ann; City: Rome".
#[derive(Default)]
pub(crate) struct Rows {
    heads: Vec<String>,
    /// The first row that may name the columns, until the next row says whether it does.
    first: Option<Vec<String>>,
    settled: bool,
    pub count: u64,
}

fn number(s: &str) -> bool {
    let s = s.trim();
    s.chars().any(|c| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+' | '%' | '€' | '$' | '£' | ' ' | '/' | ':' | 'E' | 'e' | '(' | ')'))
}

impl Rows {
    pub fn row(&mut self, cells: Vec<String>, out: &mut Sections) {
        let filled = cells.iter().filter(|c| !c.trim().is_empty()).count();
        if filled == 0 {
            return;
        }
        self.count += 1;
        if self.settled {
            return self.write(&cells, out);
        }
        match self.first.take() {
            // a title over the table
            None if filled == 1 && cells.len() < 200 => self.write(&cells, out),
            None => self.first = Some(cells),
            Some(first) => {
                self.settled = true;
                let names: Vec<&String> = first.iter().filter(|c| !c.trim().is_empty()).collect();
                let mut own: Vec<&&String> = names.iter().collect();
                own.sort();
                own.dedup();
                let heads = names.len() >= 2 && names.iter().all(|c| !number(c) && c.len() <= 80) && own.len() * 5 >= names.len() * 4;
                if heads {
                    out.line(&join(first.iter().map(|c| c.trim())));
                    self.heads = first.iter().map(|c| shortened(c, 60)).collect();
                } else {
                    self.write(&first, out);
                }
                self.write(&cells, out);
            }
        }
    }

    fn write(&self, cells: &[String], out: &mut Sections) {
        if self.heads.is_empty() {
            return out.line(&join(cells.iter().map(|c| c.trim())));
        }
        let mut l = String::new();
        for (i, c) in cells.iter().enumerate() {
            let c = c.trim();
            if c.is_empty() {
                continue;
            }
            if !l.is_empty() {
                l.push_str("; ");
            }
            if let Some(h) = self.heads.get(i).filter(|h| !h.is_empty()) {
                l.push_str(h);
                l.push_str(": ");
            }
            l.push_str(c);
        }
        out.line(&l);
    }

    pub fn end(&mut self, out: &mut Sections) {
        if let Some(f) = self.first.take() {
            self.write(&f, out);
        }
    }
}

fn join<'a>(cells: impl Iterator<Item = &'a str>) -> String {
    cells.filter(|c| !c.is_empty()).collect::<Vec<_>>().join(" | ")
}

pub(crate) fn csv(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    // the rows after the limit are left out, not the middle: a row without its names says little
    let b = src.all(cx.tools.limits.text as u64 * 2)?;
    let s = decode(&b);
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let sep = [',', ';', '\t', '|'].into_iter().max_by_key(|c| line.matches(*c).count()).unwrap_or(',');
    let mut out = cx.text();
    let mut rows = Rows::default();
    let (mut cells, mut cell, mut quoted) = (vec![], String::new(), false);
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted => {
                if it.next_if_eq(&'"').is_some() { cell.push('"') } else { quoted = false }
            }
            '"' if cell.is_empty() => quoted = true,
            // a quote that never ends does not swallow the file
            _ if quoted && cell.len() < 100_000 => cell.push(c),
            '\r' => {}
            '\n' => {
                quoted = false;
                cells.push(std::mem::take(&mut cell));
                rows.row(std::mem::take(&mut cells), &mut out);
                if out.full() {
                    break;
                }
            }
            c if c == sep => {
                if cells.len() < WIDE { cells.push(std::mem::take(&mut cell)) } else { cell.clear() }
            }
            c => cell.push(c),
        }
    }
    cells.push(cell);
    rows.row(cells, &mut out);
    rows.end(&mut out);
    r.note("rows", rows.count);
    r.parts = out.done();
    Ok(())
}

fn date(d: &ExcelDateTime) -> String {
    if d.is_duration() {
        let s = (d.as_f64() * 86400.0).round() as i64;
        return format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    }
    let (y, mo, da, h, mi, s, _) = d.to_ymd_hms_milli();
    match (d.as_f64() < 1.0, h, mi, s) {
        (true, ..) => format!("{h:02}:{mi:02}"),
        (_, 0, 0, 0) => format!("{y}-{mo:02}-{da:02}"),
        _ => format!("{y}-{mo:02}-{da:02} {h:02}:{mi:02}"),
    }
}

/// A number as people write it: 0.1 + 0.2 is 0.3.
fn plain(f: f64) -> String {
    if f == f.trunc() && f.abs() < 1e15 { format!("{f:.0}") } else { format!("{:.6}", f).trim_end_matches('0').trim_end_matches('.').to_string() }
}

fn cell_ref(v: &DataRef) -> String {
    match v {
        DataRef::Int(i) => i.to_string(),
        DataRef::Float(f) => plain(*f),
        DataRef::String(s) => s.clone(),
        DataRef::SharedString(s) => s.to_string(),
        DataRef::Bool(b) => if *b { "yes" } else { "no" }.into(),
        DataRef::DateTime(d) => date(d),
        DataRef::DateTimeIso(s) | DataRef::DurationIso(s) => s.clone(),
        DataRef::Error(_) | DataRef::Empty => String::new(),
    }
}

fn cell(v: &Data) -> String {
    match v {
        Data::Int(i) => i.to_string(),
        Data::Float(f) => plain(*f),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Data::DateTime(d) => date(d),
        _ => String::new(),
    }
}

/// Cells in the order they are stored, put into rows.
struct Filling<'a> {
    rows: Rows,
    row: u32,
    cells: Vec<String>,
    out: &'a mut Sections,
}

impl<'a> Filling<'a> {
    fn new(out: &'a mut Sections) -> Self {
        Filling { rows: Rows::default(), row: u32::MAX, cells: vec![], out }
    }
    fn put(&mut self, at: (u32, u32), v: String) {
        if at.0 != self.row {
            self.rows.row(std::mem::take(&mut self.cells), self.out);
            self.row = at.0;
        }
        let c = at.1 as usize;
        if v.is_empty() || c >= WIDE {
            return;
        }
        if self.cells.len() <= c {
            self.cells.resize(c + 1, String::new());
        }
        self.cells[c] = v;
    }
    fn end(mut self) -> u64 {
        self.rows.row(std::mem::take(&mut self.cells), self.out);
        self.rows.end(self.out);
        self.rows.count
    }
}

pub(crate) fn book(src: &Src, form: Form, cx: &Ctx, r: &mut Read) -> Res {
    if form == Form::Ods {
        return ods(src, cx, r);
    }
    let old = src.head(8)?.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]);
    // an XLSX with a password is wrapped in the old form, and an XLSX may be named .xls
    let form = match (form, old) {
        (Form::Xls, false) if src.head(2)? == b"PK" => Form::Xlsx,
        (Form::Xls, false) => return named_xls(src, cx, r),
        (Form::Xls, true) => Form::Xls,
        (_, true) => return locked(),
        (f, _) => f,
    };
    if form != Form::Xls {
        // the sizes of the parts are checked here, since the next reader trusts them
        let mut p = Pack::open(src, cx)?;
        crate::office::facts_of(&mut p, r);
        let r = p.weigh();
        r?;
    }
    let mut names = vec![];
    let mut total = 0;
    let budget = cx.tools.limits.text;
    let mut left = budget;
    let mut bad = None;
    match form {
        Form::Xlsx => {
            let mut b: Xlsx<_> = Xlsx::new(src.open()?).map_err(|e: XlsxError| if matches!(e, XlsxError::Password) { anyhow!(Trouble::Password) } else { anyhow!("{e}") })?;
            names = b.sheet_names();
            for (i, n) in names.iter().enumerate() {
                let mut out = Sections::new(share(left, i, names.len()), cx.until);
                let had = out.left();
                out.at(n);
                // charts have a name and no cells
                let Ok(mut cells) = b.worksheet_cells_reader(n) else { continue };
                let mut f = Filling::new(&mut out);
                loop {
                    match cells.next_cell() {
                        Ok(Some(c)) => f.put(c.get_position(), cell_ref(c.get_value())),
                        Ok(None) => break,
                        Err(e) => {
                            bad = Some(anyhow!("{e}"));
                            break;
                        }
                    }
                    if f.out.full() {
                        break;
                    }
                }
                total += f.end().max(if out.full() { cells.dimensions().end.0 as u64 + 1 } else { 0 });
                left -= had - out.left();
                r.parts.extend(out.done());
            }
        }
        Form::Xlsb => {
            let mut b: Xlsb<_> = Xlsb::new(src.open()?).map_err(|e| anyhow!("{e}"))?;
            names = b.sheet_names();
            for (i, n) in names.iter().enumerate() {
                let mut out = Sections::new(share(left, i, names.len()), cx.until);
                let had = out.left();
                out.at(n);
                let Ok(mut cells) = b.worksheet_cells_reader(n) else { continue };
                let mut f = Filling::new(&mut out);
                while let Ok(Some(c)) = cells.next_cell() {
                    f.put(c.get_position(), cell_ref(c.get_value()));
                    if f.out.full() {
                        break;
                    }
                }
                total += f.end();
                left -= had - out.left();
                r.parts.extend(out.done());
            }
        }
        _ => {
            crate::old::summary(src, r);
            let mut b: Xls<_> = Xls::new(Cursor::new(src.all(256 << 20)?)).map_err(|e: XlsError| if matches!(e, XlsError::Password) { anyhow!(Trouble::Password) } else { anyhow!("{e}") })?;
            names = b.sheet_names();
            for (i, n) in names.iter().enumerate() {
                let mut out = Sections::new(share(left, i, names.len()), cx.until);
                let had = out.left();
                out.at(n);
                let Ok(range) = b.worksheet_range(n) else { continue };
                let mut f = Filling::new(&mut out);
                for (y, row) in range.rows().enumerate() {
                    for (x, c) in row.iter().enumerate().take(WIDE) {
                        f.put((y as u32, x as u32), cell(c));
                    }
                    if f.out.full() {
                        break;
                    }
                }
                f.end();
                total += range.height() as u64;
                left -= had - out.left();
                r.parts.extend(out.done());
            }
        }
    }
    r.note("rows", total);
    r.note("sheets", names.len());
    bad.map_or(Ok(()), Err)
}

/// One huge sheet does not take the room of those after it.
fn share(left: usize, i: usize, all: usize) -> usize {
    if i + 1 == all { left } else { left / 2 }
}

/// Many programs write a web page or a CSV and call it .xls.
fn named_xls(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut head = String::new();
    let _ = src.open()?.read_line(&mut head);
    let low = decode(&src.head(2048)?).to_lowercase();
    if low.contains("<html") || low.contains("<table") { crate::html::file(src, cx, r) } else if low.contains("<?xml") { crate::text::plain(src, "XML", cx, r) } else { csv(src, cx, r) }
}

fn ods(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let mut p = Pack::open(src, cx)?;
    open_facts(&mut p, r)?;
    let s = p.text("content.xml")?;
    let mut out = cx.text();
    let mut rows = Rows::default();
    let (mut sheets, mut total) = (0, 0);
    let mut cells: Vec<String> = vec![];
    // the text of a cell, how often it is repeated, and whether its row is
    let (mut text, mut times, mut again): (Option<String>, usize, u32) = (None, 1, 1);
    let mut note = 0u32;
    let whole = walk(&s, |x| {
        match x {
            Xml::Open("annotation", _) => note += 1,
            Xml::Close("annotation") => note = note.saturating_sub(1),
            _ if note > 0 => {}
            Xml::Open("table", e) => {
                sheets += 1;
                rows = Rows::default();
                out.at(&attr(e, "name").unwrap_or_default());
            }
            Xml::Close("table") => {
                rows.end(&mut out);
                total += rows.count;
            }
            Xml::Open("table-row", e) => again = attr(e, "number-rows-repeated").and_then(|n| n.parse().ok()).unwrap_or(1),
            Xml::Close("table-row") => {
                let row = std::mem::take(&mut cells);
                if row.iter().any(|c| !c.is_empty()) {
                    // the same row a million times is a way to break readers, not a table
                    for _ in 0..again.min(20) {
                        rows.row(row.clone(), &mut out);
                    }
                }
            }
            Xml::Open("table-cell" | "covered-table-cell", e) => {
                times = attr(e, "number-columns-repeated").and_then(|n| n.parse().ok()).unwrap_or(1);
                text = Some(match attr(e, "date-value") {
                    Some(d) => d.trim_end_matches("T00:00:00").to_string(),
                    None => String::new(),
                });
            }
            Xml::Close("table-cell" | "covered-table-cell") => {
                let t = text.take().unwrap_or_default();
                let room = WIDE.saturating_sub(cells.len());
                cells.extend(std::iter::repeat_n(t, times.min(room)));
            }
            Xml::Close("p") => {
                if let Some(t) = &mut text {
                    t.push(' ');
                }
            }
            Xml::Text(t) => {
                if let Some(c) = &mut text
                    && !(c.len() >= 10 && c.as_bytes()[4] == b'-' && c.is_ascii() && t.len() < 24)
                {
                    c.push_str(t);
                }
            }
            _ => {}
        }
        !out.full()
    });
    rows.end(&mut out);
    r.note("rows", total);
    r.note("sheets", sheets);
    r.parts = out.done();
    whole
}

#[cfg(test)]
mod tests {
    use super::*;
    use crowler_core::Part;
    use std::time::{Duration, Instant};

    fn lines(rows: &[&[&str]]) -> String {
        let mut out = Sections::new(100_000, Instant::now() + Duration::from_secs(9));
        let mut r = Rows::default();
        for row in rows {
            r.row(row.iter().map(|s| s.to_string()).collect(), &mut out);
        }
        r.end(&mut out);
        match out.done().pop() {
            Some(Part::Text { text, .. }) => text,
            _ => String::new(),
        }
    }

    #[test]
    fn rows_carry_the_names_of_their_columns() {
        assert_eq!(lines(&[&["Guests 2026"], &[], &["Name", "City", "Nights"], &["Ann", "Rome", "3"], &["Bo", "", "2"]]), "Guests 2026\nName | City | Nights\nName: Ann; City: Rome; Nights: 3\nName: Bo; Nights: 2");
        // no names over the columns
        assert_eq!(lines(&[&["1", "2"], &["3", "4"]]), "1 | 2\n3 | 4");
        assert_eq!(lines(&[&["only", "one"]]), "only | one");
    }

    #[test]
    fn numbers_as_people_write_them() {
        assert_eq!((plain(3.0), plain(0.1 + 0.2), plain(-1234.5), plain(1e20)), ("3".into(), "0.3".into(), "-1234.5".into(), "100000000000000000000".into()));
    }
}
