//! Crowler's own reader of words in pictures, for scans and photos of pages: two small models, one that finds the lines
//! of text and one that reads a line. They are PP-OCRv6 (Apache-2.0), run on the processor. They stay in memory only
//! in the helper, which ends itself soon after its last picture.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail};
use image::RgbImage;
use parking_lot::Mutex;
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use super::Line;
use crate::Res;

/// The files a folder has to have.
pub(crate) const FILES: [&str; 3] = ["find.onnx", "read.onnx", "read.yml"];

/// The longer side of the picture in which lines are looked for. They are read from the picture as it is.
const SIDE: u32 = 1600;
/// As high as the second model wants a line.
const HIGH: usize = 48;
const LONGEST: f32 = 3200.0;

struct Reader {
    folder: PathBuf,
    find: Model,
    read: Model,
    /// What the numbers of the second model mean. The first is nothing.
    letters: Vec<String>,
    how: RunOptions,
}

static OPEN: Mutex<Option<Arc<Reader>>> = Mutex::new(None);

/// A line of text on the picture: its middle, the way it runs, and its size.
#[derive(Clone, Copy, Debug)]
struct Strip {
    mid: (f32, f32),
    along: (f32, f32),
    w: f32,
    h: f32,
}

struct Said {
    text: String,
    /// Where each letter stands, as a part of the width.
    at: Vec<f32>,
    sure: f32,
}

/// The lines in a picture. `folder` holds [`FILES`].
pub(crate) fn words(folder: &Path, img: &RgbImage, threads: usize) -> Res<Vec<Line>> {
    let r = {
        let mut open = OPEN.lock();
        match &*open {
            Some(r) if r.folder == folder => r.clone(),
            _ => open.insert(Arc::new(Reader::open(folder, threads)?)).clone(),
        }
    };
    let mut strips = r.strips(img)?;
    let mut said = r.read(img, &strips)?;
    // upside down, or on its side the other way: the longest lines tell
    let mut long: Vec<usize> = (0..strips.len()).filter(|i| strips[*i].w > 3.0 * strips[*i].h).collect();
    long.sort_by(|a, b| strips[*b].w.total_cmp(&strips[*a].w));
    long.truncate(6);
    let sure = |s: &[Option<Said>]| s.iter().map(|s| s.as_ref().map_or(0.0, |s| s.sure * s.text.chars().count() as f32)).sum::<f32>() / s.iter().map(|s| s.as_ref().map_or(1.0, |s| s.text.chars().count() as f32)).sum::<f32>().max(1.0);
    if long.len() > 1 {
        let now: Vec<Option<Said>> = long.iter().map(|i| said[*i].as_ref().map(|s| Said { text: s.text.clone(), at: vec![], sure: s.sure })).collect();
        if sure(&now) < 0.8 {
            let turned = |s: &Strip| Strip { along: (-s.along.0, -s.along.1), ..*s };
            let other = r.read(img, &long.iter().map(|i| turned(&strips[*i])).collect::<Vec<_>>())?;
            if sure(&other) > sure(&now) + 0.08 {
                strips.iter_mut().for_each(|s| *s = turned(s));
                said = r.read(img, &strips)?;
            }
        }
    }
    let (w, h) = (img.width() as f32, img.height() as f32);
    Ok(strips.iter().zip(said).filter_map(|(s, t)| Some(line(s, mended(t?), (w, h)))).filter(|l| l.sure > 0.5 && !l.text.trim().is_empty()).collect())
}

