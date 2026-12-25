//! Small helpers for text: titles, HTML and RTF as plain words.

/// The first line with something in it, at most `most` characters long, cut between words.
pub fn title(s: &str, most: usize) -> String {
    let line = s.lines().map(|l| l.trim().trim_start_matches(['#', '>', '*', '-']).trim()).find(|l| !l.is_empty()).unwrap_or("");
    clip(line, most)
}

/// At most `most` characters, cut between words, with "…" where something is missing.
pub fn clip(s: &str, most: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= most {
        return s;
    }
    let cut: String = s.chars().take(most).collect();
    let at = cut.rfind(' ').filter(|i| *i > cut.len() / 2).unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end())
}

/// At most `most` characters, with the lines as they are.
pub fn cut(s: &str, most: usize) -> String {
    match s.char_indices().nth(most) {
        Some((i, _)) => format!("{}…", s[..i].trim_end()),
        None => s.into(),
    }
}

/// The words of a web page or an HTML mail, a line for each block.
pub fn from_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    let mut pre = 0;
    while let Some(c) = rest.chars().next() {
        if c != '<' {
            let end = rest.find('<').unwrap_or(rest.len());
            words(&rest[..end], pre > 0, &mut out);
            rest = &rest[end..];
            continue;
        }
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |i| &r[i + 3..]);
            continue;
        }
        let name: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '/' || *c == '!').collect::<String>().to_ascii_lowercase();
        if name.is_empty() || name == "/" {
            // a lone "<" is just a character
            words("<", pre > 0, &mut out);
            rest = &rest[1..];
            continue;
        }
        let end = tag_end(rest);
        let tag = &rest[..end];
        rest = &rest[end..];
        match name.trim_end_matches('/') {
            n @ ("script" | "style" | "head" | "template" | "svg" | "title" | "noscript") if !tag.ends_with("/>") => {
                let close = format!("</{n}");
                rest = find_no_case(rest, &close).map_or("", |i| &rest[i + tag_end(&rest[i..])..]);
            }
            "br" => out.push('\n'),
            "li" => {
                line(&mut out);
                out.push_str("- ");
            }
            "td" | "th" => {
                if !out.is_empty() && !out.ends_with(['\n', ' ']) {
                    out.push(' ');
                }
            }
            "pre" => {
                pre += 1;
                line(&mut out);
            }
            "/pre" => {
                pre = (pre - 1).max(0);
                line(&mut out);
            }
            n => {
                // what a point of a list says starts beside its mark: "<li><div>bread</div></li>"
                if matches!(n, "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") && (out.ends_with("\n- ") || out == "- ") {
                    continue;
                }
                let n = n.trim_start_matches('/');
                if matches!(n, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "table" | "ul" | "ol" | "hr") {
                    line(&mut out);
                    if !out.is_empty() && !out.ends_with("\n\n") {
                        out.push('\n');
                    }
                } else if matches!(n, "div" | "tr" | "section" | "article" | "header" | "footer" | "main" | "figure" | "figcaption" | "dt" | "dd" | "form") {
                    line(&mut out);
                }
            }
        }
    }
    tidy(&out)
}

/// No spaces at the ends of lines, and at most one empty line in a row.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut empty = 0;
    for l in s.lines().map(str::trim_end) {
        empty = if l.trim().is_empty() { empty + 1 } else { 0 };
        if empty < 2 && !(out.is_empty() && empty > 0) {
            out.push_str(if empty > 0 { "" } else { l });
            out.push('\n');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn line(out: &mut String) {
    let end = out.trim_end_matches(' ').len();
    out.truncate(end);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn tag_end(s: &str) -> usize {
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (c, Some(q)) if c == q => quote = None,
            ('>', None) => return i + 1,
            _ => {}
        }
    }
    // a quote that never closes: the first ">" ends it after all
    s.find('>').map_or(s.len(), |i| i + 1)
}

fn find_no_case(s: &str, what: &str) -> Option<usize> {
    s.as_bytes().windows(what.len()).position(|w| w.eq_ignore_ascii_case(what.as_bytes()))
}

fn words(s: &str, as_is: bool, out: &mut String) {
    let s = entities(s);
    if as_is {
        out.push_str(&s);
        return;
    }
    for c in s.chars() {
        if c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(['\n', ' ']) {
                out.push(' ');
            }
        } else if !matches!(c, '\u{200b}' | '\u{200c}' | '\u{34f}' | '\u{ad}' | '\u{feff}') {
            out.push(c);
        }
    }
}

