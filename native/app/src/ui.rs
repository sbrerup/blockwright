//! The window: the editor it shows, the 3D view, and how the mouse and the keyboard reach the editor.
//!
//! There is one window per run of the program, so the window's state is kept where every
//! signal handler can reach it without carrying a reference around: see [`ui`], [`edit`] and
//! [`read`]. The rule for handlers is: change the editor through [`edit`], which then brings
//! every part of the window up to date with what changed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use blockwright_core::editor::state::{changed, Key, PointerInfo, State, ToastKind};
use blockwright_core::editor::storage::Storage;
use blockwright_core::editor::{Editor, Request, BUTTON_MIDDLE, BUTTON_PRIMARY, BUTTON_SECONDARY};
use gtk::{gdk, glib};

use crate::glutil::{Gl, RenderTarget};
use crate::header::Header;
use crate::icons::Icons;
use crate::overlay::ViewBars;
use crate::panel::Panel;
use crate::renderer::Renderer;
use crate::{dialogs, files, APP_ID};

/// What the 3D view owns once it has its OpenGL context.
struct ViewGl {
    gl: Gl,
    target: RenderTarget,
    renderer: Renderer,
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub editor: RefCell<Editor>,
    /// Set while the window's parts are being brought up to date: what widgets report then is
    /// the editor's own state coming back, not something the user did.
    syncing: Cell<bool>,
    pub icons: Icons,
    pub prefs: RefCell<files::Prefs>,
    toasts: adw::ToastOverlay,
    pub area: gtk::GLArea,
    view_gl: RefCell<Option<ViewGl>>,
    pixel_size: Cell<(i32, i32)>,
    /// Whether the editor is being called on every frame at the moment.
    awake: Cell<bool>,
    /// Whether a timer for the next autosave is running.
    save_waiting: Cell<bool>,
    /// Where the pointer was last seen in the view.
    pointer: Cell<(f64, f64)>,
    /// The mouse button of the drag that is going on.
    drag_button: Cell<Option<u32>>,
    header: Header,
    bars: ViewBars,
    status: Status,
    pub panel: Panel,
}

thread_local! {
    static UI: RefCell<Option<Rc<Ui>>> = const { RefCell::new(None) };
}

/// The window, once it is up.
pub fn ui() -> Option<Rc<Ui>> {
    UI.with(|ui| ui.borrow().clone())
}

/// Changes the editor and brings the window up to date. Gives `None` (and does nothing) while
/// there is no window yet or the window is itself being brought up to date.
pub fn edit<R>(change: impl FnOnce(&mut Editor) -> R) -> Option<R> {
    let ui = ui()?;
    if ui.syncing.get() {
        return None;
    }
    let result = {
        let mut editor = ui.editor.try_borrow_mut().ok()?;
        change(&mut editor)
    };
    ui.sync();
    ui.wake();
    Some(result)
}

/// [`edit`] for handlers with nothing left to do afterwards.
pub fn act<R>(change: impl FnOnce(&mut Editor) -> R) {
    edit(change);
}

/// Looks something up in the editor.
pub fn read<R>(look: impl FnOnce(&Editor) -> R) -> Option<R> {
    let ui = ui()?;
    let editor = ui.editor.try_borrow().ok()?;
    Some(look(&editor))
}

/// Whether a signal comes from the window being brought up to date rather than from the user.
pub fn syncing() -> bool {
    ui().is_none_or(|ui| ui.syncing.get())
}

pub fn toast(text: &str, kind: ToastKind) {
    if let Some(ui) = ui() {
        ui.show_toast(text, kind);
    }
}

