//! Finding the block under the pointer: a walk through the grid cells along the view ray,
//! tested against each block's own bounding box so that slabs, carpets and the like pick precisely.

use super::models::{Bakery, DOWN, EAST, NORTH, SOUTH, UP, WEST};
use crate::blocks::{StateId, AIR};
use crate::world::World;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// The block that was hit. For a ground hit this is the imaginary block under (or over) the grid.
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// The side of the block the ray entered through.
    pub face: usize,
    /// Where the ray met the block.
    pub point: [f64; 3],
    /// State id of the block, 0 for a ground hit.
    pub id: StateId,
    /// True when no block was hit and the ray met the ground grid instead.
    pub ground: bool,
    pub distance: f64,
}

impl RayHit {
    pub fn pos(&self) -> [i32; 3] {
        [self.x, self.y, self.z]
    }
}

pub type CellTest<'a> = &'a dyn Fn(i32, i32, i32) -> bool;

#[derive(Clone, Copy)]
pub struct RayOptions<'a> {
    pub max_distance: f64,
    /// Cells outside this vertical range are skipped (the visible layers).
    pub y_min: i32,
    pub y_max: i32,
    /// The height of the ground grid, or `None` for no ground.
    pub ground_y: Option<i32>,
    /// Cells to treat as empty.
    pub ignore: Option<CellTest<'a>>,
    /// Cells to treat as solid although the world is empty there.
    pub extra: Option<CellTest<'a>>,
}

impl Default for RayOptions<'_> {
    fn default() -> Self {
        RayOptions { max_distance: 2048.0, y_min: i32::MIN, y_max: i32::MAX, ground_y: None, ignore: None, extra: None }
    }
}

const FULL: [f32; 6] = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

pub fn raycast(world: &World, bakery: &mut Bakery, origin: [f64; 3], dir: [f64; 3], options: &RayOptions) -> Option<RayHit> {
    let max_distance = options.max_distance;
    let [ox, oy, oz] = origin;
    let [dx, dy, dz] = dir;

    let mut x = ox.floor() as i32;
    let mut y = oy.floor() as i32;
    let mut z = oz.floor() as i32;
    let step_x = if dx > 0.0 { 1 } else { -1 };
    let step_y = if dy > 0.0 { 1 } else { -1 };
    let step_z = if dz > 0.0 { 1 } else { -1 };
    let t_delta_x = if dx != 0.0 { (1.0 / dx).abs() } else { f64::INFINITY };
    let t_delta_y = if dy != 0.0 { (1.0 / dy).abs() } else { f64::INFINITY };
    let t_delta_z = if dz != 0.0 { (1.0 / dz).abs() } else { f64::INFINITY };
    let first_edge = |d: f64, cell: i32, o: f64, delta: f64| {
        if d != 0.0 {
            (if d > 0.0 { cell as f64 + 1.0 - o } else { o - cell as f64 }) * delta
        } else {
            f64::INFINITY
        }
    };
    let mut t_max_x = first_edge(dx, x, ox, t_delta_x);
    let mut t_max_y = first_edge(dy, y, oy, t_delta_y);
    let mut t_max_z = first_edge(dz, z, oz, t_delta_z);

    // The ground grid, as a limit for the walk.
    let mut ground_t = f64::INFINITY;
    if let Some(ground_y) = options.ground_y {
        if dy != 0.0 {
            let t = (ground_y as f64 - oy) / dy;
            if t > 0.0 {
                ground_t = t;
            }
        }
    }
    let limit = max_distance.min(ground_t);

    let mut t = 0.0;
    let mut first = true;
    while t <= limit {
        if y >= options.y_min && y <= options.y_max && !options.ignore.is_some_and(|f| f(x, y, z)) {
            let mut id = world.get(x, y, z);
            let is_virtual = id == AIR && options.extra.is_some_and(|f| f(x, y, z));
            if id != AIR || is_virtual {
                let b = if is_virtual { FULL } else { bakery.model(id).bbox };
                let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                let hit =
                    intersect_box(origin, dir, [fx + b[0] as f64, fy + b[1] as f64, fz + b[2] as f64], [fx + b[3] as f64, fy + b[4] as f64, fz + b[5] as f64]);
                if let Some((hit_t, face)) = hit {
                    if !(first && hit_t <= 0.0) && hit_t <= limit {
                        if is_virtual {
                            id = AIR;
                        }
                        return Some(RayHit { x, y, z, face, point: [ox + dx * hit_t, oy + dy * hit_t, oz + dz * hit_t], id, ground: false, distance: hit_t });
                    }
                }
            }
        }
        first = false;
        if t_max_x < t_max_y && t_max_x < t_max_z {
            t = t_max_x;
            t_max_x += t_delta_x;
            x += step_x;
        } else if t_max_y < t_max_z {
            t = t_max_y;
            t_max_y += t_delta_y;
            y += step_y;
        } else {
            t = t_max_z;
            t_max_z += t_delta_z;
            z += step_z;
        }
    }

    if let Some(ground_y) = options.ground_y {
        if ground_t <= max_distance {
            let px = ox + dx * ground_t;
            let pz = oz + dz * ground_t;
            let from_above = dy < 0.0;
            return Some(RayHit {
                x: px.floor() as i32,
                y: if from_above { ground_y - 1 } else { ground_y },
                z: pz.floor() as i32,
                face: if from_above { UP } else { DOWN },
                point: [px, ground_y as f64, pz],
                id: AIR,
                ground: true,
                distance: ground_t,
            });
        }
    }
    None
}

/// Where a ray enters a box: the distance along the ray and the side it enters through.
fn intersect_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> Option<(f64, usize)> {
    let mut t_near = f64::NEG_INFINITY;
    let mut t_far = f64::INFINITY;
    let mut face = UP;
    // The side a ray moving in the positive / negative direction of each axis enters through.
    const ENTRY: [[usize; 2]; 3] = [[WEST, EAST], [DOWN, UP], [NORTH, SOUTH]];
    for axis in 0..3 {
        if d[axis] != 0.0 {
            let a = (lo[axis] - o[axis]) / d[axis];
            let b = (hi[axis] - o[axis]) / d[axis];
            let near = a.min(b);
            let far = a.max(b);
            if near > t_near {
                t_near = near;
                face = if d[axis] > 0.0 { ENTRY[axis][0] } else { ENTRY[axis][1] };
            }
            if far < t_far {
                t_far = far;
            }
        } else if o[axis] < lo[axis] || o[axis] > hi[axis] {
            return None;
        }
    }
    if t_near > t_far || t_far < 0.0 {
        return None;
    }
    Some((t_near, face))
}
