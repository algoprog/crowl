//! Vectors in few bits, and how they are compared: by counting where the bits of two differ.
//!
//! Before a vector is put into bits it is turned, all in the same way, so that no few numbers carry most of it, and a
//! scale of its own is kept with it, which makes the comparison come out right on average (the idea of RaBitQ). The
//! bits lie in layers: the first bit of every number, then the second... The first layer alone is a good guess.

use std::borrow::Cow;

use super::{Row, scale};

/// A vector in bits.
pub struct Code {
    /// Layer after layer, the one that says most first.
    pub layers: Vec<u8>,
    /// The scales of the first layer and of all.
    pub first: f32,
    pub whole: f32,
}

pub fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter().map(|x| x / n).collect()
}

/// Rounds a (turned, unit) vector to `bits` a number, with the step that keeps its direction best.
pub fn code(v: &[f32], bits: usize) -> Code {
    code_with(v, bits, 1..=14)
}
/// `steps`: those that are tried, 14 being as wide as the widest number.
pub fn code_with(v: &[f32], bits: usize, steps: std::ops::RangeInclusive<usize>) -> Code {
    let n = v.len();
    let most = ((1u32 << bits) - 1) as f32;
    let middle = most / 2.0;
    let spread = 1.0 / (n as f32).sqrt();
    let round = |x: f32, step: f32| (x / step + middle).round().clamp(0.0, most);
    let mut best = (f32::MIN, spread);
    if bits > 1 {
        // the best step depends on how the numbers are spread: try those that can be
        let widest = v.iter().fold(0f32, |m, x| m.max(x.abs()));
        for i in steps {
            let step = widest / middle * i as f32 / 14.0;
            let (mut dot, mut norm) = (0f32, 0f32);
            for x in v {
                let c = round(*x, step) - middle;
                dot += c * x;
                norm += c * c;
            }
            let like = dot / norm.sqrt();
            if like > best.0 {
                best = (like, step);
            }
        }
    }
    let wide = n / 8;
    let mut layers = vec![0u8; wide * bits];
    let (mut dot, mut signs) = (0f32, 0f32);
    for (i, x) in v.iter().enumerate() {
        let u = if bits == 1 { (*x > 0.0) as u32 } else { round(*x, best.1) as u32 };
        for l in 0..bits {
            layers[l * wide + i / 8] |= (((u >> (bits - 1 - l)) & 1) as u8) << (i % 8);
        }
        dot += (u as f32 - middle) * x;
        signs += if u >> (bits - 1) & 1 == 1 { 0.5 * x } else { -0.5 * x };
    }
    // so that a vector compared with itself gives 1
    Code { layers, first: 1.0 / signs.max(1e-9), whole: 1.0 / dot.max(1e-9) }
}

/// What the bits of a byte say: half more or half less.
static HALVES: [[f32; 8]; 256] = {
    let mut t = [[-0.5; 8]; 256];
    let mut b = 0;
    while b < 256 * 8 {
        if (b / 8) >> (b % 8) & 1 == 1 {
            t[b / 8][b % 8] = 0.5;
        }
        b += 1;
    }
    t
};
/// Adds the numbers that a layer stands for, times `worth`, to `sum`.
pub fn add_layer(layer: &[u8], worth: f32, sum: &mut [f32]) {
    for (eight, b) in sum.chunks_exact_mut(8).zip(layer) {
        eight.iter_mut().zip(&HALVES[*b as usize]).for_each(|(x, h)| *x += worth * h);
    }
}

/// A question's numbers in layers of bits too, so that comparing is counting bits. Each is taken as an odd number of
/// steps, up or down, so that a bit always says plus or minus: where it differs from a row's, the two pull apart.
pub struct Asked<'a> {
    /// The one that says least first.
    layers: Cow<'a, [u8]>,
    bits: usize,
    step: f32,
    /// What a row gives that differs nowhere.
    most: f32,
    differ: Differ,
}

