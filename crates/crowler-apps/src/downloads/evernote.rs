//! Evernote's export (.enex): one file for each notebook, with the notes and all that is attached to them.

use std::collections::HashSet;

use anyhow::{Result, anyhow};
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use crowler_core::{Kind, Part};
use quick_xml::events::Event;
use quick_xml::reader::Reader;

use super::pack::Entry;
use super::{Desk, Items, Set, short, words};
use crate::recipe::is_picture;
use crate::{address, text, times};

const DOCUMENTS: usize = 8;
/// A larger attachment is only named.
const ATTACHED: usize = 60 << 20;

#[derive(Default)]
struct Note {
    title: String,
    content: String,
    created: String,
    updated: String,
    tags: Vec<String>,
    url: String,
    author: String,
    due: String,
    /// What is to be done, and whether it is.
    tasks: Vec<(String, bool)>,
    files: Vec<Attached>,
}

#[derive(Default)]
struct Attached {
    data: String,
    mime: String,
    name: String,
}

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let files = set.those(|e| e.ending() == "enex");
    let Some(mut items) = desk.part("notes", &files)? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| notes(e, &mut items, desk))?;
    }
    items.end(desk);
    Ok(())
}

fn notes(e: &Entry, items: &mut Items, desk: &mut Desk) -> Result<()> {
    let wrong = |_| anyhow!("it is damaged, or not in the form expected");
    let mut r = Reader::from_reader(e.lines()?);
    let mut buf = vec![];
    let mut path: Vec<String> = vec![];
    let mut now = Note::default();
    // when the notes of this file were made
    let mut times = HashSet::new();
    let mut said = String::new();
    loop {
        buf.clear();
        match r.read_event_into(&mut buf).map_err(wrong)? {
            Event::Start(t) => {
                path.push(t.name().into_inner().to_string());
                said.clear();
                match path.last().map(String::as_str) {
                    Some("note") => now = Note::default(),
                    Some("resource") => now.files.push(Attached::default()),
                    Some("task") => now.tasks.push(Default::default()),
                    _ => {}
                }
            }
            // an attachment is megabytes of letters
            Event::Text(t) if said.len() < ATTACHED * 2 => said.push_str(&t),
            Event::GeneralRef(t) => said.push_str(&text::entities(&format!("&{};", &*t))),
            Event::CData(t) => said.push_str(&t),
            Event::End(_) => {
                let name = path.pop().unwrap_or_default();
                let mut words = std::mem::take(&mut said);
                if !matches!(name.as_str(), "content" | "data") {
                    words = words.trim().to_string();
                }
                let file = now.files.last_mut();
                match (path.last().map_or("", String::as_str), name.as_str()) {
                    ("en-export", "note") => note(std::mem::take(&mut now), e.stem(), &mut times, items, desk)?,
                    ("note", "title") => now.title = words,
                    ("note", "content") => now.content = words,
                    ("note", "created") => now.created = words,
                    ("note", "updated") => now.updated = words,
                    ("note", "tag") => now.tags.push(words),
                    ("note-attributes", "source-url") => now.url = words,
                    ("note-attributes", "author") => now.author = words,
                    ("note-attributes", "reminder-time") => now.due = words,
                    ("task", "title") => {
                        if let Some(t) = now.tasks.last_mut() {
                            t.0 = words;
                        }
                    }
                    ("task", "taskStatus") => {
                        if let Some(t) = now.tasks.last_mut() {
                            t.1 = words == "completed";
                        }
                    }
                    ("resource", "data") => {
                        if let Some(f) = file {
                            f.data = words;
                        }
                    }
                    ("resource", "mime") => {
                        if let Some(f) = file {
                            f.mime = words;
                        }
                    }
                    ("resource-attributes", "file-name") => {
                        if let Some(f) = file {
                            f.name = words;
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof if path.is_empty() => return Ok(()),
            Event::Eof => return Err(anyhow!("it ends in the middle")),
            _ => {}
        }
    }
}

fn note(n: Note, notebook: &str, times: &mut HashSet<String>, items: &mut Items, desk: &mut Desk) -> Result<()> {
    // a file saved a second time beside the first
    let notebook = notebook.strip_suffix(')').and_then(|b| b.rsplit_once(" (")).filter(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())).map_or(notebook, |(b, _)| b);
    // a note has no name of its own in the export: when it was made never changes. Notes that were brought in from
    // elsewhere can all be of the same second: there the title tells them apart
    let alone = !n.created.is_empty() && times.insert(n.created.clone());
    let id = short(&[notebook, &n.created, if alone { "" } else { &n.title }]);
    if items.has(&id) {
        return Ok(());
    }
    let mut f = items.make(Kind::Note, &id, if n.title.trim().is_empty() { "Untitled" } else { &n.title });
    f.place = format!("Evernote / {notebook}");
    // the app has no address that opens a note by what the export says of it
    f.open = address::clean(&n.url).map(|a| a.address).unwrap_or_else(|| "evernote://".into());
    f.author = n.author;
    f.created = times::written(&n.created);
    f.modified = times::written(&n.updated);
    words(&mut f, &text::from_html(&page(&n.content)));
    let tasks: Vec<String> = n.tasks.iter().filter(|(t, _)| !t.is_empty()).map(|(t, done)| format!("- [{}] {t}", if *done { "x" } else { " " })).collect();
    words(&mut f, &tasks.join("\n"));
    if !n.tags.is_empty() {
        words(&mut f, &format!("Tags: {}", n.tags.join(", ")));
        f.extra.insert("tags".into(), n.tags.into());
    }
    if let Some(due) = times::written(&n.due) {
        f.extra.insert("due".into(), due.into());
    }
    // the padding at the end is not always there
    let base = GeneralPurpose::new(&STANDARD, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));
    let mut documents = 0;
    for a in n.files {
        let mut raw = a.data.into_bytes();
        raw.retain(|b| !b.is_ascii_whitespace());
        let bytes = base.decode(&raw).unwrap_or_default();
        let picture = a.mime.starts_with("image/") || is_picture(std::path::Path::new(&a.name));
        let media = if picture && bytes.len() < ATTACHED { desk.picture_of(bytes.clone()) } else { None };
        let title = f.title.clone();
        match media {
            Some(media) => f.parts.push(Part::Picture { media, place: a.name, words: title, page: false }),
            None => {
                if !a.name.is_empty() {
                    f.parts.push(Part::text(format!("[{}]", a.name)));
                }
                if !picture && !a.mime.starts_with("video/") && !a.mime.starts_with("audio/") && !bytes.is_empty() && bytes.len() < ATTACHED && documents < DOCUMENTS {
                    documents += 1;
                    let inside = crowler_core::source::Sink::inside(&mut desk.out, &a.name, &a.mime, &bytes);
                    f.parts.extend(inside);
                }
            }
        }
    }
    items.add(desk, f)
}

/// The page of a note, with its ticks as words and without what the user locked with a password.
fn page(content: &str) -> String {
    // what comes before is about the form
    let mut rest = &content[content.find("<en-note").unwrap_or(0)..];
    let mut page = String::with_capacity(rest.len());
    while let Some((before, after)) = rest.split_once("<en-crypt") {
        page.push_str(before);
        rest = after.split_once("</en-crypt>").map_or("", |(_, after)| after);
    }
    page.push_str(rest);
    // a box in the text, and since 2020 lists of them
    for (from, to) in [
        ("<en-todo checked=\"true\"", "[x] <en-todo-done"),
        ("<en-todo checked='true'", "[x] <en-todo-done"),
        ("<en-todo ", "[ ] <en-todo-open "),
        ("<en-todo/", "[ ] <en-todo-open/"),
        ("<en-todo>", "[ ] <en-todo-open>"),
        ("<li style=\"--en-checked:true;\"><div>", "<li><div>[x] "),
        ("<li style=\"--en-checked:true;\">", "<li>[x] "),
        ("<li style=\"--en-checked:false;\"><div>", "<li><div>[ ] "),
        ("<li style=\"--en-checked:false;\">", "<li>[ ] "),
    ] {
        if page.contains(from) {
            page = page.replace(from, to);
        }
    }
    page
}
