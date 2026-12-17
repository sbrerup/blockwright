use std::sync::Arc;

use blockwright_core::blocks::block_id;
use blockwright_core::formats::png::placeholder_png;
use blockwright_core::formats::{detect_format, export_schematic, import_schematic, import_with_format, ExportOptions, Format, SpongeVersion, FORMATS};
use blockwright_core::nbt::{write_nbt, write_nbt_gzip, Compound, Tag};
use blockwright_core::volume::Volume;

mod common;
use common::*;

fn options() -> ExportOptions {
    options_for(&new_keys())
}

const ALL: [Format; 4] = [Format::Litematic, Format::Axiom, Format::Sponge, Format::Structure];
const UNKNOWN: &str = "This file is not a schematic the editor can read (.litematic, .bp, .schem, .nbt)";

fn ints(values: &[i32]) -> Tag {
    Tag::List(values.iter().map(|&v| Tag::Int(v)).collect())
}

// ---------------------------------------------------------------- FORMATS

#[test]
fn lists_the_four_formats_with_their_extensions() {
    assert_eq!(
        FORMATS.iter().map(|f| (f.id, f.extension)).collect::<Vec<_>>(),
        [("litematic", ".litematic"), ("axiom", ".bp"), ("sponge", ".schem"), ("structure", ".nbt")]
    );
    for format in &FORMATS {
        assert_ne!(format.label, "");
        assert_ne!(format.description, "");
    }
    // The enum and the list are the same thing seen from two sides.
    assert_eq!(Format::ALL, ALL);
    for format in ALL {
        assert_eq!(format.info().format, format);
        assert_eq!(Format::from_id(format.id()), Some(format));
        assert_eq!(format.extension(), format.info().extension);
        assert_eq!(format.label(), format.info().label);
        assert_eq!(format.description(), format.info().description);
    }
    assert_eq!(Format::from_id("schematic"), None);
}

#[test]
fn names_a_file_after_the_build_without_what_a_file_system_may_refuse() {
    assert_eq!(Format::Litematic.file_name("My house"), "My_house.litematic");
    assert_eq!(Format::Axiom.file_name("  Tower: north/south  (v2.1) "), "Tower_northsouth_v2.1.bp");
    assert_eq!(Format::Sponge.file_name("søjle"), "sjle.schem");
    assert_eq!(Format::Structure.file_name("???"), "build.nbt");
    assert_eq!(Format::Structure.file_name(""), "build.nbt");
}

// ---------------------------------------------------------------- detectFormat

fn written(format: Format) -> Vec<u8> {
    export_schematic(format, &schematic_of(volume_of(4, 3, 5, &states(8, 1))), &options()).unwrap()
}

#[test]
fn recognises_every_format_by_its_content_whatever_the_file_is_called() {
    for format in ALL {
        let bytes = written(format);
        assert_eq!(detect_format("build.dat", &bytes), Some(format));
        assert_eq!(detect_format("build", &bytes), Some(format));
        assert_eq!(detect_format("build.litematic", &bytes), Some(format));
        assert_eq!(detect_format("build.nbt", &bytes), Some(format));
    }
}

#[test]
fn recognises_both_versions_of_sponge_schematics() {
    let schematic = schematic_of(volume_of(4, 3, 5, &states(8, 1)));
    for sponge_version in [SpongeVersion::V2, SpongeVersion::V3] {
        let bytes = export_schematic(Format::Sponge, &schematic, &ExportOptions { sponge_version, ..options() }).unwrap();
        assert_eq!(detect_format("a.schem", &bytes), Some(Format::Sponge));
    }
}

#[test]
fn recognises_files_that_other_programs_wrote() {
    assert_eq!(detect_format("x", &fixture("litemapy-two-regions.litematic")), Some(Format::Litematic));
    assert_eq!(detect_format("x", &fixture("mcschematic-5x4x3.schem")), Some(Format::Sponge));
}

#[test]
fn lets_the_file_name_decide_only_between_formats_the_content_allows() {
    // Keys of a Litematica file and of a structure file in one compound.
    let both = write_nbt_gzip(
        &compound([
            ("Regions", Tag::Compound(Compound::new())),
            ("size", ints(&[1, 1, 1])),
            ("palette", Tag::List(Vec::new())),
            ("blocks", Tag::List(Vec::new())),
        ]),
        "",
    )
    .unwrap();
    assert_eq!(detect_format("a.litematic", &both), Some(Format::Litematic));
    assert_eq!(detect_format("a.nbt", &both), Some(Format::Structure));
    assert_eq!(detect_format("a.NBT", &both), Some(Format::Structure));
    assert_eq!(detect_format("a.schem", &both), Some(Format::Litematic));
    assert_eq!(detect_format("a", &both), Some(Format::Litematic));
}

