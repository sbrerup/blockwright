//! The 3D view as the editor sees it: the camera, the visible layers, and the overlays to draw
//! (hover outline, selection, previews, ghost blocks, mirror planes). Drawing itself is the
//! application's job; it reads this.

use crate::blocks::StateId;
use crate::render::camera::Camera;
use crate::render::mesher::{CellMesh, Mesher};
use crate::render::models::Bakery;
use crate::render::raycast::{raycast, CellTest, RayHit, RayOptions};
use crate::volume::Volume;
use crate::world::{chunk_key_to_pos, BlockBox, World, CHUNK};

/// The outline around the block under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverOverlay {
    pub cell: [i32; 3],
    /// The block's own box inside its cell: x0, y0, z0, x1, y1, z1.
    pub bbox: [f32; 6],
    /// The side to highlight, when one is shown.
    pub face: Option<usize>,
}

/// Blocks that are not in the world yet (a paste, a shape being dragged, the block about to be placed).
#[derive(Clone, Debug)]
pub struct Ghost {
    pub mesh: CellMesh,
    pub pos: [i32; 3],
    pub size: [usize; 3],
    /// Changes whenever the mesh does, so the application knows when to upload it again.
    pub version: u64,
}

/// Mirror planes: `x` is a plane of constant x, `z` of constant z; values are block coordinates (may be halves).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MirrorPlanes {
    pub x: Option<f64>,
    pub z: Option<f64>,
    pub around: Option<BlockBox>,
}

pub struct View {
    pub camera: Camera,
    /// Size of the view in the units pointer positions come in.
    pub width: f64,
    pub height: f64,
    /// Height of the ground grid.
    pub grid_y: i32,
    pub grid_visible: bool,
    /// Visible layers (inclusive); `i32::MIN` and `i32::MAX` stand for no limit.
    pub y_min: i32,
    pub y_max: i32,
    pub hover: Option<HoverOverlay>,
    pub selection: Option<BlockBox>,
    pub preview_box: Option<BlockBox>,
    pub ghost: Option<Ghost>,
    ghost_version: u64,
    pub mirror: MirrorPlanes,
    /// Something changed that the picture on screen does not show yet.
    pub needs_render: bool,
    /// The camera moved since the editor last looked.
    pub camera_changed: bool,
}

impl Default for View {
    fn default() -> Self {
        View {
            camera: Camera::default(),
            width: 1280.0,
            height: 800.0,
            grid_y: 0,
            grid_visible: true,
            y_min: i32::MIN,
            y_max: i32::MAX,
            hover: None,
            selection: None,
            preview_box: None,
            ghost: None,
            ghost_version: 0,
            mirror: MirrorPlanes::default(),
            needs_render: true,
            camera_changed: false,
        }
    }
}

impl View {
    pub fn invalidate(&mut self) {
        self.needs_render = true;
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        let (width, height) = (width.max(1.0), height.max(1.0));
        if width != self.width || height != self.height {
            self.width = width;
            self.height = height;
            self.invalidate();
        }
    }

    pub fn aspect(&self) -> f64 {
        self.width / self.height
    }

    // ------------------------------------------------------------------ camera

    fn camera_moved(&mut self) {
        self.camera_changed = true;
        self.invalidate();
    }

