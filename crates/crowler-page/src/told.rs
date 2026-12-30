//! What a page says of its things (`details`), in words and numbers that people read.

use jiff::civil;
use serde_json::{Map, Value, json};

use crate::details::{Details, Thing, facts, is_text};

// ---- numbers as sites write them

/// "4.6", "4,6", "4.6/5".
pub(crate) fn decimal(v: &Value) -> Option<f64> {
    let n: Option<f64> = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.replace(',', ".");
            let s = &s[s.find(|c: char| c.is_ascii_digit())?..];
            s[..s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len())].trim_end_matches('.').parse().ok()
        }
        Value::Array(a) => a.first().and_then(decimal),
        _ => None,
    };
    n.filter(|n| n.is_finite())
}
/// A price: "1,299.00", "1.299,00 €", "$349".
pub(crate) fn amount(v: &Value) -> Option<f64> {
    let Value::String(s) = v else { return decimal(v) };
    let from = &s[s.find(|c: char| c.is_ascii_digit())?..];
    let part = |c: char| matches!(c, '.' | ',');
    let n: String = from.chars().take_while(|c| c.is_ascii_digit() || part(*c) || matches!(c, ' ' | '\'' | '’' | '\u{a0}' | '\u{202f}')).filter(|c| c.is_ascii_digit() || part(*c)).collect();
    let n = n.trim_end_matches(part);
    // the last of these signs is that of the fraction, but not where three digits follow it, as after a thousand
    let fraction = n.rfind(part).filter(|i| {
        let (sign, after) = (&n[*i..*i + 1], n.len() - i - 1);
        n.matches(sign).count() == 1 && (after != 3 || n.starts_with("0.") || n[..*i].contains(part))
    });
    let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
    let n = fraction.map_or_else(|| digits(n), |i| format!("{}.{}", digits(&n[..i]), &n[i + 1..]));
    n.parse().ok().filter(|n: &f64| n.is_finite())
}
/// How many: "1,283", "1.283", "1.2k".
pub(crate) fn count(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|n| *n >= 0.0).map(|n| n.round() as u64),
        Value::String(s) if s.trim_end().ends_with(['k', 'K']) => decimal(v).map(|n| (n * 1000.0).round() as u64),
        Value::String(s) => s.trim().split(' ').next()?.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok(),
        _ => None,
    }
}
/// How something is rated, and what would be best.
pub(crate) fn rating(r: &Thing) -> Option<(f64, f64)> {
    let said = r.get("ratingValue")?;
    let n = decimal(said).filter(|n| *n > 0.0)?;
    let usual = if said.as_str().is_some_and(|s| s.contains('%')) { 100.0 } else { [5.0, 10.0, 100.0].into_iter().find(|b| n <= *b)? };
    let best = r.get("bestRating").and_then(decimal).filter(|b| *b >= n).unwrap_or(usual);
    Some(((n * 100.0).round() / 100.0, best))
}
/// The seconds of "PT1H30M".
pub(crate) fn seconds(s: &str) -> Option<f64> {
    let s = s.trim().strip_prefix('P')?;
    let (mut all, mut n, mut time) = (0.0, String::new(), false);
    for c in s.chars() {
        let each = match c {
            'T' => {
                time = true;
                continue;
            }
            '0'..='9' | '.' | ',' => {
                n.push(if c == ',' { '.' } else { c });
                continue;
            }
            'Y' => 31_536_000.0,
            'M' if !time => 2_592_000.0,
            'W' => 604_800.0,
            'D' => 86_400.0,
            'H' => 3_600.0,
            'M' => 60.0,
            'S' => 1.0,
            _ => return None,
        };
        all += each * std::mem::take(&mut n).parse::<f64>().ok()?;
    }
    n.is_empty().then_some(all)
}

/// 5 rather than 5.0.
pub(crate) fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 { (n as i64).into() } else { n.into() }
}

