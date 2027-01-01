use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};

use super::Reply;
use super::walk::{Item, Limit, walk};
use crate::guard::Guard;
use crate::{Watch, dates};

const MOST_TEXT: u64 = 8 << 20;
const MOST_LINES: usize = 3;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    path: PathBuf,
    name: Option<String>,
    kind: Option<Wanted>,
    min_size: Option<u64>,
    max_size: Option<u64>,
    modified_after: Option<String>,
    modified_before: Option<String>,
    text: Option<String>,
    limit: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Wanted {
    File,
    Folder,
}

pub fn search(guard: &Guard, ask: &Search, watch: Watch) -> Result<Reply, String> {
    let folder = guard.look(&ask.path)?;
    let date = |text: &Option<String>| text.as_deref().map(dates::parse).transpose();
    let (after, before) = (date(&ask.modified_after)?, date(&ask.modified_before)?);
    let name = ask.name.as_ref().map(|name| name.to_lowercase());
    let text = ask.text.as_ref().map(|text| text.to_lowercase());
    if text.as_ref().is_some_and(String::is_empty) {
        return Err("text is empty".into());
    }
    let only_files = text.is_some() || ask.min_size.is_some() || ask.max_size.is_some();
    let fits = |item: &Item| {
        let size = item.meta.len();
        let wanted = match ask.kind {
            Some(Wanted::File) => item.file,
            Some(Wanted::Folder) => item.folder,
            None => true,
        };
        wanted
            && (item.file || !only_files)
            && ask.min_size.is_none_or(|least| size >= least)
            && ask.max_size.is_none_or(|most| size <= most)
            && (after.is_none() || item.modified() >= after)
            && (before.is_none() || item.modified().is_some_and(|at| Some(at) < before))
            && name.as_ref().is_none_or(|name| {
                let own = item.path.file_name().unwrap_or_default();
                name_fits(&own.to_string_lossy().to_lowercase(), name)
            })
    };
    let most = ask.limit.unwrap_or(100).clamp(1, 1000);
    let mut found = Vec::new();
    let mut more = false;
    let mut limit = Limit::new(watch);
    let unread = walk(guard, &folder, &mut limit, &mut |item| {
        if !fits(item) {
            return Ok(true);
        }
        let lines = text.as_ref().map(|text| lines_with(item, text));
        if lines.as_ref().is_some_and(Vec::is_empty) {
            return Ok(true);
        }
        if found.len() == most {
            more = true;
            return Ok(false);
        }
        found.push(row(item, lines));
        Ok(true)
    })?;
    let mut data = json!({"folder": folder.to_string_lossy(), "found": found});
    if more {
        data["more"] = "There are more results. Narrow the search or raise limit.".into();
    }
    if limit.reached {
        data["incomplete"] =
            "This took too long and stopped early. Search a smaller folder.".into();
    }
    if unread > 0 {
        data["folders_not_readable"] = unread.into();
    }
    Ok(data.into())
}

fn row(item: &Item, lines: Option<Vec<Value>>) -> Value {
    let mut row = json!({"path": item.path.to_string_lossy()});
    if item.folder {
        row["folder"] = true.into();
    } else {
        row["size"] = item.meta.len().into();
    }
    if let Some(at) = item.modified() {
        row["modified"] = dates::text(at).into();
    }
    if let Some(lines) = lines {
        row["lines"] = lines.into();
    }
    row
}

/// The first lines of a text file that hold `text`, which is in lower case.
fn lines_with(item: &Item, text: &str) -> Vec<Value> {
    if item.meta.len() > MOST_TEXT {
        return Vec::new();
    }
    let Some(content) = read_text(item.path) else {
        return Vec::new();
    };
    let lines = content.lines().enumerate();
    lines
        .filter(|(_, line)| line.to_lowercase().contains(text))
        .take(MOST_LINES)
        .map(|(at, line)| {
            let short: String = line.trim().chars().take(200).collect();
            json!({"line": at + 1, "text": short})
        })
        .collect()
}

fn read_text(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    let file = File::open(path).ok()?;
    file.take(MOST_TEXT).read_to_end(&mut bytes).ok()?;
    let start = &bytes[..bytes.len().min(8192)];
    (!start.contains(&0)).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// `*` stands for any text and `?` for one character. Without them, part of the name is enough.
fn name_fits(name: &str, pattern: &str) -> bool {
    if !pattern.contains(['*', '?']) {
        return name.contains(pattern);
    }
    let name: Vec<char> = name.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut n, mut p) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => {
                n += 1;
                p += 1;
            }
            _ => match &mut star {
                Some((at, from)) => {
                    *from += 1;
                    n = *from;
                    p = *at + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::name_fits;

    #[test]
    fn names() {
        for (name, pattern) in [
            ("photo.jpg", "*.jpg"),
            ("photo.jpg", "oto"),
            ("photo.jpg", "p?oto.*"),
            ("a.b.c", "*.c"),
            ("aaab", "*a*b"),
            ("", "*"),
            ("写真.jpg", "?真*"),
        ] {
            assert!(name_fits(name, pattern), "{name} {pattern}");
        }
        for (name, pattern) in [
            ("photo.jpg", "*.png"),
            ("photo.jpg", "?.jpg"),
            ("photo.jpg", "photo"),
            ("photo.jpg", "photo?"),
        ] {
            assert_eq!(
                name_fits(name, pattern),
                pattern == "photo",
                "{name} {pattern}"
            );
        }
    }
}
