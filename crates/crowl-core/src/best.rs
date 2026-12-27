//! Keeping the best few of very many, one for each item, and how alike all were.

/// A passage that was found, and how good it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hit {
    pub chunk: u64,
    pub item: u32,
    pub score: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sums {
    pub count: f64,
    pub sum: f64,
    pub squares: f64,
}
impl Sums {
    /// `times`: it stands for so many.
    #[inline]
    pub fn see(&mut self, x: f64, times: f64) {
        self.count += times;
        self.sum += x * times;
        self.squares += x * x * times;
    }
    pub fn add(mut self, o: &Sums) -> Sums {
        self.count += o.count;
        self.sum += o.sum;
        self.squares += o.squares;
        self
    }
    pub fn without(&self, o: &Sums) -> Sums {
        Sums { count: (self.count - o.count).max(0.0), sum: self.sum - o.sum, squares: self.squares - o.squares }
    }
    pub fn mean(&self) -> f64 {
        self.sum / self.count.max(1.0)
    }
    pub fn deviation(&self) -> f64 {
        (self.squares / self.count.max(1.0) - self.mean().powi(2)).max(0.0).sqrt()
    }
}

/// The best passage of each of the best `k` items so far.
#[derive(Clone)]
pub struct Top {
    k: usize,
    /// Now and then more than one of an item, and more than `k`.
    hits: Vec<Hit>,
    /// What is no better than this is not among them.
    pub floor: f32,
}
impl Top {
    pub fn new(k: usize) -> Top {
        Top { k, hits: vec![], floor: f32::MIN }
    }
    #[inline]
    pub fn see(&mut self, h: Hit) {
        if h.score > self.floor {
            self.hits.push(h);
            if self.hits.len() >= self.k * 2 + 64 {
                self.cut();
            }
        }
    }
    /// Lets go of what is not among the best, so that `floor` is as high as it can be.
    pub fn cut(&mut self) {
        // the passages of a book and the moments of a film lie side by side: only one of them counts
        self.hits.sort_unstable_by(|a, b| a.item.cmp(&b.item).then(b.score.total_cmp(&a.score)).then(a.chunk.cmp(&b.chunk)));
        self.hits.dedup_by_key(|h| h.item);
        if self.hits.len() >= self.k {
            self.hits.select_nth_unstable_by(self.k - 1, |a, b| b.score.total_cmp(&a.score));
            self.hits.truncate(self.k);
            self.floor = self.hits.last().map_or(f32::MIN, |h| h.score);
        }
    }
    pub fn join(mut self, other: Top) -> Top {
        if self.hits.len() < other.hits.len() {
            return other.join(self);
        }
        if !other.hits.is_empty() {
            self.hits.extend(other.hits);
            self.cut();
        }
        self
    }
    /// How good the `n`th is, once there are so many.
    pub fn nth(&mut self, n: usize) -> Option<f32> {
        self.cut();
        let mut all: Vec<f32> = self.hits.iter().map(|h| h.score).collect();
        (all.len() >= n && n > 0).then(|| *all.select_nth_unstable_by(n - 1, |a, b| b.total_cmp(a)).1)
    }
    /// The best first.
    pub fn done(mut self) -> Vec<Hit> {
        self.cut();
        self.hits.sort_unstable_by(|a, b| b.score.total_cmp(&a.score).then(a.chunk.cmp(&b.chunk)));
        self.hits
    }
}
