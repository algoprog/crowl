//! A set of items, such as those that a filter lets through. It stays small however many there are: of each zone of
//! neighbours it keeps the low parts of their numbers, or a bit for each neighbour where that takes less.

use crate::facts::ZONE;

/// So many numbers of 16 bits have a bit for each item of a zone. A zone with as many items or more is kept like that.
const BITS: usize = ZONE / 16;
type Bits = [u16; BITS];

#[derive(Clone, Debug, Default)]
pub struct Items {
    /// The first zone, and for each from there on where it begins in `low`. The last one says where all end.
    first: usize,
    starts: Vec<u32>,
    low: Vec<u16>,
    len: usize,
}

impl Items {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// The zones that may have some.
    pub fn zones(&self) -> std::ops::Range<usize> {
        self.first..self.first + self.starts.len().saturating_sub(1)
    }
    pub fn some_in(&self, zone: usize) -> bool {
        !self.of(zone).is_empty()
    }
    /// How many of a zone.
    pub fn count(&self, zone: usize) -> usize {
        counted(self.of(zone))
    }
    pub fn has(&self, item: u32) -> bool {
        let (here, i) = (self.of(item as usize / ZONE), item as usize % ZONE);
        if here.len() == BITS { here[i / 16] >> (i % 16) & 1 == 1 } else { here.binary_search(&(i as u16)).is_ok() }
    }
    /// Those of a zone, in order.
    pub fn each(&self, zone: usize) -> impl Iterator<Item = u32> + '_ {
        let (here, from) = (self.of(zone), (zone * ZONE) as u32);
        let bits = here.len() == BITS;
        (0..if bits { ZONE } else { here.len() }).filter_map(move |i| if bits { (here[i / 16] >> (i % 16) & 1 == 1).then_some(from + i as u32) } else { Some(from + here[i] as u32) })
    }
    /// All of them, in order.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.zones().flat_map(|z| self.each(z))
    }
    /// Those in one of the two, or in both.
    pub fn or(&self, other: &Items) -> Items {
        if self.is_empty() || other.is_empty() {
            return if self.is_empty() { other.clone() } else { self.clone() };
        }
        let mut all = Items::default();
        for z in self.first.min(other.first)..self.zones().end.max(other.zones().end) {
            match (self.of(z), other.of(z)) {
                (a, []) => all.push(z, a),
                ([], b) => all.push(z, b),
                (a, b) => all.push_bits(z, &std::array::from_fn(|i| bits(a)[i] | bits(b)[i])),
            }
        }
        all
    }
    /// Those in both.
    pub fn and(&self, other: &Items) -> Items {
        let mut all = Items::default();
        for z in self.first.max(other.first)..self.zones().end.min(other.zones().end) {
            let (a, b) = (self.of(z), other.of(z));
            if !a.is_empty() && !b.is_empty() {
                let (a, b) = (bits(a), bits(b));
                all.push_bits(z, &std::array::from_fn(|i| a[i] & b[i]));
            }
        }
        all
    }
    /// What it takes in memory.
    pub fn room(&self) -> usize {
        self.starts.len() * 4 + self.low.len() * 2
    }

    fn of(&self, zone: usize) -> &[u16] {
        match zone.checked_sub(self.first).and_then(|z| self.starts.get(z..z + 2)) {
            Some(&[from, to]) => &self.low[from as usize..to as usize],
            _ => &[],
        }
    }
    /// Adds a zone after all others.
    fn push(&mut self, zone: usize, here: &[u16]) {
        if here.is_empty() {
            return;
        }
        if self.starts.is_empty() {
            self.first = zone;
            self.starts.push(0);
        }
        // those between have none
        self.starts.resize(zone - self.first + 1, self.low.len() as u32);
        self.low.extend_from_slice(here);
        self.starts.push(self.low.len() as u32);
        self.len += counted(here);
    }
    fn push_bits(&mut self, zone: usize, all: &Bits) {
        if counted(all) >= BITS {
            return self.push(zone, all);
        }
        let mut low = [0; BITS];
        let mut n = 0;
        for i in (0..ZONE).filter(|i| all[i / 16] >> (i % 16) & 1 == 1) {
            low[n] = i as u16;
            n += 1;
        }
        self.push(zone, &low[..n]);
    }
}

fn counted(here: &[u16]) -> usize {
    if here.len() == BITS { here.iter().map(|b| b.count_ones() as usize).sum() } else { here.len() }
}
fn bits(here: &[u16]) -> Bits {
    here.try_into().unwrap_or_else(|_| {
        let mut all = [0; BITS];
        here.iter().for_each(|i| all[*i as usize / 16] |= 1 << (i % 16));
        all
    })
}

impl FromIterator<u32> for Items {
    fn from_iter<T: IntoIterator<Item = u32>>(all: T) -> Items {
        let mut all: Vec<u32> = all.into_iter().collect();
        all.sort_unstable();
        all.dedup();
        let mut s = Items::default();
        let mut low: Vec<u16> = Vec::with_capacity(ZONE);
        for here in all.chunk_by(|a, b| *a as usize / ZONE == *b as usize / ZONE) {
            low.clear();
            low.extend(here.iter().map(|i| (*i as usize % ZONE) as u16));
            let zone = here[0] as usize / ZONE;
            if low.len() < BITS {
                s.push(zone, &low);
            } else {
                let mut all = [0; BITS];
                low.iter().for_each(|i| all[*i as usize / 16] |= 1 << (i % 16));
                s.push(zone, &all);
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn holds_what_was_put_in() {
        // zones with few, with just as many as decide, with nearly all, and with none
        let few = |seed: u64| (0..3000u64).map(move |i| (crate::model::hash64(&[&format!("{seed} {i}")]) % 300_000 + 5000) as u32);
        let (a, b): (BTreeSet<u32>, BTreeSet<u32>) = (few(1).chain(0..63).chain(2048..2112).chain(40_000..45_000).collect(), few(2).chain(42_000..42_010).chain(44_000..47_000).chain([900_000, u32::MAX]).collect());
        let (x, y): (Items, Items) = (a.iter().rev().copied().chain([7, 7]).collect(), b.iter().copied().collect());
        for (is, set) in [(&x, &a), (&y, &b), (&x.or(&y), &(&a | &b)), (&y.or(&x), &(&a | &b)), (&x.and(&y), &(&a & &b)), (&y.and(&x), &(&a & &b))] {
            assert!(is.iter().eq(set.iter().copied()) && is.len() == set.len());
            assert!((0..310_000).chain([899_999, 900_000, u32::MAX - 1, u32::MAX]).all(|i| is.has(i) == set.contains(&i)));
            assert!((0..400).all(|z| is.some_in(z) == is.each(z).next().is_some()));
        }
        let none = Items::default();
        assert!(none.is_empty() && !none.has(0) && none.iter().next().is_none() && x.and(&none).is_empty() && none.or(&x).iter().eq(x.iter()));
        // a tenth of what a number for each takes
        assert!((0..1_000_000).collect::<Items>().room() < 140_000);
    }
}
