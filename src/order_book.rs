//! The order book and its matching logic.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::limit_level::LimitLevel;
use crate::match_result::MatchResult;
use crate::order::Order;
use crate::qty::Qty;
use crate::side::Side;
use crate::skiplist::comparator::{BuyComparator, SellComparator};
use crate::skiplist::SkipList;

/// A limit order book for one instrument.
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
///     id: book.generate_order_id(),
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
pub struct OrderBook {
    bids: SkipList<BuyComparator>,
    asks: SkipList<SellComparator>,
    next_order_id: AtomicU64,
    next_trade_id: AtomicU64,
}

impl Default for OrderBook {
    fn default() -> Self {
        Self::new()
    }
}

impl OrderBook {
    /// Creates an empty book.
    pub fn new() -> Self {
        Self {
            bids: SkipList::new(16),
            asks: SkipList::new(16),
            next_order_id: AtomicU64::new(1),
            next_trade_id: AtomicU64::new(1),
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
        let mut remaining_qty = incoming.qty.inner();

        match incoming.side {
            Side::Buy => {
                while remaining_qty > 0 {
                    let best_ask = match self.asks.front() {
                        Some(node) => node,
                        None => break,
                    };
                    let ask_price = unsafe { (*best_ask).price };

                    if ask_price.inner() > incoming.price.inner() {
                        break;
                    }

                    let limit_level = unsafe { &mut (*best_ask).limit_level };
                    let (maker_id, trade_qty) = match limit_level.fill_front(remaining_qty) {
                        Some(fill) => fill,
                        None => {
                            self.asks.remove(ask_price);
                            continue;
                        }
                    };

                    result.trades.push(crate::Trade {
                        trade_id: self.next_trade_id.fetch_add(1, Ordering::Relaxed),
                        maker_id,
                        taker_id: incoming.id,
                        price: ask_price,
                        qty: trade_qty,
                        timestamp: incoming.timestamp,
                    });
                    remaining_qty -= trade_qty.inner();

                    if limit_level.is_empty() {
                        self.asks.remove(ask_price);
                    }
                }

                if remaining_qty > 0 {
                    let mut resting_order = incoming;
                    resting_order.qty = Qty::new(remaining_qty);

                    if let Some(node) = self.bids.find(resting_order.price) {
                        unsafe {
                            (*node).limit_level.push_order(resting_order);
                        }
                    } else {
                        let mut limit_level = LimitLevel::new(resting_order.price);
                        limit_level.push_order(resting_order);
                        self.bids.insert(resting_order.price, limit_level);
                    }

                    result.resting = Some(resting_order);
                }
            }
            Side::Sell => {
                while remaining_qty > 0 {
                    let best_bid = match self.bids.front() {
                        Some(node) => node,
                        None => break,
                    };
                    let bid_price = unsafe { (*best_bid).price };

                    if bid_price.inner() < incoming.price.inner() {
                        break;
                    }

                    let limit_level = unsafe { &mut (*best_bid).limit_level };
                    let (maker_id, trade_qty) = match limit_level.fill_front(remaining_qty) {
                        Some(fill) => fill,
                        None => {
                            self.bids.remove(bid_price);
                            continue;
                        }
                    };

                    result.trades.push(crate::Trade {
                        trade_id: self.next_trade_id.fetch_add(1, Ordering::Relaxed),
                        maker_id,
                        taker_id: incoming.id,
                        price: bid_price,
                        qty: trade_qty,
                        timestamp: incoming.timestamp,
                    });
                    remaining_qty -= trade_qty.inner();

                    if limit_level.is_empty() {
                        self.bids.remove(bid_price);
                    }
                }

                if remaining_qty > 0 {
                    let mut resting_order = incoming;
                    resting_order.qty = Qty::new(remaining_qty);

                    if let Some(node) = self.asks.find(resting_order.price) {
                        unsafe {
                            (*node).limit_level.push_order(resting_order);
                        }
                    } else {
                        let mut limit_level = LimitLevel::new(resting_order.price);
                        limit_level.push_order(resting_order);
                        self.asks.insert(resting_order.price, limit_level);
                    }

                    result.resting = Some(resting_order);
                }
            }
        }

        result
    }

    /// Returns a new order id, counting up from 1. Using it is optional.
    pub fn generate_order_id(&self) -> u64 {
        self.next_order_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Number of bid price levels. This walks all bid levels.
    pub fn bid_levels(&self) -> usize {
        self.bids.len()
    }

    /// Number of ask price levels. This walks all ask levels.
    pub fn ask_levels(&self) -> usize {
        self.asks.len()
    }

    /// Highest bid price as a scaled integer, or `None` if there are no bids.
    pub fn best_bid_price(&self) -> Option<u64> {
        self.bids.front().map(|n| unsafe { (*n).price.inner() })
    }

    /// Lowest ask price as a scaled integer, or `None` if there are no asks.
    pub fn best_ask_price(&self) -> Option<u64> {
        self.asks.front().map(|n| unsafe { (*n).price.inner() })
    }

    /// Open quantity of all resting orders on both sides, as a scaled integer.
    /// This walks every level.
    pub fn total_book_qty(&self) -> u64 {
        self.bids.total_qty() + self.asks.total_qty()
    }

    /// Returns `true` if the best bid is at or above the best ask. Matching keeps
    /// this `false`; it is a check for tests.
    pub fn is_book_crossed(&self) -> bool {
        match (self.bids.front(), self.asks.front()) {
            (Some(bid), Some(ask)) => unsafe { (*bid).price.inner() >= (*ask).price.inner() },
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::price::Price;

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
}
