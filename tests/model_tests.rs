//! Compares the order book with a deliberately naive reference book.
//!
//! The reference keeps every resting order in one unsorted list with an arrival
//! number and scans all of it for each fill, so it shares no data structure
//! with the real book. Random flows mix every order type with cancels, reduces,
//! duplicate ids and invalid orders. After every step the test compares the
//! outcome and the whole visible state of both books.

use high_performance_matching_engine::{
    Level, MarketOrder, MatchResult, Order, OrderBook, Price, Qty, ReduceError, Side, SubmitError,
    TimeInForce,
};
use proptest::prelude::*;

/// (trade_id, maker_id, taker_id, taker_side, price, qty, maker_remaining, timestamp)
type Fill = (u64, u64, u64, Side, u64, u64, u64, u64);
/// (id, side, price, qty, timestamp)
type Rest = (u64, Side, u64, u64, u64);
/// Fills, resting part and cancelled quantity of one accepted order.
type Accepted = (Vec<Fill>, Option<Rest>, u64);

#[derive(Debug, Clone, Copy)]
enum Kind {
    Limit(TimeInForce),
    Market,
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Submit {
        id: u64,
        side: Side,
        kind: Kind,
        price: u64,
        qty: u64,
        timestamp: u64,
    },
    Cancel(u64),
    Reduce(u64, u64),
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Submitted(Result<Accepted, SubmitError>),
    Cancelled(Option<Rest>),
    Reduced(Result<Rest, ReduceError>),
}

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
    fn position(&self, id: u64) -> Option<usize> {
        self.resting.iter().position(|r| r.order.0 == id)
    }

    /// Whether a taker on `taker` side with this limit (`None`: any price)
    /// accepts a maker at `price`.
    fn acceptable(taker: Side, limit: Option<u64>, price: u64) -> bool {
        match (taker, limit) {
            (_, None) => true,
            (Side::Buy, Some(limit)) => price <= limit,
            (Side::Sell, Some(limit)) => price >= limit,
        }
    }

    /// Position of the order the taker must fill next, if any.
    fn next_maker(&self, taker: Side, limit: Option<u64>) -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, candidate) in self.resting.iter().enumerate() {
            let (_, side, price, _, _) = candidate.order;
            if side == taker || !Self::acceptable(taker, limit, price) {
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

    fn submit(
        &mut self,
        id: u64,
        side: Side,
        kind: Kind,
        price: u64,
        qty: u64,
        timestamp: u64,
    ) -> Result<Accepted, SubmitError> {
        let limit = match kind {
            Kind::Limit(_) => Some(price),
            Kind::Market => None,
        };
        if qty == 0 {
            return Err(SubmitError::ZeroQuantity);
        }
        if limit == Some(0) {
            return Err(SubmitError::ZeroPrice);
        }
        if self.position(id).is_some() {
            return Err(SubmitError::DuplicateOrderId(id));
        }
        let refuse = match kind {
            Kind::Limit(TimeInForce::PostOnly) => self.next_maker(side, limit).is_some(),
            Kind::Limit(TimeInForce::FillOrKill) => {
                let available: u128 = self
                    .resting
                    .iter()
                    .filter(|r| r.order.1 != side && Self::acceptable(side, limit, r.order.2))
                    .map(|r| u128::from(r.order.3))
                    .sum();
                available < u128::from(qty)
            }
            _ => false,
        };
        if refuse {
            return Ok((Vec::new(), None, qty));
        }

        let mut left = qty;
        let mut fills = Vec::new();
        while left > 0 {
            let Some(i) = self.next_maker(side, limit) else {
                break;
            };
            let (maker_id, _, maker_price, available, _) = self.resting[i].order;
            let fill = left.min(available);
            self.trades += 1;
            fills.push((
                self.trades,
                maker_id,
                id,
                side,
                maker_price,
                fill,
                available - fill,
                timestamp,
            ));
            left -= fill;
            if fill == available {
                self.resting.swap_remove(i);
            } else {
                self.resting[i].order.3 -= fill;
            }
        }
        if left == 0 {
            return Ok((fills, None, 0));
        }
        match kind {
            Kind::Limit(TimeInForce::GoodTillCancel | TimeInForce::PostOnly) => {
                let order = (id, side, price, left, timestamp);
                self.arrivals += 1;
                self.resting.push(Resting {
                    arrival: self.arrivals,
                    order,
                });
                Ok((fills, Some(order), 0))
            }
            _ => Ok((fills, None, left)),
        }
    }

    fn cancel(&mut self, id: u64) -> Option<Rest> {
        let i = self.position(id)?;
        Some(self.resting.swap_remove(i).order)
    }

    fn reduce(&mut self, id: u64, new_qty: u64) -> Result<Rest, ReduceError> {
        let i = self.position(id).ok_or(ReduceError::UnknownOrder(id))?;
        if new_qty == 0 {
            return Err(ReduceError::ZeroQuantity);
        }
        let open = self.resting[i].order.3;
        if new_qty >= open {
            return Err(ReduceError::NotSmaller {
                open: Qty::new(open),
                requested: Qty::new(new_qty),
            });
        }
        self.resting[i].order.3 = new_qty;
        Ok(self.resting[i].order)
    }

    fn apply(&mut self, op: Op) -> Outcome {
        match op {
            Op::Submit {
                id,
                side,
                kind,
                price,
                qty,
                timestamp,
            } => Outcome::Submitted(self.submit(id, side, kind, price, qty, timestamp)),
            Op::Cancel(id) => Outcome::Cancelled(self.cancel(id)),
            Op::Reduce(id, qty) => Outcome::Reduced(self.reduce(id, qty)),
        }
    }

    /// (price, total quantity, order count) of every level on one side, best first.
    fn levels(&self, wanted: Side) -> Vec<(u64, u128, usize)> {
        let mut levels: Vec<(u64, u128, usize)> = Vec::new();
        let mut prices: Vec<u64> = self
            .resting
            .iter()
            .filter(|r| r.order.1 == wanted)
            .map(|r| r.order.2)
            .collect();
        prices.sort_unstable();
        prices.dedup();
        if wanted == Side::Buy {
            prices.reverse();
        }
        for price in prices {
            let at_price = self
                .resting
                .iter()
                .filter(|r| r.order.1 == wanted && r.order.2 == price);
            let total = at_price.clone().map(|r| u128::from(r.order.3)).sum();
            levels.push((price, total, at_price.count()));
        }
        levels
    }
}

fn rest_of(order: &Order) -> Rest {
    (
        order.id,
        order.side,
        order.price.inner(),
        order.qty.inner(),
        order.timestamp,
    )
}

fn accepted(result: MatchResult) -> Accepted {
    let fills = result
        .trades
        .iter()
        .map(|t| {
            (
                t.trade_id,
                t.maker_id,
                t.taker_id,
                t.taker_side,
                t.price.inner(),
                t.qty.inner(),
                t.maker_remaining.inner(),
                t.timestamp,
            )
        })
        .collect();
    (
        fills,
        result.resting.as_ref().map(rest_of),
        result.cancelled.inner(),
    )
}

fn apply(book: &mut OrderBook, op: Op) -> Outcome {
    match op {
        Op::Submit {
            id,
            side,
            kind,
            price,
            qty,
            timestamp,
        } => {
            let qty = Qty::new(qty);
            let result = match kind {
                Kind::Limit(tif) => {
                    let order = Order {
                        id,
                        side,
                        price: Price::new(price),
                        qty,
                        timestamp,
                    };
                    book.submit_with(order, tif)
                }
                Kind::Market => book.submit_market(MarketOrder {
                    id,
                    side,
                    qty,
                    timestamp,
                }),
            };
            Outcome::Submitted(result.map(accepted))
        }
        Op::Cancel(id) => Outcome::Cancelled(book.cancel(id).as_ref().map(rest_of)),
        Op::Reduce(id, qty) => Outcome::Reduced(
            book.reduce(id, Qty::new(qty))
                .as_ref()
                .map(rest_of)
                .map_err(|e| *e),
        ),
    }
}

fn levels_of(book: &OrderBook, side: Side) -> Vec<(u64, u128, usize)> {
    book.depth(side, usize::MAX)
        .iter()
        .map(|level: &Level| (level.price.inner(), level.total_qty, level.orders))
        .collect()
}

fn step(book: &mut OrderBook, reference: &mut ReferenceBook, op: Op) -> Result<(), TestCaseError> {
    let got = apply(book, op);
    let expected = reference.apply(op);
    prop_assert_eq!(got, expected, "outcome of {:?}", op);

    for side in [Side::Buy, Side::Sell] {
        let levels = reference.levels(side);
        let best = match side {
            Side::Buy => book.best_bid(),
            Side::Sell => book.best_ask(),
        };
        let best = best.map(|level| (level.price.inner(), level.total_qty, level.orders));
        prop_assert_eq!(best, levels.first().copied(), "best {:?} level", side);
        prop_assert_eq!(book.level_count(side), levels.len());
        let total: u128 = levels.iter().map(|level| level.1).sum();
        prop_assert_eq!(book.side_qty(side), total);
        prop_assert_eq!(levels_of(book, side), levels, "{:?} levels", side);
    }
    prop_assert_eq!(book.len(), reference.resting.len());
    prop_assert_eq!(book.is_empty(), reference.resting.is_empty());

    let id = match op {
        Op::Submit { id, .. } | Op::Cancel(id) | Op::Reduce(id, _) => id,
    };
    let expected_order = reference.position(id).map(|i| reference.resting[i].order);
    prop_assert_eq!(book.order(id).map(rest_of), expected_order);
    Ok(())
}

/// One random step: (action, is_buy, price, qty, time in force, pick, timestamp, zero price).
type Step = (u8, bool, u64, u64, u8, u64, u64, bool);

/// Timestamps are random on purpose: priority is arrival order, so they must
/// not influence matching.
fn flow(
    prices: std::ops::RangeInclusive<u64>,
    quantities: std::ops::RangeInclusive<u64>,
) -> impl Strategy<Value = Vec<Step>> {
    prop::collection::vec(
        (
            0..100u8,
            any::<bool>(),
            prices,
            quantities,
            0..20u8,
            any::<u64>(),
            any::<u64>(),
            prop::bool::weighted(0.02),
        ),
        1..400,
    )
}

fn check(steps: Vec<Step>, drain_sizes: Vec<u64>) -> Result<(), TestCaseError> {
    let mut book = OrderBook::new();
    let mut reference = ReferenceBook::default();
    let mut used: Vec<u64> = Vec::new();
    let mut next_id = 0;

    for (action, is_buy, price, qty, tif, pick, timestamp, zero_price) in steps {
        let side = if is_buy { Side::Buy } else { Side::Sell };
        let earlier = (!used.is_empty()).then(|| used[(pick % used.len() as u64) as usize]);
        let tif = match tif {
            0..=10 => TimeInForce::GoodTillCancel,
            11..=13 => TimeInForce::ImmediateOrCancel,
            14..=16 => TimeInForce::FillOrKill,
            _ => TimeInForce::PostOnly,
        };
        let op = match (action, earlier) {
            (70..=84, Some(id)) => Op::Cancel(id),
            (85..=94, Some(id)) => Op::Reduce(id, qty),
            (95..=99, Some(id)) => Op::Submit {
                id,
                side,
                kind: Kind::Limit(tif),
                price,
                qty,
                timestamp,
            },
            _ => {
                next_id += 1;
                used.push(next_id);
                let kind = if (60..70).contains(&action) {
                    Kind::Market
                } else {
                    Kind::Limit(tif)
                };
                let price = if zero_price { 0 } else { price };
                Op::Submit {
                    id: next_id,
                    side,
                    kind,
                    price,
                    qty,
                    timestamp,
                }
            }
        };
        step(&mut book, &mut reference, op)?;
    }

    // Empty both sides with market orders in small pieces so every queue is
    // checked to its end.
    let mut sizes = drain_sizes.into_iter().cycle();
    for taker in [Side::Buy, Side::Sell] {
        while reference.resting.iter().any(|r| r.order.1 != taker) {
            next_id += 1;
            let op = Op::Submit {
                id: next_id,
                side: taker,
                kind: Kind::Market,
                price: 0,
                qty: sizes.next().unwrap(),
                timestamp: next_id,
            };
            step(&mut book, &mut reference, op)?;
        }
    }
    prop_assert!(book.is_empty());
    Ok(())
}

proptest! {
    /// Few price levels: long queues and many partial fills.
    #[test]
    fn prop_matches_reference_narrow_band(
        steps in flow(95..=105, 0..=100),
        drain_sizes in prop::collection::vec(1..=150u64, 1..20),
    ) {
        check(steps, drain_sizes)?;
    }

    /// Many price levels: short queues and frequent level changes.
    #[test]
    fn prop_matches_reference_wide_band(
        steps in flow(1..=5000, 0..=100),
        drain_sizes in prop::collection::vec(1..=150u64, 1..20),
    ) {
        check(steps, drain_sizes)?;
    }

    /// Prices and quantities as large as real scaled ones.
    #[test]
    fn prop_matches_reference_large_numbers(
        steps in flow(1..=1 << 45, 0..=1 << 50),
        drain_sizes in prop::collection::vec(1 << 45..=1u64 << 50, 1..20),
    ) {
        check(steps, drain_sizes)?;
    }
}

/// Queues and level counts that random flow rarely reaches.
#[test]
fn deep_book_matches_reference() {
    for taker_buys in [true, false] {
        let rest = !taker_buys;
        // Action 0 is a new good-till-cancel limit order (time in force 0).
        let queue = (0..300).map(|i| (0, rest, 1000, i % 7 + 1, 0, 0, i, false));
        let levels = (0..700).map(|i| (0, rest, 1001 + i * 37 % 700, 5, 0, 0, i, false));
        let sweep = [(
            0,
            taker_buys,
            if taker_buys { 1500 } else { 1200 },
            2500,
            0,
            0,
            0,
            false,
        )];
        let steps = queue.chain(levels).chain(sweep).collect();
        check(steps, vec![3, 1, 40]).unwrap();
    }
}
