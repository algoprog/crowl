//! What ordering and filters need to know of every item, however many there are: 24 bytes each, in a file where an item
//! is found by its number. Nothing of it has to be read when Crowler starts, or to fit in memory. What holds for each
//! thousand neighbours together is kept as well, so that whole thousands can be passed over.
//!
//! The store knows best. It notes which items changed since these files were last written down for sure (`to_facts`),
//! and those are worked out again when Crowler or the computer was cut off.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use anyhow::{Context, Result};
use memmap2::MmapRaw;
use parking_lot::{Mutex, RwLock};
use rayon::prelude::*;

use crate::ahead::{Ahead, Asked};
use crate::model::{Kind, Millis};
use crate::rank::Lifts;

/// The little about each item that ordering needs, with times in minutes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Brief {
    pub kind: u8,
    pub flags: u8,
    pub src: u16,
    date: i32,
    used: u32,
    opened: u32,
    pub uses: u16,
    pub opens: u16,
    /// The number of the set of collections it is in.
    pub set: u16,
    _rest: u16,
}
pub const STARRED: u8 = 1;
pub const PINNED: u8 = 2;
/// There is such an item.
pub const LIVE: u8 = 4;
/// There is a picture of it: a photo, a page that was looked at, a picture in it.
pub const LOOKS: u8 = 8;
const MINUTE: Millis = 60_000;
fn in_minutes(date: Millis) -> i32 {
    (date / MINUTE).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
/// The day of a date as it is kept here, counted from the first of 1970.
pub fn day(date: Millis) -> i32 {
    in_minutes(date).div_euclid(24 * 60)
}

impl Brief {
    #[allow(clippy::too_many_arguments)]
    pub fn new(kind: Kind, src: u16, flags: u8, date: Millis, uses: u32, used: Millis, opens: u32, opened: Millis) -> Brief {
        Brief {
            kind: kind as u8,
            flags: flags | LIVE,
            src,
            date: in_minutes(date),
            used: (used / MINUTE).clamp(0, u32::MAX as i64) as u32,
            opened: (opened / MINUTE).clamp(0, u32::MAX as i64) as u32,
            uses: uses.min(u16::MAX as u32) as u16,
            opens: opens.min(u16::MAX as u32) as u16,
            ..Brief::default()
        }
    }
    pub fn with(self, flags: u8) -> Brief {
        Brief { flags: self.flags | flags, ..self }
    }
    /// The same in the set of collections with this number.
    pub fn within(self, set: u16) -> Brief {
        Brief { set, ..self }
    }
    pub fn live(&self) -> bool {
        self.flags & LIVE != 0
    }
    pub fn date(&self) -> Millis {
        self.date as Millis * MINUTE
    }
    pub fn used(&self) -> Millis {
        self.used as Millis * MINUTE
    }
    pub fn opened(&self) -> Millis {
        self.opened as Millis * MINUTE
    }
}

/// Items told of together.
pub const ZONE: usize = 1024;
/// Days in which a use, and having opened something, come to count half.
pub const USED: f32 = 30.0;
pub const OPENED: f32 = 45.0;
/// Having opened something in Crowler says more than any other use.
pub const OPENING: f32 = 3.0;
/// What a use counts of which nobody knows when it was.
pub const UNDATED: f32 = 0.4;

/// What holds for all of some neighbours.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Zone {
    /// A bit for each kind there is, and for each source and each set of collections; some of these share one.
    pub kinds: u32,
    pub sources: u32,
    pub sets: u32,
    /// In minutes.
    oldest: i32,
    newest: i32,
    /// When one was last used or opened.
    last: u32,
    /// How much one is used at most, by Crowler's reckoning in which a use fades: as a power of 2, at the beginning of 1970.
    /// So it holds at any time.
    used: f32,
    opened: f32,
    /// The most uses of one of which nobody knows when that was.
    pub undated: u16,
    /// How many items there are.
    pub live: u16,
    /// What at least one has.
    pub flags: u8,
    _rest: [u8; 3],
}

