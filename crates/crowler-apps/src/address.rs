//! Addresses of pages: which are worth keeping, and what they look like without what follows people around.
//!
//! The rule, as docs/readers.md tells it to users. A visited page is left out when it is
//!   - not on the web (a file, a page of the browser itself, a server on this computer),
//!   - a list of search results,
//!   - a step of signing in or out, or has a key, a token or a password in its address,
//!   - a hop to somewhere else (t.co, a link in a newsletter),
//!   - longer than 1000 characters.
//!
//! Bookmarks were kept on purpose: of these, only what is not on the web is left out.

use url::{Host, Url};

const LONGEST: usize = 1000;

#[derive(Debug)]
pub struct Address {
    /// Without tracking, names and passwords.
    pub address: String,
    /// The same for "http" and "https", with "www." or without, and with a "/" at the end or none.
    pub key: String,
    /// "news.example.org", without "www.".
    pub site: String,
    url: Url,
}

/// None for what is not a page on the web.
pub fn clean(address: &str) -> Option<Address> {
    let mut u = Url::parse(address.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let here = match u.host()? {
        Host::Domain(d) => d == "localhost" || d.ends_with(".localhost"),
        Host::Ipv4(a) => a.is_loopback() || a.is_unspecified(),
        Host::Ipv6(a) => a.is_loopback(),
    };
    if here {
        return None;
    }
    let _ = (u.set_username(""), u.set_password(None));
    let shares = u.host_str().is_some_and(|h| ["youtube.com", "youtu.be", "spotify.com"].iter().any(|s| h.ends_with(s)));
    if let Some(q) = u.query() {
        let kept: Vec<&str> = q.split('&').filter(|p| !p.is_empty() && !follows(p.split('=').next().unwrap_or(""), shares)).collect();
        let q = kept.join("&");
        u.set_query((!q.is_empty()).then_some(q.as_str()));
    }
    // "#section" is a place in the page; "#/inbox/7" is another page of an app
    if u.fragment().is_some_and(|f| !f.contains('/') && !f.starts_with('!') || f.contains(":~:")) {
        u.set_fragment(None);
    }
    let site = u.host_str()?.trim_start_matches("www.").to_string();
    let key = format!("{site}{}{}{}{}", u.port().map(|p| format!(":{p}")).unwrap_or_default(), u.path().trim_end_matches('/'), u.query().map(|q| format!("?{q}")).unwrap_or_default(), u.fragment().map(|f| format!("#{f}")).unwrap_or_default());
    Some(Address { address: u.to_string(), key, site, url: u })
}

/// Parts of an address that only say where a visitor came from.
fn follows(name: &str, shares: bool) -> bool {
    const STARTS: [&str; 9] = ["utm_", "mc_", "_hs", "hsa_", "pk_", "mtm_", "matomo_", "vero_", "oly_"];
    const NAMES: [&str; 36] = [
        "gclid", "gclsrc", "gbraid", "wbraid", "dclid", "fbclid", "msclkid", "yclid", "twclid", "ttclid", "li_fat_id", "igshid", "igsh", "mkt_tok", "_ga", "_gl", "s_cid", "cmpid", "ncid", "ref_src", "ref_url", "wt.mc_id", "wickedid", "epik", "rdt_cid", "guccounter", "guce_referrer", "guce_referrer_sig", "sc_campaign", "spm", "scm", "trk",
        "trkinfo", "ved", "sei", "usg",
    ];
    let n = name.to_lowercase();
    STARTS.iter().any(|s| n.starts_with(s)) || NAMES.contains(&n.as_str()) || shares && (n == "si" || n == "feature")
}

/// Whether a visited page is only a way to somewhere else.
pub fn noise(a: &Address) -> bool {
    a.address.len() > LONGEST || hop(a) || results(a) || signing_in(a)
}

fn names(u: &Url) -> Vec<String> {
    u.query_pairs().map(|(k, _)| k.to_lowercase()).collect()
}

fn last_segment(u: &Url) -> String {
    let path = u.path().trim_end_matches('/').to_lowercase();
    let last = path.rsplit('/').next().unwrap_or("");
    last.trim_end_matches(".php").trim_end_matches(".aspx").trim_end_matches(".html").to_string()
}

fn hop(a: &Address) -> bool {
    const HOPS: [&str; 14] = ["t.co", "lnkd.in", "bit.ly", "l.facebook.com", "lm.facebook.com", "l.instagram.com", "out.reddit.com", "href.li", "buff.ly", "ow.ly", "tinyurl.com", "googleadservices.com", "doubleclick.net", "urldefense.com"];
    let google = a.site == "google.com" || a.site.starts_with("google.");
    google && matches!(a.url.path(), "/url" | "/imgres" | "/aclk") || HOPS.iter().any(|h| a.site == *h || a.site.strip_suffix(h).is_some_and(|r| r.ends_with('.')))
}

/// A list of search results: a search page of any site with words to look for.
fn results(a: &Address) -> bool {
    const PAGES: [&str; 14] = ["search", "results", "find", "s", "web", "searchresults", "search-results", "suche", "recherche", "buscar", "busca", "cerca", "zoeken", "advanced_search"];
    const WORDS: [&str; 15] = ["q", "query", "search_query", "k", "keyword", "keywords", "searchterm", "search", "text", "wd", "p", "s", "term", "field-keywords", "as_q"];
    const ENGINES: [&str; 6] = ["duckduckgo.com", "kagi.com", "ecosia.org", "startpage.com", "qwant.com", "search.brave.com"];
    let asked = || names(&a.url).iter().any(|n| WORDS.contains(&n.as_str()));
    PAGES.contains(&last_segment(&a.url).as_str()) && asked() || ENGINES.contains(&a.site.as_str()) && asked() || a.url.path() == "/" && a.url.query().is_some_and(|q| q.starts_with("s=") || q.starts_with("q="))
}

fn signing_in(a: &Address) -> bool {
    const SITES: [&str; 8] = ["accounts.google.com", "login.microsoftonline.com", "login.live.com", "appleid.apple.com", "idmsa.apple.com", "account.live.com", "login.yahoo.com", "id.atlassian.com"];
    const FIRST: [&str; 9] = ["login", "signin", "sso", "auth", "oauth", "idp", "adfs", "accounts", "secure-login"];
    const PAGES: [&str; 27] = [
        "login", "log-in", "log_in", "signin", "sign-in", "sign_in", "signup", "sign-up", "sign_up", "logout", "log-out", "signout", "sign-out", "sign_out", "logoff", "2fa", "mfa", "otp", "two-factor", "forgot-password", "reset-password", "password-reset", "wp-login", "magic-link", "saml2", "authorize", "servicelogin",
    ];
    // what an address must not be kept with, wherever it leads
    const SECRETS: [&str; 27] = [
        "access_token", "id_token", "refresh_token", "auth_token", "token", "samlrequest", "samlresponse", "client_id", "redirect_uri", "oobcode", "ticket", "password", "passwd", "pwd", "secret", "api_key", "apikey", "sessionid", "session_id", "jsessionid", "phpsessid", "otp", "x-amz-signature", "x-goog-signature", "reset_token", "confirmation_token", "jwt",
    ];
    let names = names(&a.url);
    let has = |n: &str| names.iter().any(|m| m == n);
    let last = last_segment(&a.url);
    SITES.contains(&a.site.as_str())
        || a.site.split('.').next().is_some_and(|f| FIRST.contains(&f)) && (a.url.path().len() > 1 || a.url.query().is_some())
        || PAGES.contains(&last.as_str())
        || last == "callback" && a.url.query().is_some()
        || has("code") && has("state")
        || SECRETS.iter().any(|s| has(s))
        || a.url.fragment().is_some_and(|f| f.contains("access_token=") || f.contains("id_token="))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_lose_what_follows_people() {
        let of = |s: &str| clean(s).unwrap().address;
        assert_eq!(of("https://me:pw@www.Example.org/a/?utm_source=x&id=7&fbclid=1#part"), "https://www.example.org/a/?id=7");
        assert_eq!(of("https://mail.example.org/#/inbox/7"), "https://mail.example.org/#/inbox/7");
        assert_eq!(clean("http://www.example.org/a/").unwrap().key, clean("https://example.org/a?utm_medium=y").unwrap().key);
        for none in ["file:///Users/me/a.pdf", "chrome://settings", "about:blank", "javascript:alert(1)", "http://localhost:3000/", "http://127.0.0.1/x", "nonsense"] {
            assert!(clean(none).is_none(), "{none}");
        }
    }

    #[test]
    fn ways_to_somewhere_else_are_noise() {
        let noisy = |s: &str| noise(&clean(s).unwrap());
        for s in [
            "https://www.google.com/search?q=boiler", "https://www.google.de/url?q=x", "https://duckduckgo.com/?q=boiler&ia=web", "https://www.youtube.com/results?search_query=x", "https://github.com/search?q=x&type=code", "https://www.amazon.de/s?k=lamp", "https://t.co/abc",
            "https://example.org/login?next=/a", "https://accounts.google.com/v3/x", "https://app.example.org/cb?code=1&state=2", "https://example.org/r?token=abc", "https://sso.example.org/start", "https://ad.doubleclick.net/x",
        ] {
            assert!(noisy(s), "{s}");
        }
        assert!(noisy(&format!("https://example.org/{}", "a".repeat(1000))));
        for s in ["https://en.wikipedia.org/wiki/Search", "https://example.org/docs/oauth", "https://www.youtube.com/watch?v=1", "https://example.org/", "https://example.org/blog/how-to-login-safely", "https://github.com/a/b/issues?q=is%3Aopen", "https://perplexity.ai/search/abc"] {
            assert!(!noisy(s), "{s}");
        }
    }
}
