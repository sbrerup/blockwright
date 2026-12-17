//! A walk through the editor without a window: builds with the pointer and the keyboard as the
//! window would pass them on, exports every format and reads the files back, and checks that
//! the build and the settings survive a restart.
//!
//! Blocks are drawn with the game's models when the folder `BLOCKWRIGHT_ASSETS_DIR` names holds
//! them (the four files of `asset_files`), and as plain shapes otherwise.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use blockwright_core::blocks::{block_id, data_version_id, parse_state, state_id, state_of, target_version, StateId, AIR};
use blockwright_core::editor::state::{BrushMode, DialogId, Doc, FillMode, HoverInfo, Key, Layers, Mirror, PointerInfo, ToastKind, ToolId, ToolOptions};
use blockwright_core::editor::storage::Storage;
use blockwright_core::editor::{Editor, ImportMode, Request, Transform, BUTTON_MIDDLE, BUTTON_PRIMARY, BUTTON_SECONDARY};
use blockwright_core::formats::{import_schematic, Format, SpongeVersion};
use blockwright_core::renames::downgrade_block_name;
use blockwright_core::render::assets::Assets;
use blockwright_core::render::camera::transform;
use blockwright_core::shapes::{brush, BrushShape, ShapeFill, ShapeKind};
use blockwright_core::volume::Volume;
use blockwright_core::world::BlockBox;

const WIDTH: f64 = 1200.0;
const HEIGHT: f64 = 800.0;

// ---------------------------------------------------------------------------- helpers

fn assets() -> Assets {
    match std::env::var_os("BLOCKWRIGHT_ASSETS_DIR").map(PathBuf::from) {
        Some(dir) if dir.join("atlas.png").exists() => Assets::load_dir(&dir, data_version_id()).expect("the assets folder holds readable files"),
        _ => Assets::fallback(),
    }
}

fn editor_with(storage: Storage) -> Editor {
    let mut ed = Editor::new(assets(), storage);
    ed.view.resize(WIDTH, HEIGHT);
    ed
}

/// An editor that keeps nothing, looking north from above.
fn editor() -> Editor {
    let mut ed = editor_with(Storage::none());
    ed.view.set_view(0.3, 0.7);
    ed
}

/// A folder of its own for one test, removed afterwards.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("blockwright-walkthrough-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temporary folder can be made");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Where a point of the world is in the view.
fn screen_of(ed: &Editor, p: [f64; 3]) -> (f64, f64) {
    let m = ed.view.camera.view_projection(ed.view.aspect());
    let c = transform(&m, p);
    assert!(c[3] > 0.0, "{p:?} is in front of the camera");
    let (x, y) = ((c[0] / c[3] + 1.0) / 2.0 * ed.view.width, (1.0 - c[1] / c[3]) / 2.0 * ed.view.height);
    assert!((0.0..=ed.view.width).contains(&x) && (0.0..=ed.view.height).contains(&y), "{p:?} is inside the view (at {x:.0}, {y:.0})");
    (x, y)
}

fn at(ed: &Editor, p: [f64; 3]) -> PointerInfo {
    let (x, y) = screen_of(ed, p);
    PointerInfo::at(x, y)
}

/// The middle of a square of the ground grid.
fn ground(x: i32, z: i32) -> [f64; 3] {
    [x as f64 + 0.5, 0.0, z as f64 + 0.5]
}

/// The middle of the upper side of a block.
fn top(c: [i32; 3]) -> [f64; 3] {
    [c[0] as f64 + 0.5, c[1] as f64 + 1.0, c[2] as f64 + 0.5]
}

/// What happens between two frames: the editor's deferred work, and the chunk meshes.
fn frame(ed: &mut Editor) {
    ed.tick(Instant::now());
    while ed.next_chunk_update().is_some() {}
    assert_eq!(ed.pending_chunks(), 0);
}

fn press(ed: &mut Editor, button: u32, e: PointerInfo) {
    ed.pointer_move(e);
    ed.pointer_down(button, e);
    ed.pointer_up(button, e);
    frame(ed);
}

fn click(ed: &mut Editor, p: [f64; 3]) {
    let e = at(ed, p);
    press(ed, BUTTON_PRIMARY, e);
}

/// Moves the pointer in small steps, as a hand does.
fn glide(ed: &mut Editor, from: PointerInfo, to: PointerInfo) {
    const STEPS: usize = 60;
    for i in 1..=STEPS {
        let t = i as f64 / STEPS as f64;
        ed.pointer_move(PointerInfo { x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t, ..to });
    }
}

fn drag(ed: &mut Editor, from: [f64; 3], to: [f64; 3]) {
    let (a, b) = (at(ed, from), at(ed, to));
    ed.pointer_move(a);
    ed.pointer_down(BUTTON_PRIMARY, a);
    glide(ed, a, b);
    ed.pointer_up(BUTTON_PRIMARY, b);
    frame(ed);
}

fn key(ed: &mut Editor, key: Key) -> bool {
    let used = ed.key_down(key, false, false);
    ed.key_up(key);
    frame(ed);
    used
}

fn ctrl(ed: &mut Editor, c: char) {
    assert!(ed.key_down(Key::Char(c), false, true), "Ctrl+{c} is a shortcut");
    ed.key_up(Key::Char(c));
    frame(ed);
}

fn hold(ed: &mut Editor, block: &str) {
    ed.set_current_block(parse_state(block));
}

fn get(ed: &Editor, c: [i32; 3]) -> StateId {
    ed.world.get(c[0], c[1], c[2])
}

/// The block at a cell in its text form, such as "minecraft:oak_stairs[facing=north,…]".
fn name_at(ed: &Editor, c: [i32; 3]) -> &'static str {
    &state_of(get(ed, c)).key
}

fn block_at(ed: &Editor, c: [i32; 3]) -> &'static str {
    &state_of(get(ed, c)).block
}

/// Every block of the build as "x,y,z state", sorted.
fn blocks(ed: &Editor) -> Vec<String> {
    let mut out = Vec::new();
    ed.world.for_each(|x, y, z, id| out.push(format!("{x},{y},{z} {}", state_of(id).key)));
    out.sort();
    out
}

fn count_of(ed: &Editor, block: &str) -> usize {
    let mut n = 0;
    ed.world.for_each(|_, _, _, id| n += (state_of(id).block == block) as usize);
    n
}

fn whole(ed: &Editor) -> Volume {
    Volume::from_world(&ed.world, ed.world.bounds().expect("the build has blocks"))
}

