//! Where the editor keeps things between runs: the settings, and the autosaved build.
//!
//! Settings are one JSON file; the autosave is the build as a Litematica schematic with a small
//! JSON file next to it for what the schematic does not carry (where the build stands, the camera).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::state::{BrushMode, Doc, FillMode, ToolOptions};
use crate::render::camera::Camera;
use crate::shapes::{BrushShape, ShapeFill, ShapeKind};

/// The folders the editor may write to. Without them nothing is kept (as in tests).
#[derive(Clone, Debug, Default)]
pub struct Storage {
    /// Holds `settings.json`.
    pub config_dir: Option<PathBuf>,
    /// Holds the autosaved build.
    pub data_dir: Option<PathBuf>,
}

fn xdg_dir(variable: &str, home_fallback: &str) -> Option<PathBuf> {
    match std::env::var_os(variable) {
        Some(dir) if !dir.is_empty() && Path::new(&dir).is_absolute() => Some(PathBuf::from(dir)),
        _ => std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|home| PathBuf::from(home).join(home_fallback)),
    }
}

/// The user's cache folder for the game's models and textures of one version.
pub fn asset_cache_dir(version: &str) -> Option<PathBuf> {
    xdg_dir("XDG_CACHE_HOME", ".cache").map(|d| d.join("blockwright").join(version))
}

impl Storage {
    /// Nothing is read or written.
    pub fn none() -> Storage {
        Storage::default()
    }

    /// The user's own folders, following the XDG base directory rules.
    pub fn for_user() -> Storage {
        Storage {
            config_dir: xdg_dir("XDG_CONFIG_HOME", ".config").map(|d| d.join("blockwright")),
            data_dir: xdg_dir("XDG_DATA_HOME", ".local/share").map(|d| d.join("blockwright")),
        }
    }

    /// Everything under one folder (for trying things out without touching the user's own files).
    pub fn in_dir(dir: &Path) -> Storage {
        Storage { config_dir: Some(dir.join("config")), data_dir: Some(dir.join("data")) }
    }

    fn settings_file(&self) -> Option<PathBuf> {
        self.config_dir.as_ref().map(|d| d.join("settings.json"))
    }

    pub fn load_settings(&self) -> SavedSettings {
        let Some(file) = self.settings_file() else { return SavedSettings::default() };
        match fs::read(&file).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()) {
            Some(value) => SavedSettings::from_json(&value),
            None => SavedSettings::default(),
        }
    }

    /// Settings that cannot be written simply do not persist.
    pub fn save_settings(&self, settings: &SavedSettings) {
        if let Some(file) = self.settings_file() {
            let text = serde_json::to_vec_pretty(&settings.to_json()).unwrap_or_default();
            let _ = write_atomically(&file, &text);
        }
    }

    pub fn load_autosave(&self) -> Option<Autosave> {
        let dir = self.data_dir.as_ref()?;
        let info: Value = serde_json::from_slice(&fs::read(dir.join("autosave.json")).ok()?).ok()?;
        let empty = info.get("empty").and_then(Value::as_bool).unwrap_or(false);
        let bytes = if empty { Vec::new() } else { fs::read(dir.join("autosave.litematic")).unwrap_or_default() };
        let int3 = |v: Option<&Value>| -> Option<[i32; 3]> {
            let a = v?.as_array()?;
            Some([a.first()?.as_i64()? as i32, a.get(1)?.as_i64()? as i32, a.get(2)?.as_i64()? as i32])
        };
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
        let doc = info.get("doc").map(|d| SavedDoc { name: text(d.get("name")), author: text(d.get("author")), description: text(d.get("description")) });
        let camera = info.get("camera").and_then(|c| {
            let t = c.get("target")?.as_array()?;
            Some(Camera {
                target: [t.first()?.as_f64()?, t.get(1)?.as_f64()?, t.get(2)?.as_f64()?],
                yaw: c.get("yaw")?.as_f64()?,
                pitch: c.get("pitch")?.as_f64()?,
                distance: c.get("distance")?.as_f64()?,
            })
        });
        Some(Autosave { bytes, origin: int3(info.get("origin")).unwrap_or([0, 0, 0]), doc, camera })
    }

    /// Writes the autosave. With `bytes` of `None` the build file is left as it is and only the
    /// notes next to it are renewed (the camera moved, the name changed).
    pub fn save_autosave(&self, bytes: Option<&[u8]>, empty: bool, origin: [i32; 3], doc: &Doc, camera: &Camera) -> io::Result<()> {
        let Some(dir) = self.data_dir.as_ref() else { return Ok(()) };
        if let Some(bytes) = bytes {
            if empty {
                let _ = fs::remove_file(dir.join("autosave.litematic"));
            } else {
                write_atomically(&dir.join("autosave.litematic"), bytes)?;
            }
        }
        let info = json!({
            "empty": empty,
            "origin": origin,
            "doc": { "name": doc.name, "author": doc.author, "description": doc.description },
            "camera": { "target": camera.target, "yaw": camera.yaw, "pitch": camera.pitch, "distance": camera.distance },
        });
        write_atomically(&dir.join("autosave.json"), &serde_json::to_vec_pretty(&info).unwrap_or_default())
    }
}

