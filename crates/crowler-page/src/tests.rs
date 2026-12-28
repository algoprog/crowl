use super::*;
use pictures::best_of;

fn open(html: &str, at: &str) -> Page {
    read(html, &Url::parse(at).unwrap())
}
fn all(p: &Page) -> String {
    p.parts.iter().map(|(h, t)| format!("[{h}]\n{t}")).collect::<Vec<_>>().join("\n\n")
}
fn addresses(p: &Page) -> Vec<String> {
    p.pictures.iter().map(|p| match &p.from { From::Web(u) => u.path().to_string(), From::Inline(b) => format!("{} bytes", b.len()) }).collect()
}

#[test]
fn an_article() {
    let p = open(include_str!("../tests/pages/article.html"), "https://tram.example/tiles?x=1");
    assert_eq!((p.title.as_str(), p.site.as_str(), p.author.as_str(), p.lang.as_str(), p.sort.as_str()), ("How Lisbon keeps its tiles", "The Tram Post", "Ines Made-Up", "en", "NewsArticle"));
    assert_eq!((p.made, p.changed), (read_date("2024-05-12T08:00:00Z"), read_date("2024-05-14T09:30:00Z")));
    let t = all(&p);
    for s in ["nobody makes any more", "## A colour nobody can buy\n\nThe blue is the hard part", "never see", "- A small wall takes two weeks.\n- A church front", "first tiles fall"] {
        assert!(t.contains(s), "{s} is missing in\n{t}");
    }
    for s in ["cookies", "Sports", "discount", "Tweet", "custard", "weather tomorrow", "All rights reserved", "color:red"] {
        assert!(!t.contains(s), "{s} is in\n{t}");
    }
    assert_eq!(p.canonical.unwrap().as_str(), "https://tram.example/tiles");
    assert_eq!((p.icon.unwrap().path(), p.feeds[0].path()), ("/fav32.png", "/feed.xml"));
    assert!(p.links.iter().any(|l| l.to.path() == "/sports") && p.links.iter().any(|l| l.to.path() == "/a2"));
    assert_eq!(p.pictures.len(), 2, "{:?}", p.pictures);
    assert!(p.pictures[0].social && !p.pictures[1].social);
    assert!(matches!(&p.pictures[1].from, From::Web(u) if u.path() == "/img/yard-1600.webp"), "{:?}", p.pictures[1]);
    assert_eq!(p.pictures[1].words, "Tiles drying in the sun\nThe yard on a dry day in spring.");
    assert!(!p.shell && !p.noindex);
}

#[test]
fn a_manual_with_code_and_tables() {
    let p = open(include_str!("../tests/pages/docs.html"), "https://docs.example/pipes.html");
    let t = all(&p);
    assert_eq!(p.title, "Pipes");
    assert!(t.contains("```python3\ndef flow(tank):\n    for drop in tank:\n        yield drop * 2\n```"), "{t}");
    assert!(t.contains("## Making one\n\n### In Python\n\n"), "{t}");
    assert!(t.contains("## Options\n\nWhat can be set\n\n| Name | Default | Meaning |\n| --- | --- | --- |\n| width | 12 | In millimetres |\n| slope | 0.5 | Downhill, in per cent |"), "{t}");
    assert!(t.contains("1. Measure twice.\n2. Cut once.\n   - With a saw."), "{t}");
    assert!(t.contains("leak") && t.contains("pipe()") && !t.contains("Valves") && !t.contains("generator") && !t.contains("¶") && !t.contains("Copy") && !t.contains("1\n2\n3"), "{t}");
}

#[test]
fn a_thread_with_all_its_answers() {
    let p = open(include_str!("../tests/pages/forum.html"), "https://rail.example/t/28");
    let t = all(&p);
    assert!(["stands still for five minutes", "comes up the hill", "man with a flag", "old_rails"].iter().all(|s| t.contains(s)), "{t}");
    assert!(!t.contains("Powered") && !t.contains("Rules") && !t.contains("Next"), "{t}");
    assert_eq!(p.title, "Tram 28 stops for no reason?");
    assert!(p.pictures.is_empty(), "{:?}", p.pictures);
}

#[test]
fn a_product() {
    let p = open(include_str!("../tests/pages/product.html"), "https://shop.example/kannen/azul");
    let t = all(&p);
    assert!(["39,90 €", "Handbemalte Kanne", "| Inhalt | 1,2 Liter |", "| Höhe | 16 cm |"].iter().all(|s| t.contains(s)), "{t}");
    assert!(!t.contains("Teller Azul") && !t.contains("Impressum") && !t.contains("Warenkorb"), "{t}");
    assert_eq!((p.title.as_str(), p.sort.as_str(), p.lang.as_str()), ("Teekanne „Azul“, 1,2 l", "Product", "de"));
    // the shared picture is the same one, larger
    assert_eq!(addresses(&p), ["/p/azul-600x600.jpg"]);
    assert_eq!(p.pictures[0].words, "Teekanne mit blauem Muster");
}

#[test]
fn short_foreign_and_list_pages() {
    let p = open(include_str!("../tests/pages/short.html"), "https://a.example/");
    assert_eq!((p.title.as_str(), all(&p).as_str(), p.shell), ("Closed", "[]\nWe are back on Monday.", false));
    let p = open(include_str!("../tests/pages/greek.html"), "https://a.example/limani");
    let t = all(&p);
    assert!(t.contains("έφερναν σιτάρι") && t.contains("## Οι αποθήκες\n\nΟι τοίχοι") && !t.contains("δικαιώματα") && !t.contains("Αρχική"), "{t}");
    let p = open(include_str!("../tests/pages/links.html"), "https://a.example/links");
    assert!(all(&p).contains("- Seeds that need the cold\n- What earthworms do for soil"), "{}", all(&p));
    assert_eq!(p.links.len(), 5);
}

