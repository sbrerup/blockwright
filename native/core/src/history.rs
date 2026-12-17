//! Edits and undo. A transaction applies changes to the world as they are made and remembers,
//! per position, the state before its first change and after its last.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::blocks::{StateId, AIR};
use crate::world::{in_range, pos_key, BlockBox, BlockEntity, World};

fn same_entity(a: Option<&BlockEntity>, b: Option<&BlockEntity>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

pub struct Transaction {
    pub label: String,
    slots: FxHashMap<u64, u32>,
    xs: Vec<i32>,
    ys: Vec<i32>,
    zs: Vec<i32>,
    before: Vec<StateId>,
    after: Vec<StateId>,
    be_before: FxHashMap<u32, BlockEntity>,
    be_after: FxHashMap<u32, BlockEntity>,
}

impl Transaction {
    pub fn new(label: impl Into<String>) -> Transaction {
        Transaction {
            label: label.into(),
            slots: FxHashMap::default(),
            xs: Vec::new(),
            ys: Vec::new(),
            zs: Vec::new(),
            before: Vec::new(),
            after: Vec::new(),
            be_before: FxHashMap::default(),
            be_after: FxHashMap::default(),
        }
    }

    /// Number of positions touched.
    pub fn size(&self) -> usize {
        self.xs.len()
    }

    /// Sets a block, optionally with block entity data. Returns false when nothing changed.
    pub fn set(&mut self, world: &mut World, x: i32, y: i32, z: i32, id: StateId, block_entity: Option<&BlockEntity>) -> bool {
        let old = world.get(x, y, z);
        let key = pos_key(x, y, z);
        let old_be = world.block_entities.get(&key).cloned();
        if old == id && same_entity(old_be.as_ref(), block_entity) {
            return false;
        }
        if old != id {
            world.set(x, y, z, id);
            if world.get(x, y, z) != id {
                // Outside the supported range: nothing was written.
                return false;
            }
        }
        let slot = match self.slots.get(&key) {
            Some(&slot) => slot,
            None => {
                let slot = self.xs.len() as u32;
                self.slots.insert(key, slot);
                self.xs.push(x);
                self.ys.push(y);
                self.zs.push(z);
                self.before.push(old);
                self.after.push(old);
                if let Some(be) = &old_be {
                    self.be_before.insert(slot, be.clone());
                }
                slot
            }
        };
        self.after[slot as usize] = id;
        match block_entity {
            Some(be) => {
                world.set_block_entity(x, y, z, Some(be.clone()));
                self.be_after.insert(slot, be.clone());
            }
            None => {
                if old_be.is_some() {
                    world.set_block_entity(x, y, z, None);
                }
                self.be_after.remove(&slot);
            }
        }
        true
    }

    /// Whether this transaction has changed the position.
    pub fn touched(&self, x: i32, y: i32, z: i32) -> bool {
        in_range(x, y, z) && self.slots.contains_key(&pos_key(x, y, z))
    }

    /// The state a position had before this transaction touched it.
    pub fn original(&self, world: &World, x: i32, y: i32, z: i32) -> StateId {
        self.original_if_touched(x, y, z).unwrap_or_else(|| world.get(x, y, z))
    }

    /// The state a position had before this transaction touched it, when it did.
    pub fn original_if_touched(&self, x: i32, y: i32, z: i32) -> Option<StateId> {
        if !in_range(x, y, z) {
            return None;
        }
        self.slots.get(&pos_key(x, y, z)).map(|&slot| self.before[slot as usize])
    }

    /// True when no position ended up different from how it started.
    pub fn is_noop(&self) -> bool {
        (0..self.size()).all(|i| {
            let slot = i as u32;
            self.before[i] == self.after[i] && same_entity(self.be_before.get(&slot), self.be_after.get(&slot))
        })
    }

    pub fn for_each(&self, mut cb: impl FnMut(i32, i32, i32, StateId, StateId)) {
        for i in 0..self.size() {
            cb(self.xs[i], self.ys[i], self.zs[i], self.before[i], self.after[i]);
        }
    }

    /// Every position touched.
    pub fn positions(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        (0..self.size()).map(|i| [self.xs[i], self.ys[i], self.zs[i]])
    }

    pub fn bounds(&self) -> Option<BlockBox> {
        let mut positions = self.positions();
        let first = positions.next()?;
        let mut b = BlockBox::cell(first);
        for p in positions {
            for a in 0..3 {
                b.min[a] = b.min[a].min(p[a]);
                b.max[a] = b.max[a].max(p[a]);
            }
        }
        Some(b)
    }

    pub fn undo(&self, world: &mut World) {
        for i in (0..self.size()).rev() {
            let slot = i as u32;
            world.set(self.xs[i], self.ys[i], self.zs[i], self.before[i]);
            if self.be_before.contains_key(&slot) || self.be_after.contains_key(&slot) {
                world.set_block_entity(self.xs[i], self.ys[i], self.zs[i], self.be_before.get(&slot).cloned());
            }
        }
    }

    pub fn redo(&self, world: &mut World) {
        for i in 0..self.size() {
            let slot = i as u32;
            world.set(self.xs[i], self.ys[i], self.zs[i], self.after[i]);
            if self.be_before.contains_key(&slot) || self.be_after.contains_key(&slot) {
                world.set_block_entity(self.xs[i], self.ys[i], self.zs[i], self.be_after.get(&slot).cloned());
            }
        }
    }

    /// Puts the world back and forgets every change (for cancelling a stroke).
    pub fn rollback(&mut self, world: &mut World) {
        self.undo(world);
        self.slots.clear();
        self.xs.clear();
        self.ys.clear();
        self.zs.clear();
        self.before.clear();
        self.after.clear();
        self.be_before.clear();
        self.be_after.clear();
    }

    /// Blocks added minus blocks removed.
    pub fn delta(&self) -> i64 {
        let mut d = 0;
        for i in 0..self.size() {
            if self.before[i] == AIR && self.after[i] != AIR {
                d += 1;
            } else if self.before[i] != AIR && self.after[i] == AIR {
                d -= 1;
            }
        }
        d
    }
}

pub struct History {
    undo_stack: Vec<Transaction>,
    redo_stack: Vec<Transaction>,
    stored: usize,
    max_entries: usize,
    max_positions: usize,
}

impl Default for History {
    fn default() -> History {
        History::new(200, 40_000_000)
    }
}

impl History {
    pub fn new(max_entries: usize, max_positions: usize) -> History {
        History { undo_stack: Vec::new(), redo_stack: Vec::new(), stored: 0, max_entries, max_positions }
    }

    pub fn push(&mut self, tx: Transaction) {
        if tx.size() == 0 || tx.is_noop() {
            return;
        }
        self.stored += tx.size();
        self.undo_stack.push(tx);
        self.redo_stack.clear();
        while self.undo_stack.len() > 1 && (self.undo_stack.len() > self.max_entries || self.stored > self.max_positions) {
            self.stored -= self.undo_stack.remove(0).size();
        }
    }

    /// Undoes the last edit. Returns whether there was one.
    pub fn undo(&mut self, world: &mut World) -> bool {
        let Some(tx) = self.undo_stack.pop() else { return false };
        tx.undo(world);
        self.stored -= tx.size();
        self.redo_stack.push(tx);
        true
    }

    pub fn redo(&mut self, world: &mut World) -> bool {
        let Some(tx) = self.redo_stack.pop() else { return false };
        tx.redo(world);
        self.stored += tx.size();
        self.undo_stack.push(tx);
        true
    }

    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.stored = 0;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|t| t.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|t| t.label.as_str())
    }

    /// Labels of the undo stack, oldest first.
    pub fn labels(&self) -> Vec<&str> {
        self.undo_stack.iter().map(|t| t.label.as_str()).collect()
    }
}
