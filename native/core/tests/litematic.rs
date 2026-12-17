use blockwright_core::blocks::{block_id, state_id};
use blockwright_core::formats::bits::pack_tight;
use blockwright_core::formats::{read_litematic, write_litematic, ExportOptions};
use blockwright_core::nbt::{is_gzip, read_nbt, write_nbt_gzip, Compound, Tag};
use blockwright_core::volume::{Schematic, Volume};
use serde_json::json;

mod common;
use common::*;

fn options() -> ExportOptions {
    options_for(&new_keys())
}

fn xyz(x: i32, y: i32, z: i32) -> Tag {
    ctag([("x", Tag::Int(x)), ("y", Tag::Int(y)), ("z", Tag::Int(z))])
}

/// A region the way Litematica writes it, from palette indices in y, z, x order.
fn region_with(position: [i32; 3], size: [i32; 3], palette: &[Compound], cells: &[u32], tiles: Vec<Compound>, entities: Vec<Compound>) -> Compound {
    let bits = ((palette.len() as f64).log2().ceil() as u32).max(2);
    compound([
        ("Position", xyz(position[0], position[1], position[2])),
        ("Size", xyz(size[0], size[1], size[2])),
        ("BlockStatePalette", clist(palette.to_vec())),
        ("BlockStates", Tag::LongArray(pack_tight(cells, bits, None).unwrap())),
        ("TileEntities", clist(tiles)),
        ("Entities", clist(entities)),
        ("PendingBlockTicks", Tag::List(Vec::new())),
        ("PendingFluidTicks", Tag::List(Vec::new())),
    ])
}

fn region(position: [i32; 3], size: [i32; 3], palette: &[Compound], cells: &[u32]) -> Compound {
    region_with(position, size, palette, cells, Vec::new(), Vec::new())
}

fn litematic_with(regions: Vec<(&str, Compound)>, metadata: Compound) -> Vec<u8> {
    write_nbt_gzip(
        &compound([
            ("MinecraftDataVersion", Tag::Int(4189)),
            ("Version", Tag::Int(7)),
            ("SubVersion", Tag::Int(1)),
            ("Metadata", Tag::Compound(metadata)),
            ("Regions", Tag::Compound(Compound::of(regions.into_iter().map(|(name, region)| (name, Tag::Compound(region)))))),
        ]),
        "",
    )
    .unwrap()
}

fn litematic(regions: Vec<(&str, Compound)>) -> Vec<u8> {
    litematic_with(regions, Compound::new())
}

fn named(name: &str) -> Compound {
    compound([("Name", Tag::string(name))])
}

/// The root of a written file.
fn root_of(bytes: &[u8]) -> Compound {
    read_nbt(bytes).unwrap().root
}

/// The one region of a file written for the test build.
fn written_region(root: &Compound) -> &Compound {
    root.compound("Regions").unwrap().compound("Test build").unwrap()
}

// ---------------------------------------------------------------- reading a file written by litemapy

// test/formats/fixtures/litemapy-two-regions.litematic: region "main" at 0,0,0 with size 4,3,5
// and region "flipped" at 8,2,-1 with size -3,2,-2. The positions below count from the lowest
// corner of the box around both, which is 0,0,-2.
fn litemapy() -> Schematic {
    read_litematic(&fixture("litemapy-two-regions.litematic")).unwrap()
}

#[test]
fn litemapy_reads_the_metadata() {
    let schematic = litemapy();
    assert_eq!(schematic.name, "Fixture");
    assert_eq!(schematic.author, "litemapy");
    assert_eq!(schematic.description, "Two regions, one with negative sizes");
    assert_eq!(schematic.data_version, Some(2975));
    assert_eq!(schematic.created_at, Some(1_700_000_000_000));
    assert_eq!(schematic.modified_at, Some(1_700_000_360_000));
    assert_eq!(schematic.thumbnail, None);
    assert!(schematic.warnings.is_empty());
}

