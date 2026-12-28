//! macOS: whatever QuickTime plays.

use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc::channel;
use std::time::Instant;

use anyhow::Context;
use block2::RcBlock;
use image::RgbImage;
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::{AVAsset, AVAssetImageGenerator, AVAssetImageGeneratorResult, AVMediaTypeVideo, AVURLAsset, NSValueAVFoundationExtensions};
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGImage;
use objc2_core_media::{CMTime, CMTimeFlags, kCMTimePositiveInfinity};
use objc2_foundation::{NSArray, NSError, NSString, NSURL, NSValue};

use super::{Film, Frame, GLANCE, glances, wide_apart};
use crate::Res;

/// Thousandths of a second, in which the times of frames are kept.
const SCALE: i32 = 1000;

fn asset(path: &Path) -> Res<Retained<AVURLAsset>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str().context("a name that cannot be written")?));
    Ok(unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) })
}

/// The first millisecond at which this frame is shown.
fn shown_at(t: CMTime) -> Option<u32> {
    let (value, scale) = (t.value, t.timescale as i64);
    (t.flags.contains(CMTimeFlags::Valid) && scale > 0 && value >= 0).then(|| (value * 1000).div_euclid(scale) + ((value * 1000) % scale > 0) as i64).and_then(|t| u32::try_from(t).ok())
}

/// The frames shown at these times, or up to `off` seconds beside them; without it, the nearest that take no work.
/// Those that are there when the time is up.
fn some(asset: &AVAsset, at: &[f64], most: u32, off: Option<f64>, until: Instant) -> Vec<Frame> {
    let (tell, got) = channel();
    let made = RcBlock::new(move |_: CMTime, img: *mut CGImage, at: CMTime, _: AVAssetImageGeneratorResult, _: *mut NSError| {
        // SAFETY: the picture is there until this returns
        let frame = NonNull::new(img).and_then(|i| Some(Frame { at: shown_at(at)?, img: crate::picture::drawn(unsafe { i.as_ref() }).ok()? }));
        let _ = tell.send(frame);
    });
    let from = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(asset) };
    let times: Vec<Retained<NSValue>> = at.iter().map(|s| unsafe { NSValue::valueWithCMTime(CMTime::with_seconds(*s, SCALE)) }).collect();
    // SAFETY: the block is of the kind that is asked for, and kept by the one who calls it
    unsafe {
        let off = off.map_or(kCMTimePositiveInfinity, |s| CMTime::with_seconds(s, SCALE));
        from.setAppliesPreferredTrackTransform(true);
        from.setMaximumSize(CGSize { width: most as f64, height: most as f64 });
        from.setRequestedTimeToleranceBefore(off);
        from.setRequestedTimeToleranceAfter(off);
        from.generateCGImagesAsynchronouslyForTimes_completionHandler(&NSArray::from_retained_slice(&times), RcBlock::as_ptr(&made) as _);
    }
    let mut out = vec![];
    for _ in at {
        match got.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(f) => out.extend(f),
            Err(_) => {
                unsafe { from.cancelAllCGImageGeneration() };
                break;
            }
        }
    }
    out
}

pub(super) fn film(path: &Path, until: Instant) -> Res<(Film, Vec<Frame>)> {
    autoreleasepool(|_| {
        let asset = asset(path)?;
        // SAFETY: names of the system. It reads the head of the file, which is what is wanted
        #[allow(deprecated)]
        let (track, long) = unsafe { (asset.tracksWithMediaType(AVMediaTypeVideo.context("no films")?).firstObject(), asset.duration()) };
        let track = track.context("no pictures in it")?;
        let (size, turned) = unsafe { (track.naturalSize(), track.preferredTransform()) };
        let (w, h) = (size.width.abs() as u32, size.height.abs() as u32);
        // filmed with the phone on its side
        let (width, height) = if turned.a == 0.0 && turned.b != 0.0 { (h, w) } else { (w, h) };
        let seconds = unsafe { long.seconds() };
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };

        let at = glances(seconds);
        let mut frames = some(&asset, &at, GLANCE, None, until);
        let far = wide_apart(seconds);
        let missed: Vec<f64> = at.iter().copied().filter(|t| !frames.iter().any(|f| (f.at as f64 / 1000.0 - t).abs() < far)).collect();
        if !missed.is_empty() {
            // a few of them, since each may be a long way from the frame it is built on
            let few: Vec<f64> = missed.iter().copied().step_by(missed.len().div_ceil(60)).collect();
            frames.extend(some(&asset, &few, GLANCE, Some(far / 2.0), until));
        }
        if frames.is_empty() {
            anyhow::bail!("no frame of it can be shown");
        }
        Ok((Film { seconds, width, height, moments: vec![] }, frames))
    })
}

pub(super) fn frame(path: &Path, at: u32, most: u32) -> Res<RgbImage> {
    autoreleasepool(|_| {
        let (asset, at) = (asset(path)?, [at as f64 / 1000.0]);
        let until = Instant::now() + std::time::Duration::from_secs(20);
        let one = |off| some(&asset, &at, most, off, until).pop();
        Ok(one(Some(0.0)).or_else(|| one(None)).context("no frame of it can be shown")?.img)
    })
}
