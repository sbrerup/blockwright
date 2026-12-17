//! The panel at the right: the palette of blocks, the selection, the list of materials, and
//! the settings of the view.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::rc::Rc;

use blockwright_core::blocks::{block_id, data_version_id, display_name, exists_in, has_block, state_of, with_props, StateId};
use blockwright_core::catalog::{search_blocks, Category, CATEGORIES};
use blockwright_core::editor::state::{changed, Doc, Layers, Mirror, State, ToastKind};
use blockwright_core::editor::Editor;
use blockwright_core::materials::{material_list, stack_text, Material};
use blockwright_core::world::BlockBox;
use gtk::glib;
use gtk::prelude::*;

use crate::ui::{act, edit, read, syncing, toast, ui};
use crate::widgets::{button_grid, check, clear, column, count, heading, label, note, number_field, paragraph, row, small_button, Seg};
use crate::{files, icons};

/// The widest range a coordinate can have in the number fields.
const FAR: i32 = 1_000_000;

/// How wide the panel is, whatever is in it.
pub const WIDTH: i32 = 350;

pub struct Panel {
    pub root: gtk::Box,
    stack: gtk::Stack,
    blocks: BlocksTab,
    selection: SelectionTab,
    materials: MaterialsTab,
    view: ViewTab,
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(child).build()
}

fn section(title: &str, children: &[&gtk::Widget]) -> gtk::Box {
    let section = column(7);
    section.append(&heading(title));
    for child in children {
        section.append(*child);
    }
    section
}

impl Panel {
    pub fn new() -> Panel {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(WIDTH).build();
        root.add_css_class("side-panel");
        let stack = gtk::Stack::builder().vexpand(true).hhomogeneous(false).vhomogeneous(false).build();
        let tabs = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).homogeneous(true).build();
        tabs.add_css_class("tabs");

        let blocks = BlocksTab::new();
        let selection = SelectionTab::new();
        let materials = MaterialsTab::new();
        let view = ViewTab::new();
        let mut first: Option<gtk::ToggleButton> = None;
        for (name, text, icon, page) in [
            ("blocks", "Blocks", "blocks", blocks.root.upcast_ref::<gtk::Widget>()),
            ("selection", "Selection", "square-dashed", selection.root.upcast_ref()),
            ("materials", "Materials", "list-checks", materials.root.upcast_ref()),
            ("view", "View", "eye", view.root.upcast_ref()),
        ] {
            stack.add_named(page, Some(name));
            let content = column(2);
            content.append(&gtk::Image::builder().icon_name(format!("lucide-{icon}-symbolic")).pixel_size(17).build());
            content.append(&gtk::Label::new(Some(text)));
            let tab = gtk::ToggleButton::builder().child(&content).focus_on_click(false).build();
            match &first {
                Some(first) => tab.set_group(Some(first)),
                None => {
                    tab.set_active(true);
                    first = Some(tab.clone());
                }
            }
            let stack = stack.clone();
            tab.connect_toggled(move |tab| {
                if tab.is_active() {
                    stack.set_visible_child_name(name);
                    if let Some(ui) = ui() {
                        ui.panel.materials.refresh_if_stale();
                    }
                }
            });
            tabs.append(&tab);
        }
        root.append(&tabs);
        root.append(&stack);
        Panel { root, stack, blocks, selection, materials, view }
    }

    pub fn update(&self, state: &State, bits: u32) {
        self.blocks.update(state, bits);
        self.selection.update(state, bits);
        self.view.update(state, bits);
        if bits & (changed::STATS | changed::SELECTION | changed::ASSETS) != 0 {
            self.materials.state_changed(state);
        }
    }

    fn shows(&self, tab: &str) -> bool {
        self.stack.visible_child_name().is_some_and(|name| name == tab)
    }
}

// ------------------------------------------------------------------ blocks

/// One square of the palette. The grid reuses its squares as it scrolls.
struct PaletteCell {
    button: glib::WeakRef<gtk::Button>,
    image: gtk::Image,
    mark: gtk::Box,
    block: RefCell<String>,
}

struct BlocksTab {
    root: gtk::Box,
    query: Rc<RefCell<(String, Category)>>,
    list: gtk::StringList,
    cells: Rc<RefCell<HashMap<usize, Rc<PaletteCell>>>>,
    recent_box: gtk::Box,
    recent: gtk::Grid,
    recent_shown: RefCell<Vec<(gtk::Button, StateId)>>,
    nothing: gtk::Label,
    current: CurrentBlock,
}

const RECENT_COLUMNS: i32 = 7;
const RECENT_ROWS: i32 = 2;

