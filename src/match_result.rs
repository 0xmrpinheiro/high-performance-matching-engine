//! Result of submitting an order.

#[cfg(doc)]
use crate::SelfTradePrevention;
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
    /// post-only order that could not follow its rule, or what was left of an
    /// order stopped by self-trade prevention. Zero otherwise.
    pub cancelled: Qty,
    /// The part of `cancelled` that self-trade prevention cancelled: what was
    /// left of the order when it reached a resting order of its owner, under
    /// [`SelfTradePrevention::CancelTaker`] or
    /// [`SelfTradePrevention::CancelBoth`]. Zero otherwise.
    pub self_trade_cancelled: Qty,
    /// Resting orders of the same owner that self-trade prevention cancelled
    /// instead of trading with them, under [`SelfTradePrevention::CancelMaker`]
    /// or [`SelfTradePrevention::CancelBoth`], in the order the incoming order
    /// reached them. Each has the open quantity it had. They are no longer in
    /// the book. Empty otherwise.
    pub cancelled_makers: Vec<Order>,
}

impl MatchResult {
    /// Total quantity of all trades.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Qty, Side};
    ///
    /// let mut book = OrderBook::new();
    /// let mut order = Order {
    ///     id: 1,
    ///     side: Side::Sell,
    ///     price: "100".parse().unwrap(),
    ///     qty: "2".parse().unwrap(),
    ///     timestamp: 0,
    ///     owner: None,
    /// };
    /// book.submit(order).unwrap();
    ///
    /// order.id = 2;
    /// order.side = Side::Buy;
    /// order.qty = "5".parse().unwrap();
    /// let result = book.submit(order).unwrap();
    /// // 2 traded and 3 rest: the parts add up to the 5 submitted.
    /// assert_eq!(result.filled(), "2".parse::<Qty>().unwrap());
    /// assert_eq!(result.resting.unwrap().qty, "3".parse().unwrap());
    /// assert_eq!(result.cancelled, Qty::new(0));
    /// ```
    pub fn filled(&self) -> Qty {
        Qty::new(self.trades.iter().map(|trade| trade.qty.inner()).sum())
    }
}
