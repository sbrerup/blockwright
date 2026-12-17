use blockwright_core::formats::bits::{aligned_length, aligned_reader, bits_for, pack_aligned, pack_tight, tight_length, tight_reader};

mod common;
use common::Random;

// The same two layouts written one bit at a time, which is slow but hard to get wrong.
fn reference_tight(values: &[u32], bits: u32) -> Vec<i64> {
    let mut longs = vec![0u64; (values.len() * bits as usize).div_ceil(64)];
    for (i, &v) in values.iter().enumerate() {
        for b in 0..bits as usize {
            if (v >> b) & 1 == 1 {
                let bit = i * bits as usize + b;
                longs[bit / 64] |= 1 << (bit % 64);
            }
        }
    }
    longs.into_iter().map(|v| v as i64).collect()
}

fn reference_aligned(values: &[u32], bits: u32) -> Vec<i64> {
    let per_long = (64 / bits) as usize;
    values
        .chunks(per_long)
        .map(|chunk| {
            let mut long: u128 = 0;
            for (j, &v) in chunk.iter().enumerate() {
                long |= (v as u128) << (j * bits as usize);
            }
            long as u64 as i64
        })
        .collect()
}

fn random_values(count: usize, bits: u32, seed: u32) -> Vec<u32> {
    let mut rand = Random::new(seed);
    let limit = 2f64.powi(bits as i32);
    (0..count).map(|_| (rand.next() * limit).floor() as u32).collect()
}

// ---------------------------------------------------------------- bitsFor

#[test]
fn gives_the_bits_for_the_highest_palette_index_with_a_minimum() {
    assert_eq!(bits_for(0, 2), 2);
    assert_eq!(bits_for(1, 2), 2);
    assert_eq!(bits_for(4, 2), 2);
    assert_eq!(bits_for(5, 2), 3);
    assert_eq!(bits_for(16, 2), 4);
    assert_eq!(bits_for(17, 2), 5);
    assert_eq!(bits_for(1, 4), 4);
    assert_eq!(bits_for(16, 4), 4);
    assert_eq!(bits_for(17, 4), 5);
    assert_eq!(bits_for(256, 4), 8);
    assert_eq!(bits_for(257, 4), 9);
    assert_eq!(bits_for(65536, 4), 16);
}

// ---------------------------------------------------------------- array lengths

#[test]
fn counts_longs_for_tightly_packed_entries() {
    assert_eq!(tight_length(27, 2), 1);
    assert_eq!(tight_length(64, 2), 2);
    assert_eq!(tight_length(105, 5), 9); // 525 bits
    assert_eq!(tight_length(315, 6), 30); // 1890 bits
}

#[test]
fn counts_longs_for_aligned_entries() {
    assert_eq!(aligned_length(4096, 4), 256);
    assert_eq!(aligned_length(4096, 5), 342); // 12 entries per long
    assert_eq!(aligned_length(4096, 6), 410); // 10 entries per long
    assert_eq!(aligned_length(4096, 15), 1024);
}

// ---------------------------------------------------------------- tight packing (Litematica)

#[test]
fn tight_fills_a_long_from_its_lowest_bits() {
    assert_eq!(pack_tight(&[1u32, 2, 3], 4, None).unwrap(), [0x321]);
}

#[test]
fn tight_lets_an_entry_start_in_one_long_and_end_in_the_next() {
    // Thirteen 5-bit entries are 65 bits: the last entry has four bits in the first long and one in the second.
    let longs = pack_tight(&[31u32; 13], 5, None).unwrap();
    assert_eq!(longs, [-1, 1]);
    let at = tight_reader(&longs, 5).unwrap();
    for i in 0..13 {
        assert_eq!(at.get(i), 31);
    }
}

#[test]
fn tight_writes_a_set_top_bit_as_a_negative_long() {
    let mut values = [0u32; 16];
    values[15] = 0xf;
    assert_eq!(pack_tight(&values, 4, None).unwrap(), [-0x1000000000000000]);
}

#[test]
fn tight_matches_the_reference_for_every_width() {
    for bits in 1..=32 {
        let values = random_values(203, bits, bits);
        let longs = pack_tight(&values, bits, None).unwrap();
        assert_eq!(longs, reference_tight(&values, bits), "{bits} bits");
        assert_eq!(longs.len(), tight_length(values.len(), bits));
        let at = tight_reader(&longs, bits).unwrap();
        assert_eq!((0..values.len()).map(|i| at.get(i)).collect::<Vec<_>>(), values, "{bits} bits");
    }
}

#[test]
fn tight_reads_longs_it_did_not_write() {
    let values = random_values(100, 7, 5);
    let longs = reference_tight(&values, 7);
    let at = tight_reader(&longs, 7).unwrap();
    assert_eq!((0..values.len()).map(|i| at.get(i)).collect::<Vec<_>>(), values);
}

#[test]
fn tight_maps_values_through_a_lookup_table() {
    let lookup = [0u32, 7, 3];
    assert_eq!(pack_tight(&[1u16, 2, 0, 1], 4, Some(&lookup)).unwrap(), [0x7037]);
}

// ---------------------------------------------------------------- aligned packing (chunk sections, Axiom)

#[test]
fn aligned_keeps_every_entry_inside_one_long() {
    // Twelve 5-bit entries fill 60 bits; the thirteenth starts the next long.
    assert_eq!(pack_aligned(&[31u32; 13], 5, None).unwrap(), [0x0fffffffffffffff, 31]);
}

#[test]
fn aligned_reads_a_section_saved_by_axiom() {
    // First long of a section of pine_airy11.bp: 4 bits per entry, entry 0 is palette index 0, the rest 1.
    let longs = [1229782938247303440i64];
    let at = aligned_reader(&longs, 4).unwrap();
    assert_eq!((0..16).map(|i| at.get(i)).collect::<Vec<_>>(), [0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]);
}

#[test]
fn aligned_matches_the_reference_for_every_width() {
    for bits in 1..=32 {
        let values = random_values(203, bits, 100 + bits);
        let longs = pack_aligned(&values, bits, None).unwrap();
        assert_eq!(longs, reference_aligned(&values, bits), "{bits} bits");
        assert_eq!(longs.len(), aligned_length(values.len(), bits));
        let at = aligned_reader(&longs, bits).unwrap();
        assert_eq!((0..values.len()).map(|i| at.get(i)).collect::<Vec<_>>(), values, "{bits} bits");
    }
}

#[test]
fn aligned_packs_a_full_section() {
    let values = random_values(4096, 5, 9);
    let longs = pack_aligned(&values, 5, None).unwrap();
    assert_eq!(longs.len(), 342);
    let at = aligned_reader(&longs, 5).unwrap();
    assert_eq!((0..values.len()).map(|i| at.get(i)).collect::<Vec<_>>(), values);
}

// ---------------------------------------------------------------- edges

#[test]
fn reads_0_past_the_end_of_the_array() {
    assert_eq!(tight_reader(&[0], 4).unwrap().get(1000), 0);
    assert_eq!(aligned_reader(&[0], 4).unwrap().get(1000), 0);
}

#[test]
fn refuses_widths_it_cannot_pack() {
    assert!(pack_tight(&[1u32], 0, None).is_err());
    assert!(pack_aligned(&[1u32], 33, None).is_err());
    assert!(tight_reader(&[0], 40).is_err());
}

#[test]
fn drops_the_bits_of_a_value_that_does_not_fit() {
    assert_eq!(pack_tight(&[0x1fu32], 4, None).unwrap(), [0xf]);
}