fn toasts(ed: &mut Editor) -> Vec<String> {
    ed.take_toasts().into_iter().map(|t| t.text).collect()
}

/// A 3 × 3 floor around the middle of the grid, drawn with the shape tool.
fn floor(ed: &mut Editor, block: &str) {
    ed.set_tool(ToolId::Shape);
    hold(ed, block);
    drag(ed, ground(-1, -1), ground(1, 1));
    assert_eq!(ed.world.count(), 9);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([-1, 0, -1], [1, 0, 1])));
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// ---------------------------------------------------------------------------- building

#[test]
fn clicks_place_blocks_and_undo_takes_them_back() {
    let mut ed = editor();
    assert!(key(&mut ed, Key::Char('b')));
    assert_eq!(ed.state.tool, ToolId::Place);
    hold(&mut ed, "stone");

    // Before the click the block is shown where it would go.
    let e = at(&ed, ground(0, 0));
    ed.pointer_move(e);
    assert_eq!(ed.view.ghost.as_ref().map(|g| g.pos), Some([0, 0, 0]));
    assert_eq!(ed.state.hover, Some(HoverInfo { x: 0, y: 0, z: 0, id: AIR }));

    click(&mut ed, ground(0, 0));
    assert_eq!(name_at(&ed, [0, 0, 0]), "minecraft:stone");
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(name_at(&ed, [0, 1, 0]), "minecraft:stone");
    assert_eq!(ed.world.count(), 2);
    assert_eq!(ed.world.bounds().map(|b| b.size()), Some([1, 2, 1]));
    assert_eq!((ed.state.stats.blocks, ed.state.stats.size), (2, Some([1, 2, 1])), "the status bar follows on the next frame");
    assert!(ed.state.history.can_undo && !ed.state.history.can_redo);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Place blocks"));

    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), 1);
    assert_eq!(get(&ed, [0, 1, 0]), AIR);
    assert!(ed.state.history.can_redo);
    ctrl(&mut ed, 'y');
    assert_eq!(ed.world.count(), 2);
    ctrl(&mut ed, 'z');
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), 0);
    assert!(!ed.state.history.can_undo);
    assert!(ed.key_down(Key::Char('z'), true, true), "Ctrl+Shift+Z redoes");
    assert!(ed.key_down(Key::Char('z'), true, true));
    assert_eq!(ed.world.count(), 2);
    assert_eq!(ed.state.stats.blocks, 0, "the count on screen waits for the frame");
    frame(&mut ed);
    assert_eq!(ed.state.stats.blocks, 2);

    // A right click takes a block away again.
    let e = at(&ed, top([0, 1, 0]));
    press(&mut ed, BUTTON_SECONDARY, e);
    assert_eq!(ed.world.count(), 1);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Erase block"));
}

#[test]
fn stairs_turn_with_the_view_and_fences_join_up() {
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "oak_stairs");

    // Looking north, stairs climb away from the viewer.
    click(&mut ed, ground(0, 0));
    assert!(name_at(&ed, [0, 0, 0]).starts_with("minecraft:oak_stairs[facing=north,half=bottom"), "{}", name_at(&ed, [0, 0, 0]));

    // Against the upper half of a block's side they hang upside down.
    hold(&mut ed, "stone");
    click(&mut ed, ground(4, 0));
    hold(&mut ed, "oak_stairs");
    click(&mut ed, [4.5, 0.75, 1.0]);
    assert!(name_at(&ed, [4, 0, 1]).starts_with("minecraft:oak_stairs[facing=north,half=top"), "{}", name_at(&ed, [4, 0, 1]));

    // Looking west they face west; without auto-orient they stay as they are in the hotbar.
    ed.view.set_view(1.8, 0.7);
    click(&mut ed, ground(-4, 0));
    assert!(name_at(&ed, [-4, 0, 0]).starts_with("minecraft:oak_stairs[facing=west,half=bottom"), "{}", name_at(&ed, [-4, 0, 0]));
    ed.update_options(|o| o.auto_orient = false);
    click(&mut ed, ground(-4, 3));
    assert_eq!(get(&ed, [-4, 0, 3]), block_id("oak_stairs"));
    ed.update_options(|o| o.auto_orient = true);

    // From the corner the web client's walkthrough looks from, either of the two is right.
    ed.view.set_view(std::f64::consts::FRAC_PI_4, 0.7);
    click(&mut ed, ground(-6, -6));
    let s = state_of(get(&ed, [-6, 0, -6]));
    assert!(matches!(s.prop("facing"), Some("north" | "west")) && s.is("half", "bottom"), "{}", s.key);

    // A row of fences dragged along the ground.
    ed.view.set_view(0.3, 0.7);
    hold(&mut ed, "oak_fence");
    let before = ed.world.count();
    drag(&mut ed, ground(-3, 5), ground(2, 5));
    assert_eq!(ed.world.count(), before + 6);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Place blocks"));
    for x in -3..=2 {
        let s = state_of(get(&ed, [x, 0, 5]));
        assert_eq!(s.block, "oak_fence");
        assert_eq!(s.is("west", "true"), x > -3, "{x}: {}", s.key);
        assert_eq!(s.is("east", "true"), x < 2, "{x}: {}", s.key);
        assert!(s.is("north", "false") && s.is("south", "false"), "{x}: {}", s.key);
    }
    // One undo takes the whole row, joins included.
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), before);

    // Without auto-connect the fences stand alone.
    ed.update_options(|o| o.auto_connect = false);
    drag(&mut ed, ground(-3, 5), ground(2, 5));
    assert!((-3..=2).all(|x| get(&ed, [x, 0, 5]) == block_id("oak_fence")));
}

