//! The folders and drives in the sidebar.

use std::path::{Path, PathBuf};

use nabu_engine::Folders;
use nabu_ui::{Icon, Side, Target, size};

fn side(icon: Icon, label: &str, target: Target) -> Side {
    Side {
        icon,
        label: label.to_string(),
        detail: String::new(),
        target,
        heading: None,
    }
}

pub fn find(folders: &Folders) -> (Vec<Side>, Vec<Side>) {
    let mut places = vec![side(
        Icon::Home,
        "Home",
        Target::Folder(folders.home.clone()),
    )];
    let known = system::known(&folders.home);
    for (icon, folder) in known {
        if folder != folders.home && folder.is_dir() {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            let name = nabu_engine::printable(&name);
            places.push(side(icon, &name, Target::Folder(folder)));
        }
    }
    places.push(system::trash(folders));
    let drives = system::drives().into_iter().map(|drive| Side {
        detail: drive
            .free
            .map_or_else(String::new, |f| format!("{} free", size(f))),
        ..side(Icon::Drive, &drive.name, Target::Folder(drive.path))
    });
    (places, drives.collect())
}

struct Drive {
    name: String,
    path: PathBuf,
    free: Option<u64>,
}

#[cfg(unix)]
mod system {
    use super::*;
    use std::env;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;

    pub fn known(home: &Path) -> Vec<(Icon, PathBuf)> {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        let text = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
        named(&text, home)
    }

    pub(super) fn named(settings: &str, home: &Path) -> Vec<(Icon, PathBuf)> {
        let all = [
            (Icon::Desktop, "DESKTOP", "Desktop"),
            (Icon::Document, "DOCUMENTS", "Documents"),
            (Icon::Download, "DOWNLOAD", "Downloads"),
            (Icon::Picture, "PICTURES", "Pictures"),
            (Icon::Music, "MUSIC", "Music"),
            (Icon::Video, "VIDEOS", "Videos"),
        ];
        let find = |key: &str| {
            let start = format!("XDG_{key}_DIR=");
            let line = settings
                .lines()
                .find_map(|l| l.trim().strip_prefix(&start))?;
            let value = line.trim().trim_matches('"');
            Some(match value.strip_prefix("$HOME") {
                Some(rest) => home.join(rest.trim_start_matches('/')),
                None => PathBuf::from(value),
            })
        };
        all.map(|(icon, key, name)| (icon, find(key).unwrap_or_else(|| home.join(name))))
            .into()
    }

    pub fn trash(folders: &Folders) -> Side {
        let files = folders.trash.join("files");
        side(Icon::Trash, "Trash", Target::Folder(files))
    }

