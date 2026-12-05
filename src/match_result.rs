//! Result of submitting an order.

use crate::Order;
use crate::Trade;

/// What happened to one order passed to [`OrderBook::submit`](crate::OrderBook::submit).
#[derive(Debug, Clone, Default)]
pub struct MatchResult {
    /// Trades made, in the order they happened.
    pub trades: Vec<Trade>,
    /// The unfilled part of the order, now resting in the book, or `None` if it
    /// filled completely.
    pub resting: Option<Order>,
}
