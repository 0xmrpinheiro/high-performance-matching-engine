# Benchmarks

Three sets of numbers: the shipped `OrderBook`, the change that stopped
cancel, reduce and lookup from scanning a queue, and the experiment that chose
how the book stores price levels. All numbers so far come from a shared, busy
machine and are **provisional**.

## The shipped order book

Command:

```bash
cargo bench --locked --bench matching_bench
```

It runs every workload (described under "Workloads" below) in 5 rounds of 21
samples and prints the lowest and highest round median.

- Machine: Windows 11 x86-64, AMD Ryzen 7 3800X (8 cores, 16 threads), shared
  with other jobs: CPU use averaged 65 % during these runs (from 17 % to
  100 %).
- Rust 1.100.1, the default `bench` profile (optimized).
- Code: commit `cc3a1fa`, run 8 times (the "after" runs in the next
  section). The table shows the lowest and highest of all 40 round medians.

| Workload | Levels | Orders per level | Unit | OrderBook |
| --- | ---: | ---: | --- | ---: |
| insert | 200 | 1 | order | 99–291 |
| insert | 2000 | 1 | order | 141–480 |
| cancel | 200 | 4 | cancel | 65–377 |
| cancel | 2000 | 4 | cancel | 102–441 |
| cancel | 20 | 500 | cancel | 59–287 |
| mixed | 200 | 4 | op | 98–181 |
| mixed | 2000 | 4 | op | 117–302 |
| mixed | 20000 | 4 | op | 187–912 |
| mixed | 20 | 500 | op | 83–238 |
| sweep | 1000 | 1 | level | 67–244 |
| sweep | 10000 | 1 | level | 90–337 |

These are times on one busy machine, not latency or throughput guarantees.
They include the order-id index and the trade list, and the drop of each
`MatchResult`. No other order book crate was measured, so they say nothing
about how this crate compares with others.

## Cancel, reduce and lookup without a scan

`cancel`, `reduce` and `order` used to find an order by scanning the queue at
its price. Commit `cc3a1fa` keeps every resting order in a slot of one slab
and links the orders at a price through their slots, so the book goes
straight to the order (`ARCHITECTURE.md`, "Cancel, reduce and lookup"). Commit
`50ab398` added two benchmark rows with deep queues, 500 orders at each of
20 prices, to show what the scan cost.

The two versions ran on the same machine in turns: the benchmark built at
`50ab398` (the old book, with the new rows) and at `cc3a1fa`, before, after,
before, after, 8 pairs in two sessions of 3 and 5 pairs. Each run is 5
rounds of 21 samples. Other programs kept the machine busy: CPU use averaged
65 % (from 17 % to 100 %), so these numbers are provisional too.

Nanoseconds per unit: the lowest and highest of each version's 40 round
medians, with their median in brackets. "Before ÷ after" divides the two
medians. "After faster" counts the pairs in which the after run's middle round
median was the lower one.

| Workload | Levels | Orders per level | Unit | Before | After | Before ÷ after | After faster |
| --- | ---: | ---: | --- | ---: | ---: | ---: | ---: |
| insert | 200 | 1 | order | 140–870 (251) | 99–291 (148) | 1.69 | 8 of 8 |
| insert | 2000 | 1 | order | 182–1094 (311) | 141–480 (213) | 1.46 | 8 of 8 |
| cancel | 200 | 4 | cancel | 85–270 (115) | 65–377 (98) | 1.17 | 5 of 8 |
| cancel | 2000 | 4 | cancel | 122–406 (167) | 102–441 (142) | 1.17 | 5 of 8 |
| cancel | 20 | 500 | cancel | 150–585 (185) | 59–287 (92) | 2.02 | 8 of 8 |
| mixed | 200 | 4 | op | 118–251 (151) | 98–181 (112) | 1.35 | 7 of 8 |
| mixed | 2000 | 4 | op | 141–448 (193) | 117–302 (154) | 1.25 | 6 of 8 |
| mixed | 20000 | 4 | op | 281–1563 (638) | 187–912 (383) | 1.67 | 7 of 8 |
| mixed | 20 | 500 | op | 144–492 (199) | 83–238 (99) | 2.01 | 8 of 8 |
| sweep | 1000 | 1 | level | 97–718 (255) | 67–244 (106) | 2.41 | 8 of 8 |
| sweep | 10000 | 1 | level | 119–1344 (317) | 90–337 (148) | 2.15 | 8 of 8 |

