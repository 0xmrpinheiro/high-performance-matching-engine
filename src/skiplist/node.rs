//! Skip list nodes.

use crate::limit_level::LimitLevel;
use crate::Price;

/// One price level in a [`SkipList`](super::SkipList).
pub struct Node {
    /// Highest link level of this node.
    pub level: usize,
    /// Next node at each link level, or null.
    pub forward: Vec<*mut Node>,
    /// Orders resting at this price.
    pub limit_level: LimitLevel,
    /// Price of this level.
    pub price: Price,
}

impl Node {
    /// Creates an unlinked node with `level + 1` null links.
    pub fn new(level: usize, limit_level: LimitLevel, price: Price) -> Self {
        let forward = vec![std::ptr::null_mut(); level + 1];
        Self {
            level,
            forward,
            limit_level,
            price,
        }
    }
}
