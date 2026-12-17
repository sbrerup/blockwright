//! The dialogs: Export, Replace, Stack, the questions before a build is thrown away, the list
//! of keys, and About.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use blockwright_core::blocks::{blocks_text, data_version_id, display_name, state_of};
use blockwright_core::catalog::{search_blocks, Category};
use blockwright_core::editor::state::{DialogId, Doc, ToastKind};
use blockwright_core::editor::{Editor, ImportMode};
use blockwright_core::formats::{Format, SpongeVersion, FORMATS};
use gtk::glib;

use crate::ui::{edit, read, toast, ui};
use crate::widgets::{check, column, count, label, note, number_field, paragraph, row, Seg};
use crate::{files, header, icons, APP_ID};

pub fn open(dialog: DialogId) {
    let Some(ui) = ui() else { return };
    // One at a time: a second press of the keys must not pile them up.
    if ui.window.visible_dialog().is_some() {
        return;
    }
    match dialog {
        DialogId::Export => {
            if read(|editor| editor.world.count() > 0).unwrap_or(false) {
                export();
            }
        }
        DialogId::Replace => replace(),
        DialogId::Stack => stack(),
        DialogId::New => new_build(),
        DialogId::Import => import(),
        DialogId::Shortcuts => shortcuts(),
        DialogId::About => about(),
    }
}

/// A dialog with a title, content that scrolls when it has to, and buttons at the bottom.
fn dialog(title: &str, width: i32, content: &gtk::Box, buttons: &[&gtk::Button]) -> adw::Dialog {
    content.add_css_class("dialog-content");
    let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).child(content).build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&scroller));
    if !buttons.is_empty() {
        let bar = row(8);
        bar.add_css_class("dialog-buttons");
        bar.set_halign(gtk::Align::End);
        for button in buttons {
            bar.append(*button);
        }
        view.add_bottom_bar(&bar);
    }
    adw::Dialog::builder().title(title).content_width(width).child(&view).build()
}

fn button(text: &str) -> gtk::Button {
    gtk::Button::builder().label(text).use_underline(false).build()
}

fn suggested(text: &str) -> gtk::Button {
    let button = button(text);
    button.add_css_class("suggested-action");
    button
}

fn closes(button: &gtk::Button, dialog: &adw::Dialog) {
    let dialog = dialog.downgrade();
    button.connect_clicked(move |_| {
        if let Some(dialog) = dialog.upgrade() {
            dialog.close();
        }
    });
}

fn field(title: &str, input: &impl IsA<gtk::Widget>) -> gtk::Box {
    let field = column(4);
    field.append(&label(title, &["muted"]));
    field.append(input);
    field
}

// ------------------------------------------------------------------ export

/// Where a file of the format goes, as Pango markup.
fn where_to_put_it(format: Format) -> &'static str {
    match format {
        Format::Litematic => {
            "Put the file in the <tt>schematics</tt> folder of your Minecraft folder. In the game, open Litematica (<tt>M</tt>), choose <b>Load Schematics</b> and pick it."
        }
        Format::Axiom => {
            "Put the file in <tt>config/axiom/blueprints</tt> in your Minecraft folder. It then shows up in Axiom’s blueprint browser, with a picture of the build."
        }
        Format::Sponge => {
            "Put the file in WorldEdit’s <tt>schematics</tt> folder (<tt>plugins/WorldEdit/schematics</tt> on a server, <tt>config/worldedit/schematics</tt> with the mod) and load it with <tt>//schem load</tt> followed by its name."
        }
        Format::Structure => {
            "Put the file in <tt>generated/minecraft/structures</tt> inside the world’s folder and load it with a structure block, or use it in a data pack. A structure block loads at most 48 × 48 × 48 blocks."
        }
    }
}

struct ExportForm {
    format: Cell<Format>,
    only_selection: gtk::CheckButton,
    sponge_line: gtk::Box,
    info: gtk::Label,
    missing: gtk::Label,
    too_big: gtk::Label,
    place: gtk::Label,
    save: gtk::Button,
}

