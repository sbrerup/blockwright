//! Axiom blueprints (.bp).
//!
//! The file, with every integer big-endian:
//!   4 bytes      magic 0A E5 BB 36
//!   int + bytes  header: NBT, not compressed
//!   int + bytes  thumbnail: a PNG picture
//!   int + bytes  block data: NBT, gzip-compressed
//!
//! The block data is a list of 16³ sections at section coordinates that may be negative. A
//! section is packed like a vanilla chunk section (aligned, at least 4 bits, see bits.rs) in the
//! order y, z, x. A cell without a block holds minecraft:structure_void, not air. Blueprints
//! saved by Axiom are centred on the origin in x and z and start at y = 0.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::blocks::{state_count, StateId, AIR};
use crate::nbt::{read_nbt, write_nbt, write_nbt_gzip, Compound, Tag};
use crate::volume::Schematic;

use super::bits::{aligned_length, aligned_reader, bits_for, pack_aligned, AlignedReader};
use super::common::{
    block_entities_of, cell_at, data_version_of, get_int, new_volume, note_entities, note_invalid_blocks, read_state_tag, recompose, require_blocks,
    state_name, state_tag, without, write_state_tag, ExportOptions, FormatError, PaletteReader, StateKeys, MAX_CELLS, RENAMED_STATE_KEYS,
};
use super::png::{is_png, placeholder_png};

const MAGIC: [u8; 4] = [0x0a, 0xe5, 0xbb, 0x36];
const SECTION_CELLS: usize = 4096;
const EMPTY_CELL: &str = "minecraft:structure_void";

pub fn is_blueprint(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && bytes[..4] == MAGIC
}

struct Section<'a> {
    x: i64,
    y: i64,
    z: i64,
    id_of: PaletteReader<'a>,
    /// Missing when every cell is palette entry 0.
    at: Option<AlignedReader<'a>>,
}

/// A palette entry's state id, with the blueprint's marker for "no block here" read as air.
fn read_cell_state(tag: &Compound) -> StateId {
    let name = state_name(tag);
    if name == EMPTY_CELL || name == "structure_void" {
        AIR
    } else {
        read_state_tag(tag)
    }
}

fn read_sections(block_data: &Compound) -> Result<Vec<Section<'_>>, FormatError> {
    let mut sections = Vec::new();
    for tag in block_data.compounds("BlockRegion") {
        let block_states = tag.compound("BlockStates");
        let palette = block_states.map_or(&[][..], |b| b.list("palette"));
        let (Some(x), Some(y), Some(z), false) = (get_int(Some(tag), "X"), get_int(Some(tag), "Y"), get_int(Some(tag), "Z"), palette.is_empty()) else {
            continue;
        };
        let at = match block_states.and_then(|b| b.get("data")) {
            Some(Tag::LongArray(data)) => {
                let bits = bits_for(palette.len(), 4);
                if data.len() < aligned_length(SECTION_CELLS, bits) {
                    return Err(FormatError::new("This blueprint is damaged: a section has less block data than its palette needs"));
                }
                Some(aligned_reader(data, bits)?)
            }
            _ => None,
        };
        sections.push(Section { x, y, z, id_of: PaletteReader::with(palette, read_cell_state), at });
        // More sections than the largest build has room for: the file repeats itself or is mostly empty.
        if sections.len() > MAX_CELLS / SECTION_CELLS {
            return Err(FormatError::new("The blueprint is too large to open: it has more sections than the largest build can hold"));
        }
    }
    Ok(sections)
}

/// Fills `out` with the state ids of a section's cells. Returns how many palette indices were out of range.
fn decode_section(section: &mut Section, out: &mut [StateId; SECTION_CELLS]) -> usize {
    let Some(at) = &section.at else {
        out.fill(section.id_of.get(0).max(AIR as i32) as StateId);
        return 0;
    };
    let mut invalid = 0;
    for (i, cell) in out.iter_mut().enumerate() {
        let id = section.id_of.get(at.get(i) as usize);
        if id < 0 {
            invalid += 1;
        }
        *cell = if id < 0 { AIR } else { id as StateId };
    }
    invalid
}

/// Where cell `i` of a section is.
fn position_in(section: &Section, i: usize) -> [i64; 3] {
    [section.x * 16 + (i & 15) as i64, section.y * 16 + (i >> 8) as i64, section.z * 16 + ((i >> 4) & 15) as i64]
}