#[test]
fn the_shape_tool_draws_a_box_with_a_height_from_the_wheel() {
    let mut ed = editor();
    assert!(key(&mut ed, Key::Char('u')));
    assert_eq!(ed.state.tool, ToolId::Shape);
    hold(&mut ed, "bricks");

    let (a, b) = (at(&ed, ground(-6, -4)), at(&ed, ground(-2, -2)));
    ed.pointer_move(a);
    ed.pointer_down(BUTTON_PRIMARY, a);
    glide(&mut ed, a, b);
    assert_eq!(ed.state.hint, "5 × 1 × 3 · wheel changes the height");
    let distance = ed.view.camera.distance;
    ed.scroll(-100.0, b);
    ed.scroll(-100.0, b);
    assert_eq!(ed.view.camera.distance, distance, "the wheel belongs to the tool while it draws");
    assert_eq!(ed.state.hint, "5 × 3 × 3 · wheel changes the height");
    assert_eq!(ed.view.preview_box, Some(BlockBox::new([-6, 0, -4], [-2, 2, -2])));
    assert_eq!(ed.view.ghost.as_ref().map(|g| (g.pos, g.size)), Some(([-6, 0, -4], [5, 3, 3])));
    assert_eq!(ed.world.count(), 0, "nothing is placed before the button is let go");
    ed.pointer_up(BUTTON_PRIMARY, b);
    frame(&mut ed);

    assert_eq!(ed.world.count(), 45);
    assert_eq!(count_of(&ed, "bricks"), 45);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([-6, 0, -4], [-2, 2, -2])));
    assert_eq!(ed.state.hint, "");
    assert!(ed.view.ghost.is_none() && ed.view.preview_box.is_none());
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Box"));

    // Outside a drag the wheel zooms.
    ed.scroll(100.0, b);
    assert!(ed.view.camera.distance > distance);

    // A hollow box, from the middle outwards, with Ctrl carving it out of what is there.
    ed.update_options(|o| {
        o.shape_fill = ShapeFill::Hollow;
        o.shape_centered = true;
    });
    ctrl(&mut ed, 'z');
    drag(&mut ed, ground(4, 0), ground(6, 2));
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([2, 0, -2], [6, 0, 2])));
    assert_eq!(ed.world.count(), 25, "a hollow box one block high is all shell");
    ed.update_options(|o| {
        o.shape_fill = ShapeFill::Solid;
        o.shape_centered = false;
        o.shape_kind = ShapeKind::Box;
    });
    let (a, b) = (at(&ed, top([3, 0, -1])), at(&ed, top([5, 0, 1])));
    let carve = |e: PointerInfo| PointerInfo { ctrl: true, ..e };
    ed.pointer_move(carve(a));
    ed.pointer_down(BUTTON_PRIMARY, carve(a));
    glide(&mut ed, carve(a), carve(b));
    ed.scroll(100.0, carve(b));
    assert!(ed.state.hint.ends_with("· carving · wheel changes the height"), "{}", ed.state.hint);
    ed.pointer_up(BUTTON_PRIMARY, carve(b));
    frame(&mut ed);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Carve"));
    assert_eq!(ed.world.count(), 16, "the middle 3 × 3 is carved out");
    assert_eq!(get(&ed, [4, 0, 0]), AIR);
}

#[test]
fn a_copy_is_pasted_turned_and_put_down() {
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");
    drag(&mut ed, ground(0, 0), ground(2, 0));
    hold(&mut ed, "oak_stairs");
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(ed.world.count(), 4);
    let original = blocks(&ed);
    let source = whole(&ed);

    assert!(key(&mut ed, Key::Char('v')));
    assert_eq!(ed.state.tool, ToolId::Select);
    ctrl(&mut ed, 'a');
    assert_eq!(ed.state.selection, Some(BlockBox::new([0, 0, 0], [2, 1, 0])));
    assert_eq!(ed.view.selection, ed.state.selection);
    ctrl(&mut ed, 'c');
    assert!(ed.state.has_clipboard);
    assert!(toasts(&mut ed).contains(&"Copied 4 blocks.".to_string()));

    let e = at(&ed, ground(-6, -6));
    ed.pointer_move(e);
    ctrl(&mut ed, 'v');
    let floating = ed.state.floating.clone().expect("the paste floats until it is put down");
    assert_eq!((floating.label.as_str(), floating.size, floating.pos), ("Paste", [3, 2, 1], [-7, 0, -6]));
    assert_eq!(ed.state.selection, None);
    assert_eq!(ed.world.count(), 4, "floating blocks are not in the build yet");
    assert_eq!(ed.view.ghost.as_ref().map(|g| g.pos), Some([-7, 0, -6]));

    assert!(key(&mut ed, Key::Char('r')));
    assert_eq!(ed.state.floating.as_ref().map(|f| f.size), Some([1, 2, 3]));
    assert!(key(&mut ed, Key::PageUp));
    assert!(key(&mut ed, Key::ArrowUp), "the arrows move the paste along the ground, away from the viewer");
    let pos = ed.state.floating.as_ref().map(|f| f.pos).expect("still floating");
    assert_eq!(pos[1], 1);
    assert!(key(&mut ed, Key::Enter));

    assert!(ed.state.floating.is_none() && ed.view.ghost.is_none());
    assert_eq!(ed.world.count(), 8);
    let region = BlockBox::new(pos, [pos[0], pos[1] + 1, pos[2] + 2]);
    assert_eq!(ed.state.selection, Some(region), "what was put down is selected");
    assert_eq!(Volume::from_world(&ed.world, region).data, source.rotated(1).data);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Paste"));

    ctrl(&mut ed, 'z');
    assert_eq!(blocks(&ed), original, "one undo takes the whole paste away");
    assert!(key(&mut ed, Key::Escape));
    assert_eq!(ed.state.selection, None);

    // Escape drops a paste; so does undo.
    ctrl(&mut ed, 'v');
    assert!(ed.is_floating());
    assert!(key(&mut ed, Key::Escape));
    assert!(!ed.is_floating());
    ctrl(&mut ed, 'v');
    ctrl(&mut ed, 'z');
    assert!(!ed.is_floating());
    assert_eq!(blocks(&ed), original);

    // A click moves the paste under the pointer, a drag carries it along; Shift+Enter stamps it.
    ctrl(&mut ed, 'v');
    click(&mut ed, ground(5, 6));
    assert_eq!(ed.state.floating.as_ref().map(|f| f.pos), Some([4, 0, 6]));
    drag(&mut ed, ground(5, 6), ground(3, 4));
    assert_eq!(ed.state.floating.as_ref().map(|f| f.pos), Some([2, 0, 4]));
    assert!(ed.key_down(Key::Enter, true, false));
    assert!(ed.is_floating(), "the paste stays in hand for the next stamp");
    assert_eq!(ed.world.count(), 8);
    assert!(key(&mut ed, Key::Escape));
    assert_eq!(ed.world.count(), 8);
}

