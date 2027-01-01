use std::ffi::OsString;
use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::path::Path;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::Error;
use crate::names;
use crate::view::Kind;

/// Below this many items, starting threads takes longer than it saves.
const PER_THREAD: usize = 1000;
const THREADS: usize = 4;

#[derive(Debug)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// Whether it opens as a folder, which a link can too.
    pub folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: Option<u64>,
    pub hidden: bool,
}

/// What is in a folder: folders first, then by name.
pub fn list(folder: &Path) -> Result<Vec<Entry>, Error> {
    let items = fs::read_dir(folder)
        .and_then(Iterator::collect::<io::Result<Vec<DirEntry>>>)
        .map_err(|e| Error::io(folder, e))?;
    let threads = (items.len() / PER_THREAD).clamp(1, THREADS);
    let part = items.len().div_ceil(threads).max(1);
    let mut entries = Vec::with_capacity(items.len());
    thread::scope(|scope| {
        let mut parts = items.chunks(part);
        let first = parts.next().unwrap_or_default();
        let others: Vec<_> = parts.map(|part| scope.spawn(|| look(part))).collect();
        entries.extend(look(first));
        for other in others {
            entries.extend(other.join().unwrap_or_default());
        }
    });

    let mut keys = Vec::with_capacity(entries.len() * 24);
    let mut order: Vec<_> = entries
        .into_iter()
        .map(|entry: Entry| {
            let start = keys.len();
            names::sort_key(&entry.name, &mut keys);
            (start..keys.len(), entry)
        })
        .collect();
    order.sort_unstable_by(|(a, left), (b, right)| {
        right
            .folder
            .cmp(&left.folder)
            .then_with(|| keys[a.clone()].cmp(&keys[b.clone()]))
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(order.into_iter().map(|(_, entry)| entry).collect())
}

/// Leaves out what disappeared in the meantime.
fn look(items: &[DirEntry]) -> Vec<Entry> {
    items.iter().filter_map(entry).collect()
}

impl Entry {
    /// `None` when it disappeared in the meantime.
    pub fn of(item: &DirEntry) -> Option<Self> {
        entry(item)
    }
}

fn entry(item: &DirEntry) -> Option<Entry> {
    let meta = item.metadata().ok()?;
    let kind = Kind::of(&meta);
    let name = item.file_name();
    Some(Entry {
        kind,
        folder: kind == Kind::Folder || (kind == Kind::Link && item.path().is_dir()),
        size: if kind == Kind::File { meta.len() } else { 0 },
        modified: meta.modified().ok().and_then(seconds),
        hidden: hidden(&name, &meta),
        name,
    })
}

fn seconds(time: SystemTime) -> Option<u64> {
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

#[cfg(unix)]
fn hidden(name: &OsString, _: &Metadata) -> bool {
    name.as_encoded_bytes().starts_with(b".")
}

#[cfg(windows)]
fn hidden(_: &OsString, meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
    meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN != 0
}
