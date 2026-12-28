//! Programs on this computer, so that typing two letters of a name finds them.

use std::path::{Path, PathBuf};

use crowler_core::source::Sink;
use crowler_core::{Found, Kind, Part};

use crate::Res;
use crate::used::{self, Uses};
use crate::walk::millis;

/// A program, before it is handed in.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct App {
    pub path: PathBuf,
    pub name: String,
    /// Other names it goes by, and what it is for.
    pub also: Vec<String>,
    pub id: String,
    pub category: String,
    pub version: String,
}

/// Folders programs are in.
pub(crate) fn folders() -> Vec<PathBuf> {
    let home = crowler_core::config::home();
    #[cfg(target_os = "macos")]
    let v = vec!["/Applications".into(), home.join("Applications"), "/System/Applications".into(), "/System/Library/CoreServices/Applications".into(), "/System/Library/CoreServices/Finder.app".into()];
    #[cfg(windows)]
    let v = {
        let _ = home;
        ["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")).collect()
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let v = {
        let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
        let mut v = vec![home.join(".local/share/applications"), home.join(".local/share/flatpak/exports/share/applications"), "/var/lib/flatpak/exports/share/applications".into(), "/var/lib/snapd/desktop/applications".into()];
        v.extend(data.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join("applications")));
        v
    };
    v
}

fn ending(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// The programs below a folder: they lie in it, or in a folder of their maker.
fn below(dir: &Path, end: &str, depth: u32, out: &mut Vec<PathBuf>) {
    if ending(dir) == end {
        out.push(dir.into());
        return;
    }
    let Ok(all) = std::fs::read_dir(dir) else { return };
    for e in all.flatten().take(20_000) {
        let p = e.path();
        if ending(&p) == end {
            out.push(p);
        } else if depth > 0 && e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.') {
            below(&p, end, depth - 1, out);
        }
    }
}

const END: &str = if cfg!(target_os = "macos") { "app" } else if cfg!(windows) { "lnk" } else { "desktop" };

/// By its name: a program, or the entry of one.
pub(crate) fn is_one(p: &Path) -> bool {
    ending(p) == END
}

pub(crate) fn read(folders: &[PathBuf], out: &mut dyn Sink) -> Res {
    let mut v = vec![];
    for f in folders {
        below(f, END, 3, &mut v);
    }
    v.sort();
    v.dedup();
    let known = used::all(folders);
    let mut seen = std::collections::HashSet::new();
    for p in v {
        if out.stop() {
            break;
        }
        one(&p, &known, &mut seen, out)?;
    }
    Ok(())
}

