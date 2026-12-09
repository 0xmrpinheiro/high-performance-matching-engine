//! An in-memory limit order book with price-time priority and partial fills.
//!
//! An [`OrderBook`] holds the resting orders of one instrument.
//!
//! - Submit orders with [`OrderBook::submit`] (a limit order that rests until
//!   filled or cancelled), [`OrderBook::submit_with`] and a [`TimeInForce`]
//!   (immediate-or-cancel, fill-or-kill or post-only), or
//!   [`OrderBook::submit_market`]. Each returns a [`MatchResult`]: the trades,
//!   the part that now rests, and the part that was cancelled. Invalid orders
//!   return a [`SubmitError`] and change nothing.
//! - Change resting orders with [`OrderBook::cancel`], [`OrderBook::reduce`] and
//!   [`OrderBook::amend`] (a new price or quantity in one step), and look one
//!   up with [`OrderBook::order`].
//! - Give orders an [`owner`](Order::owner) so that an owner never trades with
//!   itself. The book's [`SelfTradePrevention`] rule says what it cancels
//!   instead; choose it with [`OrderBook::with_self_trade_prevention`].
//! - Read the book with [`OrderBook::best_bid`], [`OrderBook::best_ask`],
//!   [`OrderBook::depth`], [`OrderBook::level_count`] and [`OrderBook::side_qty`].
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
//!     owner: None,
//! };
//! let result = book.submit(ask).unwrap();
//! assert!(result.trades.is_empty());
//! assert_eq!(book.best_ask().unwrap().price, ask.price);
//!
//! // A buy at the same price takes 1.5 units from it.
//! let bid = Order {
//!     id: 2,
//!     side: Side::Buy,
//!     price: "100.50".parse().unwrap(),
//!     qty: "1.5".parse().unwrap(),
//!     timestamp: 2,
//!     owner: None,
//! };
//! let result = book.submit(bid).unwrap();
//! assert_eq!(result.trades.len(), 1);
//! assert_eq!(result.trades[0].maker_id, 1);
//! assert_eq!(result.trades[0].qty, "1.5".parse().unwrap());
//! assert!(result.resting.is_none());
//!
//! // 0.5 units of the first order are still in the book.
//! assert_eq!(book.order(1).unwrap().qty, "0.5".parse().unwrap());
//!
//! // Cancel it; the book is empty again.
//! assert!(book.cancel(1).is_some());
//! assert!(book.is_empty());
//! ```
//!
//! # Scope
//!
//! The book keeps everything in memory and matches one order at a time. It has
//! no persistence, networking or risk checks. It is not an exchange.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

mod decimal;
mod error;
mod index;
mod limit_level;
mod match_result;
mod order;
mod order_book;
mod price;
mod qty;
mod self_trade;
mod side;
mod trade;

pub use decimal::ParseDecimalError;
pub use error::{AmendError, ReduceError, SubmitError};
pub use match_result::MatchResult;
pub use order::{MarketOrder, Order, TimeInForce};
pub use order_book::{Level, OrderBook};
pub use price::Price;
pub use qty::Qty;
pub use self_trade::SelfTradePrevention;
pub use side::Side;
pub use trade::Trade;

/// Fixed-point scale of [`Price`] and [`Qty`]: one whole unit is `10^8` steps.
pub const SCALE: u64 = Price::SCALE;

// Compiles and runs the Rust code blocks in the README as doc tests.
#[doc = include_str!("../README.md")]
#[cfg(doctest)]
pub struct ReadmeDoctests;
