//! Web pages about subjects of the user's choice, kept on this computer and found here: without asking anybody, and without
//! the internet. Naget hears of a subject when its pages are fetched, and of nothing that is looked for in them.
//!
//! https://naget.com/developer/docs/local-indexes

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use crowler_core::config::{Config, Topic};
use crowler_core::index::{Evidence, Request};
use crowler_core::model::hash64;
use crowler_core::query::Filter;
use crowler_core::rank::in_one_line;
use crowler_core::source::{Done, Sink};
use crowler_core::{Chunk, Found, Kind, Millis, Part, collections, now};
use futures_util::future::join_all;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::assistants::after;
use crate::batch::Unfit;
use crate::engine::Engine;
use crate::intake::Intake;
use crate::naget::{self, Naget, Refused};
use crate::web::{self, Page, Wanted};

/// What the sources of these pages begin with: "topic:tides".
pub const TOPIC: &str = "topic";
/// The most pages of a subject, the most searches for them, and the most letters of one.
const PAGES: usize = 1000;
const SEARCHES: usize = 50;
const LETTERS: usize = 256;
/// Packs that are fetched at the same time. There are up to 100 pages in each.
const TOGETHER: usize = 4;
/// So long one of them is waited for.
const PATIENCE: Duration = Duration::from_secs(120);
/// What Naget says when a pack costs more than it did.
const DEARER: &str = "credit_cap_too_low";
/// Prices come in millionths of a credit.
const CREDIT: f64 = 1_000_000.0;

pub fn source(topic: &str) -> String {
    format!("{TOPIC}:{topic}")
}
/// Whether there are subjects to look in.
pub fn any(c: &Config) -> bool {
    c.naget.topics.iter().any(|t| t.on)
}
/// Where it is kept how much the user has agreed to pay for the pages of a subject. It counts once.
fn agreed(topic: &str) -> String {
    format!("agreed:{topic}")
}

/// Pages, as Naget offers them.
#[derive(Clone, Deserialize, Serialize)]
struct Pack {
    name: String,
    #[serde(rename = "document_count")]
    pages: u64,
    #[serde(rename = "price_micros")]
    price: u64,
}

/// What pages are wanted: about what, in the words of one or more searches, and at most how many.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wished {
    pub about: Vec<String>,
    pub pages: usize,
}
impl Wished {
    fn searches(&self) -> Result<Vec<String>> {
        let all: Vec<String> = self.about.iter().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LETTERS).collect::<String>()).filter(|a| !a.is_empty()).take(SEARCHES).collect();
        if all.is_empty() { Err(Unfit("Say what the pages are to be about.".into()).into()) } else { Ok(all) }
    }
}

/// The packs that hold these pages. An offer lasts for a day.
async fn packs(n: &Naget, w: &Wished) -> Result<Vec<Pack>> {
    let mut body = json!({"queries": w.searches()?, "max_documents": w.pages.clamp(1, PAGES)});
    let mut all: Vec<Pack> = vec![];
    // (more of them than there can be pages would never end)
    while all.len() <= PAGES {
        let v = Naget::json(n.ask(n.to(Method::POST, "/web-index/packs/plan").json(&body), "these pages").await?).await?;
        all.append(&mut serde_json::from_value(v["data"].clone()).map_err(|_| anyhow!(naget::STRANGE))?);
        match v["next_cursor"].as_str() {
            Some(next) => body["cursor"] = json!(next),
            None => break,
        }
    }
    Ok(all)
}
fn price(all: &[Pack]) -> u64 {
    all.iter().map(|p| p.price).sum()
}
fn pages(all: &[Pack]) -> u64 {
    all.iter().map(|p| p.pages).sum()
}

/// How many pages there are, and what they cost. To ask costs nothing.
pub async fn offer(e: &Engine, w: &Wished) -> Result<Value> {
    let all = packs(&Naget::signed(e)?, w).await?;
    Ok(json!({"pages": pages(&all), "credits": price(&all) as f64 / CREDIT}))
}

/// A subject, and how many credits its pages may cost.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct New {
    pub name: String,
    pub about: Vec<String>,
    pub pages: usize,
    pub credits: f64,
}