#[test]
fn a_selection_is_moved_cut_duplicated_and_turned() {
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");
    drag(&mut ed, ground(0, 0), ground(2, 0));
    let original = blocks(&ed);

    // Dragging out a selection with the select tool; the wheel makes it taller.
    ed.set_tool(ToolId::Select);
    let (a, b) = (at(&ed, top([0, 0, 0])), at(&ed, top([2, 0, 0])));
    ed.pointer_move(a);
    ed.pointer_down(BUTTON_PRIMARY, a);
    glide(&mut ed, a, b);
    assert_eq!(ed.state.selection, Some(BlockBox::new([0, 0, 0], [2, 0, 0])));
    ed.scroll(-100.0, b);
    assert_eq!(ed.state.selection, Some(BlockBox::new([0, 0, 0], [2, 1, 0])));
    ed.scroll(100.0, b);
    ed.pointer_up(BUTTON_PRIMARY, b);
    frame(&mut ed);
    assert_eq!(ed.state.selection, Some(BlockBox::new([0, 0, 0], [2, 0, 0])));
    assert_eq!(ed.state.hint, "");

    // Moving lifts the blocks out of the build until they are put down.
    ed.move_selection();
    assert_eq!(ed.state.floating.as_ref().map(|f| f.label.as_str()), Some("Move"));
    assert_eq!(ed.world.count(), 0);
    assert!(key(&mut ed, Key::Escape));
    assert_eq!(blocks(&ed), original, "Escape puts them back");

    ctrl(&mut ed, 'a');
    ed.move_selection();
    assert!(key(&mut ed, Key::ArrowUp));
    assert!(key(&mut ed, Key::ArrowUp));
    assert!(key(&mut ed, Key::Enter));
    assert_eq!(ed.world.count(), 3);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([0, 0, -2], [2, 0, -2])));
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Move"));
    ctrl(&mut ed, 'z');
    assert_eq!(blocks(&ed), original, "one undo takes the move back");

    // Duplicate, then turn the selection in place.
    ctrl(&mut ed, 'a');
    ctrl(&mut ed, 'd');
    assert_eq!(ed.state.floating.as_ref().map(|f| f.label.as_str()), Some("Duplicate"));
    assert!(key(&mut ed, Key::PageUp));
    assert!(key(&mut ed, Key::Enter));
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([0, 0, 0], [2, 1, 0])));
    assert_eq!(ed.world.count(), 6);

    ctrl(&mut ed, 'a');
    assert!(key(&mut ed, Key::Char('r')));
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([1, 0, -1], [1, 1, 1])));
    assert_eq!(ed.state.selection, ed.world.bounds());
    ed.transform_selection(Transform::CounterClockwise);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([0, 0, 0], [2, 1, 0])));

    // Arrows nudge the selection; Delete clears what is in it; cut copies first.
    ed.set_selection(Some(BlockBox::new([0, 1, 0], [2, 1, 0])));
    assert!(ed.key_down(Key::ArrowDown, true, false));
    assert_eq!(ed.state.selection, Some(BlockBox::new([0, 0, 0], [2, 0, 0])));
    assert!(ed.key_down(Key::ArrowUp, true, false));
    assert!(key(&mut ed, Key::Delete));
    assert_eq!(blocks(&ed), original);
    ctrl(&mut ed, 'a');
    ctrl(&mut ed, 'x');
    assert_eq!(ed.world.count(), 0);
    assert_eq!(ed.clipboard.as_ref().map(Volume::count), Some(3));

    // Fill, stack, hollow and replace work on the selection.
    hold(&mut ed, "glass");
    ed.set_selection(Some(BlockBox::new([0, 0, 0], [2, 2, 2])));
    ed.fill_selection();
    assert_eq!(count_of(&ed, "glass"), 27);
    ed.hollow_selection();
    assert_eq!(ed.world.count(), 26);
    ed.stack_selection(5, 2, 1);
    assert_eq!(ed.world.count(), 78);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([0, 0, 0], [10, 2, 2])));
    assert_eq!(ed.replace_blocks("glass", "stone", true, true), 26);
    assert_eq!((count_of(&ed, "glass"), count_of(&ed, "stone")), (52, 26));
    assert_eq!(ed.replace_blocks("glass", "air", false, false), 52);
    assert_eq!(ed.world.count(), 26);
}

