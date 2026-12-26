//! The command line: asks the running engine and prints what it says.

use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde_json::{Value, json};

use crate::connect::{self, Command, Homes, State};
use crate::take;

const HELP: &str = "Crowl finds what is on this computer and in your accounts.

  crowl search WORDS...       find things (add --json, --limit N, --kind mail,document, --source slack)
  crowl ask QUESTION...       answer a question from your own things
  crowl show NUMBER           the text of a result
  crowl status                what is kept, and what is being read
  crowl sources               what can be read, and what is switched on
  crowl read SOURCE           read a source now
  crowl set PATH VALUE        change a setting: crowl set look.theme '\"dark\"'
  crowl pause [MINUTES]       stop indexing for a while; `crowl resume` goes on
  crowl connect [NAME]        let an AI assistant search with Crowl, such as claude-code or codex; without a name, which
                              ones are here. `crowl disconnect NAME` takes it back
  crowl mcp                   what an assistant starts to talk with Crowl (Model Context Protocol)
  crowl serve                 run without the app

In the words: \"exact phrase\", -without, in:slack, from:anna, type:pdf, before:2024-05, after:monday.";

/// The running Crowl, as other programs reach it.
pub struct Crowl {
    web: reqwest::Client,
    base: String,
    token: String,
}

/// What it is asked with. Nothing it is asked leaves this computer.
pub fn web() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().no_proxy().connect_timeout(Duration::from_secs(3)).build()?)
}

impl Crowl {
    /// Where it answers now: another place after each start.
    pub fn here(dir: &Path, web: reqwest::Client) -> Result<Crowl> {
        let at: Value = std::fs::read_to_string(dir.join("engine.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).context("Crowl is not running. Open the Crowl app, then try again.")?;
        Ok(Crowl { web, base: format!("http://127.0.0.1:{}", at["port"]), token: at["token"].as_str().unwrap_or_default().into() })
    }
    async fn json(&self, r: reqwest::RequestBuilder) -> Result<Value> {
        let a = r.bearer_auth(&self.token).send().await.context("Crowl does not answer. Open the Crowl app, then try again.")?;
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
    pub async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.json(self.web.post(format!("{}{path}", self.base)).json(&body)).await
    }
}

pub fn run(dir: &Path, mut a: Vec<String>) -> Result<()> {
    if a.is_empty() || matches!(a[0].as_str(), "help" | "--help" | "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if matches!(a[0].as_str(), "--version" | "-V") {
        println!("crowl {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let raw = a.iter().position(|x| x == "--json").map(|i| a.remove(i)).is_some();
    let (limit, kind, source) = (take(&mut a, "--limit"), take(&mut a, "--kind"), take(&mut a, "--source"));
    let what = a.remove(0);
    let words = a.join(" ");
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    if matches!(what.as_str(), "connect" | "disconnect") {
        return rt.block_on(assistants(dir, &words, what == "connect"));
    }
    let ask = Crowl::here(dir, web()?)?;
    rt.block_on(async {
        match what.as_str() {
            "search" | "find" => {
                let list = |s: &Option<String>| s.as_deref().unwrap_or("").split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
                let v = ask.post("/v1/search", json!({"text": words, "limit": limit.and_then(|l| l.parse::<usize>().ok()).unwrap_or(10), "filter": {"kinds": list(&kind), "sources": list(&source)}})).await?;
                if raw { println!("{}", serde_json::to_string_pretty(&v)?) } else { results(&v) }
            }
            "ask" => answer(&ask, &words).await?,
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
            "read" => {
                ask.json(ask.web.patch(format!("{}/v1/source/{words}", ask.base)).json(&json!({"do": "read"}))).await?;
            }
            "set" => {
                let (path, value) = words.split_once(' ').context("crowl set PATH VALUE")?;
                let value: Value = serde_json::from_str(value).unwrap_or(json!(value));
                let patch = path.rsplit('.').fold(value, |v, k| json!({k: v}));
                ask.json(ask.web.patch(format!("{}/v1/settings", ask.base)).json(&patch)).await?;
            }
            "pause" => _ = ask.post("/v1/pause", json!({"minutes": words.parse::<i64>().unwrap_or(-1)})).await?,
            "resume" => _ = ask.post("/v1/pause", json!({"minutes": 0})).await?,
            _ => bail!("“{what}” is not something Crowl does.\n\n{HELP}"),
        }
        Ok(())
    })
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
        println!("Done. It knows no more of Crowl once it is started anew.");
        return Ok(());
    }
    // nothing is written before it is known that Crowl answers
    let crowl = Crowl::here(dir, web()?)?;
    let open = crowl.get("/v1/settings").await?["assistants"]["on"] == true;
    connect::put(dir)?;
    connect::connect(&homes, id, Some(&c))?;
    if !open {
        crowl.json(crowl.web.patch(format!("{}/v1/settings", crowl.base)).json(&json!({"assistants": {"on": true}}))).await?;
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
        let t = pieces(&h["text"]);
        if !t.is_empty() {
            println!("    {t}");
        }
    }
}

async fn answer(ask: &Crowl, question: &str) -> Result<()> {
    let a = ask.web.post(format!("{}/v1/ask", ask.base)).bearer_auth(&ask.token).json(&json!({"question": question})).send().await.context("Crowl does not answer. Open the Crowl app, then try again.")?;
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
            if let Some(t) = v["text"].as_str() {
                print!("{t}");
                std::io::stdout().flush()?;
            }
            if v["done"] == true {
                println!("\n");
                for n in v["used"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
                    if let Some(s) = sources.iter().find(|s| s["n"] == n) {
                        println!("[{n}] {}  {}", s["item"]["title"].as_str().unwrap_or(""), s["item"]["open"].as_str().unwrap_or(""));
                    }
                }
            }
        }
    }
    Ok(())
}
