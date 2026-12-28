//! Embeds text and pictures into one vector space with a GGUF model, on this computer.
//!
//! The model reads its whole input in one pass, both ways (it is an encoder), and answers with the vector of
//! the last token. So a picture and the text around it must go in together: llama.cpp's own helpers feed them
//! one after the other, and the last token then never sees the picture. Here the vectors of the text's tokens
//! are read from the model file and laid beside the picture's, and the lot goes in as one batch.

use std::ffi::CString;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Once;

use anyhow::{Context, Result, bail, ensure};
use fast_image_resize as fir;
use image::RgbImage;
use llama_cpp_sys_2 as sys;

mod table;
use table::TokenTable;

/// How finely a picture is looked at: how many tokens it may take. More is slower and reads smaller print.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    /// Photos, web pictures, thumbnails.
    Photo,
    /// Document pages and screenshots, where the words matter.
    Page,
    /// At most this many tokens.
    Tokens(u32),
}

impl Detail {
    /// The most tokens a picture of this kind may take (one token is 32 by 32 pixels).
    pub fn max_tokens(self) -> u32 {
        match self {
            Detail::Photo => 384,
            Detail::Page => 1024,
            Detail::Tokens(n) => n.clamp(16, 1280),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    /// The text model, a GGUF file.
    pub model: PathBuf,
    /// The picture part (mmproj), when pictures are wanted.
    pub vision: Option<PathBuf>,
    pub gpu: bool,
    pub threads: usize,
    /// The most tokens in one pass: the longest passage, and how many short ones go together.
    pub pass_tokens: u32,
    /// The most passages in one pass.
    pub pass_texts: u32,
}

impl Options {
    pub fn new(model: impl Into<PathBuf>) -> Self {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        Options { model: model.into(), vision: None, gpu: true, threads: (cores / 2).clamp(1, 8), pass_tokens: 2048, pass_texts: 16 }
    }
    pub fn vision(mut self, path: impl Into<PathBuf>) -> Self {
        self.vision = Some(path.into());
        self
    }
    /// Small and quick to answer: for questions typed in the search box, beside a bigger one that indexes.
    pub fn for_queries(mut self) -> Self {
        self.pass_tokens = 1024;
        self.pass_texts = 2;
        self
    }
}

struct Model(*mut sys::llama_model);
unsafe impl Send for Model {}
unsafe impl Sync for Model {}
impl Drop for Model {
    fn drop(&mut self) {
        unsafe { sys::llama_model_free(self.0) }
    }
}

struct Vision(*mut sys::mtmd_context);
unsafe impl Send for Vision {}
impl Drop for Vision {
    fn drop(&mut self) {
        unsafe { sys::mtmd_free(self.0) }
    }
}

/// The weights, shared by every [`Embedder`] made from them.
#[derive(Clone)]
pub struct Weights {
    model: std::sync::Arc<Model>,
    table: std::sync::Arc<TokenTable>,
    opts: Options,
    dims: usize,
}

pub struct Embedder {
    ctx: *mut sys::llama_context,
    vision: Option<Vision>,
    weights: Weights,
    /// The most tokens it has read in one pass.
    most: usize,
}
unsafe impl Send for Embedder {}
impl Drop for Embedder {
    fn drop(&mut self) {
        // before the weights it reads from
        unsafe { sys::llama_free(self.ctx) }
    }
}

unsafe extern "C" fn log_line(level: sys::ggml_log_level, text: *const std::os::raw::c_char, _: *mut std::os::raw::c_void) {
    if text.is_null() || level < sys::GGML_LOG_LEVEL_WARN || level == sys::GGML_LOG_LEVEL_CONT {
        return;
    }
    let line = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy();
    let line = line.trim();
    if level == sys::GGML_LOG_LEVEL_ERROR { tracing::error!(target: "llama", "{line}") } else { tracing::debug!(target: "llama", "{line}") }
}

fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        sys::llama_log_set(Some(log_line), ptr::null_mut());
        sys::mtmd_log_set(Some(log_line), ptr::null_mut());
        sys::llama_backend_init();
    });
}

fn c_path(p: &Path) -> Result<CString> {
    CString::new(p.to_string_lossy().as_bytes()).context("a path with a zero byte")
}

