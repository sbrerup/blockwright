//! The palette's list of blocks: which ones are offered, how they are grouped and searched,
//! and which state of a block its picture shows.

use std::sync::LazyLock;

use regex_lite::Regex;

use crate::blocks::{block_def, block_defs, display_name, state_id, StateId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    All,
    Stone,
    Wood,
    Color,
    Nature,
    Metal,
    Redstone,
    Decor,
}

/// The categories in the order the palette offers them, with their names.
pub const CATEGORIES: [(Category, &str); 8] = [
    (Category::All, "All"),
    (Category::Stone, "Stone"),
    (Category::Wood, "Wood"),
    (Category::Color, "Colour"),
    (Category::Nature, "Nature"),
    (Category::Metal, "Metal"),
    (Category::Redstone, "Redstone"),
    (Category::Decor, "Decor"),
];

#[derive(Clone, Debug)]
pub struct PaletteBlock {
    pub name: String,
    pub label: String,
    pub category: Category,
    /// Lower-case text the search matches against.
    pub search: String,
}

const COLORS: &str = "white|orange|magenta|light_blue|yellow|lime|pink|gray|light_gray|cyan|purple|blue|brown|green|red|black";
const WOODS: &str = "oak|spruce|birch|jungle|acacia|dark_oak|mangrove|cherry|bamboo|crimson|warped|pale_oak";

struct Patterns {
    hidden: Regex,
    redstone: Regex,
    color: Regex,
    wood: Regex,
    metal: Regex,
    nature: Regex,
    stone: Regex,
    color_prefix: Regex,
    wood_name: Regex,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a built-in pattern is valid")
}

static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| Patterns {
    // Blocks that only exist as part of another block, or that cannot be seen.
    hidden: re(
        r"^(air|cave_air|void_air|moving_piston|piston_head|bubble_column|end_portal|end_gateway|frosted_ice|kelp_plant|weeping_vines_plant|twisting_vines_plant|cave_vines_plant|big_dripleaf_stem|bamboo_sapling|tripwire|structure_void|light|barrier|attached_melon_stem|attached_pumpkin_stem|tall_seagrass)$|wall_torch$|_wall_sign$|_wall_hanging_sign$|_wall_banner$|_wall_head$|_wall_skull$|_coral_wall_fan$",
    ),
    redstone: re(
        r"redstone|repeater|comparator|piston|observer|hopper|dispenser|dropper|lever|_button$|pressure_plate|rail$|^tnt$|^target$|daylight_detector|sculk_sensor|tripwire_hook|note_block|^crafter$|lightning_rod|^slime_block$|^honey_block$|_bulb$",
    ),
    color: re(&format!(r"^({COLORS})_|^(terracotta|glass|glass_pane|tinted_glass)$")),
    wood: re(&format!(
        r"^(stripped_)?({WOODS})_|_planks$|^bookshelf$|^chiseled_bookshelf$|^crafting_table$|^ladder$|^barrel$|^composter$|^lectern$|^loom$|^cartography_table$|^fletching_table$|^smithing_table$|^note_block$|^chest$|^trapped_chest$"
    )),
    metal: re(
        r"copper|^iron_|_iron|^gold_block|^raw_|netherite|^anvil$|chipped_anvil|damaged_anvil|^chain$|iron_chain|^lantern$|^soul_lantern$|^cauldron|^bell$|^heavy_core$|_bars$|^emerald_block$|^diamond_block$|^lapis_block$|^amethyst_block$|^coal_block$",
    ),
    nature: re(
        r"dirt|grass|sand$|^sand|gravel|leaves|sapling|_log$|flower|tulip|orchid|allium|azure|daisy|poppy|dandelion|lily|rose|peony|lilac|mushroom|coral|kelp|seagrass|vine|moss|snow|ice$|^ice|_ore$|clay|mud$|nylium|netherrack|soul_s|podzol|mycelium|farmland|cactus|bamboo$|sugar_cane|pumpkin|melon|hay_block|fern|bush|azalea|dripleaf|spore|roots|propagule|sea_pickle|sponge|glow_lichen|sculk|magma|^water$|^lava$|wheat|carrots|potatoes|beetroots|cocoa|nether_wart|fungus|sprouts|petals|wildflowers|leaf_litter|cobweb|honeycomb_block|bee_nest|egg$|frogspawn|dripstone|amethyst_cluster|amethyst_bud|budding|powder_snow|^bone_block$|cactus_flower|eyeblossom|creaking_heart|firefly|resin_clump|^torchflower|pitcher|^dead_bush$|^short_grass$|^tall_grass$|chorus|^obsidian$|crying_obsidian|glowstone|shroomlight|^stem$|hyphae|_stem$|wart_block|^tuff$|^calcite$",
    ),
    stone: re(
        r"stone|deepslate|granite|diorite|andesite|tuff|basalt|bricks|brick_|quartz|prismarine|purpur|calcite|obsidian|end_stone|terracotta$|^smooth_|^polished_|^chiseled_|^cut_|^cracked_|^mossy_|bedrock|^mud_|^packed_mud|resin_brick|concrete",
    ),
    color_prefix: re(&format!(r"^({COLORS})_(.+)$")),
    wood_name: re(&format!(r"^(stripped_)?({WOODS})_(.+)$")),
});

