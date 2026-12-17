use std::collections::{BTreeMap, HashSet};

use blockwright_core::blocks::{parse_state, state_of, StateId, AIR};
use blockwright_core::connect::{connected_state, is_connectable, ConnectWorld};
use blockwright_core::materials::{material_list, stack_text};
use blockwright_core::placement::{merges_into_double_slab, placement_for, PlacementContext};
use blockwright_core::renames::{downgrade_block_name, upgrade_block_name};
use blockwright_core::shapes::{brush, line, shape, BrushShape, ShapeFill, ShapeKind};
use blockwright_core::world::{BlockBox, World};
use rustc_hash::FxHashMap;

fn s(text: &str) -> StateId {
    parse_state(text)
}

fn key(id: StateId) -> &'static str {
    &state_of(id).key
}

const DOWN: usize = 0;
const UP: usize = 1;
const NORTH: usize = 2;
const SOUTH: usize = 3;
const EAST: usize = 5;

/// Clicking the top of a block while looking north.
const ON_TOP: PlacementContext = PlacementContext { face: UP, hit: [0.5, 1.0, 0.5], look: NORTH, look_nearest: NORTH, yaw: 0.0 };

fn on(face: usize) -> PlacementContext {
    PlacementContext { face, ..ON_TOP }
}

// ---------------------------------------------------------------- placing blocks the way the game does

#[test]
fn lays_logs_along_the_clicked_side() {
    assert_eq!(key(placement_for(s("oak_log"), &ON_TOP).id), key(s("oak_log[axis=y]")));
    assert_eq!(key(placement_for(s("oak_log"), &on(EAST)).id), key(s("oak_log[axis=x]")));
    assert_eq!(key(placement_for(s("oak_log"), &on(SOUTH)).id), key(s("oak_log[axis=z]")));
}

#[test]
fn turns_stairs_away_from_the_builder_and_furnaces_towards_them() {
    assert_eq!(key(placement_for(s("oak_stairs"), &ON_TOP).id), key(s("oak_stairs[facing=north]")));
    assert_eq!(key(placement_for(s("furnace"), &ON_TOP).id), key(s("furnace[facing=south]")));
    assert_eq!(key(placement_for(s("piston"), &PlacementContext { look_nearest: DOWN, ..ON_TOP }).id), key(s("piston[facing=up]")));
}

#[test]
fn puts_stairs_and_slabs_in_the_upper_half_when_the_upper_part_of_a_side_or_an_underside_is_clicked() {
    assert_eq!(key(placement_for(s("oak_slab"), &ON_TOP).id), key(s("oak_slab[type=bottom]")));
    assert_eq!(key(placement_for(s("oak_slab"), &on(DOWN)).id), key(s("oak_slab[type=top]")));
    assert_eq!(key(placement_for(s("oak_slab"), &PlacementContext { face: EAST, hit: [1.0, 0.8, 0.5], ..ON_TOP }).id), key(s("oak_slab[type=top]")));
    assert_eq!(
        key(placement_for(s("oak_stairs"), &PlacementContext { face: EAST, hit: [1.0, 0.2, 0.5], ..ON_TOP }).id),
        key(s("oak_stairs[facing=north,half=bottom]"))
    );
    assert_eq!(key(placement_for(s("oak_stairs"), &on(DOWN)).id), key(s("oak_stairs[facing=north,half=top]")));
}

#[test]
fn turns_torches_and_signs_into_their_wall_forms_on_the_side_of_a_block() {
    assert_eq!(key(placement_for(s("torch"), &ON_TOP).id), key(s("torch")));
    assert_eq!(key(placement_for(s("torch"), &on(EAST)).id), key(s("wall_torch[facing=east]")));
    assert_eq!(key(placement_for(s("oak_sign"), &on(SOUTH)).id), key(s("oak_wall_sign[facing=south]")));
    assert_eq!(key(placement_for(s("lantern"), &on(DOWN)).id), key(s("lantern[hanging=true]")));
}

