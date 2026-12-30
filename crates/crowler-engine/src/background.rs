//! The threads that keep the index whole: words at once, then vectors, then labels, each when nothing else needs
//! the computer.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crowler_core::config::{Category, Config};
use crowler_core::index::Index;
use crowler_core::store::Todo;
use crowler_core::{Kind, Media, in_background, now, said};
use parking_lot::Mutex;

use crate::engine::Engine;
use crate::meaning::{Ended, Meaning, TEXTS};
use crate::pictures::Thumbs;

const SECOND: Duration = Duration::from_secs(1);
/// Pictures between two rounds of passages.
const PICTURES: usize = 4;
/// So many are read for their words before these are written down: some seconds.
const TO_READ: u32 = 24;
/// Items gone over at once, when it changed what is learned.
const OVER: u32 = 500;
/// The model is not loaded for each thing that comes in: a few of them wait this long for others. Until then they are
/// found by their words, and when it is loaded for something else, they are learned with it.
const TOGETHER: Duration = Duration::from_secs(5 * 60);

/// Puts new and changed items into the word index, moments after they come in.
pub fn words(e: Arc<Engine>) {
    let mut seen = 0;
    let (mut quiet, mut rested) = (Instant::now(), false);
    while !e.ending.is() {
        let of_apps = e.guests.write_words();
        match e.ix.write_words(2000) {
            Ok(0) if of_apps => {}
            Ok(0) => {
                if quiet.elapsed() > 30 * SECOND && !rested {
                    rested = e.ix.rest().is_ok();
                }
                e.bell.wait(&mut seen, 5 * SECOND);
                // what comes in together goes in together
                std::thread::sleep(Duration::from_millis(250));
            }
            Ok(n) => {
                (quiet, rested) = (Instant::now(), false);
                e.tell("index", serde_json::json!(e.ix.changes()));
                e.tell_status();
                if n < 500 {
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
            Err(err) => {
                e.tell("trouble", serde_json::json!(format!("New things cannot be added to the word index: {}", said(&err))));
                std::thread::sleep(30 * SECOND);
            }
        }
    }
}

/// Gives passages and pictures their vectors: those of the user and those of each app in turn, so that none waits for
/// all of the others.
pub fn vectors(e: Arc<Engine>) {
    in_background();
    let (mut seen, mut round) = (0, 0usize);
    let mut few: Option<Instant> = None;
    while !e.ending.is() {
        // the turns are asked before the model, so that vectors made by the one of before are noticed when they come in
        let guests = e.guests.open();
        let mut all: Vec<(&Index, u64)> = [&e.ix].into_iter().chain(guests.iter().map(|g| &g.ix)).map(|ix| (ix, ix.turn())).collect();
        let Some(m) = e.meaning() else {
            drop(all);
            drop(guests);
            e.bell.wait(&mut seen, 10 * SECOND);
            continue;
        };
        if let Some(why) = e.hold() {
            std::thread::sleep(if why == "searching" { Duration::from_millis(200) } else { SECOND });
            continue;
        }
        let t = Instant::now();
        round = round.wrapping_add(1);
        let n = all.len();
        all.rotate_left(round % n);
        // first what no longer is to be learned is taken out, or it would be learned meanwhile
        match all.iter().try_fold(false, |more, (ix, _)| ix.go_over(OVER).map(|m| more | m)) {
            Ok(false) => {}
            Ok(true) => {
                e.tell_status();
                std::thread::sleep(e.breath(t.elapsed()));
                continue;
            }
            Err(err) => tracing::warn!("what is kept could not be gone over: {err:#}"),
        }
        if m.rests() {
            let n: usize = all.iter().filter(|x| x.0.vectors().is_some()).map(|x| x.0.to_embed(TEXTS as u32, None).map_or(0, |t| t.len())).sum();
            if n > 0 && n < TEXTS && few.get_or_insert_with(Instant::now).elapsed() < TOGETHER {
                drop(all);
                drop(guests);
                e.bell.wait(&mut seen, 10 * SECOND);
                continue;
            }
        }
        few = None;
        let mut done = Ok(0);
        let mut whose = &e.ix;
        for (ix, turn) in all.into_iter().filter(|x| x.0.vectors().is_some()) {
            (done, whose) = (some(&e, &m, ix, turn, (round / n).is_multiple_of(4)), ix);
            if !matches!(done, Ok(0)) {
                break;
            }
        }
        match done {
            // nothing is waiting
            Ok(0) => {
                drop(guests);
                e.bell.wait(&mut seen, 10 * SECOND);
            }
            Ok(_) => {
                if std::ptr::eq(whose, &e.ix) {
                    e.tell_status();
                    e.tell_index();
                }
                // another computer does the work: this one need not rest
                if m.stays_here() {
                    std::thread::sleep(e.breath(t.elapsed()));
                }
            }
            Err(err) => {
                e.tell("trouble", serde_json::json!(said(&err)));
                std::thread::sleep(20 * SECOND);
            }
        }
    }
}

/// Some of what waits in one index. Texts go many at a time, pictures one by one, and now and then those go first.
fn some(e: &Engine, m: &Meaning, ix: &Index, turn: u64, pictures_first: bool) -> anyhow::Result<usize> {
    for pictures in [pictures_first, !pictures_first] {
        if pictures && !m.sees() {
            continue;
        }
        let todo = ix.to_embed((if pictures { PICTURES } else { TEXTS } * m.at_once()) as u32, Some(pictures))?;
        if !todo.is_empty() {
            return if pictures { look(e, m, ix, turn, todo) } else { read(m, ix, turn, todo) };
        }
    }
    Ok(0)
}

type Made = (u64, u32, bool, Option<Vec<f32>>);

fn read(m: &Meaning, ix: &Index, turn: u64, todo: Vec<Todo>) -> anyhow::Result<usize> {
    let got = m.texts_apart(todo.iter().map(|t| ix.passage(t)).collect())?;
    let made: Vec<Made> = todo.iter().zip(got).map(|(t, v)| (t.chunk.id, t.item.id, false, v)).collect();
    ix.embedded(turn, &made)?;
    Ok(made.len())
}

/// A picture that is to be learned, and into how many squares it is cut for that. None: it is gone, or cannot be opened.
pub fn opened(e: &Engine, t: &Todo, kept: &Path) -> Option<(image::RgbImage, u32)> {
    let c = e.ix.config();
    let squares = match (t.chunk.page, &t.chunk.media) {
        // a film has many, and they are found as well with a third of the detail (docs/bench/films.txt)
        (_, Some(Media::Moment(..))) => c.indexing.photo_tokens / 3,
        (true, _) => c.indexing.page_tokens,
        _ => c.indexing.photo_tokens,
    };
    let p = crowler_files::look(t.chunk.media.as_ref()?, kept, if t.chunk.page { 1800 } else { 1100 }, &e.tools).ok()?;
    Some((p, squares))
}

fn look(e: &Engine, m: &Meaning, ix: &Index, turn: u64, todo: Vec<Todo>) -> anyhow::Result<usize> {
    let kept = ix.kept();
    let one = |t: &Todo, turn: &Mutex<()>| -> anyhow::Result<Option<Vec<f32>>> {
        in_background();
        let Some((p, squares)) = opened(e, t, &kept) else { return Ok(None) };
        let (before, after) = ix.around(t);
        // the model here looks at one after the other, a server at several at the same time
        let _turn = (m.at_once() == 1).then(|| turn.lock());
        match m.picture(&p, &before, &after, squares) {
            Err(err) if err.is::<Ended>() => Ok(m.picture(&p, &before, &after, squares).ok()),
            v => v.map(Some),
        }
    };
    let turns = Mutex::new(());
    let made = std::thread::scope(|s| {
        let all: Vec<_> = todo.iter().map(|t| s.spawn(|| one(t, &turns))).collect();
        // one that upsets what opens pictures is left out
        all.into_iter().zip(&todo).map(|(v, t)| Ok((t.chunk.id, t.item.id, true, v.join().unwrap_or(Ok(None))?))).collect::<anyhow::Result<Vec<Made>>>()
    })?;
    ix.embedded(turn, &made)?;
    Ok(made.len())
}

/// Reads the words in the pictures that did not come from files: those in messages and notes, of websites, in the photo
/// library. (Files are read with theirs.)
pub fn pictures(e: Arc<Engine>) {
    in_background();
    let mut seen = 0;
    while !e.ending.is() {
        if let Some(why) = e.hold() {
            std::thread::sleep(if why == "searching" { Duration::from_millis(200) } else { SECOND });
            continue;
        }
        let t = Instant::now();
        let guests = e.guests.open();
        let mut done = Ok(0);
        for ix in [&e.ix].into_iter().chain(guests.iter().map(|g| &g.ix)) {
            done = words_in_pictures(&e, ix);
            if !matches!(done, Ok(0)) {
                break;
            }
        }
        drop(guests);
        match done {
            Ok(0) => e.bell.wait(&mut seen, 20 * SECOND),
            Ok(_) => {
                e.bell.ring();
                e.tell_status();
                std::thread::sleep(e.breath(t.elapsed()));
            }
            Err(err) => {
                tracing::warn!("the words in pictures are not kept: {err:#}");
                std::thread::sleep(60 * SECOND);
            }
        }
    }
}
fn words_in_pictures(e: &Engine, ix: &Index) -> anyhow::Result<usize> {
    let c = ix.config();
    note_whose(ix)?;
    ix.store.read_again(now())?;
    let todo = ix.store.to_read(TO_READ)?;
    if todo.is_empty() {
        return Ok(0);
    }
    let sources = ix.store.sources()?;
    let wanted = |src: u16, set: u16| ix.config_for(sources.iter().find(|s| s.0 == src).map_or("", |s| &s.1), set).indexing.read_pictures;
    let (some, others): (Vec<_>, Vec<_>) = todo.iter().partition(|(_, src, set, _)| wanted(*src, *set));
    let words = crowler_files::words_of(&some.iter().map(|t| &t.3).collect::<Vec<_>>(), &ix.kept(), &c.indexing.speed, &e.tools);
    let (read, not): (Vec<_>, Vec<_>) = some.iter().map(|t| t.0).zip(words).partition(|(_, words)| words.is_some());
    ix.store.read_later(&not.iter().map(|n| n.0).collect::<Vec<_>>(), now())?;
    ix.pictures_read(&read.into_iter().chain(others.iter().map(|t| (t.0, None))).collect::<Vec<_>>())?;
    Ok(todo.len())
}
/// Notes whose pictures are read. Those that come in from then on wait for that, and are learned once, with their words.
pub fn note_whose(ix: &Index) -> anyhow::Result<()> {
    ix.store.read_pictures(&whose_pictures(&ix.config()), ix.store.source_of("files")?)
}
/// Whose pictures are read for the words in them: a word that changes with the settings, and is empty when nobody's are. A
/// collection may want it otherwise than the rest.
fn whose_pictures(c: &Config) -> String {
    let own: Vec<_> = c.collections.iter().filter_map(|x| Some((&x.id, &x.part_of, &x.sources, x.settings.get("indexing")?.get("read_pictures")?.as_bool()?))).collect();
    if c.indexing.read_pictures || own.iter().any(|o| o.3) { serde_json::json!([c.indexing.read_pictures, own]).to_string() } else { String::new() }
}

/// Keeps the vectors quick to search where there are very many.
pub fn sorting(e: Arc<Engine>) {
    in_background();
    while !e.ending.is() {
        let mut again = 60 * SECOND;
        for ix in [&e.ix].into_iter().chain(e.guests.open().iter().map(|g| &g.ix)) {
            loop {
                match ix.sort(false, &|| !e.ending.is()) {
                    Ok(true) if !e.ending.is() => {}
                    Ok(_) => break,
                    Err(err) => {
                        // they are found all the same, only not as quickly
                        tracing::warn!("the vectors stay as they are: {err:#}");
                        again = 1800 * SECOND;
                        break;
                    }
                }
            }
        }
        let t = Instant::now();
        while t.elapsed() < again && !e.ending.is() {
            std::thread::sleep(SECOND);
        }
    }
}

/// Sorts items into categories and gives them keywords.
pub fn labels(e: Arc<Engine>) {
    in_background();
    let mut seen = 0;
    let mut by_meaning: Option<crate::labels::ByMeaning> = None;
    while !e.ending.is() {
        let c = e.ix.config();
        if c.labels.with == "off" || e.hold().is_some() {
            e.bell.wait(&mut seen, 5 * SECOND);
            continue;
        }
        let t = Instant::now();
        let n = if c.labels.with == "llm" && c.llm.on {
            crate::labels::by_llm(&e, &c)
        } else {
            match &by_meaning {
                Some(b) if b.fits(&e, &c) => {}
                // the categories have to be put to the model once: when it is there for something else
                _ if e.meaning().is_some_and(|m| m.rests()) => {}
                _ => by_meaning = crate::labels::ByMeaning::new(&e, &c),
            }
            by_meaning.as_ref().map_or(Ok(0), |b| b.some(&e, &c))
        };
        match n {
            Ok(0) => e.bell.wait(&mut seen, 20 * SECOND),
            Ok(_) => std::thread::sleep(e.breath(t.elapsed())),
            Err(err) => {
                e.tell("trouble", serde_json::json!(said(&err)));
                std::thread::sleep(60 * SECOND);
            }
        }
    }
}

/// What is done now and then.
pub fn minutes(e: Arc<Engine>) {
    let mut last_tidy = now();
    // the first time soon after the start
    let mut last_lifts = 0;
    let mut ticks = 0u64;
    while !e.ending.is() {
        std::thread::sleep(Duration::from_millis(330));
        ticks += 1;
        if e.status_to_tell()
            && let Ok(s) = e.status()
        {
            e.tell("status", s);
        }
        if ticks % 60 == 1 {
            e.fetch_model();
            e.look_in_time();
        }
        if e.versions.to_tell() {
            e.tell("update", e.update());
        }
        if ticks.is_multiple_of(3) && e.index_to_tell() {
            e.tell("index", serde_json::json!(e.ix.changes()));
        }
        if ticks.is_multiple_of(6) {
            if e.ix.damaged() {
                // the app starts it again, and then it is looked over
                tracing::error!("The index is damaged.");
                e.ending.now();
                return;
            }
            if let Err(err) = e.ix.learn_soon() {
                tracing::warn!("nothing was learned from the texts: {err:#}");
            }
            e.reread_settings();
        }
        if !ticks.is_multiple_of(60) {
            continue;
        }
        if ticks == 60 {
            e.guests.go_on();
            e.bell.ring();
        }
        if let Err(err) = e.guests.look_after(now()) {
            tracing::warn!("looking after the apps did not work: {err:#}");
        }
        if let Some(m) = e.meaning() {
            m.rest(e.ix.config().meaning.rest_minutes);
        }
        e.rest_greps();
        if now() - last_lifts > 1_800_000 {
            last_lifts = now();
            e.ix.refresh_lifts();
            if let Err(err) = e.ix.refresh_often() {
                tracing::warn!("what is used most is not known: {err:#}");
            }
        }
        let free = e.hold().is_none() && !e.board.reading() && e.away();
        if now() - last_tidy > 6 * 3_600_000 && free || now() - last_tidy > 48 * 3_600_000 {
            last_tidy = now();
            // until somebody is back at the computer
            if let Err(err) = tidy(&e, &|| !e.ending.is() && e.away()) {
                tracing::warn!("tidying did not work: {err:#}");
            }
        }
    }
}

/// Wins back room: what is left of sites and accounts that were taken out of the settings by hand (after a week, in
/// case it was a slip), pictures nobody refers to any more, gaps in the files.
pub fn tidy(e: &Engine, go_on: &(dyn Fn() -> bool + Sync)) -> anyhow::Result<()> {
    let c = e.ix.config();
    for (_, id, read_at, _) in e.ix.store.sources()? {
        let Some((of, own)) = id.split_once(':') else { continue };
        let wanted = if of == "web" { c.sites.iter().any(|s| s.id == own) } else { c.accounts.iter().any(|a| a.service == of && a.id == own) };
        if !wanted && read_at.is_none_or(|t| now() - t > 7 * 86_400_000) && e.ix.remove_source(&id)? > 0 && of == "web" {
            e.crawler()?.forget(own)?;
        }
    }
    tidy_one(&e.ix, &e.thumbs, go_on)?;
    e.guests.tidy(now(), go_on)
}
/// One index: the user's, or an app's.
pub fn tidy_one(ix: &Index, thumbs: &Thumbs, go_on: &(dyn Fn() -> bool + Sync)) -> anyhow::Result<()> {
    for f in std::fs::read_dir(ix.kept()).into_iter().flatten().flatten() {
        // new ones may belong to an item that is about to be kept
        let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > 3600 * SECOND);
        if old && let Some(name) = f.file_name().to_str() && !ix.store.uses_kept(name)? {
            std::fs::remove_file(f.path())?;
        }
    }
    thumbs.tidy()?;
    ix.tidy(go_on)
}

/// Kinds that are labelled when the settings name none: those with something to say.
pub fn labelled(kind: Kind, only: &[String]) -> bool {
    if only.is_empty() { !matches!(kind, Kind::Message | Kind::App | Kind::Folder | Kind::Contact | Kind::Code) } else { only.iter().any(|k| k == kind.id()) }
}

/// What a category is, for the meaning model.
pub fn category_text(c: &Category) -> String {
    if c.about.is_empty() { c.name.clone() } else { format!("{}: {}", c.name, c.about) }
}

/// A picture of an item for a language model that can see.
pub fn picture_of(e: &Engine, media: &Media, most: u32) -> Option<Vec<u8>> {
    let p = crowler_files::look(media, &e.ix.kept(), most, &e.tools).ok()?;
    crate::pictures::jpeg(&p, 82).ok()
}
