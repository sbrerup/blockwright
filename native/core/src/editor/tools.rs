//! The editing tools. Each one turns pointer input on the 3D view into an edit.

use rustc_hash::FxHashSet;

use super::state::{BrushMode, FillMode, PointerInfo, ToastKind, ToolId};
use super::{Editor, Stroke};
use crate::blocks::{blocks_text, display_name, group_digits, state_of, with_props, StateId, AIR};
use crate::placement::{merges_into_double_slab, DIR_VEC};
use crate::render::raycast::RayHit;
use crate::shapes::{brush, js_round, line, shape};
use crate::volume::Volume;
use crate::world::{pos_key, BlockBox};

type Cell = [i32; 3];

pub trait Tool {
    /// True while a drag is in progress.
    fn busy(&self) -> bool {
        false
    }
    fn on_hover(&mut self, _ed: &mut Editor, _e: &PointerInfo) {}
    fn on_down(&mut self, _ed: &mut Editor, _e: &PointerInfo) {}
    fn on_drag(&mut self, _ed: &mut Editor, _e: &PointerInfo) {}
    fn on_up(&mut self, _ed: &mut Editor, _e: &PointerInfo) {}
    fn on_cancel(&mut self, _ed: &mut Editor) {}
    /// A right click without dragging.
    fn on_secondary(&mut self, _ed: &mut Editor, _e: &PointerInfo) {}
    /// Return true to use the wheel for the tool instead of zooming.
    fn on_wheel(&mut self, _ed: &mut Editor, _delta: f64, _e: &PointerInfo) -> bool {
        false
    }
    fn deactivate(&mut self, ed: &mut Editor) {
        self.on_cancel(ed);
    }
}

#[derive(Default)]
pub struct Tools {
    select: SelectTool,
    place: PlaceTool,
    erase: EraseTool,
    brush: BrushTool,
    line: LineTool,
    shape: ShapeTool,
    fill: FillTool,
    extrude: ExtrudeTool,
    pick: PickTool,
}

impl Tools {
    pub fn get(&mut self, id: ToolId) -> &mut dyn Tool {
        match id {
            ToolId::Select => &mut self.select,
            ToolId::Place => &mut self.place,
            ToolId::Erase => &mut self.erase,
            ToolId::Brush => &mut self.brush,
            ToolId::Line => &mut self.line,
            ToolId::Shape => &mut self.shape,
            ToolId::Fill => &mut self.fill,
            ToolId::Extrude => &mut self.extrude,
            ToolId::Pick => &mut self.pick,
        }
    }
}

fn size_text(b: &BlockBox) -> String {
    let [x, y, z] = b.size();
    format!("{x} × {y} × {z}")
}

/// Grows a box by a number of layers along a direction (negative shrinks towards the other side).
fn extend(b: BlockBox, dir: usize, layers: i32) -> BlockBox {
    if layers == 0 {
        return b;
    }
    let d = DIR_VEC[dir];
    let mut out = b;
    for a in 0..3 {
        let amount = d[a] * layers;
        if amount > 0 {
            out.max[a] += amount;
        } else if amount < 0 {
            out.min[a] += amount;
        }
    }
    out
}

/// The block that was hit, for the hover outline; nothing for the ground.
fn block_of(hit: &Option<RayHit>) -> Option<(Cell, usize)> {
    hit.as_ref().filter(|h| !h.ground).map(|h| (h.pos(), h.face))
}

/// Shows a set of cells as ghost blocks, or as an outline when there are too many.
fn preview(ed: &mut Editor, b: BlockBox, fill: impl FnOnce(&mut dyn FnMut(i32, i32, i32)), id: StateId) {
    ed.view.set_preview_box(Some(b));
    if !ed.can_ghost(&b) || id == AIR {
        ed.set_ghost(None, [0, 0, 0]);
        return;
    }
    let [sx, sy, sz] = b.size();
    let mut volume = Volume::new(sx as usize, sy as usize, sz as usize);
    fill(&mut |x, y, z| {
        if b.contains(x, y, z) {
            volume.set((x - b.min[0]) as usize, (y - b.min[1]) as usize, (z - b.min[2]) as usize, id);
        }
    });
    ed.set_ghost(Some(&volume), b.min);
}

