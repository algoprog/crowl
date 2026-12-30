//! The command line: asks the running engine and prints what it says.

use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use crowler_core::automatic::is_automatic;
use crowler_core::collections::{is_folder, shown};
use crowler_core::rank::plain;
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::connect::{self, Command, Homes, State};
use crate::take;

const HELP: &str = "Crowler finds what is on this computer and in your accounts.

  crowler search WORDS...     find things (add --json, --limit N, --kind mail,document, --source slack, and to look only
                              in some: --collection work, --collection ~/Code/ferry, --collection . for this folder)
  crowler similar FILE        things like a file, wherever it lies, or like a result by its number (the same can be added)
  crowler grep PATTERN        lines in files, as ripgrep finds them, but sooner (`crowler grep --help`)
  crowler ask QUESTION...     answer a question from your own things (add --web to look on the web as well)
  crowler web WORDS...        find pages on the web with Naget (add --json, --limit N). What you look for goes there, so
                              it is off until you allow it: crowler set web.on true. To ask Google, Brave or DuckDuckGo
                              instead: crowler set web.with duckduckgo
  crowler show NUMBER         the text of a result
  crowler status              what is kept, and what is being read
  crowler sources             what can be read, and what is switched on
  crowler read SOURCE         read a source now
  crowler collections [NAME]  your collections, those that are there by themselves, and what is in each; with a name
                              such as emails or images: its parts, by app, account and folder
  crowler folders [PATH]      the folders with most in them, or those in one: each can be searched like a collection
  crowler collection NAME     makes a collection, or changes the one of that name. Any of these, as often as needed:
                              --folder PATH, --only '*.pdf', --skip PATTERN, --website ADDRESS, --source ID add to it,
                              --part-of NAME, --about TEXT, --set apart=true, --set settings.indexing.learn.code=true
                              change it, and --remove takes it away
  crowler set PATH VALUE      change a setting: crowler set look.theme '\"dark\"'
  crowler pause [MINUTES]     stop indexing for a while; `crowler resume` goes on
  crowler connect [NAME]      let an AI assistant search with Crowler, such as claude-code or codex; without a name, which
                              ones are here. `crowler disconnect NAME` takes it back
  crowler mcp                 what an assistant starts to talk with Crowler (Model Context Protocol)
  crowler serve               run without the app

In the words: \"exact phrase\", -without, in:slack, in:work (a collection), in:emails, in:~/Code (a folder), from:anna, type:pdf,
before:2024-05, after:monday. For the web: site:rust-lang.org, -site:example.com, before: and after:.";

/// The running Crowler, as other programs reach it.
pub struct Crowler {
    web: reqwest::Client,
    base: String,
    token: String,
}

/// What it is asked with. Nothing it is asked leaves this computer.
pub fn web() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(3)).build()?)
}

