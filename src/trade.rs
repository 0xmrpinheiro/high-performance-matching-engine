//! Trades produced by matching.

use crate::{Price, Qty, Side};

/// One fill between an incoming order (taker) and a resting order (maker).
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Qty, Side};
///
/// let mut book = OrderBook::new();
/// let mut order = Order {
///     id: 1,
///     side: Side::Sell,
///     price: "100".parse().unwrap(),
///     qty: "3".parse().unwrap(),
///     timestamp: 0,
///     owner: None,
/// };
/// book.submit(order).unwrap();
/// order.id = 2;
/// order.side = Side::Buy;
/// order.qty = "1".parse().unwrap();
/// order.timestamp = 77;
///
/// let trade = book.submit(order).unwrap().trades[0];
/// assert_eq!((trade.maker_id, trade.taker_id), (1, 2));
/// assert_eq!(trade.taker_side, Side::Buy);
/// assert_eq!(trade.maker_remaining, "2".parse::<Qty>().unwrap());
/// assert_eq!(trade.timestamp, 77);
/// ```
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
