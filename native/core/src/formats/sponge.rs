//! Sponge schematics (.schem), the format of WorldEdit: gzip-compressed NBT.
//!
//! Versions 1 and 2 keep everything in the root compound (named "Schematic"): `Palette`,
//! `BlockData` and the block entities (`TileEntities` in 1, `BlockEntities` in 2). Version 3
//! has an unnamed root with one `Schematic` compound, and inside it a `Blocks` compound with
//! `Palette`, `Data` and `BlockEntities`.
//!
//! The palette maps a state written as text ("minecraft:oak_stairs[facing=north,half=top]") to
//! an index. The block data is one varint per cell in the order y, z, x. Width, height and
//! length are shorts read as unsigned, so a side can be up to 65535 blocks.

use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::blocks::{parse_state, state_of, AIR};
use crate::nbt::{read_nbt, write_nbt_gzip, Compound, Tag};
use crate::volume::Schematic;

use super::common::{
    block_entities_of, cell_at, cell_count, data_version_of, get_int, new_volume, note_entities, note_invalid_blocks, palette_of, recompose, ExportOptions,
    FormatError, SpongeVersion,
};

const MAX_SIDE: usize = 0xffff;

/// A side length as the file gives it: a short, read as unsigned.
fn side(schem: &Compound, key: &str) -> f64 {
    let n = schem.number(key, 0.0);
    // The low 16 bits of the number as a whole number, whatever kind of tag it came from.
    let whole = if n.is_finite() { n.trunc().rem_euclid(65536.0) } else { 0.0 };
    (whole as usize & MAX_SIDE) as f64
}

pub fn read_sponge(bytes: &[u8]) -> Result<Schematic, FormatError> {
    sponge_from_nbt(&read_nbt(bytes)?.root)
}

pub fn sponge_from_nbt(root: &Compound) -> Result<Schematic, FormatError> {
    let schem = root.compound("Schematic").unwrap_or(root);
    let blocks_tag = schem.compound("Blocks");
    let version = get_int(Some(schem), "Version").unwrap_or(if blocks_tag.is_some() { 3 } else { 2 });
    if version > 3 {
        return Err(FormatError::new(format!("This is a Sponge schematic of version {version}; the editor reads versions 1 to 3")));
    }
    let v3 = version == 3;
    let palette_tag = if v3 { blocks_tag.and_then(|b| b.compound("Palette")) } else { schem.compound("Palette") };
    let data_tag = if v3 { blocks_tag.and_then(|b| b.get("Data")) } else { schem.get("BlockData") };
    let block_entity_tags: Vec<&Compound> = if v3 {
        blocks_tag.map(|b| b.compounds("BlockEntities").collect()).unwrap_or_default()
    } else {
        schem.compounds(if schem.has("BlockEntities") { "BlockEntities" } else { "TileEntities" }).collect()
    };

    let sx = side(schem, "Width");
    let sy = side(schem, "Height");
    let sz = side(schem, "Length");
    let cells = cell_count(sx, sy, sz)?;
    let mut warnings: Vec<String> = Vec::new();
    let mut invalid = 0;

    // Checked before allocating: every cell takes at least one byte of block data.
    let data: Option<&[i8]> = match data_tag {
        Some(Tag::ByteArray(bytes)) => Some(bytes),
        _ => None,
    };
    if data.is_some_and(|d| d.len() < cells) {
        return Err(FormatError::new("This schematic is damaged: it has less block data than its size needs"));
    }
    let mut volume = new_volume(sx, sy, sz)?;

    if let (Some(data), Some(palette_tag)) = (data, palette_tag) {
        let mut names: FxHashMap<i64, &str> = FxHashMap::default();
        for (text, index) in palette_tag.iter() {
            match *index {
                Tag::Int(v) => names.insert(v as i64, text),
                Tag::Short(v) => names.insert(v as i64, text),
                Tag::Byte(v) => names.insert(v as i64, text),
                _ => None,
            };
        }
        // Palette index → state id, interned when a cell first uses the entry; -1 for an index the palette lacks.
        let mut ids: FxHashMap<u32, i32> = FxHashMap::default();
        let mut pos = 0;
        for cell in volume.data.iter_mut() {
            let mut index: u32 = 0;
            let mut shift = 0;
            loop {
                if pos >= data.len() || shift > 28 {
                    return Err(FormatError::new("This schematic is damaged: its block data cannot be decoded"));
                }
                let byte = data[pos] as u8;
                pos += 1;
                index |= ((byte & 0x7f) as u32) << shift;
                if byte < 0x80 {
                    break;
                }
                shift += 7;
            }
            let id = *ids.entry(index).or_insert_with(|| names.get(&(index as i64)).map_or(-1, |text| parse_state(text) as i32));
            if id < 0 {
                invalid += 1;
            } else {
                *cell = id as u16;
            }
        }
    }

    for tag in block_entity_tags {
        let Some([x, y, z]) = tag.vec3("Pos") else { continue };
        let Some(cell) = cell_at(&volume, x, y, z) else { continue };
        if volume.data[cell] == AIR {
            continue;
        }
        // Stored the way the game keeps a block entity: its type under `id`, no position.
        let id = tag.string("Id");
        let add = (!id.is_empty()).then(|| ("id", Tag::string(id)));
        let data = if v3 {
            recompose(tag.compound("Data"), &["x", "y", "z"], add)
        } else {
            recompose(Some(tag), &["Pos", "Id", "ContentVersion", "x", "y", "z"], add)
        };
        volume.block_entities.insert(cell, Arc::new(data));
    }

    note_invalid_blocks(&mut warnings, invalid);
    note_entities(&mut warnings, schem.list("Entities").len());

    let meta = schem.compound("Metadata");
    let text = |key: &str| meta.map_or("", |m| m.string(key)).to_string();
    let date = meta.map_or(0.0, |m| m.number("Date", 0.0));
    Ok(Schematic {
        name: text("Name"),
        author: text("Author"),
        description: String::new(),
        volume,
        data_version: data_version_of(Some(schem), "DataVersion"),
        origin: schem.vec3("Offset").map(|o| o.map(|n| n as i32)),
        thumbnail: None,
        created_at: (date > 0.0).then_some(date as i64),
        modified_at: None,
        warnings,
    })
}

