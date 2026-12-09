use high_performance_matching_engine::Order;
use high_performance_matching_engine::OrderBook;
use high_performance_matching_engine::Price;
use high_performance_matching_engine::Qty;
use high_performance_matching_engine::Side;

fn make_order(id: u64, side: Side, price: u64, qty: u64, timestamp: u64) -> Order {
    Order {
        id,
        side,
        price: Price::new(price * Price::SCALE),
        qty: Qty::new(qty * Price::SCALE),
        timestamp,
        owner: None,
    }
}

fn main() {
    let mut book = OrderBook::new();

    book.submit(make_order(1, Side::Sell, 100, 100, 1))
        .expect("valid order");
    book.submit(make_order(2, Side::Sell, 100, 80, 2))
        .expect("valid order");
    println!("Resting asks at 100: #1 (100 units), then #2 (80 units)");

    for (id, qty) in [(3, 40), (4, 75)] {
        println!("Buy #{id}: {qty} @ 100");
        let result = book
            .submit(make_order(id, Side::Buy, 100, qty, id))
            .expect("valid order");
        for trade in result.trades {
            println!(
                "  matched {} @ {} with maker #{}",
                trade.qty.to_f64(),
                trade.price.to_f64(),
                trade.maker_id
            );
        }
    }
    // Quantity totals are u128 counts of 1 / 10^8 steps.
    let remaining = book.side_qty(Side::Sell) as f64 / Price::SCALE as f64;
    println!("Remaining book quantity: {remaining}");
}
