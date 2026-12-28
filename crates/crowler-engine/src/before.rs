//! Until version 0.3.0 Crowler was called Crowl. What that one kept comes along: its folder with the index and the
//! settings, its keys, and its entries in the files of AI assistants.

use std::path::Path;

use anyhow::{Context, Result, ensure};

/// The name of the folder, and of the place in the keychain.
pub const CROWL: &str = "Crowl";
/// The name of the command, and of the entry in an assistant's file.
pub const COMMAND: &str = "crowl";

/// Moves the folder of Crowl to where Crowler keeps its things, when Crowler has none yet. A link stays in its place, for
/// assistants and other programs that go by the old one.
pub fn take_over(dir: &Path) -> Result<()> {
    let old = dir.with_file_name(CROWL);
    let real = |p: &Path| p.canonicalize().ok();
    if !old.is_dir() || real(&old) == real(dir) {
        return Ok(());
    }
    // the app's own folder is made before any of its code runs, with nothing in it
    if dir.exists() && std::fs::remove_dir(dir).is_err() {
        return Ok(());
    }
    // one that still runs would go on writing there
    let lock = std::fs::File::create(old.join("engine.lock"))?;
    ensure!(lock.try_lock().is_ok(), "Crowl is called Crowler now, and the old one is still running. Quit Crowl, then open Crowler again: all that it has found comes along.");
    drop(lock);
    std::fs::rename(&old, dir).with_context(|| format!("What Crowl has kept could not be moved to {}", dir.display()))?;
    if let Err(e) = link(dir, &old) {
        tracing::warn!("programs that know Crowler by its old name do not find it: {e}");
    }
    Ok(())
}

#[cfg(unix)]
fn link(to: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}
/// Windows lets every user make a junction, but not a link.
#[cfg(windows)]
fn link(to: &Path, at: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([at, to]).creation_flags(NO_WINDOW).output()?;
    if made.status.success() { Ok(()) } else { Err(std::io::Error::other(String::from_utf8_lossy(&made.stderr).trim().to_string())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_crowl_kept_comes_along_once() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (d.path().join("Crowl"), d.path().join("Crowler"));
        let read = |p: &Path| std::fs::read_to_string(p.join("settings.json")).unwrap_or_default();
        // nothing was there
        take_over(&new).unwrap();
        assert!(!new.exists() && !old.exists());
        std::fs::create_dir(&old).unwrap();
        std::fs::write(old.join("settings.json"), "theirs").unwrap();
        // it still runs
        let runs = std::fs::File::create(old.join("engine.lock")).unwrap();
        runs.lock().unwrap();
        assert!(take_over(&new).unwrap_err().to_string().contains("Quit Crowl") && read(&old) == "theirs");
        drop(runs);
        // also when the app's folder is there already
        std::fs::create_dir_all(&new).unwrap();
        take_over(&new).unwrap();
        assert_eq!((read(&new).as_str(), read(&old).as_str()), ("theirs", "theirs"), "it is found at both places");
        assert!(!new.is_symlink());
        // from then on there is nothing to do
        std::fs::write(new.join("settings.json"), "ours").unwrap();
        take_over(&new).unwrap();
        assert_eq!((read(&new).as_str(), read(&old).as_str()), ("ours", "ours"));
    }

    #[test]
    fn crowler_that_has_things_of_its_own_keeps_them() {
        let d = tempfile::tempdir().unwrap();
        let (old, new) = (d.path().join("Crowl"), d.path().join("Crowler"));
        for (at, whose) in [(&old, "theirs"), (&new, "ours")] {
            std::fs::create_dir(at).unwrap();
            std::fs::write(at.join("settings.json"), whose).unwrap();
        }
        take_over(&new).unwrap();
        assert_eq!([&old, &new].map(|p| std::fs::read_to_string(p.join("settings.json")).unwrap()), ["theirs", "ours"]);
    }
}
