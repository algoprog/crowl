//! The model's table of token vectors, read straight from its GGUF file: llama.cpp keeps it to itself, and a
//! picture's vectors have to sit beside those of the text around it. Rows are read on demand and unpacked from
//! whatever they are stored in, 4-bit included.

use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use llama_cpp_sys_2 as sys;
use memmap2::Mmap;

pub struct TokenTable {
    file: Mmap,
    at: usize,
    row_bytes: usize,
    rows: usize,
    dims: usize,
    kind: sys::ggml_type,
}

impl TokenTable {
    pub fn open(path: &Path, dims: usize) -> Result<Self> {
        let c = super::c_path(path)?;
        let name = c"token_embd.weight";
        let (at, kind) = unsafe {
            let g = sys::gguf_init_from_file(c.as_ptr(), sys::gguf_init_params { no_alloc: true, ctx: std::ptr::null_mut() });
            ensure!(!g.is_null(), "{} is not a GGUF file", path.display());
            let id = sys::gguf_find_tensor(g, name.as_ptr());
            let got = if id < 0 { None } else { Some((sys::gguf_get_data_offset(g) + sys::gguf_get_tensor_offset(g, id), sys::gguf_get_tensor_type(g, id), sys::gguf_get_tensor_size(g, id))) };
            sys::gguf_free(g);
            let (at, kind, size) = got.context("the model file has no token table")?;
            ((at, size), kind)
        };
        let ((at, size), row_bytes) = (at, unsafe { sys::ggml_row_size(kind, dims as i64) });
        let file = unsafe { Mmap::map(&File::open(path)?)? };
        ensure!(row_bytes > 0 && at + size <= file.len(), "the token table does not fit in {}", path.display());
        Ok(TokenTable { file, at, row_bytes, rows: size / row_bytes, dims, kind })
    }

    /// Writes the vector of one token into `out`.
    pub fn row(&self, token: usize, out: &mut [f32]) -> Result<()> {
        ensure!(token < self.rows && out.len() == self.dims, "token {token} is not in the table");
        let from = self.at + token * self.row_bytes;
        let raw = &self.file[from..from + self.row_bytes];
        if self.kind == sys::GGML_TYPE_F32 {
            for (o, b) in out.iter_mut().zip(raw.chunks_exact(4)) {
                *o = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            }
            return Ok(());
        }
        unsafe {
            let unpack = (*sys::ggml_get_type_traits(self.kind)).to_float.context("the token table is stored in a way this build cannot unpack")?;
            // the unpacker wants the row aligned; the file gives no such promise
            let mut row = vec![0u64; self.row_bytes.div_ceil(8)];
            std::ptr::copy_nonoverlapping(raw.as_ptr(), row.as_mut_ptr().cast(), self.row_bytes);
            unpack(row.as_ptr().cast(), out.as_mut_ptr(), self.dims as i64);
        }
        Ok(())
    }
}