impl Crowler {
    /// Where it answers now: another place after each start.
    pub fn here(dir: &Path, web: reqwest::Client) -> Result<Crowler> {
        let at: Value = std::fs::read_to_string(dir.join("engine.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).context("Crowler is not running. Open the Crowler app, then try again.")?;
        Ok(Crowler { web, base: format!("http://127.0.0.1:{}", at["port"]), token: at["token"].as_str().unwrap_or_default().into() })
    }
    async fn json(&self, r: reqwest::RequestBuilder) -> Result<Value> {
        let a = r.bearer_auth(&self.token).send().await.context("Crowler does not answer. Open the Crowler app, then try again.")?;
        let ok = a.status().is_success();
        let v: Value = a.json().await?;
        if !ok {
            bail!("{}", v["error"].as_str().unwrap_or("That did not work."));
        }
        Ok(v)
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.json(self.web.get(format!("{}{path}", self.base))).await
    }
    async fn get_with(&self, path: &str, with: &[(&str, &str)]) -> Result<Value> {
        self.json(self.web.get(reqwest::Url::parse_with_params(&format!("{}{path}", self.base), with)?)).await
    }
    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.json(self.web.post(format!("{}{path}", self.base)).json(&body)).await
    }
    async fn patch(&self, path: &str, body: Value) -> Result<Value> {
        self.json(self.web.patch(format!("{}{path}", self.base)).json(&body)).await
    }
}

/// `look.theme=dark` as a change of settings. What is not JSON is a text.
fn set(path: &str, value: &str) -> Value {
    let value: Value = serde_json::from_str(value).unwrap_or(json!(value));
    path.rsplit('.').fold(value, |v, k| json!({k: v}))
}
/// Adds a change to others: what lies in both is put together.
fn beside(all: &mut Value, more: Value) {
    match (all, more) {
        (Value::Object(a), Value::Object(b)) => b.into_iter().for_each(|(k, v)| beside(a.entry(k).or_insert(Value::Null), v)),
        (a, b) => *a = b,
    }
}
/// A folder as it is typed here, by its whole path: "." is the one where the command runs.
fn whole(folder: String) -> String {
    if folder.starts_with('~') { folder } else { std::path::absolute(&folder).map_or(folder, |p| p.to_string_lossy().into_owned()) }
}
/// Collections by their names, some with commas between them, and folders by their paths.
fn places(typed: Vec<String>) -> Vec<String> {
    let folder = |t: &str| t == "." || t == ".." || t.starts_with("./") || t.starts_with("../") || t.starts_with(".\\") || t.starts_with("..\\") || is_folder(t) && !t.contains("://");
    // (a place in an automatic one may have a comma in its name)
    typed.into_iter().flat_map(|t| if folder(&t) { vec![whole(t)] } else if is_automatic(&t) && t.contains(':') { vec![t] } else { t.split(',').filter(|x| !x.trim().is_empty()).map(String::from).collect() }).collect()
}
/// All values of an option that may be given several times.
fn take_all(a: &mut Vec<String>, name: &str) -> Vec<String> {
    std::iter::from_fn(|| take(a, name)).collect()
}

pub fn run(dir: &Path, mut a: Vec<String>) -> Result<()> {
    if a.is_empty() || matches!(a[0].as_str(), "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if matches!(a[0].as_str(), "--version" | "-V") {
        println!("crowler {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let raw = a.iter().position(|x| x == "--json").map(|i| a.remove(i)).is_some();
    if a.first().is_some_and(|w| w == "collection") {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        return rt.block_on(collection(&Crowler::here(dir, web()?)?, a.split_off(1), raw));
    }
    let (limit, kind, source, within) = (take(&mut a, "--limit"), take(&mut a, "--kind"), take(&mut a, "--source"), places(take_all(&mut a, "--collection")));
    let limit = limit.and_then(|l| l.parse::<usize>().ok());
    let what = a.remove(0);
    let wide = what == "ask" && a.iter().position(|x| x == "--web").map(|i| a.remove(i)).is_some();
    let words = a.join(" ");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    if matches!(what.as_str(), "connect" | "disconnect") {
        return rt.block_on(assistants(dir, &words, what == "connect"));
    }
    let ask = Crowler::here(dir, web()?)?;
    rt.block_on(async {
        match what.as_str() {
            "search" | "find" | "similar" => {
                let list = |s: &Option<String>| s.as_deref().unwrap_or("").split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
                let mut with = json!({"limit": limit.unwrap_or(10), "filter": {"kinds": list(&kind), "sources": list(&source), "collections": within}});
                let v = if what == "similar" {
                    // a number is that of a result, unless a file here is called so
                    match words.parse::<u32>() {
                        Ok(id) if !Path::new(&words).exists() => with["id"] = json!(id),
                        _ => with["path"] = json!(whole(words)),
                    }
                    json!({"results": ask.post("/v1/similar", with).await?})
                } else {
                    with["text"] = json!(words);
                    ask.post("/v1/search", with).await?
                };
                if raw { println!("{}", serde_json::to_string_pretty(&v)?) } else { results(&v) }
            }
            "ask" => answer(&ask, &words, wide).await?,
            "web" => {
                let v = ask.post("/v1/web", json!({"text": words, "limit": limit})).await?;
                if raw { println!("{}", serde_json::to_string_pretty(&v)?) } else { pages(&v) }
            }
            "show" => {
                let v = ask.get(&format!("/v1/item/{words}")).await?;
                if raw {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                } else {
                    println!("{}\n{}\n", v["item"]["title"].as_str().unwrap_or(""), v["item"]["open"].as_str().unwrap_or(""));
                    for c in v["chunks"].as_array().into_iter().flatten() {
                        println!("{}\n", c["text"].as_str().unwrap_or(""));
                    }
                }
            }
            "status" => {
                let v = ask.get("/v1/status").await?;
                if raw {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                } else {
                    let mb = |k: &str| v["size"][k].as_f64().unwrap_or(0.0) / 1048576.0;
                    println!("{} items, {} passages", v["items"], v["passages"]);
                    println!("waiting: {} for the word index, {} for search by meaning ({})", v["waiting"]["words"], v["waiting"]["vectors"], v["model"]["state"].as_str().unwrap_or(""));
                    println!("on the disk: texts {:.1} MB, words {:.1} MB, vectors {:.1} MB, pictures {:.1} MB", mb("texts"), mb("words"), mb("vectors"), mb("pictures"));
                }
            }
            "sources" => {
                let v = ask.get("/v1/sources").await?;
                if raw {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                    return Ok(());
                }
                for s in v.as_array().into_iter().flatten().filter(|s| s["access"]["state"] != "absent") {
                    let how = if s["on"] == true { s["error"].as_str().filter(|e| !e.is_empty()).unwrap_or(if s["reading"] == true { "reading" } else { "on" }) } else { "off" };
                    println!("{:<16} {:<28} {:>7}  {how}", s["id"].as_str().unwrap_or(""), s["name"].as_str().unwrap_or(""), s["items"]);
                }
            }
            "read" => _ = ask.patch(&format!("/v1/source/{words}"), json!({"do": "read"})).await?,
            "collections" => {
                let all = ask.get_with("/v1/automatic", &[("in", &words)]).await?;
                let parts = all.as_array().into_iter().flatten().map(|o| (o["id"].as_str().unwrap_or(""), o["name"].as_str().unwrap_or(""), &o["items"]));
                if !words.is_empty() {
                    if raw {
                        println!("{}", serde_json::to_string_pretty(&all)?);
                        return Ok(());
                    }
                    // most ids end with the name
                    parts.for_each(|(id, name, items)| println!("{items:>8}  {id}{}", if id.ends_with(name) { String::new() } else { format!("  {name}") }));
                    return Ok(());
                }
                let v = ask.get("/v1/collections").await?;
                if raw {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                    return Ok(());
                }
                // a part comes after what it is a part of
                let mut deep: HashMap<&str, usize> = HashMap::new();
                for c in v.as_array().into_iter().flatten() {
                    let own = c["part_of"].as_str().and_then(|up| deep.get(up)).map_or(0, |d| d + 1);
                    deep.insert(c["id"].as_str().unwrap_or(""), own);
                    told(c, own);
                }
                parts.for_each(|(id, name, items)| println!("{id:<16} {name:<28} {items:>7}"));
            }
            "folders" => {
                let of = if words.is_empty() || words.contains("://") { words } else { whole(words) };
                let v = ask.get_with("/v1/folders", &[("in", &of)]).await?;
                if raw {
                    println!("{}", serde_json::to_string_pretty(&v)?);
                    return Ok(());
                }
                v.as_array().into_iter().flatten().for_each(|f| println!("{:>8}  {}", f["items"], shown(f["path"].as_str().unwrap_or(""))));
            }
            "set" => {
                let (path, value) = words.split_once(' ').context("crowler set PATH VALUE")?;
                ask.patch("/v1/settings", set(path, value)).await?;
            }
            "pause" => _ = ask.post("/v1/pause", json!({"minutes": words.parse::<i64>().unwrap_or(-1)})).await?,
            "resume" => _ = ask.post("/v1/pause", json!({"minutes": 0})).await?,
            _ => bail!("“{what}” is not something Crowler does.\n\n{HELP}"),
        }
        Ok(())
    })
}

/// A collection in a few lines, so deep among those it is a part of.
fn told(c: &Value, deep: usize) {
    let texts = |k: &str| c[k].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>();
    let missing = texts("missing");
    println!("{:<16} {:<28} {:>7}  {}", format!("{}{}", "  ".repeat(deep), c["id"].as_str().unwrap_or("")), c["name"].as_str().unwrap_or(""), c["items"], if c["reading"] == true { "reading" } else { "" });
    for f in texts("folders") {
        println!("    {f}{}", if missing.contains(&f) { "  (it is not there now)" } else { "" });
    }
    for (k, says) in [("sources", "from"), ("only", "only")] {
        let all = texts(k);
        if !all.is_empty() {
            println!("    {says} {}", all.join(", "));
        }
    }
    if c["apart"] == true {
        println!("    found only when it is asked for");
    }
}

/// `crowler collection NAME ...`: makes it, changes it, shows it or takes it away.
async fn collection(ask: &Crowler, mut a: Vec<String>, raw: bool) -> Result<()> {
    let remove = a.iter().position(|x| x == "--remove").map(|i| a.remove(i)).is_some();
    let folders: Vec<String> = take_all(&mut a, "--folder").into_iter().map(whole).collect();
    let more = [("folders", folders), ("only", take_all(&mut a, "--only")), ("skip", take_all(&mut a, "--skip")), ("sources", take_all(&mut a, "--source"))];
    let (sites, about, part_of, sets) = (take_all(&mut a, "--website"), take(&mut a, "--about"), take(&mut a, "--part-of"), take_all(&mut a, "--set"));
    if let Some(unknown) = a.iter().find(|x| x.starts_with("--")) {
        bail!("“{unknown}” is not something a collection has. `crowler help` says what it has.");
    }
    let name = a.join(" ");
    if name.is_empty() {
        bail!("Say which collection: crowler collection NAME");
    }
    let all = ask.get("/v1/collections").await?;
    let same = |c: &&Value, k: &str| c[k].as_str().is_some_and(|x| x.to_lowercase() == name.to_lowercase());
    let all = all.as_array().cloned().unwrap_or_default();
    let there = ["id", "name", "path"].iter().find_map(|k| all.iter().find(|c| same(c, k)));
    let path = there.map(|c| format!("/v1/collections/{}", c["id"].as_str().unwrap_or("")));
    if remove {
        let path = path.with_context(|| format!("There is no collection “{name}”."))?;
        ask.json(ask.web.delete(format!("{}{path}", ask.base))).await?;
        println!("Done. What was in it stays in everything, but for files in folders that were read for it alone.");
        return Ok(());
    }
    let mut new = json!({});
    for (k, some) in more {
        // what is named is added to what it has
        let mut now: Vec<String> = there.and_then(|c| serde_json::from_value(c[k].clone()).ok()).unwrap_or_default();
        let before = now.len();
        some.into_iter().for_each(|x| if !now.contains(&x) { now.push(x) });
        if now.len() > before {
            new[k] = json!(now);
        }
    }
    if !sites.is_empty() {
        new["websites"] = json!(sites);
    }
    for (k, said) in [("about", about), ("part_of", part_of)] {
        if let Some(said) = said {
            new[k] = json!(said);
        }
    }
    for s in sets {
        let (path, value) = s.split_once('=').context("crowler collection NAME --set PATH=VALUE")?;
        beside(&mut new, set(path, value));
    }
    let now = match path {
        Some(_) if new == json!({}) => there.cloned().unwrap_or_default(),
        Some(path) => ask.patch(&path, new).await?,
        None => {
            new["name"] = json!(name);
            ask.post("/v1/collections", new).await?
        }
    };
    if raw { println!("{}", serde_json::to_string_pretty(&now)?) } else { told(&now, 0) }
    Ok(())
}

/// Connects an assistant from here, where the user's own places for settings are known.
async fn assistants(dir: &Path, id: &str, on: bool) -> Result<()> {
    let (homes, c) = (Homes::here(), Command::of(dir));
    if id.is_empty() {
        for a in connect::list(&homes, &c) {
            let how = match a.state {
                State::Connected => "connected",
                State::Ready => "not connected",
                State::Other => "connected with something else: connect it again",
                State::Unreadable => "its file cannot be read",
            };
            println!("{:<13} {:<30} {how}  ({})", a.id, a.name, a.file);
        }
        println!("\nFor any other assistant that takes MCP servers, the command is:\n{} {}", c.command, c.args.join(" "));
        return Ok(());
    }
    if !on {
        connect::connect(&homes, id, None)?;
        println!("Done. It knows no more of Crowler once it is started anew.");
        return Ok(());
    }
    // nothing is written before it is known that Crowler answers
    let crowler = Crowler::here(dir, web()?)?;
    let open = crowler.get("/v1/settings").await?["assistants"]["on"] == true;
    connect::put(dir)?;
    connect::connect(&homes, id, Some(&c))?;
    if !open {
        crowler.patch("/v1/settings", json!({"assistants": {"on": true}})).await?;
    }
    println!("Done. Start it anew, and ask it for something of yours.");
    Ok(())
}

fn results(v: &Value) {
    let colour = std::io::stdout().is_terminal();
    let paint = |s: &str, code: &str| if colour { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() };
    // every second piece is a match
    let pieces = |v: &Value| v.as_array().into_iter().flatten().enumerate().map(|(i, p)| { let p = p.as_str().unwrap_or("").replace('\n', " "); if i % 2 == 1 { paint(&p, "1;33") } else { p } }).collect::<String>();
    let all = v["results"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        println!("Nothing found.");
    }
    for h in &all {
        println!("{}  {}", paint(&h["item"]["id"].to_string(), "2"), pieces(&h["title"]));
        println!("    {}", paint(&[h["source_name"].as_str().unwrap_or(""), h["item"]["place"].as_str().unwrap_or(""), h["place"].as_str().unwrap_or("")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), "2"));
        let glance = h["item"]["extra"]["facts"].as_object().map(crowler_page::glance).filter(|g| !g.is_empty());
        for t in glance.into_iter().chain([pieces(&h["text"])].into_iter().filter(|t| !t.is_empty())) {
            println!("    {t}");
        }
    }
}

fn pages(v: &Value) {
    let colour = std::io::stdout().is_terminal();
    let paint = |s: &str, code: &str| if colour { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() };
    let all = v["pages"].as_array().cloned().unwrap_or_default();
    if let Some(note) = v["note"].as_str().filter(|n| !n.is_empty()) {
        eprintln!("{note}");
    }
    if let Some(at) = v["open"].as_str() {
        println!("In the browser: {at}");
    } else if all.is_empty() {
        println!("Nothing found.");
    }
    for p in &all {
        let said = |k: &str| p[k].as_str().unwrap_or("");
        println!("{}\n    {}", paint(said("title"), "1"), paint(&[said("shown"), said("url"), said("date")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), "2"));
        let text = plain(said("text")).replace("**", "");
        let words: Vec<&str> = text.split_whitespace().collect();
        println!("    {}{}", words[..words.len().min(40)].join(" "), if words.len() > 40 { " …" } else { "" });
    }
}

async fn answer(ask: &Crowler, question: &str, web: bool) -> Result<()> {
    let a = ask.web.post(format!("{}/v1/ask", ask.base)).bearer_auth(&ask.token).json(&json!({"question": question, "web": web.then_some(true)})).send().await.context("Crowler does not answer. Open the Crowler app, then try again.")?;
    let (mut s, mut rest, mut sources) = (a.bytes_stream(), String::new(), vec![]);
    while let Some(b) = s.next().await {
        rest.push_str(&String::from_utf8_lossy(&b?));
        while let Some(n) = rest.find('\n') {
            let line: String = rest.drain(..=n).collect();
            let Some(v) = line.trim().strip_prefix("data:").and_then(|d| serde_json::from_str::<Value>(d.trim()).ok()) else { continue };
            if let Some(e) = v["error"].as_str() {
                bail!("{e}");
            }
            if let Some(all) = v["sources"].as_array() {
                sources = all.clone();
            }
            if let Some(n) = v["note"].as_str().filter(|n| !n.is_empty()) {
                eprintln!("{n}\n");
            }
            if let Some(t) = v["text"].as_str() {
                print!("{t}");
                std::io::stdout().flush()?;
            }
            if v["done"] == true {
                println!("\n");
                for n in v["used"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                    if let Some(s) = sources.iter().find(|s| s["n"] == n) {
                        let (of, at) = if s["web"].is_object() { ("web", "url") } else { ("item", "open") };
                        println!("[{n}] {}  {}", s[of]["title"].as_str().unwrap_or(""), s[of][at].as_str().unwrap_or(""));
                    }
                }
            }
        }
    }
    Ok(())
}
