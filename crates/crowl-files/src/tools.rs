//! What reading needs from outside this crate, and its limits.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::helper::Pool;

/// How much of one file is read at most. A file over a limit is read up to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// The longest one file may take. Enforced to the second only with a helper process.
    pub seconds: u64,
    /// Text kept of one file, in bytes. The store keeps no more than this of an item either.
    pub text: usize,
    /// Unpacked from one file (documents are ZIP files), in bytes.
    pub unpacked: u64,
    /// Memory the helper process may use, in megabytes, before it is ended.
    pub memory_mb: u64,
    /// Files in files: a document attached to a mail attached to a mail.
    pub nested: u32,
    /// Names listed from an archive.
    pub names: usize,
    /// Pages of one PDF.
    pub pages: u32,
    /// Pages of one scanned document whose words are read from their picture.
    pub scanned_pages: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { seconds: 60, text: 6_000_000, unpacked: 400 << 20, memory_mb: 1500, nested: 3, names: 5000, pages: 5000, scanned_pages: 200 }
    }
}

/// What reading needs from outside this crate. One for the whole app, shared.
#[derive(Default)]
pub struct Tools {
    /// The pdfium library (`libpdfium.dylib`, `pdfium.dll`, `libpdfium.so`). Without it PDFs are found by name only.
    pub pdfium: Option<PathBuf>,
    /// A program and its arguments that ends up in [`crate::serve_if_asked`]: documents are read in it, apart from
    /// the app. Without it they are read in this process.
    pub helper: Option<Vec<OsString>>,
    pub limits: Limits,
    pub(crate) pool: Pool,
}

impl Tools {
    pub fn new(pdfium: Option<PathBuf>, helper: Option<Vec<OsString>>) -> Tools {
        Tools { pdfium, helper, ..Default::default() }
    }

    pub fn limited(self, limits: Limits) -> Tools {
        Tools { limits, ..self }
    }

    /// Looks for pdfium in `folders` (and their `lib`), and uses this same program as its own helper: its `main`
    /// has to begin with [`crate::serve_if_asked`].
    pub fn find(folders: &[&Path]) -> Tools {
        let name = if cfg!(windows) { "pdfium.dll" } else if cfg!(target_os = "macos") { "libpdfium.dylib" } else { "libpdfium.so" };
        let pdfium = folders.iter().flat_map(|f| [f.join(name), f.join("lib").join(name), f.join("bin").join(name)]).find(|p| p.is_file());
        let helper = std::env::current_exe().ok().map(|p| vec![p.into_os_string(), crate::helper::ASKED.into()]);
        Tools::new(pdfium, helper)
    }

    pub(crate) fn patience(&self) -> Duration {
        Duration::from_secs(self.limits.seconds.max(1))
    }
}
