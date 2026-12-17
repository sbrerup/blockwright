//! What lies around and over the 3D view: the column of tools, the active tool's settings,
//! the bar for blocks that are being pasted or moved, the hotbar, and notes.

use blockwright_core::blocks::{display_name, state_of};
use blockwright_core::editor::state::{changed, BrushMode, FillMode, State, ToolId, ToolOptions};
use blockwright_core::shapes::{BrushShape, ShapeFill, ShapeKind};
use blockwright_core::transform::Axis;
use gtk::glib;
use gtk::prelude::*;

use crate::icons;
use crate::ui::{act, edit, ui};
use crate::widgets::{check, icon_button, label, row, Seg};

struct ToolInfo {
    id: ToolId,
    label: &'static str,
    icon: &'static str,
    tip: &'static str,
}

/// In the order of the rail, which is the order of `ToolId::ALL`.
const TOOLS: [ToolInfo; 9] = [
    ToolInfo { id: ToolId::Select, label: "Select", icon: "square-dashed", tip: "Drag to select a box. The wheel changes its height; Shift+click extends it." },
    ToolInfo { id: ToolId::Place, label: "Place", icon: "box", tip: "Click or drag to place blocks. Right-click removes one. Alt+click picks a block." },
    ToolInfo { id: ToolId::Erase, label: "Erase", icon: "eraser", tip: "Click or drag to remove blocks, one layer per stroke." },
    ToolInfo {
        id: ToolId::Brush,
        label: "Brush",
        icon: "paintbrush",
        tip: "Drag to add, repaint or erase with a round or square brush. [ and ] change the size.",
    },
    ToolInfo { id: ToolId::Line, label: "Line", icon: "slash", tip: "Drag from one point to another. Shift keeps the line level." },
    ToolInfo {
        id: ToolId::Shape,
        label: "Shape",
        icon: "shapes",
        tip: "Drag out a box, sphere, cylinder, pyramid or cone. Wheel: height. Shift: equal sides. Ctrl: carve.",
    },
    ToolInfo { id: ToolId::Fill, label: "Fill", icon: "paint-bucket", tip: "Click a block to change it and every connected block like it." },
    ToolInfo { id: ToolId::Extrude, label: "Extrude", icon: "arrow-up-from-line", tip: "Drag a surface outwards to add layers, inwards to remove them." },
    ToolInfo { id: ToolId::Pick, label: "Pick", icon: "pipette", tip: "Click a block to make it the current block." },
];

const BRUSH_MODES: [BrushMode; 3] = [BrushMode::Add, BrushMode::Paint, BrushMode::Erase];
const BRUSH_SHAPES: [BrushShape; 3] = [BrushShape::Sphere, BrushShape::Cube, BrushShape::Diamond];

fn place_of<T: PartialEq>(all: &[T], value: &T) -> usize {
    all.iter().position(|v| v == value).unwrap_or(0)
}

/// A check box for one of the tool options.
fn option_check(text: &str, tip: &str, set: fn(&mut ToolOptions, bool)) -> gtk::CheckButton {
    let button = check(text, Some(tip));
    button.connect_toggled(move |button| {
        let on = button.is_active();
        edit(|editor| editor.update_options(|o| set(o, on)));
    });
    button
}

pub struct ViewBars {
    pub rail: gtk::Box,
    tools: Vec<gtk::ToggleButton>,
    options: gtk::Box,
    title: gtk::Label,
    tip: gtk::Label,
    auto_orient: gtk::CheckButton,
    brush_mode: Seg,
    brush_shape: Seg,
    brush_size_box: gtk::Box,
    brush_size: gtk::Scale,
    brush_size_text: gtk::Label,
    shape_kind: Seg,
    shape_fill: Seg,
    shape_centered: gtk::CheckButton,
    fill_mode: Seg,
    extrude_same: gtk::CheckButton,
    auto_connect: gtk::CheckButton,
    floating: gtk::Box,
    floating_title: gtk::Label,
    floating_place: gtk::Label,
    paste_air: gtk::CheckButton,
    hint: gtk::Label,
    hotbar: gtk::Box,
    slots: Vec<(gtk::ToggleButton, gtk::Image)>,
    empty: gtk::Box,
    pub drop: gtk::Label,
}

/// Lets the wheel slide a bar sideways when the view is too narrow for all of it.
fn slidable(bar: &gtk::Box) -> gtk::ScrolledWindow {
    let window = gtk::ScrolledWindow::builder()
        .child(bar)
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .halign(bar.halign())
        .valign(bar.valign())
        .build();
    bar.bind_property("visible", &window, "visible").sync_create().build();
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let position = window.hadjustment();
    wheel.connect_scroll(move |_, dx, dy| {
        position.set_value(position.value() + (dx + dy) * 48.0);
        glib::Propagation::Stop
    });
    window.add_controller(wheel);
    window
}

