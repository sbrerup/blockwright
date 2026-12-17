//! The editor: owns the world, the undo history, the view's state and the tools, and carries out
//! every command the interface offers.

pub mod state;
pub mod storage;
pub mod tools;
pub mod view;

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use indexmap::IndexSet;
use rustc_hash::{FxBuildHasher, FxHashMap};

use crate::blocks::{
    blocks_text, data_version_id, display_name, exists_in, group_digits, state_id, state_of, target_version, target_versions, with_block, StateId, AIR,
};
use crate::connect::{connected_state, is_connectable, ConnectWorld};
use crate::formats::{export_schematic, import_schematic, ExportOptions, Format, SpongeVersion};
use crate::history::{History, Transaction};
use crate::placement::{placement_for, Placement, PlacementContext, DIR_VEC};
use crate::renames::{downgrade_block_name, upgrade_block_name};
use crate::render::assets::Assets;
use crate::render::camera::{capture_camera, length, sub};
use crate::render::mesher::{CellMesh, Mesher};
use crate::render::models::Bakery;
use crate::render::raster::{encode_png, render_icon, Canvas};
use crate::render::raycast::{CellTest, RayHit};
use crate::shapes::js_round;
use crate::transform::{mirror_state, Axis};
use crate::volume::{Schematic, Volume};
use crate::world::{chunk_key_to_pos, in_range, key_to_pos, pos_key, BlockBox, World, CHUNK};

use state::{
    changed, DialogId, Doc, FloatingInfo, HistoryInfo, HoverInfo, Key, Layers, Mirror, PointerInfo, State, Stats, Toast, ToastKind, ToolId, ToolOptions,
};
use storage::{SavedSettings, Storage};
use tools::{Tool, Tools};
use view::View;

const DEFAULT_HOTBAR: [&str; 9] = ["stone", "oak_planks", "stone_bricks", "cobblestone", "oak_log", "glass", "white_concrete", "grass_block", "oak_stairs"];

/// The release builds are exported for unless the user picks another.
const DEFAULT_TARGET: &str = "26.3";
const MAX_GHOST_CELLS: i64 = 6_000_000;
/// How long the editor waits after the last change before it saves the build.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);

struct Floating {
    volume: Volume,
    x: i32,
    y: i32,
    z: i32,
    /// The transaction that removed the blocks being moved, when this is a move.
    tx: Option<Transaction>,
    label: String,
}

/// An edit in progress: changes go to the world at once, mirrored when a mirror is on.
pub struct Stroke {
    pub tx: Transaction,
    y_min: i32,
    y_max: i32,
    mirror: Option<Mirror>,
}

impl Stroke {
    /// Whether this height is among the layers shown, and so can be changed.
    pub fn allows(&self, y: i32) -> bool {
        y >= self.y_min && y <= self.y_max
    }

    pub fn set(&mut self, world: &mut World, x: i32, y: i32, z: i32, id: StateId) {
        if !self.allows(y) {
            return;
        }
        self.tx.set(world, x, y, z, id, None);
        let Some(m) = self.mirror else { return };
        let mx = js_round(2.0 * m.px) - x - 1;
        let mz = js_round(2.0 * m.pz) - z - 1;
        if m.x && mx != x {
            self.tx.set(world, mx, y, z, mirror_state(id, Axis::X), None);
        }
        if m.z && mz != z {
            self.tx.set(world, x, y, mz, mirror_state(id, Axis::Z), None);
        }
        if m.x && m.z && mx != x && mz != z {
            self.tx.set(world, mx, y, mz, mirror_state(mirror_state(id, Axis::X), Axis::Z), None);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportMode {
    /// The file takes the place of the current build.
    Replace,
    /// The file's blocks float over the current build until they are put down.
    Insert,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    Clockwise,
    CounterClockwise,
    FlipX,
    FlipY,
    FlipZ,
}

/// Something the editor wants the window to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Dialog(DialogId),
    /// Let the user choose a file to open.
    OpenFile,
}

pub struct Export {
    pub bytes: Vec<u8>,
    pub file_name: String,
}

/// A chunk whose picture is out of date: its new mesh, or `None` when nothing is left to draw there.
pub struct ChunkUpdate {
    pub key: u64,
    pub pos: [i32; 3],
    pub mesh: Option<CellMesh>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PointerMode {
    None,
    Tool,
    Orbit,
    Pan,
}

struct Pointer {
    mode: PointerMode,
    button: u32,
    start: (f64, f64),
    last: (f64, f64),
    moved: bool,
}

/// Mouse buttons as the editor numbers them.
pub const BUTTON_PRIMARY: u32 = 0;
pub const BUTTON_MIDDLE: u32 = 1;
pub const BUTTON_SECONDARY: u32 = 2;

pub struct Editor {
    pub world: World,
    pub history: History,
    pub bakery: Bakery,
    pub mesher: Mesher,
    pub view: View,
    pub clipboard: Option<Volume>,
    pub state: State,
    /// A schematic waiting for the user to choose between opening and inserting.
    pub pending_import: Option<Schematic>,

    changed: u32,
    toasts: Vec<Toast>,
    requests: Vec<Request>,
    tools: Tools,
    floating: Option<Floating>,
    float_grab: Option<[i32; 3]>,
    float_moved: bool,
    last_pointer: Option<PointerInfo>,
    pointer: Pointer,
    /// Movement keys held down: w, s, d, a, e, q.
    held: [bool; 6],
    last_tick: Option<Instant>,
    stats_queued: bool,
    hover_queued: bool,
    autosave_at: Option<Instant>,
    /// The world revision the saved build file holds.
    saved_revision: Option<u64>,
    /// The notes next to the saved build (camera, name) are out of date.
    notes_stale: bool,
    storage: Storage,
}

const HELD_KEYS: [char; 6] = ['w', 's', 'd', 'a', 'e', 'q'];

fn cells(b: BlockBox) -> impl Iterator<Item = [i32; 3]> {
    (b.min[1]..=b.max[1]).flat_map(move |y| (b.min[2]..=b.max[2]).flat_map(move |z| (b.min[0]..=b.max[0]).map(move |x| [x, y, z])))
}

/// The world as the joining rules see it.
struct Joiner<'a> {
    world: &'a World,
    bakery: &'a mut Bakery,
}

impl ConnectWorld for Joiner<'_> {
    fn get(&self, x: i32, y: i32, z: i32) -> StateId {
        self.world.get(x, y, z)
    }

    fn is_full(&mut self, id: StateId) -> bool {
        self.bakery.model(id).full
    }
}

impl Editor {
    // ------------------------------------------------------------------ start-up

    /// An editor with the user's settings and the build that was open last time.
    pub fn new(assets: Assets, storage: Storage) -> Editor {
        let fallback = assets.fallback;
        let mut ed = Editor {
            world: World::new(),
            history: History::default(),
            bakery: Bakery::new(assets),
            mesher: Mesher::new(),
            view: View::default(),
            clipboard: None,
            state: State::default(),
            pending_import: None,
            changed: changed::ALL,
            toasts: Vec::new(),
            requests: Vec::new(),
            tools: Tools::default(),
            floating: None,
            float_grab: None,
            float_moved: false,
            last_pointer: None,
            pointer: Pointer { mode: PointerMode::None, button: 0, start: (0.0, 0.0), last: (0.0, 0.0), moved: false },
            held: [false; 6],
            last_tick: None,
            stats_queued: false,
            hover_queued: false,
            autosave_at: None,
            saved_revision: None,
            notes_stale: false,
            storage,
        };
        ed.load_settings();
        ed.state.fallback_assets = fallback;
        ed.restore_autosave();
        ed.world.mark_all_dirty();
        ed.refresh_stats_now();
        ed.view.camera_changed = false;
        if fallback {
            ed.toast("Block textures could not be downloaded, so blocks are shown as plain colours. Editing and exporting work as usual.", ToastKind::Info);
        }
        ed
    }