pub fn read_axiom(bytes: &[u8]) -> Result<Schematic, FormatError> {
    if !is_blueprint(bytes) {
        return Err(FormatError::new("This is not an Axiom blueprint"));
    }
    let mut pos = 4;
    let mut part = |what: &str| -> Result<&[u8], FormatError> {
        let length = match bytes.get(pos..pos + 4) {
            Some(four) => i32::from_be_bytes(four.try_into().expect("four bytes")) as i64,
            None => -1,
        };
        if length < 0 || pos + 4 + length as usize > bytes.len() {
            return Err(FormatError::new(format!("This blueprint is damaged: the file ends before its {what} does")));
        }
        pos += 4 + length as usize;
        Ok(&bytes[pos - length as usize..pos])
    };
    let header_bytes = part("header")?;
    let thumbnail = part("thumbnail")?;
    let block_bytes = part("block data")?;

    let mut warnings: Vec<String> = Vec::new();
    let header = match read_nbt(header_bytes) {
        Ok(file) => Some(file.root),
        Err(_) => {
            // The header only names the blueprint; the blocks can be read without it.
            warnings.push("The name and author of this blueprint could not be read".to_string());
            None
        }
    };
    let block_data = read_nbt(block_bytes).map_err(|_| FormatError::new("This blueprint is damaged: its block data cannot be read"))?.root;

    // Sections are decoded twice, first for the box around every block and then to fill the
    // volume, so that nothing is allocated before the size is known to be sound.
    let mut sections = read_sections(&block_data)?;
    let mut cells = [AIR; SECTION_CELLS];
    let mut min = [i64::MAX; 3];
    let mut max = [i64::MIN; 3];
    let mut invalid = 0;
    for section in &mut sections {
        invalid += decode_section(section, &mut cells);
        for (i, &id) in cells.iter().enumerate() {
            if id == AIR {
                continue;
            }
            let at = position_in(section, i);
            for axis in 0..3 {
                min[axis] = min[axis].min(at[axis]);
                max[axis] = max[axis].max(at[axis]);
            }
        }
    }
    let empty = min[0] == i64::MAX;
    let mut volume =
        if empty { new_volume(0.0, 0.0, 0.0)? } else { new_volume((max[0] - min[0] + 1) as f64, (max[1] - min[1] + 1) as f64, (max[2] - min[2] + 1) as f64)? };
    if !empty {
        for section in &mut sections {
            decode_section(section, &mut cells);
            for (i, &id) in cells.iter().enumerate() {
                if id == AIR {
                    continue;
                }
                let at = position_in(section, i);
                let cell = volume.index((at[0] - min[0]) as usize, (at[1] - min[1]) as usize, (at[2] - min[2]) as usize);
                volume.data[cell] = id;
            }
        }
        for tag in block_data.compounds("BlockEntities") {
            // A position that is missing is not a cell.
            let (Some(x), Some(y), Some(z)) = (get_int(Some(tag), "x"), get_int(Some(tag), "y"), get_int(Some(tag), "z")) else { continue };
            let Some(cell) = cell_at(&volume, (x - min[0]) as f64, (y - min[1]) as f64, (z - min[2]) as f64) else { continue };
            if volume.data[cell] != AIR {
                volume.block_entities.insert(cell, Arc::new(without(Some(tag), &["x", "y", "z"])));
            }
        }
    }
    note_invalid_blocks(&mut warnings, invalid);
    note_entities(&mut warnings, block_data.list("Entities").len());

    let text = |key: &str| header.as_ref().map_or("", |h| h.string(key)).to_string();
    Ok(Schematic {
        name: text("Name"),
        author: text("Author"),
        description: String::new(),
        volume,
        data_version: data_version_of(Some(&block_data), "DataVersion"),
        origin: if empty { None } else { Some(min.map(|n| n.clamp(i32::MIN as i64, i32::MAX as i64) as i32)) },
        thumbnail: is_png(thumbnail).then(|| thumbnail.to_vec()),
        created_at: None,
        modified_at: None,
        warnings,
    })
}