    pub fn orbit(&mut self, d_yaw: f64, d_pitch: f64) {
        self.camera.orbit(d_yaw, d_pitch);
        self.camera_moved();
    }

    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.camera.pan(dx, dy, self.height);
        self.camera_moved();
    }

    pub fn walk(&mut self, forward: f64, right: f64, up: f64) {
        self.camera.walk(forward, right, up);
        self.camera_moved();
    }

    pub fn zoom(&mut self, factor: f64, toward: Option<[f64; 3]>) {
        self.camera.zoom(factor, toward);
        self.camera_moved();
    }

    pub fn set_view(&mut self, yaw: f64, pitch: f64) {
        self.camera.set_view(yaw, pitch);
        self.camera_moved();
    }

    pub fn focus(&mut self, region: Option<BlockBox>) {
        self.camera.focus(region, self.grid_y);
        self.camera_moved();
    }

    // ------------------------------------------------------------------ picking

    pub fn ray(&self, x: f64, y: f64) -> ([f64; 3], [f64; 3]) {
        self.camera.ray(x, y, self.width, self.height)
    }

    /// The block (or the spot on the ground grid) under a point of the view.
    pub fn pick(&self, x: f64, y: f64, world: &World, bakery: &mut Bakery, ignore: Option<CellTest>, extra: Option<CellTest>) -> Option<RayHit> {
        let (origin, dir) = self.ray(x, y);
        let options = RayOptions { y_min: self.y_min, y_max: self.y_max, ground_y: Some(self.grid_y), ignore, extra, ..RayOptions::default() };
        raycast(world, bakery, origin, dir, &options)
    }

    // ------------------------------------------------------------------ layers and grid

    pub fn set_layer_range(&mut self, y_min: i32, y_max: i32, world: &mut World) {
        if y_min == self.y_min && y_max == self.y_max {
            return;
        }
        let mut changed = |a: i32, b: i32| {
            if a == b {
                return;
            }
            let (lo, hi) = (a.min(b) as i64, a.max(b) as i64);
            let keys: Vec<u64> = world.chunks.keys().copied().collect();
            for key in keys {
                let cy = chunk_key_to_pos(key)[1];
                let y0 = (cy * CHUNK - 1) as i64;
                let y1 = y0 + CHUNK as i64 + 1;
                if y1 >= lo && y0 <= hi {
                    world.dirty.insert(key);
                }
            }
        };
        changed(self.y_min, y_min);
        changed(self.y_max, y_max);
        self.y_min = y_min;
        self.y_max = y_max;
        self.invalidate();
    }

    pub fn set_grid_y(&mut self, y: i32) {
        self.grid_y = y;
        self.invalidate();
    }

    pub fn set_grid_visible(&mut self, visible: bool) {
        self.grid_visible = visible;
        self.invalidate();
    }

    // ------------------------------------------------------------------ overlays

    /// Outlines a block and highlights one of its sides. Pass `None` to hide.
    pub fn set_hover(&mut self, hit: Option<([i32; 3], usize)>, show_face: bool, world: &World, bakery: &mut Bakery) {
        let next = hit.map(|(cell, face)| {
            let bbox = if cell[1] < self.y_min || cell[1] > self.y_max {
                [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
            } else {
                let id: StateId = world.get(cell[0], cell[1], cell[2]);
                bakery.model(id).bbox
            };
            HoverOverlay { cell, bbox, face: show_face.then_some(face) }
        });
        if next != self.hover {
            self.hover = next;
            self.invalidate();
        }
    }

    pub fn set_selection(&mut self, region: Option<BlockBox>) {
        self.selection = region;
        self.invalidate();
    }

    /// A plain outline, used while dragging out a shape or a selection.
    pub fn set_preview_box(&mut self, region: Option<BlockBox>) {
        if self.preview_box != region {
            self.preview_box = region;
            self.invalidate();
        }
    }

    /// Shows blocks that are not in the world yet. Pass `None` to hide them.
    pub fn set_ghost(&mut self, volume: Option<&Volume>, pos: [i32; 3], bakery: &mut Bakery, mesher: &mut Mesher) {
        match volume {
            None => {
                if self.ghost.take().is_some() {
                    self.invalidate();
                }
            }
            Some(volume) => {
                self.ghost_version += 1;
                self.ghost = Some(Ghost { mesh: mesher.mesh_volume(volume, bakery), pos, size: volume.size(), version: self.ghost_version });
                self.invalidate();
            }
        }
    }

    pub fn move_ghost(&mut self, pos: [i32; 3]) {
        if let Some(ghost) = &mut self.ghost {
            if ghost.pos != pos {
                ghost.pos = pos;
                self.needs_render = true;
            }
        }
    }

    pub fn set_mirror_planes(&mut self, x: Option<f64>, z: Option<f64>, around: Option<BlockBox>) {
        let next = MirrorPlanes { x, z, around };
        if next != self.mirror {
            self.mirror = next;
            self.invalidate();
        }
    }
}
