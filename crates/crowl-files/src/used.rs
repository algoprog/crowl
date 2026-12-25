//! How often and when last a file or an app was opened outside Crowl, and where a download came from, as the
//! system knows it: Spotlight on macOS, the recent items of Windows, the recent files of Linux desktops.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crowl_core::Millis;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Use {
    pub times: u32,
    pub last: Option<Millis>,
}

pub(crate) type Uses = HashMap<PathBuf, Use>;

/// Everything below `folders` that was ever opened.
pub(crate) fn all(folders: &[PathBuf]) -> Uses {
    let mut m = here::all(folders);
    m.retain(|_, u| u.times > 0 || u.last.is_some());
    m
}

/// One file.
pub(crate) fn one(path: &Path) -> Use {
    here::one(path)
}

/// Where a file was downloaded from: the page if there is one, else the file's own address.
pub(crate) fn origin(path: &Path) -> Option<String> {
    let mut v = here::origins(path);
    v.retain(|a| a.starts_with("http") || a.contains('@'));
    // the second is the page the link was on
    let a = v.into_iter().next_back()?;
    // what follows "?" may hold a key to the file
    Some(a.split(['?', '#']).next().unwrap_or(&a).chars().take(500).collect())
}

#[cfg(target_os = "macos")]
mod here {
    use super::*;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_core_foundation::{CFArray, CFRetained, CFString, CFType};
    use objc2_core_services::{MDItem, MDQuery};
    use objc2_foundation::{NSDate, NSNumber, NSString};
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    const TIMES: &str = "kMDItemUseCount";
    const LAST: &str = "kMDItemLastUsedDate";
    const PATH: &str = "kMDItemPath";

    /// Core Foundation's values are Foundation's objects.
    fn object(v: &CFRetained<CFType>) -> Option<Retained<AnyObject>> {
        unsafe { Retained::retain(CFRetained::as_ptr(v).as_ptr() as *mut AnyObject) }
    }
    fn times(o: Option<Retained<AnyObject>>) -> u32 {
        o.and_then(|o| o.downcast::<NSNumber>().ok()).map_or(0, |n| n.as_i64().clamp(0, 1 << 30) as u32)
    }
    fn date(o: Option<Retained<AnyObject>>) -> Option<Millis> {
        Some((o?.downcast::<NSDate>().ok()?.timeIntervalSince1970() * 1000.0) as Millis)
    }

    pub fn all(folders: &[PathBuf]) -> Uses {
        let mut out = Uses::new();
        if folders.is_empty() {
            return out;
        }
        autoreleasepool(|_| {
            let names: Vec<CFRetained<CFString>> = [PATH, TIMES, LAST].iter().map(|s| CFString::from_str(s)).collect();
            let want = CFArray::from_retained_objects(&names);
            let scope: Vec<CFRetained<CFString>> = folders.iter().filter_map(|p| p.to_str()).map(CFString::from_str).collect();
            let scope = CFArray::from_retained_objects(&scope);
            // one question for all files, and the answers come in one go
            let ask = CFString::from_static_str("kMDItemLastUsedDate == \"*\" || kMDItemUseCount > 0");
            unsafe {
                let Some(q) = MDQuery::new(None, Some(&ask), Some(want.as_opaque()), None) else { return };
                q.set_search_scope(Some(scope.as_opaque()), 0);
                // 1: wait for the answer
                if !q.execute(1) {
                    return;
                }
                q.disable_updates();
                for i in 0..q.result_count().clamp(0, 2_000_000) {
                    let get = |k: usize| {
                        let v = q.attribute_value_of_result_at_index(Some(&names[k]), i) as *mut AnyObject;
                        Retained::retain(v)
                    };
                    let path = get(0).and_then(|o| o.downcast::<NSString>().ok());
                    // values are not always given with the list
                    let Some(path) = path.map(|p| p.to_string()) else { continue };
                    out.insert(path.into(), Use { times: times(get(1)), last: date(get(2)) });
                }
                q.stop();
            }
        });
        out
    }

    pub fn one(path: &Path) -> Use {
        autoreleasepool(|_| {
            let Some(p) = path.to_str().map(CFString::from_str) else { return Use::default() };
            let Some(i) = (unsafe { MDItem::new(None, Some(&p)) }) else { return Use::default() };
            let get = |k: &str| unsafe { i.attribute(Some(&CFString::from_str(k))) }.and_then(|v| object(&v));
            Use { times: times(get(TIMES)), last: date(get(LAST)) }
        })
    }

    /// Kept beside the file itself, so it is there for files Spotlight leaves out too.
    pub fn origins(path: &Path) -> Vec<String> {
        let Ok(p) = CString::new(path.as_os_str().as_bytes()) else { return vec![] };
        let mut b = vec![0u8; 8192];
        let n = unsafe { libc::getxattr(p.as_ptr(), c"com.apple.metadata:kMDItemWhereFroms".as_ptr(), b.as_mut_ptr().cast(), b.len(), 0, 0) };
        if n <= 0 {
            return vec![];
        }
        match plist::Value::from_reader(std::io::Cursor::new(&b[..n as usize])) {
            Ok(plist::Value::Array(v)) => v.into_iter().filter_map(plist::Value::into_string).filter(|s| !s.is_empty()).collect(),
            _ => vec![],
        }
    }
}

#[cfg(windows)]
mod here {
    use super::*;