#[test]
fn erase_brush_line_fill_extrude_and_pick_each_do_their_job() {
    // Line: a row of blocks between where the button went down and where it was let go.
    let mut ed = editor();
    assert!(key(&mut ed, Key::Char('l')));
    hold(&mut ed, "stone");
    let (a, b) = (at(&ed, ground(-5, -6)), at(&ed, ground(1, -6)));
    ed.pointer_move(a);
    ed.pointer_down(BUTTON_PRIMARY, a);
    glide(&mut ed, a, b);
    assert_eq!(ed.state.hint, "Line of 7 blocks");
    assert_eq!(ed.world.count(), 0);
    ed.pointer_up(BUTTON_PRIMARY, b);
    frame(&mut ed);
    assert_eq!(ed.world.count(), 7);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([-5, 0, -6], [1, 0, -6])));
    assert_eq!((ed.state.history.undo_label.as_deref(), ed.state.hint.as_str()), (Some("Line"), ""));

    // Erase: a click takes one block, a drag a row of them.
    assert!(key(&mut ed, Key::Char('x')));
    click(&mut ed, top([1, 0, -6]));
    assert_eq!(ed.world.count(), 6);
    assert_eq!(get(&ed, [1, 0, -6]), AIR);
    drag(&mut ed, top([-5, 0, -6]), top([-3, 0, -6]));
    assert_eq!(ed.world.count(), 3);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Erase blocks"));
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), 6);

    // Brush: a ball of blocks around the spot, then painted, then rubbed out.
    let mut ed = editor();
    assert!(key(&mut ed, Key::Char('p')));
    hold(&mut ed, "stone");
    assert_eq!((ed.state.options.brush_size, ed.state.options.brush_shape, ed.state.options.brush_mode), (3, BrushShape::Sphere, BrushMode::Add));
    click(&mut ed, ground(5, 5));
    let mut ball = Vec::new();
    brush(BrushShape::Sphere, 5, 0, 5, 3, 1, |x, y, z| ball.push([x, y, z]));
    assert!(ball.len() > 6);
    assert_eq!(ed.world.count(), ball.len());
    assert!(ball.iter().all(|&c| block_at(&ed, c) == "stone"));
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Brush"));

    hold(&mut ed, "bricks");
    ed.update_options(|o| o.brush_mode = BrushMode::Paint);
    click(&mut ed, top([5, 1, 5]));
    assert_eq!(ed.world.count(), ball.len(), "painting adds nothing");
    assert_eq!(block_at(&ed, [5, 1, 5]), "bricks");
    assert_eq!(block_at(&ed, [5, -1, 5]), "stone", "out of the brush's reach");
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Paint"));

    ed.update_options(|o| o.brush_mode = BrushMode::Erase);
    click(&mut ed, top([5, 1, 5]));
    assert_eq!(get(&ed, [5, 1, 5]), AIR);
    assert_eq!(get(&ed, [5, 0, 5]), AIR);
    assert_eq!(block_at(&ed, [5, -1, 5]), "stone");
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Erase with brush"));
    assert!(key(&mut ed, Key::Char(']')));
    assert_eq!(ed.state.options.brush_size, 4);
    assert!(key(&mut ed, Key::Char('[')));
    assert_eq!(ed.state.options.brush_size, 3);

    // Fill: the blocks that touch and are alike; every block of a kind; the empty space of the build.
    let mut ed = editor();
    floor(&mut ed, "stone");
    assert!(key(&mut ed, Key::Char('g')));
    hold(&mut ed, "bricks");
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(count_of(&ed, "bricks"), 9);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Fill"));

    ed.update_options(|o| o.fill_mode = FillMode::All);
    hold(&mut ed, "glass");
    click(&mut ed, top([1, 0, 1]));
    assert_eq!(count_of(&ed, "glass"), 9);
    assert!(toasts(&mut ed).contains(&"Replaced 9 Bricks blocks.".to_string()));

    ed.set_tool(ToolId::Erase);
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(ed.world.count(), 8);
    ed.set_tool(ToolId::Fill);
    ed.update_options(|o| o.fill_mode = FillMode::Air);
    hold(&mut ed, "stone");
    click(&mut ed, top([1, 0, 1]));
    assert_eq!(ed.world.count(), 8, "above the build there is nothing to fill");
    assert!(toasts(&mut ed).contains(&"Click inside the build to fill empty space.".to_string()));
    // Straight from above the ground shows through the hole.
    ed.view.set_view(0.3, 1.45);
    click(&mut ed, ground(0, 0));
    assert_eq!(ed.world.count(), 9);
    assert_eq!(block_at(&ed, [0, 0, 0]), "stone");

    // Extrude: pull a surface out by layers, push it back in.
    let mut ed = editor();
    floor(&mut ed, "stone");
    assert!(key(&mut ed, Key::Char('t')));
    let (a, b) = (at(&ed, top([0, 0, 0])), at(&ed, [0.5, 3.2, 0.5]));
    ed.pointer_move(a);
    ed.pointer_down(BUTTON_PRIMARY, a);
    assert_eq!(ed.state.hint, "9 blocks · drag out to add layers, in to remove");
    glide(&mut ed, a, b);
    assert_eq!(ed.state.hint, "+2 layers");
    assert_eq!(ed.world.count(), 27);
    ed.pointer_up(BUTTON_PRIMARY, b);
    frame(&mut ed);
    assert_eq!(ed.world.bounds(), Some(BlockBox::new([-1, 0, -1], [1, 2, 1])));
    assert_eq!((ed.state.history.undo_label.as_deref(), ed.state.hint.as_str()), (Some("Extrude"), ""));
    drag(&mut ed, top([0, 2, 0]), [0.5, 1.8, 0.5]);
    assert_eq!(ed.world.count(), 18, "pushing in takes the top layer off");
    ctrl(&mut ed, 'z');
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), 9);

    // Pick: the block under the pointer becomes the one in hand; so do Alt+click and the middle button.
    hold(&mut ed, "oak_planks");
    assert!(key(&mut ed, Key::Char('i')));
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(ed.current_block(), block_id("stone"));
    assert!(toasts(&mut ed).contains(&"Picked Stone".to_string()));
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "bricks");
    click(&mut ed, ground(4, 4));
    hold(&mut ed, "oak_planks");
    let e = at(&ed, top([4, 0, 4]));
    press(&mut ed, BUTTON_PRIMARY, PointerInfo { alt: true, ..e });
    assert_eq!(ed.current_block(), block_id("bricks"));
    assert_eq!(ed.world.count(), 10, "Alt+click places nothing");
    let e = at(&ed, top([0, 0, 0]));
    press(&mut ed, BUTTON_MIDDLE, e);
    assert_eq!(ed.current_block(), block_id("stone"));
}

#[test]
fn the_mirror_and_the_layers_shape_what_tools_do() {
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");

    ed.set_mirror(Mirror { x: true, z: false, px: 0.0, pz: 0.0 });
    assert_eq!(ed.view.mirror.x, Some(0.0));
    click(&mut ed, ground(3, 2));
    assert_eq!(ed.world.count(), 2);
    assert_eq!(block_at(&ed, [-4, 0, 2]), "stone");
    ed.set_mirror(Mirror { x: true, z: true, px: 0.0, pz: 0.0 });
    click(&mut ed, ground(5, 4));
    assert_eq!(ed.world.count(), 6);
    assert!([[5, 0, 4], [-6, 0, 4], [5, 0, -5], [-6, 0, -5]].iter().all(|&c| block_at(&ed, c) == "stone"));

    // Mirrored stairs face the other way.
    ed.view.set_view(1.8, 0.7);
    ed.set_mirror(Mirror { x: true, z: false, px: 0.0, pz: 0.0 });
    hold(&mut ed, "oak_stairs");
    click(&mut ed, ground(1, 0));
    assert!(state_of(get(&ed, [1, 0, 0])).is("facing", "west"));
    assert!(state_of(get(&ed, [-2, 0, 0])).is("facing", "east"));
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), 6, "a mirrored edit is one step");
    ed.set_mirror(Mirror::default());
    assert_eq!((ed.view.mirror.x, ed.view.mirror.z), (None, None));
    ed.view.set_view(0.3, 0.7);

    // Layers: only what is shown can be changed.
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");
    click(&mut ed, ground(0, 0));
    toasts(&mut ed);
    assert!(key(&mut ed, Key::PageUp));
    assert_eq!(ed.state.layers, Layers { enabled: true, single: false, y: 0 });
    assert_eq!((ed.view.y_min, ed.view.y_max), (i32::MIN, 0));
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(ed.world.count(), 1);
    assert!(toasts(&mut ed).iter().any(|t| t.contains("hidden layer")));
    assert!(key(&mut ed, Key::PageUp));
    click(&mut ed, top([0, 0, 0]));
    assert_eq!(ed.world.count(), 2);
    assert!(key(&mut ed, Key::PageDown));
    assert_eq!(ed.view.y_max, 0);
    // The hidden block is not in the way: the click goes through it to the ground behind.
    let e = at(&ed, [0.5, 1.5, 0.5]);
    ed.pointer_move(e);
    assert!(ed.state.hover.is_none_or(|h| h.y <= 0), "{:?}", ed.state.hover);
    ed.set_layers(Layers { enabled: false, ..ed.state.layers });
    assert_eq!((ed.view.y_min, ed.view.y_max), (i32::MIN, i32::MAX));
}

