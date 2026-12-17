//! Builds the triangles for a box of cells: hidden faces are dropped, and faces on the outside
//! of a block get the game's corner shading (ambient occlusion).

use std::rc::Rc;

use super::models::{tangent_axes, BakedModel, Bakery, Fluid, LAYER_TRANSLUCENT, OPPOSITE};
use crate::blocks::{StateId, AIR};
use crate::volume::Volume;
use crate::world::{World, CHUNK};

/// One corner of a triangle, laid out as the graphics card reads it (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub color: [u8; 4],
}

#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl MeshData {
    /// The vertices as raw bytes, for uploading.
    pub fn vertex_bytes(&self) -> &[u8] {
        // SAFETY: `Vertex` is `repr(C)`, made of plain numbers and has no padding (12 + 8 + 4 bytes, alignment 4).
        unsafe { std::slice::from_raw_parts(self.vertices.as_ptr().cast::<u8>(), std::mem::size_of_val(self.vertices.as_slice())) }
    }

    /// The indices as raw bytes, for uploading.
    pub fn index_bytes(&self) -> &[u8] {
        // SAFETY: `u32` is plain data.
        unsafe { std::slice::from_raw_parts(self.indices.as_ptr().cast::<u8>(), std::mem::size_of_val(self.indices.as_slice())) }
    }

    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

#[derive(Clone, Debug, Default)]
pub struct CellMesh {
    pub opaque: Option<MeshData>,
    pub translucent: Option<MeshData>,
}

const AO_BRIGHTNESS: [f64; 4] = [0.48, 0.66, 0.83, 1.0];
const WATER_TINT: [f64; 3] = [0x3f as f64 / 255.0, 0x76 as f64 / 255.0, 0xe4 as f64 / 255.0];
const SIDE_SHADE: [f64; 6] = [0.5, 1.0, 0.8, 0.8, 0.6, 0.6];

#[derive(Default)]
struct Builder {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
}

impl Builder {
    fn reset(&mut self) {
        self.vertices.clear();
        self.indices.clear();
    }

