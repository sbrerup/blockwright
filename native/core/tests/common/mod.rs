//! Shared pieces of the tests: builds to write, and plain views of what was written.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use blockwright_core::blocks::{block_def, block_defs, state_id, state_of, StateId, TargetVersion, AIR};
use blockwright_core::formats::{ExportOptions, FormatError};
use blockwright_core::nbt::{Compound, Tag};
use blockwright_core::volume::{Schematic, Volume};
use serde_json::{Map, Value};

/// A target where the game writes block states as `id` + `properties`.
pub fn new_keys() -> TargetVersion {
    TargetVersion { id: "26.4".to_string(), data_version: 5136 }
}

/// A target where the game writes block states as `Name` + `Properties`.
pub fn old_keys() -> TargetVersion {
    TargetVersion { id: "1.21.4".to_string(), data_version: 4189 }
}

/// A target that is only a data version.
pub fn target(data_version: i32) -> TargetVersion {
    TargetVersion { id: "x".to_string(), data_version }
}

pub const NOW: i64 = 1_700_000_000_000;

/// Export options for a target, stamped with `NOW`.
pub fn options_for(target: &TargetVersion) -> ExportOptions {
    ExportOptions { now: Some(NOW), ..ExportOptions::new(target) }
}

/// Reference material that is not part of the repository; tests that need it skip when it is absent.
pub fn reference_dir() -> PathBuf {
    PathBuf::from(std::env::var("BLOCKWRIGHT_REFERENCE_DIR").unwrap_or_else(|_| "/tmp/ref".to_string()))
}

/// The files of a folder of reference material, or nothing (with a note) when it is not there.
pub fn reference(folder: &str) -> Option<PathBuf> {
    let dir = reference_dir().join(folder);
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!("skipped: no reference files in {}", dir.display());
        None
    }
}

pub fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../test/formats/fixtures")).join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The same sequence of numbers from 0 up to 1 every time, for a seed.
pub struct Random(u32);

impl Random {
    pub fn new(seed: u32) -> Random {
        Random(seed)
    }

    pub fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        self.0 as f64 / 4294967296.0
    }

    /// A whole number below `limit`.
    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() * limit as f64).floor() as usize
    }
}

const NOT_A_BLOCK: [&str; 4] = ["air", "cave_air", "void_air", "structure_void"];

/// `count` different block states with random property values.
pub fn states(count: usize, seed: u32) -> Vec<StateId> {
    let mut names: Vec<&str> = block_defs().iter().map(|d| d.name.as_str()).filter(|name| !NOT_A_BLOCK.contains(name)).collect();
    names.sort();
    let mut rand = Random::new(seed);
    let mut out: Vec<StateId> = Vec::new();
    let mut seen: HashSet<StateId> = HashSet::new();
    while out.len() < count {
        let def = block_def(names[rand.below(names.len())]).unwrap();
        let props: Vec<(&str, &str)> = def.props.iter().map(|(key, values)| (key.as_str(), values[rand.below(values.len())].as_str())).collect();
        let id = state_id(&def.name, &props);
        if seen.insert(id) {
            out.push(id);
        }
    }
    out
}

/// A volume filled at random from a palette, with some air. The two opposite corners always
/// hold a block, so the box around the blocks is the whole volume, and every palette entry is
/// used when there is room for it.
pub fn volume_with(sx: usize, sy: usize, sz: usize, palette: &[StateId], seed: u32, air: f64) -> Volume {
    let mut rand = Random::new(seed);
    let mut volume = Volume::new(sx, sy, sz);
    for i in 0..volume.data.len() {
        if i < palette.len() {
            volume.data[i] = palette[i];
        } else if rand.next() >= air {
            volume.data[i] = palette[rand.below(palette.len())];
        }
    }
    let last = volume.data.len() - 1;
    volume.data[last] = palette[0];
    volume
}

pub fn volume_of(sx: usize, sy: usize, sz: usize, palette: &[StateId]) -> Volume {
    volume_with(sx, sy, sz, palette, 1, 0.2)
}

pub fn schematic_of(volume: Volume) -> Schematic {
    Schematic { name: "Test build".to_string(), author: "Tester".to_string(), description: "A build for the tests".to_string(), volume, ..Schematic::default() }
}

/// The text of a state with its properties in the order of their names.
pub fn sorted_key(id: StateId) -> String {
    let state = state_of(id);
    let mut props: Vec<String> = state.props.iter().map(|(k, v)| format!("{k}={v}")).collect();
    props.sort();
    if props.is_empty() {
        state.name.clone()
    } else {
        format!("{}[{}]", state.name, props.join(","))
    }
}

