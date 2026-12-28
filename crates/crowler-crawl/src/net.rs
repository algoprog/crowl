//! Asking websites for things, politely and safely: one pause kept for each host, robots.txt minded, no private
//! address reached from a public page, nothing larger or slower than allowed.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use crowler_core::{Millis, now};
use parking_lot::Mutex;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{self, HeaderMap, HeaderValue};
use url::{Host, Url};

use crate::robots::Robots;
use crate::{Cookies, Limits, address};

/// Why something was not read. `Display` says it to people.
#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// A public page led to an address of this computer or its network.
    Local,
    NoSuchHost,
    Connect,
    Secure,
    Slow,
    Broken,
    TooLarge(u64),
    Status(u16),
    /// Asked to wait until then.
    Busy(Millis),
    /// robots.txt does not want it read.
    Robots,
    /// robots.txt could not be read, so what it wants is not known.
    RobotsUnknown,
    TooManyHops,
    /// It leads out of what the user named.
    Elsewhere,
    /// The link would change something in an account.
    Acts,
    SignedOut,
    NotAnAddress,
    Tool(String),
}

impl Trouble {
    /// Likely to be over soon.
    pub fn passes(&self) -> bool {
        match self {
            Trouble::NoSuchHost | Trouble::Connect | Trouble::Slow | Trouble::Broken | Trouble::Busy(_) | Trouble::RobotsUnknown => true,
            Trouble::Status(s) => *s >= 500 || *s == 408 || *s == 425,
            _ => false,
        }
    }
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Trouble::Local => write!(f, "It leads to an address inside this computer or its network, which a public website may not open."),
            Trouble::NoSuchHost => write!(f, "This website was not found. Check the address and the internet connection."),
            Trouble::Connect => write!(f, "The website could not be reached."),
            Trouble::Secure => write!(f, "No secure connection could be made: the website's certificate is not valid."),
            Trouble::Slow => write!(f, "The website took too long to answer."),
            Trouble::Broken => write!(f, "The answer broke off before its end."),
            Trouble::TooLarge(most) => write!(f, "It is larger than {} MB.", most >> 20),
            Trouble::Status(401) => write!(f, "It needs signing in."),
            Trouble::Status(403) => write!(f, "The website does not let Crowler read it. It may need signing in."),
            Trouble::Status(404 | 410) => write!(f, "The page is not there (any more)."),
            Trouble::Status(451) => write!(f, "The website may not show it for legal reasons."),
            Trouble::Status(s) if *s >= 500 => write!(f, "The website has a fault of its own at the moment."),
            Trouble::Status(_) => write!(f, "The website refused to show it."),
            Trouble::Busy(_) => write!(f, "The website asked for a pause. Crowler comes back later."),
            Trouble::Robots => write!(f, "The website asks programs not to read it (robots.txt)."),
            Trouble::RobotsUnknown => write!(f, "The website's rules for programs (robots.txt) could not be read, so it was left alone for now."),
            Trouble::TooManyHops => write!(f, "It sends visitors on without end."),
            Trouble::Elsewhere => write!(f, "It leads to a part of the web outside this source."),
            Trouble::Acts => write!(f, "Opening it could change something in your account, so it was not opened."),
            Trouble::SignedOut => write!(f, "You are signed out of this website. Open it in Crowler and sign in again."),
            Trouble::NotAnAddress => write!(f, "This is not a web address."),
            Trouble::Tool(s) => write!(f, "{s}"),
        }
    }
}
impl Error for Trouble {}