#[test]
fn litemapy_merges_the_regions_into_one_volume() {
    let schematic = litemapy();
    assert_eq!(schematic.volume.size(), [9, 4, 7]);
    assert_eq!(schematic.origin, Some([0, 0, -2]));
    let mut expected = std::collections::BTreeMap::new();
    for x in 0..4 {
        for z in 2..7 {
            expected.insert(format!("{x},0,{z}"), "minecraft:stone".to_string());
        }
    }
    expected.extend(blocks(&[
        ("0,0,2", "minecraft:cobblestone"),
        ("1,1,3", "minecraft:oak_log[axis=x]"),
        ("2,1,3", "minecraft:oak_stairs[facing=east,half=top,shape=straight,waterlogged=false]"),
        ("2,2,4", "minecraft:spruce_leaves[distance=3,persistent=true,waterlogged=false]"),
        ("3,2,6", "minecraft:glass"),
        ("0,1,6", "minecraft:chest[facing=west,type=single,waterlogged=false]"),
        // the region with negative sizes
        ("8,2,1", "minecraft:gold_block"),
        ("6,3,0", "minecraft:iron_block"),
        ("7,2,0", "minecraft:redstone_wire[east=side,north=none,power=7,south=up,west=none]"),
    ]));
    assert_eq!(blocks_of(&schematic.volume), expected);
}