fn clear_preview(ed: &mut Editor) {
    ed.set_ghost(None, [0, 0, 0]);
    ed.view.set_preview_box(None);
    ed.set_hint("");
}

// ---------------------------------------------------------------------------- place

#[derive(Default)]
struct PlaceTool {
    stroke: Option<Stroke>,
    ghost_key: Option<StateId>,
    warned: bool,
}

impl PlaceTool {
    fn apply(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(stroke) = self.stroke.as_mut() else { return };
        // Blocks placed by this stroke are see-through, so the stroke paints over the surface it started on.
        let hit = {
            let tx = &stroke.tx;
            ed.pick_with(e, Some(&|x, y, z| tx.original_if_touched(x, y, z) == Some(AIR)), None)
        };
        let Some(hit) = hit else { return };
        ed.set_hover(block_of(&Some(hit)), true);
        let current = ed.current_block();
        if !hit.ground && merges_into_double_slab(current, hit.id, hit.face) {
            if !stroke.tx.touched(hit.x, hit.y, hit.z) {
                stroke.set(&mut ed.world, hit.x, hit.y, hit.z, with_props(hit.id, &[("type", "double")]));
                ed.view.invalidate();
            }
            return;
        }
        let [x, y, z] = ed.adjacent(&hit);
        if !stroke.allows(y) {
            if !self.warned {
                ed.toast("That spot is in a hidden layer, so nothing was placed. Page Up shows the next layer.", ToastKind::Info);
            }
            self.warned = true;
            return;
        }
        if stroke.tx.touched(x, y, z) || ed.world.get(x, y, z) != AIR {
            return;
        }
        let p = ed.placement(&hit);
        stroke.set(&mut ed.world, x, y, z, p.id);
        for (d, id) in &p.extra {
            if ed.world.get(x + d[0], y + d[1], z + d[2]) == AIR {
                stroke.set(&mut ed.world, x + d[0], y + d[1], z + d[2], *id);
            }
        }
        ed.view.invalidate();
    }
}

impl Tool for PlaceTool {
    fn busy(&self) -> bool {
        self.stroke.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else {
            ed.set_hover(None, true);
            ed.set_ghost(None, [0, 0, 0]);
            self.ghost_key = None;
            return;
        };
        ed.set_hover(block_of(&Some(hit)), true);
        let current = ed.current_block();
        if !hit.ground && merges_into_double_slab(current, hit.id, hit.face) {
            ed.set_ghost(None, [0, 0, 0]);
            self.ghost_key = None;
            return;
        }
        let cell = ed.adjacent(&hit);
        if !ed.layer_shown(cell[1]) {
            // Nothing can be placed in a hidden layer, so no preview either.
            ed.set_ghost(None, [0, 0, 0]);
            self.ghost_key = None;
            return;
        }
        let p = ed.placement(&hit);
        if self.ghost_key != Some(p.id) || ed.view.ghost.is_none() {
            ed.set_ghost(Some(&Volume::single(p.id)), cell);
            self.ghost_key = Some(p.id);
        } else {
            ed.view.move_ghost(cell);
        }
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        self.stroke = Some(ed.begin("Place blocks", true));
        self.warned = false;
        ed.set_ghost(None, [0, 0, 0]);
        self.ghost_key = None;
        self.apply(ed, e);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        self.apply(ed, e);
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let Some(stroke) = self.stroke.take() {
            ed.commit_stroke(stroke);
        }
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        if let Some(stroke) = self.stroke.take() {
            ed.cancel(stroke);
        }
        self.ghost_key = None;
    }

    fn on_secondary(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else { return };
        if hit.ground {
            return;
        }
        let mut stroke = ed.begin("Erase block", true);
        stroke.set(&mut ed.world, hit.x, hit.y, hit.z, AIR);
        ed.commit_stroke(stroke);
        ed.set_hover(None, true);
    }
}

// ---------------------------------------------------------------------------- erase

#[derive(Default)]
struct EraseTool {
    stroke: Option<Stroke>,
}

