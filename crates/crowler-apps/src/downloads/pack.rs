//! Folders and .zip files, seen alike: a list of files, each of which can be opened on its own.
//!
//! An archive is never unpacked to disk. Only the list at its end is read, and then the files that are wanted, one at
//! a time and as a stream, so that an archive of many gigabytes costs no more memory than a small one.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use crowler_core::{Media, Millis, hash64};
use flate2::read::DeflateDecoder;
use zip::{CompressionMethod, ZipArchive};

use super::dates::in_name;
use crate::here::{changed, stamp};

/// An archive packed again inside another is unpacked into memory up to this size.
const INNER: u64 = 64 << 20;
/// All of those together.
const INNERS: u64 = 256 << 20;
/// Archives inside archives inside an archive are looked into, no further.
const DEEP: usize = 3;
/// More files than this in one place are not looked at: it is not a download, but somebody's whole disk.
const MOST: usize = 2_000_000;

/// The bytes of an archive: a file, or one inside another that was unpacked into memory.
#[derive(Clone)]
enum Bytes {
    File(Arc<File>),
    Memory(Arc<Vec<u8>>),
}

/// A piece of a file, read on its own: many can be open in the same file at once.
#[derive(Clone)]
struct Window {
    of: Bytes,
    start: u64,
    len: u64,
    pos: u64,
}

#[cfg(unix)]
fn read_at(f: &File, into: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, into, at)
}
#[cfg(windows)]
fn read_at(f: &File, into: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, into, at)
}

impl Read for Window {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let most = into.len().min(usize::try_from(self.len.saturating_sub(self.pos)).unwrap_or(usize::MAX));
        if most == 0 {
            return Ok(0);
        }
        let at = self.start + self.pos;
        let n = match &self.of {
            Bytes::File(f) => read_at(f, &mut into[..most], at)?,
            Bytes::Memory(m) => {
                let from = m.get(usize::try_from(at).unwrap_or(usize::MAX)..).unwrap_or(&[]);
                let n = from.len().min(most);
                into[..n].copy_from_slice(&from[..n]);
                n
            }
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Window {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = at.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

type Archive = ZipArchive<Window>;

#[derive(Clone)]
enum Place {
    Disk(PathBuf),
    Zip(Arc<Archive>, usize, bool),
}

/// A file in a folder or in an archive.
#[derive(Clone)]
pub struct Entry {
    /// From where its download starts, with "/".
    pub path: String,
    pub size: u64,
    /// Changes when the file does.
    pub mark: u64,
    pub at: Option<Millis>,
    place: Place,
}

impl Entry {
    /// The same file with its path from this folder on; None when it is elsewhere.
    pub fn below(&self, root: &str) -> Option<Entry> {
        self.path.strip_prefix(root).map(|rest| Entry { path: rest.into(), ..self.clone() })
    }
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(f, _)| f)
    }
    /// "Keep" of "Takeout/Keep/list.json".
    pub fn folder_name(&self) -> &str {
        self.folder().rsplit('/').next().unwrap_or("")
    }
    /// The name without its ending.
    pub fn stem(&self) -> &str {
        self.name().rsplit_once('.').map_or(self.name(), |(s, _)| s)
    }
    /// In small letters, without the point.
    pub fn ending(&self) -> String {
        self.name().rsplit_once('.').map_or(String::new(), |(_, e)| e.to_ascii_lowercase())
    }

    pub fn open(&self) -> Result<Box<dyn Read>> {
        match &self.place {
            Place::Disk(p) => Ok(Box::new(File::open(p).map_err(|e| anyhow::anyhow!(crate::db::plain(&e)))?)),
            Place::Zip(z, n, locked) => {
                if *locked {
                    bail!("locked with a password");
                }
                let (part, how) = data(z, *n)?;
                match how {
                    CompressionMethod::Stored => Ok(Box::new(part)),
                    CompressionMethod::Deflated => Ok(Box::new(DeflateDecoder::new(BufReader::with_capacity(1 << 16, part)).take(self.size))),
                    _ => bail!("packed in a way Crowler cannot read"),
                }
            }
        }
    }
    pub fn lines(&self) -> Result<Box<dyn BufRead>> {
        Ok(Box::new(BufReader::with_capacity(1 << 17, self.open()?)))
    }
    /// All of it, when it is no longer than `most`.
    pub fn bytes(&self, most: u64) -> Result<Vec<u8>> {
        if self.size > most {
            bail!("too large");
        }
        let mut b = Vec::with_capacity(self.size.min(1 << 22) as usize);
        self.open()?.take(most).read_to_end(&mut b)?;
        Ok(b)
    }
    /// As text: UTF-8, or UTF-16 with its mark in front.
    pub fn text(&self) -> Result<String> {
        Ok(as_text(self.bytes(256 << 20)?))
    }
    /// The first bytes, as text, to see what it is.
    pub fn start(&self, bytes: u64) -> String {
        let mut b = vec![];
        match self.open().map(|f| f.take(bytes).read_to_end(&mut b)) {
            Ok(Ok(_)) => as_text(b),
            _ => String::new(),
        }
    }
    /// A picture where it lies, when that is a file of its own.
    pub fn on_disk(&self) -> Option<Media> {
        match &self.place {
            Place::Disk(p) => Some(Media::File(p.to_string_lossy().into_owned())),
            Place::Zip(..) => None,
        }
    }
    pub fn path_on_disk(&self) -> Option<&Path> {
        match &self.place {
            Place::Disk(p) => Some(p),
            Place::Zip(..) => None,
        }
    }
}

/// Text in UTF-8, or in UTF-16 when it starts with the mark for that.
pub fn as_text(b: Vec<u8>) -> String {
    let wide = |b: &[u8], of: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| of([c[0], c[1]])).collect::<Vec<_>>());
    match b.as_slice() {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    }
}

