//! Pictures made ready to keep: not too large, on white, as WebP, and named after what is in them.

use std::io::Cursor;

use anyhow::{Result, anyhow};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits as Bounds, RgbImage};
use webp::{Encoder, WebPConfig};
use xxhash_rust::xxh3::xxh3_64;

/// How hard the packer tries, 0 to 6. The most: it takes about a tenth of a second longer, once, and saves 2 to 4 in
/// 100 for as long as the picture is kept.
const METHOD: i32 = 6;

#[cfg_attr(not(test), allow(dead_code))]
pub struct Small {
    pub webp: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Small {
    /// The same picture has the same name wherever it was found.
    pub fn name(&self) -> String {
        format!("{:016x}.webp", xxh3_64(&self.webp))
    }
}

/// None when it is not worth keeping: smaller than about `least` × `least`, a thin strip, or a single colour.
/// `quality` goes from 0 to 100.
pub fn shrink(bytes: &[u8], most: u32, least: u32, quality: f32) -> Result<Option<Small>> {
    let mut r = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    // a small file can unpack to more than the computer has
    let mut bounds = Bounds::default();
    bounds.max_image_width = Some(16_000);
    bounds.max_image_height = Some(16_000);
    bounds.max_alloc = Some(300 << 20);
    r.limits(bounds);
    let mut d = r.into_decoder()?;
    let turned = d.orientation()?;
    let (w, h) = d.dimensions();
    let (short, long) = (w.min(h), w.max(h));
    if short < least * 7 / 10 || (w as u64) * (h as u64) < (least as u64).pow(2) || long > short * 5 {
        return Ok(None);
    }
    let mut img = DynamicImage::from_decoder(d)?;
    if long > most {
        // the quick way down to twice the size, then the good one
        if long > most * 3 {
            img = img.thumbnail(most * 2, most * 2);
        }
        img = img.resize(most, most, image::imageops::FilterType::CatmullRom);
    }
    img.apply_orientation(turned);
    let rgb = on_white(img);
    if one_colour(&rgb) {
        return Ok(None);
    }
    let webp = pack(&rgb, quality)?;
    Ok(Some(Small { webp, width: rgb.width(), height: rgb.height() }))
}

fn pack(img: &RgbImage, quality: f32) -> Result<Vec<u8>> {
    let mut how = WebPConfig::new().map_err(|_| anyhow!("The picture could not be packed."))?;
    how.quality = quality.clamp(0.0, 100.0);
    how.method = METHOD;
    let made = Encoder::from_rgb(img, img.width(), img.height()).encode_advanced(&how).map_err(|_| anyhow!("The picture could not be packed."))?;
    Ok(made.to_vec())
}

fn on_white(img: DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.into_rgb8();
    }
    let img = img.into_rgba8();
    RgbImage::from_fn(img.width(), img.height(), |x, y| {
        let [r, g, b, a] = img.get_pixel(x, y).0;
        let mix = |c: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32)) / 255) as u8;
        image::Rgb([mix(r), mix(g), mix(b)])
    })
}

/// A placeholder, or a page that stayed empty.
fn one_colour(img: &RgbImage) -> bool {
    let first = img.get_pixel(0, 0).0;
    let (sx, sy) = ((img.width() / 97).max(1), (img.height() / 97).max(1));
    (0..img.height()).step_by(sy as usize).all(|y| (0..img.width()).step_by(sx as usize).all(|x| img.get_pixel(x, y).0.iter().zip(first).all(|(a, b)| a.abs_diff(b) < 8)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};

    fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut out = vec![];
        RgbaImage::from_fn(w, h, |x, y| Rgba(f(x, y))).write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn scaled_flattened_and_named_by_content() {
        let checks = |x: u32, y: u32| if (x / 50 + y / 50).is_multiple_of(2) { [200, 30, 30, 255] } else { [0, 0, 0, 0] };
        let s = shrink(&png(2000, 1000, checks), 1280, 200, 72.0).unwrap().unwrap();
        assert_eq!((s.width, s.height), (1280, 640));
        let back = image::load_from_memory(&s.webp).unwrap().into_rgb8();
        // clear parts are white
        assert!(back.get_pixel(48, 16).0.iter().all(|c| *c > 235), "{:?}", back.get_pixel(48, 16));
        assert_eq!(s.name(), shrink(&png(2000, 1000, checks), 1280, 200, 72.0).unwrap().unwrap().name());
        assert_ne!(s.name(), shrink(&png(2000, 1000, |x, y| checks(x + 50, y)), 1280, 200, 72.0).unwrap().unwrap().name());
    }

    #[test]
    fn leaves_out_what_says_nothing() {
        let stripes = |x: u32, _: u32| if x.is_multiple_of(9) { [0, 0, 0, 255] } else { [255, 255, 255, 255] };
        assert!(shrink(&png(100, 100, stripes), 1280, 200, 72.0).unwrap().is_none());
        assert!(shrink(&png(1500, 200, stripes), 1280, 200, 72.0).unwrap().is_none());
        assert!(shrink(&png(600, 400, |_, _| [240, 240, 240, 255]), 1280, 200, 72.0).unwrap().is_none());
        assert!(shrink(&png(230, 180, stripes), 1280, 200, 72.0).unwrap().is_some());
        assert!(shrink(b"not a picture", 1280, 200, 72.0).is_err());
    }
}
