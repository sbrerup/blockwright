//! Litematica schematics (.litematic): gzip-compressed NBT with one or more named regions.
//!
//! A region has a position and a size; the size may be negative on an axis, and then the region
//! extends from its position towards lower coordinates. Its blocks are palette indices packed
//! tightly (bits.rs) in the order y, z, x counted from the region's lowest corner, and the
//! positions of its tile entities are counted from that corner too.

use std::sync::Arc;

use crate::nbt::{read_nbt, write_nbt_gzip, Compound, Tag};
use crate::volume::Schematic;

use super::bits::{bits_for, pack_tight, tight_length, tight_reader};
use super::common::{
    block_entities_of, cell_count, data_version_of, get_int, new_volume, note_entities, note_invalid_blocks, palette_of, recompose, without, write_state_tag,
    ExportOptions, FormatError, PaletteReader, StateKeys,
};
use super::png::encode_png_from_argb;

/// Data version of Minecraft 1.20.5, the first one Litematica saves as schematic version 7.
const VERSION_7_FROM: i32 = 3837;

/// Data version of Minecraft 1.13 (17w47a), where blocks got the names they have today.
const FLATTENING: i32 = 1451;

struct Region<'a> {
    tag: &'a Compound,
    /// Lowest corner, in the schematic's own coordinates.
    min: [f64; 3],
    size: [usize; 3],
    bits: u32,
    block_states: &'a [i64],
}

fn xyz(x: i32, y: i32, z: i32) -> Tag {
    Tag::Compound(Compound::of([("x", Tag::Int(x)), ("y", Tag::Int(y)), ("z", Tag::Int(z))]))
}

/// The preview picture Litematica keeps as a square of 0xAARRGGBB ints.
fn read_preview(meta: Option<&Compound>) -> Option<Vec<u8>> {
    let Some(Tag::IntArray(pixels)) = meta?.get("PreviewImageData") else { return None };
    let side = (pixels.len() as f64).sqrt().round() as usize;
    if !(1..=1024).contains(&side) || side * side != pixels.len() {
        return None;
    }
    Some(encode_png_from_argb(side, side, pixels))
}

pub fn read_litematic(bytes: &[u8]) -> Result<Schematic, FormatError> {
    litematic_from_nbt(&read_nbt(bytes)?.root)
}

pub fn litematic_from_nbt(root: &Compound) -> Result<Schematic, FormatError> {
    let regions_tag = root.compound("Regions").ok_or_else(|| FormatError::new("This is not a Litematica schematic: it has no regions"))?;
    let mut warnings: Vec<String> = Vec::new();

    // First every region's box and whether its data fits that box; nothing is allocated before
    // the sizes are known to be sound.
    let mut regions: Vec<Region> = Vec::new();
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for (name, tag) in regions_tag.iter() {
        let Tag::Compound(tag) = tag else { continue };
        let (Some(position), Some(signed_size), Some(Tag::LongArray(block_states))) = (tag.vec3("Position"), tag.vec3("Size"), tag.get("BlockStates")) else {
            continue;
        };
        let size = signed_size.map(f64::abs);
        let cells = cell_count(size[0], size[1], size[2])?;
        if cells == 0 {
            continue;
        }
        // A position between two blocks is as little a position as a size of half a block is a size.
        if position.iter().any(|p| !p.is_finite() || p.fract() != 0.0) {
            return Err(FormatError::new("The file gives a size for the build that is not valid"));
        }
        let bits = bits_for(tag.list("BlockStatePalette").len(), 2);
        if block_states.len() < tight_length(cells, bits) {
            return Err(FormatError::new(format!("This schematic is damaged: region \"{name}\" has less block data than its size needs")));
        }
        let mut region_min = [0.0; 3];
        for axis in 0..3 {
            region_min[axis] = if signed_size[axis] < 0.0 { position[axis] + signed_size[axis] + 1.0 } else { position[axis] };
            min[axis] = min[axis].min(region_min[axis]);
            max[axis] = max[axis].max(region_min[axis] + size[axis] - 1.0);
        }
        regions.push(Region { tag, min: region_min, size: size.map(|n| n as usize), bits, block_states });
    }

    let size = if regions.is_empty() { [0.0; 3] } else { [max[0] - min[0] + 1.0, max[1] - min[1] + 1.0, max[2] - min[2] + 1.0] };
    let mut volume = new_volume(size[0], size[1], size[2])?;
    let mut entities = 0;
    let mut invalid = 0;

    for (region_index, region) in regions.iter().enumerate() {
        let [rx, ry, rz] = region.size;
        let ox = (region.min[0] - min[0]) as usize;
        let oy = (region.min[1] - min[1]) as usize;
        let oz = (region.min[2] - min[2]) as usize;
        let mut id_of = PaletteReader::new(region.tag.list("BlockStatePalette"));
        let at = tight_reader(region.block_states, region.bits)?;
        let mut i = 0;
        for y in 0..ry {
            for z in 0..rz {
                let row = volume.index(ox, oy + y, oz + z);
                for x in 0..rx {
                    let id = id_of.get(at.get(i) as usize);
                    i += 1;
                    if id < 0 {
                        invalid += 1;
                    }
                    if id <= 0 {
                        continue;
                    }
                    // Where regions overlap, the later one wins, but its air does not erase anything.
                    let cell = row + x;
                    volume.data[cell] = id as u16;
                    if region_index > 0 {
                        volume.block_entities.remove(&cell);
                    }
                }
            }
        }
        for tile in region.tag.compounds("TileEntities") {
            let (Some(x), Some(y), Some(z)) = (get_int(Some(tile), "x"), get_int(Some(tile), "y"), get_int(Some(tile), "z")) else { continue };
            if x < 0 || y < 0 || z < 0 || x >= rx as i64 || y >= ry as i64 || z >= rz as i64 {
                continue;
            }
            let (x, y, z) = (x as usize, y as usize, z as usize);
            if id_of.get(at.get((y * rz + z) * rx + x) as usize) <= 0 {
                continue;
            }
            volume.block_entities.insert(volume.index(ox + x, oy + y, oz + z), Arc::new(without(Some(tile), &["x", "y", "z"])));
        }
        entities += region.tag.list("Entities").len();
    }

    note_invalid_blocks(&mut warnings, invalid);
    note_entities(&mut warnings, entities);
    let data_version = data_version_of(Some(root), "MinecraftDataVersion");
    if data_version.is_some_and(|v| v > 0 && v < FLATTENING) {
        warnings.push("This schematic was saved by a Minecraft version before 1.13; its blocks may not be recognised".to_string());
    }

    let meta = root.compound("Metadata");
    let text = |key: &str| meta.map_or("", |m| m.string(key)).to_string();
    let time = |key: &str| meta.map(|m| m.number(key, 0.0)).filter(|&t| t > 0.0).map(|t| t as i64);
    Ok(Schematic {
        name: text("Name"),
        author: text("Author"),
        description: text("Description"),
        volume,
        data_version,
        origin: if regions.is_empty() { None } else { Some(min.map(|n| n as i32)) },
        thumbnail: read_preview(meta),
        created_at: time("TimeCreated"),
        modified_at: time("TimeModified"),
        warnings,
    })
}

