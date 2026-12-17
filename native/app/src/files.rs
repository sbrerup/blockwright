//! Files: opening and saving through the desktop's file dialogs, dropping files on the window,
//! the window's own settings, and fetching the game's textures.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use blockwright_core::blocks::data_version_id;
use blockwright_core::editor::state::ToastKind;
use blockwright_core::editor::storage::{asset_cache_dir, write_atomically, Storage};
use blockwright_core::editor::ImportMode;
use blockwright_core::formats::Format;
use blockwright_core::render::assets::{asset_files, Assets};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::ui::{edit, toast, ui};

// ------------------------------------------------------------------ the window's own settings

/// What the window remembers besides the editor's settings.
#[derive(Debug)]
pub struct Prefs {
    file: Option<PathBuf>,
    pub side_panel: bool,
    pub size: Option<(i32, i32)>,
    pub maximized: bool,
    pub export_format: Format,
    /// Version 2 of the Sponge format rather than 3.
    pub old_sponge: bool,
    /// The folder a file was last opened from or saved to.
    pub folder: Option<PathBuf>,
}

impl Prefs {
    pub fn load(storage: &Storage) -> Prefs {
        let file = storage.config_dir.as_ref().map(|dir| dir.join("window.json"));
        let saved = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .unwrap_or_default();
        let side = |i: usize| saved["size"][i].as_i64().filter(|v| (200..=20_000).contains(v)).map(|v| v as i32);
        Prefs {
            file,
            side_panel: saved["sidePanel"].as_bool().unwrap_or(true),
            size: side(0).zip(side(1)),
            maximized: saved["maximized"].as_bool().unwrap_or(false),
            export_format: saved["exportFormat"].as_str().and_then(Format::from_id).unwrap_or(Format::Litematic),
            old_sponge: saved["sponge"].as_i64() == Some(2),
            folder: saved["folder"].as_str().map(PathBuf::from),
        }
    }

    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let json = serde_json::json!({
            "sidePanel": self.side_panel,
            "size": self.size.map(|(width, height)| [width, height]),
            "maximized": self.maximized,
            "exportFormat": self.export_format.id(),
            "sponge": if self.old_sponge { 2 } else { 3 },
            "folder": self.folder.as_ref().and_then(|folder| folder.to_str()),
        });
        // Not being able to remember the window's size is harmless.
        let _ = write_atomically(file, json.to_string().as_bytes());
    }
}

// ------------------------------------------------------------------ opening and saving

fn initial_folder() -> Option<gio::File> {
    let folder = ui()?.prefs.borrow().folder.clone()?;
    folder.is_dir().then(|| gio::File::for_path(folder))
}

fn remember_folder(file: &gio::File) {
    if let (Some(ui), Some(folder)) = (ui(), file.path().as_deref().and_then(Path::parent)) {
        let mut prefs = ui.prefs.borrow_mut();
        prefs.folder = Some(folder.to_path_buf());
        prefs.save();
    }
}

/// Whether a file dialog ended because the user closed it, which is no reason for a message.
fn dismissed(error: &glib::Error) -> bool {
    error.matches(gtk::DialogError::Dismissed) || error.matches(gtk::DialogError::Cancelled)
}

