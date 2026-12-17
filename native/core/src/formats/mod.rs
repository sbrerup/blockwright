//! Reading and writing builds as files: which format a file is, and one way in and out for all of them.

pub mod axiom;
pub mod bits;
pub mod common;
pub mod litematic;
pub mod png;
pub mod sponge;
pub mod structure;

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::nbt::{read_nbt, Compound, Tag};
use crate::volume::Schematic;

pub use axiom::{read_axiom, write_axiom};
pub use common::{ExportOptions, FormatError, SpongeVersion};
pub use litematic::{read_litematic, write_litematic};
pub use sponge::{read_sponge, write_sponge};
pub use structure::{read_structure, write_structure};

use axiom::is_blueprint;
use common::has_blocks;
use litematic::litematic_from_nbt;
use sponge::sponge_from_nbt;
use structure::structure_from_nbt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Litematic,
    Axiom,
    Sponge,
    Structure,
}

pub struct FormatInfo {
    pub format: Format,
    /// The name the settings and the tests know the format by, such as "litematic".
    pub id: &'static str,
    pub label: &'static str,
    /// With the dot, such as ".litematic".
    pub extension: &'static str,
    pub description: &'static str,
}

pub const FORMATS: [FormatInfo; 4] = [
    FormatInfo { format: Format::Litematic, id: "litematic", label: "Litematica", extension: ".litematic", description: "Schematic for the Litematica mod" },
    FormatInfo { format: Format::Axiom, id: "axiom", label: "Axiom blueprint", extension: ".bp", description: "Blueprint for the Axiom mod" },
    FormatInfo {
        format: Format::Sponge,
        id: "sponge",
        label: "Sponge schematic",
        extension: ".schem",
        description: "Schematic for WorldEdit and FastAsyncWorldEdit",
    },
    FormatInfo {
        format: Format::Structure,
        id: "structure",
        label: "Vanilla structure",
        extension: ".nbt",
        description: "Structure for the game itself: structure blocks and the /place command",
    },
];

impl Format {
    pub const ALL: [Format; 4] = [Format::Litematic, Format::Axiom, Format::Sponge, Format::Structure];

    pub fn info(self) -> &'static FormatInfo {
        &FORMATS[self as usize]
    }

    pub fn id(self) -> &'static str {
        self.info().id
    }

    pub fn from_id(id: &str) -> Option<Format> {
        FORMATS.iter().find(|f| f.id == id).map(|f| f.format)
    }

    pub fn label(self) -> &'static str {
        self.info().label
    }

    /// With the dot, such as ".litematic".
    pub fn extension(self) -> &'static str {
        self.info().extension
    }

    pub fn description(self) -> &'static str {
        self.info().description
    }

    /// What a file of the format is called in a sentence.
    fn file_noun(self) -> &'static str {
        match self {
            Format::Litematic => "Litematica schematic",
            Format::Axiom => "Axiom blueprint",
            Format::Sponge => "Sponge schematic",
            Format::Structure => "structure file",
        }
    }

    /// The name to save a build under: its own name without anything a file system may refuse,
    /// with the format's extension.
    pub fn file_name(self, build_name: &str) -> String {
        let kept: String = build_name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' ')).collect();
        let safe = kept.split(' ').filter(|word| !word.is_empty()).collect::<Vec<_>>().join("_");
        format!("{}{}", if safe.is_empty() { "build" } else { &safe }, self.extension())
    }
}

fn unknown_file() -> String {
    let extensions: Vec<&str> = FORMATS.iter().map(|f| f.extension).collect();
    format!("This file is not a schematic the editor can read ({})", extensions.join(", "))
}

fn extension_of(file_name: &str) -> String {
    file_name.rfind('.').map_or(String::new(), |dot| file_name[dot..].to_lowercase())
}

