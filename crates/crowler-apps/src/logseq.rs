//! Logseq's graphs: folders of Markdown, read by a recipe. Which folders they are is known only from the names of the
//! files that Logseq keeps about them ("logseq_local_++Users++me++notes.transit", on Windows
//! "logseq_local_C+3A+++Users++me++notes.transit"), which a recipe cannot say.

use std::path::PathBuf;

use anyhow::Result;
use crowler_core::config::AppSource;
use crowler_core::source::{Access, Done, Reader, Sink};

use crate::here::Here;
use crate::recipe::{App, Recipe};

pub struct Logseq {
    pub here: Here,
}

const RECIPE: &str = r#"
id = "logseq"
name = "Logseq"
about = "Pages and journals of your graphs (those kept as files, not the newer database graphs)"
[files]
use = "all"
macos = ["~/.logseq/none"]
windows = ["~/.logseq/none"]
linux = ["~/.logseq/none"]
[[read]]
from = "files"
kind = "note"
match = ["*.md", "*.org"]
skip = [".*", "logseq", "bak"]
text_is = "markdown"
open = "logseq://graph/{folder}?page={title}"
"#;

impl Logseq {
    fn folders(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = self
            .here
            .find("~/.logseq/graphs/*.transit")
            .iter()
            .filter_map(|f| {
                let name = f.file_stem()?.to_string_lossy().into_owned();
                let path = name.strip_prefix("logseq_local_")?.replace("+3A+", ":").replace("++", "/");
                Some(PathBuf::from(percent_encoding::percent_decode_str(&path).decode_utf8_lossy().into_owned()))
            })
            // a made-up home never leads outside itself
            .filter(|p| p.is_dir() && (!self.here.made_up || p.starts_with(&self.here.home)))
            .collect();
        all.dedup();
        all
    }

    fn app(&self) -> Result<App> {
        let mut recipe = Recipe::parse(RECIPE)?;
        recipe.files.set(self.folders().iter().map(|p| glob::Pattern::escape(&p.to_string_lossy())).collect());
        Ok(App { recipe, here: self.here.clone() })
    }
}

impl Reader for Logseq {
    fn id(&self) -> &str {
        "logseq"
    }
    fn name(&self) -> &str {
        "Logseq"
    }
    fn about(&self) -> &str {
        "Pages and journals of your graphs (those kept as files, not the newer database graphs)"
    }
    fn access(&self) -> Access {
        if self.folders().is_empty() { Access::Absent } else { Access::Ready }
    }
    fn watch(&self) -> Vec<PathBuf> {
        self.folders()
    }
    fn read(&self, how: &AppSource, out: &mut dyn Sink) -> Result<Done> {
        self.app()?.read(how, out)
    }
}
