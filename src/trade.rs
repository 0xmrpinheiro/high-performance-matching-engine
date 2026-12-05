//! Trades produced by matching.

use crate::{Price, Qty, Side};

/// One fill between an incoming order (taker) and a resting order (maker).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Trade {
    /// Trade id, counting up from 1 for each book.
    pub trade_id: u64,
    /// Id of the resting order that was filled.
    pub maker_id: u64,
    /// Id of the incoming order.
    pub taker_id: u64,
    /// Side of the incoming order. The maker is on the other side.
    pub taker_side: Side,
    /// Trade price: always the resting order's price.
    pub price: Price,
    /// Quantity filled.
    pub qty: Qty,
    /// Quantity the maker still has open after this trade. Zero means the
    /// maker is filled and has left the book.
    pub maker_remaining: Qty,
    /// The incoming order's `timestamp`, copied unchanged.
    pub timestamp: u64,
}
