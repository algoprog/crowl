use super::*;
use pictures::best_of;
use serde_json::json;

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

/// A page with this in its head and on it.
fn saying(head: &str, body: &str) -> Page {
    open(&format!("<html><head><title>Lumo espresso machine | Bean &amp; Brew</title>{head}</head><body><main><h1>Lumo espresso machine</h1><p>It is for small kitchens, and it stands beside the sink.</p>{body}</main></body></html>"), "https://shop.example/lumo?from=mail")
}
fn ld(v: serde_json::Value) -> String {
    format!("<script type='application/ld+json'>{v}</script>")
}
fn fact(p: &Page, k: &str) -> serde_json::Value {
    p.details.facts.get(k).cloned().unwrap_or_default()
}
fn kinds(p: &Page) -> Vec<&str> {
    p.details.things.iter().map(|t| t["type"].as_str().unwrap_or("")).collect()
}

#[test]
fn a_product_with_its_price_and_reviews() {
    let review = |by: &str, stars: u8, text: &str| json!({"@type": "Review", "author": {"@type": "Person", "name": by, "@id": "#p"}, "datePublished": "2026-11-02", "reviewBody": text, "reviewRating": {"@type": "Rating", "ratingValue": stars}});
    let p = saying(&ld(json!([{"@context": "https://schema.org", "@type": "Product", "name": "Lumo espresso machine", "sku": "L-15", "brand": {"@type": "Brand", "name": "Lumo &amp; Sons"}, "image": ["/a.jpg", "/b.jpg"], "description": "<p>A machine<br>of 15 bar.</p>",
        "weight": {"@type": "QuantitativeValue", "value": 4.2, "unitCode": "KGM"}, "additionalProperty": [{"@type": "PropertyValue", "name": "Pressure", "value": "15 bar"}],
        "aggregateRating": {"@type": "AggregateRating", "ratingValue": "4.6", "reviewCount": "1283", "bestRating": "5"}, "offers": {"@type": "Offer", "price": "349.00", "priceCurrency": "EUR", "availability": "https://schema.org/InStock", "priceValidUntil": "2027-01-31"},
        "review": [review("Ines M.", 5, "Warms up in 40 seconds."), review("Paulo R.", 4, "It is for small kitchens, and it stands beside the sink.")]},
        {"@type": "WebSite", "name": "Bean & Brew", "potentialAction": {"@type": "SearchAction"}}, {"@type": "BreadcrumbList", "itemListElement": [{"@type": "ListItem", "position": 1, "name": "Coffee"}, {"@type": "ListItem", "position": 2, "item": {"@id": "https://shop.example/machines", "name": "Machines"}}]}])), "");
    assert_eq!(kinds(&p), ["Product", "BreadcrumbList"]);
    assert_eq!(serde_json::Value::Object(p.details.facts.clone()), json!({"is": "Product", "rating": 4.6, "best": 5, "ratings": 1283, "price": 349, "currency": "EUR", "stock": "InStock", "by": "Lumo & Sons"}));
    assert_eq!((glance(&p.details.facts).as_str(), &p.details.things[0]["description"], &p.details.things[0]["image"][0]), ("4.6 of 5 (1,283 ratings) · €349 · in stock", &json!("A machine of 15 bar."), &json!("https://shop.example/a.jpg")));
    // found by what only programs were told, without what stands on the page anyway
    let (name, words) = p.parts.last().unwrap();
    assert_eq!((name.as_str(), p.text_len()), (DETAILS, all(&open("<body><main><p>It is for small kitchens, and it stands beside the sink.</p></main></body>", "https://a.example/")).len() - 3));
    assert!(["Brand: Lumo & Sons", "Weight: 4.2 kg", "Pressure: 15 bar", "Review by Ines M., 5 of 5: Warms up in 40 seconds."].iter().all(|s| words.contains(s)) && !words.contains("Paulo") && !words.contains("shop.example"), "{words}");
    let all = shown_details(&p.details.things, "It is for small kitchens");
    assert_eq!((&all[0]["reviews"][1], &all[1]["rows"]), (&json!({"by": "Paulo R.", "at": "2026-11-02", "rating": 4, "best": 5, "text": "It is for small kitchens, and it stands beside the sink."}), &json!([{"name": "Path", "values": ["Coffee › Machines"]}])));
    assert!(all[0]["rows"].as_array().unwrap().contains(&json!({"name": "Price until", "values": ["31 January 2027"]})), "{all:#?}");
}

