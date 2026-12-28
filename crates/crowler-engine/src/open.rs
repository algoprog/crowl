//! Which files on the disk an assistant may have looked into: those that Crowler reads or would read, and those in the
//! folder it was started in, since the user works there with it. In both only what neither the user nor a `.gitignore`
//! leaves out, nothing hidden, and nothing that is closed to assistants.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use crowler_core::Kind;
use crowler_core::config::{self, real};
use crowler_files::{Asked, FilesReader, Stands, kind_of};

use crate::assistants::Closed;
use crate::collections::{SYSTEM, below_home};
use crate::engine::Engine;

pub struct Open<'a> {
    reader: FilesReader,
    /// The folder it was started in, when that is a project.
    here: Option<PathBuf>,
    closed: &'a Closed,
    asked: Asked,
}

/// A path for people.
pub fn short(p: &Path) -> String {
    config::short(&p.to_string_lossy())
}
/// Where a path leads that was typed: below `here` when it is no whole one.
pub fn placed(typed: &str, here: Option<&Path>) -> Option<PathBuf> {
    let at = config::expand(typed.trim());
    if at.is_absolute() { Some(at) } else { here.map(|h| h.join(at)) }
}

impl<'a> Open<'a> {
    pub fn to(e: &Engine, here: Option<&Path>, closed: &'a Closed) -> Open<'a> {
        let mut c = (*e.ix.config()).clone();
        let mut reader = FilesReader::of(c.clone(), e.tools.clone());
        let here = here.and_then(real).filter(|h| own_project(h) && !reader.skips(h));
        if let Some(h) = &here {
            c.files.folders.push(h.to_string_lossy().into_owned());
            reader = FilesReader::of(c, e.tools.clone());
        }
        Open { reader, here, closed, asked: Asked::default() }
    }

    /// The file or folder that an assistant names; the folder it works in when it names none. What cannot be had is said,
    /// with what can.
    pub fn place(&self, typed: &str) -> Result<PathBuf> {
        let closed = &self.closed.collections;
        let open = || {
            let all: Vec<String> = self.reader.folders(closed).into_iter().map(short).collect();
            let all = if all.is_empty() { "nothing now".into() } else { all.join(", ") };
            format!("It can look in {all}. The user can add more in Crowler's settings, under What is searched or Collections.")
        };
        let typed = placed(typed, self.here.as_deref()).ok_or_else(|| anyhow!("Say in `path` which folder to look in, by its whole path or one that begins with ~. {}", open()))?;
        let at = real(&typed);
        // the folder it is in, or would be in. Only of one that is open is it said that there is nothing
        let near = typed.ancestors().find_map(real).unwrap_or_default();
        let dir = if near.is_dir() { &near } else { near.parent().unwrap_or(&near) };
        match self.reader.stands(dir, closed) {
            Stands::Open => at.ok_or_else(|| anyhow!("There is no file or folder {}.", short(&typed))),
            Stands::Closed => bail!("The user keeps {} closed to assistants. They can open it in Crowler's settings, under Collections.", short(&typed)),
            Stands::Out if self.reader.folders(&[]).iter().any(|f| dir.starts_with(f)) => bail!("{} is left out of what Crowler reads, by the user's settings or by a .gitignore.", short(&typed)),
            Stands::Out => bail!("{} is not among the folders that Crowler reads. {}", short(&typed), open()),
        }
    }

    /// Whether a file may be looked into.
    pub fn may(&self, file: &Path) -> bool {
        let kind = file.file_name().map_or(Kind::File, |n| kind_of(&n.to_string_lossy()));
        !self.closed.groups.contains(&kind.group()) && self.reader.reads(file, &self.closed.collections, &self.asked)
    }
}

/// Whether this can be a project that somebody works on, and not a folder where a program keeps its own things, or one
/// that has all there is.
fn own_project(at: &Path) -> bool {
    let first = below_home(at).into_iter().next();
    first.is_some_and(|f| !f.starts_with('.') && !SYSTEM.contains(&&*f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_working_folder_is_a_project_of_the_user() {
        let home = config::home();
        for (at, is) in [("code/ferry", true), ("ferry", true), ("code/ferry/.claude/worktrees/tides", true), (".codex", false), (".ssh/keys", false), ("Library/Application Support/x", false), ("AppData/Local/x", false), ("", false)] {
            assert_eq!(own_project(&home.join(at)), is, "{at}");
        }
        assert!(!own_project(Path::new("/")) && !own_project(home.parent().unwrap()));
    }
}