/// The model knows more Chinese than anything else: it writes some signs the Chinese way in other lines too, and leaves
/// out spaces after them.
fn mended(t: Said) -> Said {
    let chinese = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}');
    if t.text.chars().any(chinese) {
        return t;
    }
    let plain = |c: char| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        '\u{3000}' => ' ',
        '。' => '.',
        '、' => ',',
        '【' | '〔' => '[',
        '】' | '〕' => ']',
        _ => c,
    };
    let c: Vec<char> = t.text.chars().map(plain).collect();
    let (mut text, mut at) = (String::new(), vec![]);
    for (i, (l, x)) in c.iter().zip(t.at).enumerate() {
        text.push(*l);
        at.push(x);
        let (Some(before), Some(next)) = (i.checked_sub(1).map(|i| c[i]), c.get(i + 1)) else { continue };
        let ends = match l {
            ',' | ';' => (before.is_alphanumeric() || before == ')') && next.is_alphabetic(),
            // not in "example.org", "Ph.D." or "main.Rs"
            '.' | '!' | '?' => before.is_lowercase() && next.is_uppercase() && c.get(i + 2).is_some_and(|c| c.is_lowercase()) && c[i + 1..].iter().take_while(|c| c.is_alphabetic()).count() > 2,
            // nor in an address
            ':' => next.is_alphabetic() && before.is_alphabetic() && c[..i].iter().rev().take_while(|c| !c.is_whitespace()).all(|c| c.is_alphabetic()),
            _ => false,
        };
        if ends {
            text.push(' ');
            at.push(x);
        }
    }
    Said { text, at, ..t }
}

fn line(s: &Strip, t: Said, (w, h): (f32, f32)) -> Line {
    // on its side the box is as wide as the line is high
    let level = s.along.0.abs() > s.along.1.abs();
    let (bw, bh) = if level { (s.w, s.h) } else { (s.h, s.w) };
    // words, from the middle of their first letter to that of the last, and half a letter more
    let n = t.at.len().max(1) as f32;
    let half = (t.at.last().copied().unwrap_or(1.0) - t.at.first().copied().unwrap_or(0.0)) / n / 2.0;
    let mut words: Vec<[f32; 2]> = vec![];
    let mut inside = false;
    for (c, x) in t.text.chars().zip(&t.at) {
        if c.is_whitespace() {
            inside = false;
        } else if let (true, Some(l)) = (inside, words.last_mut()) {
            l[1] = (x + half).min(1.0);
        } else {
            words.push([(x - half).max(0.0), (x + half).min(1.0)]);
            inside = true;
        }
    }
    Line { text: t.text, x: (s.mid.0 - bw / 2.0) / w, y: (s.mid.1 - bh / 2.0) / h, w: bw / w, h: bh / h, sure: t.sure, tilt: s.along.1.atan2(s.along.0), words }
}

impl Reader {
    fn open(folder: &Path, threads: usize) -> Res<Reader> {
        let [find, read, letters] = FILES.map(|f| folder.join(f));
        let letters = letters_of(&std::fs::read_to_string(letters).context("the letters are missing")?);
        if letters.len() < 90 {
            bail!("the letters are missing");
        }
        // rten's errors name the file, which says nothing of the person
        let open = |p: &Path| Model::load_file(p).map_err(|e| anyhow::anyhow!("a model for reading pictures cannot be opened: {e}"));
        let how = RunOptions::default().with_thread_pool(Some(Arc::new(ThreadPool::with_num_threads(threads.max(1)))));
        Ok(Reader { folder: folder.into(), find: open(&find)?, read: open(&read)?, letters, how })
    }

