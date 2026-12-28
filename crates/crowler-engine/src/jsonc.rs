//! Changes one entry in a JSON file that belongs to another program, and leaves every other character as it was: the
//! order, the spaces, comments, a comma after the last entry. What comes out is read again and compared, and when more
//! than that one entry changed, nothing is given back.

use std::ops::Range;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};

/// As deep as objects and lists may stand in one another.
const DEEP: usize = 200;

/// `path` leads to the object the entry is in; what is missing of it is made. None as the value takes the entry out.
pub fn change(text: &str, path: &[&str], name: &str, value: Option<&Value>) -> Result<String> {
    let empty = text.trim_start_matches('\u{feff}').trim().is_empty();
    let new = if empty { change("{}", path, name, value)? + "\n" } else { edit(text, path, name, value)? };
    let mut want = if empty { json!({}) } else { read(text)? };
    changed(&mut want, path, name, value)?;
    ensure!(read(&new)? == want, "it could not be changed without changing more");
    Ok(new)
}

/// The same change to what the file says.
fn changed(v: &mut Value, path: &[&str], name: &str, value: Option<&Value>) -> Result<()> {
    let all = v.as_object_mut().context("this is not an object")?;
    match (path, value) {
        ([], Some(v)) => _ = all.insert(name.into(), v.clone()),
        ([], None) => _ = all.remove(name),
        ([p, rest @ ..], Some(_)) => changed(all.entry(*p).or_insert(json!({})), rest, name, value)?,
        ([p, rest @ ..], None) => {
            if let Some(v) = all.get_mut(*p) {
                changed(v, rest, name, None)?;
            }
        }
    }
    Ok(())
}

/// What a file says, with comments and commas after the last entry allowed.
pub fn read(text: &str) -> Result<Value> {
    let mut s = Scan::new(text);
    let v = s.value(0)?;
    s.blank();
    ensure!(s.at == s.b.len(), "there is something after its end");
    Ok(v.1)
}

fn edit(text: &str, path: &[&str], name: &str, value: Option<&Value>) -> Result<String> {
    let mut s = Scan::new(text);
    s.blank();
    let mut o = s.object(0)?;
    let mut w = Way::default();
    for (n, p) in path.iter().enumerate() {
        w.see(&o, text);
        match o.entries.iter().rfind(|e| e.name == *p) {
            Some(e) => {
                s.at = e.value.start;
                ensure!(s.b.get(s.at) == Some(&b'{'), "“{p}” is not an object");
                o = s.object(0)?;
            }
            None => {
                let Some(v) = value else { return Ok(text.into()) };
                // all that is missing goes in at once
                let v = path[n + 1..].iter().chain([&name]).rev().fold(v.clone(), |v, k| json!({*k: v}));
                return Ok(put_in(text, &o, &w, p, &v));
            }
        }
    }
    let around = w.clone();
    w.see(&o, text);
    Ok(match (value, o.entries.iter().rposition(|e| e.name == name)) {
        (None, None) => text.into(),
        (Some(v), None) => put_in(text, &o, if o.entries.is_empty() { &around } else { &w }, name, v),
        (Some(v), Some(i)) => {
            let r = o.entries[i].value.clone();
            if read(&text[r.clone()])? == *v { text.into() } else { format!("{}{}{}", &text[..r.start], written(v, &w, o.lines(text)), &text[r.end..]) }
        }
        (None, Some(i)) => take_out(text, &o, i),
    })
}

/// Puts an entry behind the others.
fn put_in(text: &str, o: &Object, w: &Way, name: &str, v: &Value) -> String {
    let Some(last) = o.entries.last() else {
        // the first one: a remark in it stays where it is
        let own = Way { space: format!("{}{}", w.space, w.unit), unit: w.unit.clone() };
        return format!("{}\n{}{}: {}\n{}{}", text[..o.to].trim_end(), own.space, json!(name), written(v, &own, true), w.space, &text[o.to..]);
    };
    let lines = o.lines(text);
    // behind a remark that stands with the last one
    let end = last.comma.map_or(last.value.end, |c| c + 1);
    let behind = end + text[end..o.to].trim_end().len();
    let (before, after) = if last.comma.is_some() { ("", ",") } else { (",", "") };
    let gap = if lines { format!("\n{}", w.space) } else { " ".into() };
    format!("{}{before}{}{gap}{}: {}{after}{}", &text[..end], &text[end..behind], json!(name), written(v, w, lines), &text[behind..])
}

