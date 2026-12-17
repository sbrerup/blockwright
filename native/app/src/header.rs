//! The header bar: the menus, the build's name, undo and redo, the game version and Export.
//! Also every action the menus and buttons can ask for.

use std::collections::HashMap;

use adw::prelude::*;
use blockwright_core::blocks::{data_version_id, target_versions};
use blockwright_core::editor::state::{changed, DialogId, Doc, Layers, Mirror, State};
use blockwright_core::editor::{ImportMode, Transform};
use gtk::gio;

use crate::ui::{act, edit, read, ui};
use crate::{dialogs, files, APP_ID};

pub struct Header {
    pub bar: adw::HeaderBar,
    actions: HashMap<&'static str, gio::SimpleAction>,
    /// The menu section with Undo and Redo, whose texts say what would be undone.
    history: gio::Menu,
    name: gtk::Entry,
    undo: gtk::Button,
    redo: gtk::Button,
    target: gtk::DropDown,
    /// What gives way first when the window gets narrow.
    target_label: gtk::Label,
}

/// A menu entry with the key that does the same shown beside it. The keys themselves are the
/// editor's business (see `ui.rs`): registered as accelerators they would also fire while
/// text is being typed.
fn entry(label: &str, action: &str, key: Option<&str>) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), Some(&format!("win.{action}")));
    if let Some(key) = key {
        item.set_attribute_value("accel", Some(&key.to_variant()));
    }
    item
}

fn section(menu: &gio::Menu, entries: &[(&str, &str, Option<&str>)]) -> gio::Menu {
    let section = gio::Menu::new();
    for (label, action, key) in entries {
        section.append_item(&entry(label, action, *key));
    }
    menu.append_section(None, &section);
    section
}

fn menus() -> (gio::Menu, gio::Menu) {
    let bar = gio::Menu::new();

    let file = gio::Menu::new();
    section(&file, &[("New build…", "new", None), ("Open a schematic…", "open", Some("<Control>o")), ("Insert a schematic into this build…", "insert", None)]);
    section(&file, &[("Export…", "export", Some("<Control>e"))]);
    section(&file, &[("Quit", "quit", Some("<Control>q"))]);
    bar.append_submenu(Some("File"), &file);

    let edit = gio::Menu::new();
    let history = section(&edit, &[("Undo", "undo", Some("<Control>z")), ("Redo", "redo", Some("<Control>y"))]);
    section(
        &edit,
        &[
            ("Cut", "cut", Some("<Control>x")),
            ("Copy", "copy", Some("<Control>c")),
            ("Paste", "paste", Some("<Control>v")),
            ("Duplicate", "duplicate", Some("<Control>d")),
            ("Clear the selected area", "clear", Some("Delete")),
        ],
    );
    section(&edit, &[("Replace blocks…", "replace", None)]);
    bar.append_submenu(Some("Edit"), &edit);

    let select = gio::Menu::new();
    section(&select, &[("Select everything", "select-all", Some("<Control>a")), ("Deselect", "deselect", Some("Escape"))]);
    section(
        &select,
        &[
            ("Move", "move", None),
            ("Turn clockwise", "turn-cw", Some("r")),
            ("Turn anticlockwise", "turn-ccw", Some("<Shift>r")),
            ("Mirror east–west", "flip-x", Some("m")),
            ("Mirror north–south", "flip-z", Some("<Shift>m")),
            ("Turn upside down", "flip-y", None),
        ],
    );
    section(&select, &[("Fill with the current block", "fill", None), ("Hollow out", "hollow", None), ("Stack…", "stack", None)]);
    bar.append_submenu(Some("Select"), &select);

    let view = gio::Menu::new();
    section(&view, &[("Frame the build", "frame", Some("f"))]);
    section(
        &view,
        &[
            ("Grid", "grid", None),
            ("Show only part of the height", "layers", Some("Page_Up")),
            ("Mirror east–west while building", "mirror-x", None),
            ("Mirror north–south while building", "mirror-z", None),
        ],
    );
    section(&view, &[("Side panel", "side-panel", None)]);
    bar.append_submenu(Some("View"), &view);

    let help = gio::Menu::new();
    section(&help, &[("Keyboard and mouse", "shortcuts", Some("question")), ("About Blockwright", "about", None)]);
    bar.append_submenu(Some("Help"), &help);
    (bar, history)
}

/// The names of the game versions as the lists show them.
pub fn target_names() -> Vec<String> {
    target_versions().iter().map(|t| if t.id == data_version_id() { format!("{} (latest)", t.id) } else { t.id.clone() }).collect()
}

