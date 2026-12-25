//! Addresses: one form for each page, which ones belong to a site, which only lead round in circles, and which
//! would change something.

use std::collections::{HashMap, HashSet};

use url::{Host, Url};

/// What a visitor's click carries along to be counted. None of it says which page is meant.
const TRACKING: &[&str] = &[
    "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "fbclid", "msclkid", "twclid", "ttclid", "yclid", "igshid", "igsh", "_ga", "_gl", "mkt_tok", "vero_id", "vero_conv", "oly_enc_id",
    "oly_anon_id", "wickedid", "s_cid", "cmpid", "ref_src", "ref_url", "spm", "scm", "trk", "trkinfo", "li_fat_id", "epik", "phpsessid", "jsessionid", "aspsessionid", "sessionid",
];
const TRACKING_STARTS: &[&str] = &["utm_", "mc_", "pk_", "mtm_", "hsa_", "_hs", "at_custom", "itm_"];

/// Only put what another page shows in another order or dress, or answer to it.
const REARRANGE: &[&str] = &[
    "sort", "sortby", "sort_by", "order", "orderby", "order_by", "dir", "direction", "per_page", "perpage", "pagesize", "page_size", "replytocom", "print", "printable", "share", "highlight",
    "returnto", "return_to", "return_url", "returnurl", "redirect", "redirect_to", "redirect_uri", "continue",
];

/// The address of a page as Crowl keeps it: no fragment, no tracking, no name and password.
pub fn tidy(u: &Url) -> Url {
    let mut u = u.clone();
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    if let Some(q) = u.query() {
        let kept: Vec<&str> = q
            .split('&')
            .filter(|p| {
                let name = p.split('=').next().unwrap_or("").to_ascii_lowercase();
                !p.is_empty() && !TRACKING.contains(&name.as_str()) && !TRACKING_STARTS.iter().any(|s| name.starts_with(s))
            })
            .collect();
        let kept = kept.join("&");
        u.set_query((!kept.is_empty()).then_some(&kept));
    }
    if let Some(at) = u.path().to_ascii_lowercase().find(";jsessionid=") {
        let path = u.path()[..at].to_string();
        u.set_path(&path);
    }
    u
}

/// An address as a person types it.
pub fn typed(s: &str) -> Option<Url> {
    let s = s.trim();
    let u = match Url::parse(s) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => u,
        // "localhost:3000" reads as a scheme of its own
        _ if !s.contains("://") && !s.is_empty() && !s.contains(char::is_whitespace) && !s.split('/').next().unwrap_or("").contains('@') => Url::parse(&format!("{}://{s}", if own_computer(s) { "http" } else { "https" })).ok()?,
        _ => return None,
    };
    u.host_str().is_some_and(|h| !h.is_empty()).then(|| tidy(&u))
}

fn own_computer(s: &str) -> bool {
    let host = s.split(['/', ':', '?']).next().unwrap_or("");
    host == "localhost" || host.ends_with(".local") || host.parse::<std::net::Ipv4Addr>().is_ok()
}

/// Host and port, without "www.": what makes a site.
pub fn site_of(u: &Url) -> String {
    let host = u.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    }
}

/// Two hosts of one owner, as far as names tell: the same last two labels, or three where the second is short
/// ("example.co.uk"). Sign-ins are sent only there.
pub fn same_owner(a: &Url, b: &Url) -> bool {
    match (a.host(), b.host()) {
        (Some(Host::Domain(a)), Some(Host::Domain(b))) => a == b || (owner(a).contains('.') && owner(a) == owner(b)),
        (a, b) => a == b,
    }
}
fn owner(host: &str) -> String {
    let labels: Vec<&str> = host.split('.').collect();
    let n = if labels.len() > 2 && labels[labels.len() - 2].len() <= 3 && labels[labels.len() - 1].len() == 2 { 3 } else { 2 };
    labels[labels.len().saturating_sub(n)..].join(".")
}