/// Whether an address is one of the public internet.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public4(a),
        IpAddr::V6(a) => {
            let s = a.segments();
            // addresses that carry one of the older kind are as public as that
            let inner = if let Some(v4) = a.to_ipv4_mapped() {
                Some(v4)
            } else if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || (s[..6] == [0; 6] && a != Ipv6Addr::LOCALHOST && a != Ipv6Addr::UNSPECIFIED) {
                Some(v4_of(s[6], s[7]))
            } else if s[0] == 0x2002 {
                Some(v4_of(s[1], s[2]))
            } else {
                None
            };
            match inner {
                Some(v4) => public4(v4),
                // of all the rest only 2000::/3 is given out, and parts of it are for examples and tunnels
                None => s[0] & 0xe000 == 0x2000 && !(s[0] == 0x2001 && (s[1] < 0x200 || s[1] == 0xdb8)) && !(s[0] == 0x3fff && s[1] < 0x1000),
            }
        }
    }
}
fn v4_of(a: u16, b: u16) -> Ipv4Addr {
    Ipv4Addr::from(((a as u32) << 16) | b as u32)
}
fn public4(a: Ipv4Addr) -> bool {
    let [x, y, z, _] = a.octets();
    // 198.18.0.0/15 is meant for tests and is no one's network, but some proxies answer every name with one of these
    !(a.is_private()
        || a.is_loopback()
        || a.is_link_local()
        || a.is_documentation()
        || a.is_multicast()
        || x == 0
        || x >= 240
        || (x == 100 && (64..128).contains(&y))
        || (x == 192 && y == 0 && z == 0)
        || (x == 192 && y == 88 && z == 99))
}

/// Hosts that may be local: those the user named themselves.
#[derive(Clone, Default)]
pub struct Known {
    pub local: Arc<Mutex<HashSet<String>>>,
    /// Names that stand for a test server and count as public.
    #[cfg(test)]
    pub pretend: HashMap<String, SocketAddr>,
}

impl Known {
    pub fn allows(&self, host: &str) -> bool {
        self.local.lock().contains(host)
    }

    /// Whether this address may be asked at all, as far as it says itself. Names are checked again once looked up.
    pub fn check(&self, u: &Url) -> Result<(), Trouble> {
        let ip = match u.host() {
            Some(Host::Ipv4(a)) => IpAddr::V4(a),
            Some(Host::Ipv6(a)) => IpAddr::V6(a),
            Some(Host::Domain(_)) => return Ok(()),
            None => return Err(Trouble::NotAnAddress),
        };
        if public(ip) || self.allows(u.host_str().unwrap_or("")) { Ok(()) } else { Err(Trouble::Local) }
    }

    /// Whether a host the user named is in their own network.
    pub async fn is_local(u: &Url) -> Option<bool> {
        match u.host()? {
            Host::Ipv4(a) => Some(!public4(a)),
            Host::Ipv6(a) => Some(!public(IpAddr::V6(a))),
            Host::Domain(d) => {
                let all: Vec<SocketAddr> = tokio::net::lookup_host((d, 0)).await.ok()?.collect();
                (!all.is_empty()).then(|| all.iter().all(|a| !public(a.ip())))
            }
        }
    }
}

#[derive(Debug)]
struct IsLocal;
impl std::fmt::Display for IsLocal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "a local address")
    }
}
impl Error for IsLocal {}

impl Resolve for Known {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        #[cfg(test)]
        if let Some(a) = self.pretend.get(&host).copied() {
            return Box::pin(async move { Ok(Box::new(std::iter::once(a)) as Addrs) });
        }
        let allowed = self.allows(&host);
        Box::pin(async move {
            let all: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let none = all.is_empty();
            let good: Vec<SocketAddr> = all.into_iter().filter(|a| allowed || public(a.ip())).collect();
            if good.is_empty() && !none {
                return Err(Box::new(IsLocal) as Box<dyn Error + Send + Sync>);
            }
            Ok(Box::new(good.into_iter()) as Addrs)
        })
    }
}

/// The longest a website is left alone for because it asked.
const LONGEST: Duration = Duration::from_secs(30 * 86_400);

/// When each host may be asked again. Shared by all sites being read.
#[derive(Default)]
pub struct Pace {
    hosts: Mutex<HashMap<String, Turn>>,
}
struct Turn {
    /// For pages and lists, and for pictures.
    next: [Instant; 2],
    /// Nobody asks before then: the host wished for a pause.
    until: Instant,
    /// Doubled each time the host asks for a pause, and slowly taken back.
    slower: u32,
    good: u32,
    asked: u32,
}

