//! Bytes into text, and what of a text counts when it is asked whether a page changed.

use encoding_rs::Encoding;
use xxhash_rust::xxh3::xxh3_64;

/// Text in whatever letters it was written: by its first bytes, the server's word (`charset`), the page's own word,
/// and otherwise by how it looks.
pub fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    if let Some((e, n)) = Encoding::for_bom(bytes) {
        return e.decode_without_bom_handling(&bytes[n..]).0.into_owned();
    }
    if let Some(e) = charset.and_then(|c| Encoding::for_label(c.trim_matches(['"', '\'', ' ']).as_bytes())) {
        return e.decode_without_bom_handling(bytes).0.into_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let own = ["charset=", "encoding="].iter().find_map(|k| {
        let rest = head[head.find(k)? + k.len()..].trim_start_matches(['"', '\'', ' ']);
        Encoding::for_label(&rest.as_bytes()[..rest.find(|c: char| !c.is_ascii_alphanumeric() && !"-_:".contains(c)).unwrap_or(rest.len())])
    });
    match (own, std::str::from_utf8(bytes)) {
        // a page that says one thing and is valid UTF-8 is UTF-8
        (_, Ok(s)) => s.to_string(),
        (Some(e), _) if e != encoding_rs::UTF_16LE && e != encoding_rs::UTF_16BE => e.decode_without_bom_handling(bytes).0.into_owned(),
        _ => {
            let mut d = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
            d.feed(&bytes[..bytes.len().min(64 << 10)], true);
            d.guess(None, chardetng::Utf8Detection::Allow).decode_without_bom_handling(bytes).0.into_owned()
        }
    }
}

/// The five of XML and the numbered ones, for places no parser has been over.
pub fn entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => n.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32),
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

pub fn hash(s: &str) -> i64 {
    xxh3_64(s.as_bytes()) as i64
}

const UNITS: &[&str] = &["second", "minute", "hour", "day", "week", "month", "year", "sec", "min", "hr", "hrs", "mins", "secs", "h", "m", "s", "d", "w", "y"];
const COUNTED: &[&str] = &[
    "view", "comment", "like", "share", "reply", "replie", "vote", "read", "visit", "visitor", "download", "follower", "subscriber", "member", "guest", "user", "online", "reaction", "upvote", "point", "star", "fork",
    "watcher", "click", "play", "listener", "watching", "impression", "hit", "aufruf", "aufrufe", "kommentar", "kommentare", "vue", "commentaire", "vista", "visita", "comentario", "visualizzazioni", "commenti",
];
const CALENDAR: &[&str] = &[
    "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec",
    "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday", "mon", "tue", "wed", "thu", "fri", "sat", "sun", "am", "pm", "utc", "gmt", "cet", "est", "pst", "at", "on", "the", "of", "today", "yesterday", "now",
    "januar", "februar", "märz", "mai", "juni", "juli", "oktober", "dezember", "janvier", "février", "mars", "avril", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre", "enero", "febrero",
    "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre", "uhr", "um", "le", "de",
];
const STAMPS: &[&str] = &["updated", "last", "published", "posted", "modified", "edited", "generated", "retrieved", "page", "aktualisiert", "stand", "zuletzt", "mis", "actualizado", "copyright", "©", "time", "date", "today", "server"];