impl ExportForm {
    /// Brings the texts in line with the choices.
    fn refresh(&self) {
        let format = self.format.get();
        let scoped = self.only_selection.is_active();
        self.sponge_line.set_visible(format == Format::Sponge);
        self.place.set_markup(where_to_put_it(format));
        self.save.set_label(&format!("Save {} file…", format.extension()));
        read(|editor| {
            let region = if scoped { editor.state.selection } else { editor.world.bounds() };
            let histogram = editor.world.histogram(if scoped { region } else { None });
            let total: u64 = histogram.values().sum();
            let mut names: Vec<&str> = histogram.keys().map(|&id| state_of(id).name.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            self.save.set_sensitive(total > 0);
            let size = region.map(|region| region.size()).unwrap_or_default();
            self.info.set_label(&if total > 0 {
                format!(
                    "{} of {} {}, {} × {} × {} (east–west × height × north–south). Empty space around the blocks is left out.",
                    blocks_text(total),
                    names.len(),
                    if names.len() == 1 { "kind" } else { "kinds" },
                    size[0],
                    size[1],
                    size[2]
                )
            } else {
                "There are no blocks to export.".to_string()
            });
            self.too_big.set_visible(format == Format::Structure && size.iter().any(|&n| n > 48));

            let missing = editor.missing_in_target(scoped);
            self.missing.set_visible(!missing.is_empty());
            let listed: Vec<String> = missing.iter().take(8).map(|(block, n)| format!("{} ({})", display_name(block), count(*n))).collect();
            self.missing.set_label(&format!(
                "{} block {} not exist in Minecraft {}: {}{}. The game replaces blocks it does not know with air, or refuses the file. Replace them, or choose a newer version.",
                missing.len(),
                if missing.len() == 1 { "type does" } else { "types do" },
                editor.state.target,
                listed.join(", "),
                if missing.len() > 8 { format!(" and {} more", missing.len() - 8) } else { String::new() }
            ));
        });
    }
}

fn export() {
    let Some(ui) = ui() else { return };
    let (doc, target, has_selection) =
        read(|editor| (editor.state.doc.clone(), editor.state.target.clone(), editor.state.selection.is_some())).unwrap_or_default();
    let (format, old_sponge) = {
        let prefs = ui.prefs.borrow();
        (prefs.export_format, prefs.old_sponge)
    };

    let content = column(14);
    let cards = gtk::Grid::builder().row_spacing(8).column_spacing(8).column_homogeneous(true).build();
    let mut card_buttons: Vec<gtk::ToggleButton> = Vec::new();
    for (i, info) in FORMATS.iter().enumerate() {
        let text = column(2);
        text.append(&label(info.label, &["strong"]));
        text.append(&label(info.extension, &["block-id"]));
        text.append(&paragraph(info.description, &["muted", "small-text"]));
        let card = gtk::ToggleButton::builder().child(&text).hexpand(true).build();
        card.add_css_class("format-card");
        card.set_group(card_buttons.first());
        cards.attach(&card, i as i32 % 2, i as i32 / 2, 1, 1);
        card_buttons.push(card);
    }
    content.append(&cards);

    let change_doc = |change: fn(&mut Doc, String)| {
        move |entry: &gtk::Entry| {
            let text = entry.text().to_string();
            edit(|editor| {
                let mut doc = editor.state.doc.clone();
                change(&mut doc, text);
                editor.set_doc(doc);
            });
        }
    };
    let name = gtk::Entry::builder().text(&doc.name).hexpand(true).build();
    name.connect_changed(change_doc(|doc, text| doc.name = text));
    let author = gtk::Entry::builder().text(&doc.author).hexpand(true).build();
    author.connect_changed(change_doc(|doc, text| doc.author = text));
    let version = header::target_list();
    version.set_selected(header::target_index(&target));
    let details = row(10);
    details.append(&field("Name", &name));
    details.append(&field("Author", &author));
    details.append(&field("For Minecraft", &version));
    content.append(&details);

    let only_selection = check("Only the selected area", None);
    only_selection.set_sensitive(has_selection);
    only_selection.set_hexpand(true);
    let sponge_line = row(8);
    sponge_line.append(&label("File version", &["muted"]));
    let sponge = Seg::new(&["3", "2"], |i| {
        if let Some(ui) = crate::ui::ui() {
            ui.prefs.borrow_mut().old_sponge = i == 1;
        }
    });
    sponge.tooltips(&["WorldEdit 7.3 and FastAsyncWorldEdit 2.9 or newer", "Older WorldEdit, and most other tools"]);
    sponge.set(old_sponge as usize);
    sponge_line.append(&sponge.root);
    let choices = row(8);
    choices.append(&only_selection);
    choices.append(&sponge_line);
    content.append(&choices);

    let info = paragraph("", &["muted"]);
    let missing = note("", true);
    let too_big = note("This build is larger than 48 blocks on a side, which is more than a structure block loads at once.", true);
    let place = note("", false);
    for text in [&info, &missing, &too_big, &place] {
        content.append(text);
    }

    let cancel = button("Cancel");
    let save = suggested("Save");
    let dialog = dialog("Export", 660, &content, &[&cancel, &save]);
    closes(&cancel, &dialog);

    let form = Rc::new(ExportForm {
        format: Cell::new(format),
        only_selection: only_selection.clone(),
        sponge_line,
        info,
        missing,
        too_big,
        place,
        save: save.clone(),
    });
    for (card, info) in card_buttons.iter().zip(&FORMATS) {
        card.set_active(info.format == format);
        let form = form.clone();
        card.connect_toggled(move |card| {
            if card.is_active() {
                form.format.set(info.format);
                form.refresh();
            }
        });
    }
    only_selection.connect_toggled({
        let form = form.clone();
        move |_| form.refresh()
    });
    version.connect_selected_notify({
        let form = form.clone();
        move |_| form.refresh()
    });
    form.refresh();

    save.connect_clicked({
        let (form, dialog) = (form.clone(), dialog.downgrade());
        move |_| {
            let Some(ui) = crate::ui::ui() else { return };
            let format = form.format.get();
            let sponge = {
                let mut prefs = ui.prefs.borrow_mut();
                prefs.export_format = format;
                prefs.save();
                if prefs.old_sponge {
                    SpongeVersion::V2
                } else {
                    SpongeVersion::V3
                }
            };
            let scoped = form.only_selection.is_active();
            match edit(|editor| editor.build_export(format, scoped, sponge)) {
                Some(Ok(export)) => {
                    let dialog = dialog.clone();
                    files::save_bytes(&export.file_name, export.bytes, move |_| {
                        if let Some(dialog) = dialog.upgrade() {
                            dialog.close();
                        }
                    });
                }
                Some(Err(message)) => toast(&message, ToastKind::Error),
                None => {}
            }
        }
    });
    dialog.present(Some(&ui.window));
    save.grab_focus();
}

// ------------------------------------------------------------------ choosing a block

/// A button that shows a block and opens a list to choose another from.
struct BlockChooser {
    root: gtk::MenuButton,
    image: gtk::Image,
    text: gtk::Label,
    value: RefCell<String>,
    /// The blocks on offer, the first ones first; `None` for every block there is.
    offered: RefCell<Option<Vec<String>>>,
    allow_air: bool,
    list: gtk::ListBox,
    shown: RefCell<Vec<String>>,
    search: gtk::SearchEntry,
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

const AIR: &str = "air";

fn block_title(block: &str) -> String {
    if block == AIR {
        "Air (remove)".to_string()
    } else {
        display_name(block)
    }
}

impl BlockChooser {
    fn new(allow_air: bool) -> Rc<BlockChooser> {
        let image = icons::image(26);
        let text = label("", &[]);
        text.set_hexpand(true);
        text.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let content = row(8);
        content.append(&image);
        content.append(&text);
        let search = gtk::SearchEntry::builder().placeholder_text("Search blocks").build();
        search.set_search_delay(30);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).build();
        list.add_css_class("block-list");
        let inside = column(6);
        inside.append(&search);
        inside.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).min_content_height(260).child(&list).build());
        let popover = gtk::Popover::builder().child(&inside).width_request(290).build();
        let root = gtk::MenuButton::builder().child(&content).popover(&popover).hexpand(true).always_show_arrow(true).build();

