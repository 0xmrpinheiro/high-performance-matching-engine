//! The order book and its matching logic.

use std::collections::HashMap;

use crate::index::{key, LevelIndex, SkipListIndex};
use crate::{MatchResult, Order, Price, Qty, Side, Trade};

/// The order book type. During the storage experiment its price levels are in
/// a skip list.
pub type OrderBook = Book<SkipListIndex>;

/// A limit order book for one instrument, generic over its price-level index.
///
/// Use it through [`OrderBook`].
///
/// Buys match the lowest ask first and sells match the highest bid first.
/// Orders at the same price fill in the order they arrived. Every trade is at
/// the resting order's price. The book is neither `Send` nor `Sync`: make it and
/// use it on one thread.
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<high_performance_matching_engine::OrderBook>();
/// ```
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};
///
/// let mut book = OrderBook::new();
/// let order = Order {
///     id: 1,
///     side: Side::Buy,
///     price: "99.5".parse::<Price>().unwrap(),
///     qty: "10".parse::<Qty>().unwrap(),
///     timestamp: 0,
/// };
/// book.submit(order);
/// assert_eq!(book.best_bid_price(), Some(order.price.inner()));
/// assert_eq!(book.bid_levels(), 1);
/// assert!(!book.is_book_crossed());
/// ```
pub struct Book<I> {
    bids: I,
    asks: I,
    /// Side and price of every resting order, by id.
    orders: HashMap<u64, (Side, Price)>,
    bid_qty: u128,
    ask_qty: u128,
    next_trade_id: u64,
}

impl<I: LevelIndex> Default for Book<I> {
    fn default() -> Self {
        Self::new()
    }
}

impl<I: LevelIndex> Book<I> {
    /// Creates an empty book.
    pub fn new() -> Self {
        Self {
            bids: I::default(),
            asks: I::default(),
            orders: HashMap::new(),
            bid_qty: 0,
            ask_qty: 0,
            next_trade_id: 1,
        }
    }