fn palette_button() -> (gtk::Button, gtk::Image, gtk::Box) {
    let image = icons::image(36);
    let mark = gtk::Box::builder().halign(gtk::Align::End).valign(gtk::Align::Start).visible(false).build();
    mark.add_css_class("newer");
    let picture = gtk::Overlay::new();
    picture.set_child(Some(&image));
    picture.add_overlay(&mark);
    let button = gtk::Button::builder().child(&picture).focus_on_click(false).focusable(false).build();
    button.add_css_class("palette-block");
    (button, image, mark)
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

impl PaletteCell {
    fn refresh(&self, current_block: &str, target: &str) {
        let Some(button) = self.button.upgrade() else { return };
        let block = self.block.borrow();
        let newer = !exists_in(&block, target);
        self.mark.set_visible(newer);
        set_class(&button, "on", *block == current_block);
        let name = display_name(&block);
        button.set_tooltip_text(Some(&if newer { format!("{name}\nNot in Minecraft {target}") } else { name }));
    }
}

impl BlocksTab {
    fn new() -> BlocksTab {
        let root = column(0);
        let head = column(8);
        head.add_css_class("palette-head");
        let search = gtk::SearchEntry::builder().placeholder_text("Search blocks").build();
        search.set_search_delay(60);
        head.append(&search);

        let query = Rc::new(RefCell::new((String::new(), Category::All)));
        let chips = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(4)
            .row_spacing(4)
            .max_children_per_line(8)
            .homogeneous(false)
            .build();
        let mut first: Option<gtk::ToggleButton> = None;
        for (category, text) in CATEGORIES {
            let chip = gtk::ToggleButton::builder().label(text).focus_on_click(false).build();
            chip.add_css_class("chip");
            match &first {
                Some(first) => chip.set_group(Some(first)),
                None => {
                    chip.set_active(true);
                    first = Some(chip.clone());
                }
            }
            let query = query.clone();
            chip.connect_toggled(move |chip| {
                if chip.is_active() {
                    query.borrow_mut().1 = category;
                    if let Some(ui) = ui() {
                        ui.panel.blocks.search();
                    }
                }
            });
            chips.insert(&chip, -1);
        }
        let mut child = chips.first_child();
        while let Some(widget) = child {
            widget.set_focusable(false);
            child = widget.next_sibling();
        }
        head.append(&chips);
        root.append(&head);

        search.connect_search_changed({
            let query = query.clone();
            move |search| {
                query.borrow_mut().0 = search.text().to_string();
                if let Some(ui) = ui() {
                    ui.panel.blocks.search();
                }
            }
        });
        // Enter takes the best match; Escape gives the keyboard back to the view.
        search.connect_activate(|_| {
            if let Some(ui) = ui() {
                if let Some(name) = ui.panel.blocks.list.string(0) {
                    edit(|editor| editor.set_current_block(default_state(&name)));
                }
                ui.area.grab_focus();
            }
        });
        search.connect_stop_search(|search| {
            search.set_text("");
            if let Some(ui) = ui() {
                ui.area.grab_focus();
            }
        });

        let recent_box = column(4);
        recent_box.add_css_class("palette-recent");
        recent_box.append(&heading("Recent"));
        let recent = gtk::Grid::builder().column_spacing(3).row_spacing(3).column_homogeneous(true).build();
        recent_box.append(&recent);
        recent_box.append(&heading("All blocks"));
        root.append(&recent_box);

        let list = gtk::StringList::new(&[]);
        let cells: Rc<RefCell<HashMap<usize, Rc<PaletteCell>>>> = Rc::default();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup({
            let cells = cells.clone();
            move |_, item| {
                let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
                item.set_activatable(false);
                item.set_selectable(false);
                item.set_focusable(false);
                let (button, image, mark) = palette_button();
                let cell = Rc::new(PaletteCell { button: button.downgrade(), image, mark, block: RefCell::default() });
                button.connect_clicked({
                    let cell = cell.clone();
                    move |_| {
                        let block = cell.block.borrow().clone();
                        edit(|editor| editor.set_current_block(default_state(&block)));
                    }
                });
                cells.borrow_mut().insert(item.as_ptr() as usize, cell);
                item.set_child(Some(&button));
            }
        });
        factory.connect_bind({
            let cells = cells.clone();
            move |_, item| {
                let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
                let Some(name) = item.item().and_downcast::<gtk::StringObject>() else { return };
                let Some(cell) = cells.borrow().get(&(item.as_ptr() as usize)).cloned() else { return };
                *cell.block.borrow_mut() = name.string().to_string();
                if let Some(ui) = ui() {
                    ui.icons.show_block(&cell.image, &name.string());
                    if let Ok(editor) = ui.editor.try_borrow() {
                        cell.refresh(&state_of(editor.current_block()).block, &editor.state.target);
                    }
                }
            }
        });
        factory.connect_teardown({
            let cells = cells.clone();
            move |_, item| {
                cells.borrow_mut().remove(&(item.as_ptr() as usize));
            }
        });
        let grid = gtk::GridView::builder().model(&gtk::NoSelection::new(Some(list.clone()))).factory(&factory).min_columns(6).max_columns(12).build();
        grid.add_css_class("palette");
        let nothing = gtk::Label::builder().valign(gtk::Align::Start).margin_top(28).wrap(true).visible(false).build();
        nothing.add_css_class("faint");
        let over = gtk::Overlay::builder().vexpand(true).build();
        over.set_child(Some(
            &gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).min_content_height(120).child(&grid).build(),
        ));
        over.add_overlay(&nothing);
        root.append(&over);

        let current = CurrentBlock::new();
        root.append(&current.root);

        let tab = BlocksTab { root, query, list, cells, recent_box, recent, recent_shown: RefCell::default(), nothing, current };
        tab.search();
        tab
    }

    /// Fills the palette with what matches the search.
    fn search(&self) {
        let (query, category) = self.query.borrow().clone();
        let found = search_blocks(&query, category);
        let names: Vec<&str> = found.iter().map(|b| b.name.as_str()).collect();
        self.list.splice(0, self.list.n_items(), &names);
        self.nothing.set_visible(found.is_empty());
        self.nothing.set_label(&format!("No block matches “{query}”."));
        self.show_recent();
    }

    /// The blocks used last have a place of their own, as long as nothing is searched for.
    fn show_recent(&self) {
        let (query, category) = &*self.query.borrow();
        let any = !self.recent_shown.borrow().is_empty();
        self.recent_box.set_visible(any && query.is_empty() && *category == Category::All);
    }

    fn update(&self, state: &State, bits: u32) {
        let current = state.hotbar.get(state.slot).copied().unwrap_or(0);
        if bits & changed::ASSETS != 0 {
            if let Some(ui) = ui() {
                for cell in self.cells.borrow().values() {
                    let block = cell.block.borrow();
                    if !block.is_empty() {
                        ui.icons.show_block(&cell.image, &block);
                    }
                }
            }
        }
        if bits & (changed::RECENT | changed::ASSETS) != 0 {
            let mut shown = self.recent_shown.borrow_mut();
            for (button, _) in shown.drain(..) {
                self.recent.remove(&button);
            }
            for (i, &id) in state.recent.iter().take((RECENT_COLUMNS * RECENT_ROWS) as usize).enumerate() {
                let (button, image, _) = palette_button();
                button.set_tooltip_text(Some(&display_name(&state_of(id).name)));
                if let Some(ui) = ui() {
                    ui.icons.show(&image, id);
                }
                button.connect_clicked(move |_| act(|editor| editor.set_current_block(id)));
                self.recent.attach(&button, i as i32 % RECENT_COLUMNS, i as i32 / RECENT_COLUMNS, 1, 1);
                shown.push((button, id));
            }
            // A short row keeps the width its squares have in a full one.
            for column in shown.len() as i32..RECENT_COLUMNS {
                if self.recent.child_at(column, 0).is_none() {
                    self.recent.attach(&gtk::Box::builder().hexpand(true).build(), column, 0, 1, 1);
                }
            }
            drop(shown);
            self.show_recent();
        }
        if bits & (changed::HOTBAR | changed::TARGET | changed::RECENT) != 0 {
            let block = &state_of(current).block;
            for cell in self.cells.borrow().values() {
                cell.refresh(block, &state.target);
            }
            for (button, id) in self.recent_shown.borrow().iter() {
                set_class(button, "on", *id == current);
            }
        }
        if bits & (changed::HOTBAR | changed::TARGET | changed::OPTIONS | changed::ASSETS) != 0 {
            self.current.update(state, current);
        }
    }
}

