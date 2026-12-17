//! Block states. Every distinct state the session meets (a block name plus its property values)
//! is interned once and referred to by a small integer id; 0 is always air. Worlds, volumes and
//! history store those ids.
//!
//! The list of blocks, their properties and the game versions are the same files the web client
//! uses (`src/data` at the top of the repository), built into the program.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, RwLock};

use serde_json::Value;

const BLOCKS_JSON: &str = include_str!("../../../src/data/blocks.json");
const VERSIONS_JSON: &str = include_str!("../../../src/data/versions.json");

/// A state id. 0 is air.
pub type StateId = u16;

pub const AIR: StateId = 0;
pub const MAX_STATES: usize = 0xffff;

pub struct BlockDef {
    /// Name without the "minecraft:" namespace.
    pub name: String,
    /// Every property with the values it can take, in the block's own order.
    pub props: Vec<(String, Vec<String>)>,
    /// The default value of each property, in the same order as `props`.
    pub defaults: Vec<String>,
}

impl BlockDef {
    pub fn has(&self, key: &str) -> bool {
        self.props.iter().any(|(k, _)| k == key)
    }

    pub fn values(&self, key: &str) -> Option<&[String]> {
        self.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_slice())
    }

    pub fn allows(&self, key: &str, value: &str) -> bool {
        self.values(key).is_some_and(|values| values.iter().any(|v| v == value))
    }

    pub fn default_of(&self, key: &str) -> Option<&str> {
        self.props.iter().position(|(k, _)| k == key).map(|i| self.defaults[i].as_str())
    }
}

pub struct BlockState {
    pub id: StateId,
    /// Full id, such as "minecraft:oak_stairs".
    pub name: String,
    /// Name without the "minecraft:" namespace; the full id for other namespaces.
    pub block: String,
    /// Property values in the block's own order (sorted by name for an unknown block).
    pub props: Vec<(String, String)>,
    /// Canonical text form, such as "minecraft:oak_stairs[facing=north,half=bottom]".
    pub key: String,
    pub def: Option<&'static BlockDef>,
}

impl BlockState {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The value of a property, or "" when the state does not have it.
    pub fn prop_or_empty(&self, key: &str) -> &str {
        self.prop(key).unwrap_or("")
    }

    pub fn is(&self, key: &str, value: &str) -> bool {
        self.prop(key) == Some(value)
    }

    pub fn is_vanilla(&self) -> bool {
        self.name.starts_with("minecraft:")
    }
}

struct Defs {
    list: Vec<BlockDef>,
    index: HashMap<String, usize>,
}

static DEFS: LazyLock<Defs> = LazyLock::new(|| {
    let json: Value = serde_json::from_str(BLOCKS_JSON).expect("the built-in block list is valid JSON");
    let mut list = Vec::new();
    let mut index = HashMap::new();
    for (name, entry) in json.as_object().expect("the block list is an object") {
        let props_json = entry[0].as_object().expect("block properties");
        let defaults_json = entry[1].as_object().expect("block defaults");
        let mut props = Vec::with_capacity(props_json.len());
        let mut defaults = Vec::with_capacity(props_json.len());
        for (key, values) in props_json {
            let values: Vec<String> = values.as_array().expect("property values").iter().map(|v| v.as_str().unwrap_or_default().to_string()).collect();
            let default = defaults_json.get(key).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| values[0].clone());
            props.push((key.clone(), values));
            defaults.push(default);
        }
        index.insert(name.clone(), list.len());
        list.push(BlockDef { name: name.clone(), props, defaults });
    }
    Defs { list, index }
});

/// The block with this name (without namespace), when the game has one.
pub fn block_def(name: &str) -> Option<&'static BlockDef> {
    let defs: &'static Defs = &DEFS;
    defs.index.get(name).map(|&i| &defs.list[i])
}

pub fn has_block(name: &str) -> bool {
    DEFS.index.contains_key(name)
}

/// Every block of the game, in the order of the block list.
pub fn block_defs() -> &'static [BlockDef] {
    let defs: &'static Defs = &DEFS;
    &defs.list
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetVersion {
    pub id: String,
    pub data_version: i32,
}

