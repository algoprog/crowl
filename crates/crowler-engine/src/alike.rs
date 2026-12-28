//! What is like something that need not be among what Crowler keeps: a file, wherever it is, or a text. It is read as it
//! would be to be kept, but only as far as it takes to see what it is about, and nothing of it is written down.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crowler_core::config::{self, real};
use crowler_core::index::{Hit, Index};
use crowler_core::model::hash64;
use crowler_core::query::Filter;
use crowler_core::store::Todo;
use crowler_core::{Found, Kind, Millis, Part, now};
use crowler_files::kind_of;

use crate::background::opened;
use crate::batch::Unfit;
use crate::engine::{Engine, Place};
use crate::meaning::Meaning;

/// So many pictures of it are looked at: each takes a moment. None, where so many passages say what it is about.
const PICTURES: usize = 3;
const PASSAGES: usize = 3;
/// What is handed over lies in a folder of this name, and a number, while it is read.
const DESK: &str = "asked-";

pub enum Given {
    File(PathBuf),
    /// What is in a file, with its name.
    Handed(String, Vec<u8>),
    Text(String),
}

/// What a thing is about: its name, its first passages and what they mean.
pub struct Gist {
    title: String,
    texts: Vec<String>,
    meanings: Vec<Vec<f32>>,
}
/// That of the last few files, by what they were then. To look for things like one in another collection, or only among
/// mail, takes no reading again.
#[derive(Default)]
pub struct Gists(VecDeque<(String, Arc<Gist>)>);
impl Gists {
    fn of(&self, key: &str) -> Option<Arc<Gist>> {
        self.0.iter().find(|g| g.0 == key).map(|g| g.1.clone())
    }
    fn keep(&mut self, key: String, g: Arc<Gist>) {
        self.0.retain(|x| x.0 != key);
        self.0.push_back((key, g));
        if self.0.len() > 8 {
            self.0.pop_front();
        }
    }
}

/// A folder for what is only needed for a moment.
struct Desk(PathBuf);
impl Desk {
    fn new(e: &Engine) -> Result<Desk> {
        static N: AtomicU32 = AtomicU32::new(0);
        let at = e.dir.join(format!("{DESK}{}", N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&at)?;
        Ok(Desk(at))
    }
}
impl Drop for Desk {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}
/// Takes away what was left when Crowler was ended while it read something.
pub fn clear(dir: &Path) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(DESK)) {
        _ = if f.path().is_dir() { std::fs::remove_dir_all(f.path()) } else { std::fs::remove_file(f.path()) };
    }
}

impl Engine {
    /// Things most like what is given, the most alike first. The file itself is not among them.
    pub fn like(&self, p: &Place, given: Given, f: &Filter, limit: usize) -> Result<Vec<Hit>> {
        self.asked_at.store(now(), Ordering::Relaxed);
        let ix = p.ix();
        let (given, key, but) = match given {
            Given::Text(t) => {
                ensure!(!t.trim().is_empty(), Unfit("Say in `text` what to compare.".into()));
                (Given::Text(t), String::new(), None)
            }
            Given::Handed(name, bytes) => {
                // its ending says what it is; the rest may be no name for a file here
                let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
                let key = format!("\0{:016x} {name}", hash64(&[&STANDARD.encode(&bytes)]));
                (Given::Handed(name, bytes), key, None)
            }
            Given::File(typed) => {
                let at = real(&typed).ok_or_else(|| Unfit(format!("There is no file {}.", config::short(&typed.to_string_lossy()))))?;
                let kept = kept(ix, &at)?;
                if let Some((id, true)) = kept {
                    return ix.similar(id, f, limit);
                }
                let m = std::fs::metadata(&at)?;
                let key = format!("{} {} {:?}", at.display(), m.len(), changed(&m));
                (Given::File(at), key, kept.map(|k| k.0))
            }
        };
        let known = self.gists.lock().of(&key);
        let g = known.map_or_else(|| self.gist(ix, given, key), Ok)?;
        ix.like(&g.title, &g.texts, &g.meanings, but, f, limit)
    }

