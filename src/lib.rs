//! An in-memory limit order book with price-time priority and partial fills.
//!
//! Submit limit orders to an [`OrderBook`]. Each call to [`OrderBook::submit`]
//! matches the order against the other side of the book and returns a
//! [`MatchResult`]: the trades it made and the part of the order that now rests
//! in the book, if any.
//!
//! Prices and quantities are fixed-point integers: one unit is `1 / 10^8`
//! ([`SCALE`]). Parse them from text with [`str::parse`] for an exact value, or
//! build them from an already-scaled integer with [`Price::new`] and [`Qty::new`].
//!
//! # Example
//!
//! ```
//! use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};
//!
//! let mut book = OrderBook::new();
//!
//! // A sell order with nothing to match rests in the book.
//! let ask = Order {
//!     id: 1,
//!     side: Side::Sell,
//!     price: "100.50".parse::<Price>().unwrap(),
//!     qty: "2".parse::<Qty>().unwrap(),
//!     timestamp: 1,
//! };
//! let result = book.submit(ask);
//! assert!(result.trades.is_empty());
//! assert_eq!(book.best_ask_price(), Some(ask.price.inner()));
//!
//! // A buy at the same price takes 1.5 units from it.
//! let bid = Order {
//!     id: 2,
//!     side: Side::Buy,
//!     price: "100.50".parse().unwrap(),
//!     qty: "1.5".parse().unwrap(),
//!     timestamp: 2,
//! };
//! let result = book.submit(bid);
//! assert_eq!(result.trades.len(), 1);
//! assert_eq!(result.trades[0].maker_id, 1);
//! assert_eq!(result.trades[0].qty, "1.5".parse().unwrap());
//! assert!(result.resting.is_none());
//!
//! // 0.5 units of the first order are still in the book, as a scaled integer.
//! assert_eq!(book.total_book_qty(), 50_000_000);
//! ```
//!
//! # Scope
//!
//! The book is single-threaded and keeps everything in memory. There is no
//! amend or depth API yet, and no persistence, networking or risk
//! checks. It is not a production exchange.

#![warn(missing_docs)]

mod decimal;
mod index;
mod limit_level;
mod match_result;
mod order;
mod order_book;
mod price;
mod qty;
mod side;
mod trade;

pub use decimal::ParseDecimalError;
pub use match_result::MatchResult;
pub use order::Order;
pub use order_book::{Book, OrderBook};
pub use price::Price;
pub use qty::Qty;
pub use side::Side;
pub use trade::Trade;

/// Book types for the storage experiment in `BENCHMARKS.md`. Not public API.
#[cfg(feature = "index-experiment")]
#[doc(hidden)]
pub mod index_experiment {
    /// Price levels in the original skip list.
    pub type SkipListBook = crate::Book<crate::index::SkipListIndex>;
    /// Price levels in a `std::collections::BTreeMap`.
    pub type BTreeMapBook = crate::Book<crate::index::BTreeIndex>;
    /// Price levels in a sorted `Vec`.
    pub type SortedVecBook = crate::Book<crate::index::SortedVecIndex>;
}

/// Fixed-point scale of [`Price`] and [`Qty`]: one whole unit is `10^8` steps.
pub const SCALE: u64 = Price::SCALE;

// Compiles and runs the Rust code blocks in the README as doc tests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