#[test]
fn the_pointer_and_the_keyboard_move_the_view() {
    let mut ed = editor();
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");
    click(&mut ed, ground(0, 0));
    let start = ed.view.camera;

    // Right drag turns the view; nothing is erased by it.
    let (a, b) = (PointerInfo::at(600.0, 400.0), PointerInfo::at(700.0, 430.0));
    ed.pointer_down(BUTTON_SECONDARY, a);
    ed.pointer_move(b);
    ed.pointer_up(BUTTON_SECONDARY, b);
    assert!(close(ed.view.camera.yaw, start.yaw - 100.0 * 0.0055) && close(ed.view.camera.pitch, start.pitch + 30.0 * 0.0055));
    assert_eq!(ed.view.camera.target, start.target);
    assert_eq!(ed.world.count(), 1);

    // Shift + right drag and a middle drag slide it.
    let turned = ed.view.camera;
    ed.pointer_down(BUTTON_SECONDARY, PointerInfo { shift: true, ..a });
    ed.pointer_move(PointerInfo { shift: true, ..b });
    ed.pointer_up(BUTTON_SECONDARY, PointerInfo { shift: true, ..b });
    assert!((ed.view.camera.yaw, ed.view.camera.pitch) == (turned.yaw, turned.pitch) && ed.view.camera.target != turned.target);
    let slid = ed.view.camera.target;
    ed.pointer_down(BUTTON_MIDDLE, b);
    ed.pointer_move(a);
    ed.pointer_up(BUTTON_MIDDLE, a);
    assert!(slid.iter().zip(turned.target).all(|(now, was)| !close(*now, was)) || slid != turned.target);
    assert!(ed.view.camera.target.iter().zip(turned.target).all(|(now, was)| (now - was).abs() < 1e-6), "sliding back ends where it began");

    // The wheel zooms, towards what is under the pointer.
    ed.view.camera = start;
    let e = at(&ed, ground(6, 2));
    ed.scroll(100.0, e);
    assert!(close(ed.view.camera.distance, start.distance * (0.16f64).exp()));
    ed.scroll(-100.0, e);
    assert!(close(ed.view.camera.distance, start.distance));
    ed.scroll(-200.0, e);
    assert!(ed.view.camera.distance < start.distance);
    let (x, y) = screen_of(&ed, ground(6, 2));
    assert!((x - e.x).abs() < 1e-6 && (y - e.y).abs() < 1e-6, "the spot under the pointer stays put");

    // W walks forward for as long as it is held.
    ed.view.camera = start;
    let t0 = Instant::now();
    ed.tick(t0);
    assert!(ed.key_down(Key::Char('w'), false, false));
    assert!(ed.wants_frames());
    ed.tick(t0 + Duration::from_millis(50));
    ed.tick(t0 + Duration::from_millis(100));
    let walked = ed.view.camera.target;
    assert!(walked[2] < start.target[2] - 0.5 && walked[0] < start.target[0] && walked[1] == start.target[1], "{walked:?}");
    ed.key_up(Key::Char('w'));
    ed.tick(t0 + Duration::from_millis(150));
    assert_eq!(ed.view.camera.target, walked);
    assert!(ed.key_down(Key::Char('e'), false, false));
    ed.release_keys();
    ed.tick(t0 + Duration::from_millis(200));
    assert_eq!(ed.view.camera.target, walked, "no key counts as held once the window lost the keyboard");

    // F frames the build.
    assert!(key(&mut ed, Key::Char('f')));
    assert_eq!(ed.view.camera.target, [0.5, 0.5, 0.5]);

    // Keys for tools and hotbar slots, and the requests meant for the window.
    for tool in ToolId::ALL {
        assert!(key(&mut ed, Key::Char(tool.key())));
        assert_eq!(ed.state.tool, tool);
    }
    assert!(key(&mut ed, Key::Char('5')));
    assert_eq!(ed.state.slot, 4);
    ed.take_requests();
    ctrl(&mut ed, 'e');
    ctrl(&mut ed, 'o');
    assert!(key(&mut ed, Key::Char('?')));
    assert_eq!(ed.take_requests(), vec![Request::Dialog(DialogId::Export), Request::OpenFile, Request::Dialog(DialogId::Shortcuts)]);
    assert!(!ed.key_down(Key::Char('k'), false, false), "a key the editor has no use for is left to the window");

    // Leaving the view hides what follows the pointer.
    ed.view.camera = start;
    ed.set_tool(ToolId::Place);
    let e = at(&ed, ground(3, 3));
    ed.pointer_move(e);
    assert!(ed.view.ghost.is_some() && ed.state.hover.is_some());
    ed.pointer_leave();
    assert!(ed.view.ghost.is_none() && ed.state.hover.is_none() && ed.view.hover.is_none());
}

// ---------------------------------------------------------------------------- files

/// A small build with blocks that had other names in older releases.
fn sample(ed: &mut Editor) {
    ed.set_tool(ToolId::Place);
    hold(ed, "stone");
    click(ed, ground(0, 0));
    click(ed, top([0, 0, 0]));
    hold(ed, "oak_stairs");
    click(ed, ground(-3, 0));
    hold(ed, "oak_fence");
    drag(ed, ground(-3, 3), ground(2, 3));
    for (x, block) in [(-4, "short_grass"), (-2, "iron_chain"), (0, "dirt_path"), (2, "oak_log"), (4, "cherry_planks"), (6, "glass")] {
        hold(ed, block);
        click(ed, ground(x, -3));
        assert_eq!(block_at(ed, [x, 0, -3]), block);
    }
    ed.set_tool(ToolId::Shape);
    hold(ed, "bricks");
    drag(ed, ground(4, 0), ground(6, 1));
    ed.set_doc(Doc { name: "Walk through: test".to_string(), author: "Tester".to_string(), description: "A build made by the walkthrough test.".to_string() });
}