impl Zone {
    fn of(all: &[Brief]) -> Zone {
        let mut z = Zone { oldest: i32::MAX, newest: i32::MIN, used: f32::MIN, opened: f32::MIN, ..Zone::default() };
        for b in all.iter().filter(|b| b.live()) {
            z.kinds |= 1 << (b.kind & 31);
            z.sources |= 1 << (b.src & 31);
            z.sets |= 1 << (b.set & 31);
            z.oldest = z.oldest.min(b.date);
            z.newest = z.newest.max(b.date);
            z.last = z.last.max(b.used).max(b.opened);
            z.flags |= b.flags;
            z.live += 1;
            let mut undated = 0.0;
            for (most, times, at, days) in [(&mut z.used, b.uses as f32, b.used, USED), (&mut z.opened, b.opens as f32 * OPENING, b.opened, OPENED)] {
                if times > 0.0 && at > 0 {
                    *most = most.max(level(times, at, days));
                } else {
                    undated += times;
                }
            }
            z.undated = z.undated.max(undated as u16);
        }
        z
    }
    pub fn oldest(&self) -> Millis {
        self.oldest as Millis * MINUTE
    }
    pub fn newest(&self) -> Millis {
        self.newest as Millis * MINUTE
    }
    pub fn last(&self) -> Millis {
        self.last as Millis * MINUTE
    }
    /// How much one of them is used now, at most.
    pub fn uses(&self, now: Millis) -> f32 {
        let at = |level: f32, days: f32| if level == f32::MIN { 0.0 } else { (level - days_of(now) / days).exp2() };
        at(self.used, USED) + at(self.opened, OPENED) + self.undated as f32 * UNDATED
    }
}
fn days_of(at: Millis) -> f32 {
    (at / MINUTE) as f32 / 1440.0
}
/// A little more than it is, since such large numbers are not exact.
fn level(times: f32, at: u32, days: f32) -> f32 {
    times.log2() + at as f32 / 1440.0 / days + 1e-3
}

const MAGIC: u32 = 0x4346_4132; // "CFA2"
const HEAD: usize = 64;
const BRIEF: usize = std::mem::size_of::<Brief>();
const WIDE: usize = std::mem::size_of::<Zone>();
/// Room for so many zones more, at least, each time the files grow.
const GROW: usize = 1;

/// A file of numbers that is read while it is written to. What is written counts at once for everybody who reads.
struct Mapped(MmapRaw, Ahead);
impl Mapped {
    fn at(&self, byte: usize, n: usize) -> &[AtomicU32] {
        assert!(byte.is_multiple_of(4) && byte + n * 4 <= self.0.len());
        // inside the file, which lies at the beginning of a page and never shrinks while it is mapped
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().add(byte).cast(), n) }
    }
    /// `T` holds nothing but numbers, side by side.
    fn read<T: Copy + Default, const N: usize>(&self, byte: usize) -> T {
        const { assert!(size_of::<T>() == N * 4 && align_of::<T>() == 4) };
        let mut to = [0u32; N];
        to.iter_mut().zip(self.at(byte, N)).for_each(|(t, a)| *t = a.load(Ordering::Relaxed));
        unsafe { std::mem::transmute_copy(&to) }
    }
    fn write<T: Copy, const N: usize>(&self, byte: usize, new: &T) {
        const { assert!(size_of::<T>() == N * 4 && align_of::<T>() == 4) };
        let new: [u32; N] = unsafe { std::mem::transmute_copy(new) };
        self.at(byte, N).iter().zip(new).for_each(|(a, n)| a.store(n, Ordering::Relaxed));
    }
}

/// How things stood when a search began. What changes meanwhile shows here too, but it stays whole.
pub struct View {
    each: Arc<Mapped>,
    zones: Arc<Mapped>,
    /// Zones there is room for.
    room: usize,
    pub lifts: Arc<Lifts>,
    /// By how many times an item of each zone is lifted at most, and any item at all.
    most: Vec<Kept>,
    highest: Kept,
}

