use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use blockwright_core::blocks::{block_id, state_id};
use blockwright_core::formats::bits::pack_aligned;
use blockwright_core::formats::png::placeholder_png;
use blockwright_core::formats::{read_axiom, write_axiom, ExportOptions};
use blockwright_core::nbt::{is_gzip, read_nbt, write_nbt, write_nbt_gzip, Compound, Tag};
use blockwright_core::volume::{Schematic, Volume};
use serde_json::{json, Value};

mod common;
use common::*;

fn options() -> ExportOptions {
    options_for(&new_keys())
}

const PNG_SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

struct Parts<'a> {
    header: &'a [u8],
    thumbnail: &'a [u8],
    block_data: &'a [u8],
    end: usize,
}

/// The three length-prefixed parts of a blueprint.
fn parts(bytes: &[u8]) -> Parts<'_> {
    let mut pos = 4;
    let mut next = || {
        let length = u32_at(bytes, pos) as usize;
        pos += 4 + length;
        &bytes[pos - length..pos]
    };
    let (header, thumbnail, block_data) = (next(), next(), next());
    Parts { header, thumbnail, block_data, end: pos }
}

fn blueprint_with(header: &Compound, block_data: &Compound, thumbnail: &[u8]) -> Vec<u8> {
    let chunks = [write_nbt(header, "").unwrap(), thumbnail.to_vec(), write_nbt_gzip(block_data, "").unwrap()];
    let mut out = vec![0x0a, 0xe5, 0xbb, 0x36];
    for chunk in chunks {
        out.extend_from_slice(&(chunk.len() as i32).to_be_bytes());
        out.extend_from_slice(&chunk);
    }
    out
}

fn blueprint(header: &Compound, block_data: &Compound) -> Vec<u8> {
    blueprint_with(header, block_data, &placeholder_png())
}

/// A blueprint with nothing in its header and the given sections.
fn blueprint_of(sections: Vec<Compound>) -> Vec<u8> {
    blueprint(&Compound::new(), &compound([("BlockRegion", clist(sections))]))
}

fn named(name: &str) -> Compound {
    compound([("Name", Tag::string(name))])
}

fn stone() -> Compound {
    named("minecraft:stone")
}

fn empty() -> Compound {
    named("minecraft:structure_void")
}

/// A section with the given palette indices by cell; without cells it has no data array.
fn section(x: i32, y: i32, z: i32, palette: Vec<Compound>, cells: Option<&[(usize, u16)]>) -> Compound {
    let entries = palette.len();
    let mut block_states = compound([("palette", clist(palette))]);
    if let Some(cells) = cells {
        let mut values = [0u16; 4096];
        for &(index, value) in cells {
            values[index] = value;
        }
        let bits = ((entries as f64).log2().ceil() as u32).max(4);
        block_states.set("data", Tag::LongArray(pack_aligned(&values, bits, None).unwrap()));
    }
    compound([("X", Tag::Int(x)), ("Y", Tag::Int(y)), ("Z", Tag::Int(z)), ("BlockStates", Tag::Compound(block_states))])
}

fn cell(x: usize, y: usize, z: usize) -> usize {
    (y * 16 + z) * 16 + x
}

/// The sections of a written blueprint.
fn sections_of(bytes: &[u8]) -> Vec<Compound> {
    read_nbt(parts(bytes).block_data).unwrap().root.compounds("BlockRegion").cloned().collect()
}

fn palette_of(section: &Compound) -> &[Tag] {
    section.compound("BlockStates").unwrap().list("palette")
}

fn data_of(section: &Compound) -> &[i64] {
    match section.compound("BlockStates").unwrap().get("data") {
        Some(Tag::LongArray(data)) => data,
        other => panic!("data is {other:?}"),
    }
}

// ---------------------------------------------------------------- blueprints saved by Axiom

