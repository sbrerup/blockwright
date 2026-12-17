//! The block models, the mesher, picking and the software rasteriser.
//!
//! The tests that need the game's own models and textures read them from the folder
//! `BLOCKWRIGHT_ASSETS_DIR` names (the four files of `asset_files`), and are skipped without it.

use std::path::PathBuf;

use blockwright_core::blocks::{block_defs, block_id, parse_state, state_of, AIR};
use blockwright_core::catalog::{icon_state, palette};
use blockwright_core::render::assets::{asset_files, Assets};
use blockwright_core::render::mesher::Mesher;
use blockwright_core::render::models::{Bakery, Fluid, LAYER_CUTOUT, LAYER_SOLID, LAYER_TRANSLUCENT};
use blockwright_core::render::raster::render_icon;
use blockwright_core::render::raycast::{raycast, RayOptions};
use blockwright_core::volume::Volume;
use blockwright_core::world::World;

fn real_assets() -> Option<Assets> {
    let dir = PathBuf::from(std::env::var_os("BLOCKWRIGHT_ASSETS_DIR")?);
    if !dir.join("atlas.png").exists() {
        return None;
    }
    Some(Assets::load_dir(&dir, blockwright_core::blocks::data_version_id()).expect("the assets folder holds readable files"))
}

fn triangles(volume: &Volume, bakery: &mut Bakery) -> usize {
    let mesh = Mesher::new().mesh_volume(volume, bakery);
    mesh.opaque.map_or(0, |m| m.triangles()) + mesh.translucent.map_or(0, |m| m.triangles())
}

#[test]
fn the_asset_files_come_from_the_mcmeta_mirror() {
    let files = asset_files("26.4");
    assert_eq!(files[3].0, "atlas.png");
    assert_eq!(files[3].1, "https://raw.githubusercontent.com/misode/mcmeta/26.4-atlas/blocks/atlas.png");
    assert!(files[0].1.ends_with("26.4-summary/assets/block_definition/data.min.json"));
}

#[test]
fn without_assets_blocks_are_plain_coloured_shapes() {
    let mut bakery = Bakery::new(Assets::fallback());
    let stone = bakery.model(block_id("stone"));
    assert_eq!(stone.quads.len(), 6);
    assert_eq!(stone.occludes, 63);
    assert!(stone.full);
    assert_eq!(stone.bbox, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);

    let slab = bakery.model(parse_state("oak_slab[type=top]"));
    assert_eq!(slab.bbox, [0.0, 0.5, 0.0, 1.0, 1.0, 1.0]);
    assert_eq!(slab.occludes, 1 << 1, "a top slab covers only its upper side");
    assert!(!slab.full);

    let stairs = bakery.model(parse_state("oak_stairs[facing=east,half=bottom]"));
    assert_eq!(stairs.quads.len(), 12);

    assert!(bakery.model(AIR).quads.is_empty());
    assert!(bakery.model(block_id("barrier")).quads.is_empty());

    let water = bakery.model(block_id("water"));
    assert_eq!(water.fluid, Some(Fluid::Water));
    assert!(water.quads.is_empty());
    assert!((water.fluid_height - 14.0 / 16.0).abs() < 1e-6);
    let logged = bakery.model(parse_state("oak_slab[waterlogged=true]"));
    assert_eq!(logged.fluid, Some(Fluid::Water));

    let unknown = bakery.model(parse_state("somemod:gizmo[level=3]"));
    assert_eq!(unknown.quads.len(), 6, "an unknown block is a full placeholder cube");
}

#[test]
fn faces_between_solid_blocks_are_left_out() {
    let mut bakery = Bakery::new(Assets::fallback());
    let stone = block_id("stone");
    assert_eq!(triangles(&Volume::single(stone), &mut bakery), 12);

    let mut pair = Volume::new(2, 1, 1);
    pair.set(0, 0, 0, stone);
    pair.set(1, 0, 0, stone);
    assert_eq!(triangles(&pair, &mut bakery), 20, "the two touching faces are gone");

    let mut cube = Volume::new(3, 3, 3);
    cube.data.fill(stone);
    assert_eq!(triangles(&cube, &mut bakery), 9 * 6 * 2, "only the outside of a filled cube is drawn");

    // A slab does not hide the block next to it. (The plain stand-in shapes do not say which
    // neighbour hides their smaller faces, so the slab keeps its side too.)
    let mut mixed = Volume::new(2, 1, 1);
    mixed.set(0, 0, 0, stone);
    mixed.set(1, 0, 0, block_id("oak_slab"));
    assert_eq!(triangles(&mixed, &mut bakery), 12 + 12);
}

