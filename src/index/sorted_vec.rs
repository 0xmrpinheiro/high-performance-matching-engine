//! Price levels in a sorted `Vec`, best level at the end.

use super::LevelIndex;
use crate::limit_level::LimitLevel;
use crate::Price;

/// Levels in two parallel vectors sorted by descending key, so the best level
/// is last: taking it is a `pop`, and new levels near the best price move few
/// elements. Lookups are a binary search over the dense key vector.
#[derive(Default)]
pub struct SortedVecIndex {
    keys: Vec<u64>,
    levels: Vec<LimitLevel>,
}

impl SortedVecIndex {
    fn search(&self, key: u64) -> Result<usize, usize> {
        self.keys.binary_search_by(|probe| key.cmp(probe))
    }
}

impl LevelIndex for SortedVecIndex {
    fn len(&self) -> usize {
        self.levels.len()
    }

    fn first(&self) -> Option<&LimitLevel> {
        self.levels.last()
    }

    fn first_mut(&mut self) -> Option<&mut LimitLevel> {
        self.levels.last_mut()
    }

    fn pop_first(&mut self) -> Option<LimitLevel> {
        self.keys.pop();
        self.levels.pop()
    }

    fn get_mut(&mut self, key: u64) -> Option<&mut LimitLevel> {
        let i = self.search(key).ok()?;
        Some(&mut self.levels[i])
    }

    fn get_or_insert(&mut self, key: u64, price: Price) -> &mut LimitLevel {
        let i = match self.search(key) {
            Ok(i) => i,
            Err(i) => {
                self.keys.insert(i, key);
                self.levels.insert(i, LimitLevel::new(price));
                i
            }
        };
        &mut self.levels[i]
    }

    fn remove(&mut self, key: u64) -> Option<LimitLevel> {
        let i = self.search(key).ok()?;
        self.keys.remove(i);
        Some(self.levels.remove(i))
    }

    fn for_each_while(&self, mut f: impl FnMut(&LimitLevel) -> bool) {
        for level in self.levels.iter().rev() {
            if !f(level) {
                break;
            }
        }
    }
}