/// A number that is worked out when somebody asks, and kept until what it comes from changes. Before it stands how often
/// that was, so that nobody keeps what was worked out from things as they were before.
struct Kept(AtomicU64);
const UNKNOWN: u32 = u32::MAX;

impl Kept {
    fn new() -> Kept {
        Kept(AtomicU64::new(UNKNOWN as u64))
    }
    /// None: something changed while it was worked out.
    fn get(&self, work_out: impl FnOnce() -> f32) -> Option<f32> {
        let was = self.0.load(Ordering::Acquire);
        if was as u32 != UNKNOWN {
            return Some(f32::from_bits(was as u32));
        }
        let is = work_out();
        self.0.compare_exchange(was, was & !(UNKNOWN as u64) | is.to_bits() as u64, Ordering::AcqRel, Ordering::Relaxed).is_ok().then_some(is)
    }
    /// To be called once what it comes from is another.
    fn changed(&self) {
        _ = self.0.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |was| Some(((was >> 32) + 1) << 32 | UNKNOWN as u64));
    }
}

impl View {
    pub fn brief(&self, item: u32) -> Option<Brief> {
        let i = item as usize;
        (i < self.room * ZONE).then(|| self.each.read::<Brief, 6>(HEAD + i * BRIEF)).filter(Brief::live)
    }
    /// These items will be asked for soon.
    pub fn expect(&self, items: impl Iterator<Item = u32>, asked: &Asked) {
        let places = items.map(|i| i as usize).filter(|i| *i < self.room * ZONE).map(|i| HEAD + i * BRIEF..HEAD + (i + 1) * BRIEF);
        self.each.1.expect_new(places, asked);
    }
    pub fn asking(&self) -> Asked {
        self.each.1.asking(HEAD + self.room * ZONE * BRIEF)
    }
    /// What an item is lifted by whatever is asked, as a power of e.
    pub fn lift(&self, item: u32) -> Option<f32> {
        self.brief(item).map(|b| self.lifts.standing(&b))
    }
    pub fn zones(&self) -> usize {
        self.room
    }
    pub fn zone(&self, n: usize) -> Zone {
        self.zones.read::<Zone, 10>(HEAD + n * WIDE)
    }
    /// By how many times an item of this zone is lifted at most. 0: there is none in it.
    pub fn most(&self, n: usize) -> f32 {
        // a little more than it is, for what is lost in reckoning
        self.most_by(n, |zone| (self.lifts.most(zone) + 1e-6).exp())
    }
    fn most_by(&self, n: usize, most: impl Fn(&Zone) -> f32) -> f32 {
        loop {
            if let Some(most) = self.most[n].get(|| most(&self.zone(n))) {
                return most;
            }
        }
    }
    /// By how many times any item is lifted at most.
    pub fn highest(&self) -> f32 {
        let all = || (0..self.room).into_par_iter().with_min_len(4096).map(|n| self.most(n)).reduce(|| 0.0, f32::max);
        // while very many come in it changes all the time: then this search goes by what it was
        let mut was = 0.0;
        self.highest.get(|| { was = all(); was }).unwrap_or(was)
    }
    /// The items of a zone.
    pub fn each(&self, zone: usize) -> impl Iterator<Item = (u32, Brief)> + '_ {
        (zone * ZONE..(zone + 1) * ZONE).map(|i| (i as u32, self.each.read::<Brief, 6>(HEAD + i * BRIEF))).filter(|(_, b)| b.live())
    }
    fn by(&self, lifts: Lifts) -> Arc<View> {
        Arc::new(View { each: self.each.clone(), zones: self.zones.clone(), room: self.room, lifts: Arc::new(lifts), most: unknown(self.room), highest: Kept::new() })
    }
    fn reckon(&self, zone: usize) {
        let all: Vec<Brief> = (zone * ZONE..(zone + 1) * ZONE).map(|i| self.each.read::<Brief, 6>(HEAD + i * BRIEF)).collect();
        self.zones.write::<Zone, 10>(HEAD + zone * WIDE, &Zone::of(&all));
        self.most[zone].changed();
        self.highest.changed();
    }
}

