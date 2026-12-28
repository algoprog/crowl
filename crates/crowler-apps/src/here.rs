//! Where apps keep their files on this computer, and whether they may be read.
//!
//! Every reader gets its places from a `Here`, so that tests and `--fixture` can point all of them at a made-up home.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use crowler_core::source::Access;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    pub fn now() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// A home folder, and the system it belongs to.
#[derive(Clone, Debug)]
pub struct Here {
    pub home: PathBuf,
    pub os: Os,
    /// A made-up home: nothing outside it is looked at.
    pub made_up: bool,
}

impl Here {
    pub fn real() -> Here {
        Here { home: crowler_core::config::home(), os: Os::now(), made_up: false }
    }

    pub fn made_up(home: impl Into<PathBuf>, os: Os) -> Here {
        Here { home: home.into(), os, made_up: true }
    }

    /// Where programs keep their data: "Application Support", "AppData\Roaming" or "~/.config".
    pub fn data(&self) -> PathBuf {
        match self.os {
            Os::Mac => self.home.join("Library/Application Support"),
            Os::Windows => self.env("APPDATA").unwrap_or_else(|| self.home.join("AppData/Roaming")),
            Os::Linux => self.env("XDG_CONFIG_HOME").unwrap_or_else(|| self.home.join(".config")),
        }
    }

    /// As `data`, for what stays on this computer: "AppData\Local" or "~/.local/share".
    pub fn local(&self) -> PathBuf {
        match self.os {
            Os::Mac => self.data(),
            Os::Windows => self.env("LOCALAPPDATA").unwrap_or_else(|| self.home.join("AppData/Local")),
            Os::Linux => self.env("XDG_DATA_HOME").unwrap_or_else(|| self.home.join(".local/share")),
        }
    }

    /// A folder named by an environment variable, unless the home is made up.
    pub fn env(&self, name: &str) -> Option<PathBuf> {
        if self.made_up {
            return None;
        }
        std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
    }

    /// "~/x", "%APPDATA%/x" and "%LOCALAPPDATA%/x" as full paths.
    pub fn path(&self, written: &str) -> PathBuf {
        let rest = |s: &str| s.trim_start_matches(['/', '\\']).to_string();
        if let Some(r) = written.strip_prefix("%APPDATA%") {
            return self.data().join(rest(r));
        }
        if let Some(r) = written.strip_prefix("%LOCALAPPDATA%") {
            return self.local().join(rest(r));
        }
        match written.strip_prefix('~') {
            Some(r) if r.is_empty() || r.starts_with(['/', '\\']) => self.home.join(rest(r)),
            _ => PathBuf::from(written),
        }
    }

    /// "/Users/me/code/x" as "~/code/x".
    pub fn shown(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(p) if p.as_os_str().is_empty() => "~".into(),
            Ok(p) => format!("~/{}", p.to_string_lossy().replace('\\', "/")),
            Err(_) => folder.to_string_lossy().into_owned(),
        }
    }

    /// The files and folders a pattern stands for ("~/x/*/y.db"), in order of name. Letters match in either case.
    pub fn find(&self, pattern: &str) -> Vec<PathBuf> {
        // the home folder's own name may hold a character that means something in a pattern
        let full = self.path(pattern);
        let Ok(below) = full.strip_prefix(&self.home) else {
            return if self.made_up { vec![] } else { matching(&full.to_string_lossy()) };
        };
        matching(&format!("{}{}{}", glob::Pattern::escape(&self.home.to_string_lossy()), std::path::MAIN_SEPARATOR, either_case(&below.to_string_lossy())))
    }

    /// An app that is on this Mac, by the name of its bundle ("Things3.app"). It asks nothing of the user.
    pub fn app(&self, bundle: &str) -> Option<PathBuf> {
        if self.os != Os::Mac {
            return None;
        }
        let mut places = vec![self.home.join("Applications")];
        if !self.made_up {
            places.extend(["/Applications", "/System/Applications", "/Applications/Utilities"].map(PathBuf::from));
        }
        places.into_iter().map(|p| p.join(bundle)).find(|p| p.exists())
    }

    /// Whether macOS keeps this place from apps without Full Disk Access (or asks the user about each).
    pub fn guarded(&self, p: &Path) -> bool {
        if self.os != Os::Mac {
            return false;
        }
        const GUARDED: [&str; 11] = [
            "Library/Messages",
            "Library/Mail",
            "Library/Safari",
            "Library/Calendars",
            "Library/Reminders",
            "Library/Containers",
            "Library/Group Containers",
            "Library/Application Support/AddressBook",
            "Library/Application Support/CallHistoryDB",
            "Library/Metadata/CoreSpotlight",
            "Pictures/Photos Library.photoslibrary",
        ];
        p.strip_prefix(&self.home).is_ok_and(|p| GUARDED.iter().any(|g| p.starts_with(g)))
    }

    /// Whether macOS lets Crowler read other apps' files. Found out by opening (not reading) a file that is always
    /// there and always guarded, because asking for an app's own files would put a question on the user's screen.
    pub fn full_disk(&self) -> bool {
        if self.os != Os::Mac {
            return true;
        }
        match fs::File::open(self.home.join("Library/Application Support/com.apple.TCC/TCC.db")) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
        }
    }

    /// The usual answer to "can this be read?": the app's files are looked for only when macOS allows it, and until then
    /// the app itself (`apps`: names of bundles; empty for one that every Mac has) says whether there is something to allow.
    pub fn access(&self, places: &[String], apps: &[&str]) -> Access {
        if places.iter().any(|p| self.guarded(&self.path(p))) && !self.full_disk() {
            return if apps.is_empty() || apps.iter().any(|a| self.app(a).is_some()) { needs_full_disk() } else { Access::Absent };
        }
        if places.iter().any(|p| !self.find(p).is_empty()) { Access::Ready } else { Access::Absent }
    }
}