/// A block as it comes from the palette.
fn default_state(block: &str) -> StateId {
    block_id(block)
}

/// How one property of the current block is chosen.
enum PropControl {
    Seg(Seg),
    List(gtk::DropDown),
}

/// A property of a block: its name, its values and what it is set with.
type PropRow = (String, Vec<String>, PropControl);

struct CurrentBlock {
    root: gtk::ScrolledWindow,
    image: gtk::Image,
    name: gtk::Label,
    id: gtk::Label,
    missing: gtk::Label,
    props: gtk::Box,
    /// The block the property rows were made for, and the rows.
    rows: RefCell<(String, Vec<PropRow>)>,
    remark: gtk::Label,
}

const ORIENTATION_PROPS: [&str; 9] = ["facing", "axis", "half", "type", "face", "rotation", "hanging", "vertical_direction", "attachment"];
const CONNECTION_PROPS: [&str; 6] = ["north", "east", "south", "west", "up", "shape"];

fn set_property(key: &str, value: &str) {
    edit(|editor| {
        let id = with_props(editor.current_block(), &[(key, value)]);
        editor.set_slot_state(id);
    });
}

impl CurrentBlock {
    fn new() -> CurrentBlock {
        let content = column(8);
        content.add_css_class("current-block");
        let image = icons::image(40);
        let name = label("", &["strong"]);
        let id = label("", &["block-id"]);
        id.set_selectable(true);
        id.set_focusable(false);
        id.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        for text in [&name, &id] {
            text.set_hexpand(true);
        }
        name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let texts = column(0);
        texts.set_valign(gtk::Align::Center);
        texts.append(&name);
        texts.append(&id);
        let head = row(10);
        head.append(&image);
        head.append(&texts);
        content.append(&head);
        let missing = note("", true);
        content.append(&missing);
        let props = column(6);
        content.append(&props);
        let remark = paragraph("", &["faint"]);
        content.append(&remark);
        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(300)
            .child(&content)
            .build();
        root.add_css_class("current-block-frame");
        CurrentBlock { root, image, name, id, missing, props, rows: RefCell::default(), remark }
    }