    /// Where lines of text are.
    fn strips(&self, img: &RgbImage) -> Res<Vec<Strip>> {
        let (w, h) = img.dimensions();
        let scale = (SIDE as f32 / w.max(h) as f32).min(1.0);
        let to = |v: u32| ((v as f32 * scale / 32.0).round() as u32).max(1) * 32;
        let (nw, nh) = (to(w), to(h));
        let small = image::imageops::thumbnail(img, nw, nh);
        let (nw, nh) = (nw as usize, nh as usize);
        let mut t = NdTensor::<f32, 4>::zeros([1, 3, nh, nw]);
        let d = t.data_mut().context("no room for the picture")?;
        for (i, p) in small.pixels().enumerate() {
            // blue first, and brightness as in the pictures it was trained with
            for (c, (mean, wide)) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)].into_iter().enumerate() {
                d[c * nh * nw + i] = (p[2 - c] as f32 / 255.0 - mean) / wide;
            }
        }
        let out: NdTensor<f32, 4> = self.find.run_one(t.view().into(), Some(self.how.clone()))?.try_into()?;
        let [_, _, oh, ow] = out.shape();
        let map = out.to_vec();
        let (sx, sy) = (w as f32 / ow as f32, h as f32 / oh as f32);
        Ok(patches(&map, ow, oh).into_iter().map(|s| Strip { mid: (s.mid.0 * sx, s.mid.1 * sy), w: s.w * sx, h: s.h * sy, ..s }).collect())
    }

    /// What each line says, in the order they are given.
    fn read(&self, img: &RgbImage, strips: &[Strip]) -> Res<Vec<Option<Said>>> {
        let wide = |s: &Strip| (HIGH as f32 * s.w / s.h.max(1.0)).clamp(16.0, LONGEST);
        // lines of like length are read together
        let mut order: Vec<usize> = (0..strips.len()).collect();
        order.sort_by(|a, b| wide(&strips[*a]).total_cmp(&wide(&strips[*b])));
        let mut out: Vec<Option<Said>> = strips.iter().map(|_| None).collect();
        let mut at = 0;
        while at < order.len() {
            let first = wide(&strips[order[at]]);
            let n = order[at..].iter().enumerate().take_while(|(k, i)| *k == 0 || *k < 16 && wide(&strips[**i]) * (*k + 1) as f32 <= 2.0 * LONGEST && wide(&strips[**i]) < 1.4 * first + 32.0).count();
            let these = &order[at..at + n];
            at += n;
            let most = (these.iter().map(|i| wide(&strips[*i])).fold(0.0, f32::max) / 8.0).ceil() as usize * 8;
            let mut t = NdTensor::<f32, 4>::zeros([n, 3, HIGH, most]);
            let d = t.data_mut().context("no room for the lines")?;
            for (to, i) in d.chunks_exact_mut(3 * HIGH * most).zip(these) {
                cut(img, &strips[*i], (wide(&strips[*i]) as usize).min(most), to, most);
            }
            let o: NdTensor<f32, 3> = self.read.run_one(t.view().into(), Some(self.how.clone()))?.try_into()?;
            for (k, i) in these.iter().enumerate() {
                out[*i] = self.said(o.slice(k), most as f32 / wide(&strips[*i]));
            }
        }
        Ok(out)
    }

    /// The likeliest letter at each step. One that lasts for several steps is one letter.
    fn said(&self, steps: NdTensorView<f32, 2>, more: f32) -> Option<Said> {
        let (mut text, mut at, mut sum, mut n, mut last) = (String::new(), vec![], 0.0, 0, 0);
        for s in 0..steps.size(0) {
            let row = steps.slice(s);
            let (best, p) = row.iter().enumerate().fold((0, f32::MIN), |a, (i, v)| if *v > a.1 { (i, *v) } else { a });
            if best != 0 && best != last && let Some(l) = self.letters.get(best) {
                text.push_str(l);
                at.extend(l.chars().map(|_| ((s as f32 + 0.5) / steps.size(0) as f32 * more).min(1.0)));
                (sum, n) = (sum + p, n + 1);
            }
            last = best;
        }
        (n > 0).then(|| Said { text, at, sure: sum / n as f32 })
    }
}

/// The letters a model knows, from the list that comes with it. The last is a space.
fn letters_of(yml: &str) -> Vec<String> {
    let mut v = vec![String::new()];
    for l in yml.lines().skip_while(|l| l.trim() != "character_dict:").skip(1) {
        let Some(s) = l.trim_start().strip_prefix("- ") else { break };
        v.push(match s.chars().next() {
            Some('\'') if s.len() > 2 => s[1..s.len() - 1].replace("''", "'"),
            Some('"') if s.len() > 2 => serde_json::from_str(s).unwrap_or_default(),
            _ => s.to_string(),
        });
    }
    v.push(" ".into());
    v
}