impl ViewBars {
    pub fn new() -> ViewBars {
        // The column of tools.
        let rail = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).build();
        rail.add_css_class("tool-rail");
        let mut tools: Vec<gtk::ToggleButton> = Vec::new();
        for (index, tool) in TOOLS.iter().enumerate() {
            if matches!(index, 1 | 4 | 8) {
                rail.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            let key = tool.id.key().to_ascii_uppercase();
            let picture = gtk::Overlay::new();
            picture.set_child(Some(&gtk::Image::builder().icon_name(format!("lucide-{}-symbolic", tool.icon)).pixel_size(19).build()));
            let letter = gtk::Label::builder().label(key.to_string()).halign(gtk::Align::End).valign(gtk::Align::End).build();
            letter.add_css_class("tool-key");
            picture.add_overlay(&letter);
            let button = gtk::ToggleButton::builder().child(&picture).focus_on_click(false).build();
            button.set_tooltip_markup(Some(&format!("<b>{} ({key})</b>\n{}", tool.label, glib::markup_escape_text(tool.tip))));
            button.update_property(&[gtk::accessible::Property::Label(tool.label)]);
            button.set_group(tools.first());
            let id = tool.id;
            button.connect_toggled(move |button| {
                if button.is_active() {
                    edit(|editor| {
                        if editor.state.tool != id {
                            editor.set_tool(id);
                        }
                    });
                }
            });
            rail.append(&button);
            tools.push(button);
        }

        // The settings of the active tool.
        let options = row(10);
        options.add_css_class("view-bar");
        options.set_halign(gtk::Align::Start);
        options.set_valign(gtk::Align::Start);
        let title = label("", &["bar-title"]);
        let tip = label("", &["faint"]);
        tip.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let auto_orient = option_check("Auto-orient", "Turn stairs, logs, doors and the like the way they are clicked into place", |o, on| o.auto_orient = on);
        let brush_mode = Seg::new(&["Add", "Repaint", "Erase"], |i| act(|e| e.update_options(|o| o.brush_mode = BRUSH_MODES[i])));
        let brush_shape = Seg::new(&["Round", "Square", "Diamond"], |i| act(|e| e.update_options(|o| o.brush_shape = BRUSH_SHAPES[i])));
        let brush_size = gtk::Scale::with_range(gtk::Orientation::Horizontal, 1.0, 24.0, 1.0);
        brush_size.set_width_request(130);
        brush_size.set_draw_value(false);
        brush_size.set_focusable(false);
        brush_size.connect_value_changed(|scale| {
            let size = scale.value().round() as i32;
            edit(|editor| {
                if editor.state.options.brush_size != size {
                    editor.update_options(|o| o.brush_size = size);
                }
            });
        });
        let brush_size_text = label("", &["strong"]);
        brush_size_text.set_width_chars(2);
        let brush_size_box = row(4);
        brush_size_box.append(&label("Size", &["muted"]));
        brush_size_box.append(&brush_size);
        brush_size_box.append(&brush_size_text);
        let shape_kind = Seg::new(&["Box", "Sphere", "Cylinder", "Pyramid", "Cone"], |i| act(|e| e.update_options(|o| o.shape_kind = ShapeKind::ALL[i])));
        let shape_fill = Seg::new(&["Solid", "Hollow", "Frame"], |i| act(|e| e.update_options(|o| o.shape_fill = ShapeFill::ALL[i])));
        let shape_centered = option_check("From centre", "Drag from the middle of the shape instead of a corner", |o, on| o.shape_centered = on);
        let fill_mode = Seg::new(&["Connected", "Every one", "Empty space"], |i| act(|e| e.update_options(|o| o.fill_mode = FillMode::ALL[i])));
        let extrude_same = option_check("Same block only", "Only take the clicked kind of block, not the whole surface", |o, on| o.extrude_same_block = on);
        let auto_connect = option_check("Connect", "Join fences, walls, panes and stairs to their neighbours", |o, on| o.auto_connect = on);
        options.append(&title);
        options.append(&auto_orient);
        options.append(&brush_mode.root);
        options.append(&brush_shape.root);
        options.append(&brush_size_box);
        options.append(&shape_kind.root);
        options.append(&shape_fill.root);
        options.append(&shape_centered);
        options.append(&fill_mode.root);
        options.append(&extrude_same);
        options.append(&auto_connect);
        options.append(&tip);

        // Blocks that are being pasted or moved.
        let floating = row(6);
        floating.add_css_class("view-bar");
        floating.add_css_class("floating");
        floating.set_halign(gtk::Align::Center);
        floating.set_valign(gtk::Align::Start);
        let floating_title = label("", &["bar-title"]);
        let floating_place = label("", &["muted", "numeric"]);
        floating_place.set_margin_end(6);
        floating.append(&floating_title);
        floating.append(&floating_place);
        // Lucide names its flip icons after the line they flip across, not after the way things go.
        let turns: [(&str, &str, fn()); 5] = [
            ("lucide-rotate-cw-symbolic", "Turn a quarter clockwise (R)", || act(|e| e.rotate_floating(1))),
            ("lucide-rotate-ccw-symbolic", "Turn a quarter anticlockwise (Shift+R)", || act(|e| e.rotate_floating(3))),
            ("E–W", "Mirror east–west (M)", || act(|e| e.flip_floating(Axis::X))),
            ("N–S", "Mirror north–south (Shift+M)", || act(|e| e.flip_floating(Axis::Z))),
            ("lucide-flip-horizontal-2-symbolic", "Turn upside down", || act(|e| e.flip_floating(Axis::Y))),
        ];
        for (icon, tooltip, run) in turns {
            let button = icon_button(icon, tooltip);
            if !icon.starts_with("lucide") {
                button.set_label(icon);
            }
            button.connect_clicked(move |_| run());
            floating.append(&button);
        }
        let paste_air = option_check("Overwrite with air", "Also clear the cells that are empty in the pasted blocks", |o, on| o.paste_air = on);
        paste_air.set_margin_start(4);
        floating.append(&paste_air);
        let cancel = gtk::Button::builder().label("Cancel").tooltip_text("Esc").focus_on_click(false).build();
        cancel.add_css_class("small");
        cancel.connect_clicked(|_| act(|e| e.cancel_floating()));
        let place = gtk::Button::builder().label("Place").tooltip_text("Enter; with Shift the blocks stay in hand").focus_on_click(false).build();
        place.add_css_class("small");
        place.add_css_class("suggested-action");
        place.connect_clicked(|_| act(|e| e.place_floating(false)));
        floating.append(&cancel);
        floating.append(&place);

        // The note by the active tool, such as the size of the box being dragged.
        let hint = gtk::Label::builder().halign(gtk::Align::Center).valign(gtk::Align::End).margin_bottom(78).can_target(false).visible(false).build();
        hint.add_css_class("hint-pill");

        // The hotbar.
        let hotbar = row(4);
        hotbar.add_css_class("hotbar");
        hotbar.set_halign(gtk::Align::Center);
        hotbar.set_valign(gtk::Align::End);
        let mut slots: Vec<(gtk::ToggleButton, gtk::Image)> = Vec::new();
        for index in 0..9 {
            let image = icons::image(34);
            let picture = gtk::Overlay::new();
            picture.set_child(Some(&image));
            let number = gtk::Label::builder().label((index + 1).to_string()).halign(gtk::Align::Start).valign(gtk::Align::Start).build();
            number.add_css_class("slot-number");
            picture.add_overlay(&number);
            let button = gtk::ToggleButton::builder().child(&picture).focus_on_click(false).build();
            button.set_group(slots.first().map(|(first, _)| first));
            button.connect_toggled(move |button| {
                if button.is_active() {
                    edit(|editor| {
                        if editor.state.slot != index {
                            editor.set_slot(index);
                        }
                    });
                }
            });
            hotbar.append(&button);
            slots.push((button, image));
        }

        let empty = crate::widgets::column(4);
        empty.add_css_class("empty-hint");
        empty.set_halign(gtk::Align::Center);
        empty.set_valign(gtk::Align::Center);
        empty.set_margin_bottom(160);
        empty.set_can_target(false);
        for (text, class) in
            [("Click the grid to place the first block", "strong"), ("or drop a .litematic, .bp, .schem or .nbt file here to open it", "muted")]
        {
            let line = gtk::Label::builder().label(text).wrap(true).justify(gtk::Justification::Center).build();
            line.add_css_class(class);
            empty.append(&line);
        }

        let drop = gtk::Label::builder().label("Drop the schematic to open it").can_target(false).visible(false).build();
        drop.add_css_class("drop-hint");

        ViewBars {
            rail,
            tools,
            options,
            title,
            tip,
            auto_orient,
            brush_mode,
            brush_shape,
            brush_size_box,
            brush_size,
            brush_size_text,
            shape_kind,
            shape_fill,
            shape_centered,
            fill_mode,
            extrude_same,
            auto_connect,
            floating,
            floating_title,
            floating_place,
            paste_air,
            hint,
            hotbar,
            slots,
            empty,
            drop,
        }
    }

