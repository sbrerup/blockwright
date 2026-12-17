use std::collections::BTreeSet;
use std::sync::Arc;

use blockwright_core::blocks::{block_id, state_id, TargetVersion};
use blockwright_core::formats::{read_structure, write_structure, ExportOptions};
use blockwright_core::nbt::{is_gzip, read_nbt, write_nbt_gzip, Compound, Tag};
use blockwright_core::volume::{Schematic, Volume};
use serde_json::{json, Value};

mod common;
use common::*;

fn ints(values: &[i32]) -> Tag {
    Tag::List(values.iter().map(|&v| Tag::Int(v)).collect())
}

fn named(name: &str) -> Compound {
    compound([("Name", Tag::string(name))])
}

fn block(x: i32, y: i32, z: i32, state: i32) -> Compound {
    compound([("pos", ints(&[x, y, z])), ("state", Tag::Int(state))])
}

fn block_with(x: i32, y: i32, z: i32, state: i32, data: Compound) -> Compound {
    let mut out = block(x, y, z, state);
    out.set("nbt", Tag::Compound(data));
    out
}

fn structure_with(size: &[i32], palette: Vec<Compound>, blocks: Vec<Compound>, more: Vec<(&str, Tag)>) -> Vec<u8> {
    let mut root = compound([
        ("DataVersion", Tag::Int(4189)),
        ("size", ints(size)),
        ("palette", clist(palette)),
        ("blocks", clist(blocks)),
        ("entities", Tag::List(Vec::new())),
    ]);
    for (key, value) in more {
        root.set(key, value);
    }
    write_nbt_gzip(&root, "").unwrap()
}

fn structure(size: &[i32], palette: Vec<Compound>, blocks: Vec<Compound>) -> Vec<u8> {
    structure_with(size, palette, blocks, Vec::new())
}

/// Options without a time, as the structure tests of the web client have them: the format keeps none.
fn options(target: &TargetVersion) -> ExportOptions {
    ExportOptions::new(target)
}

// ---------------------------------------------------------------- structure files saved by the game