What this shows:

- With 500 orders at each price, cancels and the mixed flow took about half
  as long (medians 185 to 92 ns per cancel, 199 to 99 ns per operation), and
  the new version was faster in all 8 pairs.
- With 4 orders at each price the scan was short and cheap. Cancels there
  did not clearly change: the new version was faster in only 5 of 8 pairs.
- New levels and sweeps got faster in all 8 pairs, although the change did
  not aim at them: a new level no longer allocates a queue of its own, and an
  emptied level no longer frees one.
- The ranges overlap because the machine's load changed from run to run.
  The two least busy pairs (runs that averaged 20 % to 38 % CPU use)
  favoured the new version on every row. `tests/queue_depth.rs` checks the change in a way that does not
  depend on load: the same operations on the last order of a 20,000-order
  queue and of a 2-order queue take about as long, where they used to differ
  200 to 600 times.

To run the comparison again, build the benchmark at each commit and run the
two in turns, several times each:

```bash
git checkout 50ab398
cargo bench --locked --bench matching_bench
git checkout cc3a1fa
cargo bench --locked --bench matching_bench
```

## Storage decision: skip list, BTreeMap or sorted Vec?

Each side of the book keeps its price levels in an ordered index. The crate
started with a hand-written skip list that uses `unsafe` code. This experiment
asks whether the skip list earns that `unsafe` code, or whether a standard
`BTreeMap` or a sorted `Vec` should replace it.

### Rule, fixed before the experiment ran (only a 1-round smoke run came first)

The skip list stays only if it wins clearly on mixed flow. "Clearly" means: on
both mixed-flow workloads (about 200 and about 2,000 live levels), its middle
round median is at least 1.25 times faster than each other index, and its range
of round medians does not overlap theirs. Otherwise `BTreeMap` replaces it,
unless the sorted `Vec` beats `BTreeMap` clearly by the same test, in which case
the sorted `Vec` replaces it. The crate then has no `unsafe` code and gets
`#![forbid(unsafe_code)]`.

The other workloads (insert, cancel, sweep, and a mixed flow at about 20,000
levels) are reported for information. They do not decide.

### The three indexes

All three sit behind one private trait, so a single benchmark binary runs the
same book code on each. Each index maps a sort key to a price level, best
price first.

- **Skip list**: the original skip list, with the cheap fixes from the design
  review: the search path lives on the stack instead of a new `Vec` per call, a
  new level needs one descent instead of two, a removed level is moved out
  instead of cloned, and removing the best level unlinks it from the head
  without a search.
- **BTreeMap**: `std::collections::BTreeMap`.
- **Sorted Vec**: two parallel vectors (keys and levels) sorted so the best
  level is last. Lookups are a binary search; adding or removing a level moves
  the elements after it.

### Workloads

Every workload goes through the public `submit` and `cancel` calls. The orders
come from a fixed-seed generator, so each index gets the same orders.

- **insert**: one passive order at each of N new prices, half bids and half asks,
  in random order. Time per order.
- **cancel**: a book with 4 orders at each of N prices; cancel every order in
  random order. Time per cancel.
- **mixed**: a book with 4 orders at each of N prices, then 20,000 operations:
  65 % passive orders at a random price in the band, 30 % cancels of a random
  earlier order (a miss if that order was already filled), and 5 % orders that
  cross the spread and take about six resting orders. Time per operation.
