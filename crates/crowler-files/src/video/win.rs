//! Windows: whatever its own player plays, through Media Foundation.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use image::imageops::{rotate90, rotate180, rotate270};
use image::{DynamicImage, Rgb, RgbImage};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToUInt64WithDefault};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCSTR, PCWSTR, s, w};

use super::{Film, Frame, GLANCE, glances, wide_apart};
use crate::Res;

/// Its clock counts tenths of a millionth of a second.
const TICKS: f64 = 1e7;
const PICTURES: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Each frame is a jump of its own here. Looking through a film should not take longer than this.
const LONG: Duration = Duration::from_secs(12);

/// A function of a library that some editions of Windows come without. Asked for by its name when there is a film to look
/// at: named in the program itself, it would keep Crowler from starting there.
///
/// # Safety
/// `F` has to be what the function takes and gives.
unsafe fn from<F: Copy>(library: PCWSTR, name: PCSTR) -> Res<F> {
    // SAFETY: a library of the system's own folder, which stays loaded; the caller vouches for the kind
    unsafe {
        let l = LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32).context("this Windows has no player")?;
        let f = GetProcAddress(l, name).context("this Windows has no player")?;
        Ok(std::mem::transmute_copy(&f))
    }
}

struct Open {
    from: IMFSourceReader,
    seconds: f64,
    /// As it is shown.
    size: (u32, u32),
    /// Quarter turns to the right that are left to make it upright.
    turns: u32,
    most: u32,
}

/// Two numbers of 32 bits in one of 64.
fn pair(v: u64) -> (u32, u32) {
    ((v >> 32) as u32, v as u32)
}
fn paired(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

fn open(path: &Path, most: u32) -> Res<Open> {
    // SAFETY: calls of the system in the order it wants, with names that live as long as the call
    unsafe {
        // both last as long as the program, and may be asked for again
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let start: unsafe extern "system" fn(u32, u32) -> HRESULT = from(w!("mfplat.dll"), s!("MFStartup"))?;
        let list: unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT = from(w!("mfplat.dll"), s!("MFCreateAttributes"))?;
        let kind: unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT = from(w!("mfplat.dll"), s!("MFCreateMediaType"))?;
        let reader: unsafe extern "system" fn(PCWSTR, *mut c_void, *mut Option<IMFSourceReader>) -> HRESULT = from(w!("mfreadwrite.dll"), s!("MFCreateSourceReaderFromURL"))?;
        start(MF_VERSION, MFSTARTUP_LITE).ok()?;
        let mut how = None;
        list(&mut how, 3).ok()?;
        let how = how.context("no room")?;
        how.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        how.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        // a frame as soon as it is there, not once those after it are too
        how.SetUINT32(&MF_LOW_LATENCY, 1)?;
        let mut film = None;
        reader(PCWSTR(HSTRING::from(path.as_os_str()).as_ptr()), how.as_raw(), &mut film).ok()?;
        let from = film.context("no film")?;
        from.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        from.SetStreamSelection(PICTURES, true)?;

        let own = from.GetNativeMediaType(PICTURES, 0)?;
        let (w, h) = pair(own.GetUINT64(&MF_MT_FRAME_SIZE)?);
        if w == 0 || h == 0 {
            bail!("no pictures in it");
        }
        // the dots of old films are not square
        let (a, b) = pair(own.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).unwrap_or(paired(1, 1)));
        let wide = (w as u64 * a.max(1) as u64 / b.max(1) as u64).clamp(1, 16_384) as u32;
        let turned = |of: &IMFMediaType| of.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) / 90 % 4;
        let size = if turned(&own) % 2 == 1 { (h, wide) } else { (wide, h) };

        let mut want = None;
        kind(&mut want).ok()?;
        let want = want.context("no room")?;
        want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        // made small and turned upright on the way, by the graphics chip where there is one. Asked for as it lies, a film
        // that stands would come upright all the same, with black beside it
        let by = (wide.max(h) as f64 / most.max(16) as f64).max(1.0);
        let even = |v: u32| ((v as f64 / by / 2.0).round() as u32 * 2).max(2);
        want.SetUINT64(&MF_MT_FRAME_SIZE, paired(even(size.0), even(size.1)))?;
        want.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, paired(1, 1))?;
        if from.SetCurrentMediaType(PICTURES, None, &want).is_err() {
            want.DeleteItem(&MF_MT_FRAME_SIZE)?;
            want.DeleteItem(&MF_MT_PIXEL_ASPECT_RATIO)?;
            from.SetCurrentMediaType(PICTURES, None, &want)?;
        }
        let long = from.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).map_or(0, |v| PropVariantToUInt64WithDefault(&v, 0));
        // where nothing turned it, it still says so
        let turns = turned(&from.GetCurrentMediaType(PICTURES)?);
        Ok(Open { from, seconds: long as f64 / TICKS, size, turns, most })
    }
}

