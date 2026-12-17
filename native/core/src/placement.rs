//! Choosing a block's state when it is placed by hand, the way the game does: stairs face the
//! builder, logs follow the clicked side, torches turn into wall torches, doors get both halves.

use crate::blocks::{block_def, has_block, state_id, state_of, StateId};

/// Direction indices: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
pub const DIR_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
pub const OPPOSITE: [usize; 6] = [1, 0, 3, 2, 5, 4];
pub const DIR_VEC: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
const AXIS_OF: [&str; 6] = ["y", "y", "z", "z", "x", "x"];

#[derive(Clone, Copy, Debug)]
pub struct PlacementContext {
    /// The side of the existing block that was clicked.
    pub face: usize,
    /// Where on the clicked block the pointer was, as fractions 0..1 of the block.
    pub hit: [f64; 3],
    /// The horizontal direction the view looks towards (2..5).
    pub look: usize,
    /// The direction the view looks towards including up and down (0..5).
    pub look_nearest: usize,
    /// View direction around the vertical axis in radians, as the camera's yaw.
    pub yaw: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub id: StateId,
    /// Further blocks that belong to the placed one (the top of a door, the head of a bed),
    /// as an offset from it and a state.
    pub extra: Vec<([i32; 3], StateId)>,
}

fn ends_with_any(block: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|s| block.ends_with(s))
}

// Blocks face the builder unless listed here.
const FACES_AWAY: [&str; 5] = ["_stairs", "_door", "_fence_gate", "_bed", "observer"];
const ON_CLICKED_FACE: [&str; 19] = [
    "end_rod",
    "lightning_rod",
    "_bud",
    "amethyst_cluster",
    "shulker_box",
    "ladder",
    "wall_torch",
    "wall_sign",
    "wall_banner",
    "wall_head",
    "wall_skull",
    "wall_fan",
    "_button",
    "lever",
    "tripwire_hook",
    "cocoa",
    "_trapdoor",
    "hopper",
    "wall_hanging_sign",
];
const TALL_PLANTS: [&str; 9] = ["tall_grass", "large_fern", "sunflower", "lilac", "rose_bush", "peony", "pitcher_plant", "small_dripleaf", "tall_seagrass"];

/// The wall-mounted form of a block placed against a side, when it has one.
fn wall_variant(block: &str) -> Option<String> {
    let swap = |from: &str, to: &str| block.strip_suffix(from).map(|stem| format!("{stem}{to}"));
    let on_wall = block.contains("wall_");
    let name = if block.ends_with("torch") && !on_wall {
        swap("torch", "wall_torch")
    } else if block.ends_with("_hanging_sign") && !on_wall {
        swap("_hanging_sign", "_wall_hanging_sign")
    } else if block.ends_with("_sign") && !on_wall && !block.contains("hanging") {
        swap("_sign", "_wall_sign")
    } else if block.ends_with("_banner") && !on_wall {
        swap("_banner", "_wall_banner")
    } else if block.ends_with("_head") && !on_wall && !block.starts_with("piston") {
        swap("_head", "_wall_head")
    } else if block.ends_with("_skull") && !on_wall {
        swap("_skull", "_wall_skull")
    } else if block.ends_with("_coral_fan") {
        swap("_coral_fan", "_coral_wall_fan")
    } else {
        None
    };
    name.filter(|n| has_block(n))
}

fn put(props: &mut Vec<(String, String)>, key: &str, value: &str) {
    match props.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value.to_string(),
        None => props.push((key.to_string(), value.to_string())),
    }
}

fn with(props: &[(String, String)], key: &str, value: &str) -> Vec<(String, String)> {
    let mut out = props.to_vec();
    put(&mut out, key, value);
    out
}

