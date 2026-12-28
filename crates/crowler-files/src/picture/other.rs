//! Pictures where the system does not open them: the `image` crate, photos (JPEG) decoded at a smaller size.

use std::io::{BufRead, BufReader, Seek};

use anyhow::{Context, bail};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbImage};

#[cfg(not(target_os = "macos"))]
use super::Line;
use super::{Facts, From, HUGE, Leaf};
use crate::Res;
use crate::cards::when;
use crate::read::Src;

/// `page`: one of a TIFF with several.
pub(crate) fn open(src: &Src, page: Option<Leaf>, most: u32) -> Res<RgbImage> {
    if let Some(page) = page {
        return Ok(on_white(shrink(decoded(ImageReader::with_format(BufReader::new(From::page(src.open()?, page)?), ImageFormat::Tiff))?, most)));
    }
    let turn = exif(src).as_ref().and_then(|e| e.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?.value.get_uint(0)).unwrap_or(1);
    let img = if src.head(3)? == [0xFF, 0xD8, 0xFF] { photo(src, most).or_else(|_| any(src))? } else { any(src)? };
    let mut img = shrink(img, most);
    if let Some(o) = Orientation::from_exif(turn as u8) {
        img.apply_orientation(o);
    }
    Ok(on_white(img))
}

/// A JPEG at an eighth, a quarter or half its size, when that is still enough.
fn photo(src: &Src, most: u32) -> Res<DynamicImage> {
    let mut d = jpeg_decoder::Decoder::new(src.open()?);
    d.set_max_decoding_buffer_size(HUGE as usize * 4);
    d.read_info()?;
    let i = d.info().context("no picture")?;
    let long = i.width.max(i.height) as u32;
    let by = (long as f32 / most.max(1) as f32).max(1.0);
    d.scale((i.width as f32 / by).ceil() as u16, (i.height as f32 / by).ceil() as u16)?;
    let px = d.decode()?;
    let i = d.info().context("no picture")?;
    let (w, h) = (i.width as u32, i.height as u32);
    Ok(match i.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => DynamicImage::ImageRgb8(super::from_raw(w, h, px)?),
        jpeg_decoder::PixelFormat::L8 => DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, px).context("cut short")?),
        // for print: the other reader knows what to do
        _ => bail!("not a photo for screens"),
    })
}

fn reader<'a>(src: &'a Src) -> Res<ImageReader<impl BufRead + Seek + 'a>> {
    Ok(ImageReader::new(src.open()?).with_guessed_format()?)
}

fn any(src: &Src) -> Res<DynamicImage> {
    decoded(reader(src)?)
}

fn decoded(mut r: ImageReader<impl BufRead + Seek>) -> Res<DynamicImage> {
    let mut l = Limits::default();
    l.max_alloc = Some(HUGE * 4);
    r.limits(l);
    let d = r.into_decoder()?;
    let (w, h) = d.dimensions();
    if w as u64 * h as u64 > HUGE {
        bail!("too large a picture");
    }
    Ok(DynamicImage::from_decoder(d)?)
}

fn shrink(img: DynamicImage, most: u32) -> DynamicImage {
    let long = img.width().max(img.height());
    if long <= most {
        return img;
    }
    // the average of what falls together: quick, and without the shimmer of leaving pixels out
    img.thumbnail(most.max(1), most.max(1))
}

fn on_white(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let a = img.into_rgba8();
    RgbImage::from_fn(a.width(), a.height(), |x, y| {
        let p = a.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * p[3] as u32 + 255 * (255 - p[3] as u32) + 127) / 255) as u8;
        image::Rgb([mix(p[0]), mix(p[1]), mix(p[2])])
    })
}

fn exif(src: &Src) -> Option<exif::Exif> {
    exif::Reader::new().read_from_container(&mut src.open().ok()?).ok()
}

