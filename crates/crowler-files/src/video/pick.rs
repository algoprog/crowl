//! Which frames of a film are its key moments: one of each scene, none that looks like another, and every slide.

use image::RgbImage;
use image::imageops::{FilterType, resize};

/// Fields a frame is compared by, and dots of each, both ways: enough for letters to differ.
const WIDE: usize = 32;
const HIGH: usize = 18;
const DOTS: usize = 8;
const DOTS_WIDE: usize = WIDE * DOTS;
const DOTS_HIGH: usize = HIGH * DOTS;
/// Dots each way of the small fields in which edges are looked for.
const EDGE: usize = 4;

/// From here on two frames show something else.
const OTHER: f32 = 0.2;

/// What a frame looks like, coarse enough that a hand that moves does not count.
pub(crate) struct Look {
    light: Vec<f32>,
    /// How much of it has each of 64 colours.
    colours: [f32; 64],
    /// A slide or a screen: most of it is one even colour, down to the last dot.
    pub screen: bool,
    /// Of a slide: how much lighter each dot is than those around it, which only letters and lines are, and the sum.
    ink: Vec<i8>,
    inked: f32,
    /// Black, white, or a blur.
    dull: bool,
    /// How much there is to see.
    rich: f32,
}

pub(crate) fn look(img: &RgbImage) -> Look {
    let small = resize(img, DOTS_WIDE as u32, DOTS_HIGH as u32, FilterType::Triangle);
    let dots: Vec<[f32; 3]> = small.pixels().map(|p| [p[0] as f32, p[1] as f32, p[2] as f32]).collect();
    let grey: Vec<f32> = dots.iter().map(|p| 0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]).collect();

    let mut light = vec![0.0; WIDE * HIGH];
    let mut colours = [0.0; 64];
    let mut shades = [0u32; 64];
    let one = 1.0 / dots.len() as f32;
    for (i, p) in dots.iter().enumerate() {
        let (x, y) = (i % DOTS_WIDE, i / DOTS_WIDE);
        light[y / DOTS * WIDE + x / DOTS] += grey[i] / (DOTS * DOTS) as f32;
        // shared between the colours next to it, or a little more light would make another of it
        let at = p.map(|v| (v / 255.0 * 3.0).clamp(0.0, 2.999));
        for k in 0..8 {
            let part = |c: usize| if k >> c & 1 == 1 { at[c].fract() } else { 1.0 - at[c].fract() };
            let of = |c: usize| at[c] as usize + (k >> c & 1);
            colours[of(0) * 16 + of(1) * 4 + of(2)] += part(0) * part(1) * part(2) * one;
        }
        shades[grey[i] as usize / 4] += 1;
    }

    let (mut edges, mut rich) = (0.0, 0.0);
    let mut ink = vec![0i8; dots.len()];
    let fields = (dots.len() / EDGE / EDGE) as f32;
    for fy in 0..DOTS_HIGH / EDGE {
        for fx in 0..DOTS_WIDE / EDGE {
            let (mut lo, mut hi, mut sum) = (255f32, 0f32, 0f32);
            let row = |y: usize| (fy * EDGE + y) * DOTS_WIDE + fx * EDGE;
            for v in (0..EDGE).flat_map(|y| &grey[row(y)..][..EDGE]) {
                (lo, hi, sum) = (lo.min(*v), hi.max(*v), sum + v);
            }
            // less is the noise of a film
            if hi - lo > 16.0 {
                for i in (0..EDGE).flat_map(|y| row(y)..row(y) + EDGE) {
                    ink[i] = ((grey[i] - sum / (EDGE * EDGE) as f32) / 2.0) as i8;
                }
            }
            edges += (hi - lo > 34.0) as u8 as f32 / fields;
            rich += (hi - lo).min(90.0) / fields;
        }
    }
    let mean = light.iter().sum::<f32>() / light.len() as f32;
    let spread = (light.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / light.len() as f32).sqrt();
    // two shades side by side: an even colour may lie between them
    let most = shades.windows(2).map(|w| w[0] + w[1]).max().unwrap_or(0) as f32 * one;
    let screen = most > 0.45 && edges > 0.02;
    if !screen {
        ink = vec![];
    }
    let inked = ink.iter().map(|i| i.unsigned_abs() as u32).sum::<u32>() as f32;
    Look { light, colours, screen, ink, inked, dull: spread < 8.0 && edges < 0.02 || rich < 2.0, rich }
}

/// How different two frames are, from 0 to about 1.
pub(crate) fn apart(a: &Look, b: &Look) -> f32 {
    let n = a.light.len() as f32;
    // the light of a whole scene goes up and down
    let shift = (a.light.iter().sum::<f32>() - b.light.iter().sum::<f32>()) / n;
    let shift = shift.clamp(-20.0, 20.0);
    let by: Vec<f32> = a.light.iter().zip(&b.light).map(|(x, y)| (x - y - shift).abs()).collect();
    let changed = by.iter().filter(|d| **d > 14.0).count() as f32 / n;
    let much = by.iter().map(|d| d.min(80.0)).sum::<f32>() / n / 80.0;
    let colours = a.colours.iter().zip(&b.colours).map(|(x, y)| (x - y).abs()).sum::<f32>() / 2.0;
    if a.screen && b.screen {
        // the same words in the same place, against others in the same lines
        let other = a.ink.iter().zip(&b.ink).map(|(x, y)| x.abs_diff(*y) as u32).sum::<u32>() as f32;
        let letters = other / (a.inked + b.inked).max(1.0);
        return (0.6 * letters).max(0.6 * changed + 0.4 * much);
    }
    // somebody who walks about in the same room, against another place
    (0.7 * changed + 0.3 * much) * (0.35 + 1.3 * colours).min(1.0) + 0.3 * colours
}

