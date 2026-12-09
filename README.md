# Rust Limit Order Book & Matching Engine

[![crates.io](https://img.shields.io/crates/v/high-performance-matching-engine.svg)](https://crates.io/crates/high-performance-matching-engine)
[![docs.rs](https://img.shields.io/docsrs/high-performance-matching-engine)](https://docs.rs/high-performance-matching-engine)
[![CI](https://github.com/0xmrpinheiro/high-performance-matching-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/0xmrpinheiro/high-performance-matching-engine/actions/workflows/ci.yml)

An in-memory Rust limit order book with **price-time priority** and partial fills.
It can cancel, reduce, amend and look up resting orders, report the depth of
each side, take immediate-or-cancel, fill-or-kill, post-only and market orders,
and stop an owner's orders from trading with each other.
Run the demo to see two orders at the same price and verify that the first order
keeps its place after a partial fill. The library has no runtime dependencies.

## Supported

Linux, macOS and Windows, with Rust 1.85.1 or newer. CI tests Rust 1.85.1 and
the latest stable Rust on all three (x86-64 Linux and Windows, Apple silicon
macOS).

## Quick start

You need git and Rust 1.85.1 or newer with a working linker
(install Rust with [rustup](https://rustup.rs/)).

These commands are the same in a macOS or Linux shell and in Windows PowerShell:

```bash
git clone https://github.com/0xmrpinheiro/high-performance-matching-engine.git
cd high-performance-matching-engine
cargo run --locked --example partial_fill_demo
cargo test --locked
```

```text
Resting asks at 100: #1 (100 units), then #2 (80 units)
Buy #3: 40 @ 100
  matched 40 @ 100 with maker #1
Buy #4: 75 @ 100
  matched 60 @ 100 with maker #1
  matched 15 @ 100 with maker #2
Remaining book quantity: 65
```

## Matching behavior

- Buys match the lowest eligible ask first; sells match the highest eligible bid
  first. Trades execute at the resting order's price.
- At a given price, orders fill in the order they reached the book. A partially
  filled or reduced resting order keeps its place in the queue.
- Order types: limit orders that rest until filled or cancelled, plus
  immediate-or-cancel, fill-or-kill, post-only and market orders. Each result
  reports its trades, the part that rests and the part that was cancelled.
- Resting orders can be cancelled, reduced, amended and looked up by id. An id
  must not match an order that is already resting.
- `amend` changes a resting order's price and quantity in one call. At the same
  price with the same or a lower quantity, the order keeps its place in the
  queue. A new price or a higher quantity sends it to the back of the queue at
  its price, and it trades at once if the new price crosses the book.
- Self-trade prevention: an order can name its `owner`. When it reaches a
  resting order with the same owner, the book's `SelfTradePrevention` rule
  cancels the rest of the incoming order (the default), the resting order, or
  both, instead of letting them trade. The result reports what it cancelled.
  Orders without an owner are never checked.
- Invalid requests (zero quantity, zero price, an id already resting, an
  increase through `reduce`, an amend of an order that is not resting) return
  an error and leave the book unchanged.
- Read the book with `best_bid`, `best_ask`, `depth`, `level_count` and
  `side_qty`. Quantity totals are `u128`, so they cannot overflow.
- Prices and quantities use fixed-point integers scaled by `10^8`. `Price::new`
  and `Qty::new` accept already-scaled integers.
- `"65000.25".parse::<Price>()` is exact and accepts up to 8 digits after the point.
  `from_f64` rounds and returns `None` for NaN, infinities, negatives, positive values
  that round to zero, and values from 33,554,432 up, where a float is not exact enough. `Qty` has the same methods.

Each side keeps its price levels in a `BTreeMap`, and each level keeps its
orders in a first-in, first-out queue with a cached total. Matching is **not** a
constant-time operation: one order may fill many resting orders across many
levels. Cancel, reduce and lookup find an order through its id without
scanning the queue at its price. The library has no `unsafe` code. [ARCHITECTURE.md](ARCHITECTURE.md) explains the
design.

## Use it in your project

Add the crate from [crates.io](https://crates.io/crates/high-performance-matching-engine):

```bash
cargo add high-performance-matching-engine
```

Then, in `src/main.rs`:

```rust
use high_performance_matching_engine::{Order, OrderBook, Side, TimeInForce};

fn order(id: u64, side: Side, price: &str, qty: &str) -> Order {
    Order {
        id,
        side,
        price: price.parse().unwrap(),
        qty: qty.parse().unwrap(),
        timestamp: id,
        owner: None,
    }
}

fn main() {
    let mut book = OrderBook::new();

    // Two sell orders rest in the book: nothing to match yet.
    book.submit(order(1, Side::Sell, "100.50", "2")).unwrap();
    book.submit(order(2, Side::Sell, "101", "3")).unwrap();

    // Buy 2.5 at up to 101, and cancel whatever does not fill at once.
    let buy = order(3, Side::Buy, "101", "2.5");
    let result = book.submit_with(buy, TimeInForce::ImmediateOrCancel).unwrap();
    for trade in &result.trades {
        println!(
            "trade: {} @ {} (maker #{}, taker #{})",
            trade.qty.to_f64(),
            trade.price.to_f64(),
            trade.maker_id,
            trade.taker_id
        );
    }

    // Order 2 has 2.5 left. Cut it to 1, then look at the asks.
    book.reduce(2, "1".parse().unwrap()).unwrap();
    for level in book.depth(Side::Sell, 5) {
        println!("ask level: {} x {}", level.price.to_f64(), level.orders);
    }

    let cancelled = book.cancel(2).unwrap();
    println!("cancelled #{} with {} open", cancelled.id, cancelled.qty.to_f64());
    println!("book empty: {}", book.is_empty());
}
```

`cargo run` prints:

```text
trade: 2 @ 100.5 (maker #1, taker #3)
trade: 0.5 @ 101 (maker #2, taker #3)
ask level: 101 x 1
cancelled #2 with 1 open
book empty: true
```

The API docs are on [docs.rs](https://docs.rs/high-performance-matching-engine).
To build them locally, run `cargo doc --open`.

## What this is and is not

It is:

- A small library that keeps one order book in memory and matches orders.
- Tested against a simple reference book with random orders, cancels and
  reduces of every type.
- Usable from any thread: `OrderBook` is `Send` and `Sync`. It has no locks of
  its own; wrap it in a `Mutex` to share it.

It is not:

- An exchange. There is no networking, persistence or risk checking.

## Benchmarks

```bash
cargo bench --locked --bench matching_bench
```

The benchmark times new price levels, cancels, a mixed flow (65 % new orders,
30 % cancels, 5 % orders that cross the spread) and full sweeps, through the
public API. Cancels and the mixed flow also run with 500 orders at each price.
[BENCHMARKS.md](BENCHMARKS.md) describes each workload and has the numbers,
which are provisional: they come from a busy, shared Windows machine. On that
machine the mixed flow took a median of about 110 to 150 nanoseconds per
operation with 200 to 2,000 price levels, and about 100 with 500 orders at each
of 20 prices, half as long as when cancel scanned the queue.

The same file records why the book keeps its price levels in a `BTreeMap`:
the original skip list was slower than a `BTreeMap` on every workload measured.
A sorted `Vec` was faster than the `BTreeMap` on mixed flow, but not by the margin
the experiment's rule asks for, so the `BTreeMap` was kept.

The same file compares the book with
[orderbook-rs](https://crates.io/crates/orderbook-rs) 0.16.0 on the same
workloads, on one thread: on that machine orderbook-rs took 10 to 35 times as
long per operation. orderbook-rs is built for threads that share one book, a
case not measured, and it does more for each order; BENCHMARKS.md lists the
differences.

## Roadmap

Planned work is tracked as issues in the
[v0.2.0 milestone](https://github.com/0xmrpinheiro/high-performance-matching-engine/milestone/1):
firmer benchmark numbers.
To suggest something else, [open an issue](https://github.com/0xmrpinheiro/high-performance-matching-engine/issues/new).

## Tests and source

- [`src/order_book.rs`](src/order_book.rs) — submission, matching, cancel, reduce and the read methods
- [`src/index.rs`](src/index.rs) — the ordered index of price levels
- [`src/self_trade.rs`](src/self_trade.rs) — the self-trade prevention rules
- [`tests/integration_tests.rs`](tests/integration_tests.rs) — partial-fill and FIFO regressions
- [`tests/model_tests.rs`](tests/model_tests.rs) — random flows of every order type, cancels, reduces, amends and orders from a few owners under each self-trade rule, compared step by step with a simple reference book
- [`tests/property_tests.rs`](tests/property_tests.rs) — no crossed book, trade price order, errors change nothing, no owner trades with itself, and quantity conservation: `resting + 2 × traded + cancelled + reduced = submitted`
- [`tests/alloc_sweep.rs`](tests/alloc_sweep.rs) — one sweep of 1,000 levels makes fewer than 20 heap allocations
- [`tests/queue_depth.rs`](tests/queue_depth.rs) — cancel, reduce and lookup take as long at the back of a 20,000-order queue as in a queue of 2
- [`compare/`](compare/) — the benchmark's workloads on this crate and on orderbook-rs, with a check that both books end each one with the same levels

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option.

Unless you explicitly state otherwise, any contribution you submit for inclusion in
this project, as defined in the Apache-2.0 license, is licensed as above, without
any additional terms or conditions.
