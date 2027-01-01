//! What is open in Nabu's window, for agents that ask.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use nabu_engine::{Folders, text};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

const MOST: usize = 1000;

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// Which window this is from.
    window: u32,
    #[serde(with = "text")]
    pub folder: PathBuf,
    /// Up to a thousand items.
    pub items: Vec<Item>,
    pub total: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Item(pub PathBuf);

impl Serialize for Item {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        text::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for Item {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        text::deserialize(deserializer).map(Self)
    }
}

/// Says what is open, for as long as the window lives.
pub struct Publisher {
    folder: PathBuf,
    /// Every open window shares this lock.
    _lock: File,
}

impl Publisher {
    pub fn new(folders: &Folders) -> io::Result<Self> {
        fs::create_dir_all(&folders.state)?;
        let lock = private(&folders.state.join("window.lock"), false)?;
        lock.lock_shared()?;
        Ok(Self {
            folder: folders.state.clone(),
            _lock: lock,
        })
    }

    pub fn publish(&self, folder: &Path, selected: &[PathBuf]) -> io::Result<()> {
        let selection = Selection {
            window: std::process::id(),
            folder: folder.to_path_buf(),
            items: selected.iter().take(MOST).cloned().map(Item).collect(),
            total: selected.len(),
        };
        let new = self.folder.join(format!("window.{}", std::process::id()));
        private(&new, true)?.write_all(&serde_json::to_vec(&selection)?)?;
        fs::rename(&new, self.folder.join("window.json"))
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        let path = self.folder.join("window.json");
        let last = fs::read(&path).ok();
        let last = last.and_then(|text| serde_json::from_slice::<Selection>(&text).ok());
        if last.is_some_and(|last| last.window == std::process::id()) {
            let _ = fs::remove_file(path);
        }
    }
}

/// What the window that was used last shows. `None` when there is none.
pub fn current(folders: &Folders) -> Option<Selection> {
    let lock = private(&folders.state.join("window.lock"), false).ok()?;
    if lock.try_lock().is_ok() {
        return None;
    }
    let text = fs::read(folders.state.join("window.json")).ok()?;
    serde_json::from_slice(&text).ok()
}

fn private(path: &Path, empty: bool) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(empty);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_while_a_window_is_open() {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders {
            home: root.path().into(),
            config: root.path().join("config"),
            state: root.path().join("state"),
            trash: root.path().join("trash"),
        };
        assert_eq!(current(&folders), None);
        let window = Publisher::new(&folders).unwrap();
        let item = root.path().join("a b.txt");
        window
            .publish(root.path(), std::slice::from_ref(&item))
            .unwrap();
        let now = current(&folders).unwrap();
        assert_eq!((now.folder, now.total), (root.path().into(), 1));
        assert_eq!(now.items, [Item(item)]);
        drop(window);
        assert_eq!(current(&folders), None);
    }
}