        let chooser = Rc::new(BlockChooser {
            root,
            image,
            text,
            value: RefCell::default(),
            offered: RefCell::default(),
            allow_air,
            list,
            shown: RefCell::default(),
            search,
            changed: RefCell::default(),
        });
        let weak = Rc::downgrade(&chooser);
        popover.connect_show({
            let weak = weak.clone();
            move |_| {
                if let Some(chooser) = weak.upgrade() {
                    chooser.search.set_text("");
                    chooser.fill();
                    chooser.search.grab_focus();
                }
            }
        });
        chooser.search.connect_search_changed({
            let weak = weak.clone();
            move |_| {
                if let Some(chooser) = weak.upgrade() {
                    chooser.fill();
                }
            }
        });
        chooser.search.connect_activate({
            let weak = weak.clone();
            move |_| {
                if let Some(chooser) = weak.upgrade() {
                    chooser.choose(chooser.list.selected_row().map_or(0, |row| row.index()));
                }
            }
        });
        chooser.list.connect_row_activated(move |_, row| {
            if let Some(chooser) = weak.upgrade() {
                chooser.choose(row.index());
            }
        });
        chooser.set("");
        chooser
    }

    fn set(&self, block: &str) {
        *self.value.borrow_mut() = block.to_string();
        self.image.set_visible(!block.is_empty() && block != AIR);
        if !block.is_empty() {
            if let Some(ui) = ui() {
                ui.icons.show_block(&self.image, block);
            }
        }
        self.text.set_label(&if block.is_empty() { "Choose a block".to_string() } else { block_title(block) });
        if let Some(changed) = &*self.changed.borrow() {
            changed();
        }
    }

    fn value(&self) -> String {
        self.value.borrow().clone()
    }

    fn choose(&self, index: i32) {
        let block = usize::try_from(index).ok().and_then(|i| self.shown.borrow().get(i).cloned());
        if let Some(block) = block {
            self.set(&block);
            self.root.popdown();
        }
    }

    fn fill(&self) {
        let query = self.search.text().trim().to_lowercase();
        let mut found: Vec<String> = match &*self.offered.borrow() {
            Some(offered) if query.is_empty() => offered.clone(),
            Some(offered) => search_blocks(&query, Category::All).into_iter().filter(|b| offered.contains(&b.name)).map(|b| b.name.clone()).collect(),
            None => search_blocks(&query, Category::All).into_iter().map(|b| b.name.clone()).collect(),
        };
        found.truncate(60);
        if self.allow_air && "air nothing remove".contains(&query) {
            found.insert(0, AIR.to_string());
        }
        self.list.remove_all();
        for block in &found {
            let line = row(8);
            let image = icons::image(24);
            if block != AIR {
                if let Some(ui) = ui() {
                    ui.icons.show_block(&image, block);
                }
            }
            line.append(&image);
            line.append(&label(&block_title(block), &[]));
            self.list.append(&line);
        }
        self.list.select_row(self.list.row_at_index(0).as_ref());
        *self.shown.borrow_mut() = found;
    }
}

