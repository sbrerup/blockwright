use std::collections::BTreeMap;
use std::sync::Arc;

use blockwright_core::blocks::{block_id, state_id};
use blockwright_core::formats::{read_sponge, write_sponge, ExportOptions, SpongeVersion};
use blockwright_core::nbt::{is_gzip, read_nbt, write_nbt_gzip, Compound, Tag};
use blockwright_core::volume::{Schematic, Volume};
use serde_json::{json, Value};

mod common;
use common::*;

fn v3() -> ExportOptions {
    options_for(&old_keys())
}

fn v2() -> ExportOptions {
    ExportOptions { sponge_version: SpongeVersion::V2, ..options_for(&old_keys()) }
}

/// The `Schematic` compound of a file of either version.
fn body(bytes: &[u8]) -> Compound {
    let root = read_nbt(bytes).unwrap().root;
    root.compound("Schematic").cloned().unwrap_or(root)
}

fn unsigned(bytes: &[u8]) -> Tag {
    Tag::bytes(bytes)
}

/// A version 2 file from a palette and one palette index per cell.
fn schem2_with(size: [i32; 3], palette: &[(&str, i32)], block_data: &[u8], more: Vec<(&str, Tag)>) -> Vec<u8> {
    let mut root = compound([
        ("Version", Tag::Int(2)),
        ("DataVersion", Tag::Int(3465)),
        ("Width", Tag::Short(size[0] as i16)),
        ("Height", Tag::Short(size[1] as i16)),
        ("Length", Tag::Short(size[2] as i16)),
        ("PaletteMax", Tag::Int(palette.len() as i32)),
        ("Palette", Tag::Compound(Compound::of(palette.iter().map(|&(k, v)| (k, Tag::Int(v)))))),
        ("BlockData", unsigned(block_data)),
    ]);
    for (key, value) in more {
        root.set(key, value);
    }
    write_nbt_gzip(&root, "Schematic").unwrap()
}

fn schem2(size: [i32; 3], palette: &[(&str, i32)], block_data: &[u8]) -> Vec<u8> {
    schem2_with(size, palette, block_data, Vec::new())
}

/// The build the writing tests write: random blocks and one chest with data.
fn build() -> Volume {
    let mut volume = volume_of(6, 4, 5, &states(30, 1));
    volume.set(2, 1, 3, block_id("chest"));
    volume.block_entities.insert(volume.index(2, 1, 3), Arc::new(chest_data()));
    volume
}

// ---------------------------------------------------------------- reading a file written by mcschematic