    fn update(&self, state: &State, current: StateId) {
        let block = state_of(current);
        if let Some(ui) = ui() {
            ui.icons.show(&self.image, current);
        }
        self.name.set_label(&display_name(&block.name));
        self.id.set_label(&block.name);
        let missing = has_block(&block.block) && !exists_in(&block.block, &state.target);
        self.missing.set_visible(missing);
        self.missing.set_label(&format!("This block does not exist in Minecraft {}, the version this build is exported for.", state.target));

        let props: &[(String, Vec<String>)] = block.def.map_or(&[], |def| &def.props);
        if self.rows.borrow().0 != block.block {
            clear(&self.props);
            let mut rows = Vec::new();
            for (key, values) in props {
                let line = row(8);
                let title = label(&key.replace('_', " "), &["muted"]);
                title.set_width_request(92);
                title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                title.set_tooltip_text(Some(key));
                line.append(&title);
                // A row of buttons where they fit beside each other, a list otherwise.
                let letters: usize = values.iter().map(|v| v.len() + 3).sum();
                let control = if values.len() <= 6 && letters <= 34 {
                    let names: Vec<String> = values.iter().map(|v| v.replace('_', " ")).collect();
                    let seg = Seg::new(&names.iter().map(String::as_str).collect::<Vec<_>>(), {
                        let (key, values) = (key.clone(), values.clone());
                        move |i| set_property(&key, &values[i])
                    });
                    seg.root.add_css_class("compact");
                    line.append(&seg.root);
                    PropControl::Seg(seg)
                } else {
                    let list = gtk::DropDown::from_strings(&values.iter().map(String::as_str).collect::<Vec<_>>());
                    list.set_focus_on_click(false);
                    list.add_css_class("compact");
                    list.connect_selected_notify({
                        let (key, values) = (key.clone(), values.clone());
                        move |list| {
                            if let Some(value) = values.get(list.selected() as usize) {
                                set_property(&key, value);
                            }
                        }
                    });
                    line.append(&list);
                    PropControl::List(list)
                };
                self.props.append(&line);
                rows.push((key.clone(), values.clone(), control));
            }
            *self.rows.borrow_mut() = (block.block.clone(), rows);
        }
        self.props.set_visible(!props.is_empty());
        for (key, values, control) in &self.rows.borrow().1 {
            let index = block.prop(key).and_then(|value| values.iter().position(|v| v == value)).unwrap_or(0);
            match control {
                PropControl::Seg(seg) => seg.set(index),
                PropControl::List(list) => list.set_selected(index as u32),
            }
        }

        // Some of it is decided when the block is placed, whatever is chosen here.
        let (orient, connect) = (state.options.auto_orient, state.options.auto_connect);
        let joins = ["_fence", "_wall", "_pane", "_bars", "_stairs"].iter().any(|end| block.block.ends_with(end));
        let decided: Vec<String> = props
            .iter()
            .filter(|(key, _)| (orient && ORIENTATION_PROPS.contains(&key.as_str())) || (connect && joins && CONNECTION_PROPS.contains(&key.as_str())))
            .map(|(key, _)| key.replace('_', " "))
            .collect();
        self.remark.set_visible(!decided.is_empty());
        self.remark.set_label(&format!(
            "{} {} set when the block is placed. Turn off Auto-orient{} to place exactly this state.",
            decided.join(", "),
            if decided.len() == 1 { "is" } else { "are" },
            if connect { " and Connect" } else { "" }
        ));
    }
}

// ------------------------------------------------------------------ selection

struct SelectionTab {
    root: gtk::ScrolledWindow,
    fields: gtk::Box,
    from: Vec<gtk::SpinButton>,
    to: Vec<gtk::SpinButton>,
    size: gtk::Label,
    nothing: gtk::Label,
    fill_image: gtk::Image,
}

/// A small button that runs one of the window's actions, and is off whenever the action is.
fn action_button(icon: Option<&str>, text: &str, tooltip: Option<&str>, action: &str) -> gtk::Button {
    let icon = icon.map(|icon| format!("lucide-{icon}-symbolic"));
    let button = small_button(icon.as_deref(), text, tooltip);
    button.set_action_name(Some(&format!("win.{action}")));
    button
}