#[test]
fn reads_blueprints_saved_by_axiom() {
    // Counts and bounds as printed by /tmp/tools/bpbounds.py for these files; the block at the
    // blueprint's origin and the number of blocks per name come from a decoder written in Python.
    #[allow(clippy::type_complexity)]
    let samples: [(&str, usize, [i32; 3], [i32; 3], &str, &str, &[(&str, usize)]); 5] = [
        (
            "Oak_airy05.bp",
            41,
            [-2, 0, -2],
            [3, 9, 3],
            "Oak_airy05",
            "minecraft:spruce_fence[east=false,north=false,south=false,waterlogged=false,west=false]",
            &[("spruce_fence", 12), ("oak_leaves", 27), ("spruce_fence_gate", 2)],
        ),
        (
            "birch_airy_medium01.bp",
            103,
            [-3, -9, -3],
            [3, 8, 3],
            "Birch_airy_Medium01",
            "minecraft:birch_wood[axis=y]",
            &[("birch_wood", 13), ("birch_leaves", 80), ("birch_fence", 10)],
        ),
        (
            "bushes01.bp",
            20,
            [-2, 0, -2],
            [2, 1, 2],
            "Bushes01",
            "minecraft:oak_wood[axis=y]",
            &[("oak_wood", 1), ("birch_leaves", 3), ("oak_leaves", 9), ("oak_sapling", 3), ("grass", 4)],
        ),
        (
            "pine_airy11.bp",
            88,
            [-2, 0, -2],
            [2, 30, 3],
            "pine_airy11",
            "minecraft:spruce_wood[axis=y]",
            &[("spruce_wood", 24), ("dark_oak_wood", 4), ("spruce_leaves", 55), ("dark_oak_fence", 5)],
        ),
        (
            "rock_large01.bp",
            180,
            [-3, 0, -6],
            [3, 5, 5],
            "Rock",
            "minecraft:cobblestone",
            &[("cobblestone", 15), ("mossy_cobblestone", 17), ("stone", 107), ("andesite", 31), ("cobblestone_slab", 10)],
        ),
    ];
    let Some(dir) = reference("samples") else { return };
    for (file, count, min, max, name, at_origin, per_name) in samples {
        let schematic = read_axiom(&std::fs::read(dir.join(file)).unwrap()).unwrap();
        let volume = &schematic.volume;
        assert_eq!(volume.count(), count, "{file}");
        assert_eq!(schematic.origin, Some(min), "{file}");
        assert_eq!([0, 1, 2].map(|axis| min[axis] + volume.size()[axis] as i32 - 1), max, "{file}");
        assert_eq!(schematic.name, name, "{file}");
        assert_eq!(schematic.author, "Mr_wizz", "{file}");
        // These are from an old revision of the format: no data version, header version 0.
        assert_eq!(schematic.data_version, None, "{file}");
        assert_eq!(schematic.thumbnail.as_ref().unwrap()[..8], PNG_SIGNATURE, "{file}");
        assert!(schematic.warnings.is_empty(), "{file}");

        let blocks = blocks_of(volume);
        assert_eq!(blocks[&format!("{},{},{}", -min[0], -min[1], -min[2])], at_origin, "{file}");
        let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
        for block in blocks.values() {
            let short = block.split('[').next().unwrap().trim_start_matches("minecraft:");
            *counted.entry(short).or_insert(0) += 1;
        }
        assert_eq!(counted, per_name.iter().copied().collect::<BTreeMap<_, _>>(), "{file}");
    }
}

// ---------------------------------------------------------------- the bytes of a written blueprint

fn written() -> (Volume, Vec<u8>) {
    let volume = volume_of(7, 5, 3, &states(24, 1));
    let bytes = write_axiom(&schematic_of(volume.clone()), &options()).unwrap();
    (volume, bytes)
}

#[test]
fn starts_with_the_magic_number() {
    assert_eq!(written().1[..4], [0x0a, 0xe5, 0xbb, 0x36]);
}

