//! Naget (naget.com) as the user's key opens it: what the account has left, and the context filter, which finds in a text
//! the sentences that answer a question. Searching the web is in `web`, pages for this computer in `offline`, collections
//! that other computers have too in `private`.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use anyhow::{Result, anyhow};
use crowler_core::config::Sift;
use crowler_core::index::{Evidence, Request};
use crowler_core::rank::in_one_line;
use crowler_core::{Chunk, Group};
use parking_lot::Mutex;
use reqwest::{Method, RequestBuilder, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::assistants::after;
use crate::batch::Unfit;
use crate::engine::Engine;
use crate::llm::plain;

pub const STRANGE: &str = "Naget's answer has a form Crowler does not know.";
/// Where the account is in the settings.
pub const PAGE: &str = "in Settings, under Web search";
/// So long one answer is waited for.
pub const ROUND: Duration = Duration::from_secs(30);
/// Seconds between one try and the next, for work that nobody waits for.
const PAUSES: [u64; 5] = [5, 10, 20, 40, 60];
/// Letters that go to the filter at once: more takes it longer than somebody would wait who just typed.
const MOST: usize = 80_000;
/// The longest question it takes, in bytes.
const LONGEST: usize = 2048;

/// Why Naget says no, in words for the user, with what a program can go by.
#[derive(Debug)]
pub struct Refused {
    pub status: u16,
    /// "index_files_missing"
    pub code: String,
    pub details: Value,
    /// The seconds after which it may be asked again.
    pub wait: Option<u64>,
    said: String,
}
impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said)
    }
}
impl std::error::Error for Refused {}
/// Whether it said no with this code.
pub fn is(e: &anyhow::Error, code: &str) -> bool {
    e.downcast_ref::<Refused>().is_some_and(|r| r.code == code)
}

/// The seconds a server wants us to wait.
pub fn wait(a: &Response) -> Option<u64> {
    a.headers().get("retry-after")?.to_str().ok()?.trim().parse().ok()
}

/// What stands in the answer of one that refuses, in our words, with what to do. `of`: what it was asked for.
pub async fn refused(a: Response, key: bool, of: &str) -> Refused {
    let (status, wait) = (a.status().as_u16(), wait(&a));
    let v: Value = a.json().await.unwrap_or_default();
    let (code, soon) = (v["error"]["code"].as_str().unwrap_or_default().to_string(), wait.unwrap_or(60));
    let why: String = v["error"]["message"].as_str().unwrap_or_default().chars().take(300).collect();
    // without a key all in a network share what is free
    let shared = || format!("The free searches of today are used up: everyone in your network shares them. With an account of your own at naget.com there are more: sign in, or enter your key, {PAGE}.");
    let said = match (status, key) {
        (403, true) if code == "early_access_required" => "Naget lets in by invitation for now, and this account has none yet. You can ask for one at naget.com.".into(),
        (401 | 403, true) => format!("Naget does not take your key. Sign in again, or enter another key, {PAGE}."),
        (401 | 403, false) => format!("Naget wants to know whose request this is. Sign in, or enter your key, {PAGE}."),
        (402, true) => format!("Your credits at Naget do not reach for {of}. There are more at naget.com."),
        (402, false) => shared(),
        (429, false) if soon > 600 => shared(),
        (429, _) => format!("Naget was asked too much in a short time. Try it again in {}.", if soon < 90 { format!("{soon} seconds") } else { format!("{} minutes", soon.div_ceil(60)) }),
        (500.., _) => "Naget has a problem of its own just now. Try it again later.".into(),
        _ if why.is_empty() => format!("Naget did not take {of} (error {status})."),
        _ => format!("Naget did not take {of}: {why}"),
    };
    Refused { status, code, details: v["error"]["details"].clone(), wait, said }
}

