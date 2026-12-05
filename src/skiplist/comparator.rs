//! Price orderings for each side.

use crate::Price;

/// Sort order of a [`SkipList`](super::SkipList). The best price comes first.
pub trait Comparator {
    /// Returns `true` if `a` sorts before `b`.
    fn less_than(a: &Price, b: &Price) -> bool;
}

/// Bid order: highest price first.
pub struct BuyComparator;

impl Comparator for BuyComparator {
    fn less_than(a: &Price, b: &Price) -> bool {
        a > b
    }
}

/// Ask order: lowest price first.
pub struct SellComparator;

impl Comparator for SellComparator {
    fn less_than(a: &Price, b: &Price) -> bool {
        a < b
    }
}
