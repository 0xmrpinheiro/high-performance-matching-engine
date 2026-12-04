//! Limit orders.

use crate::Price;
use crate::Qty;
use crate::Side;

/// A limit order to submit to an [`OrderBook`](crate::OrderBook).
///
/// The book does not check `id` or `timestamp`; it copies them into trades.
/// Duplicate ids are accepted.
#[derive(Debug, Clone, Copy)]
pub struct Order {
    /// Caller-chosen order id. Reported as `taker_id` or `maker_id` in trades.
    pub id: u64,
    /// Buy or sell.
    pub side: Side,
    /// Limit price: the worst price this order accepts.
    pub price: Price,
    /// Quantity. In a resting order, this is the quantity still open.
    pub qty: Qty,
    /// Caller-chosen time stamp. Copied into the trades this order takes part in as taker.
    pub timestamp: u64,
}