fn base_name(file_name: &str) -> &str {
    let name = file_name.rfind(['/', '\\']).map_or(file_name, |slash| &file_name[slash + 1..]);
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

/// The format a file name's extension stands for (".schematic" is a common name for Sponge files too).
fn format_of_extension(file_name: &str) -> Option<Format> {
    let extension = extension_of(file_name);
    FORMATS.iter().find(|f| f.extension == extension || (f.format == Format::Sponge && extension == ".schematic")).map(|f| f.format)
}

/// Every format whose root keys the NBT has, most telling first.
fn formats_of_root(root: &Compound) -> Vec<Format> {
    let mut formats = Vec::new();
    if root.compound("Regions").is_some() {
        formats.push(Format::Litematic);
    }
    if root.compound("Schematic").is_some() || root.compound("Blocks").is_some() || (root.compound("Palette").is_some() && root.has("BlockData")) {
        formats.push(Format::Sponge);
    }
    if (root.has("palette") || root.has("palettes")) && matches!(root.get("blocks"), Some(Tag::List(_))) && root.has("size") {
        formats.push(Format::Structure);
    }
    formats
}

#[derive(Default)]
struct Sniffed {
    format: Option<Format>,
    /// The parsed file, when it is NBT, so that reading it does not parse it a second time.
    root: Option<Compound>,
    /// Why there is no format, when more can be said than "unknown".
    problem: Option<String>,
}

fn sniff(file_name: &str, bytes: &[u8]) -> Sniffed {
    if is_blueprint(bytes) {
        return Sniffed { format: Some(Format::Axiom), ..Sniffed::default() };
    }
    let by_name = format_of_extension(file_name);
    let Ok(file) = read_nbt(bytes) else {
        return Sniffed { problem: by_name.map(|f| format!("This {} file is damaged and cannot be read", f.extension())), ..Sniffed::default() };
    };
    let root = file.root;
    let formats = formats_of_root(&root);
    if formats.is_empty() {
        // The MCEdit format of Minecraft 1.12 and older: numeric block ids in a `Blocks` byte array.
        let legacy = matches!(root.get("Blocks"), Some(Tag::ByteArray(_))) && root.has("Data");
        return Sniffed {
            problem: legacy.then(|| "This is a schematic in the old MCEdit format (Minecraft 1.12 and older), which the editor cannot read".to_string()),
            ..Sniffed::default()
        };
    }
    // The content decides; the file name only chooses between formats the content allows.
    let format = by_name.filter(|f| formats.contains(f)).unwrap_or(formats[0]);
    Sniffed { format: Some(format), root: Some(root), problem: None }
}

/// The format of a file, judged by its content first and its name second. `None` when it is none of ours.
pub fn detect_format(file_name: &str, bytes: &[u8]) -> Option<Format> {
    sniff(file_name, bytes).format
}

/// Reads a file in any supported format. The error's message can be shown to the user.
pub fn import_schematic(file_name: &str, bytes: &[u8]) -> Result<Schematic, FormatError> {
    import_with_format(file_name, bytes).map(|(schematic, _)| schematic)
}

/// Reads a file in any supported format, and says which one it was.
pub fn import_with_format(file_name: &str, bytes: &[u8]) -> Result<(Schematic, Format), FormatError> {
    let Sniffed { format, root, problem } = sniff(file_name, bytes);
    let Some(format) = format else { return Err(FormatError(problem.unwrap_or_else(unknown_file))) };
    // A reader that trips over a file it did not expect must not take the program down with it.
    let read = catch_unwind(AssertUnwindSafe(|| match (format, &root) {
        (Format::Axiom, _) => read_axiom(bytes),
        (Format::Litematic, Some(root)) => litematic_from_nbt(root),
        (Format::Sponge, Some(root)) => sponge_from_nbt(root),
        (Format::Structure, Some(root)) => structure_from_nbt(root),
        (_, None) => Err(FormatError(unknown_file())),
    }));
    let mut schematic = match read {
        Ok(result) => result?,
        Err(panic) => {
            let detail = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied()).unwrap_or("");
            let detail = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
            return Err(FormatError(format!("This {} is damaged and cannot be read{detail}", format.file_noun())));
        }
    };
    if !has_blocks(&schematic.volume) {
        return Err(FormatError::new("There are no blocks in this file"));
    }
    if schematic.name.is_empty() {
        schematic.name = base_name(file_name).to_string();
    }
    Ok((schematic, format))
}

/// Writes a build in the given format. An error when there is nothing to write.
pub fn export_schematic(format: Format, schematic: &Schematic, options: &ExportOptions) -> Result<Vec<u8>, FormatError> {
    match format {
        Format::Litematic => write_litematic(schematic, options),
        Format::Axiom => write_axiom(schematic, options),
        Format::Sponge => write_sponge(schematic, options),
        Format::Structure => write_structure(schematic, options),
    }
}