impl Pace {
    fn with<T>(&self, u: &Url, f: impl FnOnce(&mut Turn) -> T) -> T {
        let mut hosts = self.hosts.lock();
        f(hosts.entry(address::site_of(u)).or_insert_with(|| Turn { next: [Instant::now(); 2], until: Instant::now(), slower: 1, good: 0, asked: 0 }))
    }

    /// Waits for this host's next turn and takes it. Pictures have turns of their own. Where the host wants to be left
    /// alone for longer than `patience`, or such a pause between two pages, it says for how long instead of waiting.
    pub async fn turn(&self, u: &Url, pause: Duration, picture: bool, patience: Duration) -> Result<(), Duration> {
        enum Turned {
            Now,
            At(Instant),
            Look(Instant),
            Away(Duration),
        }
        let long = pause > patience;
        loop {
            let turned = self.with(u, |t| {
                let now = Instant::now();
                let away = t.until.saturating_duration_since(now);
                if away > patience {
                    return Turned::Away(away);
                }
                let at = t.next[picture as usize].max(t.until).max(now);
                if long {
                    if at > now {
                        return Turned::Look(at);
                    }
                    t.until = now + pause;
                    return Turned::Now;
                }
                let pause = if t.slower > 1 { (pause.max(Duration::from_millis(250)) * t.slower).min(pause.max(Duration::from_secs(60))) } else { pause };
                t.next[picture as usize] = at + pause;
                Turned::At(at)
            });
            match turned {
                Turned::Now => return Ok(()),
                Turned::Away(d) => return Err(d),
                Turned::Look(at) => tokio::time::sleep_until(at.into()).await,
                Turned::At(at) => {
                    tokio::time::sleep_until(at.into()).await;
                    // while we slept the host may have asked for a pause
                    if self.with(u, |t| t.until <= Instant::now()) {
                        return Ok(());
                    }
                }
            }
        }
    }

    fn fine(&self, u: &Url) {
        self.with(u, |t| {
            t.asked = 0;
            t.good += 1;
            if t.good >= 30 && t.slower > 1 {
                (t.slower, t.good) = (t.slower / 2, 0);
            }
        });
    }

    /// The host asked for a pause. Says how long it will be.
    fn asked(&self, u: &Url, wait: Option<Duration>, first: Duration) -> Duration {
        self.with(u, |t| {
            t.asked += 1;
            t.good = 0;
            // pages that were on their way together count once
            if t.asked == 1 || t.until <= Instant::now() {
                t.slower = (t.slower * 2).min(32);
            }
            let wait = wait.unwrap_or(first * 2u32.pow((t.asked - 1).min(8))).min(LONGEST);
            t.until = t.until.max(Instant::now() + wait);
            wait
        })
    }
}

/// robots.txt of each host, kept for half a day.
#[derive(Default)]
pub struct RobotsKept {
    kept: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<(Instant, Option<Arc<Robots>>)>>>>>,
}

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub status: u16,
    /// Where it was found in the end.
    pub address: Option<Url>,
    pub etag: String,
    pub last_modified: String,
    /// "text/html", in small letters.
    pub mime: String,
    pub charset: Option<String>,
    pub body: Vec<u8>,
    /// From the X-Robots-Tag header.
    pub noindex: bool,
    pub nofollow: bool,
}

/// What to ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Page,
    Picture,
    /// robots.txt, a sitemap, a feed.
    List,
}

#[derive(Clone, Debug, Default)]
pub struct Since {
    pub etag: String,
    pub last_modified: String,
}

/// Asks for one site, in its manner.
pub struct Net {
    pub client: reqwest::Client,
    pub known: Known,
    pub pace: Arc<Pace>,
    pub robots: Arc<RobotsKept>,
    pub limits: Limits,
    pub agent: String,
    pub pause: Duration,
    /// Mind robots.txt.
    pub mind: bool,
    /// The profile that is signed in, where it is, and who knows its cookies.
    pub signed: Option<Signed>,
}

pub struct Signed {
    pub cookies: Arc<dyn Cookies>,
    pub profile: String,
    pub home: Url,
}

