//! Archives: the names inside. What is in the files inside is not read, and nothing is unpacked to disk.

use std::io::Read as _;

use flate2::read::GzDecoder;

use crate::Res;
use crate::office::Pack;
use crate::read::{Ctx, Read, Src};

fn list(names: impl Iterator<Item = String>, cx: &Ctx, r: &mut Read) {
    let mut out = cx.text();
    let mut n = 0u64;
    for name in names {
        n += 1;
        if n > cx.tools.limits.names as u64 {
            break;
        }
        // what macOS adds beside each file
        if !name.starts_with("__MACOSX/") && !name.ends_with(".DS_Store") {
            out.line(&name.replace('\0', ""));
        }
        if out.full() {
            break;
        }
    }
    r.parts = out.done();
}

pub(crate) fn zip(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let p = Pack::open(src, cx)?;
    r.note("files", p.names.iter().filter(|n| !n.ends_with('/')).count());
    list(p.names.iter().cloned(), cx, r);
    Ok(())
}

pub(crate) fn tar(src: &Src, packed: bool, cx: &Ctx, r: &mut Read) -> Res {
    let f = src.open()?;
    // a few letters can unpack to terabytes: stop at the limit, with the names so far
    let f: Box<dyn std::io::Read> = if packed { Box::new(GzDecoder::new(f)) } else { Box::new(f) };
    let mut a = ::tar::Archive::new(f.take(cx.tools.limits.unpacked.max(if packed { 0 } else { src.len() })));
    let mut bad = false;
    let entries = a.entries()?.map_while(|e| {
        bad = e.is_err();
        if cx.late() {
            return None;
        }
        Some(e.ok()?.path().ok()?.to_string_lossy().into_owned())
    });
    list(entries, cx, r);
    if bad && r.parts.is_empty() {
        anyhow::bail!("damaged");
    }
    Ok(())
}