fn long(seconds: f64) -> String {
    let s = seconds.round() as u64;
    let (days, h, min) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    // (of a film nobody wants to know the seconds)
    [(days, if days == 1 { "day" } else { "days" }), (h, "h"), (min, "min"), (if s < 600 { s % 60 } else { 0 }, "s")].iter().filter(|p| p.0 > 0).map(|(n, unit)| format!("{n} {unit}")).collect::<Vec<_>>().join(" ")
}
/// With a comma after each thousand, and a fraction only where there is one.
fn grouped(n: f64) -> String {
    let whole = n.abs().trunc() as u64;
    let digits = whole.to_string();
    let mut out: String = digits.chars().enumerate().flat_map(|(i, c)| (i > 0 && (digits.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([c])).collect();
    if (n.abs() - whole as f64) >= 0.005 {
        out += format!("{:.2}", n.abs().fract()).trim_matches('0');
    }
    if n < 0.0 { format!("-{out}") } else { out }
}
fn money(n: f64, of: &str) -> String {
    let mut all = grouped(n);
    if all.rfind('.').is_some_and(|i| i + 2 == all.len()) {
        all.push('0');
    }
    let sign = match of {
        "EUR" => "€",
        "USD" => "$",
        "GBP" => "£",
        "JPY" | "CNY" => "¥",
        "INR" => "₹",
        "KRW" => "₩",
        "BRL" => "R$",
        "CAD" => "CA$",
        "AUD" => "A$",
        "" => return all,
        of => return format!("{all} {of}"),
    };
    format!("{sign}{all}")
}

/// "InStock", "FULL_TIME" and "recipeYield" as people would write them.
fn split(word: &str) -> String {
    let mut out = String::new();
    let mut low = false;
    for c in word.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
        } else if c.is_uppercase() && low {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else if out.is_empty() {
            out.extend(c.to_uppercase());
        } else {
            out.extend(c.to_lowercase());
        }
        low = c.is_lowercase() || c.is_ascii_digit();
    }
    out
}
/// "2027-01-21T18:30:00+00:00" as "21 January 2027, 18:30": the time there, whatever the time is here.
fn when(s: &str) -> Option<String> {
    let there = s.len() >= 10 && s.is_ascii() && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-';
    let day: civil::Date = there.then(|| s[..10].parse().ok()).flatten()?;
    let time = s[10..].trim_start_matches(['T', ' ']);
    let time = (time.len() >= 5 && time.as_bytes()[2] == b':' && !time.starts_with("00:00")).then(|| &time[..5]);
    Some(format!("{}{}", day.strftime("%-d %B %Y"), time.map_or(String::new(), |t| format!(", {t}"))))
}

// ---- things in words

/// Properties whose value is a word of schema.org.
const WORDS: &[&str] = &["availability", "itemCondition", "eventStatus", "eventAttendanceMode", "suitableForDiet", "employmentType", "jobLocationType", "bookFormat", "itemAvailability", "gamePlatform", "applicationCategory", "returnPolicyCategory"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Any value in a few words.
pub(crate) fn plain(v: &Value) -> String {
    said("", v)
}
fn said(of: &str, v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) if of == "eventAttendanceMode" && s.ends_with("AttendanceMode") => match s.as_str() {
            "OnlineEventAttendanceMode" => "Online",
            "MixedEventAttendanceMode" => "In person and online",
            _ => "In person",
        }.into(),
        Value::String(s) if WORDS.contains(&of) && !s.contains(' ') => split(s.trim_end_matches("Condition").trim_end_matches("Diet").trim_start_matches("Event")),
        Value::String(s) => when(s).or_else(|| s.starts_with('P').then(|| seconds(s)).flatten().filter(|s| *s > 0.0).map(long)).unwrap_or_else(|| s.clone()),
        Value::Array(a) if a.iter().any(is_hours) => hours(a).join(", "),
        Value::Array(a) => a.iter().map(|v| said(of, v)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        Value::Object(o) if is_hours(v) => hours(std::slice::from_ref(&Value::Object(o.clone()))).join(", "),
        Value::Object(o) => thing(o),
    }
}
fn thing(o: &Thing) -> String {
    let get = |k: &str| o.get(k).map(|v| said(k, v)).filter(|s| !s.is_empty());
    let some = |keys: &[&str]| keys.iter().filter_map(|k| get(k)).collect::<Vec<_>>();
    let kind = o.get("type").and_then(Value::as_str).unwrap_or("");
    let currency = get("currency").or(get("priceCurrency")).unwrap_or_default();
    match kind {
        "PostalAddress" => {
            let town = some(&["postalCode", "addressLocality"]).join(" ");
            let mut all = vec![get("streetAddress").unwrap_or_default(), town, get("addressRegion").unwrap_or_default(), get("addressCountry").unwrap_or_default()];
            all.retain(|s| !s.is_empty());
            all.dedup();
            if all.is_empty() { get("name").unwrap_or_default() } else { all.join(", ") }
        }
        "AggregateRating" | "Rating" | "EndorsementRating" => match rating(o) {
            Some((n, best)) => {
                let of = o.get("ratingCount").or(o.get("reviewCount")).and_then(count).filter(|n| *n > 0);
                format!("{n} of {best}{}", of.map_or(String::new(), |n| format!(" ({} {})", grouped(n as f64), if n == 1 { "rating" } else { "ratings" })))
            }
            None => get("ratingValue").unwrap_or_default(),
        },
        "Offer" | "AggregateOffer" | "PriceSpecification" | "UnitPriceSpecification" | "CompoundPriceSpecification" => {
            let price = |k: &str| o.get(k).and_then(amount).map(|n| money(n, &currency));
            let costs = match (price("lowPrice"), price("highPrice")) {
                (Some(a), Some(b)) if a != b => Some(format!("{a}–{b}")),
                (a, b) => price("price").or(a).or(b),
            };
            let costs = costs.or_else(|| o.get("priceSpecification").map(|p| said("", p)).filter(|s| !s.is_empty()));
            let all: Vec<String> = costs.into_iter().chain(get("availability").map(|s| s.to_lowercase())).collect();
            match (get("name").or(get("sku")), all.is_empty()) {
                (Some(name), false) => format!("{name}: {}", all.join(", ")),
                (name, _) => name.unwrap_or(all.join(", ")),
            }
        }
        "GeoCoordinates" => some(&["latitude", "longitude"]).join(", "),
        "VirtualLocation" => ["Online".to_string()].into_iter().chain(get("name").or(get("url"))).collect::<Vec<_>>().join(", "),
        "PropertyValue" => {
            let v = get("value").or_else(|| quantity(o, "")).unwrap_or_default();
            let v = [Some(v), get("unitText")].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
            get("name").map_or(v.clone(), |n| if v.is_empty() { n } else { format!("{n}: {v}") })
        }
        "HowToSection" => [get("name"), get("itemListElement").or(get("steps"))].into_iter().flatten().collect::<Vec<_>>().join(": "),
        "HowToStep" | "HowToDirection" | "HowToTip" | "HowToSupply" | "HowToTool" | "Answer" | "Comment" | "ListItem" => get("text").or(get("name")).or(get("item")).or(get("itemListElement")).unwrap_or_default(),
        "NutritionInformation" => {
            let first = get("calories");
            let rest = o.iter().filter(|(k, _)| !matches!(k.as_str(), "type" | "calories" | "servingSize")).map(|(k, v)| format!("{} {}", label(k.trim_end_matches("Content")).to_lowercase(), said(k, v)));
            first.into_iter().chain(rest).collect::<Vec<_>>().join(", ")
        }
        "InteractionCounter" => {
            let did = o.get("interactionType").and_then(|t| t.as_str().or_else(|| t.get("type").and_then(Value::as_str))).unwrap_or("").trim_end_matches("Action");
            let what = [("Watch", "views"), ("View", "views"), ("Listen", "plays"), ("Play", "plays"), ("Like", "likes"), ("Comment", "comments"), ("Share", "shares"), ("Follow", "followers"), ("Subscribe", "followers"), ("Write", "posts"), ("Download", "downloads"), ("Install", "installs")];
            let what = what.iter().find(|w| w.0 == did).map_or_else(|| split(did).to_lowercase(), |w| w.1.to_string());
            o.get("userInteractionCount").and_then(count).map_or(String::new(), |n| format!("{} {what}", grouped(n as f64)).trim_end().to_string())
        }
        "Review" | "UserReview" | "CriticReview" => {
            let by = [get("author"), get("reviewRating")].into_iter().flatten().collect::<Vec<_>>().join(", ");
            [by, some(&["name", "reviewBody"]).join(". ")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": ")
        }
        _ => {
            if let Some(s) = quantity(o, &currency) {
                return s;
            }
            let name = get("name").or(get("headline")).or(get("legalName"));
            match (name, get("address")) {
                (Some(name), Some(at)) if !at.contains(&name) => format!("{name}, {at}"),
                (Some(name), _) => name,
                (None, Some(at)) => at,
                _ => o.iter().filter(|(k, _)| *k != "type").take(6).map(|(k, v)| (k, said(k, v))).filter(|(_, v)| !v.is_empty()).map(|(k, v)| if k == "url" { v } else { format!("{} {v}", label(k).to_lowercase()) }).collect::<Vec<_>>().join(", "),
            }
        }
    }
}
/// "4.2 kg", "€50,000–€60,000 a year".
fn quantity(o: &Thing, currency: &str) -> Option<String> {
    if let Some(Value::Object(inner)) = o.get("value") {
        return quantity(inner, currency);
    }
    let one = |k: &str| {
        let v = o.get(k)?;
        amount(v).map(|n| if currency.is_empty() { v.as_str().map_or_else(|| grouped(n), String::from) } else { money(n, currency) }).or_else(|| v.as_str().map(String::from))
    };
    let n = match (one("minValue"), one("maxValue")) {
        (Some(a), Some(b)) if a != b => format!("{a}–{b}"),
        (a, b) => one("value").or(a).or(b)?,
    };
    let unit = o.get("unitText").or(o.get("unitCode")).and_then(Value::as_str).unwrap_or("");
    let unit = match unit.to_uppercase().as_str() {
        "KGM" => "kg",
        "GRM" => "g",
        "LBR" => "lb",
        "ONZ" => "oz",
        "MTR" => "m",
        "CMT" => "cm",
        "MMT" => "mm",
        "KMT" => "km",
        "SMI" => "miles",
        "INH" => "in",
        "FOT" => "ft",
        "MTK" => "m²",
        "FTK" => "sq ft",
        "LTR" => "l",
        "MLT" => "ml",
        "WTT" => "W",
        "KWT" => "kW",
        "KWH" => "kWh",
        "VLT" => "V",
        "CEL" => "°C",
        "BAR" => "bar",
        "4L" => "MB",
        "E34" => "GB",
        "HUR" | "HOUR" if !currency.is_empty() => "an hour",
        "DAY" if !currency.is_empty() => "a day",
        "WEEK" if !currency.is_empty() => "a week",
        "MON" | "MONTH" if !currency.is_empty() => "a month",
        "ANN" | "YEAR" if !currency.is_empty() => "a year",
        "HUR" => "h",
        "C62" | "EA" | "PCE" | "H87" => "",
        _ => unit,
    };
    Some(if unit.is_empty() { n } else { format!("{n} {unit}") })
}

fn is_hours(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("OpeningHoursSpecification")
}
/// "Tuesday–Friday 08:00–18:00", one for each time.
fn hours(all: &[Value]) -> Vec<String> {
    let mut out: Vec<(Vec<usize>, String)> = vec![];
    for o in all {
        let time = |k: &str| o.get(k).and_then(Value::as_str).map(|t| t.chars().take(5).collect::<String>());
        let open = match (time("opens"), time("closes")) {
            (Some(a), Some(b)) if a == b => if a == "00:00" { "closed" } else { "all day" }.into(),
            (Some(a), Some(b)) => format!("{a}–{b}"),
            _ => "closed".to_string(),
        };
        let named = |v: &Value| v.as_str().or(v.get("name").and_then(Value::as_str)).and_then(|d| DAYS.iter().position(|day| d.len() >= 2 && day.to_lowercase().starts_with(&d.to_lowercase())));
        let days: Vec<usize> = match o.get("dayOfWeek") {
            Some(Value::Array(a)) => a.iter().filter_map(named).collect(),
            Some(v) => named(v).into_iter().collect(),
            None => vec![],
        };
        match out.iter_mut().find(|x| x.1 == open && !x.0.is_empty() && !days.is_empty()) {
            Some(x) => x.0.extend(days),
            None => out.push((days, open)),
        }
    }
    out.into_iter().map(|(mut days, open)| {
        days.sort();
        days.dedup();
        let mut runs: Vec<(usize, usize)> = vec![];
        for d in days {
            match runs.last_mut() {
                Some(r) if r.1 + 1 == d => r.1 = d,
                _ => runs.push((d, d)),
            }
        }
        let named: Vec<String> = runs.iter().map(|(a, b)| match b - a { 0 => DAYS[*a].to_string(), 1 => format!("{}, {}", DAYS[*a], DAYS[*b]), _ => format!("{}–{}", DAYS[*a], DAYS[*b]) }).collect();
        [named.join(", "), open].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    }).collect()
}

// ---- a thing with all that is known of it

/// Properties in the order in which they say most, with what they are called here. All others come after them.
const NAMES: &[(&str, &str)] = &[
    ("startDate", "Begins"), ("endDate", "Ends"), ("eventStatus", "Status"), ("location", "Where"), ("jobLocation", "Where"), ("address", "Address"), ("openingHoursSpecification", "Open"), ("openingHours", "Open"), ("telephone", "Phone"), ("priceRange", "Prices"),
    ("hiringOrganization", "Company"), ("baseSalary", "Pay"), ("employmentType", "Employment"), ("jobLocationType", "Work from"), ("brand", "Brand"), ("manufacturer", "Maker"), ("model", "Model"), ("author", "By"), ("creator", "Made by"), ("director", "Director"), ("actor", "With"), ("performer", "With"), ("organizer", "Organised by"),
    ("totalTime", "Time"), ("prepTime", "Preparing"), ("cookTime", "Cooking"), ("performTime", "Doing it"), ("recipeYield", "Makes"), ("recipeIngredient", "Ingredients"), ("ingredients", "Ingredients"), ("supply", "What you need"), ("tool", "Tools"), ("recipeInstructions", "Steps"), ("step", "Steps"), ("nutrition", "Nutrition"), ("suitableForDiet", "Diet"),
    ("positiveNotes", "For it"), ("negativeNotes", "Against it"), ("color", "Colour"), ("material", "Material"), ("size", "Size"), ("weight", "Weight"), ("height", "Height"), ("width", "Width"), ("depth", "Depth"), ("category", "Category"), ("genre", "Genre"), ("duration", "Length"), ("timeRequired", "Time"), ("numberOfPages", "Pages"),
    ("datePublished", "Published"), ("dateCreated", "Made"), ("dateModified", "Changed"), ("datePosted", "Posted"), ("validThrough", "Until"), ("publisher", "Publisher"), ("isPartOf", "In"), ("articleSection", "Section"), ("operatingSystem", "Runs on"), ("applicationCategory", "Category"), ("softwareVersion", "Version"), ("fileSize", "Size"),
    ("servesCuisine", "Cuisine"), ("recipeCuisine", "Cuisine"), ("recipeCategory", "Category"), ("amenityFeature", "Has"), ("numberOfRooms", "Rooms"), ("floorSize", "Floor"), ("isbn", "ISBN"), ("doi", "DOI"), ("issn", "ISSN"), ("sku", "Article number"), ("mpn", "Maker's number"), ("gtin", "GTIN"), ("gtin13", "GTIN"), ("gtin12", "GTIN"), ("gtin14", "GTIN"), ("gtin8", "GTIN"),
    ("arxivId", "arXiv"), ("interactionStatistic", "Counted"), ("keywords", "Keywords"), ("wordCount", "Words"), ("sameAs", "Also at"), ("geo", "On the map"), ("eventAttendanceMode", "Held"),
];
/// Told in another way, or shown already.
const ELSEWHERE: &[&str] = &["type", "name", "headline", "url", "image", "logo", "photo", "aggregateRating", "reviewRating", "review", "reviews", "offers", "additionalProperty", "mainEntity", "itemListElement", "hasOfferCatalog", "description", "about", "text", "reviewBody", "reviewCount", "ratingCount", "hasVariant", "alternativeHeadline"];

/// Sorts of things that go by another name with people. All others by their own: "Tourist attraction".
const KINDS: &[(&str, &str)] = &[
    ("FAQPage", "Questions and answers"), ("QAPage", "Question"), ("VideoObject", "Video"), ("AudioObject", "Sound"), ("PodcastEpisode", "Episode"), ("BreadcrumbList", "Where it is"), ("ItemList", "List"), ("OfferCatalog", "List"), ("SoftwareApplication", "App"), ("MobileApplication", "App"), ("WebApplication", "App"),
    ("SoftwareSourceCode", "Code"), ("VideoGame", "Game"), ("TVSeries", "Series"), ("TVEpisode", "Episode"), ("CafeOrCoffeeShop", "Café"), ("FoodEstablishment", "Restaurant"), ("LocalBusiness", "Business"), ("ScholarlyArticle", "Paper"), ("NewsArticle", "News"), ("ReportageNewsArticle", "News"), ("BlogPosting", "Post"), ("SocialMediaPosting", "Post"),
    ("DiscussionForumPosting", "Discussion"), ("JobPosting", "Job"), ("ProductGroup", "Product"), ("IndividualProduct", "Product"), ("HowTo", "How to do it"), ("CreativeWork", "Work"), ("WebPage", "Page"), ("ItemPage", "Page"), ("CollectionPage", "Page"), ("AboutPage", "Page"), ("ContactPage", "Page"), ("NewsMediaOrganization", "Organization"),
];
fn kind_name(kind: &str) -> String {
    KINDS.iter().find(|k| k.0 == kind).map_or_else(|| split(kind), |k| k.1.to_string())
}
fn label(k: &str) -> String {
    NAMES.iter().find(|n| n.0 == k).map_or_else(|| split(k), |n| n.1.to_string())
}
fn each(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        Some(v) => std::slice::from_ref(v),
        None => &[],
    }
}

