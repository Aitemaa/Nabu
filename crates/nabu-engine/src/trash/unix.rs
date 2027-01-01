//! The trash that Linux desktops share: <https://specifications.freedesktop.org/trash-spec/>

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

use super::Trashed;
use crate::error::{Error, Why};
use crate::files::Disk;
use crate::text::split;

/// Remembers which trash the last folder uses, so that many files go quickly.
pub struct Bin {
    home: PathBuf,
    last: Option<Place>,
    clock: (libc::time_t, String),
}

#[derive(Clone)]
struct Place {
    /// The folder whose items go here.
    from: PathBuf,
    /// Notes in the trash of a drive leave out this start of the path.
    top: Option<PathBuf>,
    files: PathBuf,
    infos: PathBuf,
}

impl Bin {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            last: None,
            clock: (-1, String::new()),
        }
    }

    pub fn trash(&mut self, disk: &mut Disk, path: &Path) -> Result<Trashed, Error> {
        let parent = split(path).map_or(path, |(parent, _)| parent);
        if let Some(place) = self
            .last
            .take_if(|p| p.from.as_os_str() == parent.as_os_str())
        {
            match self.put(disk, path, &place) {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                result => {
                    self.last = Some(place);
                    return result.map_err(|e| Error::io(path, e));
                }
            }
        }
        let device = fs::symlink_metadata(path)
            .map_err(|e| Error::io(path, e))?
            .dev();
        make_private(&self.home).map_err(|e| Error::io(&self.home, e))?;
        let mut trashes = Vec::new();
        if fs::metadata(&self.home).is_ok_and(|m| m.dev() == device) {
            trashes.push((self.home.clone(), None));
        }
        let top = top_folder(path, device);
        for (trash, top) in trashes
            .into_iter()
            .chain(drive_trashes(&top).map(|t| (t, Some(top.clone()))))
        {
            let place = Place {
                from: parent.to_path_buf(),
                top,
                files: trash.join("files"),
                infos: trash.join("info"),
            };
            let result = make_private(&place.files)
                .and_then(|()| make_private(&place.infos))
                .and_then(|()| self.put(disk, path, &place));
            match result {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                result => {
                    self.last = Some(place);
                    return result.map_err(|e| Error::io(path, e));
                }
            }
        }
        Err(Error::new(path, Why::NoTrash))
    }

    fn put(&mut self, disk: &mut Disk, path: &Path, place: &Place) -> io::Result<Trashed> {
        let origin = match &place.top {
            Some(top) => path.strip_prefix(top).unwrap_or(path),
            None => path,
        };
        let text = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            escape(origin),
            self.time()
        );
        let name = path.file_name().unwrap_or_default();
        for n in 1.. {
            let name = stored_name(name, n);
            let stored = place.files.join(OsStr::from_bytes(&name));
            let info = [&name[..], b".trashinfo"].concat();
            let info = place.infos.join(OsStr::from_bytes(&info));
            let mut note = match new_note(disk, &info) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                note => note?,
            };
            let moved = note
                .write_all(text.as_bytes())
                .and_then(|()| disk.rename_new(path, &stored));
            match moved {
                Ok(()) => return Ok(Trashed { stored, info }),
                Err(e) => {
                    let _ = fs::remove_file(&info);
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    fn time(&mut self) -> &str {
        // SAFETY: `time` accepts null.
        let now = unsafe { libc::time(std::ptr::null_mut()) };
        if now != self.clock.0 {
            self.clock = (now, local_time(now));
        }
        &self.clock.1
    }
}

fn new_note(disk: &mut Disk, path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, openat};
    let (folder, name) = disk.place(path)?;
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
    Ok(openat(&folder, name, flags, Mode::from_raw_mode(0o600))?.into())
}

/// The highest folder on the same drive.
fn top_folder(path: &Path, device: u64) -> PathBuf {
    path.ancestors()
        .skip(1)
        .take_while(|p| fs::metadata(p).is_ok_and(|m| m.dev() == device))
        .last()
        .unwrap_or(path)
        .to_path_buf()
}

fn drive_trashes(top: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    const STICKY: u32 = 0o1000;
    let user = rustix::process::getuid().as_raw();
    let mut folders = Vec::new();
    let shared = top.join(".Trash");
    if fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & STICKY != 0) {
        folders.push(shared.join(user.to_string()));
    }
    folders.push(top.join(format!(".Trash-{user}")));
    folders.retain(|folder| {
        make_private(folder).is_ok()
            && fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir() && m.uid() == user)
    });
    folders.into_iter()
}

fn make_private(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)
}

/// Short enough that `.trashinfo` still fits behind it.
fn stored_name(name: &OsStr, n: usize) -> Vec<u8> {
    let number = if n == 1 {
        String::new()
    } else {
        format!(".{n}")
    };
    let mut bytes = name.as_bytes().to_vec();
    bytes.truncate(255 - ".trashinfo".len() - number.len());
    bytes.extend(number.as_bytes());
    bytes
}

fn escape(path: &Path) -> String {
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b.into());
        } else {
            out.push('%');
            for half in [b >> 4, b & 15] {
                out.push(b"0123456789ABCDEF"[usize::from(half)].into());
            }
        }
    }
    out
}

fn local_time(now: libc::time_t) -> String {
    // SAFETY: `localtime_r` only writes to `parts`.
    let parts = unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        parts
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        parts.tm_year + 1900,
        parts.tm_mon + 1,
        parts.tm_mday,
        parts.tm_hour,
        parts.tm_min,
        parts.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_fit() {
        assert_eq!(stored_name("a.txt".as_ref(), 1), b"a.txt");
        assert_eq!(stored_name("a.txt".as_ref(), 2), b"a.txt.2");
        let long = "x".repeat(255);
        assert_eq!(stored_name(long.as_ref(), 1).len(), 245);
        assert_eq!(stored_name(long.as_ref(), 12).len(), 245);
    }

    #[test]
    fn origins_are_escaped() {
        assert_eq!(escape(Path::new("/a b/100%/é")), "/a%20b/100%25/%C3%A9");
    }
}