#[test]
fn every_format_reads_back_to_the_same_blocks() {
    let mut ed = editor();
    assert_eq!(ed.build_export(Format::Litematic, false, SpongeVersion::default()).err().as_deref(), Some("There are no blocks to export."));
    sample(&mut ed);
    let want = whole(&ed);
    assert_eq!((want.size(), want.count()), ([11, 2, 7], 21));

    for target in ["26.4", "26.3", "1.21.4", "1.18.2"] {
        ed.set_target(target);
        assert_eq!(ed.state.target, target);
        let data_version = target_version(target).data_version;
        // The names the blocks go by in that release.
        let named: Vec<StateId> = want
            .data
            .iter()
            .map(|&id| {
                let s = state_of(id);
                if id == AIR {
                    AIR
                } else {
                    state_id(&downgrade_block_name(&s.name, data_version), &s.props)
                }
            })
            .collect();
        assert_eq!(named != want.data, target != "26.4" && target != "26.3", "{target}: older releases have other names for some blocks");

        for format in Format::ALL {
            let versions: &[SpongeVersion] = if format == Format::Sponge { &[SpongeVersion::V3, SpongeVersion::V2] } else { &[SpongeVersion::V3] };
            for &sponge_version in versions {
                let what = format!("{} for {target}", format.label());
                let export = ed.build_export(format, false, sponge_version).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(export.file_name, format!("Walk_through_test{}", format.extension()));

                let back = import_schematic(&export.file_name, &export.bytes).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(back.volume.size(), want.size(), "{what}");
                let different: Vec<String> = (0..named.len())
                    .filter(|&i| back.volume.data[i] != named[i])
                    .map(|i| format!("{} instead of {}", state_of(back.volume.data[i]).key, state_of(named[i]).key))
                    .collect();
                assert!(different.is_empty(), "{what}: {different:?}");

                // Opened in an editor, the blocks have today's names again.
                let mut other = editor();
                toasts(&mut other); // Without the game's textures there is a note about that first.
                other.import_file(&export.file_name, &export.bytes, None);
                assert!(other.take_requests().is_empty(), "{what}: an empty editor opens the file without asking");
                assert_eq!(other.world.bounds(), Some(BlockBox::new([0, 0, 0], [10, 1, 6])), "{what}");
                assert_eq!(whole(&other).data, want.data, "{what}");
                assert!(!other.state.history.can_undo);
                if format != Format::Structure {
                    assert_eq!(other.state.doc.name, "Walk through: test", "{what}");
                }
                let loaded = toasts(&mut other);
                assert_eq!(loaded, ["Loaded 21 blocks (11 × 2 × 7)."], "{what}");
            }
        }
    }

    // What the target release does not have is named before exporting.
    ed.set_target("1.18.2");
    // Blocks it only knew under another name are not missing: they are exported under that name.
    assert_eq!(ed.missing_in_target(false), vec![("cherry_planks".to_string(), 1)]);
    ed.set_target("26.4");
    assert!(ed.missing_in_target(false).is_empty());

    // Only the selection.
    ed.set_selection(Some(BlockBox::new([3, 0, -1], [8, 5, 2])));
    let export = ed.build_export(Format::Litematic, true, SpongeVersion::default()).expect("the selection has blocks");
    let back = import_schematic(&export.file_name, &export.bytes).expect("the file reads back");
    assert_eq!(back.volume.size(), [3, 1, 2], "the empty part of the selection is left out");
    assert_eq!(back.volume.count(), 6);
    ed.set_selection(Some(BlockBox::new([20, 0, 20], [22, 0, 22])));
    assert!(ed.build_export(Format::Litematic, true, SpongeVersion::default()).is_err());
}

#[test]
fn a_file_is_opened_or_inserted_into_the_build() {
    let mut ed = editor();
    sample(&mut ed);
    let export = ed.build_export(Format::Sponge, false, SpongeVersion::default()).expect("there are blocks");
    let before = ed.world.count();

    // With a build open the editor asks first.
    toasts(&mut ed);
    ed.take_requests();
    ed.import_file(&export.file_name, &export.bytes, None);
    assert_eq!(ed.take_requests(), vec![Request::Dialog(DialogId::Import)]);
    assert!(ed.pending_import.is_some());
    assert_eq!(ed.world.count(), before);

    // Inserted, it floats until it is put down, and can be undone.
    let e = at(&ed, ground(0, 8));
    ed.pointer_move(e);
    ed.load_pending_import(ImportMode::Insert);
    assert!(ed.pending_import.is_none());
    let floating = ed.state.floating.clone().expect("the file's blocks float");
    assert_eq!((floating.label.as_str(), floating.size, floating.pos), ("Insert", [11, 2, 7], [-5, 0, 5]));
    assert!(key(&mut ed, Key::Enter));
    assert_eq!(ed.world.count(), before * 2);
    assert_eq!(ed.state.history.undo_label.as_deref(), Some("Insert"));
    ctrl(&mut ed, 'z');
    assert_eq!(ed.world.count(), before);

    // Opened, it takes the build's place.
    ed.set_doc(Doc { name: "Something else".to_string(), ..ed.state.doc.clone() });
    ed.import_file(&export.file_name, &export.bytes, Some(ImportMode::Replace));
    assert_eq!(ed.world.count(), before);
    assert_eq!(ed.world.bounds().map(|b| b.min), Some([0, 0, 0]));
    assert_eq!(ed.state.doc.name, "Walk through: test");
    assert!(!ed.state.history.can_undo, "a file that was opened starts a new history");

    // A file that is no schematic changes nothing and says so.
    toasts(&mut ed);
    ed.import_file("notes.txt", b"not a schematic", None);
    assert_eq!(ed.world.count(), before);
    let said = ed.take_toasts();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].kind, ToastKind::Error);
    assert!(ed.take_requests().is_empty());

    // A new build starts empty, with the author kept.
    ed.new_document();
    assert_eq!(ed.world.count(), 0);
    assert_eq!(ed.state.doc, Doc { author: "Tester".to_string(), ..Doc::default() });
    assert!(!ed.state.history.can_undo);
}

// ---------------------------------------------------------------------------- between runs

