//! Spotify: what was played, the playlists and the library. The account data has the plays of the last year, the
//! "extended streaming history" all of them, with more about each.

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use crowler_core::{Kind, Millis};
use serde_json::Value;

use super::json::{each, list, text};
use super::pack::Entry;
use super::{Desk, Items, Set, dates, short, words};

/// A shorter play was a skip.
const LISTENED: f64 = 30_000.0;

/// Something that was played, with how often.
#[derive(Default)]
struct Track {
    title: String,
    /// The artist, or the show an episode is of.
    by: String,
    album: String,
    open: String,
    place: &'static str,
    video: bool,
    first: Millis,
    last: Millis,
    plays: u32,
    saved: bool,
}

/// All that was played, whichever file it is in.
#[derive(Default)]
pub struct Plays {
    all: BTreeMap<String, Track>,
    /// Plays that were counted, by the minute they ended: both histories have the last year.
    seen: HashSet<(Millis, u64)>,
}

impl Plays {
    fn track(&mut self, title: &str, by: &str) -> &mut Track {
        let t = self.all.entry(short(&[&title.to_lowercase(), &by.to_lowercase()])).or_default();
        if t.title.is_empty() {
            (t.title, t.by) = (title.into(), by.into());
        }
        t
    }
    fn play(&mut self, title: &str, by: &str, at: Millis, times: u32) -> &mut Track {
        let new = self.seen.insert((at / 60_000, crowler_core::hash64(&[&title.to_lowercase(), &by.to_lowercase()])));
        let t = self.track(title, by);
        if new {
            t.plays += times;
        }
        // one history has the minute, the other the second
        t.first = if t.first == 0 { at } else { t.first.min(at) };
        t.last = t.last.max(at);
        t
    }
    /// A day of a history that has only days.
    pub fn day(&mut self, title: &str, by: &str, at: Millis, times: u32) {
        self.play(title, by, at, times);
    }

    pub fn give(self, app: &str, search: &str, items: &mut Items, desk: &mut Desk) -> Result<()> {
        for (id, t) in self.all {
            let mut f = items.make(if t.video { Kind::Video } else { Kind::Audio }, &id, &t.title);
            f.author = t.by.clone();
            f.place = if t.place.is_empty() { app.into() } else { format!("{app} / {}", t.place) };
            f.open = if t.open.is_empty() { format!("{search}{}", percent_encoding::utf8_percent_encode(&format!("{} {}", t.title, t.by), percent_encoding::NON_ALPHANUMERIC)) } else { t.open };
            f.uses = t.plays;
            f.used = (t.last != 0).then_some(t.last);
            f.created = (t.first != 0).then_some(t.first);
            f.starred = t.saved;
            words(&mut f, &[t.title, t.by, t.album].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join("\n"));
            items.add(desk, f)?;
        }
        Ok(())
    }
}

/// "spotify:track:4uLU6h" as the address of its page.
fn page(uri: &str) -> String {
    let mut p = uri.split(':').skip(1);
    match (p.next(), p.next()) {
        (Some(kind), Some(id)) if ["track", "episode", "show", "album", "artist", "playlist"].contains(&kind) => format!("https://open.spotify.com/{kind}/{id}"),
        _ => String::new(),
    }
}