/// Where the packed bytes of a file are, and how they are packed.
fn data(z: &Arc<Archive>, n: usize) -> Result<(Window, CompressionMethod)> {
    let mut own = Archive::clone(z);
    let (start, len, how) = {
        let f = own.by_index_raw(n)?;
        (f.data_start().context("damaged")?, f.compressed_size(), f.compression())
    };
    let all = own.into_inner();
    Ok((Window { of: all.of, start: all.start + start, len, pos: 0 }, how))
}

/// What the user named, or an archive in it: files that belong together.
pub struct Pack {
    /// The name of the archive, or of the folder.
    pub name: String,
    /// When it was made: the newer one of two downloads is the one that counts.
    pub at: Millis,
    pub archive: bool,
    pub files: Vec<Entry>,
}

/// What is found under the names the user gave.
#[derive(Default)]
pub struct Found {
    pub packs: Vec<Pack>,
    /// Archives that could not be opened, with why.
    pub wrong: Vec<(String, String)>,
}

/// Files on disk below these names, sorted, and one mark for all of them. Archives are not opened yet.
pub fn on_disk(names: &[PathBuf]) -> (Vec<(PathBuf, Vec<PathBuf>)>, String) {
    let mut all = vec![];
    let mut marks: Vec<String> = vec![];
    for n in names {
        let mut files = vec![];
        let wanted = |e: &walkdir::DirEntry| e.depth() == 0 || !e.file_name().to_str().is_some_and(|n| n.starts_with('.') || n == "node_modules" || n == "__MACOSX" || n.ends_with(".app") || n.ends_with(".photoslibrary") || n.ends_with(".download"));
        for f in walkdir::WalkDir::new(n).max_depth(14).sort_by_file_name().into_iter().filter_entry(wanted).flatten().filter(|e| e.file_type().is_file()).take(MOST) {
            files.push(f.into_path());
        }
        marks.extend(files.iter().map(|f| format!("{}\u{1}{}", f.to_string_lossy(), stamp(f))));
        all.push((n.clone(), files));
    }
    (all, format!("{:x}", hash64(&[&marks.join("\n")])))
}