    /// Each file opened lately has a shortcut in one folder; when it was changed is when the file was opened.
    pub fn all(_: &[PathBuf]) -> Uses {
        let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent")) else { return Uses::new() };
        let mut out = Uses::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().take(5000) {
            if !e.file_name().to_string_lossy().to_lowercase().ends_with(".lnk") {
                continue;
            }
            let (Ok(b), Ok(m)) = (std::fs::read(e.path()), e.metadata()) else { continue };
            if let Some(p) = shortcut(&b) {
                let last = m.modified().ok().and_then(|t| crate::walk::millis(t));
                out.insert(p.into(), Use { times: 1, last });
            }
        }
        out
    }
    pub fn one(path: &Path) -> Use {
        all(&[]).remove(path).unwrap_or_default()
    }
    pub fn origins(path: &Path) -> Vec<String> {
        // a second stream of the file: "Zone.Identifier"
        let mut p = path.as_os_str().to_owned();
        p.push(":Zone.Identifier");
        let s = std::fs::read(p).map(|b| crate::text::decode(&b)).unwrap_or_default();
        let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(k)).map(String::from);
        [get("HostUrl="), get("ReferrerUrl=")].into_iter().flatten().collect()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod here {
    use super::*;

    pub fn all(_: &[PathBuf]) -> Uses {
        let dir = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| crowl_core::config::home().join(".local/share"));
        std::fs::read_to_string(dir.join("recently-used.xbel")).map(|s| recent(&s)).unwrap_or_default()
    }
    pub fn one(path: &Path) -> Use {
        all(&[]).remove(path).unwrap_or_default()
    }
    pub fn origins(path: &Path) -> Vec<String> {
        use std::os::unix::ffi::OsStrExt;
        let Ok(p) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return vec![] };
        let mut v = vec![];
        for k in [c"user.xdg.origin.url", c"user.xdg.referrer.url"] {
            let mut b = vec![0u8; 4096];
            let n = unsafe { libc::getxattr(p.as_ptr(), k.as_ptr(), b.as_mut_ptr().cast(), b.len()) };
            if n > 0 {
                v.push(String::from_utf8_lossy(&b[..n as usize]).into_owned());
            }
        }
        v
    }
}

/// The recent files of GNOME, KDE and others.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn recent(s: &str) -> Uses {
    use crate::office::{Xml, attr, percent, walk};
    let mut out = Uses::new();
    let mut cur: Option<PathBuf> = None;
    let _ = walk(s, |x| {
        match x {
            Xml::Open("bookmark", e) => {
                cur = attr(e, "href").and_then(|h| h.strip_prefix("file://").map(|p| PathBuf::from(percent(p))));
                if let Some(p) = &cur {
                    let last = attr(e, "visited").or(attr(e, "modified")).and_then(|d| crate::cards::when(&d));
                    out.insert(p.clone(), Use { times: 0, last });
                }
            }
            Xml::Open("application", e) => {
                if let Some(u) = cur.as_ref().and_then(|p| out.get_mut(p)) {
                    u.times += attr(e, "count").and_then(|c| c.parse().ok()).unwrap_or(1);
                }
            }
            _ => {}
        }
        true
    });
    out
}

/// What a Windows shortcut leads to, when it is a file on this computer.
#[cfg(any(test, windows))]
fn shortcut(b: &[u8]) -> Option<String> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?));
    if u32_at(0)? != 0x4C {
        return None;
    }
    let flags = u32_at(20)?;
    let mut i = 76;
    if flags & 1 != 0 {
        i += 2 + u16_at(i)? as usize;
    }
    if flags & 2 == 0 {
        return None;
    }
    let (size, head) = (u32_at(i)? as usize, u32_at(i + 4)?);
    let info = b.get(i..i.checked_add(size)?)?;
    let at = |k: usize| u32_at(i + k).map(|v| v as usize);
    // newer ones also have the path in Unicode
    if head >= 0x24
        && let Some(p) = at(0x1C).filter(|o| *o > 0).and_then(|o| info.get(o..))
    {
        let u: Vec<u16> = p.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        return String::from_utf16(&u).ok().filter(|s| !s.is_empty());
    }
    let p = info.get(at(0x10).filter(|o| *o > 0)?..)?;
    let end = p.iter().position(|c| *c == 0)?;
    Some(crate::text::decode(&p[..end])).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_files_of_linux() {
        let u = recent(r#"<?xml version="1.0"?><xbel xmlns:bookmark="x"><bookmark href="file:///home/ann/My%20plan.odt" added="2024-01-01T10:00:00Z" modified="2024-02-01T10:00:00Z" visited="2024-03-01T10:00:00Z">
            <info><metadata><bookmark:applications><bookmark:application name="Writer" exec="x" count="3"/><bookmark:application name="Files" count="2"/></bookmark:applications></metadata></info></bookmark><bookmark href="sftp://x/y"/></xbel>"#);
        assert_eq!(u.len(), 1);
        assert_eq!(u[Path::new("/home/ann/My plan.odt")], Use { times: 5, last: Some(1_709_287_200_000) });
    }

    #[test]
    fn shortcuts_of_windows() {
        let mut b = vec![0u8; 76];
        b[0] = 0x4C;
        b[20] = 3;
        // a list of ids to pass over
        b.extend([4, 0, 9, 9, 9, 9]);
        let path = br"C:\Users\Ann\plan.docx";
        let mut info = vec![0u8; 0x1C];
        info[0..4].copy_from_slice(&((0x1C + path.len() + 1) as u32).to_le_bytes());
        info[4] = 0x1C;
        info[0x10] = 0x1C;
        info.extend(path);
        info.push(0);
        b.extend(info);
        assert_eq!(shortcut(&b).as_deref(), Some(r"C:\Users\Ann\plan.docx"));
        for n in 0..b.len() {
            shortcut(&b[..n]);
        }
    }
}
