//! Blockwright without its window: block states, the world and its undo history, the tools,
//! the block models and meshes of the 3D view, and the file formats.
//!
//! This is a port of the web client in `src/` at the top of the repository and follows it
//! module by module; `AGENTS.md` there lists the things to know (directions, state ids,
//! transactions, the formats' quirks), and they hold here too.

pub mod blocks;
pub mod catalog;
pub mod connect;
pub mod editor;
pub mod formats;
pub mod history;
pub mod materials;
pub mod nbt;
pub mod placement;
pub mod renames;
pub mod render;
pub mod shapes;
pub mod transform;
pub mod volume;
pub mod world;