/// Lets the user choose a schematic. Without a mode the editor asks what to do with it when
/// there is a build already.
pub fn choose_file(mode: Option<ImportMode>) {
    let Some(ui) = ui() else { return };
    let schematics = gtk::FileFilter::new();
    schematics.set_name(Some("Schematics"));
    for format in Format::ALL {
        schematics.add_suffix(format.extension().trim_start_matches('.'));
    }
    schematics.add_suffix("schematic");
    let everything = gtk::FileFilter::new();
    everything.set_name(Some("All files"));
    everything.add_pattern("*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&schematics);
    filters.append(&everything);

    let title = if mode == Some(ImportMode::Insert) { "Insert a schematic" } else { "Open a schematic" };
    let dialog = gtk::FileDialog::builder().title(title).modal(true).filters(&filters).default_filter(&schematics).build();
    dialog.set_initial_folder(initial_folder().as_ref());
    dialog.open(Some(&ui.window), gio::Cancellable::NONE, move |chosen| match chosen {
        Ok(file) => {
            remember_folder(&file);
            load_file(&file, mode);
        }
        Err(error) if dismissed(&error) => {}
        Err(error) => toast(&format!("No file could be chosen: {}", error.message()), ToastKind::Error),
    });
}

pub fn load_file(file: &gio::File, mode: Option<ImportMode>) {
    let name = file.basename().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    match file.load_contents(gio::Cancellable::NONE) {
        Ok((bytes, _)) => {
            edit(|editor| editor.import_file(&name, &bytes, mode));
        }
        Err(error) => toast(&format!("{name} could not be opened: {}", error.message()), ToastKind::Error),
    }
}

/// Lets the user choose where to save something, and saves it. `done` gets the place.
pub fn save_bytes(file_name: &str, bytes: Vec<u8>, done: impl FnOnce(&gio::File) + 'static) {
    let Some(ui) = ui() else { return };
    let dialog = gtk::FileDialog::builder().title("Save").modal(true).initial_name(file_name).build();
    dialog.set_initial_folder(initial_folder().as_ref());
    dialog.save(Some(&ui.window), gio::Cancellable::NONE, move |chosen| match chosen {
        Ok(file) => match file.replace_contents(&bytes, None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE) {
            Ok(_) => {
                remember_folder(&file);
                let name = file.basename().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let size = bytes.len() as f64 / 1024.0;
                let size = if size < 10.0 { format!("{size:.1}") } else { format!("{size:.0}") };
                toast(&format!("Saved {name} ({size} kB)."), ToastKind::Success);
                done(&file);
            }
            Err(error) => toast(&format!("The file could not be saved: {}", error.message()), ToastKind::Error),
        },
        Err(error) if dismissed(&error) => {}
        Err(error) => toast(&format!("The file could not be saved: {}", error.message()), ToastKind::Error),
    });
}

/// Opens a schematic that is dropped on the view. `note` is shown while one is held over it.
pub fn accept_drops(view: &impl IsA<gtk::Widget>, note: &gtk::Label) {
    let target = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    target.connect_enter({
        let note = note.clone();
        move |_, _, _| {
            note.set_visible(true);
            gdk::DragAction::COPY
        }
    });
    target.connect_leave({
        let note = note.clone();
        move |_| note.set_visible(false)
    });
    target.connect_drop({
        let note = note.clone();
        move |_, value, _, _| {
            note.set_visible(false);
            match value.get::<gdk::FileList>().ok().and_then(|files| files.files().into_iter().next()) {
                Some(file) => {
                    load_file(&file, None);
                    true
                }
                None => false,
            }
        }
    });
    view.add_controller(target);
}

// ------------------------------------------------------------------ the game's textures

/// The textures and models to start with: the ones fetched earlier, or plain colours until
/// they have been fetched. The second value says whether they still have to be.
pub fn starting_assets() -> (Assets, bool) {
    if let Some(dir) = asset_cache_dir(data_version_id()) {
        if let Ok(assets) = Assets::load_dir(&dir, data_version_id()) {
            return (assets, false);
        }
    }
    (Assets::fallback(), true)
}

/// Downloads the files; runs outside the window's thread.
fn fetch() -> Result<Vec<Vec<u8>>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("blockwright/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    asset_files(data_version_id())
        .into_iter()
        .map(|(name, url)| {
            let mut response = agent.get(&url).call().map_err(|e| format!("{name}: {e}"))?;
            response.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec().map_err(|e| format!("{name}: {e}"))
        })
        .collect()
}

/// Fetches the game's textures and models in the background, keeps them for the next time,
/// and swaps them in.
pub fn download_assets() {
    thread_local! {
        static RUNNING: Cell<bool> = const { Cell::new(false) };
    }
    let Some(ui) = ui() else { return };
    if RUNNING.replace(true) {
        return;
    }
    ui.set_activity("Fetching block textures…");
    glib::spawn_future_local(async move {
        let fetched = gio::spawn_blocking(fetch).await.unwrap_or_else(|_| Err("the download stopped unexpectedly".to_string()));
        // They are only kept once they have been read without trouble.
        let assets = fetched.and_then(|files| {
            let assets = Assets::from_files(data_version_id(), &files[0], &files[1], &files[2], &files[3])?;
            if let Some(dir) = asset_cache_dir(data_version_id()) {
                for ((name, _), bytes) in asset_files(data_version_id()).iter().zip(&files) {
                    if let Err(error) = write_atomically(&dir.join(name), bytes) {
                        eprintln!("the block textures could not be kept for next time: {error}");
                        break;
                    }
                }
            }
            Ok(assets)
        });
        RUNNING.set(false);
        ui.set_activity("");
        match assets {
            Ok(assets) => {
                edit(|editor| editor.set_assets(assets));
            }
            Err(message) => {
                eprintln!("the block textures could not be downloaded: {message}");
                let toast =
                    adw::Toast::new("Block textures could not be downloaded, so blocks are shown as plain colours. Editing and exporting work as usual.");
                toast.set_timeout(0);
                toast.set_button_label(Some("Try again"));
                toast.set_action_name(Some("win.fetch-textures"));
                ui.add_toast(toast);
            }
        }
    });
}