impl Weights {
    pub fn load(opts: Options) -> Result<Self> {
        start();
        ensure!(opts.model.is_file(), "there is no file at {}", opts.model.display());
        let path = c_path(&opts.model)?;
        let model = unsafe {
            let mut p = sys::llama_model_default_params();
            p.n_gpu_layers = if opts.gpu { 999 } else { 0 };
            sys::llama_model_load_from_file(path.as_ptr(), p)
        };
        ensure!(!model.is_null(), "llama.cpp could not read {}", opts.model.display());
        let model = Model(model);
        let dims = unsafe { sys::llama_model_n_embd(model.0) } as usize;
        let table = TokenTable::open(&opts.model, dims)?;
        Ok(Weights { model: model.into(), table: table.into(), opts, dims })
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    /// An embedder over these weights. `with_vision` also loads the picture part.
    pub fn embedder(&self, with_vision: bool) -> Result<Embedder> {
        self.embedder_with(&self.opts, with_vision)
    }

    /// The same weights, another shape: a small one for queries beside a large one that indexes.
    pub fn embedder_with(&self, opts: &Options, with_vision: bool) -> Result<Embedder> {
        let ctx = unsafe {
            let mut p = sys::llama_context_default_params();
            p.n_ctx = opts.pass_tokens;
            p.n_batch = opts.pass_tokens;
            p.n_ubatch = opts.pass_tokens;
            p.n_seq_max = opts.pass_texts;
            p.n_threads = opts.threads as i32;
            p.n_threads_batch = opts.threads as i32;
            p.embeddings = true;
            p.kv_unified = true;
            p.no_perf = true;
            p.pooling_type = sys::LLAMA_POOLING_TYPE_LAST;
            sys::llama_init_from_model(self.model.0, p)
        };
        ensure!(!ctx.is_null(), "it could not be set up (not enough memory?)");
        let mut e = Embedder { ctx, vision: None, weights: Weights { opts: opts.clone(), ..self.clone() }, most: 0 };
        if with_vision {
            e.load_vision()?;
        }
        Ok(e)
    }
}

/// The size a picture is shown to the model at: whole 32-pixel squares, its shape kept, within the token limits.
/// The same sums as the model's own preprocessing.
fn fit(w: u32, h: u32, min_tokens: u32, max_tokens: u32) -> (u32, u32) {
    const S: f64 = 32.0;
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    // a very long strip (a scrolled screenshot) is cut to 200:1 at most by the model's own rules; squash it here
    let (w, h) = if w / h > 190.0 { (h * 190.0, h) } else if h / w > 190.0 { (w, w * 190.0) } else { (w, h) };
    let (min_px, max_px) = (min_tokens as f64 * S * S, max_tokens as f64 * S * S);
    let mut nw = (w / S).round_ties_even().max(1.0) * S;
    let mut nh = (h / S).round_ties_even().max(1.0) * S;
    if nw * nh > max_px {
        let b = (w * h / max_px).sqrt();
        nw = ((w / b / S).floor() * S).max(S);
        nh = ((h / b / S).floor() * S).max(S);
    } else if nw * nh < min_px {
        let b = (min_px / (w * h)).sqrt();
        nw = (w * b / S).ceil() * S;
        nh = (h * b / S).ceil() * S;
    }
    (nw as u32, nh as u32)
}

fn resized(img: &RgbImage, w: u32, h: u32) -> Result<Vec<u8>> {
    if img.dimensions() == (w, h) {
        return Ok(img.as_raw().clone());
    }
    let src = fir::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fir::PixelType::U8x3)?;
    let mut dst = fir::images::Image::new(w, h, fir::PixelType::U8x3);
    // bicubic that averages when it shrinks, as Pillow does: what the model was trained on
    let how = fir::ResizeOptions::new().resize_alg(fir::ResizeAlg::Convolution(fir::FilterType::CatmullRom));
    fir::Resizer::new().resize(&src, &mut dst, &how)?;
    Ok(dst.into_vec())
}