#[test]
fn corners_next_to_blocks_are_shaded_darker() {
    let mut bakery = Bakery::new(Assets::fallback());
    let stone = block_id("stone");
    let mut l = Volume::new(2, 2, 1);
    l.set(0, 0, 0, stone);
    l.set(1, 0, 0, stone);
    l.set(1, 1, 0, stone);
    let mesh = Mesher::new().mesh_volume(&l, &mut bakery).opaque.expect("there is something to draw");
    // The top of the lower block at x = 0 lies in the inner corner of the L.
    let top: Vec<_> = mesh.vertices.iter().filter(|v| v.pos[1] == 1.0 && v.pos[0] <= 1.0).collect();
    let brightest = top.iter().map(|v| v.color[0]).max().unwrap();
    let darkest = top.iter().map(|v| v.color[0]).min().unwrap();
    assert!(darkest < brightest, "the corner against the wall is darker ({darkest} < {brightest})");
    assert_eq!(std::mem::size_of_val(&mesh.vertices[0]), 24);
    assert_eq!(mesh.vertex_bytes().len(), mesh.vertices.len() * 24);
    assert_eq!(mesh.index_bytes().len(), mesh.indices.len() * 4);
}

#[test]
fn water_is_drawn_as_a_translucent_surface() {
    let mut bakery = Bakery::new(Assets::fallback());
    let mut pool = Volume::new(2, 1, 1);
    pool.data.fill(block_id("water"));
    let mesh = Mesher::new().mesh_volume(&pool, &mut bakery);
    assert!(mesh.opaque.is_none());
    let water = mesh.translucent.expect("water is drawn");
    assert_eq!(water.triangles(), (6 + 6 - 2) * 2, "no face between two water cells");
    let top = water.vertices.iter().map(|v| v.pos[1]).fold(0.0f32, f32::max);
    assert!((top - 14.0 / 16.0).abs() < 1e-6, "the surface lies a little below the top of the cell");
}

#[test]
fn layers_outside_the_shown_range_are_not_meshed() {
    let mut bakery = Bakery::new(Assets::fallback());
    let mut world = World::new();
    let stone = block_id("stone");
    for y in 0..4 {
        world.set(0, y, 0, stone);
    }
    let mut mesher = Mesher::new();
    let count = |m: &blockwright_core::render::mesher::CellMesh| m.opaque.as_ref().map_or(0, |m| m.triangles());
    let all = mesher.mesh_chunk(&world, &mut bakery, 0, 0, 0, i32::MIN, i32::MAX);
    assert_eq!(count(&all), (4 * 4 + 2) * 2);
    let lower = mesher.mesh_chunk(&world, &mut bakery, 0, 0, 0, i32::MIN, 1);
    assert_eq!(count(&lower), (2 * 4 + 2) * 2, "the cut shows the top of the highest visible layer");
    let one = mesher.mesh_chunk(&world, &mut bakery, 0, 0, 0, 2, 2);
    assert_eq!(count(&one), 12);
    // A block in the next chunk hides the face towards it.
    world.set(-1, 0, 0, stone);
    let with_neighbour = mesher.mesh_chunk(&world, &mut bakery, 0, 0, 0, i32::MIN, i32::MAX);
    assert_eq!(count(&with_neighbour), (4 * 4 + 2 - 1) * 2);
}

