//! macOS: every picture Preview opens, through ImageIO, and the words in pictures through Vision.

use std::io::Read;
use std::ptr::null;

use anyhow::{Context, bail};
use image::RgbImage;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, Message};
use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFURL, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGInterpolationQuality, kCGColorSpaceSRGB};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSRange, NSString, ns_string};
use objc2_image_io::*;
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRequest, VNRequestTextRecognitionLevel};
use parking_lot::Mutex;

use super::{Facts, From, HUGE, Leaf, Line};
use crate::Res;
use crate::cards::when;
use crate::read::Src;

type Dict = NSDictionary<NSString, AnyObject>;

/// Core Foundation's strings and dictionaries are Foundation's under another name.
fn key(s: &'static CFString) -> &'static NSString {
    unsafe { &*(s as *const CFString as *const NSString) }
}

fn options(v: &[(&'static CFString, &AnyObject)]) -> Retained<Dict> {
    let (k, o): (Vec<&NSString>, Vec<&AnyObject>) = v.iter().map(|(k, o)| (key(k), *o)).unzip();
    NSDictionary::from_slices(&k, &o)
}

fn cf(d: &Dict) -> &CFDictionary {
    unsafe { &*(d as *const Dict as *const CFDictionary) }
}

fn source(src: &Src) -> Res<CFRetained<CGImageSource>> {
    let no = NSNumber::new_bool(false);
    let o = options(&[(unsafe { kCGImageSourceShouldCache }, &no)]);
    let s = unsafe {
        match src {
            Src::Path(p, _) => CFURL::from_file_path(p).and_then(|u| CGImageSource::with_url(&u, Some(cf(&o)))),
            Src::Held(_, b) | Src::Bytes(b) => CGImageSource::with_data(&CFData::from_bytes(b), Some(cf(&o))),
        }
    };
    let s = s.context("not a picture")?;
    if unsafe { s.count() } == 0 {
        bail!("not a picture");
    }
    Ok(s)
}

fn number(d: &Dict, k: &NSString) -> Option<f64> {
    d.objectForKey(k)?.downcast::<NSNumber>().ok().map(|n| n.doubleValue())
}
fn words_of(d: &Dict, k: &NSString) -> String {
    d.objectForKey(k).and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string().trim_matches(['\0', ' ']).to_string()).unwrap_or_default()
}
fn within(d: &Dict, k: &NSString) -> Option<Retained<Dict>> {
    let o = d.objectForKey(k)?.downcast::<NSDictionary>().ok()?;
    // the keys of ImageIO's dictionaries are strings
    Some(unsafe { Retained::cast_unchecked(o) })
}

fn properties(s: &CGImageSource, i: usize) -> Option<Retained<Dict>> {
    let d = unsafe { s.properties_at_index(i, None) }?;
    let p = CFRetained::as_ptr(&d).as_ptr() as *mut Dict;
    unsafe { Retained::retain(p) }
}

fn size(s: &CGImageSource, i: usize) -> u64 {
    properties(s, i).map_or(0, |d| (number(&d, ns_string!("PixelWidth")).unwrap_or(0.0) * number(&d, ns_string!("PixelHeight")).unwrap_or(0.0)) as u64)
}

/// Which picture of a file with several: the largest of an icon, the one a photo names as its own.
fn which(s: &CGImageSource) -> (usize, u64) {
    let n = unsafe { s.count() };
    let icon = unsafe { s.r#type() }.is_some_and(|t| ["com.apple.icns", "com.microsoft.ico", "com.microsoft.cur"].contains(&t.to_string().as_str()));
    if icon {
        return (0..n.min(64)).map(|i| (i, size(s, i))).max_by_key(|x| x.1).unwrap_or((0, 0));
    }
    let i = unsafe { s.primary_image_index() };
    let i = if i < n { i } else { 0 };
    (i, size(s, i))
}

/// `page`: one of a TIFF with several.
pub(crate) fn open(src: &Src, page: Option<Leaf>, most: u32) -> Res<RgbImage> {
    if let Some(p) = page.filter(|p| p.mixed) {
        // ImageIO counts those that are no pages, but then leaves out as many at the end
        let mut all = vec![];
        From::page(src.open()?, p)?.take(1 << 30).read_to_end(&mut all)?;
        return open(&Src::Bytes(&all), Some(Leaf { nth: 0, mixed: false, ..p }), most);
    }
    autoreleasepool(|_| {
        let s = source(src)?;
        let (i, pixels) = page.map_or_else(|| which(&s), |p| (p.nth, size(&s, p.nth)));
        if pixels > HUGE {
            bail!("too large a picture");
        }
        let (yes, most) = (NSNumber::new_bool(true), NSNumber::new_u32(most.max(1)));
        // from the picture itself, or the small one its maker put beside it, if any
        let make = |itself: bool| {
            let how = NSNumber::new_bool(itself);
            let o = unsafe { options(&[(kCGImageSourceCreateThumbnailFromImageAlways, &how), (kCGImageSourceCreateThumbnailWithTransform, &yes), (kCGImageSourceThumbnailMaxPixelSize, &most), (kCGImageSourceShouldCacheImmediately, &yes)]) };
            unsafe { s.thumbnail_at_index(i, Some(cf(&o))) }
        };
        let long = |c: &CGImage| CGImage::width(Some(c)).max(CGImage::height(Some(c)));
        let kind = unsafe { s.r#type() }.map(|t| t.to_string()).unwrap_or_default();
        // developing a raw photo takes a second, and a phone's photo has to be opened whole to be made small: the
        // camera's own small picture is as good to look at when it is large enough. (That of a JPEG may be of
        // the photo before someone changed it, and a JPEG is quick.)
        let enough = if kind.contains("raw") { 7 } else { 10 };
        let quick = if enough < 10 || kind.contains("hei") { make(false).filter(|c| long(c) as u32 * 10 >= most.as_u32() * enough) } else { None };
        let c = quick.or_else(|| make(true)).context("the picture cannot be opened")?;
        draw(&c)
    })
}

/// Onto white, in plain sRGB.
pub(crate) fn draw(c: &CGImage) -> Res<RgbImage> {
    let (w, h) = (CGImage::width(Some(c)), CGImage::height(Some(c)));
    if w == 0 || h == 0 {
        bail!("an empty picture");
    }
    let mut px = vec![255u8; w * h * 4];
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).context("no colours")?;
    // SAFETY: the context writes to `px`, which is as large as it is told and outlives it
    let cx = unsafe { CGBitmapContextCreate(px.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), CGImageAlphaInfo::NoneSkipLast.0) }.context("no room for the picture")?;
    let all = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w as f64, height: h as f64 } };
    CGContext::set_interpolation_quality(Some(&cx), CGInterpolationQuality::None);
    CGContext::draw_image(Some(&cx), all, Some(c));
    drop(cx);
    let mut out = Vec::with_capacity(w * h * 3);
    for p in px.chunks_exact(4) {
        out.extend_from_slice(&p[..3]);
    }
    super::from_raw(w as u32, h as u32, out)
}