// ------------------------------------------------------------------ replace

/// How many blocks there are of each kind, the most used first.
fn blocks_used(editor: &Editor, scoped: bool) -> Vec<(String, u64)> {
    let mut counts: HashMap<&str, u64> = HashMap::new();
    for (id, n) in editor.world.histogram(if scoped { editor.state.selection } else { None }) {
        *counts.entry(&state_of(id).block).or_default() += n;
    }
    let mut used: Vec<(String, u64)> = counts.into_iter().map(|(block, n)| (block.to_string(), n)).collect();
    used.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    used
}

fn replace() {
    let Some(ui) = ui() else { return };
    let (current, hovered, has_selection) = read(|editor| {
        let hovered = editor.state.hover.map(|hover| state_of(hover.id).block.clone()).unwrap_or_default();
        (state_of(editor.current_block()).block.clone(), hovered, editor.state.selection.is_some())
    })
    .unwrap_or_default();

    let content = column(14);
    let from = BlockChooser::new(false);
    let to = BlockChooser::new(true);
    let choosers = row(12);
    choosers.set_homogeneous(true);
    choosers.append(&field("Replace", &from.root));
    choosers.append(&field("With", &to.root));
    content.append(&choosers);
    let keep = check(
        "Keep the direction and shape of each block",
        Some("Stairs stay turned the same way, slabs stay top or bottom, and so on, where the new block has the same settings"),
    );
    keep.set_active(true);
    let only_selection = check("Only in the selected area", None);
    only_selection.set_sensitive(has_selection);
    only_selection.set_active(has_selection);
    content.append(&keep);
    content.append(&only_selection);
    let nothing = note("", false);
    content.append(&nothing);

    let close = button("Close");
    let stay = button("Replace and stay");
    let run = suggested("Replace");
    let dialog = dialog("Replace blocks", 540, &content, &[&close, &stay, &run]);
    closes(&close, &dialog);

    let used: Rc<RefCell<Vec<(String, u64)>>> = Rc::default();
    // Counts what is in reach, and offers only blocks that are there.
    let recount = Rc::new({
        let (from, used, only_selection, nothing) = (from.clone(), used.clone(), only_selection.clone(), nothing.clone());
        move || {
            let scoped = only_selection.is_active();
            *used.borrow_mut() = read(|editor| blocks_used(editor, scoped)).unwrap_or_default();
            *from.offered.borrow_mut() = Some(used.borrow().iter().map(|(block, _)| block.clone()).collect());
            nothing.set_visible(used.borrow().is_empty());
            nothing.set_label(&format!("There are no blocks {}.", if scoped { "in the selected area" } else { "in the build" }));
        }
    });
    let refresh = Rc::new({
        let (from, to, used, stay, run) = (Rc::downgrade(&from), Rc::downgrade(&to), used.clone(), stay.clone(), run.clone());
        move || {
            let (Some(from), Some(to)) = (from.upgrade(), to.upgrade()) else { return };
            let (from, to) = (from.value(), to.value());
            let n = used.borrow().iter().find(|(block, _)| *block == from).map_or(0, |(_, n)| *n);
            let ready = n > 0 && !to.is_empty() && from != to;
            stay.set_sensitive(ready);
            run.set_sensitive(ready);
            run.set_label(&if n > 0 { format!("Replace {}", count(n)) } else { "Replace".to_string() });
        }
    });
    recount();
    to.set(&current);
    if used.borrow().iter().any(|(block, _)| *block == hovered) {
        from.set(&hovered);
    }
    for chooser in [&from, &to] {
        let refresh = refresh.clone();
        *chooser.changed.borrow_mut() = Some(Box::new(move || refresh()));
    }
    only_selection.connect_toggled({
        let (recount, refresh) = (recount.clone(), refresh.clone());
        move |_| {
            recount();
            refresh();
        }
    });
    refresh();

    let go = Rc::new({
        let (from, to, keep, only_selection) = (from.clone(), to.clone(), keep.clone(), only_selection.clone());
        move || {
            let n = edit(|editor| editor.replace_blocks(&from.value(), &to.value(), keep.is_active(), only_selection.is_active())).unwrap_or(0);
            if n == 0 {
                toast("Nothing to replace.", ToastKind::Info);
            } else {
                toast(&format!("Replaced {} {}.", count(n as u64), if n == 1 { "block" } else { "blocks" }), ToastKind::Success);
            }
        }
    });
    run.connect_clicked({
        let (go, dialog) = (go.clone(), dialog.downgrade());
        move |_| {
            go();
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
        }
    });
    stay.connect_clicked(move |_| {
        go();
        recount();
        from.set("");
    });
    dialog.present(Some(&ui.window));
}