/// Takes an entry out, with its comma and the space before it.
fn take_out(text: &str, o: &Object, i: usize) -> String {
    let e = &o.entries[i];
    let end = e.comma.map_or(e.value.end, |c| c + 1);
    if o.entries.len() == 1 && text[o.from + 1..e.from].trim().is_empty() && text[end..o.to].trim().is_empty() {
        return format!("{}{}", &text[..=o.from], &text[o.to..]);
    }
    let from = text[..e.from].trim_end().len();
    let (gap, mut rest) = (&text[from..e.from], &text[end..]);
    // where a line ended before it, one has to end now too
    let gap = if gap.contains('\n') && !rest.trim_start_matches([' ', '\t', '\r']).starts_with('\n') { gap } else { "" };
    if from == o.from + 1 || !gap.is_empty() {
        rest = rest.strip_prefix(' ').unwrap_or(rest);
    }
    // the comma before the last one goes as well
    match i.checked_sub(1).and_then(|p| o.entries[p].comma).filter(|_| e.comma.is_none()) {
        Some(c) => format!("{}{}{gap}{rest}", &text[..c], &text[c + 1..from]),
        None => format!("{}{gap}{rest}", &text[..from]),
    }
}

/// How a file is written: the space before the entries of the object at hand, and how much each inner one adds.
#[derive(Clone)]
struct Way {
    space: String,
    unit: String,
}
impl Default for Way {
    fn default() -> Way {
        Way { space: String::new(), unit: "  ".into() }
    }
}
impl Way {
    fn see(&mut self, o: &Object, text: &str) {
        if let Some(s) = o.space(text) {
            if let Some(u) = s.strip_prefix(&self.space).filter(|u| !u.is_empty()) {
                self.unit = u.into();
            }
            self.space = s;
        }
    }
}

/// A value as it is written in this file.
fn written(v: &Value, w: &Way, lines: bool) -> String {
    if !lines {
        return v.to_string();
    }
    let all = serde_json::to_string_pretty(v).unwrap_or_default();
    all.lines()
        .enumerate()
        .map(|(i, l)| {
            let bare = l.trim_start_matches(' ');
            if i == 0 { bare.to_string() } else { format!("\n{}{}{bare}", w.space, w.unit.repeat((l.len() - bare.len()) / 2)) }
        })
        .collect()
}

struct Entry {
    name: String,
    /// Where its name begins.
    from: usize,
    value: Range<usize>,
    /// Where the comma behind it is.
    comma: Option<usize>,
}
struct Object {
    /// Its two braces.
    from: usize,
    to: usize,
    entries: Vec<Entry>,
}
impl Object {
    /// Whether each entry has a line of its own.
    fn lines(&self, text: &str) -> bool {
        self.entries.first().is_some_and(|e| text[self.from..e.from].contains('\n'))
    }
    /// The space before its entries.
    fn space(&self, text: &str) -> Option<String> {
        let e = self.entries.first().filter(|_| self.lines(text))?;
        let line = text[..e.from].rfind('\n').map_or(0, |i| i + 1);
        Some(text[line..e.from].to_string()).filter(|s| s.chars().all(|c| c == ' ' || c == '\t'))
    }
}

