//! The Windows Recycle Bin.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr;
use std::time::SystemTime;

use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    GetDriveTypeW,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING,
    SHCNE_UPDATEDIR, SHCNF_PATHW, SHChangeNotify, SHFILEOPSTRUCTW, SHFileOperationW,
};

use super::{Trashed, recycled};
use crate::error::{Error, Why};
use crate::files::Disk;
use crate::view::key;

const DRIVE_FIXED: u32 = 3;
const LONGEST: usize = 259;

/// The shell functions take long for each item, so items are put in the bin directly when it exists.
pub struct Bin {
    user: Option<OsString>,
    /// Drives, and the folder of this user in their bins.
    folders: Vec<(PathBuf, PathBuf)>,
}

impl Bin {
    pub fn new(_: &Path) -> Self {
        Self {
            user: None,
            folders: Vec::new(),
        }
    }

    pub fn trash(&mut self, disk: &mut Disk, path: &Path) -> Result<Trashed, Error> {
        let drive = drive(path).ok_or_else(|| Error::new(path, Why::NoTrash))?;
        if path.as_os_str().encode_wide().count() > LONGEST {
            let why = "the path is too long for the Recycle Bin";
            return Err(Error::io(path, io::Error::other(why)));
        }
        if let Some(folder) = self.folder(path, &drive) {
            match put(disk, path, folder) {
                Ok(Some(trashed)) => return Ok(trashed),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Error::io(path, e)),
                _ => {}
            }
        }
        ask_shell(path, &drive)
    }

    fn folder(&mut self, path: &Path, drive: &Path) -> Option<&Path> {
        if let Some(at) = self.folders.iter().position(|(known, _)| known == drive) {
            return Some(&self.folders[at].1);
        }
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return None;
        };
        if !matches!(prefix.kind(), Prefix::Disk(_)) {
            return None;
        }
        if self.user.is_none() {
            self.user = user();
        }
        let folder = drive.join("$Recycle.Bin").join(self.user.as_ref()?);
        let is_bin = fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir())
            && folder.join("desktop.ini").is_file();
        is_bin.then(|| self.folders.push((drive.into(), folder)))?;
        self.folders.last().map(|(_, folder)| folder.as_path())
    }
}

/// Has the desktop show whether the bins are empty.
impl Drop for Bin {
    fn drop(&mut self) {
        for (_, folder) in &self.folders {
            let wide: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: `wide` is null-terminated and outlives the call.
            unsafe {
                SHChangeNotify(
                    SHCNE_UPDATEDIR as i32,
                    SHCNF_PATHW,
                    wide.as_ptr().cast(),
                    ptr::null(),
                );
            }
        }
    }
}

/// Returns `None` when only the shell can trash this item.
fn put(disk: &mut Disk, path: &Path, folder: &Path) -> io::Result<Option<Trashed>> {
    const TRIES: usize = 20;
    let Some(size) = size(path, &fs::symlink_metadata(path)?)? else {
        return Ok(None);
    };
    let note = recycled::note(path, size, SystemTime::now());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    for _ in 0..TRIES {
        let random = format!("{}{}", letters(), recycled::ending(&name));
        let info = folder.join(format!("$I{random}"));
        let stored = folder.join(format!("$R{random}"));
        let mut file = match File::create_new(&info) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            file => file?,
        };
        let written = file.write_all(&note);
        drop(file);
        match written.and_then(|()| disk.rename_new(path, &stored)) {
            Ok(()) => return Ok(Some(Trashed { stored, info })),
            Err(e) => {
                let _ = fs::remove_file(&info);
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Ok(None)
}

/// `None` when a file in there is only in the cloud, because the shell knows what to do with it.
fn size(path: &Path, meta: &Metadata) -> io::Result<Option<u64>> {
    const ELSEWHERE: u32 = FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    if meta.file_attributes() & ELSEWHERE != 0 {
        return Ok(None);
    }
    if !meta.is_dir() {
        return Ok(Some(if meta.is_file() { meta.len() } else { 0 }));
    }
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        match size(&entry.path(), &entry.metadata()?)? {
            Some(size) => total += size,
            None => return Ok(None),
        }
    }
    Ok(Some(total))
}

/// Six random letters and digits, like Windows uses.
fn letters() -> String {
    let mut random = RandomState::new().hash_one(0);
    let mut next = || {
        let letter = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[(random % 36) as usize];
        random /= 36;
        char::from(letter)
    };
    (0..6).map(|_| next()).collect()
}

/// The security identifier of this user, which names their folder in each bin.
fn user() -> Option<OsString> {
    // The structure is followed by the identifier, which has at most 68 bytes.
    let mut data = [0_u64; 16];
    let mut token = ptr::null_mut();
    let mut text = ptr::null_mut();
    // SAFETY: the buffers outlive the calls, `data` is large enough and aligned, and `text` is
    // null-terminated until it is freed.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let size = size_of_val(&data) as u32;
        let known =
            GetTokenInformation(token, TokenUser, data.as_mut_ptr().cast(), size, &mut 0) != 0;
        CloseHandle(token);
        let sid = (*data.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        if !known || ConvertSidToStringSidW(sid, &mut text) == 0 {
            return None;
        }
        let length = (0..).take_while(|i| *text.add(*i) != 0).count();
        let sid = OsString::from_wide(std::slice::from_raw_parts(text, length));
        LocalFree(text.cast());
        Some(sid)
    }
}

fn ask_shell(path: &Path, drive: &Path) -> Result<Trashed, Error> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let bin = drive.join("$Recycle.Bin");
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