#[test]
fn places_both_halves_of_doors_tall_plants_and_beds() {
    let door = placement_for(s("oak_door"), &ON_TOP);
    assert_eq!(key(door.id), key(s("oak_door[facing=north,half=lower]")));
    assert_eq!(door.extra, [([0, 1, 0], s("oak_door[facing=north,half=upper]"))]);
    let bed = placement_for(s("red_bed"), &ON_TOP);
    assert_eq!(key(bed.id), key(s("red_bed[facing=north,part=foot]")));
    assert_eq!(bed.extra, [([0, 0, -1], s("red_bed[facing=north,part=head]"))]);
    assert_eq!(placement_for(s("sunflower"), &ON_TOP).extra.len(), 1);
}

#[test]
fn merges_a_slab_into_a_double_slab_only_onto_the_open_half_of_the_same_slab() {
    assert!(merges_into_double_slab(s("oak_slab"), s("oak_slab[type=bottom]"), UP));
    assert!(merges_into_double_slab(s("oak_slab"), s("oak_slab[type=top]"), DOWN));
    assert!(!merges_into_double_slab(s("oak_slab"), s("oak_slab[type=bottom]"), EAST));
    assert!(!merges_into_double_slab(s("oak_slab"), s("birch_slab[type=bottom]"), UP));
}

// ---------------------------------------------------------------- joining neighbours

struct View<'a>(&'a World);

impl ConnectWorld for View<'_> {
    fn get(&self, x: i32, y: i32, z: i32) -> StateId {
        self.0.get(x, y, z)
    }

    fn is_full(&mut self, id: StateId) -> bool {
        id != AIR && !is_connectable(id) && !state_of(id).block.ends_with("_slab")
    }
}

fn settle(w: &World, x: i32, y: i32, z: i32) -> &'static str {
    key(connected_state(w.get(x, y, z), x, y, z, &mut View(w)))
}

#[test]
fn joins_fences_to_fences_and_to_full_blocks_but_not_to_walls_or_other_fences_of_the_nether_kind() {
    let mut w = World::new();
    w.set(0, 0, 0, s("oak_fence"));
    w.set(1, 0, 0, s("spruce_fence"));
    w.set(0, 0, 1, s("stone"));
    w.set(-1, 0, 0, s("cobblestone_wall"));
    w.set(0, 0, -1, s("nether_brick_fence"));
    assert_eq!(settle(&w, 0, 0, 0), key(s("oak_fence[east=true,south=true]")));
}

#[test]
fn joins_glass_panes_to_panes_bars_and_full_blocks() {
    let mut w = World::new();
    w.set(0, 0, 0, s("glass_pane"));
    w.set(1, 0, 0, s("iron_bars"));
    w.set(-1, 0, 0, s("stone"));
    assert_eq!(settle(&w, 0, 0, 0), key(s("glass_pane[east=true,west=true]")));
}

#[test]
fn gives_a_straight_wall_no_post_and_a_corner_or_end_a_post() {
    let mut w = World::new();
    for x in 0..3 {
        w.set(x, 0, 0, s("cobblestone_wall"));
    }
    w.set(2, 0, 1, s("cobblestone_wall"));
    assert_eq!(settle(&w, 1, 0, 0), key(s("cobblestone_wall[east=low,west=low,up=false]")));
    assert_eq!(settle(&w, 2, 0, 0), key(s("cobblestone_wall[west=low,south=low,up=true]")));
    assert_eq!(settle(&w, 0, 0, 0), key(s("cobblestone_wall[east=low,up=true]")));
}

#[test]
fn raises_a_wall_under_a_block_to_full_height() {
    let mut w = World::new();
    for x in 0..3 {
        w.set(x, 0, 0, s("cobblestone_wall"));
    }
    for x in 0..3 {
        w.set(x, 1, 0, s("stone"));
    }
    assert_eq!(settle(&w, 1, 0, 0), key(s("cobblestone_wall[east=tall,west=tall,up=false]")));
}