impl Ui {
    /// Brings every part of the window up to date with what changed in the editor.
    pub fn sync(&self) {
        if self.syncing.replace(true) {
            return;
        }
        let taken = self.editor.try_borrow_mut().ok().map(|mut editor| {
            let bits = editor.take_changed();
            (bits, editor.take_toasts(), editor.take_requests(), (bits != 0).then(|| editor.state.clone()))
        });
        let Some((bits, toasts, requests, state)) = taken else {
            self.syncing.set(false);
            return;
        };
        if let Some(state) = &state {
            if bits & changed::ASSETS != 0 {
                self.icons.clear();
                if let Some(view) = self.view_gl.borrow_mut().as_mut() {
                    view.renderer.assets_changed();
                }
            }
            self.header.update(state, bits);
            self.bars.update(state, bits);
            self.status.update(state, bits);
            self.panel.update(state, bits);
        }
        self.syncing.set(false);

        for toast in toasts {
            self.show_toast(&toast.text, toast.kind);
        }
        for request in requests {
            match request {
                Request::Dialog(dialog) => dialogs::open(dialog),
                Request::OpenFile => files::choose_file(None),
            }
        }
    }

    pub fn show_toast(&self, text: &str, kind: ToastKind) {
        let toast = adw::Toast::new(text);
        toast.set_timeout(if kind == ToastKind::Error { 8 } else { 4 });
        if kind == ToastKind::Error {
            toast.set_priority(adw::ToastPriority::High);
        }
        self.add_toast(toast);
    }

    pub fn add_toast(&self, toast: adw::Toast) {
        self.toasts.add_toast(toast);
    }

    /// A short note at the right of the status bar about what the program is doing by itself.
    pub fn set_activity(&self, text: &str) {
        self.status.activity.set_label(text);
        self.status.activity.set_visible(!text.is_empty());
    }

    pub fn side_panel_shown(&self) -> bool {
        self.panel.root.is_visible()
    }

    pub fn show_side_panel(&self, shown: bool) {
        self.panel.root.set_visible(shown);
        self.header.side_panel_changed(shown);
        self.prefs.borrow_mut().side_panel = shown;
    }

    /// What the program runs on, for a report about something that does not work.
    pub fn graphics_info(&self) -> String {
        let graphics = match &*self.view_gl.borrow() {
            Some(view) => format!("{}\n{}", view.gl.info.renderer, view.gl.info.version),
            None => "no 3D view".to_string(),
        };
        format!(
            "Blockwright {}\nGTK {}.{}.{}, libadwaita {}.{}.{}\n{graphics}\n",
            env!("CARGO_PKG_VERSION"),
            gtk::major_version(),
            gtk::minor_version(),
            gtk::micro_version(),
            adw::major_version(),
            adw::minor_version(),
            adw::micro_version()
        )
    }

    /// Everything that is kept between runs is written out.
    pub fn save_everything(&self) {
        if let Ok(mut editor) = self.editor.try_borrow_mut() {
            editor.autosave();
            editor.save_settings();
        }
        let mut prefs = self.prefs.borrow_mut();
        if !self.window.is_maximized() {
            // The default size follows what the user drags the window to; the widget's own size
            // leaves out the frame, and the window would shrink a little with every start.
            prefs.size = Some(self.window.default_size());
        }
        prefs.maximized = self.window.is_maximized();
        prefs.save();
    }
}

/// The bottom line of the window.
struct Status {
    root: gtk::Box,
    hover: gtk::Label,
    selection: gtk::Label,
    layers: gtk::Label,
    mirror: gtk::Label,
    pending: gtk::Label,
    activity: gtk::Label,
    stats: gtk::Label,
}