/// A list to choose the game version from, which tells the editor about the choice.
pub fn target_list() -> gtk::DropDown {
    let names = target_names();
    let list = gtk::DropDown::from_strings(&names.iter().map(String::as_str).collect::<Vec<_>>());
    list.set_focus_on_click(false);
    list.connect_selected_notify(|list| {
        if let Some(target) = target_versions().get(list.selected() as usize) {
            edit(|editor| {
                if editor.state.target != target.id {
                    editor.set_target(&target.id);
                }
            });
        }
    });
    list
}

pub fn target_index(id: &str) -> u32 {
    target_versions().iter().position(|t| t.id == id).unwrap_or(0) as u32
}

impl Header {
    pub fn new() -> Header {
        let bar = adw::HeaderBar::new();
        let (model, history) = menus();
        bar.pack_start(&gtk::Image::builder().icon_name(APP_ID).pixel_size(24).margin_start(4).margin_end(2).build());
        bar.pack_start(&gtk::PopoverMenuBar::from_model(Some(&model)));

        let name = gtk::Entry::builder().width_chars(24).max_width_chars(40).tooltip_text("Name of the build").build();
        name.add_css_class("build-name");
        gtk::prelude::EntryExt::set_alignment(&name, 0.5);
        name.connect_changed(|name| {
            let text = name.text().to_string();
            edit(|editor| {
                let doc = Doc { name: text, ..editor.state.doc.clone() };
                editor.set_doc(doc);
            });
        });
        name.connect_activate(|_| {
            if let Some(ui) = ui() {
                ui.area.grab_focus();
            }
        });
        bar.set_title_widget(Some(&name));

        let undo = crate::widgets::icon_button("lucide-undo-2-symbolic", "Undo (Ctrl+Z)");
        undo.set_action_name(Some("win.undo"));
        let redo = crate::widgets::icon_button("lucide-redo-2-symbolic", "Redo (Ctrl+Y)");
        redo.set_action_name(Some("win.redo"));
        let target = target_list();
        target.set_tooltip_text(Some("The game version the build is exported for. Blocks that version does not have are marked in the palette."));
        let target_label = crate::widgets::label("For Minecraft", &["faint"]);
        let export = gtk::Button::builder()
            .child(&adw::ButtonContent::builder().icon_name("lucide-download-symbolic").label("Export").build())
            .tooltip_text("Export for Litematica, Axiom, WorldEdit or structure blocks (Ctrl+E)")
            .action_name("win.export")
            .focus_on_click(false)
            .build();
        export.add_css_class("suggested-action");
        let side = gtk::ToggleButton::builder()
            .icon_name("lucide-panel-right-symbolic")
            .tooltip_text("Show or hide the side panel")
            .action_name("win.side-panel")
            .focus_on_click(false)
            .build();

        bar.pack_end(&side);
        bar.pack_end(&export);
        bar.pack_end(&target);
        bar.pack_end(&target_label);
        bar.pack_end(&redo);
        bar.pack_end(&undo);

        Header { bar, actions: actions(), history, name, undo, redo, target, target_label }
    }

    /// Makes the actions known to the window, so menus and buttons find them.
    pub fn add_actions(&self, window: &adw::ApplicationWindow) {
        for action in self.actions.values() {
            window.add_action(action);
        }
        if let Some(app) = window.application() {
            app.set_accels_for_action("win.quit", &["<Control>q"]);
        }
    }

    /// What to leave out of a narrow window.
    pub fn when_narrow(&self, breakpoint: &adw::Breakpoint) {
        breakpoint.add_setter(&self.target_label, "visible", Some(&false.to_value()));
        breakpoint.add_setter(&self.name, "width-chars", Some(&10i32.to_value()));
    }

    /// Undo and redo are in the Edit menu and on the keyboard as well.
    pub fn when_tight(&self, breakpoint: &adw::Breakpoint) {
        self.when_narrow(breakpoint);
        breakpoint.add_setter(&self.undo, "visible", Some(&false.to_value()));
        breakpoint.add_setter(&self.redo, "visible", Some(&false.to_value()));
    }

    fn enable(&self, names: &[&str], enabled: bool) {
        for name in names {
            self.actions[name].set_enabled(enabled);
        }
    }

    fn check(&self, name: &str, on: bool) {
        self.actions[name].set_state(&on.to_variant());
    }

    pub fn side_panel_changed(&self, shown: bool) {
        self.check("side-panel", shown);
    }