#[test]
fn a_ray_finds_the_block_and_the_side_it_enters() {
    let mut bakery = Bakery::new(Assets::fallback());
    let mut world = World::new();
    world.set(0, 0, 0, block_id("stone"));
    world.set(3, 0, 0, parse_state("oak_slab[type=bottom]"));
    let down = [0.0, -1.0, 0.0];
    let options = RayOptions { ground_y: Some(0), ..RayOptions::default() };

    let hit = raycast(&world, &mut bakery, [0.5, 10.0, 0.5], down, &options).expect("the stone is hit");
    assert_eq!((hit.pos(), hit.face, hit.ground), ([0, 0, 0], 1, false));
    assert!((hit.distance - 9.0).abs() < 1e-9);

    let slab = raycast(&world, &mut bakery, [3.5, 10.0, 0.5], down, &options).expect("the slab is hit");
    assert!((slab.point[1] - 0.5).abs() < 1e-9, "a slab is hit at its own height");

    let ground = raycast(&world, &mut bakery, [8.5, 10.0, 0.5], down, &options).expect("the grid is hit");
    assert!(ground.ground);
    assert_eq!((ground.pos(), ground.face, ground.id), ([8, -1, 0], 1, AIR));

    let side = raycast(&world, &mut bakery, [-5.0, 0.5, 0.5], [1.0, 0.0, 0.0], &options).expect("hit from the west");
    assert_eq!((side.pos(), side.face), ([0, 0, 0], 4));

    let ignore = |x: i32, _y: i32, _z: i32| x == 0;
    let through = raycast(&world, &mut bakery, [-5.0, 0.25, 0.5], [1.0, 0.0, 0.0], &RayOptions { ignore: Some(&ignore), ..options }).expect("the slab behind");
    assert_eq!(through.pos(), [3, 0, 0]);

    let extra = |x: i32, y: i32, z: i32| (x, y, z) == (-2, 0, 0);
    let ghost = raycast(&world, &mut bakery, [-5.0, 0.5, 0.5], [1.0, 0.0, 0.0], &RayOptions { extra: Some(&extra), ..options }).expect("the imagined cell");
    assert_eq!((ghost.pos(), ghost.id), ([-2, 0, 0], AIR));

    let hidden = raycast(&world, &mut bakery, [0.5, 10.0, 0.5], down, &RayOptions { y_max: -1, ..options }).expect("the grid under the hidden block");
    assert!(hidden.ground);
    assert!(raycast(&world, &mut bakery, [0.5, 10.0, 0.5], [0.0, 1.0, 0.0], &options).is_none());
}

#[test]
fn block_pictures_are_drawn_without_a_graphics_card() {
    let mut bakery = Bakery::new(Assets::fallback());
    let mut mesher = Mesher::new();
    let icon = render_icon(&mut bakery, &mut mesher, block_id("stone"), 64).expect("stone has a picture");
    assert_eq!(icon.len(), 64 * 64 * 4);
    let alpha = |x: usize, y: usize| icon[(y * 64 + x) * 4 + 3];
    assert_eq!(alpha(32, 32), 255, "the middle of the picture is covered");
    assert_eq!(alpha(1, 1), 0, "the corners stay clear");
    let covered = icon.as_chunks::<4>().0.iter().filter(|p| p[3] > 0).count();
    assert!(covered > 64 * 64 / 3, "a cube fills a good part of the picture");
    // Three sides are seen, each in its own brightness.
    let mut shades: Vec<u8> = icon.as_chunks::<4>().0.iter().filter(|p| p[3] == 255).map(|p| p[0] / 16).collect();
    shades.sort_unstable();
    shades.dedup();
    assert!(shades.len() >= 3);
    assert!(render_icon(&mut bakery, &mut mesher, AIR, 64).is_none());
}

#[test]
fn every_block_of_the_palette_has_a_shape() {
    let mut bakery = Bakery::new(Assets::fallback());
    for block in palette() {
        let model = bakery.model(icon_state(&block.name));
        let fluid = matches!(block.name.as_str(), "water" | "lava");
        assert!(!model.quads.is_empty() || fluid, "{} has nothing to draw", block.name);
    }
}