impl SelectionTab {
    fn new() -> SelectionTab {
        let content = column(16);
        content.add_css_class("panel-content");

        let fields = column(7);
        let corner = |title: &str, which: usize| -> Vec<gtk::SpinButton> {
            let line = row(6);
            let name = label(title, &["muted"]);
            name.set_width_request(36);
            line.append(&name);
            let mut all = Vec::new();
            for axis in 0..3 {
                let field = number_field(-FAR, FAR, &format!("{title} {}", ["x", "y", "z"][axis]));
                field.set_hexpand(true);
                field.connect_value_changed(move |field| {
                    let value = field.value_as_int();
                    edit(|editor| {
                        let Some(region) = editor.state.selection else { return };
                        let (mut min, mut max) = (region.min, region.max);
                        let corner = if which == 0 { &mut min } else { &mut max };
                        if corner[axis] != value {
                            corner[axis] = value;
                            editor.set_selection(Some(BlockBox::from_corners(min, max)));
                        }
                    });
                });
                line.append(&field);
                all.push(field);
            }
            fields.append(&line);
            all
        };
        let from = corner("From", 0);
        let to = corner("To", 1);
        let size = paragraph("", &["faint"]);
        fields.append(&size);
        let nothing = note("Nothing is selected. Drag with the Select tool (V), or select the whole build.", false);
        let all = row(6);
        all.append(&action_button(None, "Select all", Some("Ctrl+A"), "select-all"));
        all.append(&action_button(None, "Deselect", Some("Esc"), "deselect"));
        content.append(&section("Area", &[fields.upcast_ref(), nothing.upcast_ref(), all.upcast_ref()]));

        let clipboard = button_grid(
            3,
            &[
                &action_button(Some("copy"), "Copy", Some("Ctrl+C"), "copy"),
                &action_button(Some("scissors"), "Cut", Some("Ctrl+X"), "cut"),
                &action_button(Some("clipboard-paste"), "Paste", Some("Ctrl+V"), "paste"),
                &action_button(Some("move"), "Move", Some("Lift the blocks and put them down elsewhere"), "move"),
                &action_button(Some("copy-plus"), "Duplicate", Some("Ctrl+D"), "duplicate"),
                &action_button(Some("square-stack"), "Stack…", Some("Repeat the selection in a row"), "stack"),
            ],
        );
        content.append(&section("Clipboard", &[clipboard.upcast_ref()]));

        let change = button_grid(
            3,
            &[
                &action_button(Some("rotate-cw"), "Turn", Some("Turn a quarter clockwise (R)"), "turn-cw"),
                &action_button(Some("rotate-ccw"), "Turn", Some("Turn a quarter anticlockwise (Shift+R)"), "turn-ccw"),
                // Lucide names these after the line they flip across, not after the way things go.
                &action_button(Some("flip-horizontal-2"), "Flip", Some("Turn upside down"), "flip-y"),
                &action_button(Some("flip-vertical-2"), "E–W", Some("Mirror east–west (M)"), "flip-x"),
                &action_button(Some("flip-vertical-2"), "N–S", Some("Mirror north–south (Shift+M)"), "flip-z"),
                &action_button(Some("scan"), "Hollow", Some("Remove the blocks that cannot be seen from outside"), "hollow"),
            ],
        );
        let fill_image = icons::image(18);
        let fill = action_button(Some("paint-bucket"), "Fill with", Some("Fill the whole area with the current block"), "fill");
        if let Some(inside) = fill.child().and_downcast::<gtk::Box>() {
            inside.append(&fill_image);
        }
        let erase = action_button(Some("trash-2"), "Clear", Some("Delete"), "clear");
        erase.add_css_class("danger");
        let area = button_grid(2, &[&fill, &erase]);
        let replace = action_button(Some("replace"), "Replace blocks…", None, "replace");
        replace.set_halign(gtk::Align::Start);
        content.append(&section("Change", &[change.upcast_ref(), area.upcast_ref(), replace.upcast_ref()]));

        SelectionTab { root: scrolled(&content), fields, from, to, size, nothing, fill_image }
    }

    fn update(&self, state: &State, bits: u32) {
        if bits & changed::SELECTION != 0 {
            self.fields.set_visible(state.selection.is_some());
            self.nothing.set_visible(state.selection.is_none());
            if let Some(region) = &state.selection {
                for axis in 0..3 {
                    self.from[axis].set_value(region.min[axis] as f64);
                    self.to[axis].set_value(region.max[axis] as f64);
                }
                self.size.set_label(&format!("{} blocks. Arrow keys move the box; Shift+↑/↓ moves it up and down.", region.size_text()));
            }
        }
        if bits & (changed::HOTBAR | changed::ASSETS) != 0 {
            if let (Some(ui), Some(&id)) = (ui(), state.hotbar.get(state.slot)) {
                ui.icons.show(&self.fill_image, id);
            }
        }
    }
}

// ------------------------------------------------------------------ materials

struct MaterialRow {
    root: gtk::Box,
    image: gtk::Image,
    name: gtk::Label,
    count: gtk::Label,
    stacks: gtk::Label,
}

struct MaterialsTab {
    root: gtk::ScrolledWindow,
    only_selection: gtk::CheckButton,
    copy: gtk::Button,
    save: gtk::Button,
    nothing: gtk::Label,
    summary: gtk::Label,
    list: gtk::Box,
    rows: RefCell<Vec<MaterialRow>>,
    materials: RefCell<Vec<Material>>,
    stale: Cell<bool>,
}