/// Keeps a subject, and has its pages fetched. Gives its id.
pub fn add(e: &Arc<Engine>, new: New) -> Result<String> {
    Naget::signed(e)?;
    let w = Wished { about: new.about, pages: new.pages };
    let (about, name) = (w.searches()?, in_one_line(&new.name));
    let name = if name.is_empty() { about[0].clone() } else { name };
    e.change(|c| {
        let id = collections::id_among(&name, "subject", |id| c.naget.topics.iter().any(|t| t.id == id));
        // (it is known before anything looks for it)
        agree(e, &id, new.credits)?;
        c.naget.topics.push(Topic { id: id.clone(), name, about, pages: w.pages.clamp(1, PAGES), on: true });
        Ok(id)
    })
}
/// Fetches the pages of a subject anew, or goes on with that. `credits`: what they may cost. None: only what was agreed to
/// before is fetched.
pub fn fetch(e: &Engine, id: &str, credits: Option<f64>) -> Result<bool> {
    if !e.ix.config().naget.topics.iter().any(|t| t.id == id) {
        return Ok(false);
    }
    if let Some(c) = credits {
        Naget::signed(e)?;
        agree(e, id, c)?;
    }
    Ok(e.board.now(&source(id)))
}
fn agree(e: &Engine, id: &str, credits: f64) -> Result<()> {
    if !credits.is_finite() || credits < 0.0 {
        return Err(Unfit("Say in `credits` how much the pages may cost.".into()).into());
    }
    e.ix.store.set(&agreed(id), &((credits * CREDIT).ceil() as u64).to_string())
}
/// Takes a subject out, with its pages.
pub fn remove(e: &Arc<Engine>, id: &str) -> Result<bool> {
    let had = e.change(|c| {
        let had = c.naget.topics.len();
        c.naget.topics.retain(|t| t.id != id);
        Ok(had > c.naget.topics.len())
    })?;
    if had {
        e.ix.store.set(&agreed(id), "")?;
        e.take_out(&source(id))?;
    }
    Ok(had)
}

/// Goes on with downloads that waited for an account.
pub fn go_on(e: &Engine) {
    e.ix.config().naget.topics.iter().filter(|t| t.on && unfinished(e, &t.id)).for_each(|t| _ = e.board.now(&source(&t.id)));
}

/// What is still to be fetched of a subject. It is kept, so that an interrupted download goes on where it was.
#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Left {
    /// The names of the purchases come from this: so nothing is paid for twice.
    id: String,
    packs: Vec<Pack>,
    done: u64,
    all: u64,
    /// The pages that came with it so far.
    came: Vec<String>,
}

/// Whether a download was interrupted, or is still to begin.
pub fn unfinished(e: &Engine, id: &str) -> bool {
    let left = || Some(serde_json::from_str::<Left>(&e.ix.store.cursor(e.ix.store.source_of(&source(id)).ok()??).ok()?).is_ok_and(|l| !l.packs.is_empty()));
    e.ix.store.get(&agreed(id)).ok().flatten().is_some_and(|a| !a.is_empty()) || left() == Some(true)
}