struct Scan<'a> {
    text: &'a str,
    b: &'a [u8],
    at: usize,
}
impl<'a> Scan<'a> {
    fn new(text: &'a str) -> Scan<'a> {
        Scan { text, b: text.as_bytes(), at: if text.starts_with('\u{feff}') { 3 } else { 0 } }
    }
    /// Over spaces and remarks.
    fn blank(&mut self) {
        loop {
            while self.b.get(self.at).is_some_and(|c| c.is_ascii_whitespace()) {
                self.at += 1;
            }
            let rest = &self.text[self.at..];
            if rest.starts_with("//") {
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if rest.starts_with("/*") {
                self.at += rest.find("*/").map_or(rest.len(), |i| i + 2);
            } else {
                return;
            }
        }
    }
    fn string(&mut self) -> Result<String> {
        let from = self.at;
        ensure!(self.b.get(from) == Some(&b'"'), "a name in quotes is missing at {}", self.line());
        self.at += 1;
        while let Some(c) = self.b.get(self.at) {
            match c {
                b'"' => {
                    self.at += 1;
                    return serde_json::from_str(&self.text[from..self.at]).with_context(|| format!("a text is not readable at {}", self.line()));
                }
                b'\\' => self.at += 2,
                _ => self.at += 1,
            }
        }
        bail!("a text does not end")
    }
    fn line(&self) -> String {
        format!("line {}", self.b[..self.at.min(self.b.len())].iter().filter(|c| **c == b'\n').count() + 1)
    }
    /// Where a value stands, and what it is.
    fn value(&mut self, deep: usize) -> Result<(Range<usize>, Value)> {
        self.blank();
        let from = self.at;
        let v = match self.b.get(from) {
            Some(b'{') => {
                let o = self.object(deep)?;
                let mut m = Map::new();
                for e in o.entries {
                    let mut inner = Scan { at: e.value.start, ..Scan::new(self.text) };
                    m.insert(e.name, inner.value(deep + 1)?.1);
                }
                Value::Object(m)
            }
            Some(b'[') => {
                ensure!(deep < DEEP, "it is too deep");
                self.at += 1;
                let mut all = vec![];
                loop {
                    self.blank();
                    if self.b.get(self.at) == Some(&b']') {
                        self.at += 1;
                        break Value::Array(all);
                    }
                    all.push(self.value(deep + 1)?.1);
                    self.blank();
                    match self.b.get(self.at) {
                        Some(b',') => self.at += 1,
                        Some(b']') => {}
                        _ => bail!("a comma is missing at {}", self.line()),
                    }
                }
            }
            Some(b'"') => Value::String(self.string()?),
            Some(_) => {
                while self.b.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'.')) {
                    self.at += 1;
                }
                serde_json::from_str(&self.text[from..self.at]).with_context(|| format!("it is not readable at {}", self.line()))?
            }
            None => bail!("it ends too early"),
        };
        Ok((from..self.at, v))
    }
    fn object(&mut self, deep: usize) -> Result<Object> {
        ensure!(deep < DEEP, "it is too deep");
        let from = self.at;
        ensure!(self.b.get(from) == Some(&b'{'), "it is not an object at {}", self.line());
        self.at += 1;
        let mut entries = vec![];
        loop {
            self.blank();
            if self.b.get(self.at) == Some(&b'}') {
                self.at += 1;
                return Ok(Object { from, to: self.at - 1, entries });
            }
            let at = self.at;
            let name = self.string()?;
            self.blank();
            ensure!(self.b.get(self.at) == Some(&b':'), "a colon is missing at {}", self.line());
            self.at += 1;
            let value = self.over(deep + 1)?;
            self.blank();
            let comma = match self.b.get(self.at) {
                Some(b',') => {
                    self.at += 1;
                    Some(self.at - 1)
                }
                Some(b'}') => None,
                _ => bail!("a comma is missing at {}", self.line()),
            };
            entries.push(Entry { name, from: at, value, comma });
        }
    }
    /// Over a value: where it stands.
    fn over(&mut self, deep: usize) -> Result<Range<usize>> {
        self.blank();
        let from = self.at;
        if self.b.get(from) == Some(&b'{') { self.object(deep).map(|o| o.from..o.to + 1) } else { self.value(deep).map(|v| v.0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &[&str] = &["mcpServers"];
    fn crowler() -> Value {
        json!({"command": "/bin/crowler", "args": ["mcp"]})
    }
    fn put(text: &str) -> String {
        change(text, AT, "crowler", Some(&crowler())).unwrap()
    }
    fn gone(text: &str) -> String {
        change(text, AT, "crowler", None).unwrap()
    }

    #[test]
    fn puts_an_entry_in_and_takes_it_out_again() {
        let entry = "\"crowler\": {\n      \"args\": [\n        \"mcp\"\n      ],\n      \"command\": \"/bin/crowler\"\n    }";
        let cases = [
            // others are there
            ("{\n  \"mcpServers\": {\n    \"notes\": {}\n  },\n  \"theme\": \"dark\"\n}\n", format!("{{\n  \"mcpServers\": {{\n    \"notes\": {{}},\n    {entry}\n  }},\n  \"theme\": \"dark\"\n}}\n")),
            // none is there yet
            ("{\n  \"mcpServers\": {},\n  \"theme\": \"dark\"\n}", format!("{{\n  \"mcpServers\": {{\n    {entry}\n  }},\n  \"theme\": \"dark\"\n}}")),
        ];
        for (before, after) in cases {
            assert_eq!(put(before), after);
            assert_eq!(put(&after), after, "the same again changes nothing");
            assert_eq!(gone(&after), before);
        }
    }

    #[test]
    fn makes_what_is_missing() {
        for (before, others) in [("", json!({})), ("\n", json!({})), ("{}", json!({})), ("{ }\n", json!({})), ("{\n    \"a\": 1\n}\n", json!({"a": 1})), ("{\"a\":1}", json!({"a": 1})), ("{\n\t\"a\": 1\n}", json!({"a": 1}))] {
            let v = read(&put(before)).unwrap();
            assert_eq!(v["mcpServers"]["crowler"], crowler(), "{before:?}");
            assert_eq!(v["a"], others["a"]);
        }
        assert_eq!(put(""), "{\n  \"mcpServers\": {\n    \"crowler\": {\n      \"args\": [\n        \"mcp\"\n      ],\n      \"command\": \"/bin/crowler\"\n    }\n  }\n}\n");
        // as the file is written: four spaces, tabs, or all in one line
        assert!(put("{\n    \"a\": 1\n}\n").contains("\n    \"mcpServers\": {\n        \"crowler\": {\n            \"args\""));
        assert!(put("{\n\t\"a\": 1\n}").contains("\n\t\"mcpServers\": {\n\t\t\"crowler\": {\n\t\t\t\"args\""));
        assert_eq!(put("{\"a\":1}"), format!("{{\"a\":1, \"mcpServers\": {}}}", json!({"crowler": crowler()})));
        let deep = change("{}", &["mcp", "servers"], "crowler", Some(&json!(1))).unwrap();
        assert_eq!(read(&deep).unwrap(), json!({"mcp": {"servers": {"crowler": 1}}}));
    }

    #[test]
    fn remarks_and_commas_at_the_end_stay() {
        let before = "// mine\n{\n  /* all of them */\n  \"mcpServers\": {\n    // the first\n    \"notes\": { \"url\": \"https://a.example//x\" }, // as told\n  },\n}\n";
        let after = put(before);
        assert!(after.contains(", // as told\n    \"crowler\": {") && after.ends_with("\"/bin/crowler\"\n    },\n  },\n}\n"), "{after}");
        assert_eq!(gone(&after), before);
        let before = "{\n  \"mcpServers\": {\n    \"notes\": {} // as told\n  }\n}";
        let after = put(before);
        assert!(after.contains("\"notes\": {}, // as told\n    \"crowler\": {"), "{after}");
        assert_eq!(gone(&after), before);
        // in between
        let three = "{\"mcpServers\": {\"a\": 1, \"crowler\": 2, \"b\": 3}}";
        assert_eq!(gone(three), "{\"mcpServers\": {\"a\": 1, \"b\": 3}}");
        assert_eq!(gone("{\"mcpServers\": {\"crowler\": 2, \"b\": 3}}"), "{\"mcpServers\": {\"b\": 3}}");
        assert_eq!(gone("{\"mcpServers\": { \"crowler\": 2 }}"), "{\"mcpServers\": {}}");
        assert_eq!(gone("{\"mcpServers\": { // mine\n \"crowler\": 2 }}"), "{\"mcpServers\": { // mine\n }}");
        assert_eq!(gone("{\n  \"mcpServers\": {\n    \"crowler\": 2,\n    \"b\": 3\n  }\n}"), "{\n  \"mcpServers\": {\n    \"b\": 3\n  }\n}");
        assert_eq!(gone("{\"theme\": 1}"), "{\"theme\": 1}", "where nothing is, nothing is made");
        // the end of a line as on Windows
        let after = put("{\r\n  \"mcpServers\": {\r\n    \"notes\": {}\r\n  }\r\n}");
        assert_eq!(read(&after).unwrap()["mcpServers"]["crowler"], crowler());
    }

    #[test]
    fn what_cannot_be_read_is_left_alone() {
        for bad in ["{", "{\"a\": }", "{\"a\" 1}", "[1]", "{\"mcpServers\": []}", "{\"mcpServers\": null}", "{\"a\": 1} x", "{\"a\": \"\\q\"}", "nonsense", "{\"a\": 1 \"b\": 2}"] {
            assert!(change(bad, AT, "crowler", Some(&crowler())).is_err(), "{bad}");
        }
        let deep = "{\"a\":".repeat(50_000);
        assert!(change(&deep, AT, "crowler", Some(&crowler())).is_err());
        // the same name twice: the last one counts, as for the programs that read it
        let twice = "{\"mcpServers\": {\"a\": 1}, \"mcpServers\": {\"b\": 2}}";
        assert_eq!(read(&put(twice)).unwrap()["mcpServers"], json!({"b": 2, "crowler": crowler()}));
    }
}
