//! Rotating and mirroring block states, so that a rotated or flipped build keeps its stairs,
//! doors, fences and rails pointing the right way.
//!
//! Directions follow the game: north is -z, east is +x, south is +z, west is -x. A quarter turn
//! is clockwise seen from above (north → east → south → west).

use std::sync::{LazyLock, Mutex};

use rustc_hash::FxHashMap;

use crate::blocks::{state_id, state_of, BlockState, StateId, AIR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
}

const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];

fn rotate_dir(dir: &str, turns: i32) -> &str {
    match HORIZONTAL.iter().position(|&d| d == dir) {
        Some(i) => HORIZONTAL[(i + turns as usize) & 3],
        None => dir,
    }
}

fn mirror_dir(dir: &str, axis: Axis) -> &str {
    match (axis, dir) {
        (Axis::X, "east") => "west",
        (Axis::X, "west") => "east",
        (Axis::Z, "north") => "south",
        (Axis::Z, "south") => "north",
        (Axis::Y, "up") => "down",
        (Axis::Y, "down") => "up",
        _ => dir,
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Turns(i32),
    Mirror(Axis),
}

impl Kind {
    fn map_dir<'a>(&self, dir: &'a str) -> &'a str {
        match *self {
            Kind::Turns(t) => rotate_dir(dir, t),
            Kind::Mirror(axis) => mirror_dir(dir, axis),
        }
    }

    /// Applies the direction mapping to every direction word in a compound value such as
    /// "ascending_east" or "down_east".
    fn map_parts(&self, value: &str) -> String {
        value.split('_').map(|p| self.map_dir(p)).collect::<Vec<_>>().join("_")
    }
}

fn normalize_rail_shape(value: String) -> String {
    // Curves are written with the north/south part first; straights as north_south and east_west.
    let parts: Vec<&str> = value.split('_').collect();
    if parts[0] == "ascending" {
        return value;
    }
    let has = |d: &str| parts.contains(&d);
    if has("north") && has("south") {
        return "north_south".to_string();
    }
    if has("east") && has("west") {
        return "east_west".to_string();
    }
    let ns = if has("north") { "north" } else { "south" };
    let ew = if has("east") { "east" } else { "west" };
    format!("{ns}_{ew}")
}

fn swap_left_right(value: &str) -> &str {
    match value {
        "left" => "right",
        "right" => "left",
        "inner_left" => "inner_right",
        "inner_right" => "inner_left",
        "outer_left" => "outer_right",
        "outer_right" => "outer_left",
        other => other,
    }
}

fn swap_vertical(value: &str) -> &str {
    match value {
        "top" => "bottom",
        "bottom" => "top",
        "upper" => "lower",
        "lower" => "upper",
        "floor" => "ceiling",
        "ceiling" => "floor",
        "up" => "down",
        "down" => "up",
        other => other,
    }
}

fn put(out: &mut Vec<(String, String)>, key: &str, value: String) {
    match out.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => out.push((key.to_string(), value)),
    }
}

fn transform_props(s: &BlockState, kind: Kind) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::with_capacity(s.props.len());
    let turns = match kind {
        Kind::Turns(t) => t & 3,
        Kind::Mirror(_) => 0,
    };
    let mirror = match kind {
        Kind::Mirror(axis) => Some(axis),
        Kind::Turns(_) => None,
    };
    let sideways = matches!(mirror, Some(Axis::X) | Some(Axis::Z));
    let upside_down = mirror == Some(Axis::Y);
    for (key, value) in &s.props {
        let (key, value) = (key.as_str(), value.as_str());
        // Properties named after a direction (fence and wall connections, vines, redstone): the key moves.
        // It stays where it is when the block has no property for the other side (a wall's post has "up" but no "down").
        if matches!(key, "north" | "east" | "south" | "west" | "up" | "down") {
            let moved = kind.map_dir(key);
            let target = if s.prop(moved).is_some() { moved } else { key };
            put(&mut out, target, value.to_string());
            continue;
        }
        let new_value: String = match key {
            "facing" | "vertical_direction" => kind.map_dir(value).to_string(),
            "axis" => {
                if turns & 1 == 1 {
                    match value {
                        "x" => "z",
                        "z" => "x",
                        other => other,
                    }
                    .to_string()
                } else {
                    value.to_string()
                }
            }
            "rotation" => {
                // Sixteen steps, 0 = south, 4 = west, 8 = north, 12 = east.
                match value.parse::<i32>() {
                    Err(_) => value.to_string(),
                    Ok(r) => match mirror {
                        Some(Axis::X) => (16 - r).rem_euclid(16).to_string(),
                        Some(Axis::Z) => (24 - r).rem_euclid(16).to_string(),
                        _ => (r + turns * 4).rem_euclid(16).to_string(),
                    },
                }
            }
            "shape" => {
                if s.block.ends_with("rail") {
                    normalize_rail_shape(kind.map_parts(value))
                } else if sideways {
                    // Stairs: the shape is relative to the facing, so only a mirror changes it.
                    swap_left_right(value).to_string()
                } else {
                    value.to_string()
                }
            }
            "orientation" => kind.map_parts(value),
            "hinge" => (if sideways { swap_left_right(value) } else { value }).to_string(),
            "type" => {
                if upside_down {
                    swap_vertical(value).to_string()
                } else if mirror.is_some() && (value == "left" || value == "right") {
                    swap_left_right(value).to_string()
                } else {
                    value.to_string()
                }
            }
            "half" | "face" | "attachment" => (if upside_down { swap_vertical(value) } else { value }).to_string(),
            "hanging" => {
                if upside_down {
                    (if value == "true" { "false" } else { "true" }).to_string()
                } else {
                    value.to_string()
                }
            }
            _ => value.to_string(),
        };
        put(&mut out, key, new_value);
    }
    out
}

/// The state with its new property values. A value the block does not have (a crafter cannot
/// face sideways with its top down) keeps the old one.
fn transformed(s: &BlockState, mut props: Vec<(String, String)>) -> StateId {
    if let Some(def) = s.def {
        for (k, v) in props.iter_mut() {
            if !def.allows(k, v) {
                *v = s.prop_or_empty(k).to_string();
            }
        }
    }
    state_id(&s.name, &props)
}

type Cache = FxHashMap<StateId, StateId>;

static CACHES: LazyLock<Mutex<[Cache; 6]>> = LazyLock::new(|| Mutex::new(Default::default()));

fn cached(slot: usize, id: StateId, kind: Kind) -> StateId {
    if let Some(&hit) = CACHES.lock().unwrap()[slot].get(&id) {
        return hit;
    }
    let s = state_of(id);
    let out = if s.props.is_empty() { id } else { transformed(s, transform_props(s, kind)) };
    CACHES.lock().unwrap()[slot].insert(id, out);
    out
}

/// The state after turning the build by a number of clockwise quarter turns around the vertical axis.
pub fn rotate_state(id: StateId, turns: i32) -> StateId {
    let t = turns & 3;
    if t == 0 || id == AIR {
        return id;
    }
    cached(t as usize - 1, id, Kind::Turns(t))
}

/// The state after mirroring the build along an axis (x: east and west swap, y: up and down, z: north and south).
pub fn mirror_state(id: StateId, axis: Axis) -> StateId {
    if id == AIR {
        return id;
    }
    let slot = match axis {
        Axis::X => 3,
        Axis::Y => 4,
        Axis::Z => 5,
    };
    cached(slot, id, Kind::Mirror(axis))
}