impl Net {
    pub fn client(known: &Known, limits: &Limits, agent: &str) -> Result<reqwest::Client> {
        Ok(reqwest::Client::builder()
            .user_agent(agent)
            .dns_resolver(Arc::new(known.clone()))
            .redirect(reqwest::redirect::Policy::none())
            // a proxy would look names up itself, past the check for local addresses
            .no_proxy()
            .referer(false)
            .connect_timeout(limits.connect)
            .read_timeout(limits.quiet)
            .pool_idle_timeout(Duration::from_secs(30))
            .build()?)
    }

    /// Asks for an address and goes where it leads. `may` is asked about each step after the first.
    pub async fn get(&self, u: &Url, want: Want, since: &Since, may: &(dyn Fn(&Url) -> Result<(), Trouble> + Send + Sync)) -> Result<Answer, Trouble> {
        let mut at = u.clone();
        let mut busy = 0;
        let mut again = 0;
        let mut hops = 0;
        loop {
            self.known.check(&at)?;
            if self.signed.is_some() && at != *u && address::changes_something(&at, "") {
                // the way to a sign-in page often passes one that ends the old session
                return Err(if address::signs_in(&at) { Trouble::SignedOut } else { Trouble::Acts });
            }
            let mut pause = self.pause;
            if self.mind && !(want == Want::List && at.path() == "/robots.txt") {
                let r = Box::pin(self.robots_of(&at)).await.ok_or(Trouble::RobotsUnknown)?;
                if !r.allows(&at) {
                    return Err(Trouble::Robots);
                }
                pause = pause.max(r.delay.unwrap_or_default());
            }
            // pictures belong to a page already asked for: they follow quicker, as in a browser, yet not all at once
            let picture = want == Want::Picture;
            let pause = match want {
                Want::Picture => (pause / 5).min(Duration::from_secs(1)),
                // lists must not use up the one turn a day of a site that wants a pause as long as that
                Want::List if pause > self.limits.patience => self.pause.max(Duration::from_secs(1)).min(self.limits.patience),
                _ => pause,
            };
            if let Err(wait) = self.pace.turn(&at, pause, picture, self.limits.patience).await {
                return Err(Trouble::Busy(now() + wait.as_millis() as Millis));
            }
            let got = tokio::time::timeout(self.limits.whole, self.ask(&at, want, if at == *u { Some(since) } else { None })).await.unwrap_or(Err(Trouble::Slow));
            match got {
                Ok(Got::Answer(a)) => {
                    self.pace.fine(&at);
                    if a.status >= 500 && again < 1 {
                        again += 1;
                        tokio::time::sleep(self.limits.again).await;
                        continue;
                    }
                    return Ok(Answer { address: Some(at), ..a });
                }
                Ok(Got::Moved(to)) => {
                    self.pace.fine(&at);
                    hops += 1;
                    if hops > 10 {
                        return Err(Trouble::TooManyHops);
                    }
                    let to = at.join(&to).map_err(|_| Trouble::NotAnAddress)?;
                    let to = if want == Want::Page { address::tidy(&to) } else { to };
                    if !matches!(to.scheme(), "http" | "https") {
                        return Err(Trouble::NotAnAddress);
                    }
                    may(&to)?;
                    at = to;
                }
                Ok(Got::Busy(wait)) => {
                    busy += 1;
                    let wait = self.pace.asked(&at, wait, self.limits.pause);
                    if wait > self.limits.patience || busy > 3 {
                        return Err(Trouble::Busy(now() + wait.max(Duration::from_secs(60)).as_millis() as Millis));
                    }
                }
                Err(t) if t.passes() && again < 1 => {
                    again += 1;
                    tokio::time::sleep(self.limits.again).await;
                }
                Err(t) => return Err(t),
            }
        }
    }

