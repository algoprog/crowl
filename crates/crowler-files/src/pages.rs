//! Documents that are pages, whatever their form: a PDF, a DjVu, a TIFF of several. One of their pages as a picture, and
//! what they say and show in the order of the pages.

use crowler_core::{Media, Part};
use image::RgbImage;

use crate::Res;
use crate::layout::{Laid, written};
use crate::read::{Ctx, Read, Src, shortened};
use crate::tools::Tools;

enum Paper {
    Pdf,
    Djvu,
    Tiff,
}

/// By how it begins. PDFs are read by one that also knows those with something before their mark.
fn paper(src: &Src) -> Res<Paper> {
    let head = src.head(8)?;
    Ok(match &head[..] {
        b"AT&TFORM" => Paper::Djvu,
        [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => Paper::Tiff,
        _ => Paper::Pdf,
    })
}

/// Whether a file of this name has pages that can be looked at one by one.
pub fn has_pages(name: &str) -> bool {
    let ending = name.rsplit_once('.').map_or("", |n| n.1).to_lowercase();
    ["pdf", "djvu", "djv", "tif", "tiff"].contains(&&*ending)
}

/// One page as a picture, in the helper when there is one.
pub(crate) fn page(src: &Src, n: u32, most: u32, pace: &str, tools: &Tools) -> Res<RgbImage> {
    if tools.helper.is_some() { tools.pool.page(src, n, most, pace, tools) } else { draw(src, n, most, tools) }
}

pub(crate) fn draw(src: &Src, n: u32, most: u32, tools: &Tools) -> Res<RgbImage> {
    match paper(src)? {
        Paper::Pdf => crate::pdf::draw(src, n, most, tools),
        Paper::Djvu => crate::djvu::draw(src, n, most),
        Paper::Tiff => {
            let page = crate::picture::leaves(src).get((n as usize).wrapping_sub(1)).copied();
            crate::picture::open_page(src, anyhow::Context::context(page, "no such page")?, most)
        }
    }
}

/// Where the words stand on a page, in the helper when there is one. `false`: the page has little text of its own, so
/// its picture has to be read.
pub(crate) fn marks(src: &Src, n: u32, words: &[String], tools: &Tools) -> Res<(Vec<[f32; 4]>, bool)> {
    if tools.helper.is_some() { tools.pool.marks(src, n, words, tools) } else { find(src, n, words, tools) }
}

pub(crate) fn find(src: &Src, n: u32, words: &[String], tools: &Tools) -> Res<(Vec<[f32; 4]>, bool)> {
    match paper(src)? {
        Paper::Pdf => crate::pdf::find(src, n, words, tools),
        _ => Ok((vec![], false)),
    }
}

/// Hands in the text of the pages, and with it the pictures of those that are to be looked at, in the order of both.
pub(crate) fn hand_in(src: &Src, laid: Vec<Laid>, looks: Vec<u32>, cx: &Ctx, r: &mut Read) {
    let path = src.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let picture = |n: u32, words: &str| Part::Picture { media: Media::PdfPage(path.clone(), n), place: format!("page {n}"), words: shortened(words, 400), page: true };
    let mut looks = looks.into_iter().peekable();
    for p in written(laid, cx.tools.limits.text) {
        let (n, words) = match &p {
            Part::Text { place, text, .. } => (place.strip_prefix("page ").and_then(|n| n.parse().ok()).unwrap_or(0), text.clone()),
            _ => (0, String::new()),
        };
        while let Some(before) = looks.next_if(|l| *l < n) {
            r.parts.push(picture(before, ""));
        }
        r.parts.push(p);
        if looks.next_if(|l| *l == n).is_some() {
            r.parts.push(picture(n, &words));
        }
    }
    r.parts.extend(looks.map(|n| picture(n, "")));
}
