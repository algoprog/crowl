//! The language model that answers questions and labels items: Ollama, vLLM, OpenAI, OpenRouter, or any other
//! server that speaks OpenAI's chat. Nothing is sent anywhere until the user has set one and switched it on.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use crowler_core::config;
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{Map, Value, json};

#[derive(Clone, Debug, Default)]
pub struct Message {
    pub role: &'static str,
    pub text: String,
    /// JPEG files.
    pub pictures: Vec<Vec<u8>>,
}

impl Message {
    pub fn system(text: impl Into<String>) -> Message {
        Message { role: "system", text: text.into(), pictures: vec![] }
    }
    pub fn user(text: impl Into<String>) -> Message {
        Message { role: "user", text: text.into(), pictures: vec![] }
    }
}

/// What comes in while it writes.
#[derive(Clone, Debug, PartialEq)]
pub enum Bit {
    /// It thinks before it answers; what it thinks is not shown.
    Thinking,
    Text(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// Known to look at pictures. None: the server does not say.
    pub vision: Option<bool>,
    /// Tokens it can read at once.
    pub context: Option<u64>,
}

pub fn web() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().connect_timeout(Duration::from_secs(8)).user_agent(crowler_crawl::AGENT).build()?)
}

/// What went wrong on the way, in plain words.
pub fn plain(e: &reqwest::Error) -> &'static str {
    match () {
        _ if e.is_timeout() => "it took too long",
        _ if e.is_connect() => "nothing answers at its address",
        _ if e.is_decode() || e.is_body() => "the answer broke off",
        _ => "the connection failed",
    }
}

/// What a server says when it refuses.
pub async fn said(a: reqwest::Response) -> String {
    let code = a.status();
    let text = a.text().await.unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let why = [&v["error"]["message"], &v["error"], &v["message"], &v["detail"]].into_iter().find_map(Value::as_str).map(String::from).unwrap_or_default();
    let why: String = why.chars().take(300).collect();
    match (code.as_u16(), why.is_empty()) {
        (401 | 403, true) => "the key is missing or not valid".into(),
        (404, true) => "it does not know this model or address".into(),
        (429, true) => "too many requests, or no credit left".into(),
        (n, true) => format!("error {n}"),
        (401 | 403, false) => format!("the key is missing or not valid ({why})"),
        (_, false) => why,
    }
}

pub struct Llm {
    web: reqwest::Client,
}

/// Ollama has a chat of its own, which can be told how much to read at once.
fn is_ollama(c: &config::Llm) -> bool {
    c.service == "ollama"
}
fn base(c: &config::Llm) -> String {
    c.base_url.trim_end_matches('/').to_string()
}
fn ollama(c: &config::Llm) -> String {
    base(c).trim_end_matches("/v1").to_string()
}

impl Llm {
    pub fn new() -> Result<Llm> {
        Ok(Llm { web: web()? })
    }

    fn with_key(&self, r: reqwest::RequestBuilder, c: &config::Llm) -> Result<reqwest::RequestBuilder> {
        Ok(match crate::keys::get(&c.key)? {
            Some(k) => r.bearer_auth(k),
            None => r,
        })
    }

    /// The models the server offers.
    pub async fn models(&self, c: &config::Llm) -> Result<Vec<Model>> {
        let url = if is_ollama(c) { format!("{}/api/tags", ollama(c)) } else { format!("{}/models", base(c)) };
        let a = self.with_key(self.web.get(url).timeout(Duration::from_secs(10)), c)?.send().await.map_err(|e| anyhow!("The server does not answer: {}.", plain(&e)))?;
        if !a.status().is_success() {
            bail!("The server refused: {}.", said(a).await);
        }
        let v: Value = a.json().await.context("The server's answer has a form Crowler does not know.")?;
        let list = v["models"].as_array().or(v["data"].as_array()).cloned().unwrap_or_default();
        let mut all: Vec<Model> = list
            .iter()
            .filter_map(|m| {
                let id = m["id"].as_str().or(m["name"].as_str())?.to_string();
                let has = |v: &Value, what: &[&str]| v.as_array().map(|a| a.iter().filter_map(Value::as_str).any(|x| what.contains(&x)));
                Some(Model {
                    name: m["id"].as_str().and(m["name"].as_str()).unwrap_or(&id).to_string(),
                    vision: has(&m["architecture"]["input_modalities"], &["image"]).or(has(&m["capabilities"], &["vision", "multimodal"])),
                    context: m["context_length"].as_u64().or(m["max_model_len"].as_u64()),
                    id,
                })
            })
            // those that only make vectors cannot answer
            .filter(|m| !["embed", "rerank", "whisper", "tts", "dall-e", "moderation"].iter().any(|x| m.id.to_lowercase().contains(x)))
            .collect();
        all.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(all)
    }

