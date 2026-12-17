//! Blockwright for the Linux desktop: the window around the editor in `blockwright-core`.

mod dialogs;
mod files;
mod glutil;
mod header;
mod icons;
mod overlay;
mod panel;
mod renderer;
mod screenshot;
mod ui;
mod widgets;

use std::cell::RefCell;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

pub const APP_ID: &str = "io.github.sbrerup.Blockwright";

/// What the command line asked for besides files to open.
#[derive(Clone, Debug, Default)]
struct Options {
    /// Save a picture of the window here once it has been up for `screenshot_delay`, then quit.
    screenshot: Option<PathBuf>,
    screenshot_delay: Option<Duration>,
    /// The window's size when it opens.
    size: Option<(i32, i32)>,
}

fn main() -> glib::ExitCode {
    gio::resources_register_include!("blockwright.gresource").expect("the program's own resources are valid");
    glib::set_application_name("Blockwright");

    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.set_option_context_parameter_string(Some("[SCHEMATIC]"));
    let options = Rc::new(RefCell::new(Options::default()));

    let no_key = glib::Char::from(0u8);
    let version = glib::Char::from(b'v');
    app.add_main_option("version", version, glib::OptionFlags::NONE, glib::OptionArg::None, "Print the version and quit", None);
    app.add_main_option("size", no_key, glib::OptionFlags::NONE, glib::OptionArg::String, "The window's size when it opens, such as 1280x800", Some("WxH"));
    app.add_main_option(
        "screenshot",
        no_key,
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Save a picture of a fresh window as a PNG and quit",
        Some("FILE"),
    );
    app.add_main_option(
        "screenshot-delay",
        no_key,
        glib::OptionFlags::NONE,
        glib::OptionArg::Int,
        "How long to wait before taking that picture (default 2500)",
        Some("MS"),
    );

    app.connect_handle_local_options({
        let options = options.clone();
        move |app, dict| {
            let mut options = options.borrow_mut();
            if dict.contains("version") {
                println!("Blockwright {}", env!("CARGO_PKG_VERSION"));
                return ControlFlow::Break(glib::ExitCode::SUCCESS);
            }
            if let Ok(Some(file)) = dict.lookup::<String>("screenshot") {
                options.screenshot = Some(PathBuf::from(file));
                // A picture is of this run's own window, not of a Blockwright that is open already.
                app.set_flags(app.flags() | gio::ApplicationFlags::NON_UNIQUE);
            }
            if let Ok(Some(delay)) = dict.lookup::<i32>("screenshot-delay") {
                options.screenshot_delay = Some(Duration::from_millis(delay.max(0) as u64));
            }
            if let Ok(Some(size)) = dict.lookup::<String>("size") {
                options.size = parse_size(&size);
                if options.size.is_none() {
                    eprintln!("--size takes a width and a height in pixels, like 1280x800");
                    return ControlFlow::Break(glib::ExitCode::from(2));
                }
            }
            ControlFlow::Continue(())
        }
    });

    app.connect_startup(|_| {
        // Blockwright is dark, like the web client, whatever the desktop is set to.
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    });
    app.connect_activate({
        let options = options.clone();
        move |app| show(app, &options.borrow(), None)
    });
    app.connect_open({
        let options = options.clone();
        move |app, files, _hint| show(app, &options.borrow(), files.first().cloned())
    });
    app.run()
}

fn parse_size(text: &str) -> Option<(i32, i32)> {
    let (width, height) = text.split_once(['x', 'X', '×'])?;
    let (width, height) = (width.trim().parse::<i32>().ok()?, height.trim().parse::<i32>().ok()?);
    (width >= 320 && height >= 240).then_some((width, height))
}

/// Opens the window, or brings it to the front when it is open already; then opens the file in it.
fn show(app: &adw::Application, options: &Options, file: Option<gio::File>) {
    match ui::ui() {
        Some(ui) => ui.window.present(),
        None => {
            ui::open_window(app, options.size, options.screenshot.is_some());
            if let (Some(ui), Some(path)) = (ui::ui(), &options.screenshot) {
                take_picture(app, &ui.window, path.clone(), options.screenshot_delay.unwrap_or(Duration::from_millis(2500)));
            }
        }
    }
    if let Some(file) = file {
        files::load_file(&file, None);
    }
}

fn take_picture(app: &adw::Application, window: &adw::ApplicationWindow, path: PathBuf, delay: Duration) {
    let (app, window) = (app.clone(), window.clone());
    glib::timeout_add_local_once(delay, move || {
        match screenshot::save_window(&window, &path) {
            Ok(()) => eprintln!("saved {}", path.display()),
            Err(message) => eprintln!("no picture was saved: {message}"),
        }
        app.quit();
    });
}
