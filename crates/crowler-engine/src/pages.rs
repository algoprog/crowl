//! The text and pictures of pages the browser keeps: bookmarks, and pages visited often. Read as a visitor, so only
//! what is public, and looked at again now and then.

use std::collections::HashMap;

use anyhow::{Result, bail};
use crowler_core::model::hash64;
use crowler_core::source::{Done, Sink};
use crowler_core::{Kind, Millis, now, said};
use crowler_crawl::Trouble;

use crate::engine::Engine;
use crate::intake::Intake;

const DAY: Millis = 86_400_000;
/// Read in one go. The rest follows a minute later, so that websites get their turn in between.
const AT_ONCE: usize = 300;
/// So many that cannot be reached in a row: perhaps it is not them.
const IN_A_ROW: usize = 6;

/// Reads what is due. `again` is set when there is more.
pub fn read(e: &Engine, out: &mut Intake, again: &mut Option<Millis>) -> Result<Done> {
    let c = e.ix.config();
    let often = c.browsers.read_pages == "often";
    let of: Vec<String> = c.browsers.on.iter().filter_map(|b| e.ix.store.source_of(b).transpose()).collect::<Result<Vec<_>>>()?.iter().map(u16::to_string).collect();
    let which = format!("i.src IN ({}) AND i.kind IN ({}, {}) AND (i.starred = 1 OR i.kind = {} {})", of.join(","), Kind::Page as u8, Kind::Bookmark as u8, Kind::Bookmark as u8, if often { "OR i.uses >= 5" } else { "" });
    let mut want: Vec<(String, u32)> = e.ix.store.listed(&which, &[])?.into_iter().map(|i| (if i.open.is_empty() { i.ext } else { i.open }, i.uses)).filter(|(u, _)| u.starts_with("http")).collect();
    // each once, the most used first
    want.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    want.dedup_by(|a, b| a.0 == b.0);
    want.sort_by_key(|w| std::cmp::Reverse(w.1));
    let have = e.ix.store.read_times(out.src)?;
    // no longer kept by the browser: no longer kept here
    let wanted: std::collections::HashSet<&str> = want.iter().map(|w| w.0.as_str()).collect();
    have.keys().filter(|u| !wanted.contains(u.as_str())).for_each(|u| out.gone(u));

    let t = now();
    let name = |u: &str| format!("{:x}", hash64(&[u]));
    // those that could not be read, by the hash of their address, with when to try them again
    let mut later: HashMap<String, Millis> = serde_json::from_str(&out.cursor()).unwrap_or_default();
    later.retain(|_, at| *at > t);
    let mut due: Vec<String> = want.iter().map(|w| &w.0).filter(|u| have.get(*u).is_none_or(|at| t - at > 30 * DAY) && !later.contains_key(&name(u))).cloned().collect();
    if due.len() > AT_ONCE {
        due.truncate(AT_ONCE);
        *again = Some(t + 60_000);
    }
    let (mut n, all, mut row) = (0, due.len() as u64, vec![]);
    let r = e.crawler()?.read_pages(&due, out, |out, u, got| {
        n += 1;
        out.progress(n, all);
        match got {
            Ok(mut f) => {
                row.clear();
                f.ext = u.into();
                out.put(f)?;
            }
            Err(err) => {
                let trouble = err.downcast_ref::<Trouble>();
                later.insert(name(u), t + if trouble.is_some_and(Trouble::passes) { DAY } else { 30 * DAY });
                if matches!(trouble, Some(Trouble::NoSuchHost | Trouble::Connect | Trouble::Slow)) {
                    row.push(name(u));
                    if row.len() == IN_A_ROW && !e.crawler()?.online() {
                        row.iter().for_each(|u| _ = later.remove(u));
                        bail!("There is no internet connection at the moment.");
                    }
                }
                out.warn(format!("{u}: {}", said(&err)));
            }
        }
        Ok(!out.stop())
    });
    out.set_cursor(&serde_json::to_string(&later)?);
    r?;
    out.progress(all, all);
    Ok(Done::Part)
}
