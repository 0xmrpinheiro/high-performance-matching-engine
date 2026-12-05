//! Order side.

/// Which side of the book an order is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// A bid: buys at the order price or lower.
    Buy,
    /// An ask: sells at the order price or higher.
    Sell,
}