    async fn ask(&self, u: &Url, want: Want, since: Option<&Since>) -> Result<Got, Trouble> {
        let mut h = HeaderMap::new();
        h.insert(
            header::ACCEPT,
            HeaderValue::from_static(match want {
                Want::Page => "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.5",
                // no AVIF: it is not read here, and servers choose by this line
                Want::Picture => "image/webp,image/jpeg,image/png,image/gif;q=0.8,image/*;q=0.5",
                Want::List => "application/xml,text/xml,application/rss+xml,application/atom+xml,text/plain,*/*;q=0.5",
            }),
        );
        if let Some(s) = since {
            for (k, v) in [(header::IF_NONE_MATCH, &s.etag), (header::IF_MODIFIED_SINCE, &s.last_modified)] {
                if !v.is_empty()
                    && let Ok(v) = HeaderValue::from_str(v)
                {
                    h.insert(k, v);
                }
            }
        }
        if let Some(s) = &self.signed
            && address::same_owner(&s.home, u)
        {
            let all = s.cookies.for_address(&s.profile, u).map_err(|e| Trouble::Tool(e.to_string()))?;
            let line = all.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
            if !line.is_empty()
                && let Ok(mut v) = HeaderValue::from_str(&line)
            {
                v.set_sensitive(true);
                h.insert(header::COOKIE, v);
            }
        }
        let mut r = self.client.get(u.clone()).headers(h).send().await.map_err(|e| why(&e))?;
        let status = r.status().as_u16();
        let text = |k: header::HeaderName| r.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let to = r.headers().get(header::LOCATION).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned()).ok_or(Trouble::Broken)?;
            return Ok(Got::Moved(to));
        }
        if status == 429 || (status == 503 && (r.headers().contains_key(header::RETRY_AFTER) || want == Want::Page)) {
            let after = text(header::RETRY_AFTER);
            let wait = after.trim().parse::<u64>().ok().map(Duration::from_secs).or_else(|| crowler_page::read_date(&after).map(|t| Duration::from_millis((t - now()).max(0) as u64)));
            return Ok(Got::Busy(wait));
        }
        let kind = text(header::CONTENT_TYPE).to_lowercase();
        let mime = kind.split(';').next().unwrap_or("").trim().to_string();
        let charset = kind.split(';').find_map(|p| p.trim().strip_prefix("charset=").map(|c| c.trim_matches(['"', '\'']).to_string()));
        let tag = r.headers().get_all("x-robots-tag").iter().filter_map(|v| v.to_str().ok()).collect::<Vec<_>>().join(",").to_lowercase();
        // "otherbot: noindex" is meant for others
        let says = |w: &str| tag.split(',').map(str::trim).any(|t| t == w || t == "none" || t.strip_prefix("crowler:").is_some_and(|t| t.trim() == w));
        let mut a = Answer { status, address: None, etag: text(header::ETAG), last_modified: text(header::LAST_MODIFIED), mime, charset, body: vec![], noindex: says("noindex"), nofollow: says("nofollow") };
        if status != 200 {
            return Ok(Got::Answer(a));
        }
        let most = match want {
            Want::Picture => self.limits.picture_bytes,
            Want::List => self.limits.list_bytes,
            Want::Page if matches!(a.mime.as_str(), "" | "text/html" | "application/xhtml+xml" | "text/plain" | "text/markdown") || a.mime.contains("xml") => self.limits.page_bytes,
            Want::Page => self.limits.document_bytes,
        };
        if want == Want::Page && !readable(&a.mime) {
            return Ok(Got::Answer(a));
        }
        if r.content_length().is_some_and(|n| n > most) {
            return Err(Trouble::TooLarge(most));
        }
        while let Some(c) = r.chunk().await.map_err(|e| why(&e))? {
            if (a.body.len() + c.len()) as u64 > most {
                return Err(Trouble::TooLarge(most));
            }
            a.body.extend_from_slice(&c);
        }
        Ok(Got::Answer(a))
    }

    /// The rules of a host; none when they cannot be known now.
    pub async fn robots_of(&self, u: &Url) -> Option<Arc<Robots>> {
        let key = format!("{}://{}:{}", u.scheme(), u.host_str().unwrap_or(""), u.port_or_known_default().unwrap_or(0));
        let slot = self.robots.kept.lock().entry(key).or_default().clone();
        let mut slot = slot.lock().await;
        if let Some((at, r)) = &*slot
            && at.elapsed() < if r.is_some() { Duration::from_secs(12 * 3600) } else { Duration::from_secs(300) }
        {
            return r.clone();
        }
        let mut file = u.clone();
        file.set_path("/robots.txt");
        file.set_query(None);
        // where robots.txt leads is only followed to other robots.txt, whose own rules are not asked again
        let got = self.get(&file, Want::List, &Since::default(), &|to: &Url| if to.path() == "/robots.txt" { Ok(()) } else { Err(Trouble::Status(404)) }).await;
        let agent = self.agent.split(['/', ' ']).next().unwrap_or("crowler").to_string();
        let r = match got {
            Ok(a) if a.status == 200 => Some(Arc::new(Robots::parse(&crate::text::decode(&a.body, a.charset.as_deref()), &agent))),
            // no such file: all may be read. A fault: nobody knows, so nothing is
            Ok(a) if a.status < 500 => Some(Arc::new(Robots::default())),
            Err(Trouble::Status(404) | Trouble::TooManyHops | Trouble::TooLarge(_)) => Some(Arc::new(Robots::default())),
            // let the page itself say what is wrong
            Err(Trouble::Local | Trouble::NoSuchHost | Trouble::Connect | Trouble::Secure) => return Some(Arc::new(Robots::default())),
            _ => None,
        };
        *slot = Some((Instant::now(), r.clone()));
        r
    }
}

