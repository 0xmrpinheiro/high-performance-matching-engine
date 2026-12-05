//! Price levels in a skip list: the crate's original index, with the cheap
//! fixes from the design review (no heap-allocated search path, one descent to
//! find or insert, levels moved out instead of cloned, and an O(height) removal
//! of the best level).

use std::ptr;

use super::LevelIndex;
use crate::limit_level::LimitLevel;
use crate::Price;

/// Most links a node can have. Enough for far more levels than a book holds.
const MAX_HEIGHT: usize = 16;

struct Node {
    key: u64,
    level: LimitLevel,
    /// `next[i]` is the next node on link level `i`, or null.
    next: Box<[*mut Node]>,
}

impl Node {
    fn alloc(key: u64, level: LimitLevel, height: usize) -> *mut Node {
        Box::into_raw(Box::new(Node {
            key,
            level,
            next: vec![ptr::null_mut(); height].into_boxed_slice(),
        }))
    }
}

/// Levels in a deterministic skip list sorted by key.
///
/// Invariants: `head` is a live sentinel node with `MAX_HEIGHT` links. Every
/// non-null link points to a live node created by `Node::alloc` and owned by
/// this list; a node is freed only after it is unlinked from every level.
/// Links above `height` in the sentinel are null.
pub struct SkipListIndex {
    head: *mut Node,
    height: usize,
    len: usize,
    rng: u64,
}

impl Default for SkipListIndex {
    fn default() -> Self {
        Self {
            head: Node::alloc(0, LimitLevel::new(Price::new(0)), MAX_HEIGHT),
            height: 1,
            len: 0,
            rng: 1,
        }
    }
}

impl SkipListIndex {
    /// Height of a new node: `h` with probability `2^-h`, capped.
    fn random_height(&mut self) -> usize {
        self.rng = self
            .rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.rng.leading_zeros() as usize + 1).min(MAX_HEIGHT)
    }

    /// Fills `update[i]` with the last node before `key` on each level in use and
    /// returns the first node whose key is `>= key`, or null.
    fn descend(&self, key: u64, update: &mut [*mut Node; MAX_HEIGHT]) -> *mut Node {
        let mut current = self.head;
        for i in (0..self.height).rev() {
            loop {
                // SAFETY: `current` is the sentinel or a node reached through
                // links, so it is live (type invariant). Every node on a level
                // below `height` has a link at that level, because a node at
                // level `i` was linked only if its height exceeds `i`.
                let next = unsafe { (&(*current).next)[i] };
                // SAFETY: a non-null link points to a live node (type invariant).
                if next.is_null() || unsafe { (*next).key } >= key {
                    break;
                }
                current = next;
            }
            update[i] = current;
        }
        // SAFETY: `current` is live and every node has at least one link.
        unsafe { (&(*current).next)[0] }
    }

    fn lower_height(&mut self) {
        // SAFETY: the sentinel is live and has `MAX_HEIGHT` links.
        while self.height > 1 && unsafe { (&(*self.head).next)[self.height - 1] }.is_null() {
            self.height -= 1;
        }
    }

    /// Frees an unlinked node and returns its level.
    ///
    /// # Safety
    /// `node` must come from `Node::alloc`, be unlinked from every level, and
    /// not be used again.
    unsafe fn free(node: *mut Node) -> LimitLevel {
        // SAFETY: guaranteed by the caller.
        let node = unsafe { Box::from_raw(node) };
        node.level
    }
}

impl LevelIndex for SkipListIndex {
    fn len(&self) -> usize {
        self.len
    }

    fn first(&self) -> Option<&LimitLevel> {
        // SAFETY: the sentinel is live; a non-null link points to a live node
        // that stays alive while `self` is borrowed.
        unsafe {
            let first = (&(*self.head).next)[0];
            (!first.is_null()).then(|| &(*first).level)
        }
    }

    fn first_mut(&mut self) -> Option<&mut LimitLevel> {
        // SAFETY: as in `first`; `&mut self` makes the returned borrow unique.
        unsafe {
            let first = (&(*self.head).next)[0];
            (!first.is_null()).then(|| &mut (*first).level)
        }
    }

