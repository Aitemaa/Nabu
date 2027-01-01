//! Windows terminals leave `*.jpg` to the program.

use std::path::{Path, PathBuf};

use nabu_engine::{list, shown};

/// Replaces each item that has `*` or `?` in its name by the files and folders it stands for.
pub fn expand(items: Vec<PathBuf>) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item.file_name().unwrap_or_default().to_string_lossy();
        if !name.contains(['*', '?']) {
            out.push(item);
            continue;
        }
        let folder = item.parent().unwrap_or(Path::new(""));
        let here = folder.as_os_str().is_empty();
        let entries =
            list(if here { Path::new(".") } else { folder }).map_err(|e| e.to_string())?;
        let before = out.len();
        let found = entries.iter().filter(|e| !e.hidden);
        out.extend(
            found
                .filter(|e| matches(&name, &e.name.to_string_lossy()))
                .map(|e| folder.join(&e.name)),
        );
        if out.len() == before {
            return Err(format!("nothing matches {}", shown(&item)));
        }
    }
    Ok(out)
}

/// Like in Windows, case does not matter and `*.*` is everything.
fn matches(pattern: &str, name: &str) -> bool {
    let pattern = if pattern == "*.*" { "*" } else { pattern };
    let lower = |text: &str| {
        text.chars()
            .flat_map(char::to_lowercase)
            .collect::<Vec<_>>()
    };
    let (pattern, name) = (lower(pattern), lower(name));
    let (mut p, mut n) = (0, 0);
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => {
                let Some((at, tried)) = star else {
                    return false;
                };
                star = Some((at, tried + 1));
                p = at + 1;
                n = tried + 1;
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, name, expected) in [
            ("*.jpg", "Photo 1.JPG", true),
            ("*.jpg", "photo.jpg.txt", false),
            ("*.*", "folder", true),
            ("*", "a", true),
            ("a*b*c", "a-b-b-c", true),
            ("a*b*c", "a-b-b", false),
            ("photo ?.jpg", "photo 1.jpg", true),
            ("photo ?.jpg", "photo 10.jpg", false),
            ("?", "", false),
            ("a**", "a", true),
            ("[1].txt", "1.txt", false),
        ] {
            assert_eq!(matches(pattern, name), expected, "{pattern} {name}");
        }
    }

    #[test]
    fn files_are_found() {
        let root = tempfile::tempdir().unwrap();
        for name in ["a10.txt", "a2.txt", "b.jpg"] {
            std::fs::write(root.path().join(name), "").unwrap();
        }
        let at = |name: &str| root.path().join(name);
        assert_eq!(
            expand(vec![at("b.jpg"), at("*.txt")]).unwrap(),
            [at("b.jpg"), at("a2.txt"), at("a10.txt")]
        );
        assert!(expand(vec![at("*.png")]).is_err());
        assert_eq!(expand(vec![at("missing")]).unwrap(), [at("missing")]);
    }
}