/// Cuts a line out of the picture, makes it level, and as high as the model wants it.
fn cut(img: &RgbImage, s: &Strip, wide: usize, to: &mut [f32], row: usize) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let from = img.as_raw();
    let (u, v) = (s.along, (-s.along.1, s.along.0));
    let (sx, sy) = (s.w / wide as f32, s.h / HIGH as f32);
    // where many points become one, they are mixed
    let (nx, ny) = ((sx.ceil() as i32).clamp(1, 4), (sy.ceil() as i32).clamp(1, 4));
    let at = |x: i32, y: i32| ((y.clamp(0, h - 1) as usize) * w as usize + x.clamp(0, w - 1) as usize) * 3;
    for y in 0..HIGH {
        for x in 0..wide {
            let mut sum = [0f32; 3];
            for (i, j) in (0..ny).flat_map(|j| (0..nx).map(move |i| (i, j))) {
                let a = (x as f32 + (i as f32 + 0.5) / nx as f32) * sx - s.w / 2.0;
                let b = (y as f32 + (j as f32 + 0.5) / ny as f32) * sy - s.h / 2.0;
                let (px, py) = (s.mid.0 + a * u.0 + b * v.0 - 0.5, s.mid.1 + a * u.1 + b * v.1 - 0.5);
                let (x0, y0) = (px.floor(), py.floor());
                let (fx, fy, x0, y0) = (px - x0, py - y0, x0 as i32, y0 as i32);
                let near = [(at(x0, y0), (1.0 - fx) * (1.0 - fy)), (at(x0 + 1, y0), fx * (1.0 - fy)), (at(x0, y0 + 1), (1.0 - fx) * fy), (at(x0 + 1, y0 + 1), fx * fy)];
                for (c, sum) in sum.iter_mut().enumerate() {
                    *sum += near.iter().map(|(i, part)| from[i + c] as f32 * part).sum::<f32>();
                }
            }
            for c in 0..3 {
                to[(c * HIGH + y) * row + x] = sum[2 - c] / (nx * ny) as f32 / 127.5 - 1.0;
            }
        }
    }
}

/// From the map of where text is likely: each patch of it becomes a box, slanted as it is. The map shows only the
/// core of each line, so the boxes are made larger again.
fn patches(map: &[f32], w: usize, h: usize) -> Vec<Strip> {
    const LIKELY: f32 = 0.2;
    const SURE: f32 = 0.45;
    const LARGER: f32 = 1.4;
    let mut seen: Vec<bool> = map.iter().map(|p| *p <= LIKELY).collect();
    let (mut out, mut next) = (vec![], vec![]);
    for i in 0..map.len() {
        if seen[i] {
            continue;
        }
        seen[i] = true;
        next.push(i);
        let (mut n, mut sum) = (0, 0f32);
        let mut rows: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        while let Some(k) = next.pop() {
            let (x, y) = (k % w, k / w);
            (n, sum) = (n + 1, sum + map[k]);
            let r = rows.entry(y).or_insert((x, x));
            *r = (r.0.min(x), r.1.max(x));
            for (nx, ny) in (y.saturating_sub(1)..(y + 2).min(h)).flat_map(|ny| (x.saturating_sub(1)..(x + 2).min(w)).map(move |nx| (nx, ny))) {
                if !std::mem::replace(&mut seen[ny * w + nx], true) {
                    next.push(ny * w + nx);
                }
            }
        }
        if n < 12 || sum / (n as f32) < SURE {
            continue;
        }
        let points = rows.iter().flat_map(|(y, (a, b))| [(*a, *y), (*b + 1, *y), (*a, *y + 1), (*b + 1, *y + 1)]).map(|(x, y)| (x as f32, y as f32)).collect();
        if let Some(mut s) = around(points) {
            let more = s.w * s.h * LARGER / (s.w + s.h);
            (s.w, s.h) = (s.w + more, s.h + more);
            if s.w.min(s.h) > 4.0 {
                out.push(s);
            }
        }
    }
    out
}

