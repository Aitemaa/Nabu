use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Reply;
use super::walk::{Limit, by_size};
use crate::Watch;
use crate::guard::Guard;

const MOST_GROUPS: usize = 50;
const MOST_PATHS: usize = 20;
const START: u64 = 64 << 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Duplicates {
    path: PathBuf,
    min_size: Option<u64>,
}

pub fn find(guard: &Guard, ask: &Duplicates, watch: Watch) -> Result<Reply, String> {
    let folder = guard.look(&ask.path)?;
    let mut limit = Limit::new(watch);
    let smallest = ask.min_size.unwrap_or(1).max(1);
    let mut sizes: Vec<_> = by_size(guard, &folder, smallest, &mut limit)?
        .into_iter()
        .filter(|(_, paths)| paths.len() > 1)
        .collect();
    sizes.sort_by_key(|(size, paths)| std::cmp::Reverse(size * (paths.len() as u64 - 1)));
    let mut groups = Vec::new();
    for (size, paths) in sizes {
        for paths in same(paths, START, &mut limit)? {
            if size <= START {
                groups.push((size, paths));
            } else {
                let whole = same(paths, u64::MAX, &mut limit)?;
                groups.extend(whole.into_iter().map(|paths| (size, paths)));
            }
        }
    }
    let wasted = |(size, paths): &(u64, Vec<PathBuf>)| size * (paths.len() as u64 - 1);
    groups.sort_by_key(|group| std::cmp::Reverse(wasted(group)));
    let shown: Vec<Value> = groups
        .iter()
        .take(MOST_GROUPS)
        .map(|(size, paths)| {
            let some = paths.iter().take(MOST_PATHS);
            let some: Vec<_> = some.map(|p| p.to_string_lossy()).collect();
            json!({"size": size, "count": paths.len(), "paths": some})
        })
        .collect();
    let mut data = json!({
        "folder": folder.to_string_lossy(),
        "groups": groups.len(),
        "wasted": groups.iter().map(wasted).sum::<u64>(),
        "duplicates": shown,
    });
    if limit.reached {
        data["incomplete"] = "This took too long and stopped early. Raise min_size.".into();
    }
    Ok(data.into())
}

/// Splits files into groups whose first `length` bytes are the same.
fn same(paths: Vec<PathBuf>, length: u64, limit: &mut Limit) -> Result<Vec<Vec<PathBuf>>, String> {
    let mut groups: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
    for path in paths {
        match hash(&path, length, limit)? {
            Some(hash) => groups.entry(hash).or_default().push(path),
            None if limit.reached => break,
            None => {}
        }
    }
    let mut groups: Vec<_> = groups.into_values().filter(|g| g.len() > 1).collect();
    groups.iter_mut().for_each(|group| group.sort());
    groups.sort();
    Ok(groups)
}

/// `None` when the file cannot be read or the time is up.
fn hash(path: &Path, length: u64, limit: &mut Limit) -> Result<Option<[u8; 32]>, String> {
    let Ok(file) = File::open(path) else {
        return Ok(None);
    };
    let mut file = file.take(length);
    let mut hash = Sha256::new();
    let mut buffer = vec![0; (length.min(1 << 20)) as usize];
    loop {
        if !limit.go_on(0)? {
            return Ok(None);
        }
        match file.read(&mut buffer) {
            Ok(0) => return Ok(Some(hash.finalize().into())),
            Ok(n) => hash.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Ok(None),
        }
    }
}
