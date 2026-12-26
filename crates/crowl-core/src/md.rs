//! The form in which text is handed in and kept: Markdown, as far as it says how the text is built. `#` for headings,
//! `-` and `1.` for lists, `| a | b |` for tables, fences around code. No marks for bold or slanted words and no
//! addresses of links: nobody searches for them.

/// Characters under a heading that make a place of their own. A document of many short parts does not become as
/// many passages that say nothing.
pub const ENOUGH: usize = 600;

pub fn heading(level: u8, words: &str) -> String {
    format!("{} {}", &"######"[..level.clamp(1, 6) as usize], one_line(words))
}

/// Level and words of a line that is a heading.
pub fn heading_of(line: &str) -> Option<(u8, &str)> {
    let words = line.trim_start_matches('#');
    let level = line.len() - words.len();
    ((1..=6).contains(&level) && words.starts_with([' ', '\t'])).then(|| (level as u8, words.trim().trim_end_matches('#').trim_end()))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A row of a table.
pub fn row<S: AsRef<str>>(cells: &[S]) -> String {
    let mut out = String::from("|");
    for c in cells {
        out.push(' ');
        out.push_str(&one_line(c.as_ref()).replace('|', "\\|"));
        out.push_str(" |");
    }
    out
}

/// What stands under the names of the columns.
pub fn rule(columns: usize) -> String {
    format!("|{}", " --- |".repeat(columns.max(1)))
}

pub fn is_row(line: &str) -> bool {
    let l = line.trim();
    l.len() > 1 && l.starts_with('|') && l.ends_with('|')
}

pub fn is_rule(line: &str) -> bool {
    let l = line.trim();
    is_row(l) && l.contains("--") && l.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' '))
}

/// The cells of a row.
pub fn cells(line: &str) -> Vec<String> {
    let l = line.trim();
    let l = l.strip_prefix('|').unwrap_or(l);
    let l = if l.ends_with("\\|") { l } else { l.strip_suffix('|').unwrap_or(l) };
    let mut out = vec![String::new()];
    let mut it = l.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' if it.peek() == Some(&'|') => {
                it.next();
                out.last_mut().into_iter().for_each(|o| o.push('|'));
            }
            '|' => out.push(String::new()),
            c => out.last_mut().into_iter().for_each(|o| o.push(c)),
        }
    }
    out.iter().map(|c| c.trim().to_string()).collect()
}

/// A table, whose first row names the columns. Rows and columns with nothing in them only kept things apart.
pub fn table(rows: &[Vec<String>]) -> String {
    let said = |c: &String| !c.trim().is_empty();
    let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
    let keep: Vec<usize> = (0..wide).filter(|i| rows.iter().any(|r| r.get(*i).is_some_and(said))).collect();
    let mut out = String::new();
    for r in rows.iter().filter(|r| r.iter().any(said)) {
        let first = out.is_empty();
        out.push_str(&row(&keep.iter().map(|i| r.get(*i).map_or("", String::as_str)).collect::<Vec<_>>()));
        out.push('\n');
        if first {
            out.push_str(&rule(keep.len()));
            out.push('\n');
        }
    }
    out
}

/// Code between fences, longer ones where it has some of its own.
pub fn code(code: &str, language: &str) -> String {
    let code = code.trim_matches('\n').trim_end();
    let mut fence = String::from("```");
    while code.contains(&fence) {
        fence.push('`');
    }
    let named = language.len() <= 20 && language.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '#' | '-' | '.'));
    format!("{fence}{}\n{code}\n{fence}", if named { language } else { "" })
}

/// The fence a line opens or closes.
pub fn fence(line: &str) -> Option<&str> {
    let l = line.trim_start();
    let n = l.len() - l.trim_start_matches('`').len();
    if n >= 3 && !l[n..].contains('`') {
        return Some(&l[..n]);
    }
    l.starts_with("~~~").then(|| &l[..l.len() - l.trim_start_matches('~').len()])
}

/// The mark of a list and what is said after it.
pub fn item(line: &str) -> Option<(&str, &str)> {
    let l = line.trim_start();
    let mark = if l.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = l.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 3 || !l[digits..].starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    l[mark..].starts_with(' ').then(|| (&l[..mark], l[mark..].trim_start()))
}

/// The words alone, line by line, without the marks that say what each line is.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for l in text.lines().filter(|l| !is_rule(l) && fence(l).is_none()) {
        let l = l.trim_start_matches(['>', ' ']);
        if is_row(l) {
            out.push_str(&cells(l).iter().filter(|c| !c.is_empty()).map(String::as_str).collect::<Vec<_>>().join("  "));
        } else {
            out.push_str(heading_of(l).map(|h| h.1).or_else(|| item(l).filter(|i| !i.0.starts_with(|c: char| c.is_ascii_digit())).map(|i| i.1)).unwrap_or(l));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_written_and_read() {
        let rows = [vec!["Name", "", "Default"], vec!["", "", ""], vec!["a | b", "", "two\nlines"], vec!["c"]].map(|r| r.into_iter().map(String::from).collect::<Vec<_>>());
        let t = table(&rows);
        assert_eq!(t, "| Name | Default |\n| --- | --- |\n| a \\| b | two lines |\n| c |  |\n");
        assert_eq!(t.lines().map(cells).collect::<Vec<_>>()[2], ["a | b", "two lines"]);
        assert!(is_rule("| --- | :-: |") && !is_rule("| a | -- |") && is_row("| a |") && !is_row("a | b"));
        assert_eq!(cells("| a | |"), ["a", ""]);
        assert!(table(&[]).is_empty());
    }

    #[test]
    fn plain_words() {
        assert_eq!(plain("# Costs\n\n> - Tiles\n1. One\n| a | |\n| --- | --- |\n| b | 2 |\n```rust\nx - y\n```"), "Costs\n\nTiles\n1. One\na\nb  2\nx - y\n");
    }

    #[test]
    fn headings_code_and_lists_are_told() {
        assert_eq!((heading(2, " A \n b "), heading(9, "x")), ("## A b".into(), "###### x".into()));
        assert_eq!((heading_of("## A b ##"), heading_of("#x"), heading_of("no")), (Some((2, "A b")), None, None));
        assert_eq!(code("a\n```\nb\n", "rust"), "````rust\na\n```\nb\n````");
        assert_eq!(code("x", "not a name"), "```\nx\n```");
        assert_eq!((fence("```rust"), fence("  ~~~"), fence("``a``"), fence("```a``` b")), (Some("```"), Some("~~~"), None, None));
        assert_eq!((item("  - one"), item("12. two"), item("-3"), item("2024. x")), (Some(("-", "one")), Some(("12.", "two")), None, None));
    }
}
