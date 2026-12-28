use crowler_apps::Os;
use crowler_core::Kind;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done};
use serde_json::json;

use crate::kit::*;

#[test]
fn projects_of_vs_code_and_its_family() {
    let h = Home::new();
    let home = h.in_address();
    h.path("code/my shop/x");
    h.path("code/old/x");
    let address = |p: &str| format!("file://{home}/{}", p.replace(' ', "%20"));
    let list = |entries: serde_json::Value| format!("INSERT OR REPLACE INTO ItemTable VALUES ('history.recentlyOpenedPathsList', '{}')", json!({"entries": entries}));
    let code = "Library/Application Support/Code/User";
    let c = h.db(&format!("{code}/globalStorage/state.vscdb"), "CREATE TABLE ItemTable(key TEXT UNIQUE, value BLOB)");
    let shop = json!({"folderUri": address("code/my shop")});
    c.execute_batch(&list(json!([shop, {"folderUri": address("code/deleted")}, {"fileUri": address("a.txt")}, {"folderUri": "vscode-remote://ssh-remote%2Bbox/srv/app"}, {"folderUri": address("code/old")}]))).unwrap();
    h.write(&format!("{code}/workspaceStorage/w/workspace.json"), json!({"folder": address("code/my shop")}).to_string());
    h.write(&format!("{code}/workspaceStorage/w/state.vscdb"), "");
    let cursor = h.db("Library/Application Support/Cursor/User/globalStorage/state.vscdb", "CREATE TABLE ItemTable(key TEXT UNIQUE, value BLOB)");
    cursor.execute_batch(&list(json!([shop]))).unwrap();
    let (r, how, mut s) = (h.reader("vscode-projects"), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready);
    assert_eq!(s.read(&*r, &how), Done::Whole);
    assert_eq!(s.names().len(), 3);
    let f = s.titled("my shop");
    assert_eq!((f.kind, f.place.as_str(), f.used.is_some(), &f.extra["editors"]), (Some(Kind::Folder), "~/code", true, &json!(["VS Code", "Cursor"])));
    assert_eq!(f.open, format!("vscode://file{}/code/my%20shop", home.replace("%3A", ":")));
    assert_eq!((s.titled("app").open.as_str(), &s.titled("app").extra["computer"]), ("vscode://vscode-remote/ssh-remote%2Bbox/srv/app", &json!("box")));
    s.quiet(&*r, &how);
    // two are gone, one is new, and one is no longer opened in Cursor
    h.path("code/new/x");
    c.execute_batch(&list(json!([shop, {"folderUri": address("code/new")}]))).unwrap();
    cursor.execute_batch(&list(json!([]))).unwrap();
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.gone.len(), s.names().len()), (2, 2, 2));
    assert!(!s.titled("my shop").extra.contains_key("editors"));
}

#[test]
fn projects_of_jetbrains() {
    let h = Home::of(Os::Linux);
    h.path("code/a & b/x");
    h.path("code/net/app.sln");
    let entry = |key: &str, at: i64| format!("<entry key=\"{key}\"><value><RecentProjectMetaInfo frameTitle=\"x\"><option name=\"activationTimestamp\" value=\"{at}\" /><option name=\"projectOpenTimestamp\" value=\"{T}\" /></RecentProjectMetaInfo></value></entry>");
    let python = ".config/JetBrains/PyCharm2025.3/options/recentProjects.xml";
    h.write(python, format!("<application><map>{}{}</map></application>", entry("$USER_HOME$/code/a &amp; b", T + 5), entry("$APPLICATION_CONFIG_DIR$/light", T)));
    let f = ".config/JetBrains/Rider2025.3/options/recentSolutions.xml";
    h.write(f, entry("$USER_HOME$/code/net/app.sln", T));
    let (r, how, mut s) = (h.reader("jetbrains-projects"), AppSource::default(), Shelf::default());
    s.read(&*r, &how);
    assert_eq!((s.names().len(), s.titled("a & b").used, &s.titled("a & b").extra["editor"]), (2, Some(T + 5), &json!("PyCharm")));
    assert!(slashes(&s.titled("net").open).ends_with("/code/net"));
    s.quiet(&*r, &how);
    std::fs::remove_file(h.path(f)).unwrap();
    h.path("code/neu/x");
    h.write(python, format!("<application><map>{}{}</map></application>", entry("$USER_HOME$/code/a &amp; b", T + 90_000), entry("$USER_HOME$/code/neu", T)));
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.gone.len(), s.titled("a & b").used), (2, 1, Some(T + 90_000)));
}

