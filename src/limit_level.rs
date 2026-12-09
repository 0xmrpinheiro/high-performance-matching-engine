//! The queue of resting orders at each price.
//!
//! Every resting order of the book sits in one slot of a [`Queues`] slab. The
//! orders at one price form a doubly linked list through their slots, oldest
//! first, and a [`LimitLevel`] holds the ends of that list. The links are slot
//! numbers, not pointers, so this needs no `unsafe` code. Knowing an order's
//! slot is enough to read, change or remove it without scanning its queue;
//! the book keeps the slot of every resting order in its id map.

use crate::{Order, Price, Qty};

/// The slot number that means "none": the end of a list.
const NIL: usize = usize::MAX;

/// The resting orders at one price, as a list through the slots of
/// [`Queues`], with their total quantity.
#[derive(Debug)]
pub(crate) struct LimitLevel {
    pub(crate) price: Price,
    /// Slot of the oldest order, or `NIL`.
    head: usize,
    /// Slot of the newest order, or `NIL`.
    tail: usize,
    /// Number of orders.
    pub(crate) len: usize,
    /// Sum of the open quantity of the orders. A `u128` cannot overflow: it
    /// would take more than `2^64` orders of `u64::MAX` each.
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
            head: NIL,
            tail: NIL,
            len: 0,
            total_qty: 0,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    order: Order,
    /// The next older order at the same price, or `NIL`.
    prev: usize,
    /// The next newer order at the same price, or `NIL`. In a free slot: the
    /// next free slot, or `NIL`.
    next: usize,
}

/// The slots of all resting orders. A slot freed by a removed order is used
/// again by the next order that rests, so the slab grows only to the most
/// orders that rested at one time.
#[derive(Debug)]
pub(crate) struct Queues {
    slots: Vec<Slot>,
    /// First free slot, or `NIL`. Free slots are chained through `next`.
    free: usize,
}

impl Default for Queues {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: NIL,
        }
    }
}

impl Queues {
    /// The order in `slot`.
    pub(crate) fn get(&self, slot: usize) -> &Order {
        &self.slots[slot].order
    }

    /// The slot of the oldest order at `level`, or `None` if it has none.
    pub(crate) fn front(&self, level: &LimitLevel) -> Option<usize> {
        (level.head != NIL).then_some(level.head)
    }