fn category_of(name: &str) -> Category {
    let p = &*PATTERNS;
    if p.redstone.is_match(name) {
        Category::Redstone
    } else if p.color.is_match(name) {
        Category::Color
    } else if p.wood.is_match(name) {
        Category::Wood
    } else if p.metal.is_match(name) {
        Category::Metal
    } else if p.stone.is_match(name) && !name.ends_with("_ore") {
        Category::Stone
    } else if p.nature.is_match(name) {
        Category::Nature
    } else {
        Category::Decor
    }
}

// The palette keeps what belongs together side by side: a material's block, then its stairs,
// slab and wall; a kind of coloured block in the order of the colours.
const CATEGORY_ORDER: [Category; 7] =
    [Category::Stone, Category::Wood, Category::Color, Category::Nature, Category::Metal, Category::Decor, Category::Redstone];
const SHAPES: [&str; 12] = ["stairs", "slab", "wall", "fence_gate", "fence", "door", "trapdoor", "pressure_plate", "button", "hanging_sign", "sign", "shelf"];
const WOOD_PARTS: [&str; 12] = ["log", "wood", "stem", "hyphae", "block", "planks", "mosaic", "leaves", "sapling", "propagule", "roots", "fungus"];
const FIRST_FAMILIES: [&str; 46] = [
    "stone",
    "cobblestone",
    "mossy_cobblestone",
    "smooth_stone",
    "stone_brick",
    "mossy_stone_brick",
    "cracked_stone_brick",
    "chiseled_stone_brick",
    "granite",
    "polished_granite",
    "diorite",
    "polished_diorite",
    "andesite",
    "polished_andesite",
    "cobbled_deepslate",
    "deepslate",
    "polished_deepslate",
    "deepslate_brick",
    "deepslate_tile",
    "tuff",
    "polished_tuff",
    "tuff_brick",
    "brick",
    "mud_brick",
    "sandstone",
    "smooth_sandstone",
    "cut_sandstone",
    "red_sandstone",
    "quartz",
    "smooth_quartz",
    "quartz_brick",
    "wool",
    "carpet",
    "terracotta",
    "glazed_terracotta",
    "concrete",
    "concrete_powder",
    "stained_glass",
    "stained_glass_pane",
    "grass",
    "dirt",
    "coarse_dirt",
    "podzol",
    "sand",
    "gravel",
    "",
];

/// "bricks" and "tiles" at the end of a name in the singular, so a material and its stairs share a family.
fn singular(name: &str) -> String {
    if let Some(stem) = name.strip_suffix("bricks") {
        format!("{stem}brick")
    } else if let Some(stem) = name.strip_suffix("tiles") {
        format!("{stem}tile")
    } else {
        name.to_string()
    }
}

/// The group a block is listed with, and its place inside that group.
fn family_of(name: &str, category: Category) -> (String, i32) {
    let p = &*PATTERNS;
    let position = |list: &[&str], item: &str| list.iter().position(|&x| x == item).map_or(-1, |i| i as i32);
    if category == Category::Color {
        if let Some(m) = p.color_prefix.captures(name) {
            let colors: Vec<&str> = COLORS.split('|').collect();
            return (m[2].to_string(), position(&colors, &m[1]));
        }
        let family = match name {
            "terracotta" => "terracotta",
            "glass" => "stained_glass",
            "glass_pane" => "stained_glass_pane",
            other => other,
        };
        return (family.to_string(), -1);
    }
    if category == Category::Wood {
        if let Some(m) = p.wood_name.captures(name) {
            let woods: Vec<&str> = WOODS.split('|').collect();
            let rest = &m[3];
            let part = position(&WOOD_PARTS, rest);
            let shape = position(&SHAPES, rest);
            let rank = if part >= 0 {
                part * 2 + if m.get(1).is_some() { 1 } else { 0 }
            } else if shape >= 0 {
                40 + shape
            } else {
                80
            };
            return (format!("wood:{:02}", position(&woods, &m[2])), rank);
        }
        return ("wood:zz".to_string(), 0);
    }
    for (i, shape) in SHAPES.iter().enumerate() {
        if let Some(stem) = name.strip_suffix(shape).and_then(|s| s.strip_suffix('_')) {
            return (singular(stem), i as i32 + 1);
        }
    }
    (singular(name.strip_suffix("_block").unwrap_or(name)), 0)
}