    /// Lays everything but the rail over the view.
    pub fn add_to(&self, overlay: &gtk::Overlay) {
        overlay.add_overlay(&self.empty);
        overlay.add_overlay(&slidable(&self.options));
        overlay.add_overlay(&slidable(&self.floating));
        overlay.add_overlay(&self.hint);
        overlay.add_overlay(&self.hotbar);
        overlay.add_overlay(&self.drop);
    }

    pub fn update(&self, state: &State, bits: u32) {
        let o = &state.options;
        if bits & (changed::TOOL | changed::FLOATING) != 0 {
            let tool = state.tool;
            let index = place_of(&ToolId::ALL, &tool);
            let info = &TOOLS[index];
            self.tools[index].set_active(true);
            self.options.set_visible(state.floating.is_none());
            self.title.set_label(info.label);
            self.tip.set_label(info.tip);
            self.auto_orient.set_visible(tool == ToolId::Place);
            for part in [self.brush_mode.root.upcast_ref::<gtk::Widget>(), self.brush_shape.root.upcast_ref(), self.brush_size_box.upcast_ref()] {
                part.set_visible(tool == ToolId::Brush);
            }
            for part in [self.shape_kind.root.upcast_ref::<gtk::Widget>(), self.shape_fill.root.upcast_ref(), self.shape_centered.upcast_ref()] {
                part.set_visible(tool == ToolId::Shape);
            }
            self.fill_mode.root.set_visible(tool == ToolId::Fill);
            self.extrude_same.set_visible(tool == ToolId::Extrude);
            self.auto_connect.set_visible(!matches!(tool, ToolId::Select | ToolId::Pick));
        }
        if bits & changed::OPTIONS != 0 {
            self.auto_orient.set_active(o.auto_orient);
            self.auto_connect.set_active(o.auto_connect);
            self.brush_mode.set(place_of(&BRUSH_MODES, &o.brush_mode));
            self.brush_shape.set(place_of(&BRUSH_SHAPES, &o.brush_shape));
            self.brush_size.set_value(o.brush_size as f64);
            self.brush_size_text.set_label(&o.brush_size.to_string());
            self.shape_kind.set(place_of(&ShapeKind::ALL, &o.shape_kind));
            self.shape_fill.set(place_of(&ShapeFill::ALL, &o.shape_fill));
            self.shape_centered.set_active(o.shape_centered);
            self.fill_mode.set(place_of(&FillMode::ALL, &o.fill_mode));
            self.extrude_same.set_active(o.extrude_same_block);
            self.paste_air.set_active(o.paste_air);
        }
        if bits & changed::FLOATING != 0 {
            self.floating.set_visible(state.floating.is_some());
            if let Some(f) = &state.floating {
                self.floating_title.set_label(&f.label);
                self.floating_place.set_label(&format!("{} × {} × {} at {}, {}, {}", f.size[0], f.size[1], f.size[2], f.pos[0], f.pos[1], f.pos[2]));
            }
        }
        if bits & changed::HINT != 0 {
            self.hint.set_label(&state.hint);
            self.hint.set_visible(!state.hint.is_empty());
        }
        if bits & (changed::HOTBAR | changed::ASSETS) != 0 {
            if let Some(ui) = ui() {
                for (index, ((button, image), &id)) in self.slots.iter().zip(&state.hotbar).enumerate() {
                    ui.icons.show(image, id);
                    button.set_tooltip_text(Some(&format!("{} ({})", display_name(&state_of(id).name), index + 1)));
                }
            }
            if let Some((button, _)) = self.slots.get(state.slot) {
                button.set_active(true);
            }
        }
        if bits & (changed::STATS | changed::FLOATING) != 0 {
            self.empty.set_visible(state.stats.blocks == 0 && state.floating.is_none());
        }
    }

    /// The tools' explanations give way first when the window gets narrow.
    pub fn when_narrow(&self, breakpoint: &adw::Breakpoint) {
        breakpoint.add_setter(&self.tip, "visible", Some(&false.to_value()));
    }

    /// Then the hotbar gets smaller.
    pub fn when_tight(&self, breakpoint: &adw::Breakpoint) {
        self.when_narrow(breakpoint);
        breakpoint.add_setter(&self.hotbar, "css-classes", Some(&["hotbar", "tight"].to_value()));
        breakpoint.add_setter(&self.hotbar, "spacing", Some(&2i32.to_value()));
        for (_, image) in &self.slots {
            breakpoint.add_setter(image, "pixel-size", Some(&22i32.to_value()));
        }
    }
}
