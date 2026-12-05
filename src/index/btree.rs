//! Price levels in a `std::collections::BTreeMap`.

use std::collections::BTreeMap;

use super::LevelIndex;
use crate::limit_level::LimitLevel;
use crate::Price;

/// Levels in a B-tree keyed by sort key.
#[derive(Default)]
pub struct BTreeIndex {
    levels: BTreeMap<u64, LimitLevel>,
}

impl LevelIndex for BTreeIndex {
    fn len(&self) -> usize {
        self.levels.len()
    }

    fn first(&self) -> Option<&LimitLevel> {
        self.levels.first_key_value().map(|(_, level)| level)
    }

    fn first_mut(&mut self) -> Option<&mut LimitLevel> {
        self.levels.first_entry().map(|entry| entry.into_mut())
    }

    fn pop_first(&mut self) -> Option<LimitLevel> {
        self.levels.pop_first().map(|(_, level)| level)
    }

    fn get_mut(&mut self, key: u64) -> Option<&mut LimitLevel> {
        self.levels.get_mut(&key)
    }

    fn get_or_insert(&mut self, key: u64, price: Price) -> &mut LimitLevel {
        self.levels
            .entry(key)
            .or_insert_with(|| LimitLevel::new(price))
    }

    fn remove(&mut self, key: u64) -> Option<LimitLevel> {
        self.levels.remove(&key)
    }

    fn for_each_while(&self, mut f: impl FnMut(&LimitLevel) -> bool) {
        for level in self.levels.values() {
            if !f(level) {
                break;
            }
        }
    }
}