impl Status {
    fn new() -> Status {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).spacing(16).build();
        root.add_css_class("status");
        let label = || gtk::Label::builder().use_markup(true).xalign(0.0).build();
        let status = Status { root, hover: label(), selection: label(), layers: label(), mirror: label(), pending: label(), activity: label(), stats: label() };
        status.hover.set_width_chars(22);
        status.hover.set_ellipsize(gtk::pango::EllipsizeMode::End);
        status.root.append(&status.hover);
        status.root.append(&status.selection);
        status.root.append(&status.layers);
        status.root.append(&status.mirror);
        status.root.append(&gtk::Box::builder().hexpand(true).build());
        status.root.append(&status.pending);
        status.root.append(&status.activity);
        status.root.append(&status.stats);
        status.activity.set_visible(false);
        status
    }

    fn update(&self, state: &State, bits: u32) {
        use blockwright_core::blocks::{display_name, state_of};
        if bits & changed::HOVER != 0 {
            let text = match &state.hover {
                Some(hover) => {
                    let place = format!("<b>{}, {}, {}</b>", hover.x, hover.y, hover.z);
                    if hover.id != 0 {
                        format!("{place} · {}", glib::markup_escape_text(&display_name(&state_of(hover.id).name)))
                    } else {
                        place
                    }
                }
                None => "—".to_string(),
            };
            self.hover.set_markup(&text);
        }
        if bits & changed::SELECTION != 0 {
            self.selection.set_visible(state.selection.is_some());
            if let Some(region) = &state.selection {
                self.selection.set_markup(&format!("Selection <b>{}</b>", region.size_text()));
            }
        }
        if bits & changed::LAYERS != 0 {
            self.layers.set_visible(state.layers.enabled);
            self.layers.set_markup(&format!("{} <b>{}</b>", if state.layers.single { "Layer" } else { "Up to layer" }, state.layers.y));
        }
        if bits & changed::MIRROR != 0 {
            let mirror = &state.mirror;
            self.mirror.set_visible(mirror.x || mirror.z);
            self.mirror.set_label(&format!(
                "Mirror {}",
                if mirror.x && mirror.z {
                    "both ways"
                } else if mirror.x {
                    "east–west"
                } else {
                    "north–south"
                }
            ));
        }
        if bits & changed::PENDING != 0 {
            self.pending.set_visible(state.pending_chunks > 0);
            self.pending.set_label(&format!("Building view… {}", state.pending_chunks));
        }
        if bits & changed::STATS != 0 {
            let mut text = format!("<b>{}</b> {}", crate::widgets::count(state.stats.blocks as u64), if state.stats.blocks == 1 { "block" } else { "blocks" });
            if let Some([x, y, z]) = state.stats.size {
                text.push_str(&format!(" · {x} × {y} × {z}"));
            }
            self.stats.set_markup(&text);
        }
    }
}

