//! The `$I` files in which the Recycle Bin notes where an item came from.

use std::path::PathBuf;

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
    fn broken_files() {
        let whole = info(2, r"C:\a");
        assert_eq!(origin(&whole[..whole.len() - 1]), None);
        assert_eq!(origin(&info(3, r"C:\a")), None);
        assert_eq!(origin(&[]), None);
    }
}
