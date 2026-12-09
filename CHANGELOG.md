# Changelog

All notable changes to this project are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## Unreleased

### Added

- Optional self-trade prevention. `Order` and `MarketOrder` have an `owner`.
  When an order reaches a resting order with the same owner, the book's
  `SelfTradePrevention` rule cancels what is left of the incoming order
  (`CancelTaker`, the default), the resting order (`CancelMaker`), or both
  (`CancelBoth`), instead of letting them trade. Choose the rule with
  `OrderBook::with_self_trade_prevention`. `MatchResult::self_trade_cancelled`
  and `MatchResult::cancelled_makers` report what it cancelled. Orders without
  an owner are never checked. The model test's reference book follows the same
  rules.
- `OrderBook::amend` changes a resting order's price and quantity in one call.
  At the same price with the same or a lower quantity the order keeps its place
  in the queue; a new price or a higher quantity moves it to the back of the
  queue at its price, and it trades at once if it crosses. It keeps its id,
  side, timestamp and owner. Errors (`AmendError`) leave the book unchanged.
- `compare/` runs the benchmark's workloads on this crate's `OrderBook` and on
  orderbook-rs 0.16.0, and checks that both books end each workload with the
  same levels. `BENCHMARKS.md` explains the choice of orderbook-rs, lists how
  the two books differ and records provisional results. It is a separate,
  unpublished crate because orderbook-rs needs Rust 1.95. It shares the
  workloads, which moved to `benches/workloads/mod.rs`; the benchmark's output
  is unchanged.

### Changed

- **Breaking:** `Order` and `MarketOrder` have a new public field,
  `owner: Option<u64>`, so code that builds them with a struct literal must set
  it. `owner: None` keeps the old behaviour.

- `cancel`, `reduce` and `order` no longer scan the queue at the order's price.
  Each resting order sits in a slot of one slab, the orders at a price are a
  linked list through their slots, and the id map holds each order's slot.
  `order` now takes constant time, and `cancel` and `reduce` O(log L) for L
  levels on a side; before, all three also grew with the number of orders at
  the price. The crate still has no `unsafe` code, and a new test checks that
  queue length does not change their speed.
- The benchmark also runs cancels and the mixed flow with 500 orders at each
  of 20 prices, and its table has an "Orders per level" column.

## 0.1.1 - 2026-12-05

The first release on crates.io. The library code is the same as in 0.1.0.

### Changed

- The README says to add the crate with `cargo add` from crates.io instead of as a
  git dependency, links to the API docs on docs.rs, and shows crates.io, docs.rs
  and CI badges.

## 0.1.0 - 2026-12-05

The first release. It is not published on crates.io.

### Changed

- **Breaking:** `Price::from_f64` and `Qty::from_f64` now return `Option`. They
  return `None` for NaN, infinities, negative values, positive values that round
  to zero, and values from 33,554,432 up. Before, NaN and negative values became 0, so a sell
  with such a price traded at any price, and infinities became `u64::MAX`.
- **Breaking:** the minimum supported Rust version is now 1.85.1 (it was 1.75).
- The crate is licensed under MIT or Apache-2.0, at your option. Before, it was MIT
  only.
- **Breaking:** `OrderBook::submit` returns `Result<MatchResult, SubmitError>`.
  It refuses a zero quantity, a zero price and an id that is already resting,
  and it checks all of them before it changes the book.
- **Breaking:** the modules are private. Import every type from the crate root,
  for example `high_performance_matching_engine::OrderBook` instead of
  `high_performance_matching_engine::order_book::OrderBook`. `LimitLevel` and
  the skip list types are no longer public.
- **Breaking:** the read methods changed. `bid_levels` and `ask_levels` became
  `level_count(side)`; `best_bid_price` and `best_ask_price` became `best_bid()`
  and `best_ask()`, which return a `Level` (price, total quantity, order
  count); `total_book_qty` became `side_qty(side)`, a `u128`.
  `is_book_crossed` and `generate_order_id` are gone.
- **Breaking:** `Trade` and `MatchResult` are `#[non_exhaustive]`. `Trade` has
  new fields `taker_side` and `maker_remaining`; `MatchResult` has `cancelled`.
- Price levels are kept in a `BTreeMap` instead of a hand-written skip list.
  A benchmark of the skip list, a `BTreeMap` and a sorted `Vec` decided this
  (`BENCHMARKS.md`). The crate now has no `unsafe` code and forbids it, and
  `OrderBook` is `Send` and `Sync`.
- The benchmark no longer uses divan. It times insert, cancel, mixed flow and
  sweep workloads over 5 rounds and prints the range of the round medians.

### Added

- `OrderBook::cancel`, `OrderBook::reduce` (lowers the quantity and keeps the
  queue position) and `OrderBook::order`, through an index of resting order ids.
- Order types: `submit_with` and `TimeInForce` (good-till-cancel,
  immediate-or-cancel, fill-or-kill, post-only), and `submit_market` with
  `MarketOrder`. `MatchResult::cancelled` reports what was not filled or rested.
- Read methods: `best_bid`, `best_ask`, `depth(side, n)`, `level_count`,
  `side_qty`, `len` and `is_empty`, and the `Level` type.
- `SubmitError` and `ReduceError`, `MatchResult::filled` and `Side::opposite`.
  `Order`, `Trade` and `MatchResult` can be compared with `==`. `Trade` is
  `Copy`, `Qty` has `Default`, and `TimeInForce` is `Hash` and
  `#[non_exhaustive]`, so new order types can be added later without a
  breaking change.
- `BENCHMARKS.md` with the storage decision, and `ARCHITECTURE.md`.
- Tests: a model test sends random orders to the order book and to a simple
  reference book and compares every fill, the resting remainder, the best
  prices, the level counts and the total quantity; it covers every order type,
  cancels, reduces, duplicate ids and invalid orders. Properties check that errors change nothing and that
  quantity is conserved across trades, cancels and reduces; a test counts heap
  allocations in a 1,000-level sweep; a test moves the book to another thread.
- `FromStr` for `Price` and `Qty`, so `"65000.25".parse::<Price>()` gives the
  exact value without going through a float. Signs, exponents, spaces and more
  than 8 digits after the point are errors (`ParseDecimalError`).
- Regression tests for first-in-first-out order after partial fills on both sides.
- API documentation for every public item, with examples that run as doc tests.
- The license files `LICENSE-MIT` and `LICENSE-APACHE`.
- Crate metadata: a corrected repository URL and description, plus readme,
  keywords and categories. The package leaves out CI and editor files.
- README sections on how to add the crate to a project, supported Rust versions,
  and what the crate is and is not.
- CI on Linux, Windows and macOS with Rust 1.85.1 and stable, plus formatting,
  lints, docs, package, quick-start and `cargo audit` checks, and a weekly run.

### Fixed

- Duplicate order ids are refused. Before, they were accepted, so `maker_id`
  did not always name a single order.
- Quantity totals cannot overflow. Before, a total above `u64::MAX` panicked in
  debug builds and was wrong in release builds.
- A sweep no longer allocates once per removed price level.
- A partially filled resting order now keeps its place at the front of its price
  level. Before, it moved to the back of the queue.
- The unit tests compile again. Before, a test in `src/qty.rs` was not valid Rust.