/// What is known of a thing beside its name, its ratings and its price: names, each with one or more values.
fn rows(t: &Thing) -> Vec<(String, Vec<String>)> {
    // (that something is held as planned goes without saying)
    let planned = |k: &str| k == "eventStatus" && t[k].as_str() == Some("EventScheduled");
    let mut keys: Vec<&String> = t.keys().filter(|k| !ELSEWHERE.contains(&k.as_str()) && !planned(k)).collect();
    keys.sort_by_key(|k| NAMES.iter().position(|n| n.0 == k.as_str()).unwrap_or(NAMES.len()));
    let mut out: Vec<(String, Vec<String>)> = vec![];
    let mut put = |name: String, mut all: Vec<String>| {
        all.retain(|v| !v.is_empty());
        match out.iter_mut().find(|r| r.0 == name) {
            _ if all.is_empty() => {}
            Some(r) => all.into_iter().for_each(|v| if !r.1.contains(&v) { r.1.push(v) }),
            None => out.push((name, all)),
        }
    };
    for k in keys {
        let v = &t[k.as_str()];
        let all = match v {
            Value::Array(a) if a.iter().any(is_hours) => hours(a),
            Value::Object(o) if o.contains_key("itemListElement") => each(o.get("itemListElement")).iter().map(plain).collect(),
            // sections of a recipe, each with its steps
            v if matches!(k.as_str(), "recipeInstructions" | "step") => each(Some(v)).iter().flat_map(|s| match s.get("itemListElement") {
                Some(steps) if s.get("type").and_then(Value::as_str) == Some("HowToSection") => each(Some(steps)).iter().map(plain).collect(),
                _ => plain(s).split('\n').map(String::from).collect::<Vec<_>>(),
            }).collect(),
            v => each(Some(v)).iter().map(|v| said(k, v)).collect(),
        };
        put(label(k), all);
    }
    // names and values that its makers chose themselves
    for p in each(t.get("additionalProperty")) {
        match (p.get("name").map(plain), p.as_object()) {
            (Some(name), Some(o)) => {
                let value = plain(p);
                put(name.clone(), vec![value.strip_prefix(&format!("{name}: ")).unwrap_or(&value).to_string()].into_iter().filter(|v| *v != name && !o.is_empty()).collect());
            }
            _ => put("More".into(), vec![plain(p)]),
        }
    }
    let offers = each(t.get("offers"));
    for (k, name) in [("itemCondition", "Condition"), ("seller", "Sold by"), ("priceValidUntil", "Price until"), ("validFrom", "On sale from")] {
        let mut all: Vec<String> = offers.iter().filter_map(|o| o.get(k)).map(|v| said(k, v)).collect();
        all.dedup();
        put(name.into(), all);
    }
    let ways: Vec<&Value> = offers.iter().flat_map(|o| if o.get("offers").is_some() { each(o.get("offers")) } else { std::slice::from_ref(o) }).chain(each(t.get("hasVariant"))).collect();
    if ways.len() > 1 {
        put("Offers".into(), ways.iter().map(|o| match o.as_object() {
            Some(v) if v.contains_key("offers") => [plain(o), v.get("offers").map(plain).unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": "),
            _ => plain(o),
        }).collect());
    }
    out
}