// ------------------------------------------------------------------ stack

/// The directions as the editor numbers them, in the order they are offered.
const DIRECTIONS: [(usize, &str); 6] = [(1, "Up"), (0, "Down"), (2, "North"), (3, "South"), (5, "East"), (4, "West")];

fn stack() {
    let Some(ui) = ui() else { return };
    let Some(selection) = read(|editor| editor.state.selection).flatten() else { return };
    let size = selection.size();

    let content = column(14);
    let direction = Rc::new(Cell::new(0usize));
    let copies = number_field(1, 500, "How many copies to add");
    copies.set_value(3.0);
    let gap = number_field(0, 256, "Blocks left free between the copies");
    let info = paragraph("", &["muted"]);
    let refresh = Rc::new({
        let (direction, copies, gap, info) = (direction.clone(), copies.clone(), gap.clone(), info.clone());
        move || {
            let (dir, name) = DIRECTIONS[direction.get()];
            let along = size[if dir < 2 {
                1
            } else if dir < 4 {
                2
            } else {
                0
            }];
            let (n, gap) = (copies.value_as_int(), gap.value_as_int());
            info.set_label(&format!(
                "Adds {n} {}, reaching {} blocks further {}. Empty cells in the selection leave what is already there.",
                if n == 1 { "copy" } else { "copies" },
                (along + gap) * n,
                name.to_lowercase()
            ));
        }
    });
    let names: Vec<&str> = DIRECTIONS.iter().map(|(_, name)| *name).collect();
    let seg = Seg::new(&names, {
        let (direction, refresh) = (direction.clone(), refresh.clone());
        move |i| {
            direction.set(i);
            refresh();
        }
    });
    seg.set(0);
    for field in [&copies, &gap] {
        let refresh = refresh.clone();
        field.connect_value_changed(move |_| refresh());
    }
    refresh();

    let title = |text: &str| {
        let title = label(text, &["muted"]);
        title.set_width_request(76);
        title
    };
    let first = row(8);
    first.append(&title("Direction"));
    first.append(&seg.root);
    let second = row(8);
    second.append(&title("Copies"));
    second.append(&copies);
    let between = label("Space between", &["muted"]);
    between.set_margin_start(12);
    second.append(&between);
    second.append(&gap);
    content.append(&first);
    content.append(&second);
    content.append(&info);

    let cancel = button("Cancel");
    let run = suggested("Stack");
    let dialog = dialog("Stack the selection", 480, &content, &[&cancel, &run]);
    closes(&cancel, &dialog);
    closes(&run, &dialog);
    run.connect_clicked(move |_| {
        let (n, gap) = (copies.value_as_int(), gap.value_as_int());
        edit(|editor| editor.stack_selection(DIRECTIONS[direction.get()].0, n, gap));
    });
    dialog.present(Some(&ui.window));
    run.grab_focus();
}

