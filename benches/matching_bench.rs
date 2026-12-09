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
//! The workloads are in `workloads/mod.rs`, which `compare/` shares to run
//! them on another order book crate too.
//!
//! The storage experiment in `BENCHMARKS.md` ran these workloads on three
//! price-level indexes; its code is in the commit named there.

mod workloads;

use high_performance_matching_engine::OrderBook;
use workloads::{arg, cases, median, Run};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rounds = arg(&args, "--rounds", 5);
    let samples = arg(&args, "--samples", 21);

    let cases = cases();
    let runs: Vec<Run<OrderBook>> = cases.iter().map(Run::new).collect();

    for run in &runs {
        let case = run.case;
        println!(
            "# {} {}x{}: {} setup ops, {} timed ops x {} books, levels after: {}",
            case.name,
            case.levels,
            case.per_level,
            case.setup.len(),
            case.timed.len(),
            case.reps,
            run.resting_after().levels()
        );
    }

    // medians[case][round]
    let mut medians = vec![Vec::new(); runs.len()];
    for round in 0..rounds {
        for (c, run) in runs.iter().enumerate() {
            let case = run.case;
            run.sample(); // warm-up
            let mut times: Vec<f64> = (0..samples).map(|_| run.sample()).collect();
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
