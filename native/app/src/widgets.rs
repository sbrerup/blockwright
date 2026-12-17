//! Small building blocks the window is put together from.

use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;

/// A button with only an icon, as in the header bar and the bars over the view.
/// It does not take the keyboard when clicked, so keys keep going to the editor.
pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).focus_on_click(false).build();
    button.add_css_class("flat");
    button
}

/// A small button with text, and an icon in front of it when one is given.
pub fn small_button(icon: Option<&str>, label: &str, tooltip: Option<&str>) -> gtk::Button {
    let button = gtk::Button::builder().focus_on_click(false).build();
    match icon {
        Some(icon) => {
            let content = gtk::Box::builder().spacing(5).halign(gtk::Align::Center).build();
            content.append(&gtk::Image::builder().icon_name(icon).pixel_size(14).build());
            content.append(&gtk::Label::new(Some(label)));
            button.set_child(Some(&content));
        }
        None => button.set_label(label),
    }
    button.set_tooltip_text(tooltip);
    button.add_css_class("small");
    button
}

pub fn check(label: &str, tooltip: Option<&str>) -> gtk::CheckButton {
    let check = gtk::CheckButton::builder().label(label).focus_on_click(false).build();
    check.set_tooltip_text(tooltip);
    check
}

/// A line of text in the given style classes, starting at the left.
pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = gtk::Label::builder().label(text).xalign(0.0).build();
    for class in classes {
        label.add_css_class(class);
    }
    label
}

/// Text that wraps over several lines.
pub fn paragraph(text: &str, classes: &[&str]) -> gtk::Label {
    let label = label(text, classes);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    // Without a width of its own a wrapping label asks for the width of its whole text.
    label.set_width_chars(10);
    label.set_max_width_chars(10);
    label.set_hexpand(true);
    label
}

/// The small upper-case title over a section of the side panel.
pub fn heading(text: &str) -> gtk::Label {
    label(&text.to_uppercase(), &["section-title"])
}

/// A box of text set apart from the rest: an explanation, or with `warn` a warning.
pub fn note(text: &str, warn: bool) -> gtk::Label {
    let note = paragraph(text, &["note"]);
    if warn {
        note.add_css_class("warn");
    }
    note
}

pub fn row(spacing: i32) -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(spacing).build()
}

pub fn column(spacing: i32) -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(spacing).build()
}

/// A field for a whole number.
pub fn number_field(min: i32, max: i32, tooltip: &str) -> gtk::SpinButton {
    let field = gtk::SpinButton::with_range(min as f64, max as f64, 1.0);
    field.set_numeric(true);
    field.set_width_chars(4);
    field.set_tooltip_text(Some(tooltip));
    field.add_css_class("number");
    field
}

/// A grid of equally wide cells, filled row by row.
pub fn button_grid(columns: i32, children: &[&gtk::Button]) -> gtk::Grid {
    let grid = gtk::Grid::builder().column_spacing(6).row_spacing(6).column_homogeneous(true).build();
    for (i, child) in children.iter().enumerate() {
        child.set_hexpand(true);
        grid.attach(*child, i as i32 % columns, i as i32 / columns, 1, 1);
    }
    grid
}

/// A row of buttons of which one is on: a choice between a few named things.
#[derive(Clone)]
pub struct Seg {
    pub root: gtk::Box,
    buttons: Rc<Vec<gtk::ToggleButton>>,
}

impl Seg {
    /// `chosen` is called with the place of the button the user turned on.
    pub fn new(labels: &[&str], chosen: impl Fn(usize) + 'static) -> Seg {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).build();
        root.add_css_class("seg");
        root.add_css_class("linked");
        let chosen = Rc::new(chosen);
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (index, text) in labels.iter().enumerate() {
            let button = gtk::ToggleButton::builder().label(*text).focus_on_click(false).build();
            button.set_group(buttons.first());
            let chosen = chosen.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    chosen(index);
                }
            });
            root.append(&button);
            buttons.push(button);
        }
        Seg { root, buttons: Rc::new(buttons) }
    }

    pub fn set(&self, index: usize) {
        if let Some(button) = self.buttons.get(index) {
            if !button.is_active() {
                button.set_active(true);
            }
        }
    }

    pub fn tooltips(&self, tips: &[&str]) {
        for (button, tip) in self.buttons.iter().zip(tips) {
            button.set_tooltip_text(Some(tip));
        }
    }
}

/// Removes every child of a box.
pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

/// How long to work on something that is done bit by bit, `between` one bit and the next being
/// the time that went by since the last one. Where drawing the window is slow, the bits get
/// longer with it, or the work would take forever.
pub fn share_of(between: Duration) -> Duration {
    (between / 2).clamp(Duration::from_millis(8), Duration::from_millis(60))
}

/// A number with commas between the thousands.
pub fn count(n: u64) -> String {
    blockwright_core::blocks::group_digits(n)
}