#[test]
fn empty_frames_are_told_from_short_pages() {
    let shell = |b: &str| open(&format!("<html><head><title>App</title><script src=/a.js></script></head><body>{b}</body></html>"), "https://a.example/").shell;
    assert!(shell("<div id=root></div>") && shell("<noscript>You need to enable JavaScript to run this app.</noscript><div id=app><p>Loading</p></div>") && shell("<app-main></app-main>"));
    assert!(!shell(&format!("<p>{}</p>", "Words that are really there. ".repeat(20))));
    assert!(!open("<html><title>x</title><body><p>Short, and that is all.</p></body></html>", "https://a.example/").shell);
    // an app that puts its text on buttons
    let list: String = ["pet", "store", "user", "order"].iter().map(|s| format!("<div><button><span>/{s}</span> <span>{}</span></button></div>", format!("What can be done with a {s}, and how to ask for it. ").repeat(5))).collect();
    assert!(all(&open(&format!("<body><p>An interface.</p>{list}</body>"), "https://a.example/")).contains("/order What can be done with a order"));
    // a short page with a counter in it
    assert!(!shell("<h1>Example</h1><p>This address is for use in examples, and there is nothing more to say about it than that.</p>"));
    // what a visitor without JavaScript is shown: a note with much around it, or the page itself
    let without = |t: &str| open(&format!("<html><head><title>App</title><script src=/a.js></script></head><body><noscript><style>{}</style><main>{t}</main></noscript><div id=app></div></body></html>", "p { color: red } ".repeat(70)), "https://a.example/");
    let note = without("<h1>This page requires JavaScript.</h1><p>Please turn on JavaScript in your browser and refresh the page to view its content.</p><p>For other programs there is <a href=/a.md>the page as Markdown</a>, without all that is around it.</p>");
    assert!(note.shell && !all(&note).contains("turn on"));
    let page = without(&format!("<h1>Seeds</h1><p>Better with JavaScript.</p><p>{}</p>", "Sow them in March, on a window that looks to the south. ".repeat(20)));
    assert!(!page.shell && all(&page).contains("Sow them in March"));
}

#[test]
fn what_a_page_asks_for() {
    let p = open("<head><meta name=robots content='noindex, NOFOLLOW'><meta http-equiv=refresh content='0; url=/new'><base href='https://a.example/sub/'></head><body><a href=x rel='nofollow ugc'>x</a><a href=y>y</a><a data-method=delete href=z>z</a>", "https://a.example/");
    assert!(p.noindex && p.nofollow && p.refresh.unwrap().path() == "/new");
    assert_eq!(p.links.iter().map(|l| (l.to.path(), l.nofollow)).collect::<Vec<_>>(), [("/sub/x", true), ("/sub/y", false)]);
}

#[test]
fn the_best_of_several_sizes() {
    let b = |s: &str| best_of(s, None).unwrap();
    assert_eq!(b("a.jpg 400w, b.jpg 1200w, c.jpg 2400w"), ("b.jpg".into(), 1200));
    assert_eq!(b("a.jpg 1800w,b.jpg 2400w").0, "a.jpg");
    assert_eq!(b("a.jpg 1x, b.jpg 2x"), ("b.jpg".into(), 1200));
    assert_eq!(b("/i/w_400,h_300/a.jpg 400w, /i/w_800,h_600/a.jpg 800w").0, "/i/w_800,h_600/a.jpg");
    let stem = |s: &str| picture_stem(&Url::parse(s).unwrap());
    assert_eq!(stem("https://a.example/i/t-300x200.jpg?w=3"), stem("https://a.example/i/t.jpg"));
    assert_ne!(stem("https://a.example/i?url=1.jpg"), stem("https://a.example/i?url=2.jpg"));
}

#[test]
fn tables_that_place_things_are_not_tables() {
    let row = |t: &str| format!("<tr><td></td><td></td><td>{t} said that the tram was late again, and that nobody had told them why it was.</td></tr>");
    let t = all(&open(&format!("<body><table>{}{}{}</table>", row("Ana"), row("Rui"), row("Eva")), "https://a.example/"));
    assert!(t.contains("Ana said") && t.contains("Eva said") && !t.contains('|'), "{t}");
    let t = all(&open("<body><table><tr><td>Line 28</td><td>every 9 minutes</td></tr><tr><td>Line 12</td><td>every 15 minutes</td></tr></table>", "https://a.example/"));
    assert!(t.contains("| Line 28 | every 9 minutes |\n| --- | --- |\n| Line 12 | every 15"), "{t}");
}

#[test]
fn a_page_nested_without_end_is_survived() {
    let from = std::time::Instant::now();
    let p = open(&format!("<body>{}<p>The end of it all, which is a long way down.</p>", "<div class=comment-list>".repeat(200_000)), "https://a.example/");
    assert!(p.parts.len() <= 1 && from.elapsed().as_secs() < 5, "{:?}", from.elapsed());
    // rows and points that nobody closes are not deep, and signs in a script are not tags
    let list = format!("<body><script>{}</script><ul>{}</ul>", "if (a<b) { x = '<div>' }".repeat(2000), "<li>Another line of a list that nobody closes, with <b>words</b>".repeat(3000));
    assert!(matches!(shallow(&list), Cow::Borrowed(_)));
    assert_eq!(shallow(&format!("{}<i>end</i>", "<div>".repeat(600))), format!("{}end", "<div>".repeat(500)));
}
