//! What a grep finds has to be what a look into every file finds, whatever was learned before and whatever changed since.
//! Where ripgrep is installed (or `CROWLER_TEST_RG` says where it is), it has to say the same, to the letter.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use crowler_grep::{Asked, Done, Greps, Said};
use rand::rngs::StdRng;
use rand::seq::IndexedRandom;
use rand::{Rng, SeedableRng};

/// A file that was written a moment ago is never taken to be as it was.
const MOMENT: Duration = Duration::from_millis(2200);

fn ask(args: &[&str]) -> Asked {
    match Asked::read(args.iter().map(|a| a.to_string()), true) {
        Ok(Said::Grep(a)) => *a,
        other => panic!("{args:?}: {other:?}"),
    }
}
fn asked(g: &Greps, here: &Path, a: &Asked) -> anyhow::Result<(Vec<u8>, Done)> {
    let mut out = vec![];
    let done = g.grep(a, here, None, &mut |p| {
        out.extend(p.between.as_bytes());
        out.extend(p.text);
        true
    })?;
    Ok((out, done))
}
fn grep(g: &Greps, here: &Path, args: &[&str]) -> (String, Done) {
    let (out, done) = asked(g, here, &ask(args)).unwrap();
    (String::from_utf8_lossy(&out).replace('\\', "/"), done)
}
fn greps(file: Option<&Path>) -> Greps {
    Greps::new(file, 1 << 30)
}
fn write(folder: &Path, name: &str, text: impl AsRef<[u8]>) {
    let p = folder.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}
fn real_one() -> Option<PathBuf> {
    let rg = std::env::var_os("CROWLER_TEST_RG").map_or("rg".into(), PathBuf::from);
    let there = Command::new(&rg).arg("--version").output().is_ok_and(|o| o.stdout.starts_with(b"ripgrep"));
    if !there {
        eprintln!("ripgrep is not installed: what is found is not compared with it");
    }
    there.then_some(rg)
}
/// What ripgrep says, and how it ends.
fn real(rg: &Path, here: &Path, args: &[&str]) -> (Vec<u8>, i32) {
    let o = Command::new(rg).args(["--no-config", "--color", "never", "--sort", "path"]).args(args).current_dir(here).stdin(std::process::Stdio::null()).output().unwrap();
    (o.stdout, o.status.code().unwrap_or(-1))
}

/// Two outputs that have to be the same. Says where they part.
fn same(ours: &[u8], theirs: &[u8], what: &str) {
    let lines = |t: &[u8]| String::from_utf8_lossy(t).split_inclusive('\n').map(|l| l.chars().take(200).collect::<String>()).collect::<Vec<_>>();
    if ours != theirs {
        let (a, b) = (lines(ours), lines(theirs));
        let at = a.iter().zip(&b).position(|(a, b)| a != b).unwrap_or(a.len().min(b.len()));
        panic!("{what}\nline {at} is {:?}\n   instead of {:?}", a.get(at), b.get(at));
    }
}

const PIECES: &[&str] = &[
    "search", "Search", "SEARCH_ONE", "index", "folder", "über", "Straße", "STRASSE", "\u{212A}elvin", "kelvin", "\u{17F}harp", "sharp", "naïve", "日本語", "x", "12", "0x1f", "->", "::", "_", ".", "(", ")", " ", " ", " ", "  ", "\t", "\n",
    "\n", "\n", "\r\n", "let ", "fn ", "aaa", "ab", "İ", "ı", "é", "É", "[", "{", "$", "^", "|", "\\", "*",
];

