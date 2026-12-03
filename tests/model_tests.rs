//! Compares the order book with a deliberately naive reference book.
//!
//! The reference keeps every resting order in one unsorted list and scans all of
//! it for each fill, so it shares no data structure with the real book.

use high_performance_matching_engine::order::Order;
use high_performance_matching_engine::order_book::OrderBook;
use high_performance_matching_engine::price::Price;
use high_performance_matching_engine::qty::Qty;
use high_performance_matching_engine::side::Side;
use proptest::prelude::*;

/// (trade_id, maker_id, taker_id, price, qty, timestamp)
type Fill = (u64, u64, u64, u64, u64, u64);
/// (id, side, price, qty, timestamp)
type Rest = (u64, Side, u64, u64, u64);

struct Resting {
    arrival: u64,
    order: Rest,
}

#[derive(Default)]
struct ReferenceBook {
    resting: Vec<Resting>,
    arrivals: u64,
    trades: u64,
}

impl ReferenceBook {
    /// Position of the order the taker must fill next, if any price is acceptable.
    fn next_maker(&self, taker: Side, limit: u64) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, candidate) in self.resting.iter().enumerate() {
            let (_, side, price, _, _) = candidate.order;
            let acceptable = match taker {
                Side::Buy => price <= limit,
                Side::Sell => price >= limit,
            };
            if side == taker || !acceptable {
                continue;
            }
            let better = match best {
                None => true,
                Some(b) => {
                    let best_price = self.resting[b].order.2;
                    if price == best_price {
                        candidate.arrival < self.resting[b].arrival
                    } else if taker == Side::Buy {
                        price < best_price
                    } else {
                        price > best_price
                    }
                }
            };
            if better {
                best = Some(i);
            }
        }
        best
    }

    fn submit(&mut self, order: Rest) -> (Vec<Fill>, Option<Rest>) {
        let (id, side, limit, mut left, timestamp) = order;
        let mut fills = Vec::new();
        while left > 0 {
            let Some(i) = self.next_maker(side, limit) else {
                break;
            };
            let (maker_id, _, price, available, _) = self.resting[i].order;
            let qty = left.min(available);
            self.trades += 1;
            fills.push((self.trades, maker_id, id, price, qty, timestamp));
            left -= qty;
            if qty == available {
                self.resting.swap_remove(i);
            } else {
                self.resting[i].order.3 -= qty;
            }
        }
        if left == 0 {
            return (fills, None);
        }
        let order = (id, side, limit, left, timestamp);
        self.arrivals += 1;
        self.resting.push(Resting {
            arrival: self.arrivals,
            order,
        });
        (fills, Some(order))
    }

    /// Distinct resting prices on one side, lowest first.
    fn prices(&self, wanted: Side) -> Vec<u64> {
        let mut prices: Vec<u64> = self
            .resting
            .iter()
            .filter(|resting| resting.order.1 == wanted)
            .map(|resting| resting.order.2)
            .collect();
        prices.sort_unstable();
        prices.dedup();
        prices
    }
}

fn submit_and_compare(
    book: &mut OrderBook,
    reference: &mut ReferenceBook,
    order: Rest,
) -> Result<(), TestCaseError> {
    let (id, side, price, qty, timestamp) = order;
    let result = book.submit(Order {
        id,
        side,
        price: Price::new(price),
        qty: Qty::new(qty),
        timestamp,
    });
    let fills: Vec<Fill> = result
        .trades
        .iter()
        .map(|t| {
            (
                t.trade_id,
                t.maker_id,
                t.taker_id,
                t.price.inner(),
                t.qty.inner(),
                t.timestamp,
            )
        })
        .collect();
    let rest = result
        .resting
        .map(|o| (o.id, o.side, o.price.inner(), o.qty.inner(), o.timestamp));
    let (expected_fills, expected_rest) = reference.submit(order);
    prop_assert_eq!(fills, expected_fills, "fills for {:?}", order);
    prop_assert_eq!(rest, expected_rest, "resting part of {:?}", order);

    let bids = reference.prices(Side::Buy);
    let asks = reference.prices(Side::Sell);
    prop_assert_eq!(book.best_bid_price(), bids.last().copied());
    prop_assert_eq!(book.best_ask_price(), asks.first().copied());
    prop_assert_eq!(book.bid_levels(), bids.len());
    prop_assert_eq!(book.ask_levels(), asks.len());
    let total: u64 = reference.resting.iter().map(|r| r.order.3).sum();
    prop_assert_eq!(book.total_book_qty(), total);
    Ok(())
}

