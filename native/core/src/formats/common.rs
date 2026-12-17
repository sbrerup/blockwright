//! What the format readers and writers share: limits, palettes, block states as NBT and the
//! positions of block entities.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::blocks::{state_count, state_id, state_of, StateId, TargetVersion, AIR};
use crate::nbt::{Compound, NbtError, Tag};
use crate::volume::Volume;

/// The version of the Sponge schematic format to write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpongeVersion {
    V2,
    #[default]
    V3,
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    /// The game version the file is written for.
    pub target: TargetVersion,
    /// PNG bytes of a preview picture. Axiom blueprints carry one; a placeholder is written without it.
    pub thumbnail: Option<Vec<u8>>,
    /// Version of the Sponge schematic format to write. Default 3.
    pub sponge_version: SpongeVersion,
    /// The time to stamp the file with, in milliseconds since 1970. Default: now.
    pub now: Option<i64>,
}

impl ExportOptions {
    /// Options for a game version, with everything else left at its default.
    pub fn new(target: &TargetVersion) -> ExportOptions {
        ExportOptions { target: target.clone(), thumbnail: None, sponge_version: SpongeVersion::default(), now: None }
    }

    /// The time to stamp the file with: the one given, or the clock's.
    pub fn time(&self) -> i64 {
        self.now.unwrap_or_else(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64))
    }
}

/// An error whose message is meant to be shown to the user as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatError(pub String);

impl FormatError {
    pub fn new(message: impl Into<String>) -> FormatError {
        FormatError(message.into())
    }

