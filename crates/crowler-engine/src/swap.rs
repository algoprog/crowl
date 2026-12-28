//! Puts a new version of Crowler in the place of this one. A copy of the engine does it, as a program of its own, once
//! Crowler has ended. It opens the new version, and when that does not come up, it brings back the one before.
//!
//! The new version says that it is up by writing its number into the file `up`. A version that changes the index so
//! that the one before cannot read it has to say so before it does: from then on there is no way back.

use std::io::{BufRead, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use crowler_core::{Millis, config, now, said};
use serde::{Deserialize, Serialize};

/// How long a new version may take until it is up.
const PATIENCE: Duration = Duration::from_secs(180);
const UP: &str = "up";
const OUTCOME: &str = "outcome.json";
/// Opens an app on a Mac as the user does.
const OPEN: &str = "/usr/bin/open";

#[derive(Debug, Serialize, Deserialize)]
pub struct Plan {
    pub from: String,
    pub to: String,
    /// Where it notes how it went.
    pub dir: PathBuf,
    /// The new version and the place it takes, where Crowler is one thing that can be moved.
    pub put: Option<Put>,
    /// Elsewhere: the program that installs it.
    pub run: Vec<String>,
    /// Opens the Crowler that is there then, and ends when that ends. The app says how.
    pub open: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Put {
    pub new: PathBuf,
    pub app: PathBuf,
}

/// How it went, for the Crowler that runs next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub from: String,
    pub to: String,
    pub at: Millis,
    /// Why the version before is still there, or there again.
    pub error: String,
}
pub fn outcome(dir: &Path) -> Option<Outcome> {
    serde_json::from_slice(&std::fs::read(dir.join(OUTCOME)).ok()?).ok()
}
/// The version that runs is up. Only one that was just put in its place is waited for.
pub fn up(dir: &Path, version: &str) -> Result<()> {
    if dir.is_dir() { Ok(std::fs::write(dir.join(UP), version)?) } else { Ok(()) }
}

/// What the helper program does. Its plan is the first line it is given: from a file, another program could have it
/// run something else.
pub fn run() -> Result<()> {
    #[cfg(unix)]
    let_go();
    let mut given = std::io::stdin().lock();
    let mut plan = String::new();
    given.read_line(&mut plan)?;
    let p: Plan = serde_json::from_str(&plan)?;
    // Crowler holds the other end until it has ended
    std::io::copy(&mut given, &mut std::io::sink())?;
    std::thread::sleep(Duration::from_millis(400));
    p.go(PATIENCE)
}

/// Closes what Crowler had open, which a program that it starts gets as well on Linux and on a Mac. Handed on to the new
/// version, it would keep the old one's connections open, and the files of an old AppImage in memory.
#[cfg(unix)]
fn let_go() {
    let open = std::fs::read_dir(if cfg!(target_os = "linux") { "/proc/self/fd" } else { "/dev/fd" });
    let all: Vec<i32> = open.into_iter().flatten().flatten().filter_map(|f| f.file_name().to_str()?.parse().ok()).collect();
    for n in all.into_iter().filter(|&n| n > 2) {
        // SAFETY: this program has opened nothing yet, so nothing in it relies on these
        unsafe { rustix::io::close(n) };
    }
}

impl Plan {
    fn go(&self, patience: Duration) -> Result<()> {
        _ = std::fs::remove_file(self.dir.join(UP));
        // the new version reads it when it starts
        self.note("")?;
        let done = match &self.put {
            Some(p) => p.swap(),
            None => self.install(),
        };
        if let Err(e) = done {
            self.note(&said(&e))?;
            self.open()?;
            return Err(e);
        }
        let mut new = self.open();
        if let Ok(new) = &mut new
            && self.comes_up(new, patience)
        {
            if self.by_system() {
                // it only waits for the app to end
                _ = new.kill();
            }
            if let Some(p) = &self.put {
                settle(&p.app);
            }
            return Ok(());
        }
        let Some(p) = &self.put else {
            self.note(&format!("Version {} is installed, but did not start.", self.to))?;
            bail!("{} did not start", self.to);
        };
        if let Ok(new) = &mut new {
            self.stop(new, &p.app);
        }
        p.back()?;
        self.note(&format!("Version {} did not start, so version {} is back.", self.to, self.from))?;
        self.open()?;
        bail!("{} did not start", self.to)
    }

    fn note(&self, error: &str) -> Result<()> {
        let o = Outcome { from: self.from.clone(), to: self.to.clone(), at: now(), error: error.into() };
        Ok(std::fs::write(self.dir.join(OUTCOME), serde_json::to_vec(&o)?)?)
    }

    /// Lets the system's own installer do it.
    fn install(&self) -> Result<()> {
        let s = command(&self.run)?.status().context("The new version could not be installed")?;
        if self.run[0] == "pkexec" && matches!(s.code(), Some(126 | 127)) {
            bail!("The new version was not installed, because your password was not given.");
        }
        ensure!(s.success(), "Your system did not install the new version ({}).", s.code().map_or("it was stopped".into(), |c| format!("error {c}")));
        Ok(())
    }

    /// Whether the system opens it, so that what is started here is not the app itself.
    fn by_system(&self) -> bool {
        self.open.first().is_some_and(|o| o == OPEN)
    }
    fn open(&self) -> Result<Child> {
        let mut c = command(&self.open)?;
        c.current_dir(config::home());
        // an AppImage says these of itself, and what is opened now is another one
        for n in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            c.env_remove(n);
        }
        // a group of its own, so that all of it can be told to end
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut c, 0);
        c.spawn().context("Crowler could not be opened")
    }

    fn comes_up(&self, new: &mut Child, patience: Duration) -> bool {
        let (t, mut ended) = (Instant::now(), None);
        while t.elapsed() < patience {
            if std::fs::read_to_string(self.dir.join(UP)).is_ok_and(|v| v.trim() == self.to) {
                return true;
            }
            // one that finds Crowler running already ends as well, and then the other one is up in a moment
            if ended.is_none() && !matches!(new.try_wait(), Ok(None)) {
                ended = Some(Instant::now());
            }
            if ended.is_some_and(|e| e.elapsed() > patience.min(Duration::from_secs(10))) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    /// Ends a new version that is not up: first it is asked, then it is made to.
    fn stop(&self, new: &mut Child, app: &Path) {
        #[cfg(unix)]
        for sign in ["-TERM", "-KILL"] {
            if self.by_system() {
                // all that runs out of the app
                let path: String = app.join("Contents/").to_string_lossy().chars().flat_map(|c| if c.is_alphanumeric() || "/ ".contains(c) { vec![c] } else { vec!['\\', c] }).collect();
                _ = Command::new("/usr/bin/pkill").args([sign, "-f", &format!("^{path}")]).status();
            } else {
                _ = Command::new("kill").args([sign, "--", &format!("-{}", new.id())]).stderr(Stdio::null()).status();
            }
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(8) && matches!(new.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        #[cfg(not(unix))]
        let _ = app;
        _ = new.kill();
        _ = new.wait();
    }
}

fn command(words: &[String]) -> Result<Command> {
    let (program, rest) = words.split_first().context("nothing to run")?;
    let mut c = Command::new(program);
    c.args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    Ok(c)
}

/// A place beside the app, on the same disk: from there it takes no time to come, and nothing can break off on the way.
fn beside(app: &Path) -> Result<PathBuf> {
    let name = app.file_name().and_then(|n| n.to_str()).context("Crowler’s own file has no name")?;
    Ok(app.with_file_name(format!(".{name}.new")))
}
/// Takes away what is left beside the app once the new version is up.
pub fn settle(app: &Path) {
    _ = beside(app).and_then(|p| remove(&p));
}

impl Put {
    fn swap(&self) -> Result<()> {
        let beside = beside(&self.app)?;
        shift(&self.new, &beside).context("The new version could not be put beside this one")?;
        exchange(&beside, &self.app).inspect_err(|_| _ = remove(&beside)).context("The new version could not take the place of this one")
    }
    /// The version before comes back.
    fn back(&self) -> Result<()> {
        exchange(&beside(&self.app)?, &self.app).context("The version before could not be put back")?;
        settle(&self.app);
        Ok(())
    }
}

fn remove(p: &Path) -> Result<()> {
    let r = if p.is_dir() && !p.is_symlink() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
    match r {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
/// Moves a file or a folder, also to another disk, over what is there.
fn shift(from: &Path, to: &Path) -> Result<()> {
    remove(to)?;
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            if cfg!(target_os = "macos") {
                // it keeps all that belongs to a signed app
                let s = Command::new("/usr/bin/ditto").args([from, to]).status()?;
                ensure!(s.success(), "it could not be copied");
            } else {
                std::fs::copy(from, to)?;
            }
            remove(from)
        }
        r => r.map_err(|e| anyhow!(e)),
    }
}
/// Each takes the place of the other: in one step where the disk can do that, so that Crowler is there at all times.
fn exchange(a: &Path, b: &Path) -> Result<()> {
    #[cfg(unix)]
    if rustix::fs::renameat_with(rustix::fs::CWD, a, rustix::fs::CWD, b, rustix::fs::RenameFlags::EXCHANGE).is_ok() {
        return Ok(());
    }
    let aside = a.with_extension("aside");
    remove(&aside)?;
    std::fs::rename(b, &aside)?;
    std::fs::rename(a, b).inspect_err(|_| _ = std::fs::rename(&aside, b))?;
    Ok(std::fs::rename(&aside, a)?)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const SOON: Duration = Duration::from_secs(3);

    fn script(at: &Path, does: &str) -> PathBuf {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, format!("#!/bin/sh\n{does}\n")).unwrap();
        std::fs::set_permissions(at, PermissionsExt::from_mode(0o755)).unwrap();
        at.into()
    }
    /// Crowler as one file, as on Linux: version 1 notes that it was opened, version 2 does `new`.
    fn plan(d: &Path, new: &str) -> Plan {
        let dir = d.join("updates");
        let app = script(&d.join("apps/Crowler it's 100%.AppImage"), &format!("echo \"1 $*\" >> '{}/opened'", d.display()));
        let new = script(&dir.join("Crowler-2.AppImage"), &new.replace("DIR", dir.to_str().unwrap()).replace("ALL", d.to_str().unwrap()));
        Plan { from: "1.0.0".into(), to: "2.0.0".into(), dir, open: vec![app.to_str().unwrap().into(), "--updated".into()], put: Some(Put { new, app }), run: vec![] }
    }
    /// What was opened, once something was, and what else comes in the moment after.
    fn opened(d: &Path) -> String {
        let read = || std::fs::read_to_string(d.join("opened")).unwrap_or_default();
        let t = Instant::now();
        while read().is_empty() && t.elapsed() < 10 * SOON {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        read()
    }
    fn beside(p: &Plan) -> usize {
        std::fs::read_dir(p.put.as_ref().unwrap().app.parent().unwrap()).unwrap().count()
    }
    fn text(p: &Plan) -> String {
        std::fs::read_to_string(&p.put.as_ref().unwrap().app).unwrap()
    }

    #[test]
    fn a_new_version_that_comes_up_stays() {
        let d = tempfile::tempdir().unwrap();
        let p = plan(d.path(), "echo \"2 $*\" >> 'ALL/opened'; test -z \"$APPIMAGE\" && printf 2.0.0 > 'DIR/up'; sleep 1");
        // (a busy computer takes its time to start something new)
        p.go(10 * SOON).unwrap();
        assert!(text(&p).contains("2.0.0"));
        assert_eq!((opened(d.path()).as_str(), beside(&p)), ("2 --updated\n", 1), "nothing of the version before is left");
        let o = outcome(&p.dir).unwrap();
        assert_eq!((o.from.as_str(), o.to.as_str(), o.error.as_str()), ("1.0.0", "2.0.0", ""));
        assert!(now() - o.at < 10_000);
    }

    #[test]
    fn one_that_ends_or_hangs_makes_room_for_the_version_before() {
        // it ends at once; it never comes up; what comes up is another version
        for new in ["exit 1", "sleep 60", "printf 1.5.0 > 'DIR/up'; sleep 60"] {
            let d = tempfile::tempdir().unwrap();
            let p = plan(d.path(), new);
            let t = Instant::now();
            assert!(p.go(Duration::from_secs(1)).is_err(), "{new}");
            assert!(t.elapsed() < Duration::from_secs(9), "{new}: it was told to end, and did");
            assert!(text(&p).contains("echo \"1 $*\""), "{new}");
            assert_eq!((opened(d.path()).as_str(), beside(&p)), ("1 --updated\n", 1), "{new}");
            assert_eq!(outcome(&p.dir).unwrap().error, "Version 2.0.0 did not start, so version 1.0.0 is back.");
        }
    }

    #[test]
    fn what_cannot_be_put_in_place_leaves_all_as_it_was() {
        let d = tempfile::tempdir().unwrap();
        let p = plan(d.path(), "");
        std::fs::remove_file(&p.put.as_ref().unwrap().new).unwrap();
        assert!(p.go(SOON).is_err());
        assert_eq!((opened(d.path()).as_str(), beside(&p)), ("1 --updated\n", 1));
        assert!(outcome(&p.dir).unwrap().error.starts_with("The new version could not be put beside this one"));
    }

    #[test]
    fn where_the_system_installs_it_the_app_comes_back_either_way() {
        for (code, says) in [(0, ""), (3, "Your system did not install the new version (error 3).")] {
            let d = tempfile::tempdir().unwrap();
            let mut p = plan(d.path(), "");
            let app = p.put.take().unwrap().app;
            script(&app, &format!("echo \"opened $*\" >> '{0}/opened'; printf 2.0.0 > '{0}/updates/up'", d.path().display()));
            p.run = vec![script(&d.path().join("setup"), &format!("test \"$1\" = /S && exit {code}")).to_str().unwrap().into(), "/S".into()];
            assert_eq!(p.go(10 * SOON).is_ok(), code == 0);
            assert_eq!(opened(d.path()), "opened --updated\n");
            assert_eq!(outcome(&p.dir).unwrap().error, says);
        }
    }
}
