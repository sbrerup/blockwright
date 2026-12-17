//! Blocks the game has renamed. Files from older versions are brought up to the current names
//! when they are read, and current names are turned back when exporting for an older version.

pub struct Rename {
    pub from: &'static str,
    pub to: &'static str,
    /// First data version that uses the new name.
    pub since: i32,
}

pub const RENAMES: [Rename; 3] = [
    Rename { from: "grass_path", to: "dirt_path", since: 2694 }, // 1.17
    Rename { from: "grass", to: "short_grass", since: 3693 },    // 1.20.3
    Rename { from: "chain", to: "iron_chain", since: 4541 },     // 1.21.9
];

/// The part of a block id after "minecraft:", or `None` for a block of another namespace.
fn vanilla_path(name: &str) -> Option<&str> {
    match name.strip_prefix("minecraft:") {
        Some(path) => Some(path),
        None if name.contains(':') => None,
        None => Some(name),
    }
}

/// The current name of a block as it was called in a file of the given data version.
pub fn upgrade_block_name(name: &str, data_version: Option<i32>) -> String {
    let Some(path) = vanilla_path(name) else { return name.to_string() };
    match RENAMES.iter().find(|r| r.from == path) {
        Some(r) if data_version.is_none_or(|v| v < r.since) => format!("minecraft:{}", r.to),
        _ => name.to_string(),
    }
}

/// The name a current block had in the given data version.
pub fn downgrade_block_name(name: &str, data_version: i32) -> String {
    let Some(path) = vanilla_path(name) else { return name.to_string() };
    match RENAMES.iter().find(|r| r.to == path) {
        Some(r) if data_version < r.since => format!("minecraft:{}", r.from),
        _ => name.to_string(),
    }
}
