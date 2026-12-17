//! Block appearance data: block definitions, models and the texture atlas.
//!
//! The game's own models and textures are not part of this project. The application fetches
//! them at run time from the public mcmeta mirror of the game's assets and keeps them in the
//! user's cache folder. When that is not possible the editor falls back to plain coloured blocks.

use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

use rustc_hash::FxHashMap;
use serde::Deserialize;
use serde_json::Value;

use crate::blocks::data_version_id;

const MIRROR: &str = "https://raw.githubusercontent.com/misode/mcmeta";
/// Rows of 16-pixel tiles appended below the atlas for generated tiles.
const EXTRA_ROWS: u32 = 16;

/// The files that make up the assets of one game version: the name they are kept under, and where they come from.
pub fn asset_files(version: &str) -> [(&'static str, String); 4] {
    [
        ("block_definitions.json", format!("{MIRROR}/{version}-summary/assets/block_definition/data.min.json")),
        ("models.json", format!("{MIRROR}/{version}-summary/assets/model/data.min.json")),
        ("atlas.json", format!("{MIRROR}/{version}-atlas/blocks/data.min.json")),
        ("atlas.png", format!("{MIRROR}/{version}-atlas/blocks/atlas.png")),
    ]
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum TextureRef {
    Name(String),
    Sprite {
        sprite: String,
        #[serde(default)]
        force_translucent: bool,
    },
}

#[derive(Clone, Debug)]
pub struct ModelFace {
    /// The direction the face points before any rotation (0 down … 5 east).
    pub dir: usize,
    pub texture: String,
    pub uv: Option<[f64; 4]>,
    /// The neighbour that hides the face, as a direction.
    pub cullface: Option<usize>,
    /// Texture rotation in degrees.
    pub rotation: f64,
    pub tintindex: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ElementRotation {
    pub origin: Option<[f64; 3]>,
    pub axis: Option<String>,
    pub angle: Option<f64>,
    #[serde(default)]
    pub rescale: bool,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct ModelElement {
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub rotation: Option<ElementRotation>,
    pub shade: bool,
    pub shade_direction_override: Option<usize>,
    pub faces: Vec<ModelFace>,
}

#[derive(Clone, Debug, Default)]
pub struct ModelJson {
    pub parent: Option<String>,
    pub textures: FxHashMap<String, TextureRef>,
    pub elements: Option<Rc<Vec<ModelElement>>>,
    pub ambientocclusion: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct ModelVariant {
    pub model: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub uvlock: bool,
}

/// The condition of one part of a multipart block definition.
#[derive(Clone, Debug)]
pub enum When {
    Or(Vec<When>),
    And(Vec<When>),
    /// Every property must have one of the listed values (or none of them, when negated).
    Props(Vec<WhenProp>),
}

#[derive(Clone, Debug)]
pub struct WhenProp {
    pub key: String,
    pub values: Vec<String>,
    pub negate: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BlockDefinition {
    /// In the file's order: the properties a variant asks for, and its model.
    pub variants: Vec<(Vec<(String, String)>, ModelVariant)>,
    pub multipart: Vec<(Option<When>, ModelVariant)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
    /// Normalised atlas coordinates of the first frame; v runs downwards.
    pub u0: f64,
    pub v0: f64,
    pub u1: f64,
    pub v1: f64,
    /// Has fully transparent pixels.
    pub cutout: bool,
    /// Is mostly made of partly transparent pixels.
    pub translucent: bool,
}

static COLORS: LazyLock<FxHashMap<String, u32>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../../src/data/colors.json")).expect("colors.json is valid"));

/// A block's representative colour as 0xRRGGBB.
pub fn block_color(block: &str) -> u32 {
    COLORS.get(block).copied().unwrap_or(0x9a9aa3)
}

const DIR_NAMES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

fn dir_index(name: &str) -> Option<usize> {
    DIR_NAMES.iter().position(|&d| d == name)
}

fn number(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn vec3(v: Option<&Value>) -> Option<[f64; 3]> {
    let a = v?.as_array()?;
    Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
}

fn parse_element(v: &Value) -> Option<ModelElement> {
    let from = vec3(v.get("from"))?;
    let to = vec3(v.get("to"))?;
    let mut faces = Vec::new();
    if let Some(map) = v.get("faces").and_then(Value::as_object) {
        for (name, face) in map {
            let Some(dir) = dir_index(name) else { continue };
            let Some(texture) = face.get("texture").and_then(Value::as_str) else { continue };
            let uv = face.get("uv").and_then(Value::as_array).and_then(|a| {
                if a.len() < 4 {
                    return None;
                }
                Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?])
            });
            faces.push(ModelFace {
                dir,
                texture: texture.to_string(),
                uv,
                cullface: face.get("cullface").and_then(Value::as_str).and_then(dir_index),
                rotation: number(face.get("rotation")).unwrap_or(0.0),
                tintindex: face.get("tintindex").and_then(Value::as_f64).map(|n| n as i64),
            });
        }
    }
    Some(ModelElement {
        from,
        to,
        rotation: v.get("rotation").and_then(|r| serde_json::from_value(r.clone()).ok()),
        shade: v.get("shade").and_then(Value::as_bool).unwrap_or(true),
        shade_direction_override: v.get("shade_direction_override").and_then(Value::as_str).and_then(dir_index),
        faces,
    })
}

fn parse_model(v: &Value) -> ModelJson {
    let mut textures = FxHashMap::default();
    if let Some(map) = v.get("textures").and_then(Value::as_object) {
        for (key, value) in map {
            if let Ok(t) = serde_json::from_value::<TextureRef>(value.clone()) {
                textures.insert(key.clone(), t);
            }
        }
    }
    ModelJson {
        parent: v.get("parent").and_then(Value::as_str).map(str::to_string),
        textures,
        elements: v.get("elements").and_then(Value::as_array).map(|list| Rc::new(list.iter().filter_map(parse_element).collect())),
        ambientocclusion: v.get("ambientocclusion").and_then(Value::as_bool),
    }
}

/// A variant, or the first of a list of weighted variants.
fn parse_variant(v: &Value) -> Option<ModelVariant> {
    let v = match v {
        Value::Array(list) => list.first()?,
        other => other,
    };
    Some(ModelVariant {
        model: v.get("model")?.as_str()?.to_string(),
        x: number(v.get("x")).unwrap_or(0.0),
        y: number(v.get("y")).unwrap_or(0.0),
        z: number(v.get("z")).unwrap_or(0.0),
        uvlock: v.get("uvlock").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn parse_when(v: &Value) -> Option<When> {
    let map = v.as_object()?;
    if let Some(list) = map.get("OR").and_then(Value::as_array) {
        return Some(When::Or(list.iter().filter_map(parse_when).collect()));
    }
    if let Some(list) = map.get("AND").and_then(Value::as_array) {
        return Some(When::And(list.iter().filter_map(parse_when).collect()));
    }
    let mut props = Vec::new();
    for (key, expected) in map {
        let text = match expected {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let (negate, text) = match text.strip_prefix('!') {
            Some(rest) => (true, rest.to_string()),
            None => (false, text),
        };
        props.push(WhenProp { key: key.clone(), values: text.split('|').map(str::to_string).collect(), negate });
    }
    Some(When::Props(props))
}

fn parse_block_definition(v: &Value) -> BlockDefinition {
    let mut def = BlockDefinition::default();
    if let Some(map) = v.get("variants").and_then(Value::as_object) {
        for (key, value) in map {
            let Some(variant) = parse_variant(value) else { continue };
            let mut wanted = Vec::new();
            let mut ok = true;
            if !key.is_empty() {
                for kv in key.split(',') {
                    match kv.split_once('=') {
                        Some((k, val)) => wanted.push((k.to_string(), val.to_string())),
                        None => ok = false,
                    }
                }
            }
            if ok {
                def.variants.push((wanted, variant));
            }
        }
    }
    if let Some(list) = v.get("multipart").and_then(Value::as_array) {
        for part in list {
            let Some(variant) = part.get("apply").and_then(parse_variant) else { continue };
            def.multipart.push((part.get("when").and_then(parse_when), variant));
        }
    }
    def
}

/// Decodes a PNG into 8-bit RGBA rows, top row first.
pub fn decode_png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(bytes);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| format!("not a readable image: {e}"))?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| format!("not a readable image: {e}"))?;
    buf.truncate(info.buffer_size());
    let (w, h) = (info.width, info.height);
    let count = w as usize * h as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(count * 4);
            for px in buf.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(count * 4);
            for &g in &buf {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(count * 4);
            for px in buf.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            out
        }
        png::ColorType::Indexed => return Err("the image kept its palette".to_string()),
    };
    if rgba.len() != count * 4 {
        return Err("the image has an unexpected size".to_string());
    }
    Ok((w, h, rgba))
}

pub struct Assets {
    pub version: String,
    pub block_defs: FxHashMap<String, BlockDefinition>,
    pub models: FxHashMap<String, ModelJson>,
    rects: FxHashMap<String, [u32; 4]>,
    /// True when the game's assets could not be loaded and blocks are drawn as plain colours.
    pub fallback: bool,
    width: u32,
    height: u32,
    atlas_height: u32,
    /// RGBA, top row first: the atlas, and below it the generated tiles.
    pixels: Vec<u8>,
    sprites: FxHashMap<String, Sprite>,
    next_extra: u32,
    /// Bumped when a generated tile is drawn, so the GPU texture can be refreshed.
    pub texture_version: u64,
    pub missing: Sprite,
    pub white: Sprite,
}

impl Assets {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        version: &str,
        block_defs: FxHashMap<String, BlockDefinition>,
        models: FxHashMap<String, ModelJson>,
        rects: FxHashMap<String, [u32; 4]>,
        image: Option<Vec<u8>>,
        width: u32,
        height: u32,
        fallback: bool,
    ) -> Assets {
        let total_height = height + EXTRA_ROWS * 16;
        let mut pixels = vec![0u8; width as usize * total_height as usize * 4];
        if let Some(image) = image {
            let n = image.len().min(width as usize * height as usize * 4);
            pixels[..n].copy_from_slice(&image[..n]);
        }
        let blank = Sprite { u0: 0.0, v0: 0.0, u1: 0.0, v1: 0.0, cutout: false, translucent: false };
        let mut assets = Assets {
            version: version.to_string(),
            block_defs,
            models,
            rects,
            fallback,
            width,
            height: total_height,
            atlas_height: height,
            pixels,
            sprites: FxHashMap::default(),
            next_extra: 0,
            texture_version: 0,
            missing: blank,
            white: blank,
        };
        assets.missing = assets.make_tile("missing", |px, py| if (px < 8) == (py < 8) { [0, 0, 0, 255] } else { [0xf8, 0, 0xf8, 255] });
        assets.white = assets.make_tile("white", |_, _| [255, 255, 255, 255]);
        assets
    }

    /// Plain coloured blocks, for when the game's assets are not there.
    pub fn fallback() -> Assets {
        Assets::new(data_version_id(), FxHashMap::default(), FxHashMap::default(), FxHashMap::default(), None, 1024, 0, true)
    }

    /// The assets of a game version from the contents of its four files (see [`asset_files`]).
    pub fn from_files(version: &str, block_definitions: &[u8], models: &[u8], atlas_rects: &[u8], atlas_png: &[u8]) -> Result<Assets, String> {
        let defs: serde_json::Map<String, Value> = serde_json::from_slice(block_definitions).map_err(|e| format!("block definitions: {e}"))?;
        let block_defs = defs.iter().map(|(k, v)| (k.clone(), parse_block_definition(v))).collect();
        drop(defs);
        let raw: serde_json::Map<String, Value> = serde_json::from_slice(models).map_err(|e| format!("models: {e}"))?;
        let models = raw.iter().map(|(k, v)| (k.clone(), parse_model(v))).collect();
        drop(raw);
        let raw: FxHashMap<String, Value> = serde_json::from_slice(atlas_rects).map_err(|e| format!("atlas layout: {e}"))?;
        let mut rects = FxHashMap::default();
        for (name, v) in &raw {
            let Some(a) = v.as_array() else { continue };
            if a.len() < 4 {
                continue;
            }
            let n = |i: usize| a[i].as_f64().filter(|v| *v >= 0.0).map(|v| v as u32);
            if let (Some(x), Some(y), Some(w), Some(h)) = (n(0), n(1), n(2), n(3)) {
                rects.insert(name.clone(), [x, y, w, h]);
            }
        }
        let (width, height, image) = decode_png_rgba(atlas_png).map_err(|e| format!("atlas: {e}"))?;
        if width < 16 {
            return Err("atlas: the image is too small".to_string());
        }
        Ok(Assets::new(version, block_defs, models, rects, Some(image), width, height, false))
    }

    /// Reads the four files from a folder; an error when one is missing or unreadable.
    pub fn load_dir(dir: &Path, version: &str) -> Result<Assets, String> {
        let mut data = Vec::new();
        for (name, _) in asset_files(version) {
            data.push(std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?);
        }
        Assets::from_files(version, &data[0], &data[1], &data[2], &data[3])
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The whole texture as RGBA rows, top row first.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Draws a generated 16×16 tile below the atlas and returns its sprite.
    fn make_tile(&mut self, name: &str, pixel: impl FnMut(u32, u32) -> [u8; 4]) -> Sprite {
        let mut pixel = pixel;
        let per_row = self.width / 16;
        if self.next_extra >= per_row * EXTRA_ROWS {
            return self.missing;
        }
        let x = (self.next_extra % per_row) * 16;
        let y = self.atlas_height + (self.next_extra / per_row) * 16;
        self.next_extra += 1;
        for py in 0..16 {
            for px in 0..16 {
                let at = ((y + py) as usize * self.width as usize + (x + px) as usize) * 4;
                self.pixels[at..at + 4].copy_from_slice(&pixel(px, py));
            }
        }
        self.texture_version += 1;
        let (w, h) = (self.width as f64, self.height as f64);
        let sprite = Sprite { u0: x as f64 / w, v0: y as f64 / h, u1: (x + 16) as f64 / w, v1: (y + 16) as f64 / h, cutout: false, translucent: false };
        self.sprites.insert(name.to_string(), sprite);
        sprite
    }

    /// A flat tile in a block's representative colour, with a little grain so faces read as blocks.
    pub fn color_tile(&mut self, block: &str) -> Sprite {
        let name = format!("color/{block}");
        if let Some(existing) = self.sprites.get(&name) {
            return *existing;
        }
        let color = block_color(block);
        let r = ((color >> 16) & 255) as i32;
        let g = ((color >> 8) & 255) as i32;
        let b = (color & 255) as i32;
        let mut seed: i32 = 0;
        for unit in block.encode_utf16() {
            seed = seed.wrapping_mul(31).wrapping_add(unit as i32);
        }
        self.make_tile(&name, |px, py| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            let edge = if px == 0 || py == 0 || px == 15 || py == 15 { -10 } else { 0 };
            let n = (((seed as u32) >> 16) & 15) as i32 - 8 + edge;
            [(r + n).clamp(0, 255) as u8, (g + n).clamp(0, 255) as u8, (b + n).clamp(0, 255) as u8, 255]
        })
    }

    /// The sprite of a texture id such as "block/stone" or "minecraft:block/stone".
    pub fn sprite(&mut self, texture: &str) -> Option<Sprite> {
        let id = texture.strip_prefix("minecraft:").unwrap_or(texture);
        if let Some(cached) = self.sprites.get(id) {
            return Some(*cached);
        }
        let [x, y, w, h0] = *self.rects.get(id)?;
        if w == 0 || h0 == 0 {
            return None;
        }
        // Animated strips: first frame.
        let h = if h0 > w && h0 % w == 0 { w } else { h0 };
        if x + w > self.width || y + h > self.atlas_height {
            return None;
        }
        let mut clear = 0u32;
        let mut partial = 0u32;
        for py in y..y + h {
            for px in x..x + w {
                let a = self.pixels[(py as usize * self.width as usize + px as usize) * 4 + 3];
                if a < 16 {
                    clear += 1;
                } else if a < 240 {
                    partial += 1;
                }
            }
        }
        let (tw, th) = (self.width as f64, self.height as f64);
        let sprite = Sprite {
            u0: x as f64 / tw,
            v0: y as f64 / th,
            u1: (x + w) as f64 / tw,
            v1: (y + h) as f64 / th,
            cutout: clear > 0,
            translucent: partial as f64 > (w * h) as f64 / 4.0,
        };
        self.sprites.insert(id.to_string(), sprite);
        Some(sprite)
    }
}
