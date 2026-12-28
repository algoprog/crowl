//! A small website of made-up pages, on this computer.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug)]
pub struct Asked {
    pub at: Instant,
    pub host: String,
    pub path: String,
    pub head: HashMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Page {
    pub status: u16,
    pub head: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub wait: Duration,
    /// Promises more than it sends.
    pub broken: bool,
    /// Gives an ETag and answers 304.
    pub etag: bool,
    /// Only for this cookie; others are sent to /login.
    pub cookie: Option<String>,
}

impl Page {
    pub fn new(mime: &str, body: impl Into<Vec<u8>>) -> Page {
        Page { status: 200, head: vec![("content-type".into(), mime.into())], body: body.into(), wait: Duration::ZERO, broken: false, etag: false, cookie: None }
    }
    pub fn html(body: &str) -> Page {
        Page::new("text/html; charset=utf-8", body)
    }
    pub fn status(status: u16) -> Page {
        Page { status, ..Page::html("<h1>No</h1>") }
    }
    pub fn to(address: &str) -> Page {
        Page::status(302).with("location", address)
    }
    pub fn with(mut self, k: &str, v: &str) -> Page {
        self.head.push((k.into(), v.into()));
        self
    }
    pub fn tagged(mut self) -> Page {
        self.etag = true;
        self
    }
}

type Rule = Box<dyn Fn(&str) -> Option<Page> + Send + Sync>;

#[derive(Default)]
struct Shared {
    pages: Mutex<HashMap<String, Page>>,
    rule: Mutex<Option<Rule>>,
    log: Mutex<Vec<Asked>>,
}

pub struct Server {
    pub at: SocketAddr,
    shared: Arc<Shared>,
    _runtime: tokio::runtime::Runtime,
}

impl Server {
    pub fn new() -> Server {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let shared = Arc::new(Shared::default());
        let l = runtime.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let at = l.local_addr().unwrap();
        let s = shared.clone();
        runtime.spawn(async move {
            while let Ok((c, _)) = l.accept().await {
                tokio::spawn(serve(c, s.clone()));
            }
        });
        Server { at, shared, _runtime: runtime }
    }
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.at)
    }
    pub fn set(&self, path: &str, p: Page) {
        self.shared.pages.lock().insert(path.into(), p);
    }
    pub fn html(&self, path: &str, body: &str) {
        self.set(path, Page::html(body));
    }
    pub fn drop_page(&self, path: &str) {
        self.shared.pages.lock().remove(path);
    }
    /// Pages made as they are asked for.
    pub fn rule(&self, f: impl Fn(&str) -> Option<Page> + Send + Sync + 'static) {
        *self.shared.rule.lock() = Some(Box::new(f));
    }
    pub fn log(&self) -> Vec<Asked> {
        self.shared.log.lock().clone()
    }
    pub fn clear(&self) {
        self.shared.log.lock().clear();
    }
    pub fn times(&self, path: &str) -> usize {
        self.shared.log.lock().iter().filter(|a| a.path == path).count()
    }
}

async fn serve(mut c: tokio::net::TcpStream, s: Arc<Shared>) {
    let _ = c.set_nodelay(true);
    let mut buf: Vec<u8> = vec![];
    loop {
        let end = loop {
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at;
            }
            let mut b = [0u8; 4096];
            match c.read(&mut b).await {
                Ok(n) if n > 0 => buf.extend_from_slice(&b[..n]),
                _ => return,
            }
        };
        let text = String::from_utf8_lossy(&buf[..end]).into_owned();
        buf.drain(..end + 4);
        let mut lines = text.lines();
        let path = lines.next().and_then(|l| l.split(' ').nth(1)).unwrap_or("/").to_string();
        let head: HashMap<String, String> = lines.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_lowercase(), v.to_string())).collect();
        s.log.lock().push(Asked { at: Instant::now(), host: head.get("host").cloned().unwrap_or_default(), path: path.clone(), head: head.clone() });
        let page = s.pages.lock().get(&path).cloned();
        let mut p = page.or_else(|| s.rule.lock().as_ref().and_then(|r| r(&path))).unwrap_or_else(|| Page::status(404));
        if let Some(want) = &p.cookie
            && !head.get("cookie").is_some_and(|c| c.contains(want.as_str()))
        {
            p = Page::to("/login");
        }
        if p.etag {
            let tag = format!("\"{:x}\"", xxhash_rust::xxh3::xxh3_64(&p.body));
            if head.get("if-none-match") == Some(&tag) {
                (p.status, p.body) = (304, vec![]);
            }
            p.head.push(("etag".into(), tag));
        }
        tokio::time::sleep(p.wait).await;
        let length = p.body.len() + if p.broken { 1000 } else { 0 };
        let mut out = format!("HTTP/1.1 {} X\r\ncontent-length: {length}\r\n", p.status);
        p.head.iter().for_each(|(k, v)| out.push_str(&format!("{k}: {v}\r\n")));
        out.push_str("\r\n");
        let mut out = out.into_bytes();
        out.extend_from_slice(&p.body);
        if c.write_all(&out).await.is_err() || p.broken {
            return;
        }
    }
}