#[derive(Clone)]
pub struct Naget {
    web: reqwest::Client,
    base: String,
    key: Option<String>,
}
impl Naget {
    /// As the settings say, with the user's key if there is one.
    pub fn of(e: &Engine) -> Result<Naget> {
        let c = e.ix.config();
        Ok(Naget { web: e.web.clone(), base: c.web.base_url.trim_end_matches('/').into(), key: crate::keys::get(&c.web.key)? })
    }
    /// For what only an account can have.
    pub fn signed(e: &Engine) -> Result<Naget> {
        let n = Naget::of(e)?;
        if n.key.is_none() {
            return Err(Unfit(format!("This needs an account at Naget. Sign in, or enter your key, {PAGE}.")).into());
        }
        Ok(n)
    }
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }
    pub fn to(&self, how: Method, path: &str) -> RequestBuilder {
        let r = self.web.request(how, format!("{}{path}", self.base)).timeout(ROUND);
        if let Some(k) = &self.key { r.bearer_auth(k) } else { r }
    }
    /// Asks once. `of`: what for, as in “this search”.
    pub async fn ask(&self, r: RequestBuilder, of: &str) -> Result<Response> {
        let a = r.send().await.map_err(|e| anyhow!("Naget cannot be reached: {}.", plain(&e)))?;
        if a.status().is_success() { Ok(a) } else { Err(refused(a, self.key.is_some(), of).await.into()) }
    }
    /// For work that nobody waits for: asks again a while later when Naget is busy or away, until `stop`. What is asked for
    /// has to be the same however often it is asked.
    pub async fn ask_on(&self, make: impl Fn() -> RequestBuilder, of: &str, stop: impl Fn() -> bool) -> Result<Response> {
        for pause in PAUSES {
            let e = match self.ask(make(), of).await {
                Ok(a) => return Ok(a),
                Err(e) => e,
            };
            let pause = match e.downcast_ref::<Refused>() {
                Some(r) if r.status == 429 || r.status >= 500 => r.wait.unwrap_or(pause).clamp(1, 120),
                Some(_) => return Err(e),
                None => pause,
            };
            for _ in 0..pause * 5 {
                if stop() {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
        self.ask(make(), of).await
    }
    pub async fn json(a: Response) -> Result<Value> {
        a.json().await.map_err(|_| anyhow!(STRANGE))
    }
}

/// Whose key there is and what is left of the credits. Naget is only asked when there is one.
pub async fn account(e: &Engine) -> Result<Value> {
    let (n, name) = (Naget::of(e)?, e.ix.config().naget.account.clone());
    if !n.has_key() {
        return Ok(json!({"key": false}));
    }
    Ok(match n.ask(n.to(Method::GET, "/account"), "this").await {
        Ok(a) => {
            let v = Naget::json(a).await?;
            let much = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0.0);
            // (the free ones of today are among them; those that were given to the account stay)
            json!({"key": true, "name": name, "unlimited": v["unlimited"] == true, "credits": much(&v["available_credits"]), "free": much(&v["free_usage"]["available_credits"]), "granted": much(&v["granted_available_credits"]), "reset_at": v["reset_at"]})
        }
        Err(err) => json!({"key": true, "name": name, "error": crowler_core::said(&err)}),
    })
}

// ---- the context filter

/// Of something that was looked through, the sentences that answer what was asked. None: nothing in it does.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bits {
    pub item: u32,
    pub bits: Vec<Bit>,
}
/// Sentences that stand together, and where: the passage, and what the place of that is called.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bit {
    pub ord: u32,
    pub place: String,
    pub text: String,
}

/// The last answers of the filter, so that going back to a search asks nobody. Only in memory.
#[derive(Default)]
pub struct Sifted(Mutex<VecDeque<(String, Vec<Bits>)>>);
impl Sifted {
    fn get(&self, asked: &str) -> Option<Vec<Bits>> {
        self.0.lock().iter().find(|x| x.0 == asked).map(|x| x.1.clone())
    }
    fn keep(&self, asked: String, found: Vec<Bits>) {
        let mut all = self.0.lock();
        all.retain(|x| x.0 != asked);
        all.push_back((asked, found));
        if all.len() > 30 {
            all.pop_front();
        }
    }
}

/// Something that was found, and what of it is looked through for an answer.
#[derive(Clone)]
pub struct Looked {
    pub item: u32,
    pub group: Group,
    pub title: String,
    pub passages: Vec<Chunk>,
}
impl Looked {
    pub fn of(ev: &Evidence) -> Looked {
        Looked { item: ev.hit.item.id, group: ev.hit.group, title: ev.hit.item.title.clone(), passages: ev.passages.clone() }
    }
}