// ------------------------------------------------------------------ questions

fn new_build() {
    let Some(ui) = ui() else { return };
    let question = adw::AlertDialog::new(
        Some("Start a new build?"),
        Some("The current build is only kept inside Blockwright. Starting a new one removes it, and it cannot be brought back with Undo."),
    );
    question.add_responses(&[("cancel", "Keep working"), ("export", "Export first…"), ("discard", "Discard and start new")]);
    question.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    question.set_default_response(Some("cancel"));
    question.set_close_response("cancel");
    question.connect_response(None, |_, answer| match answer {
        "discard" => {
            edit(|editor| editor.new_document());
        }
        // Once this question has gone, or it would count as the one dialog that may be open.
        "export" => {
            glib::idle_add_local_once(|| open(DialogId::Export));
        }
        _ => {}
    });
    question.present(Some(&ui.window));
}

fn import() {
    let Some(ui) = ui() else { return };
    let about = read(|editor| {
        editor.pending_import.as_ref().map(|s| {
            let by = if s.author.is_empty() { String::new() } else { format!(", by {}", s.author) };
            let name = if s.name.is_empty() { "schematic".to_string() } else { s.name.clone() };
            (name, format!("{}, {} × {} × {}{by}.", blocks_text(s.volume.count() as u64), s.volume.sx, s.volume.sy, s.volume.sz))
        })
    })
    .flatten();
    let Some((name, facts)) = about else { return };
    let question = adw::AlertDialog::new(
        Some(&format!("Open “{name}”")),
        Some(&format!(
            "{facts}\n\nAdding lets you move it into place before it is put down. Replacing removes the build you have open now, which cannot be brought back with Undo."
        )),
    );
    question.add_responses(&[("cancel", "Cancel"), ("replace", "Replace the current build"), ("insert", "Add to the current build")]);
    question.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    question.set_response_appearance("insert", adw::ResponseAppearance::Suggested);
    question.set_default_response(Some("insert"));
    question.set_close_response("cancel");
    question.connect_response(None, |_, answer| {
        edit(|editor| match answer {
            "insert" => editor.load_pending_import(ImportMode::Insert),
            "replace" => editor.load_pending_import(ImportMode::Replace),
            _ => editor.pending_import = None,
        });
    });
    question.present(Some(&ui.window));
}

// ------------------------------------------------------------------ keys and About

type Keys = [(&'static str, &'static [(&'static str, &'static str)]); 5];

