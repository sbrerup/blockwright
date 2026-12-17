//! Builds a small cottage and saves it as a schematic: something to open when trying the
//! application out or taking pictures of it.
//!
//!     cargo run -p blockwright-core --example cottage -- target/cottage.litematic
//!
//! A number after the file makes a village of that many cottages each way, for seeing how the
//! application copes with a large build.

use blockwright_core::blocks::{parse_state, state_of, target_versions, StateId, AIR};
use blockwright_core::connect::{connected_state, is_connectable, ConnectWorld};
use blockwright_core::formats::{export_schematic, ExportOptions, Format};
use blockwright_core::volume::{Schematic, Volume};

/// The finished volume, for joining fences and panes to what they stand beside.
struct Neighbours(Volume);

impl ConnectWorld for Neighbours {
    fn get(&self, x: i32, y: i32, z: i32) -> StateId {
        self.0.get(x, y, z)
    }

    fn is_full(&mut self, id: StateId) -> bool {
        let block = &state_of(id).block;
        id != AIR && !is_connectable(id) && ["_log", "_planks", "_terracotta", "bricks", "cobblestone", "_block"].iter().any(|end| block.ends_with(end))
    }
}

fn village(cottage: &Volume, side: usize) -> Volume {
    let mut village = Volume::new(cottage.sx * side, cottage.sy, cottage.sz * side);
    for y in 0..village.sy {
        for z in 0..village.sz {
            for x in 0..village.sx {
                village.set(x, y, z, cottage.get((x % cottage.sx) as i32, y as i32, (z % cottage.sz) as i32));
            }
        }
    }
    village
}

fn main() {
    let path = std::env::args().nth(1).expect("the file to write");
    let mut v = Volume::new(21, 14, 19);
    let mut put = |x: usize, y: usize, z: usize, block: &str| v.set(x, y, z, parse_state(block));

    // The garden.
    for x in 0..21 {
        for z in 0..19 {
            put(x, 0, z, if (x * 7 + z * 13) % 11 == 0 { "moss_block" } else { "grass_block" });
        }
    }
    for z in 13..19 {
        for x in 9..12 {
            put(x, 0, z, if (x + z) % 3 == 0 { "gravel" } else { "dirt_path" });
        }
    }
    for (x, z, plant) in [
        (2, 16, "poppy"),
        (3, 14, "dandelion"),
        (5, 17, "cornflower"),
        (15, 15, "poppy"),
        (17, 17, "oxeye_daisy"),
        (6, 15, "short_grass"),
        (14, 17, "short_grass"),
        (18, 14, "azalea"),
        (1, 11, "short_grass"),
        (13, 15, "allium"),
    ] {
        put(x, 1, z, plant);
    }
    // A pond.
    for (x, z) in [(1, 2), (2, 2), (1, 3), (2, 3), (3, 3), (1, 4), (2, 4), (3, 4), (2, 5)] {
        put(x, 0, z, "water");
    }
    // The fence along the road, with a gate.
    for x in 0..21 {
        if !(9..12).contains(&x) {
            put(x, 1, 18, "spruce_fence");
        }
    }
    for z in 0..18 {
        put(20, 1, z, "spruce_fence");
    }
    put(8, 2, 18, "lantern");
    put(12, 2, 18, "lantern");

    // Walls: stone at the foot, timber and plaster above.
    let (x0, x1, z0, z1) = (5, 16, 3, 12);
    for x in x0..=x1 {
        for z in z0..=z1 {
            put(x, 0, z, "cobblestone");
            let edge_x = x == x0 || x == x1;
            let edge_z = z == z0 || z == z1;
            if !edge_x && !edge_z {
                put(x, 1, z, "spruce_planks");
                continue;
            }
            put(x, 1, z, if (x * 3 + z * 5) % 4 == 0 { "mossy_stone_bricks" } else { "stone_bricks" });
            for y in 2..=5 {
                let post = (edge_x && edge_z) || (edge_z && (x == 8 || x == 13));
                let block = if post {
                    "dark_oak_log"
                } else if y == 5 {
                    if edge_z {
                        "dark_oak_log[axis=x]"
                    } else {
                        "dark_oak_log[axis=z]"
                    }
                } else {
                    "white_terracotta"
                };
                put(x, y, z, block);
            }
        }
    }
    // Windows with sills, and the door.
    for x in [6, 7, 14, 15] {
        put(x, 3, z1, "glass_pane");
        put(x, 4, z1, "glass_pane");
        put(x, 2, z1 + 1, "spruce_trapdoor[facing=south,half=top,open=false]");
        put(x, 3, z0, "glass_pane");
    }
    for z in [6, 7, 8, 9] {
        put(x1, 3, z, "glass_pane");
        put(x1, 4, z, "glass_pane");
    }
    put(10, 1, z1, "stone_bricks");
    put(10, 2, z1, "spruce_door[facing=north,half=lower,hinge=left]");
    put(10, 3, z1, "spruce_door[facing=north,half=upper,hinge=left]");
    put(11, 2, z1, "dark_oak_log");
    put(9, 2, z1, "dark_oak_log");
    put(9, 3, z1, "dark_oak_log");
    put(11, 3, z1, "dark_oak_log");
    for x in 9..=11 {
        put(x, 1, z1 + 1, "stone_brick_stairs[facing=north]");
        put(x, 4, z1, "dark_oak_planks");
    }
    put(9, 4, z1 + 1, "wall_torch[facing=south]");
    put(11, 4, z1 + 1, "wall_torch[facing=south]");

    // The roof: stairs up both sides, gables in between.
    for step in 0..6usize {
        let y = 5 + step;
        let (south, north) = (z1 + 1 - step, z0 - 1 + step);
        for x in x0 - 1..=x1 + 1 {
            put(x, y, south, "dark_oak_stairs[facing=north]");
            put(x, y, north, "dark_oak_stairs[facing=south]");
        }
        for x in [x0, x1] {
            for z in north + 1..south {
                put(x, y.max(6), z, if step == 3 && (7..9).contains(&z) { "glass_pane" } else { "white_terracotta" });
            }
        }
    }
    for x in x0 - 1..=x1 + 1 {
        put(x, 11, 7, "dark_oak_slab[type=bottom]");
        put(x, 11, 8, "dark_oak_slab[type=bottom]");
    }
    // The chimney.
    for y in 6..13 {
        put(13, y, 4, "bricks");
        put(14, y, 4, "bricks");
    }
    put(13, 13, 4, "campfire[lit=true]");
    put(14, 13, 4, "brick_slab[type=bottom]");

    let mut around = Neighbours(v.clone());
    for x in 0..v.sx {
        for y in 0..v.sy {
            for z in 0..v.sz {
                let (cx, cy, cz) = (x as i32, y as i32, z as i32);
                let id = v.get(cx, cy, cz);
                if is_connectable(id) {
                    v.set(x, y, z, connected_state(id, cx, cy, cz, &mut around));
                }
            }
        }
    }
    let side: usize = std::env::args().nth(2).map_or(1, |n| n.parse().expect("the number of cottages each way"));
    let v = village(&v, side);
    let schematic = Schematic { name: "Cottage".into(), author: "Blockwright".into(), volume: v, ..Schematic::default() };
    let options = ExportOptions::new(&target_versions()[0]);
    let bytes = export_schematic(Format::Litematic, &schematic, &options).expect("the cottage can be written");
    std::fs::write(&path, bytes).expect("the file can be written");
    println!("{path}");
}
