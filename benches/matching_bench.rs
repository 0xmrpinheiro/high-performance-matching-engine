//! Order book benchmarks: insert, cancel, mixed flow and sweeps.
//!
//! ```text
//! cargo bench --locked --bench matching_bench
//! cargo bench --locked --features index-experiment --bench matching_bench
//! ```
//!
//! The first command times the shipped `OrderBook`. The second times the same
//! workloads on every price-level index of the storage experiment, interleaved,
//! and applies the decision rule written in `BENCHMARKS.md`.
//!
//! Options after `--`: `--rounds N` (default 5), `--samples N` (default 21).
//! Each round takes `samples` timed samples of every workload and index, rotating
//! the order of the indexes from one sample to the next, and keeps the median.
//! The table shows the lowest and highest of the round medians.

use std::hint::black_box;
use std::time::Instant;

use high_performance_matching_engine::{Order, Price, Qty, Side};

/// What the benchmark needs from a book.
trait Engine {
    fn new() -> Self;
    fn apply(&mut self, op: &Op);
    fn levels(&self) -> usize;
}

macro_rules! engine {
    ($ty:ty) => {
        impl Engine for $ty {
            fn new() -> Self {
                <$ty>::new()
            }
            fn apply(&mut self, op: &Op) {
                match *op {
                    Op::Submit(order) => {
                        black_box(self.submit(order));
                    }
                    Op::Cancel(id) => {
                        black_box(self.cancel(id));
                    }
                }
            }
            fn levels(&self) -> usize {
                self.bid_levels() + self.ask_levels()
            }
        }
    };
}

#[cfg(feature = "index-experiment")]
mod engines {
    use super::*;
    use high_performance_matching_engine::index_experiment::{
        BTreeMapBook, SkipListBook, SortedVecBook,
    };
    engine!(SkipListBook);
    engine!(BTreeMapBook);
    engine!(SortedVecBook);
    pub const NAMES: [&str; 3] = ["skip list", "BTreeMap", "sorted Vec"];
    pub type E0 = SkipListBook;
    pub type E1 = BTreeMapBook;
    pub type E2 = SortedVecBook;
}

#[cfg(not(feature = "index-experiment"))]
mod engines {
    use super::*;
    use high_performance_matching_engine::OrderBook;
    engine!(OrderBook);
    pub const NAMES: [&str; 1] = ["OrderBook"];
    pub type E0 = OrderBook;
}

use engines::*;
use super_engine::*;

/// Dispatch by index into `engines`.
mod super_engine {
    use super::*;

    pub fn sample(variant: usize, case: &Case) -> f64 {
        match variant {
            0 => run::<E0>(case),
            #[cfg(feature = "index-experiment")]
            1 => run::<E1>(case),
            #[cfg(feature = "index-experiment")]
            2 => run::<E2>(case),
            _ => unreachable!(),
        }
    }

    pub fn levels_after(variant: usize, case: &Case) -> usize {
        match variant {
            0 => final_levels::<E0>(case),
            #[cfg(feature = "index-experiment")]
            1 => final_levels::<E1>(case),
            #[cfg(feature = "index-experiment")]
            2 => final_levels::<E2>(case),
            _ => unreachable!(),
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
    setup: Vec<Op>,
    timed: Vec<Op>,
    /// Units of work in `timed`, to report time per unit.
    units: usize,
    /// Fresh books per sample, so a sample is long enough to time well.
    reps: usize,
    /// Whether the storage decision uses this case.
    decides: bool,
}

/// Timed books in one sample; returns nanoseconds per unit.
fn run<E: Engine>(case: &Case) -> f64 {
    let mut books: Vec<E> = (0..case.reps)
        .map(|_| {
            let mut book = E::new();
            for op in &case.setup {
                book.apply(op);
            }
            book
        })
        .collect();
    let start = Instant::now();
    for book in &mut books {
        for op in &case.timed {
            book.apply(op);
        }
    }
    let elapsed = start.elapsed();
    drop(black_box(books));
    elapsed.as_nanos() as f64 / (case.reps * case.units) as f64
}

fn final_levels<E: Engine>(case: &Case) -> usize {
    let mut book = E::new();
    for op in case.setup.iter().chain(&case.timed) {
        book.apply(op);
    }
    book.levels()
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
        setup: Vec::new(),
        units: timed.len(),
        reps: reps_for(timed.len()),
        timed,
        decides: false,
    }
}

/// Cancel every order, in random order, from a book with 4 orders per level.
fn cancel_case(levels: usize) -> Case {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03 ^ levels as u64);
    let setup = full_band(&mut rng, levels, 4);
    let mut ids: Vec<u64> = setup.iter().map(|o| o.id).collect();
    rng.shuffle(&mut ids);
    let timed: Vec<Op> = ids.into_iter().map(Op::Cancel).collect();
    Case {
        name: "cancel",
        unit: "cancel",
        levels,
        setup: setup.into_iter().map(Op::Submit).collect(),
        units: timed.len(),
        reps: reps_for(timed.len()),
        timed,
        decides: false,
    }
}