const KEYS: Keys = [
    (
        "View",
        &[
            ("Turn the view", "Right-drag"),
            ("Slide the view", "Middle-drag or Shift+right-drag"),
            ("Zoom", "Wheel"),
            ("Move", "W A S D, Q down, E up"),
            ("Frame the build or selection", "F"),
            ("Step through layers", "Page Up / Page Down"),
        ],
    ),
    (
        "Tools",
        &[
            ("Select", "V"),
            ("Place", "B"),
            ("Erase", "X"),
            ("Brush", "P"),
            ("Line", "L"),
            ("Shape", "U"),
            ("Fill", "G"),
            ("Extrude", "T"),
            ("Pick a block", "I, or Alt+click"),
            ("Hotbar slot", "1 – 9"),
            ("Brush size", "[ and ]"),
            ("Remove a block while placing", "Right-click"),
            ("Height of a shape or selection", "Wheel while dragging"),
            ("Cancel what is being drawn", "Esc"),
        ],
    ),
    (
        "Editing",
        &[
            ("Undo / redo", "Ctrl+Z / Ctrl+Y"),
            ("Cut, copy, paste", "Ctrl+X, Ctrl+C, Ctrl+V"),
            ("Duplicate", "Ctrl+D"),
            ("Select everything", "Ctrl+A"),
            ("Clear the selected area", "Delete"),
            ("Move the selection box", "Arrow keys, Shift+↑ ↓ for height"),
            ("Turn", "R, Shift+R"),
            ("Mirror", "M, Shift+M"),
        ],
    ),
    (
        "Pasting and moving",
        &[
            ("Move it", "Drag, or arrow keys"),
            ("Up and down", "Page Up / Page Down"),
            ("Turn / mirror", "R / M"),
            ("Put it down", "Enter"),
            ("Put down and keep holding", "Shift+Enter"),
            ("Cancel", "Esc"),
        ],
    ),
    ("Files", &[("Open a schematic", "Ctrl+O, or drop the file on the view"), ("Export", "Ctrl+E"), ("Quit (the build is kept)", "Ctrl+Q")]),
];

fn shortcuts() {
    let Some(ui) = ui() else { return };
    let content = column(16);
    for (title, keys) in KEYS {
        let group = column(0);
        group.append(&crate::widgets::heading(title));
        let grid = gtk::Grid::builder().column_spacing(28).column_homogeneous(true).build();
        for (i, (what, key)) in keys.iter().enumerate() {
            let line = row(12);
            line.add_css_class("key-line");
            let what = label(what, &[]);
            what.set_hexpand(true);
            line.append(&what);
            line.append(&label(key, &["key"]));
            grid.attach(&line, i as i32 % 2, i as i32 / 2, 1, 1);
        }
        if keys.len() % 2 == 1 {
            grid.attach(&gtk::Box::new(gtk::Orientation::Horizontal, 0), 1, keys.len() as i32 / 2, 1, 1);
        }
        group.append(&grid);
        content.append(&group);
    }
    let dialog = dialog("Keyboard and mouse", 760, &content, &[]);
    dialog.set_content_height(640);
    dialog.present(Some(&ui.window));
}

fn about() {
    let Some(ui) = ui() else { return };
    let plain = read(|editor| editor.state.fallback_assets).unwrap_or(false);
    let about = adw::AboutDialog::builder()
        .application_name("Blockwright")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .website("https://github.com/sbrerup/blockwright")
        .issue_url("https://github.com/sbrerup/blockwright/issues")
        .comments(format!(
            "An editor for Minecraft builds. Builds are exported as Litematica schematics, Axiom blueprints, Sponge schematics for WorldEdit, \
             and structure files for the game itself, and files of all four kinds can be opened.\n\n\
             Your build stays on this computer: it is saved as you work and is not uploaded anywhere.\n\n\
             Blocks and their shapes are those of Minecraft {}. Block textures and models are downloaded from a public copy of the game’s files \
             the first time the editor starts and are not part of Blockwright.{}\n\n\
             Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.",
            data_version_id(),
            if plain { " They could not be downloaded yet, so blocks are shown as plain colours." } else { "" }
        ))
        .debug_info(ui.graphics_info())
        .debug_info_filename("blockwright.txt")
        .build();
    about.add_legal_section("Lucide icons", None, gtk::License::Custom, Some(include_str!("../data/icons/LICENSE-lucide.txt")));
    about.present(Some(&ui.window));
}
