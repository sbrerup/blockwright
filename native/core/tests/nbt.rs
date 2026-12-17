use std::borrow::Cow;

use blockwright_core::nbt::{gunzip_if_needed, gzip, read_nbt, write_nbt, write_nbt_gzip, Compound, Tag};

mod common;
use common::{clist, compound, ctag};

fn sample() -> Compound {
    compound([
        ("byte", Tag::Byte(-5)),
        ("flag", Tag::byte(true)),
        ("short", Tag::Short(-12345)),
        ("int", Tag::Int(0x7fffffff)),
        ("long", Tag::Long(-9007199254740993)),
        ("float", Tag::Float(1.5)),
        ("double", Tag::Double(std::f64::consts::PI)),
        ("text", Tag::string("Blåbærgrød ☃ 🧱 \u{0} end")),
        ("bytes", Tag::ByteArray(vec![-128, 0, 127])),
        ("ints", Tag::IntArray(vec![-1, 0, 1, 0x7fffffff])),
        ("longs", Tag::LongArray(vec![-1, 0, 0x7fffffffffffffff])),
        ("list", clist(vec![compound([("x", Tag::Int(1))]), compound([("x", Tag::Int(2)), ("name", Tag::string("two"))])])),
        ("empty", Tag::List(Vec::new())),
        ("nested", ctag([("deeper", ctag([("value", Tag::string("here"))]))])),
    ])
}

#[test]
fn reads_back_exactly_what_it_wrote_plain_and_compressed() {
    for bytes in [write_nbt(&sample(), "root").unwrap(), write_nbt_gzip(&sample(), "root").unwrap()] {
        let file = read_nbt(&bytes).unwrap();
        assert_eq!(file.name, "root");
        assert_eq!(file.root, sample());
        // The entries come back in the order they were written in.
        assert_eq!(file.root.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), sample().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>());
    }
}

#[test]
fn writes_the_bytes_the_game_expects_for_a_small_file() {
    let bytes = write_nbt(&compound([("a", Tag::Byte(1)), ("s", Tag::string("é"))]), "").unwrap();
    // compound "", byte "a" = 1, string "s" = "é" (two bytes in modified UTF-8), end
    assert_eq!(bytes, [10, 0, 0, 1, 0, 1, 97, 1, 8, 0, 1, 115, 0, 2, 0xc3, 0xa9, 0]);
}

#[test]
fn gives_typed_access_with_fallbacks() {
    let root = sample();
    assert_eq!(root.number("int", 0.0), 0x7fffffff as f64);
    assert_eq!(root.number("missing", 7.0), 7.0);
    assert!(root.string("text").contains('☃'));
    assert_eq!(root.compound("nested").and_then(|n| n.compound("deeper")).map(|d| d.string("value")), Some("here"));
    assert_eq!(root.list("list").len(), 2);
    assert!(root.list("missing").is_empty());
}

#[test]
fn refuses_a_file_that_unpacks_to_more_than_the_limit_and_unpacks_one_below_it() {
    let zeros = gzip(&vec![0u8; 4_000_000]);
    assert!(zeros.len() < 10_000);
    let error = gunzip_if_needed(&zeros, 1_000_000).unwrap_err();
    assert!(error.0.contains("more data than the editor can hold"), "{error}");
    assert_eq!(gunzip_if_needed(&zeros, 4_000_000).unwrap().len(), 4_000_000);
    let plain = [10u8, 0, 0, 0];
    assert!(matches!(gunzip_if_needed(&plain, 1 << 30).unwrap(), Cow::Borrowed(bytes) if std::ptr::eq(bytes, &plain[..])));
}

#[test]
fn fails_with_an_error_on_a_file_that_is_cut_short() {
    let bytes = write_nbt(&sample(), "").unwrap();
    assert!(read_nbt(&bytes[..bytes.len() - 20]).is_err());
}
