# Architecture

This page explains how the order book is built and why. Each section names
the files it describes.

## Modules

| File | What it holds |
| --- | --- |
| `src/lib.rs` | Crate docs, public re-exports, `#![forbid(unsafe_code)]` |
| `src/order_book.rs` | `OrderBook`: submit, match, cancel, reduce, read methods |
| `src/index.rs` | `Levels`: the price levels of one side, in a `BTreeMap` |
| `src/limit_level.rs` | `LimitLevel` and `Queues`: the queue of orders at each price |
| `src/order.rs` | `Order`, `MarketOrder`, `TimeInForce` |
| `src/self_trade.rs` | `SelfTradePrevention`: what the book cancels instead of a self-trade |
| `src/match_result.rs`, `src/trade.rs` | What a submit returns |
| `src/error.rs` | `SubmitError`, `ReduceError` |
| `src/price.rs`, `src/qty.rs`, `src/decimal.rs` | Fixed-point numbers and exact parsing |

Only the types are public. All modules are private (`src/lib.rs`).

## Data

An `OrderBook` (`src/order_book.rs`) has these parts:

- `bids` and `asks`: one `Levels` each (`src/index.rs`). `Levels` is a
  `BTreeMap` from a sort key to a `LimitLevel`. The key is the price for asks
  and the bitwise complement of the price for bids, so on both sides the first
  entry is the best price. One type serves both sides.
- `queues`: one slab of slots, one per resting order (`src/limit_level.rs`).
  The orders at one price form a doubly linked list through their slots,
  oldest first. The links are slot numbers, not pointers, so they need no
  `unsafe` code. A slot freed by a removed order holds the next order that
  rests, so the slab grows only to the most orders that rested at one time.
  Like the id map, it does not shrink.
- `orders`: a `HashMap` from order id to the slot of every resting order. It
  finds an order without a search, and it rejects duplicate ids.
- `bid_qty` and `ask_qty`: the open quantity of each side, kept up to date on
  every change, so `side_qty` does not walk the book. They are `u128`, so they
  cannot overflow.
- `next_trade_id`: trade ids count up from 1.
- `self_trade`: the `SelfTradePrevention` rule, chosen when the book is
  created (`src/self_trade.rs`).

A `LimitLevel` (`src/limit_level.rs`) holds the first and last slot of its
list, the number of orders, and their total open quantity as a `u128`.

Prices and quantities (`src/price.rs`, `src/qty.rs`) are `u64` counts of
`1 / 10^8`. Text parses exactly; floats convert only when the result is
exact (`src/decimal.rs`).

## Submitting an order

`submit`, `submit_with` and `submit_market` (`src/order_book.rs`) all run the
same steps:

1. **Check.** Zero quantity, zero limit price and an id that is already
   resting are errors. Nothing has changed yet, so an error leaves the book as
   it was (`check`).
2. **Rules that decide before trading.** A post-only order that would trade is
   cancelled whole (`marketable`). A fill-or-kill order first adds up the
   quantity it could take within its limit, walking levels from the best; if
   that is not enough, it is cancelled whole (`can_fill`). For an order with
   an owner the check walks the orders themselves, oldest first at each
   price: orders of the same owner do not count, and under `CancelTaker` or
   `CancelBoth` the walk fails at the first one, because matching would stop
   there.
3. **Match.** Take the best level on the other side while its price is within
   the limit (a market order has no limit). Fill its oldest order first
   (`LimitLevel::fill_front`). A partly filled maker stays at the front of its
   queue. A filled maker leaves the queue and the id map. An empty level is
   removed. Each fill becomes a `Trade` with the maker's remaining quantity
   (`take`). Before each fill, if the oldest order and the incoming order
   have the same owner, the self-trade rule acts instead: `CancelMaker` and
   `CancelBoth` remove the resting order and report it in `cancelled_makers`;
   `CancelTaker` and `CancelBoth` cancel what is left of the incoming order,
   report it in `cancelled` and `self_trade_cancelled`, and stop matching.
   Orders without an owner skip the comparison.
