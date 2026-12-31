//! Fetches what Crowler does not come with: the meaning model, from Hugging Face. Goes on where it stopped, and keeps a
//! file only when it is exactly the published one. New versions of Crowler itself come the same way (see `versions`).

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use crowler_core::config;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Progress {
    pub running: bool,
    pub file: String,
    pub done: u64,
    pub all: u64,
    pub error: String,
}

/// Something that is fetched in the background: how far it is, and whether it was told to stop.
#[derive(Default)]
pub struct Fetching {
    now: Mutex<Progress>,
    stop: AtomicBool,
}
impl Fetching {
    /// False when it is being fetched already.
    pub fn begin(&self) -> bool {
        let mut now = self.now.lock();
        if now.running {
            return false;
        }
        *now = Progress { running: true, ..Default::default() };
        self.stop.store(false, Ordering::Relaxed);
        true
    }
    /// Notes how far it is; says whether to go on.
    pub fn far(&self, p: Progress) -> bool {
        *self.now.lock() = p;
        !self.stop.load(Ordering::Relaxed)
    }
    pub fn end(&self, r: Result<()>) {
        *self.now.lock() = Progress { error: r.err().map(|e| format!("{e:#}")).unwrap_or_default(), ..Default::default() };
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn now(&self) -> Progress {
        self.now.lock().clone()
    }
}

/// Something else arrived than what is published. Fetched again at once, it would most likely be the same.
#[derive(Debug)]
pub struct Damaged;
impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The download arrived damaged.")
    }
}
impl std::error::Error for Damaged {}

/// The files the settings name that are not here yet.
pub fn missing(c: &config::Meaning, models: &Path) -> Vec<String> {
    if c.with != "local" || !c.model_path.is_empty() {
        return vec![];
    }
    [&c.model, &c.vision].into_iter().filter(|f| !f.is_empty() && !models.join(f).is_file()).cloned().collect()
}

/// Where models are fetched from. Hugging Face's own programs mind this name too, for a copy of it nearer by.
fn hub() -> String {
    std::env::var("HF_ENDPOINT").ok().filter(|h| !h.is_empty()).map_or_else(|| "https://huggingface.co".into(), |h| h.trim_end_matches('/').into())
}

/// Fetches what is missing. `on` hears how far it is and says whether to go on.
pub async fn fetch(web: &reqwest::Client, c: &config::Meaning, models: &Path, mut on: impl FnMut(Progress) -> bool) -> Result<()> {
    std::fs::create_dir_all(models)?;
    let (repo, version) = c.repo.split_once('@').unwrap_or((&c.repo, "main"));
    let hub = hub();
    let name = hub.split_once("://").map_or(hub.as_str(), |h| h.1);
    let mut want = vec![];
    for file in missing(c, models) {
        ensure!(!file.contains(['/', '\\']) && !file.starts_with('.'), "{file} is not the name of a model file");
        let url = format!("{hub}/{repo}/resolve/{version}/{file}");
        // the hub says the size and the fingerprint of a large file before it sends one elsewhere for it
        let plain = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(30)).user_agent(crowler_crawl::AGENT).build()?;
        let a = plain.head(&url).send().await.map_err(|e| anyhow!("{name} cannot be reached ({}).", crate::llm::plain(&e)))?;
        ensure!(a.status().is_success() || a.status().is_redirection(), "{name} does not give it out (error {}).", a.status().as_u16());
        let h = |n: &str| a.headers().get(n).and_then(|v| v.to_str().ok()).map(|s| s.trim_matches('"').to_string());
        let size: u64 = h("x-linked-size").or(h("content-length")).and_then(|s| s.parse().ok()).with_context(|| format!("{name} does not say how large it is."))?;
        want.push((file, url, size, h("x-linked-etag").filter(|e| e.len() == 64)));
    }
    let all: u64 = want.iter().map(|w| w.2).sum();
    room(models, all)?;
    let mut before = 0;
    for (file, url, size, sum) in want {
        let part = models.join(format!("{file}.part"));
        whole(|| web.get(&url), &part, size, sum.as_deref(), |n| on(Progress { running: true, file: file.clone(), done: before + n, all, error: String::new() })).await?;
        std::fs::rename(&part, models.join(&file))?;
        before += size;
    }
    Ok(())
}

pub fn room(at: &Path, bytes: u64) -> Result<()> {
    if let Some(free) = crate::disk_free(at) {
        ensure!(free > bytes + (1 << 30), "There is not enough room on the disk: this takes {} MB.", bytes / 1_000_000);
    }
    Ok(())
}

/// The SHA-256 of a file, as it is published.
pub fn fingerprint(file: &Path) -> Result<String> {
    let (mut f, mut sum, mut piece) = (File::open(file)?, Sha256::new(), vec![0; 1 << 16]);
    loop {
        match f.read(&mut piece)? {
            0 => return Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => sum.update(&piece[..n]),
        }
    }
}