pub fn read(set: &Set, desk: &mut Desk) -> Result<()> {
    let starts = |e: &Entry, names: &[&str]| e.ending() == "json" && names.iter().any(|n| e.name().to_lowercase().starts_with(n));
    let played = set.those(|e| starts(e, &["streaminghistory", "streaming_history_", "endsong", "yourlibrary"]));
    if let Some(mut items) = desk.part("music", &played)? {
        let mut plays = Plays::default();
        for e in &played {
            desk.file(e, |_| {
                each(e.lines()?, &mut |key, v| {
                    if e.name().to_lowercase().starts_with("yourlibrary") {
                        library(key, &v, &mut plays);
                    } else if v.get("ts").is_some() {
                        extended(&v, &mut plays);
                    } else {
                        short_form(&v, &mut plays);
                    }
                    Ok(())
                })
            })?;
        }
        // what was only skipped, and is not in the library, says nothing
        plays.all.retain(|_, t| t.plays > 0 || t.saved);
        plays.give("Spotify", "https://open.spotify.com/search/", &mut items, desk)?;
        items.end(desk);
    }

    let files = set.those(|e| starts(e, &["playlist"]));
    let Some(mut items) = desk.part("playlists", &files)? else { return Ok(()) };
    for e in &files {
        desk.file(e, |desk| {
            each(e.lines()?, &mut |key, v| {
                let name = text(&v, "/name");
                if key != "playlists" || name.is_empty() || items.has(&short(&[name])) {
                    return Ok(());
                }
                let mut f = items.make(Kind::Page, &short(&[name]), name);
                f.place = "Spotify / Playlists".into();
                f.open = format!("https://open.spotify.com/search/{}/playlists", percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC));
                let all = list(&v, "/items");
                f.created = all.iter().filter_map(|i| dates::utc(text(i, "/addedDate"))).min();
                f.modified = dates::utc(text(&v, "/lastModifiedDate"));
                let line = |i: &Value| {
                    let of = |a: &str, b: &str| (text(i, a).to_string(), text(i, b).to_string());
                    let (title, by) = [of("/track/trackName", "/track/artistName"), of("/episode/episodeName", "/episode/showName"), of("/audiobook/audiobookName", "/audiobook/authorName"), of("/localTrack/trackName", "/localTrack/artistName")].into_iter().find(|(t, _)| !t.is_empty())?;
                    Some(if by.is_empty() { title } else { format!("{by} – {title}") })
                };
                words(&mut f, &format!("{}\n{}", text(&v, "/description"), all.iter().filter_map(line).collect::<Vec<_>>().join("\n")));
                f.extra.insert("songs".into(), all.len().into());
                items.add(desk, f)
            })
        })?;
    }
    items.end(desk);
    Ok(())
}

fn short_form(v: &Value, plays: &mut Plays) {
    let (title, by, place) = match text(v, "/episodeName") {
        "" => (text(v, "/trackName"), text(v, "/artistName"), ""),
        e => (e, text(v, "/podcastName"), "Podcasts"),
    };
    let Some(at) = dates::utc(text(v, "/endTime")) else { return };
    if !title.is_empty() && title != "Unknown Track" && v["msPlayed"].as_f64().unwrap_or(0.0) >= LISTENED {
        plays.play(title, by, at, 1).place = place;
    }
}

fn extended(v: &Value, plays: &mut Plays) {
    let Some(at) = dates::utc(text(v, "/ts")) else { return };
    let (title, by, uri, place) = if !text(v, "/master_metadata_track_name").is_empty() {
        (text(v, "/master_metadata_track_name"), text(v, "/master_metadata_album_artist_name"), text(v, "/spotify_track_uri"), "")
    } else if !text(v, "/episode_name").is_empty() {
        (text(v, "/episode_name"), text(v, "/episode_show_name"), text(v, "/spotify_episode_uri"), "Podcasts")
    } else {
        // a chapter counts for its book
        (text(v, "/audiobook_title"), "", text(v, "/audiobook_uri"), "Audiobooks")
    };
    if title.is_empty() || v["ms_played"].as_f64().unwrap_or(0.0) < LISTENED {
        return;
    }
    let t = plays.play(title, by, at, 1);
    t.place = place;
    if t.open.is_empty() {
        t.open = page(uri);
    }
    if t.album.is_empty() {
        t.album = text(v, "/master_metadata_album_album_name").into();
    }
}

/// Songs, albums, shows and episodes that were saved.
fn library(key: &str, v: &Value, plays: &mut Plays) {
    let (title, by, place) = match key {
        "tracks" => (text(v, "/track"), text(v, "/artist"), ""),
        "albums" => (text(v, "/album"), text(v, "/artist"), "Albums"),
        "shows" => (text(v, "/name"), text(v, "/publisher"), "Podcasts"),
        "episodes" => (text(v, "/name"), text(v, "/show"), "Podcasts"),
        _ => return,
    };
    if title.is_empty() {
        return;
    }
    let t = plays.track(title, by);
    t.saved = true;
    t.place = place;
    if t.open.is_empty() {
        t.open = page(text(v, "/uri"));
    }
    if key == "tracks" && t.album.is_empty() {
        t.album = text(v, "/album").into();
    }
}