    /// Swaps in another set of block models and textures (the real ones, once they have been fetched).
    pub fn set_assets(&mut self, assets: Assets) {
        self.state.fallback_assets = assets.fallback;
        self.bakery = Bakery::new(assets);
        self.world.mark_all_dirty();
        self.set_ghost(None, [0, 0, 0]);
        self.view.set_hover(None, true, &self.world, &mut self.bakery);
        if self.floating.is_some() {
            self.show_floating(true);
        }
        self.mark(changed::ASSETS);
        self.view.invalidate();
        self.refresh_hover();
    }

    fn mark(&mut self, bits: u32) {
        self.changed |= bits;
    }

    /// The parts of the state that changed since the last call (bits of [`changed`]).
    pub fn take_changed(&mut self) -> u32 {
        std::mem::take(&mut self.changed)
    }

    /// Messages for the user that have not been shown yet.
    pub fn take_toasts(&mut self) -> Vec<Toast> {
        std::mem::take(&mut self.toasts)
    }

    /// Things the window was asked to do since the last call.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    fn load_settings(&mut self) {
        let saved = self.storage.load_settings();
        let to_ids = |keys: &[String]| -> Vec<StateId> { keys.iter().map(|k| crate::blocks::parse_state(k)).collect() };
        let mut hotbar = to_ids(&saved.hotbar);
        if hotbar.len() != 9 {
            hotbar = DEFAULT_HOTBAR.iter().map(|b| crate::blocks::block_id(b)).collect();
        }
        let target = match &saved.target {
            Some(t) if target_versions().iter().any(|v| &v.id == t) => t.clone(),
            _ => target_version(DEFAULT_TARGET).id.clone(),
        };
        let mut recent = to_ids(&saved.recent);
        recent.truncate(18);
        self.state.hotbar = hotbar;
        self.state.slot = saved.slot.unwrap_or(0).min(8);
        self.state.recent = recent;
        self.state.options = saved.options.unwrap_or_default();
        self.state.target = target;
        self.state.grid_visible = saved.grid_visible.unwrap_or(true);
        self.state.doc.author = saved.author.unwrap_or_default();
        self.view.set_grid_visible(self.state.grid_visible);
        self.mark(changed::ALL);
    }

    pub fn save_settings(&self) {
        let s = &self.state;
        self.storage.save_settings(&SavedSettings {
            hotbar: s.hotbar.iter().map(|&id| state_of(id).key.clone()).collect(),
            slot: Some(s.slot),
            recent: s.recent.iter().map(|&id| state_of(id).key.clone()).collect(),
            options: Some(s.options.clone()),
            target: Some(s.target.clone()),
            author: Some(s.doc.author.clone()),
            grid_visible: Some(s.grid_visible),
        });
    }

    // ------------------------------------------------------------------ messages

    pub fn toast(&mut self, text: &str, kind: ToastKind) {
        self.toasts.push(Toast { text: text.to_string(), kind });
    }

    pub fn set_hint(&mut self, hint: &str) {
        if self.state.hint != hint {
            self.state.hint = hint.to_string();
            self.mark(changed::HINT);
        }
    }

    pub fn open_dialog(&mut self, dialog: DialogId) {
        self.requests.push(Request::Dialog(dialog));
    }

    // ------------------------------------------------------------------ blocks and tools

    /// The block that tools place.
    pub fn current_block(&self) -> StateId {
        self.state.hotbar.get(self.state.slot).copied().unwrap_or(AIR)
    }

    pub fn set_current_block(&mut self, id: StateId) {
        if id == AIR {
            return;
        }
        match self.state.hotbar.iter().position(|&h| h == id) {
            Some(existing) => self.state.slot = existing,
            None => {
                let slot = self.state.slot;
                self.state.hotbar[slot] = id;
            }
        }
        self.mark(changed::HOTBAR);
        self.remember(id);
        self.save_settings();
        self.refresh_hover();
    }

    /// Changes the state in the active hotbar slot (used by the properties panel).
    pub fn set_slot_state(&mut self, id: StateId) {
        let slot = self.state.slot;
        self.state.hotbar[slot] = id;
        self.mark(changed::HOTBAR);
        self.save_settings();
        self.refresh_hover();
    }

    fn remember(&mut self, id: StateId) {
        let block = &state_of(id).block;
        let mut recent = vec![id];
        recent.extend(self.state.recent.iter().copied().filter(|&r| &state_of(r).block != block));
        recent.truncate(18);
        self.state.recent = recent;
        self.mark(changed::RECENT);
    }

    pub fn set_slot(&mut self, slot: usize) {
        self.state.slot = slot.min(8);
        self.mark(changed::HOTBAR);
        self.save_settings();
        self.refresh_hover();
    }

    fn with_tool<R>(&mut self, f: impl FnOnce(&mut dyn Tool, &mut Editor) -> R) -> R {
        // The tools are taken out while one of them works, so that it can use the whole editor.
        let mut tools = std::mem::take(&mut self.tools);
        let result = f(tools.get(self.state.tool), self);
        self.tools = tools;
        result
    }

    fn tool_busy(&mut self) -> bool {
        let tool = self.state.tool;
        self.tools.get(tool).busy()
    }

    pub fn set_tool(&mut self, tool: ToolId) {
        if self.state.tool == tool {
            return;
        }
        self.with_tool(|t, ed| t.deactivate(ed));
        self.set_hover(None, true);
        self.set_ghost(None, [0, 0, 0]);
        self.view.set_preview_box(None);
        self.state.tool = tool;
        self.state.hint.clear();
        self.mark(changed::TOOL | changed::HINT);
        self.refresh_hover();
    }

    pub fn set_options(&mut self, options: ToolOptions) {
        self.state.options = options;
        self.mark(changed::OPTIONS);
        self.save_settings();
        self.refresh_hover();
    }

    /// Changes some of the tool options.
    pub fn update_options(&mut self, change: impl FnOnce(&mut ToolOptions)) {
        let mut options = self.state.options.clone();
        change(&mut options);
        self.set_options(options);
    }

    // ------------------------------------------------------------------ picking helpers

    /// The block (or the spot on the ground) under the pointer.
    pub fn pick(&mut self, e: &PointerInfo) -> Option<RayHit> {
        self.pick_with(e, None, None)
    }

    /// Like [`Editor::pick`], with cells to see through (`ignore`) and empty cells to treat as solid (`extra`).
    pub fn pick_with(&mut self, e: &PointerInfo, ignore: Option<CellTest>, extra: Option<CellTest>) -> Option<RayHit> {
        self.view.pick(e.x, e.y, &self.world, &mut self.bakery, ignore, extra)
    }

    /// The cell next to the side of the block that was hit: where a new block goes.
    pub fn adjacent(&self, hit: &RayHit) -> [i32; 3] {
        let d = DIR_VEC[hit.face];
        [hit.x + d[0], hit.y + d[1], hit.z + d[2]]
    }

    /// How the view is turned, for orienting placed blocks.
    pub fn placement_context(&self, hit: &RayHit) -> PlacementContext {
        let cam = &self.view.camera;
        let fx = -cam.yaw.sin();
        let fz = -cam.yaw.cos();
        let look = if fx.abs() > fz.abs() {
            if fx > 0.0 {
                5
            } else {
                4
            }
        } else if fz > 0.0 {
            3
        } else {
            2
        };
        let look_nearest = if cam.pitch > 1.05 {
            0
        } else if cam.pitch < -1.05 {
            1
        } else {
            look
        };
        PlacementContext {
            face: hit.face,
            hit: [hit.point[0] - hit.x as f64, hit.point[1] - hit.y as f64, hit.point[2] - hit.z as f64],
            look,
            look_nearest,
            yaw: cam.yaw,
        }
    }

    /// The state (and companion blocks) the current block gets when placed against a hit.
    pub fn placement(&self, hit: &RayHit) -> Placement {
        let id = self.current_block();
        if !self.state.options.auto_orient {
            return Placement { id, extra: Vec::new() };
        }
        placement_for(id, &self.placement_context(hit))
    }

    pub fn pick_block_at(&mut self, e: &PointerInfo) {
        let Some(hit) = self.pick(e) else { return };
        if hit.ground {
            return;
        }
        self.set_current_block(hit.id);
        self.toast(&format!("Picked {}", display_name(&state_of(hit.id).name)), ToastKind::Info);
    }

    // ------------------------------------------------------------------ overlays