enum Got {
    Answer(Answer),
    Moved(String),
    Busy(Option<Duration>),
}

pub fn readable(mime: &str) -> bool {
    matches!(mime, "" | "text/html" | "application/xhtml+xml" | "text/plain" | "text/markdown" | "text/x-markdown") || mime.contains("xml") && !mime.contains("svg") && !mime.contains("openxml") || document(mime)
}

/// A file for the document reader.
pub fn document(mime: &str) -> bool {
    matches!(mime, "application/pdf" | "application/x-pdf" | "application/msword" | "application/rtf" | "text/rtf" | "application/epub+zip" | "application/vnd.ms-excel" | "application/vnd.ms-powerpoint")
        || mime.starts_with("application/vnd.openxmlformats-officedocument")
        || mime.starts_with("application/vnd.oasis.opendocument")
}

fn why(e: &reqwest::Error) -> Trouble {
    let mut at: Option<&dyn Error> = Some(e);
    let mut words = String::new();
    while let Some(x) = at {
        if x.is::<IsLocal>() {
            return Trouble::Local;
        }
        words.push_str(&x.to_string().to_lowercase());
        words.push(' ');
        at = x.source();
    }
    if e.is_timeout() {
        Trouble::Slow
    } else if words.contains("certificate") || words.contains("tls") || words.contains("handshake") {
        Trouble::Secure
    } else if words.contains("dns") || words.contains("lookup") {
        Trouble::NoSuchHost
    } else if e.is_connect() {
        Trouble::Connect
    } else {
        Trouble::Broken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_public() {
        for a in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.100.100.200", "0.0.0.0", "255.255.255.255", "::1", "::", "fe80::1", "fc00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1", "2002:7f00:1::", "::7f00:1", "2001:db8::1", "224.0.0.1"] {
            assert!(!public(a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "93.184.216.34", "172.32.0.1", "100.63.0.1", "198.18.3.4", "2606:4700::1111", "2a00:1450::1", "::ffff:1.1.1.1", "64:ff9b::101:101"] {
            assert!(public(a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn numbers_that_hide_an_address() {
        let k = Known::default();
        for a in ["http://127.0.0.1/", "http://2130706433/", "http://0x7f.1/", "http://[::1]/", "http://0177.0.0.1/", "http://[::ffff:10.0.0.1]/"] {
            assert_eq!(k.check(&Url::parse(a).unwrap()), Err(Trouble::Local), "{a}");
        }
        k.local.lock().insert("127.0.0.1".into());
        assert!(k.check(&Url::parse("http://127.0.0.1:8080/").unwrap()).is_ok() && k.check(&Url::parse("http://10.0.0.1/").unwrap()).is_err());
    }
}