pub(crate) fn facts(src: &Src) -> Res<Facts> {
    let mut f = Facts::default();
    let size = reader(src)?.into_dimensions();
    if let Some(e) = exif(src) {
        let text = |t: exif::Tag| match e.get_field(t, exif::In::PRIMARY).map(|f| &f.value) {
            Some(exif::Value::Ascii(v)) => v.first().map(|b| String::from_utf8_lossy(b).trim_matches(['\0', ' ']).to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        f.camera = super::camera(&text(exif::Tag::Make), &text(exif::Tag::Model));
        f.about = text(exif::Tag::ImageDescription);
        f.taken = when(&format!("{}{}", text(exif::Tag::DateTimeOriginal), text(exif::Tag::OffsetTimeOriginal)));
        let angle = |t: exif::Tag, side: exif::Tag, minus: &str| match e.get_field(t, exif::In::PRIMARY).map(|f| &f.value) {
            Some(exif::Value::Rational(v)) if v.len() == 3 => {
                let n = v[0].to_f64() + v[1].to_f64() / 60.0 + v[2].to_f64() / 3600.0;
                Some(if text(side) == minus { -n } else { n })
            }
            _ => None,
        };
        if let (Some(lat), Some(lon)) = (angle(exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef, "S"), angle(exif::Tag::GPSLongitude, exif::Tag::GPSLongitudeRef, "W")) {
            f.place = super::place(lat, lon);
        }
        // the size as it stands, not as it was taken
        let turn = e.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).unwrap_or(1);
        // formats this reader cannot open (HEIC) still say how large they are
        let said = |t| e.get_field(t, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).unwrap_or(0);
        let (w, h) = size.unwrap_or((said(exif::Tag::PixelXDimension), said(exif::Tag::PixelYDimension)));
        (f.width, f.height) = if turn >= 5 { (h, w) } else { (w, h) };
    } else {
        (f.width, f.height) = size?;
    }
    if f.width == 0 {
        bail!("a picture without a size");
    }
    Ok(f)
}

/// Whether the person reads other letters than those Crowler's own reader knows, and Windows has a reader for them.
#[cfg(windows)]
pub(crate) fn other_letters() -> bool {
    let known = || {
        let l = windows::Media::Ocr::OcrEngine::TryCreateFromUserProfileLanguages()?.RecognizerLanguage()?;
        let (script, tag) = (l.Script()?.to_string_lossy(), l.LanguageTag()?.to_string_lossy().to_lowercase());
        windows::core::Result::Ok(script == "Hans" || script == "Latn" && tag.split('-').next() != Some("vi"))
    };
    // no reader for any language of theirs
    !known().unwrap_or(true)
}

/// Windows' own reader, in the languages the person has.
#[cfg(windows)]
pub(crate) fn words(img: &RgbImage) -> Res<Vec<Line>> {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    let most = OcrEngine::MaxImageDimension()?;
    let small;
    let img = if img.width().max(img.height()) > most {
        small = shrink(DynamicImage::ImageRgb8(img.clone()), most).into_rgb8();
        &small
    } else {
        img
    };
    let (w, h) = (img.width(), img.height());
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for p in img.pixels() {
        px.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let to = DataWriter::new()?;
    to.WriteBytes(&px)?;
    let map = SoftwareBitmap::CreateCopyFromBuffer(&to.DetachBuffer()?, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
    let Ok(engine) = OcrEngine::TryCreateFromUserProfileLanguages() else { return Ok(vec![]) };
    let found = engine.RecognizeAsync(&map)?.join()?;
    let mut out = vec![];
    // it finds the words level, and says how far it had to turn the picture for that
    let tilt = found.TextAngle().and_then(|a| a.Value()).unwrap_or(0.0).to_radians() as f32;
    for l in found.Lines()? {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0f32, 0f32);
        let mut words = vec![];
        for word in l.Words()? {
            let b = word.BoundingRect()?;
            (x0, y0, x1, y1) = (x0.min(b.X), y0.min(b.Y), x1.max(b.X + b.Width), y1.max(b.Y + b.Height));
            words.push([b.X, b.X + b.Width]);
        }
        words.iter_mut().flatten().for_each(|x| *x = (*x - x0) / (x1 - x0).max(1.0));
        let (fw, fh) = (w as f32, h as f32);
        // it does not say how sure it is
        out.push(Line { text: l.Text()?.to_string_lossy(), x: x0 / fw, y: y0 / fh, w: (x1 - x0) / fw, h: (y1 - y0) / fh, sure: 1.0, tilt, words });
    }
    Ok(out)
}

/// Languages written with letters that Crowler's own reader does not know: their names on this computer, and those that
/// Tesseract has for them.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
const OTHERS: &str = "ru:rus uk:ukr be:bel bg:bul mk:mkd sr:srp kk:kaz ky:kir mn:mon tg:tgk el:ell he:heb yi:yid ar:ara fa:fas ur:urd ps:pus ug:uig hi:hin mr:mar ne:nep bn:ben as:asm pa:pan gu:guj or:ori ta:tam te:tel kn:kan ml:mal si:sin th:tha lo:lao km:khm my:mya bo:bod ka:kat hy:hye am:amh ti:tir ja:jpn ko:kor vi:vie zh_tw:chi_tra zh_hk:chi_tra";

/// Of the languages Tesseract has, those to read in. More than four take too long: then the person's own, and English.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
fn few(all: Vec<String>, person: &str) -> Vec<String> {
    if all.len() <= 4 {
        return all;
    }
    let person = person.to_lowercase();
    let person = person.split(['.', '@']).next().unwrap_or_default();
    let own = OTHERS.split(' ').filter_map(|l| l.split_once(':')).find(|(l, _)| *l == person || Some(*l) == person.split('_').next()).map(|l| l.1);
    all.into_iter().filter(|l| l == "eng" || Some(l.as_str()) == own).collect()
}

/// The languages in which Tesseract reads here. None when it is not installed.
#[cfg(not(any(windows, target_os = "macos")))]
fn languages() -> &'static [String] {
    use std::process::{Command, Stdio};
    static ALL: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let Ok(o) = Command::new("tesseract").arg("--list-langs").stdin(Stdio::null()).stderr(Stdio::null()).output() else { return vec![] };
        let all = String::from_utf8_lossy(&o.stdout).lines().skip(1).map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && l != "osd").collect();
        few(all, &["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty())).unwrap_or_default())
    })
}