/// Opens the window, `size` pixels large or as large as it was last time. With `fresh` nothing
/// is read from earlier runs or kept for later ones (for pictures of the program).
pub fn open_window(app: &adw::Application, size: Option<(i32, i32)>, fresh: bool) {
    let storage = if fresh { Storage::none() } else { Storage::for_user() };
    let prefs = files::Prefs::load(&storage);
    let (assets, downloading) = files::starting_assets();
    let mut editor = Editor::new(assets, storage);
    if downloading {
        // The editor's note about plain colours is for when the textures cannot be had at all.
        editor.take_toasts();
    }

    let header = Header::new();
    let bars = ViewBars::new();
    let status = Status::new();
    let panel = Panel::new();

    // The 3D view. It asks for OpenGL 3.3 or OpenGL ES 3.0, whichever GTK can give; GTK
    // raises the 3.0 below to 3.3 by itself for desktop OpenGL.
    let area = gtk::GLArea::builder().hexpand(true).vexpand(true).focusable(true).build();
    area.set_allowed_apis(gdk::GLAPI::GL | gdk::GLAPI::GLES);
    area.set_required_version(3, 0);
    area.set_auto_render(false);
    area.add_css_class("view");

    let over_view = gtk::Overlay::new();
    over_view.set_child(Some(&area));
    bars.add_to(&over_view);
    let drop_note = bars.drop.clone();

    let middle = gtk::Box::builder().orientation(gtk::Orientation::Horizontal).build();
    // Messages appear over the view.
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&over_view));
    middle.append(&bars.rail);
    middle.append(&toasts);
    // However much its content would like to have, the panel keeps to its width.
    let side = adw::Clamp::builder().maximum_size(crate::panel::WIDTH).tightening_threshold(crate::panel::WIDTH).hexpand(false).child(&panel.root).build();
    panel.root.bind_property("visible", &side, "visible").sync_create().build();
    middle.append(&side);

    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    middle.set_vexpand(true);
    body.append(&middle);
    body.append(&status.root);

    let content = adw::ToolbarView::new();
    content.add_top_bar(&header.bar);
    content.set_content(Some(&body));

    let (width, height) = size.or(prefs.size).unwrap_or((1280, 800));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Blockwright")
        .icon_name(APP_ID)
        .default_width(width)
        .default_height(height)
        .content(&content)
        .build();
    window.set_size_request(760, 530);
    let up_to = |width| adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, width, adw::LengthUnit::Px));
    let narrow = up_to(1120.0);
    header.when_narrow(&narrow);
    bars.when_narrow(&narrow);
    window.add_breakpoint(narrow);
    // Of the breakpoints that fit, the last one added applies.
    let tight = up_to(900.0);
    header.when_tight(&tight);
    bars.when_tight(&tight);
    window.add_breakpoint(tight);
    if prefs.maximized && size.is_none() {
        window.maximize();
    }
    panel.root.set_visible(prefs.side_panel);

    let ui = Rc::new(Ui {
        window: window.clone(),
        editor: RefCell::new(editor),
        syncing: Cell::new(false),
        icons: Icons::default(),
        prefs: RefCell::new(prefs),
        toasts,
        area: area.clone(),
        view_gl: RefCell::new(None),
        pixel_size: Cell::new((1, 1)),
        awake: Cell::new(false),
        save_waiting: Cell::new(false),
        pointer: Cell::new((0.0, 0.0)),
        drag_button: Cell::new(None),
        header,
        bars,
        status,
        panel,
    });
    UI.with(|slot| *slot.borrow_mut() = Some(ui.clone()));
    ui.header.add_actions(&window);
    ui.header.side_panel_changed(ui.side_panel_shown());

    connect_view(&area);
    connect_pointer(&area);
    connect_keys(&window);
    files::accept_drops(&over_view, &drop_note);

    window.connect_close_request(|_| {
        if let Some(ui) = self::ui() {
            ui.save_everything();
        }
        glib::Propagation::Proceed
    });
    window.connect_is_active_notify(|window| {
        if !window.is_active() {
            edit(|editor| editor.release_keys());
        }
    });

    ui.sync();
    ui.wake();
    window.present();
    area.grab_focus();

    if downloading {
        files::download_assets();
    }
}

// ------------------------------------------------------------------ the 3D view

fn connect_view(area: &gtk::GLArea) {
    area.connect_realize(|area| {
        area.make_current();
        if area.error().is_some() {
            return; // GTK shows its own message in place of the view.
        }
        let started = Gl::for_current_context().and_then(|gl| {
            let renderer = Renderer::new(&gl)?;
            Ok(ViewGl { gl, target: RenderTarget::new(4), renderer })
        });
        match started {
            Ok(view) => {
                if let Some(ui) = ui() {
                    *ui.view_gl.borrow_mut() = Some(view);
                    // Whatever was drawn before the view lost its context is gone with it.
                    if let Ok(mut editor) = ui.editor.try_borrow_mut() {
                        editor.world.mark_all_dirty();
                        editor.view.invalidate();
                    }
                }
            }
            Err(message) => area.set_error(Some(&glib::Error::new(gdk::GLError::NotAvailable, &message))),
        }
    });
    area.connect_unrealize(|area| {
        area.make_current();
        if let Some(mut view) = ui().and_then(|ui| ui.view_gl.borrow_mut().take()) {
            view.renderer.destroy(&view.gl);
            view.target.destroy(&view.gl);
        }
    });
    area.connect_resize(|_, width, height| {
        if let Some(ui) = ui() {
            ui.pixel_size.set((width.max(1), height.max(1)));
            ui.wake();
        }
    });
    area.connect_render(|_, _| {
        let Some(ui) = ui() else { return glib::Propagation::Proceed };
        let mut view = ui.view_gl.borrow_mut();
        let Some(view) = view.as_mut() else { return glib::Propagation::Proceed };
        // GTK has bound the framebuffer it wants the picture in; remember it before binding ours.
        let screen = view.gl.bound_framebuffer();
        let (width, height) = ui.pixel_size.get();
        let Ok(mut editor) = ui.editor.try_borrow_mut() else { return glib::Propagation::Proceed };
        match view.target.resize(&view.gl, width, height) {
            Ok(()) => {
                view.target.bind(&view.gl);
                view.renderer.draw(&view.gl, &mut editor, width, height);
                view.target.resolve_to(&view.gl, screen, true);
                editor.view.needs_render = editor.pending_chunks() > 0;
                if editor.view.needs_render {
                    ui.wake();
                }
            }
            Err(message) => eprintln!("{message}"),
        }
        glib::Propagation::Stop
    });
}