#[test]
fn the_build_is_saved_by_itself_and_restored_at_the_next_start() {
    let dir = TempDir::new("autosave");
    let storage = || Storage::in_dir(dir.path());
    let build_file = dir.path().join("data/autosave.litematic");
    let notes_file = dir.path().join("data/autosave.json");

    let mut ed = editor_with(storage());
    ed.view.set_view(0.3, 0.7);
    assert_eq!(ed.world.count(), 0, "nothing was saved yet");
    sample(&mut ed);
    ed.pointer_down(BUTTON_SECONDARY, PointerInfo::at(600.0, 400.0));
    ed.pointer_move(PointerInfo::at(640.0, 380.0));
    ed.pointer_up(BUTTON_SECONDARY, PointerInfo::at(640.0, 380.0));
    ed.scroll(-100.0, PointerInfo::at(600.0, 400.0));
    frame(&mut ed);

    // The save waits until the editing has paused.
    let due = ed.autosave_due().expect("a save is due after an edit");
    assert!(due > Instant::now());
    assert!(!build_file.exists() && !notes_file.exists());
    ed.tick(due + Duration::from_millis(1));
    assert!(ed.autosave_due().is_none());
    assert!(build_file.exists() && notes_file.exists());

    let restored = editor_with(storage());
    assert_eq!(blocks(&restored), blocks(&ed));
    assert_eq!(restored.state.doc, ed.state.doc);
    let (a, b) = (restored.view.camera, ed.view.camera);
    assert!(
        close(a.yaw, b.yaw) && close(a.pitch, b.pitch) && close(a.distance, b.distance) && a.target.iter().zip(b.target).all(|(x, y)| close(*x, y)),
        "{a:?} / {b:?}"
    );
    assert!(!restored.state.history.can_undo);
    assert_eq!(restored.state.stats.blocks, ed.world.count());
    assert!(restored.autosave_due().is_none(), "restoring is not a change to save");
    drop(restored);

    // When only the view or the name changes, the build file is left alone.
    let inode = fs::metadata(&build_file).expect("the build file is there").ino();
    ed.set_doc(Doc { name: "Renamed".to_string(), ..ed.state.doc.clone() });
    ed.view.orbit(0.4, 0.0);
    frame(&mut ed);
    let due = ed.autosave_due().expect("a save is due after the view moved");
    ed.tick(due + Duration::from_millis(1));
    assert_eq!(fs::metadata(&build_file).expect("the build file is there").ino(), inode);
    let restored = editor_with(storage());
    assert_eq!(restored.state.doc.name, "Renamed");
    assert!(close(restored.view.camera.yaw, ed.view.camera.yaw));
    assert_eq!(blocks(&restored), blocks(&ed));
    drop(restored);

    // An edit rewrites it.
    ed.set_tool(ToolId::Place);
    hold(&mut ed, "stone");
    ed.view.set_view(0.3, 0.7);
    ed.view.focus(None);
    click(&mut ed, ground(-6, -6));
    ed.autosave();
    assert_ne!(fs::metadata(&build_file).expect("the build file is there").ino(), inode);
    assert_eq!(blocks(&editor_with(storage())), blocks(&ed));

    // Blocks lifted for a move are not in the build for a moment; that moment is not saved.
    let all = blocks(&ed);
    ctrl(&mut ed, 'a');
    ed.move_selection();
    assert_eq!(ed.world.count(), 0);
    ed.autosave();
    assert_eq!(blocks(&editor_with(storage())), all);
    assert!(key(&mut ed, Key::Enter));
    ed.autosave();
    assert_eq!(blocks(&editor_with(storage())), all);

    // An empty build is restored as an empty build.
    ed.new_document();
    ed.autosave();
    assert!(!build_file.exists());
    let restored = editor_with(storage());
    assert_eq!(restored.world.count(), 0);
    assert_eq!(restored.state.doc.name, "Untitled build");

    // Without folders to write to, nothing is kept and nothing fails.
    let mut ed = editor_with(Storage::none());
    hold(&mut ed, "stone");
    click(&mut ed, ground(0, 0));
    ed.autosave();
    assert_eq!(editor_with(Storage::none()).world.count(), 0);
}

#[test]
fn settings_are_kept_between_runs() {
    let dir = TempDir::new("settings");
    let storage = || Storage::in_dir(dir.path());

    let mut ed = editor_with(storage());
    let names: Vec<&str> = ed.state.hotbar.iter().map(|&id| state_of(id).block.as_str()).collect();
    assert_eq!(names, ["stone", "oak_planks", "stone_bricks", "cobblestone", "oak_log", "glass", "white_concrete", "grass_block", "oak_stairs"]);
    assert_eq!((ed.state.slot, ed.state.target.as_str(), ed.state.grid_visible), (0, "26.3", true));
    assert_eq!(ed.state.options, ToolOptions::default());
    assert!(ed.state.recent.is_empty());

    assert!(key(&mut ed, Key::Char('4')));
    hold(&mut ed, "bricks");
    hold(&mut ed, "oak_stairs[facing=east,half=top]");
    assert!(key(&mut ed, Key::Char('2')));
    hold(&mut ed, "glass");
    assert_eq!(ed.state.slot, 5, "a block that is in the hotbar already is chosen there");
    ed.set_target("1.21.4");
    ed.update_options(|o| {
        o.auto_orient = false;
        o.auto_connect = false;
        o.brush_size = 7;
        o.brush_shape = BrushShape::Diamond;
        o.brush_mode = BrushMode::Paint;
        o.shape_kind = ShapeKind::Cylinder;
        o.shape_fill = ShapeFill::Frame;
        o.shape_centered = true;
        o.fill_mode = FillMode::Air;
        o.extrude_same_block = true;
        o.paste_air = true;
    });
    ed.set_grid_visible(false);
    ed.set_doc(Doc { author: "Tester".to_string(), ..ed.state.doc.clone() });
    let (hotbar, recent, options) = (ed.state.hotbar.clone(), ed.state.recent.clone(), ed.state.options.clone());
    assert_eq!(state_of(hotbar[3]).key, "minecraft:oak_stairs[facing=east,half=top,shape=straight,waterlogged=false]");
    assert_eq!(recent.iter().map(|&id| state_of(id).block.as_str()).collect::<Vec<_>>(), ["glass", "oak_stairs", "bricks"]);
    drop(ed);

    let ed = editor_with(storage());
    assert_eq!(ed.state.hotbar, hotbar);
    assert_eq!(ed.state.slot, 5);
    assert_eq!(ed.state.recent, recent);
    assert_eq!(ed.state.options, options);
    assert_eq!(ed.state.target, "1.21.4");
    assert!(!ed.state.grid_visible && !ed.view.grid_visible);
    assert_eq!(ed.state.doc.author, "Tester");
    drop(ed);

    // A settings file that cannot be read, or names a release the editor does not know, gives the defaults.
    let file = dir.path().join("config/settings.json");
    let text = fs::read_to_string(&file).expect("the settings were written");
    fs::write(&file, text.replace("1.21.4", "0.0.1")).expect("the settings file can be written");
    let ed = editor_with(storage());
    assert_eq!(ed.state.target, "26.3");
    assert_eq!(ed.state.hotbar, hotbar, "the rest of the file still counts");
    drop(ed);
    fs::write(&file, "{ not json").expect("the settings file can be written");
    let ed = editor_with(storage());
    assert_eq!((ed.state.slot, ed.state.target.as_str(), ed.state.grid_visible), (0, "26.3", true));
    assert_eq!(ed.state.options, ToolOptions::default());
}