/// Mixed flow on a book with about `levels` live levels: 65 % passive adds in
/// the band, 30 % cancels of a random earlier order (a miss if it was filled),
/// 5 % marketable orders that take about six resting orders.
fn mixed_case(levels: usize, decides: bool) -> Case {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D ^ levels as u64);
    let half = levels as u64 / 2;
    let setup = full_band(&mut rng, levels, 4);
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
        setup: setup.into_iter().map(Op::Submit).collect(),
        units: timed.len(),
        reps: 1,
        timed,
        decides,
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
        setup,
        timed: vec![Op::Submit(taker)],
        units: levels,
        reps: reps_for(levels),
        decides: false,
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
}

/// Lowest, middle and highest of the round medians.
#[derive(Clone, Copy)]
struct Range {
    min: f64,
    mid: f64,
    max: f64,
}

/// `fast` is at least 1.25 times faster than `slow` and the ranges do not overlap.
fn clearly_faster(fast: Range, slow: Range) -> bool {
    slow.mid >= 1.25 * fast.mid && fast.max < slow.min
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rounds = arg(&args, "--rounds", 5);
    let samples = arg(&args, "--samples", 21);
    let variants = NAMES.len();

    let cases = vec![
        insert_case(200),
        insert_case(2_000),
        cancel_case(200),
        cancel_case(2_000),
        mixed_case(200, true),
        mixed_case(2_000, true),
        mixed_case(20_000, false),
        sweep_case(1_000),
        sweep_case(10_000),
    ];

    for case in &cases {
        let after: Vec<String> = (0..variants)
            .map(|v| levels_after(v, case).to_string())
            .collect();
        println!(
            "# {} {}: {} setup ops, {} timed ops x {} books, levels after: {}",
            case.name,
            case.levels,
            case.setup.len(),
            case.timed.len(),
            case.reps,
            after.join("/")
        );
    }

    // medians[case][variant][round]
    let mut medians = vec![vec![Vec::new(); variants]; cases.len()];
    for round in 0..rounds {
        for (c, case) in cases.iter().enumerate() {
            let mut times = vec![Vec::new(); variants];
            for v in 0..variants {
                sample(v, case); // warm-up
            }
            for s in 0..samples {
                for k in 0..variants {
                    let v = (k + s + round) % variants;
                    times[v].push(sample(v, case));
                }
            }
            let line: Vec<String> = (0..variants)
                .map(|v| {
                    let m = median(&mut times[v]);
                    medians[c][v].push(m);
                    format!("{} {:.1}", NAMES[v], m)
                })
                .collect();
            println!(
                "round {} {} {}: ns/{}: {}",
                round + 1,
                case.name,
                case.levels,
                case.unit,
                line.join(", ")
            );
        }
    }

    let ranges: Vec<Vec<Range>> = medians
        .iter_mut()
        .map(|per_variant| {
            per_variant
                .iter_mut()
                .map(|m| {
                    let mid = median(m);
                    Range {
                        min: m[0],
                        mid,
                        max: m[m.len() - 1],
                    }
                })
                .collect()
        })
        .collect();

    println!();
    println!(
        "Nanoseconds per unit, lowest-highest of {rounds} round medians ({samples} samples each)."
    );
    println!();
    let header: Vec<&str> = NAMES.to_vec();
    println!("| Workload | Levels | Unit | {} |", header.join(" | "));
    println!("| --- | ---: | --- |{}", " ---: |".repeat(variants));
    for (case, row) in cases.iter().zip(&ranges) {
        let cells: Vec<String> = row
            .iter()
            .map(|r| format!("{:.0}–{:.0}", r.min, r.max))
            .collect();
        println!(
            "| {}{} | {} | {} | {} |",
            case.name,
            if case.decides { " (decides)" } else { "" },
            case.levels,
            case.unit,
            cells.join(" | ")
        );
    }

    if variants == 3 {
        let deciding: Vec<&Vec<Range>> = cases
            .iter()
            .zip(&ranges)
            .filter(|(case, _)| case.decides)
            .map(|(_, row)| row)
            .collect();
        let skip_wins = deciding
            .iter()
            .all(|row| clearly_faster(row[0], row[1]) && clearly_faster(row[0], row[2]));
        let vec_wins = deciding.iter().all(|row| clearly_faster(row[2], row[1]));
        for (case, row) in cases.iter().zip(&ranges).filter(|(c, _)| c.decides) {
            println!(
                "mixed {}: BTreeMap / skip list = {:.2}, sorted Vec / skip list = {:.2}, BTreeMap / sorted Vec = {:.2} (middle round medians)",
                case.levels,
                row[1].mid / row[0].mid,
                row[2].mid / row[0].mid,
                row[1].mid / row[2].mid,
            );
        }
        let verdict = if skip_wins {
            "keep the skip list"
        } else if vec_wins {
            "replace the skip list with the sorted Vec"
        } else {
            "replace the skip list with BTreeMap"
        };
        println!("Decision rule: {verdict}");
    }
}