4. **Remainder.** Good-till-cancel and post-only orders rest at their limit
   price, at the back of that level's queue (`rest`). Immediate-or-cancel,
   fill-or-kill and market orders report it as `cancelled`.

The parts always add up: traded + resting + cancelled = submitted
(`src/match_result.rs`).

## Cancel, reduce, amend and lookup

`cancel`, `reduce` and `order` (`src/order_book.rs`) look the id up in
`orders` to get the order's slot, so none of them scans a queue. `order`
reads the slot. `cancel` links the order's neighbours to each other, updates
its level (found by price) and removes the level if it is now empty. `reduce`
only lowers the quantity, in place, so the order keeps its place in the queue;
raising it would be unfair to the orders behind it, so it is an error.

`amend` checks everything first (the id is resting, the new price and quantity
are not zero), so an error changes nothing. At the same price with the same or
a lower quantity it is a `reduce` (or nothing). Otherwise it is a `cancel`
followed by a good-till-cancel `submit` with the same id, side, timestamp and
owner. That submit cannot fail, because the cancel freed the id, so the two
steps act as one. The order matches like a new one, and its rest goes to the
back of its queue.

## Cost of each operation

L is the number of levels on a side, k the number of orders at one price.

| Operation | Cost |
| --- | --- |
| `submit` that rests without trading | O(log L) plus one hash insert |
| `submit` that trades | O(log L) per level it empties, O(1) per fill |
| fill-or-kill check | O(levels walked) before matching; O(orders walked) for an order with an owner |
| `cancel`, `reduce` | O(log L) |
| `amend` | O(log L) in place; otherwise a `cancel` plus a `submit` |
| `order` | O(1) |
| `best_bid`, `best_ask` | O(log L) |
| `depth(side, n)` | O(log L + n) |
| `level_count`, `side_qty`, `len` | O(1) |

## Why a BTreeMap

The crate started with a hand-written skip list that used raw pointers and
`unsafe` code. The first README said every `unsafe` block had a safety
comment (none had) and that the skip list gave the best price in O(log n) (it
read the first node, which any sorted list does). Before an
earlier fix (see `CHANGELOG.md`), a bug gave every node height 0, so the skip
list was a plain linked list.

To decide whether it earned its `unsafe` code, one benchmark ran the same book
code on the skip list (with its cheap fixes), a `BTreeMap` and a sorted
`Vec`. The rule was fixed in advance: keep the skip list only if it is clearly
faster on mixed flow with cancels. It was the slowest of the three on mixed
flow, and slower than the `BTreeMap` on every workload. The sorted `Vec` was faster than the `BTreeMap` on mixed flow, but not by the
margin the rule asked for, and it slows down when new levels appear deep in a
large book. So the `BTreeMap` replaced the skip list, and the crate now
forbids `unsafe` code. `BENCHMARKS.md` has the rule, the numbers, the commit
that holds the experiment, and the command to run it again.

A side effect: `OrderBook` is now `Send` and `Sync`, because it holds only
standard collections (`tests/integration_tests.rs` checks this).

## How it is tested

- `tests/model_tests.rs`: random flows of every order type, cancels, reduces,
  amends, duplicate ids, invalid orders and orders from a few owners go to the book
  and to a naive reference book that keeps all orders in one unsorted list,
  under each self-trade rule. The reference decides a fill-or-kill order by
  running it on a copy of itself. After every step the outcome, every level,
  the totals and the touched order must match.
- `tests/property_tests.rs`: the book never crosses, trades come best price
  first and within the limit, an error changes nothing, no owner trades with
  itself, and quantity is conserved across trades, cancels, reduces, amends
  and self-trade cancels.
- `tests/alloc_sweep.rs`: one order that sweeps 1,000 levels makes fewer than
  20 heap allocations.
- `tests/queue_depth.rs`: `cancel`, `reduce` and `order` take as long on the
  last order of a 20,000-order queue as on the last of 2.
- Unit tests next to the code, and runnable examples in the API docs and the
  README.

## Not included

There is no persistence, networking or risk checking. Matching is single-threaded: one book is changed by one
caller at a time.