/// A review as it is shown: by whom, when, how it rates, and what it says.
fn review(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let text = |k: &str| o.get(k).map(plain).filter(|s| !s.is_empty());
    let mut out = Map::new();
    let mut put = |k: &str, v: Option<Value>| if let Some(v) = v { out.insert(k.into(), v); };
    if let Some((n, best)) = o.get("reviewRating").and_then(|r| each(Some(r)).first()).and_then(Value::as_object).and_then(rating) {
        put("rating", Some(number(n)));
        put("best", Some(number(best)));
    }
    put("title", text("name").or(text("headline")).map(Value::from));
    put("text", text("reviewBody").or(text("description")).or(text("text")).map(Value::from));
    put("by", text("author").or(text("creator")).map(Value::from));
    put("at", o.get("datePublished").or(o.get("dateCreated")).and_then(|d| if let Value::Array(a) = d { a.first() } else { Some(d) }).cloned());
    (out.contains_key("text") || out.contains_key("title") || out.contains_key("rating")).then(|| out.into())
}
/// A question with its answers, the accepted one first.
fn question(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let asked = ["name", "text"].iter().find_map(|k| o.get(*k)).map(plain).filter(|s| !s.is_empty())?;
    let answers: Vec<String> = ["acceptedAnswer", "suggestedAnswer"].iter().flat_map(|k| each(o.get(*k))).map(plain).filter(|s| !s.is_empty()).collect();
    (!answers.is_empty()).then(|| json!({"asked": asked, "answers": answers}))
}