    /// Has it write. `on` gets each bit as it comes and says whether to go on. `shape`: a JSON schema the answer keeps to.
    pub async fn chat(&self, c: &config::Llm, model: &str, messages: &[Message], shape: Option<&Value>, mut on: impl FnMut(Bit) -> bool) -> Result<String> {
        anyhow::ensure!(!model.is_empty(), "No language model is chosen yet. Choose one in Settings, under Answers.");
        // some servers refuse what others need: leave out what this one does not know, and ask once more
        let mut without: Vec<&str> = vec![];
        let a = loop {
            let (url, body) = request(c, model, messages, shape, &without);
            let a = self.with_key(self.web.post(url).json(&body).timeout(Duration::from_secs(600)), c)?.send().await.map_err(|e| anyhow!("The language model does not answer: {}.", plain(&e)))?;
            if a.status().is_success() {
                break a;
            }
            let (bad, why) = (a.status().as_u16() == 400 || a.status().as_u16() == 422, said(a).await);
            let next = ["temperature", "max_completion_tokens", "max_tokens", "response_format", "image", "ttl"].into_iter().find(|w| why.contains(w) && !without.contains(w));
            match next {
                Some("image") if bad => bail!("This model cannot look at pictures. Choose another, or switch pictures off in Settings."),
                Some(w) if bad && without.len() < 3 => without.push(w),
                _ => bail!("The language model refused: {why}."),
            }
        };

        let (mut all, mut rest, mut think) = (String::new(), Vec::<u8>::new(), Thought::default());
        let mut stream = a.bytes_stream();
        while let Some(b) = tokio::time::timeout(Duration::from_secs(180), stream.next()).await.map_err(|_| anyhow!("The language model stopped answering."))? {
            rest.extend_from_slice(&b.map_err(|e| anyhow!("The language model's answer broke off: {}.", plain(&e)))?);
            while let Some(n) = rest.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = rest.drain(..=n).collect();
                let line = String::from_utf8_lossy(&line);
                let line = line.trim().strip_prefix("data:").unwrap_or(line.trim()).trim();
                if !line.starts_with('{') {
                    continue;
                }
                let v: Value = serde_json::from_str(line).unwrap_or_default();
                if let Some(e) = v["error"]["message"].as_str().or(v["error"].as_str()) {
                    bail!("The language model stopped: {}.", e.chars().take(300).collect::<String>());
                }
                let d = if v["message"].is_object() { &v["message"] } else { &v["choices"][0]["delta"] };
                if [&d["thinking"], &d["reasoning"], &d["reasoning_content"]].iter().any(|t| t.as_str().is_some_and(|t| !t.is_empty())) && !on(Bit::Thinking) {
                    return Ok(all);
                }
                for bit in think.take(d["content"].as_str().unwrap_or("")) {
                    if let Bit::Text(t) = &bit {
                        all.push_str(t);
                    }
                    if !on(bit) {
                        return Ok(all);
                    }
                }
            }
        }
        if let Some(t) = think.end() {
            all.push_str(&t);
            on(Bit::Text(t));
        }
        Ok(all)
    }
}

