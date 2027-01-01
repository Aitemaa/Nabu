use std::fs;

use nabu_engine::Folders;
use nabu_ui::{Column, HEIGHT, Look, MIN_HEIGHT, MIN_WIDTH, WIDTH};
use serde::{Deserialize, Serialize};

/// How the window was left the last time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    hidden: bool,
    grid: bool,
    order: String,
    reverse: bool,
    width: u32,
    height: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hidden: false,
            grid: false,
            order: "name".to_string(),
            reverse: false,
            width: WIDTH,
            height: HEIGHT,
        }
    }
}

impl Settings {
    pub fn load(folders: &Folders) -> Self {
        fs::read(folders.config.join("window.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or_default()
    }

    pub fn look(&self) -> Look {
        Look {
            hidden: self.hidden,
            grid: self.grid,
            column: match self.order.as_str() {
                "modified" => Column::Modified,
                "size" => Column::Size,
                _ => Column::Name,
            },
            reverse: self.reverse,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (
            self.width.clamp(MIN_WIDTH, 10_000),
            self.height.clamp(MIN_HEIGHT, 10_000),
        )
    }

    pub fn store(&self, folders: &Folders, look: &Look, (width, height): (u32, u32)) {
        let order = match look.column {
            Column::Name => "name",
            Column::Modified => "modified",
            Column::Size => "size",
        };
        let new = Self {
            hidden: look.hidden,
            grid: look.grid,
            order: order.to_string(),
            reverse: look.reverse,
            width,
            height,
        };
        if new == *self {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(&new) {
            let _ = fs::create_dir_all(&folders.config);
            let _ = fs::write(folders.config.join("window.json"), text);
        }
    }
}
