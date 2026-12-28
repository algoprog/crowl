//! `crowler grep`: finds lines in files as ripgrep does. It looks itself, with the rights of whoever calls it, whether
//! Crowler runs or not. What it learns lies beside the index, and assistants that grep with Crowler learn from the same.
//! Called by the name `rg` it stands in for ripgrep: what it does not know, it hands on to the real one.

use std::ffi::OsString;
use std::io::{BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crowler_core::config::Config;
use crowler_grep::{Asked, Greps, HELP, Said, Show};

/// What was learned is kept here, in Crowler's folder.
pub const FILE: &str = "grep.db";
/// The ripgrep whose answers it gives.
const AS: &str = "15.2.0";
/// Two that stand in for ripgrep do not hand on to each other.
const HANDED_ON: &str = "CROWLER_HANDED_ON";
const WRONG: u8 = 2;

/// Whether this program was called by the name of ripgrep.
pub fn as_rg() -> bool {
    std::env::args_os().next().is_some_and(|own| Path::new(&own).file_stem().is_some_and(|n| n == "rg"))
}

pub fn run(dir: &Path, given: Vec<String>, as_rg: bool) -> ExitCode {
    let all = if as_rg { [set(&given), given.clone()].concat() } else { given.clone() };
    let mut a = match Asked::read(all, as_rg) {
        Ok(Said::Grep(a)) => *a,
        Ok(Said::Help) => return show(HELP),
        Ok(Said::Kinds) => return show(crowler_grep::kinds().trim_end()),
        Ok(Said::Version) if as_rg => return show(&format!("ripgrep {AS}\n\nCrowler {} stands in for it here.", env!("CARGO_PKG_VERSION"))),
        Ok(Said::Version) => return show(&format!("crowler {}", env!("CARGO_PKG_VERSION"))),
        Err(e) => return give_up(&e, &given, as_rg),
    };
    let handed_in = |p: &PathBuf| p.as_os_str() == "-";
    if a.paths.len() > 1 && a.paths.iter().any(handed_in) {
        return give_up(&anyhow::anyhow!("“-” stands for what is handed in, and goes without other places to look."), &given, as_rg);
    }
    let out = std::io::stdout();
    let seen = out.is_terminal();
    // for eyes, names stand above and lines have numbers, as in ripgrep
    let plain = std::env::var_os("NO_COLOR").is_some_and(|c| !c.is_empty()) || std::env::var_os("TERM").is_some_and(|t| t == "dumb");
    a.color.get_or_insert(seen && !plain);
    a.heading.get_or_insert(seen);
    if seen {
        a.numbers.get_or_insert(true);
    }
    let mut out = BufWriter::with_capacity(1 << 16, out.lock());
    let mut put = |pieces: [&[u8]; 2]| {
        let r = pieces.iter().try_for_each(|p| out.write_all(p));
        r.and_then(|()| if seen { out.flush() } else { Ok(()) }).is_ok()
    };
    let config = Config::load(&dir.join("settings.json")).unwrap_or_default().grep;
    let r = if a.paths.is_empty() && a.show != Show::All && something_is_handed_in() || a.paths.iter().any(handed_in) {
        Greps::new(None, 0).handed(&a, std::io::stdin().lock(), &mut |b| put([b, b""]))
    } else {
        let greps = Greps::new(config.remember.then(|| dir.join(FILE)).as_deref(), config.most_mb << 20);
        std::env::current_dir().map_err(Into::into).and_then(|here| greps.grep(&a, &here, None, &mut |p| put([p.between.as_bytes(), p.text])))
    };
    // (whoever wants no more has closed it)
    _ = out.flush();
    match r {
        Ok(done) => {
            if !a.hush {
                done.wrong.iter().for_each(|w| eprintln!("{}{w}", if as_rg { "rg: " } else { "" }));
            }
            if done.away > 0 && !as_rg {
                eprintln!("{} files are only in the cloud. They were not looked at.", done.away);
            }
            if let Some(h) = a.hint().filter(|_| !done.found && !as_rg) {
                eprintln!("{h}");
            }
            ExitCode::from(done.code(a.show) as u8)
        }
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::from(WRONG)
        }
    }
}

fn show(text: &str) -> ExitCode {
    _ = writeln!(std::io::stdout(), "{text}");
    ExitCode::SUCCESS
}

/// Whether there is something at the entrance, as in `git log | crowler grep ferry`. ripgrep tells it in this way too.
fn something_is_handed_in() -> bool {
    #[cfg(unix)]
    {
        use rustix::fs::{FileType, fstat};
        let kind = fstat(std::io::stdin()).map(|s| FileType::from_raw_mode(s.st_mode));
        kind.is_ok_and(|k| matches!(k, FileType::RegularFile | FileType::Fifo | FileType::Socket))
    }
    #[cfg(windows)]
    {
        winapi_util::file::typ(winapi_util::HandleRef::stdin()).is_ok_and(|t| t.is_disk() || t.is_pipe())
    }
}

/// What the file of settings for ripgrep says, if there is one.
fn set(given: &[String]) -> Vec<String> {
    if given.iter().any(|a| a == "--no-config") {
        return vec![];
    }
    let file = std::env::var_os("RIPGREP_CONFIG_PATH").filter(|p| !p.is_empty()).and_then(|p| std::fs::read_to_string(p).ok());
    file.unwrap_or_default().lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

/// The first ripgrep on the way that is not this program.
fn real_one() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?.canonicalize().ok()?;
    let there = |d: PathBuf| Some(d.join(format!("rg{}", std::env::consts::EXE_SUFFIX))).filter(|p| p.canonicalize().is_ok_and(|p| p != own && p.is_file()));
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(there).filter(|_| std::env::var_os(HANDED_ON).is_none())
}
/// It cannot do what is asked. The real ripgrep may.
fn give_up(why: &anyhow::Error, given: &[String], as_rg: bool) -> ExitCode {
    match real_one().filter(|_| as_rg) {
        Some(rg) => hand_on(&rg, given),
        None => {
            eprintln!("{why:#}");
            ExitCode::from(WRONG)
        }
    }
}
fn hand_on(rg: &Path, given: &[String]) -> ExitCode {
    let mut c = Command::new(rg);
    c.args(given.iter().map(OsString::from)).env(HANDED_ON, "1");
    #[cfg(unix)]
    let e = std::os::unix::process::CommandExt::exec(&mut c);
    #[cfg(not(unix))]
    let e = match c.status() {
        Ok(s) => return ExitCode::from(s.code().unwrap_or(2) as u8),
        Err(e) => e,
    };
    eprintln!("{}: {e}", rg.display());
    ExitCode::from(WRONG)
}
