use std::collections::HashMap;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use super::Reply;
use super::walk::{Limit, Names, walk};
use crate::Watch;
use crate::guard::Guard;

const MOST_ENTRIES: usize = 50;
const MOST_FILES: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    path: PathBuf,
}

#[derive(Default)]
struct Sum {
    size: u64,
    files: u64,
    folder: bool,
}

pub fn disk_usage(guard: &Guard, ask: &Usage, watch: Watch) -> Result<Reply, String> {
    let folder = guard.look(&ask.path)?;
    let mut sums: HashMap<PathBuf, Sum> = HashMap::new();
    let mut biggest: Vec<(u64, PathBuf)> = Vec::new();
    let mut known = Names::default();
    let mut limit = Limit::new(watch);
    let unread = walk(guard, &folder, &mut limit, &mut |item| {
        let below = item.path.strip_prefix(&folder).unwrap_or(item.path);
        let top = below.iter().next().unwrap_or_default();
        let direct = below.as_os_str() == top;
        if !sums.contains_key(top.as_ref() as &std::path::Path) {
            sums.insert(top.into(), Sum::default());
        }
        let Some(sum) = sums.get_mut(top.as_ref() as &std::path::Path) else {
            return Ok(true);
        };
        sum.folder |= direct && item.folder;
        if item.file && known.is_first(&item.meta) {
            let size = item.meta.len();
            sum.size += size;
            sum.files += 1;
            if biggest.len() < MOST_FILES || biggest.last().is_some_and(|(s, _)| *s < size) {
                let at = biggest.partition_point(|(s, _)| *s >= size);
                biggest.insert(at, (size, item.path.to_path_buf()));
                biggest.truncate(MOST_FILES);
            }
        }
        Ok(true)
    })?;
    let size: u64 = sums.values().map(|s| s.size).sum();
    let files: u64 = sums.values().map(|s| s.files).sum();
    let mut entries: Vec<_> = sums.into_iter().collect();
    entries.sort_by(|(a, x), (b, y)| y.size.cmp(&x.size).then_with(|| a.cmp(b)));
    let count = entries.len();
    let row = |(name, sum): &(PathBuf, Sum)| {
        let mut row = json!({"name": name.to_string_lossy(), "size": sum.size});
        if sum.folder {
            row["files"] = sum.files.into();
        }
        row
    };
    let rows: Vec<Value> = entries.iter().take(MOST_ENTRIES).map(row).collect();
    let biggest: Vec<Value> = biggest
        .iter()
        .map(|(size, path)| json!({"path": path.to_string_lossy(), "size": size}))
        .collect();
    let mut data = json!({
        "folder": folder.to_string_lossy(),
        "size": size,
        "files": files,
        "entries": rows,
        "biggest_files": biggest,
    });
    if count > MOST_ENTRIES {
        data["smaller_entries_left_out"] = (count - MOST_ENTRIES).into();
    }
    if limit.reached {
        data["incomplete"] =
            "This took too long and stopped early. Ask for a smaller folder.".into();
    }
    if unread > 0 {
        data["folders_not_readable"] = unread.into();
    }
    Ok(data.into())
}