fn some_text(r: &mut StdRng) -> Vec<u8> {
    let mut t: Vec<u8> = (0..r.random_range(0..120)).flat_map(|_| PIECES.choose(r).unwrap().bytes()).collect();
    match r.random_range(0..20) {
        // not text: a zero somewhere, also far behind the first piece that is read
        0 => t.insert(r.random_range(0..=t.len()), 0),
        1 => {
            t.extend("filling up the file with lines\n".repeat(3000).bytes());
            t.insert(r.random_range(66_000..t.len()), 0);
            t.extend("Kelvin behind it all\n".bytes());
        }
        // letters that are none
        2 => t.insert(r.random_range(0..=t.len()), 0xFF),
        3 => drop(t.splice(0..0, [0xEF, 0xBB, 0xBF])),
        4 => {
            let wide: Vec<u8> = String::from_utf8_lossy(&t).encode_utf16().flat_map(u16::to_le_bytes).collect();
            t = [&[0xFF, 0xFE], &wide[..]].concat();
        }
        _ => {}
    }
    t
}
fn escaped(s: &str) -> String {
    regex::escape(s)
}
/// Something of what is in the files, or nearly.
fn some_pattern(r: &mut StdRng) -> String {
    let word = |r: &mut StdRng| (0..r.random_range(1..4)).map(|_| *PIECES.choose(r).unwrap()).filter(|p| !p.contains('\n')).collect::<String>();
    let mut p = String::new();
    for _ in 0..r.random_range(1..4) {
        let (a, b, c) = (escaped(&word(r)), escaped(&word(r)), escaped(&word(r)));
        p += &match r.random_range(0..16) {
            0 => format!("({a}|{b})"),
            1 => format!("(?:{a}|{b}|{c})+"),
            2 => format!("(?:{a})?"),
            3 => format!("(?:{a})*{b}"),
            4 => format!("{a}.*{b}"),
            5 => format!(r"{a}\w+"),
            6 => format!(r"\b{a}"),
            7 => format!("[sſk]{a}"),
            8 => format!("[a-z]{a}"),
            9 => format!("(?i:{a})"),
            10 => format!("(?:{a}){{2,3}}"),
            11 => format!(r"{a}\s"),
            12 => format!("^{a}"),
            13 => format!("{a}$"),
            _ => a,
        };
    }
    p
}

#[test]
fn what_was_learned_changes_nothing_of_what_is_found() {
    let seed: u64 = std::env::var("CROWLER_TEST_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
    let rounds: usize = std::env::var("CROWLER_TEST_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(400);
    let mut r = StdRng::seed_from_u64(seed);
    let d = tempfile::tempdir().unwrap();
    let here = d.path().canonicalize().unwrap().join("files");
    for i in 0..300 {
        let name = format!("{}{}.{}", ["", "a/", "a/b/", "c d/", ".hidden/", "out/"].choose(&mut r).unwrap(), i, ["rs", "ts", "md", "txt"].choose(&mut r).unwrap());
        write(&here, &name, some_text(&mut r));
    }
    write(&here, ".ignore", "out/\n");
    sleep(MOMENT);
    let (known, rg) = (greps(Some(&d.path().join("grep.db"))), real_one());
    grep(&known, &here, &["-uuU", "nothing that is there"]);

    let (mut found, mut looked_at, mut files) = (0, 0, 0);
    for round in 0..rounds {
        let pattern = some_pattern(&mut r);
        let mut args = vec!["-e", &pattern];
        for (one_in, option) in [(4, "-i"), (8, "-S"), (8, "-w"), (16, "-x"), (12, "-F"), (16, "-v"), (10, "-U"), (20, "--multiline-dotall"), (16, "-a"), (16, "--binary"), (6, "-uu"), (4, "-n"), (12, "-C1"), (10, "-o"), (12, "-trust"), (12, "-g!a/"), (12, "-m1"), (12, "--column")] {
            if r.random_range(0..one_in) == 0 {
                args.push(option);
            }
        }
        args.extend(["", "", "", "-l", "-c", "--count-matches", "--files-without-match", "--heading"].choose(&mut r).filter(|o| !o.is_empty()));
        let a = ask(&args);
        let of_all = asked(&greps(None), &here, &a);
        let of_known = asked(&known, &here, &a);
        let what = format!("CROWLER_TEST_SEED={seed}, round {round}: {args:?}");
        let ((all, all_done), (some, some_done)) = match (of_all, of_known) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(_), Err(_)) => continue,
            (a, b) => panic!("{what}: {:?} {:?}", a.map(|a| a.1), b.map(|b| b.1)),
        };
        same(&some, &all, &what);
        assert_eq!((some_done.found, &some_done.wrong, some_done.files), (all_done.found, &all_done.wrong, all_done.files), "{what}");
        // (with one thread ripgrep puts nothing between files here, with several it does)
        let differs = args.contains(&"--binary") && (args.contains(&"--heading") || args.contains(&"-C1"));
        if let Some(rg) = rg.as_ref().filter(|_| !differs) {
            let (theirs, code) = real(rg, &here, &args);
            same(&some, &theirs, &format!("beside ripgrep, {what}"));
            assert_eq!(some_done.code(a.show), code, "{what}");
        }
        found += some_done.found as usize;
        (looked_at, files) = (looked_at + some_done.looked_at, files + some_done.files);
    }
    assert!(found > rounds / 5 && found < rounds, "{found} of {rounds} found something");
    assert!(looked_at * 2 < files, "{looked_at} of {files} files were looked at");
}

