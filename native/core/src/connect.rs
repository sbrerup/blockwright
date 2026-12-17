//! Keeping fences, walls, panes and stairs joined up after an edit, the way the game updates
//! them when a neighbour changes.

use crate::blocks::{state_of, with_props, BlockState, StateId, AIR};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fence,
    NetherFence,
    Pane,
    Wall,
    Stairs,
    Gate,
}

fn kind_of(id: StateId) -> Option<Kind> {
    let s = state_of(id);
    let def = s.def?;
    let b = s.block.as_str();
    if b.ends_with("_stairs") {
        Some(Kind::Stairs)
    } else if b == "nether_brick_fence" {
        Some(Kind::NetherFence)
    } else if b.ends_with("_fence") {
        Some(Kind::Fence)
    } else if b.ends_with("_fence_gate") {
        Some(Kind::Gate)
    } else if b.ends_with("_wall") && def.has("up") {
        Some(Kind::Wall)
    } else if (b.ends_with("glass_pane") || b == "iron_bars" || b.ends_with("_bars")) && def.has("north") {
        Some(Kind::Pane)
    } else {
        None
    }
}

/// Whether a state is one this module keeps connected.
pub fn is_connectable(id: StateId) -> bool {
    matches!(kind_of(id), Some(k) if k != Kind::Gate)
}

/// Full blocks that fences and walls still do not join.
fn never_connects(block: &str) -> bool {
    block.ends_with("_leaves")
        || block == "barrier"
        || block.ends_with("pumpkin")
        || block == "jack_o_lantern"
        || block == "melon"
        || block.ends_with("shulker_box")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    X,
    Z,
}

const SIDES: [(&str, i32, i32, Line); 4] = [("north", 0, -1, Line::Z), ("east", 1, 0, Line::X), ("south", 0, 1, Line::Z), ("west", -1, 0, Line::X)];

fn left_of(dir: &str) -> &'static str {
    match dir {
        "north" => "west",
        "west" => "south",
        "south" => "east",
        _ => "north",
    }
}

fn opposite(dir: &str) -> &'static str {
    match dir {
        "north" => "south",
        "south" => "north",
        "east" => "west",
        _ => "east",
    }
}

fn step(dir: &str) -> (i32, i32) {
    match dir {
        "north" => (0, -1),
        "south" => (0, 1),
        "east" => (1, 0),
        _ => (-1, 0),
    }
}

fn line_of(dir: &str) -> Line {
    if dir == "north" || dir == "south" {
        Line::Z
    } else {
        Line::X
    }
}

/// What the joining rules need to know about the blocks around a position.
pub trait ConnectWorld {
    fn get(&self, x: i32, y: i32, z: i32) -> StateId;
    /// Whether the block fills its whole cube (so that things attach to its sides).
    fn is_full(&mut self, id: StateId) -> bool;
}

fn gate_along(s: &BlockState, line: Line) -> bool {
    // A gate joins fences and walls on the sides it does not open towards.
    let facing = s.prop_or_empty("facing");
    match line {
        Line::X => facing == "north" || facing == "south",
        Line::Z => facing == "east" || facing == "west",
    }
}

fn connects(kind: Kind, neighbour: StateId, line: Line, world: &mut dyn ConnectWorld) -> bool {
    if neighbour == AIR {
        return false;
    }
    let nk = kind_of(neighbour);
    let ns = state_of(neighbour);
    match kind {
        Kind::Fence => {
            if nk == Some(Kind::Fence) {
                return true;
            }
            if nk == Some(Kind::Gate) {
                return gate_along(ns, line);
            }
        }
        Kind::NetherFence => {
            if nk == Some(Kind::NetherFence) {
                return true;
            }
            if nk == Some(Kind::Gate) {
                return gate_along(ns, line);
            }
        }
        Kind::Pane => {
            if nk == Some(Kind::Pane) || nk == Some(Kind::Wall) {
                return true;
            }
        }
        Kind::Wall => {
            if nk == Some(Kind::Wall) || nk == Some(Kind::Pane) {
                return true;
            }
            if nk == Some(Kind::Gate) {
                return gate_along(ns, line);
            }
        }
        Kind::Stairs | Kind::Gate => return false,
    }
    world.is_full(neighbour) && !never_connects(&ns.block)
}

