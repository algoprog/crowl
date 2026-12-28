//! Goodreads: the library as one table, a book a line.

use anyhow::Result;
use crowler_core::Kind;

use super::csv::Table;
use super::{Desk, Set, dates, words};
use crate::text;

pub fn goodreads(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "csv" && Table::open(e).is_ok_and(|t| t.head.iter().any(|h| h == "book id")));
    let Some(mut items) = desk.part("books", &files)? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| {
            let mut t = Table::open(e)?;
            while let Some(r) = t.next()? {
                let (id, title, author) = (r.get("Book Id"), r.get("Title"), r.get("Author"));
                if id.is_empty() || title.is_empty() {
                    continue;
                }
                let mut f = items.make(Kind::Document, id, title);
                f.author = author.split_whitespace().collect::<Vec<_>>().join(" ");
                f.people = std::iter::once(f.author.as_str()).chain(r.get("Additional Authors").split(',').map(str::trim)).filter(|n| !n.is_empty()).map(str::to_string).collect();
                let shelf = r.get("Exclusive Shelf");
                f.place = if shelf.is_empty() { "Goodreads".into() } else { format!("Goodreads / {shelf}") };
                f.open = format!("https://www.goodreads.com/book/show/{id}");
                f.created = dates::day(r.get("Date Added"), true);
                let read = dates::day(r.get("Date Read"), true);
                f.used = read;
                f.uses = r.get("Read Count").parse().unwrap_or(u32::from(read.is_some()));
                let mut lines = vec![format!("{title}\n{}", f.people.join(", "))];
                let stars = r.get("My Rating").parse::<u32>().unwrap_or(0);
                if stars > 0 {
                    lines.push(format!("My rating: {stars} of 5"));
                    f.extra.insert("rating".into(), stars.into());
                }
                for said in [r.get("My Review"), r.get("Private Notes")] {
                    lines.push(if said.contains('<') { text::from_html(said) } else { said.to_string() });
                }
                let shelves = r.get("Bookshelves");
                if !shelves.is_empty() {
                    lines.push(format!("Shelves: {shelves}"));
                }
                lines.push([r.get("Publisher"), r.get("Year Published")].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", "));
                // written as ="9780123456789", so that a spreadsheet leaves it alone
                let number = |c: &str| r.get(c).trim_matches(['=', '"']).to_string();
                let isbn = [number("ISBN13"), number("ISBN")].into_iter().find(|n| !n.is_empty()).map(|n| format!("ISBN {n}")).unwrap_or_default();
                lines.push(isbn);
                words(&mut f, &lines.into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n"));
                items.add(desk, f)?;
            }
            Ok(())
        })?;
    }
    items.end(desk);
    Ok(())
}