pub(crate) fn facts(src: &Src) -> Res<Facts> {
    autoreleasepool(|_| {
        let s = source(src)?;
        let d = properties(&s, which(&s).0).context("not a picture")?;
        let get = |k: &NSString| number(&d, k).unwrap_or(0.0) as u32;
        let mut f = Facts { width: get(ns_string!("PixelWidth")), height: get(ns_string!("PixelHeight")), ..Default::default() };
        if f.width == 0 || f.height == 0 {
            bail!("a picture without a size");
        }
        // 5 to 8: taken with the camera on its side
        if get(ns_string!("Orientation")) >= 5 {
            std::mem::swap(&mut f.width, &mut f.height);
        }
        if let Some(t) = within(&d, ns_string!("{TIFF}")) {
            let (make, model) = (words_of(&t, ns_string!("Make")), words_of(&t, ns_string!("Model")));
            f.camera = super::camera(&make, &model);
            f.about = words_of(&t, ns_string!("ImageDescription"));
        }
        if let Some(x) = within(&d, ns_string!("{Exif}")) {
            let at = words_of(&x, ns_string!("DateTimeOriginal"));
            f.taken = when(&format!("{at}{}", words_of(&x, ns_string!("OffsetTimeOriginal"))));
        }
        if let Some(i) = within(&d, ns_string!("{IPTC}")) {
            let c = words_of(&i, ns_string!("Caption/Abstract"));
            if !c.is_empty() {
                f.about = c;
            }
        }
        if let Some(g) = within(&d, ns_string!("{GPS}"))
            && let (Some(lat), Some(lon)) = (number(&g, ns_string!("Latitude")), number(&g, ns_string!("Longitude")))
        {
            let lat = if words_of(&g, ns_string!("LatitudeRef")) == "S" { -lat } else { lat };
            let lon = if words_of(&g, ns_string!("LongitudeRef")) == "W" { -lon } else { lon };
            f.place = super::place(lat, lon);
        }
        Ok(f)
    })
}