/// Linux tells "Slack" from "slack", and `glob` asks it for each name of a pattern that has no sign in it. With a letter
/// in brackets it looks through the folder instead, and lets either case pass.
fn either_case(pattern: &str) -> String {
    let one = |name: &str| match name.find(|c: char| c.is_ascii_alphabetic()) {
        Some(i) if !name.contains(['*', '?', '[']) => format!("{}[{}]{}", &name[..i], &name[i..=i], &name[i + 1..]),
        _ => name.to_string(),
    };
    if cfg!(target_os = "linux") { pattern.split('/').map(one).collect::<Vec<_>>().join("/") } else { pattern.into() }
}

fn matching(pattern: &str) -> Vec<PathBuf> {
    let how = glob::MatchOptions { case_sensitive: false, require_literal_separator: true, require_literal_leading_dot: false };
    glob::glob_with(pattern, how).map(|found| found.flatten().collect()).unwrap_or_default()
}

pub fn needs_full_disk() -> Access {
    Access::Needs {
        what: "Full Disk Access".into(),
        how: "Open System Settings, Privacy & Security, Full Disk Access, and switch on Crowler. Then start Crowler again.".into(),
        settings: Some("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles".into()),
    }
}

/// Size and time of last change, as a short mark: while it stays the same, so did the file. Empty when it is not there.
pub fn stamp(file: &Path) -> String {
    match fs::metadata(file) {
        Ok(m) => format!("{:x}.{:x}", m.len(), changed(&m)),
        Err(_) => String::new(),
    }
}

/// When a file was last changed, in milliseconds.
pub fn changed(m: &fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

/// A file with another ending added: "x.db" and "-wal".
pub fn beside(file: &Path, ending: &str) -> PathBuf {
    let mut p = file.as_os_str().to_owned();
    p.push(ending);
    PathBuf::from(p)
}

/// The newest of some files, by when they last changed (a database's latest changes may be beside it).
pub fn newest(files: Vec<PathBuf>) -> Option<PathBuf> {
    files.into_iter().max_by_key(|f| [f.clone(), beside(f, "-wal")].iter().filter_map(|f| fs::metadata(f).ok()).map(|m| changed(&m)).max())
}

/// "file:///Users/me/a%20b" as a path. Other addresses (a folder on another computer) give none.
pub fn from_file_url(address: &str) -> Option<String> {
    let rest = address.strip_prefix("file://")?;
    let path = percent_encoding::percent_decode_str(rest.strip_prefix("localhost").unwrap_or(rest)).decode_utf8_lossy().into_owned();
    // "/c:/Users/me" on Windows
    let b = path.as_bytes();
    if b.len() > 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        return Some(path[1..].to_string());
    }
    path.starts_with('/').then_some(path)
}

/// Whether a path is that of something in a folder.
pub fn inside(path: &str, folder: &Path) -> bool {
    let p = Path::new(path);
    p.starts_with(folder) && !p.components().any(|c| c == Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_files_by_pattern_in_a_home_with_an_odd_name() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("me [work]");
        fs::create_dir_all(home.join("Library/Application Support/Zed/a b")).unwrap();
        fs::write(home.join("Library/Application Support/Zed/a b/x.db"), "1").unwrap();
        let here = Here::made_up(&home, Os::Mac);
        assert_eq!(here.find("~/Library/Application Support/zed/*/x.db").len(), 1);
        assert_eq!(here.find("%APPDATA%/Zed/*/x.db").len(), 1);
        assert!(here.find("/etc/hosts").is_empty(), "a made-up home never leads outside");
    }

    #[test]
    fn asks_for_full_disk_access_only_where_the_app_is() {
        let d = tempfile::tempdir().unwrap();
        let here = Here::made_up(d.path(), Os::Mac);
        assert!(here.guarded(&here.path("~/Library/Group Containers/x/y.sqlite")));
        assert!(!here.guarded(&here.path("~/Library/Application Support/Zed")));
        assert_eq!(here.access(&["~/Library/Messages/chat.db".into()], &[]), Access::Absent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let tcc = d.path().join("Library/Application Support/com.apple.TCC");
            fs::create_dir_all(&tcc).unwrap();
            fs::write(tcc.join("TCC.db"), "").unwrap();
            fs::set_permissions(tcc.join("TCC.db"), fs::Permissions::from_mode(0o000)).unwrap();
            assert!(matches!(here.access(&["~/Library/Messages/chat.db".into()], &[]), Access::Needs { .. }));
            assert_eq!(here.access(&["~/Library/Group Containers/w/x.db".into()], &["WhatsApp.app"]), Access::Absent);
        }
    }

    #[test]
    fn file_addresses() {
        assert_eq!(from_file_url("file:///Users/me/a%20b").as_deref(), Some("/Users/me/a b"));
        assert_eq!(from_file_url("file:///c%3A/Users/me").as_deref(), Some("c:/Users/me"));
        assert_eq!(from_file_url("vscode-remote://ssh-remote%2Bx/home/me"), None);
    }
}