pub fn write_axiom(schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, FormatError> {
    let volume = &schematic.volume;
    let blocks = require_blocks(volume)?;
    let (sx, sy, sz) = (volume.sx as i64, volume.sy as i64, volume.sz as i64);
    let data = &volume.data;
    let known = state_count();
    // From Minecraft 26.3 on, Axiom reads the game's new keys; the old ones are written as well
    // so that an Axiom for an older game can still open the file.
    let keys = if options.target.data_version >= RENAMED_STATE_KEYS { StateKeys::Both } else { StateKeys::Name };

    // One tag per state, copied into the palettes of all sections that use the state.
    let empty_tag = Tag::Compound(state_tag(EMPTY_CELL, &[], keys));
    let mut state_tags: FxHashMap<StateId, Tag> = FxHashMap::default();

    // Centred on the origin in x and z, standing on y = 0, like a blueprint Axiom saves.
    let offset_x = sx / 2;
    let offset_z = sz / 2;
    let mut sections: Vec<Tag> = Vec::new();
    let mut cells = [0u16; SECTION_CELLS];
    let mut index_of: FxHashMap<StateId, u16> = FxHashMap::default();
    for cy in 0..=(sy - 1) >> 4 {
        for cz in -offset_z >> 4..=(sz - 1 - offset_z) >> 4 {
            for cx in -offset_x >> 4..=(sx - 1 - offset_x) >> 4 {
                // Entry 0 of every section's palette is the marker for "no block here".
                let mut states: Vec<StateId> = Vec::new();
                index_of.clear();
                cells.fill(0);
                for ly in 0..16 {
                    let vy = cy * 16 + ly;
                    if vy >= sy {
                        break;
                    }
                    for lz in 0..16 {
                        let vz = cz * 16 + lz + offset_z;
                        if vz < 0 || vz >= sz {
                            continue;
                        }
                        for lx in 0..16 {
                            let vx = cx * 16 + lx + offset_x;
                            if vx < 0 || vx >= sx {
                                continue;
                            }
                            let id = data[((vy * sz + vz) * sx + vx) as usize];
                            if id == AIR || id as usize >= known {
                                continue;
                            }
                            let index = *index_of.entry(id).or_insert_with(|| {
                                states.push(id);
                                states.len() as u16
                            });
                            cells[((ly * 16 + lz) * 16 + lx) as usize] = index;
                        }
                    }
                }
                if states.is_empty() {
                    continue;
                }
                let mut palette = Vec::with_capacity(states.len() + 1);
                palette.push(empty_tag.clone());
                for &id in &states {
                    palette.push(state_tags.entry(id).or_insert_with(|| Tag::Compound(write_state_tag(id, keys))).clone());
                }
                let packed = pack_aligned(&cells, bits_for(palette.len(), 4), None)?;
                sections.push(Tag::Compound(Compound::of([
                    ("X", Tag::Int(cx as i32)),
                    ("Y", Tag::Int(cy as i32)),
                    ("Z", Tag::Int(cz as i32)),
                    ("BlockStates", Tag::Compound(Compound::of([("palette", Tag::List(palette)), ("data", Tag::LongArray(packed))]))),
                ])));
            }
        }
    }

    let block_entities: Vec<Tag> = block_entities_of(volume)
        .iter()
        .map(|be| {
            let position = [("x", Tag::Int((be.x as i64 - offset_x) as i32)), ("y", Tag::Int(be.y as i32)), ("z", Tag::Int((be.z as i64 - offset_z) as i32))];
            Tag::Compound(recompose(Some(be.data), &["x", "y", "z"], position))
        })
        .collect();

    let header = write_nbt(
        &Compound::of([
            ("Name", Tag::string(if schematic.name.is_empty() { "Unnamed" } else { schematic.name.as_str() })),
            ("Author", Tag::string(schematic.author.as_str())),
            ("Tags", Tag::List(Vec::new())),
            ("ThumbnailYaw", Tag::Float(135.0)),
            ("ThumbnailPitch", Tag::Float(30.0)),
            ("LockedThumbnail", Tag::Byte(0)),
            ("BlockCount", Tag::Int(blocks as i32)),
            ("Version", Tag::Long(1)),
            // 0: the blueprint has no air blocks of its own, so pasting it replaces nothing with air.
            ("ContainsAir", Tag::Byte(0)),
        ]),
        "",
    )?;
    if options.thumbnail.as_deref().is_some_and(|picture| !is_png(picture)) {
        return Err(FormatError::new("The preview picture for the blueprint is not a PNG"));
    }
    let placeholder;
    let thumbnail: &[u8] = match (&options.thumbnail, &schematic.thumbnail) {
        (Some(picture), _) => picture,
        (None, Some(picture)) if is_png(picture) => picture,
        _ => {
            placeholder = placeholder_png();
            &placeholder
        }
    };
    let block_data = write_nbt_gzip(
        &Compound::of([
            ("DataVersion", Tag::Int(options.target.data_version)),
            ("BlockRegion", Tag::List(sections)),
            ("BlockEntities", Tag::List(block_entities)),
        ]),
        "",
    )?;

    let mut out = Vec::with_capacity(4 + 4 + header.len() + 4 + thumbnail.len() + 4 + block_data.len());
    out.extend_from_slice(&MAGIC);
    for part in [header.as_slice(), thumbnail, block_data.as_slice()] {
        out.extend_from_slice(&(part.len() as i32).to_be_bytes());
        out.extend_from_slice(part);
    }
    Ok(out)
}