/// Timestamps are random on purpose: priority is submission order, so they must
/// not influence matching.
fn flow(
    prices: std::ops::RangeInclusive<u64>,
    quantities: std::ops::RangeInclusive<u64>,
) -> impl Strategy<Value = Vec<(bool, u64, u64, u64)>> {
    prop::collection::vec((any::<bool>(), prices, quantities, any::<u64>()), 1..400)
}

/// `ids` is how many different order ids are used before they repeat.
fn check(
    orders: Vec<(bool, u64, u64, u64)>,
    drain_sizes: Vec<u64>,
    ids: u64,
) -> Result<(), TestCaseError> {
    let mut book = OrderBook::new();
    let mut reference = ReferenceBook::default();
    let mut count = 0;
    let mut next_id = || {
        count += 1;
        count % ids + 1
    };
    for (is_buy, price, qty, timestamp) in orders {
        let id = next_id();
        let side = if is_buy { Side::Buy } else { Side::Sell };
        submit_and_compare(&mut book, &mut reference, (id, side, price, qty, timestamp))?;
    }

    // Empty both sides in small pieces so every queue is checked to its end.
    let mut sizes = drain_sizes.into_iter().cycle();
    for (taker, limit) in [(Side::Buy, u64::MAX), (Side::Sell, 0)] {
        loop {
            let left: u64 = reference
                .resting
                .iter()
                .filter(|r| r.order.1 != taker)
                .map(|r| r.order.3)
                .sum();
            if left == 0 {
                break;
            }
            let id = next_id();
            let qty = sizes.next().unwrap().min(left);
            submit_and_compare(&mut book, &mut reference, (id, taker, limit, qty, id))?;
        }
    }
    prop_assert_eq!(book.total_book_qty(), 0);
    Ok(())
}

proptest! {
    /// Few price levels: long queues and many partial fills.
    #[test]
    fn prop_matches_reference_narrow_band(
        orders in flow(95..=105, 0..=100),
        drain_sizes in prop::collection::vec(1..=150u64, 1..20),
    ) {
        check(orders, drain_sizes, u64::MAX)?;
    }

    /// Many price levels: short queues and frequent level changes.
    #[test]
    fn prop_matches_reference_wide_band(
        orders in flow(1..=5000, 0..=100),
        drain_sizes in prop::collection::vec(1..=150u64, 1..20),
    ) {
        check(orders, drain_sizes, u64::MAX)?;
    }
    /// Prices and quantities as large as real scaled ones, and repeated ids.
    #[test]
    fn prop_matches_reference_large_numbers(
        orders in flow(1..=1 << 45, 0..=1 << 50),
        drain_sizes in prop::collection::vec(1 << 45..=1u64 << 50, 1..20),
    ) {
        check(orders, drain_sizes, 7)?;
    }
}

/// Queues and level counts that random flow rarely reaches.
#[test]
fn deep_book_matches_reference() {
    for taker_buys in [true, false] {
        let rest = !taker_buys;
        let queue = (0..300).map(|i| (rest, 1000, i % 7 + 1, i));
        let levels = (0..700).map(|i| (rest, 1001 + i * 37 % 700, 5, i));
        let sweep = [(taker_buys, if taker_buys { 1500 } else { 1200 }, 2500, 0)];
        let orders = queue.chain(levels).chain(sweep).collect();
        check(orders, vec![3, 1, 40], u64::MAX).unwrap();
    }
}