struct Versions {
    version: String,
    data_version: i32,
    targets: Vec<TargetVersion>,
    since: HashMap<String, String>,
}

static VERSIONS: LazyLock<Versions> = LazyLock::new(|| {
    let json: Value = serde_json::from_str(VERSIONS_JSON).expect("the built-in version list is valid JSON");
    let targets = json["targets"]
        .as_array()
        .expect("target versions")
        .iter()
        .map(|t| TargetVersion { id: t["id"].as_str().unwrap_or_default().to_string(), data_version: t["dataVersion"].as_i64().unwrap_or(0) as i32 })
        .collect();
    let since = json["since"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default();
    Versions {
        version: json["version"].as_str().unwrap_or_default().to_string(),
        data_version: json["dataVersion"].as_i64().unwrap_or(0) as i32,
        targets,
        since,
    }
});

/// The game version the block data comes from, such as "26.4".
pub fn data_version_id() -> &'static str {
    let v: &'static Versions = &VERSIONS;
    &v.version
}

pub fn data_version() -> i32 {
    VERSIONS.data_version
}

/// Releases a build can be exported for, newest first.
pub fn target_versions() -> &'static [TargetVersion] {
    let v: &'static Versions = &VERSIONS;
    &v.targets
}

/// The release with this id, or the newest one.
pub fn target_version(id: &str) -> &'static TargetVersion {
    let targets = target_versions();
    targets.iter().find(|t| t.id == id).unwrap_or(&targets[0])
}

/// Whether a block exists in the given release (blocks from other namespaces always count).
/// A block the release knew under an older name exists there: exporting gives it that name.
pub fn exists_in(block: &str, version_id: &str) -> bool {
    let Some(since) = VERSIONS.since.get(block) else { return true };
    if crate::renames::RENAMES.iter().any(|r| r.to == block && target_version(version_id).data_version < r.since) {
        return true;
    }
    let targets = target_versions();
    let a = targets.iter().position(|t| &t.id == since);
    let b = targets.iter().position(|t| t.id == version_id);
    match (a, b) {
        (Some(a), Some(b)) => b <= a, // the list runs newest first
        _ => true,
    }
}

struct Table {
    by_key: HashMap<String, StateId>,
    by_id: Vec<&'static BlockState>,
}

static TABLE: LazyLock<RwLock<Table>> = LazyLock::new(|| {
    let air: &'static BlockState = Box::leak(Box::new(BlockState {
        id: AIR,
        name: "minecraft:air".to_string(),
        block: "air".to_string(),
        props: Vec::new(),
        key: "minecraft:air".to_string(),
        def: block_def("air"),
    }));
    let mut by_key = HashMap::new();
    by_key.insert(air.key.clone(), AIR);
    RwLock::new(Table { by_key, by_id: vec![air] })
});

static OVERFLOWED: AtomicBool = AtomicBool::new(false);

/// True once since the last call when a state could not be given an id because the table is
/// full; such states come out as air. A session holds at most 65,535 different states.
pub fn take_state_overflow() -> bool {
    OVERFLOWED.swap(false, Ordering::Relaxed)
}

fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    }
}

fn make_key(name: &str, props: &[(String, String)]) -> String {
    if props.is_empty() {
        return name.to_string();
    }
    let mut s = String::with_capacity(name.len() + 16 * props.len());
    s.push_str(name);
    s.push('[');
    for (i, (k, v)) in props.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(k);
        s.push('=');
        s.push_str(v);
    }
    s.push(']');
    s
}