fn build_palette() -> Vec<PaletteBlock> {
    struct Row {
        block: PaletteBlock,
        family: String,
        rank: i32,
        first: usize,
        category_rank: usize,
    }
    let known_families = FIRST_FAMILIES.len() - 1;
    let mut rows: Vec<Row> = block_defs()
        .iter()
        .filter(|def| !PATTERNS.hidden.is_match(&def.name))
        .map(|def| {
            let name = def.name.as_str();
            let category = category_of(name);
            let (family, rank) = family_of(name, category);
            let first = FIRST_FAMILIES[..known_families].iter().position(|&f| f == family).unwrap_or(known_families);
            let category_rank = CATEGORY_ORDER.iter().position(|&c| c == category).unwrap_or(CATEGORY_ORDER.len());
            Row {
                block: PaletteBlock { name: name.to_string(), label: display_name(name), category, search: name.replace('_', " ") },
                family,
                rank,
                first,
                category_rank,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.category_rank
            .cmp(&b.category_rank)
            .then(a.first.cmp(&b.first))
            .then_with(|| a.family.cmp(&b.family))
            .then(a.rank.cmp(&b.rank))
            .then_with(|| a.block.name.cmp(&b.block.name))
    });
    rows.into_iter().map(|r| r.block).collect()
}

static PALETTE: LazyLock<Vec<PaletteBlock>> = LazyLock::new(build_palette);

/// Every block the palette offers, in the palette's order.
pub fn palette() -> &'static [PaletteBlock] {
    let p: &'static Vec<PaletteBlock> = &PALETTE;
    p
}

/// Blocks matching every word of the query, best matches first.
pub fn search_blocks(query: &str, category: Category) -> Vec<&'static PaletteBlock> {
    let query = query.to_lowercase().replace('_', " ");
    let words: Vec<&str> = query.split_whitespace().collect();
    let pool = palette().iter().filter(|b| category == Category::All || b.category == category);
    if words.is_empty() {
        return pool.collect();
    }
    let mut scored: Vec<(usize, &'static PaletteBlock)> = Vec::new();
    for b in pool {
        let mut score = 0;
        let mut ok = true;
        for w in &words {
            match b.search.find(w) {
                None => {
                    ok = false;
                    break;
                }
                // Matches at the start of the name, or at the start of a word, rank first.
                Some(0) => {}
                Some(at) => score += if b.search.as_bytes()[at - 1] == b' ' { 1 } else { 3 },
            }
        }
        if ok {
            scored.push((score * 100 + b.search.len(), b));
        }
    }
    scored.sort_by_key(|(score, _)| *score);
    scored.into_iter().map(|(_, b)| b).collect()
}

/// The state shown for a block in the palette.
pub fn icon_state(block: &str) -> StateId {
    let mut props: Vec<(&str, &str)> = Vec::new();
    if let Some(def) = block_def(block) {
        if block.ends_with("_stairs") {
            props.push(("facing", "south"));
        }
        if block.ends_with("_fence") || block == "iron_bars" || block.ends_with("_pane") || block.ends_with("_bars") {
            if def.has("east") {
                props.push(("east", "true"));
            }
            if def.has("west") {
                props.push(("west", "true"));
            }
        }
        if block.ends_with("_wall") && def.has("east") {
            props.push(("east", "low"));
            props.push(("west", "low"));
        }
        if block.ends_with("_leaves") {
            props.push(("persistent", "true"));
        }
        if def.allows("facing", "south") && !block.ends_with("_stairs") && !block.ends_with("_door") && !block.ends_with("_trapdoor") {
            // Fronts turn towards the viewer.
            const FRONTED: [&str; 14] = [
                "furnace",
                "smoker",
                "chest",
                "pumpkin",
                "loom",
                "dispenser",
                "dropper",
                "barrel",
                "beehive",
                "bee_nest",
                "lectern",
                "observer",
                "crafter",
                "bookshelf",
            ];
            if FRONTED.iter().any(|f| block.contains(f)) || block.ends_with("lantern") {
                props.push(("facing", "north"));
            }
        }
    }
    state_id(block, &props)
}