impl EraseTool {
    fn apply(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(stroke) = self.stroke.as_mut() else { return };
        // Cells already erased still stop the ray, so one stroke peels a single layer.
        let hit = {
            let tx = &stroke.tx;
            ed.pick_with(e, None, Some(&|x, y, z| tx.touched(x, y, z)))
        };
        ed.set_hover(None, false);
        let Some(hit) = hit else { return };
        if hit.ground || stroke.tx.touched(hit.x, hit.y, hit.z) {
            return;
        }
        stroke.set(&mut ed.world, hit.x, hit.y, hit.z, AIR);
        ed.view.invalidate();
    }
}

impl Tool for EraseTool {
    fn busy(&self) -> bool {
        self.stroke.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), false);
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        self.stroke = Some(ed.begin("Erase blocks", true));
        self.apply(ed, e);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        self.apply(ed, e);
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let Some(stroke) = self.stroke.take() {
            ed.commit_stroke(stroke);
        }
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        if let Some(stroke) = self.stroke.take() {
            ed.cancel(stroke);
        }
    }
}

// ---------------------------------------------------------------------------- brush

#[derive(Default)]
struct BrushTool {
    stroke: Option<Stroke>,
    last_center: Option<Cell>,
}

impl BrushTool {
    fn center(ed: &Editor, hit: &RayHit) -> Cell {
        let o = &ed.state.options;
        if o.brush_mode == BrushMode::Add && (o.brush_size <= 2 || hit.ground) {
            return ed.adjacent(hit);
        }
        hit.pos()
    }

    fn extent(ed: &Editor, c: Cell) -> BlockBox {
        let size = ed.state.options.brush_size;
        let lo = -((size - 1).div_euclid(2));
        let hi = size.div_euclid(2);
        BlockBox { min: [c[0] + lo, c[1] + lo, c[2] + lo], max: [c[0] + hi, c[1] + hi, c[2] + hi] }
    }

    fn apply(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(stroke) = self.stroke.as_mut() else { return };
        let mode = ed.state.options.brush_mode;
        let hit = {
            let tx = &stroke.tx;
            match mode {
                BrushMode::Add => ed.pick_with(e, Some(&|x, y, z| tx.original_if_touched(x, y, z) == Some(AIR)), None),
                BrushMode::Erase => ed.pick_with(e, None, Some(&|x, y, z| tx.touched(x, y, z))),
                BrushMode::Paint => ed.pick(e),
            }
        };
        let Some(hit) = hit else { return };
        if hit.ground && mode != BrushMode::Add {
            return;
        }
        let c = Self::center(ed, &hit);
        let extent = Self::extent(ed, c);
        ed.view.set_preview_box(Some(extent));
        if self.last_center == Some(c) {
            return;
        }
        self.last_center = Some(c);
        let id = ed.current_block();
        let (kind, size) = (ed.state.options.brush_shape, ed.state.options.brush_size);
        let world = &mut ed.world;
        brush(kind, c[0], c[1], c[2], size, 1, |x, y, z| {
            let existing = world.get(x, y, z);
            match mode {
                BrushMode::Add => {
                    if existing == AIR {
                        stroke.set(world, x, y, z, id);
                    }
                }
                BrushMode::Erase => {
                    if existing != AIR {
                        stroke.set(world, x, y, z, AIR);
                    }
                }
                BrushMode::Paint => {
                    if existing != AIR && existing != id && !stroke.tx.touched(x, y, z) {
                        stroke.set(world, x, y, z, id);
                    }
                }
            }
        });
        ed.view.invalidate();
    }
}

impl Tool for BrushTool {
    fn busy(&self) -> bool {
        self.stroke.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(None, true);
        match hit {
            Some(hit) if !(hit.ground && ed.state.options.brush_mode != BrushMode::Add) => {
                let extent = Self::extent(ed, Self::center(ed, &hit));
                ed.view.set_preview_box(Some(extent));
            }
            _ => ed.view.set_preview_box(None),
        }
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let label = match ed.state.options.brush_mode {
            BrushMode::Add => "Brush",
            BrushMode::Erase => "Erase with brush",
            BrushMode::Paint => "Paint",
        };
        self.stroke = Some(ed.begin(label, true));
        self.last_center = None;
        self.apply(ed, e);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        self.apply(ed, e);
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let Some(stroke) = self.stroke.take() {
            ed.commit_stroke(stroke);
        }
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        if let Some(stroke) = self.stroke.take() {
            ed.cancel(stroke);
        }
        ed.view.set_preview_box(None);
    }
}