pub fn write_litematic(schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, FormatError> {
    let volume = &schematic.volume;
    let palette = palette_of(volume)?;
    let (sx, sy, sz) = (volume.sx as i32, volume.sy as i32, volume.sz as i32);
    let now = options.time();
    let name = if schematic.name.is_empty() { "Unnamed" } else { schematic.name.as_str() };
    let data_version = options.target.data_version;

    let tile_entities: Vec<Tag> = block_entities_of(volume)
        .iter()
        .map(|be| {
            let position = [("x", Tag::Int(be.x as i32)), ("y", Tag::Int(be.y as i32)), ("z", Tag::Int(be.z as i32))];
            Tag::Compound(recompose(Some(be.data), &["x", "y", "z"], position))
        })
        .collect();

    let region = Compound::of([
        ("Position", xyz(0, 0, 0)),
        ("Size", xyz(sx, sy, sz)),
        // Litematica writes `Name` + `Properties` here on every game version, also the ones where
        // the game itself moved to `id` + `properties`. Entry 0 has to be air.
        ("BlockStatePalette", Tag::List(palette.states.iter().map(|&id| Tag::Compound(write_state_tag(id, StateKeys::Name))).collect())),
        ("BlockStates", Tag::LongArray(pack_tight(&volume.data, bits_for(palette.states.len(), 2), Some(&palette.index_of))?)),
        ("TileEntities", Tag::List(tile_entities)),
        ("Entities", Tag::List(Vec::new())),
        ("PendingBlockTicks", Tag::List(Vec::new())),
        ("PendingFluidTicks", Tag::List(Vec::new())),
    ]);

    let root = Compound::of([
        ("MinecraftDataVersion", Tag::Int(data_version)),
        ("Version", Tag::Int(if data_version >= VERSION_7_FROM { 7 } else { 6 })),
        ("SubVersion", Tag::Int(1)),
        (
            "Metadata",
            Tag::Compound(Compound::of([
                ("Name", Tag::string(name)),
                ("Author", Tag::string(schematic.author.as_str())),
                ("Description", Tag::string(schematic.description.as_str())),
                ("RegionCount", Tag::Int(1)),
                ("TotalBlocks", Tag::Int(palette.blocks as i32)),
                ("TotalVolume", Tag::Int(sx.wrapping_mul(sy).wrapping_mul(sz))),
                ("TimeCreated", Tag::Long(schematic.created_at.unwrap_or(now))),
                ("TimeModified", Tag::Long(now)),
                ("EnclosingSize", xyz(sx, sy, sz)),
            ])),
        ),
        ("Regions", Tag::Compound(Compound::of([(name, Tag::Compound(region))]))),
    ]);
    Ok(write_nbt_gzip(&root, "")?)
}
