//! Addresses: one form for each page, and what makes a site.

use url::Url;

/// What a visitor's click carries along to be counted. None of it says which page is meant.
const TRACKING: &[&str] = &[
    "gclid", "gclsrc", "dclid", "gbraid", "wbraid", "fbclid", "msclkid", "twclid", "ttclid", "yclid", "igshid", "igsh", "_ga", "_gl", "mkt_tok", "vero_id", "vero_conv", "oly_enc_id",
    "oly_anon_id", "wickedid", "s_cid", "cmpid", "ref_src", "ref_url", "spm", "scm", "trk", "trkinfo", "li_fat_id", "epik", "phpsessid", "jsessionid", "aspsessionid", "sessionid",
];
const TRACKING_STARTS: &[&str] = &["utm_", "mc_", "pk_", "mtm_", "hsa_", "_hs", "at_custom", "itm_"];

/// The address of a page as Crowler keeps it: no fragment, no tracking, no name and password.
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

/// Host and port, without "www.": what makes a site.
pub fn site_of(u: &Url) -> String {
    let host = u.host_str().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    match u.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    }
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
