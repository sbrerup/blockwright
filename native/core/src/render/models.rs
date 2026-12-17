//! Turns a block state into drawable quads, following the game's block definition and model
//! files: variants and multipart definitions, model inheritance, element and block rotations,
//! UV locking and tints.

use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::assets::{Assets, ModelElement, ModelVariant, Sprite, TextureRef, When};
use crate::blocks::{state_of, BlockState, StateId, AIR};

pub const DOWN: usize = 0;
pub const UP: usize = 1;
pub const NORTH: usize = 2;
pub const SOUTH: usize = 3;
pub const WEST: usize = 4;
pub const EAST: usize = 5;

pub use crate::placement::{DIR_NAMES, DIR_VEC, OPPOSITE};

pub const LAYER_SOLID: u8 = 0;
pub const LAYER_CUTOUT: u8 = 1;
pub const LAYER_TRANSLUCENT: u8 = 2;

/// Brightness of a face by the direction it points, as the game shades blocks.
pub const FACE_SHADE: [f64; 6] = [0.5, 1.0, 0.8, 0.8, 0.6, 0.6];

#[derive(Clone, Debug)]
pub struct Quad {
    /// Four corners (x, y, z each), in block units 0..1, counter-clockwise seen from the front.
    pub p: [f32; 12],
    /// Atlas coordinates of the four corners.
    pub uv: [f32; 8],
    /// The direction the face points most towards.
    pub dir: u8,
    /// The neighbour that hides this face when it is a full block there, or -1.
    pub cull: i8,
    /// Tint colour as 0xRRGGBB, or -1 for none.
    pub tint: i32,
    pub shade: f64,
    pub layer: u8,
    /// The face lies on the outside of the block's cube (so it takes part in ambient occlusion).
    pub boundary: bool,
    /// For boundary faces: per corner, bit 0 and bit 1 say on which side of the two tangent axes it lies.
    pub corners: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fluid {
    Water,
    Lava,
}

#[derive(Clone, Debug)]
pub struct BakedModel {
    pub quads: Vec<Quad>,
    /// One bit per direction: the block fully covers that side with an opaque face.
    pub occludes: u8,
    /// The block fills its whole cube, opaque or not (fences and panes join up with it).
    pub full: bool,
    /// Bounding box for picking: x0, y0, z0, x1, y1, z1 in block units.
    pub bbox: [f32; 6],
    pub ao: bool,
    /// The fluid the cell holds (also for waterlogged blocks).
    pub fluid: Option<Fluid>,
    /// Fluid surface height in block units.
    pub fluid_height: f32,
}

impl BakedModel {
    fn empty() -> BakedModel {
        BakedModel { quads: Vec::new(), occludes: 0, full: false, bbox: [0.0, 0.0, 0.0, 1.0, 1.0, 1.0], ao: false, fluid: None, fluid_height: 0.0 }
    }
}

// The four corners of each face of a box, in the game's vertex order
// (top-left, bottom-left, bottom-right, top-right seen from outside).
// Each entry picks from/to (0 = from, 1 = to) for x, y, z.
const FACE_CORNERS: [[[u8; 3]; 4]; 6] = [
    // down
    [[0, 0, 1], [0, 0, 0], [1, 0, 0], [1, 0, 1]],
    // up
    [[0, 1, 0], [0, 1, 1], [1, 1, 1], [1, 1, 0]],
    // north
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    // south
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    // west
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
    // east
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
];

/// Texture coordinates (0..16) a face gets from a position when none are given, or when UV-locked.
fn project_uv(dir: usize, x: f64, y: f64, z: f64) -> (f64, f64) {
    match dir {
        DOWN => (x, 16.0 - z),
        UP => (x, z),
        NORTH => (16.0 - x, 16.0 - y),
        SOUTH => (x, 16.0 - y),
        WEST => (z, 16.0 - y),
        _ => (16.0 - z, 16.0 - y),
    }
}

fn dir_of_normal(nx: f64, ny: f64, nz: f64) -> usize {
    let (ax, ay, az) = (nx.abs(), ny.abs(), nz.abs());
    if ay >= ax && ay >= az {
        return if ny < 0.0 { DOWN } else { UP };
    }
    if az >= ax {
        return if nz < 0.0 { NORTH } else { SOUTH };
    }
    if nx < 0.0 {
        WEST
    } else {
        EAST
    }
}

type Vec3 = [f64; 3];

fn rotate_axis(v: Vec3, axis: u8, degrees: f64, origin: Vec3) -> Vec3 {
    if degrees == 0.0 {
        return v;
    }
    let rad = degrees * std::f64::consts::PI / 180.0;
    let (s, c) = rad.sin_cos();
    let x = v[0] - origin[0];
    let y = v[1] - origin[1];
    let z = v[2] - origin[2];
    match axis {
        b'x' => [origin[0] + x, origin[1] + y * c - z * s, origin[2] + y * s + z * c],
        b'y' => [origin[0] + x * c + z * s, origin[1] + y, origin[2] - x * s + z * c],
        _ => [origin[0] + x * c - y * s, origin[1] + x * s + y * c, origin[2] + z],
    }
}

/// Block rotation in quarter turns, as the block definition's x / y / z values ask for.
fn rotate_block(v: Vec3, x_turns: u32, y_turns: u32, z_turns: u32) -> Vec3 {
    let [mut x, mut y, mut z] = v;
    // The game turns the model by the negative angle around each axis: z first, then x, then y.
    for _ in 0..z_turns {
        (x, y) = (y, -x);
    }
    for _ in 0..x_turns {
        (y, z) = (z, -y);
    }
    for _ in 0..y_turns {
        (x, z) = (-z, x);
    }
    [x, y, z]
}

struct ResolvedModel {
    elements: Option<Rc<Vec<ModelElement>>>,
    textures: FxHashMap<String, TextureRef>,
    ao: bool,
}

const GRASS: i32 = 0x91bd59;
const FOLIAGE: i32 = 0x77ab2f;
const WATER: i32 = 0x3f76e4;

fn number_prop(state: &BlockState, key: &str, fallback: f64) -> f64 {
    state.prop(key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(fallback)
}

fn js_round(v: f64) -> i32 {
    (v + 0.5).floor() as i32
}

fn tint_of(state: &BlockState, tint_index: i64) -> i32 {
    let b = state.block.as_str();
    if matches!(b, "grass_block" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "potted_fern" | "sugar_cane" | "bush") {
        return GRASS;
    }
    if b == "birch_leaves" {
        return 0x80a755;
    }
    if b == "spruce_leaves" {
        return 0x619961;
    }
    if b.ends_with("_leaves") {
        return if matches!(b, "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves" | "mangrove_leaves") { FOLIAGE } else { -1 };
    }
    if b == "vine" {
        return FOLIAGE;
    }
    if b == "lily_pad" {
        return 0x208030;
    }
    if matches!(b, "water" | "bubble_column" | "water_cauldron") {
        return WATER;
    }
    if b == "redstone_wire" {
        let power = number_prop(state, "power", 0.0) / 15.0;
        let r = js_round(255.0 * (power * 0.6 + if power > 0.0 { 0.4 } else { 0.3 }));
        let g = js_round(255.0 * (power * power * 0.7 - 0.5).max(0.0));
        let bl = js_round(255.0 * (power * power * 0.6 - 0.7).max(0.0));
        return (r << 16) | (g << 8) | bl;
    }
    if b == "melon_stem" || b == "pumpkin_stem" {
        let age = number_prop(state, "age", 7.0) as i32;
        return ((age * 32) << 16) | ((255 - age * 8) << 8) | (age * 4);
    }
    if b == "attached_melon_stem" || b == "attached_pumpkin_stem" {
        return 0xe0c71c;
    }
    if b == "leaf_litter" {
        return 0xa0703c;
    }
    if b == "pink_petals" || b == "wildflowers" {
        return GRASS;
    }
    if b.starts_with("potted_") {
        return -1;
    }
    // Anything else that asks for a tint is plant-like.
    if tint_index >= 0 && ["grass", "fern", "leaves", "bush", "stem"].iter().any(|w| b.contains(w)) {
        GRASS
    } else {
        -1
    }
}

type Box6 = [f64; 6];

/// Blocks the game draws with code rather than a model: a simple stand-in shape for each.
fn placeholder_boxes(state: &BlockState) -> Vec<Box6> {
    let b = state.block.as_str();
    let facing = state.prop_or_empty("facing");
    // A flat box against the wall behind a wall-mounted block.
    let on_wall = |depth: f64, x0: f64, y0: f64, x1: f64, y1: f64| -> Box6 {
        match facing {
            "south" => [x0, y0, 0.0, x1, y1, depth],
            "west" => [16.0 - depth, y0, x0, 16.0, y1, x1],
            "east" => [0.0, y0, x0, depth, y1, x1],
            _ => [x0, y0, 16.0 - depth, x1, y1, 16.0],
        }
    };
    if b.ends_with("chest") {
        return vec![[1.0, 0.0, 1.0, 15.0, 14.0, 15.0]];
    }
    if b.ends_with("_bed") {
        return vec![[0.0, 3.0, 0.0, 16.0, 9.0, 16.0]];
    }
    if b.ends_with("wall_hanging_sign") {
        return vec![[1.0, 0.0, 7.0, 15.0, 10.0, 9.0], [0.0, 14.0, 6.0, 16.0, 16.0, 10.0]];
    }
    if b.ends_with("hanging_sign") {
        return vec![[1.0, 0.0, 7.0, 15.0, 10.0, 9.0]];
    }
    if b.ends_with("wall_sign") {
        return vec![on_wall(2.0, 0.0, 4.5, 16.0, 12.5)];
    }
    if b.ends_with("_sign") {
        return vec![[0.0, 9.0, 7.0, 16.0, 17.0, 9.0], [7.3, 0.0, 7.3, 8.7, 9.0, 8.7]];
    }
    if b.ends_with("wall_banner") {
        return vec![on_wall(1.0, 1.0, -12.0, 15.0, 14.0)];
    }
    if b.ends_with("_banner") {
        return vec![[1.0, 4.0, 7.5, 15.0, 30.0, 8.5], [7.3, 0.0, 7.3, 8.7, 28.0, 8.7]];
    }
    if b.ends_with("wall_head") || b.ends_with("wall_skull") {
        return vec![on_wall(8.0, 4.0, 4.0, 12.0, 12.0)];
    }
    if b.ends_with("_head") || b.ends_with("_skull") {
        return vec![[4.0, 0.0, 4.0, 12.0, 8.0, 12.0]];
    }
    if b == "conduit" {
        return vec![[5.0, 5.0, 5.0, 11.0, 11.0, 11.0]];
    }
    if b == "decorated_pot" {
        return vec![[1.0, 0.0, 1.0, 15.0, 16.0, 15.0]];
    }
    if b == "bell" {
        return vec![[5.0, 6.0, 5.0, 11.0, 13.0, 11.0], [4.0, 4.0, 4.0, 12.0, 6.0, 12.0]];
    }
    if b.ends_with("shulker_box") {
        return vec![[0.0, 0.0, 0.0, 16.0, 16.0, 16.0]];
    }
    if b.ends_with("copper_golem_statue") {
        return vec![[4.0, 0.0, 4.0, 12.0, 14.0, 12.0]];
    }
    if b == "end_portal" {
        return vec![[0.0, 6.0, 0.0, 16.0, 12.0, 16.0]];
    }
    if b == "end_gateway" {
        return vec![[0.0, 0.0, 0.0, 16.0, 16.0, 16.0]];
    }
    vec![[2.0, 0.0, 2.0, 14.0, 14.0, 14.0]]
}

const INVISIBLE: [&str; 7] = ["air", "cave_air", "void_air", "barrier", "light", "structure_void", "moving_piston"];

/// Small flowers and plants that get a little stand-in box when the game's models are not there.
fn is_small_plant(b: &str) -> bool {
    matches!(b, "dandelion" | "poppy" | "allium" | "azure_bluet" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley" | "short_grass" | "fern" | "dead_bush")
        || (b.ends_with("_tulip") && b.len() > 6)
        || (b.ends_with("_orchid") && b.len() > 7)
}

fn quarter_turns(degrees: f64) -> u32 {
    (((degrees / 90.0) % 4.0 + 4.0) % 4.0) as u32
}

pub struct Bakery {
    pub assets: Assets,
    baked: Vec<Option<Rc<BakedModel>>>,
    resolved: FxHashMap<String, Option<Rc<ResolvedModel>>>,
    empty: Rc<BakedModel>,
}

impl Bakery {
    pub fn new(assets: Assets) -> Bakery {
        Bakery { assets, baked: Vec::new(), resolved: FxHashMap::default(), empty: Rc::new(BakedModel::empty()) }
    }

    /// The drawable model of a block state; built on first use.
    pub fn model(&mut self, id: StateId) -> Rc<BakedModel> {
        if id == AIR {
            return self.empty.clone();
        }
        let at = id as usize;
        if let Some(Some(m)) = self.baked.get(at) {
            return m.clone();
        }
        let m = Rc::new(self.bake(state_of(id)));
        if self.baked.len() <= at {
            self.baked.resize(at + 1, None);
        }
        self.baked[at] = Some(m.clone());
        m
    }

    fn resolve(&mut self, model_id: &str) -> Option<Rc<ResolvedModel>> {
        let id = model_id.strip_prefix("minecraft:").unwrap_or(model_id);
        if let Some(cached) = self.resolved.get(id) {
            return cached.clone();
        }
        let mut elements: Option<Rc<Vec<ModelElement>>> = None;
        let mut textures: FxHashMap<String, TextureRef> = FxHashMap::default();
        let mut ao: Option<bool> = None;
        let mut cur: Option<&str> = Some(id);
        let mut found = false;
        for _ in 0..32 {
            let Some(name) = cur else { break };
            let Some(model) = self.assets.models.get(name.strip_prefix("minecraft:").unwrap_or(name)) else { break };
            found = true;
            if elements.is_none() {
                if let Some(e) = &model.elements {
                    elements = Some(e.clone());
                }
            }
            for (k, v) in &model.textures {
                if !textures.contains_key(k) {
                    textures.insert(k.clone(), v.clone());
                }
            }
            if ao.is_none() {
                ao = model.ambientocclusion;
            }
            cur = model.parent.as_deref();
        }
        let result = found.then(|| Rc::new(ResolvedModel { elements, textures, ao: ao.unwrap_or(true) }));
        self.resolved.insert(id.to_string(), result.clone());
        result
    }

    /// The sprite a texture reference of a model ends up at, and whether it draws as translucent.
    fn texture(&mut self, textures: &FxHashMap<String, TextureRef>, reference: &str) -> (Sprite, bool) {
        // A face names a texture variable of its model, with or without the leading "#"
        // (the game's own heavy core model leaves it out).
        let mut value: Option<TextureRef> = match reference.strip_prefix('#') {
            Some(_) => Some(TextureRef::Name(reference.to_string())),
            None => Some(textures.get(reference).cloned().unwrap_or_else(|| TextureRef::Name(reference.to_string()))),
        };
        let mut forced = false;
        for _ in 0..16 {
            let name = match value {
                Some(TextureRef::Sprite { sprite, force_translucent }) => {
                    forced = forced || force_translucent;
                    sprite
                }
                Some(TextureRef::Name(name)) => name,
                None => break,
            };
            match name.strip_prefix('#') {
                None => {
                    return match self.assets.sprite(&name) {
                        Some(sprite) => (sprite, forced || sprite.translucent),
                        None => (self.assets.missing, false),
                    };
                }
                Some(key) => value = textures.get(key).cloned(),
            }
        }
        (self.assets.missing, false)
    }

    fn variants_for(&self, state: &BlockState) -> Vec<ModelVariant> {
        let Some(def) = self.assets.block_defs.get(&state.block) else { return Vec::new() };
        let mut out = Vec::new();
        for (wanted, variant) in &def.variants {
            if wanted.iter().all(|(k, v)| state.prop(k) == Some(v.as_str())) {
                out.push(variant.clone());
                break;
            }
        }
        for (when, variant) in &def.multipart {
            if when.as_ref().is_none_or(|w| matches_when(w, state)) {
                out.push(variant.clone());
            }
        }
        out
    }

    fn bake(&mut self, state: &BlockState) -> BakedModel {
        let block = state.block.as_str();
        if INVISIBLE.contains(&block) {
            return BakedModel::empty();
        }
        let mut quads: Vec<Quad> = Vec::new();
        let mut ao = true;
        let mut any_model = false;

        if state.is_vanilla() && !self.assets.fallback {
            for variant in self.variants_for(state) {
                let Some(model) = self.resolve(&variant.model) else { continue };
                any_model = true;
                if !model.ao {
                    ao = false;
                }
                let elements = model.elements.clone().unwrap_or_default();
                if elements.is_empty() {
                    // Drawn by code in the game: stand in with a simple shape in the block's particle texture.
                    if block != "water" && block != "lava" && block != "bubble_column" {
                        let missing = self.assets.missing;
                        let particle = if model.textures.contains_key("particle") { Some(self.texture(&model.textures, "#particle").0) } else { None };
                        let sprite = match particle {
                            Some(sprite) if sprite != missing => sprite,
                            _ => self.assets.color_tile(block),
                        };
                        for b in placeholder_boxes(state) {
                            add_box(&mut quads, b, &sprite, LAYER_SOLID);
                        }
                    }
                    continue;
                }
                self.add_elements(&mut quads, &elements, &model.textures, &variant, state);
            }
        }

        if !any_model && block != "water" && block != "lava" {
            self.add_fallback(&mut quads, state);
        }

        finish(quads, state, ao)
    }

    /// Plain coloured shapes, for when the game's models are not available or a block is unknown.
    fn add_fallback(&mut self, quads: &mut Vec<Quad>, state: &BlockState) {
        let b = state.block.as_str();
        let sprite = if state.is_vanilla() && state.def.is_some() { self.assets.color_tile(b) } else { self.assets.missing };
        let p = |key: &str| state.prop_or_empty(key);
        let joined = |key: &str| {
            let v = p(key);
            !v.is_empty() && v != "false" && v != "none"
        };
        let mut boxes: Vec<Box6>;
        if b.ends_with("_slab") {
            boxes = vec![match p("type") {
                "top" => [0.0, 8.0, 0.0, 16.0, 16.0, 16.0],
                "double" => [0.0, 0.0, 0.0, 16.0, 16.0, 16.0],
                _ => [0.0, 0.0, 0.0, 16.0, 8.0, 16.0],
            }];
        } else if b.ends_with("_stairs") {
            let top = p("half") == "top";
            let base: Box6 = if top { [0.0, 8.0, 0.0, 16.0, 16.0, 16.0] } else { [0.0, 0.0, 0.0, 16.0, 8.0, 16.0] };
            let y0 = if top { 0.0 } else { 8.0 };
            let step: Box6 = match p("facing") {
                "east" => [8.0, y0, 0.0, 16.0, y0 + 8.0, 16.0],
                "west" => [0.0, y0, 0.0, 8.0, y0 + 8.0, 16.0],
                "south" => [0.0, y0, 8.0, 16.0, y0 + 8.0, 16.0],
                _ => [0.0, y0, 0.0, 16.0, y0 + 8.0, 8.0],
            };
            boxes = vec![base, step];
        } else if b.ends_with("_carpet") || b == "snow" || b.ends_with("pressure_plate") {
            let h = if b == "snow" { number_prop(state, "layers", 1.0) * 2.0 } else { 1.0 };
            boxes = vec![[0.0, 0.0, 0.0, 16.0, h, 16.0]];
        } else if b.ends_with("_fence") || b.ends_with("_wall") {
            let w = if b.ends_with("_wall") { 4.0 } else { 6.0 };
            boxes = vec![[w, 0.0, w, 16.0 - w, 16.0, 16.0 - w]];
            if joined("north") {
                boxes.push([7.0, 6.0, 0.0, 9.0, 15.0, 8.0]);
            }
            if joined("south") {
                boxes.push([7.0, 6.0, 8.0, 9.0, 15.0, 16.0]);
            }
            if joined("west") {
                boxes.push([0.0, 6.0, 7.0, 8.0, 15.0, 9.0]);
            }
            if joined("east") {
                boxes.push([8.0, 6.0, 7.0, 16.0, 15.0, 9.0]);
            }
        } else if b.ends_with("_pane") || b == "iron_bars" || b.ends_with("_bars") {
            boxes = vec![[7.0, 0.0, 7.0, 9.0, 16.0, 9.0]];
            if p("north") == "true" {
                boxes.push([7.0, 0.0, 0.0, 9.0, 16.0, 7.0]);
            }
            if p("south") == "true" {
                boxes.push([7.0, 0.0, 9.0, 9.0, 16.0, 16.0]);
            }
            if p("west") == "true" {
                boxes.push([0.0, 0.0, 7.0, 7.0, 16.0, 9.0]);
            }
            if p("east") == "true" {
                boxes.push([9.0, 0.0, 7.0, 16.0, 16.0, 9.0]);
            }
        } else if b.ends_with("_trapdoor") {
            boxes = vec![if p("half") == "top" { [0.0, 13.0, 0.0, 16.0, 16.0, 16.0] } else { [0.0, 0.0, 0.0, 16.0, 3.0, 16.0] }];
        } else if b.ends_with("torch") || b.ends_with("_sapling") || b.ends_with("candle") || is_small_plant(b) {
            boxes = vec![[6.0, 0.0, 6.0, 10.0, 10.0, 10.0]];
        } else if b.ends_with("_door") {
            boxes = vec![match p("facing") {
                "east" => [0.0, 0.0, 0.0, 3.0, 16.0, 16.0],
                "west" => [13.0, 0.0, 0.0, 16.0, 16.0, 16.0],
                "south" => [0.0, 0.0, 0.0, 16.0, 16.0, 3.0],
                _ => [0.0, 0.0, 13.0, 16.0, 16.0, 16.0],
            }];
        } else {
            boxes = vec![[0.0, 0.0, 0.0, 16.0, 16.0, 16.0]];
        }
        for b in boxes {
            add_box(quads, b, &sprite, LAYER_SOLID);
        }
    }

    fn add_elements(
        &mut self,
        quads: &mut Vec<Quad>,
        elements: &[ModelElement],
        textures: &FxHashMap<String, TextureRef>,
        variant: &ModelVariant,
        state: &BlockState,
    ) {
        let x_turns = quarter_turns(variant.x);
        let y_turns = quarter_turns(variant.y);
        let z_turns = quarter_turns(variant.z);
        let rotated = x_turns != 0 || y_turns != 0 || z_turns != 0;
        let center: Vec3 = [8.0, 8.0, 8.0];

        for el in elements {
            let from = el.from;
            let to = el.to;
            for face in &el.faces {
                let dir = face.dir;
                let corners = &FACE_CORNERS[dir];
                let (sprite, translucent) = self.texture(textures, &face.texture);

                // Texture coordinates of the four corners, before any rotation of the geometry.
                let quarter = quarter_turns(face.rotation) as usize;
                let mut us = [0.0f64; 4];
                let mut vs = [0.0f64; 4];
                let mut positions: [Vec3; 4] = [[0.0; 3]; 4];
                for i in 0..4 {
                    let c = corners[i];
                    let pos: Vec3 = [if c[0] != 0 { to[0] } else { from[0] }, if c[1] != 0 { to[1] } else { from[1] }, if c[2] != 0 { to[2] } else { from[2] }];
                    positions[i] = pos;
                    if let Some(rect) = face.uv {
                        let k = (i + quarter) & 3;
                        us[i] = if k == 0 || k == 1 { rect[0] } else { rect[2] };
                        vs[i] = if k == 0 || k == 3 { rect[1] } else { rect[3] };
                    } else {
                        (us[i], vs[i]) = project_uv(dir, pos[0], pos[1], pos[2]);
                    }
                }
                if face.uv.is_none() && quarter != 0 {
                    // Rotation without explicit coordinates: shift which corner gets which coordinate.
                    let (u0, v0) = (us, vs);
                    for i in 0..4 {
                        us[i] = u0[(i + quarter) & 3];
                        vs[i] = v0[(i + quarter) & 3];
                    }
                }

                // Element rotation.
                if let Some(rot) = &el.rotation {
                    let origin = rot.origin.unwrap_or(center);
                    let axis = rot.axis.as_deref().and_then(|a| a.bytes().next()).filter(|a| matches!(a, b'x' | b'y' | b'z'));
                    let angle = rot.angle.filter(|a| *a != 0.0);
                    for v in positions.iter_mut() {
                        if let (Some(axis), Some(angle)) = (axis, angle) {
                            *v = rotate_axis(*v, axis, angle, origin);
                            if rot.rescale {
                                let scale = 1.0 / (angle.abs() * std::f64::consts::PI / 180.0).cos();
                                if axis != b'x' {
                                    v[0] = origin[0] + (v[0] - origin[0]) * scale;
                                }
                                if axis != b'y' {
                                    v[1] = origin[1] + (v[1] - origin[1]) * scale;
                                }
                                if axis != b'z' {
                                    v[2] = origin[2] + (v[2] - origin[2]) * scale;
                                }
                            }
                        } else {
                            if let Some(x) = rot.x {
                                *v = rotate_axis(*v, b'x', x, origin);
                            }
                            if let Some(y) = rot.y {
                                *v = rotate_axis(*v, b'y', y, origin);
                            }
                            if let Some(z) = rot.z {
                                *v = rotate_axis(*v, b'z', z, origin);
                            }
                        }
                    }
                }

                // Block rotation from the block definition.
                let mut cull: i8 = face.cullface.map_or(-1, |c| c as i8);
                if rotated {
                    for v in positions.iter_mut() {
                        let r = rotate_block([v[0] - 8.0, v[1] - 8.0, v[2] - 8.0], x_turns, y_turns, z_turns);
                        *v = [r[0] + 8.0, r[1] + 8.0, r[2] + 8.0];
                    }
                    if cull >= 0 {
                        let d = DIR_VEC[cull as usize];
                        let r = rotate_block([d[0] as f64, d[1] as f64, d[2] as f64], x_turns, y_turns, z_turns);
                        cull = dir_of_normal(r[0], r[1], r[2]) as i8;
                    }
                }

                // Face normal from the final geometry.
                let [a, b, c, d] = positions;
                let e1 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let e2 = [d[0] - b[0], d[1] - b[1], d[2] - b[2]];
                let nx = e1[1] * e2[2] - e1[2] * e2[1];
                let ny = e1[2] * e2[0] - e1[0] * e2[2];
                let nz = e1[0] * e2[1] - e1[1] * e2[0];
                let final_dir = if nx == 0.0 && ny == 0.0 && nz == 0.0 { dir } else { dir_of_normal(nx, ny, nz) };

                if variant.uvlock && rotated {
                    for i in 0..4 {
                        let v = positions[i];
                        (us[i], vs[i]) = project_uv(final_dir, clamp16(v[0]), clamp16(v[1]), clamp16(v[2]));
                    }
                }

                let mut p = [0.0f32; 12];
                let mut uv = [0.0f32; 8];
                // Pull the coordinates a hair towards the middle of the face so neighbouring tiles never bleed in.
                let cu = (us[0] + us[1] + us[2] + us[3]) / 4.0;
                let cv = (vs[0] + vs[1] + vs[2] + vs[3]) / 4.0;
                for i in 0..4 {
                    p[i * 3] = (positions[i][0] / 16.0) as f32;
                    p[i * 3 + 1] = (positions[i][1] / 16.0) as f32;
                    p[i * 3 + 2] = (positions[i][2] / 16.0) as f32;
                    let u = us[i] + sign(cu - us[i]) * 0.01;
                    let v = vs[i] + sign(cv - vs[i]) * 0.01;
                    uv[i * 2] = (sprite.u0 + ((sprite.u1 - sprite.u0) * u) / 16.0) as f32;
                    uv[i * 2 + 1] = (sprite.v0 + ((sprite.v1 - sprite.v0) * v) / 16.0) as f32;
                }

                let shade_dir = el.shade_direction_override.unwrap_or(final_dir);
                let shade = if el.shade { FACE_SHADE[shade_dir] } else { 1.0 };
                let layer = if translucent {
                    LAYER_TRANSLUCENT
                } else if sprite.cutout {
                    LAYER_CUTOUT
                } else {
                    LAYER_SOLID
                };
                let tint = match face.tintindex {
                    Some(index) if index >= 0 => tint_of(state, index),
                    _ => -1,
                };
                quads.push(make_quad(p, uv, final_dir, cull, tint, shade, layer));
            }
        }
    }
}

/// `Math.sign`: 0 stays 0.
fn sign(v: f64) -> f64 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn add_box(quads: &mut Vec<Quad>, b: Box6, sprite: &Sprite, layer: u8) {
    let from = [b[0], b[1], b[2]];
    let to = [b[3], b[4], b[5]];
    for dir in 0..6 {
        let corners = &FACE_CORNERS[dir];
        let mut p = [0.0f32; 12];
        let mut uv = [0.0f32; 8];
        for i in 0..4 {
            let c = corners[i];
            let x = if c[0] != 0 { to[0] } else { from[0] };
            let y = if c[1] != 0 { to[1] } else { from[1] };
            let z = if c[2] != 0 { to[2] } else { from[2] };
            p[i * 3] = (x / 16.0) as f32;
            p[i * 3 + 1] = (y / 16.0) as f32;
            p[i * 3 + 2] = (z / 16.0) as f32;
            let (u, v) = project_uv(dir, clamp16(x), clamp16(y), clamp16(z));
            uv[i * 2] = (sprite.u0 + ((sprite.u1 - sprite.u0) * u) / 16.0) as f32;
            uv[i * 2 + 1] = (sprite.v0 + ((sprite.v1 - sprite.v0) * v) / 16.0) as f32;
        }
        quads.push(make_quad(p, uv, dir, -1, -1, FACE_SHADE[dir], layer));
    }
}

fn finish(mut quads: Vec<Quad>, state: &BlockState, ao: bool) -> BakedModel {
    let mut occludes = 0u8;
    let mut sides = 0u8;
    let mut bbox = [f32::INFINITY, f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    for q in quads.iter_mut() {
        for i in 0..4 {
            for a in 0..3 {
                let v = q.p[i * 3 + a];
                if v < bbox[a] {
                    bbox[a] = v;
                }
                if v > bbox[a + 3] {
                    bbox[a + 3] = v;
                }
            }
        }
        if q.boundary && covers_face(q) {
            sides |= 1 << q.dir;
            if q.layer == LAYER_SOLID {
                occludes |= 1 << q.dir;
                // A face that fills its side is hidden by a full neighbour even when the model does not say so.
                if q.cull < 0 {
                    q.cull = q.dir as i8;
                }
            }
        }
    }
    if quads.is_empty() {
        bbox = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    }
    for a in 0..3 {
        // Give flat shapes a little thickness so they can be picked.
        if bbox[a + 3] - bbox[a] < 0.03 {
            bbox[a] -= 0.03;
            bbox[a + 3] += 0.03;
        }
        bbox[a] = bbox[a].max(0.0);
        bbox[a + 3] = bbox[a + 3].min(1.0);
    }

    let mut fluid = None;
    let mut fluid_height = 0.0f64;
    let b = state.block.as_str();
    if b == "water" || b == "lava" {
        fluid = Some(if b == "water" { Fluid::Water } else { Fluid::Lava });
        let level = number_prop(state, "level", 0.0);
        fluid_height = if level >= 8.0 {
            1.0
        } else if level == 0.0 {
            14.0 / 16.0
        } else {
            ((8.0 - level) / 9.0) * (15.0 / 16.0) + 1.0 / 32.0
        };
        bbox = [0.0, 0.0, 0.0, 1.0, fluid_height as f32, 1.0];
    } else if state.is("waterlogged", "true") || matches!(b, "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass") {
        fluid = Some(Fluid::Water);
        fluid_height = 14.0 / 16.0;
    }

    BakedModel { quads, occludes, full: sides == 63, bbox, ao, fluid, fluid_height: fluid_height as f32 }
}

fn clamp16(v: f64) -> f64 {
    v.clamp(0.0, 16.0)
}

fn matches_when(when: &When, state: &BlockState) -> bool {
    match when {
        When::Or(list) => list.iter().any(|w| matches_when(w, state)),
        When::And(list) => list.iter().all(|w| matches_when(w, state)),
        When::Props(props) => props.iter().all(|p| match state.prop(&p.key) {
            None => false,
            Some(actual) => p.values.iter().any(|v| v == actual) != p.negate,
        }),
    }
}

const EPS: f32 = 1e-4;

fn make_quad(p: [f32; 12], uv: [f32; 8], dir: usize, cull: i8, tint: i32, shade: f64, layer: u8) -> Quad {
    // Does the face lie flat on the outer side of the block's cube in its direction?
    let normal_axis = if dir < 2 {
        1
    } else if dir < 4 {
        2
    } else {
        0
    };
    let plane = (dir & 1) as f32;
    let boundary = (0..4).all(|i| (p[i * 3 + normal_axis] - plane).abs() <= EPS);
    let mut corners = [0u8; 4];
    if boundary {
        let (t1, t2) = tangent_axes(dir);
        let mut c1 = 0.0f32;
        let mut c2 = 0.0f32;
        for i in 0..4 {
            c1 += p[i * 3 + t1];
            c2 += p[i * 3 + t2];
        }
        c1 /= 4.0;
        c2 /= 4.0;
        for i in 0..4 {
            corners[i] = u8::from(p[i * 3 + t1] > c1) | (u8::from(p[i * 3 + t2] > c2) << 1);
        }
    }
    Quad { p, uv, dir: dir as u8, cull, tint, shade, layer, boundary, corners }
}

/// Whether a boundary quad spans the whole side of the block.
fn covers_face(q: &Quad) -> bool {
    let (b1, b2) = tangent_axes(q.dir as usize);
    let (mut min1, mut max1, mut min2, mut max2) = (1.0f32, 0.0f32, 1.0f32, 0.0f32);
    for i in 0..4 {
        let v1 = q.p[i * 3 + b1];
        let v2 = q.p[i * 3 + b2];
        min1 = min1.min(v1);
        max1 = max1.max(v1);
        min2 = min2.min(v2);
        max2 = max2.max(v2);
    }
    min1 < EPS && min2 < EPS && max1 > 1.0 - EPS && max2 > 1.0 - EPS
}

/// The two tangent axes of a face direction, as used by `Quad::corners`.
pub fn tangent_axes(dir: usize) -> (usize, usize) {
    (if dir < 4 { 0 } else { 2 }, if dir < 2 { 2 } else { 1 })
}