/// Writes a file so that a crash half-way leaves the old one in place.
pub fn write_atomically(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, file)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedDoc {
    pub name: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Autosave {
    /// The build as a Litematica schematic; empty when there were no blocks.
    pub bytes: Vec<u8>,
    /// Where the schematic's first corner stands in the world.
    pub origin: [i32; 3],
    pub doc: Option<SavedDoc>,
    pub camera: Option<Camera>,
}

/// The settings file's content. Block states are written as their keys, such as `minecraft:oak_stairs[facing=north]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedSettings {
    pub hotbar: Vec<String>,
    pub slot: Option<usize>,
    pub recent: Vec<String>,
    pub options: Option<ToolOptions>,
    pub target: Option<String>,
    pub author: Option<String>,
    pub grid_visible: Option<bool>,
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).map(|list| list.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

impl SavedSettings {
    pub fn from_json(v: &Value) -> SavedSettings {
        let options = v.get("options").and_then(Value::as_object).map(|o| {
            let mut out = ToolOptions::default();
            let flag = |key: &str, into: &mut bool| {
                if let Some(b) = o.get(key).and_then(Value::as_bool) {
                    *into = b;
                }
            };
            flag("autoOrient", &mut out.auto_orient);
            flag("autoConnect", &mut out.auto_connect);
            flag("shapeCentered", &mut out.shape_centered);
            flag("extrudeSameBlock", &mut out.extrude_same_block);
            flag("pasteAir", &mut out.paste_air);
            if let Some(n) = o.get("brushSize").and_then(Value::as_i64) {
                out.brush_size = n.clamp(1, 32) as i32;
            }
            let text = |key: &str| o.get(key).and_then(Value::as_str);
            if let Some(s) = text("brushShape").and_then(BrushShape::from_id) {
                out.brush_shape = s;
            }
            if let Some(m) = text("brushMode").and_then(BrushMode::from_id) {
                out.brush_mode = m;
            }
            if let Some(k) = text("shapeKind").and_then(ShapeKind::from_id) {
                out.shape_kind = k;
            }
            if let Some(f) = text("shapeFill").and_then(ShapeFill::from_id) {
                out.shape_fill = f;
            }
            if let Some(m) = text("fillMode").and_then(FillMode::from_id) {
                out.fill_mode = m;
            }
            out
        });
        SavedSettings {
            hotbar: strings(v.get("hotbar")),
            slot: v.get("slot").and_then(Value::as_u64).map(|n| n as usize),
            recent: strings(v.get("recent")),
            options,
            target: v.get("target").and_then(Value::as_str).map(str::to_string),
            author: v.get("author").and_then(Value::as_str).map(str::to_string),
            grid_visible: v.get("gridVisible").and_then(Value::as_bool),
        }
    }

    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("hotbar".into(), json!(self.hotbar));
        if let Some(slot) = self.slot {
            out.insert("slot".into(), json!(slot));
        }
        out.insert("recent".into(), json!(self.recent));
        if let Some(o) = &self.options {
            out.insert(
                "options".into(),
                json!({
                    "autoOrient": o.auto_orient,
                    "autoConnect": o.auto_connect,
                    "brushSize": o.brush_size,
                    "brushShape": o.brush_shape.id(),
                    "brushMode": o.brush_mode.id(),
                    "shapeKind": o.shape_kind.id(),
                    "shapeFill": o.shape_fill.id(),
                    "shapeCentered": o.shape_centered,
                    "fillMode": o.fill_mode.id(),
                    "extrudeSameBlock": o.extrude_same_block,
                    "pasteAir": o.paste_air,
                }),
            );
        }
        if let Some(target) = &self.target {
            out.insert("target".into(), json!(target));
        }
        if let Some(author) = &self.author {
            out.insert("author".into(), json!(author));
        }
        if let Some(grid) = self.grid_visible {
            out.insert("gridVisible".into(), json!(grid));
        }
        Value::Object(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let settings = SavedSettings {
            hotbar: vec!["minecraft:stone".into(), "minecraft:oak_stairs[facing=north]".into()],
            slot: Some(3),
            recent: vec!["minecraft:glass".into()],
            options: Some(ToolOptions { brush_size: 7, brush_mode: BrushMode::Paint, shape_kind: ShapeKind::Cone, paste_air: true, ..ToolOptions::default() }),
            target: Some("1.21.4".into()),
            author: Some("someone".into()),
            grid_visible: Some(false),
        };
        assert_eq!(SavedSettings::from_json(&settings.to_json()), settings);
    }

    #[test]
    fn broken_settings_fall_back_to_defaults() {
        let s = SavedSettings::from_json(&json!({ "hotbar": 3, "options": { "brushSize": "big", "brushShape": "star" }, "slot": -1 }));
        assert!(s.hotbar.is_empty());
        assert_eq!(s.slot, None);
        assert_eq!(s.options, Some(ToolOptions::default()));
    }
}