impl Open {
    /// The frame shown at this time; when it need not be `exact`, the nearest before it that takes no work.
    fn at(&self, seconds: f64, exact: bool, until: Instant) -> Res<Option<Frame>> {
        // SAFETY: as above; what is read is handed over whole
        unsafe {
            self.from.SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from((seconds * TICKS) as i64))?;
            let mut last = None;
            while Instant::now() < until {
                let (mut flags, mut time, mut sample) = (0u32, 0i64, None);
                self.from.ReadSample(PICTURES, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                    break;
                }
                let Some(sample) = sample else { continue };
                last = Some((time, sample));
                if !exact || time as f64 / TICKS + 0.05 >= seconds {
                    break;
                }
            }
            let Some((time, sample)) = last else { return Ok(None) };
            let at = (time.max(0) as u64).div_ceil(10_000) as u32;
            Ok(Some(Frame { at, img: self.picture(&sample)? }))
        }
    }

    /// Its dots, upright and no larger than wanted.
    fn picture(&self, sample: &IMFSample) -> Res<RgbImage> {
        // SAFETY: the dots are read while they are locked, and no further than there are any
        let (px, w, h, row) = unsafe {
            let kind = self.from.GetCurrentMediaType(PICTURES)?;
            let (w, h) = pair(kind.GetUINT64(&MF_MT_FRAME_SIZE)?);
            // less than nothing: the last line comes first
            let row = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w as i32 * 4, |r| r as i32);
            let b = sample.ConvertToContiguousBuffer()?;
            let (mut at, mut long) = (null_mut(), 0);
            b.Lock(&mut at, None, Some(&mut long))?;
            let px = if at.is_null() { vec![] } else { std::slice::from_raw_parts(at, long as usize).to_vec() };
            b.Unlock()?;
            (px, w, h, row)
        };
        let long = row.unsigned_abs() as usize;
        if w == 0 || h == 0 || long < w as usize * 4 || px.len() < long * h as usize {
            bail!("a frame cut short");
        }
        let img = RgbImage::from_fn(w, h, |x, y| {
            let y = if row < 0 { h - 1 - y } else { y };
            let i = y as usize * long + x as usize * 4;
            Rgb([px[i + 2], px[i + 1], px[i]])
        });
        let img = if w.max(h) > self.most { DynamicImage::ImageRgb8(img).thumbnail(self.most, self.most).into_rgb8() } else { img };
        Ok(match self.turns {
            1 => rotate90(&img),
            2 => rotate180(&img),
            3 => rotate270(&img),
            _ => img,
        })
    }
}

pub(super) fn film(path: &Path, until: Instant) -> Res<(Film, Vec<Frame>)> {
    let f = open(path, GLANCE)?;
    let until = until.min(Instant::now() + LONG);
    let at = glances(f.seconds);
    let mut frames: Vec<Frame> = vec![];
    // a few from all over it first, then those between: whenever the time is up, none of it is left out
    let in_turn = [8usize, 4, 2, 1].into_iter().flat_map(|step| (0..at.len()).step_by(step).filter(move |i| step == 8 || i % (step * 2) != 0));
    let mut missed = vec![];
    for i in in_turn {
        if Instant::now() >= until {
            break;
        }
        match f.at(at[i], false, until) {
            Ok(Some(x)) => {
                if (at[i] - x.at as f64 / 1000.0).abs() > wide_apart(f.seconds) {
                    missed.push(at[i]);
                }
                frames.push(x);
            }
            Ok(None) => {}
            Err(e) if frames.is_empty() => return Err(e),
            Err(_) => {}
        }
    }
    for t in missed.iter().step_by(missed.len().div_ceil(60).max(1)) {
        if Instant::now() >= until {
            break;
        }
        frames.extend(f.at(*t, true, until).ok().flatten());
    }
    if frames.is_empty() {
        bail!("no frame of it can be shown");
    }
    Ok((Film { seconds: f.seconds, width: f.size.0, height: f.size.1, moments: vec![] }, frames))
}

pub(super) fn frame(path: &Path, at: u32, most: u32) -> Res<RgbImage> {
    let f = open(path, most)?;
    Ok(f.at(at as f64 / 1000.0, true, Instant::now() + Duration::from_secs(20))?.context("no frame of it can be shown")?.img)
}
