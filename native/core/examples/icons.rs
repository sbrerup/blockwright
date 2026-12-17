//! Draws the palette's block pictures into one sheet, for looking at what the model code makes
//! of the game's assets.
//!
//!     cargo run -p blockwright-core --example icons -- <assets folder> <out.png> [columns] [first] [count]
//!
//! The assets folder holds the four files `blockwright_core::render::assets::asset_files` names;
//! with a folder that does not exist the plain coloured stand-ins are drawn.

use std::path::Path;

use blockwright_core::catalog::{icon_state, palette};
use blockwright_core::render::assets::Assets;
use blockwright_core::render::mesher::Mesher;
use blockwright_core::render::models::Bakery;
use blockwright_core::render::raster::{encode_png, render_icon};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = args.get(1).map(String::as_str).unwrap_or("");
    let out = args.get(2).map(String::as_str).unwrap_or("icons.png");
    let columns: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(40);
    let first: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let count: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
    let assets = match Assets::load_dir(Path::new(dir), blockwright_core::blocks::data_version_id()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("no assets ({e}); drawing plain colours");
            Assets::fallback()
        }
    };
    let mut bakery = Bakery::new(assets);
    let mut mesher = Mesher::new();
    const CELL: usize = 64;
    let blocks: Vec<_> = palette().iter().skip(first).take(count).collect();
    let rows = blocks.len().div_ceil(columns).max(1);
    let (w, h) = (columns * CELL, rows * CELL);
    // A dark background, as in the editor's palette.
    let mut sheet = vec![0u8; w * h * 4];
    for px in sheet.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[0x1c, 0x1f, 0x26, 255]);
    }
    let started = std::time::Instant::now();
    let mut empty = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        let Some(icon) = render_icon(&mut bakery, &mut mesher, icon_state(&block.name), CELL) else {
            empty.push(block.name.clone());
            continue;
        };
        let (cx, cy) = ((i % columns) * CELL, (i / columns) * CELL);
        for y in 0..CELL {
            for x in 0..CELL {
                let src = &icon[(y * CELL + x) * 4..(y * CELL + x) * 4 + 4];
                let dst = &mut sheet[((cy + y) * w + cx + x) * 4..((cy + y) * w + cx + x) * 4 + 4];
                let a = src[3] as u32;
                for k in 0..3 {
                    dst[k] = ((src[k] as u32 * a + dst[k] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
    }
    eprintln!("{} pictures in {:?}; nothing to draw for: {:?}", blocks.len(), started.elapsed(), empty);
    std::fs::write(out, encode_png(w as u32, h as u32, &sheet)).expect("the picture could not be written");
}
