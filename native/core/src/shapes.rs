//! Rasterising lines and solids into block positions.

use crate::world::BlockBox;

/// A connected line of blocks between two positions (every step moves along one axis or a diagonal).
pub fn line(a: [i32; 3], b: [i32; 3], mut emit: impl FnMut(i32, i32, i32)) {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let steps = d[0].abs().max(d[1].abs()).max(d[2].abs());
    if steps == 0 {
        emit(a[0], a[1], a[2]);
        return;
    }
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let at = |axis: usize| js_round(a[axis] as f64 + d[axis] as f64 * t);
        emit(at(0), at(1), at(2));
    }
}

/// Rounds halves upwards, as the web client's lines do, so both draw the same blocks.
pub fn js_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeKind {
    Box,
    Ellipsoid,
    Cylinder,
    Pyramid,
    Cone,
}

impl ShapeKind {
    pub const ALL: [ShapeKind; 5] = [ShapeKind::Box, ShapeKind::Ellipsoid, ShapeKind::Cylinder, ShapeKind::Pyramid, ShapeKind::Cone];

    pub fn id(self) -> &'static str {
        match self {
            ShapeKind::Box => "box",
            ShapeKind::Ellipsoid => "ellipsoid",
            ShapeKind::Cylinder => "cylinder",
            ShapeKind::Pyramid => "pyramid",
            ShapeKind::Cone => "cone",
        }
    }

    /// What the shape is called in the interface.
    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Box => "Box",
            ShapeKind::Ellipsoid => "Sphere",
            ShapeKind::Cylinder => "Cylinder",
            ShapeKind::Pyramid => "Pyramid",
            ShapeKind::Cone => "Cone",
        }
    }

    pub fn from_id(id: &str) -> Option<ShapeKind> {
        ShapeKind::ALL.into_iter().find(|k| k.id() == id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeFill {
    Solid,
    Hollow,
    Frame,
}

impl ShapeFill {
    pub const ALL: [ShapeFill; 3] = [ShapeFill::Solid, ShapeFill::Hollow, ShapeFill::Frame];

    pub fn id(self) -> &'static str {
        match self {
            ShapeFill::Solid => "solid",
            ShapeFill::Hollow => "hollow",
            ShapeFill::Frame => "frame",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ShapeFill::Solid => "Solid",
            ShapeFill::Hollow => "Hollow",
            ShapeFill::Frame => "Frame",
        }
    }

    pub fn from_id(id: &str) -> Option<ShapeFill> {
        ShapeFill::ALL.into_iter().find(|k| k.id() == id)
    }
}

fn in_ellipse(u: f64, v: f64, ru: f64, rv: f64) -> bool {
    (u * u) / (ru * ru) + (v * v) / (rv * rv) <= 1.0
}

/// Whether a cell belongs to the solid shape that fills the box. Coordinates are cell indices
/// inside the box; the shape is measured at cell centres.
fn inside(kind: ShapeKind, x: i32, y: i32, z: i32, sx: i32, sy: i32, sz: i32) -> bool {
    if x < 0 || y < 0 || z < 0 || x >= sx || y >= sy || z >= sz {
        return false;
    }
    let (fx, fy, fz) = (sx as f64, sy as f64, sz as f64);
    let cx = x as f64 + 0.5 - fx / 2.0;
    let cy = y as f64 + 0.5 - fy / 2.0;
    let cz = z as f64 + 0.5 - fz / 2.0;
    match kind {
        ShapeKind::Box => true,
        ShapeKind::Ellipsoid => (cx * cx) / ((fx * fx) / 4.0) + (cy * cy) / ((fy * fy) / 4.0) + (cz * cz) / ((fz * fz) / 4.0) <= 1.0,
        ShapeKind::Cylinder => in_ellipse(cx, cz, fx / 2.0, fz / 2.0),
        ShapeKind::Pyramid => {
            // Each layer shrinks towards the top; the top layer keeps at least one block (two for even sizes).
            let t = if sy <= 1 { 0.0 } else { y as f64 / fy };
            cx.abs() <= (fx / 2.0) * (1.0 - t) && cz.abs() <= (fz / 2.0) * (1.0 - t)
        }
        ShapeKind::Cone => {
            let t = if sy <= 1 { 0.0 } else { y as f64 / fy };
            let ru = (fx / 2.0) * (1.0 - t);
            let rv = (fz / 2.0) * (1.0 - t);
            ru > 0.0 && rv > 0.0 && in_ellipse(cx, cz, ru, rv)
        }
    }
}

/// Emits the blocks of a shape inscribed in a box.
pub fn shape(kind: ShapeKind, fill: ShapeFill, region: BlockBox, mut emit: impl FnMut(i32, i32, i32)) {
    let [sx, sy, sz] = region.size();
    let is = |x: i32, y: i32, z: i32| inside(kind, x, y, z, sx, sy, sz);
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                if !is(x, y, z) {
                    continue;
                }
                match fill {
                    ShapeFill::Solid => {}
                    ShapeFill::Hollow => {
                        let buried = is(x - 1, y, z) && is(x + 1, y, z) && is(x, y - 1, z) && is(x, y + 1, z) && is(x, y, z - 1) && is(x, y, z + 1);
                        if buried {
                            continue;
                        }
                    }
                    ShapeFill::Frame => {
                        // Only the edges of the box: a cell must be on the border along at least two axes.
                        let on_x = x == 0 || x == sx - 1;
                        let on_y = y == 0 || y == sy - 1;
                        let on_z = z == 0 || z == sz - 1;
                        if kind == ShapeKind::Box {
                            if (on_x as u8) + (on_y as u8) + (on_z as u8) < 2 {
                                continue;
                            }
                        } else {
                            // For round shapes a frame is the outline of the bottom and top layers.
                            let edge = !is(x - 1, y, z) || !is(x + 1, y, z) || !is(x, y, z - 1) || !is(x, y, z + 1);
                            if !(on_y && edge) {
                                continue;
                            }
                        }
                    }
                }
                emit(region.min[0] + x, region.min[1] + y, region.min[2] + z);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushShape {
    Sphere,
    Cube,
    Diamond,
    Disc,
}

impl BrushShape {
    pub const ALL: [BrushShape; 4] = [BrushShape::Sphere, BrushShape::Cube, BrushShape::Diamond, BrushShape::Disc];

    pub fn id(self) -> &'static str {
        match self {
            BrushShape::Sphere => "sphere",
            BrushShape::Cube => "cube",
            BrushShape::Diamond => "diamond",
            BrushShape::Disc => "disc",
        }
    }

    pub fn from_id(id: &str) -> Option<BrushShape> {
        BrushShape::ALL.into_iter().find(|k| k.id() == id)
    }
}

/// Emits the cells of a brush of the given diameter centred on a block. `normal_axis` is the
/// axis a disc lies across (0 x, 1 y, 2 z).
pub fn brush(kind: BrushShape, cx: i32, cy: i32, cz: i32, size: i32, normal_axis: usize, mut emit: impl FnMut(i32, i32, i32)) {
    let lo = -((size - 1).div_euclid(2));
    let hi = size.div_euclid(2);
    let off = if size % 2 == 0 { 0.5 } else { 0.0 }; // even sizes are centred between blocks
    let r = size as f64 / 2.0;
    for dy in lo..=hi {
        for dz in lo..=hi {
            for dx in lo..=hi {
                let d = [dx, dy, dz];
                let a = [dx as f64 - off, dy as f64 - off, dz as f64 - off];
                let ok = match kind {
                    BrushShape::Cube => true,
                    BrushShape::Sphere => a[0] * a[0] + a[1] * a[1] + a[2] * a[2] <= r * r - (if size > 2 { 0.2 } else { 0.0 }) + 0.25,
                    BrushShape::Diamond => a[0].abs() + a[1].abs() + a[2].abs() <= r,
                    BrushShape::Disc => d[normal_axis] == 0 && a[(normal_axis + 1) % 3].powi(2) + a[(normal_axis + 2) % 3].powi(2) <= r * r + 0.05,
                };
                if ok {
                    emit(cx + dx, cy + dy, cz + dz);
                }
            }
        }
    }
}