/// Fetches what the user has agreed to, and otherwise nothing: pages cost something. `again` is set when there is more to do.
pub fn read(e: &Engine, t: &Topic, out: &mut Intake, again: &mut Option<Millis>) -> Result<Done> {
    let r = fetched(e, t, out);
    *again = match &r {
        // it was interrupted, by the end of Crowler or by a pause
        Ok(false) => Some(now() + 60_000),
        Ok(true) => Some(Millis::MAX),
        // what only the user can put right is not tried again and again
        Err(err) => err.is::<Unfit>().then_some(Millis::MAX).or_else(|| err.downcast_ref::<Refused>().filter(|r| r.status < 500 && r.status != 429).map(|_| Millis::MAX)),
    };
    r.map(|_| Done::Part)
}
/// False: there is more.
fn fetched(e: &Engine, t: &Topic, out: &mut Intake) -> Result<bool> {
    let mut left: Left = serde_json::from_str(&out.cursor()).unwrap_or_default();
    if let Some(most) = e.ix.store.get(&agreed(&t.id))?.filter(|a| !a.is_empty()) {
        let offered = e.on.block_on(packs(&Naget::signed(e)?, &Wished { about: t.about.clone(), pages: t.pages }))?;
        let (costs, most) = (price(&offered), most.parse::<u64>().unwrap_or(0));
        if offered.is_empty() || costs > most {
            e.ix.store.set(&agreed(&t.id), "")?;
            return Err(Unfit(if offered.is_empty() { "Naget has no pages about this. Say it in other words.".into() } else { format!("These pages now cost {} credits, which is more than you agreed to. Start it again if you want them.", costs as f64 / CREDIT) }).into());
        }
        left = Left { id: crate::secret()?, all: pages(&offered), packs: offered, ..Default::default() };
        out.set_cursor(&serde_json::to_string(&left)?);
        e.ix.store.set(&agreed(&t.id), "")?;
    }
    if left.packs.is_empty() {
        return Ok(true);
    }
    let n = Naget::signed(e)?;
    out.progress(left.done, left.all);
    while !left.packs.is_empty() {
        if out.stop() {
            return Ok(false);
        }
        let these = left.packs[..left.packs.len().min(TOGETHER)].to_vec();
        let got = {
            let stop = || out.stop();
            e.on.block_on(join_all(these.iter().map(|p| pack(&n, &left.id, p, &stop))))
        };
        let mut wrong = None;
        for (p, got) in these.iter().zip(got) {
            match got {
                Ok(pages) => {
                    for f in pages {
                        left.came.push(f.ext.clone());
                        out.put(f)?;
                    }
                    left.done += p.pages;
                }
                // it was paid for before an interruption, and that is too long ago to have it once more
                Err(err) if err.downcast_ref::<Refused>().is_some_and(|r| r.status == 409 && r.code != DEARER) => {
                    left.all -= p.pages.min(left.all);
                    out.warn(format!("{} pages got lost when the download was interrupted.", p.pages));
                }
                Err(err) => {
                    wrong.get_or_insert(err);
                    continue;
                }
            }
            left.packs.retain(|x| x.name != p.name);
        }
        // what came is safe before it counts as done
        out.set_cursor(&serde_json::to_string(&left)?);
        out.progress(left.done, left.all);
        if let Some(err) = wrong {
            let no = err.downcast_ref::<Refused>();
            if no.is_some_and(|r| r.status == 402) {
                bail!(Unfit(format!("These pages take {} credits that were added to your account: the free ones of each day do not count for them. You can add some at naget.com, and then go on here.", price(&left.packs) as f64 / CREDIT)));
            }
            // the offer has run out: it lasted for a day
            if no.is_some_and(|r| r.status == 404 || r.code == DEARER) {
                out.set_cursor("");
                bail!(Unfit("The offer of these pages has run out before all of them were here. Start the download again.".into()));
            }
            return Err(err);
        }
    }
    if left.came.is_empty() {
        out.set_cursor("");
        bail!(Unfit("No page came. Start the download again.".into()));
    }
    // the pages of the time before that are not among these
    let came: HashSet<&str> = left.came.iter().map(String::as_str).collect();
    e.ix.store.read_times(out.src)?.keys().filter(|x| !came.contains(x.as_str())).for_each(|x| out.gone(x));
    out.set_cursor("");
    Ok(true)
}

/// Fetches a pack. Asked for again under the same name within a quarter of an hour, it is not paid for again.
async fn pack(n: &Naget, download: &str, p: &Pack, stop: &impl Fn() -> bool) -> Result<Vec<Found>> {
    let (name, body) = (named(download, &p.name), json!({"max_price_micros": p.price}));
    // (what it is called came from Naget itself)
    let path = format!("/web-index/packs/{}/download", p.name.replace(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c), ""));
    let ask = || n.to(Method::POST, &path).timeout(PATIENCE).header("Idempotency-Key", &name).json(&body);
    let v = Naget::json(n.ask_on(ask, "these pages", stop).await?).await?;
    Ok(v["documents"].as_array().into_iter().flatten().filter_map(page).collect())
}
/// The name of a purchase, the same each time it is tried: a UUID, as Naget wants it.
fn named(download: &str, pack: &str) -> String {
    let mut b: [u8; 16] = Sha256::digest(format!("{download} {pack}"))[..16].try_into().unwrap_or_default();
    (b[6], b[8]) = (b[6] & 0x0f | 0x40, b[8] & 0x3f | 0x80);
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")
}

