//! A small software rasteriser, used for pictures that do not go to the screen: the palette's
//! block pictures and the preview picture stored in Axiom blueprints. It draws the same meshes
//! as the 3D view, with the same rules (nearest texel, alpha test, shading in the vertex colours).

use super::assets::Assets;
use super::camera::{icon_camera, transform, Mat4};
use super::mesher::{MeshData, Mesher};
use super::models::Bakery;
use crate::blocks::StateId;
use crate::volume::Volume;

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// Premultiplied colour and coverage per pixel.
    color: Vec<[f32; 4]>,
    depth: Vec<f32>,
}

impl Canvas {
    /// An empty, fully transparent picture.
    pub fn new(width: usize, height: usize) -> Canvas {
        Canvas { width, height, color: vec![[0.0; 4]; width * height], depth: vec![f32::INFINITY; width * height] }
    }

    /// Draws a mesh moved by `offset`. Opaque meshes drop texels below half coverage and write depth;
    /// translucent ones are blended over what is there.
    pub fn draw(&mut self, mesh: &MeshData, view_projection: &Mat4, offset: [f64; 3], assets: &Assets, translucent: bool) {
        let (w, h) = (self.width as f64, self.height as f64);
        let atlas = assets.pixels();
        let (aw, ah) = (assets.width() as usize, assets.height() as usize);
        if aw == 0 || ah == 0 {
            return;
        }
        let alpha_test = if translucent { 0.02 } else { 0.5 };

        struct Corner {
            x: f64,
            y: f64,
            z: f64,
            inv_w: f64,
            u: f64,
            v: f64,
            rgb: [f64; 3],
        }

        for tri in mesh.indices.as_chunks::<3>().0 {
            let mut corners: Vec<Corner> = Vec::with_capacity(3);
            for &index in tri {
                let vert = &mesh.vertices[index as usize];
                let p = [vert.pos[0] as f64 + offset[0], vert.pos[1] as f64 + offset[1], vert.pos[2] as f64 + offset[2]];
                let clip = transform(view_projection, p);
                if clip[3] <= 1e-6 {
                    break;
                }
                let inv_w = 1.0 / clip[3];
                corners.push(Corner {
                    x: (clip[0] * inv_w * 0.5 + 0.5) * w,
                    y: (1.0 - (clip[1] * inv_w * 0.5 + 0.5)) * h,
                    z: clip[2] * inv_w,
                    inv_w,
                    u: vert.uv[0] as f64,
                    v: vert.uv[1] as f64,
                    rgb: [vert.color[0] as f64 / 255.0, vert.color[1] as f64 / 255.0, vert.color[2] as f64 / 255.0],
                });
            }
            if corners.len() < 3 {
                continue;
            }
            // Twice the signed area on screen (y runs down): negative for faces seen from the front.
            let area = (corners[1].x - corners[0].x) * (corners[2].y - corners[0].y) - (corners[1].y - corners[0].y) * (corners[2].x - corners[0].x);
            if area >= 0.0 {
                continue;
            }
            // Wind the other way round so that the edge functions are positive inside.
            corners.swap(1, 2);
            let area = -area;
            let [a, b, c] = [&corners[0], &corners[1], &corners[2]];

            let min_x = a.x.min(b.x).min(c.x).floor().max(0.0) as usize;
            let max_x = (a.x.max(b.x).max(c.x).ceil().min(w) as usize).min(self.width);
            let min_y = a.y.min(b.y).min(c.y).floor().max(0.0) as usize;
            let max_y = (a.y.max(b.y).max(c.y).ceil().min(h) as usize).min(self.height);
            if min_x >= max_x || min_y >= max_y {
                continue;
            }
            // A pixel exactly on an edge belongs to the triangle only on its top and left edges,
            // so that two triangles sharing an edge never both draw it.
            let owns = |p: &Corner, q: &Corner| {
                let (dx, dy) = (q.x - p.x, q.y - p.y);
                dy < 0.0 || (dy == 0.0 && dx > 0.0)
            };
            let edge = |p: &Corner, q: &Corner, x: f64, y: f64| (q.x - p.x) * (y - p.y) - (q.y - p.y) * (x - p.x);
            let (own_ab, own_bc, own_ca) = (owns(a, b), owns(b, c), owns(c, a));

            for py in min_y..max_y {
                let y = py as f64 + 0.5;
                for px in min_x..max_x {
                    let x = px as f64 + 0.5;
                    let e_ab = edge(a, b, x, y);
                    let e_bc = edge(b, c, x, y);
                    let e_ca = edge(c, a, x, y);
                    let inside = |e: f64, own: bool| e > 0.0 || (e == 0.0 && own);
                    if !(inside(e_ab, own_ab) && inside(e_bc, own_bc) && inside(e_ca, own_ca)) {
                        continue;
                    }
                    let (wa, wb, wc) = (e_bc / area, e_ca / area, e_ab / area);
                    let z = (wa * a.z + wb * b.z + wc * c.z) as f32;
                    let at = py * self.width + px;
                    if z < -1.0 || z > 1.0 || z >= self.depth[at] {
                        continue;
                    }
                    // Perspective-correct weights.
                    let (pa, pb, pc) = (wa * a.inv_w, wb * b.inv_w, wc * c.inv_w);
                    let sum = pa + pb + pc;
                    let u = (pa * a.u + pb * b.u + pc * c.u) / sum;
                    let v = (pa * a.v + pb * b.v + pc * c.v) / sum;
                    let tx = ((u * aw as f64).floor().max(0.0) as usize).min(aw - 1);
                    let ty = ((v * ah as f64).floor().max(0.0) as usize).min(ah - 1);
                    let texel = &atlas[(ty * aw + tx) * 4..(ty * aw + tx) * 4 + 4];
                    let alpha = texel[3] as f64 / 255.0;
                    if alpha < alpha_test {
                        continue;
                    }
                    let mut rgb = [0.0f32; 3];
                    for k in 0..3 {
                        let shade = (pa * a.rgb[k] + pb * b.rgb[k] + pc * c.rgb[k]) / sum;
                        rgb[k] = (texel[k] as f64 / 255.0 * shade) as f32;
                    }
                    let dst = &mut self.color[at];
                    if translucent {
                        let alpha = alpha as f32;
                        for k in 0..3 {
                            dst[k] = rgb[k] * alpha + dst[k] * (1.0 - alpha);
                        }
                        dst[3] = alpha + dst[3] * (1.0 - alpha);
                    } else {
                        *dst = [rgb[0], rgb[1], rgb[2], 1.0];
                        self.depth[at] = z;
                    }
                }
            }
        }
    }