/// Whether Tesseract is here with letters that Crowler's own reader does not know: then somebody wanted them read.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn other_letters() -> bool {
    languages().iter().any(|l| OTHERS.split(' ').any(|o| o.split_once(':').is_some_and(|o| o.1 == l)))
}

/// Tesseract, when it is installed.
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn words(img: &RgbImage) -> Res<Vec<Line>> {
    use std::io::{Read as _, Write as _};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let langs = languages().join("+");
    if langs.is_empty() {
        return Ok(vec![]);
    }
    let mut c = Command::new("tesseract").args(["stdin", "stdout", "-l", &langs, "--psm", "3", "tsv"]).env("OMP_THREAD_LIMIT", "2").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut to = c.stdin.take().context("no way in")?;
    let mut from = c.stdout.take().context("no way out")?;
    let mut ppm = format!("P6\n{} {}\n255\n", img.width(), img.height()).into_bytes();
    ppm.extend_from_slice(img.as_raw());
    let feed = std::thread::spawn(move || to.write_all(&ppm));
    let read = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = from.read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    while c.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(60) {
            let _ = c.kill();
            let _ = c.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = feed.join();
    Ok(from_table(&read.join().unwrap_or_default(), img.width() as f32, img.height() as f32))
}

/// Tesseract's table: a row a word; words of one line have the same page, block, paragraph and line.
#[cfg(any(test, not(any(windows, target_os = "macos"))))]
pub(crate) fn from_table(s: &str, w: f32, h: f32) -> Vec<super::Line> {
    let mut out: Vec<super::Line> = vec![];
    let (mut last, mut n) = (String::new(), 0.0f32);
    for l in s.lines().skip(1) {
        let c: Vec<&str> = l.splitn(12, '\t').collect();
        let (true, Some(sure)) = (c.len() == 12, c.get(10).and_then(|x| x.parse::<f32>().ok())) else { continue };
        let text = c[11].trim();
        if sure < 30.0 || text.is_empty() {
            continue;
        }
        let v: Vec<f32> = c[6..10].iter().filter_map(|x| x.parse().ok()).collect();
        let [x, y, ww, hh] = v[..] else { continue };
        let (x, y, ww, hh, sure) = (x / w, y / h, ww / w, hh / h, sure / 100.0);
        let id = c[1..5].join(".");
        if id == last && let Some(p) = out.last_mut() {
            let (x1, y1) = ((p.x + p.w).max(x + ww), (p.y + p.h).max(y + hh));
            (p.x, p.y) = (p.x.min(x), p.y.min(y));
            (p.w, p.h) = (x1 - p.x, y1 - p.y);
            p.text.push(' ');
            p.text.push_str(text);
            p.words.push([x, x + ww]);
            p.sure = (p.sure * n + sure) / (n + 1.0);
            n += 1.0;
        } else {
            out.push(super::Line { text: text.into(), x, y, w: ww, h: hh, sure, tilt: 0.0, words: vec![[x, x + ww]] });
            (last, n) = (id, 1.0);
        }
    }
    for l in &mut out {
        // from places on the picture to parts of the line; a "word" with a space in it would be two
        l.words.iter_mut().flatten().for_each(|x| *x = (*x - l.x) / l.w.max(1e-6));
    }
    out
}

#[cfg(test)]
mod tests {
    use exif::{Field, In, Rational, Tag, Value};

    use super::*;

    /// A photo on its side, red on the left as it is stored, with what a camera writes beside it.
    fn photo_with_facts() -> Vec<u8> {
        let img = RgbImage::from_fn(1600, 1200, |x, _| if x < 800 { image::Rgb([200, 30, 30]) } else { image::Rgb([30, 30, 200]) });
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90).encode_image(&img).unwrap();
        let angle = |d, m, s| Value::Rational(vec![Rational { num: d, denom: 1 }, Rational { num: m, denom: 1 }, Rational { num: s, denom: 1 }]);
        let words = |s: &str| Value::Ascii(vec![s.as_bytes().to_vec()]);
        let fields = [
            (Tag::Orientation, Value::Short(vec![6])),
            (Tag::Make, words("Lumen")),
            (Tag::Model, words("Lumen X100")),
            (Tag::DateTimeOriginal, words("2024:05:06 07:08:09")),
            (Tag::GPSLatitudeRef, words("S")),
            (Tag::GPSLatitude, angle(33, 51, 0)),
            (Tag::GPSLongitudeRef, words("E")),
            (Tag::GPSLongitude, angle(151, 12, 36)),
        ]
        .map(|(tag, value)| Field { tag, ifd_num: In::PRIMARY, value });
        let mut w = exif::experimental::Writer::new();
        fields.iter().for_each(|f| w.push_field(f));
        let mut tiff = std::io::Cursor::new(vec![]);
        w.write(&mut tiff, false).unwrap();
        let tiff = tiff.into_inner();
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend(((tiff.len() + 8) as u16).to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(tiff);
        out.extend(&jpeg[2..]);
        out
    }

    #[test]
    fn a_photo_is_upright_small_and_says_where_it_was_taken() {
        let b = photo_with_facts();
        let src = Src::Bytes(&b);
        let img = open(&src, None, 500).unwrap();
        assert_eq!(img.dimensions(), (375, 500));
        // turned a quarter to the right: what was left is on top
        assert!(img.get_pixel(180, 50)[0] > 150 && img.get_pixel(180, 450)[2] > 150);
        let f = facts(&src).unwrap();
        assert_eq!((f.width, f.height), (1200, 1600));
        assert_eq!(f.camera, "Lumen X100");
        assert!(f.taken.unwrap() > 1_700_000_000);
        let (lat, lon) = f.place.unwrap();
        assert!((lat + 33.85).abs() < 0.001 && (lon - 151.21).abs() < 0.001);
    }

    #[test]
    fn transparency_is_white_and_damage_is_an_error() {
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbaImage::from_pixel(40, 40, image::Rgba([0, 0, 0, 0])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let png = png.into_inner();
        assert_eq!(open(&Src::Bytes(&png), None, 100).unwrap().get_pixel(5, 5).0, [255, 255, 255]);
        assert!(open(&Src::Bytes(&png[..40]), None, 100).is_err());
        assert!(open(&Src::Bytes(b""), None, 100).is_err());
    }

    #[test]
    fn languages_to_read_in() {
        let v = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(few(v("eng rus"), "de_DE.UTF-8"), ["eng", "rus"]);
        let all = v("afr amh chi_sim chi_tra deu eng rus");
        assert_eq!(few(all.clone(), "ru_RU.UTF-8"), ["eng", "rus"]);
        assert_eq!(few(all.clone(), "zh_TW.UTF-8"), ["chi_tra", "eng"]);
        assert_eq!(few(all.clone(), "zh_CN.UTF-8"), ["eng"]);
        assert_eq!(few(all, "C"), ["eng"]);
    }

    #[test]
    fn words_of_a_line_come_together() {
        let head = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n";
        let table = format!("{head}4\t1\t1\t1\t1\t0\t10\t10\t200\t20\t-1\t\n5\t1\t1\t1\t1\t1\t10\t10\t80\t20\t96.5\tHello\n5\t1\t1\t1\t1\t2\t100\t12\t90\t18\t90.1\tthere\n5\t1\t1\t1\t2\t1\t10\t40\t50\t20\t12\tsmudge\n5\t1\t1\t1\t2\t2\t70\t40\t50\t20\t80\tNext\n");
        let l = from_table(&table, 1000.0, 500.0);
        assert_eq!(l.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["Hello there", "Next"]);
        assert!((l[0].x - 0.01).abs() < 1e-5 && (l[0].w - 0.18).abs() < 1e-5 && l[0].sure > 0.9);
    }
}
