//! The Windows Recycle Bin.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    SHFILEOPSTRUCTW, SHFileOperationW,
};

use super::{Trashed, recycled};
use crate::error::{Error, Why};
use crate::files::Disk;
use crate::view::key;

const DRIVE_FIXED: u32 = 3;
const LONGEST: usize = 259;

pub struct Bin;

impl Bin {
    pub fn new(_: &Path) -> Self {
        Self
    }

    pub fn trash(&mut self, _: &mut Disk, path: &Path) -> Result<Trashed, Error> {
        trash(path)
    }
}

fn trash(path: &Path) -> Result<Trashed, Error> {
    let no_trash = || Error::new(path, Why::NoTrash);
    let root = drive(path).ok_or_else(no_trash)?;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() > LONGEST {
        let why = "the path is too long for the Recycle Bin";
        return Err(Error::io(path, io::Error::other(why)));
    }
    let bin = root.join("$Recycle.Bin");
    let before: HashSet<PathBuf> = infos(&bin).collect();
    // The path has to end with two nulls.
    wide.extend([0, 0]);
    let flags =
        FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING;
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: wide.as_ptr(),
        fFlags: flags as u16,
        ..Default::default()
    };
    // SAFETY: `wide` ends with two nulls and outlives the call.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 {
        let why = format!("the Recycle Bin refused it with error {code:#x}");
        return Err(Error::io(path, io::Error::other(why)));
    }
    if operation.fAnyOperationsAborted != 0 {
        return Err(Error::new(path, Why::Cancelled));
    }
    infos(&bin)
        .filter(|info| !before.contains(info))
        .find(|info| {
            let origin = fs::read(info).ok().and_then(|b| recycled::origin(&b));
            origin.is_some_and(|o| key(&o) == key(path))
        })
        .and_then(|info| {
            let name = info.file_name()?.to_str()?;
            let stored = info.with_file_name(format!("$R{}", name.strip_prefix("$I")?));
            Some(Trashed { stored, info })
        })
        .ok_or_else(|| {
            let why = "it was deleted, but Nabu could not find it in the Recycle Bin";
            Error::io(path, io::Error::other(why))
        })
}

/// The root of the drive, if it is one that has a Recycle Bin.
fn drive(path: &Path) -> Option<PathBuf> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    let mut root = prefix.as_os_str().to_os_string();
    root.push(r"\");
    let wide: Vec<u16> = root.encode_wide().chain([0]).collect();
    // SAFETY: `wide` is null-terminated and outlives the call.
    let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
    (kind == DRIVE_FIXED).then(|| root.into())
}

/// Each user has a folder in the bin. Only the folder of this user can be read.
fn infos(bin: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(bin)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|user| fs::read_dir(user.path()).ok())
        .flatten()
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes().starts_with(b"$I"))
        .map(|entry| entry.path())
}