#[test]
fn mcschematic_reads_every_block() {
    // test/formats/fixtures/mcschematic-5x4x3.schem with the blocks its writer was given.
    let expected: Value = serde_json::from_slice(&fixture("mcschematic-5x4x3.json")).unwrap();
    let schematic = read_sponge(&fixture("mcschematic-5x4x3.schem")).unwrap();
    let size: Vec<usize> = expected["size"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap() as usize).collect();
    let blocks: BTreeMap<String, String> = expected["blocks"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
    assert_eq!(schematic.volume.size().to_vec(), size);
    assert_eq!(blocks_of(&schematic.volume), blocks);
    assert_eq!(schematic.data_version, Some(3465));
    assert!(schematic.warnings.is_empty());
}

// ---------------------------------------------------------------- writing version 3

fn written_v3() -> Vec<u8> {
    write_sponge(&Schematic { created_at: Some(1234), ..schematic_of(build()) }, &v3()).unwrap()
}

#[test]
fn v3_is_the_default_gzip_compressed_with_the_schematic_compound_inside_an_unnamed_root() {
    let bytes = written_v3();
    assert!(is_gzip(&bytes));
    let file = read_nbt(&bytes).unwrap();
    assert_eq!(file.name, "");
    assert_eq!(keys_of(&file.root), ["Schematic"]);
    assert_eq!(ExportOptions::new(&old_keys()).sponge_version, SpongeVersion::V3);
}

#[test]
fn v3_has_the_fields_of_the_specification_with_their_types() {
    let schem = body(&written_v3());
    assert_eq!(
        types_of(&schem),
        json!({
            "Version": "int",
            "DataVersion": "int",
            "Metadata": "compound",
            "Width": "short",
            "Height": "short",
            "Length": "short",
            "Offset": "intArray",
            "Blocks": "compound",
        })
    );
    let values = plain_compound(&schem);
    for (key, value) in
        [("Version", json!(3)), ("DataVersion", json!(4189)), ("Width", json!(6)), ("Height", json!(4)), ("Length", json!(5)), ("Offset", json!([0, 0, 0]))]
    {
        assert_eq!(values[key], value, "{key}");
    }
    assert_eq!(plain(schem.get("Metadata").unwrap()), json!({ "Name": "Test build", "Author": "Tester", "Date": 1234 }));
    assert_eq!(types_of(schem.compound("Blocks").unwrap()), json!({ "Palette": "compound", "Data": "byteArray", "BlockEntities": "list" }));
}

#[test]
fn v3_writes_the_palette_as_state_text_to_index_air_first() {
    let schem = body(&written_v3());
    let palette = schem.compound("Blocks").unwrap().compound("Palette").unwrap();
    assert_eq!(palette.number("minecraft:air", -1.0), 0.0);
    assert!(palette.number("minecraft:chest[type=single,facing=north,waterlogged=false]", -1.0) > 0.0);
    let mut indices: Vec<i64> = palette.iter().map(|(_, v)| v.as_number().unwrap() as i64).collect();
    indices.sort();
    assert_eq!(indices, (0..palette.len() as i64).collect::<Vec<_>>());
}

#[test]
fn v3_keeps_a_block_entity_as_pos_id_and_data() {
    let schem = body(&written_v3());
    let blocks = schem.compound("Blocks").unwrap();
    assert_eq!(
        plain(blocks.get("BlockEntities").unwrap()),
        json!([{ "Pos": [2, 1, 3], "Id": "minecraft:chest", "Data": { "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] } }])
    );
}

// ---------------------------------------------------------------- writing version 2

fn written_v2() -> Vec<u8> {
    write_sponge(&schematic_of(build()), &v2()).unwrap()
}

#[test]
fn v2_has_a_root_compound_named_schematic_with_the_fields_of_the_specification() {
    let bytes = written_v2();
    assert_eq!(read_nbt(&bytes).unwrap().name, "Schematic");
    let schem = body(&bytes);
    assert_eq!(
        types_of(&schem),
        json!({
            "Version": "int",
            "DataVersion": "int",
            "Metadata": "compound",
            "Width": "short",
            "Height": "short",
            "Length": "short",
            "Offset": "intArray",
            "PaletteMax": "int",
            "Palette": "compound",
            "BlockData": "byteArray",
            "BlockEntities": "list",
        })
    );
    let palette = schem.compound("Palette").unwrap();
    let values = plain_compound(&schem);
    assert_eq!(values["Version"], json!(2));
    assert_eq!(values["PaletteMax"], json!(palette.len()));
    assert_eq!(values["Offset"], json!([0, 0, 0]));
    assert_eq!(
        plain(schem.get("Metadata").unwrap()),
        json!({ "Name": "Test build", "Author": "Tester", "Date": NOW, "WEOffsetX": 0, "WEOffsetY": 0, "WEOffsetZ": 0 })
    );
}

#[test]
fn v2_keeps_a_block_entity_as_pos_and_id_with_its_data_beside_them() {
    assert_eq!(
        plain(body(&written_v2()).get("BlockEntities").unwrap()),
        json!([{ "Pos": [2, 1, 3], "Id": "minecraft:chest", "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] }])
    );
}

// ---------------------------------------------------------------- round trip

#[test]
fn round_trip_keeps_blocks_block_entities_and_metadata() {
    for (what, options) in [("version 3", v3()), ("version 2", v2())] {
        let mut volume = volume_of(7, 5, 3, &states(24, 1));
        volume.set(4, 2, 1, state_id("chest", &[("facing", "east")]));
        let cell = volume.index(4, 2, 1);
        volume.block_entities.insert(cell, Arc::new(chest_data()));
        let written = write_sponge(&Schematic { created_at: Some(99), ..schematic_of(volume.clone()) }, &options).unwrap();
        let read = read_sponge(&written).unwrap();
        assert_eq!(read.volume.size(), [7, 5, 3], "{what}");
        assert_eq!(read.volume.data, volume.data, "{what}");
        assert_eq!(block_entity_cells(&read.volume), [cell], "{what}");
        assert_eq!(*read.volume.block_entities[&cell], chest_data(), "{what}");
        assert_eq!(keys_of(&read.volume.block_entities[&cell]), ["id", "Items"], "{what}");
        assert_eq!(read.name, "Test build");
        assert_eq!(read.author, "Tester");
        assert_eq!(read.data_version, Some(4189));
        assert_eq!(read.origin, Some([0, 0, 0]));
        assert_eq!(read.created_at, Some(99));
        assert!(read.warnings.is_empty(), "{what}");
    }
}

#[test]
fn writes_palette_indices_above_127_as_varints_of_two_bytes() {
    for (what, options) in [("version 3", v3()), ("version 2", v2())] {
        let volume = volume_of(12, 9, 11, &states(400, 1));
        let bytes = write_sponge(&schematic_of(volume.clone()), &options).unwrap();
        let schem = body(&bytes);
        let data_tag = if options.sponge_version == SpongeVersion::V2 { schem.get("BlockData") } else { schem.compound("Blocks").unwrap().get("Data") };
        let Some(Tag::ByteArray(data)) = data_tag else { panic!("{what}: no block data") };
        assert!(data.len() > volume.data.len(), "{what}");
        // The first 400 cells hold the 400 states in order, so cell i has palette index i + 1 (air is 0):
        // one byte each up to 127, then 128 as 0x80 0x01 and 129 as 0x81 0x01.
        assert_eq!(data[..127], (1..=127).collect::<Vec<i8>>()[..], "{what}");
        assert_eq!(data[127..131].iter().map(|&b| b as u8).collect::<Vec<_>>(), [0x80, 0x01, 0x81, 0x01], "{what}");
        assert_eq!(read_sponge(&bytes).unwrap().volume.data, volume.data, "{what}");
    }
}

#[test]
fn keeps_sides_longer_than_32767_which_do_not_fit_a_signed_short() {
    let mut volume = Volume::new(40000, 1, 1);
    volume.set(0, 0, 0, block_id("stone"));
    volume.set(39999, 0, 0, block_id("dirt"));
    let bytes = write_sponge(&schematic_of(volume), &v3()).unwrap();
    assert_eq!(body(&bytes).get("Width"), Some(&Tag::Short((40000 - 65536) as i16)));
    let read = read_sponge(&bytes).unwrap();
    assert_eq!(read.volume.size(), [40000, 1, 1]);
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone"), ("39999,0,0", "minecraft:dirt")]));
}

// ---------------------------------------------------------------- reading

#[test]
fn reads_version_2_with_multi_byte_varints() {
    // Palette index 300 is 0xAC 0x02 as a varint.
    let read = read_sponge(&schem2([2, 1, 1], &[("minecraft:air", 0), ("minecraft:oak_log[axis=z]", 300)], &[0xac, 0x02, 0x00])).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:oak_log[axis=z]")]));
    assert_eq!(read.data_version, Some(3465));
}

#[test]
fn reads_sizes_as_unsigned_shorts() {
    let mut data = vec![0u8; 40000];
    data[39999] = 1;
    let read = read_sponge(&schem2([40000 - 65536, 1, 1], &[("minecraft:air", 0), ("minecraft:stone", 1)], &data)).unwrap();
    assert_eq!(read.volume.size(), [40000, 1, 1]);
    assert_eq!(blocks_of(&read.volume), blocks(&[("39999,0,0", "minecraft:stone")]));
}

#[test]
fn reads_the_offset_the_metadata_and_block_entities_of_version_2() {
    let chest = compound([("Pos", Tag::IntArray(vec![1, 0, 0])), ("Id", Tag::string("minecraft:chest")), ("Items", Tag::List(Vec::new()))]);
    let read = read_sponge(&schem2_with(
        [2, 1, 1],
        &[("minecraft:air", 0), ("minecraft:chest", 1)],
        &[0, 1],
        vec![
            ("Offset", Tag::IntArray(vec![-5, 64, 12])),
            ("Metadata", ctag([("Name", Tag::string("House")), ("Author", Tag::string("Someone")), ("Date", Tag::Long(777))])),
            ("BlockEntities", clist(vec![chest])),
            ("Entities", clist(vec![Compound::new()])),
        ],
    ))
    .unwrap();
    assert_eq!(read.name, "House");
    assert_eq!(read.author, "Someone");
    assert_eq!(read.created_at, Some(777));
    assert_eq!(read.origin, Some([-5, 64, 12]));
    assert_eq!(plain_compound(&read.volume.block_entities[&1]), json!({ "id": "minecraft:chest", "Items": [] }));
    assert_eq!(read.warnings, ["1 entity was not imported"]);
}

#[test]
fn reads_version_1_where_block_entities_are_tile_entities_with_a_content_version() {
    let sign =
        compound([("ContentVersion", Tag::Int(1)), ("Pos", Tag::IntArray(vec![0, 0, 0])), ("Id", Tag::string("minecraft:sign")), ("Text1", Tag::string("hi"))]);
    let bytes = write_nbt_gzip(
        &compound([
            ("Version", Tag::Int(1)),
            ("Width", Tag::Short(1)),
            ("Height", Tag::Short(1)),
            ("Length", Tag::Short(1)),
            ("PaletteMax", Tag::Int(1)),
            ("Palette", ctag([("minecraft:oak_sign[rotation=4]", Tag::Int(0))])),
            ("BlockData", unsigned(&[0])),
            ("TileEntities", clist(vec![sign])),
        ]),
        "Schematic",
    )
    .unwrap();
    let read = read_sponge(&bytes).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:oak_sign[rotation=4,waterlogged=false]")]));
    assert_eq!(plain_compound(&read.volume.block_entities[&0]), json!({ "id": "minecraft:sign", "Text1": "hi" }));
    assert_eq!(read.data_version, None);
}

#[test]
fn reads_version_3_with_the_block_entity_data_under_data() {
    let bytes = write_nbt_gzip(
        &compound([(
            "Schematic",
            ctag([
                ("Version", Tag::Int(3)),
                ("DataVersion", Tag::Int(4189)),
                ("Width", Tag::Short(2)),
                ("Height", Tag::Short(1)),
                ("Length", Tag::Short(1)),
                ("Offset", Tag::IntArray(vec![1, 2, 3])),
                (
                    "Blocks",
                    ctag([
                        ("Palette", ctag([("minecraft:chest[facing=south]", Tag::Int(0)), ("minecraft:air", Tag::Int(1))])),
                        ("Data", unsigned(&[1, 0])),
                        (
                            "BlockEntities",
                            clist(vec![compound([
                                ("Pos", Tag::IntArray(vec![1, 0, 0])),
                                ("Id", Tag::string("minecraft:chest")),
                                ("Data", ctag([("Items", Tag::List(Vec::new()))])),
                            ])]),
                        ),
                    ]),
                ),
                ("Entities", clist(vec![Compound::new(); 3])),
            ]),
        )]),
        "",
    )
    .unwrap();
    let read = read_sponge(&bytes).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("1,0,0", "minecraft:chest[facing=south,type=single,waterlogged=false]")]));
    assert_eq!(plain_compound(&read.volume.block_entities[&1]), json!({ "id": "minecraft:chest", "Items": [] }));
    assert_eq!(read.origin, Some([1, 2, 3]));
    assert_eq!(read.warnings, ["3 entities were not imported"]);
}

#[test]
fn reads_a_palette_index_the_palette_lacks_as_air_and_says_so() {
    let read = read_sponge(&schem2([3, 1, 1], &[("minecraft:air", 0), ("minecraft:stone", 1)], &[1, 9, 1])).unwrap();
    assert_eq!(read.volume.count(), 2);
    assert_eq!(read.warnings, ["1 block had damaged data and was left out"]);
}

#[test]
fn refuses_block_data_that_is_shorter_than_the_size_needs() {
    assert_refused(read_sponge(&schem2([4, 4, 4], &[("minecraft:stone", 0)], &[0, 0, 0])), "less block data than its size needs");
}

#[test]
fn refuses_block_data_that_ends_inside_a_varint_or_has_an_overlong_one() {
    assert_refused(read_sponge(&schem2([2, 1, 1], &[("minecraft:stone", 0)], &[0x00, 0x80])), "block data cannot be decoded");
    assert_refused(read_sponge(&schem2([1, 1, 1], &[("minecraft:stone", 0)], &[0x80, 0x80, 0x80, 0x80, 0x80, 0x00])), "block data cannot be decoded");
}

#[test]
fn refuses_a_size_that_is_too_large_before_allocating_anything() {
    assert_refused(read_sponge(&schem2([-1, -1, -1], &[("minecraft:stone", 0)], &[0])), "too large");
}

#[test]
fn refuses_a_version_it_does_not_know() {
    let bytes = write_nbt_gzip(&compound([("Schematic", ctag([("Version", Tag::Int(4))]))]), "").unwrap();
    assert_refused(read_sponge(&bytes), "version 4");
}

// ---------------------------------------------------------------- writing

#[test]
fn refuses_a_build_without_blocks() {
    assert_refused(write_sponge(&schematic_of(Volume::new(0, 0, 0)), &v3()), "There are no blocks to export");
    assert_refused(write_sponge(&schematic_of(Volume::new(2, 2, 2)), &v2()), "There are no blocks to export");
}

#[test]
fn refuses_a_side_longer_than_65535_blocks() {
    let mut volume = Volume::new(65536, 1, 1);
    volume.set(0, 0, 0, block_id("stone"));
    assert_refused(write_sponge(&schematic_of(volume), &v3()), "at most 65535 blocks");
}

#[test]
fn names_a_block_entity_without_an_id_after_its_block() {
    let mut volume = Volume::new(1, 1, 1);
    volume.set(0, 0, 0, block_id("barrel"));
    volume.block_entities.insert(0, Arc::new(compound([("Items", Tag::List(Vec::new()))])));
    let schem = body(&write_sponge(&schematic_of(volume), &v3()).unwrap());
    let entity = schem.compound("Blocks").unwrap().compounds("BlockEntities").next().unwrap();
    assert_eq!(entity.string("Id"), "minecraft:barrel");
}