    pub fn message(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FormatError {}

impl From<NbtError> for FormatError {
    fn from(error: NbtError) -> FormatError {
        FormatError(error.0)
    }
}

/// The largest build a reader allocates for.
pub const MAX_CELLS: usize = 512_000_000;

/// Data version of Minecraft 26.3. From there on the game writes a block state in NBT as
/// `id` + `properties`; before, as `Name` + `Properties`.
pub const RENAMED_STATE_KEYS: i32 = 5023;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKeys {
    Name,
    Id,
    Both,
}

/// The key style the game itself uses for block states at a data version.
pub fn state_keys_for(target: &TargetVersion) -> StateKeys {
    if target.data_version >= RENAMED_STATE_KEYS {
        StateKeys::Id
    } else {
        StateKeys::Name
    }
}

// ---------------------------------------------------------------- sizes

/// A whole number the way it is shown in a message.
fn number_text(n: f64) -> String {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The number of cells of a box, after checking that a volume of that size can be allocated.
/// The sizes are numbers as a file gives them, so they may be anything.
pub fn cell_count(sx: f64, sy: f64, sz: f64) -> Result<usize, FormatError> {
    for n in [sx, sy, sz] {
        if !n.is_finite() || n.fract() != 0.0 || n < 0.0 {
            return Err(FormatError::new("The file gives a size for the build that is not valid"));
        }
    }
    let count = sx * sy * sz;
    if count > MAX_CELLS as f64 {
        return Err(FormatError::new(format!(
            "The build is too large to open: {} × {} × {} blocks is more than 512 million cells",
            number_text(sx),
            number_text(sy),
            number_text(sz)
        )));
    }
    Ok(count as usize)
}

pub fn new_volume(sx: f64, sy: f64, sz: f64) -> Result<Volume, FormatError> {
    let cells = cell_count(sx, sy, sz)?;
    // Asked for once without using it, so that memory that is not there gives a message and not a crash.
    let mut probe: Vec<StateId> = Vec::new();
    if probe.try_reserve_exact(cells).is_err() {
        return Err(FormatError::new(format!(
            "There is not enough memory to open a build of {} × {} × {} blocks",
            number_text(sx),
            number_text(sy),
            number_text(sz)
        )));
    }
    drop(probe);
    Ok(Volume::new(sx as usize, sy as usize, sz as usize))
}

/// The index of the cell that whole-number coordinates name, when they name a cell of the volume.
pub fn cell_at(volume: &Volume, x: f64, y: f64, z: f64) -> Option<usize> {
    let whole = |n: f64| n.is_finite() && n.fract() == 0.0 && n >= 0.0;
    if whole(x) && whole(y) && whole(z) && x < volume.sx as f64 && y < volume.sy as f64 && z < volume.sz as f64 {
        Some(volume.index(x as usize, y as usize, z as usize))
    } else {
        None
    }
}

/// Whether whole-number coordinates name a cell of the volume.
pub fn is_cell(volume: &Volume, x: f64, y: f64, z: f64) -> bool {
    cell_at(volume, x, y, z).is_some()
}

/// The largest whole number a double holds exactly.
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// An int-like tag as a whole number, or nothing when the key is missing or holds something else.
pub fn get_int(tag: Option<&Compound>, key: &str) -> Option<i64> {
    match *tag?.get(key)? {
        Tag::Int(v) => Some(v as i64),
        Tag::Short(v) => Some(v as i64),
        Tag::Byte(v) => Some(v as i64),
        Tag::Long(v) if (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&v) => Some(v),
        _ => None,
    }
}

/// A data version as the schematic keeps it.
pub(super) fn data_version_of(tag: Option<&Compound>, key: &str) -> Option<i32> {
    get_int(tag, key).and_then(|v| i32::try_from(v).ok())
}

// ---------------------------------------------------------------- block states as NBT

/// The block name of a state compound in either key style ("" when it has none).
pub fn state_name(tag: &Compound) -> &str {
    let name = tag.string("Name");
    if name.is_empty() {
        tag.string("id")
    } else {
        name
    }
}

/// The state id of a compound written as `Name` + `Properties` or as `id` + `properties`.
pub fn read_state_tag(tag: &Compound) -> StateId {
    let name = state_name(tag);
    if name.is_empty() {
        return AIR;
    }
    let props_tag = tag.compound("Properties").or_else(|| tag.compound("properties"));
    let props: Vec<(&str, &str)> = match props_tag {
        Some(props) => props.iter().filter_map(|(key, value)| value.as_str().map(|v| (key.as_str(), v))).collect(),
        None => Vec::new(),
    };
    state_id(name, &props)
}

pub fn state_tag(name: &str, props: &[(String, String)], keys: StateKeys) -> Compound {
    let props_tag = || {
        if props.is_empty() {
            None
        } else {
            Some(Tag::Compound(Compound::of(props.iter().map(|(k, v)| (k.as_str(), Tag::string(v.as_str()))))))
        }
    };
    let mut out = Compound::new();
    if keys != StateKeys::Name {
        out.set("id", Tag::string(name));
        out.set_some("properties", props_tag());
    }
    if keys != StateKeys::Id {
        out.set("Name", Tag::string(name));
        out.set_some("Properties", props_tag());
    }
    out
}

pub fn write_state_tag(id: StateId, keys: StateKeys) -> Compound {
    let state = state_of(id);
    state_tag(&state.name, &state.props, keys)
}

/// Palette index → state id for a palette list. An entry is interned only when a cell uses it,
/// so entries a file lists but never uses do not fill the session's state table. An index
/// outside the palette gives -1.
pub struct PaletteReader<'a> {
    entries: &'a [Tag],
    ids: Vec<i32>,
    resolve: fn(&Compound) -> StateId,
}

impl<'a> PaletteReader<'a> {
    pub fn new(entries: &'a [Tag]) -> PaletteReader<'a> {
        PaletteReader::with(entries, read_state_tag)
    }

    /// A reader that turns an entry into a state id in its own way.
    pub fn with(entries: &'a [Tag], resolve: fn(&Compound) -> StateId) -> PaletteReader<'a> {
        PaletteReader { entries, ids: vec![-1; entries.len()], resolve }
    }

    #[inline]
    pub fn get(&mut self, index: usize) -> i32 {
        let Some(&id) = self.ids.get(index) else { return -1 };
        if id >= 0 {
            return id;
        }
        let id = match &self.entries[index] {
            Tag::Compound(entry) => (self.resolve)(entry) as i32,
            _ => AIR as i32,
        };
        self.ids[index] = id;
        id
    }
}

/// Whether any cell holds a block. Stops at the first one, which matters for very large volumes.
pub fn has_blocks(volume: &Volume) -> bool {
    volume.data.iter().any(|&id| id != AIR)
}

fn no_blocks() -> FormatError {
    FormatError::new("There are no blocks to export")
}

/// Number of cells that hold a block. An error when there is none, since such a file is of no use.
pub fn require_blocks(volume: &Volume) -> Result<usize, FormatError> {
    let known = state_count();
    let blocks = volume.data.iter().filter(|&&id| id != AIR && (id as usize) < known).count();
    if blocks == 0 {
        return Err(no_blocks());
    }
    Ok(blocks)
}

pub struct ExportPalette {
    /// State id per palette index; index 0 is air.
    pub states: Vec<StateId>,
    /// Palette index per state id.
    pub index_of: Vec<u32>,
    /// Number of cells that are not air.
    pub blocks: usize,
}

/// The palette to write a volume with: air first, then every state in order of first appearance.
pub fn palette_of(volume: &Volume) -> Result<ExportPalette, FormatError> {
    let known = state_count();
    let mut index_of = vec![0u32; 0x10000];
    let mut states = vec![AIR];
    let mut blocks = 0;
    for &id in &volume.data {
        // An id the state table does not know cannot be named in a file; it is written as air.
        if id == AIR || id as usize >= known {
            continue;
        }
        blocks += 1;
        if index_of[id as usize] == 0 {
            index_of[id as usize] = states.len() as u32;
            states.push(id);
        }
    }
    if blocks == 0 {
        return Err(no_blocks());
    }
    Ok(ExportPalette { states, index_of, blocks })
}

// ---------------------------------------------------------------- block entities

/// A copy of a compound without some keys and with others put in front. Used to take a block
/// entity's position out when reading and to add it, in the format's own way, when writing.
pub fn recompose<'k>(tag: Option<&Compound>, drop: &[&str], add: impl IntoIterator<Item = (&'k str, Tag)>) -> Compound {
    let mut out = Compound::of(add);
    if let Some(tag) = tag {
        for (key, value) in tag.iter() {
            if !drop.contains(&key.as_str()) && !out.has(key) {
                out.set(key.as_str(), value.clone());
            }
        }
    }
    out
}

/// `recompose` with nothing put in front.
pub fn without(tag: Option<&Compound>, drop: &[&str]) -> Compound {
    recompose(tag, drop, [])
}

pub struct PlacedBlockEntity<'a> {
    pub x: usize,
    pub y: usize,
    pub z: usize,
    /// Index of the cell in the volume.
    pub cell: usize,
    /// State id of the block the data belongs to.
    pub state: StateId,
    pub data: &'a Compound,
}

/// The block entities of a volume with their positions, in the order of the cells; data left
/// behind on an air cell is skipped.
pub fn block_entities_of(volume: &Volume) -> Vec<PlacedBlockEntity<'_>> {
    let (sx, sz) = (volume.sx, volume.sz);
    let mut out: Vec<PlacedBlockEntity> = Vec::with_capacity(volume.block_entities.len());
    for (&cell, tag) in &volume.block_entities {
        if cell >= volume.data.len() || volume.data[cell] == AIR {
            continue;
        }
        out.push(PlacedBlockEntity { x: cell % sx, y: cell / (sx * sz), z: (cell / sx) % sz, cell, state: volume.data[cell], data: tag });
    }
    // The volume keeps them in no order; the files are written the same way every time.
    out.sort_by_key(|be| be.cell);
    out
}

// ---------------------------------------------------------------- warnings

pub fn note_entities(warnings: &mut Vec<String>, count: usize) {
    if count == 1 {
        warnings.push("1 entity was not imported".to_string());
    } else if count > 1 {
        warnings.push(format!("{count} entities were not imported"));
    }
}

pub fn note_invalid_blocks(warnings: &mut Vec<String>, count: usize) {
    if count == 1 {
        warnings.push("1 block had damaged data and was left out".to_string());
    } else if count > 1 {
        warnings.push(format!("{count} blocks had damaged data and were left out"));
    }
}
