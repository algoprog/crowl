//! Crowler's engine: one program that keeps the index up to date and answers the window, the command line and other
//! programs on this computer.

mod alike;
mod answer;
mod api;
mod assistants;
mod background;
mod batch;
mod before;
mod cli;
mod collections;
mod connect;
mod engine;
mod frames;
mod grep;
mod guests;
mod host;
mod intake;
mod jsonc;
mod keys;
mod labels;
mod lines;
mod llm;
mod mail;
mod mcp;
mod meaning;
mod models;
mod naget;
mod offline;
mod open;
mod pages;
mod pictures;
mod private;
mod swap;
mod versions;
mod web;
mod work;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use crowler_core::config;
use serde_json::json;

fn main() -> ExitCode {
    // it is its own helper for files that may be hostile, and for the meaning model
    crowler_files::serve_if_asked();
    if std::env::args().nth(1).as_deref() == Some(meaning::ASKED) {
        return if meaning::work().is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_env("CROWLER_LOG").unwrap_or_else(|_| "warn".into())).with_writer(std::io::stderr).init();
    let mut a: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // what stands behind “grep” is for it alone
    let (as_rg, behind) = (grep::as_rg(), if a.first().is_some_and(|w| w == "--data") { 2 } else { 0 });
    if as_rg {
        return grep::run(&home(), a, true);
    }
    if a.get(behind).is_some_and(|w| w == "grep") {
        let given = a.split_off(behind + 1);
        return grep::run(&take(&mut a, "--data").map_or_else(home, |d| config::expand(&d)), given, false);
    }
    let (dir, came) = match take(&mut a, "--data") {
        Some(d) => (config::expand(&d), Ok(())),
        None => (home(), before::take_over(&home())),
    };
    let r = match a.first().map(String::as_str) {
        // before the app opens anything in that folder
        Some("take-over") => came,
        _ if came.is_err() => came,
        Some("serve") => {
            let app = take(&mut a, "--app");
            let said = |what: &str| a.iter().any(|x| x == what);
            serve(&dir, said("--with-parent"), engine::Start { waiting: said("--waiting"), windows: said("--with-windows"), app })
        }
        Some("swap") => swap::run(),
        Some("mcp") => mcp::run(&dir),
        _ => cli::run(&dir, a),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Takes `--name value` out of the arguments.
pub fn take(a: &mut Vec<String>, name: &str) -> Option<String> {
    let i = a.iter().position(|x| x == name)?;
    a.remove(i);
    (i < a.len()).then(|| a.remove(i))
}

/// Where Crowler keeps what it knows: the same folder the app uses.
fn home() -> PathBuf {
    let var = |n: &str| std::env::var_os(n).map(PathBuf::from).filter(|p| p.is_absolute());
    if cfg!(target_os = "macos") {
        config::home().join("Library/Application Support/Crowler")
    } else if cfg!(windows) {
        var("APPDATA").unwrap_or_else(|| config::home().join("AppData/Roaming")).join("Crowler")
    } else {
        var("XDG_CONFIG_HOME").unwrap_or_else(|| config::home().join(".config")).join("Crowler")
    }
}

/// Free room on the disk a folder is on, in bytes.
pub fn disk_free(dir: &Path) -> Option<u64> {
    let mut at = dir;
    while !at.exists() {
        at = at.parent()?;
    }
    fs4::available_space(at).ok()
}

/// Each part of an index is a file that stays open, and an index has more of them the larger it is. At first a program
/// may only have a few hundred open, on macOS 256.
#[cfg(unix)]
fn may_open_many() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let now = getrlimit(Resource::Nofile);
    // macOS says that there is no end to it, and yet refuses more than this
    let most = now.maximum.unwrap_or(u64::MAX).min(10_240);
    if now.current.is_some_and(|n| n < most) && let Err(e) = setrlimit(Resource::Nofile, Rlimit { current: Some(most), maximum: now.maximum }) {
        tracing::warn!("no more than {:?} files can be open: {e}", now.current);
    }
}

/// Runs until it is told to stop, or (with `--with-parent`) until the program that started it ends.
fn serve(dir: &Path, with_parent: bool, how: engine::Start) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("{} cannot be used", dir.display()))?;
    #[cfg(unix)]
    may_open_many();
    let lock = std::fs::File::create(dir.join("engine.lock"))?;
    if lock.try_lock().is_err() {
        bail!("Crowler is already running.");
    }
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(3).max_blocking_threads(24).enable_all().build()?;
    let e = engine::Engine::start(dir, rt.handle().clone(), how)?;
    connect::keep(dir, e.ix.config().assistants.on);
    if dir == home() {
        connect::renamed(&connect::Homes::here(), dir);
    }
    let (token, word) = (secret()?, secret()?);
    let door = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let port = door.local_addr()?.port();
    let app = api::router(e.clone(), &token, &word, port);
    // the first opens everything, for Crowler's own window and the user's scripts; with the second an app gets a key
    // to an index of its own, and nothing else
    let files = [dir.join("engine.json"), dir.join("connect.json")];
    write_private(&files[0], &json!({"port": port, "token": token, "pid": std::process::id()}).to_string())?;
    write_private(&files[1], &json!({"port": port, "word": word, "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION")}).to_string())?;
    // the program that started this reads where to ask from the first line
    println!("{}", json!({"port": port, "token": token}));
    if with_parent {
        let e = e.clone();
        std::thread::spawn(move || {
            let mut b = [0; 64];
            let mut i = std::io::stdin().lock();
            while i.read(&mut b).is_ok_and(|n| n > 0) {}
            e.ending.now();
        });
    }
    let ended = {
        let e = e.clone();
        async move {
            let mut term = Ended::new();
            while !e.ending.is() && !term.is().await {}
        }
    };
    rt.block_on(async {
        tokio::select! {
            r = async { axum::serve(door, app).await } => r.map_err(anyhow::Error::from),
            () = ended => Ok(()),
        }
    })?;
    e.stop();
    for f in &files {
        _ = std::fs::remove_file(f);
    }
    // readers finish the item they are at; whatever still runs then is cut off, which the store survives
    rt.shutdown_timeout(Duration::from_secs(3));
    Ok(())
}

/// Hears when the system asks it to end.
struct Ended {
    #[cfg(unix)]
    term: Option<tokio::signal::unix::Signal>,
}
impl Ended {
    fn new() -> Ended {
        Ended {
            #[cfg(unix)]
            term: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok(),
        }
    }
    /// Waits a moment, and says whether it was asked in that time.
    async fn is(&mut self) -> bool {
        #[cfg(unix)]
        if let Some(t) = &mut self.term {
            return tokio::select! {
                _ = t.recv() => true,
                _ = tokio::signal::ctrl_c() => true,
                () = tokio::time::sleep(Duration::from_millis(200)) => false,
            };
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => true,
            () = tokio::time::sleep(Duration::from_millis(200)) => false,
        }
    }
}

fn secret() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| anyhow::anyhow!("the system gave no random numbers"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}
/// Whether this is the secret. Compared whole, so that the time taken says nothing. An empty one opens nothing.
fn same(secret: &str, given: &str) -> bool {
    !secret.is_empty() && secret.len() == given.len() && secret.bytes().zip(given.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
}

/// Writes a file only its owner can read.
fn write_private(p: &Path, s: &str) -> Result<()> {
    _ = std::fs::remove_file(p);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    Ok(std::io::Write::write_all(&mut o.open(p)?, s.as_bytes())?)
}