    pub fn drives() -> Vec<Drive> {
        let mounts = fs::read("/proc/self/mountinfo").unwrap_or_default();
        let mut drives = vec![Drive {
            name: "System".to_string(),
            free: free(Path::new("/")),
            path: "/".into(),
        }];
        for path in mounted(&mounts) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            drives.push(Drive {
                name: nabu_engine::printable(&name),
                free: free(&path),
                path,
            });
        }
        drives
    }

    /// Where the user's own drives are, going by where desktops and people mount them.
    pub(super) fn mounted(mounts: &[u8]) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = mounts
            .split(|b| *b == b'\n')
            .filter_map(|line| line.split(|b| *b == b' ').nth(4))
            .map(plain)
            .filter(|path| {
                ["/run/media", "/media", "/mnt"]
                    .iter()
                    .any(|root| path.starts_with(root) && path != Path::new(root))
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Spaces and some other characters are written as `\040`.
    fn plain(text: &[u8]) -> PathBuf {
        let mut out = Vec::with_capacity(text.len());
        let mut rest = text;
        while let Some((first, more)) = rest.split_first() {
            let code = (*first == b'\\').then(|| more.get(..3)).flatten();
            let code = code.and_then(|c| std::str::from_utf8(c).ok());
            match code.and_then(|c| u8::from_str_radix(c, 8).ok()) {
                Some(byte) => {
                    out.push(byte);
                    rest = &more[3..];
                }
                None => {
                    out.push(*first);
                    rest = more;
                }
            }
        }
        OsString::from_vec(out).into()
    }

    #[cfg(target_os = "linux")]
    fn free(path: &Path) -> Option<u64> {
        let stat = rustix::fs::statvfs(path).ok()?;
        Some(stat.f_bavail * stat.f_frsize)
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_Videos, SHGetKnownFolderPath,
    };

    pub fn known(_: &Path) -> Vec<(Icon, PathBuf)> {
        let all = [
            (Icon::Desktop, FOLDERID_Desktop),
            (Icon::Document, FOLDERID_Documents),
            (Icon::Download, FOLDERID_Downloads),
            (Icon::Picture, FOLDERID_Pictures),
            (Icon::Music, FOLDERID_Music),
            (Icon::Video, FOLDERID_Videos),
        ];
        let find = |(icon, id): (Icon, windows_sys::core::GUID)| {
            let mut text = null_mut();
            // SAFETY: on success `text` is a string that ends with a zero, freed after it was copied.
            unsafe {
                let status = SHGetKnownFolderPath(&raw const id, 0, null_mut(), &raw mut text);
                let path = (status == 0).then(|| {
                    let length = (0..).take_while(|i| *text.add(*i) != 0).count();
                    OsString::from_wide(std::slice::from_raw_parts(text, length))
                });
                CoTaskMemFree(text.cast());
                Some((icon, PathBuf::from(path?)))
            }
        };
        all.into_iter().filter_map(find).collect()
    }

    pub fn trash(_: &Folders) -> Side {
        side(Icon::Trash, "Recycle Bin", Target::RecycleBin)
    }

    pub fn drives() -> Vec<Drive> {
        const NO_ROOT: u32 = 1;
        // SAFETY: a plain call.
        let present = unsafe { GetLogicalDrives() };
        let letters = (0..26u8).filter(|i| present & (1 << i) != 0);
        letters
            .filter_map(|i| {
                let root = format!("{}:\\", char::from(b'A' + i));
                let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
                let mut label = [0u16; 64];
                let mut free = 0;
                // SAFETY: `wide` ends with a zero and the other buffers are as long as stated.
                let (kind, has_label, has_free) = unsafe {
                    let kind = GetDriveTypeW(wide.as_ptr());
                    let has_label = GetVolumeInformationW(
                        wide.as_ptr(),
                        label.as_mut_ptr(),
                        label.len() as u32,
                        null_mut(),
                        null_mut(),
                        null_mut(),
                        null_mut(),
                        0,
                    );
                    let has_free = GetDiskFreeSpaceExW(
                        wide.as_ptr(),
                        &raw mut free,
                        null_mut::<u64>(),
                        null::<u64>().cast_mut(),
                    );
                    (kind, has_label != 0, has_free != 0)
                };
                let length = label.iter().position(|c| *c == 0).unwrap_or(0);
                let label = String::from_utf16_lossy(&label[..length]);
                let letter = &root[..2];
                let name = if has_label && !label.is_empty() {
                    format!("{label} ({letter})")
                } else {
                    letter.to_string()
                };
                (kind > NO_ROOT && has_label).then(|| Drive {
                    name,
                    path: root.into(),
                    free: has_free.then_some(free),
                })
            })
            .collect()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn folders_have_the_names_the_user_gave_them() {
        let text =
            "# made by hand\nXDG_DOWNLOAD_DIR=\"$HOME/Inbox\"\nXDG_MUSIC_DIR=\"/data/Music\"\n";
        let found = system::named(text, Path::new("/home/mira"));
        let has = |path: &str| found.iter().any(|(_, p)| p == Path::new(path));
        assert!(has("/home/mira/Inbox") && has("/data/Music") && has("/home/mira/Pictures"));
    }

    #[test]
    fn only_the_drives_of_the_user() {
        let mounts = b"29 1 0:26 / / rw - btrfs /dev/sda2 rw\n\
            40 29 8:1 / /run/media/mira/My\\040Disk rw - ext4 /dev/sdb1 rw\n\
            41 29 8:2 / /boot rw - vfat /dev/sda1 rw\n\
            42 29 8:3 / /mnt/data rw - ext4 /dev/sdc1 rw\n";
        let expected = ["/mnt/data", "/run/media/mira/My Disk"];
        assert_eq!(system::mounted(mounts), expected.map(PathBuf::from));
    }
}