/// Whether passages of things in this tab may go to the filter.
fn may(c: &Sift, g: Group) -> bool {
    c.of.get(g.id()) != Some(&false)
}

/// Of each of these texts the pieces that answer a question, as they stand there.
async fn pieces(n: &Naget, question: &str, texts: &[String]) -> Result<Vec<Vec<String>>> {
    let mut question = question.trim();
    while question.len() > LONGEST {
        question = question.rsplit_once(char::is_whitespace).map_or("", |x| x.0);
    }
    let body = json!({"text": texts.join("\n\n"), "query": question, "assembly": "lean"});
    let v = Naget::json(n.ask(n.to(Method::POST, "/read").json(&body), "these passages").await?).await?;
    let kept: Vec<&str> = v["sources"].as_array().into_iter().flatten().flat_map(|s| s["passages"].as_array().into_iter().flatten()).filter_map(|p| p["text"].as_str()).collect();
    Ok(placed(texts, &kept))
}

/// A text on one line, however it was written.
fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Finds what was kept in the texts it was kept of. It comes in their order, a sentence or a row of a table on each line.
fn placed(texts: &[String], kept: &[&str]) -> Vec<Vec<String>> {
    let all: Vec<String> = texts.iter().map(|t| flat(t)).collect();
    let mut out = vec![vec![]; texts.len()];
    // the text that the last piece was found in, and where it ended there
    let (mut at, mut from) = (0, 0);
    let row = |l: &str| l.starts_with(['|', '-', '*', '#', '•']) || l.split_once(['.', ')']).is_some_and(|(n, _)| !n.is_empty() && n.len() < 4 && n.bytes().all(|b| b.is_ascii_digit()));
    for piece in kept {
        let (mut said, mut of, mut before) = (String::new(), None, "");
        for line in piece.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let l = flat(line);
            let words = l.contains(char::is_alphanumeric);
            // on from there, or else anywhere: a piece need not come where it is looked for first
            let here = |k: usize, from: usize| all[k].get(from..).and_then(|t| t.find(l.as_str())).map(|i| (k, from + i));
            let found = if words { (at..all.len()).find_map(|k| here(k, if k == at { from } else { 0 })).or_else(|| (0..all.len()).find_map(|k| here(k, 0))) } else { None };
            let next = found == Some((at, from + 1));
            if let Some((k, i)) = found {
                (at, from) = (k, i + l.len());
                of.get_or_insert(k);
            }
            if of.is_none() {
                continue;
            }
            if !said.is_empty() {
                said.push_str(if row(line) || row(before) || !words { "\n" } else if next { " " } else { " … " });
            }
            said.push_str(line);
            before = line;
        }
        if let Some(k) = of {
            out[k].push(said);
        }
    }
    out
}

/// What of these passages answers a question, thing by thing. What is in a tab that the user keeps from the filter is not
/// among them, nor is what there was no room for. Naget is not asked when nothing is left.
pub async fn sift(e: &Engine, question: &str, found: &[Looked]) -> Result<Vec<Bits>> {
    let c = e.ix.config();
    let (mut texts, mut of, mut room): (Vec<String>, Vec<(u32, &Chunk)>, usize) = (vec![], vec![], MOST);
    // nor what Naget keeps for the user without being able to read it
    let closed = crate::private::closed(e, &found.iter().map(|l| l.item).collect::<Vec<_>>())?;
    for l in found.iter().filter(|l| may(&c.naget.filter, l.group) && !closed.contains(&l.item)) {
        let mut before: Option<&Chunk> = None;
        for p in l.passages.iter().filter(|p| !p.text.trim().is_empty()) {
            let own = before.filter(|b| b.ord + 1 == p.ord).map_or(p.text.as_str(), |b| after(&b.text, &p.text));
            // the title says what the first one is about
            let own = if before.is_none() && !own.trim_start().starts_with('#') { format!("# {}\n\n{own}", in_one_line(&l.title)) } else { own.to_string() };
            if own.len() > room {
                break;
            }
            room -= own.len();
            texts.push(own);
            of.push((l.item, p));
            before = Some(p);
        }
    }
    if texts.is_empty() || question.trim().is_empty() {
        return Ok(vec![]);
    }
    let n = Naget::signed(e)?;
    let asked = format!("{question}\n{:016x}", crowler_core::model::hash64(&texts.iter().map(String::as_str).collect::<Vec<_>>()));
    if let Some(known) = e.sifted.get(&asked) {
        return Ok(known);
    }
    let mut out: Vec<Bits> = vec![];
    for ((item, p), pieces) in of.into_iter().zip(pieces(&n, question, &texts).await?) {
        if out.last().is_none_or(|b| b.item != item) {
            out.push(Bits { item, bits: vec![] });
        }
        // (a title is there already)
        let pieces = pieces.into_iter().filter(|t| !(t.starts_with("# ") && !t.contains('\n')));
        out.last_mut().into_iter().for_each(|b| b.bits.extend(pieces.clone().map(|text| Bit { ord: p.ord, place: p.place.clone(), text })));
    }
    e.sifted.keep(asked, out.clone());
    Ok(out)
}

