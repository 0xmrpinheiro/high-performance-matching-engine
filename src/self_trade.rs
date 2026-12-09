//! What the book does instead of letting an owner trade with itself.

/// What the book does when an incoming order reaches a resting order with the
/// same [`owner`](crate::Order::owner), instead of letting the two trade.
///
/// Each book has one rule, set with
/// [`OrderBook::with_self_trade_prevention`](crate::OrderBook::with_self_trade_prevention).
/// [`OrderBook::new`](crate::OrderBook::new) uses the default,
/// [`CancelTaker`](Self::CancelTaker). Orders without an owner are never
/// checked, and orders with different owners trade as usual.
///
/// The rule applies when the incoming order reaches the resting order: trades
/// it made before then stand.
///
/// - A post-only order never trades, so the rule never applies to it.
/// - A fill-or-kill order trades only if it can fill whole under the rule.
///   With `CancelTaker` or `CancelBoth` it must fill before it reaches an
///   order of its owner. With `CancelMaker` the orders of its owner do not
///   count toward filling it. If it cannot, it is cancelled whole and nothing
///   else changes, as without an owner.
/// - Immediate-or-cancel and market orders follow the rule like any other.
///
/// [`MatchResult::self_trade_cancelled`](crate::MatchResult::self_trade_cancelled)
/// reports the quantity of the incoming order cancelled by the rule, and
/// [`MatchResult::cancelled_makers`](crate::MatchResult::cancelled_makers) the
/// resting orders it cancelled.
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, SelfTradePrevention, Side};
///
/// fn order(id: u64, side: Side, qty: &str, owner: u64) -> Order {
///     Order {
///         id,
///         side,
///         price: "100".parse().unwrap(),
///         qty: qty.parse().unwrap(),
///         timestamp: 0,
///         owner: Some(owner),
///     }
/// }
///
/// let mut book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelMaker);
/// book.submit(order(1, Side::Sell, "2", 7)).unwrap();
/// book.submit(order(2, Side::Sell, "3", 8)).unwrap();
///
/// // Owner 7 buys 4. Its own order 1 is cancelled instead of trading, and it
/// // takes 3 from order 2; the 1 left rests.
/// let result = book.submit(order(3, Side::Buy, "4", 7)).unwrap();
/// let cancelled: Vec<u64> = result.cancelled_makers.iter().map(|o| o.id).collect();
/// assert_eq!(cancelled, [1]);
/// assert_eq!(result.trades[0].maker_id, 2);
/// assert_eq!(result.resting.unwrap().qty, "1".parse().unwrap());
/// assert_eq!(book.order(1), None);
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelfTradePrevention {
    /// Cancel what is left of the incoming order. The resting order stays.
    #[default]
    CancelTaker,
    /// Cancel the resting order and go on matching the incoming order.
    CancelMaker,
    /// Cancel the resting order and what is left of the incoming order.
    CancelBoth,
}

impl SelfTradePrevention {
    /// Whether the rule cancels the resting order.
    pub(crate) fn cancels_maker(self) -> bool {
        matches!(self, Self::CancelMaker | Self::CancelBoth)
    }

    /// Whether the rule cancels what is left of the incoming order.
    pub(crate) fn cancels_taker(self) -> bool {
        matches!(self, Self::CancelTaker | Self::CancelBoth)
    }
}
