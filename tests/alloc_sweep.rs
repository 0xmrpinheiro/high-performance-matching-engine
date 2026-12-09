//! Counts heap allocations while one order sweeps 1,000 price levels.
//!
//! The book should allocate only to grow the list of trades, not once per
//! level. (The old skip list allocated a scratch vector for every level it
//! removed.)

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call is passed straight to the system allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn order(id: u64, side: Side, price: u64, qty: u64) -> Order {
    Order {
        id,
        side,
        price: Price::new(price),
        qty: Qty::new(qty),
        timestamp: 0,
        owner: None,
    }
}

#[test]
fn a_sweep_does_not_allocate_per_level() {
    let mut book = OrderBook::new();
    for i in 1..=1_000 {
        book.submit(order(i, Side::Sell, 100 + i, 1)).unwrap();
    }
    let taker = order(1_001, Side::Buy, 1_100, 1_000);

    let before = ALLOCATIONS.load(Ordering::Relaxed);
    let result = book.submit(taker).unwrap();
    let allocations = ALLOCATIONS.load(Ordering::Relaxed) - before;

    assert_eq!(result.trades.len(), 1_000);
    assert!(book.is_empty());
    assert!(allocations < 20, "{allocations} allocations for one sweep");
}
