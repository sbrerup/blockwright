//! The two ways palette indices are packed into arrays of 64-bit longs.
//!
//! Tight (Litematica): the array is one stream of bits, lowest bit of the first long first.
//! Entry i takes bits `i * bits` to `i * bits + bits - 1`, so it may start in one long and end
//! in the next.
//!
//! Aligned (vanilla chunk sections since 1.16, Axiom blueprints): every long holds
//! `floor(64 / bits)` whole entries from its lowest bit up; the bits left over stay zero.
//!
//! An entry is at most 32 bits wide, so it touches two longs at most.

use super::common::FormatError;

/// Bits per entry for a palette of the given size: enough for its highest index, at least `minimum`.
pub fn bits_for(palette_size: usize, minimum: u32) -> u32 {
    let needed = if palette_size > 1 { 32 - ((palette_size - 1) as u32).leading_zeros() } else { 0 };
    minimum.max(needed)
}

/// Number of longs that hold `count` tightly packed entries.
pub fn tight_length(count: usize, bits: u32) -> usize {
    (count * bits as usize).div_ceil(64)
}

/// Number of longs that hold `count` aligned entries.
pub fn aligned_length(count: usize, bits: u32) -> usize {
    if bits == 0 {
        return 0;
    }
    count.div_ceil(((64 / bits) as usize).max(1))
}

fn check_bits(bits: u32) -> Result<(), FormatError> {
    if !(1..=32).contains(&bits) {
        return Err(FormatError::new(format!("Cannot pack entries of {bits} bits")));
    }
    Ok(())
}

fn mask_of(bits: u32) -> u64 {
    (1u64 << bits) - 1
}

/// Writes a value (already masked to `bits`) at a bit position counted from the start of the array.
#[inline]
fn put(longs: &mut [u64], bit: usize, bits: u32, value: u64) {
    let w = bit / 64;
    let shift = (bit % 64) as u32;
    longs[w] |= value << shift;
    if shift + bits > 64 {
        longs[w + 1] |= value >> (64 - shift);
    }
}

#[inline]
fn take(longs: &[i64], bit: usize, bits: u32, mask: u64) -> u32 {
    let w = bit / 64;
    let shift = (bit % 64) as u32;
    let Some(&low) = longs.get(w) else { return 0 };
    let mut value = (low as u64) >> shift;
    if shift + bits > 64 {
        if let Some(&high) = longs.get(w + 1) {
            value |= (high as u64) << (64 - shift);
        }
    }
    (value & mask) as u32
}

#[inline]
fn entry<T: Copy + Into<u32>>(value: T, lookup: Option<&[u32]>, mask: u64) -> u64 {
    let value: u32 = value.into();
    let value = match lookup {
        Some(lookup) => lookup.get(value as usize).copied().unwrap_or(0),
        None => value,
    };
    value as u64 & mask
}

fn signed(longs: Vec<u64>) -> Vec<i64> {
    longs.into_iter().map(|v| v as i64).collect()
}

/// Packs entries tightly. With a lookup table, entry i is `lookup[values[i]]`, which saves
/// building an array of palette indices first.
pub fn pack_tight<T: Copy + Into<u32>>(values: &[T], bits: u32, lookup: Option<&[u32]>) -> Result<Vec<i64>, FormatError> {
    check_bits(bits)?;
    let mask = mask_of(bits);
    let mut longs = vec![0u64; tight_length(values.len(), bits)];
    for (i, &v) in values.iter().enumerate() {
        let value = entry(v, lookup, mask);
        if value != 0 {
            put(&mut longs, i * bits as usize, bits, value);
        }
    }
    Ok(signed(longs))
}

/// Packs entries so that none crosses from one long into the next.
pub fn pack_aligned<T: Copy + Into<u32>>(values: &[T], bits: u32, lookup: Option<&[u32]>) -> Result<Vec<i64>, FormatError> {
    check_bits(bits)?;
    let mask = mask_of(bits);
    let per_long = (64 / bits) as usize;
    let mut longs = vec![0u64; aligned_length(values.len(), bits)];
    for (i, &v) in values.iter().enumerate() {
        let value = entry(v, lookup, mask);
        if value != 0 {
            put(&mut longs, (i / per_long) * 64 + (i % per_long) * bits as usize, bits, value);
        }
    }
    Ok(signed(longs))
}

/// Gives entry i of a tightly packed array (0 past its end).
pub struct TightReader<'a> {
    longs: &'a [i64],
    bits: u32,
    mask: u64,
}

impl TightReader<'_> {
    #[inline]
    pub fn get(&self, index: usize) -> u32 {
        take(self.longs, index * self.bits as usize, self.bits, self.mask)
    }
}

pub fn tight_reader(longs: &[i64], bits: u32) -> Result<TightReader<'_>, FormatError> {
    check_bits(bits)?;
    Ok(TightReader { longs, bits, mask: mask_of(bits) })
}

/// Gives entry i of an aligned array (0 past its end).
pub struct AlignedReader<'a> {
    longs: &'a [i64],
    bits: u32,
    mask: u64,
    per_long: usize,
}

impl AlignedReader<'_> {
    #[inline]
    pub fn get(&self, index: usize) -> u32 {
        take(self.longs, (index / self.per_long) * 64 + (index % self.per_long) * self.bits as usize, self.bits, self.mask)
    }
}

pub fn aligned_reader(longs: &[i64], bits: u32) -> Result<AlignedReader<'_>, FormatError> {
    check_bits(bits)?;
    Ok(AlignedReader { longs, bits, mask: mask_of(bits), per_long: (64 / bits) as usize })
}
