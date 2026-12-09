//! Runs the workloads of `benches/matching_bench.rs` on this crate's
//! `OrderBook` and on orderbook-rs, and checks that both books end every
//! workload with the same levels.
//!
//! ```text
//! cd compare
//! cargo run --release --locked
//! ```
//!
//! orderbook-rs needs Rust 1.95 or later, so this is a separate crate that
//! the main crate and its tests never build. `BENCHMARKS.md` explains the
//! choice of orderbook-rs and how its semantics differ.
//!
//! Options after `--`: `--rounds N` (default 5), `--samples N` (default 21).
//! Each round takes `samples` timed samples of every workload on each book,
//! the two books taking turns, and keeps each book's median. The table shows
//! the lowest and highest of the round medians, and of their ratio.

#[path = "../../benches/workloads/mod.rs"]
mod workloads;

use std::hint::black_box;

use high_performance_matching_engine::{OrderBook, Side};
use orderbook_rs::prelude::{Id, Side as TheirSide, TimeInForce};
use workloads::{arg, cases, median, Book, Case, Op, Resting, Run};

/// orderbook-rs's book, with no extra fields on its orders.
struct Theirs(orderbook_rs::OrderBook<()>);

/// An [`Op`] in orderbook-rs's types.
#[derive(Clone, Copy)]
enum TheirOp {
    Submit {
        id: Id,
        side: TheirSide,
        price: u128,
        qty: u64,
    },
    Cancel(Id),
}

impl Book for Theirs {
    type Op = TheirOp;

    fn empty() -> Self {
        Theirs(orderbook_rs::OrderBook::new("BENCH"))
    }

    /// Both books get the same integers: orderbook-rs takes plain integer
    /// prices and quantities, and `inner()` is this crate's value in its
    /// smallest steps.
    fn prepare(op: &Op) -> TheirOp {
        match *op {
            Op::Submit(order) => TheirOp::Submit {
                id: Id::Sequential(order.id),
                side: match order.side {
                    Side::Buy => TheirSide::Buy,
                    Side::Sell => TheirSide::Sell,
                },
                price: u128::from(order.price.inner()),
                qty: order.qty.inner(),
            },
            Op::Cancel(id) => TheirOp::Cancel(Id::Sequential(id)),
        }
    }

    /// A good-till-cancel limit order that trades what it can and rests the
    /// rest, like `OrderBook::submit`. The `_with_result` call returns the
    /// fills to the caller, as `submit` does.
    fn apply(&mut self, op: &TheirOp) {
        match *op {
            TheirOp::Submit {
                id,
                side,
                price,
                qty,
            } => {
                black_box(
                    self.0
                        .add_limit_order_with_result(id, price, qty, side, TimeInForce::Gtc, None)
                        .expect("valid order"),
                );
            }
            TheirOp::Cancel(id) => {
                black_box(
                    self.0
                        .cancel_order(id)
                        .expect("a cancel that fails only on a fault"),
                );
            }
        }
    }

    fn resting(&self) -> Resting {
        let snapshot = self
            .0
            .create_snapshot(usize::MAX)
            .expect("a snapshot of a book no other thread uses");
        let [bids, asks] = [&snapshot.bids, &snapshot.asks].map(|levels| {
            levels
                .iter()
                .map(|level| {
                    let qty = u128::from(level.visible_quantity().as_u64())
                        + u128::from(level.hidden_quantity().as_u64());
                    (level.price().as_u128(), qty, level.order_count())
                })
                .collect()
        });
        Resting { bids, asks }
    }
}

/// Stops with the first level where the two books differ.
fn check_same(case: &Case, ours: &Resting, theirs: &Resting) {
    for (side, a, b) in [
        ("bid", &ours.bids, &theirs.bids),
        ("ask", &ours.asks, &theirs.asks),
    ] {
        if a != b {
            let at = a.iter().zip(b).take_while(|(x, y)| x == y).count();
            panic!(
                "{} {}x{}: the books end with different {side}s: {} levels against {}; \
                 {side} level {at} (price, quantity, orders) is {:?} against {:?}",
                case.name,
                case.levels,
                case.per_level,
                a.len(),
                b.len(),
                a.get(at),
                b.get(at)
            );
        }
    }
}

/// "lowest–highest" of `values`.
fn range(mut values: Vec<f64>, decimals: usize) -> String {
    values.sort_by(|a, b| a.total_cmp(b));
    let (low, high) = (values[0], values[values.len() - 1]);
    format!("{low:.decimals$}–{high:.decimals$}")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rounds = arg(&args, "--rounds", 5);
    let samples = arg(&args, "--samples", 21);

    let cases = cases();
    let ours: Vec<Run<OrderBook>> = cases.iter().map(Run::new).collect();
    let theirs: Vec<Run<Theirs>> = cases.iter().map(Run::new).collect();

    for (a, b) in ours.iter().zip(&theirs) {
        let case = a.case;
        let resting = a.resting_after();
        check_same(case, &resting, &b.resting_after());
        println!(
            "# {} {}x{}: {} setup ops, {} timed ops x {} books, levels after: {} in both books",
            case.name,
            case.levels,
            case.per_level,
            case.setup.len(),
            case.timed.len(),
            case.reps,
            resting.levels()
        );
    }

    // medians[case][round] = (OrderBook, orderbook-rs)
    let mut medians = vec![Vec::new(); cases.len()];
    for round in 0..rounds {
        for (c, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            let case = a.case;
            a.sample(); // warm-up
            b.sample();
            let (mut times_a, mut times_b) = (Vec::new(), Vec::new());
            for s in 0..samples {
                // Turns, with the first place swapping, so a change in the
                // machine's load reaches both books alike.
                if s % 2 == 0 {
                    times_a.push(a.sample());
                    times_b.push(b.sample());
                } else {
                    times_b.push(b.sample());
                    times_a.push(a.sample());
                }
            }
            let m = (median(&mut times_a), median(&mut times_b));
            medians[c].push(m);
            println!(
                "round {} {} {}x{}: ns/{}: OrderBook {:.1}, orderbook-rs {:.1}",
                round + 1,
                case.name,
                case.levels,
                case.per_level,
                case.unit,
                m.0,
                m.1
            );
        }
    }

    println!();
    println!(
        "Nanoseconds per unit, lowest-highest of {rounds} round medians ({samples} samples \
         each, the books taking turns). The last column divides orderbook-rs's median by \
         OrderBook's in each round."
    );
    println!();
    println!(
        "| Workload | Levels | Orders per level | Unit | OrderBook | orderbook-rs | orderbook-rs ÷ OrderBook |"
    );
    println!("| --- | ---: | ---: | --- | ---: | ---: | ---: |");
    for (case, m) in cases.iter().zip(&medians) {
        println!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            case.name,
            case.levels,
            case.per_level,
            case.unit,
            range(m.iter().map(|m| m.0).collect(), 0),
            range(m.iter().map(|m| m.1).collect(), 0),
            range(m.iter().map(|m| m.1 / m.0).collect(), 2)
        );
    }
}