#[test]
fn litemapy_keeps_the_chest_data_without_its_position() {
    let volume = litemapy().volume;
    assert_eq!(block_entity_cells(&volume), [volume.index(0, 1, 6)]);
    assert_eq!(
        plain_compound(&volume.block_entities[&volume.index(0, 1, 6)]),
        json!({ "id": "minecraft:chest", "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] })
    );
}

// ---------------------------------------------------------------- writing

#[test]
fn writes_gzip_compressed_nbt_with_an_unnamed_root() {
    let bytes = write_litematic(&schematic_of(volume_of(3, 3, 3, &states(3, 1))), &options()).unwrap();
    assert!(is_gzip(&bytes));
    assert_eq!(read_nbt(&bytes).unwrap().name, "");
}

#[test]
fn writes_the_versions_litematica_uses_for_the_target() {
    let volume = volume_of(3, 3, 3, &states(3, 1));
    let versions = |data_version: i32| {
        let root = plain_compound(&root_of(&write_litematic(&schematic_of(volume.clone()), &options_for(&target(data_version))).unwrap()));
        json!([root["MinecraftDataVersion"], root["Version"], root["SubVersion"]])
    };
    assert_eq!(versions(5136), json!([5136, 7, 1]));
    assert_eq!(versions(3837), json!([3837, 7, 1])); // 1.20.5
    assert_eq!(versions(3700), json!([3700, 6, 1])); // 1.20.4
}

#[test]
fn writes_the_metadata() {
    let volume = volume_of(7, 5, 3, &states(24, 1));
    let count = volume.count();
    let root = root_of(&write_litematic(&Schematic { created_at: Some(1_600_000_000_000), ..schematic_of(volume) }, &options()).unwrap());
    let meta = root.compound("Metadata").unwrap();
    assert_eq!(
        plain_compound(meta),
        json!({
            "Name": "Test build",
            "Author": "Tester",
            "Description": "A build for the tests",
            "RegionCount": 1,
            "TotalBlocks": count,
            "TotalVolume": 105,
            "TimeCreated": 1_600_000_000_000i64,
            "TimeModified": NOW,
            "EnclosingSize": { "x": 7, "y": 5, "z": 3 },
        })
    );
    let types = types_of(meta);
    for (key, kind) in [("RegionCount", "int"), ("TotalBlocks", "int"), ("TotalVolume", "int"), ("TimeCreated", "long"), ("TimeModified", "long")] {
        assert_eq!(types[key], kind, "{key}");
    }
}

#[test]
fn writes_one_region_named_after_the_build_at_0_0_0_with_positive_sizes() {
    let volume = volume_of(7, 5, 3, &states(24, 1));
    let root = root_of(&write_litematic(&schematic_of(volume), &options()).unwrap());
    assert_eq!(keys_of(root.compound("Regions").unwrap()), ["Test build"]);
    let written = written_region(&root);
    assert_eq!(
        types_of(written),
        json!({
            "Position": "compound",
            "Size": "compound",
            "BlockStatePalette": "list",
            "BlockStates": "longArray",
            "TileEntities": "list",
            "Entities": "list",
            "PendingBlockTicks": "list",
            "PendingFluidTicks": "list",
        })
    );
    assert_eq!(plain(written.get("Position").unwrap()), json!({ "x": 0, "y": 0, "z": 0 }));
    assert_eq!(plain(written.get("Size").unwrap()), json!({ "x": 7, "y": 5, "z": 3 }));
}

#[test]
fn names_the_region_unnamed_when_the_build_has_no_name() {
    let schematic = Schematic { name: String::new(), ..schematic_of(volume_of(2, 2, 2, &states(2, 1))) };
    let root = root_of(&write_litematic(&schematic, &options()).unwrap());
    assert_eq!(keys_of(root.compound("Regions").unwrap()), ["Unnamed"]);
    assert_eq!(root.compound("Metadata").unwrap().string("Name"), "Unnamed");
}

#[test]
fn writes_the_palette_with_name_and_properties_on_every_target_air_first() {
    let stairs = state_id("oak_stairs", &[("facing", "east"), ("half", "top")]);
    let mut volume = Volume::new(2, 1, 1);
    volume.set(1, 0, 0, stairs);
    for target in [new_keys(), common::target(3700)] {
        let root = root_of(&write_litematic(&schematic_of(volume.clone()), &options_for(&target)).unwrap());
        let palette = plain(written_region(&root).get("BlockStatePalette").unwrap());
        assert_eq!(
            palette,
            json!([
                { "Name": "minecraft:air" },
                { "Name": "minecraft:oak_stairs", "Properties": { "facing": "east", "half": "top", "shape": "straight", "waterlogged": "false" } },
            ])
        );
    }
}

#[test]
fn packs_with_at_least_2_bits_and_as_many_longs_as_the_bits_need() {
    let longs = |volume: Volume| {
        let root = root_of(&write_litematic(&schematic_of(volume), &options()).unwrap());
        match written_region(&root).get("BlockStates") {
            Some(Tag::LongArray(longs)) => longs.len(),
            other => panic!("BlockStates is {other:?}"),
        }
    };
    assert_eq!(longs(volume_of(3, 3, 3, &states(1, 1))), 1); // 27 cells of 2 bits
    assert_eq!(longs(volume_of(4, 4, 4, &states(3, 1))), 2); // 64 cells of 2 bits, ending exactly on a long
    assert_eq!(longs(volume_of(7, 5, 3, &states(24, 1))), 9); // 105 cells of 5 bits = 525 bits
    assert_eq!(longs(volume_of(9, 7, 5, &states(40, 1))), 30); // 315 cells of 6 bits = 1890 bits
}

#[test]
fn writes_tile_entities_with_their_position_in_the_region() {
    let mut volume = Volume::new(3, 4, 5);
    volume.set(2, 1, 3, block_id("chest"));
    let data = std::sync::Arc::new(chest_data());
    volume.block_entities.insert(volume.index(2, 1, 3), data.clone());
    let root = root_of(&write_litematic(&schematic_of(volume), &options()).unwrap());
    let tiles = plain(written_region(&root).get("TileEntities").unwrap());
    assert_eq!(tiles, json!([{ "x": 2, "y": 1, "z": 3, "id": "minecraft:chest", "Items": [{ "Slot": 0, "id": "minecraft:diamond", "count": 3 }] }]));
    // The position comes first, as Litematica writes it, and the build's own data is as it was.
    assert_eq!(keys_of(written_region(&root).compounds("TileEntities").next().unwrap()), ["x", "y", "z", "id", "Items"]);
    assert_eq!(keys_of(&data), ["id", "Items"]);
}

#[test]
fn refuses_a_build_without_blocks() {
    assert_refused(write_litematic(&schematic_of(Volume::new(0, 0, 0)), &options()), "There are no blocks to export");
    assert_refused(write_litematic(&schematic_of(Volume::new(4, 4, 4)), &options()), "There are no blocks to export");
}

// ---------------------------------------------------------------- round trip

#[test]
fn round_trip_keeps_every_block() {
    for (what, sx, sy, sz, count) in
        [("2 bits", 3, 3, 3, 1), ("5 bits, 525 bits in all", 7, 5, 3, 24), ("6 bits, 1890 bits in all", 9, 7, 5, 40), ("9 bits", 12, 9, 11, 300)]
    {
        let volume = volume_of(sx, sy, sz, &states(count, sx as u32));
        let written = write_litematic(&Schematic { created_at: Some(5), ..schematic_of(volume.clone()) }, &options()).unwrap();
        let read = read_litematic(&written).unwrap();
        assert_eq!(read.volume.size(), [sx, sy, sz], "{what}");
        assert_eq!(read.volume.data, volume.data, "{what}");
        assert_eq!(read.name, "Test build");
        assert_eq!(read.author, "Tester");
        assert_eq!(read.description, "A build for the tests");
        assert_eq!(read.data_version, Some(5136));
        assert_eq!(read.origin, Some([0, 0, 0]));
        assert_eq!(read.created_at, Some(5));
        assert_eq!(read.modified_at, Some(NOW));
        assert!(read.warnings.is_empty(), "{what}");
    }
}

#[test]
fn round_trip_keeps_block_entity_data() {
    let mut volume = volume_of(4, 3, 5, &states(10, 1));
    volume.set(1, 2, 4, block_id("chest"));
    let cell = volume.index(1, 2, 4);
    volume.block_entities.insert(cell, std::sync::Arc::new(chest_data()));
    let read = read_litematic(&write_litematic(&schematic_of(volume), &options()).unwrap()).unwrap();
    assert_eq!(block_entity_cells(&read.volume), [cell]);
    assert_eq!(*read.volume.block_entities[&cell], chest_data());
    assert_eq!(keys_of(&read.volume.block_entities[&cell]), ["id", "Items"]);
}

// ---------------------------------------------------------------- reading

#[test]
fn reads_palettes_written_with_id_and_properties() {
    let palette = [
        compound([("id", Tag::string("minecraft:air"))]),
        compound([("id", Tag::string("minecraft:oak_log")), ("properties", ctag([("axis", Tag::string("z"))]))]),
    ];
    let read = read_litematic(&litematic(vec![("a", region([0, 0, 0], [2, 1, 1], &palette, &[1, 0]))])).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:oak_log[axis=z]")]));
}

#[test]
fn counts_a_region_with_negative_sizes_down_from_its_position() {
    // Size -2,1,-3 at 5,0,5 covers x 4..5 and z 3..5; cell 0 is the lowest corner 4,0,3.
    let palette = [named("minecraft:air"), named("minecraft:stone"), named("minecraft:dirt")];
    let read = read_litematic(&litematic(vec![("a", region([5, 0, 5], [-2, 1, -3], &palette, &[1, 0, 0, 0, 0, 2]))])).unwrap();
    assert_eq!(read.volume.size(), [2, 1, 3]);
    assert_eq!(read.origin, Some([4, 0, 3]));
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone"), ("1,0,2", "minecraft:dirt")]));
}

#[test]
fn lets_a_later_region_overwrite_an_earlier_one_except_with_air() {
    let palette = [named("minecraft:air"), named("minecraft:stone"), named("minecraft:dirt")];
    let chest = [named("minecraft:air"), named("minecraft:chest")];
    let tile = |x: i32| compound([("id", Tag::string("minecraft:chest")), ("x", Tag::Int(x)), ("y", Tag::Int(0)), ("z", Tag::Int(0))]);
    let read = read_litematic(&litematic(vec![
        ("first", region_with([0, 0, 0], [3, 1, 1], &chest, &[0, 1, 1], vec![tile(1), tile(2)], Vec::new())),
        ("second", region([1, 0, 0], [3, 1, 1], &palette, &[2, 0, 1])),
    ]))
    .unwrap();
    assert_eq!(read.volume.size(), [4, 1, 1]);
    assert_eq!(
        blocks_of(&read.volume),
        blocks(&[("1,0,0", "minecraft:dirt"), ("2,0,0", "minecraft:chest[facing=north,type=single,waterlogged=false]"), ("3,0,0", "minecraft:stone")])
    );
    // The chest that was overwritten loses its data; the one under the second region's air keeps it.
    assert_eq!(block_entity_cells(&read.volume), [2]);
}

#[test]
fn warns_about_entities_which_are_not_kept() {
    let palette = [named("minecraft:air"), named("minecraft:stone")];
    let entity = compound([("id", Tag::string("minecraft:pig"))]);
    let one = read_litematic(&litematic(vec![("a", region_with([0, 0, 0], [1, 1, 1], &palette, &[1], Vec::new(), vec![entity.clone()]))])).unwrap();
    assert_eq!(one.warnings, ["1 entity was not imported"]);
    let many = read_litematic(&litematic(vec![
        ("a", region_with([0, 0, 0], [1, 1, 1], &palette, &[1], Vec::new(), vec![entity.clone(); 2])),
        ("b", region_with([1, 0, 0], [1, 1, 1], &palette, &[1], Vec::new(), vec![entity.clone(); 10])),
    ]))
    .unwrap();
    assert_eq!(many.warnings, ["12 entities were not imported"]);
}

#[test]
fn turns_the_preview_picture_into_a_png() {
    let pixels = [0xffff0000u32, 0xff00ff00, 0xff0000ff, 0x80ffffff].map(|p| p as i32).to_vec();
    let meta = compound([("PreviewImageData", Tag::IntArray(pixels))]);
    let palette = [named("minecraft:air"), named("minecraft:stone")];
    let png = read_litematic(&litematic_with(vec![("a", region([0, 0, 0], [1, 1, 1], &palette, &[1]))], meta)).unwrap().thumbnail.unwrap();
    assert_eq!(png[..8], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    assert_eq!([u32_at(&png, 16), u32_at(&png, 20)], [2, 2]);
    // IHDR is 25 bytes after the signature; the IDAT data follows its own 8-byte chunk header.
    let idat = &png[8 + 25 + 8..8 + 25 + 8 + u32_at(&png, 8 + 25) as usize];
    assert_eq!(inflate(idat), [0, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 255, 255, 255, 255, 255, 128]);
    // Another program's PNG reader agrees.
    let mut reader = png::Decoder::new(&png[..]).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height, info.color_type, info.bit_depth), (2, 2, png::ColorType::Rgba, png::BitDepth::Eight));
    assert_eq!(pixels[..info.buffer_size()], [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128]);
}

#[test]
fn reads_a_palette_index_outside_the_palette_as_air_and_says_so() {
    let palette = [named("minecraft:air"), named("minecraft:stone"), named("minecraft:dirt")];
    let read = read_litematic(&litematic(vec![("a", region([0, 0, 0], [3, 1, 1], &palette, &[1, 3, 2]))])).unwrap();
    assert_eq!(blocks_of(&read.volume), blocks(&[("0,0,0", "minecraft:stone"), ("2,0,0", "minecraft:dirt")]));
    assert_eq!(read.warnings, ["1 block had damaged data and was left out"]);
}

#[test]
fn refuses_a_region_with_less_block_data_than_its_size_needs() {
    let palette = [named("minecraft:air"), named("minecraft:stone")];
    let short = region([0, 0, 0], [8, 8, 8], &palette, &[1, 1, 1]);
    assert_refused(read_litematic(&litematic(vec![("a", short)])), "region \"a\" has less block data than its size needs");
}

#[test]
fn refuses_sizes_that_are_too_large_before_allocating_anything() {
    let palette = [named("minecraft:air"), named("minecraft:stone")];
    assert_refused(read_litematic(&litematic(vec![("a", region([0, 0, 0], [2000, 2000, 2000], &palette, &[1]))])), "too large");
    // Two small regions very far apart make a huge box as well.
    let far = vec![("a", region([0, 0, 0], [1, 1, 1], &palette, &[1])), ("b", region([2_000_000_000, 0, 2_000_000_000], [1, 1, 1], &palette, &[1]))];
    assert_refused(read_litematic(&litematic(far)), "too large");
}

#[test]
fn refuses_nbt_without_regions() {
    assert_refused(read_litematic(&write_nbt_gzip(&compound([("Version", Tag::Int(7))]), "").unwrap()), "not a Litematica schematic");
}
