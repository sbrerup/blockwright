//! The editable block grid: sparse 16³ chunks of state ids, plus block entity data by position.

use std::sync::Arc;

use indexmap::IndexSet;
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::blocks::{StateId, AIR};
use crate::nbt::Compound;

pub const CHUNK: i32 = 16;
pub const CHUNK_VOLUME: usize = 4096;

/// Coordinates are limited so that a position packs into one number.
pub const MAX_XZ: i32 = 1 << 20;
pub const MIN_Y: i32 = -1024;
pub const MAX_Y: i32 = 1023;

/// Block entity data. Shared, never changed in place.
pub type BlockEntity = Arc<Compound>;

/// A box of blocks; both corners are part of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockBox {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl BlockBox {
    pub fn new(min: [i32; 3], max: [i32; 3]) -> BlockBox {
        BlockBox { min, max }
    }

    pub fn cell(c: [i32; 3]) -> BlockBox {
        BlockBox { min: c, max: c }
    }

    pub fn from_corners(a: [i32; 3], b: [i32; 3]) -> BlockBox {
        BlockBox { min: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])], max: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])] }
    }

    pub fn size(&self) -> [i32; 3] {
        [self.max[0] - self.min[0] + 1, self.max[1] - self.min[1] + 1, self.max[2] - self.min[2] + 1]
    }

    pub fn volume(&self) -> i64 {
        let [x, y, z] = self.size();
        x as i64 * y as i64 * z as i64
    }

    pub fn contains(&self, x: i32, y: i32, z: i32) -> bool {
        x >= self.min[0] && x <= self.max[0] && y >= self.min[1] && y <= self.max[1] && z >= self.min[2] && z <= self.max[2]
    }

    /// "13 × 12 × 11".
    pub fn size_text(&self) -> String {
        let [x, y, z] = self.size();
        format!("{x} × {y} × {z}")
    }
}

pub fn in_range(x: i32, y: i32, z: i32) -> bool {
    (-MAX_XZ..MAX_XZ).contains(&x) && (-MAX_XZ..MAX_XZ).contains(&z) && (MIN_Y..=MAX_Y).contains(&y)
}

/// One number per block position. Only for positions in the supported range (`in_range`):
/// outside it, different positions get the same number.
pub fn pos_key(x: i32, y: i32, z: i32) -> u64 {
    let x = x.wrapping_add(MAX_XZ) as u32 as u64 & 0x1f_ffff;
    let z = z.wrapping_add(MAX_XZ) as u32 as u64 & 0x1f_ffff;
    let y = y.wrapping_add(1024) as u32 as u64 & 0x7ff;
    (x << 32) | (z << 11) | y
}

pub fn key_to_pos(key: u64) -> [i32; 3] {
    let y = (key & 0x7ff) as i32 - 1024;
    let z = ((key >> 11) & 0x1f_ffff) as i32 - MAX_XZ;
    let x = ((key >> 32) & 0x1f_ffff) as i32 - MAX_XZ;
    [x, y, z]
}

pub fn chunk_key(cx: i32, cy: i32, cz: i32) -> u64 {
    let x = cx.wrapping_add(65536) as u32 as u64 & 0x1_ffff;
    let z = cz.wrapping_add(65536) as u32 as u64 & 0x1_ffff;
    let y = cy.wrapping_add(128) as u32 as u64 & 0xff;
    (x << 32) | (z << 8) | y
}

pub fn chunk_key_to_pos(key: u64) -> [i32; 3] {
    let cy = (key & 0xff) as i32 - 128;
    let cz = ((key >> 8) & 0x1_ffff) as i32 - 65536;
    let cx = ((key >> 32) & 0x1_ffff) as i32 - 65536;
    [cx, cy, cz]
}

pub struct Chunk {
    pub data: Box<[StateId; CHUNK_VOLUME]>,
    /// Number of cells that are not air.
    pub count: u32,
    pub cx: i32,
    pub cy: i32,
    pub cz: i32,
}

pub fn cell_index(lx: i32, ly: i32, lz: i32) -> usize {
    ((ly * CHUNK + lz) * CHUNK + lx) as usize
}

#[derive(Default)]
pub struct World {
    pub chunks: FxHashMap<u64, Chunk>,
    pub block_entities: FxHashMap<u64, BlockEntity>,
    /// Chunks whose mesh is out of date. The renderer drains this.
    pub dirty: IndexSet<u64, FxBuildHasher>,
    /// Bumped on every change; lets observers notice edits cheaply.
    pub revision: u64,
    total: usize,
}

impl World {
    pub fn new() -> World {
        World::default()
    }

    pub fn get(&self, x: i32, y: i32, z: i32) -> StateId {
        if !in_range(x, y, z) {
            return AIR;
        }
        match self.chunks.get(&chunk_key(x >> 4, y >> 4, z >> 4)) {
            Some(chunk) => chunk.data[cell_index(x & 15, y & 15, z & 15)],
            None => AIR,
        }
    }

    pub fn chunk(&self, cx: i32, cy: i32, cz: i32) -> Option<&Chunk> {
        self.chunks.get(&chunk_key(cx, cy, cz))
    }