/// The things of a page as they are shown: for each what it is and is called, `facts`, `rows` of a name and its values,
/// `reviews`, `questions`, and the things it lists. `text`: that of the page, of which nothing is said again.
pub fn shown(things: &[Value], text: &str) -> Vec<Value> {
    let known = folded(text);
    things.iter().filter_map(Value::as_object).map(|t| {
        let kind = t.get("type").and_then(Value::as_str).unwrap_or("");
        let mut out = json!({"type": kind_name(kind), "name": t.get("name").or(t.get("headline")).map(plain).unwrap_or_default(), "facts": facts(t)});
        if let Some(u) = t.get("url").and_then(Value::as_str) {
            out["url"] = u.into();
        }
        let about = ["description", "reviewBody", "text", "about"].iter().filter_map(|k| t.get(*k)).map(plain).find(|a| !a.is_empty() && !known.contains(&folded(a.chars().take(90).collect::<String>().as_str())));
        if let Some(a) = about {
            out["about"] = a.into();
        }
        let mut all = rows(t);
        let listed = each(t.get("itemListElement"));
        if kind == "BreadcrumbList" {
            all.insert(0, ("Path".into(), vec![listed.iter().map(plain).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" › ")]));
        } else if !listed.is_empty() {
            let items: Vec<Value> = listed.iter().filter_map(|l| {
                let o = l.get("item").filter(|i| i.is_object()).unwrap_or(l).as_object()?;
                let name = o.get("name").or(o.get("headline")).map(plain).or_else(|| Some(plain(l))).filter(|n| !n.is_empty())?;
                Some(json!({"name": name, "note": glance(&facts(o)), "url": o.get("url").or(l.get("url")).cloned().unwrap_or_default()}))
            }).collect();
            out["items"] = items.into();
        }
        out["rows"] = all.into_iter().map(|(name, values)| json!({"name": name, "values": values})).collect::<Vec<_>>().into();
        for (k, all) in [("reviews", each(t.get("review").or(t.get("reviews"))).iter().filter_map(review).collect::<Vec<_>>()), ("questions", each(t.get("mainEntity")).iter().filter_map(question).collect())] {
            if !all.is_empty() {
                out[k] = all.into();
            }
        }
        out
    }).collect()
}

