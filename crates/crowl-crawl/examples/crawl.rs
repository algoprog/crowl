//! Reads a website into memory and says what it found:
//! cargo run --release -p crowl-crawl --example crawl -- <address> [--pages N] [--depth N] [--js auto|always|never]
//!   [--obscura PATH] [--pictures] [--screenshots] [--pause MS] [--at-once N] [--text] [--again] [--save FOLDER]

use anyhow::{Context, Result, bail};
use crowl_core::Part;
use crowl_core::config::Site;
use crowl_core::source::Tray;
use crowl_crawl::{Crawler, Tools};

fn main() -> Result<()> {
    let mut site = Site { id: "example".into(), pages: 20, depth: 2, pictures: false, screenshots: false, ..Default::default() };
    let mut tools = Tools::default();
    let (mut text, mut again, mut save) = (false, false, None);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().with_context(|| format!("{a} needs a value"));
        match a.as_str() {
            "--pages" => site.pages = value()?.parse()?,
            "--depth" => site.depth = value()?.parse()?,
            "--js" => site.javascript = value()?,
            "--pause" => site.pause_ms = value()?.parse()?,
            "--at-once" => site.at_once = value()?.parse()?,
            "--obscura" => tools.obscura = Some(value()?.into()),
            "--save" => save = Some(std::path::PathBuf::from(value()?)),
            "--pictures" => site.pictures = true,
            "--screenshots" => site.screenshots = true,
            "--text" => text = true,
            "--again" => again = true,
            _ if a.starts_with("--") => bail!("{a} is not known"),
            _ => site.start.push(a),
        }
    }
    let dir = std::env::temp_dir().join(format!("crowl-crawl-{}", std::process::id()));
    let crawler = Crawler::new(&dir, tools)?;
    let mut tray = Tray::new();
    let done = crawler.crawl(&site, &mut tray, false);
    let status = crawler.status(&site.id);
    let second = if again && done.is_ok() { Some(crawler.crawl(&site, &mut Tray { items: tray.items.clone(), ..Tray::new() }, true)) } else { None };
    let remembered: u64 = std::fs::read_dir(&dir)?.flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum();
    let _ = std::fs::remove_dir_all(&dir);
    let r = done?;
    for f in tray.items.values() {
        let (mut letters, mut pictures) = (0, 0);
        for p in &f.parts {
            match p {
                Part::Text { text, .. } => letters += text.chars().count(),
                Part::Picture { .. } => pictures += 1,
            }
        }
        println!("{}\n  {} · {letters} letters in {} parts, {pictures} pictures{}", f.open, f.title, f.parts.len() - pictures, if f.author.is_empty() { String::new() } else { format!(" · by {}", f.author) });
        if text {
            for p in &f.parts {
                match p {
                    Part::Text { text, place } => println!("    [{place}]\n{}", text.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n")),
                    Part::Picture { words, page, .. } => println!("    ({}) {}", if *page { "the page as seen" } else { "picture" }, words.replace('\n', " / ")),
                }
            }
        }
    }
    if let Some(to) = save {
        for (name, bytes) in &tray.kept {
            let file = to.join(name);
            std::fs::create_dir_all(file.parent().unwrap_or(&to))?;
            std::fs::write(file, bytes)?;
        }
    }
    tray.warnings.iter().for_each(|w| println!("! {w}"));
    status?.left_out.iter().for_each(|(why, n)| println!("- {n} left out: {why}"));
    let seconds = r.ms as f64 / 1000.0;
    println!("\n{} pages read, {} kept, {} failed, {} pictures, {:.1} MB in {seconds:.1} s: {:.1} pages a second", r.read, r.new, r.failed, r.pictures, r.bytes as f64 / 1e6, r.read as f64 / seconds.max(0.001));
    println!("{} KB of pictures kept, and {} KB to remember the site by", tray.kept.values().map(Vec::len).sum::<usize>() / 1024, remembered / 1024);
    if let Some(r) = second.transpose()? {
        println!("a second time: {} pages read, {} the same, {} changed, {} new, {:.2} MB in {:.1} s", r.read, r.same, r.changed, r.new, r.bytes as f64 / 1e6, r.ms as f64 / 1000.0);
    }
    if r.need_code > 0 {
        println!("{} of them stay empty without their own code. Give --obscura PATH to run it.", r.need_code);
    }
    Ok(())
}
