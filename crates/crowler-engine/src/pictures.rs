//! Pictures for the window and for the models: small ones are made once and kept, in a cache that stays small.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use crowler_core::model::hash64;
use crowler_core::{Item, Media};
use crowler_files::Tools;
use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;

/// The cache is brought back to this size, in bytes.
const MOST: u64 = 150 << 20;

pub fn jpeg(p: &RgbImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = vec![];
    JpegEncoder::new_with_quality(&mut out, quality).encode_image(p)?;
    Ok(out)
}

pub struct Thumbs {
    dir: PathBuf,
}

impl Thumbs {
    pub fn new(dir: PathBuf) -> Thumbs {
        Thumbs { dir }
    }

    /// A picture no larger than `most` on its long side, as a file for the window. Made when it is first asked for.
    pub fn get(&self, item: &Item, media: &Media, kept: &Path, most: u32, tools: &Tools) -> Result<Vec<u8>> {
        // a picture that changed has another date or size
        let name = format!("{:016x}", hash64(&[&media.code(), &item.modified.unwrap_or(0).to_string(), &item.size.to_string(), &most.to_string()]));
        let file = self.dir.join(&name[..2]).join(&name[2..]);
        if let Ok(b) = std::fs::read(&file) {
            return Ok(b);
        }
        let p = crowler_files::look(media, kept, most, tools)?;
        // WebP is half the size but slower to make: for what is kept, not for a large one somebody waits for
        let b = if most > 1000 { jpeg(&p, 85)? } else { crowler_files::webp(&p, 72.0) };
        if most <= 1000 {
            std::fs::create_dir_all(file.parent().context("no folder")?)?;
            let new = file.with_extension("new");
            std::fs::write(&new, &b)?;
            std::fs::rename(&new, &file)?;
        }
        Ok(b)
    }

    /// Drops the oldest when there are too many.
    pub fn tidy(&self) -> Result<()> {
        let mut all = vec![];
        for d in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                let m = f.metadata()?;
                all.push((m.modified()?, m.len(), f.path()));
            }
        }
        let mut size: u64 = all.iter().map(|a| a.1).sum();
        all.sort();
        for (_, n, p) in all {
            if size <= MOST {
                break;
            }
            std::fs::remove_file(p)?;
            size -= n;
        }
        Ok(())
    }
}
