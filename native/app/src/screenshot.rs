//! A picture of the window as GTK draws it, for looking at the program on a machine without
//! a screen (`--screenshot`).

use std::path::Path;

use gtk::prelude::*;
use gtk::{gdk, graphene};

/// Saves the window, with everything inside it including the 3D view, as a PNG.
///
/// It draws the window's widgets once more into a picture, so it does not depend on what is
/// on the screen. Menus and other pop-ups are windows of their own and are not in it; for
/// those take a picture of the screen (see `scripts/run-headless.sh`).
pub fn save_window(window: &impl IsA<gtk::Window>, path: &Path) -> Result<(), String> {
    let window = window.as_ref();
    let (width, height) = (window.width(), window.height());
    if width <= 0 || height <= 0 {
        return Err("the window has no size yet".into());
    }
    let renderer = window.renderer().ok_or("the window is not on a display yet")?;
    let snapshot = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(window)).snapshot(&snapshot, width as f64, height as f64);
    let node = snapshot.to_node().ok_or("the window drew nothing")?;
    let texture: gdk::Texture = renderer.render_texture(node, Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)));
    if let Some(folder) = path.parent().filter(|folder| !folder.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    texture.save_to_png(path).map_err(|e| format!("{}: {e}", path.display()))
}
