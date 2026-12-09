//! The benchmark workloads and the code that times them.
//!
//! `benches/matching_bench.rs` runs them on this crate's `OrderBook`.
//! `compare/` runs the same workloads on this crate and on another order book
//! crate. A [`Book`] turns each operation into its own types before timing
//! starts, so only the book's own calls are timed.

use std::hint::black_box;
use std::time::Instant;

use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};

/// One step of a workload, in this crate's types.
#[derive(Clone, Copy)]
pub enum Op {
    Submit(Order),
    Cancel(u64),
}

/// An order book the workloads can run on.
pub trait Book {
    /// An [`Op`] in the book's own types, made before timing starts.
    type Op;
    fn empty() -> Self;
    fn prepare(op: &Op) -> Self::Op;
    fn apply(&mut self, op: &Self::Op);
    fn resting(&self) -> Resting;
}

/// Every level that holds orders, best price first on each side, as
/// (price, open quantity, number of orders) in the units the workloads use.
pub struct Resting {
    pub bids: Vec<(u128, u128, usize)>,
    pub asks: Vec<(u128, u128, usize)>,
}

impl Resting {
    pub fn levels(&self) -> usize {
        self.bids.len() + self.asks.len()
    }
}

impl Book for OrderBook {
    type Op = Op;

    fn empty() -> Self {
        OrderBook::new()
    }

    fn prepare(op: &Op) -> Op {
        *op
    }

    fn apply(&mut self, op: &Op) {
        match *op {
            Op::Submit(order) => {
                black_box(self.submit(order).expect("valid order"));
            }
            Op::Cancel(id) => {
                black_box(self.cancel(id));
            }
        }
    }

    fn resting(&self) -> Resting {
        let side = |side| {
            self.depth(side, usize::MAX)
                .iter()
                .map(|level| {
                    (
                        u128::from(level.price.inner()),
                        level.total_qty,
                        level.orders,
                    )
                })
                .collect()
        };
        Resting {
            bids: side(Side::Buy),
            asks: side(Side::Sell),
        }
    }
}

pub struct Case {
    pub name: &'static str,
    pub unit: &'static str,
    pub levels: usize,
    /// Orders at each price at the start.
    pub per_level: usize,
    pub setup: Vec<Op>,
    pub timed: Vec<Op>,
    /// Units of work in `timed`, to report time per unit.
    units: usize,
    /// Fresh books per sample, so a sample is long enough to time well.
    pub reps: usize,
}

/// A case with its operations in one book's types.
pub struct Run<'a, B: Book> {
    pub case: &'a Case,
    setup: Vec<B::Op>,
    timed: Vec<B::Op>,
}

impl<'a, B: Book> Run<'a, B> {
    pub fn new(case: &'a Case) -> Self {
        Self {
            case,
            setup: case.setup.iter().map(B::prepare).collect(),
            timed: case.timed.iter().map(B::prepare).collect(),
        }
    }

    fn set_up(&self) -> B {
        let mut book = B::empty();
        for op in &self.setup {
            book.apply(op);
        }
        book
    }

    /// Times `case.reps` fresh books; returns nanoseconds per unit.
    pub fn sample(&self) -> f64 {
        let mut books: Vec<B> = (0..self.case.reps).map(|_| self.set_up()).collect();
        let start = Instant::now();
        for book in &mut books {
            for op in &self.timed {
                book.apply(op);
            }
        }
        let elapsed = start.elapsed();
        drop(black_box(books));
        elapsed.as_nanos() as f64 / (self.case.reps * self.case.units) as f64
    }

    /// What rests in a book after the whole case.
    pub fn resting_after(&self) -> Resting {
        let mut book = self.set_up();
        for op in &self.timed {
            book.apply(op);
        }
        book.resting()
    }
}

/// Every workload, in the order the tables list them.
pub fn cases() -> Vec<Case> {
    vec![
        insert_case(200),
        insert_case(2_000),
        cancel_case(200, 4),
        cancel_case(2_000, 4),
        cancel_case(20, 500),
        mixed_case(200, 4),
        mixed_case(2_000, 4),
        mixed_case(20_000, 4),
        mixed_case(20, 500),
        sweep_case(1_000),
        sweep_case(10_000),
    ]
}

/// xorshift64: deterministic, so every book gets the same orders.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

const MID: u64 = 1_000_000;

fn order(id: u64, side: Side, price: u64, qty: u64) -> Order {
    Order {
        id,
        side,
        price: Price::new(price),
        qty: Qty::new(qty),
        timestamp: id,
        owner: None,
    }
}