/// Our pixels as the system's picture.
fn handed(img: &RgbImage) -> Res<CFRetained<CGImage>> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).context("no colours")?;
    let data = CFData::from_bytes(img.as_raw());
    let from = CGDataProvider::with_cf_data(Some(&data)).context("no picture")?;
    // SAFETY: the data is `h` rows of `w * 3` bytes, as it is told
    unsafe { CGImage::new(w, h, 8, 24, w * 3, Some(&space), CGBitmapInfo(0), Some(&from), null(), false, CGColorRenderingIntent::RenderingIntentDefault) }.context("no picture")
}

/// Where each word of a line begins and ends on the picture. None when one of them is not known.
fn words_of_line(t: &VNRecognizedText, text: &str) -> Vec<[f64; 2]> {
    let mut at = 0;
    let of = |w: &str| {
        let (from, long) = (at, w.encode_utf16().count());
        at += long + 1;
        let b = unsafe { t.boundingBoxForRange_error(NSRange::new(from, long)).ok()?.boundingBox() };
        Some([b.origin.x, b.origin.x + b.size.width])
    };
    text.split(' ').map(of).collect::<Option<Vec<_>>>().unwrap_or_default()
}

/// macOS reads more letters than Crowler's own reader, and old scans better.
pub(crate) fn other_letters() -> bool {
    true
}

/// Which of Vision's two readers to ask. The newer one knows more scripts. On some Macs with macOS 27 it reads one picture
/// after the program has started, and from then on fails or finds nothing (github.com/amebalabs/TRex/pull/95), where the
/// older one goes on reading.
#[derive(Default)]
struct Readers {
    older: bool,
    /// So many pictures one after the other had no words.
    nothing: u32,
}

impl Readers {
    /// `print`: there should be words in it.
    fn read(&mut self, print: bool, newer: impl FnOnce() -> Res<Vec<Line>>, older: impl FnOnce() -> Res<Vec<Line>>) -> Res<Vec<Line>> {
        if self.older {
            return older();
        }
        let got = newer();
        self.nothing = if matches!(&got, Ok(l) if l.is_empty()) { self.nothing + 1 } else { 0 };
        // most photos have none, so they are looked at a second time only now and then
        let sure = match &got {
            Ok(l) => !l.is_empty() || !print && (self.nothing < 8 || !self.nothing.is_power_of_two()),
            Err(_) => false,
        };
        if sure {
            return got;
        }
        match older() {
            Ok(l) => {
                self.older = got.is_err() || !l.is_empty();
                Ok(l)
            }
            Err(_) => got,
        }
    }
}

/// Which of Vision's readers that is: the one of macOS 11.
const OLDER: usize = 2;

pub(crate) fn words(img: &RgbImage) -> Res<Vec<Line>> {
    static READERS: Mutex<Readers> = Mutex::new(Readers { older: false, nothing: 0 });
    READERS.lock().read(super::looks_like_page(img), || words_by(img, false), || words_by(img, true))
}