    fn pop_first(&mut self) -> Option<LimitLevel> {
        // SAFETY: the sentinel is live (type invariant).
        let first = unsafe { (&(*self.head).next)[0] };
        if first.is_null() {
            return None;
        }
        // SAFETY: `first` is live. It is the first node on every level it is
        // linked on (a node before it on level `i` would also be before it on
        // level 0), so the sentinel's link at each of those levels points to it
        // and is replaced by the node's own link.
        unsafe {
            let links: &[*mut Node] = &(*first).next;
            for i in 0..links.len() {
                (&mut (*self.head).next)[i] = (&(*first).next)[i];
            }
        }
        self.lower_height();
        self.len -= 1;
        // SAFETY: `first` came from `Node::alloc` and is now unlinked.
        Some(unsafe { Self::free(first) })
    }

    fn get_mut(&mut self, key: u64) -> Option<&mut LimitLevel> {
        let mut update = [ptr::null_mut(); MAX_HEIGHT];
        let found = self.descend(key, &mut update);
        // SAFETY: a non-null result of `descend` is live; `&mut self` makes the
        // returned borrow unique.
        unsafe { (!found.is_null() && (*found).key == key).then(|| &mut (*found).level) }
    }

    fn get_or_insert(&mut self, key: u64, price: Price) -> &mut LimitLevel {
        let mut update = [ptr::null_mut(); MAX_HEIGHT];
        let found = self.descend(key, &mut update);
        // SAFETY: a non-null result of `descend` is live.
        if !found.is_null() && unsafe { (*found).key } == key {
            // SAFETY: live node; `&mut self` makes the returned borrow unique.
            return unsafe { &mut (*found).level };
        }
        let height = self.random_height();
        if height > self.height {
            for slot in &mut update[self.height..height] {
                *slot = self.head;
            }
            self.height = height;
        }
        let node = Node::alloc(key, LimitLevel::new(price), height);
        for (i, &before) in update.iter().enumerate().take(height) {
            // SAFETY: `before` is the sentinel or the last live node before
            // `key` on level `i`, and it has a link at level `i`. `node` is
            // fresh and has `height` links. Splicing keeps the list sorted.
            unsafe {
                (&mut (*node).next)[i] = (&(*before).next)[i];
                (&mut (*before).next)[i] = node;
            }
        }
        self.len += 1;
        // SAFETY: `node` is now owned by the list; `&mut self` makes the
        // returned borrow unique.
        unsafe { &mut (*node).level }
    }

    fn remove(&mut self, key: u64) -> Option<LimitLevel> {
        let mut update = [ptr::null_mut(); MAX_HEIGHT];
        let found = self.descend(key, &mut update);
        // SAFETY: a non-null result of `descend` is live.
        if found.is_null() || unsafe { (*found).key } != key {
            return None;
        }
        for (i, &before) in update.iter().enumerate().take(self.height) {
            // SAFETY: `before` is live with a link at level `i`, and `found`
            // is live. If `before` links to `found` on level `i`, `found` has a
            // link there too. Once a level does not link to it, no higher one does.
            unsafe {
                if (&(*before).next)[i] != found {
                    break;
                }
                (&mut (*before).next)[i] = (&(*found).next)[i];
            }
        }
        self.lower_height();
        self.len -= 1;
        // SAFETY: `found` came from `Node::alloc` and is now unlinked.
        Some(unsafe { Self::free(found) })
    }

    fn for_each_while(&self, mut f: impl FnMut(&LimitLevel) -> bool) {
        // SAFETY: the sentinel is live; level-0 links visit every live node.
        let mut current = unsafe { (&(*self.head).next)[0] };
        while !current.is_null() {
            // SAFETY: `current` is live while `self` is borrowed.
            unsafe {
                if !f(&(*current).level) {
                    break;
                }
                current = (&(*current).next)[0];
            }
        }
    }
}

impl Drop for SkipListIndex {
    fn drop(&mut self) {
        // SAFETY: level 0 links every node exactly once; each is read before
        // it is freed and never used again. The sentinel is freed last.
        unsafe {
            let mut current = (&(*self.head).next)[0];
            while !current.is_null() {
                let next = (&(*current).next)[0];
                drop(Box::from_raw(current));
                current = next;
            }
            drop(Box::from_raw(self.head));
        }
    }
}