/// What is known of a thing at a glance, in a line: "4.6 of 5 (1,283 ratings) · €349 · in stock".
pub fn glance(f: &Map<String, Value>) -> String {
    let n = |k: &str| f.get(k).and_then(Value::as_f64);
    let s = |k: &str| f.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let mut all: Vec<String> = vec![];
    all.extend(s("status").map(|s| split(s.trim_start_matches("Event")).to_lowercase()));
    all.extend(s("starts").map(|d| when(d).unwrap_or_else(|| d.into())));
    if let (Some(r), Some(best)) = (n("rating"), n("best")) {
        all.push(format!("{r} of {best}{}", n("ratings").map_or(String::new(), |n| format!(" ({} {})", grouped(n), if n == 1.0 { "rating" } else { "ratings" }))));
    }
    if let Some(low) = n("price") {
        let of = s("currency").unwrap_or("");
        let low = if low == 0.0 { "free".into() } else { money(low, of) };
        all.push(n("price_to").map_or(low.clone(), |high| format!("{low}–{}", money(high, of))));
    }
    all.extend(s("pay").map(String::from));
    all.extend(s("stock").map(|s| split(s).to_lowercase()));
    all.extend(s("where").map(String::from));
    all.extend(n("minutes").map(|m| long(m * 60.0)));
    all.join(" · ")
}