/// A small project, as git has it.
fn project() -> (tempfile::TempDir, PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let here = d.path().canonicalize().unwrap().join("project");
    fs::create_dir_all(here.join(".git/info")).unwrap();
    write(&here, ".gitignore", "target/\n*.log\n");
    write(&here, "README.md", "# Boats\n\nA list of boats.\n");
    write(&here, "src/main.rs", "fn main() {\n    let boats = all();\n    println!(\"{boats:?}\");\n}\n\nfn all() -> Vec<Boat> {\n    vec![]\n}\n");
    write(&here, "src/boat.rs", "/// A boat.\npub struct Boat {\n    pub name: String,\n}\n");
    write(&here, "src/web/look.ts", "export const boats = [];\n");
    write(&here, "target/made.rs", "let boats = 1;\n");
    write(&here, "last.log", "boats\n");
    write(&here, ".hidden/notes.md", "boats\n");
    write(&here, "picture.bin", b"boats\0\x01\x02 boats\n");
    (d, here)
}

#[test]
fn it_says_what_ripgrep_says() {
    let (_d, here) = project();
    let g = greps(None);
    let said = |args: &[&str]| {
        let (out, done) = grep(&g, &here, args);
        (out, done.code(ask(args).show))
    };
    assert_eq!(said(&["boats"]), ("README.md:A list of boats.\nsrc/main.rs:    let boats = all();\nsrc/main.rs:    println!(\"{boats:?}\");\nsrc/web/look.ts:export const boats = [];\n".into(), 0));
    assert_eq!(said(&["-n", "-A1", "Boat \\{|fn all", "src"]), ("src/boat.rs:2:pub struct Boat {\nsrc/boat.rs-3-    pub name: String,\n--\nsrc/main.rs:6:fn all() -> Vec<Boat> {\nsrc/main.rs-7-    vec![]\n".into(), 0));
    assert_eq!(said(&["-il", "BOATS", "."]), ("./README.md\n./src/main.rs\n./src/web/look.ts\n".into(), 0));
    assert_eq!(said(&["--heading", "-n", "boats", "README.md", "src/web"]), ("README.md\n3:A list of boats.\n\nsrc/web/look.ts\n1:export const boats = [];\n".into(), 0));
    assert_eq!(said(&["-c", "boats", "src/main.rs"]), ("2\n".into(), 0));
    assert_eq!(said(&["--files", "-trust"]), ("src/boat.rs\nsrc/main.rs\n".into(), 0));
    assert_eq!(said(&["ships"]), (String::new(), 1));
    assert_eq!(said(&["boats", "nowhere"]).1, 2);
    assert_eq!(said(&["boats", "last.log"]), ("boats\n".into(), 0), "a file that is named itself is looked at");
    assert!(g.grep(&ask(&["boats("]), &here, None, &mut |_| true).is_err());

    let Some(rg) = real_one() else { return };
    for args in [
        &["boats"][..],
        &["boats", "."],
        &["boats", "./src/"],
        &["boats", "src", "README.md"],
        &["-uuu", "boats"],
        &["-a", "boats"],
        &["boats", "picture.bin"],
        &["-uu", "-c", "boats"],
        &["--no-ignore", "-l", "boats"],
        &["--no-ignore-vcs", "-l", "boats"],
        &["-., -l", "boats"][1..],
        &["--hidden", "-l", "boats"],
        &["--files"],
        &["--files", "src", "-0"],
        &["--files", "-g", "*.md", "--hidden"],
        &["-l", "-g", "src/**/*.rs", "boat"],
        &["-l", "-g", "!src", "boat"],
        &["-l", "--iglob", "readme*", "boat"],
        &["-l", "-Trust", "boat"],
        &["-l", "--max-depth", "1", "boat"],
        &["-l", "--max-filesize", "30", "boat"],
        &["--files-without-match", "boats"],
        &["-n", "-C2", "boats"],
        &["-n", "-C1", "--heading", "boats"],
        &["-n", "-B1", "-A2", "-m1", "boats"],
        &["--column", "boats"],
        &["--vimgrep", "boat"],
        &["-o", "b\\w+", "-n"],
        &["-r", "[$0]", "bo(at)s"],
        &["-o", "-r", "$1", "bo(at)s"],
        &["-U", "\\{\\n\\s+let"],
        &["-U", "--multiline-dotall", "fn main.*all"],
        &["-UN", "\\{\\n\\s+let"],
        &["-w", "boat"],
        &["-x", "    vec!\\[\\]"],
        &["-v", "boat", "README.md"],
        &["-M", "20", "boats"],
        &["-M", "20", "--max-columns-preview", "boats"],
        &["--trim", "boats"],
        &["-H", "boats", "README.md"],
        &["-I", "boats"],
        &["-0", "-l", "boats"],
        &["-q", "boats"],
        &["-q", "ships"],
        &["--count-matches", "boat"],
        &["-S", "Boat"],
        &["-S", "boat"],
        &["-F", "all()"],
        &["", "README.md"],
        &["-e", "ships", "-e", "struct"],
        &["ships|struct", "nowhere", "src"],
    ] {
        let a = ask(args);
        let (ours, done) = asked(&g, &here, &a).unwrap();
        let (theirs, code) = real(&rg, &here, args);
        assert_eq!((String::from_utf8_lossy(&ours), done.code(a.show)), (String::from_utf8_lossy(&theirs), code), "{args:?}");
    }
}