/// A text as it counts for "changed": without counters ("1,204 views"), ages ("3 hours ago") and lines that are
/// only a date or a stamp ("Last updated 12 May 2024"). Prices and all other numbers stay.
pub fn lasting(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bare = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '©').to_lowercase();
    let number = |w: &str| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        let w = w.strip_suffix(['k', 'K', 'm', 'M']).unwrap_or(w);
        !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit() || b",.:-/".contains(&b))
    };
    let one = |w: &str, list: &[&str]| list.contains(&w) || w.strip_suffix('s').is_some_and(|w| list.contains(&w));
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let has_number = words.iter().any(|w| w.bytes().any(|b| b.is_ascii_digit()));
        if has_number && words.len() <= 14 {
            let dated = |w: &&str| number(w) || w.bytes().all(|b| !b.is_ascii_alphanumeric() && b < 128) || CALENDAR.contains(&bare(w).as_str()) || bare(w).trim_end_matches(|c: char| c.is_alphabetic()).parse::<u8>().is_ok();
            let rest = words.iter().filter(|w| !dated(w)).count();
            // a lone number may be a price; a date has a month or two numbers
            let date = words.len() > 1 || words[0].matches(['-', '/', '.', ':']).count() >= 2;
            if (rest == 0 && date) || (STAMPS.contains(&bare(words[0]).as_str()) && rest <= 5 && words.iter().filter(|w| dated(w)).count() >= 1 && rest < words.len() && words.len() - rest >= rest.min(3)) {
                continue;
            }
        }
        let mut i = 0;
        while i < words.len() {
            let next = words.get(i + 1).map(|w| bare(w)).unwrap_or_default();
            if has_number && (number(words[i]) || matches!(bare(words[i]).as_str(), "a" | "an")) {
                if one(&next, UNITS) && words.get(i + 2).is_some_and(|w| bare(w) == "ago") {
                    i += 3;
                    continue;
                }
                if number(words[i]) && one(&next, COUNTED) {
                    i += 2;
                    continue;
                }
            }
            out.push_str(words[i]);
            out.push(' ');
            i += 1;
        }
        out.push('\n');
    }
    out
}

/// A text without its numbers and dates: two made-up pages that differ in nothing else are the same.
pub fn without_numbers(text: &str) -> String {
    text.split_whitespace().filter(|w| !w.bytes().any(|b| b.is_ascii_digit()) && !CALENDAR.contains(&w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str())).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_of_all_kinds() {
        assert_eq!(decode("Größe".as_bytes(), None), "Größe");
        assert_eq!(decode(b"Gr\xf6\xdfe", Some("iso-8859-1")), "Größe");
        assert_eq!(decode(b"<meta charset=\"windows-1251\">\xcf\xf0\xe8\xe2\xe5\xf2", None), "<meta charset=\"windows-1251\">Привет");
        assert_eq!(decode(b"\xef\xbb\xbfabc", Some("latin1")), "abc");
        // says latin1, is UTF-8
        assert!(decode("<meta charset=iso-8859-1>Größe".as_bytes(), None).ends_with("Größe"));
        assert_eq!(entities("a&amp;b &#228;&#xe4; &unknown; & c"), "a&b ää &unknown; & c");
    }

    #[test]
    fn counters_and_dates_do_not_count() {
        let same = |a: &str, b: &str| lasting(a) == lasting(b);
        assert!(same("Tiles of Lisbon\n1,204 views\nPosted 3 hours ago by Ana", "Tiles of Lisbon\n1,377 views\nPosted 5 hours ago by Ana"));
        assert!(same("Last updated: 12 May 2024\nText", "Last updated: 13 May 2024, 10:15\nText"));
        assert!(same("Thursday, December 24, 2026\nText", "Friday, December 25, 2026\nText"));
        assert!(same("Text\n12 comments", "Text\n1 comment"));
    }

    #[test]
    fn prices_and_facts_do() {
        let same = |a: &str, b: &str| lasting(a) == lasting(b);
        assert!(!same("Price: €12.99", "Price: €14.99") && !same("12.99", "14.99") && !same("Version 2.1", "Version 2.2"));
        assert!(!same("Open from 9 to 17", "Open from 10 to 17") && !same("The tram costs 3 euros", "The tram costs 4 euros"));
        assert!(!same("In May 2024 the museum opens", "In June 2024 the museum opens"));
    }

    #[test]
    fn made_up_pages_are_alike_without_numbers() {
        assert_eq!(without_numbers("Page 12 of the list, 3 May"), without_numbers("Page 13 of the list, 4 June"));
        assert_ne!(without_numbers("Red tiles 3"), without_numbers("Blue tiles 3"));
    }
}