/// "&amp;" and its like as the characters they stand for.
pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.char_indices().skip(1).take(10).find(|(_, c)| *c == ';').map(|(i, _)| i);
        match end.and_then(|e| Some((e, entity(&rest[1..e])?))) {
            Some((e, c)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

fn entity(name: &str) -> Option<char> {
    if let Some(n) = name.strip_prefix('#') {
        let n = match n.strip_prefix(['x', 'X']) {
            Some(h) => u32::from_str_radix(h, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(n);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
        "zwnj" => '\u{200c}',
        "shy" => '\u{ad}',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "sbquo" => '‚',
        "ldquo" => '“',
        "rdquo" => '”',
        "bdquo" => '„',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "deg" => '°',
        "times" => '×',
        "larr" => '←',
        "rarr" => '→',
        "sect" => '§',
        "para" => '¶',
        "iexcl" => '¡',
        "iquest" => '¿',
        "szlig" => 'ß',
        "aelig" => 'æ',
        "AElig" => 'Æ',
        "oslash" => 'ø',
        "Oslash" => 'Ø',
        "aring" => 'å',
        "Aring" => 'Å',
        "ccedil" => 'ç',
        "Ccedil" => 'Ç',
        "ntilde" => 'ñ',
        "Ntilde" => 'Ñ',
        _ => return accented(name),
    })
}

/// "eacute", "Ouml": a letter and its accent.
fn accented(name: &str) -> Option<char> {
    let letter = name.chars().next().filter(|c| c.is_ascii_alphabetic())?;
    const ROWS: [(&str, &str, &str); 5] = [("acute", "aeiouyAEIOUY", "áéíóúýÁÉÍÓÚÝ"), ("grave", "aeiouAEIOU", "àèìòùÀÈÌÒÙ"), ("circ", "aeiouAEIOU", "âêîôûÂÊÎÔÛ"), ("uml", "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"), ("tilde", "aoAO", "ãõÃÕ")];
    let (_, plain, marked) = ROWS.iter().find(|(n, _, _)| *n == &name[1..])?;
    marked.chars().nth(plain.chars().position(|c| c == letter)?)
}

/// The words of an RTF document.
pub fn from_rtf(rtf: &[u8]) -> String {
    let mut out: Vec<u16> = vec![];
    let push = |out: &mut Vec<u16>, c: char| out.extend(c.encode_utf16(&mut [0; 2]).iter());
    let mut i = 0;
    // whether the group is left out, and how many characters stand in for one written as a number
    let mut stack = vec![(false, 1usize)];
    let mut skip = 0;
    while i < rtf.len() {
        let (hidden, stand_in) = stack.last().copied().unwrap_or((false, 1));
        match rtf[i] {
            b'{' => {
                stack.push((hidden, stand_in));
                i += 1;
            }
            b'}' => {
                if stack.len() > 1 {
                    stack.pop();
                }
                i += 1;
            }
            b'\\' if i + 1 < rtf.len() => {
                let c = rtf[i + 1];
                if c == b'\'' {
                    let byte = rtf.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()).unwrap_or(b'?');
                    if skip > 0 {
                        skip -= 1;
                    } else if !hidden {
                        push(&mut out, windows_1252(byte));
                    }
                    i += 4;
                } else if c.is_ascii_alphabetic() {
                    let end = (i + 1..rtf.len()).find(|j| !rtf[*j].is_ascii_alphabetic()).unwrap_or(rtf.len());
                    let word = std::str::from_utf8(&rtf[i + 1..end]).unwrap_or("");
                    let to = (end..rtf.len()).find(|j| !(rtf[*j].is_ascii_digit() || *j == end && rtf[*j] == b'-')).unwrap_or(rtf.len());
                    let n: Option<i32> = std::str::from_utf8(&rtf[end..to]).ok().and_then(|s| s.parse().ok());
                    i = if rtf.get(to) == Some(&b' ') { to + 1 } else { to };
                    match word {
                        "par" | "line" | "row" | "sect" | "page" if !hidden => push(&mut out, '\n'),
                        "tab" | "cell" if !hidden => push(&mut out, '\t'),
                        "u" if !hidden => {
                            out.push(n.unwrap_or(63) as i16 as u16);
                            skip = stand_in;
                        }
                        "uc" => {
                            if let Some(top) = stack.last_mut() {
                                top.1 = n.unwrap_or(1).max(0) as usize;
                            }
                        }
                        "emdash" if !hidden => push(&mut out, '—'),
                        "endash" if !hidden => push(&mut out, '–'),
                        "bullet" if !hidden => push(&mut out, '•'),
                        "lquote" if !hidden => push(&mut out, '‘'),
                        "rquote" if !hidden => push(&mut out, '’'),
                        "ldblquote" if !hidden => push(&mut out, '“'),
                        "rdblquote" if !hidden => push(&mut out, '”'),
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "object" | "header" | "footer" | "listtable" | "listoverridetable" | "NeXTGraphic" => {
                            if let Some(top) = stack.last_mut() {
                                top.0 = true;
                            }
                        }
                        _ => {}
                    }
                } else {
                    match c {
                        b'*' => {
                            if let Some(top) = stack.last_mut() {
                                top.0 = true;
                            }
                        }
                        b'~' if !hidden => push(&mut out, ' '),
                        b'\n' | b'\r' if !hidden => push(&mut out, '\n'),
                        b'\\' | b'{' | b'}' if !hidden => push(&mut out, c as char),
                        _ => {}
                    }
                    i += 2;
                }
            }
            b'\n' | b'\r' => i += 1,
            b => {
                if skip > 0 {
                    skip -= 1;
                } else if !hidden {
                    push(&mut out, windows_1252(b));
                }
                i += 1;
            }
        }
    }
    tidy(&String::from_utf16_lossy(&out))
}

fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', ' ', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', ' ', 'Ž', ' ', ' ', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', ' ', 'ž', 'Ÿ',
    ];
    if (0x80..0xa0).contains(&b) { HIGH[b as usize - 0x80] } else { b as char }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_as_a_person_reads_it() {
        let h = "<html><head><title>x</title><style>p{color:red}</style></head><body><p>Dear&nbsp;Ana,</p><p>see <a href='https://x.y/?a>b'>the  plan</a><br>1 &lt; 2 &amp; caf&eacute; &#128512;</p><ul><li>one<li>two</ul><script>if(a<b){}</script><table><tr><td>a</td><td>b</td></tr></table></body></html>";
        assert_eq!(from_html(h), "Dear Ana,\n\nsee the plan\n1 < 2 & café 😀\n\n- one\n- two\n\na b");
        assert_eq!(from_html("no tags & all, a <b"), "no tags & all, a");
        assert_eq!(from_html("1 < 2"), "1 < 2");
        assert_eq!(from_html("<ul><li><div>bread</div></li><li><div>salt</div></li><li></li></ul><p>end</p>"), "- bread\n- salt\n-\n\nend");
    }

    #[test]
    fn rtf_as_a_person_reads_it() {
        let r = br"{\rtf1\ansi{\fonttbl{\f0 Helvetica;}}{\*\expandedcolortbl;;}\f0\fs24 \cf0 Milk\'e9 \{x\}\par second \u9731 ? \uc0\u55357 \u56832 end\
third}";
        assert_eq!(from_rtf(r), "Milké {x}\nsecond ☃ 😀end\nthird");
    }

    #[test]
    fn titles_end_between_words() {
        assert_eq!(title("\n\n## Plan for the week\nmore", 60), "Plan for the week");
        assert_eq!(clip("one two three four", 12), "one two…");
        assert_eq!(clip("日本語の長い題名です", 4), "日本語の…");
    }
}