/// Leaves of what was found only what answers: of each passage its sentences, and nothing of what does not answer at all. What
/// was not looked through stays as it is, and so does a picture. When nothing answers, all of it stays: something may still
/// come close.
pub fn narrow(found: &mut Vec<Evidence>, bits: &[Bits]) {
    if bits.iter().all(|b| b.bits.is_empty()) {
        return;
    }
    for ev in found.iter_mut() {
        let Some(b) = bits.iter().find(|b| b.item == ev.hit.item.id) else { continue };
        ev.passages.retain_mut(|p| {
            let said: Vec<&str> = b.bits.iter().filter(|b| b.ord == p.ord).map(|b| b.text.as_str()).collect();
            p.text = said.join("\n");
            !said.is_empty()
        });
    }
    found.retain(|ev| !ev.passages.is_empty() || ev.hit.picture || bits.iter().all(|b| b.item != ev.hit.item.id));
}

/// What of some results may answer a question: the passages that come nearest, with those beside them. Of one that has none
/// of the words, how it begins. Blocks while it looks for them.
pub fn passages(e: &Engine, question: &str, items: &[u32]) -> Result<Vec<Looked>> {
    const BEGINS: u32 = 4;
    let r = Request { text: question.into(), only: items.to_vec(), ..Default::default() };
    let v = e.question_vector(&r, Duration::from_secs(4));
    let near = e.ix.evidence(&r, v.as_ref().map(|v| v.as_slice()), items.len())?;
    let mut all = vec![];
    for id in items {
        let l = near.iter().find(|ev| ev.hit.item.id == *id).map(Looked::of).filter(|l| !l.passages.is_empty());
        let l = match l {
            Some(l) => l,
            None => {
                let Some(i) = e.ix.store.item(*id)? else { continue };
                Looked { item: *id, group: i.kind.group(), title: i.title, passages: e.ix.store.chunks_of(*id, 0, BEGINS)? }
            }
        };
        all.push(l);
    }
    Ok(all)
}

/// Results of a search, by their numbers, and what was typed for it.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wanted {
    pub text: String,
    pub items: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_is_found_where_it_stood() {
        let texts = ["# Crane\n\nIts base needs forty bolts,\nand Marta orders them. It is red. She pays them, too.", "Soup is warm. It is red.", "| Part | Price |\n|---|---|\n| Base | 4 |\n| Bolts | 310 |\n\n- one\n- two"].map(String::from);
        let kept = ["Its base needs forty bolts, and Marta orders them.\nShe pays them, too.", "It is red.", "| Part | Price |\n|---|---|\n| Bolts | 310 |", "- two", "Nobody wrote this."];
        let p = placed(&texts, &kept);
        // (one that stands in two of them is taken for that of the next)
        assert_eq!(p[0], ["Its base needs forty bolts, and Marta orders them. … She pays them, too."]);
        assert_eq!(p[1], ["It is red."]);
        assert_eq!(p[2], ["| Part | Price |\n|---|---|\n| Bolts | 310 |", "- two"]);
        assert_eq!(placed(&texts, &["It is red. She pays them, too."])[0].len(), 1);
        assert_eq!(placed(&texts, &["It is red.\nShe pays them, too."])[0], ["It is red. She pays them, too."]);
        // what comes in another order is found all the same
        assert_eq!(placed(&texts, &["Soup is warm.", "Its base needs forty bolts,"]).iter().map(Vec::len).collect::<Vec<_>>(), [1, 1, 0]);
    }
}