pub struct Facts {
    dir: PathBuf,
    now: RwLock<Arc<View>>,
    /// One writes at a time.
    writing: Mutex<()>,
}

/// The two files, made when they are not there, with room for so many zones at least.
fn mapped(dir: &Path, zones: usize) -> Result<([Arc<Mapped>; 2], usize)> {
    let one = |name: &str, wide: usize| -> Result<(File, usize)> {
        let f = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(name)).with_context(|| format!("cannot open {}", dir.join(name).display()))?;
        let there = (f.metadata()?.len() as usize).saturating_sub(HEAD) / wide;
        Ok((f, there))
    };
    let all = [("facts", BRIEF * ZONE), ("zones", WIDE)];
    let files = [one(all[0].0, all[0].1)?, one(all[1].0, all[1].1)?];
    let room = zones.max(files[0].1).max(files[1].1).max(GROW);
    let map = |i: usize| -> Result<Arc<Mapped>> {
        let len = (HEAD + room * all[i].1) as u64;
        crate::longer(&files[i].0, len).context("no room on the disk for what is known of the items")?;
        let map = MmapRaw::map_raw(&files[i].0)?;
        let ahead = Ahead::new(files[i].0.try_clone()?, map.as_ptr());
        Ok(Arc::new(Mapped(map, ahead)))
    };
    Ok(([map(0)?, map(1)?], room))
}

impl Facts {
    /// Opens them. `stamp`: what the store says they were marked with once all was in them. False: they are not those, or
    /// not whole, and have to be filled.
    pub fn open(dir: &Path, stamp: u32, lifts: Lifts) -> Result<(Facts, bool)> {
        let ([each, zones], room) = mapped(dir, 0)?;
        let there = [&each, &zones].iter().all(|m| m.at(0, 2)[0].load(Ordering::Relaxed) == MAGIC && m.at(0, 2)[1].load(Ordering::Relaxed) == stamp) && stamp != 0;
        let view = View { each, zones, room, lifts: Arc::new(lifts), most: unknown(room), highest: Kept::new() };
        Ok((Facts { dir: dir.to_path_buf(), now: RwLock::new(Arc::new(view)), writing: Mutex::new(()) }, there))
    }

    pub fn view(&self) -> Arc<View> {
        self.now.read().clone()
    }
    /// The same for one search that lifts things otherwise.
    pub fn view_by(&self, lifts: Lifts) -> Arc<View> {
        self.view().by(lifts)
    }

    /// Takes in what `all` says of the items, by their numbers, in place of all that was there. The store is to be told the
    /// stamp only once this is done.
    pub fn fill(&self, stamp: u32, zones: usize, all: impl FnOnce(&mut dyn FnMut(u32, Brief)) -> Result<()>) -> Result<()> {
        let _one = self.writing.lock();
        let v = self.room_for(zones)?;
        // not whole from here on until the end
        v.each.at(0, 1)[0].store(0, Ordering::Relaxed);
        v.each.0.flush()?;
        v.each.at(HEAD, v.room * ZONE * BRIEF / 4).par_iter().with_min_len(1 << 16).filter(|a| a.load(Ordering::Relaxed) != 0).for_each(|a| a.store(0, Ordering::Relaxed));
        all(&mut |id, b| {
            if (id as usize) < v.room * ZONE {
                v.each.write::<Brief, 6>(HEAD + id as usize * BRIEF, &b);
            }
        })?;
        (0..v.room).into_par_iter().for_each(|z| v.reckon(z));
        for m in [&v.each, &v.zones] {
            m.at(0, 2)[0].store(MAGIC, Ordering::Relaxed);
            m.at(0, 2)[1].store(stamp, Ordering::Relaxed);
        }
        self.flush()
    }

