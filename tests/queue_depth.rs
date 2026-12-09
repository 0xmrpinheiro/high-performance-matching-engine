//! Cancel, reduce and lookup must not scan the queue at the order's price.
//!
//! One book holds a deep queue (20,000 orders at one price) and a short one
//! (2 orders at another price). Each test times an operation on the newest
//! order of each queue, the one a scan from the front reaches last. A scan
//! makes the deep queue hundreds of times slower; the tests allow 4 times, so
//! they do not depend on the speed of the machine. Each time is the best of
//! several trials, so a busy machine does not fail them either.

use std::collections::HashMap;
use std::hint::black_box;
use std::time::{Duration, Instant};

use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};

/// Orders in the deep queue.
const DEEP: u64 = 20_000;
/// Operations in one timed trial.
const OPS: u32 = 1_000;
/// Timed trials; the best one counts.
const TRIALS: u32 = 7;
/// How much slower the deep queue may be than the short one.
const ALLOWED: u32 = 4;

fn order(id: u64, price: u64) -> Order {
    Order {
        id,
        side: Side::Sell,
        price: Price::new(price),
        qty: Qty::new(u64::MAX),
        timestamp: id,
        owner: None,
    }
}

/// The book, the newest order of the deep queue and the newest of the short one.
fn book() -> (OrderBook, u64, u64) {
    let mut book = OrderBook::new();
    for id in 1..=DEEP {
        book.submit(order(id, 100)).unwrap();
    }
    book.submit(order(DEEP + 1, 200)).unwrap();
    book.submit(order(DEEP + 2, 200)).unwrap();
    (book, DEEP, DEEP + 2)
}

/// Runs `op` `OPS` times on `deep` and on `short` in each of `TRIALS` trials,
/// taking turns at going first, and checks the best times.
fn assert_depth_does_not_matter(name: &str, mut op: impl FnMut(&mut OrderBook, u64)) {
    let (mut book, deep, short) = book();
    let mut best = [Duration::MAX; 2];
    for trial in 0..TRIALS {
        let order = if trial % 2 == 0 { [0, 1] } else { [1, 0] };
        for which in order {
            let id = [deep, short][which];
            let start = Instant::now();
            for _ in 0..OPS {
                op(&mut book, id);
            }
            best[which] = best[which].min(start.elapsed());
        }
    }
    let [deep_time, short_time] = best;
    assert!(
        deep_time < short_time * ALLOWED,
        "{name}: {deep_time:?} for {OPS} calls on the newest of {DEEP} orders at one price, \
         {short_time:?} on the newest of 2"
    );
}

#[test]
fn lookup_does_not_scan_the_queue() {
    assert_depth_does_not_matter("order", |book, id| {
        black_box(book.order(id).expect("resting"));
    });
}

#[test]
fn reduce_does_not_scan_the_queue() {
    let mut open: HashMap<u64, u64> = HashMap::new();
    assert_depth_does_not_matter("reduce", |book, id| {
        let qty = open.entry(id).or_insert(u64::MAX);
        *qty -= 1;
        black_box(book.reduce(id, Qty::new(*qty)).expect("smaller"));
    });
}

#[test]
fn cancel_does_not_scan_the_queue() {
    // Submitting the order again puts it back at the end of its queue.
    assert_depth_does_not_matter("cancel", |book, id| {
        let order = book.cancel(id).expect("resting");
        black_box(book.submit(order).expect("valid"));
    });
}