/// Every block of a volume by position, as "x,y,z" → "name[key=value,...]" with sorted keys.
pub fn blocks_of(volume: &Volume) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut i = 0;
    for y in 0..volume.sy {
        for z in 0..volume.sz {
            for x in 0..volume.sx {
                if volume.data[i] != AIR {
                    out.insert(format!("{x},{y},{z}"), sorted_key(volume.data[i]));
                }
                i += 1;
            }
        }
    }
    out
}

/// What `blocks_of` gives, written out by hand.
pub fn blocks(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// The cells of a volume that have block entity data, in order.
pub fn block_entity_cells(volume: &Volume) -> Vec<usize> {
    let mut cells: Vec<usize> = volume.block_entities.keys().copied().collect();
    cells.sort();
    cells
}

/// A compound from a list of entries.
pub fn compound<const N: usize>(entries: [(&str, Tag); N]) -> Compound {
    Compound::of(entries)
}

/// A compound as a tag.
pub fn ctag<const N: usize>(entries: [(&str, Tag); N]) -> Tag {
    Tag::Compound(Compound::of(entries))
}

/// A list of compounds as a tag.
pub fn clist(items: Vec<Compound>) -> Tag {
    Tag::List(items.into_iter().map(Tag::Compound).collect())
}

/// Block entity data the way the volume keeps it: the type under `id`, no position.
pub fn chest_data() -> Compound {
    compound([
        ("id", Tag::string("minecraft:chest")),
        ("Items", clist(vec![compound([("Slot", Tag::Byte(0)), ("id", Tag::string("minecraft:diamond")), ("count", Tag::Int(3))])])),
    ])
}

/// NBT as plain values, for assertions: compounds as objects, lists and arrays as arrays.
pub fn plain(tag: &Tag) -> Value {
    match tag {
        Tag::Byte(v) => Value::from(*v),
        Tag::Short(v) => Value::from(*v),
        Tag::Int(v) => Value::from(*v),
        Tag::Long(v) => Value::from(*v),
        Tag::Float(v) => Value::from(*v as f64),
        Tag::Double(v) => Value::from(*v),
        Tag::String(v) => Value::from(v.as_str()),
        Tag::ByteArray(v) => Value::from(v.clone()),
        Tag::IntArray(v) => Value::from(v.clone()),
        Tag::LongArray(v) => Value::from(v.clone()),
        Tag::List(v) => Value::Array(v.iter().map(plain).collect()),
        Tag::Compound(v) => plain_compound(v),
    }
}

pub fn plain_compound(tag: &Compound) -> Value {
    Value::Object(tag.iter().map(|(key, value)| (key.clone(), plain(value))).collect::<Map<String, Value>>())
}

pub fn type_name(tag: &Tag) -> &'static str {
    match tag {
        Tag::Byte(_) => "byte",
        Tag::Short(_) => "short",
        Tag::Int(_) => "int",
        Tag::Long(_) => "long",
        Tag::Float(_) => "float",
        Tag::Double(_) => "double",
        Tag::ByteArray(_) => "byteArray",
        Tag::String(_) => "string",
        Tag::List(_) => "list",
        Tag::Compound(_) => "compound",
        Tag::IntArray(_) => "intArray",
        Tag::LongArray(_) => "longArray",
    }
}

/// The types of a compound's entries, to check that a file uses the tag types its format asks for.
pub fn types_of(tag: &Compound) -> Value {
    Value::Object(tag.iter().map(|(key, value)| (key.clone(), Value::from(type_name(value)))).collect::<Map<String, Value>>())
}

/// The keys of a compound in the order they are written in.
pub fn keys_of(tag: &Compound) -> Vec<&str> {
    tag.iter().map(|(key, _)| key.as_str()).collect()
}

/// The message of the error a reader or writer gave.
pub fn error_of<T>(result: Result<T, FormatError>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => error.0,
    }
}

/// Checks that a reader or writer refused with a message that has the given words in it.
#[track_caller]
pub fn assert_refused<T>(result: Result<T, FormatError>, words: &str) {
    let message = error_of(result);
    assert!(message.contains(words), "expected an error with \"{words}\", got \"{message}\"");
}

/// A big-endian unsigned int in a file.
pub fn u32_at(bytes: &[u8], pos: usize) -> u32 {
    u32::from_be_bytes(bytes[pos..pos + 4].try_into().unwrap())
}

/// What a zlib stream unpacks to.
pub fn inflate(bytes: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(bytes).read_to_end(&mut out).expect("valid zlib data");
    out
}