    /// Notes what is known of an item now. It is asked for in turn, so that the latest answer stays.
    pub fn note(&self, id: u32, is: impl FnOnce() -> Result<Brief>) -> Result<()> {
        let _one = self.writing.lock();
        let (b, zone) = (is()?, id as usize / ZONE);
        let v = self.room_for(zone + 1)?;
        v.each.write::<Brief, 6>(HEAD + id as usize * BRIEF, &b);
        v.reckon(zone);
        Ok(())
    }

    /// Lifts are reckoned anew: by other settings, or because time passed.
    pub fn lift(&self, lifts: Lifts) {
        let _one = self.writing.lock();
        let v = self.view().by(lifts);
        *self.now.write() = v;
    }

    /// Writes everything down to the disk.
    pub fn flush(&self) -> Result<()> {
        let v = self.view();
        [&v.each, &v.zones].iter().try_for_each(|m| m.0.flush()).context("what is known of the items cannot be written down")
    }

    /// The files with room for so many zones. Those who look at them as they were go on doing so.
    fn room_for(&self, zones: usize) -> Result<Arc<View>> {
        let v = self.view();
        if zones <= v.room {
            return Ok(v);
        }
        let ([each, by_zone], room) = mapped(&self.dir, zones.max(v.room + v.room / 8 + GROW))?;
        let new = View { each, zones: by_zone, room, lifts: v.lifts.clone(), most: unknown(room), highest: Kept::new() };
        // zones nobody was in yet hold nothing, and say so
        (v.room..room).for_each(|z| new.reckon(z));
        *self.now.write() = Arc::new(new);
        Ok(self.view())
    }
}