/// Lets the editor do what it put off, and draws the view if anything in it changed.
/// Returns whether there is more to do on the next frame.
fn frame(ui: &Rc<Ui>) -> bool {
    let (draw, more) = match ui.editor.try_borrow_mut() {
        Ok(mut editor) => {
            editor.view.resize(ui.area.width() as f64, ui.area.height() as f64);
            editor.tick(Instant::now());
            (editor.view.needs_render || editor.pending_chunks() > 0, editor.wants_frames())
        }
        Err(_) => (false, true),
    };
    ui.sync();
    if draw {
        ui.area.queue_render();
    }
    more
}

impl Ui {
    /// Keeps the editor's clock going as long as there is something to do. In between the
    /// window is left alone, so that a build that is only looked at costs nothing.
    fn wake(self: &Rc<Self>) {
        if self.awake.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        self.area.add_tick_callback(move |_, _| {
            let Some(ui) = weak.upgrade() else { return glib::ControlFlow::Break };
            if frame(&ui) {
                return glib::ControlFlow::Continue;
            }
            ui.awake.set(false);
            ui.save_later();
            glib::ControlFlow::Break
        });
    }

    /// Wakes the editor when the time for its next autosave has come.
    fn save_later(self: &Rc<Self>) {
        let Some(due) = self.editor.try_borrow().ok().and_then(|editor| editor.autosave_due()) else { return };
        if self.save_waiting.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let wait = due.saturating_duration_since(Instant::now()) + Duration::from_millis(20);
        glib::timeout_add_local_once(wait, move || {
            if let Some(ui) = weak.upgrade() {
                ui.save_waiting.set(false);
                ui.wake();
            }
        });
    }
}

// ------------------------------------------------------------------ mouse

fn pointer_info(x: f64, y: f64, modifiers: gdk::ModifierType) -> PointerInfo {
    PointerInfo {
        x,
        y,
        shift: modifiers.contains(gdk::ModifierType::SHIFT_MASK),
        ctrl: modifiers.contains(gdk::ModifierType::CONTROL_MASK),
        alt: modifiers.contains(gdk::ModifierType::ALT_MASK),
    }
}

