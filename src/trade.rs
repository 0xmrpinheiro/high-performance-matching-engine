//! Trades produced by matching.

use crate::Price;
use crate::Qty;

/// One fill between an incoming order (taker) and a resting order (maker).
#[derive(Debug, Clone)]
pub struct Trade {
    /// Trade id, counting up from 1 for each book.
    pub trade_id: u64,
    /// Id of the resting order that was filled.
    pub maker_id: u64,
    /// Id of the incoming order.
    pub taker_id: u64,
    /// Trade price: always the resting order's price.
    pub price: Price,
    /// Quantity filled.
    pub qty: Qty,
    /// The incoming order's time stamp.
    pub timestamp: u64,
}