#[test]
fn the_games_models_are_built_for_every_block() {
    let Some(assets) = real_assets() else { return };
    assert!(!assets.fallback);
    let mut bakery = Bakery::new(assets);
    let missing = bakery.assets.missing;
    let mut without_texture = Vec::new();
    for def in block_defs() {
        let id = block_id(&def.name);
        let model = bakery.model(id);
        let b = def.name.as_str();
        let invisible =
            matches!(b, "air" | "cave_air" | "void_air" | "barrier" | "light" | "structure_void" | "moving_piston" | "water" | "lava" | "bubble_column");
        assert_eq!(model.quads.is_empty(), invisible, "{b}");
        for v in model.bbox {
            assert!((0.0..=1.0).contains(&v), "{b} has a picking box outside its cell");
        }
        let uses_missing = model.quads.iter().any(|q| {
            let (u, v) = (q.uv[0] as f64, q.uv[1] as f64);
            u >= missing.u0 && u <= missing.u1 && v >= missing.v0 && v <= missing.v1
        });
        if uses_missing {
            without_texture.push(b.to_string());
        }
    }
    assert!(without_texture.is_empty(), "blocks drawn with the missing-texture tile: {without_texture:?}");

    // A few models whose shape is known.
    let stone = bakery.model(block_id("stone"));
    assert_eq!((stone.quads.len(), stone.occludes, stone.full), (6, 63, true));
    assert!(stone.quads.iter().all(|q| q.layer == LAYER_SOLID && q.cull == q.dir as i8));
    let glass = bakery.model(block_id("glass"));
    assert_eq!(glass.occludes, 0, "glass does not hide its neighbours");
    assert!(glass.full);
    assert!(glass.quads.iter().all(|q| q.layer == LAYER_TRANSLUCENT), "the game marks glass as translucent");
    let stained = bakery.model(block_id("red_stained_glass"));
    assert!(stained.quads.iter().all(|q| q.layer == LAYER_TRANSLUCENT));
    let sapling = bakery.model(block_id("oak_sapling"));
    assert!(!sapling.quads.is_empty() && sapling.quads.iter().all(|q| q.layer == LAYER_CUTOUT), "a texture with holes is cut out");
    let grass = bakery.model(block_id("grass_block"));
    assert!(grass.quads.iter().any(|q| q.tint == 0x91bd59), "the top of grass is tinted");
    let slab = bakery.model(parse_state("stone_slab[type=bottom]"));
    assert_eq!(slab.bbox, [0.0, 0.0, 0.0, 1.0, 0.5, 1.0]);
    assert_eq!(slab.occludes, 1, "a bottom slab covers its underside");
    let torch = bakery.model(block_id("torch"));
    assert!(torch.bbox[3] - torch.bbox[0] < 0.3 && torch.occludes == 0);

    // Stairs turned by the block definition: the back is where they rise to. (The back is made of
    // two faces, so it does not count as covered; only the underside does.)
    for (facing, axis, high_side) in [("north", 2, 0.0f32), ("south", 2, 1.0), ("west", 0, 0.0), ("east", 0, 1.0)] {
        let stairs = bakery.model(parse_state(&format!("oak_stairs[facing={facing},half=bottom,shape=straight]")));
        assert_eq!(stairs.occludes, 1, "stairs facing {facing} cover their underside");
        // The upper step lies on the side the stairs face.
        let top_quads: Vec<_> = stairs.quads.iter().filter(|q| q.dir == 1 && (0..4).all(|i| q.p[i * 3 + 1] > 0.99)).collect();
        assert_eq!(top_quads.len(), 1, "one top face at full height, facing {facing}");
        let touches = (0..4).any(|i| (top_quads[0].p[i * 3 + axis] - high_side).abs() < 1e-4);
        assert!(touches, "the upper step of stairs facing {facing} is on that side");
    }
    let upside_down = bakery.model(parse_state("oak_stairs[facing=north,half=top,shape=straight]"));
    assert_eq!(upside_down.occludes, 1 << 1);

    // A fence post with two arms.
    let fence = bakery.model(parse_state("oak_fence[east=true,west=true]"));
    assert!(fence.bbox[0] < 0.01 && fence.bbox[3] > 0.99, "the arms reach the cell's sides");
    assert!(fence.bbox[2] > 0.3 && fence.bbox[5] < 0.7);
    let state = state_of(block_id("oak_fence"));
    assert_eq!(state.block, "oak_fence");
}

#[test]
fn every_palette_picture_can_be_drawn_from_the_games_models() {
    let Some(assets) = real_assets() else { return };
    let mut bakery = Bakery::new(assets);
    let mut mesher = Mesher::new();
    let mut blank = Vec::new();
    for block in palette() {
        match render_icon(&mut bakery, &mut mesher, icon_state(&block.name), 32) {
            Some(icon) if icon.as_chunks::<4>().0.iter().any(|p| p[3] > 0) => {}
            _ => blank.push(block.name.clone()),
        }
    }
    assert!(blank.is_empty(), "blocks whose picture is empty: {blank:?}");
}
