//! How the parts of the word index become fewer. Each time something is written a small part is added. Many small ones
//! make one larger one, step by step, so that each passage is written again only a few times, however many there are. And
//! no part becomes so large that writing it again takes very long or much room.

use std::path::{Path, PathBuf};

use tantivy::SegmentMeta;
use tantivy::index::SegmentId;
use tantivy::indexer::{LogMergePolicy, MergeCandidate, MergePolicy};

/// So many of about the same size become one.
const TOGETHER: usize = 8;
/// A part of so many passages is not too large, and neither is one with this share of all: a search looks into each part.
const LARGE: u64 = 10_000_000;
const SHARE: u64 = 32;

fn there(p: &SegmentMeta) -> u64 {
    p.num_docs() as u64
}
fn largest(parts: &[SegmentMeta]) -> u64 {
    (parts.iter().map(there).sum::<u64>() / SHARE).max(LARGE)
}

/// Whether the disk has room for these parts once more, as one.
pub fn fits(dir: &Path, parts: &[SegmentId]) -> bool {
    let names: Vec<String> = parts.iter().map(SegmentId::uuid_string).collect();
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.file_name().to_str().is_some_and(|f| names.iter().any(|n| f.starts_with(n))));
    crate::fits(dir, files.filter_map(|f| Some(f.metadata().ok()?.len())).sum())
}

/// While much is written into this folder.
#[derive(Debug)]
pub struct Steps(pub PathBuf);
impl MergePolicy for Steps {
    fn compute_merge_candidates(&self, parts: &[SegmentMeta]) -> Vec<MergeCandidate> {
        let mut steps = LogMergePolicy::default();
        steps.set_min_num_segments(TOGETHER);
        steps.set_max_docs_before_merge(largest(parts) as usize / TOGETHER);
        let mut all = steps.compute_merge_candidates(parts);
        all.retain(|c| fits(&self.0, &c.0));
        all
    }
}

/// When there is time: those that should become one, from the smallest on, where that saves enough.
pub fn worth_it(parts: &[SegmentMeta]) -> Vec<Vec<SegmentId>> {
    let (mut parts, largest) = (parts.to_vec(), largest(parts));
    parts.sort_by_key(there);
    let mut together: Vec<Vec<SegmentMeta>> = vec![];
    let mut sum = 0;
    for p in parts {
        sum += there(&p);
        if together.is_empty() || sum > largest {
            sum = there(&p);
            together.push(vec![]);
        }
        together.last_mut().into_iter().for_each(|t| t.push(p.clone()));
    }
    let worth = |t: &Vec<SegmentMeta>| {
        let (all, most, gone) = t.iter().fold((0, 0, 0), |(a, m, g), p| (a + p.max_doc() as u64, m.max(p.max_doc() as u64), g + p.num_deleted_docs() as u64));
        all > 0 && (all - most + gone) * 10 >= all
    };
    together.into_iter().filter(worth).map(|t| t.iter().map(SegmentMeta::id).collect()).collect()
}