#[test]
fn has_three_length_prefixed_parts_that_add_up_to_the_file_size() {
    let bytes = written().1;
    let p = parts(&bytes);
    assert_eq!(p.end, bytes.len());
    assert_eq!(4 + 4 + p.header.len() + 4 + p.thumbnail.len() + 4 + p.block_data.len(), bytes.len());
}

#[test]
fn has_an_uncompressed_nbt_header() {
    let bytes = written().1;
    let header = parts(&bytes).header;
    assert!(!is_gzip(header));
    assert_eq!(header[0], 10); // a compound tag
    let file = read_nbt(header).unwrap();
    assert_eq!(file.name, "");
    assert_eq!(file.length, header.len());
}

#[test]
fn has_a_png_thumbnail() {
    let bytes = written().1;
    assert_eq!(parts(&bytes).thumbnail[..8], PNG_SIGNATURE);
}

#[test]
fn has_gzip_compressed_nbt_block_data() {
    let bytes = written().1;
    let block_data = parts(&bytes).block_data;
    assert!(is_gzip(block_data));
    assert_eq!(read_nbt(block_data).unwrap().name, "");
}

#[test]
fn writes_the_header_fields_with_the_types_axiom_uses() {
    let (volume, bytes) = written();
    let root = read_nbt(parts(&bytes).header).unwrap().root;
    assert_eq!(
        plain_compound(&root),
        json!({
            "Name": "Test build",
            "Author": "Tester",
            "Tags": [],
            "ThumbnailYaw": 135.0,
            "ThumbnailPitch": 30.0,
            "LockedThumbnail": 0,
            "BlockCount": volume.count(),
            "Version": 1,
            "ContainsAir": 0,
        })
    );
    assert_eq!(
        types_of(&root),
        json!({
            "Name": "string",
            "Author": "string",
            "Tags": "list",
            "ThumbnailYaw": "float",
            "ThumbnailPitch": "float",
            "LockedThumbnail": "byte",
            "BlockCount": "int",
            "Version": "long",
            "ContainsAir": "byte",
        })
    );
    assert_eq!(keys_of(&root), ["Name", "Author", "Tags", "ThumbnailYaw", "ThumbnailPitch", "LockedThumbnail", "BlockCount", "Version", "ContainsAir"]);
}

#[test]
fn writes_the_data_version_and_the_block_entity_list_beside_the_sections() {
    let bytes = written().1;
    let root = read_nbt(parts(&bytes).block_data).unwrap().root;
    assert_eq!(types_of(&root), json!({ "DataVersion": "int", "BlockRegion": "list", "BlockEntities": "list" }));
    assert_eq!(root.get("DataVersion"), Some(&Tag::Int(5136)));
}

// ---------------------------------------------------------------- sections

#[test]
fn centres_the_build_on_the_origin_in_x_and_z_and_starts_it_at_y_0() {
    // 37 wide: x runs from -18 to 18, which is sections -2 to 1. 5 long: z from -2 to 2, sections -1 and 0.
    let volume = volume_of(37, 17, 5, &states(30, 1));
    let bytes = write_axiom(&schematic_of(volume.clone()), &options()).unwrap();
    let sections = sections_of(&bytes);
    let coords = |key: &str| sections.iter().map(|s| s.number(key, f64::NAN) as i32).collect::<BTreeSet<_>>();
    assert_eq!(coords("X"), BTreeSet::from([-2, -1, 0, 1]));
    assert_eq!(coords("Y"), BTreeSet::from([0, 1]));
    assert_eq!(coords("Z"), BTreeSet::from([-1, 0]));
    let read = read_axiom(&bytes).unwrap();
    assert_eq!(read.origin, Some([-18, 0, -2]));
    assert_eq!(read.volume.size(), [37, 17, 5]);
    assert_eq!(read.volume.data, volume.data);
}

