//! DjVu, the form of many scanned books: the text that came with a page, and else its picture, to be read.

use anyhow::{Context, bail};
use djvu_rs::DjVuDocument;
use djvu_rs::djvu_render::{RenderOptions, render_pixmap};
use djvu_rs::resource_limits::{ParseOptions, ResourceLimits};
use djvu_rs::text::{TextZone, TextZoneKind};
use image::RgbImage;

use crate::Res;
use crate::cards::when;
use crate::layout::{Laid, from_picture};
use crate::pdf::FEW;
use crate::picture::Line;
use crate::read::{Ctx, Read, Src};

/// Pages larger than this many pixels are no pages.
const HUGE: u64 = 400_000_000;

fn open(src: &Src) -> Res<DjVuDocument> {
    // (its errors say where in the file something is wrong, which helps nobody who reads them)
    let how = ParseOptions { limits: Some(ResourceLimits { max_page_pixels: Some(HUGE), max_render_pixels: Some(HUGE), ..Default::default() }) };
    DjVuDocument::parse_with_options(&src.all(1 << 30)?, &how).ok().context("not a DjVu, or one whose pages are files of their own")
}

pub(crate) fn read(src: &Src, cx: &Ctx, r: &mut Read) -> Res {
    let doc = open(src)?;
    let pages = doc.page_count() as u32;
    r.note("pages", pages);
    if pages == 0 {
        bail!("no pages in it");
    }
    if let Ok(Some(m)) = doc.metadata() {
        r.title = m.title.unwrap_or_default();
        r.author = m.author.unwrap_or_default();
        r.note("subject", m.subject.unwrap_or_default());
        r.note("keywords", m.keywords.unwrap_or_default());
        r.created = m.extra.iter().find(|x| x.0.eq_ignore_ascii_case("CreationDate")).and_then(|x| when(&x.1));
    }
    let (mut laid, mut looks): (Vec<Laid>, Vec<u32>) = (vec![], vec![]);
    let (mut bad, mut letters_left) = (0, cx.tools.limits.text);
    for n in 1..=pages.min(cx.tools.limits.pages) {
        if letters_left == 0 || cx.late() {
            break;
        }
        let Ok(page) = doc.page(n as usize - 1) else {
            bad += 1;
            continue;
        };
        let (w, h) = (page.width().max(1) as u32, page.height().max(1) as u32);
        let text = page.text_layer().ok().flatten().map(|t| lines_of(&t.zones, &t.text, (w as f32, h as f32))).unwrap_or_default();
        let sheet = from_picture(n, &text, (w, h));
        let letters = sheet.letters();
        letters_left = letters_left.saturating_sub(letters);
        if letters < FEW {
            r.scans.push((n, vec![]));
        } else {
            laid.push(sheet);
        }
        if cx.ix.pages_as_pictures == "all" || letters < FEW {
            looks.push(n);
        }
    }
    looks.truncate(cx.pictures());
    crate::pages::hand_in(src, laid, looks, cx, r);
    if bad == pages {
        bail!("no page could be opened");
    }
    if bad > 0 {
        r.warning = Some(format!("{bad} of its {pages} pages could not be read. It may be damaged."));
    }
    Ok(())
}

/// The lines of a page with where they stand, as they would come from its picture.
fn lines_of(zones: &[TextZone], text: &str, (w, h): (f32, f32)) -> Vec<Line> {
    fn go(z: &TextZone, size: (f32, f32), out: &mut Vec<Line>) {
        // a program may note only words, or no more than paragraphs
        if z.kind as u8 >= TextZoneKind::Line as u8 {
            let of = |r: &djvu_rs::text::Rect| (r.x as f32 / size.0, r.y as f32 / size.1, r.width as f32 / size.0, r.height as f32 / size.1);
            let (x, y, w, h) = of(&z.rect);
            let words: Vec<&TextZone> = z.children.iter().filter(|c| c.kind == TextZoneKind::Word && !c.text.trim().is_empty()).collect();
            let said = if words.is_empty() { z.text.split_whitespace().collect::<Vec<_>>().join(" ") } else { words.iter().map(|c| c.text.trim()).collect::<Vec<_>>().join(" ") };
            let within = |x0: f32| ((x0 - x) / w.max(1e-6)).clamp(0.0, 1.0);
            let words = words.iter().map(|c| { let c = of(&c.rect); [within(c.0), within(c.0 + c.2)] }).collect();
            if !said.is_empty() {
                out.push(Line { text: said, x, y, w, h, sure: 1.0, tilt: 0.0, words });
            }
        } else {
            z.children.iter().for_each(|c| go(c, size, out));
        }
    }
    let mut out = vec![];
    zones.iter().for_each(|z| go(z, (w, h), &mut out));
    if out.is_empty() {
        // where the lines stand is not known: one below the other
        let all: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let (longest, step) = (all.iter().map(|l| l.chars().count()).max().unwrap_or(1) as f32, 0.9 / all.len().max(40) as f32);
        out.extend(all.iter().enumerate().map(|(i, l)| Line { text: l.to_string(), x: 0.1, y: 0.05 + i as f32 * step, w: 0.8 * l.chars().count() as f32 / longest, h: step * 0.7, sure: 1.0, ..Default::default() }));
    }
    out
}

pub(crate) fn draw(src: &Src, n: u32, most: u32) -> Res<RgbImage> {
    let doc = open(src)?;
    let page = doc.page((n as usize).checked_sub(1).context("no such page")?).ok().context("no such page")?;
    // no finer than it was scanned
    let most = most.clamp(16, 8192).min(page.width().max(page.height()).max(16) as u32);
    let how = RenderOptions { permissive: true, ..RenderOptions::fit_to_box(page, most, most) };
    let p = render_pixmap(page, &how).ok().context("the page cannot be drawn")?;
    let px = p.data.chunks_exact(4).flat_map(|c| [c[0], c[1], c[2]]).collect();
    crate::picture::from_raw(p.width, p.height, px)
}