    /// Matches a limit order against the book, then rests any unfilled part.
    ///
    /// The order trades with resting orders on the other side while their price
    /// is at or better than its limit. Trades are returned in the order they
    /// happened. Whatever is left rests in the book at the order's limit price
    /// and is also returned as [`MatchResult::resting`].
    ///
    /// The time this takes grows with the number of orders and price levels the
    /// order fills against.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};
    ///
    /// fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    ///     Order {
    ///         id,
    ///         side,
    ///         price: price.parse::<Price>().unwrap(),
    ///         qty: qty.parse::<Qty>().unwrap(),
    ///         timestamp: id,
    ///     }
    /// }
    ///
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "101", "5"));
    /// book.submit(order(2, Side::Sell, "100", "5"));
    ///
    /// // Takes all of #2 at 100, then 2 units of #1 at 101; nothing rests.
    /// let result = book.submit(order(3, Side::Buy, "101", "7"));
    /// let fills: Vec<_> = result
    ///     .trades
    ///     .iter()
    ///     .map(|t| (t.maker_id, t.price.to_f64(), t.qty.to_f64()))
    ///     .collect();
    /// assert_eq!(fills, [(2, 100.0, 5.0), (1, 101.0, 2.0)]);
    /// assert!(result.resting.is_none());
    ///
    /// // A buy below the best ask does not trade and rests as a bid.
    /// let result = book.submit(order(4, Side::Buy, "99", "1"));
    /// assert!(result.trades.is_empty());
    /// assert_eq!(result.resting.unwrap().id, 4);
    /// ```
    pub fn submit(&mut self, incoming: Order) -> MatchResult {
        let mut result = MatchResult::default();
        let limit = key(incoming.side.opposite(), incoming.price);
        let remaining = self.take(&incoming, limit, &mut result.trades);
        if remaining > 0 {
            let mut resting = incoming;
            resting.qty = Qty::new(remaining);
            self.rest(resting);
            result.resting = Some(resting);
        }
        result
    }

    /// Removes a resting order and returns it with its open quantity, or `None`
    /// if no order with this id rests in the book.
    ///
    /// Finding the order scans the queue at its price.
    pub fn cancel(&mut self, id: u64) -> Option<Order> {
        let (side, price) = self.orders.remove(&id)?;
        let key = key(side, price);
        let (levels, total) = self.side_mut(side);
        let level = levels.get_mut(key).expect("an indexed order has a level");
        let order = level
            .remove_order(id)
            .expect("an indexed order is in its level");
        if level.is_empty() {
            levels.remove(key);
        }
        *total -= u128::from(order.qty.inner());
        Some(order)
    }

    /// Trades `taker` against the other side while the best price has a sort
    /// key at or below `limit`. Returns the quantity left.
    fn take(&mut self, taker: &Order, limit: u64, trades: &mut Vec<Trade>) -> u64 {
        let mut remaining = taker.qty.inner();
        let Self {
            bids,
            asks,
            orders,
            bid_qty,
            ask_qty,
            next_trade_id,
        } = self;
        let (levels, total) = match taker.side {
            Side::Buy => (asks, ask_qty),
            Side::Sell => (bids, bid_qty),
        };
        while remaining > 0 {
            let Some(level) = levels.first_mut() else {
                break;
            };
            if key(taker.side.opposite(), level.price) > limit {
                break;
            }
            while remaining > 0 {
                let Some(fill) = level.fill_front(remaining) else {
                    break;
                };
                if fill.maker_remaining == 0 {
                    orders.remove(&fill.maker_id);
                }
                *total -= u128::from(fill.qty);
                remaining -= fill.qty;
                trades.push(Trade {
                    trade_id: *next_trade_id,
                    maker_id: fill.maker_id,
                    taker_id: taker.id,
                    price: level.price,
                    qty: Qty::new(fill.qty),
                    timestamp: taker.timestamp,
                });
                *next_trade_id += 1;
            }
            if level.is_empty() {
                levels.pop_first();
            }
        }
        remaining
    }

    fn rest(&mut self, order: Order) {
        self.orders.insert(order.id, (order.side, order.price));
        let (levels, total) = self.side_mut(order.side);
        *total += u128::from(order.qty.inner());
        levels
            .get_or_insert(key(order.side, order.price), order.price)
            .push_order(order);
    }

    fn side_mut(&mut self, side: Side) -> (&mut I, &mut u128) {
        match side {
            Side::Buy => (&mut self.bids, &mut self.bid_qty),
            Side::Sell => (&mut self.asks, &mut self.ask_qty),
        }
    }

    /// Number of bid price levels.
    pub fn bid_levels(&self) -> usize {
        self.bids.len()
    }

    /// Number of ask price levels.
    pub fn ask_levels(&self) -> usize {
        self.asks.len()
    }

    /// Highest bid price as a scaled integer, or `None` if there are no bids.
    pub fn best_bid_price(&self) -> Option<u64> {
        self.bids.first().map(|level| level.price.inner())
    }

    /// Lowest ask price as a scaled integer, or `None` if there are no asks.
    pub fn best_ask_price(&self) -> Option<u64> {
        self.asks.first().map(|level| level.price.inner())
    }

    /// Open quantity of all resting orders on both sides, as a scaled integer.
    ///
    /// # Panics
    ///
    /// If the total does not fit in a `u64`.
    pub fn total_book_qty(&self) -> u64 {
        u64::try_from(self.bid_qty + self.ask_qty).expect("total fits in u64")
    }

    /// Returns `true` if the best bid is at or above the best ask. Matching keeps
    /// this `false`; it is a check for tests.
    pub fn is_book_crossed(&self) -> bool {
        match (self.best_bid_price(), self.best_ask_price()) {
            (Some(bid), Some(ask)) => bid >= ask,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Price, Qty};

    fn make_order(id: u64, side: Side, price: u64, qty: u64, timestamp: u64) -> Order {
        Order {
            id,
            side,
            price: Price::new(price),
            qty: Qty::new(qty),
            timestamp,
        }
    }

    #[test]
    fn test_empty_book_resting_order() {
        let mut book = OrderBook::new();
        let order = make_order(1, Side::Buy, 100, 100, 1);
        let result = book.submit(order);

        assert_eq!(result.trades.len(), 0);
        assert!(result.resting.is_some());
        assert_eq!(book.bid_levels(), 1);
        assert_eq!(book.ask_levels(), 0);
    }

    #[test]
    fn test_marketable_limit_fills() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 100, 1);
        book.submit(resting);

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 100);
        assert_eq!(result.trades[0].price.inner(), 100);
        assert!(result.resting.is_none());
        assert_eq!(book.bid_levels(), 0);
        assert_eq!(book.ask_levels(), 0);
    }

    #[test]
    fn test_partial_fill_single_level_taker_fully_filled() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 100, 1);
        book.submit(resting);

        let incoming = make_order(2, Side::Buy, 100, 50, 2);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert!(result.resting.is_none());
        assert_eq!(book.ask_levels(), 1);
    }

    #[test]
    fn test_partial_fill_single_level_maker_partially_filled() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 50, 1);
        book.submit(resting);

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert!(result.resting.is_some());
        assert_eq!(result.resting.unwrap().qty.inner(), 50);
        assert_eq!(book.bid_levels(), 1);
        assert_eq!(book.ask_levels(), 0);
    }

    #[test]
    fn test_partial_fill_multi_level() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Sell, 100, 50, 1));
        book.submit(make_order(2, Side::Sell, 101, 50, 2));

        let incoming = make_order(3, Side::Buy, 101, 75, 3);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert_eq!(result.trades[0].price.inner(), 100);
        assert_eq!(result.trades[1].qty.inner(), 25);
        assert_eq!(result.trades[1].price.inner(), 101);
        assert_eq!(book.ask_levels(), 1);
        assert!(result.resting.is_none());
    }

    #[test]
    fn test_qty_exhaustion_mid_level() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Sell, 100, 50, 1));
        book.submit(make_order(2, Side::Sell, 100, 50, 2));
        book.submit(make_order(3, Side::Sell, 100, 50, 3));

        let incoming = make_order(4, Side::Buy, 100, 50, 4);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert_eq!(book.ask_levels(), 1);
    }

    #[test]
    fn test_book_uncrossed_after_match() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Buy, 100, 100, 1));
        book.submit(make_order(2, Side::Sell, 101, 100, 2));

        assert_eq!(book.bid_levels(), 1);
        assert_eq!(book.ask_levels(), 1);
    }

    #[test]
    fn test_non_marketable_limit_rests() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Sell, 101, 100, 1));

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 0);
        assert!(result.resting.is_some());
        assert_eq!(book.bid_levels(), 1);
        assert_eq!(book.ask_levels(), 1);
    }

    #[test]
    fn test_sell_sweeps_bids() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Buy, 101, 50, 1));
        book.submit(make_order(2, Side::Buy, 100, 50, 2));

        let incoming = make_order(3, Side::Sell, 100, 75, 3);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].price.inner(), 101);
        assert_eq!(result.trades[1].price.inner(), 100);
        assert_eq!(book.bid_levels(), 1);
    }

    #[test]
    fn test_fifo_within_level() {
        let mut book = OrderBook::new();

        book.submit(make_order(1, Side::Sell, 100, 50, 1));
        book.submit(make_order(2, Side::Sell, 100, 50, 2));
        book.submit(make_order(3, Side::Sell, 100, 50, 3));

        let incoming = make_order(4, Side::Buy, 100, 75, 4);
        let result = book.submit(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].maker_id, 1);
        assert_eq!(result.trades[1].maker_id, 2);
    }

    #[test]
    fn cancel_removes_the_order_and_keeps_the_others_in_order() {
        let mut book = OrderBook::new();
        for id in 1..=3 {
            book.submit(make_order(id, Side::Sell, 100, 10, id));
        }
        let cancelled = book.cancel(2).unwrap();
        assert_eq!((cancelled.id, cancelled.qty.inner()), (2, 10));
        assert_eq!(book.cancel(2).map(|o| o.id), None);
        assert_eq!(book.total_book_qty(), 20);

        let result = book.submit(make_order(4, Side::Buy, 100, 20, 4));
        let makers: Vec<u64> = result.trades.iter().map(|t| t.maker_id).collect();
        assert_eq!(makers, [1, 3]);
        assert_eq!(book.ask_levels(), 0);
    }

    #[test]
    fn cancel_of_the_last_order_removes_its_level() {
        let mut book = OrderBook::new();
        book.submit(make_order(1, Side::Buy, 100, 10, 1));
        book.submit(make_order(2, Side::Buy, 99, 10, 2));
        book.submit(make_order(3, Side::Buy, 98, 10, 3));
        assert_eq!(book.cancel(2).unwrap().id, 2);
        assert_eq!(book.bid_levels(), 2);
        assert_eq!(book.cancel(1).unwrap().id, 1);
        assert_eq!(book.best_bid_price(), Some(98));
    }

    #[test]
    fn cancel_returns_the_open_part_and_fails_after_a_full_fill() {
        let mut book = OrderBook::new();
        book.submit(make_order(1, Side::Sell, 100, 10, 1));
        book.submit(make_order(2, Side::Sell, 100, 10, 2));
        book.submit(make_order(3, Side::Buy, 100, 14, 3));
        assert!(book.cancel(1).is_none(), "order 1 was filled");
        assert_eq!(book.cancel(2).unwrap().qty.inner(), 6);
        assert!(book.cancel(99).is_none());
        assert_eq!(book.total_book_qty(), 0);
        assert_eq!(book.ask_levels(), 0);
    }
}