#[test]
fn bends_stairs_around_a_corner() {
    let mut w = World::new();
    // Stairs rising to the north, with stairs rising to the east behind them: an outer corner.
    w.set(0, 0, 0, s("oak_stairs[facing=north]"));
    w.set(0, 0, -1, s("oak_stairs[facing=east]"));
    assert_eq!(settle(&w, 0, 0, 0), key(s("oak_stairs[facing=north,shape=outer_right]")));
    // The same stairs in front of them instead: an inner corner.
    let mut v = World::new();
    v.set(0, 0, 0, s("oak_stairs[facing=north]"));
    v.set(0, 0, 1, s("oak_stairs[facing=east]"));
    assert_eq!(settle(&v, 0, 0, 0), key(s("oak_stairs[facing=north,shape=inner_right]")));
    // Alone they are straight.
    let mut u = World::new();
    u.set(0, 0, 0, s("oak_stairs[facing=north,shape=inner_left]"));
    assert_eq!(settle(&u, 0, 0, 0), key(s("oak_stairs[facing=north]")));
}

// ---------------------------------------------------------------- shapes

/// The cells a shape emits, in order.
fn cells(run: impl FnOnce(&mut dyn FnMut(i32, i32, i32))) -> Vec<[i32; 3]> {
    let mut out = Vec::new();
    run(&mut |x, y, z| out.push([x, y, z]));
    out
}

#[test]
fn draws_a_line_with_one_block_per_step_along_its_longest_side_ends_included() {
    let l = cells(|e| line([0, 0, 0], [7, 3, -2], e));
    assert_eq!(l.len(), 8);
    assert_eq!(l[0], [0, 0, 0]);
    assert_eq!(l[7], [7, 3, -2]);
    assert_eq!(l.iter().collect::<HashSet<_>>().len(), 8);
    assert_eq!(cells(|e| line([2, 2, 2], [2, 2, 2], e)), [[2, 2, 2]]);
}

#[test]
fn fills_hollows_and_frames_a_box() {
    let region = BlockBox::new([0, 0, 0], [4, 3, 5]);
    assert_eq!(cells(|e| shape(ShapeKind::Box, ShapeFill::Solid, region, e)).len(), 5 * 4 * 6);
    assert_eq!(cells(|e| shape(ShapeKind::Box, ShapeFill::Hollow, region, e)).len(), 5 * 4 * 6 - 3 * 2 * 4);
    assert_eq!(cells(|e| shape(ShapeKind::Box, ShapeFill::Frame, region, e)).len(), 4 * (5 + 4 + 6) - 16);
}

#[test]
fn makes_round_shapes_that_are_the_same_on_both_sides_and_stay_inside_the_box() {
    let region = BlockBox::new([-4, 0, -4], [4, 8, 4]);
    for kind in [ShapeKind::Ellipsoid, ShapeKind::Cylinder, ShapeKind::Cone, ShapeKind::Pyramid] {
        let set: HashSet<[i32; 3]> = cells(|e| shape(kind, ShapeFill::Solid, region, e)).into_iter().collect();
        assert!(set.len() > 20, "{kind:?}");
        for &[x, y, z] in &set {
            assert!(set.contains(&[-x, y, z]), "{kind:?}");
            assert!(set.contains(&[x, y, -z]), "{kind:?}");
            assert!(x.abs() <= 4 && z.abs() <= 4 && (0..=8).contains(&y), "{kind:?}");
        }
        let hollow = cells(|e| shape(kind, ShapeFill::Hollow, region, e));
        assert!(hollow.len() < set.len(), "{kind:?}");
        for c in &hollow {
            assert!(set.contains(c), "{kind:?}");
        }
    }
    // A sphere touches the middle of each side of its box and leaves the corners empty.
    let sphere: HashSet<[i32; 3]> = cells(|e| shape(ShapeKind::Ellipsoid, ShapeFill::Solid, region, e)).into_iter().collect();
    assert!(sphere.contains(&[4, 4, 0]) && sphere.contains(&[0, 8, 0]) && sphere.contains(&[0, 4, -4]));
    assert!(!sphere.contains(&[4, 8, 4]));
}