/// The id of a state. For a known block, missing properties get their default and unknown
/// properties or values are dropped; for an unknown block the properties are kept as given.
pub fn state_id<K: AsRef<str>, V: AsRef<str>>(name: &str, props: &[(K, V)]) -> StateId {
    let full = full_name(name.trim());
    if full == "minecraft:air" || full == "minecraft:cave_air" || full == "minecraft:void_air" {
        return AIR;
    }
    let def = full.strip_prefix("minecraft:").and_then(block_def);
    let given = |key: &str| props.iter().rev().find(|(k, _)| k.as_ref() == key).map(|(_, v)| v.as_ref());
    let final_props: Vec<(String, String)> = match def {
        Some(def) => def
            .props
            .iter()
            .enumerate()
            .map(|(i, (key, values))| {
                let value = match given(key) {
                    Some(v) if values.iter().any(|allowed| allowed == v) => v.to_string(),
                    _ => def.defaults[i].clone(),
                };
                (key.clone(), value)
            })
            .collect(),
        None => {
            // The last value given for a key wins, and the keys are put in order.
            let mut map: Vec<(String, String)> = Vec::new();
            for (k, v) in props {
                match map.iter_mut().find(|(key, _)| key == k.as_ref()) {
                    Some(entry) => entry.1 = v.as_ref().to_string(),
                    None => map.push((k.as_ref().to_string(), v.as_ref().to_string())),
                }
            }
            map.sort_by(|a, b| a.0.cmp(&b.0));
            map
        }
    };
    let key = make_key(&full, &final_props);
    if let Some(&id) = TABLE.read().unwrap().by_key.get(&key) {
        return id;
    }
    let mut table = TABLE.write().unwrap();
    if let Some(&id) = table.by_key.get(&key) {
        return id;
    }
    if table.by_id.len() > MAX_STATES {
        OVERFLOWED.store(true, Ordering::Relaxed);
        return AIR;
    }
    let id = table.by_id.len() as StateId;
    let block = full.strip_prefix("minecraft:").unwrap_or(&full).to_string();
    let state: &'static BlockState = Box::leak(Box::new(BlockState { id, name: full, block, props: final_props, key: key.clone(), def }));
    table.by_id.push(state);
    table.by_key.insert(key, id);
    id
}

/// The default state of a block.
pub fn block_id(name: &str) -> StateId {
    state_id::<&str, &str>(name, &[])
}

pub fn state_of(id: StateId) -> &'static BlockState {
    let table = TABLE.read().unwrap();
    table.by_id.get(id as usize).copied().unwrap_or(table.by_id[0])
}

pub fn state_count() -> usize {
    TABLE.read().unwrap().by_id.len()
}

/// Parses "minecraft:oak_stairs[facing=north,half=top]"; the namespace and the brackets are optional.
pub fn parse_state(text: &str) -> StateId {
    let Some(open) = text.find('[') else { return block_id(text.trim()) };
    let name = text[..open].trim();
    let body = match text.rfind(']') {
        Some(close) if close > open => &text[open + 1..close],
        _ => &text[open + 1..],
    };
    let mut props: Vec<(&str, &str)> = Vec::new();
    for part in body.split(',') {
        if let Some(eq) = part.find('=') {
            if eq > 0 {
                props.push((part[..eq].trim(), part[eq + 1..].trim()));
            }
        }
    }
    state_id(name, &props)
}

/// The state with some property values changed.
pub fn with_props(id: StateId, changes: &[(&str, &str)]) -> StateId {
    let s = state_of(id);
    let mut props: Vec<(&str, &str)> = s.props.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    props.extend_from_slice(changes);
    state_id(&s.name, &props)
}

/// The same properties carried over to another block, where it has them.
pub fn with_block(id: StateId, block: &str) -> StateId {
    state_id(block, &state_of(id).props)
}

const SMALL_WORDS: [&str; 6] = ["of", "the", "and", "with", "on", "a"];

/// "minecraft:oak_stairs" → "Oak Stairs".
pub fn display_name(name: &str) -> String {
    let path = name.split_once(':').map_or(name, |(_, path)| path);
    path.split('_')
        .enumerate()
        .map(|(i, word)| {
            if i > 0 && SMALL_WORDS.contains(&word) {
                word.to_string()
            } else {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars).collect(),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// "1 block", "12,345 blocks".
pub fn blocks_text(n: u64) -> String {
    format!("{} {}", group_digits(n), if n == 1 { "block" } else { "blocks" })
}

/// A whole number with commas between the thousands, as shown in the interface: 12,345.
pub fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