#[test]
fn what_changes_shows_at_once() {
    let (_d, here) = project();
    let g = greps(None);
    let files = |args: &[&str]| grep(&g, &here, &[&["-l"], args].concat()).0;
    grep(&g, &here, &["ships"]);
    sleep(MOMENT);
    grep(&g, &here, &["ships"]);
    let (_, done) = grep(&g, &here, &["a long word that is in none"]);
    assert_eq!((done.files, done.looked_at), (5, 0), "every file is known");

    // text of the same length in the place of another
    write(&here, "src/web/look.ts", "export const ships = [];\n");
    assert_eq!(files(&["ships"]), "src/web/look.ts\n");
    write(&here, "src/web/look.ts", "export const boats = [];\n");
    assert_eq!(files(&["ships"]), "");
    // a new file, also in a new folder, in the place of another, and gone
    write(&here, "src/new.rs", "// ships\n");
    write(&here, "docs/deep/ships.md", "ships\n");
    assert_eq!(files(&["ships"]), "docs/deep/ships.md\nsrc/new.rs\n");
    fs::rename(here.join("src/new.rs"), here.join("src/boat.rs")).unwrap();
    fs::rename(here.join("docs/deep"), here.join("docs/flat")).unwrap();
    assert_eq!(files(&["ships"]), "docs/flat/ships.md\nsrc/boat.rs\n");
    fs::remove_dir_all(here.join("docs")).unwrap();
    assert_eq!(files(&["ships"]), "src/boat.rs\n");
    // what is left out from now on
    write(&here, "src/.gitignore", "boat.rs\n");
    assert_eq!(files(&["ships"]), "");
    fs::remove_file(here.join("src/.gitignore")).unwrap();
    assert_eq!(files(&["ships"]), "src/boat.rs\n");
    write(&here, ".git/info/exclude", "src/b*\n");
    assert_eq!(files(&["ships"]), "");
    fs::remove_file(here.join(".git/info/exclude")).unwrap();
    // above the folder too
    assert_eq!(grep(&g, &here.join("src"), &["-l", "ships"]).0, "boat.rs\n");
    write(&here, ".gitignore", "target/\n*.log\nboat.rs\n");
    assert_eq!(grep(&g, &here.join("src"), &["-l", "ships"]).0, "");
    // with the times and the length of the one before
    let (old, new) = (here.join("README.md"), here.join("new.md"));
    let times = fs::metadata(&old).unwrap().modified().unwrap();
    fs::write(&new, "# Ships\n\nA list of ships.\n").unwrap();
    fs::File::options().write(true).open(&new).unwrap().set_modified(times).unwrap();
    fs::rename(&new, &old).unwrap();
    assert_eq!(files(&["list of ships"]), "README.md\n");
}

#[test]
fn it_stops_when_nobody_wants_more_and_lets_go_of_the_memory() {
    let d = tempfile::tempdir().unwrap();
    let here = d.path().canonicalize().unwrap();
    (0..500).for_each(|i| write(&here, &format!("{}/{i:03}.txt", i / 100), format!("one line, and boat number {i}\n")));
    sleep(MOMENT);
    let (g, a) = (greps(None), ask(&["boat number"]));
    let mut first = String::new();
    let done = g.grep(&a, &here, None, &mut |p| {
        first += &String::from_utf8_lossy(p.text);
        false
    });
    let done = done.unwrap();
    assert_eq!((first.replace('\\', "/").as_str(), done.stopped, done.found), ("0/000.txt:one line, and boat number 0\n", true, true));
    assert!(done.looked_at < 500);
    grep(&g, &here, &["one line"]);
    let (out, done) = grep(&g, &here, &["-l", "a long word that is in none"]);
    assert_eq!((out.as_str(), done.looked_at, done.files), ("", 0, 500));
    assert!(g.room() > 0);
    g.rest(Duration::from_secs(60));
    assert!(g.room() > 0);
    g.rest(Duration::ZERO);
    assert_eq!(g.room(), 0);
    // only whether there is one
    let (out, done) = grep(&g, &here, &["-q", "boat"]);
    assert!(out.is_empty() && done.found && done.stopped && done.code(crowler_grep::Show::Nothing) == 0);
}