// ---------------------------------------------------------------------------- line

#[derive(Default)]
struct LineTool {
    a: Option<Cell>,
    b: Option<Cell>,
}

impl LineTool {
    fn show(&mut self, ed: &mut Editor) {
        let (Some(a), Some(b)) = (self.a, self.b) else { return };
        let id = ed.current_block();
        preview(ed, BlockBox::from_corners(a, b), |set| line(a, b, set), id);
        let len = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).max((b[2] - a[2]).abs()) + 1;
        ed.set_hint(&format!("Line of {}", blocks_text(len as u64)));
    }
}

impl Tool for LineTool {
    fn busy(&self) -> bool {
        self.a.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), true);
        let cell = hit.map(|h| ed.adjacent(&h));
        ed.view.set_preview_box(cell.map(BlockBox::cell));
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else { return };
        self.a = Some(ed.adjacent(&hit));
        self.b = self.a;
        ed.set_hover(None, true);
        self.show(ed);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(a) = self.a else { return };
        let Some(hit) = ed.pick(e) else { return };
        let mut b = ed.adjacent(&hit);
        if e.shift {
            // Keep the line level.
            b[1] = a[1];
        }
        if self.b == Some(b) {
            return;
        }
        self.b = Some(b);
        self.show(ed);
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let (Some(a), Some(b)) = (self.a, self.b) {
            let mut stroke = ed.begin("Line", true);
            let id = ed.current_block();
            let world = &mut ed.world;
            line(a, b, |x, y, z| stroke.set(world, x, y, z, id));
            ed.commit_stroke(stroke);
        }
        self.on_cancel(ed);
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        self.a = None;
        self.b = None;
        clear_preview(ed);
    }
}

// ---------------------------------------------------------------------------- shape

struct ShapeTool {
    a: Option<Cell>,
    b: Option<Cell>,
    face: usize,
    height: i32,
    carve: bool,
    square: bool,
}

impl Default for ShapeTool {
    fn default() -> Self {
        ShapeTool { a: None, b: None, face: 1, height: 0, carve: false, square: false }
    }
}

impl ShapeTool {
    fn region(&self, ed: &Editor) -> Option<BlockBox> {
        let (Some(a), Some(mut b)) = (self.a, self.b) else { return None };
        if self.square {
            // Equal sides on the two axes of the surface that was clicked.
            let axes: Vec<usize> = (0..3).filter(|&i| DIR_VEC[self.face][i] == 0).collect();
            let d0 = b[axes[0]] - a[axes[0]];
            let d1 = b[axes[1]] - a[axes[1]];
            let m = d0.abs().max(d1.abs());
            b[axes[0]] = a[axes[0]] + if d0 < 0 { -m } else { m };
            b[axes[1]] = a[axes[1]] + if d1 < 0 { -m } else { m };
        }
        let region = if ed.state.options.shape_centered {
            let mirrored = [2 * a[0] - b[0], 2 * a[1] - b[1], 2 * a[2] - b[2]];
            BlockBox::from_corners(mirrored, b)
        } else {
            BlockBox::from_corners(a, b)
        };
        Some(extend(region, self.face, self.height))
    }

    fn show(&mut self, ed: &mut Editor) {
        let Some(region) = self.region(ed) else { return };
        let (kind, fill) = (ed.state.options.shape_kind, ed.state.options.shape_fill);
        let id = if self.carve { AIR } else { ed.current_block() };
        preview(ed, region, |set| shape(kind, fill, region, set), id);
        ed.set_hint(&format!("{}{} · wheel changes the height", size_text(&region), if self.carve { " · carving" } else { "" }));
    }
}

