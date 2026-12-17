//! A dense box of blocks: what is copied, pasted, imported and exported.

use rustc_hash::FxHashMap;

use crate::blocks::{StateId, AIR};
use crate::transform::{mirror_state, rotate_state, Axis};
use crate::world::{BlockBox, BlockEntity, World};

#[derive(Clone, Debug, Default)]
pub struct Volume {
    pub sx: usize,
    pub sy: usize,
    pub sz: usize,
    /// State ids; the cell (x, y, z) is at index `(y * sz + z) * sx + x`.
    pub data: Vec<StateId>,
    /// Block entity data by cell index.
    pub block_entities: FxHashMap<usize, BlockEntity>,
}

impl Volume {
    pub fn new(sx: usize, sy: usize, sz: usize) -> Volume {
        Volume { sx, sy, sz, data: vec![AIR; sx * sy * sz], block_entities: FxHashMap::default() }
    }

    /// A volume of one block.
    pub fn single(id: StateId) -> Volume {
        let mut v = Volume::new(1, 1, 1);
        v.data[0] = id;
        v
    }

    pub fn size(&self) -> [usize; 3] {
        [self.sx, self.sy, self.sz]
    }

    pub fn cells(&self) -> usize {
        self.data.len()
    }

    pub fn index(&self, x: usize, y: usize, z: usize) -> usize {
        (y * self.sz + z) * self.sx + x
    }

    /// The state at a cell; air outside the volume.
    pub fn get(&self, x: i32, y: i32, z: i32) -> StateId {
        if x < 0 || y < 0 || z < 0 || x as usize >= self.sx || y as usize >= self.sy || z as usize >= self.sz {
            return AIR;
        }
        self.data[self.index(x as usize, y as usize, z as usize)]
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, id: StateId) {
        let i = self.index(x, y, z);
        self.data[i] = id;
    }

    /// Number of cells that are not air.
    pub fn count(&self) -> usize {
        self.data.iter().filter(|&&id| id != AIR).count()
    }

    pub fn from_world(world: &World, region: BlockBox) -> Volume {
        let [sx, sy, sz] = region.size().map(|n| n.max(0) as usize);
        let mut vol = Volume::new(sx, sy, sz);
        let mut i = 0;
        for y in 0..sy as i32 {
            for z in 0..sz as i32 {
                for x in 0..sx as i32 {
                    let (wx, wy, wz) = (region.min[0] + x, region.min[1] + y, region.min[2] + z);
                    let id = world.get(wx, wy, wz);
                    if id != AIR {
                        vol.data[i] = id;
                        if let Some(be) = world.block_entity(wx, wy, wz) {
                            vol.block_entities.insert(i, be.clone());
                        }
                    }
                    i += 1;
                }
            }
        }
        vol
    }

    /// The smallest box of this volume that still holds every block, and where it sat. `None` when empty.
    pub fn trimmed(&self) -> Option<(Volume, [usize; 3])> {
        let mut lo = [usize::MAX; 3];
        let mut hi = [0usize; 3];
        let mut any = false;
        let mut i = 0;
        for y in 0..self.sy {
            for z in 0..self.sz {
                for x in 0..self.sx {
                    if self.data[i] != AIR {
                        any = true;
                        for (a, v) in [x, y, z].into_iter().enumerate() {
                            lo[a] = lo[a].min(v);
                            hi[a] = hi[a].max(v);
                        }
                    }
                    i += 1;
                }
            }
        }
        if !any {
            return None;
        }
        if lo == [0, 0, 0] && hi == [self.sx - 1, self.sy - 1, self.sz - 1] {
            return Some((self.clone(), [0, 0, 0]));
        }
        let mut out = Volume::new(hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1);
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                for x in lo[0]..=hi[0] {
                    let src = self.index(x, y, z);
                    let id = self.data[src];
                    if id == AIR {
                        continue;
                    }
                    let dst = out.index(x - lo[0], y - lo[1], z - lo[2]);
                    out.data[dst] = id;
                    if let Some(be) = self.block_entities.get(&src) {
                        out.block_entities.insert(dst, be.clone());
                    }
                }
            }
        }
        Some((out, lo))
    }

    /// A copy turned by clockwise quarter turns around the vertical axis (seen from above).
    pub fn rotated(&self, turns: i32) -> Volume {
        let t = turns & 3;
        if t == 0 {
            return self.clone();
        }
        let (sx, sz) = if t == 2 { (self.sx, self.sz) } else { (self.sz, self.sx) };
        let mut out = Volume::new(sx, self.sy, sz);
        let mut i = 0;
        for y in 0..self.sy {
            for z in 0..self.sz {
                for x in 0..self.sx {
                    let id = self.data[i];
                    if id != AIR {
                        let (nx, nz) = match t {
                            1 => (self.sz - 1 - z, x),
                            2 => (self.sx - 1 - x, self.sz - 1 - z),
                            _ => (z, self.sx - 1 - x),
                        };
                        let dst = out.index(nx, y, nz);
                        out.data[dst] = rotate_state(id, t);
                        if let Some(be) = self.block_entities.get(&i) {
                            out.block_entities.insert(dst, be.clone());
                        }
                    }
                    i += 1;
                }
            }
        }
        out
    }

    /// A copy mirrored along an axis.
    pub fn flipped(&self, axis: Axis) -> Volume {
        let mut out = Volume::new(self.sx, self.sy, self.sz);
        let mut i = 0;
        for y in 0..self.sy {
            for z in 0..self.sz {
                for x in 0..self.sx {
                    let id = self.data[i];
                    if id != AIR {
                        let dst = out.index(
                            if axis == Axis::X { self.sx - 1 - x } else { x },
                            if axis == Axis::Y { self.sy - 1 - y } else { y },
                            if axis == Axis::Z { self.sz - 1 - z } else { z },
                        );
                        out.data[dst] = mirror_state(id, axis);
                        if let Some(be) = self.block_entities.get(&i) {
                            out.block_entities.insert(dst, be.clone());
                        }
                    }
                    i += 1;
                }
            }
        }
        out
    }

    /// Number of blocks per state id.
    pub fn histogram(&self) -> FxHashMap<StateId, u64> {
        let mut counts: FxHashMap<StateId, u64> = FxHashMap::default();
        for &id in &self.data {
            if id != AIR {
                *counts.entry(id).or_insert(0) += 1;
            }
        }
        counts
    }
}

/// A build as it is read from or written to a file, independent of the file format.
#[derive(Clone, Debug, Default)]
pub struct Schematic {
    pub name: String,
    pub author: String,
    pub description: String,
    pub volume: Volume,
    /// Data version of the game the file was saved with, when the file says.
    pub data_version: Option<i32>,
    /// Where the build's lowest corner was in the world it came from, when the file says.
    pub origin: Option<[i32; 3]>,
    /// PNG bytes of a preview picture, when the file has one.
    pub thumbnail: Option<Vec<u8>>,
    /// Milliseconds since 1970.
    pub created_at: Option<i64>,
    pub modified_at: Option<i64>,
    /// Things the reader could not carry over, for showing to the user.
    pub warnings: Vec<String>,
}