/// "%C3%A4" as "ä", so that patterns can be typed as they are read.
pub fn decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(x), Some(y)) => {
                out.push(x * 16 + y);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// A pattern of the settings. `*` stands for anything. Without one it means that page and all beneath it; with
/// neither dot nor slash, any address with that word in it. "http" and "https", large and small letters are the same.
#[derive(Clone, Debug)]
pub struct Pattern {
    text: String,
    path_only: bool,
}

impl Pattern {
    pub fn new(s: &str) -> Option<Pattern> {
        let s = decoded(s.trim()).to_lowercase();
        let s = s.strip_prefix("https://").or(s.strip_prefix("http://")).unwrap_or(&s);
        let s = s.strip_prefix("www.").unwrap_or(s);
        if s.is_empty() {
            return None;
        }
        let word = !s.contains(['/', '.', '*', ':']);
        Some(Pattern { path_only: s.starts_with('/'), text: if word { format!("*{s}*") } else { s.to_string() } })
    }

    pub fn fits(&self, u: &Url) -> bool {
        let path = decoded(&match u.query() {
            Some(q) => format!("{}?{q}", u.path()),
            None => u.path().to_string(),
        })
        .to_lowercase();
        let whole = if self.path_only { path } else { format!("{}{path}", site_of(u)) };
        let p = self.text.as_str();
        if !p.contains('*') {
            let p = p.trim_end_matches('/');
            return whole.strip_prefix(p).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']));
        }
        glob(p.as_bytes(), whole.as_bytes()) || p.strip_suffix("/*").is_some_and(|p| glob(p.as_bytes(), whole.as_bytes()))
    }
}

/// Whether `s` is `p`, with `*` for anything.
pub fn glob(p: &[u8], s: &[u8]) -> bool {
    let (mut i, mut j, mut star, mut from) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && p[i] == b'*' {
            star = Some(i);
            from = j;
            i += 1;
        } else if i < p.len() && p[i] == s[j] {
            i += 1;
            j += 1;
        } else if let Some(at) = star {
            from += 1;
            (i, j) = (at + 1, from);
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == b'*')
}

/// Which addresses belong to a site.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub sites: HashSet<String>,
    pub keep: Vec<Pattern>,
    pub skip: Vec<Pattern>,
}

impl Scope {
    pub fn has(&self, u: &Url) -> bool {
        matches!(u.scheme(), "http" | "https")
            && if self.keep.is_empty() { self.sites.contains(&site_of(u)) } else { self.keep.iter().any(|p| p.fits(u)) }
            && !self.skips(u)
    }
    pub fn skips(&self, u: &Url) -> bool {
        self.skip.iter().any(|p| p.fits(u))
    }
}

/// What a name at the end of a path says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    Page,
    Document,
    /// Sound, video, an archive, a program, a picture, a style: nothing to read as a page.
    Other,
}

pub fn named(u: &Url) -> Named {
    let last = u.path().rsplit('/').next().unwrap_or("");
    let Some((stem, end)) = last.rsplit_once('.') else { return Named::Page };
    if stem.is_empty() {
        return Named::Page;
    }
    match end.to_ascii_lowercase().as_str() {
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "rtf" | "epub" => Named::Document,
        "zip" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "rar" | "7z" | "tar" | "dmg" | "exe" | "msi" | "pkg" | "deb" | "rpm" | "apk" | "ipa" | "iso" | "bin" | "jar" | "whl" | "crate" | "mp3" | "m4a"
        | "wav" | "ogg" | "oga" | "flac" | "aac" | "mp4" | "m4v" | "mov" | "avi" | "mkv" | "webm" | "ogv" | "css" | "js" | "mjs" | "map" | "json" | "wasm" | "woff" | "woff2" | "ttf" | "otf" | "eot"
        | "ico" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "psd" | "ics" | "vcf" | "torrent" | "swf" | "sig" | "asc" | "sha256" | "csv" | "tsv"
        | "parquet" => Named::Other,
        _ => Named::Page,
    }
}