    /// The orders at `level`, oldest first.
    pub(crate) fn iter<'a>(&'a self, level: &LimitLevel) -> impl Iterator<Item = &'a Order> {
        let mut slot = level.head;
        std::iter::from_fn(move || {
            if slot == NIL {
                return None;
            }
            let current = &self.slots[slot];
            slot = current.next;
            Some(&current.order)
        })
    }

    /// Adds an order at the back of `level`'s queue and returns its slot.
    pub(crate) fn push_back(&mut self, level: &mut LimitLevel, order: Order) -> usize {
        let new = Slot {
            order,
            prev: level.tail,
            next: NIL,
        };
        let slot = if self.free == NIL {
            self.slots.push(new);
            self.slots.len() - 1
        } else {
            let slot = self.free;
            self.free = self.slots[slot].next;
            self.slots[slot] = new;
            slot
        };
        if level.tail == NIL {
            level.head = slot;
        } else {
            self.slots[level.tail].next = slot;
        }
        level.tail = slot;
        level.len += 1;
        level.total_qty += u128::from(order.qty.inner());
        slot
    }

    /// Removes the order in `slot`, which rests in `level`, and frees the slot.
    pub(crate) fn remove(&mut self, level: &mut LimitLevel, slot: usize) -> Order {
        let Slot { order, prev, next } = self.slots[slot];
        if prev == NIL {
            level.head = next;
        } else {
            self.slots[prev].next = next;
        }
        if next == NIL {
            level.tail = prev;
        } else {
            self.slots[next].prev = prev;
        }
        level.len -= 1;
        level.total_qty -= u128::from(order.qty.inner());
        self.slots[slot].next = self.free;
        self.free = slot;
        order
    }

    /// Lowers the open quantity of the order in `slot`, which rests in
    /// `level`, to `qty`, keeping its place. Returns the order as it now is.
    pub(crate) fn reduce(&mut self, level: &mut LimitLevel, slot: usize, qty: Qty) -> Order {
        let order = &mut self.slots[slot].order;
        level.total_qty -= u128::from(order.qty.inner() - qty.inner());
        order.qty = qty;
        *order
    }

    /// Fills up to `max_qty` from the oldest order of `level`. A partly
    /// filled order keeps its place; a fully filled one leaves the queue.
    pub(crate) fn fill_front(&mut self, level: &mut LimitLevel, max_qty: u64) -> Option<Fill> {
        if level.head == NIL {
            return None;
        }
        let slot = level.head;
        let order = &mut self.slots[slot].order;
        let qty = max_qty.min(order.qty.inner());
        let maker_remaining = order.qty.inner() - qty;
        order.qty = Qty::new(maker_remaining);
        let maker_id = order.id;
        level.total_qty -= u128::from(qty);
        if maker_remaining == 0 {
            self.remove(level, slot);
        }
        Some(Fill {
            maker_id,
            qty,
            maker_remaining,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Side;

    fn order(id: u64, qty: u64) -> Order {
        Order {
            id,
            side: Side::Sell,
            price: Price::new(100),
            qty: Qty::new(qty),
            timestamp: 0,
            owner: None,
        }
    }

    /// The ids in `level`, oldest first. Walks the links both ways and checks
    /// that they agree with each other and with the count and the total.
    fn ids(queues: &Queues, level: &LimitLevel) -> Vec<u64> {
        let walk = |start: usize, step: fn(&Slot) -> usize| {
            let mut slots = Vec::new();
            let mut slot = start;
            while slot != NIL {
                assert!(slots.len() < queues.slots.len(), "the links form a loop");
                slots.push(slot);
                slot = step(&queues.slots[slot]);
            }
            slots
        };
        let forward = walk(level.head, |slot| slot.next);
        let mut backward = walk(level.tail, |slot| slot.prev);
        backward.reverse();
        assert_eq!(forward, backward, "links in the two directions differ");
        assert_eq!(forward.len(), level.len);
        let total: u128 = forward
            .iter()
            .map(|&slot| u128::from(queues.get(slot).qty.inner()))
            .sum();
        assert_eq!(total, level.total_qty);
        forward.iter().map(|&slot| queues.get(slot).id).collect()
    }

    #[test]
    fn removing_from_any_place_keeps_the_others_in_order() {
        let mut queues = Queues::default();
        let mut level = LimitLevel::new(Price::new(100));
        let slots: Vec<usize> = (1..=5)
            .map(|id| queues.push_back(&mut level, order(id, id)))
            .collect();

        // The middle, the oldest and the newest.
        assert_eq!(queues.remove(&mut level, slots[2]).id, 3);
        assert_eq!(ids(&queues, &level), [1, 2, 4, 5]);
        assert_eq!(queues.remove(&mut level, slots[0]).id, 1);
        assert_eq!(ids(&queues, &level), [2, 4, 5]);
        assert_eq!(queues.remove(&mut level, slots[4]).id, 5);
        assert_eq!(ids(&queues, &level), [2, 4]);

        // A new order still goes last, and its neighbours are linked to it.
        let six = queues.push_back(&mut level, order(6, 6));
        assert_eq!(ids(&queues, &level), [2, 4, 6]);
        assert_eq!(queues.remove(&mut level, slots[3]).id, 4);
        assert_eq!(ids(&queues, &level), [2, 6]);

        queues.remove(&mut level, six);
        queues.remove(&mut level, slots[1]);
        assert!(level.is_empty());
        assert_eq!(ids(&queues, &level), [] as [u64; 0]);
        queues.push_back(&mut level, order(7, 7));
        assert_eq!(ids(&queues, &level), [7]);
    }

    #[test]
    fn front_and_iter_follow_the_queue() {
        let mut queues = Queues::default();
        let mut level = LimitLevel::new(Price::new(100));
        let mut other = LimitLevel::new(Price::new(101));
        assert_eq!(queues.front(&level), None);
        assert_eq!(queues.iter(&level).count(), 0);

        let slots: Vec<usize> = (1..=4)
            .map(|id| queues.push_back(&mut level, order(id, id)))
            .collect();
        queues.push_back(&mut other, order(9, 9));
        queues.remove(&mut level, slots[2]);
        let listed: Vec<u64> = queues.iter(&level).map(|o| o.id).collect();
        assert_eq!(listed, ids(&queues, &level));
        assert_eq!(listed, [1, 2, 4]);
        assert_eq!(queues.front(&level), Some(slots[0]));

        queues.remove(&mut level, slots[0]);
        assert_eq!(queues.front(&level), Some(slots[1]));
        let other_ids: Vec<u64> = queues.iter(&other).map(|o| o.id).collect();
        assert_eq!(other_ids, [9]);
    }

    #[test]
    fn freed_slots_are_used_again_and_new_orders_go_last() {
        let mut queues = Queues::default();
        let mut level = LimitLevel::new(Price::new(100));
        let slots: Vec<usize> = (1..=3)
            .map(|id| queues.push_back(&mut level, order(id, 1)))
            .collect();
        queues.remove(&mut level, slots[0]);
        queues.remove(&mut level, slots[2]);

        // The freed slots hold the new orders, which still go to the back.
        let reused = [
            queues.push_back(&mut level, order(4, 1)),
            queues.push_back(&mut level, order(5, 1)),
        ];
        assert_eq!(reused, [slots[2], slots[0]]);
        assert_eq!(ids(&queues, &level), [2, 4, 5]);
        assert_eq!(queues.slots.len(), 3);
        queues.push_back(&mut level, order(6, 1));
        assert_eq!(queues.slots.len(), 4);
        assert_eq!(ids(&queues, &level), [2, 4, 5, 6]);
    }

    #[test]
    fn levels_sharing_the_slab_keep_separate_queues() {
        let mut queues = Queues::default();
        let mut a = LimitLevel::new(Price::new(100));
        let mut b = LimitLevel::new(Price::new(101));
        for id in 1..=6 {
            let level = if id % 2 == 0 { &mut b } else { &mut a };
            queues.push_back(level, order(id, 10));
        }
        let fill = queues.fill_front(&mut a, 25).unwrap();
        assert_eq!((fill.maker_id, fill.qty, fill.maker_remaining), (1, 10, 0));
        let fill = queues.fill_front(&mut a, 4).unwrap();
        assert_eq!((fill.maker_id, fill.qty, fill.maker_remaining), (3, 4, 6));
        assert_eq!(ids(&queues, &a), [3, 5]);
        assert_eq!(ids(&queues, &b), [2, 4, 6]);
        assert_eq!((a.total_qty, b.total_qty), (16, 30));

        queues.fill_front(&mut a, 6);
        queues.fill_front(&mut a, 10);
        assert!(queues.fill_front(&mut a, 1).is_none());
        assert_eq!(ids(&queues, &a), [] as [u64; 0]);
        assert_eq!(ids(&queues, &b), [2, 4, 6]);
    }

    #[test]
    fn reduce_keeps_the_place_and_the_total() {
        let mut queues = Queues::default();
        let mut level = LimitLevel::new(Price::new(100));
        let first = queues.push_back(&mut level, order(1, 10));
        queues.push_back(&mut level, order(2, 10));
        assert_eq!(queues.reduce(&mut level, first, Qty::new(3)).qty.inner(), 3);
        assert_eq!(ids(&queues, &level), [1, 2]);
        assert_eq!(level.total_qty, 13);
    }
}