impl Tool for ShapeTool {
    fn busy(&self) -> bool {
        self.a.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), true);
        let cell = hit.map(|h| ed.adjacent(&h));
        ed.view.set_preview_box(cell.map(BlockBox::cell));
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else { return };
        self.a = Some(ed.adjacent(&hit));
        self.b = self.a;
        self.face = hit.face;
        self.height = 0;
        self.carve = e.ctrl;
        self.square = e.shift;
        ed.set_hover(None, true);
        self.show(ed);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        if self.a.is_none() {
            return;
        }
        self.carve = e.ctrl;
        self.square = e.shift;
        if let Some(hit) = ed.pick(e) {
            self.b = Some(ed.adjacent(&hit));
        }
        self.show(ed);
    }

    fn on_wheel(&mut self, ed: &mut Editor, delta: f64, _e: &PointerInfo) -> bool {
        if !self.busy() {
            return false;
        }
        self.height += if delta < 0.0 { 1 } else { -1 };
        self.show(ed);
        true
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let Some(region) = self.region(ed) {
            let (kind, fill) = (ed.state.options.shape_kind, ed.state.options.shape_fill);
            let id = if self.carve { AIR } else { ed.current_block() };
            // The undo list names the edit after the shape.
            let mut name = kind.id().to_string();
            name[..1].make_ascii_uppercase();
            let mut stroke = ed.begin(if self.carve { "Carve" } else { &name }, true);
            let world = &mut ed.world;
            shape(kind, fill, region, |x, y, z| stroke.set(world, x, y, z, id));
            ed.commit_stroke(stroke);
        }
        self.on_cancel(ed);
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        self.a = None;
        self.b = None;
        clear_preview(ed);
    }
}

// ---------------------------------------------------------------------------- fill

const FILL_LIMIT: usize = 400_000;
const NEIGHBOURS: [Cell; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

#[derive(Default)]
struct FillTool;

impl Tool for FillTool {
    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        let show_face = ed.state.options.fill_mode == FillMode::Air;
        ed.set_hover(block_of(&hit), show_face);
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else { return };
        let mode = ed.state.options.fill_mode;
        let id = ed.current_block();
        let selection = ed.state.selection;

        if mode == FillMode::All {
            if hit.ground {
                return;
            }
            let s = state_of(hit.id);
            let n = ed.replace_blocks(&s.block, &state_of(id).block, true, selection.is_some());
            ed.toast(
                &format!("Replaced {} {} {}.", group_digits(n as u64), display_name(&s.name), if n == 1 { "block" } else { "blocks" }),
                ToastKind::Success,
            );
            return;
        }

        let start: Cell;
        let mut bounds = selection;
        let target_block = state_of(hit.id).block.as_str();
        let by_block = e.shift;
        let matches = |cell: StateId| match mode {
            FillMode::Air => cell == AIR,
            _ if by_block => cell != AIR && state_of(cell).block == target_block,
            _ => cell == hit.id,
        };
        if mode == FillMode::Air {
            start = ed.adjacent(&hit);
            // Empty space has no natural edge: stay inside the selection, or the build's own box.
            bounds = selection.or_else(|| ed.world.bounds());
            if bounds.is_none() {
                return;
            }
        } else {
            if hit.ground {
                return;
            }
            start = hit.pos();
        }
        if let Some(b) = &bounds {
            if !b.contains(start[0], start[1], start[2]) {
                let text = if selection.is_some() { "Click inside the selection to fill there." } else { "Click inside the build to fill empty space." };
                ed.toast(text, ToastKind::Info);
                return;
            }
        }

        let mut seen: FxHashSet<u64> = FxHashSet::default();
        seen.insert(pos_key(start[0], start[1], start[2]));
        let mut queue: Vec<Cell> = vec![start];
        let mut cells: Vec<Cell> = Vec::new();
        while let Some(c) = queue.pop() {
            cells.push(c);
            if cells.len() > FILL_LIMIT {
                ed.toast("That area is too large to fill in one go. Select a smaller area first.", ToastKind::Error);
                return;
            }
            for d in NEIGHBOURS {
                let (x, y, z) = (c[0] + d[0], c[1] + d[1], c[2] + d[2]);
                if bounds.as_ref().is_some_and(|b| !b.contains(x, y, z)) || !crate::world::in_range(x, y, z) {
                    continue;
                }
                let key = pos_key(x, y, z);
                if seen.contains(&key) || !matches(ed.world.get(x, y, z)) {
                    continue;
                }
                seen.insert(key);
                queue.push([x, y, z]);
            }
        }
        let mut stroke = ed.begin("Fill", true);
        for [x, y, z] in cells {
            stroke.set(&mut ed.world, x, y, z, id);
        }
        ed.commit_stroke(stroke);
    }
}