fn vanilla(name: &str) -> Option<Vec<u8>> {
    let path = reference("vanilla")?.join(name);
    Some(std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

#[test]
fn reads_the_same_blocks_from_a_file_with_id_properties_and_one_with_name_properties() {
    let (Some(newer), Some(older)) = (vanilla("v-26.4.nbt"), vanilla("v-1.21.11.nbt")) else { return };
    let newer = read_structure(&newer).unwrap();
    let older = read_structure(&older).unwrap();
    assert_eq!(newer.data_version, Some(5136));
    assert_eq!(older.data_version, Some(4671));
    assert_eq!(newer.volume.size(), [7, 7, 7]);
    assert_eq!(newer.volume.count(), 153);
    assert_eq!(blocks_of(&newer.volume), blocks_of(&older.volume));
    assert_eq!(newer.volume.data, older.volume.data);
    assert!(newer.warnings.is_empty());
    assert!(older.warnings.is_empty());
}

#[test]
fn reads_the_block_entity_data_of_a_jigsaw_block() {
    let Some(bytes) = vanilla("v-26.4.nbt") else { return };
    let volume = read_structure(&bytes).unwrap().volume;
    let data = &volume.block_entities[&volume.index(0, 0, 3)];
    assert!(blocks_of(&volume)["0,0,3"].starts_with("minecraft:jigsaw["));
    assert_eq!(data.string("id"), "minecraft:jigsaw");
    let mut keys = keys_of(data);
    keys.sort();
    assert_eq!(keys, ["final_state", "id", "joint", "name", "pool", "target"]);
}

#[test]
fn writes_a_file_shaped_like_the_game_writes_it() {
    // The same keys and tag types as the game's own file for the same version: at the root, in a
    // block with and without block entity data, and in the palette.
    let shape = |bytes: &[u8]| -> Value {
        let root = read_nbt(bytes).unwrap().root;
        let palette_keys: BTreeSet<String> = root.compounds("palette").flat_map(|entry| entry.iter().map(|(k, _)| k.clone())).collect();
        json!({
            "root": types_of(&root),
            "block": types_of(root.compounds("blocks").find(|b| !b.has("nbt")).unwrap()),
            "blockWithData": types_of(root.compounds("blocks").find(|b| b.has("nbt")).unwrap()),
            "paletteKeys": palette_keys,
        })
    };
    let files = [
        ("v-26.4.nbt", new_keys(), ["id", "properties"]),
        ("v-1.21.11.nbt", TargetVersion { id: "1.21.11".to_string(), data_version: 4671 }, ["Name", "Properties"]),
    ];
    for (file, target, palette_keys) in files {
        let Some(original) = vanilla(file) else { return };
        let read = read_structure(&original).unwrap();
        let written = write_structure(&read, &options_for(&target)).unwrap();
        assert_eq!(shape(&original)["paletteKeys"], json!(palette_keys), "{file}");
        assert_eq!(shape(&written), shape(&original), "{file}");
        assert_eq!(read_structure(&written).unwrap().volume.data, read.volume.data, "{file}");
    }
}

// ---------------------------------------------------------------- writing

fn build() -> (Volume, Arc<Compound>) {
    let mut volume = Volume::new(3, 2, 2);
    volume.set(0, 0, 0, block_id("stone"));
    volume.set(2, 1, 1, state_id("oak_log", &[("axis", "x")]));
    volume.set(1, 0, 1, block_id("chest"));
    let data = Arc::new(chest_data());
    volume.block_entities.insert(volume.index(1, 0, 1), data.clone());
    (volume, data)
}

#[test]
fn writes_gzip_compressed_nbt_with_an_unnamed_root() {
    let bytes = write_structure(&schematic_of(build().0), &options(&new_keys())).unwrap();
    assert!(is_gzip(&bytes));
    let file = read_nbt(&bytes).unwrap();
    assert_eq!(file.name, "");
    // Nothing follows the root compound.
    assert_eq!(file.length, blockwright_core::nbt::gunzip_if_needed(&bytes, 1 << 20).unwrap().len());
}

#[test]
fn lists_only_the_cells_with_a_block_and_leaves_air_out_of_the_palette() {
    let (volume, data) = build();
    let root = read_nbt(&write_structure(&schematic_of(volume), &options(&new_keys())).unwrap()).unwrap().root;
    assert_eq!(types_of(&root), json!({ "DataVersion": "int", "size": "list", "palette": "list", "blocks": "list", "entities": "list" }));
    assert_eq!(keys_of(&root), ["DataVersion", "size", "palette", "blocks", "entities"]);
    assert_eq!(
        plain_compound(&root),
        json!({
            "DataVersion": 5136,
            "size": [3, 2, 2],
            "palette": [
                { "id": "minecraft:stone" },
                { "id": "minecraft:chest", "properties": { "type": "single", "facing": "north", "waterlogged": "false" } },
                { "id": "minecraft:oak_log", "properties": { "axis": "x" } },
            ],
            "blocks": [
                { "pos": [0, 0, 0], "state": 0 },
                { "pos": [1, 0, 1], "state": 1, "nbt": { "id": "minecraft:chest", "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] } },
                { "pos": [2, 1, 1], "state": 2 },
            ],
            "entities": [],
        })
    );
    // The entries of a block come in the order the game writes them, with ints for the position.
    let with_data = root.compounds("blocks").nth(1).unwrap();
    assert_eq!(keys_of(with_data), ["pos", "state", "nbt"]);
    assert_eq!(with_data.get("pos"), Some(&ints(&[1, 0, 1])));
    assert_eq!(keys_of(&data), ["id", "Items"]);
}

#[test]
fn writes_id_and_properties_from_minecraft_26_3_on_name_and_properties_before() {
    let palette = |data_version: i32| {
        let root = read_nbt(&write_structure(&schematic_of(build().0), &options(&target(data_version))).unwrap()).unwrap().root;
        plain(&root.list("palette")[2])
    };
    assert_eq!(palette(5136), json!({ "id": "minecraft:oak_log", "properties": { "axis": "x" } }));
    assert_eq!(palette(5023), json!({ "id": "minecraft:oak_log", "properties": { "axis": "x" } }));
    assert_eq!(palette(4903), json!({ "Name": "minecraft:oak_log", "Properties": { "axis": "x" } }));
    assert_eq!(palette(4189), json!({ "Name": "minecraft:oak_log", "Properties": { "axis": "x" } }));
}

#[test]
fn refuses_a_build_without_blocks() {
    assert_refused(write_structure(&schematic_of(Volume::new(0, 0, 0)), &options(&new_keys())), "There are no blocks to export");
    assert_refused(write_structure(&schematic_of(Volume::new(2, 2, 2)), &options(&new_keys())), "There are no blocks to export");
}

// ---------------------------------------------------------------- round trip

#[test]
fn round_trip_keeps_every_block_and_block_entity() {
    for (what, target) in [("id and properties", new_keys()), ("Name and Properties", old_keys())] {
        let mut volume = volume_of(7, 5, 3, &states(24, 1));
        volume.set(3, 4, 2, state_id("chest", &[("facing", "west")]));
        let cell = volume.index(3, 4, 2);
        volume.block_entities.insert(cell, Arc::new(chest_data()));
        let read = read_structure(&write_structure(&schematic_of(volume.clone()), &options(&target)).unwrap()).unwrap();
        assert_eq!(read.volume.size(), [7, 5, 3], "{what}");
        assert_eq!(read.volume.data, volume.data, "{what}");
        assert_eq!(block_entity_cells(&read.volume), [cell], "{what}");
        assert_eq!(*read.volume.block_entities[&cell], chest_data(), "{what}");
        assert_eq!(keys_of(&read.volume.block_entities[&cell]), ["id", "Items"], "{what}");
        let Schematic { name, author, description, data_version, warnings, .. } = read;
        assert_eq!((name.as_str(), author.as_str(), description.as_str()), ("", "", ""), "{what}");
        assert_eq!(data_version, Some(target.data_version), "{what}");
        assert!(warnings.is_empty(), "{what}");
    }
}

#[test]
fn keeps_the_size_of_a_build_with_air_around_it() {
    let mut volume = Volume::new(5, 5, 5);
    volume.set(2, 2, 2, block_id("stone"));
    let read = read_structure(&write_structure(&schematic_of(volume), &options(&new_keys())).unwrap()).unwrap();
    assert_eq!(read.volume.size(), [5, 5, 5]);
    assert_eq!(blocks_of(&read.volume), blocks(&[("2,2,2", "minecraft:stone")]));
}

// ---------------------------------------------------------------- reading

#[test]
fn reads_the_air_the_game_lists_as_blocks() {
    let read =
        read_structure(&structure(&[2, 1, 1], vec![named("minecraft:air"), named("minecraft:stone")], vec![block(0, 0, 0, 0), block(1, 0, 0, 1)])).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("1,0,0", "minecraft:stone")]));
    assert!(read.warnings.is_empty());
}

#[test]
fn uses_the_first_palette_of_a_file_with_several() {
    let bytes = write_nbt_gzip(
        &compound([
            ("DataVersion", Tag::Int(4189)),
            ("size", ints(&[1, 1, 1])),
            ("palettes", Tag::List(vec![clist(vec![named("minecraft:stone")]), clist(vec![named("minecraft:dirt")])])),
            ("blocks", clist(vec![block(0, 0, 0, 0)])),
            ("entities", Tag::List(Vec::new())),
        ]),
        "",
    )
    .unwrap();
    assert_eq!(blocks_of(&read_structure(&bytes).unwrap().volume), blocks(&[("0,0,0", "minecraft:stone")]));
}

#[test]
fn takes_a_position_out_of_block_entity_data_and_warns_about_entities() {
    let chest = compound([("id", Tag::string("minecraft:chest")), ("x", Tag::Int(5)), ("y", Tag::Int(6)), ("z", Tag::Int(7))]);
    let entities = clist(vec![compound([("nbt", Tag::Compound(Compound::new()))])]);
    let read =
        read_structure(&structure_with(&[1, 1, 1], vec![named("minecraft:chest")], vec![block_with(0, 0, 0, 0, chest)], vec![("entities", entities)])).unwrap();
    assert_eq!(plain_compound(&read.volume.block_entities[&0]), json!({ "id": "minecraft:chest" }));
    assert_eq!(read.warnings, ["1 entity was not imported"]);
}

#[test]
fn leaves_out_blocks_with_a_position_or_state_that_cannot_be_right_and_says_so() {
    let palette = vec![named("minecraft:stone")];
    let blocks_in = vec![block(0, 0, 0, 0), block(5, 0, 0, 0), block(0, -1, 0, 0), block(1, 0, 0, 3), block(1, 0, 0, -1)];
    let read = read_structure(&structure(&[2, 1, 1], palette, blocks_in)).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone")]));
    assert_eq!(read.warnings, ["4 blocks had damaged data and were left out"]);
}

#[test]
fn refuses_a_size_that_is_missing_negative_or_too_large() {
    assert_refused(read_structure(&write_nbt_gzip(&compound([("palette", Tag::List(Vec::new()))]), "").unwrap()), "does not give a size");
    assert_refused(read_structure(&structure(&[2, -1, 2], Vec::new(), Vec::new())), "not valid");
    assert_refused(read_structure(&structure(&[800, 800, 801], Vec::new(), Vec::new())), "too large");
}