impl Asked<'_> {
    pub fn new(q: &[f32], bits: usize) -> Asked<'static> {
        let levels = (1u32 << bits) as f32;
        let level = |x: f32, step: f32| ((x / step + levels - 1.0) * 0.5).round().clamp(0.0, levels - 1.0);
        // the widest numbers may be cut off, when that keeps the others finer: the more, the fewer the bits
        let widest = q.iter().fold(1e-12f32, |m, x| m.max(x.abs()));
        let off = |step: f32| q.iter().map(|x| (x - step * (2.0 * level(*x, step) - levels + 1.0)).powi(2)).sum::<f32>();
        let step = (3..=10).map(|i| widest * i as f32 / 10.0 / (levels - 1.0)).min_by(|a, b| off(*a).total_cmp(&off(*b))).unwrap_or(widest);
        let wide = q.len() / 8;
        let mut layers = vec![0u8; wide * bits];
        let mut dot = 0f32;
        for (i, x) in q.iter().enumerate() {
            let u = level(*x, step);
            dot += x * step * (2.0 * u - levels + 1.0);
            for l in 0..bits {
                layers[l * wide + i / 8] |= (((u as u32 >> l) & 1) as u8) << (i % 8);
            }
        }
        // rounding makes it shorter in its own direction: so that compared with itself it gives 1
        let of = q.iter().map(|x| x * x).sum::<f32>();
        Asked { layers: layers.into(), ..Asked::of(&[], q.len(), bits, if dot > 0.0 { step * of / dot } else { step }) }
    }
    /// One whose numbers are in bits already, each `step` away from the next but one.
    pub fn of(layers: &[u8], numbers: usize, bits: usize, step: f32) -> Asked<'_> {
        Asked { layers: layers.into(), bits, step, most: ((1u32 << bits) - 1) as f32 * numbers as f32 * 0.5, differ: differ(numbers / 8, bits) }
    }

    /// For each layer of a row (they begin `apart` bytes from one another): the question's numbers, half of each added
    /// where the row has a bit and taken away where it has none.
    pub fn pulls(&self, rows: &[u8], apart: usize, out: &mut [f32]) {
        let wide = self.layers.len() / self.bits;
        assert!(out.is_empty() || rows.len() >= (out.len() - 1) * apart + wide && apart >= wide);
        let mut differ = [0u32; 256];
        for (i, out) in out.chunks_mut(256).enumerate() {
            unsafe { (self.differ)(&self.layers, self.bits, &rows[i * 256 * apart..], apart, &mut differ[..out.len()]) };
            for (o, d) in out.iter_mut().zip(&differ) {
                *o = self.step * (self.most - *d as f32);
            }
        }
    }
    pub fn pull(&self, layer: &[u8]) -> f32 {
        assert!(layer.len() * self.bits == self.layers.len());
        let mut differ = [0u32];
        unsafe { (self.differ)(&self.layers, self.bits, layer, layer.len(), &mut differ) };
        self.step * (self.most - differ[0] as f32)
    }
}

/// For each row, how many of its bits differ from those of the question, each layer of the question worth twice the one
/// before. The rows begin so many bytes apart; there are as many as `out` is long.
pub type Differ = unsafe fn(ask: &[u8], bits: usize, rows: &[u8], apart: usize, out: &mut [u32]);

unsafe fn differ_any(ask: &[u8], bits: usize, rows: &[u8], apart: usize, out: &mut [u32]) {
    differ_plain(ask, bits, rows, apart, out)
}
#[inline(always)]
pub fn differ_plain(ask: &[u8], bits: usize, rows: &[u8], apart: usize, out: &mut [u32]) {
    let wide = ask.len() / bits;
    let one = |x: &[u8]| u64::from_ne_bytes(x.try_into().unwrap_or_default());
    for (row, out) in rows.chunks(apart).zip(out) {
        *out = ask.chunks_exact(wide).enumerate().map(|(l, a)| row[..wide].chunks_exact(8).zip(a.chunks_exact(8)).map(|(x, y)| (one(x) ^ one(y)).count_ones()).sum::<u32>() << l).sum();
    }
}

