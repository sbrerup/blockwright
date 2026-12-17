//! What the 3D view needs that is not tied to a graphics card: the game's block models turned
//! into quads, meshes of chunks and volumes, picking, the camera, and a software rasteriser for
//! the small pictures.

pub mod assets;
pub mod camera;
pub mod mesher;
pub mod models;
pub mod raster;
pub mod raycast;