/// Words of a link that does something instead of showing something.
const ACTS: &[&str] = &[
    "logout", "logoff", "signout", "signoff", "delete", "remove", "destroy", "erase", "purge", "trash", "discard", "unsubscribe", "unfollow", "unlike", "upvote", "downvote", "revoke", "deactivate", "activate", "disable",
    "enable", "cancel", "decline", "reject", "approve", "confirm", "unarchive", "mute", "unmute", "unblock", "resend", "reset", "toggle", "dismiss", "checkout", "purchase", "uninstall", "unpublish", "unstar", "unpin",
    "unwatch", "reopen", "markread", "markasread", "impersonate",
];
/// Deeds that are now and then the name of a page of their own: they act behind the thing they act on
/// (/user/ana/follow), with parameters (/vote?id=7) or as one (?like=1).
const DEEDS: &[&str] = &["vote", "follow", "like", "subscribe", "accept", "join", "leave", "send", "buy", "pay", "flag", "star", "pin", "hide", "unhide", "fave", "favorite", "favourite", "bookmark", "repost", "retweet", "rsvp"];
/// Words that are as often the name of a place (/archive/2024, /order/7, /watch?v=, /docs/install): they act only
/// at the end, behind the number of the thing they act on (/message/7/archive).
const MAY_ACT: &[&str] = &["archive", "block", "report", "order", "install", "transfer", "publish", "watch", "close", "merge", "lock", "restore", "share", "assign"];
/// Two words that act together.
const ACTS_TWO: &[(&str, &str)] = &[("log", "out"), ("log", "off"), ("sign", "out"), ("sign", "off"), ("opt", "out"), ("mark", "read"), ("mark", "as"), ("mark", "all"), ("mark", "unread"), ("add", "to"), ("switch", "user")];
/// Parameters that name something to do, or carry the proof that a person meant it.
const ACT_NAMES: &[&str] = &["action", "do", "op", "cmd", "command", "method", "task", "operation"];
const PROOFS: &[&str] = &["token", "csrf", "csrftoken", "nonce", "wpnonce", "authenticity", "sesskey", "xsrf", "auth"];
/// Values of those that only show.
const ACT_SHOWS: &[&str] = &["view", "show", "read", "display", "list", "index", "open", "details", "detail"];
/// "Log out" as links say it in other languages.
const LOG_OUT: &[&str] = &["abmelden", "ausloggen", "déconnexion", "se déconnecter", "cerrar sesión", "salir", "esci", "sair", "terminar sessão", "uitloggen", "afmelden", "wyloguj", "logga ut", "log ud", "logg ut", "kirjaudu ulos", "выйти", "выход", "αποσύνδεση", "çıkış", "退出", "登出", "ログアウト", "로그아웃"];