- **sweep**: N asks with one order each; one buy takes them all. Time per level.

The shipped benchmark also runs cancel and mixed with 500 orders at each of
20 prices (the rows with 500 under "Orders per level"). The storage
experiment did not have those rows.

Setup is not timed. Dropping the books is not timed. Dropping each
`MatchResult` is.

The rule and the workloads come from the design review and were fixed before
the experiment. One short run (1 round, 3 samples) checked that the benchmark
works before this file was committed.

### Result: BTreeMap replaces the skip list

All numbers below are **provisional**. Other jobs were using the machine: CPU
use averaged 58 % to 100 % during the runs. A re-run on a quiet machine should
replace them (see "Run it again").

- Machine: Windows 11 x86-64, AMD Ryzen 7 3800X (8 cores, 16 threads).
- Rust 1.100.1, the default `bench` profile (optimized).
- Code: commit `2686a45` ("Put price levels behind a private index trait and
  add cancel").
- Command, three times: `cargo bench --locked --features index-experiment --bench matching_bench`
  (5 rounds, 21 samples per round; in each sample the indexes take turns in a
  rotating order).

Run 2 (CPU use from other jobs: average 58 %, from 25 % to 98 %), nanoseconds
per unit, lowest to highest of the 5 round medians:

| Workload | Levels | Unit | skip list | BTreeMap | sorted Vec |
| --- | ---: | --- | ---: | ---: | ---: |
| insert | 200 | order | 228–479 | 160–356 | 171–377 |
| insert | 2000 | order | 287–644 | 197–450 | 493–893 |
| cancel | 200 | cancel | 119–291 | 88–212 | 81–189 |
| cancel | 2000 | cancel | 198–378 | 129–218 | 144–236 |
| mixed (decides) | 200 | op | 141–195 | 118–162 | 98–134 |
| mixed (decides) | 2000 | op | 206–315 | 149–216 | 125–189 |
| mixed | 20000 | op | 580–1520 | 343–777 | 308–677 |
| sweep | 1000 | level | 128–343 | 124–299 | 71–187 |
| sweep | 10000 | level | 211–498 | 182–430 | 169–281 |

The "Levels" column is the number of prices with orders at the start. During
the mixed flow, orders that cross the spread empty some levels near the
middle: at the end, about 138, 1,405 and 18,709 levels hold orders.

The deciding rows in all three runs (middle round median; "x slower" is that
index's time divided by the fastest index's time). Only run 2's full output is
kept below; runs 1 and 3 are recorded as these ratios only.

| Run | CPU use during run (average) | Mixed, 200 levels | Mixed, 2,000 levels | Rule says |
| --- | ---: | --- | --- | --- |
| 1 | 100 % | skip list 1.48x, BTreeMap 1.28x slower than sorted Vec | skip list 1.75x, BTreeMap 1.24x slower than sorted Vec | BTreeMap |
| 2 | 58 % | skip list 1.49x, BTreeMap 1.20x slower than sorted Vec | skip list 1.66x, BTreeMap 1.20x slower than sorted Vec | BTreeMap |
| 3 | 58 % | skip list 1.41x, BTreeMap 1.16x slower than sorted Vec | skip list 1.69x, BTreeMap 1.21x slower than sorted Vec | BTreeMap |

What this shows:

- The skip list is the slowest index on the deciding workloads in every run
  (1.16 to 1.41 times slower than BTreeMap). By middle round median it is
  slower than BTreeMap on every row of every run, by 1.03 to 2.12 times. It
  does not earn its `unsafe` code, so it is deleted.
- The sorted Vec is faster than BTreeMap on mixed flow, by 1.16 to 1.28 times.
  That is below the rule's 1.25 on at least one deciding workload in every run,
  and the ranges overlap, so the rule picks BTreeMap. The sorted Vec is also
  much slower when many new levels appear deep in a large book (insert at
  2,000 levels), because each new level moves every level behind it.
- On a quiet machine the ranges will be narrower. If a quiet re-run shows the
  sorted Vec clearly faster on both deciding workloads, the rule picks it
  instead. Neither uses `unsafe` code, and swapping one for the other changes only
  `src/index.rs`.

### A second set of runs: same verdict

Three more runs of the same command on the same machine, natively (no Docker),
on 5 December 2026. No other benchmark or build of this project was running,
but other programs were (CPU use was about 97 % just after the runs), so these
numbers are provisional too.

| Run | Mixed, 200 levels | Mixed, 2,000 levels | Rule says |
| --- | --- | --- | --- |
| 4 | skip list 1.20x slower than BTreeMap; BTreeMap 1.25x slower than sorted Vec | skip list 1.45x; BTreeMap 1.13x | BTreeMap |
| 5 | skip list 1.20x; BTreeMap 1.22x | skip list 1.49x; BTreeMap 1.20x | BTreeMap |
| 6 | skip list 1.20x; BTreeMap 1.22x | skip list 1.47x; BTreeMap 1.17x | BTreeMap |

All six runs reach the same verdict. The sorted Vec again misses the rule's
1.25 on the 2,000-level workload in every run.

### Run it again

The experiment code is in commit `2686a45` only: later commits deleted the
losing indexes. In a checkout of that commit, run:

```bash
cargo bench --locked --features index-experiment --bench matching_bench
```

It prints every round, the table above, and the rule's verdict.

<details>
<summary>Full output of run 2, before the table</summary>

```text
# insert 200: 0 setup ops, 200 timed ops x 100 books, levels after: 200/200/200
# insert 2000: 0 setup ops, 2000 timed ops x 10 books, levels after: 2000/2000/2000
# cancel 200: 800 setup ops, 800 timed ops x 25 books, levels after: 0/0/0
# cancel 2000: 8000 setup ops, 8000 timed ops x 2 books, levels after: 0/0/0
# mixed 200: 800 setup ops, 20000 timed ops x 1 books, levels after: 138/138/138
# mixed 2000: 8000 setup ops, 20000 timed ops x 1 books, levels after: 1405/1405/1405
# mixed 20000: 80000 setup ops, 20000 timed ops x 1 books, levels after: 18709/18709/18709
# sweep 1000: 1000 setup ops, 1 timed ops x 20 books, levels after: 0/0/0
# sweep 10000: 10000 setup ops, 1 timed ops x 2 books, levels after: 0/0/0
round 1 insert 200: ns/order: skip list 479.4, BTreeMap 355.6, sorted Vec 377.1
round 1 insert 2000: ns/order: skip list 644.1, BTreeMap 449.8, sorted Vec 893.2
round 1 cancel 200: ns/cancel: skip list 190.1, BTreeMap 129.6, sorted Vec 115.0
round 1 cancel 2000: ns/cancel: skip list 241.8, BTreeMap 147.4, sorted Vec 166.0
round 1 mixed 200: ns/op: skip list 169.5, BTreeMap 160.6, sorted Vec 108.3
round 1 mixed 2000: ns/op: skip list 314.9, BTreeMap 216.0, sorted Vec 188.6
round 1 mixed 20000: ns/op: skip list 683.0, BTreeMap 402.3, sorted Vec 357.5
round 1 sweep 1000: ns/level: skip list 169.2, BTreeMap 143.1, sorted Vec 114.8
round 1 sweep 10000: ns/level: skip list 210.5, BTreeMap 181.9, sorted Vec 174.4
round 2 insert 200: ns/order: skip list 228.3, BTreeMap 160.4, sorted Vec 171.4
round 2 insert 2000: ns/order: skip list 317.1, BTreeMap 225.9, sorted Vec 520.4
round 2 cancel 200: ns/cancel: skip list 122.1, BTreeMap 96.1, sorted Vec 85.5
round 2 cancel 2000: ns/cancel: skip list 198.2, BTreeMap 129.4, sorted Vec 143.8
round 2 mixed 200: ns/op: skip list 141.5, BTreeMap 117.9, sorted Vec 97.9
round 2 mixed 2000: ns/op: skip list 286.8, BTreeMap 203.3, sorted Vec 169.7
round 2 mixed 20000: ns/op: skip list 635.6, BTreeMap 365.0, sorted Vec 308.3
round 2 sweep 1000: ns/level: skip list 227.6, BTreeMap 218.3, sorted Vec 153.2
round 2 sweep 10000: ns/level: skip list 283.7, BTreeMap 233.0, sorted Vec 169.2
round 3 insert 200: ns/order: skip list 241.0, BTreeMap 169.6, sorted Vec 181.2
round 3 insert 2000: ns/order: skip list 398.0, BTreeMap 289.1, sorted Vec 572.4
round 3 cancel 200: ns/cancel: skip list 188.8, BTreeMap 144.0, sorted Vec 127.8
round 3 cancel 2000: ns/cancel: skip list 352.0, BTreeMap 213.1, sorted Vec 236.0
round 3 mixed 200: ns/op: skip list 194.8, BTreeMap 161.8, sorted Vec 134.3
round 3 mixed 2000: ns/op: skip list 275.9, BTreeMap 198.8, sorted Vec 165.9
round 3 mixed 20000: ns/op: skip list 1519.6, BTreeMap 776.7, sorted Vec 677.3
round 3 sweep 1000: ns/level: skip list 342.8, BTreeMap 298.9, sorted Vec 186.7
round 3 sweep 10000: ns/level: skip list 498.1, BTreeMap 430.3, sorted Vec 280.6
round 4 insert 200: ns/order: skip list 265.6, BTreeMap 190.6, sorted Vec 196.8
round 4 insert 2000: ns/order: skip list 287.3, BTreeMap 197.3, sorted Vec 493.4
round 4 cancel 200: ns/cancel: skip list 118.8, BTreeMap 88.2, sorted Vec 80.8
round 4 cancel 2000: ns/cancel: skip list 211.4, BTreeMap 133.4, sorted Vec 154.4
round 4 mixed 200: ns/op: skip list 164.6, BTreeMap 136.3, sorted Vec 114.1
round 4 mixed 2000: ns/op: skip list 205.5, BTreeMap 149.0, sorted Vec 124.5
round 4 mixed 20000: ns/op: skip list 580.4, BTreeMap 406.0, sorted Vec 383.8
round 4 sweep 1000: ns/level: skip list 166.9, BTreeMap 130.9, sorted Vec 114.8
round 4 sweep 10000: ns/level: skip list 363.5, BTreeMap 365.2, sorted Vec 228.5
round 5 insert 200: ns/order: skip list 300.1, BTreeMap 194.9, sorted Vec 198.8
round 5 insert 2000: ns/order: skip list 548.7, BTreeMap 403.6, sorted Vec 746.8
round 5 cancel 200: ns/cancel: skip list 290.6, BTreeMap 212.3, sorted Vec 188.9
round 5 cancel 2000: ns/cancel: skip list 377.9, BTreeMap 217.8, sorted Vec 236.1
round 5 mixed 200: ns/op: skip list 171.9, BTreeMap 136.9, sorted Vec 115.5
round 5 mixed 2000: ns/op: skip list 246.3, BTreeMap 166.7, sorted Vec 131.5
round 5 mixed 20000: ns/op: skip list 607.0, BTreeMap 342.7, sorted Vec 369.5
round 5 sweep 1000: ns/level: skip list 127.7, BTreeMap 124.0, sorted Vec 71.0
round 5 sweep 10000: ns/level: skip list 289.9, BTreeMap 261.3, sorted Vec 184.1
```

</details>
