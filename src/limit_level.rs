//! All resting orders at one price.

use std::collections::VecDeque;

use crate::{Order, Price, Qty};

/// The resting orders at one price, oldest first, with their total quantity.
///
/// Public only so the level index trait can name it; not reachable from
/// outside the crate.
#[derive(Debug, Clone)]
pub struct LimitLevel {
    pub(crate) price: Price,
    pub(crate) orders: VecDeque<Order>,
    /// Sum of the open quantity of `orders`. A `u128` cannot overflow: it would
    /// take more than `2^64` orders of `u64::MAX` each.
    pub(crate) total_qty: u128,
}

/// One fill against the oldest order of a level.
pub(crate) struct Fill {
    pub(crate) maker_id: u64,
    pub(crate) qty: u64,
    /// Open quantity the maker has left; zero means it left the book.
    pub(crate) maker_remaining: u64,
}

impl LimitLevel {
    pub(crate) fn new(price: Price) -> Self {
        Self {
            price,
            orders: VecDeque::new(),
            total_qty: 0,
        }
    }

    /// Adds an order at the back of the queue.
    pub(crate) fn push_order(&mut self, order: Order) {
        self.total_qty += u128::from(order.qty.inner());
        self.orders.push_back(order);
    }

    /// Fills up to `max_qty` from the oldest order. A partly filled order keeps
    /// its place; a fully filled one leaves the queue.
    pub(crate) fn fill_front(&mut self, max_qty: u64) -> Option<Fill> {
        let order = self.orders.front_mut()?;
        let qty = max_qty.min(order.qty.inner());
        let maker_remaining = order.qty.inner() - qty;
        order.qty = Qty::new(maker_remaining);
        let maker_id = order.id;
        if maker_remaining == 0 {
            self.orders.pop_front();
        }
        self.total_qty -= u128::from(qty);
        Some(Fill {
            maker_id,
            qty,
            maker_remaining,
        })
    }

    /// Removes the order with this id. This scans the queue.
    pub(crate) fn remove_order(&mut self, id: u64) -> Option<Order> {
        let position = self.orders.iter().position(|order| order.id == id)?;
        let order = self.orders.remove(position)?;
        self.total_qty -= u128::from(order.qty.inner());
        Some(order)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.orders.is_empty()
    }
}
