//! The shopping list of a build: which items, and how many, are needed to place its blocks.

use indexmap::IndexMap;
use rustc_hash::FxHashMap;

use crate::blocks::{display_name, has_block, state_of, StateId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Material {
    /// Item id without namespace for vanilla items, the full id otherwise.
    pub item: String,
    pub label: String,
    pub count: u64,
    /// A state id that shows what the item looks like when placed.
    pub sample: StateId,
}

const SKIP: [&str; 15] = [
    "air",
    "cave_air",
    "void_air",
    "piston_head",
    "moving_piston",
    "fire",
    "soul_fire",
    "nether_portal",
    "end_portal",
    "end_gateway",
    "frosted_ice",
    "bubble_column",
    "structure_void",
    "light",
    "barrier",
];

fn item_of(block: &str) -> Option<&'static str> {
    Some(match block {
        "redstone_wire" => "redstone",
        "tripwire" => "string",
        "kelp_plant" => "kelp",
        "weeping_vines_plant" => "weeping_vines",
        "twisting_vines_plant" => "twisting_vines",
        "cave_vines" | "cave_vines_plant" => "glow_berries",
        "bamboo_sapling" => "bamboo",
        "big_dripleaf_stem" => "big_dripleaf",
        "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" => "cauldron",
        "water" => "water_bucket",
        "lava" => "lava_bucket",
        "powder_snow" => "powder_snow_bucket",
        "carrots" => "carrot",
        "potatoes" => "potato",
        "beetroots" => "beetroot_seeds",
        "wheat" => "wheat_seeds",
        "melon_stem" | "attached_melon_stem" => "melon_seeds",
        "pumpkin_stem" | "attached_pumpkin_stem" => "pumpkin_seeds",
        "sweet_berry_bush" => "sweet_berries",
        "cocoa" => "cocoa_beans",
        "torchflower_crop" => "torchflower_seeds",
        "pitcher_crop" => "pitcher_pod",
        "farmland" => "dirt",
        "tall_seagrass" => "seagrass",
        _ => return None,
    })
}

/// The item a wall-mounted block is placed with (a wall torch is a torch).
fn floor_variant(block: &str) -> String {
    const SUFFIXES: [(&str, &str); 7] = [
        ("_wall_hanging_sign", "_hanging_sign"),
        ("_wall_sign", "_sign"),
        ("_wall_banner", "_banner"),
        ("_wall_head", "_head"),
        ("_wall_skull", "_skull"),
        ("_coral_wall_fan", "_coral_fan"),
        ("wall_torch", "torch"),
    ];
    let mut item = block.to_string();
    for (from, to) in SUFFIXES {
        if let Some(stem) = item.strip_suffix(from) {
            item = format!("{stem}{to}");
        }
    }
    item
}

fn items_for(id: StateId) -> Vec<(String, u64)> {
    let s = state_of(id);
    let b = s.block.as_str();
    if !s.is_vanilla() {
        return vec![(s.name.clone(), 1)];
    }
    if SKIP.contains(&b) {
        return Vec::new();
    }
    // The second block of a two-block item is not a second item.
    if s.is("half", "upper") && (b.ends_with("_door") || s.def.is_some_and(|d| d.has("half"))) {
        return Vec::new();
    }
    if s.is("part", "head") && b.ends_with("_bed") {
        return Vec::new();
    }
    if (b == "water" || b == "lava") && !s.is("level", "0") {
        return Vec::new();
    }

    if let Some(plant) = b.strip_prefix("potted_") {
        let plant_item = match plant {
            "azalea_bush" => "azalea",
            "flowering_azalea_bush" => "flowering_azalea",
            other => other,
        };
        return vec![("flower_pot".to_string(), 1), (plant_item.to_string(), 1)];
    }

    let item = match item_of(b) {
        Some(item) => item.to_string(),
        None => {
            let item = floor_variant(b);
            if item != b && !has_block(&item) {
                b.to_string()
            } else {
                item
            }
        }
    };

    let number = |key: &str, fallback: u64| s.prop(key).and_then(|v| v.parse::<u64>().ok()).unwrap_or(fallback);
    let count = if b.ends_with("_slab") && s.is("type", "double") {
        2
    } else if b == "snow" {
        number("layers", 1)
    } else if b.ends_with("candle") && s.prop("candles").is_some() {
        number("candles", 1)
    } else if b == "sea_pickle" {
        number("pickles", 1)
    } else if b == "turtle_egg" {
        number("eggs", 1)
    } else if s.prop("flower_amount").is_some() {
        number("flower_amount", 1)
    } else if s.prop("segment_amount").is_some() {
        number("segment_amount", 1)
    } else {
        1
    };
    let mut out = vec![(item, count)];
    if s.is("waterlogged", "true") {
        out.push(("water_bucket".to_string(), 1));
    }
    out
}

/// Items needed for a set of blocks, most needed first.
pub fn material_list(histogram: &FxHashMap<StateId, u64>) -> Vec<Material> {
    // In the order of the state ids, so that the same build always gives the same list.
    let mut ids: Vec<(StateId, u64)> = histogram.iter().map(|(&id, &n)| (id, n)).collect();
    ids.sort_unstable();
    let mut totals: IndexMap<String, Material> = IndexMap::new();
    for (id, n) in ids {
        for (item, per) in items_for(id) {
            match totals.get_mut(&item) {
                Some(existing) => existing.count += n * per,
                None => {
                    let label = display_name(&item);
                    totals.insert(item.clone(), Material { item, label, count: n * per, sample: id });
                }
            }
        }
    }
    let mut list: Vec<Material> = totals.into_values().collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.label.cmp(&b.label)));
    list
}

/// "3 stacks + 12" for a count of items that stack to 64.
pub fn stack_text(count: u64) -> String {
    if count < 64 {
        return count.to_string();
    }
    let boxes = count / (64 * 27);
    let rest = count - boxes * 64 * 27;
    let stacks = rest / 64;
    let loose = rest % 64;
    let mut parts: Vec<String> = Vec::new();
    if boxes > 0 {
        parts.push(format!("{boxes} {}", if boxes == 1 { "shulker box" } else { "shulker boxes" }));
    }
    if stacks > 0 {
        parts.push(format!("{stacks} {}", if stacks == 1 { "stack" } else { "stacks" }));
    }
    if loose > 0 {
        parts.push(loose.to_string());
    }
    parts.join(" + ")
}