    fn gist(&self, ix: &Index, given: Given, key: String) -> Result<Arc<Gist>> {
        let (m, desk) = (self.meaning(), Desk::new(self)?);
        let found = match given {
            Given::Text(t) => Found { parts: vec![Part::text(t)], ..Found::new(Kind::Note, "", "") },
            Given::Handed(name, bytes) => {
                let ending = name.rsplit_once('.').map(|n| n.1).filter(|e| e.len() <= 12 && e.chars().all(char::is_alphanumeric));
                let at = desk.0.join(ending.map_or("given".into(), |e| format!("given.{e}")));
                std::fs::write(&at, bytes)?;
                self.beginning(&at, name, "", &desk)?
            }
            Given::File(at) => {
                let name = at.file_name().unwrap_or_default().to_string_lossy().into_owned();
                self.beginning(&at, name, &config::short(&at.parent().unwrap_or(&at).to_string_lossy()), &desk)?
            }
        };
        let title = found.title.clone();
        let all = ix.as_if_kept("files", found)?;
        let meanings = m.as_deref().map_or(vec![], |m| self.meanings(m, ix, &all, &desk.0));
        let g = Arc::new(Gist { title, texts: all.into_iter().map(|t| t.0.chunk.text).collect(), meanings });
        let mut last = self.gists.lock();
        let whole = match (self.meaning(), m) {
            // of another model by now, it would be compared with what it cannot be compared with
            (Some(now), Some(m)) => Arc::ptr_eq(&now, &m) && !g.meanings.is_empty(),
            (now, m) => now.is_none() && m.is_none(),
        };
        if whole && !key.is_empty() {
            last.keep(key, g.clone());
        }
        Ok(g)
    }

    /// A file as it would be kept, but only its beginning.
    fn beginning(&self, at: &Path, name: String, place: &str, desk: &Desk) -> Result<Found> {
        ensure!(!at.is_dir() || kind_of(&name) != Kind::File, Unfit(format!("“{name}” is a folder. Name a file that others are to be compared with.")));
        let mut r = crowler_files::read_beginning(at, &self.tools, &self.ix.config().indexing).with_context(|| format!("“{name}” cannot be read"))?;
        // (what is in it is compared, not what it is called)
        let empty = |p: &Part| matches!(p, Part::Text { text, .. } if text.trim().is_empty());
        if r.parts.iter().all(empty) {
            let why = r.warning.as_deref().and_then(|w| w.split(", so it is").next()).map_or(String::new(), |w| format!(" {}.", w.trim_end_matches('.')));
            return Err(Unfit(format!("Crowler finds nothing in “{name}” that it could compare.{why}")).into());
        }
        for (name, bytes) in std::mem::take(&mut r.keep) {
            std::fs::write(desk.0.join(name), bytes)?;
        }
        let m = std::fs::metadata(at)?;
        let mut f = Found::new(r.kind.unwrap_or_else(|| kind_of(&name)), at.to_string_lossy(), name);
        (f.open, f.place, f.author, f.people) = (f.ext.clone(), place.into(), r.author, r.people);
        (f.created, f.modified, f.mime, f.size, f.parts) = (r.created, changed(&m), r.mime, m.len(), r.parts);
        Ok(f)
    }

    /// What its passages mean, as far as they are worth learning. Nothing while there is nothing to compare it with: then
    /// its words have to do.
    fn meanings(&self, m: &Meaning, ix: &Index, all: &[(Todo, bool)], kept: &Path) -> Vec<Vec<f32>> {
        if ix.vectors().is_none_or(|v| v.is_empty()) {
            return vec![];
        }
        let (pictures, texts): (Vec<&Todo>, Vec<&Todo>) = all.iter().filter(|t| t.1).map(|t| &t.0).partition(|t| t.chunk.media.is_some());
        let of_texts = if texts.is_empty() { Ok(vec![]) } else { m.texts_apart(texts.iter().map(|t| ix.passage(t)).collect()) };
        let mut known: Vec<Vec<f32>> = of_texts.unwrap_or_default().into_iter().flatten().collect();
        if known.len() < PASSAGES && m.sees() {
            let look = |t: &&Todo| {
                let (p, squares) = opened(self, t, kept)?;
                let (before, after) = ix.around(t);
                m.picture(&p, &before, &after, squares).ok()
            };
            known.extend(pictures.iter().take(PICTURES).filter_map(look));
        }
        known
    }
}

fn changed(m: &std::fs::Metadata) -> Option<Millis> {
    m.modified().ok()?.duration_since(UNIX_EPOCH).ok().and_then(|t| Millis::try_from(t.as_millis()).ok())
}
/// The number of a file among what is kept, and whether it is there with what is in it, as that is now.
fn kept(ix: &Index, at: &Path) -> Result<Option<(u32, bool)>> {
    let path = at.to_string_lossy().into_owned();
    let Some(src) = ix.store.source_of("files")? else { return Ok(None) };
    let Some(i) = ix.store.by_ext(src, &[path])?.first().map(|id| ix.store.item(*id)).transpose()?.flatten() else { return Ok(None) };
    let m = std::fs::metadata(at)?;
    let same = i.size == m.len() && i.modified == changed(&m) && !ix.store.chunks_of(i.id, 0, 1)?.is_empty();
    Ok(Some((i.id, same)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_left_on_the_desk_goes() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("asked-3")).unwrap();
        for f in ["asked-3/given.pdf", "asked-0f3a", "settings.json"] {
            std::fs::write(d.path().join(f), "x").unwrap();
        }
        clear(d.path());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().flatten().map(|f| f.file_name()).collect::<Vec<_>>(), ["settings.json"]);
    }
}
