//! Named Binary Tag reading and writing (Java Edition, big-endian), with every tag type kept
//! so that data passing through the editor (block entities) is written back unchanged.

use std::fmt;
use std::io::{Read, Write};

use flate2::read::GzDecoder;
use flate2::{Compression, GzBuilder};
use indexmap::IndexMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Tag {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List(Vec<Tag>),
    Compound(Compound),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl Tag {
    /// The number the format uses for this kind of tag.
    pub fn type_id(&self) -> u8 {
        match self {
            Tag::Byte(_) => 1,
            Tag::Short(_) => 2,
            Tag::Int(_) => 3,
            Tag::Long(_) => 4,
            Tag::Float(_) => 5,
            Tag::Double(_) => 6,
            Tag::ByteArray(_) => 7,
            Tag::String(_) => 8,
            Tag::List(_) => 9,
            Tag::Compound(_) => 10,
            Tag::IntArray(_) => 11,
            Tag::LongArray(_) => 12,
        }
    }

    /// Any numeric tag as a number (longs are converted).
    pub fn as_number(&self) -> Option<f64> {
        match *self {
            Tag::Byte(v) => Some(v as f64),
            Tag::Short(v) => Some(v as f64),
            Tag::Int(v) => Some(v as f64),
            Tag::Long(v) => Some(v as f64),
            Tag::Float(v) => Some(v as f64),
            Tag::Double(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_compound(&self) -> Option<&Compound> {
        match self {
            Tag::Compound(c) => Some(c),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Tag::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Tag]> {
        match self {
            Tag::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn byte(value: bool) -> Tag {
        Tag::Byte(value as i8)
    }

    pub fn string(value: impl Into<String>) -> Tag {
        Tag::String(value.into())
    }

    /// A byte array from unsigned bytes.
    pub fn bytes(value: &[u8]) -> Tag {
        Tag::ByteArray(value.iter().map(|&b| b as i8).collect())
    }
}

impl From<Compound> for Tag {
    fn from(value: Compound) -> Tag {
        Tag::Compound(value)
    }
}

/// A compound tag. Its entries keep the order they were added in, which is the order they are written in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound(pub IndexMap<String, Tag>);

impl Compound {
    pub fn new() -> Compound {
        Compound(IndexMap::new())
    }

    /// A compound from a list of entries.
    pub fn of<K: Into<String>>(entries: impl IntoIterator<Item = (K, Tag)>) -> Compound {
        let mut c = Compound::new();
        for (k, v) in entries {
            c.0.insert(k.into(), v);
        }
        c
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn get(&self, key: &str) -> Option<&Tag> {
        self.0.get(key)
    }

    pub fn set(&mut self, key: impl Into<String>, value: Tag) {
        self.0.insert(key.into(), value);
    }

    /// Sets the entry when there is a value; nothing otherwise.
    pub fn set_some(&mut self, key: impl Into<String>, value: Option<Tag>) {
        if let Some(value) = value {
            self.0.insert(key.into(), value);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Tag)> {
        self.0.iter()
    }

    /// Any numeric tag as a number, or the fallback.
    pub fn number(&self, key: &str, fallback: f64) -> f64 {
        self.get(key).and_then(Tag::as_number).unwrap_or(fallback)
    }

    /// A string tag's text, or "".
    pub fn string(&self, key: &str) -> &str {
        self.get(key).and_then(Tag::as_str).unwrap_or("")
    }

    pub fn compound(&self, key: &str) -> Option<&Compound> {
        self.get(key).and_then(Tag::as_compound)
    }

    /// The entries of a list tag, or nothing.
    pub fn list(&self, key: &str) -> &[Tag] {
        self.get(key).and_then(Tag::as_list).unwrap_or(&[])
    }

    /// The compounds of a list tag.
    pub fn compounds(&self, key: &str) -> impl Iterator<Item = &Compound> {
        self.list(key).iter().filter_map(Tag::as_compound)
    }

    /// Three numbers from a list tag, an int array, or a compound with x/y/z.
    pub fn vec3(&self, key: &str) -> Option<[f64; 3]> {
        match self.get(key)? {
            Tag::IntArray(v) if v.len() >= 3 => Some([v[0] as f64, v[1] as f64, v[2] as f64]),
            Tag::List(l) if l.len() >= 3 => {
                let n = |i: usize| l[i].as_number().unwrap_or(0.0);
                Some([n(0), n(1), n(2)])
            }
            Tag::Compound(c) => Some([c.number("x", 0.0), c.number("y", 0.0), c.number("z", 0.0)]),
            _ => None,
        }
    }
}

/// What can go wrong when reading or writing NBT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NbtError(pub String);

impl fmt::Display for NbtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NbtError {}

fn err<T>(message: &str) -> Result<T, NbtError> {
    Err(NbtError(message.to_string()))
}

// ---------------------------------------------------------------- modified UTF-8

fn decode_mutf8(bytes: &[u8]) -> String {
    if bytes.iter().all(|&b| b != 0 && b < 0x80) {
        // Plain ASCII, which is what nearly every name and id is.
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let at = |i: usize| bytes.get(i).copied().unwrap_or(0) as u32;
    let mut i = 0;
    while i < bytes.len() {
        let a = bytes[i] as u32;
        i += 1;
        if a < 0x80 {
            units.push(a as u16);
        } else if a & 0xe0 == 0xc0 {
            units.push((((a & 0x1f) << 6) | (at(i) & 0x3f)) as u16);
            i += 1;
        } else if a & 0xf0 == 0xe0 {
            units.push((((a & 0x0f) << 12) | ((at(i) & 0x3f) << 6) | (at(i + 1) & 0x3f)) as u16);
            i += 2;
        } else {
            // Not valid modified UTF-8 (a four-byte sequence): decode it as standard UTF-8.
            let cp = ((((a & 0x07) << 18) | ((at(i) & 0x3f) << 12) | ((at(i + 1) & 0x3f) << 6) | (at(i + 2) & 0x3f)).wrapping_sub(0x10000)) & 0xfffff;
            i += 3;
            units.push((0xd800 + (cp >> 10)) as u16);
            units.push((0xdc00 + (cp & 0x3ff)) as u16);
        }
    }
    String::from_utf16_lossy(&units)
}

fn encode_mutf8(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for c in s.encode_utf16() {
        let c = c as u32;
        if (1..=0x7f).contains(&c) {
            out.push(c as u8);
        } else if c <= 0x7ff {
            out.push((0xc0 | (c >> 6)) as u8);
            out.push((0x80 | (c & 0x3f)) as u8);
        } else {
            out.push((0xe0 | (c >> 12)) as u8);
            out.push((0x80 | ((c >> 6) & 0x3f)) as u8);
            out.push((0x80 | (c & 0x3f)) as u8);
        }
    }
    out
}

// ---------------------------------------------------------------- reading

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], NbtError> {
        if n > self.bytes.len() - self.pos {
            return err("NBT data ends unexpectedly");
        }
        let slice = &self.bytes[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NbtError> {
        Ok(self.take(N)?.try_into().expect("the slice has the length asked for"))
    }

    fn i8(&mut self) -> Result<i8, NbtError> {
        Ok(self.take(1)?[0] as i8)
    }

    fn u16(&mut self) -> Result<u16, NbtError> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32, NbtError> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn length(&mut self) -> Result<usize, NbtError> {
        let n = self.i32()?;
        if n < 0 {
            return err("NBT array has a negative length");
        }
        Ok(n as usize)
    }

    fn string(&mut self) -> Result<String, NbtError> {
        let n = self.u16()? as usize;
        Ok(decode_mutf8(self.take(n)?))
    }

    fn payload(&mut self, type_id: u8, depth: usize) -> Result<Tag, NbtError> {
        if depth > 512 {
            return err("NBT data is nested too deeply");
        }
        Ok(match type_id {
            1 => Tag::Byte(self.i8()?),
            2 => Tag::Short(i16::from_be_bytes(self.array()?)),
            3 => Tag::Int(self.i32()?),
            4 => Tag::Long(i64::from_be_bytes(self.array()?)),
            5 => Tag::Float(f32::from_be_bytes(self.array()?)),
            6 => Tag::Double(f64::from_be_bytes(self.array()?)),
            7 => {
                let n = self.length()?;
                Tag::ByteArray(self.take(n)?.iter().map(|&b| b as i8).collect())
            }
            8 => Tag::String(self.string()?),
            9 => {
                let element = self.i8()? as u8;
                check_type(element)?;
                let n = self.length()?;
                if element == 0 && n > 0 {
                    return err("NBT list of end tags is not empty");
                }
                // Every element takes at least a byte, so a length past the end of the data is a lie.
                if n > self.bytes.len() - self.pos {
                    return err("NBT data ends unexpectedly");
                }
                let mut list = Vec::with_capacity(n);
                for _ in 0..n {
                    list.push(self.payload(element, depth + 1)?);
                }
                Tag::List(list)
            }
            10 => {
                let mut compound = Compound::new();
                loop {
                    let t = self.i8()? as u8;
                    check_type(t)?;
                    if t == 0 {
                        break;
                    }
                    let key = self.string()?;
                    let value = self.payload(t, depth + 1)?;
                    compound.0.insert(key, value);
                }
                Tag::Compound(compound)
            }
            11 => {
                let n = self.length()?;
                let raw = self.take(n.checked_mul(4).ok_or_else(|| NbtError("NBT data ends unexpectedly".into()))?)?;
                Tag::IntArray(raw.as_chunks().0.iter().map(|&c| i32::from_be_bytes(c)).collect())
            }
            12 => {
                let n = self.length()?;
                let raw = self.take(n.checked_mul(8).ok_or_else(|| NbtError("NBT data ends unexpectedly".into()))?)?;
                Tag::LongArray(raw.as_chunks().0.iter().map(|&c| i64::from_be_bytes(c)).collect())
            }
            other => return Err(NbtError(format!("Unexpected NBT tag type {other}"))),
        })
    }
}

fn check_type(id: u8) -> Result<(), NbtError> {
    if id > 12 {
        return Err(NbtError(format!("Unknown NBT tag type {id}")));
    }
    Ok(())
}

pub fn is_gzip(bytes: &[u8]) -> bool {
    bytes.len() > 2 && bytes[0] == 0x1f && bytes[1] == 0x8b
}

/// The most a compressed file may unpack to (1 GiB). A file past this is not a build but a way to run out of memory.
pub const MAX_UNPACKED_BYTES: usize = 1 << 30;

/// Unpacks gzip data, and returns other data as it is. Unpacking stops with an error as soon as
/// more than `limit` bytes have come out, so that a tiny file cannot fill the memory.
pub fn gunzip_if_needed(bytes: &[u8], limit: usize) -> Result<std::borrow::Cow<'_, [u8]>, NbtError> {
    if !is_gzip(bytes) {
        return Ok(std::borrow::Cow::Borrowed(bytes));
    }
    let mut out = Vec::new();
    let mut decoder = GzDecoder::new(bytes).take(limit as u64 + 1);
    decoder.read_to_end(&mut out).map_err(|e| NbtError(format!("The compressed data is damaged ({e})")))?;
    if out.len() > limit {
        return err("The file unpacks to more data than the editor can hold");
    }
    Ok(std::borrow::Cow::Owned(out))
}

pub struct NbtFile {
    pub name: String,
    pub root: Compound,
    /// Bytes consumed from the (decompressed) input.
    pub length: usize,
}

/// Reads one named root compound. Gzip-compressed input is decompressed first.
pub fn read_nbt(input: &[u8]) -> Result<NbtFile, NbtError> {
    let bytes = gunzip_if_needed(input, MAX_UNPACKED_BYTES)?;
    let mut r = Reader { bytes: &bytes, pos: 0 };
    let type_id = r.i8()? as u8;
    check_type(type_id)?;
    if type_id != 10 {
        return err("NBT data does not start with a compound tag");
    }
    let name = r.string()?;
    let Tag::Compound(root) = r.payload(10, 0)? else { unreachable!("a compound payload is a compound") };
    Ok(NbtFile { name, root, length: r.pos })
}

// ---------------------------------------------------------------- writing

fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), NbtError> {
    let bytes = encode_mutf8(s);
    if bytes.len() > 65535 {
        return err("NBT string is longer than 65535 bytes");
    }
    out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    out.extend_from_slice(&bytes);
    Ok(())
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag) -> Result<(), NbtError> {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::String(v) => write_string(out, v)?,
        Tag::ByteArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.extend(v.iter().map(|&b| b as u8));
        }
        Tag::IntArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.reserve(v.len() * 4);
            for n in v {
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        Tag::LongArray(v) => {
            out.extend_from_slice(&(v.len() as i32).to_be_bytes());
            out.reserve(v.len() * 8);
            for n in v {
                out.extend_from_slice(&n.to_be_bytes());
            }
        }
        Tag::List(list) => {
            let element = list.first().map_or(0, Tag::type_id);
            out.push(element);
            out.extend_from_slice(&(list.len() as i32).to_be_bytes());
            for el in list {
                if el.type_id() != element {
                    return err("NBT list holds tags of different types");
                }
                write_payload(out, el)?;
            }
        }
        Tag::Compound(compound) => {
            for (key, value) in compound.iter() {
                out.push(value.type_id());
                write_string(out, key)?;
                write_payload(out, value)?;
            }
            out.push(0);
        }
    }
    Ok(())
}

/// Appends one entry of a compound (the type of its value, its name and the value) to NBT
/// that a writer puts together piece by piece.
pub fn write_entry(out: &mut Vec<u8>, key: &str, tag: &Tag) -> Result<(), NbtError> {
    out.push(tag.type_id());
    write_string(out, key)?;
    write_payload(out, tag)
}

/// Writes a named root compound, uncompressed.
pub fn write_nbt(root: &Compound, name: &str) -> Result<Vec<u8>, NbtError> {
    let mut out = Vec::with_capacity(1 << 16);
    out.push(10);
    write_string(&mut out, name)?;
    for (key, value) in root.iter() {
        out.push(value.type_id());
        write_string(&mut out, key)?;
        write_payload(&mut out, value)?;
    }
    out.push(0);
    Ok(out)
}

/// Gzip at the usual level, with no time stamp so that the same data gives the same file.
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzBuilder::new().mtime(0).write(Vec::new(), Compression::new(6));
    encoder.write_all(bytes).expect("writing to memory cannot fail");
    encoder.finish().expect("writing to memory cannot fail")
}

pub fn write_nbt_gzip(root: &Compound, name: &str) -> Result<Vec<u8>, NbtError> {
    Ok(gzip(&write_nbt(root, name)?))
}