// ---------------------------------------------------------------------------- extrude

const EXTRUDE_LIMIT: usize = 60_000;

struct ExtrudeTool {
    stroke: Option<Stroke>,
    region: Vec<(Cell, StateId)>,
    face: usize,
    anchor: [f64; 3],
    amount: i32,
}

impl Default for ExtrudeTool {
    fn default() -> Self {
        ExtrudeTool { stroke: None, region: Vec::new(), face: 1, anchor: [0.0; 3], amount: 0 }
    }
}

impl ExtrudeTool {
    /// The blocks that share the clicked surface: connected, in the same plane, with that side open.
    fn surface(ed: &Editor, hit: &RayHit) -> Vec<(Cell, StateId)> {
        let world = &ed.world;
        let d = DIR_VEC[hit.face];
        let same_block = ed.state.options.extrude_same_block;
        let block = state_of(hit.id).block.as_str();
        let in_plane: Vec<Cell> = NEIGHBOURS.into_iter().filter(|n| n[0] * d[0] + n[1] * d[1] + n[2] * d[2] == 0).collect();
        let ok = |x: i32, y: i32, z: i32| {
            let id = world.get(x, y, z);
            if id == AIR {
                return false;
            }
            if same_block && state_of(id).block != block {
                return false;
            }
            world.get(x + d[0], y + d[1], z + d[2]) == AIR
        };
        let mut out = Vec::new();
        let mut seen: FxHashSet<u64> = FxHashSet::default();
        seen.insert(pos_key(hit.x, hit.y, hit.z));
        let mut queue: Vec<Cell> = vec![hit.pos()];
        while out.len() < EXTRUDE_LIMIT {
            let Some(c) = queue.pop() else { break };
            out.push((c, world.get(c[0], c[1], c[2])));
            for n in &in_plane {
                let (x, y, z) = (c[0] + n[0], c[1] + n[1], c[2] + n[2]);
                if !crate::world::in_range(x, y, z) {
                    continue;
                }
                let key = pos_key(x, y, z);
                if seen.contains(&key) || !ok(x, y, z) {
                    continue;
                }
                seen.insert(key);
                queue.push([x, y, z]);
            }
        }
        out
    }
}

impl Tool for ExtrudeTool {
    fn busy(&self) -> bool {
        self.stroke.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), true);
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else { return };
        if hit.ground {
            return;
        }
        self.region = Self::surface(ed, &hit);
        self.face = hit.face;
        self.anchor = hit.point;
        self.amount = 0;
        self.stroke = Some(ed.begin("Extrude", true));
        ed.set_hover(None, true);
        ed.set_hint(&format!("{} · drag out to add layers, in to remove", blocks_text(self.region.len() as u64)));
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(stroke) = self.stroke.as_mut() else { return };
        // How far along the surface's normal the pointer has moved: the closest point of that axis to the view ray.
        let (origin, dir) = ed.view.ray(e.x, e.y);
        let n = DIR_VEC[self.face];
        let nf = [n[0] as f64, n[1] as f64, n[2] as f64];
        let w = [self.anchor[0] - origin[0], self.anchor[1] - origin[1], self.anchor[2] - origin[2]];
        let b = nf[0] * dir[0] + nf[1] * dir[1] + nf[2] * dir[2];
        let d = nf[0] * w[0] + nf[1] * w[1] + nf[2] * w[2];
        let ee = dir[0] * w[0] + dir[1] * w[1] + dir[2] * w[2];
        let denom = 1.0 - b * b;
        if denom.abs() < 1e-4 {
            return;
        }
        let t = (b * ee - d) / denom;
        let amount = js_round(t).clamp(-64, 64);
        if amount == self.amount {
            return;
        }
        self.amount = amount;
        stroke.tx.rollback(&mut ed.world);
        if amount > 0 {
            for k in 1..=amount {
                for (c, id) in &self.region {
                    stroke.set(&mut ed.world, c[0] + n[0] * k, c[1] + n[1] * k, c[2] + n[2] * k, *id);
                }
            }
        } else {
            for k in 0..-amount {
                for (c, _) in &self.region {
                    stroke.set(&mut ed.world, c[0] - n[0] * k, c[1] - n[1] * k, c[2] - n[2] * k, AIR);
                }
            }
        }
        ed.view.invalidate();
        let hint = if amount == 0 {
            "Drag out to add layers, in to remove".to_string()
        } else {
            format!("{}{} {}", if amount > 0 { "+" } else { "−" }, amount.abs(), if amount.abs() == 1 { "layer" } else { "layers" })
        };
        ed.set_hint(&hint);
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        if let Some(stroke) = self.stroke.take() {
            ed.commit_stroke(stroke);
        }
        ed.set_hint("");
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        if let Some(stroke) = self.stroke.take() {
            ed.cancel(stroke);
        }
        ed.set_hint("");
    }
}

