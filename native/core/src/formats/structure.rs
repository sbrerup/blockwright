//! Vanilla structure files (.nbt), as saved by structure blocks: gzip-compressed NBT.
//!
//! `size` is the box, `palette` the block states and `blocks` one entry per cell with its
//! position, its palette index and, for a block entity, its data under `nbt` (with `id`, without
//! a position). The game lists the air inside the box as blocks too. A file can have several
//! palettes (`palettes`, a list of lists) that the game picks from at random; the first is used.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::blocks::AIR;
use crate::nbt::{gzip, read_nbt, write_entry, Compound, Tag};
use crate::volume::Schematic;

use super::common::{
    block_entities_of, cell_at, data_version_of, get_int, new_volume, note_entities, note_invalid_blocks, palette_of, state_keys_for, without, write_state_tag,
    ExportOptions, FormatError, PaletteReader,
};

pub fn read_structure(bytes: &[u8]) -> Result<Schematic, FormatError> {
    structure_from_nbt(&read_nbt(bytes)?.root)
}

pub fn structure_from_nbt(root: &Compound) -> Result<Schematic, FormatError> {
    let [sx, sy, sz] = root.vec3("size").ok_or_else(|| FormatError::new("This is not a structure file: it does not give a size"))?;
    let mut volume = new_volume(sx, sy, sz)?;

    let palette: &[Tag] = if root.has("palette") { root.list("palette") } else { root.list("palettes").first().and_then(Tag::as_list).unwrap_or(&[]) };
    let mut id_of = PaletteReader::new(palette);

    let mut warnings: Vec<String> = Vec::new();
    let mut invalid = 0;
    for block in root.compounds("blocks") {
        let position = block.vec3("pos");
        let id = match get_int(Some(block), "state") {
            Some(index) if index >= 0 => id_of.get(index as usize),
            _ => -1,
        };
        let (Some([x, y, z]), true) = (position, id >= 0) else {
            invalid += 1;
            continue;
        };
        let Some(cell) = cell_at(&volume, x, y, z) else {
            invalid += 1;
            continue;
        };
        if id == AIR as i32 {
            continue;
        }
        volume.data[cell] = id as u16;
        if let Some(data) = block.compound("nbt") {
            volume.block_entities.insert(cell, Arc::new(without(Some(data), &["x", "y", "z"])));
        }
    }
    note_invalid_blocks(&mut warnings, invalid);
    note_entities(&mut warnings, root.list("entities").len());

    Ok(Schematic { volume, data_version: data_version_of(Some(root), "DataVersion"), warnings, ..Schematic::default() })
}

fn ints(x: i32, y: i32, z: i32) -> Tag {
    Tag::List(vec![Tag::Int(x), Tag::Int(y), Tag::Int(z)])
}

/// The start of a compound's entry: the type of its value and its name.
fn entry_start(out: &mut Vec<u8>, type_id: u8, name: &str) {
    out.push(type_id);
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
}

const INT: u8 = 3;
const LIST: u8 = 9;
const COMPOUND: u8 = 10;

pub fn write_structure(schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, FormatError> {
    let volume = &schematic.volume;
    let (sx, sy, sz) = (volume.sx, volume.sy, volume.sz);
    let palette = palette_of(volume)?;
    let keys = state_keys_for(&options.target);

    let mut block_entities: FxHashMap<usize, Compound> = FxHashMap::default();
    for be in block_entities_of(volume) {
        block_entities.insert(be.cell, without(Some(be.data), &["x", "y", "z"]));
    }

    // A structure has one compound per block. They are written straight into the file's bytes,
    // one after the other, so that a large build does not have to be held as tags first.
    let mut out: Vec<u8> = Vec::with_capacity(64 + palette.blocks * 32);
    entry_start(&mut out, COMPOUND, "");
    write_entry(&mut out, "DataVersion", &Tag::Int(options.target.data_version))?;
    write_entry(&mut out, "size", &ints(sx as i32, sy as i32, sz as i32))?;
    write_entry(&mut out, "palette", &Tag::List(palette.states[1..].iter().map(|&id| Tag::Compound(write_state_tag(id, keys))).collect()))?;

    // Only the cells with a block are listed, and air is left out of the palette: the game then
    // leaves what is at the other positions alone when it places the structure.
    entry_start(&mut out, LIST, "blocks");
    out.push(COMPOUND);
    out.extend_from_slice(&(palette.blocks as i32).to_be_bytes());
    let mut cell = 0;
    for y in 0..sy {
        for z in 0..sz {
            for x in 0..sx {
                let index = palette.index_of[volume.data[cell] as usize];
                if index != 0 {
                    entry_start(&mut out, LIST, "pos");
                    out.push(INT);
                    out.extend_from_slice(&3i32.to_be_bytes());
                    for n in [x, y, z] {
                        out.extend_from_slice(&(n as i32).to_be_bytes());
                    }
                    entry_start(&mut out, INT, "state");
                    out.extend_from_slice(&(index as i32 - 1).to_be_bytes());
                    if let Some(data) = block_entities.remove(&cell) {
                        write_entry(&mut out, "nbt", &Tag::Compound(data))?;
                    }
                    out.push(0);
                }
                cell += 1;
            }
        }
    }

    write_entry(&mut out, "entities", &Tag::List(Vec::new()))?;
    out.push(0);
    Ok(gzip(&out))
}