#[test]
fn puts_an_even_size_half_below_the_origin() {
    let volume = volume_of(6, 2, 4, &states(5, 1));
    let read = read_axiom(&write_axiom(&schematic_of(volume.clone()), &options()).unwrap()).unwrap();
    assert_eq!(read.origin, Some([-3, 0, -2]));
    assert_eq!(read.volume.data, volume.data);
}

#[test]
fn writes_structure_void_for_the_cells_without_a_block_always_with_a_data_array() {
    let mut volume = Volume::new(1, 1, 1);
    volume.set(0, 0, 0, block_id("stone"));
    let sections = sections_of(&write_axiom(&schematic_of(volume), &options()).unwrap());
    assert_eq!(sections.len(), 1);
    let only = &sections[0];
    assert_eq!(
        Value::Array(palette_of(only).iter().map(plain).collect()),
        json!([
            { "id": "minecraft:structure_void", "Name": "minecraft:structure_void" },
            { "id": "minecraft:stone", "Name": "minecraft:stone" },
        ])
    );
    let data = data_of(only);
    assert_eq!(data.len(), 256);
    assert_eq!(data[0], 1); // cell 0 is the stone, everything else entry 0
    assert!(data[1..].iter().all(|&long| long == 0));
}

#[test]
fn writes_both_key_styles_from_minecraft_26_3_on_and_only_name_and_properties_before() {
    let mut volume = Volume::new(1, 1, 1);
    volume.set(0, 0, 0, state_id("oak_log", &[("axis", "x")]));
    let palette = |data_version: i32| {
        let bytes = write_axiom(&schematic_of(volume.clone()), &options_for(&target(data_version))).unwrap();
        let sections = sections_of(&bytes);
        let entry = &palette_of(&sections[0])[1];
        (plain(entry), keys_of(entry.as_compound().unwrap()).join(","))
    };
    let both = json!({ "id": "minecraft:oak_log", "properties": { "axis": "x" }, "Name": "minecraft:oak_log", "Properties": { "axis": "x" } });
    let old = json!({ "Name": "minecraft:oak_log", "Properties": { "axis": "x" } });
    assert_eq!(palette(5136), (both.clone(), "id,properties,Name,Properties".to_string()));
    assert_eq!(palette(5023).0, both);
    assert_eq!(palette(4903).0, old);
    assert_eq!(palette(old_keys().data_version).0, old);
}

#[test]
fn uses_more_than_4_bits_when_one_section_has_more_than_16_palette_entries() {
    // 40 states and structure_void make 41 entries: 6 bits, 10 entries per long.
    let volume = volume_with(8, 8, 8, &states(40, 1), 3, 0.3);
    let bytes = write_axiom(&schematic_of(volume.clone()), &options()).unwrap();
    let sections = sections_of(&bytes);
    for s in &sections {
        let entries = palette_of(s).len();
        let bits = ((entries as f64).log2().ceil() as usize).max(4);
        assert_eq!(data_of(s).len(), 4096usize.div_ceil(64 / bits));
    }
    assert!(sections.iter().map(|s| palette_of(s).len()).max().unwrap() > 16);
    assert_eq!(read_axiom(&bytes).unwrap().volume.data, volume.data);
}

#[test]
fn leaves_out_sections_without_blocks() {
    // Two blocks 40 apart in y: the section between them is empty.
    let mut volume = Volume::new(1, 41, 1);
    volume.set(0, 0, 0, block_id("stone"));
    volume.set(0, 40, 0, block_id("dirt"));
    let bytes = write_axiom(&schematic_of(volume.clone()), &options()).unwrap();
    assert_eq!(sections_of(&bytes).iter().map(|s| s.number("Y", f64::NAN) as i32).collect::<Vec<_>>(), [0, 2]);
    assert_eq!(read_axiom(&bytes).unwrap().volume.data, volume.data);
}

// ---------------------------------------------------------------- round trip

