# Changelog

All notable changes to this project are listed here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
No version has been released yet.

## Unreleased

### Changed

- **Breaking:** `Price::from_f64` and `Qty::from_f64` now return `Option`. They
  return `None` for NaN, infinities, negative values, positive values that round
  to zero, and values from 33,554,432 up. Before, NaN and negative values became 0, so a sell
  with such a price traded at any price, and infinities became `u64::MAX`.
- **Breaking:** the minimum supported Rust version is now 1.85.1 (it was 1.75).
- The crate is licensed under MIT or Apache-2.0, at your option. Before, it was MIT
  only.
- The benchmark builds a fresh book outside the timed section and times one
  `submit()` that sweeps the whole other side. README numbers are ranges from
  three runs.

### Added

- `FromStr` for `Price` and `Qty`, so `"65000.25".parse::<Price>()` gives the
  exact value without going through a float. Signs, exponents, spaces and more
  than 8 digits after the point are errors (`ParseDecimalError`).
- A model test that sends random orders to the order book and to a simple
  reference book, and compares every fill, the resting remainder, the best
  prices, the level counts and the total quantity.
- Regression tests for first-in-first-out order after partial fills on both sides.
- API documentation for every public item, with examples that run as doc tests.
- The license files `LICENSE-MIT` and `LICENSE-APACHE`.
- Crate metadata: a corrected repository URL and description, plus readme,
  keywords and categories. The package leaves out CI and editor files.
- A doc test that shows `OrderBook` cannot be sent to another thread.
- README sections on how to add the crate to a project, supported Rust versions,
  and what the crate is and is not.
- CI on Linux, Windows and macOS with Rust 1.85.1 and stable, plus formatting,
  lints, docs, package, quick-start and `cargo audit` checks, and a weekly run.

### Fixed

- A partially filled resting order now keeps its place at the front of its price
  level. Before, it moved to the back of the queue.
- The skip list now builds upper links. Before, its generator started odd and
  only advanced when even, so every node got height 0 and the list was a plain
  linked list.
- The unit tests compile again. Before, a test in `src/qty.rs` was not valid Rust.