/// Gives memory back to the system that nobody reads any more. It stays there to be written to.
unsafe fn unused(at: *mut u8, bytes: usize) {
    // the largest page of any system
    const PAGE: usize = 64 << 10;
    let (from, to) = ((at as usize).next_multiple_of(PAGE), (at as usize + bytes) / PAGE * PAGE);
    // a card's own memory is not ours to give
    if to <= from || cfg!(any(feature = "vulkan", feature = "cuda")) {
        return;
    }
    let (at, bytes) = (from as *mut std::ffi::c_void, to - from);
    #[cfg(target_os = "macos")]
    unsafe {
        libc::madvise(at, bytes, libc::MADV_FREE_REUSABLE);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    unsafe {
        libc::madvise(at, bytes, libc::MADV_DONTNEED);
    }
    #[cfg(windows)]
    unsafe {
        unsafe extern "system" {
            fn DiscardVirtualMemory(at: *mut std::ffi::c_void, bytes: usize) -> u32;
        }
        DiscardVirtualMemory(at, bytes);
    }
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    v.iter().map(|x| x / n).collect()
}

impl Embedder {
    pub fn dims(&self) -> usize {
        self.weights.dims
    }
    pub fn has_vision(&self) -> bool {
        self.vision.is_some()
    }
    /// Lets go of the picture part (some 250 MB); it is loaded again when next needed.
    pub fn drop_vision(&mut self) {
        self.vision = None;
    }

    pub fn load_vision(&mut self) -> Result<()> {
        if self.vision.is_some() {
            return Ok(());
        }
        let Some(file) = self.weights.opts.vision.clone() else { bail!("no picture part is set") };
        ensure!(file.is_file(), "there is no file at {}", file.display());
        let path = c_path(&file)?;
        let v = unsafe {
            let mut p = sys::mtmd_context_params_default();
            p.use_gpu = self.weights.opts.gpu;
            p.print_timings = false;
            p.n_threads = self.weights.opts.threads as i32;
            p.warmup = false;
            // the picture arrives at its final size, so these only have to allow it
            p.image_min_tokens = 1;
            p.image_max_tokens = 1344;
            sys::mtmd_init_from_file(path.as_ptr(), self.weights.model.0, p)
        };
        ensure!(!v.is_null(), "llama.cpp could not read {}", file.display());
        let v = Vision(v);
        ensure!(unsafe { sys::mtmd_support_vision(v.0) }, "{} does not read pictures", file.display());
        self.vision = Some(v);
        Ok(())
    }

    /// The tokens of a text, with the end mark the model answers at.
    fn tokens(&self, text: &str, end: bool) -> Result<Vec<sys::llama_token>> {
        let vocab = unsafe { sys::llama_model_get_vocab(self.weights.model.0) };
        let mut out: Vec<sys::llama_token> = vec![0; text.len() + 8];
        let n = unsafe { sys::llama_tokenize(vocab, text.as_ptr().cast(), text.len() as i32, out.as_mut_ptr(), out.len() as i32, end, false) };
        ensure!(n >= 0, "llama.cpp could not split a text of {} bytes into tokens", text.len());
        out.truncate(n as usize);
        if end {
            let eos = unsafe { sys::llama_vocab_eos(vocab) };
            if out.last() != Some(&eos) {
                out.push(eos);
            }
            let most = self.weights.opts.pass_tokens as usize;
            if out.len() > most {
                out.truncate(most - 1);
                out.push(eos);
            }
        }
        Ok(out)
    }

    /// How many tokens a text takes (for cutting passages to size).
    pub fn count_tokens(&self, text: &str) -> usize {
        self.tokens(text, false).map_or(0, |t| t.len())
    }

    /// One unit vector per text, in order. Short texts share a pass.
    pub fn texts<S: AsRef<str>>(&mut self, texts: &[S]) -> Result<Vec<Vec<f32>>> {
        let toks = texts.iter().map(|t| self.tokens(t.as_ref(), true)).collect::<Result<Vec<_>>>()?;
        // like lengths together, so passes fill well
        let mut order: Vec<usize> = (0..toks.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(toks[i].len()));
        let mut out = vec![Vec::new(); toks.len()];
        let (most_tokens, most_texts) = (self.weights.opts.pass_tokens as usize, self.weights.opts.pass_texts as usize);
        let mut at = 0;
        while at < order.len() {
            let (mut end, mut sum) = (at, 0);
            while end < order.len() && end - at < most_texts && (end == at || sum + toks[order[end]].len() <= most_tokens) {
                sum += toks[order[end]].len();
                end += 1;
            }
            let pass = &order[at..end];
            let mut b = Batch::new(sum, 0);
            for (seq, &i) in pass.iter().enumerate() {
                for (pos, &t) in toks[i].iter().enumerate() {
                    b.push_token(t, pos as i32, seq as i32);
                }
            }
            self.run(&mut b)?;
            for (seq, &i) in pass.iter().enumerate() {
                out[i] = self.answer(seq as i32)?;
            }
            at = end;
        }
        Ok(out)
    }

    pub fn text(&mut self, text: &str) -> Result<Vec<f32>> {
        Ok(self.texts(&[text])?.remove(0))
    }

    /// The unit vector of a picture, read together with the words before and after it.
    /// What the model wants before a passage ("Document: ") must be in `before`: a picture without it lands far
    /// from its descriptions.
    pub fn picture(&mut self, img: &RgbImage, before: &str, after: &str, detail: Detail) -> Result<Vec<f32>> {
        self.load_vision()?;
        let dims = self.weights.dims;
        let most = detail.max_tokens().min(self.weights.opts.pass_tokens.saturating_sub(128));
        let (w, h) = fit(img.width(), img.height(), most.min(256), most);
        let pixels = resized(img, w, h)?;
        let room = self.weights.opts.pass_tokens as usize - most as usize - 2;
        let mut before = if before.is_empty() { vec![] } else { self.tokens(before, false)? };
        before.truncate(room);
        let mut after = self.tokens(after, true)?;
        // too many: the last one, which ends the text, stays
        if let Some(end) = after.pop() {
            after.truncate(room - before.len());
            after.push(end);
        }

        let seen = self.look(&pixels, w, h)?;
        let n_pic = seen.len() / dims;
        let mut b = Batch::new(before.len() + n_pic + after.len(), dims);
        let mut row = vec![0f32; dims];
        let mut pos = 0;
        for &t in &before {
            self.weights.table.row(t as usize, &mut row)?;
            b.push_vector(&row, pos, 0);
            pos += 1;
        }
        for v in seen.chunks_exact(dims) {
            b.push_vector(v, pos, 0);
            pos += 1;
        }
        for &t in &after {
            self.weights.table.row(t as usize, &mut row)?;
            b.push_vector(&row, pos, 0);
            pos += 1;
        }
        self.run(&mut b)?;
        self.answer(0)
    }

    /// The picture as the model sees it: one vector per 32-pixel square.
    fn look(&mut self, pixels: &[u8], w: u32, h: u32) -> Result<Vec<f32>> {
        let v = self.vision.as_ref().context("the picture part is not loaded")?.0;
        let dims = self.weights.dims;
        unsafe {
            let bitmap = sys::mtmd_bitmap_init(w, h, pixels.as_ptr());
            let chunks = sys::mtmd_input_chunks_init();
            let text = CString::new(std::ffi::CStr::from_ptr(sys::mtmd_get_marker(v)).to_bytes())?;
            let input = sys::mtmd_input_text { text: text.as_ptr(), text_len: text.as_bytes().len(), add_special: false, parse_special: true };
            let mut bitmaps = [bitmap as *const sys::mtmd_bitmap];
            let got = (|| {
                let rc = sys::mtmd_tokenize(v, chunks, &input, bitmaps.as_mut_ptr(), 1);
                ensure!(rc == 0, "llama.cpp could not cut a {w} x {h} picture into squares (code {rc})");
                for i in 0..sys::mtmd_input_chunks_size(chunks) {
                    let c = sys::mtmd_input_chunks_get(chunks, i);
                    if sys::mtmd_input_chunk_get_type(c) != sys::MTMD_INPUT_CHUNK_TYPE_IMAGE {
                        continue;
                    }
                    let rc = sys::mtmd_encode_chunk(v, c);
                    ensure!(rc == 0, "llama.cpp could not look at a picture (code {rc})");
                    let n = sys::mtmd_input_chunk_get_n_tokens(c);
                    let p = sys::mtmd_get_output_embd(v);
                    ensure!(!p.is_null() && n > 0, "llama.cpp gave nothing back for a picture");
                    return Ok(std::slice::from_raw_parts(p, n * dims).to_vec());
                }
                bail!("llama.cpp did not find the picture it was given")
            })();
            sys::mtmd_input_chunks_free(chunks);
            sys::mtmd_bitmap_free(bitmap);
            got
        }
    }

    fn run(&mut self, b: &mut Batch) -> Result<()> {
        unsafe {
            let mem = sys::llama_get_memory(self.ctx);
            if !mem.is_null() {
                sys::llama_memory_clear(mem, true);
            }
            let rc = sys::llama_decode(self.ctx, b.raw());
            ensure!(rc == 0, "{} tokens could not be read (code {rc})", b.pos.len());
        }
        self.give_back(b.pos.len());
        Ok(())
    }

    /// For each token of a pass llama.cpp sets half a megabyte aside: how likely each word is to come next. This model
    /// never says that, and a gigabyte would lie there unused.
    fn give_back(&mut self, tokens: usize) {
        if tokens <= self.most {
            return;
        }
        self.most = tokens;
        unsafe {
            let words = sys::llama_vocab_n_tokens(sys::llama_model_get_vocab(self.weights.model.0)) as usize;
            let at = sys::llama_get_logits(self.ctx);
            if !at.is_null() {
                unused(at.cast(), words * tokens * size_of::<f32>());
            }
        }
    }

    fn answer(&self, seq: i32) -> Result<Vec<f32>> {
        let v = unsafe {
            let p = sys::llama_get_embeddings_seq(self.ctx, seq);
            ensure!(!p.is_null(), "no vector came back");
            std::slice::from_raw_parts(p, self.weights.dims)
        };
        ensure!(v.iter().all(|x| x.is_finite()), "a broken vector came back");
        Ok(unit(v))
    }
}

/// What goes into one pass: tokens, or the vectors that stand for them.
struct Batch {
    token: Vec<sys::llama_token>,
    embd: Vec<f32>,
    pos: Vec<i32>,
    n_seq: Vec<i32>,
    seq: Vec<i32>,
    seq_ptr: Vec<*mut i32>,
    want: Vec<i8>,
}

impl Batch {
    fn new(n: usize, dims: usize) -> Self {
        Batch {
            token: Vec::with_capacity(if dims == 0 { n } else { 0 }),
            embd: Vec::with_capacity(n * dims),
            pos: Vec::with_capacity(n),
            n_seq: Vec::with_capacity(n),
            seq: Vec::with_capacity(n),
            seq_ptr: Vec::with_capacity(n),
            want: Vec::with_capacity(n),
        }
    }
    fn place(&mut self, pos: i32, seq: i32) {
        self.pos.push(pos);
        self.n_seq.push(1);
        self.seq.push(seq);
        self.want.push(1);
    }
    fn push_token(&mut self, t: sys::llama_token, pos: i32, seq: i32) {
        self.token.push(t);
        self.place(pos, seq);
    }
    fn push_vector(&mut self, v: &[f32], pos: i32, seq: i32) {
        self.embd.extend_from_slice(v);
        self.place(pos, seq);
    }
    fn raw(&mut self) -> sys::llama_batch {
        self.seq_ptr = self.seq.iter_mut().map(|s| s as *mut i32).collect();
        sys::llama_batch {
            n_tokens: self.pos.len() as i32,
            token: if self.token.is_empty() { ptr::null_mut() } else { self.token.as_mut_ptr() },
            embd: if self.embd.is_empty() { ptr::null_mut() } else { self.embd.as_mut_ptr() },
            pos: self.pos.as_mut_ptr(),
            n_seq_id: self.n_seq.as_mut_ptr(),
            seq_id: self.seq_ptr.as_mut_ptr(),
            logits: self.want.as_mut_ptr(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_keep_their_shape_and_stay_in_the_limits() {
        for (w, h) in [(4032, 3024), (640, 480), (32, 32), (1170, 2532), (3000, 40), (17, 9000)] {
            for d in [Detail::Photo, Detail::Page] {
                let (nw, nh) = fit(w, h, 256, d.max_tokens());
                let n = nw * nh / 1024;
                assert_eq!((nw % 32, nh % 32), (0, 0));
                assert!(n >= 1 && n <= d.max_tokens() + 64, "{w}x{h} became {nw}x{nh}: {n} tokens");
            }
        }
        // a 4:3 photo stays close to 4:3
        let (w, h) = fit(4032, 3024, 256, 256);
        assert!((w as f64 / h as f64 - 4.0 / 3.0).abs() < 0.15, "{w}x{h}");
    }
}