#[test]
fn keeps_every_block_of_a_build_that_spans_many_sections() {
    let volume = volume_with(40, 35, 33, &states(300, 1), 7, 0.2);
    let read = read_axiom(&write_axiom(&schematic_of(volume.clone()), &options()).unwrap()).unwrap();
    assert_eq!(read.volume.size(), [40, 35, 33]);
    assert_eq!(read.origin, Some([-20, 0, -16]));
    assert_eq!(read.volume.data, volume.data);
    assert_eq!(read.name, "Test build");
    assert_eq!(read.author, "Tester");
    assert_eq!(read.description, "");
    assert_eq!(read.data_version, Some(5136));
    assert!(read.warnings.is_empty());
}

#[test]
fn reads_back_only_the_box_around_the_blocks() {
    let mut volume = Volume::new(9, 9, 9);
    volume.set(2, 3, 4, block_id("stone"));
    volume.set(5, 3, 6, block_id("dirt"));
    let read = read_axiom(&write_axiom(&schematic_of(volume), &options()).unwrap()).unwrap();
    assert_eq!(read.volume.size(), [4, 1, 3]);
    assert_eq!(read.origin, Some([2 - 4, 3, 4 - 4]));
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone"), ("3,0,2", "minecraft:dirt")]));
}

#[test]
fn keeps_block_entity_data_written_with_lowercase_x_y_z_in_blueprint_coordinates() {
    let mut volume = volume_of(7, 3, 9, &states(10, 1));
    volume.set(1, 2, 8, block_id("chest"));
    let cell = volume.index(1, 2, 8);
    let data = Arc::new(chest_data());
    volume.block_entities.insert(cell, data.clone());
    let bytes = write_axiom(&schematic_of(volume), &options()).unwrap();
    let root = read_nbt(parts(&bytes).block_data).unwrap().root;
    assert_eq!(
        plain(root.get("BlockEntities").unwrap()),
        json!([{ "x": 1 - 3, "y": 2, "z": 8 - 4, "id": "minecraft:chest", "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] }])
    );
    assert_eq!(keys_of(root.compounds("BlockEntities").next().unwrap()), ["x", "y", "z", "id", "Items"]);
    assert_eq!(keys_of(&data), ["id", "Items"]);
    let read = read_axiom(&bytes).unwrap();
    assert_eq!(block_entity_cells(&read.volume), [cell]);
    assert_eq!(*read.volume.block_entities[&cell], chest_data());
}

// ---------------------------------------------------------------- thumbnail

fn small() -> Volume {
    volume_of(2, 2, 2, &states(2, 1))
}

fn picture() -> Vec<u8> {
    [&PNG_SIGNATURE[..], &[1, 2, 3, 4]].concat()
}

#[test]
fn writes_the_picture_it_is_given_and_reads_it_back() {
    let bytes = write_axiom(&schematic_of(small()), &ExportOptions { thumbnail: Some(picture()), ..options() }).unwrap();
    assert_eq!(parts(&bytes).thumbnail, picture());
    assert_eq!(read_axiom(&bytes).unwrap().thumbnail, Some(picture()));
}

#[test]
fn falls_back_to_the_picture_the_build_came_with() {
    let bytes = write_axiom(&Schematic { thumbnail: Some(picture()), ..schematic_of(small()) }, &options()).unwrap();
    assert_eq!(parts(&bytes).thumbnail, picture());
}

#[test]
fn writes_a_96_by_96_placeholder_png_when_there_is_no_picture() {
    let bytes = write_axiom(&schematic_of(small()), &options()).unwrap();
    let thumbnail = parts(&bytes).thumbnail;
    assert_eq!(thumbnail[..8], PNG_SIGNATURE);
    assert_eq!(&thumbnail[12..16], b"IHDR");
    assert_eq!([u32_at(thumbnail, 16), u32_at(thumbnail, 20)], [96, 96]);
    assert_eq!(&thumbnail[thumbnail.len() - 8..thumbnail.len() - 4], b"IEND");
}

#[test]
fn refuses_a_picture_that_is_not_a_png() {
    assert_refused(write_axiom(&schematic_of(small()), &ExportOptions { thumbnail: Some(vec![1, 2, 3]), ..options() }), "not a PNG");
}

#[test]
fn reads_a_blueprint_whose_picture_is_not_a_png_as_having_no_picture() {
    let block_data = compound([("BlockRegion", clist(vec![section(0, 0, 0, vec![stone()], None)]))]);
    assert_eq!(read_axiom(&blueprint_with(&Compound::new(), &block_data, &[1, 2, 3])).unwrap().thumbnail, None);
    assert_eq!(read_axiom(&blueprint_with(&Compound::new(), &block_data, &[])).unwrap().thumbnail, None);
}

// ---------------------------------------------------------------- reading

#[test]
fn reads_a_header_from_an_old_revision_with_fields_missing() {
    let header = compound([("Name", Tag::string("Old one")), ("Version", Tag::Long(0))]);
    let block_data = compound([("BlockRegion", clist(vec![section(0, 0, 0, vec![empty(), stone()], Some(&[(0, 1)]))]))]);
    let read = read_axiom(&blueprint(&header, &block_data)).unwrap();
    assert_eq!(read.name, "Old one");
    assert_eq!(read.author, "");
    assert_eq!(read.data_version, None);
    assert_eq!(read.origin, Some([0, 0, 0]));
    assert!(read.warnings.is_empty());
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone")]));
}

#[test]
fn reads_a_section_without_data_as_its_first_palette_entry_everywhere() {
    let read = read_axiom(&blueprint_of(vec![section(-1, 0, 2, vec![stone()], None), section(5, 5, 5, vec![empty()], None)])).unwrap();
    assert_eq!(read.volume.size(), [16, 16, 16]);
    assert_eq!(read.origin, Some([-16, 0, 32]));
    assert_eq!(read.volume.count(), 4096);
}

#[test]
fn reads_air_and_structure_void_as_no_block_and_palettes_written_with_id_and_properties() {
    let palette = vec![
        compound([("id", Tag::string("minecraft:air"))]),
        compound([("id", Tag::string("minecraft:structure_void"))]),
        compound([("id", Tag::string("minecraft:oak_log")), ("properties", ctag([("axis", Tag::string("z"))]))]),
    ];
    let cells = [(cell(3, 4, 5), 2), (cell(6, 4, 5), 2), (cell(0, 0, 0), 1)];
    let read = read_axiom(&blueprint_of(vec![section(-1, 0, -1, palette, Some(&cells))])).unwrap();
    assert_eq!(read.origin, Some([-16 + 3, 4, -16 + 5]));
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:oak_log[axis=z]"), ("3,0,0", "minecraft:oak_log[axis=z]")]));
}

#[test]
fn reads_the_data_version_and_warns_about_entities() {
    let block_data = compound([
        ("DataVersion", Tag::Int(4189)),
        ("BlockRegion", clist(vec![section(0, 0, 0, vec![empty(), stone()], Some(&[(5, 1)]))])),
        ("Entities", clist(vec![Compound::new(), Compound::new()])),
    ]);
    let read = read_axiom(&blueprint(&Compound::new(), &block_data)).unwrap();
    assert_eq!(read.data_version, Some(4189));
    assert_eq!(read.warnings, ["2 entities were not imported"]);
}

#[test]
fn gives_an_empty_volume_for_a_blueprint_without_blocks() {
    let read = read_axiom(&blueprint_of(vec![section(0, 0, 0, vec![empty()], None)])).unwrap();
    assert_eq!(read.volume.size(), [0, 0, 0]);
    assert_eq!(read.origin, None);
}

#[test]
fn skips_block_entities_outside_the_build_or_on_an_empty_cell() {
    let at = |x: i32, y: i32, z: i32| compound([("id", Tag::string("minecraft:chest")), ("x", Tag::Int(x)), ("y", Tag::Int(y)), ("z", Tag::Int(z))]);
    let block_data = compound([
        ("BlockRegion", clist(vec![section(0, 0, 0, vec![empty(), stone()], Some(&[(cell(1, 0, 0), 1), (cell(3, 0, 0), 1)]))])),
        ("BlockEntities", clist(vec![at(1, 0, 0), at(2, 0, 0), at(99, 0, 0), compound([("id", Tag::string("minecraft:chest"))])])),
    ]);
    let read = read_axiom(&blueprint(&Compound::new(), &block_data)).unwrap();
    assert_eq!(block_entity_cells(&read.volume), [0]);
    assert_eq!(plain_compound(&read.volume.block_entities[&0]), json!({ "id": "minecraft:chest" }));
}

#[test]
fn refuses_a_file_that_is_cut_off() {
    let bytes = write_axiom(&schematic_of(volume_of(4, 4, 4, &states(4, 1))), &options()).unwrap();
    assert_refused(read_axiom(&bytes[..6]), "the file ends before its header does");
    assert_refused(read_axiom(&bytes[..bytes.len() - 10]), "the file ends before its block data does");
    assert_refused(read_axiom(&[1, 2, 3, 4, 5]), "not an Axiom blueprint");
}

#[test]
fn refuses_block_data_that_is_not_gzip_compressed_nbt() {
    let mut bytes = blueprint(&Compound::new(), &Compound::new());
    let (end, length) = {
        let p = parts(&bytes);
        (p.end, p.block_data.len())
    };
    bytes[end - length + 12..end].fill(0xff);
    assert_refused(read_axiom(&bytes), "its block data cannot be read");
}

#[test]
fn refuses_a_section_with_less_data_than_its_palette_needs() {
    let mut short = section(0, 0, 0, vec![empty(), stone()], Some(&[(0, 1)]));
    let mut block_states = short.compound("BlockStates").unwrap().clone();
    block_states.set("data", Tag::LongArray(vec![0; 10]));
    short.set("BlockStates", Tag::Compound(block_states));
    assert_refused(read_axiom(&blueprint_of(vec![short])), "less block data than its palette needs");
}

#[test]
fn refuses_sections_so_far_apart_that_the_build_would_be_too_large() {
    let far = vec![section(-100_000_000, 0, 0, vec![stone()], None), section(100_000_000, 0, 0, vec![stone()], None)];
    assert_refused(read_axiom(&blueprint_of(far)), "too large");
}

#[test]
fn refuses_more_sections_than_the_largest_build_can_hold_before_it_reads_them() {
    let many = vec![section(0, 0, 0, vec![stone()], None); 125_001];
    assert_refused(read_axiom(&blueprint_of(many)), "more sections than the largest build can hold");
}

#[test]
fn reads_a_palette_index_outside_the_palette_as_no_block_and_says_so() {
    let read = read_axiom(&blueprint_of(vec![section(0, 0, 0, vec![empty(), stone()], Some(&[(0, 1), (1, 7)]))])).unwrap();
    assert_eq!(read.volume.count(), 1);
    assert_eq!(read.warnings, ["1 block had damaged data and was left out"]);
}

// ---------------------------------------------------------------- writing

#[test]
fn refuses_a_build_without_blocks() {
    assert_refused(write_axiom(&schematic_of(Volume::new(0, 0, 0)), &options()), "There are no blocks to export");
    assert_refused(write_axiom(&schematic_of(Volume::new(3, 3, 3)), &options()), "There are no blocks to export");
}

#[test]
fn names_the_blueprint_unnamed_when_the_build_has_no_name() {
    let bytes = write_axiom(&Schematic { name: String::new(), ..schematic_of(volume_of(2, 2, 2, &states(2, 1))) }, &options()).unwrap();
    assert_eq!(read_nbt(parts(&bytes).header).unwrap().root.string("Name"), "Unnamed");
}