impl MaterialsTab {
    fn new() -> MaterialsTab {
        let content = column(16);
        content.add_css_class("panel-content");
        let head = row(6);
        let only_selection = check("Selection only", None);
        only_selection.set_hexpand(true);
        only_selection.connect_toggled(|_| {
            if !syncing() {
                if let Some(ui) = ui() {
                    ui.panel.materials.stale.set(true);
                    ui.panel.materials.refresh_if_stale();
                }
            }
        });
        let copy = small_button(None, "Copy", Some("Copy the list as text"));
        copy.connect_clicked(|_| {
            if let Some(ui) = ui() {
                ui.window.clipboard().set_text(&ui.panel.materials.as_text());
                toast("Material list copied.", ToastKind::Success);
            }
        });
        let save = small_button(None, "CSV…", Some("Save the list as a table for a spreadsheet"));
        save.connect_clicked(|_| {
            let Some(ui) = ui() else { return };
            let name = read(|editor| editor.state.doc.name.clone()).unwrap_or_default();
            let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ')).collect();
            let safe = if safe.trim().is_empty() { "build" } else { safe.trim() };
            files::save_bytes(&format!("{safe}-materials.csv"), ui.panel.materials.as_csv().into_bytes(), |_| {});
        });
        head.append(&only_selection);
        head.append(&copy);
        head.append(&save);
        let nothing = note("No blocks yet. The list of items needed to build this in survival appears here.", false);
        let summary = paragraph("", &["faint"]);
        let list = column(0);
        content.append(&section("Materials", &[head.upcast_ref(), nothing.upcast_ref(), summary.upcast_ref(), list.upcast_ref()]));
        MaterialsTab {
            root: scrolled(&content),
            only_selection,
            copy,
            save,
            nothing,
            summary,
            list,
            rows: RefCell::default(),
            materials: RefCell::default(),
            stale: Cell::new(true),
        }
    }

    fn state_changed(&self, state: &State) {
        self.only_selection.set_sensitive(state.selection.is_some());
        if state.selection.is_none() {
            self.only_selection.set_active(false);
        }
        self.stale.set(true);
        self.refresh_if_stale();
    }

    /// Counts again, but only while the list can be seen.
    fn refresh_if_stale(&self) {
        let Some(ui) = ui() else { return };
        if !self.stale.get() || !ui.panel.shows("materials") {
            return;
        }
        let scoped = self.only_selection.is_active();
        let Ok(editor) = ui.editor.try_borrow() else { return };
        self.stale.set(false);
        let materials = material_list(&editor.world.histogram(if scoped { editor.state.selection } else { None }));
        drop(editor);

        let any = !materials.is_empty();
        self.copy.set_sensitive(any);
        self.save.set_sensitive(any);
        self.nothing.set_visible(!any);
        self.summary.set_visible(any);
        let total: u64 = materials.iter().map(|m| m.count).sum();
        self.summary.set_label(&format!(
            "{} items of {} kinds. Doors, beds and tall plants count once; double slabs count twice.",
            count(total),
            materials.len()
        ));

        let mut rows = self.rows.borrow_mut();
        while rows.len() > materials.len() {
            if let Some(row) = rows.pop() {
                self.list.remove(&row.root);
            }
        }
        while rows.len() < materials.len() {
            let root = row(9);
            root.add_css_class("material");
            let image = icons::image(28);
            let name = label("", &[]);
            name.set_hexpand(true);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let numbers = column(0);
            let count = gtk::Label::builder().xalign(1.0).build();
            count.add_css_class("numeric");
            let stacks = gtk::Label::builder().xalign(1.0).build();
            stacks.add_css_class("faint");
            numbers.set_valign(gtk::Align::Center);
            numbers.append(&count);
            numbers.append(&stacks);
            root.append(&image);
            root.append(&name);
            root.append(&numbers);
            self.list.append(&root);
            rows.push(MaterialRow { root, image, name, count, stacks });
        }
        for (row, material) in rows.iter().zip(&materials) {
            ui.icons.show(&row.image, material.sample);
            row.name.set_label(&material.label);
            row.count.set_label(&count(material.count));
            row.stacks.set_visible(material.count >= 64);
            row.stacks.set_label(&stack_text(material.count));
        }
        *self.materials.borrow_mut() = materials;
    }

    fn as_text(&self) -> String {
        self.materials.borrow().iter().map(|m| format!("{}\t{}\t{}", m.count, m.label, stack_text(m.count))).collect::<Vec<_>>().join("\n")
    }

    fn as_csv(&self) -> String {
        let mut out = String::from("Item,Count,Stacks\n");
        for m in self.materials.borrow().iter() {
            out.push_str(&format!("\"{}\",{},\"{}\"\n", m.label, m.count, stack_text(m.count)));
        }
        out
    }
}

// ------------------------------------------------------------------ view

