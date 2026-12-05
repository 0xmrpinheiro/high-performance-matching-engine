//! Ordered indexes of price levels, one per side of the book.
//!
//! Every index is keyed by a `u64` sort key in which a smaller key is a better
//! price: the ask price itself, or the bitwise complement of the bid price. So
//! "first" always means "best", on both sides, for every index.
//!
//! Three indexes exist only for the storage experiment in `BENCHMARKS.md`. The
//! one that loses is deleted after the experiment.

// Only the skip list is used without the experiment feature.
#![cfg_attr(not(feature = "index-experiment"), allow(dead_code, unused_imports))]

mod btree;
mod skip_list;
mod sorted_vec;

pub use btree::BTreeIndex;
pub use skip_list::SkipListIndex;
pub use sorted_vec::SortedVecIndex;

use crate::limit_level::LimitLevel;
use crate::{Price, Side};

/// Sort key of `price` on `side`: smaller is better.
pub(crate) fn key(side: Side, price: Price) -> u64 {
    match side {
        Side::Buy => !price.inner(),
        Side::Sell => price.inner(),
    }
}

/// An ordered map from sort key to price level, best level first.
///
/// The trait is public only so a hidden, feature-gated module can name the
/// book types for the benchmark. It is not reachable from outside the crate.
pub trait LevelIndex: Default {
    /// Number of levels.
    fn len(&self) -> usize;
    /// The best level.
    fn first(&self) -> Option<&LimitLevel>;
    /// The best level, mutably.
    fn first_mut(&mut self) -> Option<&mut LimitLevel>;
    /// Removes and returns the best level.
    fn pop_first(&mut self) -> Option<LimitLevel>;
    /// The level with this key, mutably.
    fn get_mut(&mut self, key: u64) -> Option<&mut LimitLevel>;
    /// The level with this key, creating an empty level at `price` if absent.
    fn get_or_insert(&mut self, key: u64, price: Price) -> &mut LimitLevel;
    /// Removes and returns the level with this key.
    fn remove(&mut self, key: u64) -> Option<LimitLevel>;
    /// Calls `f` on each level, best first, until it returns `false`.
    fn for_each_while(&self, f: impl FnMut(&LimitLevel) -> bool);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Order, Qty};

    /// Small deterministic generator for the tests below.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    fn levels<I: LevelIndex>(index: &I) -> Vec<(u64, usize)> {
        let mut out = Vec::new();
        index.for_each_while(|level| {
            out.push((level.price.inner(), level.orders.len()));
            true
        });
        out
    }

    /// Applies the same random operations to all three indexes and to a
    /// `std::collections::BTreeMap` of counts, and compares them after each step.
    fn run(side: Side, seed: u64) {
        let mut rng = Rng(seed);
        let mut skip = SkipListIndex::default();
        let mut tree = BTreeIndex::default();
        let mut vec = SortedVecIndex::default();
        let mut expected = std::collections::BTreeMap::<u64, (u64, usize)>::new();
        for step in 0..4000u64 {
            let price = Price::new(1 + rng.next() % 300);
            let k = key(side, price);
            match rng.next() % 6 {
                0..=2 => {
                    let order = Order {
                        id: step,
                        side,
                        price,
                        qty: Qty::new(1),
                        timestamp: 0,
                    };
                    skip.get_or_insert(k, price).push_order(order);
                    tree.get_or_insert(k, price).push_order(order);
                    vec.get_or_insert(k, price).push_order(order);
                    expected.entry(k).or_insert((price.inner(), 0)).1 += 1;
                }
                3 => {
                    let removed = expected.remove(&k).map(|(_, n)| n);
                    for got in [skip.remove(k), tree.remove(k), vec.remove(k)] {
                        assert_eq!(got.map(|l| l.orders.len()), removed);
                    }
                }
                4 => {
                    let popped = expected.pop_first().map(|(_, v)| v);
                    for got in [skip.pop_first(), tree.pop_first(), vec.pop_first()] {
                        assert_eq!(got.map(|l| (l.price.inner(), l.orders.len())), popped);
                    }
                }
                _ => {
                    let want = expected.get(&k).map(|v| v.1);
                    assert_eq!(skip.get_mut(k).map(|l| l.orders.len()), want);
                    assert_eq!(tree.get_mut(k).map(|l| l.orders.len()), want);
                    assert_eq!(vec.get_mut(k).map(|l| l.orders.len()), want);
                }
            }
            let want: Vec<_> = expected.values().copied().collect();
            assert_eq!(levels(&skip), want);
            assert_eq!(levels(&tree), want);
            assert_eq!(levels(&vec), want);
            for len in [skip.len(), tree.len(), vec.len()] {
                assert_eq!(len, want.len());
            }
            let first = want.first().map(|v| v.0);
            assert_eq!(skip.first().map(|l| l.price.inner()), first);
            assert_eq!(tree.first_mut().map(|l| l.price.inner()), first);
            assert_eq!(vec.first().map(|l| l.price.inner()), first);
        }
    }

    #[test]
    fn indexes_agree_on_asks() {
        run(Side::Sell, 0x9E37_79B9_7F4A_7C15);
    }

    #[test]
    fn indexes_agree_on_bids() {
        run(Side::Buy, 0x2545_F491_4F6C_DD1D);
    }

    #[test]
    fn bid_keys_put_the_highest_price_first() {
        assert!(key(Side::Buy, Price::new(200)) < key(Side::Buy, Price::new(100)));
        assert!(key(Side::Sell, Price::new(100)) < key(Side::Sell, Price::new(200)));
    }
}