fn connect_pointer(area: &gtk::GLArea) {
    // A press, what follows while the button is down, and the release: for every mouse button.
    let drag = gtk::GestureDrag::new();
    drag.set_button(0);
    drag.connect_drag_begin(|gesture, x, y| {
        let Some(ui) = ui() else { return };
        let button = match gesture.current_button() {
            1 => BUTTON_PRIMARY,
            2 => BUTTON_MIDDLE,
            3 => BUTTON_SECONDARY,
            _ => return,
        };
        ui.area.grab_focus();
        ui.drag_button.set(Some(button));
        ui.pointer.set((x, y));
        let info = pointer_info(x, y, gesture.current_event_state());
        edit(|editor| editor.pointer_down(button, info));
    });
    drag.connect_drag_update(|gesture, dx, dy| {
        let Some(ui) = ui() else { return };
        if ui.drag_button.get().is_none() {
            return;
        }
        let Some((x0, y0)) = gesture.start_point() else { return };
        let (x, y) = (x0 + dx, y0 + dy);
        ui.pointer.set((x, y));
        let info = pointer_info(x, y, gesture.current_event_state());
        edit(|editor| editor.pointer_move(info));
    });
    drag.connect_drag_end(|gesture, dx, dy| {
        let Some(ui) = ui() else { return };
        let Some(button) = ui.drag_button.take() else { return };
        let (x, y) = match gesture.start_point() {
            Some((x0, y0)) => (x0 + dx, y0 + dy),
            None => ui.pointer.get(),
        };
        let info = pointer_info(x, y, gesture.current_event_state());
        edit(|editor| editor.pointer_up(button, info));
    });
    drag.connect_cancel(|_, _| {
        if let Some(ui) = ui() {
            if ui.drag_button.take().is_some() {
                edit(|editor| editor.pointer_cancel());
            }
        }
    });
    area.add_controller(drag);

    // The pointer moving over the view with no button down.
    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(|controller, x, y| {
        let Some(ui) = ui() else { return };
        if ui.drag_button.get().is_some() {
            return;
        }
        ui.pointer.set((x, y));
        let info = pointer_info(x, y, controller.current_event_state());
        edit(|editor| editor.pointer_move(info));
    });
    motion.connect_leave(|_| {
        edit(|editor| editor.pointer_leave());
    });
    area.add_controller(motion);

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.connect_scroll(|controller, _, dy| {
        let Some(ui) = ui() else { return glib::Propagation::Proceed };
        // A wheel reports notches, a touchpad the distance moved; the editor counts 100 to a notch.
        let delta = if controller.unit() == gdk::ScrollUnit::Surface { dy } else { dy * 100.0 };
        let (x, y) = ui.pointer.get();
        let info = pointer_info(x, y, controller.current_event_state());
        edit(|editor| editor.scroll(delta, info));
        glib::Propagation::Stop
    });
    area.add_controller(scroll);
}

// ------------------------------------------------------------------ keyboard

fn editor_key(key: gdk::Key) -> Option<Key> {
    Some(match key {
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => Key::Enter,
        gdk::Key::Escape => Key::Escape,
        gdk::Key::Delete | gdk::Key::KP_Delete => Key::Delete,
        gdk::Key::BackSpace => Key::Backspace,
        gdk::Key::Page_Up | gdk::Key::KP_Page_Up => Key::PageUp,
        gdk::Key::Page_Down | gdk::Key::KP_Page_Down => Key::PageDown,
        gdk::Key::Up | gdk::Key::KP_Up => Key::ArrowUp,
        gdk::Key::Down | gdk::Key::KP_Down => Key::ArrowDown,
        gdk::Key::Left | gdk::Key::KP_Left => Key::ArrowLeft,
        gdk::Key::Right | gdk::Key::KP_Right => Key::ArrowRight,
        other => {
            let c = other.to_unicode()?;
            if c.is_control() || c == ' ' {
                return None;
            }
            Key::Char(c.to_lowercase().next().unwrap_or(c))
        }
    })
}

/// Whether keys belong to the editor right now: not while text is being typed, and not while
/// a menu, a list or a dialog is open over the window.
fn keys_go_to_editor(window: &adw::ApplicationWindow) -> bool {
    if window.visible_dialog().is_some() {
        return false;
    }
    match gtk::prelude::GtkWindowExt::focus(window) {
        None => true,
        Some(widget) => {
            let typing = widget.is::<gtk::Text>() || widget.is::<gtk::TextView>();
            let in_popup = widget.ancestor(gtk::Popover::static_type()).is_some();
            !typing && !in_popup
        }
    }
}

fn connect_keys(window: &adw::ApplicationWindow) {
    let keys = gtk::EventControllerKey::new();
    // Before the widget that has the keyboard: otherwise arrows would move between buttons
    // and Enter would press one instead of putting pasted blocks down.
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|controller, key, _, modifiers| {
        let Some(window) = controller.widget().and_downcast::<adw::ApplicationWindow>() else { return glib::Propagation::Proceed };
        if !keys_go_to_editor(&window) || modifiers.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
            return glib::Propagation::Proceed;
        }
        let Some(key) = editor_key(key) else { return glib::Propagation::Proceed };
        let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        match edit(|editor| editor.key_down(key, shift, ctrl)) {
            Some(true) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        }
    });
    keys.connect_key_released(|_, key, _, _| {
        if let Some(key) = editor_key(key) {
            edit(|editor| editor.key_up(key));
        }
    });
    window.add_controller(keys);
}