struct ViewTab {
    root: gtk::ScrolledWindow,
    layers_on: gtk::CheckButton,
    layers_more: gtk::Box,
    layer: gtk::Scale,
    layer_number: gtk::SpinButton,
    single: gtk::CheckButton,
    mirror_x: gtk::CheckButton,
    mirror_z: gtk::CheckButton,
    mirror_more: gtk::Box,
    plane_x: gtk::SpinButton,
    plane_z: gtk::SpinButton,
    centre: gtk::Button,
    grid: gtk::CheckButton,
    grid_height: gtk::SpinButton,
    name: gtk::Entry,
    author: gtk::Entry,
    description: gtk::TextView,
}

fn set_layer(editor: &mut Editor, y: i32) {
    if editor.state.layers.y != y {
        let layers = Layers { y, ..editor.state.layers };
        editor.set_layers(layers);
    }
}

fn change_doc(change: impl FnOnce(&mut Doc)) {
    edit(|editor| {
        let mut doc = editor.state.doc.clone();
        change(&mut doc);
        editor.set_doc(doc);
    });
}

fn field(title: &str, input: &impl IsA<gtk::Widget>) -> gtk::Box {
    let field = column(4);
    field.append(&label(title, &["muted"]));
    field.append(input);
    field
}

impl ViewTab {
    fn new() -> ViewTab {
        let content = column(16);
        content.add_css_class("panel-content");

        // Layers.
        let layers_on = check("Show only part of the height", None);
        layers_on.connect_toggled(|button| {
            let on = button.is_active();
            edit(|editor| {
                let mut layers = editor.state.layers;
                if on && !layers.enabled {
                    // Start at a height where there is something to see.
                    let (lowest, highest) = editor.world.bounds().map_or((0, 0), |b| (b.min[1], b.max[1]));
                    layers.y = layers.y.clamp(lowest, highest);
                }
                layers.enabled = on;
                editor.set_layers(layers);
            });
        });
        let layers_more = column(7);
        let layer_line = row(8);
        let layer = gtk::Scale::with_range(gtk::Orientation::Horizontal, -1.0, 1.0, 1.0);
        layer.set_hexpand(true);
        layer.set_draw_value(false);
        layer.set_focusable(false);
        layer.connect_value_changed(|scale| {
            let y = scale.value().round() as i32;
            edit(|editor| set_layer(editor, y));
        });
        let layer_number = number_field(-FAR, FAR, "Layer");
        layer_number.connect_value_changed(|field| {
            let y = field.value_as_int();
            edit(|editor| set_layer(editor, y));
        });
        layer_line.append(&layer);
        layer_line.append(&layer_number);
        let single = check("Just this one layer", None);
        single.connect_toggled(|button| {
            let single = button.is_active();
            edit(|editor| editor.set_layers(Layers { single, ..editor.state.layers }));
        });
        layers_more.append(&layer_line);
        layers_more.append(&single);
        layers_more.append(&paragraph("Page Up and Page Down step through the layers. The tools change only the layers that are shown.", &["faint"]));
        content.append(&section("Layers", &[layers_on.upcast_ref(), layers_more.upcast_ref()]));

        // Mirror.
        let mirror_line = row(16);
        let mirror_x = check("East–west", Some("What you build on one side also appears on the other side, east to west"));
        mirror_x.connect_toggled(|button| {
            let x = button.is_active();
            edit(|editor| editor.set_mirror(Mirror { x, ..editor.state.mirror }));
        });
        let mirror_z = check("North–south", Some("What you build on one side also appears on the other side, north to south"));
        mirror_z.connect_toggled(|button| {
            let z = button.is_active();
            edit(|editor| editor.set_mirror(Mirror { z, ..editor.state.mirror }));
        });
        mirror_line.append(&mirror_x);
        mirror_line.append(&mirror_z);
        let half_field = |tooltip: &str| {
            let field = gtk::SpinButton::with_range(-FAR as f64, FAR as f64, 0.5);
            field.set_digits(1);
            field.set_numeric(true);
            field.set_width_chars(5);
            field.set_tooltip_text(Some(tooltip));
            field.add_css_class("number");
            field
        };
        let halves = |value: f64| (value * 2.0).round() / 2.0;
        let plane_x = half_field("Where the east–west mirror stands");
        plane_x.connect_value_changed(move |field| {
            let px = halves(field.value());
            edit(|editor| editor.set_mirror(Mirror { px, ..editor.state.mirror }));
        });
        let plane_z = half_field("Where the north–south mirror stands");
        plane_z.connect_value_changed(move |field| {
            let pz = halves(field.value());
            edit(|editor| editor.set_mirror(Mirror { pz, ..editor.state.mirror }));
        });
        let planes = row(8);
        planes.append(&label("Plane at x", &["muted"]));
        planes.append(&plane_x);
        planes.append(&label("z", &["muted"]));
        planes.append(&plane_z);
        let centre = small_button(None, "Centre on the build or selection", None);
        centre.set_halign(gtk::Align::Start);
        centre.connect_clicked(|_| act(|editor| editor.center_mirror()));
        let mirror_more = column(7);
        mirror_more.append(&planes);
        mirror_more.append(&centre);
        mirror_more.append(&paragraph("Whole numbers put the plane between blocks, halves through the middle of a block.", &["faint"]));
        content.append(&section("Mirror", &[mirror_line.upcast_ref(), mirror_more.upcast_ref()]));

        // Camera.
        let look = |text: &str, tooltip: Option<&str>, yaw: f64, pitch: f64| {
            let button = small_button(None, text, tooltip);
            button.connect_clicked(move |_| act(|editor| editor.view.set_view(yaw, pitch)));
            button
        };
        let camera = button_grid(
            3,
            &[
                &action_button(None, "Frame", Some("F"), "frame"),
                &look("Angled", None, PI * 0.25, 0.55),
                &look("Top", None, 0.0, 1.55),
                &look("South", Some("Look at the build from the south"), 0.0, 0.12),
                &look("East", Some("Look at the build from the east"), PI / 2.0, 0.12),
                &look("North", Some("Look at the build from the north"), PI, 0.12),
            ],
        );
        let camera_help = paragraph(
            "Right-drag turns the view, middle-drag or Shift+right-drag slides it, the wheel zooms. W A S D move, Q and E go down and up.",
            &["faint"],
        );
        content.append(&section("Camera", &[camera.upcast_ref(), camera_help.upcast_ref()]));

        // Grid.
        let grid = check("Show the grid", None);
        grid.set_hexpand(true);
        grid.connect_toggled(|button| {
            let on = button.is_active();
            edit(|editor| editor.set_grid_visible(on));
        });
        let grid_height = number_field(-FAR, FAR, "Grid height");
        grid_height.connect_value_changed(|field| {
            let y = field.value_as_int();
            edit(|editor| editor.set_grid_y(y));
        });
        let grid_line = row(8);
        grid_line.append(&grid);
        grid_line.append(&label("Height", &["muted"]));
        grid_line.append(&grid_height);
        let grid_help = paragraph("The first blocks are placed on the grid. The red line runs east, the blue line south.", &["faint"]);
        content.append(&section("Grid", &[grid_line.upcast_ref(), grid_help.upcast_ref()]));

        // What is known about the build besides its blocks.
        let name = gtk::Entry::new();
        name.connect_changed(|entry| {
            let text = entry.text().to_string();
            change_doc(|doc| doc.name = text);
        });
        let author = gtk::Entry::builder().placeholder_text("Shown in Litematica and Axiom").build();
        author.connect_changed(|entry| {
            let text = entry.text().to_string();
            change_doc(|doc| doc.author = text);
        });
        let description = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).accepts_tab(false).height_request(52).build();
        description.add_css_class("text-field");
        description.buffer().connect_changed(|buffer| {
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
            change_doc(|doc| doc.description = text);
        });
        let kept =
            paragraph(&format!("Blocks and models are those of Minecraft {}. The build is saved on this computer as you work.", data_version_id()), &["faint"]);
        content.append(&section(
            "Build details",
            &[field("Name", &name).upcast_ref(), field("Author", &author).upcast_ref(), field("Description", &description).upcast_ref(), kept.upcast_ref()],
        ));

