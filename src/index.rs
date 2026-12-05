//! The ordered index of price levels for one side of the book.
//!
//! The storage experiment in `BENCHMARKS.md` picked a `BTreeMap` over the
//! original skip list and a sorted `Vec`. The sorted `Vec` was faster on mixed
//! flow, but not by the margin the experiment's rule asks for.

use std::collections::BTreeMap;

use crate::limit_level::LimitLevel;
use crate::{Price, Side};

/// Sort key of `price` on `side`: a smaller key is a better price. Asks use the
/// price itself and bids its bitwise complement, so on both sides the first
/// level in key order is the best one.
pub(crate) fn key(side: Side, price: Price) -> u64 {
    match side {
        Side::Buy => !price.inner(),
        Side::Sell => price.inner(),
    }
}

/// The price levels of one side, best price first.
#[derive(Debug, Default)]
pub(crate) struct Levels {
    levels: BTreeMap<u64, LimitLevel>,
}

impl Levels {
    pub(crate) fn len(&self) -> usize {
        self.levels.len()
    }

    /// The best level.
    pub(crate) fn first(&self) -> Option<&LimitLevel> {
        self.levels.first_key_value().map(|(_, level)| level)
    }

    /// The best level, mutably.
    pub(crate) fn first_mut(&mut self) -> Option<&mut LimitLevel> {
        self.levels.first_entry().map(|entry| entry.into_mut())
    }

    /// Removes and returns the best level.
    pub(crate) fn pop_first(&mut self) -> Option<LimitLevel> {
        self.levels.pop_first().map(|(_, level)| level)
    }

    pub(crate) fn get(&self, key: u64) -> Option<&LimitLevel> {
        self.levels.get(&key)
    }

    pub(crate) fn get_mut(&mut self, key: u64) -> Option<&mut LimitLevel> {
        self.levels.get_mut(&key)
    }

    /// The level with this key, created empty at `price` if absent.
    pub(crate) fn get_or_insert(&mut self, key: u64, price: Price) -> &mut LimitLevel {
        self.levels
            .entry(key)
            .or_insert_with(|| LimitLevel::new(price))
    }

    pub(crate) fn remove(&mut self, key: u64) -> Option<LimitLevel> {
        self.levels.remove(&key)
    }

    /// All levels, best price first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &LimitLevel> {
        self.levels.values()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_level_comes_first_on_both_sides() {
        for (side, best) in [(Side::Buy, 300), (Side::Sell, 100)] {
            let mut levels = Levels::default();
            for price in [200, 100, 300] {
                let price = Price::new(price);
                levels.get_or_insert(key(side, price), price);
            }
            assert_eq!(levels.first().map(|l| l.price.inner()), Some(best));
            assert_eq!(levels.pop_first().map(|l| l.price.inner()), Some(best));
            assert_eq!(levels.len(), 2);
        }
    }

    #[test]
    fn extreme_prices_keep_their_order() {
        let low = Price::new(0);
        let high = Price::new(u64::MAX);
        assert!(key(Side::Buy, high) < key(Side::Buy, low));
        assert!(key(Side::Sell, low) < key(Side::Sell, high));
    }
}