    pub fn set_hover(&mut self, hit: Option<([i32; 3], usize)>, show_face: bool) {
        self.view.set_hover(hit, show_face, &self.world, &mut self.bakery);
    }

    pub fn set_ghost(&mut self, volume: Option<&Volume>, pos: [i32; 3]) {
        self.view.set_ghost(volume, pos, &mut self.bakery, &mut self.mesher);
    }

    // ------------------------------------------------------------------ edits

    pub fn begin(&mut self, label: &str, symmetric: bool) -> Stroke {
        // Tools change only the layers that are shown.
        let layers = self.state.layers;
        let (mut y_min, mut y_max) = (i32::MIN, i32::MAX);
        if layers.enabled {
            y_max = layers.y;
            if layers.single {
                y_min = layers.y;
            }
        }
        let m = self.state.mirror;
        Stroke { tx: Transaction::new(label), y_min, y_max, mirror: (symmetric && (m.x || m.z)).then_some(m) }
    }

    /// Finishes a tool's edit: joins up neighbours, records it for undo and refreshes the interface.
    pub fn commit_stroke(&mut self, stroke: Stroke) {
        self.commit(stroke.tx, true);
    }

    /// Finishes an edit: joins up neighbours, records it for undo and refreshes the interface.
    pub fn commit(&mut self, mut tx: Transaction, reconnect: bool) {
        if reconnect && self.state.options.auto_connect {
            self.reconnect(&mut tx);
        }
        self.history.push(tx);
        self.after_change();
    }

    pub fn cancel(&mut self, mut stroke: Stroke) {
        stroke.tx.rollback(&mut self.world);
        self.after_change();
    }

    fn reconnect(&mut self, tx: &mut Transaction) {
        if tx.size() == 0 || tx.size() > 400_000 {
            return;
        }
        let mut candidates: IndexSet<u64, FxBuildHasher> = IndexSet::default();
        let add = |set: &mut IndexSet<u64, FxBuildHasher>, x: i32, y: i32, z: i32| {
            if in_range(x, y, z) {
                set.insert(pos_key(x, y, z));
            }
        };
        for [x, y, z] in tx.positions() {
            add(&mut candidates, x, y, z);
            add(&mut candidates, x + 1, y, z);
            add(&mut candidates, x - 1, y, z);
            add(&mut candidates, x, y, z + 1);
            add(&mut candidates, x, y, z - 1);
            add(&mut candidates, x, y - 1, z);
        }
        for _pass in 0..2 {
            if candidates.is_empty() {
                break;
            }
            let mut next: IndexSet<u64, FxBuildHasher> = IndexSet::default();
            for &key in &candidates {
                let [x, y, z] = key_to_pos(key);
                let id = self.world.get(x, y, z);
                if id == AIR || !is_connectable(id) {
                    continue;
                }
                let fixed = connected_state(id, x, y, z, &mut Joiner { world: &self.world, bakery: &mut self.bakery });
                if fixed != id {
                    tx.set(&mut self.world, x, y, z, fixed, None);
                    add(&mut next, x, y - 1, z);
                }
            }
            candidates = next;
        }
    }

    pub fn undo(&mut self) {
        if self.floating.is_some() {
            self.cancel_floating();
            return;
        }
        if self.history.undo(&mut self.world) {
            self.after_change();
            self.set_hint("");
        }
    }

    pub fn redo(&mut self) {
        if self.floating.is_some() {
            return;
        }
        if self.history.redo(&mut self.world) {
            self.after_change();
        }
    }

    /// Call after the world changed: refreshes statistics, history buttons and the autosave.
    pub fn after_change(&mut self) {
        self.view.invalidate();
        let info = HistoryInfo {
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            undo_label: self.history.undo_label().map(str::to_string),
            redo_label: self.history.redo_label().map(str::to_string),
        };
        if info != self.state.history {
            self.state.history = info;
            self.mark(changed::HISTORY);
        }
        self.stats_queued = true;
        self.schedule_autosave(false);
    }

    fn refresh_stats_now(&mut self) {
        self.stats_queued = false;
        let bounds = self.world.bounds();
        let stats = Stats { blocks: self.world.count(), size: bounds.map(|b| b.size()), revision: self.world.revision };
        if stats != self.state.stats {
            self.state.stats = stats;
            self.mark(changed::STATS);
        }
        if self.state.mirror.x || self.state.mirror.z {
            self.show_mirror();
        }
    }

    // ------------------------------------------------------------------ selection

    pub fn set_selection(&mut self, region: Option<BlockBox>) {
        if self.state.selection != region {
            self.state.selection = region;
            self.mark(changed::SELECTION);
        }
        self.view.set_selection(region);
    }

    pub fn select_all(&mut self) {
        if let Some(bounds) = self.world.bounds() {
            self.set_selection(Some(bounds));
        }
    }

    /// The selection, or the whole build when nothing is selected.
    pub fn scope(&self) -> Option<BlockBox> {
        self.state.selection.or_else(|| self.world.bounds())
    }

    pub fn nudge_selection(&mut self, dx: i32, dy: i32, dz: i32) {
        let Some(sel) = self.state.selection else { return };
        self.set_selection(Some(BlockBox {
            min: [sel.min[0] + dx, sel.min[1] + dy, sel.min[2] + dz],
            max: [sel.max[0] + dx, sel.max[1] + dy, sel.max[2] + dz],
        }));
    }

    fn too_large(&mut self, region: &BlockBox, what: &str) -> bool {
        if region.volume() > 64_000_000 {
            self.toast(&format!("That selection is too large to {what} in one go."), ToastKind::Error);
            return true;
        }
        false
    }

    /// A transaction that empties a box of the world.
    fn clearing(&mut self, region: BlockBox, label: &str) -> Transaction {
        let mut tx = Transaction::new(label);
        for [x, y, z] in cells(region) {
            if self.world.get(x, y, z) != AIR {
                tx.set(&mut self.world, x, y, z, AIR, None);
            }
        }
        tx
    }

