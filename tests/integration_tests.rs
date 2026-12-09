use high_performance_matching_engine::OrderBook;
use high_performance_matching_engine::Price;
use high_performance_matching_engine::Qty;
use high_performance_matching_engine::Side;
use high_performance_matching_engine::{MatchResult, Order};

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

fn submit(book: &mut OrderBook, order: Order) -> MatchResult {
    book.submit(order).expect("a valid order")
}

fn total(book: &OrderBook) -> u128 {
    book.side_qty(Side::Buy) + book.side_qty(Side::Sell)
}

#[test]
fn integration_empty_book_partial_fill_scenario() {
    let mut book = OrderBook::new();

    let maker = make_order(1, Side::Sell, 101, 100, 1);
    let taker = make_order(2, Side::Buy, 101, 150, 2);

    let result = submit(&mut book, maker);
    assert_eq!(result.trades.len(), 0);
    assert!(result.resting.is_some());

    let result2 = submit(&mut book, taker);
    assert_eq!(result2.trades.len(), 1);
    assert_eq!(result2.trades[0].qty.inner(), 100);
    assert!(result2.resting.is_some());
    assert_eq!(result2.resting.unwrap().qty.inner(), 50);
    assert_eq!(book.level_count(Side::Sell), 0);
    assert_eq!(book.level_count(Side::Buy), 1);
}

#[test]
fn integration_full_cross() {
    let mut book = OrderBook::new();

    submit(&mut book, make_order(1, Side::Sell, 100, 50, 1));
    submit(&mut book, make_order(2, Side::Sell, 101, 50, 2));
    submit(&mut book, make_order(3, Side::Sell, 102, 50, 3));

    let result = submit(&mut book, make_order(4, Side::Buy, 102, 150, 4));
    assert_eq!(result.trades.len(), 3);
    assert_eq!(result.trades[0].price.inner(), 100);
    assert_eq!(result.trades[1].price.inner(), 101);
    assert_eq!(result.trades[2].price.inner(), 102);
    assert_eq!(book.level_count(Side::Sell), 0);
    assert!(result.resting.is_none());
}

#[test]
fn integration_mixed_flow() {
    let mut book = OrderBook::new();

    submit(&mut book, make_order(1, Side::Buy, 100, 100, 1));
    submit(&mut book, make_order(2, Side::Sell, 101, 100, 2));

    let result = submit(&mut book, make_order(3, Side::Sell, 100, 150, 3));
    assert_eq!(result.trades.len(), 1);
    assert_eq!(result.trades[0].price.inner(), 100);
    assert!(result.resting.is_some());
    assert_eq!(result.resting.unwrap().qty.inner(), 50);
    assert_eq!(book.level_count(Side::Buy), 0);
    assert_eq!(book.level_count(Side::Sell), 2);
}

#[test]
fn integration_invalid_float_prices_never_reach_the_book() {
    let mut book = OrderBook::new();
    submit(&mut book, make_order(1, Side::Buy, Price::SCALE, 1, 1));

    for value in [f64::NAN, -5.0, f64::NEG_INFINITY, 1e-9] {
        // Before from_f64 could fail, each of these became a sell at price 0.
        if let Some(price) = Price::from_f64(value) {
            let result = submit(&mut book, make_order(2, Side::Sell, price.inner(), 1, 2));
            panic!("sell at {value} gave {:?}", result.trades);
        }
    }
    assert_eq!(
        book.best_bid().map(|level| level.price),
        Some(Price::new(Price::SCALE))
    );
}

#[test]
fn integration_partial_fill_preserves_fifo_on_both_sides() {
    for (maker_side, taker_side) in [(Side::Sell, Side::Buy), (Side::Buy, Side::Sell)] {
        let mut book = OrderBook::new();
        submit(&mut book, make_order(1, maker_side, 100, 100, 1));
        submit(&mut book, make_order(2, maker_side, 100, 80, 2));

        let first = submit(&mut book, make_order(3, taker_side, 100, 40, 3));
        assert_eq!(first.trades.len(), 1);
        assert_eq!(first.trades[0].maker_id, 1);
        assert_eq!(total(&book), 140);

        let second = submit(&mut book, make_order(4, taker_side, 100, 75, 4));
        let fills: Vec<_> = second
            .trades
            .iter()
            .map(|trade| (trade.maker_id, trade.qty.inner()))
            .collect();
        assert_eq!(fills, [(1, 60), (2, 15)], "resting side {maker_side:?}");
        assert_eq!(total(&book), 65);

        let last = submit(&mut book, make_order(5, taker_side, 100, 65, 5));
        assert_eq!(last.trades.len(), 1);
        assert_eq!(last.trades[0].maker_id, 2);
        assert_eq!(last.trades[0].qty.inner(), 65);
        assert_eq!(total(&book), 0);
        assert_eq!(book.level_count(Side::Sell), 0);
        assert_eq!(book.level_count(Side::Buy), 0);
    }
}

#[test]
fn order_book_can_move_to_another_thread() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<OrderBook>();

    let mut book = OrderBook::new();
    submit(&mut book, make_order(1, Side::Sell, 100, 5, 1));
    let book = std::thread::spawn(move || {
        submit(&mut book, make_order(2, Side::Buy, 100, 2, 2));
        book
    })
    .join()
    .unwrap();
    assert_eq!(total(&book), 3);
}