fn unknown(zones: usize) -> Vec<Kept> {
    (0..zones).map(|_| Kept::new()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Ranking;
    use crate::model::now;
    use rand::{Rng, SeedableRng, rngs::SmallRng};

    const DAY: Millis = 86_400_000;
    fn lifts() -> Lifts {
        let mut r = Ranking::default();
        r.kinds.insert("mail".into(), 1.6);
        r.sources.insert("notes".into(), 0.4);
        Lifts::new(&r, &[(1, "files".into()), (2, "notes".into())], now())
    }
    fn some(rng: &mut SmallRng) -> Brief {
        let t = now();
        let ago = |rng: &mut SmallRng, days: i64| t - rng.random_range(-2..days) * DAY;
        let kind = [Kind::Document, Kind::Mail, Kind::Event, Kind::Note][rng.random_range(0..4)];
        let flags = [0, 0, 0, STARRED, PINNED, LOOKS][rng.random_range(0..6)];
        let (uses, opens) = (rng.random_range(0..4u32) * rng.random_range(0..40), rng.random_range(0..3));
        let used = if rng.random_range(0..5) == 0 { 0 } else { ago(rng, 300) };
        Brief::new(kind, rng.random_range(1..3), flags, ago(rng, 3000), uses, used, opens, if opens > 0 { ago(rng, 90) } else { 0 }).within(rng.random_range(0..40))
    }

    #[test]
    fn finds_what_was_noted_after_opening_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut rng = SmallRng::seed_from_u64(1);
        let all: Vec<Brief> = (0..5000).map(|i| if i % 9 == 0 { Brief::default() } else { some(&mut rng) }).collect();
        let (f, there) = Facts::open(dir.path(), 7, lifts()).unwrap();
        assert!(!there);
        let before = f.view();
        f.fill(7, 3, |put| {
            all.iter().enumerate().take(3000).for_each(|(i, b)| put(i as u32, *b));
            Ok(())
        })
        .unwrap();
        // the files grow while somebody looks at them
        for (i, b) in all.iter().enumerate().skip(3000) {
            f.note(i as u32, || Ok(*b)).unwrap();
        }
        f.note(40_000, || Ok(all[1])).unwrap();
        assert!(before.zones() < f.view().zones() && before.brief(1) == Some(all[1]) && before.brief(40_000).is_none());
        f.flush().unwrap();
        drop(f);
        let (f, there) = Facts::open(dir.path(), 7, lifts()).unwrap();
        let v = f.view();
        assert!(there && v.brief(40_000) == Some(all[1]) && v.brief(u32::MAX).is_none());
        for (i, b) in all.iter().enumerate() {
            assert_eq!(v.brief(i as u32), Some(*b).filter(Brief::live));
        }
        assert_eq!((0..v.zones()).map(|z| v.zone(z).live as usize).sum::<usize>(), all.iter().filter(|b| b.live()).count() + 1);
        assert_eq!((0..v.zones()).flat_map(|z| v.each(z)).count(), all.iter().filter(|b| b.live()).count() + 1);
        // of another store
        assert!(!Facts::open(dir.path(), 8, lifts()).unwrap().1);
    }

    #[test]
    fn nothing_in_a_zone_is_lifted_more_than_it_says() {
        let dir = tempfile::tempdir().unwrap();
        let mut rng = SmallRng::seed_from_u64(2);
        let (f, _) = Facts::open(dir.path(), 1, lifts()).unwrap();
        // some zones of few items: there it shows whether the bound holds
        for z in 0..200u32 {
            for i in 0..rng.random_range(1..4) {
                let b = some(&mut rng);
                f.note(z * ZONE as u32 + i, || Ok(b)).unwrap();
            }
        }
        let v = f.view();
        let mut close = 0;
        for z in 0..200 {
            let most = v.each(z).map(|(i, _)| v.lift(i).unwrap()).fold(f32::MIN, f32::max).exp();
            assert!(v.most(z) >= most * 0.99999, "{} is less than {most}", v.most(z));
            close += (v.most(z) < most * 1.28) as usize;
            let (one, all) = (v.zone(z), v.each(z).collect::<Vec<_>>());
            assert!(all.iter().all(|(_, b)| one.kinds >> b.kind & 1 == 1 && one.sources >> b.src & 1 == 1 && one.sets >> (b.set & 31) & 1 == 1 && b.date() >= one.oldest() && b.date() <= one.newest() && b.used().max(b.opened()) <= one.last()));
        }
        assert!(close > 80, "{close}");
        // what is lifted by other settings
        f.lift(Lifts::new(&Ranking { used: 0.0, fresh: 0.0, pinned: 0.0, ..Default::default() }, &[], now()));
        assert!((f.view().most(3) - 1.0).abs() < 1e-5 && v.most(3) > 1.0);
        // what is taken out counts no more
        let last: Vec<u32> = v.each(5).map(|x| x.0).collect();
        last.iter().for_each(|i| f.note(*i, || Ok(Brief::default())).unwrap());
        assert_eq!((v.zone(5).live, v.zone(5).kinds, f.view().most(5)), (0, 0, 0.0));
    }

    #[test]
    fn what_changes_while_a_zone_is_looked_at_is_not_missed() {
        let dir = tempfile::tempdir().unwrap();
        let (f, _) = Facts::open(dir.path(), 1, lifts()).unwrap();
        let used = |times: u32| f.note(3, || Ok(Brief::new(Kind::Document, 1, 0, now(), times, now(), 0, 0))).unwrap();
        used(1);
        let v = f.view();
        let little = v.most(0);
        used(1);
        // it comes to be used much more right after it was looked at
        let looked = std::cell::Cell::new(0);
        let most = v.most_by(0, |zone| {
            let most = (v.lifts.most(zone) + 1e-6).exp();
            if looked.replace(looked.get() + 1) == 0 {
                used(5000);
            }
            most
        });
        let is = v.lift(3).unwrap().exp();
        assert!(little < is && [most, v.most(0), v.highest()].iter().all(|m| *m >= is * 0.99999), "{little}, {is}, {most}, {}, {}", v.most(0), v.highest());
        // and what is known is not worked out again
        assert_eq!((looked.get(), v.most_by(0, |_| 0.0)), (2, most));
    }
}
