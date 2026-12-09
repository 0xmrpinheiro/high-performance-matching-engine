//! The order book and its matching logic.

use std::collections::HashMap;

use crate::error::{AmendError, ReduceError, SubmitError};
use crate::index::{key, Levels};
use crate::limit_level::{LimitLevel, Queues};
use crate::{
    MarketOrder, MatchResult, Order, Price, Qty, SelfTradePrevention, Side, TimeInForce, Trade,
};

/// A limit order book for one instrument.
///
/// Buys match the lowest ask first and sells match the highest bid first.
/// Orders at the same price fill in the order they reached the book. Every
/// trade is at the resting order's price.
///
/// Every resting order has a unique id, so it can be looked up, reduced or
/// cancelled. Quantity totals are `u128`, so they cannot overflow.
///
/// Two orders with the same [`owner`](Order::owner) never trade with each
/// other: the book's [`SelfTradePrevention`] rule says what it cancels instead.
///
/// The book is `Send` and `Sync`. It has no internal locking: share it across
/// threads with the usual tools, such as a `Mutex`.
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Side};
///
/// let mut book = OrderBook::new();
/// let order = Order {
///     id: 1,
///     side: Side::Buy,
///     price: "99.5".parse().unwrap(),
///     qty: "10".parse().unwrap(),
///     timestamp: 0,
///     owner: None,
/// };
/// book.submit(order).unwrap();
///
/// let best = book.best_bid().unwrap();
/// assert_eq!(best.price, order.price);
/// assert_eq!(best.orders, 1);
/// assert_eq!(book.level_count(Side::Buy), 1);
/// assert_eq!(book.order(1), Some(&order));
/// ```
#[derive(Debug, Default)]
pub struct OrderBook {
    bids: Levels,
    asks: Levels,
    /// The queues of all levels: one slot per resting order.
    queues: Queues,
    /// Slot in `queues` of every resting order, by id.
    orders: HashMap<u64, usize>,
    bid_qty: u128,
    ask_qty: u128,
    next_trade_id: u64,
    /// What happens when an order reaches a resting order of its owner.
    self_trade: SelfTradePrevention,
}

/// One price level, as returned by the read methods of [`OrderBook`].
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Side};
///
/// let mut book = OrderBook::new();
/// for id in [1, 2] {
///     book.submit(Order {
///         id,
///         side: Side::Sell,
///         price: "100".parse().unwrap(),
///         qty: "0.25".parse().unwrap(),
///         timestamp: 0,
///         owner: None,
///     })
///     .unwrap();
/// }
/// let level = book.best_ask().unwrap();
/// assert_eq!((level.orders, level.total_qty), (2, 50_000_000));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Level {
    /// Price of the level.
    pub price: Price,
    /// Open quantity of all orders at this price, in `1 / 10^8` steps. A
    /// `u128` because many orders can add up to more than a `u64` holds.
    pub total_qty: u128,
    /// Number of orders at this price.
    pub orders: usize,
}

impl Level {
    fn of(level: &LimitLevel) -> Self {
        Self {
            price: level.price,
            total_qty: level.total_qty,
            orders: level.len,
        }
    }
}

/// The incoming order, as matching needs it.
#[derive(Debug, Clone, Copy)]
struct Taker {
    id: u64,
    side: Side,
    timestamp: u64,
    owner: Option<u64>,
}

impl Taker {
    fn of(order: &Order) -> Self {
        Self {
            id: order.id,
            side: order.side,
            timestamp: order.timestamp,
            owner: order.owner,
        }
    }

    fn of_market(order: &MarketOrder) -> Self {
        Self {
            id: order.id,
            side: order.side,
            timestamp: order.timestamp,
            owner: order.owner,
        }
    }

    /// Whether `maker` has this order's owner, so they must not trade.
    fn same_owner(&self, maker: &Order) -> bool {
        self.owner.is_some() && maker.owner == self.owner
    }
}

impl OrderBook {
    /// Creates an empty book.
    ///
    /// ```
    /// use high_performance_matching_engine::OrderBook;
    ///
    /// let book = OrderBook::new();
    /// assert!(book.is_empty());
    /// ```
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty book that applies `rule` when an order reaches a
    /// resting order with the same [`owner`](Order::owner).
    ///
    /// [`new`](Self::new) uses the default rule,
    /// [`SelfTradePrevention::CancelTaker`].
    ///
    /// ```
    /// use high_performance_matching_engine::{OrderBook, SelfTradePrevention};
    ///
    /// let book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelBoth);
    /// assert_eq!(book.self_trade_prevention(), SelfTradePrevention::CancelBoth);
    /// assert_eq!(
    ///     OrderBook::new().self_trade_prevention(),
    ///     SelfTradePrevention::CancelTaker
    /// );
    /// ```
    pub fn with_self_trade_prevention(rule: SelfTradePrevention) -> Self {
        Self {
            self_trade: rule,
            ..Self::default()
        }
    }

    /// The rule this book applies when an order reaches a resting order with
    /// the same [`owner`](Order::owner).
    pub fn self_trade_prevention(&self) -> SelfTradePrevention {
        self.self_trade
    }