/// `V` vectors of 16 bytes a layer, an even number of layers `B`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn differ_neon<const V: usize, const B: usize>(ask: &[u8], _: usize, rows: &[u8], apart: usize, out: &mut [u32]) {
    use std::arch::aarch64::*;
    unsafe {
        for (i, out) in out.iter_mut().enumerate() {
            let row = rows.as_ptr().add(i * apart);
            let mut n = [vdupq_n_u8(0); B];
            for j in 0..V {
                let r = vld1q_u8(row.add(j * 16));
                for (l, n) in n.iter_mut().enumerate() {
                    *n = vaddq_u8(*n, vcntq_u8(veorq_u8(r, vld1q_u8(ask.as_ptr().add((l * V + j) * 16)))));
                }
            }
            // of each two layers: at most 8 a vector and three times that, so up to 10 vectors fit in a byte
            let mut sum = 0;
            for l in (0..B).step_by(2) {
                sum += (vaddlvq_u8(vaddq_u8(n[l], vshlq_n_u8::<1>(n[l + 1]))) as u32) << l;
            }
            *out = sum;
        }
    }
}

/// The same for longer ones, layer by layer.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn differ_neon_long(ask: &[u8], bits: usize, rows: &[u8], apart: usize, out: &mut [u32]) {
    use std::arch::aarch64::*;
    let wide = ask.len() / bits;
    unsafe {
        for (i, out) in out.iter_mut().enumerate() {
            let row = rows.as_ptr().add(i * apart);
            *out = 0;
            for l in 0..bits {
                // counts of up to 31 blocks fit in a byte
                for part in (0..wide).step_by(31 * 16) {
                    let mut n = vdupq_n_u8(0);
                    for j in (part..wide.min(part + 31 * 16)).step_by(16) {
                        n = vaddq_u8(n, vcntq_u8(veorq_u8(vld1q_u8(row.add(j)), vld1q_u8(ask.as_ptr().add(l * wide + j)))));
                    }
                    *out += (vaddlvq_u8(n) as u32) << l;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn differ_avx2<const V: usize, const B: usize>(ask: &[u8], _: usize, rows: &[u8], apart: usize, out: &mut [u32]) {
    use std::arch::x86_64::*;
    unsafe {
        let table = _mm256_setr_epi8(0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4);
        let low = _mm256_set1_epi8(15);
        let count = |x: __m256i| _mm256_add_epi8(_mm256_shuffle_epi8(table, _mm256_and_si256(x, low)), _mm256_shuffle_epi8(table, _mm256_and_si256(_mm256_srli_epi16::<4>(x), low)));
        let total = |x: __m256i| {
            let s = _mm256_sad_epu8(x, _mm256_setzero_si256());
            (_mm256_extract_epi64::<0>(s) + _mm256_extract_epi64::<1>(s) + _mm256_extract_epi64::<2>(s) + _mm256_extract_epi64::<3>(s)) as u32
        };
        for (i, out) in out.iter_mut().enumerate() {
            let row = rows.as_ptr().add(i * apart);
            let mut n = [_mm256_setzero_si256(); B];
            for j in 0..V {
                let r = _mm256_loadu_si256(row.add(j * 32).cast());
                for (l, n) in n.iter_mut().enumerate() {
                    *n = _mm256_add_epi8(*n, count(_mm256_xor_si256(r, _mm256_loadu_si256(ask.as_ptr().add((l * V + j) * 32).cast()))));
                }
            }
            let mut sum = 0;
            for l in (0..B).step_by(2) {
                sum += total(_mm256_add_epi8(n[l], _mm256_slli_epi16::<1>(n[l + 1]))) << l;
            }
            *out = sum;
        }
    }
}

/// The quickest way there is on this processor for questions of so many bytes a layer.
pub fn differ(wide: usize, bits: usize) -> Differ {
    macro_rules! pick {
        ($f:ident, $size:expr, $($v:literal)*) => {
            match (wide / $size, bits) {
                $(
                    ($v, 2) if wide % $size == 0 => return $f::<$v, 2>,
                    ($v, 4) if wide % $size == 0 => return $f::<$v, 4>,
                    ($v, 6) if wide % $size == 0 => return $f::<$v, 6>,
                    ($v, 8) if wide % $size == 0 => return $f::<$v, 8>,
                )*
                _ => {}
            }
        };
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        pick!(differ_neon, 16, 1 2 3 4 5 6 7 8 9 10);
        if wide.is_multiple_of(16) {
            return differ_neon_long;
        }
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2") {
        pick!(differ_avx2, 32, 1 2 3 4 5 6 7 8 9 10);
    }
    differ_any
}

/// Rows that are marked together, a bit for each.
pub const MARKED: usize = 32;
/// Brings the scores of a first look to scale and marks those above `least`. With the best of them.
#[inline]
pub fn mark(scores: &mut [f32], rows: &[Row], least: f32) -> (u32, f32) {
    #[cfg(target_arch = "aarch64")]
    if scores.len() == MARKED && rows.len() == MARKED && std::arch::is_aarch64_feature_detected!("neon") {
        return unsafe { mark_neon(scores, rows, least) };
    }
    let (mut likely, mut top) = (0, f32::MIN);
    for (i, (s, r)) in scores.iter_mut().zip(rows).enumerate() {
        *s *= scale(r.first);
        likely |= ((*s > least) as u32) << i;
        top = if *s > top { *s } else { top };
    }
    (likely, top)
}
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn mark_neon(scores: &mut [f32], rows: &[Row], least: f32) -> (u32, f32) {
    use std::arch::aarch64::*;
    // the scale lies in the third number of four of each row
    const { assert!(std::mem::size_of::<Row>() == 16 && std::mem::offset_of!(Row, first) == 8) };
    unsafe {
        let (one, least, mut top, mut likely) = (vld1q_u32([1, 2, 4, 8].as_ptr()), vdupq_n_f32(least), vdupq_n_f32(f32::MIN), 0);
        for n in (0..MARKED).step_by(4) {
            let half = vld4q_u32(rows.as_ptr().add(n).cast()).2;
            let scale = vreinterpretq_f32_u32(vaddq_u32(vshrq_n_u32::<3>(vshlq_n_u32::<16>(half)), vdupq_n_u32(0x3800_0000)));
            let s = vmulq_f32(vld1q_f32(scores.as_ptr().add(n)), scale);
            vst1q_f32(scores.as_mut_ptr().add(n), s);
            top = vmaxq_f32(top, s);
            likely |= vaddvq_u32(vandq_u32(vcgtq_f32(s, least), one)) << n;
        }
        (likely, vmaxvq_f32(top))
    }
}

/// Turns vectors, all in the same way, so that what they say is spread evenly over their numbers. Lengths and
/// likeness stay as they are. Made of sign changes and Hadamard steps: quick, and nothing has to be stored.
pub struct Turn {
    n: usize,
    /// The largest power of two that fits.
    step: usize,
    signs: Vec<f32>,
    on: bool,
}
const ROUNDS: usize = 3;

impl Turn {
    pub fn new(n: usize, on: bool) -> Turn {
        // the same for everyone and every start: what is kept depends on it
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut signs = Vec::with_capacity(n * ROUNDS);
        for _ in 0..n * ROUNDS {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            signs.push(if x >> 40 & 1 == 1 { 1.0 } else { -1.0 });
        }
        Turn { n, step: if n.is_power_of_two() { n } else { n.next_power_of_two() / 2 }, signs, on }
    }
    /// Made unit length, filled up with zeros and turned.
    pub fn unit(&self, v: &[f32]) -> Vec<f32> {
        let mut x = unit(v);
        x.resize(self.n, 0.0);
        if self.on {
            for r in 0..ROUNDS {
                x.iter_mut().zip(&self.signs[r * self.n..]).for_each(|(x, s)| *x *= s);
                hadamard(&mut x[..self.step]);
                if self.step < self.n {
                    hadamard(&mut x[self.n - self.step..]);
                }
            }
        }
        x
    }
    pub fn back(&self, x: &mut [f32]) {
        if self.on {
            for r in (0..ROUNDS).rev() {
                if self.step < self.n {
                    hadamard(&mut x[self.n - self.step..]);
                }
                hadamard(&mut x[..self.step]);
                x.iter_mut().zip(&self.signs[r * self.n..]).for_each(|(x, s)| *x *= s);
            }
        }
    }
}

/// The Hadamard transform, in place. It undoes itself.
fn hadamard(x: &mut [f32]) {
    let n = x.len();
    let mut h = 1;
    while h < n {
        for part in x.chunks_exact_mut(h * 2) {
            let (a, b) = part.split_at_mut(h);
            for (a, b) in a.iter_mut().zip(b) {
                (*a, *b) = (*a + *b, *a - *b);
            }
        }
        h *= 2;
    }
    let s = 1.0 / (n as f32).sqrt();
    x.iter_mut().for_each(|x| *x *= s);
}
