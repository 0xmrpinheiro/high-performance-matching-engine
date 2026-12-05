# Rust Limit Order Book & Matching Engine

An in-memory Rust limit order book with **price-time priority** and partial fills.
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

- Accepts limit orders only. Unfilled quantities rest at the order's limit price.
- Buys match the lowest eligible ask first; sells match the highest eligible bid
  first. Trades execute at the resting order's price.
- At a given price, orders fill in submission order. A partially filled resting
  order retains its position until its remaining quantity is filled.
- Prices and quantities use fixed-point integers scaled by `10^8`. `Price::new`
  and `Qty::new` accept already-scaled integers.
- `"65000.25".parse::<Price>()` is exact and accepts up to 8 digits after the point.
  `from_f64` rounds and returns `None` for NaN, infinities, negatives, positive values
  that round to zero, and values from 33,554,432 up, where a float is not exact enough. `Qty` has the same methods.

Each side uses a deterministic skip list for price levels. Reading the best price
uses the first node; a full sweep may consume many resting orders and remove
multiple levels, so matching is **not** a constant-time operation. Each level
stores its resting orders in a FIFO queue with a cached total quantity.

## Use it in your project

The crate is not on crates.io. Add it as a git dependency in your `Cargo.toml`:

```toml
[dependencies]
high-performance-matching-engine = { git = "https://github.com/0xmrpinheiro/high-performance-matching-engine" }
```

Then, in `src/main.rs`:

```rust
use high_performance_matching_engine::{Order, OrderBook, Side};

fn main() {
    let mut book = OrderBook::new();

    // Sell 2 units at 100.50. Nothing to match, so it rests in the book.
    book.submit(Order {
        id: 1,
        side: Side::Sell,
        price: "100.50".parse().unwrap(),
        qty: "2".parse().unwrap(),
        timestamp: 1,
    });

    // Buy 1.5 units at up to 101. It trades with order 1 at 100.50.
    let result = book.submit(Order {
        id: 2,
        side: Side::Buy,
        price: "101".parse().unwrap(),
        qty: "1.5".parse().unwrap(),
        timestamp: 2,
    });

    for trade in &result.trades {
        println!(
            "trade: {} @ {} (maker #{}, taker #{})",
            trade.qty.to_f64(),
            trade.price.to_f64(),
            trade.maker_id,
            trade.taker_id
        );
    }
    println!("order 2 still resting: {}", result.resting.is_some());
}
```

`cargo run` prints:

```text
trade: 1.5 @ 100.5 (maker #1, taker #2)
order 2 still resting: false
```

To build the API docs, run `cargo doc --open`.

## What this is and is not

It is:

- A small library that keeps one order book in memory and matches limit orders.
- Tested against a simple reference book with random orders.

It is not:

- A production exchange. There are no networking, persistence or risk checks.
- A full order book API. There is no cancel, amend or market-depth API yet.
- Usable across threads. `OrderBook` is neither `Send` nor `Sync`, so you cannot
  move it to another thread, share it, or wrap it in a `Mutex` for other threads.
  Make it and use it on one thread.

Known limitations:

- Quantity totals are not checked for overflow: past `u64::MAX`, debug builds panic
  and release builds report a wrong total.
- Duplicate order ids are accepted, so `maker_id` may not identify a single order.

## Benchmarks

```bash
cargo bench --locked --bench matching_bench -- --sample-count 100 --sample-size 1
```

Divan builds a fresh book for each iteration outside the timed section. Each book
has one resting order per price level. The benchmark times one `submit()` that
sweeps the entire opposite side; this includes trade creation and the removal of
filled price levels, but not book construction or destruction of the final result.

Every fill takes the best level, which is always first in the list. No ordered
search is measured: the benchmark never times finding or inserting a price in the
middle of the book.

Range of the medians from three runs on Windows 11 x86-64, AMD Ryzen 7 3800X,
Rust 1.100.1, default optimized bench profile, with a light background container
running:

| Workload | 1,000 levels | 10,000 levels |
| --- | ---: | ---: |
| Buy sweeps asks | 278.5–286.8 µs | 4.995–5.761 ms |
| Sell sweeps bids | 315.8–327.2 µs | 4.906–5.086 ms |

These are times for the whole sweep on that machine, not per-trade latencies,
end-to-end exchange latency, or a throughput guarantee.

## Tests and source

- [`src/order_book.rs`](src/order_book.rs) — submission and matching
- [`src/skiplist/`](src/skiplist/) — ordered index of price levels
- [`tests/integration_tests.rs`](tests/integration_tests.rs) — partial-fill and FIFO regressions
- [`tests/model_tests.rs`](tests/model_tests.rs) — random orders compared, fill by fill, with a simple reference book
- [`tests/property_tests.rs`](tests/property_tests.rs) — no crossed book, trade price ordering, and quantity conservation: `resting + 2 × executed = submitted`

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option.

Unless you explicitly state otherwise, any contribution you submit for inclusion in
this project, as defined in the Apache-2.0 license, is licensed as above, without
any additional terms or conditions.