/// A page as Naget hands it over: its text begins with its title and its day, and each paragraph is a line.
fn page(d: &Value) -> Option<Found> {
    let said = |k: &str| d["metadata"][k].as_str().map(str::trim).filter(|s| !s.is_empty());
    let url = Url::parse(said("url")?).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let place = web::site_of(&url);
    let title = said("title").map_or(place.clone(), in_one_line);
    let day = said("date").and_then(|d| d.get(..10)).and_then(|d| d.parse::<Date>().ok());
    let mut lines = d["text"].as_str()?.lines().map(str::trim).filter(|l| !l.is_empty()).peekable();
    lines.next_if(|l| l.split_whitespace().eq(title.split_whitespace()));
    lines.next_if(|l| l.parse::<Date>().is_ok());
    let text = lines.collect::<Vec<_>>().join("\n\n");
    if text.is_empty() {
        return None;
    }
    // at noon, so that it is this day wherever one lives
    let created = day.and_then(|d| d.at(12, 0, 0, 0).to_zoned(TimeZone::UTC).ok()).map(|z| z.timestamp().as_millisecond());
    let version = format!("{:x}", hash64(&[&title, &text]));
    Some(Found { ext: d["id"].as_str().unwrap_or(url.as_str()).into(), kind: Some(Kind::Page), title, open: url.into(), place, created, version, size: text.len() as u64, parts: vec![Part::text(text)], ..Default::default() })
}

/// The pages kept here that fit, the best first. Blocks.
pub fn here(e: &Engine, w: &Wanted, most: usize) -> Result<Vec<Page>> {
    if !any(&e.ix.config()) || w.text.trim().is_empty() {
        return Ok(vec![]);
    }
    let r = Request { text: w.text.clone(), filter: Filter { sources: vec![TOPIC.into()], after: w.after, before: w.before, ..Default::default() }, ..Default::default() };
    let v = e.question_vector(&r, Duration::from_secs(4));
    Ok(e.ix.evidence(&r, v.as_ref().map(|v| v.as_slice()), most)?.iter().map(shown).collect())
}
/// As a page that was found on the web, with what of it fits.
fn shown(ev: &Evidence) -> Page {
    let (i, mut text, mut before) = (&ev.hit.item, String::new(), None::<&Chunk>);
    for p in &ev.passages {
        match before.filter(|b| b.ord + 1 == p.ord) {
            Some(b) => text.push_str(&format!("\n\n{}", after(&b.text, &p.text).trim_start())),
            None => text.push_str(&format!("{}{}", if before.is_some() { "\n\n…\n\n" } else { "" }, p.text)),
        }
        before = Some(p);
    }
    let date = i.created.and_then(|t| Timestamp::from_millisecond(t).ok()).map(|t| t.to_zoned(TimeZone::UTC).date().to_string());
    Page { title: i.title.clone(), url: i.open.clone(), shown: None, site: i.place.clone(), text: web::clean(&text, web::MOST), date, item: Some(i.id) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_taken_without_its_title_and_day_above_it() {
        let d = |id: &str, text: &str, more: Value| json!({"id": id, "text": text, "metadata": more});
        let f = page(&d("https://www.tides.example/how", "How  tides work\n\n2026-03-14\n\nThe moon pulls.\nThe sea follows.\n", json!({"title": "How tides work", "url": "https://www.tides.example/how", "date": "2026-03-14", "category": "tier1/article"}))).unwrap();
        assert_eq!((f.title.as_str(), f.place.as_str(), f.open.as_str()), ("How tides work", "tides.example", "https://www.tides.example/how"));
        assert!(matches!(&f.parts[..], [Part::Text { text, .. }] if text == "The moon pulls.\n\nThe sea follows."), "{:?}", f.parts);
        assert_eq!(f.created, Some(1_773_489_600_000));
        // without a title it has that of its site; what is no page of the web, or has no text, is none
        assert_eq!(page(&d("a", "Only this", json!({"url": "http://a.example/"}))).unwrap().title, "a.example");
        assert!(page(&d("a", "Only this", json!({"url": "file:///etc/hosts"}))).is_none() && page(&d("a", " \n", json!({"url": "http://a.example/"}))).is_none() && page(&json!({"id": "a"})).is_none());
    }

    #[test]
    fn a_purchase_has_the_same_name_each_time() {
        let name = named("one", "web-1");
        assert_eq!(name, named("one", "web-1"));
        assert!(name != named("two", "web-1") && name != named("one", "web-2"));
        assert!(name.len() == 36 && name.as_bytes()[14] == b'4' && "89ab".contains(name.as_bytes()[19] as char), "{name}");
    }

    #[test]
    fn what_is_wished_for_is_told_in_a_few_words() {
        let of = |about: &[&str]| Wished { about: about.iter().map(|s| s.to_string()).collect(), pages: 5 }.searches();
        assert_eq!(of(&["  how tides\n work ", "", &"a".repeat(400)]).unwrap(), ["how tides work".to_string(), "a".repeat(256)]);
        assert!(of(&[" "]).unwrap_err().is::<Unfit>());
    }
}