        ViewTab {
            root: scrolled(&content),
            layers_on,
            layers_more,
            layer,
            layer_number,
            single,
            mirror_x,
            mirror_z,
            mirror_more,
            plane_x,
            plane_z,
            centre,
            grid,
            grid_height,
            name,
            author,
            description,
        }
    }

    fn update(&self, state: &State, bits: u32) {
        if bits & (changed::LAYERS | changed::STATS) != 0 {
            let layers = &state.layers;
            self.layers_on.set_active(layers.enabled);
            self.layers_more.set_visible(layers.enabled);
            if layers.enabled {
                let (lowest, highest) = read(|editor| editor.world.bounds()).flatten().map_or((0, 0), |b| (b.min[1], b.max[1]));
                // Stepping beyond the build with the keys stretches the slider along.
                self.layer.set_range((lowest - 1).min(layers.y) as f64, (highest + 1).max(layers.y) as f64);
                self.layer.set_value(layers.y as f64);
                self.layer_number.set_value(layers.y as f64);
                self.single.set_active(layers.single);
            }
        }
        if bits & changed::MIRROR != 0 {
            let mirror = &state.mirror;
            self.mirror_x.set_active(mirror.x);
            self.mirror_z.set_active(mirror.z);
            self.mirror_more.set_visible(mirror.x || mirror.z);
            self.plane_x.set_value(mirror.px);
            self.plane_z.set_value(mirror.pz);
        }
        if bits & changed::STATS != 0 {
            self.centre.set_sensitive(state.stats.size.is_some());
        }
        if bits & changed::GRID != 0 {
            self.grid.set_active(state.grid_visible);
            self.grid_height.set_value(state.grid_y as f64);
        }
        if bits & changed::DOC != 0 {
            for (entry, text) in [(&self.name, &state.doc.name), (&self.author, &state.doc.author)] {
                if entry.text() != *text {
                    entry.set_text(text);
                }
            }
            let buffer = self.description.buffer();
            if buffer.text(&buffer.start_iter(), &buffer.end_iter(), false) != state.doc.description {
                buffer.set_text(&state.doc.description);
            }
        }
    }
}