#[test]
fn gives_nothing_for_anything_else() {
    assert_eq!(detect_format("a.litematic", &[]), None);
    assert_eq!(detect_format("a.schem", &[1, 2, 3, 4, 5, 6, 7, 8]), None);
    assert_eq!(detect_format("a.nbt", &write_nbt_gzip(&compound([("Data", Tag::Compound(Compound::new()))]), "").unwrap()), None); // a level.dat
    assert_eq!(detect_format("a.bp", "not a blueprint".as_bytes()), None);
    assert_eq!(detect_format("a.bp", &written(Format::Litematic)[..40]), None);
}

// ---------------------------------------------------------------- importSchematic

fn build() -> Volume {
    let mut volume = volume_of(6, 4, 5, &states(20, 1));
    volume.set(2, 1, 3, block_id("chest"));
    volume.block_entities.insert(volume.index(2, 1, 3), Arc::new(chest_data()));
    volume
}

#[test]
fn reads_back_what_export_schematic_wrote() {
    for format in ALL {
        let volume = build();
        let bytes = export_schematic(format, &schematic_of(volume.clone()), &options()).unwrap();
        let (read, detected) = import_with_format(&format!("build{}", format.extension()), &bytes).unwrap();
        assert_eq!(detected, format);
        assert_eq!(read.volume.size(), [6, 4, 5], "{format:?}");
        assert_eq!(read.volume.data, volume.data, "{format:?}");
        assert_eq!(*read.volume.block_entities[&volume.index(2, 1, 3)], chest_data(), "{format:?}");
        assert_eq!(read.data_version, Some(5136), "{format:?}");
        assert!(read.warnings.is_empty(), "{format:?}");
    }
}

#[test]
fn names_a_build_after_its_file_when_the_file_has_no_name_inside() {
    let bytes = export_schematic(Format::Structure, &schematic_of(build()), &options()).unwrap();
    assert_eq!(import_schematic("My house.nbt", &bytes).unwrap().name, "My house");
    assert_eq!(import_schematic("C:\\builds\\tower.v2.nbt", &bytes).unwrap().name, "tower.v2");
    assert_eq!(import_schematic("folder/keep", &bytes).unwrap().name, "keep");
    let named = export_schematic(Format::Litematic, &schematic_of(build()), &options()).unwrap();
    assert_eq!(import_schematic("other.litematic", &named).unwrap().name, "Test build");
}

#[test]
fn reads_the_fixtures_written_by_other_programs() {
    assert_eq!(import_schematic("a.litematic", &fixture("litemapy-two-regions.litematic")).unwrap().volume.count(), 28);
    assert_eq!(import_schematic("a.schem", &fixture("mcschematic-5x4x3.schem")).unwrap().volume.count(), 48);
}

#[test]
fn says_so_when_the_file_is_not_a_schematic() {
    assert_eq!(error_of(import_schematic("notes.txt", "hello".as_bytes())), UNKNOWN);
    assert_eq!(error_of(import_schematic("level.dat", &write_nbt_gzip(&compound([("Data", Tag::Compound(Compound::new()))]), "").unwrap())), UNKNOWN);
    assert_eq!(error_of(import_schematic("empty", &[])), UNKNOWN);
}

#[test]
fn says_so_when_a_file_with_a_known_extension_is_damaged() {
    let bytes = export_schematic(Format::Litematic, &schematic_of(build()), &options()).unwrap();
    assert_eq!(error_of(import_schematic("build.litematic", &bytes[..bytes.len() - 20])), "This .litematic file is damaged and cannot be read");
    assert_eq!(error_of(import_schematic("build.schem", &[0x1f, 0x8b, 1, 2, 3])), "This .schem file is damaged and cannot be read");
}

#[test]
fn names_the_old_mcedit_format_which_it_cannot_read() {
    let legacy = write_nbt_gzip(
        &compound([
            ("Width", Tag::Short(1)),
            ("Height", Tag::Short(1)),
            ("Length", Tag::Short(1)),
            ("Materials", Tag::string("Alpha")),
            ("Blocks", Tag::bytes(&[1])),
            ("Data", Tag::bytes(&[0])),
        ]),
        "Schematic",
    )
    .unwrap();
    assert_eq!(detect_format("old.schematic", &legacy), None);
    assert_refused(import_schematic("old.schematic", &legacy), "old MCEdit format");
}

#[test]
fn says_so_when_a_file_has_no_blocks() {
    let air = write_nbt_gzip(
        &compound([
            ("DataVersion", Tag::Int(4189)),
            ("size", ints(&[2, 2, 2])),
            ("palette", clist(vec![compound([("Name", Tag::string("minecraft:air"))])])),
            ("blocks", clist(vec![compound([("pos", ints(&[0, 0, 0])), ("state", Tag::Int(0))])])),
            ("entities", Tag::List(Vec::new())),
        ]),
        "",
    )
    .unwrap();
    assert_eq!(error_of(import_schematic("air.nbt", &air)), "There are no blocks in this file");
}

