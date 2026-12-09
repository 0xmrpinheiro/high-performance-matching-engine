//! Invariants that must hold after every operation, for every order type.

use std::collections::HashMap;

use high_performance_matching_engine::{
    Level, MarketOrder, Order, OrderBook, Price, Qty, SelfTradePrevention, Side, TimeInForce,
};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy)]
enum Op {
    Limit(Order, TimeInForce),
    Market(MarketOrder),
    Cancel(u64),
    Reduce(u64, Qty),
    Amend(u64, Price, Qty),
}

fn tif() -> impl Strategy<Value = TimeInForce> {
    prop_oneof![
        3 => Just(TimeInForce::GoodTillCancel),
        1 => Just(TimeInForce::ImmediateOrCancel),
        1 => Just(TimeInForce::FillOrKill),
        1 => Just(TimeInForce::PostOnly),
    ]
}

fn rule() -> impl Strategy<Value = SelfTradePrevention> {
    prop_oneof![
        Just(SelfTradePrevention::CancelTaker),
        Just(SelfTradePrevention::CancelMaker),
        Just(SelfTradePrevention::CancelBoth),
    ]
}

/// Random operations. Orders get ids 1, 2, 3, ... in order; cancels, reduces
/// and amends name a random id up to 60, so they hit resting, filled and
/// unknown orders. Zero prices and quantities appear too, and must be refused. Half
/// the orders have one of three owners.
fn ops() -> impl Strategy<Value = Vec<Op>> {
    let side = any::<bool>().prop_map(|buy| if buy { Side::Buy } else { Side::Sell });
    let owner = prop::option::of(1..=3u64);
    let op = prop_oneof![
        6 => (side.clone(), 0..1000u64, 0..1000u64, tif(), owner.clone()).prop_map(
            |(side, price, qty, tif, owner)| {
                let order = Order {
                    id: 0,
                    side,
                    price: Price::new(price),
                    qty: Qty::new(qty),
                    timestamp: 0,
                    owner,
                };
                Op::Limit(order, tif)
            }
        ),
        1 => (side, 0..3000u64, owner).prop_map(|(side, qty, owner)| Op::Market(MarketOrder {
            id: 0,
            side,
            qty: Qty::new(qty),
            timestamp: 0,
            owner,
        })),
        2 => (1..60u64).prop_map(Op::Cancel),
        2 => (1..60u64, 0..1000u64).prop_map(|(id, qty)| Op::Reduce(id, Qty::new(qty))),
        2 => (1..60u64, 0..1000u64, 0..1000u64)
            .prop_map(|(id, price, qty)| Op::Amend(id, Price::new(price), Qty::new(qty))),
    ];
    prop::collection::vec(op, 1..60).prop_map(|mut ops| {
        let mut next_id = 0;
        for op in &mut ops {
            match op {
                Op::Limit(order, _) => {
                    next_id += 1;
                    order.id = next_id;
                    order.timestamp = next_id;
                }
                Op::Market(order) => {
                    next_id += 1;
                    order.id = next_id;
                    order.timestamp = next_id;
                }
                Op::Cancel(_) | Op::Reduce(..) | Op::Amend(..) => {}
            }
        }
        ops
    })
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

fn crossed(book: &OrderBook) -> bool {
    match (book.best_bid(), book.best_ask()) {
        (Some(bid), Some(ask)) => bid.price >= ask.price,
        _ => false,
    }
}

proptest! {
    /// Every unit of quantity submitted is, at every moment, in exactly one
    /// place: resting in the book, traded (once for the taker and once for the
    /// maker), cancelled by its time in force or by self-trade prevention,
    /// removed by `cancel`, or removed by `reduce`. An amend counts as a cancel
    /// of the open quantity and a submit of the new one. Each result also adds
    /// up on its own.
    #[test]
    fn prop_quantity_is_conserved(ops in ops(), rule in rule()) {
        let mut book = OrderBook::with_self_trade_prevention(rule);
        let (mut submitted, mut traded, mut expired, mut cancelled, mut reduced) =
            (0u128, 0u128, 0u128, 0u128, 0u128);
        let mut makers_cancelled = 0u128;
        for op in ops {
            let result = match op {
                Op::Limit(order, tif) => book.submit_with(order, tif).map(|r| (r, order.qty)),
                Op::Market(order) => book.submit_market(order).map(|r| (r, order.qty)),
                Op::Cancel(id) => {
                    if let Some(order) = book.cancel(id) {
                        cancelled += u128::from(order.qty.inner());
                    }
                    continue;
                }
                Op::Reduce(id, qty) => {
                    let open = book.order(id).map(|order| order.qty);
                    if book.reduce(id, qty).is_ok() {
                        reduced += u128::from(open.unwrap().inner() - qty.inner());
                    }
                    continue;
                }
                Op::Amend(id, price, qty) => {
                    let open = book.order(id).map(|order| u128::from(order.qty.inner()));
                    let Ok(result) = book.amend(id, price, qty) else { continue };
                    cancelled += open.unwrap();
                    Ok((result, qty))
                }
            };
            let Ok((result, qty)) = result else { continue };
            let resting = result.resting.map_or(0, |order| order.qty.inner());
            prop_assert_eq!(
                u128::from(result.filled().inner()) + u128::from(resting) + u128::from(result.cancelled.inner()),
                u128::from(qty.inner())
            );
            prop_assert!(result.self_trade_cancelled <= result.cancelled);
            submitted += u128::from(qty.inner());
            traded += u128::from(result.filled().inner());
            expired += u128::from(result.cancelled.inner());
            makers_cancelled += result
                .cancelled_makers
                .iter()
                .map(|order| u128::from(order.qty.inner()))
                .sum::<u128>();
            let in_book = book.side_qty(Side::Buy) + book.side_qty(Side::Sell);
            prop_assert_eq!(
                in_book + 2 * traded + expired + makers_cancelled + cancelled + reduced,
                submitted
            );
        }
    }

    /// A refused order or reduce changes nothing.
    #[test]
    fn prop_errors_leave_the_book_unchanged(ops in ops(), rule in rule()) {
        let mut book = OrderBook::with_self_trade_prevention(rule);
        for op in ops {
            let before = snapshot(&book);
            let refused = match op {
                Op::Limit(order, tif) => book.submit_with(order, tif).is_err(),
                Op::Market(order) => book.submit_market(order).is_err(),
                Op::Cancel(id) => book.cancel(id).is_none(),
                Op::Reduce(id, qty) => book.reduce(id, qty).is_err(),
                Op::Amend(id, price, qty) => book.amend(id, price, qty).is_err(),
            };
            if refused {
                prop_assert_eq!(snapshot(&book), before, "{:?}", op);
            }
        }
    }

    /// The best bid stays below the best ask, and every trade is at a price the
    /// taker accepts, best price first.
    #[test]
    fn prop_prices_stay_in_order(ops in ops(), rule in rule()) {
        let mut book = OrderBook::with_self_trade_prevention(rule);
        for op in ops {
            let (result, side, limit) = match op {
                Op::Limit(order, tif) => {
                    (book.submit_with(order, tif).ok(), order.side, Some(order.price))
                }
                Op::Market(order) => (book.submit_market(order).ok(), order.side, None),
                Op::Amend(id, price, qty) => match book.order(id).map(|order| order.side) {
                    Some(side) => (book.amend(id, price, qty).ok(), side, Some(price)),
                    None => {
                        prop_assert!(book.amend(id, price, qty).is_err());
                        continue;
                    }
                },
                Op::Cancel(id) => {
                    book.cancel(id);
                    prop_assert!(!crossed(&book));
                    continue;
                }
                Op::Reduce(id, qty) => {
                    let _ = book.reduce(id, qty);
                    continue;
                }
            };
            prop_assert!(!crossed(&book), "crossed after {:?}", op);
            let Some(result) = result else { continue };
            for pair in result.trades.windows(2) {
                match side {
                    Side::Buy => prop_assert!(pair[0].price <= pair[1].price),
                    Side::Sell => prop_assert!(pair[0].price >= pair[1].price),
                }
            }
            if let (Some(limit), Some(last)) = (limit, result.trades.last()) {
                match side {
                    Side::Buy => prop_assert!(last.price <= limit),
                    Side::Sell => prop_assert!(last.price >= limit),
                }
            }
        }
    }

    /// No owner ever trades with itself, and every resting order that
    /// self-trade prevention cancels belongs to the incoming order's owner and
    /// leaves the book.
    #[test]
    fn prop_no_owner_trades_with_itself(ops in ops(), rule in rule()) {
        let mut book = OrderBook::with_self_trade_prevention(rule);
        let mut owners: HashMap<u64, Option<u64>> = HashMap::new();
        for op in ops {
            let (result, id, owner) = match op {
                Op::Limit(order, tif) => (book.submit_with(order, tif).ok(), order.id, order.owner),
                Op::Market(order) => (book.submit_market(order).ok(), order.id, order.owner),
                // An amended order keeps its owner.
                Op::Amend(id, price, qty) => match book.order(id).map(|order| order.owner) {
                    Some(owner) => (book.amend(id, price, qty).ok(), id, owner),
                    None => continue,
                },
                Op::Cancel(_) | Op::Reduce(..) => continue,
            };
            let Some(result) = result else { continue };
            owners.insert(id, owner);
            for trade in &result.trades {
                let maker = owners[&trade.maker_id];
                prop_assert!(owner.is_none() || maker != owner, "{:?} traded with itself", owner);
            }
            for maker in &result.cancelled_makers {
                prop_assert!(owner.is_some());
                prop_assert_eq!(maker.owner, owner);
                prop_assert_eq!(book.order(maker.id), None);
            }
            if rule == SelfTradePrevention::CancelTaker {
                prop_assert!(result.cancelled_makers.is_empty());
            }
            if rule == SelfTradePrevention::CancelMaker {
                prop_assert_eq!(result.self_trade_cancelled, Qty::new(0));
            }
        }
    }
}

fn limit(id: u64, side: Side, price: u64) -> Order {
    Order {
        id,
        side,
        price: Price::new(price),
        qty: Qty::new(1),
        timestamp: id,
        owner: None,
    }
}

/// First recorded failure of the old no-crossed-book property (all four orders
/// had id 1 then; ids are unique now).
#[test]
fn regression_sell_below_the_best_bid_trades() {
    let mut book = OrderBook::new();
    for order in [
        limit(1, Side::Buy, 565),
        limit(2, Side::Sell, 566),
        limit(3, Side::Buy, 1),
    ] {
        assert!(book.submit(order).unwrap().trades.is_empty());
        assert!(!crossed(&book));
    }
    let result = book.submit(limit(4, Side::Sell, 2)).unwrap();
    assert_eq!(result.trades.len(), 1);
    assert_eq!(
        (result.trades[0].maker_id, result.trades[0].price.inner()),
        (1, 565)
    );
    assert!(!crossed(&book));
}

/// Second recorded failure of the old no-crossed-book property.
#[test]
fn regression_buy_at_the_best_ask_trades() {
    let mut book = OrderBook::new();
    book.submit(limit(1, Side::Sell, 70)).unwrap();
    book.submit(limit(2, Side::Buy, 1)).unwrap();
    assert!(!crossed(&book));
    let result = book.submit(limit(3, Side::Buy, 70)).unwrap();
    assert_eq!(result.trades.len(), 1);
    assert_eq!(result.trades[0].maker_id, 1);
    assert!(!crossed(&book));
    assert_eq!(book.best_bid().map(|level| level.price.inner()), Some(1));
}