/// The state to place for the chosen block, given how it was clicked into place.
pub fn placement_for(base_id: StateId, ctx: &PlacementContext) -> Placement {
    let base = state_of(base_id);
    if base.def.is_none() {
        return Placement { id: base_id, extra: Vec::new() };
    }
    let mut block = base.block.clone();
    let side = ctx.face >= 2;
    let mut props = base.props.clone();

    if side {
        if let Some(wall) = wall_variant(&block) {
            let wall_def = block_def(&wall).expect("the wall variant is a block");
            props.retain(|(k, _)| wall_def.has(k));
            block = wall;
        }
    }
    let def = block_def(&block).expect("the block is known");
    let has = |k: &str| def.has(k);
    let allows = |k: &str, v: &str| def.allows(k, v);
    let upper_half = ctx.face == 0 || (side && ctx.hit[1] > 0.5);
    let b = block.as_str();

    if has("axis") && allows("axis", "y") {
        put(&mut props, "axis", AXIS_OF[ctx.face]);
    } else if has("axis") {
        put(&mut props, "axis", AXIS_OF[ctx.look]); // portals and the like: only x and z
    }

    if has("facing") {
        let six_way = allows("facing", "up");
        let facing = if b == "hopper" {
            if ctx.face <= 1 {
                0
            } else {
                OPPOSITE[ctx.face]
            }
        } else if b.ends_with("_trapdoor") {
            if side {
                ctx.face
            } else {
                OPPOSITE[ctx.look]
            }
        } else if ends_with_any(b, &ON_CLICKED_FACE) {
            if six_way || side {
                ctx.face
            } else {
                OPPOSITE[ctx.look]
            }
        } else if ends_with_any(b, &FACES_AWAY) {
            if six_way {
                ctx.look_nearest
            } else {
                ctx.look
            }
        } else if six_way {
            OPPOSITE[ctx.look_nearest]
        } else {
            OPPOSITE[ctx.look]
        };
        if allows("facing", DIR_NAMES[facing]) {
            put(&mut props, "facing", DIR_NAMES[facing]);
        }
    }

    let floor_wall_ceiling = |wall: &'static str| match ctx.face {
        1 => "floor",
        0 => "ceiling",
        _ => wall,
    };
    if has("half") && allows("half", "top") {
        put(&mut props, "half", if upper_half { "top" } else { "bottom" });
    }
    let current_type = props.iter().find(|(k, _)| k == "type").map(|(_, v)| v.clone());
    if has("type") && allows("type", "top") && current_type.as_deref() != Some("double") {
        put(&mut props, "type", if upper_half { "top" } else { "bottom" });
    }
    if has("face") && allows("face", "wall") {
        put(&mut props, "face", floor_wall_ceiling("wall"));
    }
    if has("hanging") {
        put(&mut props, "hanging", if ctx.face == 0 { "true" } else { "false" });
    }
    if has("vertical_direction") {
        put(&mut props, "vertical_direction", if ctx.face == 0 { "down" } else { "up" });
    }
    if has("attachment") && b == "bell" {
        put(&mut props, "attachment", floor_wall_ceiling("single_wall"));
    }
    if has("rotation") && allows("rotation", "15") {
        let step = ((-ctx.yaw / (std::f64::consts::PI * 2.0)) * 16.0 + 0.5).floor() as i64;
        put(&mut props, "rotation", &step.rem_euclid(16).to_string());
    }
    if b.ends_with("rail") && has("shape") {
        put(&mut props, "shape", if ctx.look == 2 || ctx.look == 3 { "north_south" } else { "east_west" });
    }
    if b.ends_with("_leaves") && has("persistent") {
        put(&mut props, "persistent", "true");
    }

    // Vines, glow lichen and sculk veins cling to the block they were placed against.
    if matches!(b, "vine" | "glow_lichen" | "sculk_vein" | "resin_clump") && has("north") {
        for d in DIR_NAMES {
            if has(d) {
                put(&mut props, d, "false");
            }
        }
        let against = DIR_NAMES[OPPOSITE[ctx.face]];
        if has(against) {
            put(&mut props, against, "true");
        } else if has("up") {
            put(&mut props, "up", "true");
        }
    }

    let id = state_id(b, &props);
    let two_high = (b.ends_with("_door") || TALL_PLANTS.contains(&b)) && has("half");
    if two_high {
        let lower = state_id(b, &with(&props, "half", "lower"));
        let upper = state_id(b, &with(&props, "half", "upper"));
        return Placement { id: lower, extra: vec![([0, 1, 0], upper)] };
    }
    if b.ends_with("_bed") && has("part") {
        let facing = props.iter().find(|(k, _)| k == "facing").map(|(_, v)| v.as_str()).unwrap_or("north");
        let v = DIR_VEC[DIR_NAMES.iter().position(|&d| d == facing).unwrap_or(2)];
        let foot = state_id(b, &with(&props, "part", "foot"));
        let head = state_id(b, &with(&props, "part", "head"));
        return Placement { id: foot, extra: vec![([v[0], 0, v[2]], head)] };
    }
    Placement { id, extra: Vec::new() }
}

/// Whether placing `held` against the clicked block should instead turn that block into a double slab.
pub fn merges_into_double_slab(held: StateId, clicked: StateId, face: usize) -> bool {
    let held = state_of(held);
    let clicked = state_of(clicked);
    if !held.block.ends_with("_slab") || held.block != clicked.block {
        return false;
    }
    (clicked.is("type", "bottom") && face == 1) || (clicked.is("type", "top") && face == 0)
}