pub fn write_sponge(schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, FormatError> {
    let volume = &schematic.volume;
    let (sx, sy, sz) = (volume.sx, volume.sy, volume.sz);
    let palette_info = palette_of(volume)?;
    let (states, index_of) = (&palette_info.states, &palette_info.index_of);
    if sx > MAX_SIDE || sy > MAX_SIDE || sz > MAX_SIDE {
        return Err(FormatError::new("A Sponge schematic can be at most 65535 blocks long on each side"));
    }
    let v3 = options.sponge_version == SpongeVersion::V3;

    let mut palette = Compound::new();
    for (index, &id) in states.iter().enumerate() {
        palette.set(state_of(id).key.as_str(), Tag::Int(index as i32));
    }

    let bytes_per_cell = if states.len() <= 0x80 {
        1
    } else if states.len() <= 0x4000 {
        2
    } else {
        3
    };
    let mut block_data: Vec<i8> = Vec::with_capacity(volume.data.len() * bytes_per_cell);
    for &id in &volume.data {
        let mut index = index_of[id as usize];
        while index >= 0x80 {
            block_data.push(((index & 0x7f) | 0x80) as u8 as i8);
            index >>= 7;
        }
        block_data.push(index as u8 as i8);
    }

    let block_entities: Vec<Tag> = block_entities_of(volume)
        .iter()
        .map(|be| {
            let id = be.data.string("id");
            let position = [
                ("Pos", Tag::IntArray(vec![be.x as i32, be.y as i32, be.z as i32])),
                ("Id", Tag::string(if id.is_empty() { state_of(be.state).name.as_str() } else { id })),
            ];
            // Version 3 keeps the block entity's own data apart in `Data`; version 2 has it beside `Pos` and `Id`.
            Tag::Compound(if v3 {
                let mut out = Compound::of(position);
                out.set("Data", Tag::Compound(recompose(Some(be.data), &["id", "x", "y", "z"], [])));
                out
            } else {
                recompose(Some(be.data), &["id", "x", "y", "z", "Pos", "Id"], position)
            })
        })
        .collect();

    let blocks = [
        ("Palette", Tag::Compound(palette)),
        (if v3 { "Data" } else { "BlockData" }, Tag::ByteArray(block_data)),
        ("BlockEntities", Tag::List(block_entities)),
    ];

    let mut metadata = Compound::new();
    if !schematic.name.is_empty() {
        metadata.set("Name", Tag::string(schematic.name.as_str()));
    }
    if !schematic.author.is_empty() {
        metadata.set("Author", Tag::string(schematic.author.as_str()));
    }
    metadata.set("Date", Tag::Long(schematic.created_at.unwrap_or_else(|| options.time())));
    if !v3 {
        // WorldEdit puts these in every version 2 file it writes (where the lowest corner is
        // relative to the point of pasting), and some readers expect them to be there.
        for key in ["WEOffsetX", "WEOffsetY", "WEOffsetZ"] {
            metadata.set(key, Tag::Int(0));
        }
    }

    let mut body = Compound::of([
        ("Version", Tag::Int(if v3 { 3 } else { 2 })),
        ("DataVersion", Tag::Int(options.target.data_version)),
        ("Metadata", Tag::Compound(metadata)),
        // A short holds up to 32767; larger sides wrap around and are read back as unsigned.
        ("Width", Tag::Short(sx as u16 as i16)),
        ("Height", Tag::Short(sy as u16 as i16)),
        ("Length", Tag::Short(sz as u16 as i16)),
        // Where the lowest corner goes relative to the point the build is pasted at.
        ("Offset", Tag::IntArray(vec![0, 0, 0])),
    ]);
    if v3 {
        body.set("Blocks", Tag::Compound(Compound::of(blocks)));
        Ok(write_nbt_gzip(&Compound::of([("Schematic", Tag::Compound(body))]), "")?)
    } else {
        body.set("PaletteMax", Tag::Int(states.len() as i32));
        for (key, value) in blocks {
            body.set(key, value);
        }
        Ok(write_nbt_gzip(&body, "Schematic")?)
    }
}
