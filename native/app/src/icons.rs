//! Pictures of blocks for the palette, the hotbar and the lists.
//!
//! The core draws them without a graphics card, a few milliseconds each. So they are made when
//! they are first wanted, a handful at a time between other work, and a square in the block's
//! colour stands in until then.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use blockwright_core::blocks::{state_of, StateId};
use blockwright_core::catalog::icon_state;
use blockwright_core::render::assets::block_color;
use gtk::prelude::*;
use gtk::{gdk, glib};

use crate::glutil::texture_from_rgba;
use crate::ui::ui;
use crate::widgets::share_of;

/// Pixels along the side of a picture: twice the size it is shown at most, for sharp screens.
const SIZE: usize = 80;

#[derive(Default)]
pub struct Icons {
    /// `None` for a block there is nothing to draw of.
    ready: RefCell<HashMap<StateId, Option<gdk::Texture>>>,
    waiting: RefCell<VecDeque<(StateId, glib::WeakRef<gtk::Image>)>>,
    swatches: RefCell<HashMap<u32, gdk::Texture>>,
    running: Cell<bool>,
    /// When the last round was over.
    paused: Cell<Option<Instant>>,
}

/// The state a block is drawn in: the one that shows best what it is, whatever way it is turned.
fn shown(id: StateId) -> StateId {
    let state = state_of(id);
    if state.def.is_some() {
        icon_state(&state.block)
    } else {
        id
    }
}

/// An image to show a block in, `size` pixels wide. Fill it with [`Icons::show`].
pub fn image(size: i32) -> gtk::Image {
    gtk::Image::builder().pixel_size(size).halign(gtk::Align::Center).valign(gtk::Align::Center).build()
}

impl Icons {
    /// Puts a block's picture into an image, now or as soon as it is drawn.
    pub fn show(&self, image: &gtk::Image, id: StateId) {
        let id = shown(id);
        // The image's name says which picture it is waiting for, as it may be reused meanwhile.
        image.set_widget_name(&id.to_string());
        if let Some(texture) = self.ready.borrow().get(&id) {
            self.fill(image, id, texture.as_ref());
            return;
        }
        self.fill(image, id, None);
        self.waiting.borrow_mut().push_back((id, image.downgrade()));
        self.run();
    }

    pub fn show_block(&self, image: &gtk::Image, block: &str) {
        self.show(image, icon_state(block));
    }

    fn fill(&self, image: &gtk::Image, id: StateId, texture: Option<&gdk::Texture>) {
        match texture {
            Some(texture) => image.set_paintable(Some(texture)),
            None => {
                let color = block_color(&state_of(id).block);
                let mut swatches = self.swatches.borrow_mut();
                image.set_paintable(Some(swatches.entry(color).or_insert_with(|| swatch(color))));
            }
        }
    }

    /// Forgets every picture; the images on screen get new ones. For when the textures changed.
    pub fn clear(&self) {
        self.ready.borrow_mut().clear();
    }

    fn run(&self) {
        if self.running.replace(true) {
            return;
        }
        // At the priority of redrawing the two take turns; any lower, and the pictures would
        // wait until the view has nothing left to draw.
        glib::idle_add_local_full((gdk::PRIORITY_REDRAW as i32).into(), || {
            let Some(ui) = ui() else { return glib::ControlFlow::Break };
            if ui.icons.draw_some(&ui.editor) {
                glib::ControlFlow::Continue
            } else {
                ui.icons.running.set(false);
                glib::ControlFlow::Break
            }
        });
    }

    /// Draws pictures until the time is up. Returns whether more are waiting.
    fn draw_some(&self, editor: &RefCell<blockwright_core::editor::Editor>) -> bool {
        let start = Instant::now();
        let budget = share_of(self.paused.get().map_or(Duration::ZERO, |paused| start - paused));
        while start.elapsed() < budget {
            let Some((id, image)) = self.waiting.borrow_mut().pop_front() else { return false };
            // Skip what has scrolled away or shows another block by now.
            let Some(image) = image.upgrade().filter(|image| image.widget_name() == id.to_string()) else { continue };
            let known = self.ready.borrow().get(&id).cloned();
            let texture = match known {
                Some(texture) => texture,
                None => {
                    let Ok(mut editor) = editor.try_borrow_mut() else { return true };
                    let texture = editor.render_icon(id, SIZE).map(|pixels| texture_from_rgba(SIZE as i32, SIZE as i32, &pixels));
                    self.ready.borrow_mut().insert(id, texture.clone());
                    texture
                }
            };
            self.fill(&image, id, texture.as_ref());
        }
        self.paused.set(Some(Instant::now()));
        !self.waiting.borrow().is_empty()
    }
}

/// A rounded square in one colour, with room around it.
fn swatch(color: u32) -> gdk::Texture {
    const SIDE: i32 = 40;
    let mut pixels = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (dx, dy) = ((x * 2 - SIDE + 1).abs(), (y * 2 - SIDE + 1).abs());
            let inside = dx <= 29 && dy <= 29 && !(dx > 25 && dy > 25);
            let shade = if y >= 30 { 0.82 } else { 1.0 };
            for shift in [16, 8, 0] {
                pixels.push((((color >> shift) & 255) as f32 * shade) as u8);
            }
            pixels.push(if inside { 255 } else { 0 });
        }
    }
    texture_from_rgba(SIDE, SIDE, &pixels)
}
