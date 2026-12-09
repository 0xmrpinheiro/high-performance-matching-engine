//! Order book benchmarks: insert, cancel, mixed flow and sweeps.
//!
//! ```text
//! cargo bench --locked --bench matching_bench
//! ```
//!
//! Options after `--`: `--rounds N` (default 5), `--samples N` (default 21).
//! Each round takes `samples` timed samples of every workload and keeps the
//! median. The table shows the lowest and highest of the round medians.
//!
//! Most workloads keep a few orders at each price. The cancel and mixed
//! workloads also run on a book with deep queues: 500 orders at each price.
//!
//! The storage experiment in `BENCHMARKS.md` ran these workloads on three
//! price-level indexes; its code is in the commit named there.

use std::hint::black_box;
use std::time::Instant;

use high_performance_matching_engine::{Order, OrderBook, Price, Qty, Side};

fn apply(book: &mut OrderBook, op: &Op) {
    match *op {
        Op::Submit(order) => {
            black_box(book.submit(order).expect("valid order"));
        }
        Op::Cancel(id) => {
            black_box(book.cancel(id));
        }
    }
}

#[derive(Clone, Copy)]
enum Op {
    Submit(Order),
    Cancel(u64),
}

struct Case {
    name: &'static str,
    unit: &'static str,
    levels: usize,
    /// Orders at each price at the start.
    per_level: usize,
    setup: Vec<Op>,
    timed: Vec<Op>,
    /// Units of work in `timed`, to report time per unit.
    units: usize,
    /// Fresh books per sample, so a sample is long enough to time well.
    reps: usize,
}

/// Times `case.reps` fresh books; returns nanoseconds per unit.
fn sample(case: &Case) -> f64 {
    let mut books: Vec<OrderBook> = (0..case.reps)
        .map(|_| {
            let mut book = OrderBook::new();
            for op in &case.setup {
                apply(&mut book, op);
            }
            book
        })
        .collect();
    let start = Instant::now();
    for book in &mut books {
        for op in &case.timed {
            apply(book, op);
        }
    }
    let elapsed = start.elapsed();
    drop(black_box(books));
    elapsed.as_nanos() as f64 / (case.reps * case.units) as f64
}

fn levels_after(case: &Case) -> usize {
    let mut book = OrderBook::new();
    for op in case.setup.iter().chain(&case.timed) {
        apply(&mut book, op);
    }
    book.level_count(Side::Buy) + book.level_count(Side::Sell)
}

/// xorshift64: deterministic, so every index gets the same orders.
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

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

fn arg(args: &[String], name: &str, default: usize) -> usize {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|v| v.parse().expect("a whole number"))
        .unwrap_or(default)
        .max(1)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rounds = arg(&args, "--rounds", 5);
    let samples = arg(&args, "--samples", 21);

    let cases = vec![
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
    ];

    for case in &cases {
        println!(
            "# {} {}x{}: {} setup ops, {} timed ops x {} books, levels after: {}",
            case.name,
            case.levels,
            case.per_level,
            case.setup.len(),
            case.timed.len(),
            case.reps,
            levels_after(case)
        );
    }

    // medians[case][round]
    let mut medians = vec![Vec::new(); cases.len()];
    for round in 0..rounds {
        for (c, case) in cases.iter().enumerate() {
            sample(case); // warm-up
            let mut times: Vec<f64> = (0..samples).map(|_| sample(case)).collect();
            let m = median(&mut times);
            medians[c].push(m);
            println!(
                "round {} {} {}x{}: ns/{}: {:.1}",
                round + 1,
                case.name,
                case.levels,
                case.per_level,
                case.unit,
                m
            );
        }
    }

    println!();
    println!(
        "Nanoseconds per unit, lowest-highest of {rounds} round medians ({samples} samples each)."
    );
    println!();
    println!("| Workload | Levels | Orders per level | Unit | OrderBook |");
    println!("| --- | ---: | ---: | --- | ---: |");
    for (case, m) in cases.iter().zip(&mut medians) {
        m.sort_by(|a, b| a.total_cmp(b));
        println!(
            "| {} | {} | {} | {} | {:.0}–{:.0} |",
            case.name,
            case.levels,
            case.per_level,
            case.unit,
            m[0],
            m[m.len() - 1]
        );
    }
}
