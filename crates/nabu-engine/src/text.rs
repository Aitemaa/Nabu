//! Paths as text: safe to print, and safe to store even when they are not valid Unicode.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The path with characters that could disguise it on a screen replaced.
pub fn shown(path: &Path) -> String {
    printable(&path.to_string_lossy())
}

/// Whether `path` is `folder` or in it. Both have to be resolved.
#[cfg(unix)]
pub fn inside(path: &Path, folder: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let folder = folder.as_os_str().as_bytes();
    let rest = path.as_os_str().as_bytes().strip_prefix(folder);
    rest.is_some_and(|rest| matches!(rest.first(), None | Some(b'/')) || folder.ends_with(b"/"))
}

#[cfg(windows)]
pub fn inside(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder)
}

/// The folder and the name of a path, like `parent` and `file_name`, which are slow on long lists.
#[cfg(unix)]
pub fn split(path: &Path) -> Option<(&Path, &OsStr)> {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    let slash = bytes.iter().rposition(|b| *b == b'/');
    let (folder, name) = slash.map_or((&[][..], bytes), |at| (&bytes[..at], &bytes[at + 1..]));
    if folder.is_empty() || folder.ends_with(b"/") || matches!(name, b"" | b"." | b"..") {
        return Some((path.parent()?, path.file_name()?));
    }
    Some((
        Path::new(OsStr::from_bytes(folder)),
        OsStr::from_bytes(name),
    ))
}

#[cfg(windows)]
pub fn split(path: &Path) -> Option<(&Path, &OsStr)> {
    Some((path.parent()?, path.file_name()?))
}

pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if hides(c) { '\u{fffd}' } else { c })
        .collect()
}

fn hides(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Text(String),
    Units { units: Vec<u16> },
}

pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    let stored = match path.to_str() {
        Some(text) => Stored::Text(text.to_string()),
        None => Stored::Units {
            units: to_units(path),
        },
    };
    stored.serialize(serializer)
}

pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
    Ok(match Stored::deserialize(deserializer)? {
        Stored::Text(text) => text.into(),
        Stored::Units { units } => from_units(&units).into(),
    })
}

#[cfg(unix)]
fn to_units(path: &Path) -> Vec<u16> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|b| (*b).into())
        .collect()
}

#[cfg(unix)]
fn from_units(units: &[u16]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(units.iter().map(|u| *u as u8).collect())
}

#[cfg(windows)]
fn to_units(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().collect()
}

#[cfg(windows)]
fn from_units(units: &[u16]) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disguises_are_replaced() {
        assert_eq!(
            printable("a\nb\u{202e}gpj.exe"),
            "a\u{fffd}b\u{fffd}gpj.exe"
        );
        assert_eq!(printable("Fotografía 写真.jpg"), "Fotografía 写真.jpg");
    }

    #[test]
    fn split_is_the_same_as_the_slow_way() {
        for path in [
            "/", "/a", "/a/b", "/a//b", "/a/b/", "/a/.", "/a/..", "a", "a/b", "", "//a",
        ] {
            let path = Path::new(path);
            assert_eq!(split(path), path.parent().zip(path.file_name()), "{path:?}");
        }
    }

    #[test]
    fn units_round_trip() {
        #[cfg(unix)]
        let odd = from_units(&[b'/'.into(), 0xff, b'x'.into()]);
        #[cfg(windows)]
        let odd = from_units(&[0x43, 0x3a, 0x5c, 0xd800, 0x78]);
        let path = PathBuf::from(odd);
        assert!(path.to_str().is_none());
        assert_eq!(PathBuf::from(from_units(&to_units(&path))), path);
    }
}