#[test]
fn commands_typed_in_four_shells() {
    let h = Home::new();
    let zsh = b": 1772366400:0;git push origin main\n: 1772366500:0;git push origin main\n: 1772366500:0;cd /tmp\n: 1772366500:0;export API_TOKEN=abc123\n: 1772366600:0;for x in a b\\\ndo echo $x\\\ndone\n: 1772366600:0;grep caf\xc3\x83\x89 menu.txt\n".to_vec();
    h.write(".zsh_history", zsh);
    h.write(".bash_history", "#1772366700\ngit push origin main\ndocker ps -a\nls\n");
    h.write(".local/share/fish/fish_history", "- cmd: echo one\\ntwo | sort\n  when: 1772366400\n- cmd: tar xzf a\\\\b.tgz\n  when: 1772366400\n  paths:\n    - a\n");
    h.write(".local/share/powershell/PSReadLine/ConsoleHost_history.txt", "Get-ChildItem `\n  -Recurse\n");
    let (r, how, mut s) = (h.reader("shell-history"), AppSource::default(), Shelf::default());
    assert_eq!(s.read(&*r, &how), Done::Whole);
    let mut all: Vec<String> = s.tray.items.values().map(words).collect();
    all.sort();
    assert_eq!(all, ["Get-ChildItem \n  -Recurse", "docker ps -a", "for x in a b\ndo echo $x\ndone", "git push origin main", "grep café menu.txt", "tar xzf a\\b.tgz"]);
    let f = s.titled("git push");
    assert_eq!((f.kind, f.uses, f.created, f.used), (Some(Kind::Code), 3, Some(T), Some(T + 300_000)));
    s.quiet(&*r, &how);
    h.write(".bash_history", "docker ps -a\ndocker ps -a\nmake all\n");
    std::fs::remove_file(h.path(".local/share/fish/fish_history")).unwrap();
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.gone.len()), (1, 1));
    assert_eq!(s.tray.used.values().map(|u| u.0).collect::<std::collections::BTreeSet<_>>(), [2].into());
    s.read(&*r, &AppSource { skip: vec!["docker *".into()], ..Default::default() });
    assert_eq!(s.names().len(), 5);
    assert!(s.tray.items.values().all(|f| !f.title.starts_with("docker")));
}

#[test]
fn logseq_graphs() {
    let h = Home::new();
    let g = h.path("notes/my graph/pages/x").parent().unwrap().parent().unwrap().to_path_buf();
    h.write(&format!(".logseq/graphs/logseq_local_{}.transit", slashes(&g.to_string_lossy()).replace('/', "++").replace(':', "+3A+")), "");
    h.write(".logseq/graphs/logseq_local_++nowhere.transit", "");
    h.write("notes/my graph/pages/work___plans.md", "- call Ana 📞");
    h.write("notes/my graph/journals/2026_03_01.md", "- rain");
    h.write("notes/my graph/logseq/bak/x.md", "- old copy");
    let (r, how, mut s) = (h.reader("logseq"), AppSource::default(), Shelf::default());
    assert_eq!(r.access(), Access::Ready);
    s.read(&*r, &how);
    assert_eq!((s.names().len(), s.titled("work/plans").place.as_str(), s.titled("work/plans").open.as_str()), (2, "my graph / pages", "logseq://graph/my%20graph?page=work%2Fplans"));
    s.quiet(&*r, &how);
    std::fs::remove_file(h.path("notes/my graph/journals/2026_03_01.md")).unwrap();
    h.write("notes/my graph/pages/new.md", "- x");
    h.write("notes/my graph/pages/work___plans.md", "- call Ana and Bo 📞");
    s.read(&*r, &how);
    assert_eq!((s.put.len(), s.gone.len(), words(s.titled("work/plans")).as_str()), (2, 1, "- call Ana and Bo 📞"));
}