/// Fetches all of a file into `part`, and keeps it only when it is the one meant. `ask` asks for it.
pub async fn whole(ask: impl Fn() -> reqwest::RequestBuilder, part: &Path, size: u64, sum: Option<&str>, mut on: impl FnMut(u64) -> bool) -> Result<()> {
    let mut tries = 0;
    loop {
        match one(ask(), part, size, &mut on).await {
            Ok(true) => break,
            Ok(false) => bail!("Stopped."),
            // what is there stays, and the next try goes on from it
            Err(_) if tries < 5 => {
                tries += 1;
                tokio::time::sleep(Duration::from_secs(if cfg!(test) { 0 } else { 2 << tries })).await;
            }
            Err(e) => return Err(e),
        }
    }
    if let Some(sum) = sum {
        let p = part.to_path_buf();
        if tokio::task::spawn_blocking(move || fingerprint(&p)).await?? != sum {
            std::fs::remove_file(part)?;
            bail!(Damaged);
        }
    }
    Ok(())
}

async fn one(mut ask: reqwest::RequestBuilder, part: &Path, size: u64, mut on: impl FnMut(u64) -> bool) -> Result<bool> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(part)?;
    let mut have = f.metadata()?.len();
    if have > size {
        f.set_len(0)?;
        have = 0;
    }
    if have == size {
        return Ok(true);
    }
    if have > 0 {
        ask = ask.header("range", format!("bytes={have}-"));
    }
    let a = ask.send().await.map_err(|e| anyhow!("The download broke off: {}.", crate::llm::plain(&e)))?;
    ensure!(a.status().is_success(), "The download was refused (error {}).", a.status().as_u16());
    if have > 0 && a.status().as_u16() != 206 {
        // it sends all of it again
        f.set_len(0)?;
        have = 0;
    }
    let mut stream = a.bytes_stream();
    while let Some(b) = tokio::time::timeout(Duration::from_secs(60), stream.next()).await.map_err(|_| anyhow!("The download stands still."))? {
        let b = b.map_err(|e| anyhow!("The download broke off: {}.", crate::llm::plain(&e)))?;
        f.write_all(&b)?;
        have += b.len() as u64;
        if !on(have) {
            return Ok(false);
        }
    }
    ensure!(have == size, "The download broke off.");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};

    use super::*;

    /// Sends this for whatever is asked, from where it is asked; the first answer breaks off halfway.
    fn server(bytes: Vec<u8>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/a", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (n, s) in l.incoming().enumerate() {
                let mut s = s.unwrap();
                let mut from = 0;
                for line in BufReader::new(s.try_clone().unwrap()).lines().map(|l| l.unwrap()).take_while(|l| !l.is_empty()) {
                    if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
                        from = r.trim_end_matches('-').parse().unwrap();
                    }
                }
                let rest = &bytes[from..];
                write!(s, "HTTP/1.1 {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", if from > 0 { "206 Partial Content" } else { "200 OK" }, rest.len()).unwrap();
                _ = s.write_all(if n == 0 { &rest[..rest.len() / 2] } else { rest });
            }
        });
        at
    }

    #[test]
    fn a_file_has_its_known_fingerprint() {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), "abc").unwrap();
        assert_eq!(fingerprint(f.path()).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[tokio::test]
    async fn a_file_is_fetched_whole_or_not_at_all() {
        let d = tempfile::tempdir().unwrap();
        let bytes: Vec<u8> = (0..90_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        std::fs::write(d.path().join("sum"), &bytes).unwrap();
        let (sum, size) = (fingerprint(&d.path().join("sum")).unwrap(), bytes.len() as u64);
        let (web, part, at) = (reqwest::Client::builder().no_proxy().build().unwrap(), d.path().join("a.part"), server(bytes.clone()));

        // told to stop, it stops; what came stays, and the next one goes on from there
        let r = whole(|| web.get(&at), &part, size, Some(&sum), |_| false).await;
        assert_eq!(r.unwrap_err().to_string(), "Stopped.");
        let mut last = part.metadata().unwrap().len();
        assert!(last > 0 && last < size);
        whole(|| web.get(&at), &part, size, Some(&sum), |n| {
            assert!(n > last);
            last = n;
            true
        })
        .await
        .unwrap();
        assert_eq!(last, size);
        assert!(std::fs::read(&part).unwrap() == bytes);

        // another file under the same name is not taken
        let (at, part) = (server(bytes), d.path().join("b.part"));
        assert!(whole(|| web.get(&at), &part, size, Some(&"0".repeat(64)), |_| true).await.unwrap_err().is::<Damaged>());
        assert!(!part.exists());
    }

    /// Needs the internet: cargo test -p crowler-engine -- --ignored
    #[tokio::test]
    #[ignore]
    async fn the_usual_model_is_where_the_settings_say() {
        let d = tempfile::tempdir().unwrap();
        let web = reqwest::Client::new();
        let mut all = 0;
        // stops at the first piece, when both files were found and their sizes told
        let r = fetch(&web, &config::Meaning::default(), d.path(), |p| {
            all = p.all;
            false
        })
        .await;
        assert_eq!(r.unwrap_err().to_string(), "Stopped.");
        // docs/installing.md and docs/privacy.md say 360 MB
        assert_eq!(all / 1_000_000, 360);
    }
}