#[test]
fn what_is_marked_on_the_elements() {
    let p = saying("", r##"<div itemscope itemtype="http://schema.org/Product" itemref="more"><span itemprop="name">Lumo espresso machine</span><a itemprop="url" href="/lumo">Here</a><img itemprop="image" src="/a.jpg">
        <div itemprop="aggregateRating" itemscope itemtype="http://schema.org/AggregateRating"><b itemprop="ratingValue">4,8</b> of 5, <span itemprop="ratingCount">412</span> ratings</div>
        <div itemprop="offers" itemscope itemtype="http://schema.org/Offer"><meta itemprop="priceCurrency" content="EUR"><b itemprop="price" content="1299.00">1.299 €</b><link itemprop="availability" href="http://schema.org/OutOfStock"></div>
        <div itemprop="review" itemscope itemtype="http://schema.org/Review"><i itemprop="author">Hanne</i> <time itemprop="datePublished" datetime="2026-08-30">last summer</time><p itemprop="reviewBody">The pump wakes up the house.</p></div>
        <div itemprop="review" itemscope itemtype="http://schema.org/Review"><i itemprop="author">Tom</i><p itemprop="reviewBody">Fine for me.</p></div></div><p id="more"><span itemprop="color">Steel</span></p>"##);
    assert_eq!((glance(&p.details.facts).as_str(), kinds(&p)), ("4.8 of 5 (412 ratings) · €1,299 · out of stock", vec!["Product"]));
    let t = &p.details.things[0];
    assert_eq!((&t["color"], &t["review"][0]["datePublished"], &t["review"][1]["author"], &t["image"], &t["url"]), (&json!("Steel"), &json!("2026-08-30"), &json!("Tom"), &json!("https://shop.example/a.jpg"), &json!("https://shop.example/lumo")));
    // the other way to do so, and one that is not meant
    let p = saying("", r#"<div vocab="https://schema.org/" typeof="Recipe"><h2 property="name">Lumo espresso machine cake</h2><meta property="totalTime" content="PT45M"><span property="aggregateRating" typeof="AggregateRating"><b property="ratingValue">4.5</b></span></div>"#);
    assert_eq!((glance(&p.details.facts).as_str(), kinds(&p)), ("4.5 of 5 · 45 min", vec!["Recipe"]));
    assert!(saying("<meta property='og:title' content='Lumo'>", "<b property='name'>x</b>").details.things.is_empty());
}

#[test]
fn things_that_name_each_other() {
    // as a well-known plugin writes it, for a text with a recipe in it
    let p = saying(&ld(json!({"@context": "https://schema.org", "@graph": [
        {"@type": ["WebPage", "ItemPage"], "@id": "https://shop.example/lumo", "url": "https://shop.example/lumo", "name": "Lumo", "isPartOf": {"@id": "#site"}, "datePublished": "2026-01-01"}, {"@type": "WebSite", "@id": "#site", "name": "Bean"},
        {"@type": "Article", "@id": "#a", "headline": "Lumo espresso machine", "author": {"@id": "#ines"}, "publisher": {"@id": "#org"}, "mainEntityOfPage": {"@id": "https://shop.example/lumo"}, "articleBody": "It is for small kitchens."},
        {"@type": "Person", "@id": "#ines", "name": "Ines", "sameAs": ["https://a.example"], "worksFor": {"@id": "#org"}}, {"@type": "Organization", "@id": "#org", "name": "Bean & Brew", "founder": {"@id": "#ines"}, "aggregateRating": {"@type": "AggregateRating", "ratingValue": 4.9, "ratingCount": 9000}},
        {"@type": "Recipe", "name": "Cake for the Lumo espresso machine", "mainEntityOfPage": "https://shop.example/lumo", "author": {"@id": "#ines"}, "prepTime": "PT10M", "cookTime": "PT35M", "recipeIngredient": ["Flour", "Coffee"], "recipeInstructions": [{"@type": "HowToSection", "name": "Dough", "itemListElement": [{"@type": "HowToStep", "text": "Mix it."}, {"@type": "HowToStep", "text": "Let it rest."}]}],
            "nutrition": {"@type": "NutritionInformation", "calories": "310 kcal", "fatContent": "12 g"}}]})), "");
    assert_eq!(kinds(&p), ["Recipe", "Article"], "who is only named by others is not told by itself");
    assert_eq!((glance(&p.details.facts).as_str(), &p.details.things[1]["author"]), ("45 min", &json!({"type": "Person", "name": "Ines"})));
    let rows = shown_details(&p.details.things, "")[0]["rows"].clone();
    assert!([json!({"name": "Ingredients", "values": ["Flour", "Coffee"]}), json!({"name": "Steps", "values": ["Mix it.", "Let it rest."]}), json!({"name": "Nutrition", "values": ["310 kcal, fat 12 g"]})].iter().all(|r| rows.as_array().unwrap().contains(r)), "{rows:#}");
}

#[test]
fn a_page_is_not_rated_by_what_it_only_mentions() {
    let product = |name: &str, at: &str, stars: f32| json!({"@type": "Product", "name": name, "url": at, "aggregateRating": {"@type": "AggregateRating", "ratingValue": stars, "ratingCount": 9}, "offers": {"@type": "Offer", "price": 10, "priceCurrency": "EUR"}});
    // many of a kind, and none is this page
    let p = saying(&ld(json!([product("Tico", "/tico", 4.0), product("Nino", "/nino", 5.0)])), "");
    assert!(p.details.facts.is_empty() && p.details.things.len() == 2 && p.parts.iter().all(|x| x.0 != DETAILS));
    // but one of them may be
    let p = saying(&ld(json!([product("Tico", "/tico", 4.0), product("Lumo espresso machine", "/lumo", 4.5)])), "");
    assert_eq!((fact(&p, "rating"), kinds(&p).len()), (json!(4.5), 2));
    // the shop itself, which stands on each of its pages
    let shop = json!({"@type": "CafeOrCoffeeShop", "name": "Bean & Brew", "address": {"@type": "PostalAddress", "addressLocality": "Lisbon"}, "openingHours": "Mo-Fr 08:00-18:00", "aggregateRating": {"@type": "AggregateRating", "ratingValue": 4.9, "ratingCount": 900}});
    assert!(saying(&ld(shop.clone()), "").details.facts.is_empty());
    let home = open(&format!("<head><title>Coffee in Lisbon</title>{}</head><body><p>Come by.</p></body>", ld(shop)), "https://shop.example/");
    assert_eq!(fact(&home, "rating"), json!(4.9));
    // a review by itself belongs to what it names
    let p = saying(&ld(json!([product("Lumo espresso machine", "/lumo", 4.5), {"@type": "Review", "itemReviewed": {"@type": "Product", "name": "Lumo espresso machine"}, "author": "Ana", "reviewBody": "Good."}])), "");
    assert_eq!((kinds(&p), &p.details.things[0]["review"]["author"]), (vec!["Product"], &json!("Ana")));
}

#[test]
fn prices_in_the_head_and_scripts_with_mistakes() {
    let p = saying("<meta property='og:type' content='product'><meta property='product:price:amount' content='1,299.00'><meta property='product:price:currency' content='usd'><meta property='product:availability' content='in stock'><meta name='twitter:label1' content='Sizes'><meta name='twitter:data1' content='M, L'>", "");
    assert_eq!((glance(&p.details.facts).as_str(), kinds(&p)), ("$1,299 · in stock", vec!["Product"]));
    assert!(p.parts.last().unwrap().1.contains("Sizes: M, L"));
    // what an article is about and how long it takes is known, but nobody has to search for it
    let p = saying("<meta property='og:type' content='article'><meta property='article:section' content='Care'><meta property='article:tag' content='coffee'><meta property='article:tag' content='water'>", "");
    assert_eq!((&p.details.things[0]["keywords"], p.parts.len()), (&json!(["coffee", "water"]), 1));
    // line breaks in a text, a comma and a semicolon too many, a comment around it, and two in one
    let p = saying("<script type='application/ld+json'><!-- {\"@type\": \"Product\", \"name\": \"Lumo espresso\n machine\", \"color\": \"Bob\\'s red\", \"offers\": [{\"@type\": \"Offer\", \"price\": 5,}, ],} ; {\"@type\": \"Event\", \"name\": \"Evening\"} --></script>", "");
    assert_eq!((kinds(&p), &p.details.things[0]["color"], fact(&p, "price")), (vec!["Product", "Event"], &json!("Bob's red"), json!(5)));
    // and one that ties a knot
    let p = saying(&ld(json!([{"@id": "#a", "@type": "Product", "name": "Lumo espresso machine", "isRelatedTo": {"@id": "#b"}}, {"@id": "#b", "@type": "Product", "name": "Tico", "isRelatedTo": {"@id": "#a"}}])), "");
    assert!(p.details.things.len() <= 2 && p.details.things[0].to_string().len() < 400, "{:?}", p.details.things);
}
