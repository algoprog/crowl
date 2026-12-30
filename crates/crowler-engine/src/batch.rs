//! Items as others hand them in: the app from online accounts, other programs over the API.

use std::collections::{HashMap, HashSet};

use anyhow::{Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crowler_core::source::{Done, Sink};
use crowler_core::{Found, Kind, Media, Millis, Part, said};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::engine::Engine;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Batch {
    pub items: Vec<Handed>,
    /// Still there and not changed, by id.
    pub same: Vec<String>,
    pub gone: Vec<String>,
    pub keep: Vec<Kept>,
    pub warnings: Vec<String>,
    pub progress: Option<(u64, u64)>,
    pub cursor: Option<String>,
    /// "whole" or "part": this was the last batch.
    pub done: Option<String>,
    pub error: Option<String>,
}

/// A picture or a document that goes with the items of the same batch.
#[derive(Deserialize)]
pub struct Kept {
    pub name: String,
    /// Base64.
    pub data: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Handed {
    pub id: String,
    /// Left out: a note, or what the file is.
    pub kind: String,
    pub title: String,
    /// What opens it.
    pub url: String,
    pub place: String,
    pub author: String,
    pub people: Vec<String>,
    pub created: Option<Millis>,
    pub modified: Option<Millis>,
    pub version: String,
    pub mime: String,
    pub size: u64,
    pub starred: bool,
    /// Not said: as the settings are.
    pub learn: Option<bool>,
    pub text: String,
    pub parts: Vec<HandedPart>,
    /// The name of a document in `keep`: it is read, and what is in it added to the parts.
    pub file: String,
    /// The collections it is in, by id or name.
    pub collections: Vec<String>,
    pub extra: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct HandedPart {
    pub text: String,
    pub place: String,
    /// The name of a picture in `keep`.
    pub picture: String,
    pub page: bool,
}

/// What was handed over makes no item: the mistake is its sender's.
#[derive(Debug)]
pub struct Unfit(pub String);
impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Unfit {}

impl Batch {
    /// Puts all of it into the index.
    pub fn take(self, e: &Engine, out: &mut dyn Sink) -> Result<()> {
        let documents: HashSet<String> = self.items.iter().map(|i| i.file.clone()).filter(|f| !f.is_empty()).collect();
        let (mut pictures, mut files) = (HashMap::new(), HashMap::new());
        for k in self.keep {
            let bytes = STANDARD.decode(k.data).map_err(|_| Unfit(format!("“{}” under `keep` is not Base64", k.name)))?;
            if documents.contains(&k.name) {
                files.insert(k.name, bytes);
            } else {
                let m = out.keep(&k.name, &bytes)?;
                pictures.insert(k.name, m);
            }
        }
        for h in self.items {
            let document = files.get(&h.file).map(|b| (h.file.clone(), h.mime.clone(), b));
            let own_kind = !h.kind.is_empty();
            let mut f = h.found(&pictures)?;
            if let Some((name, mime, bytes)) = document {
                // the name of the file says what it is, whatever goes before it to tell it from others
                let name = name.rsplit('/').next().unwrap_or(&name);
                match crowler_files::read_bytes(bytes, name, &mime, &e.tools, &e.ix.config().indexing) {
                    Ok(mut r) => {
                        r.settle(out)?;
                        if !own_kind {
                            f.kind = r.kind.or(f.kind);
                        }
                        f.created = f.created.or(r.created);
                        f.size = if f.size == 0 { bytes.len() as u64 } else { f.size };
                        if f.mime.is_empty() {
                            f.mime = r.mime;
                        }
                        f.parts.extend(r.parts);
                        if let Some(w) = r.warning {
                            out.warn(format!("{name}: {w}"));
                        }
                    }
                    Err(err) => out.warn(format!("{name}: {}", said(&err))),
                }
            }
            out.put(f)?;
        }
        self.same.iter().for_each(|x| out.same(x));
        self.gone.iter().for_each(|x| out.gone(x));
        self.warnings.into_iter().for_each(|w| out.warn(w));
        if let Some((done, all)) = self.progress {
            out.progress(done, all);
        }
        Ok(())
    }

    /// How far the reading got, when this is its last batch.
    pub fn end(&self) -> Option<Done> {
        self.done.as_ref().map(|d| if d == "whole" { Done::Whole } else { Done::Part })
    }
}

impl Handed {
    fn found(self, pictures: &HashMap<String, Media>) -> Result<Found> {
        if self.id.is_empty() {
            bail!(Unfit("an item without an id".into()));
        }
        let kind = match self.kind.as_str() {
            "" => if self.file.is_empty() { Kind::Note } else { Kind::File },
            k => Kind::from_id(k).ok_or_else(|| Unfit(format!("“{k}” is not a kind Crowler knows. It knows {}.", Kind::ALL.iter().map(|k| k.id()).collect::<Vec<_>>().join(", "))))?,
        };
        let mut parts: Vec<Part> = vec![];
        if !self.text.is_empty() {
            parts.push(Part::text(self.text));
        }
        parts.extend(self.parts.into_iter().map(|p| match pictures.get(&p.picture) {
            Some(m) => Part::Picture { media: m.clone(), place: p.place, words: p.text, page: p.page },
            None => Part::at(p.text, p.place),
        }));
        Ok(Found { ext: self.id, kind: Some(kind), title: self.title, open: self.url, place: self.place, author: self.author, people: self.people, created: self.created, modified: self.modified, version: self.version, mime: self.mime, size: self.size, uses: 0, used: None, starred: self.starred, words_only: self.learn == Some(false), collections: self.collections, parts, to_read: vec![], extra: self.extra, details: vec![] })
    }
}
