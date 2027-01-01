use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Why a new file or folder cannot have this name on this system.
pub fn problem(name: &OsStr) -> Option<&'static str> {
    if cfg!(windows) {
        windows_problem(name)
    } else {
        (name.len() > 255).then_some("has a name that is too long")
    }
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn windows_problem(name: &OsStr) -> Option<&'static str> {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let text = name.to_string_lossy();
    if text.encode_utf16().count() > 255 {
        return Some("has a name that is too long");
    }
    if text.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c)) {
        return Some("has a character that Windows does not allow in names");
    }
    if text.ends_with([' ', '.']) {
        return Some("ends with a space or a dot, which Windows does not allow");
    }
    let stem = text.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|port| {
        stem.strip_prefix(port).is_some_and(|n| {
            let mut n = n.chars();
            matches!(n.next(), Some('1'..='9' | '¹' | '²' | '³')) && n.next().is_none()
        })
    });
    (numbered || DEVICES.contains(&stem.as_str())).then_some("has a name that Windows reserves")
}

/// `photo.jpg` becomes `photo (2).jpg`.
pub(crate) fn numbered(name: &OsStr, folder: bool, n: usize) -> OsString {
    let path = Path::new(name);
    let mut stem = path.file_stem().unwrap_or(name).to_os_string();
    let mut extension = path.extension().map(OsStr::to_os_string);
    if folder {
        stem = name.to_os_string();
        extension = None;
    } else if let (Some(ext), Some("tar")) = (
        &extension,
        Path::new(&stem).extension().and_then(OsStr::to_str),
    ) {
        let mut both = OsString::from("tar.");
        both.push(ext);
        extension = Some(both);
        stem = Path::new(&stem).file_stem().unwrap_or(&stem).to_os_string();
    }
    stem.push(format!(" ({n})"));
    if let Some(extension) = extension {
        stem.push(".");
        stem.push(extension);
    }
    stem
}

/// Sorts `2.jpg` before `10.jpg` and ignores case, unless the names are otherwise equal.
pub fn compare(a: &OsStr, b: &OsStr) -> Ordering {
    let key = |name| {
        let mut key = Vec::new();
        sort_key(name, &mut key);
        key
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

/// Appends bytes that compare the way the names should be sorted.
pub(crate) fn sort_key(name: &OsStr, key: &mut Vec<u8>) {
    let text = name.to_string_lossy();
    let mut rest = text.as_ref();
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() {
            let end = rest.find(|c: char| !c.is_ascii_digit());
            let (digits, after) = rest.split_at(end.unwrap_or(rest.len()));
            let digits = digits.trim_start_matches('0');
            key.push(b'0');
            key.extend((digits.len() as u32).to_be_bytes());
            key.extend(digits.as_bytes());
            rest = after;
        } else {
            if c.is_ascii() {
                key.push(c.to_ascii_lowercase() as u8);
            } else {
                let mut utf8 = [0; 4];
                for c in c.to_lowercase() {
                    key.extend(c.encode_utf8(&mut utf8).as_bytes());
                }
            }
            rest = &rest[c.len_utf8()..];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = ["b.txt", "10.jpg", "A.txt", "2.jpg", "a.txt", "002.jpg", "2"];
        names.sort_by(|a, b| compare(a.as_ref(), b.as_ref()));
        assert_eq!(
            names,
            ["2", "002.jpg", "2.jpg", "10.jpg", "A.txt", "a.txt", "b.txt"]
        );
    }

    #[test]
    fn numbered_names() {
        let n = |name: &str, folder| numbered(name.as_ref(), folder, 2);
        assert_eq!(n("photo.jpg", false), "photo (2).jpg");
        assert_eq!(n("a.tar.gz", false), "a (2).tar.gz");
        assert_eq!(n(".bashrc", false), ".bashrc (2)");
        assert_eq!(n("v1.2", true), "v1.2 (2)");
    }

    #[test]
    fn names_windows_refuses() {
        for bad in [
            "a:b", "con", "NUL.txt", "com1.log", "LPT³", "x.", "x ", "a\tb", "a?",
        ] {
            assert!(windows_problem(bad.as_ref()).is_some(), "{bad}");
        }
        for good in ["console", "com10", "COM", ".env", "a b.txt", "写真"] {
            assert!(windows_problem(good.as_ref()).is_none(), "{good}");
        }
    }
}
