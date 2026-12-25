//! Tables as text (CSV), record by record. Columns go by their names, so that their order does not matter and a column
//! that an older or a newer download does not have is only empty.

use std::io::BufRead;
use std::rc::Rc;

use anyhow::{Result, bail};

use super::pack::Entry;

/// A record longer than this comes from a quote that is never closed.
const LONGEST: usize = 32 << 20;

pub struct Table {
    r: Box<dyn BufRead>,
    /// The names of the columns, in small letters.
    pub head: Rc<Vec<String>>,
    sep: u8,
    /// LinkedIn writes `\"` and `\n` in one of its files.
    backslash: bool,
}

pub struct Row {
    head: Rc<Vec<String>>,
    pub cells: Vec<String>,
}

impl Row {
    /// The cell under the first of these names there is, without spaces around it.
    pub fn get(&self, names: &str) -> &str {
        names.split('|').find_map(|n| self.head.iter().position(|h| h.eq_ignore_ascii_case(n))).map_or("", |i| self.at(i))
    }
    pub fn at(&self, i: usize) -> &str {
        self.cells.get(i).map_or("", |c| c.trim())
    }
}

impl Table {
    pub fn open(e: &Entry) -> Result<Table> {
        Table::new(e.lines()?, false)
    }
    pub fn with_backslashes(e: &Entry) -> Result<Table> {
        Table::new(e.lines()?, true)
    }
    /// A table whose names of columns come after some lines about it: the first line with this column is the one.
    pub fn below(e: &Entry, column: &str) -> Result<Table> {
        let mut t = Table::open(e)?;
        for _ in 0..40 {
            if t.head.iter().any(|h| h.eq_ignore_ascii_case(column)) {
                return Ok(t);
            }
            match t.next()? {
                Some(r) => t.head = Rc::new(names(r.cells)),
                None => break,
            }
        }
        bail!("not in the form expected")
    }

    pub fn new(mut r: Box<dyn BufRead>, backslash: bool) -> Result<Table> {
        let start = r.fill_buf()?;
        if start.starts_with(&[0xef, 0xbb, 0xbf]) {
            r.consume(3);
        }
        let first = r.fill_buf()?;
        let line = first.split(|b| *b == b'\n').next().unwrap_or(&[]);
        let many = |c: u8| line.iter().filter(|b| **b == c).count();
        let sep = [b',', b';', b'\t'].into_iter().rev().max_by_key(|c| many(*c)).unwrap_or(b',');
        let mut t = Table { r, head: Rc::new(vec![]), sep, backslash };
        t.head = Rc::new(names(t.next()?.map(|r| r.cells).unwrap_or_default()));
        Ok(t)
    }

    /// The next record. Lines with nothing in them are passed over.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<Row>> {
        let mut cells: Vec<String> = vec![];
        let mut cell: Vec<u8> = vec![];
        let (mut quoted, mut line, mut all) = (false, vec![], 0);
        loop {
            line.clear();
            let n = self.r.read_until(b'\n', &mut line)?;
            all += n;
            if all > LONGEST {
                bail!("not in the form expected");
            }
            if n == 0 && cells.is_empty() && cell.is_empty() && !quoted {
                return Ok(None);
            }
            let mut i = 0;
            while i < line.len() {
                let (b, next) = (line[i], line.get(i + 1).copied());
                i += 1;
                match b {
                    b'\\' if self.backslash && quoted && matches!(next, Some(b'"' | b'\\' | b'n' | b'r' | b't')) => {
                        i += 1;
                        cell.push(match next {
                            Some(b'n') => b'\n',
                            Some(b'r') => continue,
                            Some(b't') => b'\t',
                            Some(c) => c,
                            None => continue,
                        });
                    }
                    b'"' if quoted && next == Some(b'"') => {
                        i += 1;
                        cell.push(b'"');
                    }
                    b'"' if quoted => quoted = false,
                    b'"' if cell.iter().all(u8::is_ascii_whitespace) => {
                        cell.clear();
                        quoted = true;
                    }
                    _ if quoted => cell.push(b),
                    b if b == self.sep => cells.push(as_text(&mut cell)),
                    b'\n' | b'\r' if next.is_none() || b == b'\r' && next == Some(b'\n') => {}
                    _ => cell.push(b),
                }
            }
            if quoted && n > 0 {
                continue;
            }
            if cells.is_empty() && cell.iter().all(u8::is_ascii_whitespace) && n > 0 {
                cell.clear();
                continue;
            }
            cells.push(as_text(&mut cell));
            return Ok(Some(Row { head: self.head.clone(), cells }));
        }
    }
}

fn names(cells: Vec<String>) -> Vec<String> {
    cells.into_iter().map(|c| c.trim().trim_start_matches('\u{feff}').to_lowercase()).collect()
}

fn as_text(b: &mut Vec<u8>) -> String {
    let b = std::mem::take(b);
    String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(s: &'static str, backslash: bool) -> (Vec<String>, Vec<Vec<String>>) {
        let mut t = Table::new(Box::new(s.as_bytes()), backslash).unwrap();
        let mut all = vec![];
        while let Some(r) = t.next().unwrap() {
            all.push(r.cells);
        }
        (t.head.to_vec(), all)
    }

    #[test]
    fn quotes_lines_and_marks() {
        let (head, all) = rows("\u{feff}Title,Note\r\n\"a, b\",\"two\r\nlines, \"\"quoted\"\"\"\r\n\r\nשלום,\r\nlast,one", false);
        assert_eq!(head, ["title", "note"]);
        assert_eq!(all, [vec!["a, b", "two\r\nlines, \"quoted\""], vec!["שלום", ""], vec!["last", "one"]]);
        assert_eq!(rows("a;b\n1,5;2\n", false).1, [["1,5", "2"]]);
        assert_eq!(rows("Link,Message\nx,\"A \\\"quoted\\\" reply\\nNext\"\n", true).1, [["x", "A \"quoted\" reply\nNext"]]);
        // a quote that is never closed ends with the file
        assert_eq!(rows("a,b\n1,\"open", false).1, [["1", "open"]]);
    }

    #[test]
    fn cells_go_by_the_names_of_their_columns() {
        let mut t = Table::new(Box::new("Old Name,URL\nx, y \n".as_bytes()), false).unwrap();
        let r = t.next().unwrap().unwrap();
        assert_eq!((r.get("Name|Old Name"), r.get("url"), r.get("gone"), r.at(7)), ("x", "y", "", ""));
    }
}