fn tokens(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut low = false;
    for c in s.chars() {
        if !c.is_alphanumeric() {
            low = false;
            out.push(String::new());
            continue;
        }
        if out.is_empty() || (c.is_uppercase() && low) {
            out.push(String::new());
        }
        low = c.is_lowercase();
        if let Some(w) = out.last_mut() {
            w.extend(c.to_lowercase());
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

fn acts(words: &[String]) -> bool {
    // a long name is a title ("how-to-delete-a-page-in-word"), unless it starts with the deed
    let near = if words.len() <= 4 { words.len() } else { 1 };
    words.iter().take(near).any(|w| ACTS.contains(&w.as_str())) || words.windows(2).take(near).any(|w| ACTS_TWO.contains(&(w[0].as_str(), w[1].as_str())))
}

/// True for a link that would log out, delete, mark as read and the like. Asked before every request that carries a
/// sign-in; it rather leaves out a page too many than follow one such link. `words` is what the link says.
pub fn changes_something(u: &Url, words: &str) -> bool {
    let folders: Vec<Vec<String>> = u.path().split('/').map(|s| tokens(&decoded(s))).filter(|t| !t.is_empty()).collect();
    if folders.iter().any(|t| acts(t)) {
        return true;
    }
    if let Some((last, before)) = folders.split_last()
        && last.len() <= 2
    {
        let is = |list: &[&str]| list.contains(&last[0].as_str());
        let numbered = before.iter().flatten().any(|w| w.bytes().any(|b| b.is_ascii_digit()));
        if (is(DEEDS) && (!before.is_empty() || u.query().is_some())) || (is(MAY_ACT) && numbered) {
            return true;
        }
    }
    for (name, value) in u.query_pairs() {
        let (name, value) = (tokens(&name), tokens(&value));
        let is = |list: &[&str]| name.iter().any(|n| list.contains(&n.as_str()));
        // "task=12" names a task, "task=remove" does something
        let number = !value.is_empty() && value.iter().all(|v| v.bytes().all(|b| b.is_ascii_digit()));
        if is(PROOFS) || is(DEEDS) || (is(ACT_NAMES) && !number && !value.first().is_some_and(|v| ACT_SHOWS.contains(&v.as_str()))) {
            return true;
        }
        if acts(&name) || (value.len() <= 3 && acts(&value)) {
            return true;
        }
    }
    let words = words.trim().to_lowercase();
    let said = tokens(&words);
    (said.len() <= 4 && acts(&said)) || LOG_OUT.contains(&words.as_str())
}

/// Where a visitor is sent to sign in.
pub fn signs_in(u: &Url) -> bool {
    let words: Vec<String> = u.path().split('/').flat_map(tokens).collect();
    words.iter().any(|w| matches!(w.as_str(), "login" | "signin" | "logon" | "sso" | "saml" | "oauth" | "oauth2" | "authorize" | "authenticate")) || words.windows(2).any(|w| w[0] == "log" && w[1] == "in" || w[0] == "sign" && w[1] == "in")
}

/// Whether `u` lies beneath a start address: the same page or below it, or, where it names a file, beside it.
pub fn beneath(start: &Url, u: &Url) -> bool {
    let path = start.path();
    let last = path.rsplit('/').next().unwrap_or("");
    let folder = if last.contains('.') { &path[..path.len() - last.len()] } else { path };
    let folder = folder.trim_end_matches('/');
    site_of(start) == site_of(u) && u.path().strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Keeps the crawler out of places that never end. Six ways tell them:
///
/// 1. An address longer than 1000 characters, more than 14 folders deep, or with the same folder three times
///    (a broken relative link that nests for ever: /a/b/a/b/a/b).
/// 2. A parameter that only sorts, prints or answers what another page shows (`?sort=`, `?replytocom=`).
/// 3. A calendar: an address that ends in a date, or has one as a parameter. The most of one form is 24, and none
///    more than a year ahead. (A post at /2024/05/12/its-name does not end in its date and is not one.)
/// 4. More than 8 mixes of parameters at one path (the filters of a shop): from then on only those with one.
/// 5. More than half of the site's pages at one path with two parameters or more.
/// 6. Pages of one form (the same address but for numbers) of which 10 were read and 8 in 10 said nothing new:
///    their text without its numbers was that of another. Paging, counters and made-up pages end here.
#[derive(Default)]
pub struct Traps {
    dated: HashMap<String, usize>,
    mixes: HashMap<String, HashSet<String>>,
    many: HashMap<String, usize>,
    seen: HashMap<String, Seen>,
    most: usize,
}
#[derive(Default)]
struct Seen {
    read: usize,
    stale: usize,
    texts: HashSet<i64>,
}

impl Traps {
    pub fn new(pages: u32) -> Traps {
        Traps { most: (pages as usize / 2).max(50), ..Default::default() }
    }

    /// Whether to leave a new address out. One that is let in is counted.
    pub fn cut(&mut self, u: &Url, this_year: i16) -> bool {
        let folders: Vec<&str> = u.path_segments().map(|s| s.filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        if u.as_str().len() > 1000 || folders.len() > 14 || folders.iter().any(|f| f.parse::<u32>().is_err() && folders.iter().filter(|g| *g == f).count() > 2) {
            return true;
        }
        let names: Vec<String> = u.query_pairs().map(|(n, _)| n.to_lowercase()).collect();
        if names.iter().any(|n| REARRANGE.contains(&n.trim_end_matches("[]"))) {
            return true;
        }
        if self.spent(u) {
            return true;
        }
        if let Some(year) = date_in(u, &folders) {
            let n = self.dated.entry(form(u)).or_default();
            if year > this_year + 1 || *n >= 24 {
                return true;
            }
            *n += 1;
        }
        if names.len() >= 2 {
            let path = format!("{}{}", site_of(u), u.path());
            let n = self.many.entry(path.clone()).or_default();
            let mut mix = names;
            mix.sort();
            let mixes = self.mixes.entry(path).or_default();
            if *n >= self.most || (mixes.len() >= 8 && !mixes.contains(&mix.join("&"))) {
                return true;
            }
            mixes.insert(mix.join("&"));
            *n += 1;
        }
        false
    }

    /// Whether the pages of this form have stopped saying anything new.
    pub fn spent(&self, u: &Url) -> bool {
        self.seen.get(&form(u)).is_some_and(|s| s.read >= 10 && s.stale * 10 >= s.read * 8)
    }

    /// Told of each page read: `bare` is its text without numbers.
    pub fn read(&mut self, u: &Url, bare: i64) {
        let s = self.seen.entry(form(u)).or_default();
        s.read += 1;
        if !s.texts.insert(bare) {
            s.stale += 1;
        }
    }
}

/// An address with its numbers made alike, and only the names of its parameters.
fn form(u: &Url) -> String {
    let mut out = site_of(u);
    let mut number = false;
    for c in u.path().chars() {
        if c.is_ascii_digit() {
            if !number {
                out.push('0');
            }
            number = true;
        } else {
            number = false;
            out.push(c);
        }
    }
    let mut names: Vec<String> = u.query_pairs().map(|(n, _)| n.to_lowercase()).collect();
    names.sort();
    names.dedup();
    format!("{out}?{}", names.join("&"))
}

/// The year of the date an address ends in or has as a parameter.
fn date_in(u: &Url, folders: &[&str]) -> Option<i16> {
    let year = |s: &str| s.parse::<i16>().ok().filter(|y| s.len() == 4 && (1900..=2999).contains(y));
    let small = |s: &str| (1..=2).contains(&s.len()) && s.parse::<u8>().is_ok_and(|n| (1..=31).contains(&n));
    // 2024-05, 2024-05-12, 20240512, 2024-w07
    let date = |s: &str| {
        let bits: Vec<&str> = s.split(['-', '_', '/', '.']).collect();
        match bits[..] {
            [y, m] | [y, m, _] if small(m) || (m.len() == 3 && m.to_ascii_lowercase().starts_with('w')) => year(y),
            [one] if one.len() == 8 && one.bytes().all(|b| b.is_ascii_digit()) => year(&one[..4]).filter(|y| (1990..=2100).contains(y)),
            _ => None,
        }
    };
    let path = match folders {
        [.., y, m, d] if small(m) && small(d) && year(y).is_some() => year(y),
        [.., y, m] if small(m) && year(y).is_some() => year(y),
        [.., last] => date(last),
        [] => None,
    };
    path.or_else(|| {
        u.query_pairs().find_map(|(name, v)| {
            let name = name.to_lowercase();
            date(&v).or_else(|| (["year", "yr", "y", "cal_year"].contains(&name.as_str())).then(|| year(&v)).flatten())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn one_form_for_each_page() {
        assert_eq!(tidy(&u("https://Example.com:443/a?utm_source=x&id=3&fbclid=abc#top")).as_str(), "https://example.com/a?id=3");
        assert_eq!(tidy(&u("https://example.com/a?gclid=1")).as_str(), "https://example.com/a");
        assert_eq!(tidy(&u("https://me:secret@example.com/a;jsessionid=12?x=1")).as_str(), "https://example.com/a?x=1");
        assert_eq!(typed("example.com/docs").unwrap().as_str(), "https://example.com/docs");
        assert_eq!(typed("localhost:3000/x").unwrap().as_str(), "http://localhost:3000/x");
        assert!(typed("mailto:a@b.example").is_none() && typed("two words").is_none() && typed("").is_none() && typed("file:///etc/hosts").is_none());
    }

    #[test]
    fn patterns_as_people_write_them() {
        let fits = |p: &str, a: &str| Pattern::new(p).unwrap().fits(&u(a));
        assert!(fits("https://docs.example.com/guide/*", "https://docs.example.com/guide/a/b?x=1"));
        assert!(fits("https://docs.example.com/guide/*", "http://www.docs.example.com/guide"));
        assert!(!fits("https://docs.example.com/guide/*", "https://docs.example.com/guidelines"));
        assert!(fits("docs.example.com/guide", "https://docs.example.com/Guide/a"));
        assert!(!fits("docs.example.com/guide", "https://docs.example.com/guides"));
        assert!(fits("/blog/*", "https://any.example/blog/1") && !fits("/blog/*", "https://any.example/news/blog/1"));
        assert!(fits("*.pdf", "https://any.example/a/b.pdf") && !fits("*.pdf", "https://any.example/b.pdf.html"));
        assert!(fits("*.example.com/*", "https://a.example.com/x") && fits("straße", "https://a.example/Stra%C3%9Fe/1"));
    }

    #[test]
    fn a_site_is_its_host_unless_patterns_say_more() {
        let mut s = Scope { sites: ["example.com".to_string()].into(), ..Default::default() };
        assert!(s.has(&u("https://www.example.com/a")) && s.has(&u("http://example.com/")) && !s.has(&u("https://shop.example.com/")) && !s.has(&u("https://example.com:8443/")));
        s.skip = vec![Pattern::new("/private").unwrap()];
        assert!(!s.has(&u("https://example.com/private/x")) && s.has(&u("https://example.com/public")));
        s.keep = vec![Pattern::new("shop.example.com").unwrap()];
        assert!(s.has(&u("https://shop.example.com/1")) && !s.has(&u("https://example.com/public")));
    }

    #[test]
    fn links_that_do_something_are_told_from_links_that_show() {
        for a in [
            "/logout", "/users/sign_out", "/account/signOut", "/item/5/delete", "/delete-account", "/notifications/markAsRead", "/mark-all-as-read", "/unsubscribe/abc", "/index.php?action=delete&id=1", "/x?do=purge",
            "/a?id=3&_method=delete", "/cart/add-to-cart/3", "/x?_wpnonce=ab12", "/thread/3?vote=up", "/friends/remove/4", "/log-out", "/message/7/archive", "/issues/3/close", "/x?like=1", "/vote?id=7&how=up", "/user/ana/follow", "/item/7/share", "/hide?id=7&auth=ab",
        ] {
            assert!(changes_something(&u(&format!("https://a.example{a}")), "x"), "{a} would be followed");
        }
        assert!(changes_something(&u("https://a.example/session/end"), "Log out") && changes_something(&u("https://a.example/s/7"), "Αποσύνδεση"));
        for a in ["/", "/projects/7", "/docs/how-to-delete-a-page-in-word", "/index.php?action=view&id=1", "/blog/2024/05/spring", "/wiki/Main_Page", "/x?page=2", "/settings", "/order/123", "/orders", "/archive/2024", "/watch?v=ab12", "/board?task=12", "/reports/7", "/docs/install", "/author/ana", "/find?q=how+to+delete+a+file"] {
            assert!(!changes_something(&u(&format!("https://a.example{a}")), "Read on"), "{a} is left out");
        }
    }

    #[test]
    fn what_lies_beneath_a_start() {
        let is = |start: &str, a: &str| beneath(&u(start), &u(a));
        assert!(is("https://a.example/", "https://a.example/x/y") && is("https://a.example/index.html", "https://a.example/x"));
        assert!(is("https://a.example/tram", "https://a.example/tram/latest/") && is("https://a.example/tram", "https://www.a.example/tram"));
        assert!(!is("https://a.example/tram", "https://a.example/trams") && !is("https://a.example/tram/", "https://a.example/bus/"));
        assert!(is("https://a.example/guide/start.html", "https://a.example/guide/two") && !is("https://a.example/guide/start.html", "https://b.example/guide/two"));
    }

    #[test]
    fn endless_places_are_cut() {
        let mut t = Traps::new(500);
        assert!(t.cut(&u("https://a.example/a/b/a/b/a/b"), 2026) && !t.cut(&u("https://a.example/a/b/a"), 2026));
        assert!(t.cut(&u("https://a.example/list?sort=price"), 2026) && t.cut(&u("https://a.example/post?replytocom=5"), 2026));
        // a calendar: far ahead, or more than its share
        assert!(t.cut(&u("https://a.example/events/2031/05"), 2026) && t.cut(&u("https://a.example/cal?month=2031-05"), 2026));
        let let_in = (0..200).filter(|i| !t.cut(&u(&format!("https://a.example/cal/{}/{}", 2000 + i / 12, 1 + i % 12)), 2026)).count();
        assert_eq!(let_in, 24);
        // posts with a date in front of their name are not a calendar
        assert!((0..100).all(|i| !t.cut(&u(&format!("https://a.example/2024/05/12/post-{i}")), 2026)));
        // filters in ever new mixes
        let let_in = (1..200u32).filter(|i| !t.cut(&u(&format!("https://a.example/shop?{}", (0..8).filter(|b| i >> b & 1 == 1).map(|b| format!("f{b}=1")).collect::<Vec<_>>().join("&"))), 2026)).count();
        assert!(let_in <= 16, "{let_in} mixes let in");
        // the same text again and again
        for i in 0..10 {
            t.read(&u(&format!("https://a.example/n/{i}")), 7);
        }
        assert!(t.cut(&u("https://a.example/n/11"), 2026) && !t.cut(&u("https://a.example/m/11"), 2026));
    }

    #[test]
    fn owners_by_name() {
        assert!(same_owner(&u("https://app.example.com/"), &u("https://files.example.com/x")));
        assert!(!same_owner(&u("https://a.co.uk/"), &u("https://b.co.uk/")) && same_owner(&u("https://x.a.co.uk/"), &u("https://a.co.uk/")));
        assert!(!same_owner(&u("https://example.com/"), &u("https://example.org/")) && !same_owner(&u("http://10.0.0.1/"), &u("http://10.0.0.2/")));
    }
}
