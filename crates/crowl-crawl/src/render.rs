//! Pages that are empty until their own code has run, and pictures of pages as a visitor sees them. Two ways:
//! Obscura, a small headless browser the user may fetch, and a hidden window of the app.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use url::Url;

use crate::Rendered;
use crate::net::Trouble;

/// Something to fetch from the internet, when the user wants it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Download {
    pub url: String,
    /// The file's name: "obscura-aarch64-macos.tar.gz". A .tar.gz, or a .zip on Windows.
    pub name: String,
    pub version: String,
    pub size: u64,
    pub sha256: String,
    /// The program in it.
    pub program: String,
    pub license: String,
}

impl Download {
    /// Puts the program into the folder `dir`, in place of an older one.
    pub fn unpack(&self, packed: &Path, dir: &Path) -> Result<()> {
        let new = dir.with_extension("new");
        _ = std::fs::remove_dir_all(&new);
        std::fs::create_dir_all(&new)?;
        let keep = |name: &Path, from: &mut dyn Read| -> Result<()> {
            // only the last part of a name counts, so nothing lands elsewhere; the second program in it, which reads
            // many pages at once, is not needed
            let Some(name) = name.file_name().and_then(|n| n.to_str()).filter(|n| !n.contains("worker")) else { return Ok(()) };
            let to = new.join(name);
            std::io::copy(&mut from.take(1 << 30), &mut File::create(&to)?)?;
            #[cfg(unix)]
            if name == self.program {
                std::fs::set_permissions(&to, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            }
            Ok(())
        };
        let f = File::open(packed)?;
        if self.name.ends_with(".zip") {
            let mut all = zip::ZipArchive::new(f)?;
            for i in 0..all.len() {
                let mut one = all.by_index(i)?;
                if one.is_file() {
                    let name = PathBuf::from(one.name()?.into_owned());
                    keep(&name, &mut one)?;
                }
            }
        } else {
            for one in tar::Archive::new(flate2::read::GzDecoder::new(f)).entries()? {
                let mut one = one?;
                if one.header().entry_type().is_file() {
                    let name = one.path()?.into_owned();
                    keep(&name, &mut one)?;
                }
            }
        }
        ensure!(new.join(&self.program).is_file(), "There is no {} in {}.", self.program, self.name);
        _ = std::fs::remove_dir_all(dir);
        std::fs::rename(&new, dir)?;
        Ok(())
    }
}

/// The SHA-256 of a file, as it is published.
pub fn fingerprint(file: &Path) -> Result<String> {
    let mut sum = Sha256::new();
    std::io::copy(&mut File::open(file)?, &mut sum)?;
    Ok(sum.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Obscura for a kind of computer, such as "macos" and "aarch64"; none where there is no ready one. Always the plain
/// build: the others disguise themselves as another browser, which Crowl does not do. The version is fixed here with
/// its fingerprint, so what is fetched is what was tried with this version of Crowl.
pub fn obscura_for(system: &str, chip: &str) -> Option<Download> {
    let (name, size, sha256) = match (system, chip) {
        ("macos", "aarch64") => ("obscura-aarch64-macos.tar.gz", 68_043_151, "4b3dbc9326c935954c6e7f7f119d5e0919b7e9c8647e713f415b87bd036813ca"),
        ("macos", "x86_64") => ("obscura-x86_64-macos.tar.gz", 70_265_972, "0d5a69b6a6cdecb3632df354962fe539f51640b8e0b8f79476a9134ceab817ef"),
        ("linux", "x86_64") => ("obscura-x86_64-linux.tar.gz", 72_493_499, "c96b3997f6a9993b113d3f680d4c0799583dace51bc6329803b34d9ec9c71b25"),
        ("linux", "aarch64") => ("obscura-aarch64-linux.tar.gz", 70_372_192, "ef709abd0ebe8f1c777c8bf6b143420a9469a4982e3426f3eb626adcf029a527"),
        // Windows on Arm runs programs made for x86_64
        ("windows", "x86_64" | "aarch64") => ("obscura-x86_64-windows.zip", 72_908_826, "3f0b770e5eee4aa2f3de8c0fff871cab47f5ec3c315312f7659b420acc9554e9"),
        _ => return None,
    };
    let version = "0.2.9";
    Some(Download {
        url: format!("https://github.com/h4ckf0r0day/obscura/releases/download/v{version}/{name}"),
        name: name.into(),
        version: version.into(),
        size,
        sha256: sha256.into(),
        program: if system == "windows" { "obscura.exe" } else { "obscura" }.into(),
        license: "Apache-2.0".into(),
    })
}
/// Obscura for this computer.
pub fn obscura_release() -> Option<Download> {
    obscura_for(std::env::consts::OS, std::env::consts::ARCH)
}

const TOLD: &str = "JSON.stringify([location.href, document.documentElement.outerHTML])";
/// The most HTML taken from it.
const MOST: u64 = 40 << 20;

/// Opens one page in Obscura. It gets the address and Crowl's name, never a cookie; it refuses local addresses
/// itself unless `local`. "load" is waited for, and then up to 5 seconds until the page is quiet: with
/// "networkidle0" pages that never stop talking to their server fail as a whole.
pub async fn obscura(program: &Path, u: &Url, agent: &str, picture: bool, local: bool, timeout: Duration) -> Result<Rendered, Trouble> {
    let fault = |_| Trouble::Tool("The page could not be opened with its own code running (Obscura).".into());
    let dir = tempfile::tempdir().map_err(|e| fault(e.to_string()))?;
    let shot = dir.path().join("page.png");
    let mut c = tokio::process::Command::new(program);
    c.arg("--user-agent").arg(agent);
    if local {
        c.arg("--allow-private-network");
    }
    c.arg("fetch").arg(u.as_str()).args(["--eval", TOLD, "--quiet", "--timeout", &timeout.as_secs().max(1).to_string()]);
    if picture {
        c.arg("--screenshot").arg(&shot);
    }
    // it learns nothing of the user's surroundings, and leaves nothing behind
    c.env_clear().current_dir(dir.path());
    for k in ["PATH", "SystemRoot", "SYSTEMROOT", "windir", "LD_LIBRARY_PATH"] {
        if let Some(v) = std::env::var_os(k) {
            c.env(k, v);
        }
    }
    for k in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TMPDIR", "TEMP", "TMP", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        c.env(k, dir.path());
    }
    c.envs([("OBSCURA_TIMEZONE", "UTC"), ("OBSCURA_SHOT_W", "1280"), ("OBSCURA_SHOT_H", "960")]);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // no console window
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = c.spawn().map_err(|_| Trouble::Tool("Obscura could not be started. Fetch it again in Settings.".into()))?;
    let mut out = vec![];
    let mut pipe = child.stdout.take().ok_or_else(|| fault(String::new()))?.take(MOST);
    let run = async {
        pipe.read_to_end(&mut out).await.ok();
        child.wait().await
    };
    let ended = tokio::time::timeout(timeout + Duration::from_secs(10), run).await.map_err(|_| Trouble::Slow)?;
    if !ended.is_ok_and(|s| s.success()) {
        return Err(fault(String::new()));
    }
    // with a picture the answer is wrapped: {"evaluation": "..."}
    let told: Value = serde_json::from_slice(&out).map_err(|e| fault(e.to_string()))?;
    let told = match told.get("evaluation").and_then(Value::as_str) {
        Some(s) => serde_json::from_str(s).map_err(|e| fault(e.to_string()))?,
        None => told,
    };
    let (Some(at), Some(html)) = (told[0].as_str().and_then(|a| Url::parse(a).ok()), told[1].as_str()) else { return Err(fault(String::new())) };
    Ok(Rendered { html: html.to_string(), address: at, picture: if picture { std::fs::read(&shot).ok() } else { None } })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The computers there is an Obscura for.
    const COMPUTERS: [(&str, &str); 6] = [("macos", "aarch64"), ("macos", "x86_64"), ("linux", "x86_64"), ("linux", "aarch64"), ("windows", "x86_64"), ("windows", "aarch64")];

    #[test]
    fn a_file_has_its_known_fingerprint() {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), "abc").unwrap();
        assert_eq!(fingerprint(f.path()).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn only_the_program_is_taken_out_of_a_download() {
        let files = [("obscura-0/obscura", "program"), ("obscura-0/obscura-worker", "second"), ("../../outside", "away"), ("obscura-0/obscura.exe", "program")];
        let d = tempfile::tempdir().unwrap();
        for (system, chip) in COMPUTERS {
            let o = obscura_for(system, chip).unwrap();
            assert!(o.url.ends_with(&o.name) && o.sha256.len() == 64 && !o.name.contains("stealth"));
            let packed = d.path().join(&o.name);
            let f = File::create(&packed).unwrap();
            if o.name.ends_with(".zip") {
                let mut z = zip::ZipWriter::new(f);
                for (name, text) in files {
                    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                    std::io::Write::write_all(&mut z, text.as_bytes()).unwrap();
                }
                z.finish().unwrap();
            } else {
                let mut t = tar::Builder::new(flate2::write::GzEncoder::new(f, Default::default()));
                for (name, text) in files {
                    let mut h = tar::Header::new_gnu();
                    // as a wicked one would: the builder itself refuses such a name
                    h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
                    h.set_size(text.len() as u64);
                    h.set_cksum();
                    t.append(&h, text.as_bytes()).unwrap();
                }
                t.into_inner().unwrap().finish().unwrap();
            }
            // twice: the new one takes the place of the old
            for _ in 0..2 {
                o.unpack(&packed, &d.path().join("tools/obscura")).unwrap();
            }
            assert_eq!(std::fs::read_to_string(d.path().join("tools/obscura").join(&o.program)).unwrap(), "program");
            assert!(!d.path().join("tools/obscura/obscura-worker").exists() && !d.path().join("outside").exists() && !d.path().parent().unwrap().join("outside").exists());
            #[cfg(unix)]
            if system != "windows" {
                let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(d.path().join("tools/obscura/obscura")).unwrap().permissions());
                assert_eq!(mode & 0o111, 0o111);
            }
        }
        // something else under its name
        std::fs::write(d.path().join("other"), "no archive").unwrap();
        assert!(obscura_for("linux", "x86_64").unwrap().unpack(&d.path().join("other"), &d.path().join("tools/obscura")).is_err());
        assert!(d.path().join("tools/obscura").is_dir());
    }

    /// Needs the internet: cargo test -p crowl-crawl -- --ignored
    #[tokio::test]
    #[ignore]
    async fn obscura_is_where_crowl_says() {
        for (system, chip) in COMPUTERS {
            let o = obscura_for(system, chip).unwrap();
            let a = reqwest::Client::new().head(&o.url).send().await.unwrap();
            assert_eq!((a.status().as_u16(), a.headers()["content-length"].to_str().unwrap()), (200, o.size.to_string().as_str()), "{}", o.name);
        }
    }
}