#[test]
fn passes_on_a_readers_own_message() {
    let huge =
        write_nbt_gzip(&compound([("size", ints(&[800, 800, 801])), ("palette", Tag::List(Vec::new())), ("blocks", Tag::List(Vec::new()))]), "").unwrap();
    assert_eq!(error_of(import_schematic("huge.nbt", &huge)), "The build is too large to open: 800 × 800 × 801 blocks is more than 512 million cells");
}

#[test]
fn always_gives_an_error_with_a_message_also_for_input_that_breaks_a_reader() {
    // A blueprint whose three parts are there but hold nonsense.
    let header = write_nbt(&Compound::new(), "").unwrap();
    let mut bytes = vec![0x0a, 0xe5, 0xbb, 0x36];
    bytes.extend_from_slice(&(header.len() as i32).to_be_bytes());
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&0i32.to_be_bytes());
    bytes.extend_from_slice(&3i32.to_be_bytes());
    bytes.extend_from_slice(&[9, 9, 9]);
    assert_eq!(error_of(import_schematic("broken.bp", &bytes)), "This blueprint is damaged: its block data cannot be read");
}

// ---------------------------------------------------------------- exportSchematic

#[test]
fn refuses_to_write_any_format_without_blocks() {
    for format in ALL {
        for volume in [Volume::new(0, 0, 0), Volume::new(0, 5, 5), Volume::new(3, 3, 3)] {
            assert_eq!(error_of(export_schematic(format, &schematic_of(volume), &options())), "There are no blocks to export", "{format:?}");
        }
    }
}

#[test]
fn writes_the_same_bytes_for_the_same_build_and_time() {
    for format in ALL {
        // Block entities too: the volume keeps them in no order, the file does.
        let build = || {
            let mut volume = volume_of(5, 5, 5, &states(12, 1));
            for cell in [100, 3, 57, 20, 124, 0, 77] {
                volume.block_entities.insert(cell, Arc::new(compound([("id", Tag::string("minecraft:chest")), ("cell", Tag::Int(cell as i32))])));
            }
            schematic_of(volume)
        };
        assert_eq!(export_schematic(format, &build(), &options()).unwrap(), export_schematic(format, &build(), &options()).unwrap(), "{format:?}");
    }
}

#[test]
fn writes_every_block_state_the_build_has_old_key_style_included() {
    for format in ALL {
        let volume = volume_with(10, 10, 10, &states(600, 4), 2, 0.1);
        let read = import_schematic("x", &export_schematic(format, &schematic_of(volume.clone()), &options_for(&old_keys())).unwrap()).unwrap();
        assert_eq!(blocks_of(&read.volume), blocks_of(&volume), "{format:?}");
    }
}

#[test]
fn does_not_change_the_build_it_writes() {
    let mut volume = volume_of(4, 4, 4, &states(6, 1));
    volume.block_entities.insert(0, Arc::new(chest_data()));
    let schematic = schematic_of(volume.clone());
    for format in ALL {
        export_schematic(format, &schematic, &options()).unwrap();
    }
    assert_eq!(schematic.volume.data, volume.data);
    assert_eq!(*schematic.volume.block_entities[&0], chest_data());
}

// ---------------------------------------------------------------- the placeholder picture

/// The checksum of a PNG chunk, worked out one bit at a time.
fn crc32(bytes: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &byte in bytes {
        c ^= byte as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

#[test]
fn the_placeholder_is_a_png_whose_chunks_have_the_right_checksums() {
    let png = placeholder_png();
    assert_eq!(png[..8], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut types: Vec<String> = Vec::new();
    let mut pos = 8;
    while pos < png.len() {
        let length = u32_at(&png, pos) as usize;
        types.push(String::from_utf8_lossy(&png[pos + 4..pos + 8]).into_owned());
        assert_eq!(u32_at(&png, pos + 8 + length), crc32(&png[pos + 4..pos + 8 + length]));
        pos += 12 + length;
    }
    assert_eq!(types, ["IHDR", "IDAT", "IEND"]);
    assert_eq!(pos, png.len());
}

#[test]
fn the_placeholder_holds_96_rows_of_96_opaque_pixels() {
    let png = placeholder_png();
    assert_eq!([u32_at(&png, 16), u32_at(&png, 20), png[24] as u32, png[25] as u32], [96, 96, 8, 6]);
    let pixels = inflate(&png[8 + 25 + 8..8 + 25 + 8 + u32_at(&png, 8 + 25) as usize]);
    assert_eq!(pixels.len(), 96 * (1 + 96 * 4));
    assert_eq!(pixels[0], 0); // the first row's filter type
    assert_eq!(pixels[4], 255); // the first pixel's alpha
                                // Another program's PNG reader sees the same grey tile.
    let mut reader = png::Decoder::new(&png[..]).read_info().unwrap();
    let mut decoded = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut decoded).unwrap();
    assert_eq!((info.width, info.height), (96, 96));
    assert!(decoded[..info.buffer_size()].chunks(4).all(|pixel| pixel == [0x8a, 0x93, 0x9e, 0xff]));
}
