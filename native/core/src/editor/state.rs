//! What the interface shows. The editor writes this state; the window reads it and calls the editor.

use crate::blocks::StateId;
use crate::shapes::{BrushShape, ShapeFill, ShapeKind};
use crate::world::BlockBox;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ToolId {
    Select,
    #[default]
    Place,
    Erase,
    Brush,
    Line,
    Shape,
    Fill,
    Extrude,
    Pick,
}

impl ToolId {
    /// In the order of the tool rail.
    pub const ALL: [ToolId; 9] =
        [ToolId::Select, ToolId::Place, ToolId::Erase, ToolId::Brush, ToolId::Line, ToolId::Shape, ToolId::Fill, ToolId::Extrude, ToolId::Pick];

    pub fn id(self) -> &'static str {
        match self {
            ToolId::Select => "select",
            ToolId::Place => "place",
            ToolId::Erase => "erase",
            ToolId::Brush => "brush",
            ToolId::Line => "line",
            ToolId::Shape => "shape",
            ToolId::Fill => "fill",
            ToolId::Extrude => "extrude",
            ToolId::Pick => "pick",
        }
    }

    pub fn from_id(id: &str) -> Option<ToolId> {
        ToolId::ALL.into_iter().find(|t| t.id() == id)
    }

    /// The key that chooses the tool.
    pub fn key(self) -> char {
        match self {
            ToolId::Select => 'v',
            ToolId::Place => 'b',
            ToolId::Erase => 'x',
            ToolId::Brush => 'p',
            ToolId::Line => 'l',
            ToolId::Shape => 'u',
            ToolId::Fill => 'g',
            ToolId::Extrude => 't',
            ToolId::Pick => 'i',
        }
    }

    pub fn from_key(key: char) -> Option<ToolId> {
        ToolId::ALL.into_iter().find(|t| t.key() == key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogId {
    Export,
    Replace,
    Shortcuts,
    New,
    About,
    Stack,
    Import,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
    Success,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BrushMode {
    #[default]
    Add,
    Paint,
    Erase,
}

impl BrushMode {
    pub const ALL: [BrushMode; 3] = [BrushMode::Add, BrushMode::Paint, BrushMode::Erase];

    pub fn id(self) -> &'static str {
        match self {
            BrushMode::Add => "add",
            BrushMode::Paint => "paint",
            BrushMode::Erase => "erase",
        }
    }

    pub fn from_id(id: &str) -> Option<BrushMode> {
        BrushMode::ALL.into_iter().find(|m| m.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillMode {
    #[default]
    Connected,
    All,
    Air,
}

impl FillMode {
    pub const ALL: [FillMode; 3] = [FillMode::Connected, FillMode::All, FillMode::Air];

    pub fn id(self) -> &'static str {
        match self {
            FillMode::Connected => "connected",
            FillMode::All => "all",
            FillMode::Air => "air",
        }
    }

    pub fn from_id(id: &str) -> Option<FillMode> {
        FillMode::ALL.into_iter().find(|m| m.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolOptions {
    /// Turn stairs, logs, doors and the like the way they were clicked into place.
    pub auto_orient: bool,
    /// Join fences, walls, panes and stairs to their neighbours after an edit.
    pub auto_connect: bool,
    pub brush_size: i32,
    pub brush_shape: BrushShape,
    pub brush_mode: BrushMode,
    pub shape_kind: ShapeKind,
    pub shape_fill: ShapeFill,
    pub shape_centered: bool,
    pub fill_mode: FillMode,
    pub extrude_same_block: bool,
    /// Pasted and moved blocks also carry their empty cells, clearing what was there.
    pub paste_air: bool,
}

impl Default for ToolOptions {
    fn default() -> Self {
        ToolOptions {
            auto_orient: true,
            auto_connect: true,
            brush_size: 3,
            brush_shape: BrushShape::Sphere,
            brush_mode: BrushMode::Add,
            shape_kind: ShapeKind::Box,
            shape_fill: ShapeFill::Solid,
            shape_centered: false,
            fill_mode: FillMode::Connected,
            extrude_same_block: false,
            paste_air: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloatingInfo {
    pub label: String,
    pub size: [usize; 3],
    pub pos: [i32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoverInfo {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub id: StateId,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mirror {
    pub x: bool,
    pub z: bool,
    pub px: f64,
    pub pz: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layers {
    pub enabled: bool,
    pub single: bool,
    pub y: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    pub name: String,
    pub author: String,
    pub description: String,
}

impl Default for Doc {
    fn default() -> Self {
        Doc { name: "Untitled build".to_string(), author: String::new(), description: String::new() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub blocks: usize,
    pub size: Option<[i32; 3]>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryInfo {
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
}

#[derive(Clone, Debug)]
pub struct State {
    pub fallback_assets: bool,
    pub tool: ToolId,
    pub hotbar: Vec<StateId>,
    pub slot: usize,
    pub recent: Vec<StateId>,
    pub options: ToolOptions,
    pub selection: Option<BlockBox>,
    pub floating: Option<FloatingInfo>,
    pub hover: Option<HoverInfo>,
    /// A short note from the active tool, such as the size of the shape being dragged.
    pub hint: String,
    pub mirror: Mirror,
    pub layers: Layers,
    pub grid_visible: bool,
    pub grid_y: i32,
    pub doc: Doc,
    /// Release the build is meant for (id of a target version).
    pub target: String,
    pub stats: Stats,
    pub history: HistoryInfo,
    pub pending_chunks: usize,
    pub has_clipboard: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            fallback_assets: false,
            tool: ToolId::Place,
            hotbar: Vec::new(),
            slot: 0,
            recent: Vec::new(),
            options: ToolOptions::default(),
            selection: None,
            floating: None,
            hover: None,
            hint: String::new(),
            mirror: Mirror::default(),
            layers: Layers::default(),
            grid_visible: true,
            grid_y: 0,
            doc: Doc::default(),
            target: String::new(),
            stats: Stats::default(),
            history: HistoryInfo::default(),
            pending_chunks: 0,
            has_clipboard: false,
        }
    }
}

/// Which parts of the state changed since the window last looked: one bit each.
pub mod changed {
    pub const TOOL: u32 = 1 << 0;
    /// The hotbar's blocks or the active slot.
    pub const HOTBAR: u32 = 1 << 1;
    pub const RECENT: u32 = 1 << 2;
    pub const OPTIONS: u32 = 1 << 3;
    pub const SELECTION: u32 = 1 << 4;
    pub const FLOATING: u32 = 1 << 5;
    pub const HOVER: u32 = 1 << 6;
    pub const HINT: u32 = 1 << 7;
    pub const MIRROR: u32 = 1 << 8;
    pub const LAYERS: u32 = 1 << 9;
    pub const GRID: u32 = 1 << 10;
    pub const DOC: u32 = 1 << 11;
    pub const TARGET: u32 = 1 << 12;
    pub const STATS: u32 = 1 << 13;
    pub const HISTORY: u32 = 1 << 14;
    pub const PENDING: u32 = 1 << 15;
    pub const CLIPBOARD: u32 = 1 << 16;
    pub const ASSETS: u32 = 1 << 17;
    pub const ALL: u32 = u32::MAX;
}

/// Where the pointer is in the view, and which modifier keys are down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerInfo {
    pub x: f64,
    pub y: f64,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl PointerInfo {
    pub fn at(x: f64, y: f64) -> PointerInfo {
        PointerInfo { x, y, ..PointerInfo::default() }
    }
}

/// A key the editor reacts to. Letters and digits come as lower-case characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Escape,
    Delete,
    Backspace,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
}

impl Key {
    pub fn is_arrow(self) -> bool {
        matches!(self, Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight)
    }
}