/// Looks into the archives: one pack for each, and one for the other files of each folder.
pub fn open(disk: Vec<(PathBuf, Vec<PathBuf>)>, stop: &dyn Fn() -> bool) -> Found {
    let mut found = Found::default();
    let mut room = INNERS;
    for (root, files) in disk {
        let mut loose = Pack { name: named(&root), at: 0, archive: false, files: vec![] };
        let above = if root.is_file() { root.parent().map(Path::to_path_buf).unwrap_or_default() } else { root };
        for f in files {
            if stop() {
                return found;
            }
            if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
                let open = || -> Result<Archive> {
                    let file = File::open(&f).map_err(|e| anyhow::anyhow!(crate::db::plain(&e)))?;
                    let len = file.metadata()?.len();
                    Ok(ZipArchive::new(Window { of: Bytes::File(Arc::new(file)), start: 0, len, pos: 0 })?)
                };
                match open() {
                    Ok(z) => {
                        let at = std::fs::metadata(&f).map(|m| changed(&m)).unwrap_or(0);
                        look_into(z, named(&f), at, 1, &mut room, &mut found);
                    }
                    Err(e) => found.wrong.push((named(&f), format!("{e}"))),
                }
                continue;
            }
            let Ok(m) = std::fs::metadata(&f) else { continue };
            let at = changed(&m);
            loose.at = loose.at.max(at);
            let path = f.strip_prefix(&above).unwrap_or(&f).to_string_lossy().replace('\\', "/");
            loose.files.push(Entry { path, size: m.len(), mark: hash64(&[&format!("{}.{at}", m.len())]), at: Some(at), place: Place::Disk(f) });
        }
        if !loose.files.is_empty() {
            found.packs.push(loose);
        }
    }
    found
}

fn named(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn look_into(z: Archive, name: String, at: Millis, deep: usize, room: &mut u64, found: &mut Found) {
    // the date in its name is the service's own, also for the archives in it; that of the file may be of a copy
    let at = in_name(&name).unwrap_or(at);
    let z = Arc::new(z);
    let mut files = vec![];
    let mut inner = vec![];
    for n in 0..z.len().min(MOST) {
        let Ok(f) = z.by_index_data(n) else { continue };
        if f.is_dir() {
            continue;
        }
        // the Mac writes names in UTF-8 without saying so
        let path = match std::str::from_utf8(f.name_raw()) {
            Ok(s) => s.replace('\\', "/"),
            Err(_) => f.name().map(|n| n.replace('\\', "/")).unwrap_or_default(),
        };
        let path = path.trim_start_matches("./").trim_start_matches('/').to_string();
        let last = path.rsplit('/').next().unwrap_or("");
        if path.is_empty() || path.starts_with("__MACOSX/") || last.starts_with("._") || last == ".DS_Store" {
            continue;
        }
        let when = f.last_modified().and_then(|d| jiff::civil::DateTime::new(d.year() as i16, d.month() as i8, d.day() as i8, d.hour() as i8, d.minute() as i8, (d.second() as i8).min(59), 0).ok()).and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()).ok()).map(|z| z.timestamp().as_millisecond());
        let e = Entry { size: f.size(), mark: hash64(&[&format!("{:x}.{}", f.crc32(), f.size())]), at: when, place: Place::Zip(z.clone(), n, f.encrypted()), path };
        if e.ending() == "zip" {
            inner.push(e);
        } else {
            files.push(e);
        }
    }
    for e in inner {
        if deep >= DEEP {
            break;
        }
        match within(&e, room) {
            Ok(z) => look_into(z, e.name().to_string(), at, deep + 1, room, found),
            Err(why) => found.wrong.push((format!("{} in {name}", e.name()), format!("{why}"))),
        }
    }
    if !files.is_empty() {
        found.packs.push(Pack { name, at, archive: true, files });
    }
}

/// An archive inside an archive: read where it lies when it was put in as it is, else from memory.
fn within(e: &Entry, room: &mut u64) -> Result<Archive> {
    let Place::Zip(z, n, locked) = &e.place else { bail!("not in an archive") };
    if *locked {
        bail!("it is locked with a password");
    }
    let (part, how) = data(z, *n)?;
    if how == CompressionMethod::Stored {
        return Ok(ZipArchive::new(part)?);
    }
    if e.size > INNER || e.size > *room {
        bail!("it is a large archive inside another one: unpack the outer one and name its folder instead");
    }
    *room -= e.size;
    let b = e.bytes(INNER)?;
    let len = b.len() as u64;
    Ok(ZipArchive::new(Window { of: Bytes::Memory(Arc::new(b)), start: 0, len, pos: 0 })?)
}