    /// Adds a quad's two triangles; the four vertices follow. `flip` chooses the other diagonal.
    fn quad(&mut self, flip: bool) {
        let v = self.vertices.len() as u32;
        if flip {
            self.indices.extend_from_slice(&[v + 1, v + 2, v + 3, v + 1, v + 3, v]);
        } else {
            self.indices.extend_from_slice(&[v, v + 1, v + 2, v, v + 2, v + 3]);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn vertex(&mut self, x: f64, y: f64, z: f64, u: f64, v: f64, r: f64, g: f64, b: f64) {
        self.vertices.push(Vertex {
            pos: [x as f32, y as f32, z as f32],
            uv: [u as f32, v as f32],
            color: [(r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, 255],
        });
    }

    fn finish(&mut self) -> Option<MeshData> {
        if self.indices.is_empty() {
            return None;
        }
        Some(MeshData { vertices: self.vertices.clone(), indices: self.indices.clone() })
    }
}

/// Reusable working memory for meshing.
#[derive(Default)]
pub struct Mesher {
    opaque: Builder,
    translucent: Builder,
    chunk_pad: Vec<StateId>,
    volume_pad: Vec<StateId>,
    /// Per state: 0 not looked up yet, 1 does not hide its neighbours, 2 is a solid cube.
    solid: Vec<u8>,
    models: Vec<Option<Rc<BakedModel>>>,
}

impl Mesher {
    pub fn new() -> Mesher {
        Mesher::default()
    }

    /// The mesh of one world chunk. Cells outside [y_min, y_max] are treated as empty.
    #[allow(clippy::too_many_arguments)]
    pub fn mesh_chunk(&mut self, world: &World, bakery: &mut Bakery, cx: i32, cy: i32, cz: i32, y_min: i32, y_max: i32) -> CellMesh {
        let n = (CHUNK + 2) as usize;
        let chunk = CHUNK as usize;
        let mut pad = std::mem::take(&mut self.chunk_pad);
        pad.clear();
        pad.resize(n * n * n, AIR);
        let bx = cx * CHUNK;
        let by = cy * CHUNK;
        let bz = cz * CHUNK;
        let center = world.chunk(cx, cy, cz);
        for y in 0..n {
            let wy = by + y as i32 - 1;
            if wy < y_min || wy > y_max {
                continue;
            }
            for z in 0..n {
                let row = (y * n + z) * n;
                let wz = bz + z as i32 - 1;
                let inside = (1..=chunk).contains(&y) && (1..=chunk).contains(&z);
                if inside {
                    pad[row] = world.get(bx - 1, wy, wz);
                    if let Some(center) = center {
                        let src = ((y - 1) * chunk + (z - 1)) * chunk;
                        pad[row + 1..row + 1 + chunk].copy_from_slice(&center.data[src..src + chunk]);
                    }
                    pad[row + n - 1] = world.get(bx + CHUNK, wy, wz);
                } else {
                    for x in 0..n {
                        pad[row + x] = world.get(bx + x as i32 - 1, wy, wz);
                    }
                }
            }
        }
        let mesh = self.mesh_padded(&pad, chunk, chunk, chunk, bakery);
        self.chunk_pad = pad;
        mesh
    }

    /// The mesh of a whole volume, in the volume's own coordinates.
    pub fn mesh_volume(&mut self, volume: &Volume, bakery: &mut Bakery) -> CellMesh {
        let (sx, sy, sz) = (volume.sx, volume.sy, volume.sz);
        let px = sx + 2;
        let pz = sz + 2;
        let mut pad = std::mem::take(&mut self.volume_pad);
        pad.clear();
        pad.resize(px * (sy + 2) * pz, AIR);
        for y in 0..sy {
            for z in 0..sz {
                let src = (y * sz + z) * sx;
                let dst = ((y + 1) * pz + z + 1) * px + 1;
                pad[dst..dst + sx].copy_from_slice(&volume.data[src..src + sx]);
            }
        }
        let mesh = self.mesh_padded(&pad, sx, sy, sz, bakery);
        // Keep the memory of small volumes around; let go of the big ones.
        if pad.len() <= 1 << 16 {
            self.volume_pad = pad;
        }
        mesh
    }

    fn model_of(&mut self, bakery: &mut Bakery, id: StateId) -> Rc<BakedModel> {
        let at = id as usize;
        if at >= self.models.len() {
            self.models.resize(at + 1, None);
        }
        if let Some(m) = &self.models[at] {
            return m.clone();
        }
        let m = bakery.model(id);
        self.models[at] = Some(m.clone());
        m
    }

    fn is_solid(&mut self, bakery: &mut Bakery, id: StateId) -> usize {
        if id == AIR {
            return 0;
        }
        let at = id as usize;
        if at >= self.solid.len() {
            self.solid.resize(at + 1, 0);
        }
        if self.solid[at] == 0 {
            self.solid[at] = if self.model_of(bakery, id).occludes == 63 { 2 } else { 1 };
        }
        (self.solid[at] == 2) as usize
    }

    /// Meshes sx × sy × sz cells stored with a one-cell border on every side
    /// (index = (y * (sz + 2) + z) * (sx + 2) + x, all shifted by one).
    fn mesh_padded(&mut self, pad: &[StateId], sx: usize, sy: usize, sz: usize, bakery: &mut Bakery) -> CellMesh {
        self.opaque.reset();
        self.translucent.reset();
        // The models may belong to another set of assets than last time.
        self.models.clear();
        self.solid.clear();
        let px = sx + 2;
        let pz = sz + 2;
        let stride_y = (px * pz) as isize;
        let stride_z = px as isize;
        // Index offset of the neighbour in each direction, and per axis.
        let dir_offset: [isize; 6] = [-stride_y, stride_y, -stride_z, stride_z, -1, 1];
        let axis_offset: [isize; 3] = [1, stride_y, stride_z];
        let at = |i: usize, offset: isize| pad[(i as isize + offset) as usize];

        for y in 0..sy {
            for z in 0..sz {
                for x in 0..sx {
                    let here = ((y + 1) * pz + z + 1) * px + x + 1;
                    let id = pad[here];
                    if id == AIR {
                        continue;
                    }
                    let model = self.model_of(bakery, id);
                    for q in &model.quads {
                        if q.cull >= 0 {
                            let nid = at(here, dir_offset[q.cull as usize]);
                            if nid != AIR {
                                if self.model_of(bakery, nid).occludes & (1 << OPPOSITE[q.cull as usize]) != 0 {
                                    continue;
                                }
                                // Glass against the same glass.
                                if nid == id && q.layer == LAYER_TRANSLUCENT {
                                    continue;
                                }
                            }
                        }
                        let (mut tr, mut tg, mut tb) = (1.0, 1.0, 1.0);
                        if q.tint >= 0 {
                            tr = ((q.tint >> 16) & 255) as f64 / 255.0;
                            tg = ((q.tint >> 8) & 255) as f64 / 255.0;
                            tb = (q.tint & 255) as f64 / 255.0;
                        }
                        let mut a = [1.0f64; 4];
                        if q.boundary && model.ao {
                            let nb = (here as isize + dir_offset[q.dir as usize]) as usize;
                            let (t1, t2) = tangent_axes(q.dir as usize);
                            let o1 = axis_offset[t1];
                            let o2 = axis_offset[t2];
                            for k in 0..4 {
                                let d1 = if q.corners[k] & 1 != 0 { o1 } else { -o1 };
                                let d2 = if q.corners[k] & 2 != 0 { o2 } else { -o2 };
                                let s1 = self.is_solid(bakery, at(nb, d1));
                                let s2 = self.is_solid(bakery, at(nb, d2));
                                let level = if s1 == 1 && s2 == 1 { 0 } else { 3 - s1 - s2 - self.is_solid(bakery, at(nb, d1 + d2)) };
                                a[k] = AO_BRIGHTNESS[level];
                            }
                        }
                        let out = if q.layer == LAYER_TRANSLUCENT { &mut self.translucent } else { &mut self.opaque };
                        out.quad(a[0] + a[2] < a[1] + a[3]);
                        let s = q.shade;
                        let (fx, fy, fz) = (x as f64, y as f64, z as f64);
                        for k in 0..4 {
                            out.vertex(
                                fx + q.p[k * 3] as f64,
                                fy + q.p[k * 3 + 1] as f64,
                                fz + q.p[k * 3 + 2] as f64,
                                q.uv[k * 2] as f64,
                                q.uv[k * 2 + 1] as f64,
                                tr * s * a[k],
                                tg * s * a[k],
                                tb * s * a[k],
                            );
                        }
                    }

                    if let Some(fluid) = model.fluid {
                        self.emit_fluid(&model, fluid, pad, here, [x as f64, y as f64, z as f64], &dir_offset, bakery);
                    }
                }
            }
        }
        CellMesh { opaque: self.opaque.finish(), translucent: self.translucent.finish() }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_fluid(&mut self, model: &BakedModel, fluid: Fluid, pad: &[StateId], i: usize, pos: [f64; 3], dir_offset: &[isize; 6], bakery: &mut Bakery) {
        let water = fluid == Fluid::Water;
        let sprite = match bakery.assets.sprite(if water { "block/water_still" } else { "block/lava_still" }) {
            Some(sprite) => sprite,
            None => bakery.assets.color_tile(if water { "water" } else { "lava" }),
        };
        let tint = if water { WATER_TINT } else { [1.0, 1.0, 1.0] };
        let at = |offset: isize| pad[(i as isize + offset) as usize];
        let above = at(dir_offset[1]);
        let same_above = above != AIR && self.model_of(bakery, above).fluid == Some(fluid);
        let h = if same_above { 1.0 } else { model.fluid_height as f64 };
        let du = sprite.u1 - sprite.u0;
        let dv = sprite.v1 - sprite.v0;
        let e = 0.001;
        let [x, y, z] = pos;

        for dir in 0..6 {
            let nid = at(dir_offset[dir]);
            if nid != AIR {
                let nm = self.model_of(bakery, nid);
                if nm.fluid == Some(fluid) && (dir != 1 || same_above) {
                    continue;
                }
                if dir != 1 && nm.occludes & (1 << OPPOSITE[dir]) != 0 {
                    continue;
                }
                if dir == 1 && h >= 1.0 && nm.occludes & 1 != 0 {
                    continue;
                }
            }
            let shade = if water { SIDE_SHADE[dir] } else { 1.0 };
            let r = tint[0] * shade;
            let g = tint[1] * shade;
            let b = tint[2] * shade;
            let out = if water { &mut self.translucent } else { &mut self.opaque };
            out.quad(false);
            let u0 = sprite.u0 + du * e;
            let u1 = sprite.u1 - du * e;
            let v0 = sprite.v0 + dv * e;
            let v1 = sprite.v1 - dv * e;
            // Top of a side face.
            let vt = sprite.v0 + dv * (1.0 - h) + dv * e;
            match dir {
                0 => {
                    out.vertex(x, y, z + 1.0, u0, v0, r, g, b);
                    out.vertex(x, y, z, u0, v1, r, g, b);
                    out.vertex(x + 1.0, y, z, u1, v1, r, g, b);
                    out.vertex(x + 1.0, y, z + 1.0, u1, v0, r, g, b);
                }
                1 => {
                    out.vertex(x, y + h, z, u0, v0, r, g, b);
                    out.vertex(x, y + h, z + 1.0, u0, v1, r, g, b);
                    out.vertex(x + 1.0, y + h, z + 1.0, u1, v1, r, g, b);
                    out.vertex(x + 1.0, y + h, z, u1, v0, r, g, b);
                }
                2 => {
                    out.vertex(x + 1.0, y + h, z, u0, vt, r, g, b);
                    out.vertex(x + 1.0, y, z, u0, v1, r, g, b);
                    out.vertex(x, y, z, u1, v1, r, g, b);
                    out.vertex(x, y + h, z, u1, vt, r, g, b);
                }
                3 => {
                    out.vertex(x, y + h, z + 1.0, u0, vt, r, g, b);
                    out.vertex(x, y, z + 1.0, u0, v1, r, g, b);
                    out.vertex(x + 1.0, y, z + 1.0, u1, v1, r, g, b);
                    out.vertex(x + 1.0, y + h, z + 1.0, u1, vt, r, g, b);
                }
                4 => {
                    out.vertex(x, y + h, z, u0, vt, r, g, b);
                    out.vertex(x, y, z, u0, v1, r, g, b);
                    out.vertex(x, y, z + 1.0, u1, v1, r, g, b);
                    out.vertex(x, y + h, z + 1.0, u1, vt, r, g, b);
                }
                _ => {
                    out.vertex(x + 1.0, y + h, z + 1.0, u0, vt, r, g, b);
                    out.vertex(x + 1.0, y, z + 1.0, u0, v1, r, g, b);
                    out.vertex(x + 1.0, y, z, u1, v1, r, g, b);
                    out.vertex(x + 1.0, y + h, z, u1, vt, r, g, b);
                }
            }
        }
    }
}
