//! Result of submitting an order.

use crate::{Order, Qty, Trade};

/// What happened to one submitted order.
///
/// The parts always add up: the quantity of all `trades`, plus the quantity
/// of `resting`, plus `cancelled`, equals the quantity submitted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MatchResult {
    /// Trades made, in the order they happened.
    pub trades: Vec<Trade>,
    /// The unfilled part of the order, now resting in the book, or `None`.
    pub resting: Option<Order>,
    /// Quantity cancelled without trading or resting: the unfilled part of an
    /// immediate-or-cancel or market order, or all of a fill-or-kill or
    /// post-only order that could not follow its rule. Zero otherwise.
    pub cancelled: Qty,
}

impl MatchResult {
    /// Total quantity of all trades.
    pub fn filled(&self) -> Qty {
        Qty::new(self.trades.iter().map(|trade| trade.qty.inner()).sum())
    }
}