    /// The picture scaled down by a whole factor, as RGBA bytes with plain (not premultiplied) alpha, top row first.
    pub fn resolve(&self, factor: usize) -> Vec<u8> {
        let factor = factor.max(1);
        let (ow, oh) = (self.width / factor, self.height / factor);
        let mut out = vec![0u8; ow * oh * 4];
        let samples = (factor * factor) as f32;
        for oy in 0..oh {
            for ox in 0..ow {
                let mut sum = [0.0f32; 4];
                for sy in 0..factor {
                    for sx in 0..factor {
                        let c = &self.color[(oy * factor + sy) * self.width + ox * factor + sx];
                        for k in 0..4 {
                            sum[k] += c[k];
                        }
                    }
                }
                let alpha = sum[3] / samples;
                let o = &mut out[(oy * ow + ox) * 4..(oy * ow + ox) * 4 + 4];
                if alpha > 0.0 {
                    for k in 0..3 {
                        o[k] = ((sum[k] / samples / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                    o[3] = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                }
            }
        }
        out
    }
}

/// The palette picture of a block state: `size` × `size` RGBA bytes with plain alpha, or `None` when there is nothing to draw.
pub fn render_icon(bakery: &mut Bakery, mesher: &mut Mesher, id: StateId, size: usize) -> Option<Vec<u8>> {
    const SUPERSAMPLING: usize = 4;
    let volume = Volume::single(id);
    let mesh = mesher.mesh_volume(&volume, bakery);
    if mesh.opaque.is_none() && mesh.translucent.is_none() {
        return None;
    }
    let camera = icon_camera();
    let mut canvas = Canvas::new(size * SUPERSAMPLING, size * SUPERSAMPLING);
    if let Some(m) = &mesh.opaque {
        canvas.draw(m, &camera, [0.0; 3], &bakery.assets, false);
    }
    if let Some(m) = &mesh.translucent {
        canvas.draw(m, &camera, [0.0; 3], &bakery.assets, true);
    }
    Some(canvas.resolve(SUPERSAMPLING))
}

/// RGBA bytes (plain alpha, top row first) as a PNG file.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("writing to memory cannot fail");
        writer.write_image_data(rgba).expect("writing to memory cannot fail");
    }
    out
}