fn request(c: &config::Llm, model: &str, messages: &[Message], shape: Option<&Value>, without: &[&str]) -> (String, Value) {
    let b64 = |p: &Vec<u8>| base64::engine::general_purpose::STANDARD.encode(p);
    let has = |w: &str| !without.contains(&w);
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("stream".into(), json!(true));
    let url = if is_ollama(c) {
        let all: Vec<Value> = messages.iter().map(|m| if m.pictures.is_empty() { json!({"role": m.role, "content": m.text}) } else { json!({"role": m.role, "content": m.text, "images": m.pictures.iter().map(b64).collect::<Vec<_>>()}) }).collect();
        body.insert("messages".into(), json!(all));
        body.insert("options".into(), json!({"num_ctx": c.context, "num_predict": c.answer, "temperature": c.temperature}));
        if c.rest_minutes > 0 {
            body.insert("keep_alive".into(), json!(format!("{}m", c.rest_minutes)));
        }
        if let Some(s) = shape {
            body.insert("format".into(), s.clone());
        }
        format!("{}/api/chat", ollama(c))
    } else {
        let all: Vec<Value> = messages
            .iter()
            .map(|m| {
                if m.pictures.is_empty() {
                    return json!({"role": m.role, "content": m.text});
                }
                let mut parts = vec![json!({"type": "text", "text": m.text})];
                parts.extend(m.pictures.iter().map(|p| json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{}", b64(p))}})));
                json!({"role": m.role, "content": parts})
            })
            .collect();
        body.insert("messages".into(), json!(all));
        if has("temperature") {
            body.insert("temperature".into(), json!(c.temperature));
        }
        // OpenAI's newer models know only the first name, most other servers the second
        let most = if c.service == "openai" { "max_completion_tokens" } else { "max_tokens" };
        if has(most) {
            body.insert(most.into(), json!(c.answer));
        }
        if let Some(s) = shape.filter(|_| has("response_format")) {
            body.insert("response_format".into(), json!({"type": "json_schema", "json_schema": {"name": "answer", "strict": true, "schema": s}}));
        }
        // LM Studio would keep a model it loaded for this for an hour
        if c.rest_minutes > 0 && c.service == "other" && crate::meaning::is_here(&c.base_url) && has("ttl") {
            body.insert("ttl".into(), json!(c.rest_minutes * 60));
        }
        format!("{}/chat/completions", base(c))
    };
    body.extend(c.extra.clone());
    (url, Value::Object(body))
}

/// Takes out what a model thinks aloud between `<think>` and `</think>`, also when a mark comes in two halves.
#[derive(Default)]
struct Thought {
    held: String,
    inside: bool,
    begun: bool,
}

impl Thought {
    fn take(&mut self, new: &str) -> Vec<Bit> {
        self.held.push_str(new);
        let mut out = vec![];
        loop {
            let mark = if self.inside { "</think>" } else { "<think>" };
            if let Some(at) = self.held.find(mark) {
                let before: String = self.held.drain(..at + mark.len()).collect();
                let before = &before[..at];
                if self.inside {
                    out.push(Bit::Thinking);
                } else {
                    self.push(before, &mut out);
                }
                self.inside = !self.inside;
                continue;
            }
            // what may be the start of a mark waits for the rest
            let keep = (1..mark.len()).rev().find(|n| self.held.ends_with(&mark[..*n])).unwrap_or(0);
            let ready: String = self.held.drain(..self.held.len() - keep).collect();
            if self.inside {
                if !ready.is_empty() {
                    out.push(Bit::Thinking);
                }
            } else {
                self.push(&ready, &mut out);
            }
            return out;
        }
    }
    /// White space before the first word is dropped.
    fn push(&mut self, t: &str, out: &mut Vec<Bit>) {
        let t = if self.begun { t } else { t.trim_start() };
        if !t.is_empty() {
            self.begun = true;
            out.push(Bit::Text(t.to_string()));
        }
    }
    fn end(&mut self) -> Option<String> {
        (!self.inside && !self.held.is_empty()).then(|| std::mem::take(&mut self.held))
    }
}

/// The JSON in an answer, also when the model wrapped it in words or a code block.
pub fn json_in(s: &str) -> Option<Value> {
    let (a, b) = (s.find('{')?, s.rfind('}')?);
    serde_json::from_str(s.get(a..=b)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thoughts_are_left_out_even_when_cut_in_half() {
        let mut t = Thought::default();
        let mut all = String::new();
        for x in ["<thi", "nk>the user wants", " x</th", "ink>\n\nThe rent is ", "900 <b", "r> euros"] {
            for b in t.take(x) {
                if let Bit::Text(s) = b {
                    all.push_str(&s);
                }
            }
        }
        all.push_str(&t.end().unwrap_or_default());
        assert_eq!(all, "The rent is 900 <br> euros");
    }

    #[test]
    fn each_service_gets_its_own_form() {
        let m = [Message::system("s"), Message { role: "user", text: "q".into(), pictures: vec![vec![1, 2]] }];
        let c = config::Llm { model: "m".into(), ..Default::default() };
        let (url, b) = request(&c, "m", &m, Some(&json!({"type": "object"})), &[]);
        assert_eq!(url, "http://127.0.0.1:11434/api/chat");
        assert!(b["options"]["num_ctx"] == 8192 && b["messages"][1]["images"][0] == "AQI=" && b["format"]["type"] == "object");
        assert_eq!(b["keep_alive"], "2m");
        let c = config::Llm { service: "openai".into(), base_url: "https://api.openai.com/v1/".into(), ..c };
        let (url, b) = request(&c, "m", &m, None, &["temperature"]);
        assert_eq!(url, "https://api.openai.com/v1/chat/completions");
        assert!(b["max_completion_tokens"] == 700 && b["temperature"].is_null() && b["messages"][1]["content"][1]["image_url"]["url"] == "data:image/jpeg;base64,AQI=");

        // a model on this computer is told when to leave the memory, a service elsewhere is not
        let ttl = |service: &str, at: &str, rest_minutes, without: &[&str]| request(&config::Llm { service: service.into(), base_url: at.into(), rest_minutes, ..c.clone() }, "m", &m, None, without).1["ttl"].as_u64();
        assert_eq!(ttl("other", "http://127.0.0.1:1234/v1", 2, &[]), Some(120));
        for (service, at, minutes, without) in [("other", "https://api.example.com/v1", 2, &[][..]), ("openai", "https://api.openai.com/v1", 2, &[]), ("other", "http://127.0.0.1:1234/v1", 0, &[]), ("other", "http://127.0.0.1:1234/v1", 2, &["ttl"])] {
            assert_eq!(ttl(service, at, minutes, without), None, "{service} {at}");
        }
    }

    #[test]
    fn json_out_of_a_talkative_answer() {
        assert_eq!(json_in("Here you go:\n```json\n{\"a\": 1}\n```").unwrap()["a"], 1);
        assert!(json_in("no").is_none());
    }
}