// ---------------------------------------------------------------------------- select

struct SelectTool {
    a: Option<Cell>,
    b: Option<Cell>,
    face: usize,
    height: i32,
}

impl Default for SelectTool {
    fn default() -> Self {
        SelectTool { a: None, b: None, face: 1, height: 0 }
    }
}

impl SelectTool {
    fn cell(ed: &Editor, hit: &RayHit) -> Cell {
        if hit.ground {
            ed.adjacent(hit)
        } else {
            hit.pos()
        }
    }

    fn show(&mut self, ed: &mut Editor) {
        let (Some(a), Some(b)) = (self.a, self.b) else { return };
        let region = extend(BlockBox::from_corners(a, b), self.face, self.height);
        ed.set_selection(Some(region));
        ed.set_hint(&format!("{} · wheel changes the height", size_text(&region)));
    }
}

impl Tool for SelectTool {
    fn busy(&self) -> bool {
        self.a.is_some()
    }

    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), false);
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let Some(hit) = ed.pick(e) else {
            ed.set_selection(None);
            return;
        };
        let c = Self::cell(ed, &hit);
        if let (true, Some(existing)) = (e.shift, ed.state.selection) {
            ed.set_selection(Some(BlockBox {
                min: [existing.min[0].min(c[0]), existing.min[1].min(c[1]), existing.min[2].min(c[2])],
                max: [existing.max[0].max(c[0]), existing.max[1].max(c[1]), existing.max[2].max(c[2])],
            }));
            return;
        }
        self.a = Some(c);
        self.b = Some(c);
        self.face = if hit.ground { 1 } else { hit.face };
        self.height = 0;
        ed.set_hover(None, false);
        self.show(ed);
    }

    fn on_drag(&mut self, ed: &mut Editor, e: &PointerInfo) {
        if self.a.is_none() {
            return;
        }
        let Some(hit) = ed.pick(e) else { return };
        let b = Self::cell(ed, &hit);
        if self.b == Some(b) {
            return;
        }
        self.b = Some(b);
        self.show(ed);
    }

    fn on_wheel(&mut self, ed: &mut Editor, delta: f64, _e: &PointerInfo) -> bool {
        if !self.busy() {
            return false;
        }
        self.height += if delta < 0.0 { 1 } else { -1 };
        self.show(ed);
        true
    }

    fn on_up(&mut self, ed: &mut Editor, _e: &PointerInfo) {
        self.a = None;
        self.b = None;
        ed.set_hint("");
    }

    fn on_cancel(&mut self, ed: &mut Editor) {
        self.a = None;
        self.b = None;
        ed.set_hint("");
    }
}

// ---------------------------------------------------------------------------- pick

#[derive(Default)]
struct PickTool;

impl Tool for PickTool {
    fn on_hover(&mut self, ed: &mut Editor, e: &PointerInfo) {
        let hit = ed.pick(e);
        ed.set_hover(block_of(&hit), false);
    }

    fn on_down(&mut self, ed: &mut Editor, e: &PointerInfo) {
        ed.pick_block_at(e);
    }
}