    pub fn update(&self, state: &State, bits: u32) {
        if bits & changed::DOC != 0 && self.name.text() != state.doc.name {
            self.name.set_text(&state.doc.name);
        }
        if bits & changed::TARGET != 0 {
            self.target.set_selected(target_index(&state.target));
        }
        if bits & changed::HISTORY != 0 {
            let history = &state.history;
            let text = |verb: &str, label: &Option<String>| match label {
                Some(label) => format!("{verb} {}", label.to_lowercase()),
                None => verb.to_string(),
            };
            let (undo, redo) = (text("Undo", &history.undo_label), text("Redo", &history.redo_label));
            self.undo.set_tooltip_text(Some(&format!("{undo} (Ctrl+Z)")));
            self.redo.set_tooltip_text(Some(&format!("{redo} (Ctrl+Y)")));
            self.history.remove_all();
            self.history.append_item(&entry(&undo, "undo", Some("<Control>z")));
            self.history.append_item(&entry(&redo, "redo", Some("<Control>y")));
            self.enable(&["undo"], history.can_undo);
            self.enable(&["redo"], history.can_redo);
        }
        if bits & changed::STATS != 0 {
            self.enable(&["export", "replace", "select-all"], state.stats.blocks > 0);
        }
        if bits & changed::SELECTION != 0 {
            self.enable(
                &["cut", "copy", "duplicate", "clear", "deselect", "move", "turn-cw", "turn-ccw", "flip-x", "flip-y", "flip-z", "fill", "hollow", "stack"],
                state.selection.is_some(),
            );
        }
        if bits & changed::CLIPBOARD != 0 {
            self.enable(&["paste"], state.has_clipboard);
        }
        if bits & changed::GRID != 0 {
            self.check("grid", state.grid_visible);
        }
        if bits & changed::LAYERS != 0 {
            self.check("layers", state.layers.enabled);
        }
        if bits & changed::MIRROR != 0 {
            self.check("mirror-x", state.mirror.x);
            self.check("mirror-z", state.mirror.z);
        }
    }
}

fn actions() -> HashMap<&'static str, gio::SimpleAction> {
    let mut all: HashMap<&'static str, gio::SimpleAction> = HashMap::new();
    let mut plain = |name: &'static str, run: fn()| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| run());
        all.insert(name, action);
    };
    plain("new", || {
        // An empty build has nothing to lose, so there is nothing to ask.
        if read(|editor| editor.world.count() > 0).unwrap_or(false) {
            dialogs::open(DialogId::New);
        } else {
            edit(|editor| editor.new_document());
        }
    });
    plain("open", || files::choose_file(None));
    plain("insert", || files::choose_file(Some(ImportMode::Insert)));
    plain("export", || dialogs::open(DialogId::Export));
    plain("quit", || {
        if let Some(ui) = ui() {
            ui.window.close();
        }
    });
    plain("undo", || act(|e| e.undo()));
    plain("redo", || act(|e| e.redo()));
    plain("cut", || act(|e| e.cut()));
    plain("copy", || act(|e| e.copy()));
    plain("paste", || act(|e| e.paste()));
    plain("duplicate", || act(|e| e.duplicate_selection()));
    plain("clear", || act(|e| e.delete_selection()));
    plain("replace", || dialogs::open(DialogId::Replace));
    plain("select-all", || act(|e| e.select_all()));
    plain("deselect", || act(|e| e.set_selection(None)));
    plain("move", || act(|e| e.move_selection()));
    plain("turn-cw", || act(|e| e.transform_selection(Transform::Clockwise)));
    plain("turn-ccw", || act(|e| e.transform_selection(Transform::CounterClockwise)));
    plain("flip-x", || act(|e| e.transform_selection(Transform::FlipX)));
    plain("flip-z", || act(|e| e.transform_selection(Transform::FlipZ)));
    plain("flip-y", || act(|e| e.transform_selection(Transform::FlipY)));
    plain("fill", || act(|e| e.fill_selection()));
    plain("hollow", || act(|e| e.hollow_selection()));
    plain("stack", || dialogs::open(DialogId::Stack));
    plain("frame", || act(|e| e.focus()));
    plain("shortcuts", || dialogs::open(DialogId::Shortcuts));
    plain("about", || dialogs::open(DialogId::About));
    plain("fetch-textures", files::download_assets);

    let mut toggle = |name: &'static str, run: fn()| {
        let action = gio::SimpleAction::new_stateful(name, None, &false.to_variant());
        // The state follows the editor (see `update`), so a click only asks for the change.
        action.connect_activate(move |_, _| run());
        all.insert(name, action);
    };
    toggle("grid", || act(|e| e.set_grid_visible(!e.state.grid_visible)));
    toggle("layers", || act(|e| e.set_layers(Layers { enabled: !e.state.layers.enabled, ..e.state.layers })));
    toggle("mirror-x", || act(|e| e.set_mirror(Mirror { x: !e.state.mirror.x, ..e.state.mirror })));
    toggle("mirror-z", || act(|e| e.set_mirror(Mirror { z: !e.state.mirror.z, ..e.state.mirror })));
    toggle("side-panel", || {
        if let Some(ui) = ui() {
            ui.show_side_panel(!ui.side_panel_shown());
        }
    });
    all
}