/// Price `offset` ticks away from the middle, on the passive side.
fn passive_price(side: Side, offset: u64) -> u64 {
    match side {
        Side::Buy => MID - offset,
        Side::Sell => MID + offset,
    }
}

fn side_of(bit: u64) -> Side {
    if bit & 1 == 0 {
        Side::Buy
    } else {
        Side::Sell
    }
}

/// `per_level` orders at each of `levels` prices, half bids and half asks,
/// submitted in random order. Ids are `1..`.
fn full_band(rng: &mut Rng, levels: usize, per_level: usize) -> Vec<Order> {
    let half = levels as u64 / 2;
    let mut orders = Vec::new();
    for side in [Side::Buy, Side::Sell] {
        for offset in 1..=half {
            for _ in 0..per_level {
                orders.push(order(
                    0,
                    side,
                    passive_price(side, offset),
                    1 + rng.below(100),
                ));
            }
        }
    }
    rng.shuffle(&mut orders);
    for (i, order) in orders.iter_mut().enumerate() {
        order.id = i as u64 + 1;
    }
    orders
}

fn reps_for(units: usize) -> usize {
    (20_000 / units).max(1)
}

/// New price levels: one passive order at each of `levels` new prices.
fn insert_case(levels: usize) -> Case {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ levels as u64);
    let timed: Vec<Op> = full_band(&mut rng, levels, 1)
        .into_iter()
        .map(Op::Submit)
        .collect();
    Case {
        name: "insert",
        unit: "order",
        levels,
        per_level: 1,
        setup: Vec::new(),
        units: timed.len(),
        reps: reps_for(timed.len()),
        timed,
    }
}

/// Cancel every order, in random order, from a book with `per_level` orders
/// at each of `levels` prices.
fn cancel_case(levels: usize, per_level: usize) -> Case {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03 ^ levels as u64);
    let setup = full_band(&mut rng, levels, per_level);
    let mut ids: Vec<u64> = setup.iter().map(|o| o.id).collect();
    rng.shuffle(&mut ids);
    let timed: Vec<Op> = ids.into_iter().map(Op::Cancel).collect();
    Case {
        name: "cancel",
        unit: "cancel",
        levels,
        per_level,
        setup: setup.into_iter().map(Op::Submit).collect(),
        units: timed.len(),
        reps: reps_for(timed.len()),
        timed,
    }
}

/// Mixed flow on a book that starts with `per_level` orders at each of
/// `levels` prices: 65 % passive adds in the band, 30 % cancels of a random
/// earlier order (a miss if it was filled), 5 % marketable orders that take
/// about six resting orders.
fn mixed_case(levels: usize, per_level: usize) -> Case {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D ^ levels as u64);
    let half = levels as u64 / 2;
    let setup = full_band(&mut rng, levels, per_level);
    let mut live: Vec<u64> = setup.iter().map(|o| o.id).collect();
    let mut next_id = live.len() as u64 + 1;
    let mut timed = Vec::with_capacity(20_000);
    while timed.len() < 20_000 {
        let roll = rng.below(100);
        let side = side_of(rng.next() >> 7);
        let id = next_id;
        if roll < 65 || (roll < 95 && live.is_empty()) {
            let price = passive_price(side, 1 + rng.below(half));
            timed.push(Op::Submit(order(id, side, price, 1 + rng.below(100))));
            live.push(id);
            next_id += 1;
        } else if roll < 95 {
            let i = rng.below(live.len() as u64) as usize;
            timed.push(Op::Cancel(live.swap_remove(i)));
        } else {
            let limit = passive_price(side.opposite(), half);
            timed.push(Op::Submit(order(id, side, limit, 100 + rng.below(401))));
            next_id += 1;
        }
    }
    Case {
        name: "mixed",
        unit: "op",
        levels,
        per_level,
        setup: setup.into_iter().map(Op::Submit).collect(),
        units: timed.len(),
        reps: 1,
        timed,
    }
}

/// One buy that takes every ask: `levels` levels with one order each.
fn sweep_case(levels: usize) -> Case {
    let setup: Vec<Op> = (1..=levels as u64)
        .map(|i| Op::Submit(order(i, Side::Sell, MID + i, 1)))
        .collect();
    let taker = order(
        levels as u64 + 1,
        Side::Buy,
        MID + levels as u64,
        levels as u64,
    );
    Case {
        name: "sweep",
        unit: "level",
        levels,
        per_level: 1,
        setup,
        timed: vec![Op::Submit(taker)],
        units: levels,
        reps: reps_for(levels),
    }
}

pub fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

pub fn arg(args: &[String], name: &str, default: usize) -> usize {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|v| v.parse().expect("a whole number"))
        .unwrap_or(default)
        .max(1)
}
