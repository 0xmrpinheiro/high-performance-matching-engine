//! Invariants that must hold after every operation, for every order type.

use high_performance_matching_engine::{
    Level, MarketOrder, Order, OrderBook, Price, Qty, Side, TimeInForce,
};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy)]
enum Op {
    Limit(Order, TimeInForce),
    Market(MarketOrder),
    Cancel(u64),
    Reduce(u64, Qty),
}

fn tif() -> impl Strategy<Value = TimeInForce> {
    prop_oneof![
        3 => Just(TimeInForce::GoodTillCancel),
        1 => Just(TimeInForce::ImmediateOrCancel),
        1 => Just(TimeInForce::FillOrKill),
        1 => Just(TimeInForce::PostOnly),
    ]
}

/// Random operations. Orders get ids 1, 2, 3, ... in order; cancels and
/// reduces name a random id up to 60, so they hit resting, filled and unknown
/// orders. Zero prices and quantities appear too, and must be refused.
fn ops() -> impl Strategy<Value = Vec<Op>> {
    let side = any::<bool>().prop_map(|buy| if buy { Side::Buy } else { Side::Sell });
    let op = prop_oneof![
        6 => (side.clone(), 0..1000u64, 0..1000u64, tif()).prop_map(|(side, price, qty, tif)| {
            let order = Order { id: 0, side, price: Price::new(price), qty: Qty::new(qty), timestamp: 0 };
            Op::Limit(order, tif)
        }),
        1 => (side, 0..3000u64).prop_map(|(side, qty)| Op::Market(MarketOrder {
            id: 0,
            side,
            qty: Qty::new(qty),
            timestamp: 0,
        })),
        2 => (1..60u64).prop_map(Op::Cancel),
        2 => (1..60u64, 0..1000u64).prop_map(|(id, qty)| Op::Reduce(id, Qty::new(qty))),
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
                Op::Cancel(_) | Op::Reduce(..) => {}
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
    /// maker), cancelled by its time in force, removed by `cancel`, or removed
    /// by `reduce`. Each result also adds up on its own.
    #[test]
    fn prop_quantity_is_conserved(ops in ops()) {
        let mut book = OrderBook::new();
        let (mut submitted, mut traded, mut expired, mut cancelled, mut reduced) =
            (0u128, 0u128, 0u128, 0u128, 0u128);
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
            };
            let Ok((result, qty)) = result else { continue };
            let resting = result.resting.map_or(0, |order| order.qty.inner());
            prop_assert_eq!(
                u128::from(result.filled().inner()) + u128::from(resting) + u128::from(result.cancelled.inner()),
                u128::from(qty.inner())
            );
            submitted += u128::from(qty.inner());
            traded += u128::from(result.filled().inner());
            expired += u128::from(result.cancelled.inner());
            let in_book = book.side_qty(Side::Buy) + book.side_qty(Side::Sell);
            prop_assert_eq!(in_book + 2 * traded + expired + cancelled + reduced, submitted);
        }
    }

    /// A refused order or reduce changes nothing.
    #[test]
    fn prop_errors_leave_the_book_unchanged(ops in ops()) {
        let mut book = OrderBook::new();
        for op in ops {
            let before = snapshot(&book);
            let refused = match op {
                Op::Limit(order, tif) => book.submit_with(order, tif).is_err(),
                Op::Market(order) => book.submit_market(order).is_err(),
                Op::Cancel(id) => book.cancel(id).is_none(),
                Op::Reduce(id, qty) => book.reduce(id, qty).is_err(),
            };
            if refused {
                prop_assert_eq!(snapshot(&book), before, "{:?}", op);
            }
        }
    }

    /// The best bid stays below the best ask, and every trade is at a price the
    /// taker accepts, best price first.
    #[test]
    fn prop_prices_stay_in_order(ops in ops()) {
        let mut book = OrderBook::new();
        for op in ops {
            let (result, side, limit) = match op {
                Op::Limit(order, tif) => (book.submit_with(order, tif), order.side, Some(order.price)),
                Op::Market(order) => (book.submit_market(order), order.side, None),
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
            let Ok(result) = result else { continue };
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
}

fn limit(id: u64, side: Side, price: u64) -> Order {
    Order {
        id,
        side,
        price: Price::new(price),
        qty: Qty::new(1),
        timestamp: id,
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