/// How many a film of this length gets at most: a short one is soon told.
pub(crate) fn room(seconds: f64, most: usize) -> usize {
    ((8.0 + seconds / 10.0) as usize).min(most)
}

/// The key moments among frames in the order of time, at most `most` of them.
pub(crate) fn pick(all: &[Look], most: usize) -> Vec<usize> {
    let good: Vec<usize> = (0..all.len()).filter(|i| !all[*i].dull).collect();
    if good.is_empty() || most == 0 {
        // nothing but black: still a picture of it
        return if most == 0 || all.is_empty() { vec![] } else { vec![all.len() / 2] };
    }
    let mut scenes: Vec<Vec<usize>> = vec![];
    for i in good {
        match scenes.last_mut() {
            Some(s) if apart(&all[s[s.len() - 1]], &all[i]) < OTHER && apart(&all[s[0]], &all[i]) < OTHER * 1.5 => s.push(i),
            _ => scenes.push(vec![i]),
        }
    }
    // of each the frame with the most to see: a slide when it is full; else rather one from the middle, since the start
    // and the end are often mixed with what is before and after
    let of: Vec<(usize, usize)> = scenes
        .iter()
        .map(|s| {
            let middle = (s.len() - 1) as f32 / 2.0;
            let aside = |k: usize| if all[s[k]].screen { 0.0 } else { 0.3 * (k as f32 - middle).abs() / (middle + 1.0) };
            let worth = |k: usize| all[s[k]].rich * (1.0 - aside(k));
            let best = (0..s.len()).max_by(|a, b| worth(*a).total_cmp(&worth(*b))).unwrap_or(0);
            (s[best], s.len())
        })
        .collect();
    // the longest scene, then again and again the one least like those there are
    let mut far = vec![f32::MAX; of.len()];
    let mut next = (0..of.len()).max_by_key(|i| (of[*i].1, usize::MAX - i)).unwrap_or(0);
    let mut kept = vec![];
    while kept.len() < most && far[next] >= OTHER {
        kept.push(of[next].0);
        for (f, o) in far.iter_mut().zip(&of) {
            *f = f.min(apart(&all[o.0], &all[of[next].0]));
        }
        far[next] = -1.0;
        // of two that are the same, the first
        next = (0..of.len()).max_by(|a, b| far[*a].total_cmp(&far[*b]).then(b.cmp(a))).unwrap_or(0);
    }
    kept.sort_unstable();
    kept
}

#[cfg(test)]
mod tests {
    use image::Rgb;

    use super::*;

    /// A white slide with lines of made-up letters.
    fn slide(seed: u32, lines: u32) -> RgbImage {
        let mut i = RgbImage::from_pixel(512, 288, Rgb([250, 250, 250]));
        for l in 0..lines {
            for k in 0..40u32 {
                let h = (seed.wrapping_mul(2_654_435_761) ^ (l * 41 + k).wrapping_mul(2_246_822_519)).rotate_left(13).wrapping_mul(3_266_489_917);
                for dot in 0..24 {
                    if h >> dot & 1 == 1 {
                        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            i.put_pixel(40 + k * 10 + dot % 4 * 2 + x, 30 + l * 24 + dot / 4 * 2 + y, Rgb([20, 20, 40]));
                        }
                    }
                }
            }
        }
        i
    }

    /// A room with somebody standing at `x`.
    fn room_with(x: u32, wall: [u8; 3]) -> RgbImage {
        RgbImage::from_fn(512, 288, |a, b| {
            let grain = (a * 7 + b * 13) % 9;
            let c = if (a as i32 - x as i32).abs() < 40 && b > 90 { [200, 170, 150] } else if b > 220 { [90, 60, 40] } else { wall };
            Rgb(c.map(|v| v + grain as u8 + (a / 16) as u8))
        })
    }

    fn picked(all: &[RgbImage], most: usize) -> Vec<usize> {
        pick(&all.iter().map(look).collect::<Vec<_>>(), most)
    }

    #[test]
    fn each_slide_and_each_place_once() {
        let (green, blue) = ([40, 70, 50], [60, 90, 160]);
        let all = [room_with(120, green), room_with(150, green), room_with(300, green), slide(1, 6), slide(1, 6), room_with(200, green), slide(2, 6), room_with(100, blue), room_with(260, blue), slide(1, 6)];
        let v = picked(&all, 100);
        let of = |k: usize| match k { 3 | 4 | 9 => 1, 6 => 2, 7 | 8 => 3, _ => 0 };
        let kinds: Vec<i32> = v.iter().map(|i| of(*i)).collect();
        assert_eq!((kinds.iter().filter(|k| **k == 1).count(), kinds.iter().filter(|k| **k == 2).count()), (1, 1), "{v:?}");
        assert!(kinds.contains(&0) && kinds.contains(&3) && v.len() <= 6, "{v:?}");
        assert_eq!(picked(&all, 2).len(), 2);
    }

    #[test]
    fn a_slide_that_fills_up_is_kept_full() {
        let all: Vec<RgbImage> = (5..=8).map(|n| slide(3, n)).collect();
        assert_eq!(picked(&all, 100), [3]);
    }

    #[test]
    fn black_frames_only_when_there_is_nothing_else() {
        let black = RgbImage::new(512, 288);
        assert_eq!(picked(&[black.clone(), room_with(100, [60, 90, 160]), black.clone()], 100), [1]);
        assert_eq!(picked(&[black.clone(), black], 100).len(), 1);
        assert!(picked(&[], 100).is_empty());
    }

    #[test]
    fn a_short_film_gets_few() {
        assert_eq!((room(5.0, 100), room(60.0, 100), room(7200.0, 100), room(7200.0, 30)), (8, 14, 100, 30));
    }
}