    /// Submits a limit order that rests until it is filled or cancelled.
    ///
    /// The same as [`submit_with`](Self::submit_with) and
    /// [`TimeInForce::GoodTillCancel`]. The order trades with resting orders on
    /// the other side while their price is at or better than its limit, best
    /// price first and oldest first at each price. Whatever is left rests in the
    /// book at the order's limit price and is also returned as
    /// [`MatchResult::resting`].
    ///
    /// # Errors
    ///
    /// [`SubmitError`] if the quantity or price is zero or an order with the
    /// same id is resting. The book does not change.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Side, SubmitError};
    ///
    /// fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    ///     Order {
    ///         id,
    ///         side,
    ///         price: price.parse().unwrap(),
    ///         qty: qty.parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     }
    /// }
    ///
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "101", "5")).unwrap();
    /// book.submit(order(2, Side::Sell, "100", "5")).unwrap();
    ///
    /// // Takes all of #2 at 100, then 2 units of #1 at 101; nothing rests.
    /// let result = book.submit(order(3, Side::Buy, "101", "7")).unwrap();
    /// let fills: Vec<_> = result
    ///     .trades
    ///     .iter()
    ///     .map(|t| (t.maker_id, t.price.to_f64(), t.qty.to_f64()))
    ///     .collect();
    /// assert_eq!(fills, [(2, 100.0, 5.0), (1, 101.0, 2.0)]);
    /// assert!(result.resting.is_none());
    ///
    /// // Order 1 still rests, so its id cannot be used again yet.
    /// let err = book.submit(order(1, Side::Buy, "99", "1")).unwrap_err();
    /// assert_eq!(err, SubmitError::DuplicateOrderId(1));
    /// ```
    pub fn submit(&mut self, order: Order) -> Result<MatchResult, SubmitError> {
        self.submit_with(order, TimeInForce::GoodTillCancel)
    }

    /// Submits a limit order with the given [`TimeInForce`].
    ///
    /// - `GoodTillCancel`: trade, then rest the rest.
    /// - `ImmediateOrCancel`: trade, then cancel the rest.
    /// - `FillOrKill`: trade the whole quantity, or cancel all of it without
    ///   trading. The book first adds up what it could fill, then trades. For
    ///   an order with an owner it counts only what the
    ///   [`SelfTradePrevention`] rule lets it fill.
    /// - `PostOnly`: rest all of it without trading, or cancel all of it if it
    ///   would trade.
    ///
    /// Cancelled quantity is reported in [`MatchResult::cancelled`].
    ///
    /// # Errors
    ///
    /// As for [`submit`](Self::submit). A fill-or-kill or post-only order that
    /// cannot follow its rule is not an error: it is cancelled.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Qty, Side, TimeInForce};
    ///
    /// fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    ///     Order {
    ///         id,
    ///         side,
    ///         price: price.parse().unwrap(),
    ///         qty: qty.parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     }
    /// }
    ///
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "100", "5")).unwrap();
    ///
    /// // Fill-or-kill for 8 when only 5 are offered: nothing trades.
    /// let fok = book
    ///     .submit_with(order(2, Side::Buy, "100", "8"), TimeInForce::FillOrKill)
    ///     .unwrap();
    /// assert!(fok.trades.is_empty());
    /// assert_eq!(fok.cancelled, "8".parse::<Qty>().unwrap());
    ///
    /// // Immediate-or-cancel for 8: takes the 5, cancels 3.
    /// let ioc = book
    ///     .submit_with(order(3, Side::Buy, "100", "8"), TimeInForce::ImmediateOrCancel)
    ///     .unwrap();
    /// assert_eq!(ioc.filled(), "5".parse().unwrap());
    /// assert_eq!(ioc.cancelled, "3".parse().unwrap());
    /// assert!(ioc.resting.is_none());
    ///
    /// // Post-only rests because the book is now empty.
    /// let post = book
    ///     .submit_with(order(4, Side::Buy, "100", "1"), TimeInForce::PostOnly)
    ///     .unwrap();
    /// assert_eq!(post.resting.map(|o| o.id), Some(4));
    /// ```
    pub fn submit_with(
        &mut self,
        order: Order,
        tif: TimeInForce,
    ) -> Result<MatchResult, SubmitError> {
        self.check(order.id, order.qty, Some(order.price))?;
        let taker = Taker::of(&order);
        let limit = key(order.side.opposite(), order.price);
        let qty = order.qty.inner();
        let mut result = MatchResult::default();
        let refuse = match tif {
            TimeInForce::PostOnly => self.marketable(order.side, limit),
            TimeInForce::FillOrKill => !self.can_fill(&taker, limit, qty),
            TimeInForce::GoodTillCancel | TimeInForce::ImmediateOrCancel => false,
        };
        if refuse {
            result.cancelled = order.qty;
            return Ok(result);
        }
        let remaining = self.take(taker, limit, qty, &mut result);
        if remaining > 0 {
            match tif {
                TimeInForce::GoodTillCancel | TimeInForce::PostOnly => {
                    let resting = Order {
                        qty: Qty::new(remaining),
                        ..order
                    };
                    self.rest(resting);
                    result.resting = Some(resting);
                }
                TimeInForce::ImmediateOrCancel | TimeInForce::FillOrKill => {
                    result.cancelled = Qty::new(remaining);
                }
            }
        }
        Ok(result)
    }

    /// Submits a market order: it takes the best prices on the other side until
    /// it is filled or that side is empty, and cancels the rest. It never rests.
    ///
    /// # Errors
    ///
    /// [`SubmitError`] if the quantity is zero or an order with the same id is
    /// resting. The book does not change.
    ///
    /// ```
    /// use high_performance_matching_engine::{MarketOrder, Order, OrderBook, Side};
    ///
    /// let mut book = OrderBook::new();
    /// for (id, price) in [(1, "100"), (2, "105")] {
    ///     book.submit(Order {
    ///         id,
    ///         side: Side::Sell,
    ///         price: price.parse().unwrap(),
    ///         qty: "1".parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     })
    ///     .unwrap();
    /// }
    ///
    /// let result = book
    ///     .submit_market(MarketOrder {
    ///         id: 3,
    ///         side: Side::Buy,
    ///         qty: "3".parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     })
    ///     .unwrap();
    /// let prices: Vec<f64> = result.trades.iter().map(|t| t.price.to_f64()).collect();
    /// assert_eq!(prices, [100.0, 105.0]);
    /// assert_eq!(result.cancelled, "1".parse().unwrap());
    /// assert!(book.is_empty());
    /// ```
    pub fn submit_market(&mut self, order: MarketOrder) -> Result<MatchResult, SubmitError> {
        self.check(order.id, order.qty, None)?;
        let mut result = MatchResult::default();
        let remaining = self.take(
            Taker::of_market(&order),
            u64::MAX,
            order.qty.inner(),
            &mut result,
        );
        if remaining > 0 {
            result.cancelled = Qty::new(remaining);
        }
        Ok(result)
    }

    /// Removes a resting order and returns it with its open quantity, or `None`
    /// if no order with this id is resting (it may have been filled).
    ///
    /// The book finds the order through its id, without scanning the queue at
    /// its price, so the time does not grow with the number of orders there.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Side};
    ///
    /// let mut book = OrderBook::new();
    /// let order = Order {
    ///     id: 7,
    ///     side: Side::Sell,
    ///     price: "100".parse().unwrap(),
    ///     qty: "2".parse().unwrap(),
    ///     timestamp: 0,
    ///     owner: None,
    /// };
    /// book.submit(order).unwrap();
    /// assert_eq!(book.cancel(7), Some(order));
    /// assert_eq!(book.cancel(7), None);
    /// assert!(book.is_empty());
    /// ```
    pub fn cancel(&mut self, id: u64) -> Option<Order> {
        let slot = self.orders.remove(&id)?;
        let &Order { side, price, .. } = self.queues.get(slot);
        let key = key(side, price);
        let (levels, total, queues) = self.side_mut(side);
        let level = levels.get_mut(key).expect("a resting order has a level");
        let order = queues.remove(level, slot);
        if level.is_empty() {
            levels.remove(key);
        }
        *total -= u128::from(order.qty.inner());
        Some(order)
    }

    /// Lowers the open quantity of a resting order to `new_qty`. The order
    /// keeps its place in the queue. Returns the order as it now rests.
    ///
    /// Like [`cancel`](Self::cancel), this does not scan the queue.
    ///
    /// # Errors
    ///
    /// [`ReduceError`] if no order with this id is resting, `new_qty` is zero
    /// (use [`cancel`](Self::cancel)), or `new_qty` is not smaller than the open
    /// quantity. The book does not change.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, ReduceError, Side};
    ///
    /// let mut book = OrderBook::new();
    /// for id in [1, 2] {
    ///     book.submit(Order {
    ///         id,
    ///         side: Side::Buy,
    ///         price: "100".parse().unwrap(),
    ///         qty: "5".parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     })
    ///     .unwrap();
    /// }
    ///
    /// let reduced = book.reduce(1, "2".parse().unwrap()).unwrap();
    /// assert_eq!(reduced.qty, "2".parse().unwrap());
    /// // Order 1 is still first in the queue at 100.
    /// assert_eq!(book.depth(Side::Buy, 1)[0].orders, 2);
    ///
    /// let err = book.reduce(1, "3".parse().unwrap()).unwrap_err();
    /// assert!(matches!(err, ReduceError::NotSmaller { .. }));
    /// ```
    pub fn reduce(&mut self, id: u64, new_qty: Qty) -> Result<Order, ReduceError> {
        let &slot = self.orders.get(&id).ok_or(ReduceError::UnknownOrder(id))?;
        if new_qty.inner() == 0 {
            return Err(ReduceError::ZeroQuantity);
        }
        let order = *self.queues.get(slot);
        if new_qty >= order.qty {
            return Err(ReduceError::NotSmaller {
                open: order.qty,
                requested: new_qty,
            });
        }
        let (levels, total, queues) = self.side_mut(order.side);
        let level = levels
            .get_mut(key(order.side, order.price))
            .expect("a resting order has a level");
        *total -= u128::from(order.qty.inner() - new_qty.inner());
        Ok(queues.reduce(level, slot, new_qty))
    }

    /// Changes the price and open quantity of a resting order in one step.
    ///
    /// - At the same price, with the same or a lower quantity, the order
    ///   changes in place and keeps its place in the queue, as with
    ///   [`reduce`](Self::reduce).
    /// - With a new price or a higher quantity, the order leaves its queue and
    ///   enters the book again as a good-till-cancel order. It trades at once
    ///   if it can, like a new order, and self-trade prevention applies.
    ///   Whatever is left rests at the back of the queue at its price.
    ///
    /// The order keeps its id, side, timestamp and owner. `qty` is the new open
    /// quantity. The book does not keep an order's time in force, so a
    /// post-only order that is amended to a crossing price trades.
    ///
    /// Returns what happened, as a submit does: the trades, the part that
    /// rests (in place or again) and the part that was cancelled add up to
    /// `qty`.
    ///
    /// # Errors
    ///
    /// [`AmendError`] if no order with this id is resting, or `qty` or `price`
    /// is zero. The book does not change.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Side};
    ///
    /// fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    ///     Order {
    ///         id,
    ///         side,
    ///         price: price.parse().unwrap(),
    ///         qty: qty.parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     }
    /// }
    ///
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "100", "5")).unwrap();
    /// book.submit(order(2, Side::Sell, "100", "5")).unwrap();
    ///
    /// // Less at the same price: order 1 keeps its place at the front.
    /// book.amend(1, "100".parse().unwrap(), "3".parse().unwrap()).unwrap();
    /// let buy = book.submit(order(3, Side::Buy, "100", "1")).unwrap();
    /// assert_eq!(buy.trades[0].maker_id, 1);
    ///
    /// // More at the same price: order 1 goes behind order 2.
    /// book.amend(1, "100".parse().unwrap(), "8".parse().unwrap()).unwrap();
    /// let buy = book.submit(order(4, Side::Buy, "100", "1")).unwrap();
    /// assert_eq!(buy.trades[0].maker_id, 2);
    ///
    /// // A price that crosses: order 1 sells 2 to the bid at 99 at once, and
    /// // the other 6 rest at 99.
    /// book.submit(order(5, Side::Buy, "99", "2")).unwrap();
    /// let result = book.amend(1, "99".parse().unwrap(), "8".parse().unwrap()).unwrap();
    /// assert_eq!(result.trades[0].maker_id, 5);
    /// assert_eq!(result.resting.unwrap().qty, "6".parse().unwrap());
    /// assert_eq!(book.best_ask().unwrap().price, "99".parse().unwrap());
    /// ```
    pub fn amend(&mut self, id: u64, price: Price, qty: Qty) -> Result<MatchResult, AmendError> {
        let &slot = self.orders.get(&id).ok_or(AmendError::UnknownOrder(id))?;
        if qty.inner() == 0 {
            return Err(AmendError::ZeroQuantity);
        }
        if price.inner() == 0 {
            return Err(AmendError::ZeroPrice);
        }
        let order = *self.queues.get(slot);
        if price == order.price && qty <= order.qty {
            let resting = if qty < order.qty {
                self.reduce(id, qty)
                    .expect("a smaller quantity is a valid reduce")
            } else {
                order
            };
            return Ok(MatchResult {
                resting: Some(resting),
                ..MatchResult::default()
            });
        }
        self.cancel(id);
        Ok(self
            .submit(Order {
                price,
                qty,
                ..order
            })
            .expect("the id is free and the price and quantity are not zero"))
    }

    /// The resting order with this id, with its open quantity, or `None`.
    ///
    /// This takes constant time: it does not search the levels or the queue.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "100", "5")).unwrap();
    /// book.submit(order(2, Side::Buy, "100", "2")).unwrap();
    ///
    /// // Order 1 has 3 left; order 2 filled and is not resting.
    /// assert_eq!(book.order(1).unwrap().qty, "3".parse().unwrap());
    /// assert_eq!(book.order(2), None);
    /// ```
    pub fn order(&self, id: u64) -> Option<&Order> {
        let &slot = self.orders.get(&id)?;
        Some(self.queues.get(slot))
    }

    /// The highest bid level, or `None` if there are no bids.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// assert_eq!(book.best_bid(), None);
    /// book.submit(order(1, Side::Buy, "99", "1")).unwrap();
    /// book.submit(order(2, Side::Buy, "100", "2")).unwrap();
    /// book.submit(order(3, Side::Buy, "100", "3")).unwrap();
    ///
    /// let best = book.best_bid().unwrap();
    /// assert_eq!(best.price, "100".parse().unwrap());
    /// assert_eq!(best.orders, 2);
    /// // Totals are counts of 1 / 10^8.
    /// assert_eq!(best.total_qty, 5 * 100_000_000);
    /// ```
    pub fn best_bid(&self) -> Option<Level> {
        self.bids.first().map(Level::of)
    }

    /// The lowest ask level, or `None` if there are no asks.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "101", "1")).unwrap();
    /// book.submit(order(2, Side::Sell, "100.5", "1")).unwrap();
    /// assert_eq!(book.best_ask().unwrap().price, "100.5".parse().unwrap());
    /// ```
    pub fn best_ask(&self) -> Option<Level> {
        self.asks.first().map(Level::of)
    }

    /// Up to `n` levels of one side, best price first.
    ///
    /// ```
    /// use high_performance_matching_engine::{Order, OrderBook, Price, Side};
    ///
    /// let mut book = OrderBook::new();
    /// for (id, price) in [(1, "99"), (2, "101"), (3, "100"), (4, "101")] {
    ///     book.submit(Order {
    ///         id,
    ///         side: Side::Buy,
    ///         price: price.parse().unwrap(),
    ///         qty: "1".parse().unwrap(),
    ///         timestamp: 0,
    ///         owner: None,
    ///     })
    ///     .unwrap();
    /// }
    ///
    /// let top: Vec<(Price, usize)> = book
    ///     .depth(Side::Buy, 2)
    ///     .iter()
    ///     .map(|level| (level.price, level.orders))
    ///     .collect();
    /// assert_eq!(top, [("101".parse().unwrap(), 2), ("100".parse().unwrap(), 1)]);
    /// ```
    pub fn depth(&self, side: Side, n: usize) -> Vec<Level> {
        self.side(side).iter().take(n).map(Level::of).collect()
    }

    /// Number of price levels on one side.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// for (id, price) in [(1, "100"), (2, "100"), (3, "99")] {
    ///     book.submit(order(id, Side::Buy, price, "1")).unwrap();
    /// }
    /// assert_eq!(book.level_count(Side::Buy), 2);
    /// assert_eq!(book.level_count(Side::Sell), 0);
    /// ```
    pub fn level_count(&self, side: Side) -> usize {
        self.side(side).len()
    }

    /// Open quantity of all resting orders on one side, in `1 / 10^8` steps.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "100", "1.5")).unwrap();
    /// book.submit(order(2, Side::Sell, "101", "2")).unwrap();
    /// assert_eq!(book.side_qty(Side::Sell), 350_000_000);
    /// assert_eq!(book.side_qty(Side::Buy), 0);
    /// ```
    pub fn side_qty(&self, side: Side) -> u128 {
        match side {
            Side::Buy => self.bid_qty,
            Side::Sell => self.ask_qty,
        }
    }

    /// Number of resting orders on both sides.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// book.submit(order(1, Side::Sell, "100", "1")).unwrap();
    /// book.submit(order(2, Side::Buy, "99", "1")).unwrap();
    /// assert_eq!(book.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.orders.len()
    }

    /// Returns `true` if no order is resting.
    ///
    /// ```
    /// # use high_performance_matching_engine::{Order, OrderBook, Side};
    /// # fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    /// #     Order { id, side, price: price.parse().unwrap(), qty: qty.parse().unwrap(), timestamp: 0, owner: None }
    /// # }
    /// let mut book = OrderBook::new();
    /// assert!(book.is_empty());
    /// book.submit(order(1, Side::Sell, "100", "1")).unwrap();
    /// assert!(!book.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }

    /// Checks shared by every submit method, in the order the errors are
    /// reported. Changes nothing.
    fn check(&self, id: u64, qty: Qty, price: Option<Price>) -> Result<(), SubmitError> {
        if qty.inner() == 0 {
            return Err(SubmitError::ZeroQuantity);
        }
        if price.is_some_and(|price| price.inner() == 0) {
            return Err(SubmitError::ZeroPrice);
        }
        if self.orders.contains_key(&id) {
            return Err(SubmitError::DuplicateOrderId(id));
        }
        Ok(())
    }

    /// Whether an order on `side` with this limit key would trade now.
    fn marketable(&self, side: Side, limit: u64) -> bool {
        self.side(side.opposite())
            .first()
            .is_some_and(|level| key(side.opposite(), level.price) <= limit)
    }

    /// Whether `taker` could fill `qty` within the limit key: what
    /// [`take`](Self::take) would fill without being stopped by self-trade
    /// prevention. An order without an owner needs only the level totals; one
    /// with an owner walks the orders, oldest first at each price.
    fn can_fill(&self, taker: &Taker, limit: u64, qty: u64) -> bool {
        let maker = taker.side.opposite();
        let needed = u128::from(qty);
        let mut available: u128 = 0;
        for level in self.side(maker).iter() {
            if key(maker, level.price) > limit {
                break;
            }
            if taker.owner.is_none() {
                available += level.total_qty;
            } else {
                for order in self.queues.iter(level) {
                    if taker.same_owner(order) {
                        if self.self_trade.cancels_taker() {
                            return false;
                        }
                    } else {
                        available += u128::from(order.qty.inner());
                    }
                    if available >= needed {
                        return true;
                    }
                }
            }
            if available >= needed {
                return true;
            }
        }
        false
    }

    /// Trades `remaining` of `taker` against the other side while the best
    /// price has a sort key at or below `limit`, adding trades to `result`.
    ///
    /// A resting order with the taker's owner is handled by the self-trade
    /// rule instead of trading. If the rule cancels the taker, what is left is
    /// recorded in `result` as cancelled. Returns the quantity left for the
    /// caller to rest or cancel: zero once the taker is filled or cancelled.
    fn take(
        &mut self,
        taker: Taker,
        limit: u64,
        mut remaining: u64,
        result: &mut MatchResult,
    ) -> u64 {
        let maker_side = taker.side.opposite();
        let Self {
            bids,
            asks,
            queues,
            orders,
            bid_qty,
            ask_qty,
            next_trade_id,
            self_trade,
        } = self;
        let (levels, total) = match maker_side {
            Side::Buy => (bids, bid_qty),
            Side::Sell => (asks, ask_qty),
        };
        let mut stopped = false;
        while remaining > 0 && !stopped {
            let Some(level) = levels.first_mut() else {
                break;
            };
            if key(maker_side, level.price) > limit {
                break;
            }
            while remaining > 0 {
                let Some(front) = queues.front(level) else {
                    break;
                };
                if taker.same_owner(queues.get(front)) {
                    if self_trade.cancels_maker() {
                        let maker = queues.remove(level, front);
                        orders.remove(&maker.id);
                        *total -= u128::from(maker.qty.inner());
                        result.cancelled_makers.push(maker);
                    }
                    if self_trade.cancels_taker() {
                        stopped = true;
                        break;
                    }
                    continue;
                }
                let Some(fill) = queues.fill_front(level, remaining) else {
                    break;
                };
                if fill.maker_remaining == 0 {
                    orders.remove(&fill.maker_id);
                }
                *total -= u128::from(fill.qty);
                remaining -= fill.qty;
                *next_trade_id = next_trade_id.wrapping_add(1);
                result.trades.push(Trade {
                    trade_id: *next_trade_id,
                    maker_id: fill.maker_id,
                    taker_id: taker.id,
                    taker_side: taker.side,
                    price: level.price,
                    qty: Qty::new(fill.qty),
                    maker_remaining: Qty::new(fill.maker_remaining),
                    timestamp: taker.timestamp,
                });
            }
            if level.is_empty() {
                levels.pop_first();
            }
        }
        if stopped {
            result.cancelled = Qty::new(remaining);
            result.self_trade_cancelled = Qty::new(remaining);
            return 0;
        }
        remaining
    }

    fn rest(&mut self, order: Order) {
        let (levels, total, queues) = self.side_mut(order.side);
        *total += u128::from(order.qty.inner());
        let level = levels.get_or_insert(key(order.side, order.price), order.price);
        let slot = queues.push_back(level, order);
        self.orders.insert(order.id, slot);
    }

    fn side(&self, side: Side) -> &Levels {
        match side {
            Side::Buy => &self.bids,
            Side::Sell => &self.asks,
        }
    }

    /// The levels and total quantity of one side, and the queues.
    fn side_mut(&mut self, side: Side) -> (&mut Levels, &mut u128, &mut Queues) {
        match side {
            Side::Buy => (&mut self.bids, &mut self.bid_qty, &mut self.queues),
            Side::Sell => (&mut self.asks, &mut self.ask_qty, &mut self.queues),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_order(id: u64, side: Side, price: u64, qty: u64, timestamp: u64) -> Order {
        Order {
            id,
            side,
            price: Price::new(price),
            qty: Qty::new(qty),
            timestamp,
            owner: None,
        }
    }

    /// Submits a valid good-till-cancel order.
    trait SubmitOk {
        fn submit_ok(&mut self, order: Order) -> MatchResult;
    }

    impl SubmitOk for OrderBook {
        fn submit_ok(&mut self, order: Order) -> MatchResult {
            self.submit(order).expect("a valid order")
        }
    }

    #[test]
    fn test_empty_book_resting_order() {
        let mut book = OrderBook::new();
        let order = make_order(1, Side::Buy, 100, 100, 1);
        let result = book.submit_ok(order);

        assert_eq!(result.trades.len(), 0);
        assert!(result.resting.is_some());
        assert_eq!(book.level_count(Side::Buy), 1);
        assert_eq!(book.level_count(Side::Sell), 0);
    }

    #[test]
    fn test_marketable_limit_fills() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 100, 1);
        book.submit_ok(resting);

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 100);
        assert_eq!(result.trades[0].price.inner(), 100);
        assert!(result.resting.is_none());
        assert_eq!(book.level_count(Side::Buy), 0);
        assert_eq!(book.level_count(Side::Sell), 0);
    }

    #[test]
    fn test_partial_fill_single_level_taker_fully_filled() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 100, 1);
        book.submit_ok(resting);

        let incoming = make_order(2, Side::Buy, 100, 50, 2);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert!(result.resting.is_none());
        assert_eq!(book.level_count(Side::Sell), 1);
    }

    #[test]
    fn test_partial_fill_single_level_maker_partially_filled() {
        let mut book = OrderBook::new();

        let resting = make_order(1, Side::Sell, 100, 50, 1);
        book.submit_ok(resting);

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert!(result.resting.is_some());
        assert_eq!(result.resting.unwrap().qty.inner(), 50);
        assert_eq!(book.level_count(Side::Buy), 1);
        assert_eq!(book.level_count(Side::Sell), 0);
    }

    #[test]
    fn test_partial_fill_multi_level() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Sell, 100, 50, 1));
        book.submit_ok(make_order(2, Side::Sell, 101, 50, 2));

        let incoming = make_order(3, Side::Buy, 101, 75, 3);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert_eq!(result.trades[0].price.inner(), 100);
        assert_eq!(result.trades[1].qty.inner(), 25);
        assert_eq!(result.trades[1].price.inner(), 101);
        assert_eq!(book.level_count(Side::Sell), 1);
        assert!(result.resting.is_none());
    }

    #[test]
    fn test_qty_exhaustion_mid_level() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Sell, 100, 50, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 50, 2));
        book.submit_ok(make_order(3, Side::Sell, 100, 50, 3));

        let incoming = make_order(4, Side::Buy, 100, 50, 4);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 1);
        assert_eq!(result.trades[0].qty.inner(), 50);
        assert_eq!(book.level_count(Side::Sell), 1);
    }

    #[test]
    fn test_book_uncrossed_after_match() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Buy, 100, 100, 1));
        book.submit_ok(make_order(2, Side::Sell, 101, 100, 2));

        assert_eq!(book.level_count(Side::Buy), 1);
        assert_eq!(book.level_count(Side::Sell), 1);
    }

    #[test]
    fn test_non_marketable_limit_rests() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Sell, 101, 100, 1));

        let incoming = make_order(2, Side::Buy, 100, 100, 2);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 0);
        assert!(result.resting.is_some());
        assert_eq!(book.level_count(Side::Buy), 1);
        assert_eq!(book.level_count(Side::Sell), 1);
    }

    #[test]
    fn test_sell_sweeps_bids() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Buy, 101, 50, 1));
        book.submit_ok(make_order(2, Side::Buy, 100, 50, 2));

        let incoming = make_order(3, Side::Sell, 100, 75, 3);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].price.inner(), 101);
        assert_eq!(result.trades[1].price.inner(), 100);
        assert_eq!(book.level_count(Side::Buy), 1);
    }

    #[test]
    fn test_fifo_within_level() {
        let mut book = OrderBook::new();

        book.submit_ok(make_order(1, Side::Sell, 100, 50, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 50, 2));
        book.submit_ok(make_order(3, Side::Sell, 100, 50, 3));

        let incoming = make_order(4, Side::Buy, 100, 75, 4);
        let result = book.submit_ok(incoming);

        assert_eq!(result.trades.len(), 2);
        assert_eq!(result.trades[0].maker_id, 1);
        assert_eq!(result.trades[1].maker_id, 2);
    }

    #[test]
    fn cancel_removes_the_order_and_keeps_the_others_in_order() {
        let mut book = OrderBook::new();
        for id in 1..=3 {
            book.submit_ok(make_order(id, Side::Sell, 100, 10, id));
        }
        let cancelled = book.cancel(2).unwrap();
        assert_eq!((cancelled.id, cancelled.qty.inner()), (2, 10));
        assert_eq!(book.cancel(2).map(|o| o.id), None);
        assert_eq!(book.side_qty(Side::Buy) + book.side_qty(Side::Sell), 20);

        let result = book.submit_ok(make_order(4, Side::Buy, 100, 20, 4));
        let makers: Vec<u64> = result.trades.iter().map(|t| t.maker_id).collect();
        assert_eq!(makers, [1, 3]);
        assert_eq!(book.level_count(Side::Sell), 0);
    }

    #[test]
    fn cancel_of_the_last_order_removes_its_level() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Buy, 100, 10, 1));
        book.submit_ok(make_order(2, Side::Buy, 99, 10, 2));
        book.submit_ok(make_order(3, Side::Buy, 98, 10, 3));
        assert_eq!(book.cancel(2).unwrap().id, 2);
        assert_eq!(book.level_count(Side::Buy), 2);
        assert_eq!(book.cancel(1).unwrap().id, 1);
        assert_eq!(book.best_bid().map(|l| l.price.inner()), Some(98));
    }

    #[test]
    fn cancel_returns_the_open_part_and_fails_after_a_full_fill() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 10, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 10, 2));
        book.submit_ok(make_order(3, Side::Buy, 100, 14, 3));
        assert!(book.cancel(1).is_none(), "order 1 was filled");
        assert_eq!(book.cancel(2).unwrap().qty.inner(), 6);
        assert!(book.cancel(99).is_none());
        assert_eq!(book.side_qty(Side::Buy) + book.side_qty(Side::Sell), 0);
        assert_eq!(book.level_count(Side::Sell), 0);
    }

    fn snapshot(book: &OrderBook) -> (Vec<Level>, Vec<Level>, u128, u128, usize) {
        (
            book.depth(Side::Buy, usize::MAX),
            book.depth(Side::Sell, usize::MAX),
            book.side_qty(Side::Buy),
            book.side_qty(Side::Sell),
            book.len(),
        )
    }

    fn market(id: u64, side: Side, qty: u64) -> MarketOrder {
        MarketOrder {
            id,
            side,
            qty: Qty::new(qty),
            timestamp: id,
            owner: None,
        }
    }

    #[test]
    fn submit_errors_leave_the_book_unchanged() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 10, 1));
        book.submit_ok(make_order(2, Side::Buy, 90, 10, 2));
        let before = snapshot(&book);

        let tifs = [
            TimeInForce::GoodTillCancel,
            TimeInForce::ImmediateOrCancel,
            TimeInForce::FillOrKill,
            TimeInForce::PostOnly,
        ];
        for tif in tifs {
            // A duplicate id that would also trade: nothing may trade.
            let dup = make_order(2, Side::Buy, 100, 5, 3);
            assert_eq!(
                book.submit_with(dup, tif),
                Err(SubmitError::DuplicateOrderId(2))
            );
            let zero = make_order(3, Side::Buy, 100, 0, 3);
            assert_eq!(book.submit_with(zero, tif), Err(SubmitError::ZeroQuantity));
            let free = make_order(3, Side::Sell, 0, 5, 3);
            assert_eq!(book.submit_with(free, tif), Err(SubmitError::ZeroPrice));
            assert_eq!(snapshot(&book), before);
        }
        assert_eq!(
            book.submit_market(market(1, Side::Buy, 5)),
            Err(SubmitError::DuplicateOrderId(1))
        );
        assert_eq!(
            book.submit_market(market(3, Side::Buy, 0)),
            Err(SubmitError::ZeroQuantity)
        );
        assert_eq!(snapshot(&book), before);

        // The id is free again once its order is gone.
        book.cancel(2);
        assert!(book.submit(make_order(2, Side::Buy, 80, 1, 4)).is_ok());
    }

    #[test]
    fn trades_report_the_taker_side_and_what_the_maker_has_left() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Buy, 100, 10, 1));
        let first = book.submit_ok(make_order(2, Side::Sell, 100, 4, 2));
        let second = book.submit_ok(make_order(3, Side::Sell, 100, 6, 3));
        let trades: Vec<_> = first.trades.iter().chain(&second.trades).collect();
        let seen: Vec<_> = trades
            .iter()
            .map(|t| {
                (
                    t.trade_id,
                    t.taker_side,
                    t.qty.inner(),
                    t.maker_remaining.inner(),
                )
            })
            .collect();
        assert_eq!(seen, [(1, Side::Sell, 4, 6), (2, Side::Sell, 6, 0)]);
        assert_eq!(second.trades[0].timestamp, 3);
        assert!(book.order(1).is_none());
    }

    #[test]
    fn immediate_or_cancel_never_rests() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 5, 1));
        let ioc = book
            .submit_with(
                make_order(2, Side::Buy, 101, 8, 2),
                TimeInForce::ImmediateOrCancel,
            )
            .unwrap();
        assert_eq!(ioc.filled().inner(), 5);
        assert_eq!(ioc.cancelled.inner(), 3);
        assert!(ioc.resting.is_none());
        assert!(book.is_empty());

        let miss = book
            .submit_with(
                make_order(3, Side::Buy, 101, 8, 3),
                TimeInForce::ImmediateOrCancel,
            )
            .unwrap();
        assert!(miss.trades.is_empty());
        assert_eq!(miss.cancelled.inner(), 8);
        assert!(book.is_empty());
    }

    #[test]
    fn fill_or_kill_trades_all_or_nothing() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Buy, 100, 5, 1));
        book.submit_ok(make_order(2, Side::Buy, 99, 5, 2));
        book.submit_ok(make_order(3, Side::Buy, 98, 5, 3));
        let before = snapshot(&book);

        // 15 rest in all, but only 10 at 99 or better.
        let kill = book
            .submit_with(
                make_order(4, Side::Sell, 99, 11, 4),
                TimeInForce::FillOrKill,
            )
            .unwrap();
        assert!(kill.trades.is_empty());
        assert_eq!(kill.cancelled.inner(), 11);
        assert_eq!(snapshot(&book), before);

        let fill = book
            .submit_with(
                make_order(5, Side::Sell, 99, 10, 5),
                TimeInForce::FillOrKill,
            )
            .unwrap();
        assert_eq!(fill.filled().inner(), 10);
        assert_eq!(fill.cancelled.inner(), 0);
        assert!(fill.resting.is_none());
        assert_eq!(book.best_bid().map(|l| l.price.inner()), Some(98));
    }

    #[test]
    fn post_only_rests_or_is_cancelled_whole() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 5, 1));
        let before = snapshot(&book);

        let crossing = book
            .submit_with(make_order(2, Side::Buy, 100, 3, 2), TimeInForce::PostOnly)
            .unwrap();
        assert!(crossing.trades.is_empty());
        assert!(crossing.resting.is_none());
        assert_eq!(crossing.cancelled.inner(), 3);
        assert_eq!(snapshot(&book), before);

        let passive = book
            .submit_with(make_order(3, Side::Buy, 99, 3, 3), TimeInForce::PostOnly)
            .unwrap();
        assert_eq!(passive.resting.map(|o| o.qty.inner()), Some(3));
        assert_eq!(passive.cancelled.inner(), 0);
        assert_eq!(book.best_bid().map(|l| l.price.inner()), Some(99));
    }

    #[test]
    fn market_orders_take_any_price_and_never_rest() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Buy, 100, 5, 1));
        book.submit_ok(make_order(2, Side::Buy, 1, 5, 2));
        let result = book.submit_market(market(3, Side::Sell, 12)).unwrap();
        let prices: Vec<u64> = result.trades.iter().map(|t| t.price.inner()).collect();
        assert_eq!(prices, [100, 1]);
        assert_eq!(result.cancelled.inner(), 2);
        assert!(result.resting.is_none());
        assert!(book.is_empty());

        let empty = book.submit_market(market(4, Side::Buy, 7)).unwrap();
        assert!(empty.trades.is_empty());
        assert_eq!(empty.cancelled.inner(), 7);
    }

    #[test]
    fn reduce_keeps_the_queue_position() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 10, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 10, 2));
        let reduced = book.reduce(1, Qty::new(4)).unwrap();
        assert_eq!((reduced.id, reduced.qty.inner()), (1, 4));
        assert_eq!(book.order(1).map(|o| o.qty.inner()), Some(4));
        assert_eq!(book.side_qty(Side::Sell), 14);
        assert_eq!(book.best_ask().map(|l| l.total_qty), Some(14));

        let result = book.submit_ok(make_order(3, Side::Buy, 100, 5, 3));
        let fills: Vec<_> = result
            .trades
            .iter()
            .map(|t| (t.maker_id, t.qty.inner()))
            .collect();
        assert_eq!(fills, [(1, 4), (2, 1)]);
    }

    #[test]
    fn reduce_errors_leave_the_book_unchanged() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Buy, 100, 10, 1));
        let before = snapshot(&book);
        assert_eq!(
            book.reduce(9, Qty::new(1)),
            Err(ReduceError::UnknownOrder(9))
        );
        assert_eq!(book.reduce(1, Qty::new(0)), Err(ReduceError::ZeroQuantity));
        for qty in [10, 11] {
            assert_eq!(
                book.reduce(1, Qty::new(qty)),
                Err(ReduceError::NotSmaller {
                    open: Qty::new(10),
                    requested: Qty::new(qty)
                })
            );
        }
        assert_eq!(snapshot(&book), before);
    }

    #[test]
    fn read_methods_describe_the_book() {
        let mut book = OrderBook::new();
        assert!(book.best_bid().is_none() && book.best_ask().is_none());
        assert!(book.depth(Side::Buy, 5).is_empty());
        book.submit_ok(make_order(1, Side::Buy, 99, 3, 1));
        book.submit_ok(make_order(2, Side::Buy, 100, 4, 2));
        book.submit_ok(make_order(3, Side::Buy, 100, 5, 3));
        book.submit_ok(make_order(4, Side::Sell, 102, 6, 4));
        book.submit_ok(make_order(5, Side::Sell, 101, 7, 5));

        let level = |price, total_qty, orders| Level {
            price: Price::new(price),
            total_qty,
            orders,
        };
        assert_eq!(book.best_bid(), Some(level(100, 9, 2)));
        assert_eq!(book.best_ask(), Some(level(101, 7, 1)));
        assert_eq!(
            book.depth(Side::Buy, 9),
            [level(100, 9, 2), level(99, 3, 1)]
        );
        assert_eq!(book.depth(Side::Sell, 1), [level(101, 7, 1)]);
        assert_eq!(book.depth(Side::Sell, 0), []);
        assert_eq!(book.level_count(Side::Buy), 2);
        assert_eq!(book.level_count(Side::Sell), 2);
        assert_eq!(book.side_qty(Side::Buy), 12);
        assert_eq!(book.side_qty(Side::Sell), 13);
        assert_eq!(book.len(), 5);
        assert_eq!(book.order(3).map(|o| o.qty.inner()), Some(5));
        assert_eq!(book.order(6), None);
    }

    #[test]
    fn totals_do_not_overflow() {
        let mut book = OrderBook::new();
        for id in 1..=3 {
            book.submit_ok(make_order(id, Side::Sell, 100, u64::MAX, id));
        }
        assert_eq!(book.side_qty(Side::Sell), 3 * u128::from(u64::MAX));
        assert_eq!(book.best_ask().unwrap().total_qty, 3 * u128::from(u64::MAX));
        let fok = book
            .submit_with(
                make_order(4, Side::Buy, 100, u64::MAX, 4),
                TimeInForce::FillOrKill,
            )
            .unwrap();
        assert_eq!(fok.filled().inner(), u64::MAX);
        assert_eq!(book.side_qty(Side::Sell), 2 * u128::from(u64::MAX));
    }

    const A: u64 = 1;
    const B: u64 = 2;

    /// A good-till-cancel order of `owner`, with its id as timestamp.
    fn owned(id: u64, side: Side, price: u64, qty: u64, owner: u64) -> Order {
        Order {
            owner: Some(owner),
            ..make_order(id, side, price, qty, id)
        }
    }

    /// (maker id, quantity) of every trade.
    fn fills(result: &MatchResult) -> Vec<(u64, u64)> {
        result
            .trades
            .iter()
            .map(|t| (t.maker_id, t.qty.inner()))
            .collect()
    }

    /// (id, open quantity) of every resting order self-trade prevention cancelled.
    fn cancelled_makers(result: &MatchResult) -> Vec<(u64, u64)> {
        result
            .cancelled_makers
            .iter()
            .map(|o| (o.id, o.qty.inner()))
            .collect()
    }

    /// Sells at 100 from owners B, A and B, in that order, of 2, 3 and 4.
    fn book_with_a_self_trade_in_the_middle(rule: SelfTradePrevention) -> OrderBook {
        let mut book = OrderBook::with_self_trade_prevention(rule);
        book.submit_ok(owned(1, Side::Sell, 100, 2, B));
        book.submit_ok(owned(2, Side::Sell, 100, 3, A));
        book.submit_ok(owned(3, Side::Sell, 100, 4, B));
        book
    }

    #[test]
    fn cancel_taker_cancels_the_rest_of_the_incoming_order() {
        let mut book = book_with_a_self_trade_in_the_middle(SelfTradePrevention::CancelTaker);
        let result = book.submit_ok(owned(4, Side::Buy, 100, 6, A));

        assert_eq!(fills(&result), [(1, 2)]);
        assert_eq!(result.resting, None);
        assert_eq!(result.cancelled, Qty::new(4));
        assert_eq!(result.self_trade_cancelled, Qty::new(4));
        assert_eq!(cancelled_makers(&result), []);
        // Order 2 keeps its place at the front of the queue.
        assert_eq!(book.order(4), None);
        assert_eq!(book.order(2).map(|o| o.qty.inner()), Some(3));
        let next = book.submit_ok(owned(5, Side::Buy, 100, 1, B));
        assert_eq!(fills(&next), [(2, 1)]);
    }

    #[test]
    fn cancel_maker_cancels_resting_orders_and_goes_on() {
        let mut book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelMaker);
        book.submit_ok(owned(1, Side::Sell, 100, 2, A));
        book.submit_ok(owned(2, Side::Sell, 100, 3, B));
        book.submit_ok(owned(3, Side::Sell, 101, 4, A));
        book.submit_ok(owned(4, Side::Sell, 101, 5, B));
        let result = book.submit_ok(owned(5, Side::Buy, 101, 6, A));

        assert_eq!(fills(&result), [(2, 3), (4, 3)]);
        assert_eq!(cancelled_makers(&result), [(1, 2), (3, 4)]);
        assert!(result.cancelled_makers.iter().all(|o| o.owner == Some(A)));
        assert_eq!(result.resting, None);
        assert_eq!(result.cancelled, Qty::new(0));
        assert_eq!(result.self_trade_cancelled, Qty::new(0));
        assert_eq!((book.order(1), book.order(3)), (None, None));
        assert_eq!(book.order(4).map(|o| o.qty.inner()), Some(2));
        assert_eq!(book.level_count(Side::Sell), 1);
        assert_eq!(book.side_qty(Side::Sell), 2);
        assert_eq!(book.len(), 1);
    }

    #[test]
    fn cancel_maker_lets_the_rest_rest_with_its_owner() {
        let mut book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelMaker);
        book.submit_ok(owned(1, Side::Buy, 100, 5, A));
        let result = book.submit_ok(owned(2, Side::Sell, 99, 3, A));

        assert_eq!(fills(&result), []);
        assert_eq!(cancelled_makers(&result), [(1, 5)]);
        let resting = result.resting.unwrap();
        assert_eq!((resting.qty.inner(), resting.owner), (3, Some(A)));
        assert_eq!(book.best_bid(), None);
        assert_eq!(book.order(2), Some(&resting));
    }

    #[test]
    fn cancel_both_cancels_the_maker_and_the_rest_of_the_taker() {
        let mut book = book_with_a_self_trade_in_the_middle(SelfTradePrevention::CancelBoth);
        let result = book.submit_ok(owned(4, Side::Buy, 100, 6, A));

        assert_eq!(fills(&result), [(1, 2)]);
        assert_eq!(cancelled_makers(&result), [(2, 3)]);
        assert_eq!(result.resting, None);
        assert_eq!(result.cancelled, Qty::new(4));
        assert_eq!(result.self_trade_cancelled, Qty::new(4));
        assert_eq!((book.order(2), book.order(4)), (None, None));
        assert_eq!(
            book.best_ask().map(|l| (l.orders, l.total_qty)),
            Some((1, 4))
        );
        assert_eq!(book.len(), 1);
    }

    #[test]
    fn immediate_or_cancel_and_market_orders_follow_the_rule() {
        let mut book = OrderBook::new();
        book.submit_ok(owned(1, Side::Sell, 100, 5, A));
        let before = snapshot(&book);

        let ioc = book
            .submit_with(
                owned(2, Side::Buy, 100, 3, A),
                TimeInForce::ImmediateOrCancel,
            )
            .unwrap();
        let market = book
            .submit_market(MarketOrder {
                owner: Some(A),
                ..market(3, Side::Buy, 4)
            })
            .unwrap();

        for (result, qty) in [(ioc, 3), (market, 4)] {
            assert_eq!(fills(&result), []);
            assert_eq!(result.cancelled, Qty::new(qty));
            assert_eq!(result.self_trade_cancelled, Qty::new(qty));
        }
        assert_eq!(snapshot(&book), before);
    }

    #[test]
    fn only_quantity_stopped_by_the_rule_counts_as_self_trade_cancelled() {
        // A market order that runs out of book after cancelling its owner's
        // order: the part left over is cancelled, but not by the rule.
        let mut book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelMaker);
        book.submit_ok(owned(1, Side::Sell, 100, 5, A));
        book.submit_ok(owned(2, Side::Sell, 101, 1, B));
        let result = book
            .submit_market(MarketOrder {
                owner: Some(A),
                ..market(3, Side::Buy, 3)
            })
            .unwrap();

        assert_eq!(fills(&result), [(2, 1)]);
        assert_eq!(cancelled_makers(&result), [(1, 5)]);
        assert_eq!(result.cancelled, Qty::new(2));
        assert_eq!(result.self_trade_cancelled, Qty::new(0));
        assert!(book.is_empty());
    }

    #[test]
    fn fill_or_kill_counts_only_what_it_can_fill_under_the_rule() {
        use SelfTradePrevention::{CancelBoth, CancelMaker, CancelTaker};
        for rule in [CancelTaker, CancelMaker, CancelBoth] {
            // 2 is in front of the owner's own order: every rule fills it.
            let mut book = book_with_a_self_trade_in_the_middle(rule);
            let small = book
                .submit_with(owned(4, Side::Buy, 100, 2, A), TimeInForce::FillOrKill)
                .unwrap();
            assert_eq!(fills(&small), [(1, 2)], "{rule:?}");
            assert_eq!(cancelled_makers(&small), [], "{rule:?}");

            // 4 fills only if the owner's order is cancelled to reach order 3.
            let mut book = book_with_a_self_trade_in_the_middle(rule);
            let before = snapshot(&book);
            let fok = book
                .submit_with(owned(4, Side::Buy, 100, 4, A), TimeInForce::FillOrKill)
                .unwrap();
            if rule == CancelMaker {
                assert_eq!(fills(&fok), [(1, 2), (3, 2)]);
                assert_eq!(cancelled_makers(&fok), [(2, 3)]);
                assert_eq!(fok.cancelled, Qty::new(0));
            } else {
                assert_eq!(fills(&fok), [], "{rule:?}");
                assert_eq!(cancelled_makers(&fok), [], "{rule:?}");
                assert_eq!(fok.cancelled, Qty::new(4), "{rule:?}");
                assert_eq!(snapshot(&book), before, "{rule:?}");
            }
            assert_eq!(fok.self_trade_cancelled, Qty::new(0), "{rule:?}");

            // 7 is more than the other owner offers: killed under every rule,
            // and the owner's order stays.
            let mut book = book_with_a_self_trade_in_the_middle(rule);
            let before = snapshot(&book);
            let big = book
                .submit_with(owned(4, Side::Buy, 100, 7, A), TimeInForce::FillOrKill)
                .unwrap();
            assert_eq!(fills(&big), [], "{rule:?}");
            assert_eq!(cancelled_makers(&big), [], "{rule:?}");
            assert_eq!(big.cancelled, Qty::new(7), "{rule:?}");
            assert_eq!(snapshot(&book), before, "{rule:?}");
        }
    }

    #[test]
    fn post_only_is_cancelled_as_usual_and_cancels_nothing() {
        use SelfTradePrevention::{CancelBoth, CancelMaker, CancelTaker};
        for rule in [CancelTaker, CancelMaker, CancelBoth] {
            let mut book = OrderBook::with_self_trade_prevention(rule);
            book.submit_ok(owned(1, Side::Sell, 100, 5, A));
            let before = snapshot(&book);
            let post = book
                .submit_with(owned(2, Side::Buy, 100, 3, A), TimeInForce::PostOnly)
                .unwrap();
            assert_eq!(post.cancelled, Qty::new(3));
            assert_eq!(post.self_trade_cancelled, Qty::new(0));
            assert_eq!(cancelled_makers(&post), []);
            assert_eq!(snapshot(&book), before);
        }
    }

    #[test]
    fn orders_without_an_owner_or_with_another_owner_trade() {
        let mut book = OrderBook::with_self_trade_prevention(SelfTradePrevention::CancelBoth);
        book.submit_ok(make_order(1, Side::Sell, 100, 1, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 1, 2));
        book.submit_ok(owned(3, Side::Sell, 100, 1, B));
        book.submit_ok(owned(4, Side::Sell, 100, 1, B));

        // No owner meets no owner; an owner meets no owner; then another owner.
        let none = book.submit_ok(make_order(5, Side::Buy, 100, 1, 5));
        let some = book.submit_ok(owned(6, Side::Buy, 100, 2, A));
        let unowned = book.submit_ok(make_order(7, Side::Buy, 100, 1, 7));
        assert_eq!(fills(&none), [(1, 1)]);
        assert_eq!(fills(&some), [(2, 1), (3, 1)]);
        assert_eq!(fills(&unowned), [(4, 1)]);
        for result in [none, some, unowned] {
            assert_eq!(result.cancelled, Qty::new(0));
            assert_eq!(cancelled_makers(&result), []);
        }
    }

    /// Sells at 100: order 1, then order 2, 5 each.
    fn two_sells() -> OrderBook {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 5, 1));
        book.submit_ok(make_order(2, Side::Sell, 100, 5, 2));
        book
    }

    /// The order that a buy of 1 at 100 with this id takes from.
    fn first_in_queue(book: &mut OrderBook, id: u64) -> u64 {
        book.submit_ok(make_order(id, Side::Buy, 100, 1, id)).trades[0].maker_id
    }

    #[test]
    fn amend_to_a_lower_quantity_keeps_the_place() {
        let mut book = two_sells();
        let result = book.amend(1, Price::new(100), Qty::new(3)).unwrap();

        assert_eq!(result.trades, []);
        assert_eq!(result.resting.map(|o| (o.id, o.qty.inner())), Some((1, 3)));
        assert_eq!(result.cancelled, Qty::new(0));
        assert_eq!(book.side_qty(Side::Sell), 8);
        assert_eq!(first_in_queue(&mut book, 3), 1);
    }

    #[test]
    fn amend_to_the_same_price_and_quantity_changes_nothing() {
        let mut book = two_sells();
        let before = snapshot(&book);
        let result = book.amend(1, Price::new(100), Qty::new(5)).unwrap();

        assert_eq!(result.resting, Some(make_order(1, Side::Sell, 100, 5, 1)));
        assert_eq!(snapshot(&book), before);
        assert_eq!(first_in_queue(&mut book, 3), 1);
    }

    #[test]
    fn amend_to_a_higher_quantity_goes_to_the_back() {
        let mut book = two_sells();
        let result = book.amend(1, Price::new(100), Qty::new(8)).unwrap();

        assert_eq!(result.trades, []);
        assert_eq!(result.resting.map(|o| o.qty.inner()), Some(8));
        assert_eq!(book.side_qty(Side::Sell), 13);
        assert_eq!(book.len(), 2);
        assert_eq!(first_in_queue(&mut book, 3), 2);
    }

    #[test]
    fn amend_to_a_new_price_goes_to_the_back_there() {
        let mut book = two_sells();
        book.submit_ok(make_order(3, Side::Sell, 101, 5, 3));
        let result = book.amend(1, Price::new(101), Qty::new(5)).unwrap();

        assert_eq!(result.trades, []);
        assert_eq!(result.resting.map(|o| o.price.inner()), Some(101));
        let levels: Vec<(u64, usize)> = book
            .depth(Side::Sell, 9)
            .iter()
            .map(|l| (l.price.inner(), l.orders))
            .collect();
        assert_eq!(levels, [(100, 1), (101, 2)]);
        // Order 2 is alone at 100; at 101, order 3 is ahead of order 1.
        let sweep = book.submit_ok(make_order(4, Side::Buy, 101, 15, 4));
        assert_eq!(fills(&sweep), [(2, 5), (3, 5), (1, 5)]);
    }

    #[test]
    fn amend_that_crosses_trades_at_once_and_rests_the_rest() {
        let mut book = OrderBook::new();
        book.submit_ok(make_order(1, Side::Sell, 100, 5, 77));
        book.submit_ok(make_order(2, Side::Buy, 98, 4, 2));
        book.submit_ok(make_order(3, Side::Buy, 97, 2, 3));
        let result = book.amend(1, Price::new(97), Qty::new(8)).unwrap();

        let trades: Vec<_> = result
            .trades
            .iter()
            .map(|t| {
                (
                    t.maker_id,
                    t.price.inner(),
                    t.qty.inner(),
                    t.taker_id,
                    t.taker_side,
                    t.timestamp,
                )
            })
            .collect();
        assert_eq!(
            trades,
            [(2, 98, 4, 1, Side::Sell, 77), (3, 97, 2, 1, Side::Sell, 77)]
        );
        assert_eq!(result.resting, Some(make_order(1, Side::Sell, 97, 2, 77)));
        assert_eq!(book.best_bid(), None);
        assert_eq!(book.order(1), result.resting.as_ref());
    }

    #[test]
    fn amend_keeps_the_id_side_timestamp_and_owner() {
        let mut book = OrderBook::new();
        let order = Order {
            owner: Some(A),
            ..make_order(1, Side::Buy, 100, 5, 77)
        };
        book.submit_ok(order);
        for (price, qty) in [(100, 4), (100, 9), (95, 9)] {
            let expected = Order {
                price: Price::new(price),
                qty: Qty::new(qty),
                ..order
            };
            let result = book.amend(1, Price::new(price), Qty::new(qty)).unwrap();
            assert_eq!(result.resting, Some(expected));
            assert_eq!(book.order(1), Some(&expected));
        }
    }

    #[test]
    fn amend_that_crosses_follows_the_self_trade_rule() {
        let mut book = OrderBook::new();
        book.submit_ok(owned(1, Side::Sell, 100, 5, A));
        book.submit_ok(owned(2, Side::Buy, 98, 3, A));
        let result = book.amend(2, Price::new(100), Qty::new(3)).unwrap();

        assert_eq!(result.trades, []);
        assert_eq!(result.cancelled, Qty::new(3));
        assert_eq!(result.self_trade_cancelled, Qty::new(3));
        assert_eq!(book.order(2), None);
        assert_eq!(book.order(1).map(|o| o.qty.inner()), Some(5));
    }

    #[test]
    fn amend_errors_leave_the_book_unchanged() {
        let mut book = two_sells();
        // Fills order 1.
        book.submit_ok(make_order(3, Side::Buy, 100, 5, 3));
        let before = snapshot(&book);
        let (p, q) = (Price::new, Qty::new);

        assert_eq!(
            book.amend(1, p(100), q(1)),
            Err(AmendError::UnknownOrder(1))
        );
        assert_eq!(book.amend(9, p(0), q(0)), Err(AmendError::UnknownOrder(9)));
        assert_eq!(book.amend(2, p(0), q(0)), Err(AmendError::ZeroQuantity));
        assert_eq!(book.amend(2, p(0), q(1)), Err(AmendError::ZeroPrice));
        assert_eq!(snapshot(&book), before);
    }
}