fn stairs_shape(s: &BlockState, x: i32, y: i32, z: i32, world: &dyn ConnectWorld) -> &'static str {
    let facing = s.prop_or_empty("facing");
    let half = s.prop_or_empty("half");
    let at = |dir: &str| {
        let (dx, dz) = step(dir);
        let id = world.get(x + dx, y, z + dz);
        if kind_of(id) == Some(Kind::Stairs) {
            Some(state_of(id))
        } else {
            None
        }
    };
    let differs = |dir: &str| match at(dir) {
        Some(n) => n.prop_or_empty("facing") != facing || n.prop_or_empty("half") != half,
        None => true,
    };
    if let Some(front) = at(facing) {
        if front.prop_or_empty("half") == half {
            let f = front.prop_or_empty("facing");
            if line_of(f) != line_of(facing) && differs(opposite(f)) {
                return if f == left_of(facing) { "outer_left" } else { "outer_right" };
            }
        }
    }
    if let Some(back) = at(opposite(facing)) {
        if back.prop_or_empty("half") == half {
            let f = back.prop_or_empty("facing");
            if line_of(f) != line_of(facing) && differs(f) {
                return if f == left_of(facing) { "inner_left" } else { "inner_right" };
            }
        }
    }
    "straight"
}

/// Blocks standing on a wall that make it keep its post.
const NEEDS_POST: [&str; 11] = ["torch", "_sign", "_banner", "lantern", "_head", "_skull", "_pressure_plate", "_candle", "candle", "_fence", "_post"];

/// The state a connectable block should have at a position, given its neighbours.
pub fn connected_state(id: StateId, x: i32, y: i32, z: i32, world: &mut dyn ConnectWorld) -> StateId {
    let Some(kind) = kind_of(id) else { return id };
    if kind == Kind::Gate {
        return id;
    }
    let s = state_of(id);
    if kind == Kind::Stairs {
        if s.prop_or_empty("facing").is_empty() || s.prop_or_empty("half").is_empty() {
            return id;
        }
        let shape = stairs_shape(s, x, y, z, world);
        return if s.is("shape", shape) { id } else { with_props(id, &[("shape", shape)]) };
    }
    let mut changes: Vec<(&str, &str)> = Vec::with_capacity(5);
    if kind == Kind::Wall {
        let above = world.get(x, y + 1, z);
        let above_state = state_of(above);
        let above_kind = kind_of(above);
        let above_covers = above != AIR && world.is_full(above);
        let mut linked = [false; 4];
        let mut tall = [false; 4];
        for (i, (name, dx, dz, line)) in SIDES.into_iter().enumerate() {
            let on = connects(kind, world.get(x + dx, y, z + dz), line, world);
            linked[i] = on;
            let mut value = "none";
            if on {
                let above_joins = match above_kind {
                    Some(Kind::Wall) => above_state.prop_or_empty(name) != "none",
                    Some(Kind::Pane) => above_state.is(name, "true"),
                    _ => false,
                };
                value = if above_covers || above_joins { "tall" } else { "low" };
            }
            tall[i] = value == "tall";
            changes.push((name, value));
        }
        let [north, east, south, west] = linked;
        let mut up = (!north && !south && !east && !west) || north != south || east != west;
        if !up {
            let tall_pair = (tall[0] && tall[2]) || (tall[1] && tall[3]);
            let under_post = above_kind == Some(Kind::Wall) && above_state.is("up", "true");
            up = under_post || (!tall_pair && above != AIR && NEEDS_POST.iter().any(|suffix| above_state.block.ends_with(suffix)));
        }
        changes.push(("up", if up { "true" } else { "false" }));
    } else {
        for (name, dx, dz, line) in SIDES {
            let on = connects(kind, world.get(x + dx, y, z + dz), line, world);
            changes.push((name, if on { "true" } else { "false" }));
        }
    }
    if changes.iter().all(|(k, v)| s.is(k, v)) {
        id
    } else {
        with_props(id, &changes)
    }
}