fn words_by(img: &RgbImage, older: bool) -> Res<Vec<Line>> {
    autoreleasepool(|_| {
        let c = handed(img)?;
        let ask = VNRecognizeTextRequest::new();
        if older {
            unsafe { ask.setRevision(OLDER) };
        }
        ask.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        // to correct what was read by the words of the language takes as long as the reading, and finds one word in a
        // thousand more. Without telling the language apart, Arabic, Chinese, Japanese and Korean are not read at all
        // (docs/bench/documents.txt)
        ask.setUsesLanguageCorrection(false);
        ask.setAutomaticallyDetectsLanguage(true);
        // SAFETY: no options, so none of the wrong type
        let on = unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &c, &NSDictionary::new()) };
        let r: &VNRequest = &ask;
        on.performRequests_error(&NSArray::from_retained_slice(&[r.retain()])).map_err(|e| anyhow::anyhow!("{}", e.localizedDescription()))?;
        let mut out = vec![];
        for o in ask.results().into_iter().flatten() {
            let Some(t) = o.topCandidates(1).firstObject() else { continue };
            // from the bottom left, 0 to 1
            let (b, from, to) = unsafe { (o.boundingBox(), o.bottomLeft(), o.bottomRight()) };
            let tilt = ((from.y - to.y) * img.height() as f64).atan2((to.x - from.x) * img.width() as f64) as f32;
            let text = t.string().to_string();
            let words = if b.size.width > 0.0 { words_of_line(&t, &text).into_iter().map(|w| w.map(|x| (((x - b.origin.x) / b.size.width) as f32).clamp(0.0, 1.0))).collect() } else { vec![] };
            out.push(Line { text, x: b.origin.x as f32, y: (1.0 - b.origin.y - b.size.height) as f32, w: b.size.width as f32, h: b.size.height as f32, sure: t.confidence(), tilt, words });
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CFMutableData;

    /// A phone puts a small picture beside the large one.
    #[test]
    fn a_phones_photo() {
        let img = RgbImage::from_fn(2400, 1800, |x, y| image::Rgb([(x / 10) as u8, (y / 8) as u8, ((x * y) >> 14) as u8]));
        let out = CFMutableData::new(None, 0).unwrap();
        let kind = CFString::from_static_str("public.heic");
        let yes = NSNumber::new_bool(true);
        let done = unsafe {
            let to = CGImageDestination::with_data(&out, &kind, 1, None).unwrap();
            to.add_image(&handed(&img).unwrap(), Some(cf(&options(&[(kCGImageDestinationEmbedThumbnail, &yes)]))));
            to.finalize()
        };
        assert!(done);
        let b = out.to_vec();
        let took = |most: u32, want: (u32, u32)| {
            let t = std::time::Instant::now();
            let i = open(&Src::Bytes(&b), None, most).unwrap();
            let t = t.elapsed();
            assert_eq!(i.dimensions(), want);
            // right on the right, green at the foot
            assert!(i.get_pixel(want.0 - 4, 4)[0] > 200 && i.get_pixel(4, want.1 - 4)[1] > 180, "{most}");
            t
        };
        took(100, (100, 75));
        println!("{:?} from the small one, {:?} from the photo", took(100, (100, 75)), took(1200, (1200, 900)));
    }

    #[test]
    fn the_older_reader_takes_over_when_the_newer_one_stops() {
        let line = |t: &str| Ok(vec![Line { text: t.into(), ..Default::default() }]);
        let text = |r: Res<Vec<Line>>| r.unwrap().iter().map(|l| l.text.clone()).collect::<String>();
        let bad = || anyhow::bail!("no reader");
        // it fails: the other one from then on
        let mut r = Readers::default();
        assert_eq!(text(r.read(true, || line("new"), bad)), "new");
        assert_eq!(text(r.read(false, bad, || line("old"))), "old");
        assert_eq!(text(r.read(false, || line("new"), || line("old"))), "old");
        // it finds nothing on a page with print
        let mut r = Readers::default();
        assert_eq!((text(r.read(true, || Ok(vec![]), || line("old"))), r.older), ("old".into(), true));
        // photos without words are believed, but not for ever
        let mut r = Readers::default();
        for _ in 0..7 {
            assert_eq!(text(r.read(false, || Ok(vec![]), || panic!("asked twice"))), "");
        }
        assert_eq!((text(r.read(false, || Ok(vec![]), || Ok(vec![]))), r.older), (String::new(), false));
        for _ in 9..16 {
            r.read(false, || Ok(vec![]), || panic!("asked twice")).unwrap();
        }
        assert_eq!((text(r.read(false, || Ok(vec![]), || line("old"))), r.older), ("old".into(), true));
        // neither reads: why the first one did not
        let mut r = Readers::default();
        assert!(r.read(true, bad, || anyhow::bail!("other")).unwrap_err().to_string() == "no reader" && !r.older);
    }
}