#[test]
fn sizes_brushes_by_their_diameter() {
    // A disc lies across the vertical axis unless it is told otherwise.
    const Y: usize = 1;
    assert_eq!(cells(|e| brush(BrushShape::Cube, 0, 0, 0, 3, Y, e)).len(), 27);
    assert_eq!(cells(|e| brush(BrushShape::Cube, 0, 0, 0, 1, Y, e)), [[0, 0, 0]]);
    assert_eq!(cells(|e| brush(BrushShape::Sphere, 0, 0, 0, 1, Y, e)), [[0, 0, 0]]);
    // Three across: everything but the eight corners.
    assert_eq!(cells(|e| brush(BrushShape::Sphere, 0, 0, 0, 3, Y, e)).len(), 19);
    assert_eq!(cells(|e| brush(BrushShape::Diamond, 0, 0, 0, 3, Y, e)).len(), 7);
    assert!(cells(|e| brush(BrushShape::Disc, 0, 0, 0, 5, Y, e)).iter().all(|c| c[1] == 0));
    assert_eq!(cells(|e| brush(BrushShape::Cube, 0, 0, 0, 4, Y, e)).len(), 64);
}

// ---------------------------------------------------------------- material list

#[test]
fn counts_items_rather_than_blocks() {
    let histogram: FxHashMap<StateId, u64> = [
        ("oak_door[half=lower]", 2),
        ("oak_door[half=upper]", 2),
        ("oak_slab[type=double]", 3),
        ("oak_slab[type=top]", 1),
        ("wall_torch[facing=east]", 4),
        ("torch", 1),
        ("oak_fence[waterlogged=true]", 1),
        ("water[level=0]", 2),
        ("water[level=3]", 5),
        ("potted_poppy", 1),
        ("red_bed[part=head]", 1),
        ("red_bed[part=foot]", 1),
    ]
    .into_iter()
    .map(|(state, count)| (s(state), count))
    .collect();
    let list = material_list(&histogram);
    let counts: BTreeMap<&str, u64> = list.iter().map(|m| (m.item.as_str(), m.count)).collect();
    assert_eq!(
        counts,
        BTreeMap::from([
            ("oak_slab", 7),
            ("torch", 5),
            ("water_bucket", 3),
            ("oak_door", 2),
            ("oak_fence", 1),
            ("flower_pot", 1),
            ("poppy", 1),
            ("red_bed", 1)
        ])
    );
    assert_eq!(list[0].item, "oak_slab");
}

#[test]
fn writes_counts_as_shulker_boxes_stacks_and_loose_items() {
    assert_eq!(stack_text(63), "63");
    assert_eq!(stack_text(64), "1 stack");
    assert_eq!(stack_text(200), "3 stacks + 8");
    assert_eq!(stack_text(64 * 27), "1 shulker box");
    assert_eq!(stack_text(64 * 27 * 2 + 64 + 1), "2 shulker boxes + 1 stack + 1");
}

// ---------------------------------------------------------------- renamed blocks

#[test]
fn uses_the_name_of_the_version_in_question() {
    assert_eq!(upgrade_block_name("minecraft:grass", Some(3465)), "minecraft:short_grass");
    assert_eq!(upgrade_block_name("minecraft:grass_path", Some(2586)), "minecraft:dirt_path");
    assert_eq!(upgrade_block_name("minecraft:chain", None), "minecraft:iron_chain");
    assert_eq!(downgrade_block_name("minecraft:short_grass", 3465), "minecraft:grass");
    assert_eq!(downgrade_block_name("minecraft:short_grass", 3700), "minecraft:short_grass");
    assert_eq!(downgrade_block_name("minecraft:iron_chain", 4189), "minecraft:chain");
    assert_eq!(downgrade_block_name("minecraft:stone", 2586), "minecraft:stone");
}
