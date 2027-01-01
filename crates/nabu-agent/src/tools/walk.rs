use std::collections::HashMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::Watch;
use crate::guard::Guard;

const MOST_ITEMS: u64 = 1_000_000;
const MOST_TIME: Duration = Duration::from_secs(30);

pub struct Item<'a> {
    pub path: &'a Path,
    pub folder: bool,
    pub file: bool,
    pub meta: Metadata,
}

impl Item<'_> {
    pub fn modified(&self) -> Option<u64> {
        let since = self.meta.modified().ok()?.duration_since(UNIX_EPOCH);
        since.ok().map(|d| d.as_secs())
    }
}

/// Stops tools that take too long, so that an agent gets part of an answer instead of none.
pub struct Limit<'a> {
    watch: Watch<'a>,
    started: Instant,
    seen: u64,
    pub reached: bool,
}

impl<'a> Limit<'a> {
    pub fn new(watch: Watch<'a>) -> Self {
        Self {
            watch,
            started: Instant::now(),
            seen: 0,
            reached: false,
        }
    }

    /// Call this often. The error means that the agent no longer wants an answer.
    pub fn go_on(&mut self, items: u64) -> Result<bool, String> {
        let before = self.seen;
        self.seen += items;
        if items == 0 || before / 512 != self.seen / 512 {
            if (self.watch)(self.seen as f64, None).is_break() {
                return Err("cancelled".into());
            }
            self.reached |= self.started.elapsed() > MOST_TIME;
        }
        self.reached |= self.seen > MOST_ITEMS;
        Ok(!self.reached)
    }
}

/// Visits everything below a folder that agents can see, without following links. `visit` says
/// whether to go on. Returns the folders that could not be read.
pub fn walk(
    guard: &Guard,
    folder: &Path,
    limit: &mut Limit,
    visit: &mut dyn FnMut(&Item) -> Result<bool, String>,
) -> Result<usize, String> {
    let mut unread = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            unread += 1;
            continue;
        };
        for entry in entries.flatten() {
            if !limit.go_on(1)? {
                return Ok(unread);
            }
            let path = entry.path();
            if guard.is_private(&path, &entry.file_name()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let item = Item {
                path: &path,
                folder: meta.is_dir(),
                file: meta.is_file(),
                meta,
            };
            if !visit(&item)? {
                return Ok(unread);
            }
            if item.folder {
                folders.push(path);
            }
        }
    }
    Ok(unread)
}

/// Every file below a folder by size.
pub fn by_size(
    guard: &Guard,
    folder: &Path,
    smallest: u64,
    limit: &mut Limit,
) -> Result<HashMap<u64, Vec<PathBuf>>, String> {
    let mut sizes: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    let mut known = Names::default();
    walk(guard, folder, limit, &mut |item| {
        let size = item.meta.len();
        if item.file && size >= smallest && known.is_first(&item.meta) {
            sizes.entry(size).or_default().push(item.path.to_path_buf());
        }
        Ok(true)
    })?;
    Ok(sizes)
}

/// Notices files that have several names, which take their space only once.
#[derive(Default)]
pub struct Names {
    #[cfg(unix)]
    seen: std::collections::HashSet<(u64, u64)>,
}

impl Names {
    #[cfg(unix)]
    pub fn is_first(&mut self, meta: &Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() < 2 || self.seen.insert((meta.dev(), meta.ino()))
    }

    #[cfg(windows)]
    pub fn is_first(&mut self, _: &Metadata) -> bool {
        true
    }
}