/// The smallest box around some points, however it is slanted.
fn around(mut points: Vec<(f32, f32)>) -> Option<Strip> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup();
    // the outermost points, all the way round
    let turns = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0) <= 0.0;
    let mut rim: Vec<(f32, f32)> = vec![];
    for back in [false, true] {
        let from = rim.len();
        for i in 0..points.len() {
            let p = points[if back { points.len() - 1 - i } else { i }];
            while rim.len() >= from + 2 && turns(rim[rim.len() - 2], rim[rim.len() - 1], p) {
                rim.pop();
            }
            rim.push(p);
        }
        rim.pop();
    }
    let mut best: Option<Strip> = None;
    for (a, b) in rim.iter().zip(rim.iter().cycle().skip(1)) {
        let long = (b.0 - a.0).hypot(b.1 - a.1);
        if long < 1e-3 {
            continue;
        }
        let u = ((b.0 - a.0) / long, (b.1 - a.1) / long);
        let ends = |v: (f32, f32)| rim.iter().map(|p| p.0 * v.0 + p.1 * v.1).fold((f32::MAX, f32::MIN), |e, x| (e.0.min(x), e.1.max(x)));
        let ((s0, s1), (t0, t1)) = (ends(u), ends((-u.1, u.0)));
        let (w, h) = (s1 - s0, t1 - t0);
        if best.is_none_or(|b| w * h < b.w * b.h) {
            let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
            best = Some(Strip { mid: (s * u.0 - t * u.1, s * u.1 + t * u.0), along: u, w, h });
        }
    }
    let mut s = best?;
    // a line runs along its longer side, a letter or two run level; from left to right, or upwards
    let across = if s.w.max(s.h) > 1.3 * s.w.min(s.h) { s.h > s.w } else { s.along.0.abs() < s.along.1.abs() };
    if across {
        s = Strip { along: (-s.along.1, s.along.0), w: s.h, h: s.w, ..s };
    }
    if s.along.0 < -0.05 || s.along.0 < 0.05 && s.along.1 > 0.0 {
        s.along = (-s.along.0, -s.along.1);
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_around_patches() {
        // a level line and one that rises
        let (w, h) = (200, 100);
        let mut map = vec![0f32; w * h];
        for x in 20..120 {
            for y in 10..16 {
                map[y * w + x] = 0.9;
            }
            for y in 0..6 {
                map[(80 - x / 4 + y) * w + x] = 0.9;
            }
        }
        let mut s = patches(&map, w, h);
        s.sort_by(|a, b| a.mid.1.total_cmp(&b.mid.1));
        assert_eq!(s.len(), 2);
        let near = |a: f32, b: f32, by: f32| assert!((a - b).abs() < by, "{a} {b}");
        near(s[0].mid.0, 70.0, 1.0);
        near(s[0].mid.1, 13.0, 1.0);
        near(s[0].along.1, 0.0, 0.01);
        assert!(s[0].w > 105.0 && s[0].h > 10.0 && s[0].h < 20.0);
        near(s[1].along.1 / s[1].along.0, -0.25, 0.03);
    }

    #[test]
    fn signs_and_spaces_that_go_wrong_are_put_right() {
        let of = |s: &str| {
            let t = mended(Said { text: s.into(), at: s.chars().enumerate().map(|(i, _)| i as f32).collect(), sure: 0.9 });
            assert_eq!(t.at.len(), t.text.chars().count());
            t.text
        };
        assert_eq!(of("Oats,rye;and barley.The rest：none（so far）"), "Oats, rye; and barley. The rest: none(so far)");
        assert_eq!(of("Total：１２,５００ at 12:30。"), "Total：１２,５００ at 12:30。".chars().map(|c| match c { '：' => ':', '。' => '.', '１' => '1', '２' => '2', '５' => '5', '０' => '0', c => c }).collect::<String>());
        // these are right as they are
        for s in ["1,000.50", "see example.org/a:b", "a Ph.D. in", "https://example.org", "std::fs", "U.S. mail", "main.Rs", "谷物,燕麦。黑麦：无"] {
            assert_eq!(of(s), s);
        }
    }

    #[test]
    fn the_list_of_letters() {
        let v = letters_of("PostProcess:\n  character_dict:\n  - '!'\n  - ''''\n  - $\n  - \"\\u3000\"\n  - a\nOther: 1\n");
        assert_eq!(v, ["", "!", "'", "$", "\u{3000}", "a", " "]);
    }
}