fn one(p: &Path, known: &Uses, seen: &mut std::collections::HashSet<String>, out: &mut dyn Sink) -> Res {
    let ext = p.to_string_lossy().into_owned();
    // what changes with an update: the list of facts, else the file itself
    let mark = [p.join("Contents/Info.plist"), p.to_path_buf()].iter().find_map(|f| std::fs::metadata(f).ok());
    let changed = mark.as_ref().and_then(|m| m.modified().ok()).and_then(millis);
    let version = format!("{}-{}", changed.unwrap_or(0), mark.map_or(0, |m| m.len()));
    let u = known.get(p).cloned().unwrap_or_else(|| used::one(p));
    if out.version(&ext).as_deref() == Some(&version) {
        out.same(&ext);
        out.uses(&ext, u.times, u.last);
        return Ok(());
    }
    let Some(a) = about(p) else { return Ok(()) };
    // the same program for all users and for one
    if !cfg!(target_os = "macos") && !seen.insert(a.name.to_lowercase()) {
        return Ok(());
    }
    let mut f = Found::new(Kind::App, &ext, &a.name);
    f.open = ext;
    f.place = p.parent().map(|d| crowler_core::config::short(&d.to_string_lossy())).unwrap_or_default();
    f.version = version;
    f.modified = changed;
    (f.uses, f.used) = (u.times, u.last);
    let mut words = a.also;
    if !a.category.is_empty() {
        words.push(a.category.clone());
        f.extra.insert("category".into(), a.category.into());
    }
    if !a.id.is_empty() {
        f.extra.insert("id".into(), a.id.into());
    }
    if !a.version.is_empty() {
        f.extra.insert("version".into(), a.version.into());
    }
    if !words.is_empty() {
        f.parts.push(Part::text(words.join("\n")));
    }
    out.put(f)
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn about(p: &Path) -> Option<App> {
    match ending(p).as_str() {
        "app" => Some(bundle(p)),
        "desktop" => desktop(p, &crate::text::decode(&std::fs::read(p).ok().filter(|b| b.len() < 1 << 20)?)),
        _ => {
            let name = stem(p);
            let low = name.to_lowercase();
            // installers put these beside the program itself
            let aside = ["uninstall", "readme", "help", "website", "release notes", "license"].iter().any(|w| low.contains(w));
            (!aside).then(|| App { path: p.into(), name, ..Default::default() })
        }
    }
}

fn bundle(p: &Path) -> App {
    let mut a = App { path: p.into(), name: stem(p), ..Default::default() };
    let info = p.join("Contents/Info.plist");
    let small = std::fs::metadata(&info).is_ok_and(|m| m.len() < 4 << 20);
    let Some(d) = small.then(|| plist::Value::from_file(&info).ok()).flatten().and_then(plist::Value::into_dictionary) else { return a };
    let get = |k: &str| d.get(k).and_then(|v| v.as_string()).unwrap_or("").trim().to_string();
    a.id = get("CFBundleIdentifier");
    a.version = get("CFBundleShortVersionString");
    // "public.app-category.graphics-design"
    let c = get("LSApplicationCategoryType");
    let c = c.rsplit('.').next().unwrap_or("").replace('-', " ");
    a.category = c.chars().next().map(|f| f.to_uppercase().chain(c.chars().skip(1)).collect()).unwrap_or_default();
    #[cfg(target_os = "macos")]
    {
        // the name in the person's language: "Kalender" for Calendar.app
        let shown = objc2_foundation::NSFileManager::defaultManager().displayNameAtPath(&objc2_foundation::NSString::from_str(&p.to_string_lossy())).to_string();
        let shown = shown.strip_suffix(".app").unwrap_or(&shown).to_string();
        if !shown.is_empty() && shown != a.name {
            a.also.push(std::mem::replace(&mut a.name, shown));
        }
    }
    for k in ["CFBundleDisplayName", "CFBundleName"] {
        let n = get(k);
        if !n.is_empty() && n != a.name && !a.also.contains(&n) {
            a.also.push(n);
        }
    }
    a
}

/// A Linux program, by its `.desktop` file, in the person's language.
fn desktop(p: &Path, s: &str) -> Option<App> {
    let lang = std::env::var("LC_MESSAGES").or(std::env::var("LANG")).unwrap_or_default();
    let lang = lang.split(['.', '@']).next().unwrap_or("").to_string();
    let short = lang.split('_').next().unwrap_or("").to_string();
    let mut m = std::collections::HashMap::new();
    let mut on = false;
    for l in s.lines() {
        if l.starts_with('[') {
            on = l.trim() == "[Desktop Entry]";
        } else if on && let Some((k, v)) = l.split_once('=') {
            m.entry(k.trim().to_string()).or_insert_with(|| v.trim().to_string());
        }
    }
    let get = |k: &str| m.get(&format!("{k}[{lang}]")).or_else(|| m.get(&format!("{k}[{short}]"))).or_else(|| m.get(k)).cloned().unwrap_or_default();
    if get("Type") != "Application" || get("NoDisplay") == "true" || get("Hidden") == "true" || get("Name").is_empty() {
        return None;
    }
    let plain = m.get("Name").cloned().unwrap_or_default();
    let mut a = App { path: p.into(), name: get("Name"), id: stem(p), ..Default::default() };
    if plain != a.name {
        a.also.push(plain);
    }
    a.also.extend([get("GenericName"), get("Comment"), get("Keywords").replace(';', " ").trim().to_string()].into_iter().filter(|s| !s.is_empty()));
    a.category = get("Categories").split(';').find(|c| !c.is_empty() && !["GTK", "Qt", "GNOME", "KDE", "Application"].contains(c)).unwrap_or("").into();
    Some(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linux_program() {
        let a = desktop(Path::new("/usr/share/applications/org.gimp.desktop"), "[Desktop Entry]\nType=Application\nName=GIMP\nGenericName=Image Editor\nComment=Draw\nCategories=GTK;Graphics;\nKeywords=photo;paint;\n[Desktop Action x]\nName=No\n").unwrap();
        assert_eq!((a.name.as_str(), a.id.as_str(), a.category.as_str()), ("GIMP", "org.gimp", "Graphics"));
        assert_eq!(a.also, ["Image Editor", "Draw", "photo paint"]);
        assert!(desktop(Path::new("x"), "[Desktop Entry]\nType=Application\nName=X\nNoDisplay=true").is_none());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn a_mac_program() {
        let d = tempfile::tempdir().unwrap();
        let app = d.path().join("Maker/Paint Box.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.example.paint</string><key>CFBundleName</key><string>PaintBox Pro</string><key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string></dict></plist>"#).unwrap();
        let mut t = crowler_core::source::Tray::new();
        read(&[d.path().into()], &mut t).unwrap();
        let f = t.items.values().next().unwrap();
        assert_eq!((f.title.as_str(), f.kind, f.extra["category"].as_str()), ("Paint Box", Some(Kind::App), Some("Graphics design")));
        assert_eq!(t.text(&f.ext.clone()), "PaintBox Pro\nGraphics design");
        read(&[d.path().into()], &mut t).unwrap();
        assert_eq!(t.same.len(), 1);
    }
}
