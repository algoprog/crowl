//! Takes many items out of the word index with one order. With one for each, the library would keep more than a
//! kilobyte for every item, for as long as it puts large parts together, and look each up in every part.

use std::sync::Arc;

use tantivy::query::{ConstScorer, EnableScoring, Explanation, Query, Scorer, Weight};
use tantivy::schema::{Field, IndexRecordOption};
use tantivy::{DocId, DocSet, Score, SegmentReader, TERMINATED, Term};

/// All passages of some items.
#[derive(Clone, Debug)]
pub struct OfItems {
    field: Field,
    /// In order.
    items: Arc<[u32]>,
}
impl OfItems {
    pub fn new(field: Field, mut items: Vec<u32>) -> OfItems {
        items.sort_unstable();
        OfItems { field, items: items.into() }
    }
}
impl Query for OfItems {
    fn weight(&self, _: EnableScoring) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}
impl Weight for OfItems {
    fn scorer(&self, part: &SegmentReader, _: Score) -> tantivy::Result<Box<dyn Scorer>> {
        // most parts hold older items, or newer ones
        let all = part.fast_fields().u64(part.schema().get_field_name(self.field))?;
        let from = self.items.partition_point(|i| (*i as u64) < all.min_value());
        let to = self.items.partition_point(|i| *i as u64 <= all.max_value());
        let mut docs = vec![];
        if from < to {
            let lists = part.inverted_index(self.field)?;
            for i in &self.items[from..to] {
                if let Some(mut l) = lists.read_postings(&Term::from_field_u64(self.field, *i as u64), IndexRecordOption::Basic)? {
                    while l.doc() != TERMINATED {
                        docs.push(l.doc());
                        l.advance();
                    }
                }
            }
            docs.sort_unstable();
        }
        Ok(Box::new(ConstScorer::new(There { docs, at: 0 }, 1.0)))
    }
    fn explain(&self, _: &SegmentReader, _: DocId) -> tantivy::Result<Explanation> {
        Ok(Explanation::new("of these items", 1.0))
    }
}

struct There {
    docs: Vec<DocId>,
    at: usize,
}
impl DocSet for There {
    fn advance(&mut self) -> DocId {
        self.at += 1;
        self.doc()
    }
    fn doc(&self) -> DocId {
        self.docs.get(self.at).copied().unwrap_or(TERMINATED)
    }
    fn size_hint(&self) -> u32 {
        self.docs.len() as u32
    }
}