    pub fn delete_selection(&mut self) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "clear") {
            return;
        }
        let tx = self.clearing(sel, "Clear selection");
        self.commit(tx, true);
    }

    pub fn fill_selection(&mut self) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "fill") {
            return;
        }
        let id = self.current_block();
        let mut tx = Transaction::new(format!("Fill with {}", display_name(&state_of(id).name)));
        for [x, y, z] in cells(sel) {
            tx.set(&mut self.world, x, y, z, id, None);
        }
        self.commit(tx, true);
    }

    /// Keeps only the outer shell of the blocks in the selection.
    pub fn hollow_selection(&mut self) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "hollow out") {
            return;
        }
        let mut buried: Vec<[i32; 3]> = Vec::new();
        {
            let world = &self.world;
            let bakery = &mut self.bakery;
            let mut full = |x: i32, y: i32, z: i32| {
                let id = world.get(x, y, z);
                id != AIR && bakery.model(id).full
            };
            for [x, y, z] in cells(sel) {
                if world.get(x, y, z) == AIR {
                    continue;
                }
                if full(x + 1, y, z) && full(x - 1, y, z) && full(x, y + 1, z) && full(x, y - 1, z) && full(x, y, z + 1) && full(x, y, z - 1) {
                    buried.push([x, y, z]);
                }
            }
        }
        let mut tx = Transaction::new("Hollow out");
        for [x, y, z] in &buried {
            tx.set(&mut self.world, *x, *y, *z, AIR, None);
        }
        self.commit(tx, false);
        self.toast(
            &format!("Removed {} hidden {}.", group_digits(buried.len() as u64), if buried.len() == 1 { "block" } else { "blocks" }),
            ToastKind::Success,
        );
    }

    /// Replaces blocks. `from` is a block name (every state of it) and `to` a block name or "air".
    /// With `keep_properties`, facing, half and the like carry over to the new block.
    pub fn replace_blocks(&mut self, from: &str, to: &str, keep_properties: bool, in_selection: bool) -> usize {
        let region = if in_selection { self.state.selection } else { self.world.bounds() };
        let Some(region) = region else { return 0 };
        let to_id = if to == "air" { AIR } else { crate::blocks::block_id(to) };
        let mut mapped: FxHashMap<StateId, StateId> = FxHashMap::default();
        let mut map = |id: StateId| -> StateId {
            *mapped.entry(id).or_insert_with(|| {
                let s = state_of(id);
                if s.block != from && s.name != from {
                    id
                } else if to_id == AIR {
                    AIR
                } else if keep_properties {
                    with_block(id, to)
                } else {
                    to_id
                }
            })
        };
        let mut hits: Vec<([i32; 3], StateId)> = Vec::new();
        if in_selection {
            for [x, y, z] in cells(region) {
                let id = self.world.get(x, y, z);
                if id != AIR {
                    let out = map(id);
                    if out != id {
                        hits.push(([x, y, z], out));
                    }
                }
            }
        } else {
            self.world.for_each(|x, y, z, id| {
                let out = map(id);
                if out != id {
                    hits.push(([x, y, z], out));
                }
            });
        }
        let mut tx = Transaction::new(format!("Replace {}", display_name(from)));
        for ([x, y, z], out) in &hits {
            tx.set(&mut self.world, *x, *y, *z, *out, None);
        }
        self.commit(tx, false);
        hits.len()
    }

    // ------------------------------------------------------------------ clipboard and moving

    pub fn copy(&mut self) -> bool {
        let Some(sel) = self.state.selection else {
            self.toast("Select an area first (Select tool, or Ctrl+A for the whole build).", ToastKind::Info);
            return false;
        };
        if self.too_large(&sel, "copy") {
            return false;
        }
        let volume = Volume::from_world(&self.world, sel);
        let count = volume.count();
        self.clipboard = Some(volume);
        if !self.state.has_clipboard {
            self.state.has_clipboard = true;
            self.mark(changed::CLIPBOARD);
        }
        self.toast(&format!("Copied {}.", blocks_text(count as u64)), ToastKind::Success);
        true
    }

    pub fn cut(&mut self) {
        if self.copy() {
            self.delete_selection();
        }
    }

    pub fn paste(&mut self) {
        let Some(volume) = self.clipboard.clone() else { return };
        self.cancel_floating();
        let [x, y, z] = self.drop_point(&volume);
        self.start_floating(volume, x, y, z, "Paste", None);
    }

    /// Where a new floating volume appears: under the pointer, or in the middle of the view.
    fn drop_point(&mut self, volume: &Volume) -> [i32; 3] {
        let mut cell: Option<[i32; 3]> = None;
        if let Some(pointer) = self.last_pointer {
            if let Some(hit) = self.pick(&pointer) {
                cell = Some(self.adjacent(&hit));
            }
        }
        let cell = cell.unwrap_or_else(|| {
            let t = self.view.camera.target;
            [js_round(t[0]), self.state.grid_y, js_round(t[2])]
        });
        [cell[0] - (volume.sx / 2) as i32, cell[1], cell[2] - (volume.sz / 2) as i32]
    }

    /// Lifts the selected blocks so they can be moved; they are put down again with Enter.
    pub fn move_selection(&mut self) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "move") {
            return;
        }
        self.cancel_floating();
        let volume = Volume::from_world(&self.world, sel);
        if volume.count() == 0 {
            self.toast("There are no blocks in the selection.", ToastKind::Info);
            return;
        }
        let tx = self.clearing(sel, "Move");
        self.start_floating(volume, sel.min[0], sel.min[1], sel.min[2], "Move", Some(tx));
        self.view.invalidate();
    }

    pub fn duplicate_selection(&mut self) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "duplicate") {
            return;
        }
        self.cancel_floating();
        let volume = Volume::from_world(&self.world, sel);
        self.start_floating(volume, sel.min[0], sel.min[1], sel.min[2], "Duplicate", None);
    }

    fn start_floating(&mut self, volume: Volume, x: i32, y: i32, z: i32, label: &str, tx: Option<Transaction>) {
        self.floating = Some(Floating { volume, x, y, z, tx, label: label.to_string() });
        self.with_tool(|t, ed| t.deactivate(ed));
        self.set_hover(None, true);
        self.set_selection(None);
        self.show_floating(true);
    }

    fn show_floating(&mut self, remesh: bool) {
        let Some(f) = self.floating.as_ref() else { return };
        let pos = [f.x, f.y, f.z];
        let size = f.volume.size();
        let cells = f.volume.cells() as i64;
        let label = f.label.clone();
        if remesh {
            if cells <= MAX_GHOST_CELLS {
                let f = self.floating.as_ref().expect("checked above");
                self.view.set_ghost(Some(&f.volume), pos, &mut self.bakery, &mut self.mesher);
            } else {
                self.set_ghost(None, pos);
            }
        } else {
            self.view.move_ghost(pos);
        }
        self.view.set_preview_box(Some(BlockBox { min: pos, max: [pos[0] + size[0] as i32 - 1, pos[1] + size[1] as i32 - 1, pos[2] + size[2] as i32 - 1] }));
        self.state.floating = Some(FloatingInfo { label, size, pos });
        self.mark(changed::FLOATING);
    }

    pub fn is_floating(&self) -> bool {
        self.floating.is_some()
    }

    pub fn move_floating(&mut self, dx: i32, dy: i32, dz: i32) {
        let Some(f) = self.floating.as_mut() else { return };
        f.x += dx;
        f.y += dy;
        f.z += dz;
        self.show_floating(false);
    }

    pub fn rotate_floating(&mut self, turns: i32) {
        let Some(f) = self.floating.as_mut() else { return };
        let cx = f.x as f64 + f.volume.sx as f64 / 2.0;
        let cz = f.z as f64 + f.volume.sz as f64 / 2.0;
        f.volume = f.volume.rotated(turns);
        f.x = js_round(cx - f.volume.sx as f64 / 2.0);
        f.z = js_round(cz - f.volume.sz as f64 / 2.0);
        self.show_floating(true);
    }

    pub fn flip_floating(&mut self, axis: Axis) {
        let Some(f) = self.floating.as_mut() else { return };
        f.volume = f.volume.flipped(axis);
        self.show_floating(true);
    }

    /// Puts the floating blocks into the world. With `keep`, they stay floating for another stamp.
    pub fn place_floating(&mut self, keep: bool) {
        let Some(f) = self.floating.as_mut() else { return };
        let mut tx = f.tx.take().unwrap_or_else(|| Transaction::new(f.label.clone()));
        let include_air = self.state.options.paste_air;
        let v = &f.volume;
        let mut i = 0;
        for y in 0..v.sy as i32 {
            for z in 0..v.sz as i32 {
                for x in 0..v.sx as i32 {
                    let id = v.data[i];
                    if id != AIR || include_air {
                        tx.set(&mut self.world, f.x + x, f.y + y, f.z + z, id, v.block_entities.get(&i));
                    }
                    i += 1;
                }
            }
        }
        self.history.push(tx);
        let pos = [f.x, f.y, f.z];
        let size = v.size();
        let region = BlockBox { min: pos, max: [pos[0] + size[0] as i32 - 1, pos[1] + size[1] as i32 - 1, pos[2] + size[2] as i32 - 1] };
        if keep {
            f.label = "Paste".to_string();
            self.state.floating = Some(FloatingInfo { label: "Paste".to_string(), size, pos });
            self.mark(changed::FLOATING);
        } else {
            self.end_floating();
            self.set_selection(Some(region));
        }
        self.after_change();
    }

    pub fn cancel_floating(&mut self) {
        let Some(f) = self.floating.as_mut() else { return };
        if let Some(mut tx) = f.tx.take() {
            tx.rollback(&mut self.world);
        }
        self.end_floating();
        self.after_change();
    }

    fn end_floating(&mut self) {
        self.floating = None;
        self.float_grab = None;
        self.set_ghost(None, [0, 0, 0]);
        self.view.set_preview_box(None);
        self.state.floating = None;
        self.mark(changed::FLOATING);
    }

    /// Turns or mirrors the selected blocks in place.
    pub fn transform_selection(&mut self, kind: Transform) {
        let Some(sel) = self.state.selection else { return };
        if self.too_large(&sel, "transform") {
            return;
        }
        let source = Volume::from_world(&self.world, sel);
        if source.count() == 0 {
            return;
        }
        let result = match kind {
            Transform::Clockwise => source.rotated(1),
            Transform::CounterClockwise => source.rotated(3),
            Transform::FlipX => source.flipped(Axis::X),
            Transform::FlipY => source.flipped(Axis::Y),
            Transform::FlipZ => source.flipped(Axis::Z),
        };
        let label = if matches!(kind, Transform::Clockwise | Transform::CounterClockwise) { "Rotate" } else { "Flip" };
        let mut tx = self.clearing(sel, label);
        let ox = js_round(sel.min[0] as f64 + source.sx as f64 / 2.0 - result.sx as f64 / 2.0);
        let oz = js_round(sel.min[2] as f64 + source.sz as f64 / 2.0 - result.sz as f64 / 2.0);
        let mut i = 0;
        for y in 0..result.sy as i32 {
            for z in 0..result.sz as i32 {
                for x in 0..result.sx as i32 {
                    let id = result.data[i];
                    if id != AIR {
                        tx.set(&mut self.world, ox + x, sel.min[1] + y, oz + z, id, result.block_entities.get(&i));
                    }
                    i += 1;
                }
            }
        }
        self.commit(tx, false);
        self.set_selection(Some(BlockBox { min: [ox, sel.min[1], oz], max: [ox + result.sx as i32 - 1, sel.max[1], oz + result.sz as i32 - 1] }));
    }

    /// Repeats the selection a number of times along a direction (0..5 as down, up, north, south, west, east).
    pub fn stack_selection(&mut self, dir: usize, count: i32, gap: i32) {
        let Some(sel) = self.state.selection else { return };
        if count < 1 || dir > 5 {
            return;
        }
        let source = Volume::from_world(&self.world, sel);
        if source.count() as i64 * count as i64 > 20_000_000 {
            self.toast("That would place too many blocks at once.", ToastKind::Error);
            return;
        }
        let d = DIR_VEC[dir];
        let size = sel.size();
        let mut tx = Transaction::new("Stack");
        for n in 1..=count {
            let ox = sel.min[0] + d[0] * (size[0] + gap) * n;
            let oy = sel.min[1] + d[1] * (size[1] + gap) * n;
            let oz = sel.min[2] + d[2] * (size[2] + gap) * n;
            let mut i = 0;
            for y in 0..source.sy as i32 {
                for z in 0..source.sz as i32 {
                    for x in 0..source.sx as i32 {
                        let id = source.data[i];
                        if id != AIR {
                            tx.set(&mut self.world, ox + x, oy + y, oz + z, id, source.block_entities.get(&i));
                        }
                        i += 1;
                    }
                }
            }
        }
        self.commit(tx, false);
    }

    // ------------------------------------------------------------------ view settings

    pub fn set_layers(&mut self, next: Layers) {
        if self.state.layers != next {
            self.state.layers = next;
            self.mark(changed::LAYERS);
        }
        if next.enabled {
            self.view.set_layer_range(if next.single { next.y } else { i32::MIN }, next.y, &mut self.world);
        } else {
            self.view.set_layer_range(i32::MIN, i32::MAX, &mut self.world);
        }
        self.refresh_hover();
    }

    /// Whether a height is among the layers shown.
    pub fn layer_shown(&self, y: i32) -> bool {
        let l = self.state.layers;
        !l.enabled || (y <= l.y && (!l.single || y == l.y))
    }

    pub fn step_layer(&mut self, delta: i32) {
        let l = self.state.layers;
        if !l.enabled {
            let y = self.world.bounds().map_or(0, |b| if delta > 0 { b.min[1] } else { b.max[1] });
            self.set_layers(Layers { enabled: true, y, ..l });
        } else {
            self.set_layers(Layers { y: l.y + delta, ..l });
        }
    }

    pub fn set_mirror(&mut self, mirror: Mirror) {
        if self.state.mirror != mirror {
            self.state.mirror = mirror;
            self.mark(changed::MIRROR);
        }
        self.show_mirror();
    }

    /// Puts the mirror planes through the middle of the selection or the build.
    pub fn center_mirror(&mut self) {
        let Some(b) = self.scope() else { return };
        let m = self.state.mirror;
        self.set_mirror(Mirror { px: (b.min[0] + b.max[0] + 1) as f64 / 2.0, pz: (b.min[2] + b.max[2] + 1) as f64 / 2.0, ..m });
    }

    fn show_mirror(&mut self) {
        let m = self.state.mirror;
        let bounds = self.world.bounds();
        self.view.set_mirror_planes(m.x.then_some(m.px), m.z.then_some(m.pz), bounds);
    }

    pub fn set_grid_visible(&mut self, visible: bool) {
        self.state.grid_visible = visible;
        self.mark(changed::GRID);
        self.view.set_grid_visible(visible);
        self.save_settings();
    }

    pub fn set_grid_y(&mut self, y: i32) {
        self.state.grid_y = y;
        self.mark(changed::GRID);
        self.view.set_grid_y(y);
    }

    pub fn focus(&mut self) {
        let region = self.scope();
        self.view.focus(region);
    }

    pub fn set_doc(&mut self, doc: Doc) {
        let author_changed = doc.author != self.state.doc.author;
        if doc != self.state.doc {
            self.state.doc = doc;
            self.mark(changed::DOC);
        }
        if author_changed {
            self.save_settings();
        }
        self.schedule_autosave(true);
    }

    pub fn set_target(&mut self, target: &str) {
        self.state.target = target.to_string();
        self.mark(changed::TARGET);
        self.save_settings();
    }

    // ------------------------------------------------------------------ documents and files

    pub fn new_document(&mut self) {
        self.cancel_floating();
        self.world.clear();
        self.history.clear();
        self.set_selection(None);
        self.state.doc = Doc { author: self.state.doc.author.clone(), ..Doc::default() };
        self.mark(changed::DOC);
        self.set_layers(Layers { enabled: false, ..self.state.layers });
        self.view.focus(None);
        self.after_change();
    }

    /// Brings a schematic's block names up to date with the editor's game version.
    fn upgrade(schematic: &mut Schematic) {
        let data_version = schematic.data_version;
        let mut map: FxHashMap<StateId, StateId> = FxHashMap::default();
        for cell in schematic.volume.data.iter_mut() {
            let id = *cell;
            if id == AIR {
                continue;
            }
            let out = *map.entry(id).or_insert_with(|| {
                let s = state_of(id);
                let name = upgrade_block_name(&s.name, data_version);
                if name == s.name {
                    id
                } else {
                    state_id(&name, &s.props)
                }
            });
            if out != id {
                *cell = out;
            }
        }
    }

    /// Opens a file's content. Without a mode, a build that is not empty makes the editor ask
    /// (through [`Request::Dialog`]) whether to open the file or to insert it.
    pub fn import_file(&mut self, file_name: &str, bytes: &[u8], mode: Option<ImportMode>) {
        let mut schematic = match import_schematic(file_name, bytes) {
            Ok(s) => s,
            Err(err) => {
                let text = err.to_string();
                self.toast(if text.is_empty() { "The file could not be read." } else { &text }, ToastKind::Error);
                return;
            }
        };
        Self::upgrade(&mut schematic);
        let empty = self.world.count() == 0;
        match mode {
            None if !empty => {
                self.pending_import = Some(schematic);
                self.open_dialog(DialogId::Import);
            }
            _ => self.load_schematic(schematic, mode.unwrap_or(ImportMode::Replace)),
        }
    }

    /// Carries on with the file that was waiting for a choice between opening and inserting.
    pub fn load_pending_import(&mut self, mode: ImportMode) {
        if let Some(schematic) = self.pending_import.take() {
            self.load_schematic(schematic, mode);
        }
    }

    pub fn load_schematic(&mut self, schematic: Schematic, mode: ImportMode) {
        self.pending_import = None;
        let mut unknown: Vec<String> = Vec::new();
        let mut ids: Vec<StateId> = schematic.volume.histogram().keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            let s = state_of(id);
            if s.def.is_none() && !unknown.contains(&s.name) {
                unknown.push(s.name.clone());
            }
        }
        let count = schematic.volume.count();
        let size = schematic.volume.size();
        let warnings = schematic.warnings.clone();
        match mode {
            ImportMode::Insert => {
                let [x, y, z] = self.drop_point(&schematic.volume);
                self.start_floating(schematic.volume, x, y, z, "Insert", None);
            }
            ImportMode::Replace => {
                self.cancel_floating();
                self.world.clear();
                self.history.clear();
                self.set_selection(None);
                let volume = &schematic.volume;
                let mut i = 0;
                for y in 0..volume.sy as i32 {
                    for z in 0..volume.sz as i32 {
                        for x in 0..volume.sx as i32 {
                            let id = volume.data[i];
                            if id != AIR {
                                self.world.set(x, y, z, id);
                                if let Some(be) = volume.block_entities.get(&i) {
                                    self.world.set_block_entity(x, y, z, Some(be.clone()));
                                }
                            }
                            i += 1;
                        }
                    }
                }
                let author = if schematic.author.is_empty() { self.state.doc.author.clone() } else { schematic.author.clone() };
                let name = if schematic.name.is_empty() { "Untitled build".to_string() } else { schematic.name.clone() };
                self.state.doc = Doc { name, author, description: schematic.description.clone() };
                self.mark(changed::DOC);
                self.set_layers(Layers { enabled: false, ..self.state.layers });
                let bounds = self.world.bounds();
                self.view.focus(bounds);
                self.after_change();
            }
        }
        self.toast(&format!("Loaded {} ({} × {} × {}).", blocks_text(count as u64), size[0], size[1], size[2]), ToastKind::Success);
        for note in warnings {
            self.toast(&note, ToastKind::Info);
        }
        if !unknown.is_empty() {
            let names = unknown.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
            self.toast(
                &format!(
                    "{} block {} not known in Minecraft {} and shown as a placeholder ({}{}). They are kept as they are.",
                    unknown.len(),
                    if unknown.len() == 1 { "type is" } else { "types are" },
                    data_version_id(),
                    names,
                    if unknown.len() > 4 { ", …" } else { "" }
                ),
                ToastKind::Info,
            );
        }
    }

    /// Blocks in the build (or selection) that do not exist in the target release, most used first.
    pub fn missing_in_target(&self, in_selection: bool) -> Vec<(String, u64)> {
        let region = if in_selection { self.state.selection } else { None };
        let counts = self.world.histogram(region);
        let mut ids: Vec<(StateId, u64)> = counts.into_iter().collect();
        ids.sort_unstable();
        let mut by_block: Vec<(String, u64)> = Vec::new();
        for (id, n) in ids {
            let s = state_of(id);
            if s.def.is_some() && !exists_in(&s.block, &self.state.target) {
                match by_block.iter_mut().find(|(b, _)| *b == s.block) {
                    Some(entry) => entry.1 += n,
                    None => by_block.push((s.block.clone(), n)),
                }
            }
        }
        by_block.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        by_block
    }

    /// Builds the file for an export. The error is a message for the user (there is nothing to export, …).
    pub fn build_export(&mut self, format: Format, in_selection: bool, sponge_version: SpongeVersion) -> Result<Export, String> {
        let nothing = || "There are no blocks to export.".to_string();
        let region = if in_selection { self.state.selection } else { self.world.bounds() };
        let region = region.ok_or_else(nothing)?;
        let (mut volume, offset) = Volume::from_world(&self.world, region).trimmed().ok_or_else(nothing)?;
        let target = target_version(&self.state.target);

        // Names the target release knew under another name.
        let mut map: FxHashMap<StateId, StateId> = FxHashMap::default();
        for cell in volume.data.iter_mut() {
            let id = *cell;
            if id == AIR {
                continue;
            }
            *cell = *map.entry(id).or_insert_with(|| {
                let s = state_of(id);
                let name = downgrade_block_name(&s.name, target.data_version);
                if name == s.name {
                    id
                } else {
                    state_id(&name, &s.props)
                }
            });
        }

        let min = [region.min[0] + offset[0] as i32, region.min[1] + offset[1] as i32, region.min[2] + offset[2] as i32];
        let real_box = BlockBox { min, max: [min[0] + volume.sx as i32 - 1, min[1] + volume.sy as i32 - 1, min[2] + volume.sz as i32 - 1] };
        let thumbnail = (format == Format::Axiom).then(|| {
            // The picture shows the build from the side it is being looked at.
            let yaw = self.view.camera.yaw.to_degrees();
            let pitch = self.view.camera.pitch.to_degrees().clamp(15.0, 60.0);
            self.capture(256, Some(real_box), yaw, pitch)
        });
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let doc = &self.state.doc;
        let name = if doc.name.trim().is_empty() { "Untitled build".to_string() } else { doc.name.trim().to_string() };
        let schematic = Schematic {
            name: name.clone(),
            author: doc.author.trim().to_string(),
            description: doc.description.clone(),
            volume,
            created_at: Some(now),
            modified_at: Some(now),
            ..Schematic::default()
        };
        let options = ExportOptions { target: target.clone(), thumbnail, sponge_version, now: Some(now) };
        let bytes = export_schematic(format, &schematic, &options).map_err(|e| e.to_string())?;
        Ok(Export { bytes, file_name: format.file_name(&name) })
    }

    /// Renders the build alone to a PNG, framed from the given angles (in degrees, as Axiom stores them).
    pub fn capture(&mut self, size: usize, region: Option<BlockBox>, yaw_degrees: f64, pitch_degrees: f64) -> Vec<u8> {
        const SUPERSAMPLING: usize = 2;
        let (matrix, eye) = capture_camera(region, yaw_degrees, pitch_degrees);
        let mut canvas = Canvas::new(size * SUPERSAMPLING, size * SUPERSAMPLING);
        let mut translucent: Vec<(f64, [f64; 3], crate::render::mesher::MeshData)> = Vec::new();
        let keys: Vec<u64> = self.world.chunks.keys().copied().collect();
        for key in keys {
            let [cx, cy, cz] = chunk_key_to_pos(key);
            let mesh = self.mesher.mesh_chunk(&self.world, &mut self.bakery, cx, cy, cz, i32::MIN, i32::MAX);
            let offset = [(cx * CHUNK) as f64, (cy * CHUNK) as f64, (cz * CHUNK) as f64];
            if let Some(m) = &mesh.opaque {
                canvas.draw(m, &matrix, offset, &self.bakery.assets, false);
            }
            if let Some(m) = mesh.translucent {
                let half = CHUNK as f64 / 2.0;
                let center = [offset[0] + half, offset[1] + half, offset[2] + half];
                translucent.push((length(sub(center, eye)), offset, m));
            }
        }
        // Glass and water go last, the farthest first.
        translucent.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, offset, m) in &translucent {
            canvas.draw(m, &matrix, *offset, &self.bakery.assets, true);
        }
        encode_png(size as u32, size as u32, &canvas.resolve(SUPERSAMPLING))
    }

    /// The palette picture of a block state as RGBA bytes with plain alpha, `size` pixels square.
    pub fn render_icon(&mut self, id: StateId, size: usize) -> Option<Vec<u8>> {
        render_icon(&mut self.bakery, &mut self.mesher, id, size)
    }

    // ------------------------------------------------------------------ drawing

    /// The next chunk whose mesh is out of date, rebuilt. `None` when everything is up to date.
    pub fn next_chunk_update(&mut self) -> Option<ChunkUpdate> {
        let key = self.world.dirty.swap_remove_index(0)?;
        let [cx, cy, cz] = chunk_key_to_pos(key);
        let mesh = if self.world.chunk(cx, cy, cz).is_some() {
            let m = self.mesher.mesh_chunk(&self.world, &mut self.bakery, cx, cy, cz, self.view.y_min, self.view.y_max);
            (m.opaque.is_some() || m.translucent.is_some()).then_some(m)
        } else {
            None
        };
        self.view.invalidate();
        Some(ChunkUpdate { key, pos: [cx, cy, cz], mesh })
    }

    /// Chunks still waiting to be rebuilt.
    pub fn pending_chunks(&self) -> usize {
        self.world.dirty.len()
    }

    // ------------------------------------------------------------------ autosave

    fn schedule_autosave(&mut self, notes_only: bool) {
        if notes_only {
            self.notes_stale = true;
        }
        self.autosave_at = Some(Instant::now() + AUTOSAVE_DELAY);
    }

    /// Saves the build and where it is being looked at from, if anything changed since the last save.
    pub fn autosave(&mut self) {
        self.autosave_at = None;
        // Mid-move: the lifted blocks are not in the world right now.
        if self.floating.as_ref().is_some_and(|f| f.tx.is_some()) {
            return;
        }
        let revision = self.world.revision;
        let world_changed = self.saved_revision != Some(revision);
        if !world_changed && !self.notes_stale {
            return;
        }
        let bounds = self.world.bounds();
        let origin = bounds.map_or([0, 0, 0], |b| b.min);
        let doc = self.state.doc.clone();
        let bytes: Option<Vec<u8>> = if !world_changed {
            None
        } else {
            match bounds {
                None => Some(Vec::new()),
                Some(b) => {
                    let schematic = Schematic {
                        name: doc.name.clone(),
                        author: doc.author.clone(),
                        description: doc.description.clone(),
                        volume: Volume::from_world(&self.world, b),
                        ..Schematic::default()
                    };
                    let options = ExportOptions::new(&target_versions()[0]);
                    match export_schematic(Format::Litematic, &schematic, &options) {
                        Ok(bytes) => Some(bytes),
                        Err(_) => return,
                    }
                }
            }
        };
        if self.storage.save_autosave(bytes.as_deref(), bounds.is_none(), origin, &doc, &self.view.camera).is_ok() {
            self.saved_revision = Some(revision);
            self.notes_stale = false;
        }
    }

    fn restore_autosave(&mut self) {
        let Some(saved) = self.storage.load_autosave() else { return };
        if !saved.bytes.is_empty() {
            let Ok(schematic) = import_schematic("autosave.litematic", &saved.bytes) else { return };
            let v = &schematic.volume;
            let [ox, oy, oz] = saved.origin;
            let mut i = 0;
            for y in 0..v.sy as i32 {
                for z in 0..v.sz as i32 {
                    for x in 0..v.sx as i32 {
                        let id = v.data[i];
                        if id != AIR {
                            self.world.set(ox + x, oy + y, oz + z, id);
                            if let Some(be) = v.block_entities.get(&i) {
                                self.world.set_block_entity(ox + x, oy + y, oz + z, Some(be.clone()));
                            }
                        }
                        i += 1;
                    }
                }
            }
        }
        if let Some(doc) = saved.doc {
            let d = &mut self.state.doc;
            if let Some(name) = doc.name {
                d.name = name;
            }
            if let Some(author) = doc.author {
                d.author = author;
            }
            if let Some(description) = doc.description {
                d.description = description;
            }
        }
        if let Some(c) = saved.camera {
            if c.distance.is_finite() && c.distance > 0.0 && c.target.iter().all(|v| v.is_finite()) && c.yaw.is_finite() && c.pitch.is_finite() {
                self.view.camera.target = c.target;
                self.view.camera.distance = c.distance.clamp(1.5, 6000.0);
                self.view.set_view(c.yaw, c.pitch);
            }
        }
        self.saved_revision = Some(self.world.revision);
    }

    // ------------------------------------------------------------------ input

    fn refresh_hover(&mut self) {
        if self.last_pointer.is_some() && self.floating.is_none() {
            self.hover_queued = true;
        }
    }

    fn update_hover_info(&mut self, e: &PointerInfo) {
        let next = self.pick(e).map(|hit| {
            let pos = if hit.ground { self.adjacent(&hit) } else { hit.pos() };
            HoverInfo { x: pos[0], y: pos[1], z: pos[2], id: hit.id }
        });
        if next != self.state.hover {
            self.state.hover = next;
            self.mark(changed::HOVER);
        }
    }

    fn tool_down(&mut self, e: &PointerInfo) {
        self.last_pointer = Some(*e);
        if let Some(f) = self.floating.as_ref() {
            let origin = [f.x, f.y, f.z];
            self.float_moved = false;
            if let Some(hit) = self.pick(e) {
                let cell = self.adjacent(&hit);
                self.float_grab = Some([origin[0] - cell[0], origin[1] - cell[1], origin[2] - cell[2]]);
            }
            return;
        }
        if e.alt {
            self.pick_block_at(e);
            return;
        }
        self.with_tool(|t, ed| t.on_down(ed, e));
    }

    fn tool_move(&mut self, e: &PointerInfo, dragging: bool) {
        self.last_pointer = Some(*e);
        if let Some(f) = self.floating.as_ref() {
            let origin = [f.x, f.y, f.z];
            if let (true, Some(grab)) = (dragging, self.float_grab) {
                if let Some(hit) = self.pick(e) {
                    let cell = self.adjacent(&hit);
                    let next = [cell[0] + grab[0], cell[1] + grab[1], cell[2] + grab[2]];
                    if next != origin {
                        self.float_moved = true;
                        self.move_floating(next[0] - origin[0], next[1] - origin[1], next[2] - origin[2]);
                    }
                }
            }
            return;
        }
        if dragging {
            self.with_tool(|t, ed| t.on_drag(ed, e));
        } else {
            self.with_tool(|t, ed| t.on_hover(ed, e));
        }
        self.update_hover_info(e);
    }

    fn tool_up(&mut self, e: &PointerInfo) {
        if let Some(f) = self.floating.as_ref() {
            let (origin, sx, sz) = ([f.x, f.y, f.z], f.volume.sx as i32, f.volume.sz as i32);
            if !self.float_moved {
                // A plain click puts the floating blocks where the pointer is.
                if let Some(hit) = self.pick(e) {
                    let cell = self.adjacent(&hit);
                    self.move_floating(cell[0] - sx / 2 - origin[0], cell[1] - origin[1], cell[2] - sz / 2 - origin[2]);
                }
            }
            self.float_grab = None;
            return;
        }
        self.with_tool(|t, ed| t.on_up(ed, e));
    }

    fn tool_cancel(&mut self) {
        self.float_grab = None;
        if self.floating.is_none() {
            self.with_tool(|t, ed| t.on_cancel(ed));
        }
    }

    /// A mouse button went down in the view.
    pub fn pointer_down(&mut self, button: u32, e: PointerInfo) {
        if self.pointer.mode != PointerMode::None {
            return;
        }
        self.pointer.button = button;
        self.pointer.start = (e.x, e.y);
        self.pointer.last = (e.x, e.y);
        self.pointer.moved = false;
        match button {
            BUTTON_PRIMARY => {
                self.pointer.mode = PointerMode::Tool;
                self.tool_down(&e);
            }
            BUTTON_SECONDARY => self.pointer.mode = if e.shift { PointerMode::Pan } else { PointerMode::Orbit },
            BUTTON_MIDDLE => self.pointer.mode = PointerMode::Pan,
            _ => {}
        }
    }

    /// The pointer moved over the view (with or without a button down).
    pub fn pointer_move(&mut self, e: PointerInfo) {
        let dx = e.x - self.pointer.last.0;
        let dy = e.y - self.pointer.last.1;
        self.pointer.last = (e.x, e.y);
        if self.pointer.mode == PointerMode::None {
            self.tool_move(&e, false);
            return;
        }
        if !self.pointer.moved && (e.x - self.pointer.start.0).hypot(e.y - self.pointer.start.1) > 4.0 {
            self.pointer.moved = true;
        }
        match self.pointer.mode {
            PointerMode::Tool => self.tool_move(&e, true),
            PointerMode::Orbit => {
                if self.pointer.moved {
                    self.view.orbit(-dx * 0.0055, dy * 0.0055);
                }
            }
            PointerMode::Pan => {
                if self.pointer.moved {
                    self.view.pan(dx, dy);
                }
            }
            PointerMode::None => {}
        }
    }

    /// A mouse button was let go.
    pub fn pointer_up(&mut self, button: u32, e: PointerInfo) {
        if self.pointer.mode == PointerMode::None || button != self.pointer.button {
            return;
        }
        let was = self.pointer.mode;
        self.pointer.mode = PointerMode::None;
        if was == PointerMode::Tool {
            self.tool_up(&e);
        } else if !self.pointer.moved {
            if button == BUTTON_SECONDARY {
                if self.floating.is_none() {
                    self.with_tool(|t, ed| t.on_secondary(ed, &e));
                }
            } else if button == BUTTON_MIDDLE {
                self.pick_block_at(&e);
            }
        }
    }

    /// The drag was taken away (the window lost the pointer).
    pub fn pointer_cancel(&mut self) {
        if self.pointer.mode == PointerMode::Tool {
            self.tool_cancel();
        }
        self.pointer.mode = PointerMode::None;
    }

    /// The pointer left the view.
    pub fn pointer_leave(&mut self) {
        if self.pointer.mode != PointerMode::None {
            return;
        }
        self.last_pointer = None;
        if self.floating.is_none() {
            self.set_hover(None, true);
            if !self.tool_busy() {
                self.set_ghost(None, [0, 0, 0]);
                self.view.set_preview_box(None);
            }
        }
        if self.state.hover.is_some() {
            self.state.hover = None;
            self.mark(changed::HOVER);
        }
    }

    /// The wheel turned by `delta` pixels (about 100 for one notch; positive scrolls down, which zooms out).
    pub fn scroll(&mut self, delta: f64, e: PointerInfo) {
        let used = if self.floating.is_some() { false } else { self.with_tool(|t, ed| t.on_wheel(ed, delta, &e)) };
        if used {
            return;
        }
        let toward = self.pick(&e).map(|hit| hit.point);
        self.view.zoom((delta.clamp(-240.0, 240.0) * 0.0016).exp(), toward);
        self.refresh_hover();
    }

    /// Work that waits for the next frame: call once per frame, before drawing.
    pub fn tick(&mut self, now: Instant) {
        let dt = self.last_tick.map_or(1.0 / 60.0, |last| now.saturating_duration_since(last).as_secs_f64().min(0.1));
        self.last_tick = Some(now);

        if self.hover_queued {
            self.hover_queued = false;
            if let (Some(pointer), true) = (self.last_pointer, self.floating.is_none()) {
                if self.pointer.mode == PointerMode::None {
                    self.with_tool(|t, ed| t.on_hover(ed, &pointer));
                }
            }
        }
        if self.stats_queued {
            self.refresh_stats_now();
        }
        let pending = self.world.dirty.len();
        let shown = self.state.pending_chunks;
        if pending != shown && (pending == 0 || pending.abs_diff(shown) > 8) {
            self.state.pending_chunks = pending;
            self.mark(changed::PENDING);
        }

        if self.held.iter().any(|&h| h) {
            let axis = |plus: usize, minus: usize| (self.held[plus] as i32 - self.held[minus] as i32) as f64;
            let (forward, right, up) = (axis(0, 1), axis(2, 3), axis(4, 5));
            if forward != 0.0 || right != 0.0 || up != 0.0 {
                // The speed is per sixtieth of a second, whatever the screen's refresh rate.
                let step = 0.6 * dt * 60.0;
                self.view.walk(forward * step, right * step, up * step);
            }
        }

        if self.view.camera_changed {
            self.view.camera_changed = false;
            self.schedule_autosave(true);
        }
        if self.autosave_at.is_some_and(|at| now >= at) {
            self.autosave();
        }
    }

    /// Whether the view has to be drawn again without waiting for input (keys held, work pending).
    pub fn wants_frames(&self) -> bool {
        self.view.needs_render || self.hover_queued || self.stats_queued || self.held.iter().any(|&h| h) || !self.world.dirty.is_empty()
    }

    /// The time the next autosave is due, if one is.
    pub fn autosave_due(&self) -> Option<Instant> {
        self.autosave_at
    }

    /// Arrow-key directions turned to match the view: a step along x and z.
    fn view_step(&self, key: Key) -> [i32; 2] {
        let yaw = self.view.camera.yaw;
        let fx = -yaw.sin();
        let fz = -yaw.cos();
        let forward: [i32; 2] = if fx.abs() > fz.abs() { [fx.signum() as i32, 0] } else { [0, fz.signum() as i32] };
        let right = [-forward[1], forward[0]];
        match key {
            Key::ArrowUp => forward,
            Key::ArrowDown => [-forward[0], -forward[1]],
            Key::ArrowRight => right,
            _ => [-right[0], -right[1]],
        }
    }

    /// A key went down while the view (not a text field) had the keyboard. Returns whether the editor used it.
    pub fn key_down(&mut self, key: Key, shift: bool, ctrl: bool) -> bool {
        if ctrl {
            match key {
                Key::Char('z') => {
                    if shift {
                        self.redo()
                    } else {
                        self.undo()
                    }
                }
                Key::Char('y') => self.redo(),
                Key::Char('c') => {
                    self.copy();
                }
                Key::Char('x') => self.cut(),
                Key::Char('v') => self.paste(),
                Key::Char('d') => self.duplicate_selection(),
                Key::Char('a') => self.select_all(),
                Key::Char('e') | Key::Char('s') => self.open_dialog(DialogId::Export),
                Key::Char('o') => self.requests.push(Request::OpenFile),
                _ => return false,
            }
            return true;
        }

        if self.floating.is_some() {
            let mut handled = true;
            match key {
                Key::Enter => self.place_floating(shift),
                Key::Escape => self.cancel_floating(),
                Key::Char('r') => self.rotate_floating(if shift { 3 } else { 1 }),
                Key::Char('m') => self.flip_floating(if shift { Axis::Z } else { Axis::X }),
                Key::PageUp => self.move_floating(0, 1, 0),
                Key::PageDown => self.move_floating(0, -1, 0),
                k if k.is_arrow() => {
                    if shift && matches!(k, Key::ArrowUp | Key::ArrowDown) {
                        self.move_floating(0, if k == Key::ArrowUp { 1 } else { -1 }, 0);
                    } else {
                        let [dx, dz] = self.view_step(k);
                        self.move_floating(dx, 0, dz);
                    }
                }
                _ => handled = false,
            }
            if handled {
                return true;
            }
        }

        if let Key::Char(c) = key {
            if !shift {
                if let Some(tool) = ToolId::from_key(c) {
                    self.set_tool(tool);
                    return true;
                }
            }
            if ('1'..='9').contains(&c) {
                self.set_slot(c as usize - '1' as usize);
                return true;
            }
            if let Some(i) = HELD_KEYS.iter().position(|&k| k == c) {
                self.held[i] = true;
                self.view.invalidate();
                return true;
            }
        }

        let has_selection = self.state.selection.is_some();
        match key {
            Key::Delete | Key::Backspace => self.delete_selection(),
            Key::Escape => self.set_selection(None),
            Key::Char('f') => self.focus(),
            Key::Char('r') if has_selection => self.transform_selection(if shift { Transform::CounterClockwise } else { Transform::Clockwise }),
            Key::Char('m') if has_selection => self.transform_selection(if shift { Transform::FlipZ } else { Transform::FlipX }),
            Key::PageUp => self.step_layer(1),
            Key::PageDown => self.step_layer(-1),
            Key::Char('[') => self.update_options(|o| o.brush_size = (o.brush_size - 1).max(1)),
            Key::Char(']') => self.update_options(|o| o.brush_size = (o.brush_size + 1).min(32)),
            Key::Char('?') => self.open_dialog(DialogId::Shortcuts),
            k if k.is_arrow() && has_selection => {
                if shift && matches!(k, Key::ArrowUp | Key::ArrowDown) {
                    self.nudge_selection(0, if k == Key::ArrowUp { 1 } else { -1 }, 0);
                } else {
                    let [dx, dz] = self.view_step(k);
                    self.nudge_selection(dx, 0, dz);
                }
            }
            _ => return false,
        }
        true
    }

    /// A key was let go.
    pub fn key_up(&mut self, key: Key) {
        if let Key::Char(c) = key {
            if let Some(i) = HELD_KEYS.iter().position(|&k| k == c) {
                self.held[i] = false;
            }
        }
    }

    /// The window lost the keyboard: no key counts as held any more.
    pub fn release_keys(&mut self) {
        self.held = [false; 6];
    }

    /// The largest box tools preview as real blocks; beyond it only an outline is shown.
    pub fn can_ghost(&self, region: &BlockBox) -> bool {
        region.volume() <= MAX_GHOST_CELLS
    }
}