/// Letters and digits alone, to tell whether something is said already.
fn folded(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What a page says only for programs, as text that can be searched and read: what it is about at a glance, what is
/// known of it, and what people say about it. `text`: what one reads on the page anyway.
pub(crate) fn words(d: &Details, text: &str) -> Option<String> {
    const MOST: usize = 14_000;
    let t = d.things.first()?.as_object()?;
    let kind = t.get("type").and_then(Value::as_str).unwrap_or("");
    let known = folded(text);
    let new = |s: &str| { let s = folded(s); !s.is_empty() && !known.contains(&s) };
    // (what matters of an article is its text)
    let plain_text = d.facts.is_empty() && is_text(kind);
    let mut out: Vec<String> = vec![];
    if !d.facts.is_empty() {
        out.push(glance(&d.facts));
    }
    if !plain_text && !kind.is_empty() {
        for (name, values) in rows(t) {
            // (a short value may stand on the page for something else)
            let left: Vec<String> = values.into_iter().filter(|v| (new(v) || v.len() < 12) && new(&format!("{name}{v}")) && !v.starts_with("http")).collect();
            if !left.is_empty() {
                out.push(format!("{name}: {}", left.join(if left.len() > 3 { "\n" } else { ", " })));
            }
        }
    }
    let on_page = |s: &str| !new(&s.chars().take(80).collect::<String>());
    for r in each(t.get("review").or(t.get("reviews"))).iter().filter_map(review) {
        let s = |k: &str| r.get(k).map(plain).unwrap_or_default();
        if !s("text").is_empty() && !on_page(&s("text")) {
            let by = [Some(s("by")).filter(|b| !b.is_empty()), r.get("rating").map(|n| format!("{n} of {}", r["best"]))].into_iter().flatten().collect::<Vec<_>>().join(", ");
            out.push(format!("Review{}: {}", if by.is_empty() { String::new() } else { format!(" by {by}") }, [s("title"), s("text")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(". ")));
        }
    }
    for q in each(t.get("mainEntity")).iter().filter_map(question) {
        let answers: Vec<String> = each(q.get("answers")).iter().map(plain).filter(|a| !on_page(a)).collect();
        if !answers.is_empty() {
            out.push(format!("{}\n{}", plain(&q["asked"]), answers.join("\n")));
        }
    }
    out.retain(|l| !l.trim().is_empty());
    let mut left = MOST;
    let all: Vec<String> = out.into_iter().take_while(|l| { let fits = l.len() <= left; left = left.saturating_sub(l.len()); fits }).collect();
    (!all.is_empty()).then(|| all.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_as_sites_write_them() {
        for (s, n) in [("349.00", 349.0), ("1,299.00", 1299.0), ("1.299,00 €", 1299.0), ("$ 1,299", 1299.0), ("1.299", 1299.0), ("12,5", 12.5), ("39,-", 39.0), ("1 299,90 kr", 1299.9), ("0.125", 0.125), ("1.234.567", 1234567.0), ("1'299.50", 1299.5)] {
            assert_eq!(amount(&s.into()), Some(n), "{s}");
        }
        assert_eq!((amount(&"free".into()), amount(&json!(12.5)), decimal(&"4,6".into()), decimal(&"4.625/5".into())), (None, Some(12.5), Some(4.6), Some(4.625)));
        assert_eq!(["1,283", "1.283", "1283 reviews", "1.2k"].map(|s| count(&s.into())), [Some(1283), Some(1283), Some(1283), Some(1200)]);
        let of = |v: Value| rating(v.as_object().unwrap());
        assert_eq!((of(json!({"ratingValue": "4,6"})), of(json!({"ratingValue": 8.1})), of(json!({"ratingValue": "92%"})), of(json!({"ratingValue": 4, "bestRating": 10})), of(json!({"ratingValue": 0}))), (Some((4.6, 5.0)), Some((8.1, 10.0)), Some((92.0, 100.0)), Some((4.0, 10.0)), None));
        // (who says that the best is less than what was given is wrong about the best)
        assert_eq!(of(json!({"ratingValue": 9, "bestRating": 5})), Some((9.0, 10.0)));
        assert_eq!(["PT1H30M", "P0DT0H25M0S", "PT90S", "P1DT2H", "25 min", "PT"].map(seconds), [Some(5400.0), Some(1500.0), Some(90.0), Some(93_600.0), None, Some(0.0)]);
    }

    #[test]
    fn values_in_words() {
        let is = |v: Value, s: &str| assert_eq!(plain(&v), s);
        is(json!("2027-01-21T18:30:00+00:00"), "21 January 2027, 18:30");
        is(json!("2027-01-21"), "21 January 2027");
        is(json!("PT1H5M"), "1 h 5 min");
        is(json!("Powder"), "Powder");
        is(json!({"type": "PostalAddress", "streetAddress": "Rua das Flores 12", "postalCode": "1200-195", "addressLocality": "Lisbon", "addressCountry": "PT"}), "Rua das Flores 12, 1200-195 Lisbon, PT");
        is(json!({"type": "Place", "name": "The café", "address": "Rua das Flores 12"}), "The café, Rua das Flores 12");
        is(json!({"type": "QuantitativeValue", "value": 4.2, "unitCode": "KGM"}), "4.2 kg");
        is(json!({"type": "MonetaryAmount", "currency": "EUR", "value": {"type": "QuantitativeValue", "minValue": 50000, "maxValue": 60000, "unitText": "YEAR"}}), "€50,000–€60,000 a year");
        is(json!({"type": "AggregateRating", "ratingValue": 4.6, "reviewCount": "1283"}), "4.6 of 5 (1,283 ratings)");
        is(json!([{"type": "Offer", "name": "Adults", "price": 20, "priceCurrency": "EUR"}, {"type": "Offer", "price": "7.50", "priceCurrency": "SEK", "availability": "InStock"}]), "Adults: €20, 7.50 SEK, in stock");
        let open = |days: Value, a: &str, b: &str| json!({"type": "OpeningHoursSpecification", "dayOfWeek": days, "opens": a, "closes": b});
        is(json!([open(json!(["Tuesday", "Wednesday", "Thursday"]), "08:00", "18:00"), open(json!("Friday"), "08:00:00", "18:00:00"), open(json!(["Saturday", "Sunday"]), "09:30", "19:00")]), "Tuesday–Friday 08:00–18:00, Saturday, Sunday 09:30–19:00");
        assert_eq!(["OfflineEventAttendanceMode", "OnlineEventAttendanceMode", "In the garden"].map(|s| said("eventAttendanceMode", &s.into())), ["In person", "Online", "In the garden"]);
        assert_eq!((said("availability", &"InStock".into()), said("employmentType", &"FULL_TIME".into()), said("itemCondition", &"UsedCondition".into()), split("CafeOrCoffeeShop")), ("In stock".into(), "Full time".into(), "Used".into(), "Cafe or coffee shop".into()));
        assert_eq!([1299.0, 1299.5, 0.99, 1234567.0, 100.04].map(grouped), ["1,299", "1,299.5", "0.99", "1,234,567", "100.04"]);
        assert_eq!((money(1299.5, "USD"), money(20.0, "EUR"), money(-0.5, "")), ("$1,299.50".into(), "€20".into(), "-0.50".into()));
    }
}