#[cfg(unix)]
#[test]
fn what_cannot_be_read_is_said_and_the_rest_is_found() {
    use std::os::unix::fs::PermissionsExt;
    let (_d, here) = project();
    let closed = [here.join("src/boat.rs"), here.join("src/web")];
    closed.iter().for_each(|p| fs::set_permissions(p, fs::Permissions::from_mode(0o000)).unwrap());
    let g = greps(None);
    for _ in 0..2 {
        let (out, done) = grep(&g, &here, &["-l", "[Bb]oat"]);
        if done.wrong.is_empty() {
            return; // (whoever may read everything runs this)
        }
        assert_eq!((out.as_str(), done.code(crowler_grep::Show::Files)), ("README.md\nsrc/main.rs\n", 2));
        assert!(done.wrong.len() == 2 && done.wrong.iter().any(|w| w.contains("boat.rs")) && done.wrong.iter().any(|w| w.contains("web")), "{:?}", done.wrong);
    }
    closed.iter().for_each(|p| fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap());
    assert_eq!(grep(&g, &here, &["-l", "[Bb]oat"]).0, "README.md\nsrc/boat.rs\nsrc/main.rs\nsrc/web/look.ts\n");
}

#[test]
fn what_was_learned_is_there_after_a_start() {
    let (d, here) = project();
    let file = d.path().join("grep.db");
    let all = |args: &[&str]| {
        let (out, done) = grep(&greps(Some(&file)), &here, args);
        (out, done.looked_at, done.files)
    };
    sleep(MOMENT);
    let boats = all(&["-n", "boats"]);
    assert_eq!((boats.1, boats.2), (5, 5));
    let again = all(&["-n", "boats"]);
    assert_eq!((&again.0, again.2), (&boats.0, 5));
    assert_eq!(all(&["a long word that is in none"]).1, 0);
    // seen from another folder, and with patterns for files, it is another list
    assert_eq!(grep(&greps(Some(&file)), &here.join("src"), &["-l", "boats"]).0, "main.rs\nweb/look.ts\n");
    for _ in 0..2 {
        assert_eq!(all(&["-l", "-g", "/src/*.rs", "boats"]).0, "src/main.rs\n");
        assert_eq!(grep(&greps(Some(&file)), &here.join("src"), &["-l", "-g", "/src/*.rs", "boats", ".."]).0, "");
    }
    // what changed in the meantime
    write(&here, "src/new/ship.rs", "// boats and ships\n");
    fs::remove_file(here.join("README.md")).unwrap();
    assert_eq!(all(&["-l", "boats"]).0, "src/main.rs\nsrc/new/ship.rs\nsrc/web/look.ts\n");
    write(&here, ".gitignore", "web/\n");
    assert_eq!(all(&["-l", "boats"]).0, "last.log\nsrc/main.rs\nsrc/new/ship.rs\ntarget/made.rs\n");
    // no text is in the file, nor in what is left of it
    let kept = fs::read(&file).unwrap();
    assert!(!kept.windows(5).any(|w| w == b"boats") && kept.windows(7).any(|w| w == b"ship.rs"));
}

#[test]
fn some_files_can_be_kept_from_it_and_other_text_handed_in() {
    let (_d, here) = project();
    let g = greps(None);
    let mut out = vec![];
    let done = g.grep(&ask(&["-l", "boats"]), &here, Some(&|p| !p.ends_with("main.rs")), &mut |p| {
        out.push(p.file.to_path_buf());
        true
    });
    assert_eq!((out, done.unwrap().found), (vec!["README.md".into(), Path::new("src").join("web").join("look.ts")], true));
    let mut out = vec![];
    let done = g.handed(&ask(&["-n", "boats"]), &b"ships\nboats\n"[..], &mut |b| {
        out.extend(b);
        true
    });
    assert_eq!((String::from_utf8(out).unwrap().as_str(), done.unwrap().found), ("2:boats\n", true));
    let done = g.handed(&ask(&["boats"]), "boats\n".repeat(100_000).as_bytes(), &mut |_| false).unwrap();
    assert!(done.stopped && done.wrong.is_empty());
}
