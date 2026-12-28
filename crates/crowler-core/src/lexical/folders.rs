//! The folders that things are in. The marks have a list for each, at every level, with all that is in it and below: so a
//! folder is looked in as quickly as a collection, and which there are is read from the names of these lists alone. Those
//! of a folder stand side by side, and what is below one of them is passed over with one step.

use std::collections::BTreeMap;

use anyhow::Result;
use rayon::prelude::*;
use tantivy::postings::TermInfo;
use tantivy::schema::IndexRecordOption;

use super::add::{Part, Ready};
use super::marks::FOLDER;
use crate::collections::folders;

/// Of a folder with more of them right in it, the others are not told of.
const MOST: usize = 20_000;

/// The mark of what is in a folder, which is named as `collections::folder` does it.
pub fn mark(folder: &str) -> String {
    format!("{FOLDER}{}", super::marks::in_one_line(folder))
}

impl Ready {
    /// Whether there is something in this folder.
    pub fn has_folder(&self, folder: &str) -> bool {
        let mark = mark(folder);
        self.parts().iter().any(|p| matches!(p.marks().terms().get(&mark), Ok(Some(_))))
    }
    /// The folders right in this one, or the outermost of all files, with how much is in each: about so much, since what
    /// was taken out a moment ago may still count.
    pub fn folders(&self, of: &str) -> Result<BTreeMap<String, u64>> {
        let start = mark(of);
        let here = |p: &Part| -> Result<Vec<(String, u64)>> {
            let (mut all, mut from) = (vec![], start.clone());
            while all.len() < MOST {
                let mut next = p.marks().terms().range().gt(&from).into_stream()?;
                let Some(name) = next.advance().then(|| String::from_utf8_lossy(next.key()).into_owned()).filter(|n| n.starts_with(&start)) else { break };
                // what is on the web is no file
                if of.is_empty() && name[1..].starts_with("http") {
                    from = format!("{FOLDER}httpt");
                    continue;
                }
                // the first name that comes is the folder's own, whatever is below it
                let Some(own) = folders(&name[1..]).find(|f| f.len() > of.len()) else { break };
                all.push((own.to_string(), next.value().doc_freq as u64));
                // no name that goes on from this one's is as high as that
                from = format!("{FOLDER}{own}{}", char::MAX);
            }
            Ok(all)
        };
        let mut all = BTreeMap::new();
        for (name, n) in self.parts().par_iter().map(here).collect::<Result<Vec<_>>>()?.into_iter().flatten() {
            *all.entry(name).or_default() += n;
        }
        Ok(all)
    }
    /// How many things there are in a folder of which `may` says yes.
    pub fn in_folder(&self, folder: &str, may: &(dyn Fn(u32) -> bool + Sync)) -> Result<usize> {
        let mark = mark(folder);
        let here = |p: &Part| -> Result<usize> {
            let at: Option<TermInfo> = p.marks().terms().get(&mark)?;
            let Some(at) = at else { return Ok(0) };
            let mut blocks = p.marks().read_block_postings_from_terminfo(&at, IndexRecordOption::Basic)?;
            let mut n = 0;
            while !blocks.docs().is_empty() {
                // only the first passage of an item has marks
                n += blocks.docs().iter().filter(|d| p.item(**d).is_some_and(may)).count();
                blocks.advance();
            }
            Ok(n)
        };
        Ok(self.parts().par_iter().map(here).collect::<Result<Vec<_>>>()?.into_iter().sum())
    }
}
