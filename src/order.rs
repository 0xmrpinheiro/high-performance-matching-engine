//! Orders and how long they stay in the book.

use crate::Price;
use crate::Qty;
use crate::Side;

/// A limit order: buy or sell up to `qty` at `price` or better.
///
/// Submit it with [`OrderBook::submit`](crate::OrderBook::submit) (it rests
/// until filled or cancelled) or [`OrderBook::submit_with`](crate::OrderBook::submit_with)
/// and a [`TimeInForce`]. Resting orders returned by the book use the same type,
/// with `qty` set to the quantity still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    /// Caller-chosen order id. It must differ from the id of every order
    /// resting in the book. Reported as `taker_id` or `maker_id` in trades.
    pub id: u64,
    /// Buy or sell.
    pub side: Side,
    /// Limit price: the worst price this order accepts. Must not be zero.
    pub price: Price,
    /// Quantity. Must not be zero. In a resting order, this is the quantity
    /// still open.
    pub qty: Qty,
    /// Caller-chosen value, such as a time stamp, copied into the trades this
    /// order takes part in as taker. The book never reads it: priority at a
    /// price is the order in which orders reached the book.
    pub timestamp: u64,
    /// Who placed the order, for self-trade prevention. Two orders with the
    /// same owner never trade with each other: the book's
    /// [`SelfTradePrevention`](crate::SelfTradePrevention) rule decides what
    /// happens instead. An order without an owner (`None`) is never checked.
    pub owner: Option<u64>,
}

/// A market order: buy or sell up to `qty` at whatever prices the book offers.
///
/// It takes the best prices first. Whatever the book cannot fill is cancelled,
/// never rested. Submit it with [`OrderBook::submit_market`](crate::OrderBook::submit_market).
///
/// ```
/// use high_performance_matching_engine::{MarketOrder, OrderBook, Side};
///
/// let mut book = OrderBook::new();
/// let order = MarketOrder {
///     id: 1,
///     side: Side::Sell,
///     qty: "2".parse().unwrap(),
///     timestamp: 0,
///     owner: None,
/// };
/// // An empty book fills nothing: all of it is cancelled.
/// assert_eq!(book.submit_market(order).unwrap().cancelled, order.qty);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarketOrder {
    /// Caller-chosen order id. It must differ from the id of every order
    /// resting in the book. Reported as `taker_id` in trades.
    pub id: u64,
    /// Buy or sell.
    pub side: Side,
    /// Quantity. Must not be zero.
    pub qty: Qty,
    /// Caller-chosen value copied into the trades. The book never reads it.
    pub timestamp: u64,
    /// Who placed the order, for self-trade prevention, as in
    /// [`Order::owner`]. `None` is never checked.
    pub owner: Option<u64>,
}

/// What a limit order does with the part it cannot fill at once.
///
/// Used with [`OrderBook::submit_with`](crate::OrderBook::submit_with).
/// [`OrderBook::submit`](crate::OrderBook::submit) is the same as
/// `GoodTillCancel`.
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Side, TimeInForce};
///
/// let mut book = OrderBook::new();
/// let order = Order {
///     id: 1,
///     side: Side::Buy,
///     price: "100".parse().unwrap(),
///     qty: "1".parse().unwrap(),
///     timestamp: 0,
///     owner: None,
/// };
/// // Nothing to trade with: an immediate-or-cancel order is cancelled whole.
/// let result = book.submit_with(order, TimeInForce::ImmediateOrCancel).unwrap();
/// assert_eq!(result.cancelled, order.qty);
/// assert!(book.is_empty());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TimeInForce {
    /// Trade what it can, then rest the rest until it is filled or cancelled.
    GoodTillCancel,
    /// Trade what it can, then cancel the rest. Never rests.
    ImmediateOrCancel,
    /// Trade the whole quantity at once, or nothing: if the book cannot fill
    /// all of it within the limit price, cancel all of it. Never rests.
    FillOrKill,
    /// Rest the whole quantity without trading. If any part would trade on
    /// arrival, cancel all of it instead. A post-only order is always a maker.
    PostOnly,
}
