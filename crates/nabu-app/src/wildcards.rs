//! Windows terminals leave `*.jpg` to the program.

use std::path::{Path, PathBuf};

use nabu_engine::{list, shown, spelled};

/// Gives each item the name it has on the disk, and replaces each one that has `*` or `?` in its name by the files and folders it stands for,
/// except the folder `to` that they go into.
pub fn expand(items: Vec<PathBuf>, to: Option<&Path>) -> Result<Vec<PathBuf>, String> {
    let to = to.and_then(|to| to.canonicalize().ok());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item.file_name().unwrap_or_default().to_string_lossy();
        if !name.contains(['*', '?']) {
            out.push(spelled(item));
            continue;
        }
        let folder = item.parent().unwrap_or(Path::new(""));
        let here = folder.as_os_str().is_empty();
        let entries = list(if here { Path::new(".") } else { folder });
        let before = out.len();
        for entry in entries.map_err(|e| e.to_string())? {
            let path = folder.join(&entry.name);
            let is_target = || entry.folder && to.is_some() && path.canonicalize().ok() == to;
            if !entry.hidden && matches(&name, &entry.name.to_string_lossy()) && !is_target() {
                out.push(path);
            }
        }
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
            expand(vec![at("b.jpg"), at("*.txt")], None).unwrap(),
            [at("b.jpg"), at("a2.txt"), at("a10.txt")]
        );
        assert!(expand(vec![at("*.png")], None).is_err());
        assert_eq!(expand(vec![at("missing")], None).unwrap(), [at("missing")]);
        std::fs::create_dir(at("bin")).unwrap();
        assert_eq!(expand(vec![at("b*")], None).unwrap().len(), 2);
        let to = at("bin/");
        assert_eq!(expand(vec![at("b*")], Some(&to)).unwrap(), [at("b.jpg")]);
    }
}