    /// Sets one block. Positions outside the supported range are ignored. Returns the old state.
    pub fn set(&mut self, x: i32, y: i32, z: i32, id: StateId) -> StateId {
        if !in_range(x, y, z) {
            return AIR;
        }
        let (cx, cy, cz) = (x >> 4, y >> 4, z >> 4);
        let key = chunk_key(cx, cy, cz);
        if id == AIR && !self.chunks.contains_key(&key) {
            return AIR;
        }
        let chunk = self.chunks.entry(key).or_insert_with(|| Chunk { data: Box::new([AIR; CHUNK_VOLUME]), count: 0, cx, cy, cz });
        let (lx, ly, lz) = (x & 15, y & 15, z & 15);
        let i = cell_index(lx, ly, lz);
        let old = chunk.data[i];
        if old == id {
            return old;
        }
        chunk.data[i] = id;
        if old == AIR {
            chunk.count += 1;
            self.total += 1;
        } else if id == AIR {
            chunk.count -= 1;
            self.total -= 1;
            if chunk.count == 0 {
                self.chunks.remove(&key);
            }
        }
        self.revision += 1;
        self.mark_dirty(cx, cy, cz, lx, ly, lz);
        old
    }

    /// Marks the chunk dirty, and its neighbours when the cell is on a chunk border.
    fn mark_dirty(&mut self, cx: i32, cy: i32, cz: i32, lx: i32, ly: i32, lz: i32) {
        let range = |l: i32| (if l == 0 { -1 } else { 0 }, if l == 15 { 1 } else { 0 });
        let (x0, x1) = range(lx);
        let (y0, y1) = range(ly);
        let (z0, z1) = range(lz);
        for dx in x0..=x1 {
            for dy in y0..=y1 {
                for dz in z0..=z1 {
                    self.dirty.insert(chunk_key(cx + dx, cy + dy, cz + dz));
                }
            }
        }
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty.extend(self.chunks.keys().copied());
    }

    pub fn block_entity(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntity> {
        if !in_range(x, y, z) {
            return None;
        }
        self.block_entities.get(&pos_key(x, y, z))
    }

    pub fn set_block_entity(&mut self, x: i32, y: i32, z: i32, data: Option<BlockEntity>) {
        if !in_range(x, y, z) {
            return;
        }
        let key = pos_key(x, y, z);
        match data {
            Some(data) => {
                self.block_entities.insert(key, data);
            }
            None => {
                self.block_entities.remove(&key);
            }
        }
        self.revision += 1;
    }

    /// Number of blocks that are not air.
    pub fn count(&self) -> usize {
        self.total
    }

    pub fn clear(&mut self) {
        self.dirty.extend(self.chunks.keys().copied());
        self.chunks.clear();
        self.block_entities.clear();
        self.total = 0;
        self.revision += 1;
    }

    /// The tight box around every block, or `None` for an empty world.
    pub fn bounds(&self) -> Option<BlockBox> {
        if self.total == 0 {
            return None;
        }
        let mut min = [i32::MAX; 3];
        let mut max = [i32::MIN; 3];
        for chunk in self.chunks.values() {
            let base = [chunk.cx * CHUNK, chunk.cy * CHUNK, chunk.cz * CHUNK];
            // A chunk fully inside the current bounds cannot extend them.
            if (0..3).all(|a| base[a] >= min[a] && base[a] + 15 <= max[a]) {
                continue;
            }
            for (i, &id) in chunk.data.iter().enumerate() {
                if id == AIR {
                    continue;
                }
                let p = [base[0] + (i & 15) as i32, base[1] + (i >> 8) as i32, base[2] + ((i >> 4) & 15) as i32];
                for a in 0..3 {
                    min[a] = min[a].min(p[a]);
                    max[a] = max[a].max(p[a]);
                }
            }
        }
        Some(BlockBox { min, max })
    }

    /// Calls back for every block that is not air.
    pub fn for_each(&self, mut cb: impl FnMut(i32, i32, i32, StateId)) {
        for chunk in self.chunks.values() {
            let (bx, by, bz) = (chunk.cx * CHUNK, chunk.cy * CHUNK, chunk.cz * CHUNK);
            for (i, &id) in chunk.data.iter().enumerate() {
                if id != AIR {
                    cb(bx + (i & 15) as i32, by + (i >> 8) as i32, bz + ((i >> 4) & 15) as i32, id);
                }
            }
        }
    }

    /// Number of blocks per state id, in the whole world or in a box.
    pub fn histogram(&self, region: Option<BlockBox>) -> FxHashMap<StateId, u64> {
        let mut counts: FxHashMap<StateId, u64> = FxHashMap::default();
        match region {
            Some(b) => {
                for y in b.min[1]..=b.max[1] {
                    for z in b.min[2]..=b.max[2] {
                        for x in b.min[0]..=b.max[0] {
                            let id = self.get(x, y, z);
                            if id != AIR {
                                *counts.entry(id).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
            None => {
                for chunk in self.chunks.values() {
                    for &id in chunk.data.iter() {
                        if id != AIR {
                            *counts.entry(id).or_insert(0) += 1;
                        }
                    }
                }
            }
        }
        counts
    }
}
