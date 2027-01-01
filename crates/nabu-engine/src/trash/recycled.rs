//! The `$I` files in which the Recycle Bin notes where an item came from.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The note for an item that is trashed now.
pub fn note(path: &Path, size: u64, now: SystemTime) -> Vec<u8> {
    const FROM_1601_TO_1970: Duration = Duration::from_secs(11_644_473_600);
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default() + FROM_1601_TO_1970;
    let ticks = u64::try_from(since.as_nanos() / 100).unwrap_or(0);
    let mut units = to_units(path);
    units.push(0);
    let mut out = Vec::with_capacity(28 + units.len() * 2);
    out.extend(2_u64.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(ticks.to_le_bytes());
    out.extend((units.len() as u32).to_le_bytes());
    out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    out
}

/// The ending that Windows also gives to the stored item, with its dot.
pub fn ending(name: &str) -> &str {
    let dot = name.rfind('.').filter(|at| !name[*at..].contains(' '));
    dot.map_or("", |at| &name[at..])
}

pub fn origin(info: &[u8]) -> Option<PathBuf> {
    let number = |at: usize, size: usize| {
        let bytes = info.get(at..at + size)?;
        Some(
            bytes
                .iter()
                .rev()
                .fold(0_u64, |n, b| n << 8 | u64::from(*b)),
        )
    };
    let text = match number(0, 8)? {
        1 => info.get(24..)?,
        2 => {
            let units = usize::try_from(number(24, 4)?).ok()?;
            info.get(28..)?.get(..units.checked_mul(2)?)?
        }
        _ => return None,
    };
    let units: Vec<u16> = text
        .as_chunks()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .take_while(|u| *u != 0)
        .collect();
    from_units(&units)
}

#[cfg(windows)]
fn to_units(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().collect()
}

#[cfg(not(windows))]
fn to_units(path: &Path) -> Vec<u16> {
    path.to_string_lossy().encode_utf16().collect()
}

#[cfg(windows)]
fn from_units(units: &[u16]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    Some(std::ffi::OsString::from_wide(units).into())
}

#[cfg(not(windows))]
fn from_units(units: &[u16]) -> Option<PathBuf> {
    String::from_utf16(units).ok().map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(version: u8, path: &str) -> Vec<u8> {
        let mut units: Vec<u16> = path.encode_utf16().collect();
        units.push(0);
        let mut out = vec![version, 0, 0, 0, 0, 0, 0, 0];
        out.extend([7; 16]);
        if version == 2 {
            out.extend(u32::try_from(units.len()).unwrap().to_le_bytes());
        } else {
            units.resize(260, 0);
        }
        out.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        out
    }

    #[test]
    fn both_versions() {
        let path = r"C:\Users\k\写真.jpg";
        assert_eq!(origin(&info(1, path)), Some(path.into()));
        assert_eq!(origin(&info(2, path)), Some(path.into()));
    }

    #[test]
    fn notes_can_be_read_back() {
        let path = Path::new(r"C:\Users\k\写真.jpg");
        let now = UNIX_EPOCH + Duration::from_secs(1_798_848_000);
        let note = note(path, 300, now);
        assert_eq!(origin(&note), Some(path.into()));
        assert_eq!(note[8..16], 300_u64.to_le_bytes());
        assert_eq!(note[16..24], 134_433_216_000_000_000_u64.to_le_bytes());
    }

    #[test]
    fn endings() {
        for (name, ending_of) in [
            ("a.jpg", ".jpg"),
            ("a.tar.gz", ".gz"),
            (".gitignore", ".gitignore"),
            ("folder", ""),
            ("v1. final copy", ""),
        ] {
            assert_eq!(ending(name), ending_of);
        }
    }

    #[test]
    fn broken_files() {
        let whole = info(2, r"C:\a");
        assert_eq!(origin(&whole[..whole.len() - 1]), None);
        assert_eq!(origin(&info(3, r"C:\a")), None);
        assert_eq!(origin(&[]), None);
    }
}
