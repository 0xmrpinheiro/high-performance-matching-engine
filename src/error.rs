//! Errors returned by the order book.

use std::error::Error;
use std::fmt;

use crate::Qty;

/// Why [`OrderBook::submit`](crate::OrderBook::submit) and the other submit
/// methods refused an order.
///
/// The book checks every rule before it changes anything, so after an error
/// the book is exactly as it was. If an order breaks more than one rule, the
/// error is the first one in this list.
///
/// ```
/// use high_performance_matching_engine::{Order, OrderBook, Qty, Side, SubmitError};
///
/// let mut book = OrderBook::new();
/// let order = Order {
///     id: 1,
///     side: Side::Buy,
///     price: "100".parse().unwrap(),
///     qty: Qty::new(0),
///     timestamp: 0,
///     owner: None,
/// };
/// let err = book.submit(order).unwrap_err();
/// assert_eq!(err, SubmitError::ZeroQuantity);
/// assert_eq!(err.to_string(), "order quantity is zero");
/// assert!(book.is_empty());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SubmitError {
    /// The order quantity is zero.
    ZeroQuantity,
    /// The limit price is zero. Use [`OrderBook::submit_market`](crate::OrderBook::submit_market)
    /// to trade at any price.
    ZeroPrice,
    /// An order with this id is already resting in the book.
    DuplicateOrderId(u64),
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SubmitError::ZeroQuantity => f.write_str("order quantity is zero"),
            SubmitError::ZeroPrice => f.write_str("limit price is zero"),
            SubmitError::DuplicateOrderId(id) => {
                write!(f, "an order with id {id} is already resting in the book")
            }
        }
    }
}

impl Error for SubmitError {}

/// Why [`OrderBook::reduce`](crate::OrderBook::reduce) refused a change.
///
/// After an error the book is exactly as it was. If a request breaks more than
/// one rule, the error is the first one in this list.
///
/// ```
/// use high_performance_matching_engine::{OrderBook, Qty, ReduceError};
///
/// let mut book = OrderBook::new();
/// let err = book.reduce(42, Qty::new(1)).unwrap_err();
/// assert_eq!(err, ReduceError::UnknownOrder(42));
/// assert_eq!(err.to_string(), "no order with id 42 is resting");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReduceError {
    /// No order with this id is resting in the book. It may have been filled
    /// or cancelled.
    UnknownOrder(u64),
    /// The new quantity is zero. Use [`OrderBook::cancel`](crate::OrderBook::cancel)
    /// to remove an order.
    ZeroQuantity,
    /// The new quantity is not smaller than the open quantity. An order can
    /// only shrink: growing it would have to move it to the back of its queue.
    NotSmaller {
        /// Open quantity of the resting order.
        open: Qty,
        /// The quantity that was asked for.
        requested: Qty,
    },
}

impl fmt::Display for ReduceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReduceError::UnknownOrder(id) => write!(f, "no order with id {id} is resting"),
            ReduceError::ZeroQuantity => f.write_str("new quantity is zero; cancel instead"),
            ReduceError::NotSmaller { open, requested } => write!(
                f,
                "new quantity {} is not smaller than the open quantity {}",
                requested.inner(),
                open.inner()
            ),
        }
    }
}

impl Error for ReduceError {}

/// Why [`OrderBook::amend`](crate::OrderBook::amend) refused a change.
///
/// After an error the book is exactly as it was. If a request breaks more than
/// one rule, the error is the first one in this list.
///
/// ```
/// use high_performance_matching_engine::{AmendError, OrderBook, Price, Qty};
///
/// let mut book = OrderBook::new();
/// let err = book.amend(42, Price::new(1), Qty::new(1)).unwrap_err();
/// assert_eq!(err, AmendError::UnknownOrder(42));
/// assert_eq!(err.to_string(), "no order with id 42 is resting");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AmendError {
    /// No order with this id is resting in the book. It may have been filled
    /// or cancelled.
    UnknownOrder(u64),
    /// The new quantity is zero. Use [`OrderBook::cancel`](crate::OrderBook::cancel)
    /// to remove an order.
    ZeroQuantity,
    /// The new price is zero.
    ZeroPrice,
}

impl fmt::Display for AmendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AmendError::UnknownOrder(id) => write!(f, "no order with id {id} is resting"),
            AmendError::ZeroQuantity => f.write_str("new quantity is zero; cancel instead"),
            AmendError::ZeroPrice => f.write_str("new price is zero"),
        }
    }
}

impl Error for AmendError {}
