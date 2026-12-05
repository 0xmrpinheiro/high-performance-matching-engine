# Benchmarks

## Storage decision: skip list, BTreeMap or sorted Vec?

Each side of the book keeps its price levels in an ordered index. The crate
started with a hand-written skip list that uses `unsafe` code. This experiment
asks whether the skip list earns that `unsafe` code, or whether a standard
`BTreeMap` or a sorted `Vec` should replace it.

### Rule, fixed before any number was measured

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

Setup is not timed. Dropping the books is not timed. Dropping each
`MatchResult` is.
